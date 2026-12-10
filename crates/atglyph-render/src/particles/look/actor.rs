//! Actors: who a look keeps the map from drawing, and the ghosts it draws
//! in their place.
//!
//! A part on the user or on whoever was struck hides that actor by who it
//! is, wherever it stands, so a body the use carried off before its impact
//! played is not seen where it went; its ghost is drawn where the look
//! says, at the cell it left, where it stopped or where it was struck,
//! changing through its ramps as it comes apart or forms. A void takes
//! whoever stands at its centre from [`Void::hides_ms`] until it has
//! closed, a ghost drawn there with them.

use atglyph_bevy::Anchor;
use atglyph_core::Point;
use atglyph_grid::Rgb;
use atglyph_rules::look::{ActorPart, Face, GhostAt, Hide, Hue, Part, Void};
use bevy::prelude::Entity;

use super::{Shown, Stage, ramp_color, ramp_glyph};
use crate::particles::Spark;

/// What `p` draws at `ms` of the look's clock: each of its actors' ghosts,
/// from its `from` to its `until`, its glyph and colour `f` of the way along
/// their ramps, `Own` the actor's own as it was cued. A ghost whose ramps
/// name an actor's own look and whose actor had none is not drawn, nor one
/// on a void's centre once the void has taken it.
pub(super) fn frame(p: &ActorPart, stage: &Stage<'_>, ms: f32, out: &mut Shown) {
    let Some(ghost) = &p.ghost else { return };
    let span = ghost.until.saturating_sub(ghost.from).max(1) as f32;
    for who in stage.whose(p.on) {
        let Some(cell) = ghost_cell(ghost.at, &who, stage) else { continue };
        let age = ms - stage.begins(p.start, who.at) - ghost.from as f32;
        let ended = ghost.ends.is_some_and(|ends| ms >= stage.begins(ends, who.at));
        if age < 0.0 || age >= span || ended || is_taken(stage, cell, ms) {
            continue;
        }
        let own = stage.own(&who);
        let glyphs: Option<Vec<char>> = ghost
            .glyphs
            .iter()
            .map(|g| match g {
                Face::Own => own.map(|o| o.glyph),
                Face::Glyph(c) => Some(*c),
            })
            .collect();
        let colors: Option<Vec<Rgb>> = ghost
            .colors
            .iter()
            .map(|c| match c {
                Hue::Own => own.map(|o| o.color),
                Hue::Rgb(c) => Some(*c),
            })
            .collect();
        let (Some(glyphs), Some(colors)) = (glyphs, colors) else { continue };
        let f = age / span;
        out.sparks.push(Spark { at: cell, glyph: ramp_glyph(&glyphs, f), color: ramp_color(&colors, f), sighted: true, ..Spark::default() });
    }
}

/// Adds to `out` each of `p`'s actors it hides at `ms`: from its start for
/// its time, or until its phase is `over`.
pub(super) fn hides(p: &ActorPart, stage: &Stage<'_>, ms: f32, over: bool, out: &mut Vec<Entity>) {
    let Some(hide) = p.hide else { return };
    for who in stage.whose(p.on) {
        let Some(entity) = who.follow else { continue };
        let begins = stage.begins(p.start, who.at);
        let hidden = ms >= begins
            && match hide {
                Hide::For(lasts) => ms < begins + lasts as f32,
                Hide::Throughout => !over,
            };
        if hidden {
            out.push(entity);
        }
    }
}

/// Adds to `out` whoever a void on an actor has taken at `ms`: from
/// [`Void::hides_ms`] until it has closed.
pub(super) fn taken(p: &Void, stage: &Stage<'_>, ms: f32, out: &mut Vec<Entity>) {
    for who in stage.whose(p.on) {
        let Some(entity) = who.follow else { continue };
        if takes(p, ms - stage.begins(p.start, who.at)) {
            out.push(entity);
        }
    }
}

/// Whether a void `age` ms into its time has taken whoever stands at its
/// centre.
fn takes(p: &Void, age: f32) -> bool {
    age >= p.hides_ms() as f32 && age < (p.open as f32 + p.hold as f32 + p.close as f32)
}

/// Whether a void of the look playing now has taken what stands on `cell`,
/// its centre, at `ms`.
fn is_taken(stage: &Stage<'_>, cell: Point, ms: f32) -> bool {
    stage.staged.def.parts.iter().enumerate().any(|(index, part)| match part {
        Part::Void(p) if stage.staged.plays(index) => {
            stage.places(p.on).into_iter().any(|centre| centre == cell && takes(p, ms - stage.begins(p.start, centre)))
        }
        _ => false,
    })
}

/// The cell a ghost `at` is drawn on for `who`: where the user stood,
/// where the use stopped, where `who` was struck, or where `who` is drawn
/// now, none once it is gone.
pub(super) fn ghost_cell(at: GhostAt, who: &Anchor, stage: &Stage<'_>) -> Option<Point> {
    match at {
        GhostAt::Origin => Some(stage.staged.scene.origin),
        GhostAt::Stop => stage.staged.scene.stop,
        GhostAt::Struck => Some(who.at),
        GhostAt::Itself => stage.now(who),
    }
}

#[cfg(test)]
mod tests {
    use atglyph_bevy::prelude::*;
    use atglyph_core::Point;
    use atglyph_grid::Rgb;
    use atglyph_rules::{LookId, LookPhase};
    use bevy::prelude::*;

    use super::super::tests::{beat, drawn_at, east, fixed, looks, on_path, playing};
    use super::super::{LookBeat, Own, Scene};
    use crate::map_view::Glyph;
    use crate::particles::Particles;

    const GOBLIN: Color = Color::srgb(90.0 / 255.0, 200.0 / 255.0, 90.0 / 255.0);

    /// Someone to hide, as the map would draw it.
    fn someone() -> Entity {
        Entity::from_raw_u32(7).unwrap()
    }

    /// The one look in `parts`, played whole over `scene`.
    fn whole(parts: &str, scene: Scene) -> LookBeat {
        beat(&format!(r#"[(name: "a", parts: [{parts}])]"#), LookPhase::Whole, scene)
    }

    /// Delve's five.
    const FIVE: &str = include_str!("../../../../atglyph-rules/tests/looks/delve_five.ron");

    /// `phase` of the look `look` cued by `user` from `origin` along `path`,
    /// striking `struck` and covering `cells`.
    fn cue(look: LookId, phase: LookPhase, user: (Entity, Point), path: Vec<Point>, struck: Vec<Anchor>, cells: Vec<Point>) -> Cued {
        let stop = path.last().copied();
        let (who, origin) = user;
        Cued { actor: who, cue: Cue::Look { look, phase, user: Anchor::on(who, origin), origin, path, stop, struck, cells } }
    }

    /// The look named `name` in what `app` registered.
    fn named(app: &App, name: &str) -> LookId {
        app.world().resource::<atglyph_bevy::Registries>().looks.expect(name)
    }

    /// Through the plugin: an actor a look hides is not drawn where it
    /// stands, even once it has moved, until the hide's time is up, and
    /// is drawn again after it.
    #[test]
    fn a_hidden_actor_is_not_drawn_at_its_cell_until_its_time_and_is_after() {
        let (mut app, start, _, look) = playing(r#"[(name: "h", parts: [Actor(on: User, hide: For(200))])]"#, 8, false);
        let (cell, moved_to) = (start.offset(2, 0), start.offset(2, 1));
        let who = app.world_mut().spawn((Actor, Position(cell), Glyph::new('c', GOBLIN))).id();
        app.update();
        assert_eq!(drawn_at(&app, cell).glyph, 'c', "drawn before the look");
        app.world_mut().write_message(cue(look, LookPhase::Whole, (who, cell), Vec::new(), Vec::new(), Vec::new()));
        for frame in 0..18 {
            if frame == 8 {
                app.world_mut().get_mut::<Position>(who).unwrap().0 = moved_to;
            }
            app.update();
            let here = if frame < 8 { cell } else { moved_to };
            assert_ne!(drawn_at(&app, here).glyph, 'c', "hidden at frame {frame}, wherever it stands");
        }
        for _ in 0..5 {
            app.update();
        }
        assert_eq!(drawn_at(&app, moved_to).glyph, 'c', "and drawn once its time is up");
        assert!(app.world().resource::<crate::map_view::Hiding>().0.is_empty(), "nobody hidden");
    }

    /// A ghost is drawn at its cell from its `from` to its `until`, its
    /// glyph and colour going along their ramps, `Own` the actor's own as
    /// cued; one whose actor had no look of its own is not drawn.
    #[test]
    fn a_ghost_is_drawn_at_its_cell_through_its_ramps_until_its_time() {
        let parts = "Actor(on: User, ghost: (at: Origin, from: 100, until: 300, glyphs: [Own, Glyph('x')], colors: [Own, Rgb(r: 0, g: 0, b: 255)]))";
        let origin = Point::new(0, 0);
        let own = vec![Own { who: someone(), glyph: 'g', color: Rgb::new(200, 0, 0) }];
        let scene = Scene { user: Some(Anchor::on(someone(), origin)), own, ..on_path(east(4)) };
        let ghost = whole(parts, scene.clone());
        let at = |t: f32| ghost.frame(t, &fixed).into_iter().filter(|s| s.at == origin).map(|s| (s.glyph, s.color.to_srgba())).collect::<Vec<_>>();
        assert!(at(0.099).is_empty(), "not before its from");
        let first = at(0.1);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].0, 'g', "its own glyph");
        assert!((first[0].1.red - 200.0 / 255.0).abs() < 1e-3 && first[0].1.blue < 1e-3, "in its own colour");
        let late = at(0.25);
        assert_eq!(late[0].0, 'x', "the ramp's second glyph in its second half");
        assert!((late[0].1.red - 50.0 / 255.0).abs() < 2e-3 && (late[0].1.blue - 191.25 / 255.0).abs() < 2e-3, "three quarters to blue: {:?}", late[0].1);
        assert!(at(0.3).is_empty(), "gone at its until");
        let faceless = whole(parts, Scene { own: Vec::new(), ..scene });
        assert!(faceless.frame(0.2, &fixed).is_empty(), "no ghost of one with no look of its own");
    }

    /// A void takes whoever stands at its centre once `hides_at` of its
    /// close has passed, hiding them until it has closed, and a ghost
    /// drawn there is gone with them, whatever its `until`.
    #[test]
    fn a_void_hides_its_centres_actor_once_its_close_passes_hides_at() {
        let target = Point::new(5, 0);
        let parts = "Void(on: Struck, radius: 20, open: 100, hold: 50, close: 100, bg: (r: 4, g: 0, b: 10), rim: 'o', rim_color: (r: 200, g: 100, b: 255), hides_at: 50),
            Actor(on: Struck, ghost: (at: Struck, until: 400))";
        let own = vec![Own { who: someone(), glyph: 'g', color: Rgb::new(90, 200, 90) }];
        let void = whole(parts, Scene { struck: vec![Anchor::on(someone(), target)], own, ..on_path(east(5)) });
        // 100 open, 50 held and half the 100 close: 200.
        for (t, hidden) in [(0.0, false), (0.199, false), (0.2, true), (0.249, true), (0.25, false)] {
            assert_eq!(void.hides(t, false).contains(&someone()), hidden, "at {t}");
        }
        let ghost = |t: f32| void.frame(t, &fixed).into_iter().any(|s| s.at == target && s.glyph == 'g');
        assert!(ghost(0.199) && !ghost(0.2) && !ghost(0.249), "its ghost taken with it");
        assert!(ghost(0.25), "and drawn again once it has closed, as its until says");
    }

    /// Through the plugin, as the rules play it: a creature sent away is
    /// moved before its impact plays, and it is not drawn where it went
    /// while its void plays, only its ghost where it was struck until the
    /// void takes it; it is drawn where it went from the void's pop on,
    /// 460 ms in, while the pop's sparks fly on.
    #[test]
    fn a_teleported_actor_is_not_drawn_at_its_destination_before_the_look_reveals_it() {
        let (mut app, start, me, _) = playing(FIVE, 8, false);
        let look = named(&app, "teleport other");
        let (struck_at, sent_to) = (start.offset(5, 0), start.offset(-3, -3));
        let goblin = app.world_mut().spawn((Actor, Position(struck_at), Glyph::new('g', GOBLIN))).id();
        app.update();
        let path: Vec<Point> = (1..=5).map(|x| start.offset(x, 0)).collect();
        app.world_mut().write_message(cue(look, LookPhase::Impact, (me, start), path, vec![Anchor::on(goblin, struck_at)], Vec::new()));
        app.world_mut().get_mut::<Position>(goblin).unwrap().0 = sent_to;
        let (mut ghosted, mut there, mut hidden) = (Vec::new(), Vec::new(), Vec::new());
        let mut frames = 0;
        while app.world().resource::<Particles>().is_playing() || frames == 0 {
            app.update();
            frames += 1;
            there.push(drawn_at(&app, sent_to).glyph == 'g');
            hidden.push(app.world().resource::<crate::map_view::Hiding>().hides(goblin));
            ghosted.push(drawn_at(&app, struck_at).glyph == 'g');
        }
        // 10 ms a frame: the ghost to 310, the pop at 460, its sparks to 980.
        assert!(ghosted[..31].iter().all(|g| *g) && !ghosted[31..].iter().any(|g| *g), "its ghost until the void takes it: {ghosted:?}");
        assert!(hidden[..46].iter().all(|h| *h) && !hidden[46..].iter().any(|h| *h), "hidden until the pop: {hidden:?}");
        assert!(!there[..46].iter().any(|g| *g) && there[46..].iter().all(|g| *g), "not seen where it went until the pop, and seen from it on: {there:?}");
        assert!((97..=100).contains(&frames), "the look over at 980 ms: {frames}");
    }

    /// Through the plugin: a creature lightning strikes that steps away
    /// while the look plays is drawn once, where it is now, recoloured from
    /// near white to cyan over its own glyph, and never again where it was
    /// struck; and itself again once its time is up. Out of a branch's
    /// reach, so only a thrown spark now and then covers it.
    #[test]
    fn a_struck_creature_that_moves_is_drawn_once_where_it_is_ramped() {
        let (mut app, start, me, _) = playing(FIVE, 10, false);
        let look = named(&app, "lightning");
        let path: Vec<Point> = (1..=5).map(|x| start.offset(x, 0)).collect();
        let (struck_at, stepped_to) = (path[4], path[4].offset(0, 3));
        let goblin = app.world_mut().spawn((Actor, Position(struck_at), Glyph::new('g', GOBLIN))).id();
        app.update();
        app.world_mut().write_message(cue(look, LookPhase::Flight, (me, start), path, vec![Anchor::on(goblin, struck_at)], Vec::new()));
        let (mut drawn, mut ramped) = (0, 0);
        // 10 ms a frame: reached at 70, its own glyph recoloured from 210 to 530.
        for frame in 0..60 {
            if frame == 15 {
                app.world_mut().get_mut::<Position>(goblin).unwrap().0 = stepped_to;
            }
            app.update();
            let (old, new) = (drawn_at(&app, struck_at), drawn_at(&app, stepped_to));
            if frame < 15 {
                continue;
            }
            assert_ne!(old.glyph, 'g', "never where it was struck once it has stepped away, at frame {frame}");
            if new.glyph != 'g' {
                continue;
            }
            drawn += 1;
            if (23..51).contains(&frame) {
                let fg = new.fg.to_srgba();
                assert!(fg.blue > 0.9 && fg.red > 0.55, "near white to cyan, not its green, at frame {frame}: {fg:?}");
                ramped += 1;
            }
        }
        assert!(drawn >= 30 && ramped >= 20, "drawn where it is but under a passing spark, ramped: {drawn} and {ramped} frames");
        for _ in 0..30 {
            app.update();
        }
        assert_eq!(drawn_at(&app, stepped_to).fg.to_srgba(), GOBLIN.to_srgba(), "and itself once its time is up");
    }

    /// Through the plugin: a creature lightning strikes that dies while
    /// the look plays leaves no ghost of itself where it stood.
    #[test]
    fn a_struck_creature_that_dies_leaves_no_ghost() {
        let (mut app, start, me, _) = playing(FIVE, 10, false);
        let look = named(&app, "lightning");
        let path: Vec<Point> = (1..=5).map(|x| start.offset(x, 0)).collect();
        let struck_at = path[4];
        let goblin = app.world_mut().spawn((Actor, Position(struck_at), Glyph::new('g', GOBLIN))).id();
        app.update();
        app.world_mut().write_message(cue(look, LookPhase::Flight, (me, start), path, vec![Anchor::on(goblin, struck_at)], Vec::new()));
        for frame in 0..70 {
            if frame == 12 {
                app.world_mut().despawn(goblin);
            }
            app.update();
            if frame >= 12 {
                assert_ne!(drawn_at(&app, struck_at).glyph, 'g', "no ghost where it died, at frame {frame}");
            }
        }
    }

    /// Through the plugin, as the rules play it: a blink's user is not
    /// drawn where it stood while its flight plays, the frame its landing
    /// waits for among them, nor where it lands, until it has formed there
    /// 220 ms after landing, when it is drawn as itself.
    #[test]
    fn a_blinks_user_is_hidden_from_its_flight_until_it_has_formed_where_it_lands() {
        let (mut app, start, _, _) = playing(FIVE, 10, false);
        let look = named(&app, "blinking");
        let (origin, stop) = (start.offset(-3, 0), start.offset(3, 0));
        let user = app.world_mut().spawn((Actor, Position(origin), Glyph::new('@', Color::WHITE))).id();
        app.update();
        let hidden = |app: &App| app.world().resource::<crate::map_view::Hiding>().hides(user);
        let path: Vec<Point> = (1..=6).map(|x| origin.offset(x, 0)).collect();
        app.world_mut().write_message(cue(look, LookPhase::Flight, (user, origin), path.clone(), Vec::new(), Vec::new()));
        let mut flown = 0;
        loop {
            app.update();
            flown += 1;
            assert!(hidden(&app), "hidden in flight, at frame {flown}");
            assert_ne!(drawn_at(&app, stop).glyph, '@', "and not at the stop");
            if !app.world().resource::<Particles>().is_waited_on() {
                break;
            }
        }
        // 160 to come apart and 6 cells at 7: the use lands at 202.
        assert!((20..=22).contains(&flown), "{flown}");
        // The rules move it as it lands, and cue the impact.
        app.world_mut().get_mut::<Position>(user).unwrap().0 = stop;
        app.world_mut().write_message(cue(look, LookPhase::Impact, (user, origin), path, Vec::new(), Vec::new()));
        for frame in 0..26 {
            app.update();
            assert_eq!(hidden(&app), frame < 22, "forming until 220, at frame {frame}");
            assert_ne!(drawn_at(&app, origin).glyph, '@', "never back where it stood");
        }
        let formed = drawn_at(&app, stop);
        let white = formed.fg.to_srgba();
        assert!(formed.glyph == '@' && [white.red, white.green, white.blue].iter().all(|c| *c > 0.999), "and itself once formed: {formed:?}");
    }

    /// Blinking's ghosts, as its mockup draws them: its own glyph where it
    /// stood until halfway through coming apart, under the motes thrown
    /// off it, then a mote; and where it lands a mote for 45 percent of the
    /// 220 it takes to form, then its own glyph whitening.
    #[test]
    fn blinkings_ghosts_come_apart_and_form_as_its_mockup_does() {
        let defs = looks(FIVE);
        let id = defs.expect("blinking");
        let (origin, stop) = (Point::new(0, 0), Point::new(6, 0));
        let own = vec![Own { who: someone(), glyph: '@', color: Rgb::new(240, 240, 240) }];
        let scene = Scene { user: Some(Anchor::on(someone(), origin)), own, ..on_path(east(6)) };
        let flight = LookBeat::new(id, Some(defs.get(id)), LookPhase::Flight, scene.clone());
        let impact = LookBeat::new(id, Some(defs.get(id)), LookPhase::Impact, scene);
        // A ghost is the first spark on its cell, under what is thrown.
        let ghost = |beat: &LookBeat, t: f32, at: Point| beat.frame(t, &fixed).into_iter().find(|s| s.at == at).map(|s| (s.glyph, s.color.to_srgba()));
        assert_eq!(ghost(&flight, 0.0, origin).map(|g| g.0), Some('@'));
        assert_eq!(ghost(&flight, 0.079, origin).map(|g| g.0), Some('@'), "its own glyph until halfway");
        assert_eq!(ghost(&flight, 0.081, origin).map(|g| g.0), Some('∙'), "then a mote");
        let cyan = ghost(&flight, 0.107, origin).expect("cyan by two thirds").1;
        assert!((cyan.red - 130.0 / 255.0).abs() < 2e-3 && (cyan.green - 240.0 / 255.0).abs() < 2e-3, "{cyan:?}");
        let streak = flight.frame(0.25, &fixed);
        assert!(streak.iter().any(|s| s.at == Point::new(5, 0)) && streak.iter().all(|s| s.at != stop), "nothing of the path on where it lands");
        assert!(flight.lights(0.25, &fixed).iter().all(|l| l.at != stop), "nor its light");
        assert_eq!(ghost(&impact, 0.0, stop).map(|g| g.0), Some('∙'));
        assert_eq!(ghost(&impact, 0.098, stop).map(|g| g.0), Some('∙'));
        assert_eq!(ghost(&impact, 0.1, stop).map(|g| g.0), Some('@'), "its own glyph from 45 percent");
        assert!(impact.frame(0.221, &fixed).iter().all(|s| s.at != stop || s.glyph != '@'), "and none once formed");
    }

    /// Blinking's streak leaves from where its user stood, as mockup 1A's
    /// streak loop starts there: from 160 a fresh `•` for 30 ms, a mote
    /// while it is under half its 420 old, then a speck, cyan going deep
    /// blue, under the motes thrown off it, and lit by 0.35 of cyan falling
    /// to nothing. The path's own cells age the same way.
    #[test]
    fn blinkings_streak_leaves_from_where_it_stood_as_its_mockup_does() {
        let defs = looks(FIVE);
        let id = defs.expect("blinking");
        let origin = Point::new(0, 0);
        let scene = Scene { user: Some(Anchor::on(someone(), origin)), ..on_path(east(16)) };
        let flight = LookBeat::new(id, Some(defs.get(id)), LookPhase::Flight, scene);
        let streak = |t: f32| flight.frame(t, &fixed).into_iter().find(|s| s.at == origin).map(|s| (s.glyph, s.color.to_srgba()));
        // Ages short of the cut at 532, 372 after it left.
        for age in [0.0, 29.0, 31.0, 209.0, 211.0, 300.0, 371.0] {
            let (glyph, color) = streak((160.0 + age) / 1000.0).unwrap_or_else(|| panic!("drawn at {age}"));
            let (want, rgb) = mockup_streak(age);
            assert_eq!(glyph, want, "at {age} ms old");
            assert!((color.red - rgb[0]).abs() < 2e-3 && (color.green - rgb[1]).abs() < 2e-3 && (color.blue - rgb[2]).abs() < 2e-3, "at {age}: {color:?}");
            let lit: f32 = flight.lights((160.0 + age) / 1000.0, &fixed).iter().filter(|l| l.at == origin && l.radius == 10).map(|l| l.strength).sum();
            assert!((lit - 0.35 * (1.0 - age / 420.0)).abs() < 2e-3, "lit at {age}: {lit}");
        }
        let cell = Point::new(3, 0);
        // Reached at 160 + 3 * 7.
        for age in [0.0, 31.0, 211.0] {
            let drawn = flight.frame((181.0 + age) / 1000.0, &fixed).into_iter().find(|s| s.at == cell).map(|s| s.glyph);
            assert_eq!(drawn, Some(mockup_streak(age).0), "the path's cell at {age} ms old");
        }
    }

    /// The glyph and colour mockup 1A draws a cell of blinking's streak
    /// with, `age` ms after the head reached it.
    fn mockup_streak(age: f32) -> (char, [f32; 3]) {
        let k = 1.0 - age / 420.0;
        let glyph = if age < 30.0 {
            '•'
        } else if k > 0.5 {
            '∙'
        } else {
            '·'
        };
        let mix = |deep: f32, cyan: f32| (deep + (cyan - deep) * k) / 255.0;
        (glyph, [mix(40.0, 130.0), mix(90.0, 240.0), mix(160.0, 255.0)])
    }

    /// Mockup 1A draws its streak only until 260 after the motes arrive,
    /// so every cell of it, where the user stood among them, is gone then
    /// with its light, however far the blink: across 16 cells, at 532 ms,
    /// though its first cells would have lived to 580; across 3, at 441,
    /// the cells near its start still fresh enough to be seen till then.
    /// The landing's light goes then too, and nothing is left of the look.
    #[test]
    fn blinkings_whole_streak_is_gone_260_after_it_arrives_however_far() {
        let defs = looks(FIVE);
        let id = defs.expect("blinking");
        let origin = Point::new(0, 0);
        for (cells, gone) in [(16, 532.0), (3, 441.0)] {
            let scene = Scene { user: Some(Anchor::on(someone(), origin)), ..on_path(east(cells)) };
            let whole = LookBeat::new(id, Some(defs.get(id)), LookPhase::Whole, scene);
            let trail: Vec<Point> = std::iter::once(origin).chain(east(cells - 1)).collect();
            let shown = |t: f32| whole.frame(t, &fixed).into_iter().filter(|s| trail.contains(&s.at) && "•∙·".contains(s.glyph)).count();
            let lit = |t: f32| whole.lights(t, &fixed).len();
            let before = (gone - 1.0) / 1000.0;
            assert!(shown(before) >= trail.len() - 1, "{cells}: the streak still there at {before}: {}", shown(before));
            assert!(whole.frame(before, &fixed).iter().any(|s| s.at == origin), "{cells}: where it stood too");
            assert!(lit(before) > 0, "{cells}: lit");
            assert_eq!((whole.frame(gone / 1000.0, &fixed).len(), lit(gone / 1000.0)), (0, 0), "{cells}: nothing at {gone}");
            assert_eq!(whole.draws * 1000.0, gone, "{cells}: and over then");
        }
    }

    /// Slowness's trail, as mockup 3A draws it only while the head is on
    /// its way, is gone, glyphs and light, the moment it strikes.
    #[test]
    fn slownesss_trail_is_gone_as_it_strikes() {
        let defs = looks(FIVE);
        let id = defs.expect("slowness");
        let target = Point::new(9, 0);
        let scene = Scene { struck: vec![Anchor::cell(target)], ..on_path(east(9)) };
        let flight = LookBeat::new(id, Some(defs.get(id)), LookPhase::Flight, scene);
        // 9 cells at 28: it strikes at 252.
        assert!(flight.frame(0.251, &fixed).len() >= 5 && !flight.lights(0.251, &fixed).is_empty(), "the trail on its way");
        assert!(flight.frame(0.252, &fixed).is_empty() && flight.lights(0.252, &fixed).is_empty(), "and none once it strikes");
    }

    /// Through the plugin, each of Delve's five, played whole along a path
    /// running out of sight, striking a creature in sight and cutting the
    /// cells at its end: nothing drawn or lit on a cell the player does not
    /// see, slowness never tinting its target, and each over at its
    /// duration and not before.
    #[test]
    fn each_of_delves_five_plays_to_its_duration_without_a_spark_off_the_seen_cells() {
        let defs = looks(FIVE);
        for name in ["lightning", "blinking", "tunneling", "slowness", "teleport other"] {
            let (mut app, start, me, _) = playing(FIVE, 5, false);
            let look = named(&app, name);
            let path: Vec<Point> = (1..=9).map(|x| start.offset(x, 0)).collect();
            let target = path[3];
            let goblin = app.world_mut().spawn((Actor, Position(target), Glyph::new('g', GOBLIN))).id();
            app.update();
            let viewshed = app.world().get::<Viewshed>(me).unwrap().clone();
            let near: Vec<Point> = (-8..=8).flat_map(|dy| (-8..=14).map(move |dx| start.offset(dx, dy))).collect();
            let (seen, unseen): (Vec<Point>, Vec<Point>) = near.into_iter().partition(|p| viewshed.can_see(*p));
            assert!(path.iter().any(|p| !viewshed.can_see(*p)) && viewshed.can_see(target), "{name}: the path runs out of sight past the target");
            let before: Vec<_> = unseen.iter().map(|p| drawn_at(&app, *p)).collect();
            let cells = path[6..].to_vec();
            let struck = vec![Anchor::on(goblin, target)];
            app.world_mut().write_message(cue(look, LookPhase::Whole, (me, start), path.clone(), struck, cells.clone()));
            let anchors = atglyph_rules::look::Anchors { path: path.len() as u32, cells: cells.len() as u32, struck: 1, stop: true, user: true };
            let lasts = defs.get(defs.expect(name)).duration_ms(anchors);
            let frames = (lasts / 10) as usize;
            let mut changed = false;
            for frame in 0..frames + 2 {
                app.update();
                let now: Vec<_> = unseen.iter().map(|p| drawn_at(&app, *p)).collect();
                assert_eq!(now, before, "{name}: nothing drawn or lit out of sight at frame {frame}");
                changed |= seen.iter().any(|p| drawn_at(&app, *p).glyph != '.' && *p != start && *p != target);
                if frame + 2 < frames {
                    assert!(app.world().resource::<Particles>().is_playing(), "{name}: still playing at frame {frame} of {frames}");
                }
            }
            assert!(changed, "{name}: drawn where it is seen");
            assert!(!app.world().resource::<Particles>().is_playing(), "{name}: over at {lasts} ms");
        }
        let target = Point::new(4, 0);
        let slowness = LookBeat::new(
            defs.expect("slowness"),
            Some(defs.get(defs.expect("slowness"))),
            LookPhase::Whole,
            Scene { struck: vec![Anchor::cell(target)], ..on_path(east(9)) },
        );
        for ms in (0..1800).step_by(10) {
            let on_it = slowness.frame(ms as f32 / 1000.0, &fixed).into_iter().filter(|s| s.at == target);
            assert!(on_it.into_iter().all(|s| s.tint.is_none() && s.bg.is_none() && s.glow == 0.0), "slowness never dims its target, at {ms} ms");
        }
    }
}
