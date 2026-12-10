//! A named look played: the cue's anchors staged once, and each frame
//! drawn from them as a pure function of the time.
//!
//! A [`LookBeat`] holds the look's definition and where its cue put it,
//! the user, the path, whoever was struck, and asks each part in the
//! phase it plays for its sparks and its lights at a moment. The sparks
//! go over the map as any beat's do; the lights are added to the cells
//! round them on the screen only, after the map and its flares and before
//! the sparks, the way a flare is, and never to `Lighting`.
//!
//! Variety comes from [`position_hash`], salted by the look's name, the
//! part's place in it and a time quantum, so a frame is the same however
//! often it is drawn and two looks of different names do not flicker
//! alike. No generator is drawn from.

mod path;

use std::collections::BTreeSet;

use atglyph_bevy::Anchor;
use atglyph_core::Point;
use atglyph_core::seed::{mix64, position_hash};
use atglyph_grid::Rgb;
use atglyph_rules::look::{On, Part};
use atglyph_rules::{LookDef, LookId, LookPhase};
use bevy::prelude::Color;

use super::{Resolve, Spark};

/// A named look, or one phase of it, as cued.
///
/// Holds the turns for `hold`, as any beat does, and a key skips it:
/// a flight phase until its path arrives, which is when the use lands
/// and its impact begins, and any other phase until it ends. It draws for
/// `draws`, so a flight's trail fading past the arrival plays on beside the
/// impact with nothing waiting on it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LookBeat {
    /// The look.
    pub look: LookId,
    /// Which of its parts play.
    pub phase: LookPhase,
    /// Seconds it holds the turns, and the next beat waits for it.
    pub hold: f32,
    /// Seconds it draws for from its start, never less than `hold`.
    pub draws: f32,
    /// What it draws, and where; `None` draws nothing, as for a look the
    /// game never registered.
    pub staged: Option<Box<Staged>>,
}

/// Where a cue put a look: its anchors, as [`Cue::Look`](atglyph_bevy::Cue)
/// carries them, and the cells beside its path a branch cannot enter.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Scene {
    /// Who used it, followed.
    pub user: Option<Anchor>,
    /// Where the user stood.
    pub origin: Point,
    /// The cells it flew through, in order.
    pub path: Vec<Point>,
    /// Where it stopped.
    pub stop: Option<Point>,
    /// Whoever it struck, each at the cell it was struck on.
    pub struck: Vec<Anchor>,
    /// The cells it covered.
    pub cells: Vec<Point>,
    /// The cells near the path that nothing passes, as the map stood when
    /// it was cued: what a branch off the path stops at. Read once, so a
    /// frame stays a function of the time alone.
    pub walls: BTreeSet<Point>,
}

/// A look's definition with its scene, ready to draw.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Staged {
    /// What plays.
    pub def: LookDef,
    /// Which of its parts play.
    pub phase: LookPhase,
    /// The look's name hashed, salting every pick.
    pub salt: u64,
    /// Milliseconds of the look's own clock at the beat's start: nought
    /// for a flight or a whole look, the arrival for an impact.
    pub from_ms: u32,
    /// Where it plays.
    pub scene: Scene,
}

/// A light a part sheds this frame: its centre, colour and reach, and the
/// share of its colour it adds at its centre.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Shed {
    /// Its centre.
    pub at: Point,
    /// Its colour.
    pub color: Rgb,
    /// Tenths of a cell it reaches, falling linearly to nothing there.
    pub radius: u32,
    /// The share of its colour added at its centre, 1 for all of it.
    pub strength: f32,
}

/// What the parts show at one moment.
#[derive(Debug, Default)]
pub(crate) struct Shown {
    /// The glyphs drawn.
    pub sparks: Vec<Spark>,
    /// The lights shed.
    pub lights: Vec<Shed>,
}

impl LookBeat {
    /// The beat for `phase` of `def` played over `scene`, timed by the
    /// look: held for [`LookDef::hold_ms`] and drawn for
    /// [`LookDef::phase_ms`]. With no `def`, a beat that takes no time.
    pub(crate) fn new(look: LookId, def: Option<&LookDef>, phase: LookPhase, scene: Scene) -> Self {
        let Some(def) = def else { return Self { look, phase, hold: 0.0, draws: 0.0, staged: None } };
        let (path_cells, cells) = (scene.path.len() as u32, scene.cells.len() as u32);
        let hold = def.hold_ms(phase, path_cells, cells) as f32 / 1000.0;
        let draws = def.phase_ms(phase, path_cells, cells) as f32 / 1000.0;
        let from_ms = match phase {
            LookPhase::Impact => def.arrived_ms(path_cells),
            LookPhase::Flight | LookPhase::Whole => 0,
        };
        let staged = Staged { def: def.clone(), phase, salt: name_salt(&def.name), from_ms, scene };
        Self { look, phase, hold, draws, staged: Some(Box::new(staged)) }
    }

    /// The glyphs it draws `t` seconds in, with the anchors where `at`
    /// puts them.
    pub(crate) fn frame(&self, t: f32, at: &Resolve<'_>) -> Vec<Spark> {
        self.show(t, at).sparks
    }

    /// The lights it sheds `t` seconds in.
    pub(crate) fn lights(&self, t: f32, at: &Resolve<'_>) -> Vec<Shed> {
        self.show(t, at).lights
    }

    /// Everything it shows `t` seconds in: nothing before it begins or
    /// once it has drawn its time.
    fn show(&self, t: f32, at: &Resolve<'_>) -> Shown {
        let mut out = Shown::default();
        let Some(staged) = &self.staged else { return out };
        if t < 0.0 || t >= self.draws.max(self.hold) {
            return out;
        }
        let ms = t * 1000.0 + staged.from_ms as f32;
        let stage = Stage { staged, at };
        for (index, part) in staged.def.parts.iter().enumerate() {
            if staged.phase == LookPhase::Whole || staged.def.phase_of(index) == staged.phase {
                part_frame(part, index, &stage, ms, &mut out);
            }
        }
        out
    }
}

/// A staged look and where its anchors are this frame: what a part reads
/// to draw.
pub(crate) struct Stage<'a> {
    /// The look and its scene.
    pub staged: &'a Staged,
    /// Where an anchor is now.
    pub at: &'a Resolve<'a>,
}

impl Stage<'_> {
    /// The cells a part on `on` plays on now: the user where it stands,
    /// or where it was cued once it is gone, since an anchor whose actor
    /// has died or left keeps the cell it was written with; whoever was
    /// struck on the cell it was struck on; the rest as cued.
    pub(crate) fn places(&self, on: On) -> Vec<Point> {
        let scene = &self.staged.scene;
        match on {
            On::User => scene.user.iter().map(|a| (self.at)(a)).collect(),
            On::Origin => vec![scene.origin],
            On::Stop => scene.stop.into_iter().collect(),
            On::Struck => scene.struck.iter().map(|a| a.at).collect(),
            On::Cells => scene.cells.clone(),
            On::Path => scene.path.clone(),
        }
    }

    /// A pick for part `index` at `cell` in time quantum `quantum`: the
    /// same for the same inputs, and unrelated for any other.
    pub(crate) fn pick(&self, index: usize, quantum: u64, cell: Point) -> u64 {
        position_hash(mix64(self.staged.salt ^ mix64(((index as u64) << 40) ^ quantum)), cell.x, cell.y)
    }
}

/// What part `index` of a look shows at `ms` of the look's own clock, added
/// to `out`. The one place a part's kind is dispatched to its drawing.
pub(crate) fn part_frame(part: &Part, index: usize, stage: &Stage<'_>, ms: f32, out: &mut Shown) {
    match part {
        Part::Path(p) => path::frame(p, index, stage, ms, out),
        // Not drawn by this beat.
        Part::Spray(_)
        | Part::Converge(_)
        | Part::Ripple(_)
        | Part::Sink(_)
        | Part::Flash(_)
        | Part::Void(_)
        | Part::Steps(_)
        | Part::Tint(_)
        | Part::Actor(_) => {}
    }
}

/// The colour `f` of the way along a ramp, from nought to one: its colours
/// are stops spaced evenly over it, mixed linearly in sRGB between two.
pub(crate) fn ramp_color(colors: &[Rgb], f: f32) -> Color {
    let srgb = |r: f32, g: f32, b: f32| Color::srgb(r / 255.0, g / 255.0, b / 255.0);
    match colors {
        [] => Color::WHITE,
        [one] => srgb(one.r as f32, one.g as f32, one.b as f32),
        _ => {
            let x = f.clamp(0.0, 1.0) * (colors.len() - 1) as f32;
            let i = (x.floor() as usize).min(colors.len() - 2);
            let (a, b, u) = (colors[i], colors[i + 1], x - i as f32);
            let ch = |a: u8, b: u8| a as f32 + (b as f32 - a as f32) * u;
            srgb(ch(a.r, b.r), ch(a.g, b.g), ch(a.b, b.b))
        }
    }
}

/// The glyph `f` of the way along a ramp: each of its `n` glyphs holds for
/// an even `n`th of it.
pub(crate) fn ramp_glyph(glyphs: &[char], f: f32) -> char {
    let n = glyphs.len();
    glyphs.get(((f.clamp(0.0, 1.0) * n as f32) as usize).min(n.saturating_sub(1))).copied().unwrap_or('*')
}

/// `c` with its sRGB channels scaled by `by`, for a brightness that wavers.
pub(crate) fn dimmed(c: Color, by: f32) -> Color {
    let s = c.to_srgba();
    Color::srgb(s.red * by, s.green * by, s.blue * by)
}

/// A pick as a share from nought up to one.
pub(crate) fn unit(pick: u64) -> f32 {
    (pick % 1000) as f32 / 1000.0
}

/// A look's name hashed (FNV-1a), so its picks are its own and the same on
/// every run.
fn name_salt(name: &str) -> u64 {
    name.bytes().fold(0xCBF2_9CE4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01B3))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use atglyph_bevy::prelude::*;
    use atglyph_rules::look::On;
    use bevy::prelude::*;

    use crate::map_view::MapView;
    use crate::particles::{Beat, Particles, ParticlesPlugin};
    use crate::terminal::{Cell, Terminal};

    /// Every anchor where it was written.
    pub(crate) fn fixed(anchor: &Anchor) -> Point {
        anchor.at
    }

    /// The looks in `text`, loaded.
    pub(crate) fn looks(text: &str) -> atglyph_rules::Registry<LookDef> {
        atglyph_rules::look::load(text, &atglyph_rules::Names::new()).unwrap_or_else(|e| panic!("the looks load: {e}"))
    }

    /// The beat for `phase` of the one look in `text`, over `scene`.
    pub(crate) fn beat(text: &str, phase: LookPhase, scene: Scene) -> LookBeat {
        let looks = looks(text);
        let id = looks.iter().next().expect("a look").0;
        LookBeat::new(id, Some(looks.get(id)), phase, scene)
    }

    /// `n` cells due east of the origin, from the first one out.
    pub(crate) fn east(n: i32) -> Vec<Point> {
        (1..=n).map(|x| Point::new(x, 0)).collect()
    }

    /// A scene with only a path.
    pub(crate) fn on_path(path: Vec<Point>) -> Scene {
        Scene { stop: path.last().copied(), path, ..Scene::default() }
    }

    /// A look with nothing to travel, a self-aimed use or one aimed at its
    /// own cell, plays no path and arrives at once: its flight holds
    /// nothing, and it draws and lights nothing.
    #[test]
    fn an_empty_path_plays_nothing_and_arrives_at_once() {
        let text = r#"[(name: "z", parts: [Path(pace: 100, glyphs: ['-'], colors: [(r: 255, g: 255, b: 255)], life: 500, head_light: (color: (r: 255, g: 255, b: 255), radius: 20, strength: 50))])]"#;
        let def = looks(text);
        let def = def.get(def.iter().next().unwrap().0);
        assert_eq!(def.arrived_ms(0), 0, "arrived at its start");
        let beat = beat(text, LookPhase::Flight, Scene::default());
        assert_eq!(beat.hold, 0.0, "holding nothing");
        for t in [0.0, 0.1, 0.4] {
            assert!(beat.frame(t, &fixed).is_empty() && beat.lights(t, &fixed).is_empty(), "nothing at {t}");
        }
    }

    /// A player with sight `sight` on open ground, a look in `text`
    /// registered, the clock ten milliseconds a frame: the app, where the
    /// player stands, and the look.
    fn playing(text: &str, sight: i32, lighting: bool) -> (App, Point, Entity, LookId) {
        use atglyph_core::GridRect;
        let mut app = atglyph_bevy::testing::headless_app();
        app.add_plugins((FovPlugin, crate::map_view::MapViewPlugin::new(GridRect::new(0, 0, 60, 50)), ParticlesPlugin));
        if lighting {
            app.add_plugins(LightingPlugin);
        }
        app.insert_resource(Terminal::new(60, 50, Vec2::ONE));
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(std::time::Duration::from_millis(10)));
        let registered = looks(text);
        let look = registered.iter().next().unwrap().0;
        app.world_mut().get_resource_or_init::<atglyph_bevy::Registries>().looks = registered;
        let start = atglyph_bevy::testing::ground(&mut app);
        let tiles = atglyph_grid::TileRegistry::standard();
        let mut appearance = crate::map_view::TileAppearance::new();
        appearance.set(tiles.expect("wall"), Cell::new('#', Color::WHITE));
        appearance.set(tiles.expect("floor"), Cell::new('.', Color::srgb(0.3, 0.3, 0.3)).on(Color::srgb(0.1, 0.1, 0.1)));
        app.insert_resource(appearance);
        let me = app.world_mut().spawn((Actor, Player, Position(start), Viewshed::new(sight), RevealsMap)).id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
        (app, start, me, look)
    }

    /// What the map draws at the world tile `p`.
    fn drawn_at(app: &App, p: Point) -> Cell {
        app.world().resource::<MapView>().get(app.world().resource::<Terminal>(), p).expect("on screen")
    }

    /// The look played whole by `me` along `path`.
    fn cue(look: LookId, me: Entity, start: Point, path: Vec<Point>) -> Cued {
        let stop = path.last().copied();
        Cued {
            actor: me,
            cue: Cue::Look { look, phase: LookPhase::Whole, user: Anchor::on(me, start), origin: start, path, stop, struck: Vec::new(), cells: Vec::new() },
        }
    }

    /// Through the plugin: a look's user that moves while it plays and then
    /// is gone is held at the last cell it was followed to, never back at
    /// the cell the look was cued from, and the look plays on without a
    /// panic, its path still drawn.
    #[test]
    fn a_part_on_an_actor_that_despawns_keeps_its_last_cell() {
        let (mut app, start, _, look) = playing(GLOWING, 8, false);
        let (cued_at, moved_to) = (start.offset(0, 2), start.offset(1, 3));
        let who = app.world_mut().spawn((Actor, Position(cued_at), crate::map_view::Glyph::new('c', Color::WHITE))).id();
        let path: Vec<Point> = (1..=4).map(|x| start.offset(x, 0)).collect();
        let mut cued = cue(look, who, cued_at, path.clone());
        cued.actor = who;
        app.world_mut().write_message(cued);
        app.update();
        app.world_mut().get_mut::<Position>(who).unwrap().0 = moved_to;
        app.update();
        app.world_mut().despawn(who);
        for _ in 0..5 {
            app.update();
        }
        let particles = app.world().resource::<Particles>();
        let users: Vec<Point> = particles
            .playing
            .iter()
            .flat_map(|(a, _)| a.steps.iter())
            .filter_map(|s| if let Beat::Look(LookBeat { staged: Some(staged), .. }) = s { Some(Stage { staged, at: &fixed }.places(On::User)) } else { None })
            .flatten()
            .collect();
        assert_eq!(users, [moved_to], "where it was last followed to, not where the look was cued");
        assert!(path.iter().all(|p| drawn_at(&app, *p).glyph == '='), "and the look plays on");
    }

    /// A long-lived path that lights every cell it reaches.
    const GLOWING: &str = r#"[(name: "glow", parts: [Path(pace: 10, glyphs: ['='], colors: [(r: 255, g: 255, b: 255)], life: 2000,
        light: (every: 1, color: (r: 255, g: 255, b: 255), radius: 30, strength: 100))])]"#;

    /// Lightning into the dark: a path running out of the player's sight
    /// is drawn on the cells the player sees and on nothing beyond, and its
    /// light lands on no cell the player does not see now.
    #[test]
    fn a_look_draws_nothing_and_lights_nothing_on_a_cell_out_of_sight() {
        let (mut app, start, me, look) = playing(GLOWING, 4, false);
        let path: Vec<Point> = (1..=12).map(|x| start.offset(x, 0)).collect();
        let viewshed = app.world().get::<Viewshed>(me).unwrap().clone();
        let (seen, unseen): (Vec<Point>, Vec<Point>) = (-3..=3).flat_map(|dy| (0..=16).map(move |dx| start.offset(dx, dy))).partition(|p| viewshed.can_see(*p));
        assert!(!unseen.is_empty() && path.iter().any(|p| !viewshed.can_see(*p)), "the path runs out of sight");
        let before: Vec<Cell> = unseen.iter().map(|p| drawn_at(&app, *p)).collect();
        app.world_mut().write_message(cue(look, me, start, path.clone()));
        for _ in 0..20 {
            app.update();
            let now: Vec<Cell> = unseen.iter().map(|p| drawn_at(&app, *p)).collect();
            assert_eq!(now, before, "nothing drawn or lit out of sight");
        }
        let on_seen_path = path.iter().filter(|p| viewshed.can_see(**p)).all(|p| drawn_at(&app, *p).glyph == '=');
        assert!(on_seen_path, "and the path drawn where it is seen");
        assert!(seen.iter().any(|p| drawn_at(&app, *p).glyph == '.' && drawn_at(&app, *p).bg != Color::srgb(0.1, 0.1, 0.1)), "and its light on seen ground");
    }

    /// A look's light is the screen's alone: the light the rules read is
    /// the same on every cell under it, with a turn passing while it plays.
    #[test]
    fn a_looks_light_never_reaches_lighting() {
        let (mut app, start, me, look) = playing(GLOWING, 8, true);
        app.world_mut().resource_mut::<Lighting>().ambient = atglyph_grid::Light::white(60);
        app.update();
        let cells: Vec<Point> = (-3..=3).flat_map(|dy| (-1..=8).map(move |dx| start.offset(dx, dy))).collect();
        let light = |app: &App| cells.iter().map(|&p| app.world().resource::<Lighting>().at(p)).collect::<Vec<_>>();
        let (before, ground) = (light(&app), drawn_at(&app, start.offset(2, 1)));
        app.world_mut().write_message(cue(look, me, start, (1..=6).map(|x| start.offset(x, 0)).collect()));
        app.world_mut().write_message(Intent::new(me, Wait));
        for _ in 0..10 {
            app.update();
        }
        let lit = drawn_at(&app, start.offset(2, 1));
        assert!(lit.bg.to_linear().red > ground.bg.to_linear().red, "the light is drawn: {:?} over {:?}", lit.bg, ground.bg);
        assert_eq!(light(&app), before, "and the rules see by the same light as before it");
    }
}
