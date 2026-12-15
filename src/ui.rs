use crate::settings::Settings;
use gpui::{
    App, AssetSource, CursorStyle, Div, ElementId, FontWeight, Global, Hsla, KeyDownEvent,
    MouseButton, Render, RenderImage, ResizeEdge, SharedString, Stateful, Svg, Window,
    WindowAppearance, div, img, linear_color_stop, linear_gradient, prelude::*, px, rgb, svg,
};
use std::{
    borrow::Cow,
    sync::{Arc, OnceLock},
};

pub struct Palette {
    logo: &'static AppLogo,
    pub ground: u32,
    pub surface: u32,
    pub ink: u32,
    pub muted: u32,
    pub faint: u32,
    pub line: u32,
    pub fill: u32,
    pub hover: u32,
    pub accent: u32,
    pub live: u32,
    pub attention: u32,
}

impl Palette {
    pub fn home(window: &Window) -> &'static Self {
        match window.appearance() {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => &DARK,
            _ => &LIGHT,
        }
    }
}

struct AppLogo {
    svg: &'static [u8],
    image: OnceLock<Option<Arc<RenderImage>>>,
}

pub const BLUE_LOGO_SVG: &[u8] = include_bytes!("../assets/wireglass-icon.svg");

static BLUE_LOGO: AppLogo = AppLogo {
    svg: BLUE_LOGO_SVG,
    image: OnceLock::new(),
};

static GRAPHITE_LOGO: AppLogo = AppLogo {
    svg: include_bytes!("../assets/wireglass-icon-graphite.svg"),
    image: OnceLock::new(),
};

const LIGHT: Palette = Palette {
    logo: &BLUE_LOGO,
    ground: 0xf5f5f7,
    surface: 0xffffff,
    ink: 0x1d1d1f,
    muted: 0x6e6e73,
    faint: 0x8e8e93,
    line: 0xe2e2e4,
    fill: 0xededee,
    hover: 0xe1e1e4,
    accent: 0x007aff,
    live: 0x24813a,
    attention: 0xc93400,
};

pub const DARK: Palette = Palette {
    logo: &GRAPHITE_LOGO,
    ground: 0x1e1e20,
    surface: 0x2c2c2e,
    ink: 0xf5f5f7,
    muted: 0xa5a5aa,
    faint: 0x828286,
    line: 0x414144,
    fill: 0x3e3e42,
    hover: 0x525256,
    accent: 0x0a84ff,
    live: 0x30d158,
    attention: 0xff9f0a,
};

pub struct Preferences {
    pub settings: Settings,
    save_error: bool,
}

impl Global for Preferences {}

impl Preferences {
    pub fn load() -> Self {
        Self {
            settings: Settings::load(),
            save_error: false,
        }
    }

    fn toggle(cx: &mut App, setting: Setting) {
        let preferences = cx.global_mut::<Self>();
        match setting {
            Setting::Wheel => preferences.settings.wheel_zoom = !preferences.settings.wheel_zoom,
            Setting::Dim => {
                preferences.settings.dim_on_connect = !preferences.settings.dim_on_connect
            }
        }
        preferences.save_error = preferences
            .settings
            .save()
            .inspect_err(|error| eprintln!("Could not save Wireglass settings: {error}"))
            .is_err();
    }
}

#[derive(Clone, Copy)]
enum Setting {
    Wheel,
    Dim,
}

pub fn gradient(top: u32, bottom: u32) -> gpui::Background {
    linear_gradient(
        180.,
        linear_color_stop(rgb(top), 0.),
        linear_color_stop(rgb(bottom), 1.),
    )
}

pub struct Icons;

impl AssetSource for Icons {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        // These strokes are rendered by GPUI as a tintable mask.
        let shape = match path {
            "minimize" => r#"<path d="M5 17h14"/>"#,
            "maximize" => r#"<rect x="5" y="5" width="14" height="14" rx="1"/>"#,
            "restore" => {
                r#"<rect x="4" y="8" width="12" height="12" rx="1"/><path d="M8 5V4h12v12h-1"/>"#
            }
            "close" => r#"<path d="M5 5l14 14M19 5 5 19"/>"#,
            "back" => r#"<path d="M19 12H5m7-7-7 7 7 7"/>"#,
            "home" => r#"<path d="m3 10 9-7 9 7v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2zm6 11v-7h6v7"/>"#,
            "app-switcher" => {
                r#"<rect x="8" y="8" width="13" height="13" rx="2"/><path d="M16 5a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v9a2 2 0 0 0 2 2"/>"#
            }
            "rotate" => r#"<path d="M21 3v6h-6m6 0a9 9 0 1 0 .1 5"/>"#,
            "power" => r#"<path d="M12 3v9M7 6.5a8 8 0 1 0 10 0"/>"#,
            "settings" => {
                r#"<path d="m10 3-.5 2.4-1.7 1-2.3-.7-2 3.5 1.8 1.7v2.2l-1.8 1.7 2 3.5 2.3-.7 1.7 1 .5 2.4h4l.5-2.4 1.7-1 2.3.7 2-3.5-1.8-1.7v-2.2l1.8-1.7-2-3.5-2.3.7-1.7-1L14 3z"/><circle cx="12" cy="12" r="3"/>"#
            }
            "disconnect" => r#"<path d="M4 19h16M4 15l7.2-10a1 1 0 0 1 1.6 0L20 15z"/>"#,
            "usb" => {
                r#"<path d="M13.5 16.8h3M15 18.2c0 2-2.6 1.3-5.4.4S4.5 17 2 18.4"/><rect x="11" y="3" width="8" height="14" rx="2"/><path d="M14 5h2"/>"#
            }
            "spinner" => {
                r#"<path d="M12 2v4m7-1-3 3m6 4h-4m1 7-3-3m-4 6v-4m-7 1 3-3m-6-4h4m-1-7 3 3"/>"#
            }
            _ => return Ok(None),
        };
        Ok(Some(Cow::Owned(
            format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><g fill="none" stroke="#fff" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round">{shape}</g></svg>"##
            )
            .into_bytes(),
        )))
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

pub fn icon(name: &'static str, size: f32, color: impl Into<Hsla>) -> Svg {
    svg()
        .path(name)
        .size(px(size))
        .flex_none()
        .text_color(color)
}

pub fn app_icon(theme: &Palette, cx: &App) -> Div {
    let logo = theme.logo.image.get_or_init(|| {
        cx.svg_renderer()
            .render_single_frame(theme.logo.svg, 0.125, true)
            .inspect_err(|error| eprintln!("Could not render the Wireglass logo: {error}"))
            .ok()
    });
    div()
        .size(px(64.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        // The export includes transparent padding around its 64px visible mark.
        .children(
            logo.iter()
                .map(|image| img(image.clone()).size(px(80.)).flex_none()),
        )
}

pub fn button(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .border_1()
        .border_color(gpui::transparent_black())
        .rounded_full()
        .cursor_pointer()
        .tab_index(0)
        .focus_visible(|style| style.border_color(rgb(0x69aaff)))
}

pub fn resize_handles() -> [Div; 8] {
    use ResizeEdge::*;
    let handle = |edge| {
        let cursor = match edge {
            Top | Bottom => CursorStyle::ResizeUpDown,
            Left | Right => CursorStyle::ResizeLeftRight,
            TopLeft | BottomRight => CursorStyle::ResizeUpLeftDownRight,
            TopRight | BottomLeft => CursorStyle::ResizeUpRightDownLeft,
        };
        div()
            .absolute()
            .occlude()
            .cursor(cursor)
            .on_mouse_down(MouseButton::Left, move |_, window, _| {
                window.start_window_resize(edge)
            })
    };
    let edge = px(5.);
    let corner = px(8.);
    [
        handle(Top).top_0().left(corner).right(corner).h(edge),
        handle(Bottom).bottom_0().left(corner).right(corner).h(edge),
        handle(Left).left_0().top(corner).bottom(corner).w(edge),
        handle(Right).right_0().top(corner).bottom(corner).w(edge),
        handle(TopLeft).top_0().left_0().size(corner),
        handle(TopRight).top_0().right_0().size(corner),
        handle(BottomLeft).bottom_0().left_0().size(corner),
        handle(BottomRight).bottom_0().right_0().size(corner),
    ]
}

pub fn text_button(
    id: impl Into<ElementId>,
    label: &'static str,
    theme: &Palette,
    primary: bool,
) -> Stateful<Div> {
    let (ink, fill, hover) = if primary {
        (0xffffff, theme.accent, 0x0068db)
    } else {
        (theme.ink, theme.fill, theme.hover)
    };
    button(id)
        .h(px(28.))
        .px(px(13.))
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(ink))
        .bg(rgb(fill))
        .hover(move |style| style.bg(rgb(hover)))
        .active(move |style| style.opacity(0.78))
        .child(label)
}

pub fn activate(
    button: Stateful<Div>,
    handler: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    button.on_click(move |_, window, cx| handler(window, cx))
}

pub fn tab(event: &KeyDownEvent, window: &mut Window, cx: &mut App) {
    if event.keystroke.key == "tab" {
        cx.stop_propagation();
        if event.keystroke.modifiers.shift {
            window.focus_prev(cx);
        } else {
            window.focus_next(cx);
        }
    }
}

pub fn with_tooltip(button: Stateful<Div>, label: impl Into<SharedString>) -> Stateful<Div> {
    let label = label.into();
    button.tooltip(move |_, cx| cx.new(|_| Tooltip(label.clone())).into())
}

struct Tooltip(SharedString);

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(rgb(DARK.line))
            .bg(rgb(DARK.ground))
            .text_color(rgb(DARK.ink))
            .text_size(px(11.))
            .max_w(px(340.))
            .child(self.0.clone())
    }
}

pub const SETTINGS_PANEL_WIDTH: f32 = 300.;

pub fn settings_panel(theme: &'static Palette, cx: &App) -> Div {
    let preferences = cx.global::<Preferences>();
    let settings = &preferences.settings;
    div()
        .w(px(SETTINGS_PANEL_WIDTH))
        .max_w_full()
        .p(px(6.))
        .bg(rgb(theme.ground))
        .border_1()
        .border_color(rgb(theme.line))
        .rounded(px(18.))
        .shadow_lg()
        .child(setting_row(
            Setting::Wheel,
            "Mouse wheel zoom",
            "Scroll over the screen to pinch.",
            settings.wheel_zoom,
            theme,
        ))
        .child(div().mx(px(13.)).h(px(1.)).bg(rgb(theme.line)))
        .child(setting_row(
            Setting::Dim,
            "Dim on connect",
            "Minimum brightness while mirroring.",
            settings.dim_on_connect,
            theme,
        ))
        .when(preferences.save_error, |panel| {
            panel.child(
                div()
                    .px_3()
                    .pb_2()
                    .text_size(px(12.))
                    .text_color(rgb(theme.attention))
                    .child("Settings apply for this run. Saving failed."),
            )
        })
}

fn setting_row(
    setting: Setting,
    title: &'static str,
    description: &'static str,
    enabled: bool,
    theme: &'static Palette,
) -> Div {
    let toggle = button(title)
        .w(px(38.))
        .h(px(22.))
        .p(px(2.))
        .justify_start()
        .when(enabled, |toggle| toggle.justify_end())
        .bg(rgb(if enabled { theme.accent } else { theme.fill }))
        .hover(|style| style.opacity(0.84))
        .child(div().size(px(16.)).rounded_full().bg(rgb(0xffffff)));
    div()
        .flex()
        .items_center()
        .gap_3()
        .px(px(13.))
        .py(px(10.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(13.))
                .line_height(px(17.))
                .text_color(rgb(theme.ink))
                .child(div().font_weight(FontWeight::MEDIUM).child(title))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(theme.muted))
                        .child(description),
                ),
        )
        .child(activate(toggle, move |_, cx| {
            Preferences::toggle(cx, setting)
        }))
}
