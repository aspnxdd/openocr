use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, BufWriter, ErrorKind, Read, Write},
    os::{fd::AsRawFd, unix::fs::MetadataExt},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ScreenshotData {
    pub screenshot_path: String,
    pub created_at: u64,
    pub response: String,
}

fn history_root() -> Result<PathBuf> {
    let home = dirs::home_dir().context("Could not determine home directory")?;
    Ok(home.join(".openocr"))
}

fn locked_history(root: &Path) -> Result<(File, Vec<ScreenshotData>)> {
    fs::create_dir_all(root).context("Could not create history directory")?;
    // Lock a separate file because history.json is replaced on each save.
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join("history.lock"))
        .context("Could not open history lock")?;
    lock.lock().context("Could not lock history")?;
    Ok((lock, get_history_at(root)?))
}

pub fn save_screenshot(png_bytes: &[u8], response: &str) -> Result<ScreenshotData> {
    save_screenshot_at(&history_root()?, png_bytes, response)
}

fn save_screenshot_at(root: &Path, png_bytes: &[u8], response: &str) -> Result<ScreenshotData> {
    let (_lock, mut history) = locked_history(root)?;
    let screenshot_path = root
        .join("screenshots")
        .join(format!("{}.png", uuid::Uuid::new_v4()));
    let entry = ScreenshotData {
        screenshot_path: screenshot_path.to_string_lossy().into_owned(),
        created_at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .context("System clock is before UNIX epoch")?
            .as_secs(),
        response: response.to_string(),
    };
    history.insert(0, entry.clone());

    fs::create_dir_all(root.join("screenshots"))?;
    let mut image = create_private_file(&screenshot_path)?;
    let result = (|| {
        image.write_all(png_bytes)?;
        image.sync_all()?;
        drop(image);
        write_json(&root.join("history.json"), &history)?;
        Ok(entry)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&screenshot_path);
    }
    result
}

pub fn update_response(path: &str, response: &str) -> Result<Vec<ScreenshotData>> {
    update_response_at(&history_root()?, path, response)
}

fn update_response_at(root: &Path, path: &str, response: &str) -> Result<Vec<ScreenshotData>> {
    let (_lock, mut history) = locked_history(root)?;
    let entry = history
        .iter_mut()
        .find(|entry| entry.screenshot_path == path)
        .context("Capture is no longer in history")?;
    entry.response = response.to_owned();
    write_json(&root.join("history.json"), &history)?;
    Ok(history)
}

pub fn delete_screenshots(paths: &[String]) -> Result<(Vec<ScreenshotData>, Option<String>)> {
    delete_screenshots_at(&history_root()?, paths)
}

fn delete_screenshots_at(
    root: &Path,
    paths: &[String],
) -> Result<(Vec<ScreenshotData>, Option<String>)> {
    let (_lock, mut history) = locked_history(root)?;
    let requested: HashSet<_> = paths.iter().collect();
    let removed: Vec<_> = history
        .extract_if(.., |entry| requested.contains(&entry.screenshot_path))
        .map(|entry| entry.screenshot_path)
        .collect();
    if removed.is_empty() {
        return Ok((history, None));
    }

    write_json(&root.join("history.json"), &history)?;
    let mut warning = None;
    for path in removed {
        if let Err(error) = with_owned_source(root, &path, |file, _| fs::remove_file(file))
            && error.kind() != ErrorKind::NotFound
        {
            warning = Some("History updated, but some screenshot files were not removed.".into());
        }
    }
    Ok((history, warning))
}

pub fn read_source(path: &str) -> Result<Vec<u8>> {
    read_source_at(&history_root()?, path)
}

fn read_source_at(root: &Path, path: &str) -> Result<Vec<u8>> {
    let bytes = with_owned_source(root, path, |file, expected| {
        let mut source = File::open(file)?;
        let actual = source.metadata()?;
        if (actual.dev(), actual.ino()) != (expected.dev(), expected.ino()) {
            return Err(ErrorKind::InvalidInput.into());
        }
        let mut bytes = Vec::new();
        source.read_to_end(&mut bytes)?;
        Ok(bytes)
    })
    .context("Could not read the saved screenshot; capture it again")?;
    image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
        .context("Saved screenshot is not a valid PNG")?;
    Ok(bytes)
}

fn with_owned_source<T>(
    root: &Path,
    path: &str,
    action: impl FnOnce(&Path, &fs::Metadata) -> io::Result<T>,
) -> io::Result<T> {
    let id = Path::new(path)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .and_then(|stem| uuid::Uuid::try_parse(stem).ok())
        .ok_or(ErrorKind::InvalidInput)?;
    let directory = root.join("screenshots");
    let name = format!("{id}.png");
    if id.get_version_num() != 4
        || id.get_variant() != uuid::Variant::RFC4122
        || directory.join(&name).to_str() != Some(path)
        || !directory.symlink_metadata()?.is_dir()
    {
        return Err(ErrorKind::InvalidInput.into());
    }
    let (_handle, pinned) = pin_directory(&directory)?;
    let file = pinned.join(name);
    let metadata = file.symlink_metadata()?;
    if !metadata.is_file() || metadata.nlink() != 1 {
        return Err(ErrorKind::InvalidInput.into());
    }
    action(&file, &metadata)
}

// Pin the verified directory so a subsequent symlink swap cannot redirect cleanup.
fn pin_directory(directory: &Path) -> io::Result<(File, PathBuf)> {
    let handle = File::open(directory)?;
    let pinned = PathBuf::from(format!("/proc/self/fd/{}", handle.as_raw_fd()));
    // A bind mount can preserve the expected pathname and device number.
    let parent = File::open(directory.parent().ok_or(ErrorKind::InvalidInput)?)?;
    if !pinned.read_link().is_ok_and(|target| target == directory)
        || mount_id(&handle)? != mount_id(&parent)?
    {
        return Err(ErrorKind::InvalidInput.into());
    }
    Ok((handle, pinned))
}

fn mount_id(file: &File) -> io::Result<u64> {
    // Missing fdinfo is a verification failure, not a missing screenshot.
    fs::read_to_string(format!("/proc/self/fdinfo/{}", file.as_raw_fd()))
        .map_err(io::Error::other)?
        .lines()
        .find_map(|line| line.strip_prefix("mnt_id:"))
        .and_then(|id| id.trim().parse().ok())
        .ok_or_else(|| ErrorKind::InvalidData.into())
}

fn create_private_file(path: &Path) -> io::Result<File> {
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

pub(crate) fn write_json(path: &Path, value: &(impl Serialize + ?Sized)) -> Result<()> {
    let temporary = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let mut file = BufWriter::with_capacity(64 * 1024, create_private_file(&temporary)?);
    let result = (|| {
        serde_json::to_writer_pretty(&mut file, value)?;
        file.flush()?;
        file.get_ref().sync_all()?;
        drop(file);
        fs::rename(&temporary, path).with_context(|| {
            format!(
                "Could not replace {}",
                path.file_name().unwrap_or_default().display()
            )
        })?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

pub fn get_history() -> Result<Vec<ScreenshotData>> {
    get_history_at(&history_root()?)
}

fn get_history_at(root: &Path) -> Result<Vec<ScreenshotData>> {
    let data = match fs::read_to_string(root.join("history.json")) {
        Ok(data) => data,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error).context("Could not read history.json"),
    };
    serde_json::from_str(&data)
        .context("Could not parse history.json; existing history was not changed")
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestDirectory(std::path::PathBuf);

    impl TestDirectory {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("openocr-test-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn missing_history_is_empty_and_saves_round_trip_newest_first() {
        let root = TestDirectory::new();
        assert!(get_history_at(&root.0).unwrap().is_empty());
        let first = save_screenshot_at(&root.0, b"first png", "first text").unwrap();
        let second = save_screenshot_at(&root.0, b"second png", "second text").unwrap();
        let history = get_history_at(&root.0).unwrap();
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].response, second.response);
        assert_eq!(history[1].response, first.response);
        assert_eq!(
            fs::read(&history[0].screenshot_path).unwrap(),
            b"second png"
        );
        assert_eq!(fs::read(&history[1].screenshot_path).unwrap(), b"first png");
        assert_eq!(fs::read_dir(&root.0).unwrap().count(), 3);
    }

    #[test]
    fn invalid_or_unreadable_history_is_not_overwritten() {
        let root = TestDirectory::new();
        let path = root.0.join("history.json");
        for data in ["", "not json", "{}", "[{\"response\":\"incomplete\"}]"] {
            fs::write(&path, data).unwrap();
            assert!(get_history_at(&root.0).is_err());
            assert!(save_screenshot_at(&root.0, b"png", "text").is_err());
            assert!(delete_screenshots_at(&root.0, &["old".into()]).is_err());
            assert!(update_response_at(&root.0, "old", "retry").is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), data);
            assert!(!root.0.join("screenshots").exists());
        }
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(get_history_at(&root.0).is_err());
        assert!(save_screenshot_at(&root.0, b"png", "text").is_err());
        assert!(path.is_dir());
    }

    #[test]
    fn failed_screenshot_write_keeps_existing_history() {
        let root = TestDirectory::new();
        fs::write(root.0.join("history.json"), "[]").unwrap();
        fs::write(root.0.join("screenshots"), "not a directory").unwrap();
        assert!(save_screenshot_at(&root.0, b"png", "text").is_err());
        assert_eq!(
            fs::read_to_string(root.0.join("history.json")).unwrap(),
            "[]"
        );
    }

    #[test]
    fn failed_json_commit_names_the_target_and_removes_temporary_file() {
        for name in ["history.json", "settings.json"] {
            let root = TestDirectory::new();
            let path = root.0.join(name);
            fs::create_dir(&path).unwrap();
            let error = write_json(&path, &serde_json::json!({})).unwrap_err();
            assert!(error.to_string().contains(name), "{error}");
            assert!(path.is_dir());
            assert_eq!(fs::read_dir(&root.0).unwrap().count(), 1);
        }
    }

    #[cfg(unix)]
    #[test]
    fn saves_and_temporary_files_keep_sensitive_data_private() {
        use std::os::unix::fs::PermissionsExt;

        let root = TestDirectory::new();
        let temporary = root.0.join("temporary");
        let file = create_private_file(&temporary).unwrap();
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        let path = root.0.join("history.json");
        fs::write(&path, "[]").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        let entry = save_screenshot_at(&root.0, b"private image", "private text").unwrap();
        for path in [&path, Path::new(&entry.screenshot_path)] {
            assert_eq!(
                fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }

    #[test]
    fn delete_only_unlinks_entries_still_in_the_index() {
        let root = TestDirectory::new();
        let old = save_screenshot_at(&root.0, b"old", "old").unwrap();
        let keep = save_screenshot_at(&root.0, b"keep", "keep").unwrap();
        let paths = [old.screenshot_path];
        let (history, warning) = delete_screenshots_at(&root.0, &paths).unwrap();
        assert!(warning.is_none());
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].screenshot_path, keep.screenshot_path);
        assert!(!Path::new(&paths[0]).exists());
        assert_eq!(fs::read(keep.screenshot_path).unwrap(), b"keep");

        fs::write(&paths[0], b"unlisted").unwrap();
        delete_screenshots_at(&root.0, &paths).unwrap();
        assert_eq!(fs::read(&paths[0]).unwrap(), b"unlisted");
        assert_eq!(get_history_at(&root.0).unwrap().len(), 1);
    }

    #[test]
    fn clear_uses_the_confirmed_snapshot_and_tolerates_missing_images() {
        let root = TestDirectory::new();
        let first = save_screenshot_at(&root.0, b"one", "one").unwrap();
        let second = save_screenshot_at(&root.0, b"two", "two").unwrap();
        fs::remove_file(&second.screenshot_path).unwrap();
        let snapshot = [first.screenshot_path, second.screenshot_path];
        let later = save_screenshot_at(&root.0, b"new", "new").unwrap();
        let (history, warning) = delete_screenshots_at(&root.0, &snapshot).unwrap();
        assert!(warning.is_none());
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].screenshot_path, later.screenshot_path);
        assert!(!Path::new(&snapshot[0]).exists());
        assert_eq!(fs::read(&later.screenshot_path).unwrap(), b"new");
        delete_screenshots_at(&root.0, &[later.screenshot_path]).unwrap();
        assert!(get_history_at(&root.0).unwrap().is_empty());
    }

    const PNG: &[u8] = include_bytes!("../demo.png");

    #[test]
    fn retry_replaces_only_the_saved_text_and_never_resurrects_a_capture() {
        let root = TestDirectory::new();
        let mut old = save_screenshot_at(&root.0, PNG, "before").unwrap();
        old.created_at = 1;
        write_json(&root.0.join("history.json"), std::slice::from_ref(&old)).unwrap();
        let latest = save_screenshot_at(&root.0, PNG, "latest").unwrap();
        assert_eq!(read_source_at(&root.0, &old.screenshot_path).unwrap(), PNG);
        let updated = update_response_at(&root.0, &old.screenshot_path, "after").unwrap();
        for entries in [updated, get_history_at(&root.0).unwrap()] {
            assert_eq!(entries.len(), 2);
            assert_eq!(entries[0].screenshot_path, latest.screenshot_path);
            assert_eq!(entries[0].response, "latest");
            assert_eq!(entries[1].screenshot_path, old.screenshot_path);
            assert_eq!(entries[1].created_at, old.created_at);
            assert_eq!(entries[1].response, "after");
        }
        assert_eq!(fs::read(&old.screenshot_path).unwrap(), PNG);
        delete_screenshots_at(&root.0, std::slice::from_ref(&old.screenshot_path)).unwrap();
        assert!(update_response_at(&root.0, &old.screenshot_path, "lost").is_err());
        assert_eq!(get_history_at(&root.0).unwrap().len(), 1);
    }

    #[test]
    fn retry_rejects_truncated_pngs_before_upload() {
        let root = TestDirectory::new();
        for truncated in [&PNG[..8], &PNG[..PNG.len() / 2]] {
            let entry = save_screenshot_at(&root.0, truncated, "before").unwrap();
            assert!(read_source_at(&root.0, &entry.screenshot_path).is_err());
        }
    }

    #[test]
    fn retry_rejects_non_png_bytes() {
        let root = TestDirectory::new();
        let entry = save_screenshot_at(&root.0, b"not a PNG", "text").unwrap();
        assert!(read_source_at(&root.0, &entry.screenshot_path).is_err());
    }

    #[test]
    fn foreign_and_noncanonical_paths_are_neither_read_nor_unlinked() {
        let root = TestDirectory::new();
        let dir = root.0.join("screenshots");
        fs::create_dir_all(dir.join("nested")).unwrap();
        let name = format!("{}.png", uuid::Uuid::new_v4());
        let invalid = [
            root.0.join(&name),
            dir.join("..").join(&name),
            dir.join("nested").join(&name),
            dir.join(".").join(&name),
            dir.join("not-a-uuid.png"),
            dir.join(format!("{}.txt", uuid::Uuid::new_v4())),
            dir.join(format!("{}.png", uuid::Uuid::new_v4().simple())),
        ];
        let mut entries = Vec::new();
        let mut paths = Vec::new();
        for path in &invalid {
            fs::write(path, PNG).unwrap();
            let path = path.to_str().unwrap();
            assert!(read_source_at(&root.0, path).is_err(), "{path}");
            entries.push(ScreenshotData {
                screenshot_path: path.into(),
                created_at: 1,
                response: "foreign".into(),
            });
            paths.push(path.to_owned());
        }
        let owned = save_screenshot_at(&root.0, PNG, "mine").unwrap();
        entries.push(owned.clone());
        paths.push(owned.screenshot_path.clone());
        write_json(&root.0.join("history.json"), &entries).unwrap();
        let (history, warning) = delete_screenshots_at(&root.0, &paths).unwrap();
        assert!(history.is_empty());
        assert!(warning.is_some());
        assert!(get_history_at(&root.0).unwrap().is_empty());
        for path in invalid {
            assert_eq!(fs::read(path).unwrap(), PNG);
        }
        assert!(!Path::new(&owned.screenshot_path).exists());
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_directories_and_linked_images_are_not_owned() {
        use std::os::unix::fs::symlink;

        for link in ["directory", "symlink", "hardlink"] {
            let root = TestDirectory::new();
            let path = save_screenshot_at(&root.0, PNG, "text")
                .unwrap()
                .screenshot_path;
            let foreign = root.0.join("foreign");
            if link == "directory" {
                let dir = root.0.join("screenshots");
                fs::rename(&dir, &foreign).unwrap();
                symlink(&foreign, &dir).unwrap();
            } else {
                fs::rename(&path, &foreign).unwrap();
                if link == "symlink" {
                    symlink(&foreign, &path).unwrap();
                } else {
                    fs::hard_link(&foreign, &path).unwrap();
                }
            }
            assert!(read_source_at(&root.0, &path).is_err(), "{link}");
            let (_, warning) = delete_screenshots_at(&root.0, std::slice::from_ref(&path)).unwrap();
            assert!(warning.is_some(), "{link}");
            assert_eq!(fs::read(path).unwrap(), PNG);
            assert!(get_history_at(&root.0).unwrap().is_empty());
        }
    }

    #[test]
    fn directory_pin_rejects_a_mount_boundary_even_when_the_path_matches() {
        // Use the existing procfs mount, without creating a bind mount.
        let error = pin_directory(Path::new("/proc")).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidInput);
    }

    #[test]
    fn swapping_the_directory_after_validation_cannot_redirect_cleanup() {
        let root = TestDirectory::new();
        let entry = save_screenshot_at(&root.0, PNG, "text").unwrap();
        let dir = root.0.join("screenshots");
        let original = root.0.join("original");
        with_owned_source(&root.0, &entry.screenshot_path, |file, _| {
            fs::rename(&dir, &original)?;
            fs::create_dir(&dir)?;
            fs::write(&entry.screenshot_path, b"unrelated")?;
            fs::remove_file(file)
        })
        .unwrap();
        assert_eq!(fs::read(entry.screenshot_path).unwrap(), b"unrelated");
        assert_eq!(fs::read_dir(original).unwrap().count(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn failed_commit_keeps_the_image_and_previous_text() {
        use std::os::unix::fs::PermissionsExt;

        let root = TestDirectory::new();
        let path = save_screenshot_at(&root.0, PNG, "before")
            .unwrap()
            .screenshot_path;
        let permissions = fs::metadata(&root.0).unwrap().permissions();
        fs::set_permissions(&root.0, fs::Permissions::from_mode(0o500)).unwrap();
        // Privileged test runners can bypass directory write permissions.
        if File::create(root.0.join("probe")).is_ok() {
            fs::set_permissions(&root.0, permissions).unwrap();
            return;
        }
        let delete = delete_screenshots_at(&root.0, std::slice::from_ref(&path));
        let retry = update_response_at(&root.0, &path, "after");
        fs::set_permissions(&root.0, permissions).unwrap();
        assert!(delete.is_err());
        assert!(retry.is_err());
        assert_eq!(fs::read(path).unwrap(), PNG);
        assert_eq!(get_history_at(&root.0).unwrap()[0].response, "before");
    }

    #[test]
    fn concurrent_delete_retry_and_save_preserve_unrelated_changes() {
        let root = TestDirectory::new();
        let delete = save_screenshot_at(&root.0, PNG, "delete").unwrap();
        let retry = save_screenshot_at(&root.0, PNG, "before").unwrap();
        std::thread::scope(|scope| {
            scope.spawn(|| delete_screenshots_at(&root.0, &[delete.screenshot_path]).unwrap());
            scope.spawn(|| update_response_at(&root.0, &retry.screenshot_path, "after").unwrap());
            scope.spawn(|| save_screenshot_at(&root.0, PNG, "new").unwrap());
        });
        let entries = get_history_at(&root.0).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].response, "new");
        assert_eq!(entries[1].response, "after");
    }

    #[test]
    fn concurrent_writers_keep_every_capture() {
        let root = TestDirectory::new();
        std::thread::scope(|scope| {
            for index in 0..8 {
                let root = &root.0;
                scope.spawn(move || {
                    save_screenshot_at(root, b"png", &index.to_string()).unwrap();
                });
            }
        });
        let mut responses = get_history_at(&root.0)
            .unwrap()
            .into_iter()
            .map(|entry| {
                assert!(Path::new(&entry.screenshot_path).exists());
                entry.response
            })
            .collect::<Vec<_>>();
        responses.sort();
        assert_eq!(
            responses,
            (0..8).map(|index| index.to_string()).collect::<Vec<_>>()
        );
    }
}
