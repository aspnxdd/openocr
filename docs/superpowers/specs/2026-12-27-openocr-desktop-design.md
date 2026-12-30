# OpenOCR desktop

Implement the approved three batches on Linux/X11 in the existing Freya app. Keep normal startup as selection, `--history` offline, and add an opt-in resident `--tray` with Capture, History, Quit and Ctrl+Shift+O. Reuse one workspace, dismiss overlays after capture, and support new captures without restarting. Match displays explicitly and report capture, connection, model, timeout, incomplete output and storage errors separately. Never silently accept a truncated result. Move image processing off the UI thread.

Use a searchable library, deliberate selection, compact toolbar, zoomable source, selectable text and obvious copy feedback in both light and dark modes. Respect system appearance by default. Allow retry without recapture, retaining previous text on failure. Confirm deleting one capture or clearing the library. Text-only mode must not render thumbnails. `--no-save` skips history persistence; `--copy` copies successful nonempty results. Remember preferences by explicit opt-in rather than silently persisting one-off endpoint overrides.

## Approaches

Keep the existing JSON index, locking, atomic writes and tests instead of migrating data or replacing Freya. Keep desktop services opt-in in the same process, rather than installing a startup service or changing the user's keyboard settings. Use a single shared session for captures and retries, not duplicate pipelines. No database, marketing copy or migration of existing history required. Follow-up scope includes compatible dependency upgrades, lean diagnostics, buffered history writes and selectable text, Markdown, code and table presets.
