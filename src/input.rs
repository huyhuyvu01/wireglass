use gpui::{Bounds, Pixels, Point};

#[derive(Clone, Copy)]
pub struct Screen {
    pub bounds: Bounds<Pixels>,
    pub rotation: i16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Bottom,
    Left,
}

impl Screen {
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

    pub fn back_swipe(self, start: Option<Point<Pixels>>) -> ((u16, u16), (u16, u16)) {
        let y = start.map_or(0.5, |position| {
            (self.offset(position).1 / f32::from(self.bounds.size.height)).clamp(0.1, 0.9)
        });
        // Start just inside the app's left edge so iOS sees a touch on the screen.
        (
            hid_point(0.006, y, self.rotation),
            hid_point(0.50, y, self.rotation),
        )
    }

    fn offset(self, position: Point<Pixels>) -> (f32, f32) {
        let offset = position - self.bounds.origin;
        (f32::from(offset.x), f32::from(offset.y))
    }
}

impl Edge {
    pub fn travel(self, start: Point<Pixels>, current: Point<Pixels>) -> (f32, f32) {
        let delta = current - start;
        match self {
            Self::Bottom => (-f32::from(delta.y), f32::from(delta.x).abs()),
            Self::Left => (f32::from(delta.x), f32::from(delta.y).abs()),
        }
    }

    pub fn reached(self, screen: Screen, forward: f32, sideways: f32) -> bool {
        let span = match self {
            Self::Bottom => screen.bounds.size.height,
            Self::Left => screen.bounds.size.width,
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
        }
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
            (0, ((393, 32768), (32768, 32768))),
            (90, ((32768, 65142), (32768, 32768))),
            (180, ((65142, 32768), (32768, 32768))),
            (-90, ((32768, 393), (32768, 32768))),
        ] {
            assert_eq!(screen(550., 250., rotation).back_swipe(None), expected);
        }
    }
}
