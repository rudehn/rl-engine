//! Cell effects: what a part does to the cells where it plays rather than
//! drawing particles over them.
//!
//! A flash and a tint mix a cell's own colours toward theirs, so what
//! stands there still shows unless a glyph is given; a ripple's rings tint
//! every cell they cross, walls too, as light would land on them; a void
//! blanks the cells of its disc, walls aside, and never shows what lies
//! under it; and a run of steps plays its parts on each listed cell in turn.

use atglyph_core::Point;
use atglyph_rules::look::{Flash, Ripple, StepsPart, Tint, Void};
use bevy::prelude::Color;

use super::{ASPECT, Shed, Shown, Stage, part_frame, tinted};
use crate::particles::Spark;

/// What a ripple shows at `ms` of the look's clock: each ring, `interval`
/// after the one before, growing from `from` to `to` over its time and
/// tinting the cells within half a cell or so of it, less as it grows.
pub(super) fn ripple(p: &Ripple, stage: &Stage<'_>, ms: f32, out: &mut Shown) {
    if p.ms == 0 {
        return;
    }
    for place in stage.places(p.on) {
        let since = ms - stage.begins(p.start, place);
        for ring in 0..p.count {
            let age = since - (ring * p.interval) as f32;
            if age < 0.0 || age >= p.ms as f32 {
                continue;
            }
            let f = age / p.ms as f32;
            let radius = (p.from as f32 + (p.to - p.from) as f32 * f) / 10.0;
            let share = p.percent as f32 / 100.0 * (1.0 - f);
            for cell in round(place, radius + BAND) {
                if (distance(place, cell) - radius).abs() < BAND {
                    out.sparks.push(tinted(cell, None, p.fg, p.bg, share));
                }
            }
        }
    }
}

/// What a flash shows at `ms`: its glyph and colours on its cell for its
/// time, then its colours easing back to the cell's own over its fade, its
/// glyph given back halfway through; its light fading over both.
pub(super) fn flash(p: &Flash, stage: &Stage<'_>, ms: f32, out: &mut Shown) {
    let lasts = (p.ms + p.fade) as f32;
    for place in stage.places(p.on) {
        let age = ms - stage.begins(p.start, place);
        if age < 0.0 || age >= lasts {
            continue;
        }
        let share = if age < p.ms as f32 { 1.0 } else { 1.0 - (age - p.ms as f32) / p.fade.max(1) as f32 };
        if p.glyph.is_some() || p.fg.is_some() || p.bg.is_some() {
            let glyph = p.glyph.filter(|_| age < p.ms as f32 + p.fade as f32 / 2.0);
            out.sparks.push(tinted(place, glyph, p.fg, p.bg, share));
        }
        if let Some(light) = p.light {
            out.lights.push(Shed { at: place, color: light.color, radius: light.radius, strength: light.strength as f32 / 100.0 * (1.0 - age / lasts) });
        }
    }
}

/// What a tint shows at `ms`: its cell's colours mixed toward its own by
/// its percent, falling to nothing over its time.
pub(super) fn tint(p: &Tint, stage: &Stage<'_>, ms: f32, out: &mut Shown) {
    for place in stage.places(p.on) {
        let age = ms - stage.begins(p.start, place);
        if age < 0.0 || age >= p.ms as f32 {
            continue;
        }
        out.sparks.push(tinted(place, None, p.fg, p.bg, p.percent as f32 / 100.0 * (1.0 - age / p.ms as f32)));
    }
}

/// What a void shows at `ms`: a disc opening to its radius, held, then
/// closing, each cell of it blank on its background and its edge drawn
/// with its rim; a wall is left as it is.
pub(super) fn void(p: &Void, stage: &Stage<'_>, ms: f32, out: &mut Shown) {
    let (open, held) = (p.open as f32, (p.open + p.hold) as f32);
    let lasts = (p.open + p.hold + p.close) as f32;
    let full = p.radius as f32 / 10.0;
    let bg = Color::srgb_u8(p.bg.r, p.bg.g, p.bg.b);
    let rim = Color::srgb_u8(p.rim_color.r, p.rim_color.g, p.rim_color.b);
    for place in stage.places(p.on) {
        let age = ms - stage.begins(p.start, place);
        if age < 0.0 || age >= lasts {
            continue;
        }
        let radius = match age {
            a if a < open => full * a / open,
            a if a < held => full,
            a => full * (1.0 - (a - held) / p.close.max(1) as f32),
        };
        // As the mockup draws it: within half a cell past its radius, and
        // its rim the outer seven tenths of a cell.
        for cell in round(place, radius + 0.5) {
            let d = distance(place, cell);
            if d > radius + 0.5 || stage.blocked(place, cell) {
                continue;
            }
            let glyph = if d > radius - 0.7 { p.rim } else { ' ' };
            out.sparks.push(Spark { at: cell, glyph, color: rim, bg: Some(bg), sighted: true, ..Spark::default() });
        }
    }
}

/// What a run of steps, part `index` of its look, shows at `ms`: each
/// listed cell drawn as `before` until its step comes, `delay` after the
/// cell before, and then playing the parts on it.
pub(super) fn steps(p: &StepsPart, index: usize, stage: &Stage<'_>, ms: f32, out: &mut Shown) {
    let cells = stage.places(p.on);
    let Some(&first) = cells.first() else { return };
    let begins = stage.begins(p.start, first);
    let came = |k: usize| begins + (k as u32 * p.delay) as f32;
    if let Some(before) = p.before {
        let color = |c: atglyph_grid::Rgb| Color::srgb_u8(c.r, c.g, c.b);
        for (_, &cell) in cells.iter().enumerate().filter(|(k, _)| ms < came(*k)) {
            out.sparks.push(Spark { at: cell, glyph: before.glyph, color: color(before.fg), bg: Some(color(before.bg)), sighted: true, ..Spark::default() });
        }
    }
    // Each part over every step before the next part, so the order the
    // parts are written in is the order they lie in on every cell.
    for (j, part) in p.parts.iter().enumerate() {
        for (k, &cell) in cells.iter().enumerate() {
            let step = Stage { step: Some((cell, came(k))), ..*stage };
            part_frame(part, sub_index(index, j), &step, ms, out);
        }
    }
}

/// The index part `j` of a run of steps that is part `index` picks by: its
/// own, and never one of the look's own parts.
fn sub_index(index: usize, j: usize) -> usize {
    ((index + 1) << 16) | j
}

/// How near a cell must be to a ring's radius, in cells, to be crossed by
/// it: as the mockup crosses them.
const BAND: f32 = 0.6;

/// How far `cell` is from `place` on the screen, in cell widths, a row
/// counting for more than a column.
fn distance(place: Point, cell: Point) -> f32 {
    let (dx, dy) = ((cell.x - place.x) as f32, (cell.y - place.y) as f32 / ASPECT);
    (dx * dx + dy * dy).sqrt()
}

/// The cells within `reach` cells of `place` across and down.
fn round(place: Point, reach: f32) -> impl Iterator<Item = Point> {
    let r = reach.max(0.0).ceil() as i32;
    (-r..=r).flat_map(move |dy| (-r..=r).map(move |dx| place.offset(dx, dy)))
}

#[cfg(test)]
mod tests {
    use atglyph_core::Point;
    use atglyph_rules::LookPhase;
    use bevy::prelude::Color;

    use super::super::tests::{beat, east, fixed, on_path};
    use super::super::{LookBeat, Scene};
    use crate::particles::Spark;

    /// The one look in `parts`, played whole over `scene`.
    fn whole(parts: &str, scene: Scene) -> LookBeat {
        beat(&format!(r#"[(name: "c", parts: [{parts}])]"#), LookPhase::Whole, scene)
    }

    const STOP: Point = Point::new(5, 0);

    /// The sparks on `p` at `t`.
    fn on(beat: &LookBeat, t: f32, p: Point) -> Vec<Spark> {
        beat.frame(t, &fixed).into_iter().filter(|s| s.at == p).collect()
    }

    /// The share each spark at `p` tints by.
    fn shares(beat: &LookBeat, t: f32, p: Point) -> Vec<f32> {
        on(beat, t, p).iter().map(|s| (s.tint.expect("a tint").share * 1000.0).round() / 1000.0).collect()
    }

    /// Each ring starts `interval` after the one before and grows from its
    /// `from` to its `to` over its time, tinting the cells it crosses
    /// toward its colour, less as it grows, leaving their glyphs and the
    /// cell at its centre alone.
    #[test]
    fn a_ripple_grows_each_ring_from_its_from_to_its_to_and_tints_what_it_crosses() {
        let beat = whole("Ripple(on: Stop, count: 2, interval: 200, from: 10, to: 30, ms: 400, bg: (r: 255, g: 0, b: 0), percent: 100)", on_path(east(5)));
        let at = |dx: i32, dy: i32| STOP.offset(dx, dy);
        // A tenth in, the first ring is a cell and a half out.
        assert_eq!(shares(&beat, 0.1, at(1, 0)), [0.75]);
        assert_eq!(shares(&beat, 0.1, at(2, 0)), [0.75]);
        assert_eq!(shares(&beat, 0.1, at(0, 1)), [0.75], "a row down is farther on the screen, and still crossed");
        assert!(on(&beat, 0.1, STOP).is_empty() && on(&beat, 0.1, at(3, 0)).is_empty(), "not the centre, nor past the ring");
        // At a quarter second the first is two and a quarter out, the second one and a quarter.
        assert_eq!(shares(&beat, 0.25, at(2, 0)), [0.375], "the first ring fading as it grows");
        assert_eq!(shares(&beat, 0.25, at(1, 0)), [0.875], "the second fresher, nearer in");
        assert_eq!(shares(&beat, 0.399, at(3, 0)).len(), 1, "the first reaching its to");
        assert!(beat.frame(0.6, &fixed).is_empty(), "and both done");
        let sparks = beat.frame(0.25, &fixed);
        assert!(sparks.iter().all(|s| s.keep && s.sighted && s.tint.is_some_and(|t| t.bg == Some(Color::srgb_u8(255, 0, 0)) && t.fg.is_none())));
    }

    /// A flash shows its glyph and colours for its time, then eases back
    /// to the cell's own over its fade, its glyph given back halfway; its
    /// light fades over both, and a flash of light alone draws no glyph.
    #[test]
    fn a_flash_holds_then_eases_back() {
        let light = "light: (color: (r: 255, g: 255, b: 255), radius: 20, strength: 100)";
        let beat = whole(
            &format!("Flash(on: Stop, glyph: '!', fg: (r: 255, g: 255, b: 255), bg: (r: 0, g: 0, b: 255), ms: 100, fade: 100, {light})"),
            on_path(east(5)),
        );
        let shown = |t: f32| {
            let s = on(&beat, t, STOP);
            assert_eq!(s.len(), 1, "one spark on its cell at {t}");
            (if s[0].keep { None } else { Some(s[0].glyph) }, (s[0].tint.unwrap().share * 100.0).round())
        };
        assert_eq!(shown(0.05), (Some('!'), 100.0), "held");
        assert_eq!(shown(0.12), (Some('!'), 80.0), "easing back");
        assert_eq!(shown(0.17), (None, 30.0), "its glyph given back past half the fade");
        assert!(beat.frame(0.2, &fixed).is_empty() && beat.lights(0.2, &fixed).is_empty(), "then gone");
        let lit = |t: f32| beat.lights(t, &fixed)[0].strength;
        assert!(lit(0.05) > lit(0.15) && lit(0.15) > 0.0, "its light fading");
        let glow = whole(&format!("Flash(on: Stop, ms: 100, {light})"), on_path(east(5)));
        assert!(glow.frame(0.05, &fixed).is_empty() && glow.lights(0.05, &fixed).len() == 1, "a light alone");
    }

    /// A tint mixes its cell's colours toward its own by its percent at
    /// first, falling to nothing over its time, its glyph kept.
    #[test]
    fn a_tint_mixes_toward_its_colours_and_fades_back() {
        let beat = whole("Tint(on: Stop, fg: (r: 0, g: 255, b: 0), percent: 80, ms: 200)", on_path(east(5)));
        assert_eq!(shares(&beat, 0.0, STOP), [0.8]);
        assert_eq!(shares(&beat, 0.1, STOP), [0.4]);
        assert!(on(&beat, 0.1, STOP).iter().all(|s| s.keep && s.tint.unwrap().bg.is_none()));
        assert!(beat.frame(0.2, &fixed).is_empty());
    }

    /// A void opens to its radius, holds, and closes, each of its cells
    /// blank or its rim on its background, never the glyph beneath, and
    /// never on a wall.
    #[test]
    fn a_void_opens_and_closes_and_never_draws_terrain() {
        let wall = STOP.offset(1, 0);
        let scene = Scene { walls: [wall].into(), ..on_path(east(5)) };
        let beat = whole(
            "Void(on: Stop, radius: 20, open: 100, hold: 50, close: 100, bg: (r: 4, g: 0, b: 10), rim: 'o', rim_color: (r: 200, g: 100, b: 255), hides_at: 50)",
            scene,
        );
        let count = |t: f32| beat.frame(t, &fixed).len();
        assert!(count(0.05) > 0 && count(0.12) > count(0.05), "opening: {} then {}", count(0.05), count(0.12));
        assert!(count(0.2) < count(0.12) && count(0.2) > 0, "closing");
        assert_eq!(count(0.25), 0, "and closed");
        for t in [0.0, 0.05, 0.12, 0.2, 0.249] {
            for s in beat.frame(t, &fixed) {
                assert!(!s.keep && s.tint.is_none() && (s.glyph == ' ' || s.glyph == 'o'), "blank or rim, never the cell's own: {s:?}");
                assert_eq!(s.bg, Some(Color::srgb_u8(4, 0, 10)));
                assert!(s.at != wall && s.sighted);
            }
        }
        let open = beat.frame(0.12, &fixed);
        assert!(open.iter().any(|s| s.at == STOP && s.glyph == ' ') && open.iter().any(|s| s.glyph == 'o'), "blank within, its rim round it");
    }

    /// Delve's tunneling as each wall cracks: the walls either side of the
    /// cut glow, the cut itself under its haze shows its flash over it, and
    /// a step's glow does not cover its neighbour's flash, since each part
    /// lies over every step's earlier parts.
    #[test]
    fn tunnelings_walls_beside_each_cut_glow_and_its_flash_lies_over_its_haze() {
        let five = include_str!("../../../../atglyph-rules/tests/looks/delve_five.ron");
        let looks = super::super::tests::looks(five);
        let id = looks.expect("tunneling");
        let cells: Vec<Point> = (4..10).map(|x| Point::new(x, 0)).collect();
        let beat = LookBeat::new(id, Some(looks.get(id)), LookPhase::Whole, Scene { cells: cells.clone(), ..on_path(east(3)) });
        // Arrived at 24 ms; the second cell cracks at 52.
        let t = 0.06;
        for side in [-1, 1] {
            let glow = on(&beat, t, Point::new(5, side));
            assert!(
                glow.iter().any(|s| s.tint.is_some_and(|k| k.bg == Some(Color::srgb_u8(90, 70, 50)) && k.share > 0.9)),
                "the wall beside it glows: {glow:?}"
            );
        }
        for cut in [cells[0], cells[1]] {
            let drawn = on(&beat, t, cut);
            let flash = drawn.iter().position(|s| s.glyph == '*' && !s.keep).expect("its flash");
            assert!(drawn[..flash].iter().any(|s| s.tint.is_some_and(|k| k.bg == Some(Color::srgb_u8(70, 64, 58)))), "over its haze at {cut:?}");
            assert!(drawn[flash + 1..].iter().all(|s| s.tint.is_none()), "and under nothing but debris at {cut:?}: {drawn:?}");
        }
        assert_eq!(on(&beat, t, cells[3])[0].glyph, '#', "and a cell still to crack drawn as the wall it was");
    }

    /// Each listed cell plays its parts `delay` after the one before, and
    /// until its step comes is drawn as `before`.
    #[test]
    fn steps_play_each_cell_its_delay_after_the_one_before_and_draw_before_until_then() {
        let cells: Vec<Point> = (5..9).map(|x| Point::new(x, 0)).collect();
        let parts = "Steps(on: Cells, delay: 100, before: (glyph: '#', fg: (r: 100, g: 100, b: 100), bg: (r: 30, g: 30, b: 30)), parts: [Flash(on: Cells, glyph: '*', fg: (r: 255, g: 255, b: 255), ms: 100)])";
        let beat = whole(parts, Scene { cells: cells.clone(), ..Scene::default() });
        let drawn = |t: f32| cells.iter().map(|c| on(&beat, t, *c).iter().map(|s| s.glyph).collect::<String>()).collect::<Vec<_>>();
        assert_eq!(drawn(0.05), ["*", "#", "#", "#"]);
        assert_eq!(drawn(0.15), ["", "*", "#", "#"]);
        assert_eq!(drawn(0.35), ["", "", "", "*"]);
        assert_eq!(drawn(0.4), ["", "", "", ""]);
        let before = on(&beat, 0.05, cells[1])[0];
        assert_eq!((before.color, before.bg, before.sighted), (Color::srgb_u8(100, 100, 100), Some(Color::srgb_u8(30, 30, 30)), true));
    }
}
