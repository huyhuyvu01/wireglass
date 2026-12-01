use crate::{
    backend::{Backend, Picture},
    protocol::{Command, Device, Event, State, Touch},
};
use gpui::{
    AnyElement, Bounds, Context, Corners, CursorStyle, FontWeight, MouseButton, Pixels, Point,
    Subscription, Window, canvas, div, fill, point, prelude::*, px, rgb, size,
};
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

const SHELL: u32 = 0x122023;
const SIDEBAR: u32 = 0x17282b;
const STAGE: u32 = 0x0d191c;
const PANEL: u32 = 0x203539;
const LINE: u32 = 0x30464a;
const INK: u32 = 0xe4efeb;
const MUTED: u32 = 0x9bb0ae;
const ACCENT: u32 = 0xbff28c;
const AMBER: u32 = 0xf0c77d;

struct Contact {
    x: u16,
    y: u16,
    sent: Instant,
}

#[derive(Clone, Copy)]
struct Screen {
    bounds: Bounds<Pixels>,
    rotation: i16,
}

pub struct Viewer {
    backend: Option<Backend>,
    demo: bool,
    devices: Vec<Device>,
    selected: Option<String>,
    session: u32,
    state: Option<State>,
    message: Option<String>,
    input_error: Option<String>,
    backend_failed: bool,
    picture: Option<Picture>,
    geometry: Option<(i16, u32, u32)>,
    screen: Rc<Cell<Option<Screen>>>,
    contact: Option<Contact>,
    _activation: Subscription,
}

impl Viewer {
    pub fn new(demo: bool, trace: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (backend, message) = match Backend::launch(demo, trace) {
            Ok(backend) => (Some(backend), None),
            Err(error) => (None, Some(error.to_string())),
        };
        if let Some(backend) = &backend {
            let wake = backend.wake.clone();
            cx.spawn_in(window, async move |view, cx| {
                while wake.recv().await.is_ok() {
                    if view
                        .update_in(cx, |view, window, cx| view.receive(window, cx))
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
        let activation = cx.observe_window_activation(window, |view, window, _| {
            if !window.is_window_active() {
                view.cancel_contact();
            }
        });
        Self {
            backend_failed: backend.is_none(),
            backend,
            demo,
            devices: Vec::new(),
            selected: None,
            session: 0,
            state: None,
            message,
            input_error: None,
            picture: None,
            geometry: None,
            screen: Rc::new(Cell::new(None)),
            contact: None,
            _activation: activation,
        }
    }

    fn receive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(backend) = &self.backend else { return };
        let updates = backend.drain();
        for event in updates.events {
            match event {
                Event::Hello { backend } => debug_assert!(!backend.is_empty()),
                Event::Devices { devices } => {
                    self.devices = devices;
                    if self.state.is_none() && !self.has_selected() {
                        self.selected = self.devices.first().map(|device| device.id.clone());
                    }
                    if self.demo && self.session == 0 && self.has_selected() {
                        self.start(cx);
                    }
                }
                Event::State {
                    session,
                    state,
                    message,
                    codec_profile,
                } if session == self.session => {
                    if state != State::Live {
                        self.clear_picture(window);
                    }
                    self.state = if state == State::Stopped {
                        None
                    } else {
                        Some(state)
                    };
                    self.message = message;
                    if state == State::Live {
                        self.input_error = None;
                        debug_assert!(codec_profile.is_some());
                    }
                }
                Event::Rotation {
                    session,
                    degrees,
                    width,
                    height,
                } if session == self.session => {
                    let geometry = (degrees, width, height);
                    if self.geometry != Some(geometry) {
                        self.cancel_contact();
                        self.screen.set(None);
                        self.geometry = Some(geometry);
                    }
                }
                Event::Error {
                    session,
                    stage,
                    code,
                    message,
                } if session.is_none() || session == Some(self.session) => {
                    if stage == "input" || stage == "protocol" {
                        self.input_error = Some(message);
                        self.cancel_contact();
                    } else {
                        self.clear_picture(window);
                        self.state = None;
                        self.message = Some(message);
                        self.backend_failed |= stage == "backend";
                        // Trust and Developer Mode errors are recoverable through the
                        // same Connect button after confirmation on the phone.
                        if code == "trust_required" || code == "developer_mode_required" {
                            self.input_error = None;
                        }
                    }
                }
                _ => {}
            }
        }
        if let Some(failure) = updates.failure {
            self.clear_picture(window);
            self.backend_failed = true;
            self.state = None;
            self.message = Some(failure);
        }
        if let Some(picture) = updates.latest
            && picture.session == self.session
            && self.state == Some(State::Live)
            && let Some(previous) = self.picture.replace(picture)
        {
            let _ = window.drop_image(previous.image);
        }
        cx.notify();
    }

    fn clear_picture(&mut self, window: &mut Window) {
        self.cancel_contact();
        self.screen.set(None);
        if let Some(previous) = self.picture.take() {
            let _ = window.drop_image(previous.image);
        }
        self.geometry = None;
    }

    fn has_selected(&self) -> bool {
        self.devices
            .iter()
            .any(|device| Some(&device.id) == self.selected.as_ref())
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        if !self.has_selected() || self.state.is_some() || self.backend_failed {
            return;
        }
        let Some(device) = self.selected.clone() else {
            return;
        };
        self.session = self.session.wrapping_add(1).max(1);
        self.state = Some(State::Connecting);
        self.message = None;
        self.input_error = None;
        self.send(Command::Start {
            session: self.session,
            device,
        });
        cx.notify();
    }

    fn stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_picture(window);
        self.send(Command::Stop {
            session: self.session,
        });
        self.session = self.session.wrapping_add(1).max(1);
        self.state = None;
        self.message = None;
        self.input_error = None;
        cx.notify();
    }

    fn send(&self, command: Command) {
        if let Some(backend) = &self.backend {
            let _ = backend.commands.send(command);
        }
    }

    fn send_touch(&self, phase: Touch, x: u16, y: u16) {
        self.send(Command::Touch {
            session: self.session,
            phase,
            x,
            y,
        });
    }

    fn cancel_contact(&mut self) {
        if let Some(contact) = self.contact.take() {
            self.send_touch(Touch::Cancel, contact.x, contact.y);
        }
    }

    fn touch(&mut self, phase: Touch, position: Point<Pixels>) {
        if self.demo || self.state != Some(State::Live) {
            return;
        }
        let Some(Screen { bounds, rotation }) = self.screen.get() else {
            return;
        };
        if matches!(phase, Touch::Down) {
            if !bounds.contains(&position) {
                return;
            }
            self.cancel_contact();
        } else if !self.contact.as_ref().is_some_and(|contact| {
            !matches!(phase, Touch::Move) || contact.sent.elapsed() >= Duration::from_millis(10)
        }) {
            return;
        }
        let x = f32::from(position.x - bounds.origin.x) / f32::from(bounds.size.width);
        let y = f32::from(position.y - bounds.origin.y) / f32::from(bounds.size.height);
        let (x, y) = hid_point(x, y, rotation);
        self.send_touch(phase, x, y);
        self.contact = match phase {
            Touch::Down | Touch::Move => Some(Contact {
                x,
                y,
                sent: Instant::now(),
            }),
            Touch::Up | Touch::Cancel => None,
        };
    }

    fn rotate(&mut self, direction: &'static str) {
        if self.state == Some(State::Live) && self.picture.is_some() {
            self.cancel_contact();
            self.send(Command::Rotate {
                session: self.session,
                direction,
            });
        }
    }

    fn status(&self) -> (&'static str, u32) {
        match self.state {
            Some(State::Live) if self.picture.is_some() && self.demo => ("Playing", ACCENT),
            Some(State::Live) if self.picture.is_some() => ("Live", ACCENT),
            Some(State::WaitingUsb) => ("Waiting for USB", AMBER),
            Some(State::TrustRequired | State::DeveloperModeRequired) => ("Action needed", AMBER),
            Some(State::PreparingImage) => ("Preparing device", AMBER),
            Some(_) => ("Connecting", AMBER),
            None if self.message.is_some() => ("Action needed", AMBER),
            None if self.has_selected() => ("Ready to connect", MUTED),
            None => ("No USB device", MUTED),
        }
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> gpui::Div {
        let mut sidebar = div()
            .w(px(218.))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(rgb(SIDEBAR))
            .border_r_1()
            .border_color(rgb(LINE))
            .p(px(18.))
            .gap(px(14.))
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(if self.demo {
                        "Playback source"
                    } else {
                        "USB devices"
                    }),
            );
        let mut devices = div()
            .id("device-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2();
        if self.devices.is_empty() {
            devices = devices.child(
                div()
                    .text_sm()
                    .text_color(rgb(MUTED))
                    .child("Connect an iPhone or iPad with a USB data cable."),
            );
        }
        for device in &self.devices {
            let id = device.id.clone();
            let selected = self.selected.as_ref() == Some(&id);
            let selectable = self.state.is_none();
            let description = match (&device.product, &device.os_version) {
                (Some(product), Some(os)) => {
                    let name = if product.starts_with("iPad") {
                        "iPadOS"
                    } else {
                        "iOS"
                    };
                    format!("{name} {os}")
                }
                _ if self.demo => "HEVC fixture".into(),
                _ => "USB".into(),
            };
            let details = match (device.trusted, &device.os_build) {
                (Some(false), _) => Some("Trust required".into()),
                (_, Some(build)) => Some(format!("Build {build}")),
                _ => None,
            };
            devices = devices.child(
                div()
                    .id(gpui::SharedString::from(id.clone()))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p(px(11.))
                    .rounded_md()
                    .bg(rgb(if selected { PANEL } else { SIDEBAR }))
                    .border_1()
                    .border_color(rgb(if selected { ACCENT } else { LINE }))
                    .when(selectable, |row| {
                        row.cursor_pointer().hover(|row| row.bg(rgb(PANEL)))
                    })
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .child(device.name.clone()),
                    )
                    .child(div().text_xs().text_color(rgb(MUTED)).child(description))
                    .children(
                        details
                            .map(|details| div().text_xs().text_color(rgb(MUTED)).child(details)),
                    )
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if view.state.is_none() {
                            view.selected = Some(id.clone());
                            view.message = None;
                            cx.notify();
                        }
                    })),
            );
        }
        sidebar = sidebar.child(devices);
        let can_start = self.has_selected() && !self.backend_failed;
        if self.state.is_some() {
            sidebar.child(
                button(
                    "stop",
                    if self.demo {
                        "Stop playback"
                    } else {
                        "Disconnect"
                    },
                    false,
                    true,
                )
                .on_click(cx.listener(|view, _, window, cx| view.stop(window, cx))),
            )
        } else {
            sidebar.child(
                button(
                    "start",
                    if self.demo {
                        "Play recording"
                    } else {
                        "Connect"
                    },
                    true,
                    can_start,
                )
                .on_click(cx.listener(|view, _, _, cx| view.start(cx))),
            )
        }
    }

    fn stage(&self, cx: &mut Context<Self>) -> AnyElement {
        let stage = div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .bg(rgb(STAGE))
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden();
        if let Some(Picture {
            image,
            width,
            height,
            rotation,
            ..
        }) = &self.picture
        {
            let image = image.clone();
            let (width, height, rotation) = (*width, *height, *rotation);
            let screen = self.screen.clone();
            stage
                .id("screen")
                .when(!self.demo, |stage| stage.cursor(CursorStyle::Crosshair))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|view, event: &gpui::MouseDownEvent, _, _| {
                        view.touch(Touch::Down, event.position);
                    }),
                )
                .on_mouse_move(cx.listener(|view, event: &gpui::MouseMoveEvent, _, _| {
                    view.touch(Touch::Move, event.position);
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|view, event: &gpui::MouseUpEvent, _, _| {
                        view.touch(Touch::Up, event.position);
                    }),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|view, _, _, _| view.cancel_contact()),
                )
                .child(
                    canvas(
                        move |bounds, _, _| {
                            let available_w = (f32::from(bounds.size.width) - 36.).max(1.);
                            let available_h = (f32::from(bounds.size.height) - 36.).max(1.);
                            let scale =
                                (available_w / width as f32).min(available_h / height as f32);
                            let width = px(width as f32 * scale);
                            let height = px(height as f32 * scale);
                            let fitted = Bounds {
                                origin: point(
                                    bounds.origin.x + (bounds.size.width - width) / 2.,
                                    bounds.origin.y + (bounds.size.height - height) / 2.,
                                ),
                                size: size(width, height),
                            };
                            screen.set(Some(Screen {
                                bounds: fitted,
                                rotation,
                            }));
                            fitted
                        },
                        move |_, fitted, window, _| {
                            window.paint_quad(fill(fitted, rgb(0x080e10)));
                            let _ = window.paint_image(fitted, Corners::default(), image, 0, false);
                        },
                    )
                    .size_full(),
                )
                .into_any_element()
        } else {
            let label = self.status().0;
            let detail = self.message.as_deref().unwrap_or(if self.state.is_some() {
                "Waiting for the first video frame."
            } else if self.has_selected() {
                "Select a device and connect to view its screen."
            } else {
                "When a device is attached, it will appear in the device picker."
            });
            stage
                .child(
                    div()
                        .max_w(px(370.))
                        .mx_6()
                        .p_6()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_3()
                        .text_center()
                        .child(
                            div()
                                .w(px(36.))
                                .h(px(54.))
                                .border_2()
                                .border_color(rgb(LINE))
                                .rounded_lg()
                                .flex()
                                .items_end()
                                .justify_center()
                                .pb(px(6.))
                                .child(div().w(px(12.)).h(px(2.)).rounded_full().bg(rgb(ACCENT))),
                        )
                        .child(
                            div()
                                .text_lg()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(label),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(MUTED))
                                .child(detail.to_owned()),
                        ),
                )
                .into_any_element()
        }
    }
}

fn button(
    id: &'static str,
    label: &'static str,
    primary: bool,
    active: bool,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .rounded_md()
        .border_1()
        .border_color(rgb(if active && primary { ACCENT } else { LINE }))
        .bg(rgb(if active && primary { ACCENT } else { PANEL }))
        .text_color(rgb(if !active {
            MUTED
        } else if primary {
            STAGE
        } else {
            INK
        }))
        .font_weight(FontWeight::SEMIBOLD)
        .text_sm()
        .px_3()
        .py_2()
        .text_center()
        .when(active, |button| {
            button
                .cursor_pointer()
                .hover(move |button| button.bg(rgb(if primary { 0xd4ffac } else { 0x30494b })))
        })
        .child(label)
}

impl Render for Viewer {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (status, accent) = self.status();
        let video = self.picture.as_ref().map(|frame| {
            let dimensions = match self.geometry {
                Some((_, width, height)) if width > 0 && height > 0 => {
                    format!("{width} × {height}")
                }
                _ => format!("{} × {}", frame.width, frame.height),
            };
            format!("{}  ·  {dimensions}", frame.codec.to_uppercase())
        });
        let rotating = self.picture.is_some() && self.state == Some(State::Live);
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(SHELL))
            .text_color(rgb(INK))
            .child(
                div()
                    .h(px(56.))
                    .flex_none()
                    .px(px(18.))
                    .flex()
                    .items_center()
                    .gap_3()
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .child(
                        div()
                            .w(px(26.))
                            .h(px(26.))
                            .rounded_md()
                            .bg(rgb(ACCENT))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .w(px(11.))
                                    .h(px(15.))
                                    .border_2()
                                    .border_color(rgb(STAGE))
                                    .rounded_sm(),
                            ),
                    )
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Wireglass"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.sidebar(cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .h(px(55.))
                                    .px(px(18.))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .border_b_1()
                                    .border_color(rgb(LINE))
                                    .child(
                                        div()
                                            .text_base()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("Viewer"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .gap_2()
                                            .child(
                                                button(
                                                    "rotate-left",
                                                    "Rotate left",
                                                    false,
                                                    rotating,
                                                )
                                                .on_click(
                                                    cx.listener(|view, _, _, _| {
                                                        view.rotate("left")
                                                    }),
                                                ),
                                            )
                                            .child(
                                                button(
                                                    "rotate-right",
                                                    "Rotate right",
                                                    false,
                                                    rotating,
                                                )
                                                .on_click(cx.listener(|view, _, _, _| {
                                                    view.rotate("right")
                                                })),
                                            ),
                                    ),
                            )
                            .child(self.stage(cx))
                            .children(self.input_error.as_ref().map(|message| {
                                div()
                                    .px_4()
                                    .py_2()
                                    .text_sm()
                                    .text_color(rgb(AMBER))
                                    .child(message.clone())
                            }))
                            .child(
                                div()
                                    .h(px(38.))
                                    .flex_none()
                                    .px(px(18.))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .border_t_1()
                                    .border_color(rgb(LINE))
                                    .text_xs()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                div().size(px(7.)).rounded_full().bg(rgb(accent)),
                                            )
                                            .child(div().text_color(rgb(MUTED)).child(status)),
                                    )
                                    .children(
                                        video
                                            .map(|video| div().text_color(rgb(MUTED)).child(video)),
                                    ),
                            ),
                    ),
            )
    }
}

fn hid_point(x: f32, y: f32, rotation: i16) -> (u16, u16) {
    let (x, y) = match rotation.rem_euclid(360) {
        90 => (y, 1. - x),
        180 => (1. - x, 1. - y),
        270 => (1. - y, x),
        _ => (x, y),
    };
    let convert = |value: f32| (value.clamp(0., 1.) * f32::from(u16::MAX)).round() as u16;
    (convert(x), convert(y))
}

#[cfg(test)]
mod tests {
    use super::hid_point;

    #[test]
    fn inverse_rotation_maps_corners_to_native_touch_space() {
        assert_eq!(hid_point(0., 0., 0), (0, 0));
        assert_eq!(hid_point(0., 0., 90), (0, 65535));
        assert_eq!(hid_point(0., 0., 180), (65535, 65535));
        assert_eq!(hid_point(0., 0., -90), (65535, 0));
        assert_eq!(hid_point(1.12, -0.12, 90), (0, 0));
        assert_eq!(hid_point(0.25, 0.75, 90), (49151, 49151));
    }
}
