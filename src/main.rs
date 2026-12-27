use anyhow::{Context, Result};
use clap::Parser;
use freya::{prelude::*, winit::event_loop::EventLoop};

use desktop::Action;
use settings::{Args, Settings};

mod capture;
mod desktop;
mod history;
mod ocr;
mod settings;
mod ui;

fn main() -> Result<()> {
    let args = Args::parse();
    let path = dirs::home_dir()
        .context("Could not determine home directory")?
        .join(".openocr/settings.json");
    let settings = args.resolve(Settings::load(&path)?)?;
    if args.save_settings {
        return settings.save(&path).context("Could not save settings.json");
    }

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let _guard = rt.enter();
    let event_loop = EventLoop::<NativeEvent>::with_user_event()
        .build()
        .context("Could not open a graphical desktop. OpenOCR requires an X11 session")?;
    let session = State::create_global(ui::ScreenshotSession::with_settings(settings));
    let config = LaunchConfig::new()
        .with_event_loop(event_loop)
        .with_exit_on_close(!args.tray)
        .with_task(move |_| ui::watch_theme(session));
    let handle =
        move |action, renderer: &mut RendererContext<'_>| ui::handle(session, action, renderer);
    let config = if args.tray {
        desktop::install(config, handle)?
    } else {
        let action = if args.history {
            Action::History
        } else {
            Action::Capture
        };
        config.with_task(move |proxy| async move {
            let _ = proxy
                .post_callback(move |renderer| handle(action, renderer))
                .await;
        })
    };
    launch(config);
    Ok(())
}
