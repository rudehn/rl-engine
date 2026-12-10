//! A path: a head travelling the cue's path, its trail fading behind it.
//!
//! Timed as Delve's lightning mockup is: the head reaches the `n`th cell
//! `n` paces after the part starts and stays on it a pace, and a cell is
//! drawn from then until it has lived its `life`; or, `behind`, from when
//! the head leaves it, as the teleport and tunneling mockups draw theirs,
//! so the last cell, which the head stops on, is never drawn or lit, nor
//! a branch beside a cell not yet shown. A cell where something
//! the use struck stood is left to what plays on whoever stands there, so
//! the path does not cover them, though it is lit; a cell the look draws a
//! ghost on is left to the ghost wholly, unlit, as the mockups leave the
//! cell a blink lands on and the one a creature is sent away from.

use atglyph_core::Point;
use atglyph_rules::look::{Forks, MAX_FORK_LENGTH, MAX_FORKS, On, PathPart};
use bevy::prelude::Color;

use super::{Shed, Shown, Stage, ramp_color, ramp_glyph, unit};
use crate::particles::Spark;

/// What `p`, part `index` of its look, shows at `ms` of the look's clock.
pub(super) fn frame(p: &PathPart, index: usize, stage: &Stage<'_>, ms: f32, out: &mut Shown) {
    let path = &stage.staged.scene.path;
    let local = ms - p.start.after as f32;
    // Gone whole at its end, if it states one.
    let gone = p.ends.is_some_and(|ends| ms >= stage.begins(ends, path.last().copied().unwrap_or_default()));
    if local < 0.0 || path.is_empty() || gone {
        return;
    }
    // Paces gone by: the cells reached, and the head on the last of them
    // until a pace after it reaches the end.
    let paces = if p.pace == 0 { usize::MAX } else { (local / p.pace as f32).floor() as usize };
    let reached = paces.min(path.len());
    // Behind the head, the cells it has left: every one reached but the
    // one it is on, and so never the last, where it stops.
    let shown = if p.behind { reached.saturating_sub(1) } else { reached };
    let head = (1..=path.len()).contains(&paces).then(|| paces - 1);
    let quantum = if p.reroll == 0 { 0 } else { (ms / p.reroll as f32).floor() as u64 };
    let age = |i: usize| local - (i as f32 + 1.0) * p.pace as f32;
    // One waver for the whole trail at once, picked every `every`.
    let flicker = p.flicker.map_or(1.0, |f| {
        let at = (ms / f.every.max(1) as f32).floor() as u64;
        1.0 - f32::from(f.percent.min(100)) / 100.0 * unit(stage.pick(index, WAVER | at, Point::new(0, 0)))
    });
    let oldest = ramp_color(&p.colors, 1.0);
    let struck = stage.places(On::Struck);
    let ghosted = stage.ghosted();
    for (i, &cell) in path.iter().enumerate().take(shown) {
        let age = age(i);
        if age >= p.life as f32 || ghosted.contains(&cell) {
            continue;
        }
        let old = age / p.life.max(1) as f32;
        let pick = stage.pick(index, quantum, cell);
        if let Some(light) = p.light
            && (i as u32 + 1).is_multiple_of(light.every.max(1))
        {
            out.lights.push(Shed { at: cell, color: light.color, radius: light.radius, strength: light.strength as f32 / 100.0 * (1.0 - old) * flicker });
        }
        if struck.contains(&cell) {
            continue;
        }
        let glyph = match (p.head, p.wave) {
            (Some(glyph), _) if head == Some(i) => glyph,
            _ if p.by_age => ramp_glyph(&p.glyphs, old),
            (_, Some(wave)) => {
                let crest = (ms / wave.ms.max(1) as f32 + (i + 1) as f32).sin() > wave.above as f32 / 100.0;
                p.glyphs.get(usize::from(!crest)).copied().unwrap_or('*')
            }
            _ => p.glyphs.get(pick as usize % p.glyphs.len().max(1)).copied().unwrap_or('*'),
        };
        // The head is drawn fresh; the trail wavers toward its oldest colour.
        let color = ramp_color(&p.colors, old);
        let color = if head == Some(i) { color } else { toward(oldest, color, flicker) };
        out.sparks.push(Spark { at: cell, glyph, color, sighted: true, ..Spark::default() });
    }
    // Behind its head, the head is never seen, and so sheds no light.
    if let (Some(h), Some(light), false) = (head, p.head_light, p.behind) {
        out.lights.push(Shed { at: path[h], color: light.color, radius: light.radius, strength: light.strength as f32 / 100.0 });
    }
    if let Some(forks) = &p.forks {
        branches(forks, index, stage, (quantum, ms), shown, &age, out);
    }
}

/// The bit a flicker's quantum is marked with, so its picks are never a
/// glyph's or a branch's.
const WAVER: u64 = 1 << 62;

/// `from` mixed `share` of the way to `to` in sRGB.
fn toward(from: Color, to: Color, share: f32) -> Color {
    let (a, b) = (from.to_srgba(), to.to_srgba());
    let ch = |a: f32, b: f32| a + (b - a) * share;
    Color::srgb(ch(a.red, b.red), ch(a.green, b.green), ch(a.blue, b.blue))
}

/// Short branches off the `shown` cells of the path, picked afresh each
/// reroll, as Delve's lightning mockup picks them: each leaves a cell the
/// head has passed, from the second to the one before the last shown, once
/// three are, and steps to one side of the path, now and then forward with
/// it, for one cell up to its length. A cell of it is drawn while the
/// path's cell it stands beside is shown and lives the fork's `life`, and
/// not where nothing can stand, the branch going on past it; with glyphs,
/// one picked at random, and with a shimmer, a colour picked at random
/// along its ramp every shimmer.
fn branches(forks: &Forks, index: usize, stage: &Stage<'_>, (quantum, ms): (u64, f32), shown: usize, age: &dyn Fn(usize) -> f32, out: &mut Shown) {
    let path = &stage.staged.scene.path;
    if shown < 3 || forks.length == 0 {
        return;
    }
    let shimmer = forks.shimmer.map(|every| WAVER | (1 << 61) | (ms / every.max(1) as f32).floor() as u64);
    for k in 0..forks.count.min(MAX_FORKS) {
        let pick = stage.pick(index, quantum, Point::new(k as i32, -1));
        let from = 1 + (pick % (shown as u64 - 2)) as usize;
        let ahead = path[from] - path[from - 1];
        let ahead = Point::new(ahead.x.signum(), ahead.y.signum());
        let side = if pick >> 8 & 1 == 0 { Point::new(-ahead.y, ahead.x) } else { Point::new(ahead.y, -ahead.x) };
        let (mut at, mut along) = (path[from], from);
        let length = 1 + (pick >> 16) % u64::from(forks.length.min(MAX_FORK_LENGTH));
        for j in 0..length {
            // A fresh pick a step, so a branch of any length is safe.
            let step_pick = stage.pick(index, quantum, Point::new(k as i32, -2 - j as i32));
            let forward = step_pick & 1 == 1;
            let step = if forward { side + ahead } else { side };
            at += step;
            along += usize::from(forward);
            let age = if along < shown { age(along) } else { -1.0 };
            if age < 0.0 || age >= forks.life as f32 || stage.staged.scene.walls.contains(&at) || path.contains(&at) {
                continue;
            }
            let along_ramp = shimmer.map_or(age / forks.life.max(1) as f32, |q| unit(stage.pick(index, q, at)));
            let color = ramp_color(&forks.colors, along_ramp);
            let glyph = if forks.glyphs.is_empty() { slant(step) } else { forks.glyphs[(step_pick >> 8) as usize % forks.glyphs.len()] };
            out.sparks.push(Spark { at, glyph, color, sighted: true, ..Spark::default() });
        }
    }
}

/// The glyph a step of a branch is drawn with, leaning the way it goes.
fn slant(step: Point) -> char {
    match (step.x, step.y) {
        (0, _) => '|',
        (_, 0) => '-',
        (x, y) if (x > 0) == (y > 0) => '\\',
        _ => '/',
    }
}

#[cfg(test)]
mod tests {
    use atglyph_bevy::Anchor;
    use atglyph_core::Point;
    use atglyph_core::geometry::chebyshev;
    use atglyph_rules::LookPhase;

    use super::super::tests::{beat, east, fixed, on_path};
    use super::super::{LookBeat, Scene};

    /// A path of `glyphs` and `extra` fields, a tenth of a second a cell,
    /// each cell living a quarter second after the head.
    fn plain(glyphs: &str, extra: &str) -> String {
        format!(r#"[(name: "p", parts: [Path(pace: 100, glyphs: [{glyphs}], colors: [(r: 255, g: 255, b: 255)], life: 250{extra})])]"#)
    }

    fn cells(beat: &LookBeat, t: f32) -> Vec<Point> {
        beat.frame(t, &fixed).iter().map(|s| s.at).collect()
    }

    /// The head reaches the `n`th cell `n` paces in, and each cell is drawn
    /// from then until it has lived its life, so the trail is the cells the
    /// head passed in the last life; once the last has lived it, nothing.
    #[test]
    fn a_path_grows_one_cell_each_pace_and_each_cell_lives_its_life_after_the_head() {
        let beat = beat(&plain("'-'", ""), LookPhase::Flight, on_path(east(6)));
        assert!(cells(&beat, 0.05).is_empty(), "not yet at the first cell");
        assert_eq!(cells(&beat, 0.1), east(1), "the first cell a pace in");
        assert_eq!(cells(&beat, 0.25), east(2), "the second two paces in");
        assert_eq!(cells(&beat, 0.35), [Point::new(2, 0), Point::new(3, 0)], "the first has lived its quarter second");
        assert_eq!(cells(&beat, 0.65), [Point::new(5, 0), Point::new(6, 0)], "arrived, the trail fading");
        assert_eq!((beat.hold, beat.draws), (0.6, 0.85), "held to the arrival, drawn until the last cell has lived");
        assert!(cells(&beat, 0.849).len() == 1 && cells(&beat, 0.85).is_empty(), "and then nothing");
        assert!(beat.frame(0.3, &fixed).iter().all(|s| s.glyph == '-' && s.sighted), "drawn with its glyph, only where seen");
    }

    /// A cell's glyph is picked again every `reroll` milliseconds and holds
    /// between, and a path that never rerolls keeps its picks.
    #[test]
    fn a_paths_glyphs_reroll_every_reroll_ms_and_hold_between() {
        let glyphs = "'a', 'b', 'c', 'd', 'e', 'f', 'g', 'h'";
        let reroll = r#", reroll: 40"#;
        let text = format!(r#"[(name: "p", parts: [Path(pace: 10, glyphs: [{glyphs}], colors: [(r: 255, g: 255, b: 255)], life: 2000{reroll})])]"#);
        let rerolled = beat(&text, LookPhase::Flight, on_path(east(8)));
        let glyphs_at = |t: f32| rerolled.frame(t, &fixed).iter().map(|s| s.glyph).collect::<String>();
        // 120 to 159 ms is one quantum of 40.
        assert_eq!(glyphs_at(0.121), glyphs_at(0.158), "held within a reroll");
        let later: Vec<String> = (4..12).map(|q| glyphs_at(q as f32 * 0.04 + 0.001)).collect();
        assert!(later.iter().any(|g| *g != glyphs_at(0.121)), "picked again after one: {later:?}");
        let still = format!(r#"[(name: "p", parts: [Path(pace: 10, glyphs: [{glyphs}], colors: [(r: 255, g: 255, b: 255)], life: 2000)])]"#);
        let still = beat(&still, LookPhase::Flight, on_path(east(8)));
        let picks = |t: f32| still.frame(t, &fixed).iter().map(|s| s.glyph).collect::<String>();
        assert_eq!(picks(0.1), picks(1.5), "never picked again with no reroll");
    }

    /// Branches leave only from cells the head has already reached, never
    /// the first, and none appear before the head has three cells behind
    /// it; each stays within its length of where it left.
    #[test]
    fn a_paths_forks_branch_only_off_cells_already_reached() {
        let forks = r#", reroll: 20, forks: (count: 4, length: 2, life: 2000, colors: [(r: 100, g: 100, b: 255)])"#;
        let text = format!(r#"[(name: "p", parts: [Path(pace: 30, glyphs: ['-'], colors: [(r: 255, g: 255, b: 255)], life: 2000{forks})])]"#);
        let path = east(20);
        let beat = beat(&text, LookPhase::Flight, on_path(path.clone()));
        let mut seen = 0;
        for i in 0..80 {
            let t = i as f32 * 0.01;
            let reached = ((t * 1000.0 / 30.0).floor() as usize).min(path.len());
            let off: Vec<Point> = beat.frame(t, &fixed).iter().map(|s| s.at).filter(|p| !path.contains(p)).collect();
            if reached < 3 {
                assert!(off.is_empty(), "no branch before three cells are reached, at {t}: {off:?}");
                continue;
            }
            seen += off.len();
            let anchors = &path[1..reached - 1];
            for p in off {
                assert!(anchors.iter().any(|a| chebyshev(*a, p) <= 2), "{p:?} branches off a reached cell at {t}, {reached} reached");
            }
        }
        assert!(seen > 0, "and branches are drawn");
    }

    /// With no light on its head, a path lights every `every`th cell of its
    /// trail, counted from the first, and no other.
    #[test]
    fn a_path_with_no_head_light_lights_only_every_nth_cell() {
        let light = r#", light: (every: 3, color: (r: 0, g: 0, b: 255), radius: 20, strength: 80)"#;
        let text = format!(r#"[(name: "p", parts: [Path(pace: 10, glyphs: ['-'], colors: [(r: 255, g: 255, b: 255)], life: 2000{light})])]"#);
        let beat = beat(&text, LookPhase::Flight, on_path(east(8)));
        let lit: Vec<Point> = beat.lights(0.1, &fixed).iter().map(|l| l.at).collect();
        assert_eq!(lit, [Point::new(3, 0), Point::new(6, 0)], "the third and the sixth");
        assert!(beat.lights(0.1, &fixed).iter().all(|l| l.radius == 20 && l.strength > 0.0 && l.strength <= 0.8));
    }

    /// Delve's lightning a tenth of a second in, as its mockup (option D)
    /// draws it: the head on the seventh cell, a hundred over fourteen,
    /// the seven cells reached drawn in zigzags, the newest nearly white,
    /// lit on every second cell and no light on the head of its own, and
    /// its branches off cells already reached.
    #[test]
    fn the_lightning_look_frame_at_100ms_matches_its_mockup() {
        let five = include_str!("../../../../atglyph-rules/tests/looks/delve_five.ron");
        let looks = super::super::tests::looks(five);
        let id = looks.expect("lightning");
        let path = east(31);
        let beat = LookBeat::new(id, Some(looks.get(id)), LookPhase::Flight, Scene { user: None, ..on_path(path.clone()) });
        let sparks = beat.frame(0.1, &fixed);
        let (on, off): (Vec<&crate::particles::Spark>, Vec<_>) = sparks.iter().partition(|s| s.at.y == 0);
        assert_eq!(on.iter().map(|s| s.at).collect::<Vec<_>>(), east(7), "seven cells reached");
        assert!(on.iter().all(|s| "/\\|-~≈¬⌐".contains(s.glyph)), "in zigzags: {on:?}");
        let head = on.iter().find(|s| s.at == Point::new(7, 0)).unwrap().color.to_srgba();
        assert!(head.red > 0.95 && head.green > 0.95 && head.blue > 0.95, "the head white: {head:?}");
        let lights: Vec<Point> = beat.lights(0.1, &fixed).iter().map(|l| l.at).collect();
        assert_eq!(lights, [Point::new(2, 0), Point::new(4, 0), Point::new(6, 0)], "every second cell, and nothing more");
        assert!(off.len() <= 8, "at most four branches of two: {off:?}");
        assert!(off.iter().all(|s| s.at.x >= 2 && s.at.x <= 8 && s.at.y.abs() <= 2), "off cells reached: {off:?}");
    }

    /// Teleport other and tunneling draw their trails behind the head, as
    /// their mockups (4D and 2B) draw `x < head`: the `n`th cell shows a pace
    /// after the head reaches it, `n + 1` paces in, already that pace old,
    /// unlit until then; lightning and slowness draw the cell the head is on.
    #[test]
    fn teleport_and_tunneling_draw_their_trails_behind_the_head_and_lightning_and_slowness_on_it() {
        let five = include_str!("../../../../atglyph-rules/tests/looks/delve_five.ron");
        let looks = super::super::tests::looks(five);
        let flight = |name: &str| {
            let id = looks.expect(name);
            LookBeat::new(id, Some(looks.get(id)), LookPhase::Flight, Scene { user: None, ..on_path(east(10)) })
        };
        let first = |beat: &LookBeat, cell: Point| (0..400).find(|ms| beat.frame(*ms as f32 / 1000.0, &fixed).iter().any(|s| s.at == cell));
        let first_lit = |beat: &LookBeat, cell: Point| (0..400).find(|ms| beat.lights(*ms as f32 / 1000.0, &fixed).iter().any(|l| l.at == cell));
        for (name, pace, life, lit) in [("teleport other", 12, 280.0, true), ("tunneling", 8, 200.0, false)] {
            let beat = flight(name);
            for n in [1, 3, 9] {
                assert_eq!(first(&beat, Point::new(n, 0)), Some((n + 1) * pace), "{name}: cell {n} once the head has left it");
                if lit {
                    assert_eq!(first_lit(&beat, Point::new(n, 0)), Some((n + 1) * pace), "{name}: and lit from then");
                }
            }
            assert_eq!(beat.hold * 1000.0, (10 * pace) as f32, "{name}: arriving as before");
            // A pace old when it shows: the colour a pace down its ramp.
            let shown = beat.frame(((2 * pace) as f32) / 1000.0, &fixed).into_iter().find(|s| s.at == Point::new(1, 0)).unwrap().color.to_srgba();
            let fresh = beat.frame(((2 * pace) as f32) / 1000.0, &fixed).len();
            assert_eq!(fresh, 1, "{name}: only the first cell behind the head");
            let path = looks.get(looks.expect(name)).path().unwrap();
            let expected = super::super::ramp_color(&path.colors, pace as f32 / life).to_srgba();
            assert!((shown.red - expected.red).abs() < 1e-3 && (shown.blue - expected.blue).abs() < 1e-3, "{name}: {shown:?} against {expected:?}");
        }
        for (name, pace) in [("lightning", 14), ("slowness", 28)] {
            let beat = flight(name);
            for n in [1, 3, 9] {
                assert_eq!(first(&beat, Point::new(n, 0)), Some(n * pace), "{name}: cell {n} as the head reaches it");
            }
        }
        let head = flight("slowness").frame(0.084, &fixed).into_iter().find(|s| s.at == Point::new(3, 0)).map(|s| s.glyph);
        assert_eq!(head, Some('●'), "slowness's head on the cell it has reached");
    }

    /// Behind its head, a path never draws or lights the cell it stops on,
    /// since the head stops there and never leaves it, as teleport's and
    /// tunneling's mockups (4D and 2B) draw `x < head` with the head held at
    /// the last cell: nothing of teleport's trail on the cell of whoever it
    /// was sent at, struck or not, and none of tunneling's `-` on the first
    /// cell it digs once the cut's flash there is over.
    #[test]
    fn a_path_drawn_behind_its_head_never_draws_or_lights_the_cell_it_stops_on() {
        let five = include_str!("../../../../atglyph-rules/tests/looks/delve_five.ron");
        let looks = super::super::tests::looks(five);
        let (path, last) = (east(10), Point::new(10, 0));
        for (name, struck) in [("teleport other", vec![]), ("teleport other", vec![Anchor::cell(last)]), ("tunneling", vec![])] {
            let id = looks.expect(name);
            let beat = LookBeat::new(id, Some(looks.get(id)), LookPhase::Flight, Scene { struck, ..on_path(path.clone()) });
            let at = |ms: u32| (beat.frame(ms as f32 / 1000.0, &fixed), beat.lights(ms as f32 / 1000.0, &fixed));
            for ms in 0..1000 {
                let (sparks, lights) = at(ms);
                assert!(!sparks.iter().any(|s| s.at == last) && !lights.iter().any(|l| l.at == last), "{name}: nothing on the last cell at {ms}");
            }
            assert!((0..1000).any(|ms| at(ms).0.iter().any(|s| s.at == Point::new(9, 0))), "{name}: the cell before it still drawn");
            if name == "teleport other" {
                // A light one cell across still reaches the cell beside it,
                // as the mockup's does, though less than its own.
                let light = super::super::LookLight::of(&at(10 * 12 + 1).1);
                let (stop, before) = (light.at(last)[0], light.at(Point::new(9, 0))[0]);
                assert!(stop > 0.0 && stop < before / 2.0, "{name}: lit from beside it, {stop} against {before}");
            }
        }
        // Tunneling whole, its path ending on the first cell it digs.
        let id = looks.expect("tunneling");
        let dug: Vec<Point> = (10..16).map(|x| Point::new(x, 0)).collect();
        let beat = LookBeat::new(id, Some(looks.get(id)), LookPhase::Whole, Scene { cells: dug, ..on_path(path.clone()) });
        for ms in 0..1600 {
            let first = beat.frame(ms as f32 / 1000.0, &fixed).into_iter().filter(|s| s.at == last).map(|s| s.glyph).collect::<Vec<_>>();
            assert!(!first.contains(&'-'), "no bolt on the first cell dug at {ms}: {first:?}");
        }
    }

    /// Behind its head, a path's branches leave only cells it shows, and
    /// are drawn only beside them: none before three are shown, and none
    /// beside the cell the head is on.
    #[test]
    fn a_path_drawn_behind_its_head_branches_only_off_cells_it_shows() {
        let forks = r#", behind: true, reroll: 10, forks: (count: 8, length: 3, life: 2000, colors: [(r: 100, g: 100, b: 255)])"#;
        let text = format!(r#"[(name: "p", parts: [Path(pace: 30, glyphs: ['-'], colors: [(r: 255, g: 255, b: 255)], life: 2000{forks})])]"#);
        let path = east(20);
        let beat = beat(&text, LookPhase::Flight, on_path(path.clone()));
        let mut seen = 0;
        for ms in 0..800 {
            let t = ms as f32 / 1000.0;
            // The cells the head has left: all but the one it is on.
            let shown = ((ms / 30) as usize).min(path.len()).saturating_sub(1);
            let off: Vec<Point> = beat.frame(t, &fixed).iter().map(|s| s.at).filter(|p| !path.contains(p)).collect();
            if shown < 3 {
                assert!(off.is_empty(), "no branch before three cells are shown, at {ms}: {off:?}");
                continue;
            }
            seen += off.len();
            assert!(off.iter().all(|p| p.x >= 1 && p.x <= shown as i32), "beside a cell shown at {ms}, {shown} shown: {off:?}");
        }
        assert!(seen > 0, "and branches are drawn");
    }

    /// Delve's five.
    const FIVE: &str = include_str!("../../../../atglyph-rules/tests/looks/delve_five.ron");

    /// The flight of `name` among the five over `scene`.
    fn flight_of(name: &str, scene: Scene) -> LookBeat {
        let looks = super::super::tests::looks(FIVE);
        let id = looks.expect(name);
        LookBeat::new(id, Some(looks.get(id)), LookPhase::Flight, scene)
    }

    /// `c` in whole sRGB channels.
    fn rgb(c: bevy::prelude::Color) -> [f32; 3] {
        let s = c.to_srgba();
        [s.red * 255.0, s.green * 255.0, s.blue * 255.0]
    }

    /// Lightning's trail as mockup D colours it: violet mixed toward white
    /// by 1.4 of its life left, at most all, times one flicker from 0.65 to
    /// 1 for the whole bolt at once, picked again each frame; so a cell is
    /// white while young and never darker than violet.
    #[test]
    fn lightnings_trail_whitens_by_its_mockups_curve_with_one_flicker_for_the_whole_bolt() {
        let beat = flight_of("lightning", on_path(east(31)));
        let mut flickers = Vec::new();
        for ms in (20..440).step_by(7) {
            let head = ms / 14;
            let mut f_here: Vec<f32> = Vec::new();
            for s in beat.frame(ms as f32 / 1000.0, &fixed).iter().filter(|s| s.at.y == 0 && s.at.x != head) {
                let [r, g, b] = rgb(s.color);
                assert!(r >= 169.5 && g >= 129.5 && (b - 255.0).abs() < 0.5, "never darker than violet at {ms}: {:?}", s.color);
                let age = ms as f32 - s.at.x as f32 * 14.0;
                let whiteness = (1.4 * (1.0 - age / 460.0)).min(1.0);
                f_here.push((r - 170.0) / 85.0 / whiteness);
                assert!(((g - 130.0) / 125.0 / whiteness - f_here[f_here.len() - 1]).abs() < 0.01, "on the line to white at {ms}");
            }
            let Some(first) = f_here.first().copied() else { continue };
            assert!(f_here.iter().all(|f| (f - first).abs() < 0.01), "one flicker for the whole bolt at {ms}: {f_here:?}");
            assert!((0.649..=1.001).contains(&first), "between 0.65 and 1 at {ms}: {first}");
            flickers.push(first);
        }
        assert!(flickers.iter().any(|f| (f - flickers[0]).abs() > 0.05), "and it flickers: {flickers:?}");
    }

    /// Lightning's branches as mockup D draws them: `/` or `\` at random,
    /// never `|` nor `-`, each a colour picked at random between violet and
    /// cyan, picked again within a branch's own glyph.
    #[test]
    fn lightnings_branches_lean_at_random_in_a_random_violet_to_cyan() {
        let beat = flight_of("lightning", on_path(east(31)));
        let (mut glyphs, mut colors) = (std::collections::BTreeSet::new(), Vec::new());
        for ms in 0..440 {
            for s in beat.frame(ms as f32 / 1000.0, &fixed).into_iter().filter(|s| s.at.y != 0) {
                glyphs.insert(s.glyph);
                let [r, g, b] = rgb(s.color);
                let u = (g - 130.0) / 100.0;
                assert!(
                    (r - (170.0 - 20.0 * u)).abs() < 0.5 && (b - 255.0).abs() < 0.5 && (-0.01..=1.01).contains(&u),
                    "between violet and cyan: {:?}",
                    s.color
                );
                colors.push(u);
            }
        }
        assert_eq!(glyphs.into_iter().collect::<String>(), "/\\", "both leans and nothing else");
        assert!(colors.iter().any(|u| *u < 0.3) && colors.iter().any(|u| *u > 0.7), "spread across it");
    }

    /// A creature lightning strikes is flashed white for 140 ms, then drawn
    /// as mockup D draws it, its own glyph from near white deepening to cyan
    /// by 460, and then as itself again.
    #[test]
    fn lightnings_struck_creature_goes_from_near_white_to_cyan_and_snaps_back() {
        let goblin = Point::new(5, 0);
        let who = bevy::prelude::Entity::from_raw_u32(7).unwrap();
        let own = vec![super::super::Own { who, glyph: 'g', color: atglyph_grid::Rgb::new(90, 200, 90) }];
        let beat = flight_of("lightning", Scene { struck: vec![Anchor::on(who, goblin)], own, ..on_path(east(10)) });
        // It stands where it was struck, followed there.
        let standing = |a: &Anchor| if a.follow == Some(who) { goblin } else { a.at };
        let drawn = |ms: f32| beat.frame(ms / 1000.0, &standing).into_iter().rfind(|s| s.at == goblin && s.glyph == 'g');
        // Reached at 5 × 14.
        for age in [141.0, 300.0, 459.0] {
            let s = drawn(70.0 + age).unwrap_or_else(|| panic!("drawn at {age}"));
            let k = 1.0 - age / 460.0;
            let want = [150.0 + 105.0 * k, 230.0 + 25.0 * k, 255.0];
            assert_eq!(s.glyph, 'g');
            assert!(rgb(s.color).iter().zip(want).all(|(got, want)| (got - want).abs() < 0.6), "at {age}: {:?} against {want:?}", s.color);
        }
        assert!(drawn(70.0 + 461.0).is_none(), "and itself again");
    }

    /// Slowness's trail as mockup 3A draws it: `~` where a sine of one
    /// radian a cell, moving back a cell every 60 ms, is above 0.3, `∙`
    /// elsewhere, so runs of `~` glide along it; the head `●`.
    #[test]
    fn slownesses_trail_wobbles_as_a_travelling_wave() {
        let beat = flight_of("slowness", on_path(east(26)));
        for ms in (30..700).step_by(13) {
            let head = ms / 28;
            for s in beat.frame(ms as f32 / 1000.0, &fixed) {
                let want = if s.at.x == head {
                    '●'
                } else if (ms as f32 / 60.0 + s.at.x as f32).sin() > 0.3 {
                    '~'
                } else {
                    '∙'
                };
                assert_eq!(s.glyph, want, "cell {} at {ms}", s.at.x);
            }
        }
    }

    /// Behind its head the head is never seen, so its own light is never
    /// shed either.
    #[test]
    fn a_path_behind_its_head_sheds_no_head_light() {
        let light = r#", behind: true, head_light: (color: (r: 255, g: 255, b: 255), radius: 20, strength: 50)"#;
        let beat = beat(&plain("'-'", light), LookPhase::Flight, on_path(east(6)));
        for ms in 0..900 {
            assert!(beat.lights(ms as f32 / 1000.0, &fixed).is_empty(), "no light at {ms}");
        }
    }
}
