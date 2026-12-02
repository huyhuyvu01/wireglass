use crate::{
    backend::Picture,
    home::Home,
    input::{Edge, Screen, wheel_steps},
    protocol::{Command, Device, Event, State, Touch},
    ui::{self, DARK, Preferences},
};
use gpui::{
    Animation, AnimationExt, App, Bounds, BoxShadow, Context, Corners, Div, Entity, FocusHandle,
    FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render,
    RenderImage, ResizeEdge, ScrollWheelEvent, Size, Subscription, Window,
    WindowBackgroundAppearance, WindowBounds, WindowControlArea, WindowDecorations, WindowOptions,
    canvas, div, fill, linear_color_stop, linear_gradient, point, prelude::*, px, rgb, rgba, size,
};
use image::{Frame, RgbaImage, imageops};
use smallvec::smallvec;
use std::{
    cell::Cell,
    rc::Rc,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

const OUTER_MARGIN: f32 = 12.;
const TOOLBAR_HEIGHT: f32 = 40.;
const HINT_HEIGHT: f32 = 18.;
const SETTINGS_SPACE: f32 = 140.;
const MIN_WIDTH: f32 = 256.;
const MIN_HEIGHT: f32 = 220.;

#[derive(Clone, Copy)]
enum Contact {
    Direct { point: (u16, u16), sent: Instant },
    Edge(EdgePress),
}

#[derive(Clone, Copy)]
struct EdgePress {
    edge: Edge,
    start: Point<Pixels>,
    started: Instant,
    tap: Option<(u16, u16)>,
    moved: bool,
}

#[derive(Clone, Copy)]
struct SettingsResize {
    original: Size<Pixels>,
    expanded: Size<Pixels>,
}

pub struct Viewer {
    commands: mpsc::Sender<Command>,
    demo: bool,
    tablet: bool,
    session: u32,
    state: State,
    ready: bool,
    rotation_pending: bool,
    geometry: Option<(i16, u32, u32)>,
    input_error: Option<String>,
    picture: Picture,
    blurred: Option<Arc<RenderImage>>,
    screen: Rc<Cell<Option<Screen>>>,
    contact: Option<Contact>,
    settings_open: bool,
    settings_resize: Option<SettingsResize>,
    hover_hint: Option<&'static str>,
    focus: FocusHandle,
    settings_focus: FocusHandle,
    pending_zoom: Option<(Point<Pixels>, f32)>,
    zoom_scheduled: bool,
    _activation: Subscription,
    _window_bounds: Subscription,
    _preferences: Subscription,
}

impl Viewer {
    pub fn window_options(display_size: (u32, u32), tablet: bool, cx: &App) -> WindowOptions {
        let display = cx.primary_display();
        let limit = display
            .as_ref()
            .map(|display| display.visible_bounds().size);
        let bounds = Bounds::centered(
            display.as_ref().map(|display| display.id()),
            window_size(
                display_size,
                tablet,
                if tablet { 831. } else { 705. },
                limit,
            ),
            cx,
        );
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(MIN_WIDTH), px(MIN_HEIGHT))),
            titlebar: None,
            window_decorations: Some(WindowDecorations::Client),
            window_background: WindowBackgroundAppearance::Transparent,
            app_id: Some("io.wireglass.desktop".into()),
            ..Default::default()
        }
    }

    pub fn new(
        home: Entity<Home>,
        device: &Device,
        commands: mpsc::Sender<Command>,
        demo: bool,
        picture: Picture,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let session = picture.session;
        let serial = device.id.clone();
        cx.on_release(move |view, cx| {
            view.cancel_contact();
            home.update(cx, |home, cx| home.end_session(&serial, session, cx));
        })
        .detach();
        window.set_window_title(&format!("{} — Wireglass", device.name));
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        Self {
            commands,
            demo,
            tablet: device.is_tablet(),
            session,
            state: State::Live,
            ready: true,
            rotation_pending: false,
            geometry: None,
            input_error: None,
            picture,
            blurred: None,
            screen: Rc::new(Cell::new(None)),
            contact: None,
            settings_open: false,
            settings_resize: None,
            hover_hint: None,
            focus,
            settings_focus: cx.focus_handle(),
            pending_zoom: None,
            zoom_scheduled: false,
            _activation: cx.observe_window_activation(window, |view, window, _| {
                if !window.is_window_active() {
                    view.cancel_contact();
                }
            }),
            _window_bounds: cx.observe_window_bounds(window, |view, window, _| {
                // Keep the user's chosen size if they resize or maximize with Settings open.
                if let Some(resize) = view.settings_resize {
                    let current = window.viewport_size();
                    let at_original = same_size(current, resize.original);
                    let at_expanded = same_size(current, resize.expanded);
                    if window.is_fullscreen()
                        || window.is_maximized()
                        || !(at_expanded || (view.settings_open && at_original))
                    {
                        view.settings_resize = None;
                    }
                }
            }),
            _preferences: cx.observe_global::<Preferences>(|view, cx| {
                if !cx.global::<Preferences>().settings.wheel_zoom {
                    view.pending_zoom = None;
                }
                cx.notify();
            }),
        }
    }

    pub fn receive(
        &mut self,
        events: Vec<Event>,
        latest: Option<Picture>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for event in events {
            match event {
                Event::State { session, state, .. } if session == self.session => {
                    self.state = state;
                    if state != State::Live {
                        self.ready = false;
                        self.geometry = None;
                        self.cancel_contact();
                        self.input_error = None;
                        self.screen.set(None);
                        if state == State::WaitingUsb && self.blurred.is_none() {
                            self.freeze_frame(window, cx);
                        }
                    }
                }
                Event::Rotation {
                    session,
                    degrees,
                    width,
                    height,
                } if session == self.session => {
                    let geometry = Some((degrees, width, height));
                    if self.geometry != geometry {
                        self.geometry = geometry;
                        self.rotation_pending = true;
                        self.cancel_contact();
                        self.screen.set(None);
                    }
                }
                Event::Error {
                    session,
                    stage,
                    message,
                    ..
                } if session.is_none_or(|session| session == self.session)
                    && matches!(stage.as_str(), "input" | "protocol" | "session_option") =>
                {
                    self.input_error = Some(message);
                    self.cancel_contact();
                }
                _ => {}
            }
        }
        if let Some(picture) =
            latest.filter(|picture| picture.session == self.session && self.state == State::Live)
        {
            if picture.display_size != self.picture.display_size
                || picture.rotation != self.picture.rotation
            {
                self.cancel_contact();
                self.screen.set(None);
                let old = self.picture.display_size;
                if (old.0 > old.1) != (picture.display_size.0 > picture.display_size.1) {
                    self.resize_for_rotation(picture.display_size, window, cx);
                }
            }
            self.ready = true;
            self.rotation_pending = false;
            let _ = window.drop_image(std::mem::replace(&mut self.picture, picture).image);
            if let Some(blurred) = self.blurred.take() {
                let _ = window.drop_image(blurred);
            }
        }
        cx.notify();
    }

    fn freeze_frame(&mut self, window: &Window, cx: &mut Context<Self>) {
        let frame = self.picture.image.clone();
        let frame_id = frame.id;
        let (width, height) = (self.picture.width, self.picture.height);
        let blur = cx.background_executor().spawn(async move {
            let raw = frame.as_bytes(0)?.to_vec();
            let pixels = RgbaImage::from_raw(width, height, raw)?;
            let scale = 160. / width.max(height) as f32;
            let resized = imageops::resize(
                &pixels,
                (width as f32 * scale).max(1.) as u32,
                (height as f32 * scale).max(1.) as u32,
                imageops::FilterType::Triangle,
            );
            let blurred = imageops::blur(&resized, 4.);
            Some(Arc::new(RenderImage::new(smallvec![Frame::new(blurred)])))
        });
        cx.spawn_in(window, async move |view, cx| {
            if let Some(blurred) = blur.await {
                let _ = view.update_in(cx, |view, _, cx| {
                    if !view.ready && view.picture.image.id == frame_id && view.blurred.is_none() {
                        view.blurred = Some(blurred);
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    fn resize_for_rotation(&self, display_size: (u32, u32), window: &mut Window, cx: &App) {
        let viewport = window.viewport_size();
        let old = size(
            viewport.width,
            viewport.height - self.settings_extra(window),
        );
        let long_side = (f32::from(old.width) - horizontal_chrome(self.tablet))
            .max(f32::from(old.height) - vertical_chrome(self.tablet));
        let limit = window.display(cx).map(|display| {
            let visible = display.visible_bounds();
            let bounds = window.bounds();
            size(
                visible.right() - bounds.origin.x,
                visible.bottom() - bounds.origin.y,
            )
            .max(&size(px(MIN_WIDTH), px(MIN_HEIGHT)))
        });
        if !window.is_fullscreen() {
            window.resize(window_size(display_size, self.tablet, long_side, limit));
        }
    }

    fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }

    fn send_touch(&self, phase: Touch, (x, y): (u16, u16)) {
        self.send(Command::Touch {
            session: self.session,
            phase,
            x,
            y,
        });
    }

    fn cancel_contact(&mut self) {
        self.pending_zoom = None;
        if let Some(Contact::Direct { point, .. }) = self.contact.take() {
            self.send_touch(Touch::Cancel, point);
        }
    }

    fn direct_contact(&mut self, phase: Touch, point: (u16, u16)) {
        self.send_touch(phase, point);
        self.contact = Some(Contact::Direct {
            point,
            sent: Instant::now(),
        });
    }

    fn begin_touch(&mut self, position: Point<Pixels>, window: &Window, cx: &mut Context<Self>) {
        if self.demo || !self.ready {
            return;
        }
        let Some(screen) = self.screen.get() else {
            return;
        };
        self.cancel_contact();
        let inside = screen.contains(position);
        if let Some(edge) = screen.edge(position) {
            let started = Instant::now();
            self.contact = Some(Contact::Edge(EdgePress {
                edge,
                start: position,
                started,
                tap: inside.then(|| screen.hid(position)),
                moved: false,
            }));
            // A stationary press inside the image can still become an iOS long press.
            if inside {
                let timer = cx.background_executor().timer(Duration::from_millis(280));
                cx.spawn_in(window, async move |view, cx| {
                    timer.await;
                    let _ = view.update_in(cx, |view, _, _| {
                        if let Some(Contact::Edge(press)) = view.contact
                            && press.started == started
                            && !press.moved
                            && let Some(point) = press.tap
                        {
                            view.direct_contact(Touch::Down, point);
                        }
                    });
                })
                .detach();
            }
        } else if inside {
            self.direct_contact(Touch::Down, screen.hid(position));
        }
    }

    fn move_touch(&mut self, position: Point<Pixels>) {
        let Some(screen) = self.screen.get() else {
            return;
        };
        match self.contact {
            Some(Contact::Direct { sent, .. }) if sent.elapsed() >= Duration::from_millis(10) => {
                self.direct_contact(Touch::Move, screen.hid(position));
            }
            Some(Contact::Edge(mut press)) => {
                let (forward, sideways) = press.edge.travel(press.start, position);
                if forward.abs().max(sideways) >= 12. && forward <= sideways * 0.75 {
                    self.contact = None;
                    if let Some(point) = press.tap {
                        self.direct_contact(Touch::Down, point);
                        self.direct_contact(Touch::Move, screen.hid(position));
                    }
                } else if !press.moved && forward.abs().max(sideways) >= 6. {
                    press.moved = true;
                    self.contact = Some(Contact::Edge(press));
                }
            }
            _ => {}
        }
    }

    fn end_touch(&mut self, position: Point<Pixels>, outside_stage: bool) {
        let Some(screen) = self.screen.get() else {
            self.cancel_contact();
            return;
        };
        match self.contact.take() {
            Some(Contact::Direct { point, .. }) if outside_stage => {
                self.send_touch(Touch::Cancel, point);
            }
            Some(Contact::Direct { .. }) => self.send_touch(Touch::Up, screen.hid(position)),
            Some(Contact::Edge(press)) => {
                let (forward, sideways) = press.edge.travel(press.start, position);
                if press.edge.reached(screen, forward, sideways) {
                    self.navigate(press.edge, Some(press.start));
                } else if let Some(point) = press.tap
                    && !outside_stage
                    && (!press.moved || forward.abs().max(sideways) >= 6.)
                {
                    self.send_touch(Touch::Down, point);
                    self.send_touch(Touch::Up, screen.hid(position));
                }
            }
            None => {}
        }
    }

    fn navigate(&mut self, edge: Edge, start: Option<Point<Pixels>>) {
        if self.demo || !self.ready {
            return;
        }
        let Some(screen) = self.screen.get() else {
            return;
        };
        self.cancel_contact();
        let session = self.session;
        self.send(match edge {
            Edge::Bottom => Command::Home { session },
            Edge::Left | Edge::Right => {
                let [start, end] = screen.navigation_swipe(edge, start);
                Command::Swipe {
                    session,
                    start,
                    end,
                }
            }
        });
    }

    fn queue_zoom(&mut self, event: &ScrollWheelEvent, window: &Window, cx: &mut Context<Self>) {
        if !cx.global::<Preferences>().settings.wheel_zoom
            || self.demo
            || !self.ready
            || self.contact.is_some()
            || !self
                .screen
                .get()
                .is_some_and(|screen| screen.contains(event.position))
        {
            return;
        }
        let steps = wheel_steps(event.delta);
        if steps == 0. || !steps.is_finite() {
            return;
        }
        cx.stop_propagation();
        let queued = self.pending_zoom.map_or(0., |(_, steps)| steps);
        self.pending_zoom = Some((event.position, (queued + steps).clamp(-4., 4.)));
        if self.zoom_scheduled {
            return;
        }
        self.zoom_scheduled = true;
        let executor = cx.background_executor().clone();
        cx.spawn_in(window, async move |view, cx| {
            let mut delay = Duration::from_millis(16);
            loop {
                executor.timer(delay).await;
                if view.update_in(cx, |view, _, _| view.flush_zoom()).ok() != Some(true) {
                    break;
                }
                // Batch a spinning wheel while the device finishes the previous pinch.
                delay = Duration::from_millis(120);
            }
        })
        .detach();
    }

    fn flush_zoom(&mut self) -> bool {
        let Some((position, steps)) = self.pending_zoom.take() else {
            self.zoom_scheduled = false;
            return false;
        };
        if let Some(screen) = self.screen.get()
            && screen.contains(position)
            && steps.abs() >= 0.05
        {
            self.send(Command::Pinch {
                session: self.session,
                fingers: screen.pinch(position, steps),
            });
        }
        true
    }

    fn rotate(&mut self, direction: &'static str) {
        if self.ready {
            self.cancel_contact();
            self.send(Command::Rotate {
                session: self.session,
                direction,
            });
        }
    }

    fn settings_extra(&self, window: &Window) -> Pixels {
        // Reserve the added space until the window manager applies the restore size.
        let current = window.viewport_size();
        self.settings_resize
            .filter(|resize| same_size(current, resize.expanded))
            .map_or(px(0.), |resize| current.height - resize.original.height)
    }

    fn settings_resize_for(&self, window: &Window, cx: &App) -> Option<SettingsResize> {
        // Wayland does not expose the window's actual desktop coordinates.
        if window.is_maximized() || window.is_fullscreen() || cx.compositor_name() == "Wayland" {
            return None;
        }
        let original = window.viewport_size();
        let extra = settings_space(original.width);
        let room = window.display(cx)?.visible_bounds().bottom() - window.bounds().bottom();
        if room < extra {
            return None;
        }
        let stage = Bounds::new(
            point(px(0.), px(0.)),
            size(
                original.width,
                original.height - px(TOOLBAR_HEIGHT + HINT_HEIGHT),
            ),
        );
        let screen = fitted_display(stage, self.picture.display_size, self.tablet);
        let gutter = stage.bottom() - screen.bottom() - px(bezel(self.tablet));
        if self.input_error.is_none() && gutter >= extra {
            return None;
        }
        Some(SettingsResize {
            original,
            expanded: size(original.width, original.height + extra),
        })
    }

    fn toggle_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_contact();
        self.settings_open = !self.settings_open;
        self.hover_hint = None;
        if self.settings_open {
            self.settings_resize = self
                .settings_resize
                .or_else(|| self.settings_resize_for(window, cx));
            if let Some(resize) = self.settings_resize {
                window.resize(resize.expanded);
            }
        } else if let Some(resize) = self.settings_resize {
            window.resize(resize.original);
        }
        cx.notify();
    }

    fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_focus.focus(window, cx);
        self.toggle_settings(window, cx);
    }

    fn key_down(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        if key == "escape" {
            if self.settings_open {
                self.close_settings(window, cx);
            } else {
                self.cancel_contact();
            }
        } else if modifiers.control && modifiers.shift && !event.is_held {
            let action = match key {
                "b" => MirrorAction::Back,
                "h" => MirrorAction::Home,
                "f" => MirrorAction::Forward,
                "left" => MirrorAction::RotateLeft,
                "right" => MirrorAction::RotateRight,
                "d" => MirrorAction::Disconnect,
                _ => return,
            };
            self.perform(action, window, cx);
            cx.stop_propagation();
        } else {
            ui::tab(event, window, cx);
        }
    }

    fn perform(&mut self, action: MirrorAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            MirrorAction::Back => self.navigate(Edge::Left, None),
            MirrorAction::Home => self.navigate(Edge::Bottom, None),
            MirrorAction::Forward => self.navigate(Edge::Right, None),
            MirrorAction::RotateLeft => self.rotate("left"),
            MirrorAction::RotateRight => self.rotate("right"),
            MirrorAction::Settings => self.toggle_settings(window, cx),
            MirrorAction::Disconnect => {
                self.cancel_contact();
                window.remove_window();
            }
        }
    }

    fn stage(&self, cx: &Context<Self>) -> impl IntoElement {
        let screen = self.screen.clone();
        let ready = self.ready;
        let input_ready = ready && !self.rotation_pending;
        let tablet = self.tablet;
        let image = self.blurred.as_ref().unwrap_or(&self.picture.image).clone();
        let display_size = self.picture.display_size;
        let rotation = self.picture.rotation;
        div()
            .id("mirror")
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .on_scroll_wheel(cx.listener(|view, event, window, cx| view.queue_zoom(event, window, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(|view, event: &MouseDownEvent, window, cx| {
                view.focus.focus(window, cx);
                view.begin_touch(event.position, window, cx);
            }))
            .on_mouse_move(cx.listener(|view, event: &MouseMoveEvent, _, _| view.move_touch(event.position)))
            .on_mouse_up(MouseButton::Left, cx.listener(|view, event: &MouseUpEvent, _, _| {
                view.end_touch(event.position, false);
            }))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|view, event: &MouseUpEvent, _, _| {
                view.end_touch(event.position, true);
            }))
            .child(canvas(
                move |bounds, _, _| {
                    let fitted = fitted_display(bounds, display_size, tablet);
                    screen.set(input_ready.then_some(Screen {
                        bounds: fitted,
                        rotation,
                        corner_radius: screen_radius(fitted, tablet),
                    }));
                    fitted
                },
                move |_, fitted, window, _| paint_device(window, fitted, tablet, image, ready),
            ).size_full())
            .when(!ready, |stage| {
                let (title, detail) = match self.state {
                    State::WaitingUsb => (
                        "Waiting for USB",
                        "Plug the cable back in and unlock your device. Mirroring resumes automatically.",
                    ),
                    State::PreparingImage => ("Preparing device", "The Apple developer image is being prepared."),
                    _ => ("Reconnecting…", "Waiting for the device to resume mirroring."),
                };
                stage.child(
                    div().absolute().inset_0().flex().items_center().justify_center().px(px(32.))
                        .child(
                            div().flex().flex_col().items_center().text_center().max_w(px(235.))
                                .child(ui::icon("spinner", 26., rgb(0xf4f4f6)))
                                .child(div().mt(px(14.)).text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).child(title))
                                .child(div().mt(px(6.)).text_size(px(13.)).line_height(px(19.)).text_color(rgb(0xc4c4c8)).child(detail))
                        )
                )
            })
    }

    fn mini_button(
        &self,
        action: MirrorAction,
        name: &'static str,
        label: &'static str,
        enabled: bool,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        let glyph = ui::icon(
            name,
            17.,
            rgba(if enabled { 0xffffffc7 } else { 0xffffff47 }),
        );
        if !enabled {
            return div()
                .id(name)
                .size(px(34.))
                .flex()
                .items_center()
                .justify_center()
                .child(glyph);
        }
        let view = cx.weak_entity();
        let mut button = ui::button(name)
            .size(px(34.))
            .hover(|style| style.bg(rgba(0xffffff20)))
            .active(|style| style.bg(rgba(0xffffff30)))
            .on_hover(cx.listener(move |view, hovered: &bool, _, cx| {
                if *hovered {
                    view.hover_hint = Some(label);
                } else if view.hover_hint == Some(label) {
                    view.hover_hint = None;
                }
                cx.notify();
            }))
            .child(glyph);
        if matches!(action, MirrorAction::Settings) {
            button = button
                .track_focus(&self.settings_focus)
                .when(self.settings_open, |button| button.bg(rgba(0xffffff20)));
        }
        if matches!(action, MirrorAction::RotateRight) {
            button = button.on_aux_click(cx.listener(|view, event: &gpui::ClickEvent, _, _| {
                if event.is_right_click() {
                    view.rotate("left");
                }
            }));
        }
        ui::activate(button, move |window, cx| {
            let _ = view.update(cx, |view, cx| view.perform(action, window, cx));
        })
    }

    fn toolbar(&self, cx: &Context<Self>) -> Div {
        let navigate = self.ready && !self.demo;
        div()
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .h(px(TOOLBAR_HEIGHT))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .p(px(2.))
                    .border_1()
                    .border_color(rgba(0xffffff35))
                    .rounded_full()
                    .bg(rgba(0x252527ed))
                    .shadow_md()
                    .child(self.mini_button(
                        MirrorAction::Back,
                        "back",
                        "Back · Ctrl+Shift+B",
                        navigate,
                        cx,
                    ))
                    .child(self.mini_button(
                        MirrorAction::Home,
                        "home",
                        "Home · Ctrl+Shift+H",
                        navigate,
                        cx,
                    ))
                    .child(self.mini_button(
                        MirrorAction::Forward,
                        "forward",
                        "Forward · Ctrl+Shift+F",
                        navigate,
                        cx,
                    ))
                    .child(self.mini_button(
                        MirrorAction::RotateRight,
                        "rotate",
                        "Rotate · Ctrl+Shift+← / →",
                        self.ready,
                        cx,
                    ))
                    .child(div().mx(px(3.)).w(px(1.)).h(px(16.)).bg(rgba(0xffffff29)))
                    .child(self.mini_button(
                        MirrorAction::Settings,
                        "settings",
                        "Settings",
                        true,
                        cx,
                    ))
                    .child(self.mini_button(
                        MirrorAction::Disconnect,
                        "disconnect",
                        "Disconnect · Ctrl+Shift+D",
                        true,
                        cx,
                    )),
            )
    }

    fn footer(&self, height: Pixels, cx: &Context<Self>) -> Div {
        div()
            .w_full()
            .flex_none()
            .children(self.input_error.as_ref().map(|message| {
                div().flex().justify_center().px_3().pb_2().child(
                    div()
                        .id("mirror-warning")
                        .w(px(300.))
                        .max_w_full()
                        .max_h(height * 0.25)
                        .overflow_y_scroll()
                        .p_3()
                        .text_center()
                        .text_size(px(12.))
                        .text_color(rgb(0xffd491))
                        .bg(rgb(DARK.ground))
                        .rounded(px(12.))
                        .child(message.clone()),
                )
            }))
            .child(self.toolbar(cx))
            .child(
                div()
                    .h(px(HINT_HEIGHT))
                    .flex()
                    .items_center()
                    .justify_center()
                    .children(self.hover_hint.map(|hint| {
                        div()
                            .px_2()
                            .rounded_full()
                            .bg(rgb(DARK.ground))
                            .text_size(px(11.))
                            .line_height(px(16.))
                            .child(hint)
                    })),
            )
    }

    fn settings_panel(&self, viewport: Size<Pixels>, extra: Pixels, cx: &App) -> Div {
        let controls = px(TOOLBAR_HEIGHT + HINT_HEIGHT);
        let max_height = if extra > px(0.) {
            extra - px(8.)
        } else {
            // Leave part of the mirror visible in a compact window. The panel can scroll.
            (viewport.height - controls - px(44.))
                .max(px(0.))
                .min(settings_space(viewport.width) - px(8.))
        };
        let wrapper = div()
            .absolute()
            .left_3()
            .right_3()
            .flex()
            .justify_center()
            .child(
                div()
                    .id("mirror-settings")
                    .occlude()
                    .max_w_full()
                    .max_h(max_height)
                    .overflow_y_scroll()
                    .child(ui::settings_panel(&DARK, cx))
                    .with_animation(
                        "settings-fade",
                        Animation::new(Duration::from_millis(200)),
                        |panel, progress| panel.opacity(progress),
                    ),
            );
        if extra > px(0.) {
            wrapper.top(viewport.height - extra)
        } else {
            wrapper.bottom(controls + px(8.))
        }
    }
}

#[derive(Clone, Copy)]
enum MirrorAction {
    Back,
    Home,
    Forward,
    RotateLeft,
    RotateRight,
    Settings,
    Disconnect,
}

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let extra = self.settings_extra(window);
        let viewport = window.viewport_size();
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .text_color(rgb(DARK.ink))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .child(self.stage(cx))
            .child(self.footer(viewport.height - extra, cx))
            .child(div().flex_none().h(extra))
            .child(
                div()
                    .id("drag")
                    .absolute()
                    .top(px(5.))
                    .left(px(10.))
                    .right(px(10.))
                    .h(px(14.))
                    .window_control_area(WindowControlArea::Drag)
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        cx.stop_propagation();
                        window.start_window_move();
                    }),
            )
            .children(resize_handles())
            .when(self.settings_open, |root| {
                root.child(self.settings_panel(viewport, extra, cx))
            })
    }
}

fn resize_handles() -> [Div; 4] {
    [
        div()
            .absolute()
            .top_0()
            .left_2()
            .right_2()
            .h(px(5.))
            .on_mouse_down(MouseButton::Left, |_, window, _| {
                window.start_window_resize(ResizeEdge::Top)
            }),
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .left_0()
            .w(px(5.))
            .on_mouse_down(MouseButton::Left, |_, window, _| {
                window.start_window_resize(ResizeEdge::Left)
            }),
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .right_0()
            .w(px(5.))
            .on_mouse_down(MouseButton::Left, |_, window, _| {
                window.start_window_resize(ResizeEdge::Right)
            }),
        div()
            .absolute()
            .bottom_0()
            .left_2()
            .right_2()
            .h(px(5.))
            .on_mouse_down(MouseButton::Left, |_, window, _| {
                window.start_window_resize(ResizeEdge::Bottom)
            }),
    ]
}

fn same_size(a: Size<Pixels>, b: Size<Pixels>) -> bool {
    f32::from(a.width - b.width).abs() <= 1. && f32::from(a.height - b.height).abs() <= 1.
}

fn settings_space(width: Pixels) -> Pixels {
    // Reserve up to one extra line per description when the panel is narrow.
    px(SETTINGS_SPACE + if width < px(324.) { 34. } else { 0. })
}

fn bezel(tablet: bool) -> f32 {
    if tablet { 14. } else { 9. }
}

fn horizontal_chrome(tablet: bool) -> f32 {
    2. * (OUTER_MARGIN + bezel(tablet))
}

fn vertical_chrome(tablet: bool) -> f32 {
    horizontal_chrome(tablet) + TOOLBAR_HEIGHT + HINT_HEIGHT
}

fn window_size(
    (width, height): (u32, u32),
    tablet: bool,
    long_side: f32,
    limit: Option<Size<Pixels>>,
) -> Size<Pixels> {
    let width = width.max(1) as f32;
    let height = height.max(1) as f32;
    let horizontal = horizontal_chrome(tablet);
    let vertical = vertical_chrome(tablet);
    let mut scale = long_side / width.max(height);
    if let Some(limit) = limit {
        scale = scale.min(((f32::from(limit.width) - horizontal - 16.) / width).max(0.));
        scale = scale.min(((f32::from(limit.height) - vertical - 16.) / height).max(0.));
    }
    size(
        px((width * scale + horizontal).round().max(MIN_WIDTH)),
        px((height * scale + vertical).round().max(MIN_HEIGHT)),
    )
}

fn fitted_display(
    bounds: Bounds<Pixels>,
    (width, height): (u32, u32),
    tablet: bool,
) -> Bounds<Pixels> {
    let padding = horizontal_chrome(tablet);
    let available_w = (f32::from(bounds.size.width) - padding).max(1.);
    let available_h = (f32::from(bounds.size.height) - padding).max(1.);
    let scale = (available_w / width as f32).min(available_h / height as f32);
    Bounds::centered_at(
        bounds.center(),
        size(px(width as f32 * scale), px(height as f32 * scale)),
    )
}

fn screen_radius(display: Bounds<Pixels>, tablet: bool) -> Pixels {
    display.size.width.min(display.size.height) * if tablet { 0.038 } else { 0.135 }
}

fn paint_device(
    window: &mut Window,
    display: Bounds<Pixels>,
    tablet: bool,
    image: Arc<RenderImage>,
    ready: bool,
) {
    let radius = screen_radius(display, tablet);
    let shell = display.dilate(px(bezel(tablet)));
    let shell_radius = radius + px(bezel(tablet));
    window.paint_shadows(
        shell,
        Corners::all(shell_radius),
        &[BoxShadow {
            color: rgba(0x00000037).into(),
            offset: point(px(0.), px(5.)),
            blur_radius: px(12.),
            spread_radius: px(0.),
        }],
    );
    window.paint_quad(
        fill(
            shell,
            linear_gradient(
                155.,
                linear_color_stop(rgb(0x9c9fa5), 0.),
                linear_color_stop(rgb(0x3b3c40), 1.),
            ),
        )
        .corner_radii(Corners::all(shell_radius)),
    );
    window.paint_quad(
        fill(shell.inset(px(2.)), rgb(0x000000)).corner_radii(Corners::all(shell_radius - px(2.))),
    );
    let corners = Corners::all(radius);
    let _ = window.paint_image(display, corners, image, 0, false);
    if !ready {
        window.paint_quad(fill(display, rgba(0x10101496)).corner_radii(corners));
    }
}
