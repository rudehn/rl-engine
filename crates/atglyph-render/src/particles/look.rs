//! A named look played: the cue's anchors staged once, and each frame
//! drawn from them as a pure function of the time.
//!
//! A [`LookBeat`] holds the look's definition and where its cue put it,
//! the user, the path, whoever was struck, and asks each part in the
//! phase it plays for its sparks and its lights at a moment. The sparks
//! go over the map as any beat's do; the lights are added to the cells
//! round them on the screen only, after the sparks, as the mockups the
//! looks were made from add theirs (see [`light`]), and never to
//! `Lighting`.
//!
//! Variety comes from [`position_hash`], salted by the look's name, the
//! part's place in it and a time quantum, so a frame is the same however
//! often it is drawn and two looks of different names do not flicker
//! alike. No generator is drawn from.
//!
//! Parts draw in the order the look writes them, a later one over an
//! earlier, and each part of a run of steps over every step's cell before
//! the next part, so a haze laid under a flash on one cell stays under the
//! flash on its neighbour too.
//!
//! An actor a look hides is not drawn by the map at all, by who it is
//! rather than where, so one the use has already carried away is not seen
//! where it went until the look lets it be; [`LookBeat::hides`] says who.
//! What is drawn of it in its place, a ghost, is a spark like any other.

mod actor;
mod cells;
mod emit;
mod light;
mod path;

pub(crate) use light::LookLight;

use std::collections::BTreeSet;

use atglyph_bevy::Anchor;
use atglyph_core::Point;
use atglyph_core::geometry::chebyshev;
use atglyph_core::seed::{mix64, position_hash};
use atglyph_grid::Rgb;
use atglyph_rules::look::{Anchors, GhostAt, MAX_FORK_LENGTH, Moment, On, Part, Start};
use atglyph_rules::{LookDef, LookId, LookPhase};
use bevy::prelude::{Color, Entity};

use super::{Resolve, Spark, Tinge};

/// A cell's width over its height, near enough: what is thrown or drawn
/// round a cell is squashed down the screen by it, so a ring or a spray
/// looks round there, as the mockups draw them.
pub(crate) const ASPECT: f32 = 0.7;

/// The farthest from where it plays, in cells, that a particle, a ring or
/// a disc is followed and the walls round it are read: past it a particle
/// is gone, so the walls read when a look is cued stay few. The loader
/// bounds a ring within it.
pub(crate) const REACH: i32 = atglyph_rules::look::MAX_REACH as i32;

/// How near a cell must be to a ring's radius, in cells, to be crossed by
/// it: as the mockups cross them.
pub(crate) const BAND: f32 = 0.6;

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
    /// The user's and each struck actor's own glyph and colour as they were
    /// when it was cued, what a ghost's `Own` draws: read then, since by the
    /// time a ghost plays its actor may be gone.
    pub own: Vec<Own>,
    /// The cells near where it plays that stop a thrown thing, as the map
    /// stood when it was cued: what a branch off the path and a particle
    /// stop at, and what a ring tells its walls by. Read once, so a frame
    /// stays a function of the time alone.
    pub walls: BTreeSet<Point>,
}

impl Scene {
    /// Reads into `walls` the cells near where `def` plays that `blocked`
    /// says stop a thrown thing: round the path as far as a branch off it
    /// reaches, and round each cell a particle, a ring or a disc plays on
    /// as far as it reaches, never past [`REACH`].
    pub(crate) fn read_walls(&mut self, def: &LookDef, blocked: impl Fn(Point) -> bool) {
        let mut round: Vec<(Point, i32)> = Vec::new();
        // Bounded as the loader bounds a fork, whatever the look says.
        let fork = def.path().and_then(|p| p.forks.as_ref()).map_or(0, |f| f.length.min(MAX_FORK_LENGTH) as i32);
        if fork > 0 {
            round.extend(self.path.iter().map(|c| (*c, fork)));
        }
        for part in &def.parts {
            let reach = reach(part).min(REACH);
            if reach > 0 {
                round.extend(self.cued(part.on()).into_iter().map(|c| (c, reach)));
            }
        }
        let near: BTreeSet<Point> = round.into_iter().flat_map(|(c, r)| (-r..=r).flat_map(move |dy| (-r..=r).map(move |dx| c.offset(dx, dy)))).collect();
        self.walls = near.into_iter().filter(|p| blocked(*p)).collect();
    }

    /// What it gives a look to play over, counted, as the rules time a
    /// look by.
    pub(crate) fn anchors(&self) -> Anchors {
        let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        Anchors {
            path: count(self.path.len()),
            cells: count(self.cells.len()),
            struck: count(self.struck.len()),
            stop: self.stop.is_some(),
            user: self.user.is_some(),
        }
    }

    /// The cells a part on `on` plays on as the look was cued.
    fn cued(&self, on: On) -> Vec<Point> {
        match on {
            On::User => self.user.iter().map(|a| a.at).collect(),
            On::Origin => vec![self.origin],
            On::Stop => self.stop.into_iter().collect(),
            On::Struck => self.struck.iter().map(|a| a.at).collect(),
            On::Cells => self.cells.clone(),
            On::Path => self.path.clone(),
        }
    }
}

/// An actor's own glyph and colour, as it was drawn when a look was cued.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Own {
    /// Whose.
    pub who: Entity,
    /// Its glyph.
    pub glyph: char,
    /// Its colour.
    pub color: Rgb,
}

/// How far from where it plays, in cells, `part` can draw where a wall
/// matters to it: the farthest a particle is thrown or drawn from, a ring
/// grows or a disc opens; nought for what draws on its own cell.
fn reach(part: &Part) -> i32 {
    let cells = |tenths: f32| (tenths / 10.0).ceil() as i32;
    match part {
        Part::Spray(p) => {
            let secs = p.life.1 as f32 / 1000.0;
            cells(p.speed.1 as f32 * secs + p.gravity.unsigned_abs() as f32 * secs * secs / 2.0)
        }
        Part::Converge(p) => cells(p.radius as f32),
        Part::Sink(p) => cells(p.height.max(p.spread) as f32) + 1,
        Part::Void(p) => cells(p.radius as f32 + 5.0),
        Part::Ripple(p) => cells(p.to as f32 + BAND * 10.0),
        Part::Steps(p) => p.parts.iter().map(reach).max().unwrap_or(0),
        Part::Path(_) | Part::Flash(_) | Part::Tint(_) | Part::Actor(_) => 0,
    }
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
    /// Tenths of a cell it reaches, falling off as [`LookLight`] says.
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
    /// look over the anchors the scene has: held for [`LookDef::hold_ms`]
    /// and drawn for [`LookDef::phase_ms`], so a part with nowhere to play
    /// holds nothing. With no `def`, a beat that takes no time.
    pub(crate) fn new(look: LookId, def: Option<&LookDef>, phase: LookPhase, scene: Scene) -> Self {
        let Some(def) = def else { return Self { look, phase, hold: 0.0, draws: 0.0, staged: None } };
        let anchors = scene.anchors();
        let hold = def.hold_ms(phase, anchors) as f32 / 1000.0;
        let draws = def.phase_ms(phase, anchors) as f32 / 1000.0;
        let from_ms = match phase {
            LookPhase::Impact => def.arrived_ms(anchors.path),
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
    #[cfg(test)]
    pub(crate) fn lights(&self, t: f32, at: &Resolve<'_>) -> Vec<Shed> {
        self.show(t, at).lights
    }

    /// Every actor it hides from the map `t` seconds in, wherever each
    /// stands now: those an `Actor` part hides for its time, and whoever
    /// stands at a void's centre from when the void takes them until it has
    /// closed. `held` is whether it is a flight the turns still wait on, so a
    /// part hidden throughout the flight stays hidden until the use lands
    /// and its impact is cued, and never shows for a frame between.
    pub(crate) fn hides(&self, t: f32, held: bool) -> Vec<Entity> {
        let mut out = Vec::new();
        let Some(staged) = &self.staged else { return out };
        if t < 0.0 || (t >= self.draws.max(self.hold) && !held) {
            return out;
        }
        let ms = t * 1000.0 + staged.from_ms as f32;
        let over = t >= self.hold && !held;
        let cued = |anchor: &Anchor| anchor.at;
        let stage = Stage::new(staged, &cued);
        for (index, part) in staged.def.parts.iter().enumerate() {
            if !staged.plays(index) {
                continue;
            }
            match part {
                Part::Actor(p) => actor::hides(p, &stage, ms, over, &mut out),
                Part::Void(p) => actor::taken(p, &stage, ms, &mut out),
                _ => {}
            }
        }
        out
    }

    /// Everything it shows `t` seconds in, its sparks and its lights
    /// worked out together: nothing before it begins or once it has drawn
    /// its time.
    pub(crate) fn show(&self, t: f32, at: &Resolve<'_>) -> Shown {
        let mut out = Shown::default();
        let Some(staged) = &self.staged else { return out };
        if t < 0.0 || t >= self.draws.max(self.hold) {
            return out;
        }
        let ms = t * 1000.0 + staged.from_ms as f32;
        let stage = Stage::new(staged, at);
        for (index, part) in staged.def.parts.iter().enumerate() {
            if staged.plays(index) {
                part_frame(part, index, &stage, ms, &mut out);
            }
        }
        out
    }
}

impl Staged {
    /// Whether part `index` plays in the phase staged.
    fn plays(&self, index: usize) -> bool {
        self.phase == LookPhase::Whole || self.def.phase_of(index) == self.phase
    }
}

/// A staged look and where its anchors are this frame: what a part reads
/// to draw.
#[derive(Clone, Copy)]
pub(crate) struct Stage<'a> {
    /// The look and its scene.
    pub staged: &'a Staged,
    /// Where an anchor is now.
    pub at: &'a Resolve<'a>,
    /// For a part of a run of steps, the step it plays at: its cell, and
    /// the millisecond of the look's clock it came.
    pub step: Option<(Point, f32)>,
    /// For a part of a run of steps, every step's cell and when it comes:
    /// a cell whose step has not come is still the wall it is drawn as,
    /// and stops what is thrown at it.
    pub pending: &'a [(Point, f32)],
}

impl<'a> Stage<'a> {
    /// The look staged, its anchors where `at` puts them, outside any step.
    pub(crate) fn new(staged: &'a Staged, at: &'a Resolve<'a>) -> Self {
        Self { staged, at, step: None, pending: &[] }
    }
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
            On::Cells => self.step.map_or_else(|| scene.cells.clone(), |(cell, _)| vec![cell]),
            On::Path => scene.path.clone(),
        }
    }

    /// The actors a part on `on` is about, as cued: the user, or each actor
    /// struck; none for a part on a cell.
    pub(crate) fn whose(&self, on: On) -> Vec<Anchor> {
        let scene = &self.staged.scene;
        match on {
            On::User => scene.user.into_iter().collect(),
            On::Struck => scene.struck.clone(),
            On::Origin | On::Stop | On::Cells | On::Path => Vec::new(),
        }
    }

    /// Where `who` is drawn now, or `None` once the actor it follows is
    /// gone: asked of the resolver with a cell no actor can stand on, which
    /// it hands back only when it has nobody to follow.
    pub(crate) fn now(&self, who: &Anchor) -> Option<Point> {
        who.follow?;
        let nowhere = Point::new(i32::MIN, i32::MIN);
        Some((self.at)(&Anchor { at: nowhere, ..*who })).filter(|p| *p != nowhere)
    }

    /// The glyph and colour `who` was drawn with when the look was cued.
    pub(crate) fn own(&self, who: &Anchor) -> Option<Own> {
        let who = who.follow?;
        self.staged.scene.own.iter().find(|o| o.who == who).copied()
    }

    /// The cells the look draws a ghost on where the user stood or the use
    /// stopped, in either phase: the path leaves them to it, glyph and
    /// light alike, so a body forming where the path ends is not covered by
    /// the path's last mote once it has formed. A ghost where someone was
    /// struck, or over an actor itself, is on a cell the path already
    /// leaves to what plays there and still lights.
    pub(crate) fn ghosted(&self) -> Vec<Point> {
        let mut cells = Vec::new();
        for part in &self.staged.def.parts {
            if let Part::Actor(p) = part
                && let Some(ghost) = &p.ghost
                && matches!(ghost.at, GhostAt::Origin | GhostAt::Stop)
            {
                for who in self.whose(p.on) {
                    cells.extend(actor::ghost_cell(ghost.at, &who, self));
                }
            }
        }
        cells
    }

    /// The millisecond of the look's clock a part starting at `start`
    /// begins on `cell`: its moment, then its wait. The head reaches a
    /// cell of the path a pace a cell after the path starts, and a cell off
    /// the path is taken as reached when the head arrives. Inside a step,
    /// every part's moment is the step's.
    pub(crate) fn begins(&self, start: Start, cell: Point) -> f32 {
        let (def, path) = (&self.staged.def, &self.staged.scene.path);
        let arrived = def.arrived_ms(u32::try_from(path.len()).unwrap_or(u32::MAX)) as f32;
        let moment = match (self.step, start.at) {
            (Some((_, came)), _) => came,
            (None, Moment::Begin) => 0.0,
            (None, Moment::Arrived) => arrived,
            (None, Moment::Reached) => match (def.path(), path.iter().position(|c| *c == cell)) {
                (Some(p), Some(i)) => p.start.after as f32 + p.pace as f32 * (i + 1) as f32,
                _ => arrived,
            },
        };
        moment + start.after as f32
    }

    /// Whether what plays at `place` cannot be at `cell` at `ms` of the
    /// look's clock: a wall read when the look was cued, a step's cell
    /// whose step has not come, or past [`REACH`], where no wall was read.
    pub(crate) fn blocked(&self, place: Point, cell: Point, ms: f32) -> bool {
        chebyshev(place, cell) > REACH || self.is_wall(cell) || self.pending.iter().any(|(c, came)| *c == cell && ms < *came)
    }

    /// Whether `cell` was a wall when the look was cued.
    pub(crate) fn is_wall(&self, cell: Point) -> bool {
        self.staged.scene.walls.contains(&cell)
    }

    /// The way the path runs, from where the user stood to its last cell,
    /// as an angle in radians, the screen's y down; `None` with no path to
    /// run.
    pub(crate) fn ahead(&self) -> Option<f32> {
        let scene = &self.staged.scene;
        let to = *scene.path.last()?;
        let d = to - scene.origin;
        (d != Point::new(0, 0)).then(|| (d.y as f32).atan2(d.x as f32))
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
        Part::Spray(p) => emit::spray(p, index, stage, ms, out),
        Part::Converge(p) => emit::converge(p, index, stage, ms, out),
        Part::Sink(p) => emit::sink(p, index, stage, ms, out),
        Part::Ripple(p) => cells::ripple(p, stage, ms, out),
        Part::Flash(p) => cells::flash(p, stage, ms, out),
        Part::Tint(p) => cells::tint(p, stage, ms, out),
        Part::Void(p) => cells::void(p, stage, ms, out),
        Part::Steps(p) => cells::steps(p, index, stage, ms, out),
        Part::Actor(p) => actor::frame(p, stage, ms, out),
    }
}

/// A screen position rounded to its cell, halves up as the mockups round.
pub(crate) fn cell_at(place: Point, x: f32, y: f32) -> Point {
    place.offset((x + 0.5).floor() as i32, (y + 0.5).floor() as i32)
}

/// A tint of a cell's own colours toward `fg` and `bg`, each by its own
/// share, drawn only where the player sees, the glyph left alone unless
/// given.
pub(crate) fn tinted(at: Point, glyph: Option<char>, fg: Option<(Rgb, f32)>, bg: Option<(Rgb, f32)>) -> Spark {
    let color = |(c, share): (Rgb, f32)| (Color::srgb_u8(c.r, c.g, c.b), share);
    let tint = Tinge { fg: fg.map(color), bg: bg.map(color) };
    Spark { at, glyph: glyph.unwrap_or(' '), keep: glyph.is_none(), sighted: true, tint: Some(tint), ..Spark::default() }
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

/// The value `f` of the way along a ramp of numbers: its stops spaced
/// evenly over it, mixed linearly between two; nought for none.
pub(crate) fn ramp_value(stops: &[u8], f: f32) -> f32 {
    match stops {
        [] => 0.0,
        [one] => *one as f32,
        _ => {
            let x = f.clamp(0.0, 1.0) * (stops.len() - 1) as f32;
            let i = (x.floor() as usize).min(stops.len() - 2);
            stops[i] as f32 + (stops[i + 1] as f32 - stops[i] as f32) * (x - i as f32)
        }
    }
}

/// The glyph `f` of the way along a ramp: each of its `n` glyphs holds for
/// an even `n`th of it.
pub(crate) fn ramp_glyph(glyphs: &[char], f: f32) -> char {
    let n = glyphs.len();
    glyphs.get(((f.clamp(0.0, 1.0) * n as f32) as usize).min(n.saturating_sub(1))).copied().unwrap_or('*')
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

    /// The walls read when a look is cued are those round where something
    /// is thrown or opens, as far as it can go and never past the reach,
    /// and none for a look that throws nothing.
    #[test]
    fn the_walls_read_are_round_what_is_thrown_as_far_as_it_reaches() {
        let walls = |parts: &str| {
            let looks = looks(&format!(r#"[(name: "w", parts: [{parts}])]"#));
            let mut scene = on_path(east(5));
            scene.read_walls(looks.get(looks.iter().next().unwrap().0), |p| p.y == 2 || p.x == 30);
            scene.walls
        };
        let spray = walls("Spray(on: Stop, count: 3, speed: (100, 100), life: (200, 200), glyphs: ['*'], colors: [(r: 1, g: 1, b: 1)])");
        assert_eq!(spray, (3..=7).map(|x| Point::new(x, 2)).collect(), "two cells round the stop, as far as ten a second goes in a fifth");
        let far = walls("Spray(on: Stop, count: 3, speed: (1000, 1000), life: (5000, 5000), glyphs: ['*'], colors: [(r: 1, g: 1, b: 1)])");
        assert!(far.iter().all(|p| chebyshev(*p, Point::new(5, 0)) <= REACH) && !far.contains(&Point::new(30, 0)), "never past the reach");
        assert!(walls("Tint(on: Stop, bg: (r: 1, g: 1, b: 1), percent: 50, ms: 100)").is_empty(), "nothing read for a tint");
    }

    /// A player with sight `sight` on open ground, a look in `text`
    /// registered, the clock ten milliseconds a frame: the app, where the
    /// player stands, and the look.
    pub(crate) fn playing(text: &str, sight: i32, lighting: bool) -> (App, Point, Entity, LookId) {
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
        let start = atglyph_bevy::testing::ground_with(&mut app, tiles());
        let tiles = tiles();
        let mut appearance = crate::map_view::TileAppearance::new();
        appearance.set(tiles.expect("wall"), Cell::new('#', Color::WHITE));
        appearance.set(tiles.expect("floor"), Cell::new('.', Color::srgb(0.3, 0.3, 0.3)).on(Color::srgb(0.1, 0.1, 0.1)));
        appearance.set(tiles.expect("deep"), Cell::new('~', Color::srgb(0.2, 0.3, 0.9)).on(Color::srgb(0.0, 0.0, 0.2)));
        app.insert_resource(appearance);
        let me = app.world_mut().spawn((Actor, Player, Position(start), Viewshed::new(sight), RevealsMap)).id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
        (app, start, me, look)
    }

    /// The standard tiles and deep water, which nobody walks on and
    /// nothing thrown is stopped by.
    fn tiles() -> atglyph_grid::TileRegistry {
        let mut tiles = atglyph_grid::TileRegistry::standard();
        tiles.register(atglyph_grid::TileProps::named("deep").footing(atglyph_grid::Footing::Deep)).expect("a fresh name");
        tiles
    }

    /// Through the plugin: a spark flies on over deep water, which nobody
    /// can walk on but which stops nothing thrown, as a wall would.
    #[test]
    fn a_spark_flies_over_deep_water() {
        let text = r#"[(name: "s", parts: [Path(pace: 1, glyphs: ['-'], colors: [(r: 255, g: 255, b: 255)], life: 1),
            Spray(on: Origin, count: 12, spread: 20, speed: (100, 100), life: (900, 900), glyphs: ['*'], colors: [(r: 255, g: 255, b: 255)])])]"#;
        let (mut app, start, me, look) = playing(text, 10, false);
        let deep = tiles().expect("deep");
        let pool: Vec<Point> = (1..=6).flat_map(|dx| (-2..=2).map(move |dy| start.offset(dx, dy))).collect();
        for p in &pool {
            app.world_mut().resource_mut::<WorldMap>().set_tile(*p, deep);
        }
        app.update();
        assert!(!app.world().resource::<WorldMap>().is_walkable(pool[0]), "nobody walks on the pool");
        app.world_mut().write_message(cue(look, me, start, (1..=8).map(|x| start.offset(x, 0)).collect()));
        let mut over = 0;
        for _ in 0..80 {
            app.update();
            over += pool.iter().filter(|p| drawn_at(&app, **p).glyph == '*').count();
        }
        assert!(over > 0, "the sparks are drawn over the water");
        assert!(pool.iter().all(|p| drawn_at(&app, *p).glyph == '~'), "and gone once they have lived");
    }

    /// What the map draws at the world tile `p`.
    pub(crate) fn drawn_at(app: &App, p: Point) -> Cell {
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
    /// panic, its path still drawn and its flash on the user drawn there.
    #[test]
    fn a_part_on_an_actor_that_despawns_keeps_its_last_cell() {
        let (mut app, start, _, look) = playing(FOLLOWING, 8, false);
        let (cued_at, moved_to) = (start.offset(0, 2), start.offset(1, 3));
        let who = app.world_mut().spawn((Actor, Position(cued_at), crate::map_view::Glyph::new('c', Color::WHITE))).id();
        let path: Vec<Point> = (1..=4).map(|x| start.offset(x, 0)).collect();
        app.world_mut().write_message(cue(look, who, cued_at, path.clone()));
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
            .filter_map(|s| if let Beat::Look(LookBeat { staged: Some(staged), .. }) = s { Some(Stage::new(staged, &fixed).places(On::User)) } else { None })
            .flatten()
            .collect();
        assert_eq!(users, [moved_to], "where it was last followed to, not where the look was cued");
        assert!(path.iter().all(|p| drawn_at(&app, *p).glyph == '='), "and the look plays on");
        assert_eq!(drawn_at(&app, moved_to).glyph, '!', "its flash on the user drawn where it was last followed to");
        assert_eq!(drawn_at(&app, cued_at).glyph, '.', "and not where it was cued");
    }

    /// A long-lived path, and a long flash on whoever used it.
    const FOLLOWING: &str = r#"[(name: "follow", parts: [Path(pace: 10, glyphs: ['='], colors: [(r: 255, g: 255, b: 255)], life: 2000),
        Flash(on: User, glyph: '!', fg: (r: 255, g: 0, b: 0), ms: 2000)])]"#;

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

    /// Delve's five.
    const FIVE: &str = include_str!("../../../atglyph-rules/tests/looks/delve_five.ron");

    /// Through the plugin, as the rules cue it: a slowness bolt or a
    /// teleport that struck nobody cues an impact with nothing to play on,
    /// and the turns go on at once rather than waiting on a blank screen;
    /// one that struck someone holds them.
    #[test]
    fn an_impact_on_nobody_struck_lets_the_turns_go_at_once() {
        for name in ["slowness", "teleport other"] {
            let (mut app, start, me, _) = playing(FIVE, 8, false);
            let look = app.world().resource::<atglyph_bevy::Registries>().looks.expect(name);
            let path: Vec<Point> = (1..=4).map(|x| start.offset(x, 0)).collect();
            let impact = |struck: Vec<Anchor>| Cued {
                actor: me,
                cue: Cue::Look {
                    look,
                    phase: LookPhase::Impact,
                    user: Anchor::on(me, start),
                    origin: start,
                    stop: path.last().copied(),
                    path: path.clone(),
                    struck,
                    cells: Vec::new(),
                },
            };
            app.world_mut().write_message(impact(Vec::new()));
            app.update();
            let waiting = |app: &App| app.world().resource::<Particles>().is_waited_on() || app.world().resource::<CueWait>().is_waiting();
            assert!(!waiting(&app), "{name}: nothing struck, nothing waited on");
            assert!(!app.world().resource::<Particles>().is_playing(), "{name}: and nothing playing");
            app.world_mut().write_message(impact(vec![Anchor::cell(path[3])]));
            app.update();
            assert!(waiting(&app), "{name}: someone struck, and the turns wait");
        }
    }

    /// Through the plugin: a look's light is added over what is drawn as
    /// Delve's mockups add theirs, after the sparks: a flash's glyph on the
    /// cell it lights is lit by all of it, the floor beside it a third as
    /// much at 0.55 of that on its background, and the floor above it not
    /// at all, a light one cell across reaching only the cells beside it.
    #[test]
    fn a_looks_light_is_added_over_its_sparks_as_the_mockups_add_it() {
        let text = r#"[(name: "l", parts: [Flash(on: Origin, glyph: 'x', fg: (r: 100, g: 100, b: 100), ms: 2000,
            light: (color: (r: 130, g: 240, b: 255), radius: 10, strength: [35]))])]"#;
        let (mut app, start, me, look) = playing(text, 8, false);
        let (beside, above) = (start.offset(1, 0), start.offset(0, -1));
        let (floor_beside, floor_above) = (drawn_at(&app, beside), drawn_at(&app, above));
        app.world_mut().write_message(cue(look, me, start, Vec::new()));
        for _ in 0..3 {
            app.update();
        }
        let near = |c: Color, want: [f32; 3]| {
            let s = c.to_srgba();
            [s.red, s.green, s.blue].iter().zip(want).all(|(got, want)| (got * 255.0 - want).abs() < 0.6)
        };
        let lit = drawn_at(&app, start);
        assert_eq!(lit.glyph, 'x');
        assert!(near(lit.fg, [100.0 + 130.0 * 0.35, 100.0 + 240.0 * 0.35, 100.0 + 255.0 * 0.35]), "the flash's glyph lit: {:?}", lit.fg);
        let floor = floor_beside.bg.to_srgba().red * 255.0;
        let third = 0.35 / 3.0 * 0.55;
        let side = drawn_at(&app, beside);
        assert!(near(side.bg, [floor + 130.0 * third, floor + 240.0 * third, floor + 255.0 * third]), "beside it: {:?} over {floor}", side.bg);
        assert_eq!(drawn_at(&app, above), floor_above, "and above it not at all");
    }
}
