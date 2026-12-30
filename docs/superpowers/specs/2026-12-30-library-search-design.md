# Reuse Unicode folds during library search

Typing `invoice` into a 10,000-entry mixed-language library took 200.13 ms in the release profile. Folding the saved text once per snapshot took 58.48 ms across the same seven keys, including the initial fold. These are prototype medians, not a promise for the first key or a single paste.

## Approaches

Keep substring search and cache only the case-folded responses in memory. Repeating every fold on each render avoids retained memory but dominated the measured search. Folding during load would also charge users who never search. A persistent index would duplicate OCR text on disk and introduce synchronization work.

## Behavior and limits

- Build on the first nonblank query. Keep trimming the query, matching the entire response with `unicase`, preserving history order and leaving selection alone. Clear and Escape still restore the complete library.
- Reuse folds only while the saved rows are unchanged. Drop them on reload (including a failed load), prepend, retry replacement, deletion, clear, or workspace dismissal. Neither private OCR nor unsuccessful saves should change searchable text.
- The prototype retained 8.79 MB at 10,000 entries. Keep that cost out of idle tray mode after closing the workspace. No new files at runtime, database, settings, dependencies, thumbnails, or OCR changes.
- Test identical ordered matches, especially when paths and row counts stay the same but text changes. Compare the actual implementation against the original in the same release workload, including first-key time and allocation cost.
