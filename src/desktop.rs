use std::{
    os::fd::{AsRawFd, RawFd},
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use freya::prelude::{LaunchConfig, RendererContext};
use ksni::{Tray, TrayMethods};
use tokio::{
    io::{Interest, unix::AsyncFd},
    sync::mpsc,
};
use x11rb::{
    connection::Connection,
    errors::ReplyError,
    protocol::{
        ErrorKind, Event,
        xproto::{ConnectionExt, GetKeyboardMappingReply, GrabMode, KeyPressEvent, ModMask},
    },
    rust_connection::RustConnection,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Capture,
    History,
    Quit,
}

struct OpenOcrTray(mpsc::UnboundedSender<Action>);

impl Tray for OpenOcrTray {
    const MENU_ON_ACTIVATE: bool = true;

    fn id(&self) -> String {
        "openocr".into()
    }

    fn title(&self) -> String {
        "OpenOCR".into()
    }

    fn icon_name(&self) -> String {
        "camera-photo".into()
    }

    fn tray_unavailable(&self, reason: ksni::Error) -> bool {
        eprintln!("System tray unavailable: {reason}");
        true
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        [
            ("Capture", Action::Capture),
            ("History", Action::History),
            ("Quit", Action::Quit),
        ]
        .into_iter()
        .map(|(label, action)| {
            ksni::menu::StandardItem {
                label: label.into(),
                activate: Box::new(move |tray: &mut Self, _| {
                    let _ = tray.0.send(action);
                }),
                ..Default::default()
            }
            .into()
        })
        .collect()
    }
}

fn shortcut_keycode(first: u8, mapping: &GetKeyboardMappingReply) -> Result<u8> {
    let width = usize::from(mapping.keysyms_per_keycode);
    ensure!(width > 0, "Empty X11 keyboard mapping");
    (first..=u8::MAX)
        .zip(mapping.keysyms.chunks_exact(width))
        .find_map(|(code, symbols)| (symbols[0] == u32::from('o')).then_some(code))
        .context("No O key in the X11 keyboard layout for Ctrl+Shift+O")
}

fn shortcut_masks() -> [ModMask; 4] {
    // XGrabKey matches modifiers exactly, including Caps Lock and Num Lock.
    let base = ModMask::CONTROL | ModMask::SHIFT;
    [
        base,
        base | ModMask::LOCK,
        base | ModMask::M2,
        base | ModMask::LOCK | ModMask::M2,
    ]
}

fn matches_shortcut(keycode: u8, press: &KeyPressEvent) -> bool {
    press.detail == keycode
        && shortcut_masks()
            .iter()
            .any(|&mask| u16::from(mask) == u16::from(press.state) & 0xff)
}

fn registration_error(error: ReplyError) -> anyhow::Error {
    if matches!(&error, ReplyError::X11Error(e) if e.error_kind == ErrorKind::Access) {
        anyhow::anyhow!("Ctrl+Shift+O is already in use. Release it before starting --tray")
    } else {
        anyhow::Error::new(error).context("Could not register Ctrl+Shift+O")
    }
}

struct Shortcut {
    connection: RustConnection,
    keycode: u8,
}

impl AsRawFd for Shortcut {
    fn as_raw_fd(&self) -> RawFd {
        self.connection.stream().as_raw_fd()
    }
}

fn register_shortcut() -> Result<AsyncFd<Shortcut>> {
    ensure!(
        std::env::var("XDG_SESSION_TYPE").as_deref() != Ok("wayland"),
        "--tray requires an X11 session, not Wayland"
    );
    let (connection, screen) = x11rb::connect(None).context("--tray requires an X11 display")?;
    let setup = connection.setup();
    let root = setup.roots.get(screen).context("No X11 root window")?.root;
    let first = setup.min_keycode;
    let count = setup
        .max_keycode
        .checked_sub(first)
        .and_then(|n| n.checked_add(1))
        .context("Invalid X11 keyboard range")?;
    let mapping = connection.get_keyboard_mapping(first, count)?.reply()?;
    let keycode = shortcut_keycode(first, &mapping)?;
    // Dropping this private connection releases every grab, including on partial failure.
    for mask in shortcut_masks() {
        connection
            .grab_key(false, root, mask, keycode, GrabMode::ASYNC, GrabMode::ASYNC)?
            .check()
            .map_err(registration_error)?;
    }
    let shortcut = Shortcut {
        connection,
        keycode,
    };
    // SAFETY: Shortcut owns the connection and its fixed stream fd until AsyncFd drops it.
    Ok(unsafe { AsyncFd::register_with_interest(shortcut, Interest::READABLE) }?)
}

async fn next_action(
    shortcut: &AsyncFd<Shortcut>,
    menu: &mut mpsc::UnboundedReceiver<Action>,
) -> Result<Action> {
    let Shortcut {
        connection,
        keycode,
    } = shortcut.get_ref();
    loop {
        while let Some(event) = connection.poll_for_event()? {
            if let Event::KeyPress(press) = event
                && matches_shortcut(*keycode, &press)
            {
                return Ok(Action::Capture);
            }
        }
        tokio::select! {
            action = menu.recv() => return action.context("Tray service stopped"),
            ready = shortcut.readable() => ready?.clear_ready(),
        }
    }
}

pub fn install(
    config: LaunchConfig,
    handle: impl Fn(Action, &mut RendererContext<'_>) + Copy + 'static,
) -> Result<LaunchConfig> {
    let runtime = tokio::runtime::Handle::try_current()?;
    let shortcut = register_shortcut()?;
    let (sender, mut menu) = mpsc::unbounded_channel();
    let tray = runtime
        .block_on(tokio::time::timeout(
            Duration::from_secs(5),
            OpenOcrTray(sender).spawn(),
        ))
        .context("Timed out connecting to the system tray")?
        .context("--tray requires a D-Bus session and a StatusNotifier tray host")?;

    Ok(config.with_task(move |proxy| async move {
        loop {
            let action = next_action(&shortcut, &mut menu)
                .await
                .unwrap_or_else(|error| {
                    eprintln!("Desktop integration stopped: {error}");
                    Action::Quit
                });
            if proxy
                .post_callback(move |renderer| handle(action, renderer))
                .await
                .is_err()
            {
                tray.shutdown().await;
                return;
            }
            // Let ksni reply to the Quit click before the runtime drops its D-Bus connection.
            if action == Action::Quit {
                return;
            }
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use x11rb::{protocol::xproto::KeyButMask, x11_utils::X11Error};

    #[test]
    fn tray_loss_allows_recovery_without_quitting() {
        let (sender, mut receiver) = mpsc::unbounded_channel();
        let tray = OpenOcrTray(sender);
        assert!(tray.tray_unavailable(ksni::Error::NoHost));
        assert!(tray.tray_unavailable(ksni::Error::NoWatcher));
        assert_eq!(receiver.try_recv(), Err(mpsc::error::TryRecvError::Empty));
    }

    #[test]
    fn tray_offers_each_action_and_routes_it_once() {
        let (sender, mut receiver) = mpsc::unbounded_channel();
        let mut tray = OpenOcrTray(sender);
        let menu = tray.menu();
        assert_eq!(menu.len(), 3);
        for (item, (label, action)) in menu.into_iter().zip([
            ("Capture", Action::Capture),
            ("History", Action::History),
            ("Quit", Action::Quit),
        ]) {
            let ksni::MenuItem::Standard(item) = item else {
                panic!("expected a command")
            };
            assert_eq!(item.label, label);
            (item.activate)(&mut tray, None);
            assert_eq!(receiver.try_recv(), Ok(action));
        }
        assert!(receiver.try_recv().is_err());
        assert!(!tray.icon_name().is_empty() || !tray.icon_pixmap().is_empty());
    }

    #[test]
    fn resolves_o_from_keyboard_layout_or_reports_missing_key() {
        let mut map = GetKeyboardMappingReply {
            keysyms_per_keycode: 2,
            keysyms: vec![b'a'.into(), b'A'.into(), b'o'.into(), b'O'.into()],
            ..Default::default()
        };
        assert_eq!(shortcut_keycode(8, &map).unwrap(), 9);
        map.keysyms.truncate(2);
        assert!(shortcut_keycode(8, &map).is_err());
        assert!(shortcut_keycode(8, &Default::default()).is_err());
    }

    #[test]
    fn shortcut_ignores_locks_but_rejects_other_keys_and_modifiers() {
        let required = KeyButMask::CONTROL | KeyButMask::SHIFT;
        let press = |detail, state| KeyPressEvent {
            detail,
            state,
            ..Default::default()
        };
        assert!(matches_shortcut(32, &press(32, required)));
        assert!(matches_shortcut(
            32,
            &press(32, required | KeyButMask::LOCK | KeyButMask::MOD2)
        ));
        assert!(!matches_shortcut(32, &press(31, required)));
        assert!(!matches_shortcut(32, &press(32, KeyButMask::CONTROL)));
        assert!(!matches_shortcut(
            32,
            &press(32, required | KeyButMask::MOD1)
        ));
    }

    #[test]
    fn duplicate_binding_reports_the_conflicting_shortcut() {
        let error = registration_error(ReplyError::X11Error(X11Error {
            error_kind: ErrorKind::Access,
            error_code: 10,
            sequence: 1,
            bad_value: 0,
            minor_opcode: 0,
            major_opcode: 33,
            extension_name: None,
            request_name: Some("GrabKey"),
        }));
        assert!(error.to_string().contains("Ctrl+Shift+O"));
        assert!(error.to_string().contains("already in use"));
    }
}
