mod backend;
mod input;
mod protocol;
mod settings;
mod viewer;

use anyhow::{Result, bail};
use gpui::{
    App, AppContext, Application, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size,
};

fn main() -> Result<()> {
    let mut demo = false;
    let mut trace = false;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--demo" => demo = true,
            "--trace" => trace = true,
            "-h" | "--help" => {
                println!("wireglass [--demo] [--trace]");
                return Ok(());
            }
            _ => bail!("unknown option {arg}"),
        }
    }

    Application::new().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1040.), px(760.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(620.), px(440.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Wireglass".into()),
                    ..Default::default()
                }),
                app_id: Some("io.wireglass.desktop".into()),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| viewer::Viewer::new(demo, trace, window, cx)),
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
