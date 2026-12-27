# openocr

Select a screen region on Linux/X11 and extract text with a vision model. OpenOCR sends the cropped PNG to an OpenAI-compatible Chat Completions endpoint, by default [LM Studio](https://lmstudio.ai/) on your own machine. The desktop UI uses [Freya](https://github.com/marc2332/freya).

![OpenOCR workspace showing a sample agenda, its extracted text and the searchable capture library](demo.png)

## Build and run

Use Rust 1.97.1 or newer and an X11 desktop. For OCR, load a vision-capable model in LM Studio and start its local server. Browsing history needs neither a model nor a running server.

```sh
git clone https://github.com/aspnxdd/openocr.git
cd openocr
cargo build --release --locked
./target/release/openocr
```

Drag over the text on one display. The workspace shows the image while the model reads it. Select or copy the output, inspect the source at **100%** with **Zoom**, or start another selection with **New capture**. The panels stack in narrow windows.

- **Retry** sends the current image again using the current endpoint and preset. If OCR fails on a new capture, the previous text stays available to copy and **Retry new image** retries the new capture. Retrying a saved capture updates its text in place, even after a failed save.
- **Search** filters the library by the full text, ignoring case. Select a match to open it. **Delete** removes the selected capture; **Clear library** includes entries hidden by search. Both require confirmation.
- **Esc** cancels a selection and returns to the previous workspace, if any. In the workspace it dismisses a dialog or zoom, then clears a search, then closes the window.

## Usage

```sh
# Open the newest saved capture without taking a screenshot or calling the API
./target/release/openocr --history

# Use a different endpoint and allow five minutes for a response
./target/release/openocr --url http://localhost:8080/v1 --model my-vision-model --timeout 300

# Copy code automatically without saving the new capture to disk
./target/release/openocr --preset code --no-save --copy

# Remember a dark, text-only workspace and exit
./target/release/openocr --theme dark --display-screenshot false --save-settings

# Stay in the tray and use Ctrl+Shift+O to capture
./target/release/openocr --tray
```

| Option | Default | Effect |
| --- | --- | --- |
| `-m`, `--model` | `allenai/olmocr-2-7b` | Vision model identifier |
| `-u`, `--url` | `http://localhost:1234/v1` | API base URL, not the full completions route |
| `--timeout` | `120` | Positive request deadline in seconds |
| `--preset` | `text` | Request `text`, `markdown`, `code` or a Markdown `table` |
| `--theme` | `system` | Follow the XDG desktop portal’s color scheme (light fallback) or force `light` or `dark` |
| `-d`, `--display-screenshot` | `true` | `false` hides the source panel and all thumbnails, **not** storage |
| `--no-save` | off | Keep new results and retries in memory only |
| `--copy` | off | Copy successful, nonempty OCR results automatically |
| `--history` | off | Open the library instead of starting a selection |
| `--tray` | off | Run in the background with a global X11 shortcut and tray menu |
| `--save-settings` | off | Save the effective preferences to `~/.openocr/settings.json` and exit |

CLI options override saved preferences for one run unless you use `--save-settings`. Use `--no-save=false` or `--copy=false` to turn a saved flag off. The three startup modes `--history`, `--tray` and `--save-settings` are mutually exclusive and never persisted.

Tray mode requires an X11 session, a free **Ctrl+Shift+O** binding and a D-Bus StatusNotifier tray host. Its menu offers **Capture**, **History** and **Quit**. Closing the workspace leaves the tray running. No autostart entry or desktop shortcut settings are installed.

## Privacy and recovery

- **Only use an endpoint you trust.** The server receives the selected image, including on retry. `--no-save` skips OpenOCR history writes for captures and retries; it does not prevent server logging, disable the clipboard, or hide existing history. Clipboard managers may retain copied text.
- OpenOCR stores images in `~/.openocr/screenshots/` and text in `~/.openocr/history.json`. New images, indexes and settings use mode `0600`; existing images are not re-permissioned. Settings are plain JSON, so avoid putting credentials in the URL.
- Missing images do not prevent reading saved text. Retry and deletion check source ownership using Linux `/proc`; keep `screenshots/` as a regular directory on the same mount as `~/.openocr/`. Deletion removes the confirmed entries from the latest locked index before cleaning up their images. If cleanup fails, the app reports a warning. A crash may leave an unlisted PNG.
- Writers use `history.lock` and replace the synced JSON index atomically. If the index is corrupt, back it up before repairing it. The app will not silently reset it. If saving fails, the result is still available to copy.
- A timeout, filtered reply or incomplete response is reported rather than saved as a successful extraction. Check the server and model settings, then use **Retry**. For a token limit, select less text or raise the model's output limit.

## Development

```sh
just f
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo check --locked --features devtools
```

Tests use isolated temporary directories and a local mock server, not your saved history or LM Studio. Headless UI tests write previews to `target/workspace-*.png`. Real multi-monitor placement, the system tray and desktop clipboard still need testing on your target desktop.

## License

MIT
