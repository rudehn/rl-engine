//! Cell effects: what a part does to the cells where it plays rather than
//! drawing particles over them.
//!
//! A flash and a tint mix a cell's own colours toward theirs, so what
//! stands there still shows unless a glyph is given; a ripple's rings tint
//! the cells they cross, all of them, the open ones or the walls alone; a
//! void blanks the cells of its disc, walls aside, and never shows what
//! lies under it but whoever stands at its centre until it hides them; and
//! a run of steps plays its parts on each listed cell in turn, each cell a
//! wall to what its neighbours throw until its own step comes.

use atglyph_core::Point;
use atglyph_rules::look::{Crosses, Flash, MAX_PARTICLES, MAX_REACH, Ripple, StepsPart, Tint, Void};
use bevy::prelude::Color;

use super::{ASPECT, BAND, Shed, Shown, Stage, part_frame, ramp_value, tinted};
use crate::particles::{Spark, Tinge};

/// What a ripple shows at `ms` of the look's clock: each ring, `interval`
/// after the one before, growing from `from` to `to` over its time and
/// tinting the cells within half a cell or so of it that it crosses, less
/// as it grows: walls told by what was read when the look was cued.
pub(super) fn ripple(p: &Ripple, stage: &Stage<'_>, ms: f32, out: &mut Shown) {
    if p.ms == 0 {
        return;
    }
    for place in stage.places(p.on) {
        let since = ms - stage.begins(p.start, place);
        for ring in 0..p.count.min(MAX_PARTICLES) {
            let age = since - ring as f32 * p.interval as f32;
            if age < 0.0 || age >= p.ms as f32 {
                continue;
            }
            let f = age / p.ms as f32;
            let radius = (p.from as f32 + (p.to - p.from) as f32 * f) / 10.0;
            let fade = 1.0 - f;
            let fg = p.fg.map(|c| (c, p.fg_percent.unwrap_or(p.percent) as f32 / 100.0 * fade));
            let bg = p.bg.map(|c| (c, p.percent as f32 / 100.0 * fade));
            for cell in round(place, radius + BAND) {
                let crossed = match p.crosses {
                    Crosses::All => true,
                    Crosses::Open => !stage.is_wall(cell),
                    // A step's cell is never a wall to it, whenever the
                    // walls were read: the cell is being cut.
                    Crosses::Walls => stage.is_wall(cell) && !stage.pending.iter().any(|(c, _)| *c == cell),
                };
                if crossed && (distance(place, cell) - radius).abs() < BAND {
                    out.sparks.push(tinted(cell, None, fg, bg));
                }
            }
        }
    }
}

/// What a flash shows at `ms`: its glyph and colours on its cell for its
/// time, then its colours easing back to the cell's own over its fade, its
/// glyph given back halfway through; its light running down its strength
/// ramp over both.
pub(super) fn flash(p: &Flash, stage: &Stage<'_>, ms: f32, out: &mut Shown) {
    let lasts = p.ms as f32 + p.fade as f32;
    for place in stage.places(p.on) {
        let age = ms - stage.begins(p.start, place);
        if age < 0.0 || age >= lasts || p.ends.is_some_and(|ends| ms >= stage.begins(ends, place)) {
            continue;
        }
        let share = if age < p.ms as f32 { 1.0 } else { 1.0 - (age - p.ms as f32) / p.fade.max(1) as f32 };
        if p.glyph.is_some() || p.fg.is_some() || p.bg.is_some() {
            let glyph = p.glyph.filter(|_| age < p.ms as f32 + p.fade as f32 / 2.0);
            out.sparks.push(tinted(place, glyph, p.fg.map(|c| (c, share)), p.bg.map(|c| (c, share))));
        }
        if let Some(light) = &p.light {
            let strength = ramp_value(&light.strength, age / lasts) / 100.0;
            out.lights.push(Shed { at: place, color: light.color, radius: light.radius, strength });
        }
    }
}

/// What a tint shows at `ms`: its cell's colours mixed toward its own by
/// its percents, falling to nothing over its time.
pub(super) fn tint(p: &Tint, stage: &Stage<'_>, ms: f32, out: &mut Shown) {
    for place in stage.places(p.on) {
        let age = ms - stage.begins(p.start, place);
        if age < 0.0 || age >= p.ms as f32 {
            continue;
        }
        let fade = 1.0 - age / p.ms as f32;
        let fg = p.fg.map(|c| (c, p.fg_percent.unwrap_or(p.percent) as f32 / 100.0 * fade));
        out.sparks.push(tinted(place, None, fg, p.bg.map(|c| (c, p.percent as f32 / 100.0 * fade))));
    }
}

/// What a void shows at `ms`: a disc opening to its radius, held, then
/// closing, each cell of it blank on its background and its edge drawn
/// with its rim; a wall is left as it is. Its centre keeps whoever stands
/// there, on its background, its `centre_bg` from when it starts to close,
/// until [`Void::hides_ms`], and is blank after,
/// never its rim, as the mockup's creature is taken half way through the
/// close and leaves nothing where it stood.
pub(super) fn void(p: &Void, stage: &Stage<'_>, ms: f32, out: &mut Shown) {
    let (open, held) = (p.open as f32, p.open as f32 + p.hold as f32);
    let lasts = held + p.close as f32;
    // Bounded as the loader bounds it, whatever the look says.
    let (full, hides) = (p.radius.min(MAX_REACH * 10) as f32 / 10.0, p.hides_ms() as f32);
    let bg = Color::srgb_u8(p.bg.r, p.bg.g, p.bg.b);
    let centre_bg = p.centre_bg.map_or(bg, |c| Color::srgb_u8(c.r, c.g, c.b));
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
            if d > radius + 0.5 || stage.blocked(place, cell, ms) {
                continue;
            }
            // Its centre's own background once it starts to close.
            let behind = if cell == place && age >= held { centre_bg } else { bg };
            if cell == place && age < hides {
                out.sparks.push(Spark { at: cell, keep: true, tint: Some(Tinge { fg: None, bg: Some((behind, 1.0)) }), sighted: true, ..Spark::default() });
                continue;
            }
            let glyph = if d > radius - 0.7 && cell != place { p.rim } else { ' ' };
            out.sparks.push(Spark { at: cell, glyph, color: rim, bg: Some(behind), sighted: true, ..Spark::default() });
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
    let steps: Vec<(Point, f32)> = cells.iter().enumerate().map(|(k, &cell)| (cell, begins + k as f32 * p.delay as f32)).collect();
    if let Some(before) = p.before {
        let color = |c: atglyph_grid::Rgb| Color::srgb_u8(c.r, c.g, c.b);
        for &(cell, _) in steps.iter().filter(|(_, came)| ms < *came) {
            out.sparks.push(Spark { at: cell, glyph: before.glyph, color: color(before.fg), bg: Some(color(before.bg)), sighted: true, ..Spark::default() });
        }
    }
    // Each part over every step before the next part, so the order the
    // parts are written in is the order they lie in on every cell.
    for (j, part) in p.parts.iter().enumerate() {
        for &step in &steps {
            let at_step = Stage { step: Some(step), pending: &steps, ..*stage };
            part_frame(part, sub_index(index, j), &at_step, ms, out);
        }
    }
}

/// The index part `j` of a run of steps that is part `index` picks by: its
/// own, and never one of the look's own parts.
fn sub_index(index: usize, j: usize) -> usize {
    ((index + 1) << 16) | j
}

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

    /// The share each spark at `p` tints its background by, or else its
    /// glyph.
    fn shares(beat: &LookBeat, t: f32, p: Point) -> Vec<f32> {
        on(beat, t, p).iter().map(|s| (share(s) * 1000.0).round() / 1000.0).collect()
    }

    /// The share a tint spark mixes its background by, or else its glyph.
    fn share(s: &Spark) -> f32 {
        let tint = s.tint.expect("a tint");
        tint.bg.or(tint.fg).expect("a colour").1
    }

    /// Whether `s` tints the background toward `c`.
    fn tints_bg(s: &Spark, c: Color) -> bool {
        s.tint.is_some_and(|k| k.bg.is_some_and(|(bg, _)| bg == c))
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
        assert!(sparks.iter().all(|s| s.keep && s.sighted && tints_bg(s, Color::srgb_u8(255, 0, 0)) && s.tint.unwrap().fg.is_none()));
    }

    /// A flash shows its glyph and colours for its time, then eases back
    /// to the cell's own over its fade, its glyph given back halfway; its
    /// light fades over both, and a flash of light alone draws no glyph.
    #[test]
    fn a_flash_holds_then_eases_back() {
        let light = "light: (color: (r: 255, g: 255, b: 255), radius: 20, strength: [100, 0])";
        let beat = whole(
            &format!("Flash(on: Stop, glyph: '!', fg: (r: 255, g: 255, b: 255), bg: (r: 0, g: 0, b: 255), ms: 100, fade: 100, {light})"),
            on_path(east(5)),
        );
        let shown = |t: f32| {
            let s = on(&beat, t, STOP);
            assert_eq!(s.len(), 1, "one spark on its cell at {t}");
            (if s[0].keep { None } else { Some(s[0].glyph) }, (share(&s[0]) * 100.0).round())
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
        let dark = Color::srgb_u8(4, 0, 10);
        for t in [0.0, 0.05, 0.12, 0.2, 0.249] {
            for s in beat.frame(t, &fixed).into_iter().filter(|s| s.at != STOP) {
                assert!(!s.keep && s.tint.is_none() && (s.glyph == ' ' || s.glyph == 'o'), "blank or rim, never the cell's own: {s:?}");
                assert_eq!(s.bg, Some(dark));
                assert!(s.at != wall && s.sighted);
            }
        }
        let open = beat.frame(0.12, &fixed);
        assert!(open.iter().any(|s| s.at.x == STOP.x - 1 && s.glyph == ' ') && open.iter().any(|s| s.glyph == 'o'), "blank within, its rim round it");
        // Its centre keeps whoever stands there on its dark until its hide,
        // 100 open, 50 held and half of the 100 close, and after it is
        // blank, as the mockup leaves where the creature was taken.
        let centre = |t: f32| on(&beat, t, STOP)[0];
        assert!(centre(0.12).keep && tints_bg(&centre(0.12), dark) && centre(0.199).keep, "kept before its hide");
        let after = centre(0.201);
        assert!(!after.keep && after.tint.is_none() && after.glyph == ' ', "blank from its hide on: {after:?}");
        assert_eq!(centre(0.24).glyph, ' ', "and never its rim, however small it closes");
    }

    /// Delve's tunneling as each wall cracks, cut through a wall of rock
    /// into a room: the rock either side of each cut glows, and nothing
    /// else does, not the cut cells, not the uncut cell ahead still drawn
    /// as rock, not the floor beside the cut's mouth; and a cut's flash lies
    /// over its haze, its neighbour's glow not over it.
    #[test]
    fn tunnelings_glow_tints_only_the_walls_beside_each_cut_and_its_flash_lies_over_its_haze() {
        let five = include_str!("../../../../atglyph-rules/tests/looks/delve_five.ron");
        let looks = super::super::tests::looks(five);
        let id = looks.expect("tunneling");
        let cells: Vec<Point> = (4..10).map(|x| Point::new(x, 0)).collect();
        // Rock above and below the cut cells, open floor round the path.
        let walls = (4..10).flat_map(|x| [Point::new(x, -1), Point::new(x, 1)]).collect();
        let beat = LookBeat::new(id, Some(looks.get(id)), LookPhase::Whole, Scene { cells: cells.clone(), walls, ..on_path(east(3)) });
        let glow = Color::srgb_u8(90, 70, 50);
        // Arrived at 24 ms, a cell cracking every 28.
        for t in (24..400).step_by(7).map(|ms| ms as f32 / 1000.0) {
            for s in beat.frame(t, &fixed).iter().filter(|s| tints_bg(s, glow)) {
                assert!(s.at.y != 0 && (4..10).contains(&s.at.x), "only the rock beside the cut glows at {t}: {s:?}");
            }
        }
        let t = 0.06;
        for side in [-1, 1] {
            let beside = on(&beat, t, Point::new(5, side));
            assert!(beside.iter().any(|s| tints_bg(s, glow) && share(s) > 0.9), "the wall beside it glows: {beside:?}");
        }
        for cut in [cells[0], cells[1]] {
            let drawn = on(&beat, t, cut);
            let flash = drawn.iter().position(|s| s.glyph == '*' && !s.keep).expect("its flash");
            assert!(drawn[..flash].iter().any(|s| tints_bg(s, Color::srgb_u8(70, 64, 58))), "over its haze at {cut:?}");
            assert!(drawn[flash + 1..].iter().all(|s| s.tint.is_none()), "and under nothing but debris at {cut:?}: {drawn:?}");
        }
        assert_eq!(on(&beat, t, cells[3])[0].glyph, '#', "and a cell still to crack drawn as the wall it was");
    }

    /// Delve's slowness never tints a wall: its rings tint only the open
    /// cells round whoever it struck, the glyph at seven tenths of the
    /// background's share, as its mockup mixes them.
    #[test]
    fn slownesss_rings_never_tint_a_wall_and_tint_a_glyph_at_seven_tenths() {
        let five = include_str!("../../../../atglyph-rules/tests/looks/delve_five.ron");
        let looks = super::super::tests::looks(five);
        let id = looks.expect("slowness");
        let target = Point::new(10, 0);
        let walls: std::collections::BTreeSet<Point> =
            (-6..=6).map(|x| Point::new(target.x + x, -2)).chain((-2..=2).map(|y| Point::new(target.x + 3, y))).collect();
        let scene = Scene { struck: vec![atglyph_bevy::Anchor::cell(target)], walls: walls.clone(), ..on_path(east(10)) };
        let beat = LookBeat::new(id, Some(looks.get(id)), LookPhase::Impact, scene);
        let mut tinted = 0;
        for t in (0..1700).step_by(10).map(|ms| ms as f32 / 1000.0) {
            for s in beat.frame(t, &fixed).iter().filter(|s| s.tint.is_some()) {
                assert!(!walls.contains(&s.at), "no wall tinted at {t}: {s:?}");
                let tint = s.tint.unwrap();
                let (fg, bg) = (tint.fg.unwrap().1, tint.bg.unwrap().1);
                assert!((fg - bg * 0.7).abs() < 1e-4, "the glyph at seven tenths: {fg} of {bg}");
                tinted += 1;
            }
        }
        assert!(tinted > 0, "and its rings tint the open cells");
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

    /// The strength of the one light at `at` from `beat` at `t`, from
    /// nought to one or more.
    fn lit(beat: &LookBeat, t: f32, at: Point, radius: u32) -> f32 {
        let lights: Vec<f32> = beat.lights(t, &fixed).iter().filter(|l| l.at == at && l.radius == radius).map(|l| l.strength).collect();
        assert_eq!(lights.len(), 1, "one light at {at:?} at {t}: {lights:?}");
        (lights[0] * 1000.0).round() / 1000.0
    }

    /// The five looks' flashes light as their mockups do: lightning's
    /// origin flat 1.2 for 60 ms, teleport's pop flat 0.9 for 60, blink's
    /// origin rising from nothing to 0.6 over 160, blink's landing falling
    /// from 0.8 to 0.32 over 220 then held to 260, and each tunnel cut
    /// falling from 0.9 to nothing over 120.
    /// Teleport other's void, as mockup 4D draws its centre: on the void's
    /// own dark while it opens, then on black from when it starts to close,
    /// kept for whoever stands there until it takes them at 310 and blank
    /// on black after.
    #[test]
    fn teleports_void_centre_is_black_from_its_close() {
        let five = include_str!("../../../../atglyph-rules/tests/looks/delve_five.ron");
        let looks = super::super::tests::looks(five);
        let id = looks.expect("teleport other");
        let target = Point::new(5, 0);
        let scene = Scene { struck: vec![atglyph_bevy::Anchor::cell(target)], ..on_path(east(5)) };
        let void = LookBeat::new(id, Some(looks.get(id)), LookPhase::Impact, scene);
        let (dark, black) = (Color::srgb_u8(4, 0, 10), Color::srgb_u8(0, 0, 0));
        // The void is the impact's first spark on its centre.
        let centre = |t: f32| on(&void, t, target)[0];
        assert!(centre(0.0).keep && tints_bg(&centre(0.0), dark) && tints_bg(&centre(0.159), dark), "its own dark while it opens");
        assert!(centre(0.16).keep && tints_bg(&centre(0.16), black) && tints_bg(&centre(0.309), black), "black from its close");
        for t in [0.31, 0.4, 0.459] {
            let taken = centre(t);
            assert_eq!((taken.glyph, taken.keep, taken.bg), (' ', false, Some(black)), "blank on black once taken, at {t}");
        }
        let near = on(&void, 0.2, target.offset(1, 0))[0];
        assert_eq!(near.bg, Some(dark), "the rest of it on its own dark");
    }

    /// A run of steps' glow on the walls never lies on a step's cell, even
    /// when the walls were read before its cut landed and still count it
    /// rock: the cells being cut are never the walls beside the cut.
    #[test]
    fn a_glow_on_the_walls_never_tints_a_steps_cell_read_as_a_wall() {
        let cells: Vec<Point> = (4..8).map(|x| Point::new(x, 0)).collect();
        let sides: Vec<Point> = cells.iter().flat_map(|c| [c.offset(0, -1), c.offset(0, 1)]).collect();
        let walls = cells.iter().chain(&sides).copied().collect();
        let parts = "Steps(on: Cells, delay: 28, parts: [Ripple(on: Cells, count: 1, interval: 0, from: 10, to: 10, ms: 300, crosses: Walls, bg: (r: 90, g: 70, b: 50), percent: 100)])";
        let beat = whole(parts, Scene { cells: cells.clone(), walls, ..Scene::default() });
        let mut glowed = false;
        for ms in (0..500).step_by(5) {
            let sparks = beat.frame(ms as f32 / 1000.0, &fixed);
            assert!(sparks.iter().all(|s| !cells.contains(&s.at)), "no glow on a cell being cut at {ms} ms");
            glowed |= sparks.iter().any(|s| sides.contains(&s.at));
        }
        assert!(glowed, "and the rock beside it glows");
    }

    #[test]
    fn the_five_looks_flashes_light_as_their_mockups_do() {
        let five = include_str!("../../../../atglyph-rules/tests/looks/delve_five.ron");
        let looks = super::super::tests::looks(five);
        let play = |name: &str, phase: LookPhase, scene: Scene| {
            let id = looks.expect(name);
            LookBeat::new(id, Some(looks.get(id)), phase, scene)
        };
        let origin = Point::new(0, 0);
        let lightning = play("lightning", LookPhase::Flight, on_path(east(10)));
        assert_eq!((lit(&lightning, 0.0, origin, 30), lit(&lightning, 0.059, origin, 30)), (1.2, 1.2));
        assert!(lightning.lights(0.061, &fixed).iter().all(|l| l.at != origin), "gone at 60");

        let target = Point::new(5, 0);
        let struck = Scene { struck: vec![atglyph_bevy::Anchor::cell(target)], ..on_path(east(5)) };
        let teleport = play("teleport other", LookPhase::Impact, struck);
        assert_eq!((lit(&teleport, 0.461, target, 30), lit(&teleport, 0.519, target, 30)), (0.9, 0.9));
        assert!(teleport.lights(0.521, &fixed).iter().all(|l| l.radius != 30), "gone at 60");

        let blink_out = play("blinking", LookPhase::Flight, on_path(east(5)));
        assert_eq!([0.0, 0.08, 0.159].map(|t| (lit(&blink_out, t, origin, 20) * 100.0).round()), [0.0, 30.0, 60.0], "rising");
        let blink_in = play("blinking", LookPhase::Impact, on_path(east(5)));
        let stop = Point::new(5, 0);
        let landing = [0.0, 0.11, 0.22, 0.259].map(|t| (lit(&blink_in, t, stop, 20) * 100.0).round());
        assert_eq!(landing, [80.0, 56.0, 32.0, 32.0], "falling, then held");

        let cut = Point::new(4, 0);
        let tunnel = play("tunneling", LookPhase::Whole, Scene { cells: vec![cut], ..on_path(east(3)) });
        // Arrived at 24.
        assert_eq!([0.024, 0.084, 0.1439].map(|t| (lit(&tunnel, t, cut, 20) * 100.0).round()), [90.0, 45.0, 0.0], "falling to nothing");
    }
}
