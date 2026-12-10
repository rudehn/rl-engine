//! A look's light: what the parts shed, added to the screen round them.
//!
//! Composed as the mockups Delve's looks were approved from compose it,
//! rather than as a flare's light is: each light adds its colour times its
//! share to a cell in sRGB, the share falling as `1 - d / (r + 1/2)` out to
//! its radius `r` and nothing past it, `d` counting a row a tenth more than
//! a column; the lights on a cell sum, and the sum is added to the glyph
//! whole and to the background at [`BACKGROUND`] of it, each channel at
//! most full. So a light one cell across still lights the cells beside it
//! a third as much, and a dark floor under a look is lit as the mockups
//! light it, where a flare's linear sum would light it two or three times
//! as bright.
//!
//! It is added after the sparks, as the mockups add theirs after every
//! glyph is placed, so a spark under a light is lit with what is round it.

use std::collections::BTreeMap;

use atglyph_core::Point;
use atglyph_rules::look::MAX_REACH;
use bevy::prelude::Color;

use super::Shed;
use crate::map_view::MapView;
use crate::terminal::Terminal;

/// The share of a cell's light its background takes, the glyph taking all
/// of it: a lit floor stays darker than what stands on it.
pub(crate) const BACKGROUND: f32 = 0.55;

/// How much more a row counts than a column in a light's distance, a cell
/// being taller than it is wide.
const ROW: f32 = 1.1;

/// The light every look sheds this frame, cell by cell, in sRGB channels
/// from nought to one, summed.
#[derive(Debug, Default)]
pub(crate) struct LookLight(BTreeMap<Point, [f32; 3]>);

impl LookLight {
    /// The light of every one of `sheds`.
    pub(crate) fn of(sheds: &[Shed]) -> Self {
        let mut light = Self::default();
        for shed in sheds {
            light.shed(shed);
        }
        light
    }

    /// Adds `shed` to the cells it reaches.
    fn shed(&mut self, shed: &Shed) {
        // Bounded as the loader bounds a radius, whatever the look says.
        let r = shed.radius.min(MAX_REACH * 10) as f32 / 10.0;
        let reach = r.floor() as i32;
        let c = shed.color;
        for dy in -reach..=reach {
            for dx in -reach..=reach {
                let d = (dx as f32).hypot(dy as f32 * ROW);
                let share = shed.strength * (1.0 - d / (r + 0.5));
                if d > r || share.is_nan() || share <= 0.0 {
                    continue;
                }
                let sum = self.0.entry(shed.at.offset(dx, dy)).or_default();
                for (s, v) in sum.iter_mut().zip([c.r, c.g, c.b]) {
                    *s += v as f32 / 255.0 * share;
                }
            }
        }
    }

    /// The light summed on `p`, in sRGB channels from nought.
    #[cfg(test)]
    pub(crate) fn at(&self, p: Point) -> [f32; 3] {
        self.0.get(&p).copied().unwrap_or_default()
    }

    /// Adds it to the glyph and background of every cell the map drew that
    /// `shown` lets through.
    pub(crate) fn draw(&self, terminal: &mut Terminal, view: &MapView, shown: impl Fn(Point) -> bool) {
        for (&p, &light) in &self.0 {
            let Some(cell) = view.get(terminal, p).filter(|_| shown(p)) else { continue };
            // Through the view's own writes, so a tile wider than a cell keeps
            // its glyph centred across it.
            view.wash(terminal, p, lit(cell.bg, light, BACKGROUND));
            view.put(terminal, p, cell.glyph, lit(cell.fg, light, 1.0));
        }
    }
}

/// `c` with `share` of `light` added to its sRGB channels, each at most full.
pub(crate) fn lit(c: Color, light: [f32; 3], share: f32) -> Color {
    let s = c.to_srgba();
    let add = |v: f32, l: f32| (v + l * share).min(1.0);
    Color::srgba(add(s.red, light[0]), add(s.green, light[1]), add(s.blue, light[2]), s.alpha)
}

#[cfg(test)]
mod tests {
    use atglyph_core::Point;
    use atglyph_grid::Rgb;
    use bevy::prelude::Color;

    use super::{BACKGROUND, LookLight, lit};
    use crate::particles::Shed;

    /// The mockups' floor, under every look.
    fn floor() -> Color {
        Color::srgb_u8(14, 14, 18)
    }

    /// `c` as the mockups write a colour, rounded to whole channels.
    fn rgb(c: Color) -> [u8; 3] {
        let s = c.to_srgba();
        [s.red, s.green, s.blue].map(|v| (v * 255.0).round() as u8)
    }

    /// The floor's background at `p` under `sheds`.
    fn floor_under(sheds: &[Shed], p: Point) -> [u8; 3] {
        rgb(lit(floor(), LookLight::of(sheds).at(p), BACKGROUND))
    }

    fn shed(color: Rgb, radius: u32, strength: f32) -> Shed {
        Shed { at: Point::new(0, 0), color, radius, strength }
    }

    /// A trail's fresh cell lights the floor under it as each mockup's
    /// `addLight` does: blinking's streak (1A) to (39, 60, 67), teleport
    /// other's (4D) to (46, 33, 60) and lightning's (D) to (73, 93, 144),
    /// each the floor plus 0.55 of the colour times the strength.
    #[test]
    fn a_trails_light_on_its_own_cell_is_the_mockups() {
        let at = Point::new(0, 0);
        assert_eq!(floor_under(&[shed(Rgb::new(130, 240, 255), 10, 0.35)], at), [39, 60, 67], "blinking");
        assert_eq!(floor_under(&[shed(Rgb::new(195, 115, 255), 10, 0.3)], at), [46, 33, 60], "teleport other");
        assert_eq!(floor_under(&[shed(Rgb::new(120, 160, 255), 30, 0.9)], at), [73, 93, 144], "lightning");
        let glyph = rgb(lit(Color::srgb_u8(70, 70, 78), LookLight::of(&[shed(Rgb::new(130, 240, 255), 10, 0.35)]).at(at), 1.0));
        assert_eq!(glyph, [116, 154, 167], "and the glyph by all of it");
    }

    /// A light one cell across lights the cells beside it a third as much
    /// as its own, and none above or below, a row counting 1.1 of a column;
    /// one three across lights two cells out at 0.43 and three at 0.14, and
    /// nothing past its radius.
    #[test]
    fn a_lights_share_falls_as_the_mockups_falls_and_reaches_its_radius() {
        let white = Rgb::new(255, 255, 255);
        let one = LookLight::of(&[shed(white, 10, 0.3)]);
        let share = |l: &LookLight, x: i32, y: i32| l.at(Point::new(x, y))[0];
        assert!((share(&one, 0, 0) - 0.3).abs() < 1e-6);
        assert!((share(&one, 1, 0) - 0.1).abs() < 1e-6 && (share(&one, -1, 0) - 0.1).abs() < 1e-6, "a third beside it");
        assert_eq!((share(&one, 0, 1), share(&one, 1, 1)), (0.0, 0.0), "none above or across");
        let three = LookLight::of(&[shed(white, 30, 1.0)]);
        assert!((share(&three, 2, 0) - (1.0 - 2.0 / 3.5)).abs() < 1e-6 && (share(&three, 3, 0) - (1.0 - 3.0 / 3.5)).abs() < 1e-6);
        assert!((share(&three, 0, 2) - (1.0 - 2.2 / 3.5)).abs() < 1e-6, "a row a tenth farther");
        assert_eq!((share(&three, 0, 3), share(&three, 4, 0)), (0.0, 0.0), "nothing past its radius");
    }

    /// Lights on a cell add, and a channel never goes past full.
    #[test]
    fn lights_on_a_cell_add_and_never_past_full() {
        let grey = shed(Rgb::new(60, 60, 60), 10, 0.5);
        let (one, two) = (LookLight::of(&[grey]).at(Point::new(0, 0)), LookLight::of(&[grey, grey]).at(Point::new(0, 0)));
        assert!((two[0] - 2.0 * one[0]).abs() < 1e-6);
        let many = LookLight::of(&[shed(Rgb::new(255, 255, 255), 10, 2.0); 3]).at(Point::new(0, 0));
        assert_eq!(rgb(lit(Color::srgb(0.5, 0.2, 0.9), many, 1.0)), [255, 255, 255]);
    }
}
