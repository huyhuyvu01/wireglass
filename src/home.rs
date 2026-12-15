use crate::{
    backend::{Backend, Updates},
    protocol::{Command, Device, Event, State},
    ui::{self, Palette, Preferences},
    viewer::Viewer,
};
use gpui::{
    BoxShadow, Context, Decorations, Div, FocusHandle, FontWeight, MouseButton, Pixels, Render,
    SharedString, Subscription, Window, WindowHandle, div, point, prelude::*, px, rgb, rgba,
};
use std::collections::HashMap;

pub const FRAME_INSET: Pixels = px(20.);

struct Session {
    id: u32,
    device: Device,
    backend: Backend,
    window: Option<WindowHandle<Viewer>>,
    state: State,
    closing: bool,
    video: Option<((u32, u32), String)>,
    message: Option<String>,
}

struct Issue {
    label: &'static str,
    action: &'static str,
    detail: String,
}

impl Issue {
    fn new(code: &str, detail: String) -> Self {
        let (label, action) = match code {
            "trust_required" => ("Tap Trust on the device", "Check Again"),
            "developer_mode_required" => ("Enable Developer Mode", "Retry"),
            "media_in_use" => ("Device is busy", "Retry"),
            "unsupported_os" | "unsupported_device" => ("Device is unsupported", "Retry"),
            "device_unavailable" => ("Device is unavailable", "Retry"),
            _ => ("Could not connect", "Retry"),
        };
        Self {
            label,
            action,
            detail,
        }
    }
}

pub struct Home {
    discovery: Option<Backend>,
    demo: bool,
    trace: bool,
    devices: Vec<Device>,
    discovery_error: Option<String>,
    next_session: u32,
    sessions: HashMap<String, Session>,
    issues: HashMap<String, Issue>,
    settings_open: bool,
    help_open: bool,
    focus: FocusHandle,
    settings_focus: FocusHandle,
    _subscriptions: [Subscription; 2],
}

impl Home {
    pub fn new(demo: bool, trace: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (discovery, discovery_error) = match Backend::launch(demo, trace, None) {
            Ok(backend) => {
                let wake = backend.wake.clone();
                cx.spawn(async move |home, cx| {
                    while wake.recv().await.is_ok() {
                        if home.update(cx, Self::receive_devices).is_err() {
                            break;
                        }
                    }
                })
                .detach();
                (Some(backend), None)
            }
            Err(error) => (None, Some(format!("{error:#}"))),
        };
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        Self {
            discovery,
            demo,
            trace,
            devices: Vec::new(),
            discovery_error,
            next_session: 0,
            sessions: HashMap::new(),
            issues: HashMap::new(),
            settings_open: false,
            help_open: false,
            focus,
            settings_focus: cx.focus_handle(),
            _subscriptions: [
                cx.observe_window_appearance(window, |_, _, cx| cx.notify()),
                cx.observe_global::<Preferences>(|_, cx| cx.notify()),
            ],
        }
    }

    fn receive_devices(&mut self, cx: &mut Context<Self>) {
        let Some(discovery) = &self.discovery else {
            return;
        };
        let Updates {
            events, failure, ..
        } = discovery.drain();
        let was_empty = self.devices.is_empty();
        for event in events {
            match event {
                Event::Hello { backend } => debug_assert!(!backend.is_empty()),
                Event::Devices {
                    devices,
                    service_error,
                } => {
                    self.issues
                        .retain(|id, _| devices.iter().any(|device| device.id == *id));
                    self.devices = devices;
                    self.discovery_error = service_error;
                }
                Event::Error { message, .. } => self.discovery_error = Some(message),
                _ => {}
            }
        }
        if let Some(failure) = failure {
            self.discovery_error = Some(failure);
        }
        if self.demo
            && self.next_session == 0
            && was_empty
            && let Some(id) = self.devices.first().map(|device| device.id.clone())
        {
            self.connect(&id, cx);
        }
        cx.notify();
    }

    fn connect(&mut self, serial: &str, cx: &mut Context<Self>) {
        if self.sessions.contains_key(serial) {
            return;
        }
        let Some(device) = self
            .devices
            .iter()
            .find(|device| device.id == serial)
            .cloned()
        else {
            return;
        };
        self.issues.remove(serial);
        let backend = match Backend::launch(self.demo, self.trace, Some(serial)) {
            Ok(backend) => backend,
            Err(error) => {
                self.issues
                    .insert(serial.into(), Issue::new("backend", format!("{error:#}")));
                cx.notify();
                return;
            }
        };
        self.next_session = self.next_session.wrapping_add(1).max(1);
        let id = self.next_session;
        let wake = backend.wake.clone();
        let _ = backend.commands.send(Command::Start {
            session: id,
            device: serial.into(),
            dim_on_connect: !self.demo && cx.global::<Preferences>().settings.dim_on_connect,
        });
        self.sessions.insert(
            serial.into(),
            Session {
                id,
                device,
                backend,
                window: None,
                state: State::Connecting,
                closing: false,
                video: None,
                message: None,
            },
        );
        let serial = serial.to_owned();
        cx.spawn(async move |home, cx| {
            while wake.recv().await.is_ok() {
                if home
                    .update(cx, |home, cx| home.receive_session(&serial, id, cx))
                    .ok()
                    != Some(true)
                {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn receive_session(&mut self, serial: &str, id: u32, cx: &mut Context<Self>) -> bool {
        let Some(session) = self
            .sessions
            .get_mut(serial)
            .filter(|session| session.id == id)
        else {
            return false;
        };
        let Updates {
            events,
            latest,
            failure,
        } = session.backend.drain();
        let mut changed = false;
        let mut issue = failure.map(|message| Issue::new("backend", message));
        for event in &events {
            match event {
                Event::State {
                    session: event_id,
                    state,
                    message,
                    codec_profile,
                } if *event_id == id => {
                    if *state == State::Live {
                        debug_assert!(codec_profile.is_some());
                    }
                    changed |= session.state != *state || session.message != *message;
                    session.state = *state;
                    session.message.clone_from(message);
                }
                Event::Error {
                    session: event_id,
                    stage,
                    code,
                    message,
                } if event_id.is_none_or(|event_id| event_id == id)
                    && matches!(stage.as_str(), "setup" | "backend") =>
                {
                    issue = Some(Issue::new(code, message.clone()));
                }
                _ => {}
            }
        }
        if issue.is_some() || session.state == State::Stopped {
            if let Some(issue) = issue.filter(|_| !session.closing) {
                self.issues.insert(serial.into(), issue);
            }
            let session = self.sessions.remove(serial).unwrap();
            close_window(session.window, cx);
            cx.notify();
            return false;
        }
        if session.closing {
            return true;
        }

        if let Some(frame) = &latest
            && session
                .video
                .as_ref()
                .is_none_or(|(size, codec)| *size != frame.display_size || *codec != frame.codec)
        {
            session.video = Some((frame.display_size, frame.codec.clone()));
            changed = true;
        }
        if let Some(handle) = session.window {
            if handle
                .update(cx, |viewer, window, cx| {
                    viewer.receive(events, latest, window, cx);
                })
                .is_err()
            {
                self.end_session(serial, id, cx);
            }
        } else if session.state == State::Live
            && let Some(picture) = latest
        {
            let device = session.device.clone();
            let commands = session.backend.commands.clone();
            let home = cx.entity();
            let options = Viewer::window_options(picture.display_size, device.is_tablet(), cx);
            match cx.open_window(options, |window, cx| {
                cx.new(|cx| {
                    let mut viewer =
                        Viewer::new(home, &device, commands, self.demo, picture, window, cx);
                    let input_events = events
                        .into_iter()
                        .filter(|event| matches!(event, Event::Error { .. }));
                    viewer.receive(input_events.collect(), None, window, cx);
                    viewer
                })
            }) {
                Ok(handle) => {
                    self.sessions.get_mut(serial).unwrap().window = Some(handle);
                    changed = true;
                }
                Err(error) => {
                    self.issues
                        .insert(serial.into(), Issue::new("window", error.to_string()));
                    self.end_session(serial, id, cx);
                    return true;
                }
            }
        }
        if changed {
            cx.notify();
        }
        true
    }

    pub fn end_session(&mut self, serial: &str, id: u32, cx: &mut Context<Self>) {
        let Some(session) = self
            .sessions
            .get_mut(serial)
            .filter(|session| session.id == id && !session.closing)
        else {
            return;
        };
        session.closing = true;
        let window = session.window.take();
        if session
            .backend
            .commands
            .send(Command::Stop { session: id })
            .is_err()
        {
            self.sessions.remove(serial);
        }
        close_window(window, cx);
        cx.notify();
    }

    fn row(
        &self,
        device: &Device,
        attached: bool,
        theme: &'static Palette,
        cx: &Context<Self>,
    ) -> Div {
        let serial = device.id.clone();
        let session = self.sessions.get(&serial);
        let issue = self.issues.get(&serial);
        let (state, color, glyph, action) = match (session, issue, device.trusted) {
            (Some(session), _, _) if session.closing => {
                ("Disconnecting…", theme.muted, (0x8e8e93, 0x636366), "")
            }
            (Some(session), _, _) => {
                let (state, color, glyph) = match session.state {
                    State::Live if session.window.is_some() => {
                        ("Mirroring", theme.live, (0x34c759, 0x248a3d))
                    }
                    State::WaitingUsb => ("Waiting for USB", theme.attention, (0xff9f0a, 0xc93400)),
                    State::TrustRequired => (
                        "Tap Trust on the device",
                        theme.attention,
                        (0xff9f0a, 0xc93400),
                    ),
                    State::PreparingImage => {
                        ("Preparing device…", theme.muted, (0x8e8e93, 0x636366))
                    }
                    _ => ("Connecting…", theme.muted, (0x8e8e93, 0x636366)),
                };
                (
                    state,
                    color,
                    glyph,
                    if session.window.is_some() {
                        "Show Window"
                    } else {
                        "Cancel"
                    },
                )
            }
            (_, Some(issue), _) => (
                issue.label,
                theme.attention,
                (0xff9f0a, 0xc93400),
                issue.action,
            ),
            (_, _, Some(false)) => (
                "Tap Trust on the device",
                theme.attention,
                (0xff9f0a, 0xc93400),
                "Check Again",
            ),
            _ => ("", theme.muted, (0x8e8e93, 0x636366), "Connect"),
        };
        let mut details = match &device.os_version {
            Some(version) => format!(
                "{} {version}",
                if device.is_tablet() { "iPadOS" } else { "iOS" }
            ),
            None if self.demo => "Recorded HEVC".into(),
            None => device.os_build.clone().unwrap_or_else(|| "USB".into()),
        };
        if !attached {
            details.push_str(" · Disconnected");
        } else if let Some(((width, height), codec)) =
            session.and_then(|session| session.video.as_ref())
        {
            details.push_str(&format!(" · {width} × {height} {}", codec.to_uppercase()));
        } else if device.trusted == Some(true) {
            details.push_str(" · Trusted");
        }
        let detail = issue
            .map(|issue| issue.detail.clone())
            .or_else(|| session.and_then(|session| session.message.clone()));
        let home = cx.weak_entity();
        let has_action = !action.is_empty();
        let action = ui::activate(
            ui::text_button("action", action, theme, action == "Connect"),
            move |_, cx| {
                let _ = home.update(cx, |home, cx| {
                    if let Some(session) = home.sessions.get(&serial) {
                        if let Some(handle) = session.window {
                            let _ = handle.update(cx, |_, window, _| window.activate_window());
                        } else {
                            home.end_session(&serial, session.id, cx);
                        }
                    } else {
                        home.connect(&serial, cx);
                    }
                });
            },
        );
        let status = div()
            .id("status")
            .text_size(px(12.))
            .text_color(rgb(color))
            .truncate()
            .child(state);
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .min_h(px(60.))
            .px_3()
            .py(px(10.))
            .child(device_glyph(device.is_tablet(), glyph))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .line_height(px(17.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .truncate()
                            .child(device.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(theme.muted))
                            .truncate()
                            .child(details),
                    ),
            )
            .child(status.when_some(detail, ui::with_tooltip))
            .when(has_action, |row| row.child(action))
    }

    fn device_list(&self, theme: &'static Palette, cx: &Context<Self>) -> Div {
        let mut panel = div()
            .bg(rgb(theme.surface))
            .rounded(px(12.))
            .border_1()
            .border_color(rgb(theme.line));
        if self.devices.is_empty() && self.sessions.is_empty() {
            let error = self.discovery_error.as_ref();
            panel = panel.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .text_center()
                    .min_h(px(120.))
                    .px_4()
                    .py_4()
                    .child(ui::icon("usb", 44., rgb(theme.faint)))
                    .child(
                        div()
                            .mt(px(6.))
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(if error.is_some() {
                                theme.attention
                            } else {
                                theme.ink
                            }))
                            .child(if error.is_some() {
                                "USB service unavailable"
                            } else {
                                "No devices connected"
                            }),
                    )
                    .child(
                        div()
                            .mt_1()
                            .text_size(px(12.))
                            .text_color(rgb(theme.muted))
                            .child(error.cloned().unwrap_or_else(|| {
                                "Plug in with a USB data cable, then unlock the device.".into()
                            })),
                    ),
            );
        }
        let attached = self.devices.iter().map(|device| (device, true));
        let mut previous = self
            .sessions
            .values()
            .filter(|session| {
                !self
                    .devices
                    .iter()
                    .any(|device| device.id == session.device.id)
            })
            .collect::<Vec<_>>();
        previous.sort_unstable_by_key(|session| session.id);
        for (index, (device, is_attached)) in attached
            .chain(previous.into_iter().map(|session| (&session.device, false)))
            .enumerate()
        {
            panel = panel.child(
                div()
                    .id(SharedString::from(device.id.clone()))
                    .when(index != 0, |row| {
                        row.child(div().ml(px(55.)).h(px(1.)).bg(rgb(theme.line)))
                    })
                    .child(self.row(device, is_attached, theme, cx)),
            );
        }
        panel
    }

    fn help(&self, theme: &'static Palette) -> Div {
        let service = if cfg!(target_os = "windows") {
            "Make sure Apple Mobile Device Service is running and Windows sees the device."
        } else {
            "On Linux, check that usbmuxd is installed and running (systemctl status usbmuxd)."
        };
        div()
            .p_3()
            .mt_2()
            .bg(rgb(theme.surface))
            .border_1()
            .border_color(rgb(theme.line))
            .rounded(px(12.))
            .text_size(px(12.))
            .line_height(px(18.))
            .child("Use a USB data cable, unlock the device, then tap Trust if prompted.")
            .child(div().mt_1().text_color(rgb(theme.muted)).child(service))
    }
}

fn close_window(handle: Option<WindowHandle<Viewer>>, cx: &mut gpui::App) {
    if let Some(handle) = handle {
        let _ = handle.update(cx, |_, window, _| window.remove_window());
    }
}

fn window_frame(content: Div, window: &mut Window, theme: &Palette) -> Div {
    let Decorations::Client { tiling } = window.window_decorations() else {
        return content;
    };

    // GPUI excludes this margin from Wayland window geometry on each untiled edge.
    window.set_client_inset(FRAME_INSET);
    let radius = px(12.);
    let frame = content
        .border_color(rgb(theme.line))
        .when(!tiling.top, |frame| frame.border_t_1())
        .when(!tiling.bottom, |frame| frame.border_b_1())
        .when(!tiling.left, |frame| frame.border_l_1())
        .when(!tiling.right, |frame| frame.border_r_1())
        .when(!tiling.top && !tiling.left, |frame| {
            frame.rounded_tl(radius)
        })
        .when(!tiling.top && !tiling.right, |frame| {
            frame.rounded_tr(radius)
        })
        .when(!tiling.bottom && !tiling.left, |frame| {
            frame.rounded_bl(radius)
        })
        .when(!tiling.bottom && !tiling.right, |frame| {
            frame.rounded_br(radius)
        })
        .when(!tiling.is_tiled(), |frame| {
            frame.shadow(vec![
                BoxShadow {
                    color: rgba(0x00000045).into(),
                    offset: point(px(0.), px(4.)),
                    blur_radius: px(6.),
                    spread_radius: px(0.),
                },
                BoxShadow {
                    color: rgba(0x00000035).into(),
                    offset: point(px(0.), px(1.)),
                    blur_radius: px(2.),
                    spread_radius: px(0.),
                },
            ])
        });

    div()
        .size_full()
        .when(!tiling.top, |root| root.pt(FRAME_INSET))
        .when(!tiling.bottom, |root| root.pb(FRAME_INSET))
        .when(!tiling.left, |root| root.pl(FRAME_INSET))
        .when(!tiling.right, |root| root.pr(FRAME_INSET))
        .child(frame)
}

fn window_controls(window: &Window, theme: &'static Palette) -> Div {
    let supported = window.window_controls();
    let control = |icon, label: &'static str, action: fn(&mut Window)| {
        let button = ui::button(icon)
            .size(px(28.))
            .bg(rgb(theme.fill))
            .hover(move |style| style.bg(rgb(theme.hover)))
            .active(|style| style.opacity(0.75))
            .child(ui::icon(icon, 15., rgb(theme.ink)));
        ui::with_tooltip(ui::activate(button, move |window, _| action(window)), label)
    };
    div()
        .flex()
        .items_center()
        .gap_2()
        .ml_3()
        .pl_3()
        .border_l_1()
        .border_color(rgb(theme.line))
        .when(supported.minimize, |row| {
            row.child(control("minimize", "Minimize", |window| {
                window.minimize_window()
            }))
        })
        .when(supported.maximize, |row| {
            let (icon, label) = if window.is_maximized() {
                ("restore", "Restore")
            } else {
                ("maximize", "Maximize")
            };
            row.child(control(icon, label, |window| window.zoom_window()))
        })
        .child(control("close", "Close", Window::remove_window))
}

impl Render for Home {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Palette::home(window);
        // Some Wayland compositors leave the title bar to the client even when requested.
        let client_titlebar = matches!(window.window_decorations(), Decorations::Client { .. })
            && !window.is_fullscreen();
        let home = cx.weak_entity();
        let gear = ui::activate(
            ui::button("settings")
                .size(px(34.))
                .track_focus(&self.settings_focus)
                .bg(rgb(theme.surface))
                .hover(move |style| style.bg(rgb(theme.hover)))
                .shadow_sm()
                .child(ui::icon("settings", 16., rgb(theme.muted))),
            move |_, cx| {
                let _ = home.update(cx, |home, cx| {
                    home.settings_open = !home.settings_open;
                    cx.notify();
                });
            },
        );
        let home = cx.weak_entity();
        let help = ui::activate(
            ui::button("usb-help")
                .text_size(px(11.))
                .text_color(rgb(theme.accent))
                .hover(|style| style.underline())
                .child(if self.help_open {
                    "Hide USB help"
                } else {
                    "Device not showing?"
                }),
            move |_, cx| {
                let _ = home.update(cx, |home, cx| {
                    home.help_open = !home.help_open;
                    cx.notify();
                });
            },
        );
        let content = div().size_full().relative().flex().flex_col().bg(rgb(theme.ground))
            .text_color(rgb(theme.ink)).track_focus(&self.focus)
            .on_key_down(cx.listener(|home, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && home.settings_open {
                    home.settings_open = false;
                    home.settings_focus.focus(window, cx);
                    cx.notify();
                } else {
                    ui::tab(event, window, cx);
                }
            }))
            .child(
                div().h(px(52.)).flex_none().flex().items_center().pr_3()
                    .child(
                        div().h_full().flex_1().flex().items_center().pl(px(20.))
                            .text_size(px(15.)).font_weight(FontWeight::BOLD).child("Wireglass")
                            .when(client_titlebar, |title| {
                                title.on_mouse_down(MouseButton::Left, |event, window, _| {
                                    if event.click_count == 2 && window.window_controls().maximize {
                                        window.zoom_window();
                                    } else {
                                        window.start_window_move();
                                    }
                                })
                                .when(window.window_controls().window_menu, |title| {
                                    title.on_mouse_down(MouseButton::Right, |event, window, _| {
                                        window.show_window_menu(event.position);
                                    })
                                })
                            })
                    )
                    .child(ui::with_tooltip(gear, "Settings"))
                    .when(client_titlebar, |bar| bar.child(window_controls(window, theme)))
            )
            .child(
                div().id("home-content").min_h_0().flex_1().overflow_y_scroll()
                    .px(px(40.)).pt(px(14.)).pb_4()
                    .child(
                        div().flex().flex_col().items_center().text_center()
                            .child(ui::app_icon(theme, cx))
                            .child(div().mt(px(13.)).text_size(px(20.)).line_height(px(24.)).font_weight(FontWeight::BOLD).child("Mirror your iPhone or iPad"))
                            .child(div().mt(px(6.)).text_size(px(13.)).line_height(px(19.)).text_color(rgb(theme.muted))
                                .child("Its screen opens in its own window. Click and drag on it like a finger."))
                    )
                    .child(div().mt(px(21.)).px_3().pb(px(5.)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme.muted)).child("Devices"))
                    .child(self.device_list(theme, cx))
                    .child(
                        div().px_3().pt(px(6.)).flex().items_center().gap_1()
                            .when(!self.devices.is_empty(), |footer| {
                                footer.child(div().text_size(px(11.)).text_color(rgb(theme.muted)).child("Keep the device unlocked while mirroring."))
                            })
                            .child(help)
                    )
                    .when(self.help_open, |content| content.child(self.help(theme)))
            )
            .when(client_titlebar && !window.is_maximized(), |root| {
                root.child(div().absolute().inset(px(-3.)).children(ui::resize_handles()))
            })
            .when(self.settings_open, |root| {
                root.child(
                    div().absolute().top(px(48.)).right_3().occlude()
                        .child(ui::settings_panel(theme, cx)),
                )
            });
        window_frame(content, window, theme)
    }
}

fn device_glyph(tablet: bool, (top, bottom): (u32, u32)) -> Div {
    div()
        .size(px(32.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .bg(ui::gradient(top, bottom))
        .child(
            div()
                .w(px(if tablet { 16. } else { 12. }))
                .h(px(20.))
                .rounded(px(3.5))
                .border_1()
                .border_color(rgb(0xffffff))
                .flex()
                .justify_center()
                .pt(px(2.))
                .child(
                    div()
                        .w(px(if tablet { 1.5 } else { 4. }))
                        .h(px(1.5))
                        .rounded_full()
                        .bg(rgb(0xffffff)),
                ),
        )
}
