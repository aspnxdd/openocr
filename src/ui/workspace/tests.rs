use std::time::Duration;

use freya::elements::{image::ImageElement, label::LabelElement, paragraph::ParagraphElement};
use freya_testing::{TestingNode, TestingRunner};

use super::*;

const FIRST: &str = "let mut should_capture: State<bool> = use_state(|| false);";
const SECOND: &str = "A second capture, ready to copy.";

fn workspace() -> impl IntoElement {
    ResultWindow {
        session: use_consume::<State<ScreenshotSession>>(),
    }
}

fn fixture_session(display_screenshot: bool) -> ScreenshotSession {
    let history = vec![
        history::ScreenshotData {
            screenshot_path: concat!(env!("CARGO_MANIFEST_DIR"), "/./demo.png").to_string(),
            created_at: 1_800_000_000,
            response: FIRST.to_string(),
        },
        history::ScreenshotData {
            screenshot_path: concat!(env!("CARGO_MANIFEST_DIR"), "/demo.png").to_string(),
            created_at: 1_799_999_000,
            response: SECOND.to_string(),
        },
    ];
    let mut session = ScreenshotSession::new(display_screenshot, Ok(history));
    session.show_latest();
    session
}

fn launch(
    session: ScreenshotSession,
    width: f32,
    height: f32,
) -> (TestingRunner, State<ScreenshotSession>) {
    let (mut runner, session) = TestingRunner::new(
        workspace,
        (width, height).into(),
        |r| r.provide_root_context(|| State::create(session)),
        1.0,
    );
    runner.sync_and_update();
    (runner, session)
}

fn label_node(runner: &TestingRunner, text: &str) -> Option<TestingNode> {
    runner.find(|node, element| {
        (element as &dyn std::any::Any)
            .downcast_ref::<LabelElement>()
            .filter(|label| label.text == text)
            .map(|_| node)
    })
}

fn find_label(runner: &TestingRunner, text: &str) -> TestingNode {
    label_node(runner, text).unwrap_or_else(|| panic!("Missing label: {text}"))
}

fn paragraph_starting_with(runner: &TestingRunner, text: &str) -> TestingNode {
    runner
        .find(|node, element| {
            (element as &dyn std::any::Any)
                .downcast_ref::<ParagraphElement>()
                .filter(|paragraph| {
                    paragraph
                        .spans
                        .iter()
                        .any(|span| span.text.starts_with(text))
                })
                .map(|_| node)
        })
        .unwrap_or_else(|| panic!("Missing paragraph: {text}"))
}

fn images(runner: &TestingRunner) -> Vec<TestingNode> {
    // Freya renders SVG icons as ImageElements too. Only count the original PNG payloads.
    runner.find_many(|node, element| {
        (element as &dyn std::any::Any)
            .downcast_ref::<ImageElement>()
            .filter(|image| image.image_handle.bytes.starts_with(b"\x89PNG"))
            .map(|_| node)
    })
}

fn click(runner: &mut TestingRunner, text: &str) {
    let point = find_label(runner, text).layout().area.center();
    runner.click_cursor((point.x as f64, point.y as f64));
}

fn search(runner: &mut TestingRunner, text: &str) {
    let point = paragraph_starting_with(runner, "Search")
        .layout()
        .area
        .center();
    runner.click_cursor((point.x as f64, point.y as f64));
    runner.write_text(text);
}

#[test]
fn workspace_layout_and_history_work_at_both_sizes() {
    for (width, height, display_screenshot, name) in [
        (1180.0, 780.0, true, "wide"),
        (760.0, 600.0, true, "compact"),
        (760.0, 600.0, false, "text-only"),
    ] {
        let (mut runner, mut session) = launch(fixture_session(display_screenshot), width, height);
        runner.poll_n(Duration::from_millis(30), 10);
        for text in [
            "Workspace",
            "New capture",
            "Retry",
            "Delete",
            "Clear library",
            "Extracted text",
            "Copy text",
            "7 words",
            "58 characters",
        ] {
            let area = find_label(&runner, text).layout().area;
            assert!(
                area.width() > 0.0 && area.min_x() >= 0.0 && area.max_x() <= width,
                "{name}: {text} overflows horizontally: {area:?}"
            );
            assert!(
                area.height() > 0.0 && area.min_y() >= 0.0 && area.max_y() <= height,
                "{name}: {text} overflows vertically: {area:?}"
            );
        }
        assert_eq!(
            images(&runner).len(),
            if display_screenshot { 3 } else { 0 },
            "{name}: source and thumbnails"
        );
        assert_eq!(label_node(&runner, "Zoom").is_some(), display_screenshot);
        runner.render_to_file(format!("target/workspace-{name}.png"));
        click(&mut runner, SECOND);
        assert_eq!(session.peek().text, SECOND);
        assert_eq!(session.peek().img_bytes.1.is_empty(), !display_screenshot);

        session.write().history_mut()[0].screenshot_path = "/missing/openocr-test.png".to_string();
        runner.sync_and_update();
        click(&mut runner, FIRST);
        assert_eq!(session.peek().text, FIRST);
        assert!(session.peek().img_bytes.1.is_empty());
        assert_eq!(
            session.peek().selected_path.as_deref(),
            Some("/missing/openocr-test.png")
        );
        if display_screenshot {
            assert!(
                session
                    .peek()
                    .error
                    .as_ref()
                    .is_some_and(|e| e.starts_with("Source image unavailable:"))
            );
            let area = paragraph_starting_with(&runner, FIRST).layout().area;
            assert!(
                area.min_y() >= 0.0
                    && area.max_y() <= find_label(&runner, "7 words").layout().area.min_y(),
                "{name}: warning clipped the saved text: {area:?}"
            );
            runner.render_to_file(format!("target/workspace-{name}-error.png"));
        } else {
            assert!(session.peek().error.is_none());
            assert!(images(&runner).is_empty());
        }
        session.write().text.clear();
        runner.sync_and_update();
        assert!(find_label(&runner, "0 words").layout().area.width() > 0.0);
    }
}

#[test]
fn hidden_source_never_renders_cached_bytes_or_history_thumbnails() {
    let mut session = fixture_session(true);
    session.display_screenshot = false;
    let (mut runner, _) = launch(session, 760.0, 600.0);
    runner.poll_n(Duration::from_millis(30), 10);
    assert!(images(&runner).is_empty());
    assert!(label_node(&runner, "Source image").is_none());
    paragraph_starting_with(&runner, FIRST);
}

#[test]
fn search_cache_tracks_saved_rows() {
    let mut session = fixture_session(false);
    assert_eq!(session.search_history("  "), (String::new(), None));
    assert!(session.folded_history.get().is_none());
    assert_eq!(
        session.search_history(" SECOND "),
        ("second".into(), Some(vec![1]))
    );
    assert!(session.folded_history.get().is_some());

    let new = history::ScreenshotData {
        screenshot_path: "new.png".into(),
        created_at: 1_800_000_001,
        response: "new".into(),
    };
    session.apply_result(Bytes::new(), "new".into(), Ok(Saved::New(new)));
    assert_eq!(session.search_history("second").1, Some(vec![2]));

    let original = session.history.clone();
    session.show_history(&original[2]);
    let mut updated = original.clone();
    updated[2].response = "revised".into();
    session.apply_result(Bytes::new(), "revised".into(), Ok(Saved::Replaced(updated)));
    assert_eq!(session.search_history("second").1, Some(vec![]));
    assert_eq!(session.search_history("revised").1, Some(vec![2]));
    session.reload_history(Ok(original));
    assert_eq!(session.search_history("second").1, Some(vec![2]));
}

#[test]
fn search_cache_after_removal() {
    let mut session = fixture_session(false);
    assert_eq!(session.search_history("second").1, Some(vec![1]));
    let survivor = session.history[1].clone();
    *session.history_mut() = vec![survivor.clone()];
    assert_eq!(session.search_history("second").1, Some(vec![0]));
    *session.history_mut() = vec![];
    assert_eq!(session.search_history("second").1, Some(vec![]));

    session.reload_history(Ok(vec![survivor]));
    assert_eq!(session.search_history("second").1, Some(vec![0]));
    session.reload_history(Err(anyhow::anyhow!("bad index")));
    assert_eq!(session.search_history("second").1, Some(vec![]));
    assert!(session.history_error.unwrap().contains("bad index"));
}

#[test]
fn search_cache_excludes_unsaved_text() {
    let mut session = fixture_session(false);
    assert_eq!(session.search_history("second").1, Some(vec![1]));
    for saved in [Ok(Saved::Private), Err(anyhow::anyhow!("disk full"))] {
        session.apply_result(Bytes::new(), "private".into(), saved);
        assert!(session.folded_history.get().is_some());
        assert_eq!(session.search_history("second").1, Some(vec![1]));
        assert_eq!(session.search_history("private").1, Some(vec![]));
    }

    let (_runner, mut session) = launch(session, 760.0, 600.0);
    session.write().status = CaptureStatus::Saving;
    assert!(!dismiss_workspace(session));
    assert!(session.peek().folded_history.get().is_some());
    session.write().status = CaptureStatus::Idle;
    assert!(dismiss_workspace(session));
    assert!(session.peek().folded_history.get().is_none());
}

#[test]
fn search_matches_full_unicode_text_and_selects_the_filtered_row() {
    let mut session = fixture_session(false);
    session.history_mut()[0].response = format!("{FIRST}\nSTRAẞE");
    session.history_mut()[1].response = format!("{SECOND}\nCAFÉ résumé · Straße");
    session.show_latest();
    let (mut runner, session) = launch(session, 760.0, 600.0);
    search(&mut runner, " café RÉSUMÉ · STRASS");
    let folded = session.peek().folded_history.get().unwrap().as_ptr();
    runner.write_text("E ");
    runner.sync_and_update();
    assert_eq!(
        session.peek().folded_history.get().unwrap().as_ptr(),
        folded
    );
    assert!(label_node(&runner, FIRST).is_none());
    assert_eq!(
        session.peek().text,
        format!("{FIRST}\nSTRAẞE"),
        "Filtering must not change the selection"
    );
    click(&mut runner, SECOND);
    assert_eq!(
        session.peek().text,
        format!("{SECOND}\nCAFÉ résumé · Straße")
    );
    runner.render_to_file("target/workspace-search.png");
    click(&mut runner, "Clear");
    // The keyed virtual list measures its new viewport on the next layout pass.
    runner.sync_and_update();
    assert!(
        label_node(&runner, FIRST).is_some(),
        "Clear must restore all captures"
    );
    find_label(&runner, SECOND);
    search(&mut runner, "straße");
    runner.sync_and_update();
    assert!(
        label_node(&runner, FIRST).is_some(),
        "straße must match STRAẞE"
    );
    find_label(&runner, SECOND);
    click(&mut runner, "Clear");
    search(&mut runner, "absent");
    find_label(&runner, "No matching captures.");
    assert!(label_node(&runner, SECOND).is_none());
    runner.press_key(Key::Named(NamedKey::Escape));
    runner.sync_and_update();
    assert!(
        label_node(&runner, FIRST).is_some(),
        "Escape must restore all captures"
    );
    find_label(&runner, SECOND);
}

#[test]
fn delete_and_clear_require_confirmation_even_when_filtered() {
    let (mut runner, session) = launch(fixture_session(false), 760.0, 600.0);
    search(&mut runner, "second");
    click(&mut runner, "Delete");
    find_label(&runner, "Delete this capture?");
    click(&mut runner, "Cancel");
    assert_eq!(session.peek().text, FIRST);
    click(&mut runner, "Clear library");
    find_label(&runner, "Clear all 2 captures?");
    runner.render_to_file("target/workspace-confirm.png");
    runner.press_key(Key::Named(NamedKey::Escape));
    assert!(label_node(&runner, "Cancel").is_none());
    assert!(
        label_node(&runner, FIRST).is_none(),
        "Escape must dismiss the dialog before clearing search"
    );
    assert_eq!(session.peek().history.len(), 2);
    find_label(&runner, SECOND);
}

#[test]
fn replacing_images_does_not_accumulate_full_resolution_assets() {
    let (mut runner, mut session) = launch(fixture_session(true), 760.0, 600.0);
    let cache = runner.run_in(AssetCacher::get);
    let entry = session.peek().history[0].clone();
    let mut replace = |zoom| {
        if zoom {
            click(&mut runner, "Zoom");
        }
        session.write().show_history(&entry);
        runner.sync_and_update();
        // Image decoding is shared across tests. Wait for the source and both thumbnails.
        let deadline = Instant::now() + Duration::from_secs(5);
        while images(&runner).len() != 3 {
            assert!(
                Instant::now() < deadline,
                "Timed out loading workspace images"
            );
            runner.poll_n(Duration::from_millis(5), 1);
        }
        // Freya queues cleanup when the old viewer drops.
        runner.poll_n(Duration::from_millis(5), 3);
        cache.size()
    };
    for zoom in [false, true] {
        let count = replace(zoom);
        assert_eq!(replace(zoom), count, "zoom: {zoom}");
    }
}

#[test]
fn zoom_shows_full_resolution_and_scrolls_in_both_directions() {
    let (mut runner, _) = launch(fixture_session(true), 760.0, 600.0);
    click(&mut runner, "Zoom");
    runner.poll_n(Duration::from_millis(30), 10);
    let original = images(&runner)
        .into_iter()
        .find(|image| image.layout().area.width() == 1180.0)
        .expect("Zoom must show the original 1180px image");
    assert_eq!(original.layout().area.height(), 780.0);
    let start = original.layout().area;
    runner.scroll((400.0, 300.0), (-150.0, -100.0));
    let scrolled = original.layout().area;
    assert!(scrolled.min_x() < start.min_x() && scrolled.min_y() < start.min_y());
    runner.render_to_file("target/workspace-zoom.png");
    runner.press_key(Key::Named(NamedKey::Escape));
    find_label(&runner, "Zoom");
    paragraph_starting_with(&runner, FIRST);
}

#[test]
fn reading_does_not_report_an_empty_result_before_ocr_finishes() {
    let mut session = fixture_session(false);
    session.text.clear();
    session.status = CaptureStatus::Reading;
    let (mut runner, mut session) = launch(session, 760.0, 600.0);
    paragraph_starting_with(&runner, "Reading");
    runner.render_to_file("target/workspace-reading.png");
    session
        .write()
        .finish_capture(Err(anyhow::anyhow!("OCR request timed out")));
    runner.sync_and_update();
    paragraph_starting_with(&runner, "No result available");
}

#[test]
fn failed_recapture_labels_previous_text_until_selecting_another_capture() {
    let mut session = fixture_session(false);
    let second_path = session.history[1].screenshot_path.clone();
    session.capture_ready(Bytes::from_static(b"new image"));
    session.status = CaptureStatus::Reading;
    session.finish_capture(Err(anyhow::anyhow!("OCR request timed out")));
    let (mut runner, session) = launch(session, 760.0, 600.0);
    find_label(&runner, "Text from previous capture");
    paragraph_starting_with(&runner, FIRST);
    runner.render_to_file("target/workspace-failed-recapture.png");
    // Exercise the copy action without touching the desktop clipboard.
    GlobalContexts::get().insert_context(Clipboard::create(None));
    click(&mut runner, "Copy text");
    find_label(
        &runner,
        "OCR request timed out Could not copy to the clipboard.",
    );
    find_label(&runner, "Retry new image");
    assert_eq!(session.peek().destination(), Destination::New);
    click(&mut runner, SECOND);
    paragraph_starting_with(&runner, SECOND);
    find_label(&runner, "Extracted text");
    find_label(&runner, "Retry");
    assert!(session.peek().unsaved.is_empty());
    assert_eq!(
        session.peek().destination(),
        Destination::Replace(second_path)
    );
}

#[test]
fn successful_copy_clears_only_the_clipboard_warning() {
    let mut session = fixture_session(false);
    session.error = Some("History could not be saved.".into());
    let (mut runner, session) = launch(session, 760.0, 600.0);
    GlobalContexts::get().insert_context(Clipboard::create(None));
    click(&mut runner, "Copy text");
    find_label(
        &runner,
        "History could not be saved. Could not copy to the clipboard.",
    );
    copy_text(session, |text| {
        assert_eq!(text, FIRST);
        Ok(())
    });
    runner.sync_and_update();
    find_label(&runner, "Copied!");
    find_label(&runner, "History could not be saved.");
}

#[test]
fn private_ocr_and_retry_preserve_history_warning_until_reload() {
    let mut session = ScreenshotSession::new(false, Err(anyhow::anyhow!("bad index")));
    session.settings.no_save = true;
    let bytes = Bytes::from_static(b"private");
    session.capture_ready(bytes.clone());
    let (mut runner, mut session) = launch(session, 760.0, 600.0);
    let warning = "Could not load capture history: bad index";
    for result in [FIRST, SECOND] {
        runner.run_in(|| {
            retry(session);
            assert!(session.peek().status == CaptureStatus::Reading);
            // Cancel the scheduled request before polling it and supply a private result.
            session.write().cancel();
        });
        session
            .write()
            .apply_result(bytes.clone(), result.into(), Ok(Saved::Private));
        runner.sync_and_update();
        paragraph_starting_with(&runner, result);
        find_label(&runner, warning);
    }
    session.write().reload_history(Ok(vec![]));
    runner.sync_and_update();
    assert!(label_node(&runner, warning).is_none());
}

#[test]
fn failed_history_update_shows_not_saved_and_keeps_retry_in_place() {
    let mut session = fixture_session(false);
    let path = session.history[0].screenshot_path.clone();
    session.apply_result(
        Bytes::from_static(b"png"),
        "updated".into(),
        Err(anyhow::anyhow!("disk full")),
    );
    let (mut runner, session) = launch(session, 760.0, 600.0);
    paragraph_starting_with(&runner, "updated");
    find_label(&runner, "Not saved");
    assert_eq!(session.peek().destination(), Destination::Replace(path));
    click(&mut runner, SECOND);
    find_label(&runner, "Saved locally");
    assert!(dismiss_workspace(session));
    assert!(!session.peek().can_retry());
    assert!(session.peek().text.is_empty());
}

#[test]
fn replacement_from_tray_dismisses_zoom_and_pending_deletions() {
    for (action, show_source) in [
        ("Zoom", true),
        ("Zoom", false),
        ("Delete", false),
        ("Clear library", true),
    ] {
        let (mut runner, mut session) = launch(fixture_session(true), 760.0, 600.0);
        click(&mut runner, action);
        find_label(&runner, if action == "Zoom" { "Close" } else { "Cancel" });
        let next = session.peek().history[1].clone();
        session.write().display_screenshot = show_source;
        session.write().show_history(&next);
        runner.sync_and_update();
        assert!(label_node(&runner, "Cancel").is_none());
        assert!(label_node(&runner, "Close").is_none());
        paragraph_starting_with(&runner, SECOND);
        click(&mut runner, "Delete");
        find_label(&runner, "Delete this capture?");
        click(&mut runner, "Cancel");
    }
}

fn brightness(runner: &mut TestingRunner) -> u8 {
    image::load_from_memory(runner.render().as_bytes())
        .unwrap()
        .to_luma8()
        .get_pixel(2, 2)[0]
}

#[test]
fn system_theme_tracks_portal_updates_without_overriding_explicit_choices() {
    use crate::settings::Theme;
    use mundy::ColorScheme;

    let (mut runner, mut session) = launch(fixture_session(false), 760.0, 600.0);
    assert!(brightness(&mut runner) > 200);
    for (theme, system, dark) in [
        (Theme::System, ColorScheme::Dark, true),
        (Theme::System, ColorScheme::Light, false),
        (Theme::System, ColorScheme::Dark, true),
        (Theme::System, ColorScheme::NoPreference, false),
        (Theme::Light, ColorScheme::Dark, false),
        (Theme::Dark, ColorScheme::Light, true),
    ] {
        session.write().settings.theme = theme;
        session.write().system_theme = system;
        runner.sync_and_update();
        assert_eq!(brightness(&mut runner) < 80, dark, "{theme:?}, {system:?}");
    }
}

#[test]
fn compact_dark_mode_shows_feedback_and_blocks_actions_when_busy() {
    let mut session = fixture_session(true);
    session.settings.theme = crate::settings::Theme::Dark;
    session.copy_result = Some(Ok(()));
    let (mut runner, mut session) = launch(session, 760.0, 600.0);
    runner.poll_n(Duration::from_millis(30), 10);
    find_label(&runner, "Copied!");
    runner.render_to_file("target/workspace-dark.png");
    assert!(brightness(&mut runner) < 80);
    session.write().settings.theme = crate::settings::Theme::Light;
    session.write().copy_result = None;
    session.write().status = CaptureStatus::Reading;
    session.write().error = Some("Could not copy text".to_string());
    runner.sync_and_update();
    assert!(brightness(&mut runner) > 200);
    find_label(&runner, "Copy text");
    find_label(&runner, "Could not copy text");
    click(&mut runner, SECOND);
    click(&mut runner, "Delete");
    assert_eq!(session.peek().text, FIRST);
    assert!(label_node(&runner, "Cancel").is_none());
}

#[test]
fn long_history_keeps_rows_aligned_while_scrolling() {
    let mut session = fixture_session(false);
    *session.history_mut() = (0..30)
        .map(|index| history::ScreenshotData {
            screenshot_path: format!(
                "{}/{}demo.png",
                env!("CARGO_MANIFEST_DIR"),
                "./".repeat(index)
            ),
            created_at: 1_800_000_000,
            response: format!("Capture {index}"),
        })
        .collect();
    let (mut runner, session) = launch(session, 760.0, 600.0);
    for scroll in [0.0, -140.0, -10_000.0] {
        runner.scroll((100.0, 250.0), (0.0, scroll));
        let rows = runner.find_many(|node, element| {
            (element as &dyn std::any::Any)
                .downcast_ref::<LabelElement>()
                .filter(|label| label.text.starts_with("Capture "))
                .map(|_| node.layout().area)
        });
        assert!(rows.len() > 1);
        for pair in rows.windows(2) {
            assert!((pair[1].min_y() - pair[0].min_y() - 98.0).abs() < 0.1);
        }
    }
    click(&mut runner, "Capture 29");
    assert_eq!(session.peek().text, "Capture 29");
}

#[test]
fn history_launch_selects_newest_even_without_source_image() {
    let mut history = fixture_session(true).history;
    history[0].screenshot_path = "/missing/openocr-test.png".to_string();
    for display_screenshot in [true, false] {
        let mut session = ScreenshotSession::new(display_screenshot, Ok(history.clone()));
        assert_eq!(session.history.len(), 2);
        session.show_latest();
        assert_eq!(session.text, history[0].response);
        assert_eq!(
            session.selected_path.as_ref(),
            Some(&history[0].screenshot_path)
        );
        assert!(session.img_bytes.1.is_empty());
        assert_eq!(session.error.is_some(), display_screenshot);
    }
}

#[test]
fn empty_and_failed_history_loads_render_without_an_ocr_result() {
    for failure in [false, true] {
        let history = if failure {
            Err(anyhow::anyhow!("broken index"))
        } else {
            Ok(Vec::new())
        };
        let mut session = ScreenshotSession::new(true, history);
        session.show_latest();
        let (runner, session) = launch(session, 760.0, 600.0);
        assert!(session.peek().text.is_empty());
        assert!(session.peek().selected_path.is_none());
        find_label(&runner, "No captures yet.");
        let paragraph = paragraph_starting_with(&runner, "No saved captures.");
        assert!(paragraph.layout().area.height() > 0.0);
        if failure {
            find_label(&runner, "Could not load capture history: broken index");
        } else {
            assert!(session.peek().error.is_none());
        }
    }
}

#[test]
fn failed_capture_returns_to_idle_and_preserves_previous_text() {
    for status in [CaptureStatus::Capturing, CaptureStatus::Reading] {
        let mut session = fixture_session(false);
        session.status = status;
        let previous = session.text.clone();
        session.finish_capture(Err(anyhow::anyhow!("OCR request timed out")));
        assert!(session.status == CaptureStatus::Idle);
        assert_eq!(session.text, previous);
        assert!(
            session
                .error
                .as_ref()
                .unwrap()
                .contains("OCR request timed out")
        );
        session.status = CaptureStatus::Reading;
        session.error = None;
        session.finish_capture(Ok(()));
        assert!(session.status == CaptureStatus::Idle);
        assert!(session.error.is_none());
    }
}

#[test]
fn capture_age_handles_boundaries_and_future_clocks() {
    assert_eq!(capture_age(101, 100), "Just now");
    assert_eq!(capture_age(0, 59), "Just now");
    assert_eq!(capture_age(0, 60), "1 min ago");
    assert_eq!(capture_age(0, 3600), "1 hr ago");
    assert_eq!(capture_age(0, 86400), "1 d ago");
}
