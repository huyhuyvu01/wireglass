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
        } else if (h * 0.1..=h * 0.9).contains(&y) && (-outside..0.).contains(&x) {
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

    pub fn forward_swipe(self) -> TouchPath {
        [
            hid_point(0.994, 0.5, self.rotation),
            hid_point(0.5, 0.5, self.rotation),
        ]
    }

    pub fn back_target(
        self,
        pixels: &[u8],
        (width, height): (u32, u32),
        tablet: bool,
    ) -> Option<(u16, u16)> {
        // Look for the standard UIKit back chevron in the leading end of the
        // navigation bar. Leave the app alone if the bar has no clear match.
        const MIN_CONTRAST: i32 = 80;
        let reference = if tablet { 800. } else { 360. };
        let scale = width.min(height) as f32 / reference;
        let brightness = |x: i32, y: i32| {
            let x = (x as f32 * scale).round() as usize;
            let y = (y as f32 * scale).round() as usize;
            let [b, g, r, _] = pixels[(y * width as usize + x) * 4..][..4] else {
                unreachable!()
            };
            (i32::from(r) + 2 * i32::from(g) + i32::from(b)) / 4
        };
        let (x_end, y_start, y_end) = if width > height {
            (106, 14, 62)
        } else {
            (64, 40, 88)
        };
        let mut candidates = Vec::new();
        for y in y_start..y_end {
            for x in 18..x_end {
                for half_height in 6..=10 {
                    let mut contrast = 255;
                    let mut background_low = 255;
                    let mut background_high = 0;
                    let polarity = (brightness(x, y) - brightness(x + 4, y)).signum();
                    for sample in -3_i32..=3 {
                        let dy = (sample * half_height) / 4;
                        let stroke_x = x + dy.abs();
                        let mut stroke =
                            [-1, 0, 1].map(|dx| brightness(stroke_x + dx, y + dy) * polarity);
                        stroke.sort_unstable();
                        let flank = [-4, 4].map(|dx| brightness(stroke_x + dx, y + dy));
                        background_low = background_low.min(flank[0].min(flank[1]));
                        background_high = background_high.max(flank[0].max(flank[1]));
                        contrast = contrast
                            .min(stroke[1] - (flank[0] * polarity).max(flank[1] * polarity));
                        if contrast < MIN_CONTRAST {
                            break;
                        }
                    }
                    // Nearby pixels should be the button's surface, with a
                    // fairly even tone across both sides of the chevron.
                    if contrast >= MIN_CONTRAST && background_high - background_low <= 48 {
                        candidates.push((contrast, x, y));
                    }
                }
            }
        }
        let &(score, x, y) = candidates.iter().max()?;
        if candidates.iter().any(|&(other, xx, yy)| {
            other * 2 >= score && ((x - xx).abs() > 10 || (y - yy).abs() > 10)
        }) {
            return None;
        }
        Some(hid_point(
            (x + 4) as f32 * scale / width as f32,
            y as f32 * scale / height as f32,
            self.rotation,
        ))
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
        assert_eq!(edge(101., 300.), None); // An in-screen drag stays with the app.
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
    fn back_taps_the_navigation_chevron_instead_of_a_row() {
        for (width, height, rotation, y, fill) in [
            (360, 780, 0, 58, 225),
            (780, 360, 90, 25, 30),
            (780, 360, -90, 25, 225),
        ] {
            let mut frame =
                image::RgbaImage::from_pixel(width, height, image::Rgba([255 - fill; 4]));
            let chevron = |frame: &mut image::RgbaImage, y: u32, fill: u8| {
                for dy in -8_i32..=8 {
                    let x = 31 + dy.unsigned_abs();
                    for x in x - 1..=x + 1 {
                        frame.put_pixel(
                            x,
                            y.checked_add_signed(dy).unwrap(),
                            image::Rgba([fill; 4]),
                        );
                    }
                }
            };
            let screen = screen(width as f32, height as f32, rotation);
            chevron(&mut frame, 150, fill);
            chevron(&mut frame, y, if fill > 128 { 85 } else { 170 });
            assert_eq!(screen.back_target(&frame, (width, height), false), None);
            chevron(&mut frame, y, fill);
            let target = screen.back_target(&frame, (width, height), false).unwrap();
            let expected = hid_point(35. / width as f32, y as f32 / height as f32, rotation);
            assert!(target.0.abs_diff(expected.0) < 500 && target.1.abs_diff(expected.1) < 500);
        }
    }

    #[test]
    fn forward_swipe_starts_at_the_opposite_edge_after_rotation() {
        let screen = screen(550., 250., 90);
        assert_eq!(screen.forward_swipe(), [(32768, 393), (32768, 32768)]);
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
