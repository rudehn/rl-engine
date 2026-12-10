//! Emitters: particles thrown out of where a part plays, drawn in to it,
//! or dropped onto it.
//!
//! Each particle's way, speed and life are picks from the part's hash with
//! the particle's number in it, as a blast's thrown sparks are, and its
//! place is worked out from its age alone, so a frame is the same however
//! often or late it is drawn. A thrown particle that would pass through a
//! wall read when the look was cued dies there, as the mockups' do.

use std::f32::consts::TAU;

use atglyph_core::Point;
use atglyph_core::seed::mix64;
use atglyph_rules::look::{Converge, Shine, Sink, Spray};

use super::{ASPECT, Shed, Shown, Stage, cell_at, ramp_color, ramp_glyph, unit};
use crate::particles::Spark;

/// Milliseconds between the looks a thrown particle's way is checked at,
/// short enough that the fastest goes no more than half a cell between.
const SAMPLE_MS: f32 = 5.0;

/// What a spray, part `index` of its look, shows at `ms` of the look's
/// clock: each particle thrown from where it plays, all round or in a cone
/// along the path, slowing under nothing and falling under its gravity,
/// through its ramps over its life.
pub(super) fn spray(p: &Spray, index: usize, stage: &Stage<'_>, ms: f32, out: &mut Shown) {
    // A cone with no path to run along is thrown all round.
    let cone = p.spread.zip(stage.ahead());
    let gravity = p.gravity as f32 / 10.0;
    for place in stage.places(p.on) {
        let age = ms - stage.begins(p.start, place);
        if age < 0.0 || age >= p.life.1 as f32 {
            continue;
        }
        for i in 0..p.count {
            let pick = stage.pick(index, u64::from(i), place);
            let share = |k: u64| unit(mix64(pick ^ k));
            let life = between(p.life, share(1));
            if age >= life {
                continue;
            }
            let angle = match cone {
                Some((spread, ahead)) => ahead + (share(2) - 0.5) * (spread as f32).to_radians(),
                None => share(2) * TAU,
            };
            let speed = between(p.speed, share(3)) / 10.0;
            let (vx, vy) = (angle.cos() * speed, angle.sin() * speed * ASPECT);
            let at = |ms: f32| {
                let s = ms / 1000.0;
                cell_at(place, vx * s, vy * s + gravity * s * s / 2.0)
            };
            if let Some(cell) = thrown(stage, place, age, at) {
                draw(cell, age / life, &p.glyphs, &p.colors, p.light, out);
            }
        }
    }
}

/// What a converge, part `index` of its look, shows at `ms`: its particles
/// on a ring round where it plays, drawn in to it over its time, fast at
/// first and slowing as they arrive.
pub(super) fn converge(p: &Converge, index: usize, stage: &Stage<'_>, ms: f32, out: &mut Shown) {
    for place in stage.places(p.on) {
        let age = ms - stage.begins(p.start, place);
        if age < 0.0 || age >= p.ms as f32 {
            continue;
        }
        let f = age / p.ms as f32;
        // Eased out, as the mockup's pull is: most of the way in the first
        // third, then slowing to arrive at its time.
        let out_by = p.radius as f32 / 10.0 * (1.0 - f) * (1.0 - f);
        // Spaced evenly round the ring, as the mockup spaces them, the ring
        // turned by the part's pick.
        let turn = unit(stage.pick(index, 0, place)) * TAU;
        for i in 0..p.count {
            let angle = turn + i as f32 / p.count as f32 * TAU;
            let cell = cell_at(place, angle.cos() * out_by, angle.sin() * out_by * ASPECT);
            // Drawn in rather than thrown, so one on a wall is not drawn
            // there and shows once it is in.
            if !stage.blocked(place, cell) {
                draw(cell, f, &p.glyphs, &p.colors, p.light, out);
            }
        }
    }
}

/// What a sink, part `index` of its look, shows at `ms`: a particle
/// appearing above where it plays every `every` for its time, each falling
/// straight down until it lives its life or reaches the row it falls onto,
/// where it is gone, so what it falls on is never covered.
pub(super) fn sink(p: &Sink, index: usize, stage: &Stage<'_>, ms: f32, out: &mut Shown) {
    let (height, speed) = (p.height as f32 / 10.0, p.speed.max(1) as f32 / 10.0);
    let fall = height / speed * 1000.0;
    let life = p.life.map_or(fall, |life| (life as f32).min(fall));
    let every = p.every.max(1);
    for place in stage.places(p.on) {
        let since = ms - stage.begins(p.start, place);
        if since < 0.0 {
            continue;
        }
        for j in 0..p.lasting.div_ceil(every) {
            let age = since - (j * every) as f32;
            if age < 0.0 || age >= life {
                continue;
            }
            let across = (unit(stage.pick(index, u64::from(j), place)) * 2.0 - 1.0) * p.spread as f32 / 10.0;
            let at = |ms: f32| cell_at(place, across, speed * ms / 1000.0 - height);
            // Reaching the row it falls onto, it has landed.
            if at(age).y >= place.y {
                continue;
            }
            if let Some(cell) = thrown(stage, place, age, at) {
                draw(cell, age / life, &p.glyphs, &p.colors, None, out);
            }
        }
    }
}

/// `share` of the way from the least of `range` to the most.
fn between((least, most): (u32, u32), share: f32) -> f32 {
    least as f32 + (most - least) as f32 * share
}

/// Where a particle thrown from `place` and at `at(ms)` that many
/// milliseconds on is `age` in, or `None` once it has met a wall on the
/// way: looked at every [`SAMPLE_MS`] from its start, so its way is the
/// same however its frames fall.
fn thrown(stage: &Stage<'_>, place: Point, age: f32, at: impl Fn(f32) -> Point) -> Option<Point> {
    let samples = (age / SAMPLE_MS).floor() as u32;
    let clear = (0..=samples).map(|k| k as f32 * SAMPLE_MS).chain([age]).all(|ms| !stage.blocked(place, at(ms)));
    clear.then(|| at(age))
}

/// A particle on `cell`, `f` of the way through its life, drawn through its
/// ramps and lighting round it less as it ages.
fn draw(cell: Point, f: f32, glyphs: &[char], colors: &[atglyph_grid::Rgb], light: Option<Shine>, out: &mut Shown) {
    out.sparks.push(Spark { at: cell, glyph: ramp_glyph(glyphs, f), color: ramp_color(colors, f), sighted: true, ..Spark::default() });
    if let Some(light) = light {
        out.lights.push(Shed { at: cell, color: light.color, radius: light.radius, strength: light.strength as f32 / 100.0 * (1.0 - f) });
    }
}

#[cfg(test)]
mod tests {
    use atglyph_core::Point;
    use atglyph_core::geometry::chebyshev;
    use atglyph_rules::LookPhase;

    use super::super::tests::{beat, east, fixed, on_path};
    use super::super::{LookBeat, Scene};

    /// The one look in `parts`, played whole over `scene`.
    fn whole(parts: &str, scene: Scene) -> LookBeat {
        beat(&format!(r#"[(name: "e", parts: [{parts}])]"#), LookPhase::Whole, scene)
    }

    fn cells(beat: &LookBeat, t: f32) -> Vec<Point> {
        beat.frame(t, &fixed).iter().map(|s| s.at).collect()
    }

    const WHITE: &str = "(r: 255, g: 255, b: 255)";

    /// A spray throws its count out at once, each particle living a life
    /// of its own between the least and the most and gone after it, none
    /// coming back; with one life for all, all go together.
    #[test]
    fn a_spray_throws_its_count_out_and_each_particle_dies_at_its_life() {
        let spray =
            |life: &str| whole(&format!("Spray(on: Origin, count: 6, speed: (100, 100), life: {life}, glyphs: ['*'], colors: [{WHITE}])"), Scene::default());
        let varied = spray("(100, 300)");
        assert_eq!(cells(&varied, 0.001).len(), 6, "all six thrown at once");
        let counts: Vec<usize> = (0..32).map(|i| cells(&varied, i as f32 * 0.01).len()).collect();
        assert!(counts.windows(2).all(|w| w[1] <= w[0]), "and none comes back: {counts:?}");
        assert!(counts[20] < 6 && counts[20] > 0, "some gone by two tenths, some not: {counts:?}");
        assert_eq!(counts[30], 0, "and all by the most life");
        assert_eq!(varied.draws, 0.3, "played as long as the longest life");
        let even = spray("(200, 200)");
        let out = cells(&even, 0.199);
        assert_eq!(out.len(), 6, "six alive to the end of their life");
        assert!(out.iter().all(|p| (1..=2).contains(&chebyshev(Point::new(0, 0), *p))), "two cells out at ten a second: {out:?}");
        assert!(cells(&even, 0.2).is_empty(), "and gone at it");
    }

    /// A spray with a spread throws every particle within its cone, which
    /// runs on the way the path ran; one with none throws all round.
    #[test]
    fn a_spray_in_a_cone_throws_only_within_its_spread_along_the_path() {
        let spray = |spread: &str| {
            whole(&format!("Spray(on: Stop, count: 20{spread}, speed: (100, 200), life: (400, 400), glyphs: ['*'], colors: [{WHITE}])"), on_path(east(5)))
        };
        let stop = Point::new(5, 0);
        let cone = cells(&spray(", spread: 60"), 0.3);
        assert_eq!(cone.len(), 20);
        assert!(cone.iter().all(|p| p.x - stop.x > 0 && (p.y - stop.y).abs() < p.x - stop.x), "all ahead within the cone: {cone:?}");
        assert!(cone.iter().any(|p| p.y != stop.y), "and spread across it: {cone:?}");
        let round = cells(&spray(""), 0.3);
        assert!(round.iter().any(|p| p.x < stop.x), "all round with no spread: {round:?}");
    }

    /// A thrown particle that would pass into a wall dies there, never
    /// drawn on or past it, and does not come back.
    #[test]
    fn a_spray_particle_that_would_enter_a_wall_dies_there() {
        let walls = (-10..=10).map(|y| Point::new(2, y)).collect();
        let beat = whole(
            &format!("Spray(on: Origin, count: 30, speed: (100, 100), life: (1000, 1000), glyphs: ['*'], colors: [{WHITE}])"),
            Scene { walls, ..Scene::default() },
        );
        let counts: Vec<usize> = (0..60).map(|i| cells(&beat, i as f32 * 0.01).len()).collect();
        for i in 0..60 {
            let out = cells(&beat, i as f32 * 0.01);
            assert!(out.iter().all(|p| p.x < 2), "nothing on or past the wall at {i}0 ms: {out:?}");
        }
        assert!(counts.windows(2).all(|w| w[1] <= w[0]), "none comes back: {counts:?}");
        assert!(counts[59] < 30 && counts[59] > 0, "those thrown at the wall are gone, the rest fly on: {counts:?}");
    }

    /// A converge's particles start on a ring at its radius round where it
    /// plays and are drawn in to it over its time, through their ramps.
    #[test]
    fn a_converge_draws_its_ring_in_to_the_anchor_over_its_time() {
        let beat = whole(&format!("Converge(on: Stop, count: 8, radius: 40, ms: 400, glyphs: ['a', 'b'], colors: [{WHITE}])"), on_path(east(5)));
        let stop = Point::new(5, 0);
        let far = |t: f32| cells(&beat, t).iter().map(|p| chebyshev(stop, *p)).collect::<Vec<_>>();
        assert_eq!(far(0.001).len(), 8, "all on the ring");
        assert!(far(0.001).iter().all(|d| (2..=4).contains(d)) && far(0.001).contains(&4), "four cells out: {:?}", far(0.001));
        assert!(far(0.2).iter().all(|d| *d <= 1), "drawn in, quick at first: {:?}", far(0.2));
        assert!(far(0.399).iter().all(|d| *d == 0), "arrived by its time: {:?}", far(0.399));
        assert!(cells(&beat, 0.4).is_empty(), "and gone at it");
        assert!(beat.frame(0.001, &fixed).iter().all(|s| s.glyph == 'a') && beat.frame(0.399, &fixed).iter().all(|s| s.glyph == 'b'), "through its glyphs");
    }

    /// A sink drops one particle every `every` for its time, each from its
    /// height above where it plays and falling straight down, gone as it
    /// reaches the row it falls onto.
    #[test]
    fn a_sink_drops_a_particle_every_every_ms_for_its_time() {
        let beat = whole(&format!("Sink(on: Stop, every: 100, lasting: 500, height: 30, speed: 100, glyphs: ['.'], colors: [{WHITE}])"), on_path(east(5)));
        let stop = Point::new(5, 0);
        let rows = |t: f32| {
            let out = cells(&beat, t);
            assert!(out.iter().all(|p| p.x == stop.x && p.y < stop.y), "straight above it at {t}: {out:?}");
            let mut rows: Vec<i32> = out.iter().map(|p| p.y - stop.y).collect();
            rows.sort();
            rows
        };
        assert_eq!(rows(0.04), [-3], "the first, three cells up");
        assert_eq!(rows(0.14), [-3, -2], "a second a tenth later");
        assert_eq!(rows(0.22), [-3, -2, -1], "each falling ten cells a second");
        assert_eq!(rows(0.35), [-2, -1], "the first gone as it reaches the row");
        assert_eq!(rows(0.6), [-1], "the fifth and last");
        assert!(rows(0.7).is_empty(), "and no sixth");
    }
}
