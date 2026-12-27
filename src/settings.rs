use std::{fs, io::ErrorKind, num::NonZeroU64, path::Path};

use anyhow::{Context, Result, ensure};
use clap::{Parser, ValueEnum};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Preset {
    #[default]
    Text,
    Markdown,
    Code,
    Table,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub model: String,
    pub url: String,
    pub display_screenshot: bool,
    pub timeout: NonZeroU64,
    pub theme: Theme,
    pub preset: Preset,
    pub no_save: bool,
    pub copy: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            model: "allenai/olmocr-2-7b".into(),
            url: "http://localhost:1234/v1".into(),
            display_screenshot: true,
            timeout: NonZeroU64::new(120).unwrap(),
            theme: Theme::System,
            preset: Preset::Text,
            no_save: false,
            copy: false,
        }
    }
}

impl Settings {
    pub fn load(path: &Path) -> Result<Self> {
        match fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).context("Invalid settings.json"),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).context("Could not read settings.json"),
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        fs::create_dir_all(path.parent().context("Missing settings directory")?)?;
        crate::history::write_json(path, self)
    }
}

#[derive(Parser)]
#[command(
    version,
    about = "Extract text from a screen region using a vision model"
)]
pub struct Args {
    /// Vision model (default: allenai/olmocr-2-7b)
    #[arg(short, long)]
    model: Option<String>,
    /// OpenAI-compatible API base URL (default: http://localhost:1234/v1)
    #[arg(short, long)]
    url: Option<String>,
    /// Show source images and thumbnails (default: true)
    #[arg(short, long, action = clap::ArgAction::Set)]
    display_screenshot: Option<bool>,
    /// Maximum OCR request time (default: 120 seconds)
    #[arg(long, value_name = "SECONDS")]
    timeout: Option<NonZeroU64>,
    /// Workspace appearance (default: system)
    #[arg(long)]
    theme: Option<Theme>,
    /// Extraction format (default: text)
    #[arg(long)]
    preset: Option<Preset>,
    /// Do not save new images or text to history
    #[arg(long, num_args=0..=1, require_equals=true, default_missing_value="true", action=clap::ArgAction::Set)]
    no_save: Option<bool>,
    /// Copy nonempty OCR results to the clipboard automatically
    #[arg(long, num_args=0..=1, require_equals=true, default_missing_value="true", action=clap::ArgAction::Set)]
    copy: Option<bool>,
    /// Browse saved captures without capturing or contacting the server
    #[arg(long, conflicts_with = "tray")]
    pub history: bool,
    /// Run in the system tray with Ctrl+Shift+O for capture (X11)
    #[arg(long)]
    pub tray: bool,
    /// Save these preferences to ~/.openocr/settings.json and exit
    #[arg(long, conflicts_with_all = ["history", "tray"])]
    pub save_settings: bool,
}

impl Args {
    pub fn resolve(&self, defaults: Settings) -> Result<Settings> {
        let model = self.model.clone().unwrap_or(defaults.model);
        let url = self.url.clone().unwrap_or(defaults.url);
        ensure!(!model.trim().is_empty(), "Specify a nonempty --model");
        let endpoint = reqwest::Url::parse(&url).context("Invalid --url")?;
        ensure!(
            matches!(endpoint.scheme(), "http" | "https") && endpoint.has_host(),
            "Use an HTTP or HTTPS API URL"
        );
        Ok(Settings {
            model,
            url,
            display_screenshot: self
                .display_screenshot
                .unwrap_or(defaults.display_screenshot),
            timeout: self.timeout.unwrap_or(defaults.timeout),
            theme: self.theme.unwrap_or(defaults.theme),
            preset: self.preset.unwrap_or(defaults.preset),
            no_save: self.no_save.unwrap_or(defaults.no_save),
            copy: self.copy.unwrap_or(defaults.copy),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_keep_capture_local_and_history_offline() {
        let args = Args::try_parse_from(["openocr"]).unwrap();
        assert!(!args.history && !args.tray && !args.save_settings);
        let settings = args.resolve(Settings::default()).unwrap();
        assert_eq!(settings.url, "http://localhost:1234/v1");
        assert_eq!(settings.model, "allenai/olmocr-2-7b");
        assert_eq!(settings.timeout.get(), 120);
        assert!(settings.display_screenshot && !settings.no_save && !settings.copy);
        assert_eq!(settings.preset, Preset::Text);
        assert_eq!(settings.theme, Theme::System);
        let history = Args::try_parse_from(["openocr", "--history", "-d", "false"]).unwrap();
        assert!(history.history);
        assert!(!history.resolve(settings).unwrap().display_screenshot);
    }

    #[test]
    fn rejects_bad_options_before_capturing() {
        for timeout in ["0", "-1", "abc"] {
            assert!(Args::try_parse_from(["openocr", "--timeout", timeout]).is_err());
        }
        for args in [
            ["--url", "file:///tmp/x"],
            ["--url", "bad"],
            ["--model", " "],
        ] {
            let args = Args::try_parse_from(["openocr", args[0], args[1]]).unwrap();
            assert!(args.resolve(Settings::default()).is_err());
        }
        assert!(Args::try_parse_from(["openocr", "--history", "--tray"]).is_err());
    }

    #[test]
    fn saved_options_round_trip_and_one_off_overrides_do_not_persist() {
        let dir = std::env::temp_dir().join(format!("openocr-settings-{}", uuid::Uuid::new_v4()));
        let path = dir.join("settings.json");
        let args = Args::try_parse_from([
            "openocr",
            "--save-settings",
            "--model",
            "vision",
            "--theme",
            "dark",
            "--preset",
            "code",
            "--no-save",
            "--copy",
            "--timeout",
            "300",
            "--display-screenshot",
            "false",
        ])
        .unwrap();
        let settings = args.resolve(Settings::load(&path).unwrap()).unwrap();
        assert!(args.save_settings);
        settings.save(&path).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        let next = Args::try_parse_from([
            "openocr",
            "--copy=false",
            "--model",
            "other",
            "--no-save=false",
        ])
        .unwrap()
        .resolve(Settings::load(&path).unwrap())
        .unwrap();
        assert!(!next.copy && !next.no_save && !next.display_screenshot);
        assert_eq!(next.model, "other");
        assert_eq!(next.timeout.get(), 300);
        assert_eq!(next.preset, Preset::Code);
        assert_eq!(next.theme, Theme::Dark);
        let saved = Settings::load(&path).unwrap();
        assert_eq!(saved.model, "vision");
        assert!(saved.copy && saved.no_save);
        std::fs::write(&path, "{bad json").unwrap();
        assert!(Settings::load(&path).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
