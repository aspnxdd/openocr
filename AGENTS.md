# AGENTS.md

## Project Overview

**openocr** is a Rust desktop application that performs screen-region OCR using a local LLM. The user selects a region of their screen via a transparent overlay, the app captures and crops that region, sends it to an OpenAI-compatible API (typically LM Studio running locally), and displays the extracted text in a new window with a copy-to-clipboard button. The GUI is built with [Freya](https://github.com/marc2332/freya), a Rust UI framework on top of Skia and winit.

## Architecture

```
src/
  main.rs              # Runtime, CLI and Freya launch
  settings.rs          # CLI overrides, defaults and explicit settings persistence
  desktop.rs           # Opt-in StatusNotifier tray and X11 global shortcut
  capture.rs           # Display matching, scaling, clipping, capture and PNG encoding
  ui.rs                # Shared session, overlay, window lifecycle and actions
  ui/workspace.rs      # Result window, themes, library, zoom and confirmations
  ui/workspace/tests.rs # Headless workspace previews and interaction tests
  ocr.rs               # Vision prompts, Chat Completions, deadlines and errors
  history.rs           # Locked history, owned image handling and atomic JSON writes
```

### `main.rs` (entry point)

- Resolve CLI options over `~/.openocr/settings.json` and defaults. Only `--save-settings` persists preferences and exits before graphical startup.
- `--history` opens the newest entry without monitor enumeration, capture or an API request. Default mode starts capture.
- Only `--tray` installs the ksni menu and x11rb Ctrl+Shift+O grab. The app enters a multi-thread Tokio runtime before launch and routes actions to the existing Freya renderer. Closing windows does not quit tray mode.

### `ui.rs` (GUI)

- **`ScreenshotSession`**: Shared global `State` for captures, history, selected entry, processing, errors, overlays and one reusable workspace. Unsaved image bytes stay available for retry even with the source hidden. `--no-save` bypasses both new history saves and response updates. `--copy` applies only to successful nonempty results.
- **`Overlay`**: One transparent fullscreen app per matched X11 connector. Never pair xcap and winit by enumeration order. Verify the containing RandR monitor’s physical origin and size against winit, not xcap’s scaled getters. All overlays clear before capture. `capture::region` moves blocking capture, scaling/cropping and PNG preparation off the renderer.
- **`workspace::ResultWindow`**: System/light/dark Freya themes (system uses mundy’s XDG portal subscription with a light fallback), case-folded full-text search, virtualized library, selectable text and counts, copy feedback, 100% scrollable zoom and confirmed deletion. Source and text stack below 1050 logical pixels. Hidden sources must not render thumbnails. Missing images must not block reading saved text.
- **Esc** cancels selection, dismisses a dialog or zoom, clears search, then closes the workspace depending on context.
- **Tests**: `freya-testing` exercises wide/compact/text-only layouts, missing source images, and empty/failed history startup; pure tests cover capture failure recovery, coordinate conversion, and relative timestamps. Preview images are written to `target/workspace-*.png`.

### `ocr.rs` (LLM interaction)

- **`perform_ocr(url, model, png_bytes, timeout, preset) -> Result<String>`**: encode in a blocking task, then use `rig-core` Chat Completions with a preset-specific system preamble and a Tokio deadline. Require an explicit `stop` finish reason and reject explicit primary-choice refusals in `response.raw` before returning text.
- Local mock-server tests cover image requests, presets, incomplete responses, HTTP errors and timeout. Do not expose server bodies or endpoint URLs in error messages.

### `history.rs` (persistence)

- **`ScreenshotData`** struct: serializable record with `screenshot_path`, `created_at`, `response`
- **`save_screenshot(png_bytes, response)`**: called via `tokio::task::spawn_blocking` without a session guard; locks a separate `~/.openocr/history.lock`, writes and syncs the PNG to `~/.openocr/screenshots/`, then atomically replaces a synced JSON index with the new entry first; ordinary failures clean up owned files. New image/index files start with Unix mode `0600` (existing screenshots are unchanged)
- **`get_history()`**: reads and deserializes history; only a missing file is an empty library, while read/parse failures are reported without resetting the file
- Retry validates saved PNGs off-thread and updates the response in place. Delete uses the exact confirmed paths against the latest locked index, commits before removing owned images, and reports cleanup failures. Preserve path, link and Linux `/proc` mount checks.
- Tests use private path-taking helpers and UUID temporary directories, never process-global `HOME` changes; cover round trips, failed writes, invalid history, deletion, retry and concurrent writers

## Application Flow

```
CLI args -> enumerate monitors -> create fullscreen overlay per monitor
  -> user drags to select region -> capture monitor screenshot -> crop region
  -> encode PNG -> show workspace -> send to LLM (OpenAI-compatible API)
  -> receive extracted text -> optional persistence and clipboard copy
  -> browse, retry or start another capture
```

## Key Dependencies

| Crate       | Purpose                                                                          |
| ----------- | -------------------------------------------------------------------------------- |
| `freya`     | GUI framework (Skia + winit), pinned exactly to `0.5.0`                           |
| `xcap`      | Cross-platform screen capture and monitor enumeration                            |
| `rig-core`  | LLM client framework; used for the OpenAI-compatible API call                    |
| `image`     | Image cropping (crop captured screenshot to selected region)                     |
| `base64`    | Encode screenshot bytes for the LLM image prompt                                 |
| `clap`      | CLI argument parsing (derive mode)                                               |
| `tokio`     | Async runtime for spawning OCR API calls                                         |
| `reqwest`   | HTTP client (used by rig-core under the hood)                                    |
| `winit`     | Window management (re-exported through Freya, also used directly for fullscreen) |
| `freya-testing` | Development-only headless layout, interaction, and rendering tests          |

## Defaults

- **Model**: `allenai/olmocr-2-7b`
- **API URL**: `http://localhost:1234/v1` (LM Studio default)
- **API key**: empty string (LM Studio does not require one)
- **Temperature**: `0.5`
- **Display screenshot**: `true`
- **OCR timeout**: `120` seconds (positive integer; configurable with `--timeout`)
- **Preset / theme**: `text` / `system`
- **History startup, tray mode, no-save and automatic copy**: off

## Build and Run

```sh
# Build
cargo build --release

# Run with defaults (requires LM Studio running locally)
cargo run --release

# Run with custom model and URL
cargo run --release -- --model "my-model" --url "http://localhost:8080/v1"

# Test, including headless UI previews
cargo test --locked

# Format code
just f
```

## Known Issues and Quirks

- **Freya versioning**: keep `Cargo.lock` checked in and use `--locked` for reproducible builds.
- **Skia build dependencies**: `bindgen 0.73.2` needs the locked `prettyplease 0.3.0` to match its `syn 3` AST types.
- **Flex layout**: rows using `Size::flex()` children need `Content::Flex`; `.expanded()` sets `Size::Fill` on both axes, not flex:1.
- **Hardware validation**: headless tests do not exercise native window startup, real monitor capture, desktop clipboard permissions, or an actual OCR server.
- **Persistence limits**: file syncing and atomic index replacement do not guarantee full power-loss durability; an interrupted save may leave an orphan PNG. Corrupt history must be backed up and repaired rather than silently reset.
- **Desktop integration**: Linux/X11 only. Tray mode needs a StatusNotifier host; the shortcut uses the primary O key and standard lock masks at startup.

## Conventions

- **UI copy**: Keep text concise, factual, and functional (labels, statuses, errors, and actionable instructions). Do not add marketing slogans, motivational taglines, filler sentences, or promotional helper cards. Use layout and styling—not marketing copy—to make the app feel modern.
- **Rust edition 2024**
- **No doc comments** (`///`) on public items currently
- **Freya element builder pattern**: UI is built with chained method calls on element builders (`rect().padding().spacing().child(...)`)
- **Freya state hooks**: Reactive state via `use_state()`, similar to React hooks
- **Formatting**: `cargo fmt` + `taplo fmt` (via `just f`)
