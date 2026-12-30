# OpenOCR desktop Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Deliver the approved correctness, usability and desktop batches plus a polished workspace.

**Architecture:** Freya 0.5.0 and global session, locked JSON, X11. Four independent Pi assignments plus coordinator-owned UI state, orchestration, CLI and settings. Do not edit another owner's files or use git commit, stage, push, switch, cargo fmt across other files or delegate to other agents. Use rustfmt --edition 2024 --config skip_children=true on your files. Shared checkout may have transient compile errors until integration; work on your own tests, report gaps. Use CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_DEV_DEBUG=0 to conserve disk and existing shared target. No real user data, clipboard, screen capture, or desktop interference in tests. Report evidence and any limitations.

**Tech Stack:** Rust 2024, Tokio, Freya, xcap, Rig.

**Spec:** docs/superpowers/specs/2026-12-27-openocr-desktop-design.md

## Global Constraints

Linux X11, Freya pinned =0.5.0; keep lockfile reproducible. Observe AGENTS.md, concise functional UI only. Keep cross-process locking, private atomic writes and compatibility. Test first. No uncontrolled side effects or changing user settings.

## Review Focus

- Mismatched monitor order or number: no wrong-screen selection or panic.
- Shortened model response: must never be treated as complete.
- Foreign paths in history or concurrent writes: never delete unrelated data.
- Compact/hidden images: no leaked thumbnails, compact actions reachable.
- Private captures and retry failures: no history writes or losing previous text.

---

### Task 1: Capture and OCR correctness

**Files:** Own only src/capture.rs (new) and src/ocr.rs. Coordinator wires modules, windows, settings and UI. No Cargo changes.

- [x] Add failing tests for reversed and mismatched monitor lists, scaled/reversed/clipped crop bounds and encoded pixel content; use mock API for length, filter and HTTP failures. Run `cargo test --locked capture::` and `cargo test --locked ocr::` to check.
- [x] Implement `pub fn monitors(el: &freya::winit::event_loop::ActiveEventLoop) -> anyhow::Result<Vec<(xcap::Monitor, freya::winit::monitor::MonitorHandle)>>` with unique connector matching and clear failures on X11, no index guess. Implement `pub async fn region(monitor: xcap::Monitor, start: freya::prelude::CursorPoint, end: freya::prelude::CursorPoint, logical_size: freya::prelude::Size2D) -> anyhow::Result<Vec<u8>>` moving blocking capture, crop and PNG work to spawn_blocking. Port capture_bounds and test from old src/ui.rs (original via git at HEAD, moved to src/ui/workspace.rs); no overlay delay inside region. Avoid retaining UI state in worker.
- [x] Add last argument `preset: crate::settings::Preset` to perform_ocr. Coordinator defines `Preset` (Clone, Copy, PartialEq, Eq, Debug) with `Text` (default current behavior), `Markdown`, `Code`, `Table` (Markdown table). Provide precise extraction-only prompts matching each format, verify request preambles. Check response.stop() before text, classify connection vs model/server/status vs timeout vs incomplete replies using actionable concise errors; preserve timeout, no sensitive log content. Move heavy base64 prep off UI if practical. Re-run focused tests, report.

### Task 2: Safe history deletion and retry storage

**Files:** Own only src/history.rs, no Cargo edits.

- [x] Test removal, clear, stale/repeated requests, missing image, outside/invalid paths, symlink directory, malformed index, failed commit, retry replacement, concurrent unrelated entry preserved. Run `cargo test --locked history::` before and after.
- [x] Implement `pub fn delete_screenshots(paths: &[String]) -> anyhow::Result<(Vec<ScreenshotData>, Option<String>)>` deleting the exact requested set only from the latest locked index (clear sends snapshot paths). Commit index first; remove only owned direct UUID PNG files, guard against aliased/symlinked screenshots directory and foreign paths. Return updated list and optional cleanup warning. Preserve unrelated captures. Implement `pub fn update_response(path: &str, response: &str) -> anyhow::Result<Vec<ScreenshotData>>` using same lock, preserving image, ID, timestamp/order, error if missing. Preserve existing save/get API, mode and atomicity. Use buffered JSON output with checked flush if helpful.
- [x] Verify on isolated temp dirs without modifying HOME, report results.

### Task 3: Native resident integration

**Files:** Own only src/desktop.rs (new), Cargo.toml, Cargo.lock. Coordinator adds `mod desktop;` and calls it only for `--tray` with Tokio entered. No other module edits.

- [x] Test command routing and hotkey matching/registration errors where possible without user's display. Check native crate availability. Run `cargo test --locked desktop::` after lock update.
- [x] Provide `pub enum Action { Capture, History, Quit }` and `pub fn install(config: freya::prelude::LaunchConfig, handle: impl Fn(Action, &mut freya::prelude::RendererContext<'_>) + Copy + 'static) -> anyhow::Result<freya::prelude::LaunchConfig>` for opt-in resident tray (icon + Capture, History, Quit) and Ctrl+Shift+O global X11 shortcut. Same event loop, not subprocesses. No desktop settings modifications or input logging. Handle duplicate binding/unavailable desktop support without panic, expose errors; don't start in regular modes. Coordinator owns actions/window handling and with_exit_on_close(false). Prefer small maintained dependencies, Freya tray if available or ksni + x11rb; locked x11rb and zbus available. User additionally requested updating dependencies. Refresh direct deps and lockfile to recent compatible versions using Cargo; keep AGENTS exact Freya and freya-testing =0.5.0 and compatible prettyplease 0.3.0; respect Rust 1.97.1, avoid unnecessary breaking API changes. Remove unused tracing-subscriber and other unused direct deps after checking. Report dependency updates or blockers. Verify actual compilation and report prerequisites/limitations.
- [x] Re-run tests, report.

### Task 4: Workspace UX

**Files:** Own ONLY src/ui/workspace.rs and optionally its submodules. Coordinator moves original src/ui.rs there before dispatch; rewrite as child workspace module with `use super::*;`, REMOVE old session/overlay/bounds and bounds test here (others own them). Keep and adapt all workspace tests, previews, timestamp tests. No edits to src/ui.rs or main. Coordinator implements actions and session below.

- [x] Extend headless tests for visible and hidden thumbnails, filtered selection/search/empty, confirmation/cancel, zoom, dark and compact, preserve existing tests. Run `cargo test --locked ui::workspace` before/after. Preview target/workspace-*.png and inspect.
- [x] Implement `pub(super) fn result_window(session: State<ScreenshotSession>) -> WindowConfig` and workspace. Modern polished native app with attractive restrained indigo accent, cohesive light and dark colors following `Platform::get().current_window().preferred_theme` when `session.settings.theme` is `crate::settings::Theme::System`, overrides `Light`, `Dark`. Real search across history (Unicode case-insensitive, clear, empty, keyed virtual list), New capture, Retry, confirmed delete current / clear library, zoom to inspect full resolution, copy success and errors, selectable text and counts. Respect hidden source for thumbnails as well as main panel, saved text with missing PNG. Make primary actions prominent, compact mode at 760x600 usable, avoid filler. No settings form required: persistent CLI handles settings. Keep Escape dismissing zoom/confirmation/search first then call `close_workspace(session)`.
- [x] Session API in super: same as original for `img_bytes: (Instant, Bytes)`, `history`, `text`, `selected_path`, `error`, `display_screenshot`, `status` (`CaptureStatus::Idle` vs busy), `show_history(&entry)`, `show_latest()`, `finish_capture(result)`, `new(display_screenshot: bool, history: anyhow::Result<Vec<history::ScreenshotData>>)`; extra `settings: crate::settings::Settings` with `theme`, `no_save: bool`, `copy: bool`, `model: String`, `url: String`, `copied: Option<Instant>` on session (not settings) equal to img_bytes.0 for copy confirmation; `can_retry(&self) -> bool`. Construct fixture via new then assign fields, not literal. Super functions (all synchronous): `start_capture(session)`, `retry(session)`, `delete_entries(session, paths: Vec<String>)`, `copy_text(session)`, `close_workspace(session)` accepting `State<ScreenshotSession>` by value. Call delete only after confirmation and pass exact selected or full snapshot paths. Guard interactions during processing, keep errors visible. Worker owns all workspace icons/color helpers; coordinator uses own overlay. Tests should not trigger real actions. Report UX decisions and test evidence.

### Task 5: Integration, settings, overlays and verification

**Files:** Coordinator owns src/main.rs, src/settings.rs, src/ui.rs, README.md, AGENTS.md and demo if needed.

- [x] Test defaults, explicit save/load, CLI precedence, validation, no-save, copy, retry failure and capture lifecycle. Run `CARGO_PROFILE_TEST_DEBUG=0 cargo test --locked`.
- [x] Wire APIs above. Use explicit `--save-settings`, `--theme system|light|dark`, `--preset text|markdown|code|table`, `--copy`, `--no-save`, `--tray`, existing flags. Reuse session pipeline, preserve text on errors, never issue OCR on history startup. Close overlays on success and restore workspace when a new selection is cancelled. Handle tray lifecycle without quitting on Esc.
- [x] Inspect previews, review combined diff and worker reports, fix gaps. Verify fmt, tests, build, Clippy, help; document changes and hardware limitations. Leave branch uncommitted for user review.
