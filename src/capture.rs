use std::{collections::HashMap, io::Cursor};

use anyhow::{Context, Result, ensure};
use freya::{
    prelude::{CursorPoint, Size2D},
    winit::{event_loop::ActiveEventLoop, monitor::MonitorHandle},
};
use x11rb::{
    connection::Connection,
    protocol::randr::{ConnectionExt, MonitorInfo},
};
use xcap::Monitor;

pub fn monitors(el: &ActiveEventLoop) -> Result<Vec<(Monitor, MonitorHandle)>> {
    #[cfg(target_os = "linux")]
    {
        use freya::winit::platform::x11::ActiveEventLoopExtX11;
        ensure!(el.is_x11(), "Screen capture requires an X11 session");
    }

    let mut screens = Vec::new();
    for screen in Monitor::all().context("Could not list capture displays")? {
        let name = screen
            .name()
            .context("Could not read the display connector")?;
        screens.push((name, screen));
    }
    let mut windows = Vec::new();
    for window in el.available_monitors() {
        let name = window.name().context("Missing display connector name")?;
        windows.push((name, window));
    }
    match_monitors(screens, windows)
}

fn match_monitors<M, W>(
    screens: Vec<(String, M)>,
    windows: Vec<(String, W)>,
) -> Result<Vec<(M, W)>> {
    ensure!(!screens.is_empty(), "No displays available for capture");
    ensure!(
        screens.len() == windows.len(),
        "Display counts differ; check display settings and retry"
    );
    let mut by_name: HashMap<_, _> = windows.into_iter().collect();
    ensure!(
        by_name.len() == screens.len(),
        "Cannot distinguish duplicate display connectors"
    );
    let mut pairs = Vec::with_capacity(screens.len());
    for (name, screen) in screens {
        ensure!(!name.trim().is_empty(), "Missing display connector name");
        let window = by_name
            .remove(&name)
            .context("Cannot match displays uniquely; check display settings and retry")?;
        pairs.push((screen, window));
    }
    Ok(pairs)
}

fn validate_monitor(
    monitors: &[MonitorInfo],
    output: u32,
    origin: (i32, i32),
    size: (u32, u32),
) -> Result<()> {
    // xcap captures the containing RandR monitor, not necessarily the output's CRTC.
    let mut matches = monitors.iter().filter(|m| m.outputs.contains(&output));
    let monitor = matches
        .next()
        .context("Capture display is no longer active")?;
    ensure!(
        matches.next().is_none()
            && origin == (i32::from(monitor.x), i32::from(monitor.y))
            && size == (u32::from(monitor.width), u32::from(monitor.height)),
        "Display bounds differ; check display settings and retry"
    );
    Ok(())
}

pub async fn region(
    monitor: Monitor,
    screen: MonitorHandle,
    start: CursorPoint,
    end: CursorPoint,
    logical_size: Size2D,
) -> Result<Vec<u8>> {
    tokio::task::spawn_blocking(move || {
        let (connection, index) = x11rb::connect(None)?;
        let root = connection
            .setup()
            .roots
            .get(index)
            .context("No X11 root window")?
            .root;
        let output = monitor.id()?;
        let size = screen.size().into();
        let check_display = || -> Result<()> {
            let reply = connection.randr_get_monitors(root, true)?.reply()?;
            validate_monitor(&reply.monitors, output, screen.position().into(), size)
        };
        check_display()?;
        let image = monitor.capture_image()?;
        check_display()?;
        crop_png(&image, size, start, end, logical_size)
    })
    .await
    .context("Screen capture task failed")?
}

fn crop_png(
    image: &image::RgbaImage,
    expected_size: (u32, u32),
    start: CursorPoint,
    end: CursorPoint,
    logical_size: Size2D,
) -> Result<Vec<u8>> {
    ensure!(
        image.dimensions() == expected_size,
        "Display size changed; retry capture"
    );
    let (x, y, width, height) = capture_bounds(start, end, logical_size, expected_size)
        .context("Select an area within the screen")?;
    let owned;
    let cropped = if (x, y) == (0, 0) && (width, height) == expected_size {
        image
    } else {
        owned = image::imageops::crop_imm(image, x, y, width, height).to_image();
        &owned
    };
    let mut bytes = Vec::new();
    cropped
        .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
        .context("Could not encode the captured image")?;
    Ok(bytes)
}

fn capture_bounds(
    start: CursorPoint,
    end: CursorPoint,
    logical_size: Size2D,
    image_size: (u32, u32),
) -> Option<(u32, u32, u32, u32)> {
    if logical_size.width <= 0.0
        || logical_size.height <= 0.0
        || start.x == end.x
        || start.y == end.y
    {
        return None;
    }
    let scale_x = image_size.0 as f64 / logical_size.width as f64;
    let scale_y = image_size.1 as f64 / logical_size.height as f64;
    let x = (start.x.min(end.x) * scale_x)
        .floor()
        .clamp(0.0, image_size.0 as f64) as u32;
    let y = (start.y.min(end.y) * scale_y)
        .floor()
        .clamp(0.0, image_size.1 as f64) as u32;
    let right = (start.x.max(end.x) * scale_x)
        .ceil()
        .clamp(0.0, image_size.0 as f64) as u32;
    let bottom = (start.y.max(end.y) * scale_y)
        .ceil()
        .clamp(0.0, image_size.1 as f64) as u32;
    (right > x && bottom > y).then_some((x, y, right - x, bottom - y))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_connectors_even_when_display_order_is_reversed() {
        let screens = vec![("DP-1".into(), 1), ("HDMI-1".into(), 2)];
        let windows = vec![("HDMI-1".into(), 'b'), ("DP-1".into(), 'a')];
        assert_eq!(
            match_monitors(screens, windows).unwrap(),
            [(1, 'a'), (2, 'b')]
        );
    }

    #[test]
    fn rejects_missing_ambiguous_or_mismatched_monitors() {
        let named = |names: &[&str]| names.iter().map(|name| (name.to_string(), ())).collect();
        for (screens, windows) in [
            (vec![], vec![]),
            (vec!["DP-1"], vec!["DP-1", "DP-2"]),
            (vec!["DP-1", "DP-2"], vec!["DP-1"]),
            (vec!["DP-1"], vec!["DP-2"]),
            (vec!["DP-1", "DP-1"], vec!["DP-1", "DP-2"]),
            (vec!["DP-1", "DP-2"], vec!["DP-1", "DP-1"]),
            (vec![""], vec![""]),
        ] {
            assert!(
                match_monitors(named(&screens), named(&windows)).is_err(),
                "{screens:?} vs {windows:?}"
            );
        }
    }

    #[test]
    fn rejects_grouped_or_displaced_randr_monitors_even_with_matching_connectors() {
        let grouped = MonitorInfo {
            outputs: vec![11, 12],
            width: 3840,
            height: 1080,
            ..Default::default()
        };
        let displays = match_monitors(
            vec![("DP-1".into(), 11), ("DP-2".into(), 12)],
            vec![("DP-2".into(), (1920, 0)), ("DP-1".into(), (0, 0))],
        )
        .unwrap();
        for (output, origin) in displays {
            assert!(
                validate_monitor(std::slice::from_ref(&grouped), output, origin, (1920, 1080))
                    .is_err()
            );
        }
        let monitor = MonitorInfo {
            outputs: vec![12],
            x: -1367,
            y: 30,
            width: 1367,
            height: 769,
            ..Default::default()
        };
        let monitors = std::slice::from_ref(&monitor);
        let check = |output, origin, size| validate_monitor(monitors, output, origin, size);
        check(12, (-1367, 30), (1367, 769)).unwrap();
        assert!(check(11, (-1367, 30), (1367, 769)).is_err());
        assert!(check(12, (-1366, 30), (1367, 769)).is_err());
        assert!(check(12, (-1367, 31), (1367, 769)).is_err());
        assert!(check(12, (-1367, 30), (1367, 768)).is_err());
        assert!(
            validate_monitor(&[monitor.clone(), monitor], 12, (-1367, 30), (1367, 769)).is_err()
        );
    }

    #[test]
    fn rejects_unexpected_physical_image_size_before_scaling_a_selection() {
        assert!(
            crop_png(
                &image::RgbaImage::new(12, 4),
                (6, 4),
                (0., 0.).into(),
                (1., 1.).into(),
                Size2D::new(3., 2.),
            )
            .is_err()
        );
    }

    #[test]
    fn capture_bounds_scale_reverse_and_clip_selection() {
        let bounds = |start, end| capture_bounds(start, end, Size2D::new(100.0, 100.0), (200, 200));
        assert_eq!(
            bounds((80.0, 70.0).into(), (10.0, 20.0).into()),
            Some((20, 40, 140, 100))
        );
        assert_eq!(
            bounds((-10.0, 80.0).into(), (120.0, 120.0).into()),
            Some((0, 160, 200, 40))
        );
        assert_eq!(bounds((110.0, 10.0).into(), (120.0, 20.0).into()), None);
        assert_eq!(bounds((20.0, 20.0).into(), (20.0, 20.0).into()), None);
        assert_eq!(bounds((1.1, 2.8).into(), (1.1, 3.2).into()), None);
    }

    #[test]
    fn full_frame_and_one_pixel_insets_preserve_selection_edges() {
        let image =
            image::RgbaImage::from_fn(6, 4, |x, y| image::Rgba([x as u8, y as u8, 42, 255]));
        for (start, end, x, y, w, h) in [
            ((4., 3.), (-1., -1.), 0, 0, 6, 4),
            ((3., 2.), (0.5, 0.), 1, 0, 5, 4),
            ((3., 2.), (0., 0.5), 0, 1, 6, 3),
            ((0., 0.), (2.5, 2.), 0, 0, 5, 4),
            ((0., 0.), (3., 1.5), 0, 0, 6, 3),
        ] {
            let png = crop_png(
                &image,
                (6, 4),
                start.into(),
                end.into(),
                Size2D::new(3., 2.),
            )
            .unwrap();
            let expected = image::RgbaImage::from_fn(w, h, |i, j| *image.get_pixel(x + i, y + j));
            assert_eq!(
                image::load_from_memory(&png).unwrap().into_rgba8(),
                expected
            );
        }
    }

    #[test]
    fn png_contains_only_selected_pixels_at_image_scale() {
        let image =
            image::RgbaImage::from_fn(6, 4, |x, y| image::Rgba([x as u8, y as u8, 42, 255]));
        let png = crop_png(
            &image,
            (6, 4),
            (3.4, 1.5).into(),
            (1.2, 0.6).into(),
            Size2D::new(3.0, 2.0),
        )
        .unwrap();
        let decoded = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
            .unwrap()
            .to_rgba8();
        assert_eq!(decoded.dimensions(), (4, 2));
        assert_eq!(decoded.get_pixel(0, 0).0, [2, 1, 42, 255]);
        assert_eq!(decoded.get_pixel(3, 1).0, [5, 2, 42, 255]);
    }
}
