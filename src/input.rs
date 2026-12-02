use crate::protocol::TouchPath;
use gpui::{Bounds, Pixels, Point, ScrollDelta};

#[derive(Clone, Copy)]
pub struct Screen {
    pub bounds: Bounds<Pixels>,
    pub rotation: i16,
    pub corner_radius: Pixels,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Bottom,
    Left,
    Right,
}

impl Screen {
    pub fn contains(self, position: Point<Pixels>) -> bool {
        if !self.bounds.contains(&position) {
            return false;
        }
        let inner = self.bounds.inset(self.corner_radius);
        let dx = position.x - position.x.clamp(inner.left(), inner.right());
        let dy = position.y - position.y.clamp(inner.top(), inner.bottom());
        f32::from(dx).hypot(f32::from(dy)) <= f32::from(self.corner_radius)
    }

    pub fn edge(self, position: Point<Pixels>) -> Option<Edge> {
        let (x, y) = self.offset(position);
        let w = f32::from(self.bounds.size.width);
        let h = f32::from(self.bounds.size.height);
        let outside = 16.;
        if (w * 0.1..=w * 0.9).contains(&x) && (h - (h * 0.1).min(22.)..=h + outside).contains(&y) {
            Some(Edge::Bottom)
        } else if (h * 0.1..=h * 0.9).contains(&y) && (-outside..=(w * 0.1).min(22.)).contains(&x) {
            Some(Edge::Left)
        } else {
            None
        }
    }

    pub fn hid(self, position: Point<Pixels>) -> (u16, u16) {
        let (x, y) = self.offset(position);
        hid_point(
            x / f32::from(self.bounds.size.width),
            y / f32::from(self.bounds.size.height),
            self.rotation,
        )
    }

    pub fn navigation_swipe(self, edge: Edge, start: Option<Point<Pixels>>) -> TouchPath {
        let y = start.map_or(0.5, |position| {
            (self.offset(position).1 / f32::from(self.bounds.size.height)).clamp(0.1, 0.9)
        });
        // Start just inside the app's edge so iOS sees a touch on the screen.
        [
            hid_point(
                if edge == Edge::Right { 0.994 } else { 0.006 },
                y,
                self.rotation,
            ),
            hid_point(0.50, y, self.rotation),
        ]
    }

    pub fn app_switcher_swipe(self) -> TouchPath {
        [
            hid_point(0.5, 0.997, self.rotation),
            hid_point(0.5, 0.5, self.rotation),
        ]
    }

    pub fn pinch(self, position: Point<Pixels>, steps: f32) -> [TouchPath; 2] {
        let (x, y) = self.offset(position);
        let width = f32::from(self.bounds.size.width);
        let height = f32::from(self.bounds.size.height);
        let inner = 0.10 * height.min(width) / width;
        let outer = inner * 1.30_f32.powf(steps.abs().clamp(0.25, 4.));
        let margin = outer + 0.02;
        let x = (x / width).clamp(margin, 1. - margin);
        let y = (y / height).clamp(0.02, 0.98);
        let (start, end) = if steps > 0. {
            (inner, outer)
        } else {
            (outer, inner)
        };
        [-1., 1.].map(|side| {
            [
                hid_point(x + side * start, y, self.rotation),
                hid_point(x + side * end, y, self.rotation),
            ]
        })
    }

    fn offset(self, position: Point<Pixels>) -> (f32, f32) {
        let offset = position - self.bounds.origin;
        (f32::from(offset.x), f32::from(offset.y))
    }
}

pub fn wheel_steps(delta: ScrollDelta) -> f32 {
    match delta {
        ScrollDelta::Lines(lines) => lines.y / 3.,
        ScrollDelta::Pixels(pixels) => f32::from(pixels.y) / 60.,
    }
}

impl Edge {
    pub fn travel(self, start: Point<Pixels>, current: Point<Pixels>) -> (f32, f32) {
        let delta = current - start;
        match self {
            Self::Bottom => (-f32::from(delta.y), f32::from(delta.x).abs()),
            Self::Left => (f32::from(delta.x), f32::from(delta.y).abs()),
            Self::Right => (-f32::from(delta.x), f32::from(delta.y).abs()),
        }
    }

    pub fn reached(self, screen: Screen, forward: f32, sideways: f32) -> bool {
        let span = match self {
            Self::Bottom => screen.bounds.size.height,
            Self::Left | Self::Right => screen.bounds.size.width,
        };
        forward >= (f32::from(span) * 0.12).clamp(18., 42.) && forward >= sideways * 1.5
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
    use super::*;
    use gpui::{point, px, size};

    fn screen(w: f32, h: f32, rotation: i16) -> Screen {
        Screen {
            bounds: Bounds {
                origin: point(px(100.), px(100.)),
                size: size(px(w), px(h)),
            },
            rotation,
            corner_radius: px(0.),
        }
    }

    #[test]
    fn a_rounded_screen_only_accepts_input_on_visible_pixels() {
        let mut screen = screen(250., 550., 0);
        screen.corner_radius = px(30.);
        assert!(!screen.contains(point(px(101.), px(101.))));
        assert!(screen.contains(point(px(128.), px(101.))));
        assert!(screen.contains(screen.bounds.center()));
    }

    #[test]
    fn edges_accept_nearby_inside_and_outside_points() {
        let screen = screen(250., 550., 0);
        let edge = |x, y| screen.edge(point(px(x), px(y)));
        assert_eq!(edge(225., 660.), Some(Edge::Bottom));
        assert_eq!(edge(225., 635.), Some(Edge::Bottom));
        assert_eq!(edge(89., 300.), Some(Edge::Left));
        assert_eq!(edge(118., 300.), Some(Edge::Left));
        assert_eq!(edge(118., 641.), None); // Rounded bottom-left corner.
        assert_eq!(edge(130., 300.), None);
        assert_eq!(edge(83., 300.), None);
        assert_eq!(edge(225., 610.), None);
    }

    #[test]
    fn short_or_wrong_direction_drags_do_not_navigate() {
        let screen = screen(550., 250., 90);
        assert!(Edge::Bottom.reached(screen, 35., 10.));
        assert!(!Edge::Bottom.reached(screen, 15., 0.));
        assert!(!Edge::Bottom.reached(screen, 40., 32.));
        assert!(Edge::Left.reached(screen, 45., 10.));
        assert!(!Edge::Left.reached(screen, -70., 0.));
    }

    #[test]
    fn inverse_rotation_maps_corners_to_native_touch_space() {
        assert_eq!(hid_point(0., 0., 0), (0, 0));
        assert_eq!(hid_point(0., 0., 90), (0, 65535));
        assert_eq!(hid_point(0., 0., 180), (65535, 65535));
        assert_eq!(hid_point(0., 0., -90), (65535, 0));
        assert_eq!(hid_point(1.12, -0.12, 90), (0, 0));
        assert_eq!(hid_point(0.25, 0.75, 90), (49151, 49151));
    }

    #[test]
    fn back_swipe_follows_the_visual_edge_after_rotation() {
        for (rotation, expected) in [
            (0, [(393, 32768), (32768, 32768)]),
            (90, [(32768, 65142), (32768, 32768)]),
            (180, [(65142, 32768), (32768, 32768)]),
            (-90, [(32768, 393), (32768, 32768)]),
        ] {
            assert_eq!(
                screen(550., 250., rotation).navigation_swipe(Edge::Left, None),
                expected
            );
        }
    }

    #[test]
    fn app_switcher_swipes_from_the_visual_bottom_in_each_orientation() {
        for (rotation, start) in [
            (0, (32768, 65338)),
            (90, (65338, 32768)),
            (180, (32768, 197)),
            (-90, (197, 32768)),
        ] {
            assert_eq!(
                screen(550., 250., rotation).app_switcher_swipe(),
                [start, (32768, 32768)],
            );
        }
    }

    #[test]
    fn forward_swipe_starts_at_the_opposite_edge_after_rotation() {
        let screen = screen(550., 250., 90);
        assert_eq!(
            screen.navigation_swipe(Edge::Right, None),
            [(32768, 393), (32768, 32768)]
        );
    }

    #[test]
    fn wheel_direction_maps_to_a_two_finger_spread_or_pinch() {
        assert_eq!(wheel_steps(ScrollDelta::Lines(point(0., 3.))), 1.);
        assert_eq!(
            wheel_steps(ScrollDelta::Pixels(point(px(0.), px(-60.)))),
            -1.
        );
        assert_eq!(wheel_steps(ScrollDelta::Lines(point(3., 0.))), 0.);
        let screen = screen(550., 250., 90);
        let anchor = screen.bounds.center();
        let [left, right] = screen.pinch(anchor, 1.);
        assert_eq!(left[0].0, right[0].0);
        let start_gap = left[0].1 - right[0].1;
        let end_gap = left[1].1 - right[1].1;
        assert!(end_gap > start_gap);
        assert_eq!(
            screen.pinch(anchor, -1.),
            [[left[1], left[0]], [right[1], right[0]]]
        );
    }

    #[test]
    fn a_pinch_near_an_edge_keeps_both_fingers_inset() {
        let screen = screen(250., 550., 0);
        for [start, end] in screen.pinch(screen.bounds.origin, 4.) {
            for (x, y) in [start, end] {
                assert!(x > 0 && x < u16::MAX);
                assert!(y > 0 && y < u16::MAX);
            }
        }
    }
}
