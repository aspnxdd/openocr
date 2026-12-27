use std::time::{SystemTime, UNIX_EPOCH};

use freya::icons::lucide;
use unicase::UniCase;

use super::*;

#[cfg(test)]
mod tests;

pub(super) fn result_window(session: State<ScreenshotSession>) -> WindowConfig {
    WindowConfig::new(move || ResultWindow { session })
        .with_title("OpenOCR · Workspace")
        .with_size(1180.0, 780.0)
        .with_min_size(760.0, 600.0)
        .with_background(LIGHT_COLORS.background)
}

fn workspace_theme(dark: bool) -> freya::prelude::Theme {
    let mut theme = if dark { dark_theme() } else { light_theme() };
    theme.colors = if dark {
        ColorsSheet {
            background: Color::from_rgb(19, 21, 30),
            surface_tertiary: Color::from_rgb(30, 33, 45),
            surface_secondary: Color::from_rgb(49, 50, 79),
            border: Color::from_rgb(54, 59, 76),
            text_primary: Color::from_rgb(238, 240, 249),
            text_secondary: Color::from_rgb(166, 174, 196),
            text_highlight: Color::from_rgb(185, 179, 255),
            error: Color::from_rgb(255, 155, 162),
            ..DARK_COLORS
        }
    } else {
        ColorsSheet {
            background: Color::from_rgb(245, 246, 251),
            surface_tertiary: Color::WHITE,
            surface_secondary: Color::from_rgb(237, 236, 255),
            border: Color::from_rgb(222, 225, 236),
            text_primary: Color::from_rgb(30, 35, 54),
            text_secondary: Color::from_rgb(93, 102, 127),
            text_highlight: Color::from_rgb(77, 65, 195),
            error: Color::from_rgb(177, 42, 63),
            ..LIGHT_COLORS
        }
    };
    let c = &mut theme.colors;
    c.primary = Color::from_rgb(91, 77, 214);
    c.tertiary = Color::from_rgb(75, 62, 187);
    c.border_focus = c.text_highlight;
    c.success = Color::from_rgb(22, 119, 88);
    theme
}

#[derive(PartialEq)]
struct ResultWindow {
    session: State<ScreenshotSession>,
}

enum Dialog {
    Zoom,
    Confirm { paths: Vec<String>, all: bool },
}

impl Component for ResultWindow {
    fn render(&self) -> impl IntoElement {
        let session = self.session;
        let state = session.read();
        let window = Platform::get().current_window();
        let dark = match state.settings.theme {
            crate::settings::Theme::System => state.system_theme.is_dark(),
            crate::settings::Theme::Light => false,
            crate::settings::Theme::Dark => true,
        };
        let mut theme = use_provide_theme(|| workspace_theme(dark));
        if (theme.peek().name == "dark") != dark {
            theme.set(workspace_theme(dark));
        }
        let c = &theme.read().colors;
        let compact = window.root_size.read().width < 1050.0;
        let mut query = use_state(String::new);
        let mut dialog = use_state(|| None::<Dialog>);
        let busy = state.status != CaptureStatus::Idle;
        // A tray capture can replace this result while zoom or confirmation is open.
        let result = (state.img_bytes.0, state.display_screenshot, busy);
        let mut previous = use_state(|| result);
        previous.set_if_modified_and_then(result, || dialog.set(None));
        let enabled = !busy && dialog.read().is_none();
        let has_image = state.display_screenshot && !state.img_bytes.1.is_empty();
        let can_delete = enabled && state.selected_path.is_some();
        let retry_label = if state.text_state == TextState::PreviousCapture {
            "Retry new image"
        } else {
            "Retry"
        };
        let status = if busy {
            "Processing…"
        } else if state.text_state == TextState::Saved {
            "Saved locally"
        } else if state.can_retry() || !state.text.is_empty() {
            "Not saved"
        } else {
            ""
        };
        let root = rect()
            .expanded()
            .horizontal()
            .content(Content::Flex)
            .background(c.background)
            .color(c.text_primary)
            .font_size(14.0)
            .on_global_key_down(move |e: Event<KeyboardEventData>| {
                if e.key != Key::Named(NamedKey::Escape) {
                    return;
                }
                if dialog.peek().is_some() {
                    dialog.set(None);
                } else if !query.peek().is_empty() {
                    query.set(String::new());
                } else {
                    close_workspace(session);
                }
            });

        if matches!(*dialog.read(), Some(Dialog::Zoom)) && has_image {
            return root.child(
                rect()
                    .expanded()
                    .content(Content::Flex)
                    .child(
                        panel_header(c, lucide::image(), "Source image · 100%").child(
                            action(lucide::x(), "Close", c.text_primary)
                                .on_press(move |_| dialog.set(None)),
                        ),
                    )
                    .child(
                        ScrollView::new()
                            .width(Size::Fill)
                            .height(Size::flex(1.0))
                            .drag_scrolling(true)
                            .child(
                                ImageViewer::new(state.img_bytes.clone())
                                    .asset_age(AssetAge::zero())
                                    .aspect_ratio(AspectRatio::Fit)
                                    .sampling_mode(SamplingMode::Trilinear)
                                    .a11y_alt("Full resolution screen capture"),
                            ),
                    ),
            );
        }

        let toolbar = row()
            .width(Size::Fill)
            .content(Content::Flex)
            .spacing(8.0)
            .child(
                rect()
                    .width(Size::flex(1.0))
                    .spacing(3.0)
                    .child(
                        label()
                            .text("Workspace")
                            .font_size(if compact { 18.0 } else { 22.0 })
                            .font_weight(FontWeight::BOLD),
                    )
                    .maybe_child(
                        (!status.is_empty())
                            .then(|| label().text(status).font_size(12.0).color(c.text_secondary)),
                    ),
            )
            .child(
                action(lucide::rotate_cw(), retry_label, c.text_primary)
                    .enabled(enabled && state.can_retry())
                    .on_press(move |_| retry(session)),
            )
            .child(
                action(
                    lucide::trash_2(),
                    "Delete",
                    if can_delete {
                        c.error
                    } else {
                        c.text_secondary
                    },
                )
                .enabled(can_delete)
                .on_press(move |_| {
                    if let Some(path) = session.peek().selected_path.clone() {
                        dialog.set(Some(Dialog::Confirm {
                            paths: vec![path],
                            all: false,
                        }));
                    }
                }),
            )
            .child(
                primary(lucide::plus(), "New capture", c, enabled)
                    .on_press(move |_| start_capture(session)),
            );

        let cards = rect()
            .width(Size::Fill)
            .height(Size::flex(1.0))
            .content(Content::Flex)
            .spacing(if compact { 12.0 } else { 18.0 })
            .maybe(!compact, |r| r.horizontal())
            .maybe_child(has_image.then(|| {
                panel(c)
                    .width(if compact { Size::Fill } else { Size::flex(0.9) })
                    .height(if compact { Size::flex(0.8) } else { Size::Fill })
                    .child(
                        panel_header(c, lucide::image(), "Source image").child(
                            action(lucide::zoom_in(), "Zoom", c.text_highlight)
                                .flat()
                                .enabled(enabled)
                                .on_press(move |_| dialog.set(Some(Dialog::Zoom))),
                        ),
                    )
                    .child(
                        rect()
                            .width(Size::Fill)
                            .height(Size::flex(1.0))
                            .padding(12.0)
                            .center()
                            .background(c.background)
                            .child(
                                ImageViewer::new(state.img_bytes.clone())
                                    .asset_age(AssetAge::zero())
                                    .width(Size::Fill)
                                    .height(Size::Fill)
                                    .image_cover(ImageCover::Center)
                                    .sampling_mode(SamplingMode::Trilinear)
                                    .a11y_alt("Selected screen capture"),
                            ),
                    )
            }))
            .child(text_panel(session, c, compact, has_image, enabled));

        let warnings = [
            state.history_error.as_deref(),
            state.error.as_deref(),
            matches!(state.copy_result, Some(Err(_))).then_some("Could not copy to the clipboard."),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ");
        root.child(library(session, query, dialog, theme, compact, enabled))
            .child(
                rect()
                    .width(Size::flex(1.0))
                    .height(Size::Fill)
                    .content(Content::Flex)
                    .padding(if compact { 16.0 } else { 28.0 })
                    .spacing(if compact { 14.0 } else { 22.0 })
                    .child(toolbar)
                    .maybe_child((!warnings.is_empty()).then(|| {
                        row()
                            .width(Size::Fill)
                            .content(Content::Flex)
                            .padding(10.0)
                            .corner_radius(10.0)
                            .background(c.surface_tertiary)
                            .border(Border::new().width(1.0).fill(c.error))
                            .child(icon(lucide::circle_alert(), c.error, 16.0))
                            .child(
                                ScrollView::new()
                                    .width(Size::flex(1.0))
                                    .height(Size::Inner)
                                    .max_height(Size::px(70.0))
                                    .child(
                                        label()
                                            .text(warnings)
                                            .width(Size::Fill)
                                            .font_size(13.0)
                                            .color(c.error),
                                    ),
                            )
                    }))
                    .child(cards),
            )
            .maybe_child(match dialog.read().as_ref() {
                Some(Dialog::Confirm { paths, all }) => {
                    Some(confirmation(session, dialog, c, *all, paths.len()))
                }
                _ => None,
            })
    }
}

fn library(
    mut session: State<ScreenshotSession>,
    mut query: State<String>,
    mut dialog: State<Option<Dialog>>,
    theme: State<freya::prelude::Theme>,
    compact: bool,
    enabled: bool,
) -> Rect {
    let c = &theme.read().colors;
    let state = session.read();
    let total = state.history.len();
    let filter = UniCase::new(query.read().trim()).to_folded_case();
    let matches = (!filter.is_empty()).then(|| {
        state
            .history
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                UniCase::new(&entry.response)
                    .to_folded_case()
                    .contains(&filter)
            })
            .map(|(index, _)| index)
            .collect::<Vec<_>>()
    });
    let len = matches.as_ref().map_or(total, Vec::len);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let search = row()
        .width(Size::Fill)
        .content(Content::Flex)
        .child(
            Input::new(query)
                .width(Size::flex(1.0))
                .height(Size::px(38.0))
                .placeholder("Search captures")
                .enabled(enabled)
                .corner_radius(9.0)
                .leading(icon(lucide::search(), c.text_secondary, 15.0)),
        )
        .maybe_child((!query.read().is_empty()).then(|| {
            Button::new()
                .flat()
                .compact()
                .enabled(enabled)
                .on_press(move |_| query.set(String::new()))
                .child(
                    label()
                        .text("Clear")
                        .font_size(12.0)
                        .color(c.text_highlight),
                )
        }));

    let list = VirtualScrollView::new_with_data(matches, move |item, indices| {
        let c = &theme.read().colors;
        let state = session.read();
        let index = indices
            .as_ref()
            .map_or(item.index, |indices| indices[item.index]);
        let Some(entry) = state.history.get(index) else {
            return rect().into();
        };
        let active = state.selected_path.as_ref() == Some(&entry.screenshot_path);
        let path = entry.screenshot_path.clone();
        let preview = entry
            .response
            .lines()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("Untitled capture")
            .trim()
            .to_string();
        let age = capture_age(entry.created_at, now);
        let enabled = state.status == CaptureStatus::Idle && dialog.read().is_none();
        let thumbnail = state.display_screenshot.then(|| {
            let muted = c.text_secondary;
            rect()
                .width(Size::px(48.0))
                .height(Size::px(56.0))
                .center()
                .corner_radius(7.0)
                .background(c.background)
                .overflow(Overflow::Clip)
                .child(
                    ImageViewer::new(ImageSource::Path(path.clone().into()))
                        .width(Size::px(46.0))
                        .height(Size::px(54.0))
                        .image_cover(ImageCover::Center)
                        .sampling_mode(SamplingMode::Trilinear)
                        .a11y_alt("Capture thumbnail")
                        .error_renderer(move |_| icon(lucide::image_off(), muted, 18.0).into()),
                )
        });
        Button::new()
            .key(path.clone())
            .width(Size::Fill)
            .height(Size::px(item.size))
            .enabled(enabled)
            .padding(10.0)
            .corner_radius(12.0)
            .background(if active {
                c.surface_secondary
            } else {
                c.surface_tertiary
            })
            .border_fill(if active {
                c.border_focus
            } else {
                Color::TRANSPARENT
            })
            .hover_background(c.surface_secondary)
            .on_press(move |_| {
                let mut state = session.write();
                if state.status == CaptureStatus::Idle
                    && dialog.peek().is_none()
                    && let Some(entry) = state
                        .history
                        .get(index)
                        .filter(|entry| entry.screenshot_path == path)
                        .cloned()
                {
                    state.show_history(&entry);
                }
            })
            .child(
                row()
                    .width(Size::Fill)
                    .content(Content::Flex)
                    .spacing(10.0)
                    .maybe_child(thumbnail)
                    .child(
                        rect()
                            .width(Size::flex(1.0))
                            .spacing(7.0)
                            .child(
                                label()
                                    .text(preview)
                                    .font_size(13.0)
                                    .font_weight(FontWeight::MEDIUM)
                                    .max_lines(2)
                                    .text_overflow(TextOverflow::Ellipsis)
                                    .color(if active {
                                        c.text_highlight
                                    } else {
                                        c.text_primary
                                    }),
                            )
                            .child(label().text(age).font_size(11.0).color(c.text_secondary)),
                    ),
            )
            .into()
    })
    .key(filter)
    .length(len)
    .item_size(98.0)
    .width(Size::Fill)
    .height(Size::flex(1.0));

    rect()
        .width(Size::px(if compact { 224.0 } else { 272.0 }))
        .height(Size::Fill)
        .content(Content::Flex)
        .padding(if compact { 14.0 } else { 20.0 })
        .spacing(16.0)
        .background(c.surface_tertiary)
        .border(Border::new().width(1.0).fill(c.border))
        .child(
            row()
                .spacing(10.0)
                .child(
                    rect()
                        .padding(8.0)
                        .corner_radius(11.0)
                        .background(c.primary)
                        .child(icon(lucide::scan_text(), Color::WHITE, 22.0)),
                )
                .child(
                    label()
                        .text("OpenOCR")
                        .font_size(20.0)
                        .font_weight(FontWeight::BOLD),
                ),
        )
        .child(search)
        .child(
            row()
                .width(Size::Fill)
                .content(Content::Flex)
                .child(
                    label()
                        .text("Library")
                        .font_size(15.0)
                        .font_weight(FontWeight::SEMI_BOLD)
                        .width(Size::flex(1.0)),
                )
                .child(
                    rect()
                        .padding(Gaps::new(4.0, 8.0, 4.0, 8.0))
                        .corner_radius(8.0)
                        .background(c.surface_secondary)
                        .child(
                            label()
                                .text(if len == total {
                                    len.to_string()
                                } else {
                                    format!("{len} of {total}")
                                })
                                .font_size(11.0)
                                .font_weight(FontWeight::SEMI_BOLD)
                                .color(c.text_highlight),
                        ),
                ),
        )
        .maybe_child((len == 0).then(|| {
            label()
                .text(if total == 0 {
                    "No captures yet."
                } else {
                    "No matching captures."
                })
                .font_size(13.0)
                .color(c.text_secondary)
        }))
        .child(list)
        .child(
            action(lucide::trash_2(), "Clear library", c.text_secondary)
                .flat()
                .width(Size::Fill)
                .enabled(enabled && total > 0)
                .on_press(move |_| {
                    let paths = session
                        .peek()
                        .history
                        .iter()
                        .map(|e| e.screenshot_path.clone())
                        .collect();
                    dialog.set(Some(Dialog::Confirm { paths, all: true }));
                }),
        )
}

fn text_panel(
    session: State<ScreenshotSession>,
    c: &ColorsSheet,
    compact: bool,
    has_image: bool,
    enabled: bool,
) -> Rect {
    let state = session.read();
    let id = state.img_bytes.0;
    let copied = state.copy_result == Some(Ok(()));
    let empty = state.text.is_empty();
    let title = if state.text_state == TextState::PreviousCapture {
        "Text from previous capture"
    } else {
        "Extracted text"
    };
    let words = state.text.split_whitespace().count();
    let characters = state.text.chars().count();
    let text = if !empty {
        state.text.clone()
    } else if state.status == CaptureStatus::Reading {
        "Reading capture…".to_string()
    } else if state.status != CaptureStatus::Idle {
        "Processing capture…".to_string()
    } else if state.history.is_empty() && !has_image && !state.can_retry() {
        "No saved captures. Select New capture to start.".to_string()
    } else if state.error.is_some() {
        "No result available.".to_string()
    } else {
        "No text found. Try selecting a clearer region.".to_string()
    };
    let copy_enabled = enabled && !state.text.trim().is_empty();
    let copy = if copied {
        primary(lucide::check(), "Copied!", c, copy_enabled)
            .background(c.success)
            .hover_background(c.success)
    } else {
        primary(lucide::copy(), "Copy text", c, copy_enabled)
    };
    panel(c)
        .width(if compact || !has_image {
            Size::Fill
        } else {
            Size::flex(1.3)
        })
        .height(if compact { Size::flex(1.0) } else { Size::Fill })
        .child(
            panel_header(c, lucide::file_text(), title)
                .child(copy.on_press(move |_| copy_text(session, Clipboard::set))),
        )
        .child(
            ScrollView::new()
                .key(id)
                .height(Size::flex(1.0))
                .width(Size::Fill)
                .child(
                    rect()
                        .width(Size::Fill)
                        .padding(if compact { 16.0 } else { 22.0 })
                        .child(
                            SelectableText::new()
                                .key(id)
                                .width(Size::Fill)
                                .font_size(15.0)
                                .line_height(1.6)
                                .color(if empty {
                                    c.text_secondary
                                } else {
                                    c.text_primary
                                })
                                .span(text),
                        ),
                ),
        )
        .child(
            row()
                .width(Size::Fill)
                .padding(Gaps::new(11.0, 18.0, 11.0, 18.0))
                .border(Border::new().width(1.0).fill(c.border))
                .color(c.text_secondary)
                .font_size(12.0)
                .child(label().text(format!("{words} words")))
                .child(label().text("·"))
                .child(label().text(format!("{characters} characters"))),
        )
}

fn confirmation(
    session: State<ScreenshotSession>,
    mut dialog: State<Option<Dialog>>,
    c: &ColorsSheet,
    all: bool,
    count: usize,
) -> Rect {
    let capture_id = session.read().img_bytes.0;
    let title = if !all {
        "Delete this capture?".to_string()
    } else if count == 1 {
        "Clear the library?".to_string()
    } else {
        format!("Clear all {count} captures?")
    };
    let warning = if all {
        "All saved text and images will be removed. This cannot be undone."
    } else {
        "The saved text and image will be removed. This cannot be undone."
    };
    rect()
        .position(Position::new_global().left(0.0).top(0.0))
        .layer(Layer::Overlay)
        .width(Size::window_percent(100.0))
        .height(Size::window_percent(100.0))
        .center()
        .background(Color::from_af32rgb(0.44, 13, 16, 29))
        .child(
            panel(c)
                .a11y_role(AccessibilityRole::Dialog)
                .width(Size::px(390.0))
                .padding(24.0)
                .spacing(16.0)
                .child(
                    label()
                        .text(title)
                        .font_size(18.0)
                        .font_weight(FontWeight::BOLD),
                )
                .child(
                    label()
                        .text(warning)
                        .width(Size::Fill)
                        .color(c.text_secondary)
                        .line_height(1.45),
                )
                .child(
                    row()
                        .width(Size::Fill)
                        .main_align(Alignment::End)
                        .child(
                            Button::new()
                                .child("Cancel")
                                .on_press(move |_| dialog.set(None)),
                        )
                        .child(
                            Button::new()
                                .filled()
                                .background(Color::from_rgb(183, 41, 63))
                                .hover_background(Color::from_rgb(153, 33, 51))
                                .enabled(session.read().status == CaptureStatus::Idle)
                                .child(if all { "Clear all" } else { "Delete capture" })
                                .on_press(move |_| {
                                    let pending = dialog.write().take();
                                    if let Some(Dialog::Confirm { paths, .. }) = pending
                                        && session.peek().status == CaptureStatus::Idle
                                        && session.peek().img_bytes.0 == capture_id
                                    {
                                        delete_entries(session, paths);
                                    }
                                }),
                        ),
                ),
        )
}

fn primary(bytes: Bytes, text: &'static str, c: &ColorsSheet, enabled: bool) -> Button {
    if enabled {
        action(bytes, text, Color::WHITE).filled()
    } else {
        action(bytes, text, c.text_secondary).enabled(false)
    }
}

fn action(bytes: Bytes, text: &'static str, color: Color) -> Button {
    Button::new()
        .padding(Gaps::new(9.0, 12.0, 9.0, 12.0))
        .corner_radius(9.0)
        .child(
            row().child(icon(bytes, color, 15.0)).child(
                label()
                    .text(text)
                    .font_size(13.0)
                    .font_weight(FontWeight::SEMI_BOLD)
                    .color(color),
            ),
        )
}

fn icon(bytes: Bytes, color: Color, size: f32) -> SvgViewer {
    SvgViewer::new(bytes)
        .color(color)
        .width(Size::px(size))
        .height(Size::px(size))
}

fn row() -> Rect {
    rect()
        .horizontal()
        .cross_align(Alignment::Center)
        .spacing(7.0)
}

fn panel(c: &ColorsSheet) -> Rect {
    rect()
        .content(Content::Flex)
        .background(c.surface_tertiary)
        .corner_radius(14.0)
        .border(Border::new().width(1.0).fill(c.border))
        .overflow(Overflow::Clip)
        .shadow(
            Shadow::new()
                .y(3.0)
                .blur(12.0)
                .color(Color::from_af32rgb(0.035, 29, 35, 51)),
        )
}

fn panel_header(c: &ColorsSheet, bytes: Bytes, title: &'static str) -> Rect {
    row()
        .width(Size::Fill)
        .height(Size::px(58.0))
        .padding(Gaps::new(10.0, 16.0, 10.0, 16.0))
        .content(Content::Flex)
        .background(c.surface_tertiary)
        .child(icon(bytes, c.text_highlight, 17.0))
        .child(
            label()
                .text(title)
                .width(Size::flex(1.0))
                .font_size(14.0)
                .font_weight(FontWeight::SEMI_BOLD),
        )
}

fn capture_age(created_at: u64, now: u64) -> String {
    match now.saturating_sub(created_at) {
        0..60 => "Just now".to_string(),
        seconds @ 60..3600 => format!("{} min ago", seconds / 60),
        seconds @ 3600..86400 => format!("{} hr ago", seconds / 3600),
        seconds => format!("{} d ago", seconds / 86400),
    }
}
