// Linux release probe, used as src/main.rs in the disposable copy described in README.md.
#![allow(dead_code)]
mod history;
mod old;
use std::{fs, os::unix::fs::PermissionsExt, time::Instant};

fn writes() -> u64 {
    let io = fs::read_to_string("/proc/thread-self/io").unwrap();
    io.lines()
        .find_map(|line| line.strip_prefix("syscw: "))
        .unwrap()
        .parse()
        .unwrap()
}

#[test]
fn batch_large_index_writes_without_changing_contents() {
    let dir = std::env::current_dir()
        .unwrap()
        .join(uuid::Uuid::new_v4().to_string());
    fs::create_dir(&dir).unwrap();
    let path = dir.join("history.json");
    let rows = (0..10000)
        .map(|i| {
            let mut response = format!("Record {i:05}\n");
            for j in 0..[1, 2, 3, 5, 6, 8, 12, 16, 22, 40][i % 10] {
                response.push_str(&format!(
                    "{j:02}: Review release notes for build {i:05} and update the schedule.\n"
                ));
            }
            if i * 31 % 101 < 20 {
                response.push_str("Réunion · Straße · 東京\n");
            }
            if i % 40 == 0 {
                response.push_str("INVOICE #4317\n");
            }
            history::ScreenshotData {
                screenshot_path: format!(
                    "/fixture/.openocr/screenshots/00000000-0000-4000-8000-{i:012}.png"
                ),
                created_at: 1_800_000_000 - i as u64,
                response,
            }
        })
        .collect::<Vec<_>>();
    let expected = serde_json::to_vec_pretty(&rows).unwrap();
    assert_eq!(expected.len(), 9_460_163);
    old::write_json(&path, &rows).unwrap();
    println!("iteration,variant,ns,writes");
    for i in 0..33 {
        let mut calls = [0; 2];
        for j in [i % 2, 1 - i % 2] {
            let before = writes();
            let start = Instant::now();
            if j == 0 {
                old::write_json(&path, &rows).unwrap();
            } else {
                history::write_json(&path, &rows).unwrap();
            }
            let elapsed = start.elapsed().as_nanos();
            calls[j] = writes() - before;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
            assert!(fs::read(&path).unwrap() == expected);
            assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
            if i >= 3 {
                println!("{},{j},{elapsed},{}", i - 3, calls[j]);
            }
        }
        if 6 * calls[1] > calls[0] {
            fs::remove_dir_all(&dir).unwrap();
        }
        assert!(
            6 * calls[1] <= calls[0],
            "expected at least sixfold fewer writes; baseline={}, current={}",
            calls[0],
            calls[1]
        );
    }
    fs::remove_dir_all(&dir).unwrap();
}
fn main() {}
