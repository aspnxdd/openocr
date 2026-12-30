use std::{
    cell::OnceCell,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use freya::{
    prelude::*,
    winit::{
        monitor::MonitorHandle,
        window::{Fullscreen, WindowId},
    },
};
use unicase::UniCase;

use crate::{capture, desktop::Action, history, settings::Settings};

mod workspace;

#[derive(Clone, Copy, PartialEq)]
enum CaptureStatus {
    Idle,
    Capturing,
    Reading,
    Saving,
}

#[derive(PartialEq)]
enum TextState {
    Saved,
    Unsaved,
    PreviousCapture,
}

#[derive(Debug, PartialEq)]
enum Destination {
    Private,
    New,
    Replace(String),
}

enum Saved {
    Private,
    New(history::ScreenshotData),
    Replaced(Vec<history::ScreenshotData>),
}

pub struct ScreenshotSession {
    settings: Settings,
    system_theme: mundy::ColorScheme,
    history: Vec<history::ScreenshotData>,
    folded_history: OnceCell<Vec<String>>,
    history_error: Option<String>,
    selected_path: Option<String>,
    display_screenshot: bool,
    img_bytes: (Instant, Bytes),
    unsaved: Bytes,
    text: String,
    text_state: TextState,
    copy_result: Option<Result<(), ClipboardError>>,
    error: Option<String>,
    status: CaptureStatus,
    window_id: Option<WindowId>,
    overlays: Vec<WindowId>,
    task: Option<TaskHandle>,
}

impl ScreenshotSession {
    pub fn with_settings(settings: Settings) -> Self {
        Self {
            display_screenshot: settings.display_screenshot,
            settings,
            system_theme: mundy::ColorScheme::NoPreference,
            history: Vec::new(),
            folded_history: OnceCell::new(),
            history_error: None,
            error: None,
            img_bytes: (Instant::now(), Bytes::new()),
            unsaved: Bytes::new(),
            text: String::new(),
            text_state: TextState::Unsaved,
            selected_path: None,
            copy_result: None,
            status: CaptureStatus::Idle,
            window_id: None,
            overlays: Vec::new(),
            task: None,
        }
    }

    #[cfg(test)]
    fn new(display_screenshot: bool, history: Result<Vec<history::ScreenshotData>>) -> Self {
        let mut session = Self::with_settings(Settings {
            display_screenshot,
            ..Settings::default()
        });
        session.reload_history(history);
        session
    }

    fn history_mut(&mut self) -> &mut Vec<history::ScreenshotData> {
        self.folded_history.take();
        &mut self.history
    }

    fn reload_history(&mut self, history: Result<Vec<history::ScreenshotData>>) {
        self.clear_result();
        self.error = None;
        (*self.history_mut(), self.history_error) = match history {
            Ok(entries) => (entries, None),
            Err(e) => (
                Vec::new(),
                Some(format!("Could not load capture history: {e:#}")),
            ),
        };
    }

    fn search_history(&self, query: &str) -> (String, Option<Vec<usize>>) {
        let filter = UniCase::new(query.trim()).to_folded_case();
        if filter.is_empty() {
            return (filter, None);
        }
        let folded = self.folded_history.get_or_init(|| {
            self.history
                .iter()
                .map(|entry| UniCase::new(&entry.response).to_folded_case())
                .collect()
        });
        let matches = folded
            .iter()
            .enumerate()
            .filter(|(_, text)| text.contains(&filter))
            .map(|(index, _)| index)
            .collect();
        (filter, Some(matches))
    }

    fn show_latest(&mut self) {
        if let Some(entry) = self.history.first().cloned() {
            self.show_history(&entry);
        }
    }

    fn show_history(&mut self, entry: &history::ScreenshotData) {
        let bytes = if self.display_screenshot {
            std::fs::read(&entry.screenshot_path).map(Bytes::from)
        } else {
            Ok(Bytes::new())
        };
        self.error = bytes.as_ref().err().map(|error| {
            format!("Source image unavailable: {error}. Saved text is still available.")
        });
        self.selected_path = Some(entry.screenshot_path.clone());
        self.set_image(bytes.unwrap_or_default());
        self.text = entry.response.clone();
        self.text_state = TextState::Saved;
    }

    fn clear_result(&mut self) {
        self.selected_path = None;
        self.set_image(Bytes::new());
        self.text = String::new();
        self.text_state = TextState::Unsaved;
    }

    fn set_image(&mut self, bytes: Bytes) {
        self.unsaved = if self.selected_path.is_none() {
            bytes.clone()
        } else {
            Bytes::new()
        };
        self.img_bytes = (
            Instant::now(),
            if self.display_screenshot {
                bytes
            } else {
                Bytes::new()
            },
        );
        self.copy_result = None;
    }

    fn capture_ready(&mut self, png: Bytes) {
        self.selected_path = None;
        self.set_image(png);
        self.text_state = if self.text.is_empty() {
            TextState::Unsaved
        } else {
            TextState::PreviousCapture
        };
        self.finish_capture(Ok(()));
    }

    fn can_retry(&self) -> bool {
        !self.unsaved.is_empty() || self.selected_path.is_some()
    }

    fn destination(&self) -> Destination {
        if self.settings.no_save {
            Destination::Private
        } else if let Some(path) = &self.selected_path {
            Destination::Replace(path.clone())
        } else {
            Destination::New
        }
    }

    fn apply_result(&mut self, bytes: Bytes, text: String, saved: Result<Saved>) -> bool {
        self.text_state = match saved {
            Ok(Saved::Private) => {
                self.selected_path = None;
                TextState::Unsaved
            }
            Ok(Saved::New(entry)) => {
                self.selected_path = Some(entry.screenshot_path.clone());
                self.history_mut().insert(0, entry);
                TextState::Saved
            }
            Ok(Saved::Replaced(history)) => {
                *self.history_mut() = history;
                self.history_error = None;
                TextState::Saved
            }
            Err(e) => {
                self.error = Some(format!(
                    "Text extracted, but history could not be saved: {e:#}"
                ));
                TextState::Unsaved
            }
        };
        self.set_image(bytes);
        self.text = text;
        self.settings.copy && !self.text.trim().is_empty()
    }

    fn finish_capture(&mut self, result: Result<()>) {
        self.task = None;
        self.status = CaptureStatus::Idle;
        if let Err(e) = result {
            self.error = Some(format!("{e:#}"));
        }
    }

    fn cancel(&mut self) {
        if let Some(task) = self.task.take() {
            task.cancel();
            self.status = CaptureStatus::Idle;
        }
    }
}

fn copy_text(
    mut session: State<ScreenshotSession>,
    copy: impl FnOnce(String) -> Result<(), ClipboardError>,
) {
    let mut state = session.write();
    if !state.text.trim().is_empty() {
        state.copy_result = Some(copy(state.text.clone()));
    }
}

fn retry(mut session: State<ScreenshotSession>) {
    if session.peek().status != CaptureStatus::Idle || !session.peek().can_retry() {
        return;
    }
    let path = session.peek().selected_path.clone();
    let unsaved = session.peek().unsaved.clone();
    session.write().status = CaptureStatus::Reading;
    session.write().error = None;
    session.write().task = Some(spawn_global(async move {
        let result = async {
            let bytes = match path {
                Some(path) => tokio::task::spawn_blocking(move || history::read_source(&path))
                    .await
                    .context("Source read task failed")?
                    .context("Source image unavailable")?
                    .into(),
                None => unsaved,
            };
            extract(session, bytes).await
        }
        .await;
        session.write().finish_capture(result);
    }));
}

async fn extract(mut session: State<ScreenshotSession>, bytes: Bytes) -> Result<()> {
    let settings = session.peek().settings.clone();
    let text = crate::ocr::perform_ocr(
        &settings.url,
        &settings.model,
        &bytes,
        Duration::from_secs(settings.timeout.get()),
        settings.preset,
    )
    .await?;
    let destination = session.peek().destination();
    let saved = if destination == Destination::Private {
        Ok(Saved::Private)
    } else {
        session.write().status = CaptureStatus::Saving;
        let bytes = bytes.clone();
        let text = text.clone();
        tokio::task::spawn_blocking(move || match destination {
            Destination::Replace(path) => {
                history::update_response(&path, &text).map(Saved::Replaced)
            }
            _ => history::save_screenshot(&bytes, &text).map(Saved::New),
        })
        .await
        .context("History save task failed")
        .and_then(|result| result)
    };
    let copy = session.write().apply_result(bytes, text, saved);
    if copy {
        copy_text(session, Clipboard::set);
    }
    Ok(())
}

fn delete_entries(mut session: State<ScreenshotSession>, paths: Vec<String>) {
    if paths.is_empty() || session.peek().status != CaptureStatus::Idle {
        return;
    }
    session.write().status = CaptureStatus::Saving;
    spawn_global(async move {
        let result = tokio::task::spawn_blocking(move || history::delete_screenshots(&paths))
            .await
            .context("History deletion task failed")
            .and_then(|result| result);
        let mut state = session.write();
        state.status = CaptureStatus::Idle;
        match result {
            Ok((history, warning)) => {
                *state.history_mut() = history;
                state.history_error = None;
                state.error = None;
                if state.selected_path.as_ref().is_some_and(|path| {
                    !state
                        .history
                        .iter()
                        .any(|entry| &entry.screenshot_path == path)
                }) {
                    state.clear_result();
                    state.show_latest();
                }
                if warning.is_some() {
                    state.error = warning;
                }
            }
            Err(e) => state.error = Some(format!("Could not delete captures: {e:#}")),
        }
    });
}

pub async fn watch_theme(mut session: State<ScreenshotSession>) {
    if session.peek().settings.theme != crate::settings::Theme::System {
        return;
    }
    // winit has no preferred theme on X11. Keep portal I/O off the renderer.
    let (sender, mut changes) = tokio::sync::watch::channel(mundy::ColorScheme::NoPreference);
    let _subscription = mundy::Preferences::subscribe(mundy::Interest::ColorScheme, move |prefs| {
        let _ = sender.send(prefs.color_scheme);
    });
    while changes.changed().await.is_ok() {
        session.write().system_theme = *changes.borrow_and_update();
    }
}

pub fn handle(
    mut session: State<ScreenshotSession>,
    action: Action,
    renderer: &mut RendererContext<'_>,
) {
    // Other OpenOCR processes may have saved or deleted captures while the tray was idle.
    if action != Action::Quit
        && session.peek().window_id.is_none()
        && session.peek().overlays.is_empty()
    {
        session.write().reload_history(history::get_history());
    }
    match action {
        Action::Quit => renderer.exit(),
        _ if !session.peek().overlays.is_empty() => (),
        Action::History => {
            if session.peek().window_id.is_none() {
                session.write().show_latest();
            }
            show_workspace(session, renderer);
        }
        Action::Capture if session.peek().status == CaptureStatus::Idle => {
            let monitors = match capture::monitors(renderer.active_event_loop) {
                Ok(monitors) => monitors,
                Err(e) => {
                    session.write().error = Some(format!("Could not start screen capture: {e:#}"));
                    show_workspace(session, renderer);
                    return;
                }
            };
            if let Some(window) = session
                .peek()
                .window_id
                .and_then(|id| renderer.windows.get(&id))
            {
                window.window().set_visible(false);
            }
            for (monitor, screen) in monitors {
                let config = WindowConfig::new_app(Overlay {
                    session,
                    monitor,
                    screen: screen.clone(),
                })
                .with_title("OpenOCR · Select region")
                .with_transparency(true)
                .with_background(Color::TRANSPARENT)
                .with_decorations(false)
                .with_window_attributes(move |attributes, _| {
                    attributes
                        .with_inner_size(screen.size())
                        .with_fullscreen(Some(Fullscreen::Borderless(Some(screen))))
                })
                .with_on_close(move |mut renderer, _| {
                    cancel_selection(session, &mut renderer);
                    CloseDecision::KeepOpen
                });
                let id = renderer.launch_window(config);
                session.write().overlays.push(id);
            }
        }
        Action::Capture => (),
    }
}

fn start_capture(session: State<ScreenshotSession>) {
    drop(Platform::get().post_callback(move |renderer| handle(session, Action::Capture, renderer)));
}

fn close_overlays(mut session: State<ScreenshotSession>) {
    for id in session.write().overlays.drain(..) {
        Platform::get().close_window(id);
    }
}

fn cancel_selection(mut session: State<ScreenshotSession>, renderer: &mut RendererContext<'_>) {
    if session.peek().overlays.is_empty() {
        return;
    }
    session.write().cancel();
    if session.peek().window_id.is_some() {
        show_workspace(session, renderer);
    }
    close_overlays(session);
}

fn show_workspace(mut session: State<ScreenshotSession>, renderer: &mut RendererContext<'_>) {
    let id = session.peek().window_id;
    if let Some(app) = id.and_then(|id| renderer.windows.get(&id)) {
        let window = app.window();
        window.set_visible(true);
        window.set_minimized(false);
        window.focus_window();
    } else {
        let config = workspace::result_window(session).with_on_close(move |_, _| {
            if dismiss_workspace(session) {
                CloseDecision::Close
            } else {
                CloseDecision::KeepOpen
            }
        });
        let id = renderer.launch_window(config);
        session.write().window_id = Some(id);
    }
}

fn dismiss_workspace(mut session: State<ScreenshotSession>) -> bool {
    let mut state = session.write();
    if state.status == CaptureStatus::Saving {
        return false;
    }
    state.cancel();
    state.window_id = None;
    state.folded_history.take();
    state.clear_result();
    state.error = None;
    true
}

fn close_workspace(session: State<ScreenshotSession>) {
    if dismiss_workspace(session) {
        Platform::get().close_window(Platform::window_id());
    }
}

struct Overlay {
    session: State<ScreenshotSession>,
    monitor: xcap::Monitor,
    screen: MonitorHandle,
}

impl App for Overlay {
    fn render(&self) -> impl IntoElement {
        let mut session = self.session;
        let mut start = use_state(|| CursorPoint::new(0.0, 0.0));
        let mut end = use_state(|| CursorPoint::new(0.0, 0.0));
        let mut dragging = use_state(|| false);
        let root_size = *Platform::get().current_window().root_size.read();
        let idle = session.read().status == CaptureStatus::Idle;
        let monitor = self.monitor.clone();
        let screen = self.screen.clone();
        let width = (end.read().x - start.read().x).abs() as f32;
        let height = (end.read().y - start.read().y).abs() as f32;
        let x = start.read().x.min(end.read().x) as f32;
        let y = start.read().y.min(end.read().y) as f32;
        let shade = Color::from_af32rgb(0.28, 15, 19, 34);
        rect()
            .expanded()
            .cursor(CursorIcon::Crosshair)
            .on_global_key_down(move |e: Event<KeyboardEventData>| {
                if e.key == Key::Named(NamedKey::Escape) {
                    drop(
                        Platform::get()
                            .post_callback(move |renderer| cancel_selection(session, renderer)),
                    );
                }
            })
            .on_mouse_down(move |e: Event<MouseEventData>| {
                if e.button == Some(MouseButton::Left)
                    && session.peek().status == CaptureStatus::Idle
                {
                    start.set(e.global_location);
                    end.set(e.global_location);
                    dragging.set(true);
                }
            })
            .on_mouse_move(move |e: Event<MouseEventData>| {
                if *dragging.peek() {
                    end.set(e.global_location);
                }
            })
            .on_mouse_up(move |e: Event<MouseEventData>| {
                if e.button != Some(MouseButton::Left) || !*dragging.peek() {
                    return;
                }
                dragging.set(false);
                let start = *start.peek();
                let end = e.global_location;
                if (end.x - start.x).abs() < 10.0
                    || (end.y - start.y).abs() < 10.0
                    || session.peek().status != CaptureStatus::Idle
                {
                    return;
                }
                let monitor = monitor.clone();
                let screen = screen.clone();
                session.write().status = CaptureStatus::Capturing;
                session.write().task = Some(spawn_global(async move {
                    // Give every monitor a frame to remove the selection before capture.
                    tokio::time::sleep(Duration::from_millis(120)).await;
                    let result = capture::region(monitor, screen, start, end, root_size).await;
                    let _ = Platform::get()
                        .post_callback(move |renderer| {
                            if session.peek().overlays.is_empty() {
                                return;
                            }
                            show_workspace(session, renderer);
                            close_overlays(session);
                            match result {
                                Ok(png) => {
                                    session.write().capture_ready(png.into());
                                    retry(session);
                                }
                                Err(e) => session
                                    .write()
                                    .finish_capture(Err(e.context("Screen capture failed"))),
                            }
                        })
                        .await;
                }));
            })
            .maybe(idle && !*dragging.read(), |r| {
                r.background(shade).child(
                    rect()
                        .width(Size::Fill)
                        .position(Position::new_absolute().top(32.0).left(0.0))
                        .cross_align(Alignment::Center)
                        .child(
                            rect()
                                .horizontal()
                                .cross_align(Alignment::Center)
                                .spacing(16.0)
                                .padding(Gaps::new(12.0, 18.0, 12.0, 18.0))
                                .corner_radius(14.0)
                                .background((29, 35, 51))
                                .shadow(Shadow::new().y(6.0).blur(24.0).color(shade))
                                .child(
                                    label()
                                        .text("Drag to select a region")
                                        .font_size(15.0)
                                        .font_weight(FontWeight::SEMI_BOLD)
                                        .color(Color::WHITE),
                                )
                                .child(
                                    label()
                                        .text("Esc to cancel")
                                        .font_size(13.0)
                                        .color((202, 205, 226)),
                                ),
                        ),
                )
            })
            .maybe(idle && *dragging.read(), |mut r| {
                for (left, top, w, h) in [
                    (0., 0., root_size.width, y),
                    (
                        0.,
                        y + height,
                        root_size.width,
                        root_size.height - y - height,
                    ),
                    (0., y, x, height),
                    (x + width, y, root_size.width - x - width, height),
                ] {
                    r = r.child(
                        rect()
                            .position(Position::new_absolute().left(left).top(top))
                            .width(Size::px(w.max(0.)))
                            .height(Size::px(h.max(0.)))
                            .background(shade),
                    );
                }
                r.child(
                    rect()
                        .width(Size::px(width))
                        .height(Size::px(height))
                        .position(Position::new_absolute().top(y).left(x))
                        .border(Border::new().width(2.0).fill((130, 116, 255))),
                )
            })
    }
}

#[cfg(test)]
mod session_tests {
    use super::*;

    #[test]
    fn private_and_empty_results_never_write_or_copy_by_accident() {
        let mut session = ScreenshotSession::new(false, Ok(Vec::new()));
        session.settings.no_save = true;
        let bytes = Bytes::from_static(b"private");
        assert_eq!(session.destination(), Destination::Private);
        assert!(!session.apply_result(bytes.clone(), "one".into(), Ok(Saved::Private)));
        assert!(session.img_bytes.1.is_empty());
        assert!(session.can_retry());
        assert!(session.selected_path.is_none() && session.history.is_empty());
        session.settings.copy = true;
        assert!(!session.apply_result(bytes.clone(), "  ".into(), Ok(Saved::Private)));
        assert!(session.apply_result(bytes, "two".into(), Ok(Saved::Private)));
    }

    #[test]
    fn failed_recapture_keeps_private_text_but_retries_the_new_image() {
        let mut session = ScreenshotSession::new(false, Ok(vec![]));
        session.settings.no_save = true;
        session.apply_result(Bytes::from_static(b"A"), "first".into(), Ok(Saved::Private));
        session.copy_result = Some(Ok(()));
        session.status = CaptureStatus::Capturing;
        session.capture_ready(Bytes::from_static(b"B"));
        session.status = CaptureStatus::Reading;
        session.finish_capture(Err(anyhow::anyhow!("OCR request timed out")));

        assert_eq!(session.text, "first");
        assert!(session.copy_result.is_none());
        assert!(session.img_bytes.1.is_empty());
        assert!(session.can_retry());
        assert_eq!(session.unsaved.as_ref(), b"B");
        assert_eq!(session.destination(), Destination::Private);
        session.apply_result(session.unsaved.clone(), "second".into(), Ok(Saved::Private));
        assert_eq!(session.text, "second");
        assert!(session.history.is_empty());
    }

    #[test]
    fn reopening_history_replaces_a_stale_snapshot_and_reports_load_errors() {
        let mut session = ScreenshotSession::with_settings(Settings::default());
        session.reload_history(Ok(vec![history::ScreenshotData {
            screenshot_path: "gone.png".into(),
            created_at: 4,
            response: "written by a different process".into(),
        }]));
        session.show_latest();
        assert_eq!(session.text, "written by a different process");
        session.reload_history(Err(anyhow::anyhow!("bad index")));
        assert!(session.history.is_empty() && session.text.is_empty());
        assert!(session.selected_path.is_none());
        assert!(
            session
                .history_error
                .as_deref()
                .unwrap()
                .contains("bad index")
        );
        session.reload_history(Ok(vec![]));
        assert!(session.history_error.is_none());
    }

    #[test]
    fn retry_replaces_only_the_selected_response_and_errors_keep_the_old_text() {
        let entry = history::ScreenshotData {
            screenshot_path: "old.png".into(),
            created_at: 4,
            response: "before".into(),
        };
        let mut session = ScreenshotSession::new(false, Ok(vec![entry.clone()]));
        session.show_latest();
        assert_eq!(
            session.destination(),
            Destination::Replace("old.png".into())
        );
        session.status = CaptureStatus::Reading;
        session.finish_capture(Err(anyhow::anyhow!("Source image unavailable")));
        assert_eq!(session.text, "before");
        assert!(session.status == CaptureStatus::Idle);
        assert!(!session.error.unwrap().contains("server"));
        session.error = None;
        let updated = history::ScreenshotData {
            response: "after".into(),
            ..entry
        };
        session.apply_result(
            Bytes::new(),
            "after".into(),
            Ok(Saved::Replaced(vec![updated])),
        );
        assert_eq!(session.history.len(), 1);
        assert_eq!(session.history[0].response, "after");
        assert_eq!(session.selected_path.as_deref(), Some("old.png"));
        session.apply_result(
            Bytes::from_static(b"png"),
            "not saved".into(),
            Err(anyhow::anyhow!("disk full")),
        );
        assert!(session.can_retry());
        assert_eq!(
            session.destination(),
            Destination::Replace("old.png".into())
        );
        assert_eq!(session.history[0].response, "after");
        assert_eq!(session.text, "not saved");
        assert!(session.error.unwrap().contains("disk full"));
    }
}
