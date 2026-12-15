mod backend;
mod clipboard;
#[cfg(target_os = "linux")]
mod desktop;
mod home;
mod input;
mod keyboard;
mod protocol;
mod settings;
mod ui;
mod viewer;

use anyhow::{Result, bail};
use gpui::{
    App, AppContext, Application, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size,
};

const APP_ID: &str = "io.wireglass.desktop";

fn main() -> Result<()> {
    let mut demo = false;
    let mut trace = false;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--demo" => demo = true,
            "--trace" => trace = true,
            "--check-sidecar" => return backend::check_sidecar(),
            #[cfg(target_os = "linux")]
            "--install-launcher" => return desktop::install_launcher(),
            "-h" | "--help" => {
                println!("wireglass [--demo] [--trace] [--check-sidecar]");
                #[cfg(target_os = "linux")]
                println!("wireglass --install-launcher");
                return Ok(());
            }
            _ => bail!("unknown option {arg}"),
        }
    }

    Application::new()
        .with_assets(ui::Icons)
        .run(move |cx: &mut App| {
            cx.set_global(ui::Preferences::load());
            let bounds = Bounds::centered(None, size(px(600.), px(420.)), cx);
            // Keep the initial content size when the Wayland surface includes a shadow.
            let bounds = if cx.compositor_name() == "Wayland" {
                bounds.dilate(home::FRAME_INSET)
            } else {
                bounds
            };
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(500.), px(380.))),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Wireglass".into()),
                        ..Default::default()
                    }),
                    app_id: Some(APP_ID.into()),
                    ..Default::default()
                },
                |window, cx| cx.new(|cx| home::Home::new(demo, trace, window, cx)),
            )
            .expect("opening the Wireglass window");
            cx.on_window_closed(|cx| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            cx.activate(true);
        });
    Ok(())
}
