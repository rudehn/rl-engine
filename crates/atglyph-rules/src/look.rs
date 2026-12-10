//! Looks: what a use is seen to do, as content.
//!
//! A look is a named entry in a game's `looks.ron`, built from a few
//! parts the engine knows how to draw: a head travelling a path, sprays of
//! particles, particles drawn in, rings, sinking motes, a cell flashing, a
//! void opening, a cell's colours tinted, an actor hidden or drawn as a
//! ghost, and a run of steps over listed cells. An ability's `look` and a
//! trigger's `look` name one, so a staff, a spell and a breath each look
//! like what they are with no code per effect. The older inline look, one
//! glyph and one colour, is still read and plays as it always has: a
//! [`LookRef`] is either.
//!
//! This is the content half, so nothing here draws: [`LookDef`] is what
//! the file says, [`load`] refuses every problem in it at once, and
//! [`LookDef::phase_of`] and [`LookDef::duration_ms`] are the arithmetic
//! the layers above agree on. Every number is an integer: times in
//! milliseconds, radii, heights and speeds in tenths of a cell (a second),
//! strengths and chances in percent, so a look plays the same everywhere
//! and its frames can be tested exactly.
//!
//! The file's whole option space, which `looks.ron` repeats at its top:
//!
//! ```text
//! [(name: "...", parts: [ ... ])], each part one of:
//!
//!   Path(pace, glyphs, reroll, head, colors, flicker, life, forks, light, head_light)
//!   Spray(count, spread, speed, life, gravity, glyphs, colors, light)
//!   Converge(count, radius, ms, glyphs, colors)
//!   Ripple(count, interval, from, to, ms, fg, bg, percent)
//!   Sink(every, lasting, height, speed, glyphs, colors)
//!   Flash(glyph, fg, bg, ms, fade, light)
//!   Void(radius, open, hold, close, bg, rim, rim_color, hides_at)
//!   Steps(delay, before, parts)
//!   Tint(fg, bg, percent, ms)
//!   Actor(hide, ghost)
//!
//! and every part also takes:
//!
//!   start: (at: Begin | Reached | Arrived, after: ms), default (at: Begin, after: 0)
//!   on: User | Origin | Stop | Struck | Cells | Path, required but on a Path, where it is Path
//!
//! the rest:
//!
//!   forks: (count, length, life)
//!   light on a Path: (every, color, radius, strength)
//!   light elsewhere, head_light: (color, radius, strength)
//!   before: (glyph, fg, bg)
//!   hide: For(ms) | Throughout
//!   ghost: (at: Origin | Stop | Struck, from, until, glyphs: [Own | Glyph(c)], colors)
//! ```
//!
//! A look plays in two phases, the way a use already does: a flight, which
//! the use's landing waits on, and an impact, played as it lands, after
//! what it does has moved or struck whoever it does it to. Which phase a
//! part is in is [`LookDef::phase_of`], decided here so the cue that plays
//! it and the beat that draws it never disagree.

use std::fmt;

use atglyph_core::Id;
use atglyph_grid::Rgb;
use ron::extensions::Extensions;
use serde::de::{self, IntoDeserializer, MapAccess, Visitor};
use serde::{Deserialize, Deserializer};

use crate::ability::ParticleLook;
use crate::content::{ContentError, Named, Registry};
use crate::names::{NameRef, Names};

/// A look, as the engine reads it: a name and what plays.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LookDef {
    /// The name an ability or a trigger names it by.
    pub name: String,
    /// What plays, each part on its own clock.
    pub parts: Vec<Part>,
}

impl Named for LookDef {
    fn name(&self) -> &str {
        &self.name
    }
}

/// A registered look id.
pub type LookId = Id<LookDef>;

/// One piece of a look. A closed set, since each is a way of drawing the
/// renderer must know; what a game makes of them is its content.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub enum Part {
    /// A head travelling from the user along the path, its trail fading.
    Path(PathPart),
    /// Particles thrown out of where it plays.
    Spray(Spray),
    /// Particles drawn in from a ring to where it plays.
    Converge(Converge),
    /// Rings growing out from where it plays, tinting what they cross.
    Ripple(Ripple),
    /// Particles falling onto where it plays from above it.
    Sink(Sink),
    /// The cell where it plays shown as something else, then eased back.
    Flash(Flash),
    /// A disc of nothing opening round where it plays and closing again.
    Void(Void),
    /// The listed cells, each playing its own parts after the one before.
    Steps(StepsPart),
    /// The cell where it plays tinted, fading back.
    Tint(Tint),
    /// An actor not drawn where it stands, or drawn where it is not.
    Actor(ActorPart),
}

/// When a part starts: a moment of the look, and a wait after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Start {
    /// The moment it waits for.
    #[serde(default)]
    pub at: Moment,
    /// Milliseconds after that moment.
    #[serde(default)]
    pub after: u32,
}

/// A moment of a look, which a part's [`Start`] counts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
pub enum Moment {
    /// The look's start.
    #[default]
    Begin,
    /// When the path's head reaches the cell the part plays on: for a
    /// part on the path, on whoever was struck or on the listed cells.
    Reached,
    /// When the path's head reaches the path's last cell.
    Arrived,
}

/// Where a part plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum On {
    /// Where the user stands, following them.
    User,
    /// The cell the user stood on when the look started, staying there.
    Origin,
    /// Where the path came to rest.
    Stop,
    /// Each actor the use struck, at the cell it stood on when struck.
    Struck,
    /// Each cell the cue lists, in order.
    Cells,
    /// Each cell of the path.
    Path,
}

/// A light a part sheds on the cells round it, on the screen only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shine {
    /// Its colour.
    pub color: Rgb,
    /// Tenths of a cell it reaches, falling to nothing there.
    pub radius: u32,
    /// Percent of its colour added at its centre.
    pub strength: u8,
}

/// A path's light: a [`Shine`] on every `every`th cell of its trail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathLight {
    /// Every how many cells of the trail one is lit; 1 is every cell.
    pub every: u32,
    /// Its colour.
    pub color: Rgb,
    /// Tenths of a cell it reaches.
    pub radius: u32,
    /// Percent of its colour added at its centre.
    pub strength: u8,
}

/// Short side branches off the cells a path has reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Forks {
    /// How many at most at once.
    pub count: u32,
    /// Cells long, at most.
    pub length: u32,
    /// Milliseconds one lives.
    pub life: u32,
}

/// A head travelling from the user along the path.
///
/// The head reaches the path's `n`th cell `n` times `pace` after the part
/// starts; a cell lives `life` after the head has passed it, its colour
/// running down `colors` from fresh to old as it does.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathPart {
    /// When it starts; only `Begin` with a wait, since the other moments
    /// are its own.
    #[serde(default)]
    pub start: Start,
    /// Where it plays, which for a path is the path.
    #[serde(default = "on_path")]
    pub on: On,
    /// Milliseconds the head takes a cell.
    pub pace: u32,
    /// The glyphs a cell is drawn with, one picked per cell.
    pub glyphs: Vec<char>,
    /// Milliseconds between picks; 0 never picks again.
    #[serde(default)]
    pub reroll: u32,
    /// The head's own glyph; absent, the head is drawn as any cell is.
    #[serde(default)]
    pub head: Option<char>,
    /// The colour ramp, from fresh to old.
    pub colors: Vec<Rgb>,
    /// Percent the brightness wavers by, picked with the glyphs.
    #[serde(default)]
    pub flicker: u8,
    /// Milliseconds a cell lives after the head passes it.
    pub life: u32,
    /// Side branches off the cells reached, picked with the glyphs.
    #[serde(default)]
    pub forks: Option<Forks>,
    /// Light on the trail.
    #[serde(default)]
    pub light: Option<PathLight>,
    /// Light on the head.
    #[serde(default)]
    pub head_light: Option<Shine>,
}

fn on_path() -> On {
    On::Path
}

/// Particles thrown out of where it plays.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spray {
    /// When it starts.
    #[serde(default)]
    pub start: Start,
    /// Where it plays.
    pub on: On,
    /// How many particles.
    pub count: u32,
    /// Degrees of a cone along the path they are thrown in; absent, all
    /// round.
    #[serde(default)]
    pub spread: Option<u32>,
    /// Tenths of a cell a second, least and most.
    pub speed: (u32, u32),
    /// Milliseconds one lives, least and most.
    pub life: (u32, u32),
    /// Tenths of a cell a second each second they fall by; 0 for none.
    #[serde(default)]
    pub gravity: i32,
    /// The glyph ramp over a particle's life.
    pub glyphs: Vec<char>,
    /// The colour ramp over a particle's life.
    pub colors: Vec<Rgb>,
    /// Light on each particle.
    #[serde(default)]
    pub light: Option<Shine>,
}

/// Particles drawn in from a ring to where it plays.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Converge {
    /// When it starts.
    #[serde(default)]
    pub start: Start,
    /// Where it plays.
    pub on: On,
    /// How many particles.
    pub count: u32,
    /// Tenths of a cell out the ring is.
    pub radius: u32,
    /// Milliseconds they take to arrive.
    pub ms: u32,
    /// The glyph ramp on the way in.
    pub glyphs: Vec<char>,
    /// The colour ramp on the way in.
    pub colors: Vec<Rgb>,
}

/// Rings growing out from where it plays, tinting the cells they cross.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ripple {
    /// When it starts.
    #[serde(default)]
    pub start: Start,
    /// Where it plays.
    pub on: On,
    /// How many rings.
    pub count: u32,
    /// Milliseconds between one ring and the next.
    pub interval: u32,
    /// Tenths of a cell a ring starts at.
    pub from: u32,
    /// Tenths of a cell a ring grows to.
    pub to: u32,
    /// Milliseconds a ring takes to grow.
    pub ms: u32,
    /// The foreground a ring tints toward; absent, left alone.
    #[serde(default)]
    pub fg: Option<Rgb>,
    /// The background a ring tints toward; absent, left alone.
    #[serde(default)]
    pub bg: Option<Rgb>,
    /// Percent of the way toward them, fading as the ring grows.
    pub percent: u8,
}

/// Particles appearing above where it plays and falling onto it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sink {
    /// When it starts.
    #[serde(default)]
    pub start: Start,
    /// Where it plays.
    pub on: On,
    /// Milliseconds between one particle and the next.
    pub every: u32,
    /// Milliseconds particles keep appearing for.
    pub lasting: u32,
    /// Tenths of a cell above it they appear.
    pub height: u32,
    /// Tenths of a cell a second they fall at.
    pub speed: u32,
    /// The glyph ramp on the way down.
    pub glyphs: Vec<char>,
    /// The colour ramp on the way down.
    pub colors: Vec<Rgb>,
}

/// The cell where it plays shown as something else, then eased back.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Flash {
    /// When it starts.
    #[serde(default)]
    pub start: Start,
    /// Where it plays.
    pub on: On,
    /// The glyph shown; absent, the cell keeps its own.
    #[serde(default)]
    pub glyph: Option<char>,
    /// The foreground.
    pub fg: Rgb,
    /// The background; absent, the cell keeps its own.
    #[serde(default)]
    pub bg: Option<Rgb>,
    /// Milliseconds it shows.
    pub ms: u32,
    /// Milliseconds it then takes to ease back.
    #[serde(default)]
    pub fade: u32,
    /// Light round it while it shows.
    #[serde(default)]
    pub light: Option<Shine>,
}

/// A disc of nothing opening round where it plays, then closing.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Void {
    /// When it starts.
    #[serde(default)]
    pub start: Start,
    /// Where it plays.
    pub on: On,
    /// Tenths of a cell it opens to.
    pub radius: u32,
    /// Milliseconds it takes to open.
    pub open: u32,
    /// Milliseconds it stays open.
    #[serde(default)]
    pub hold: u32,
    /// Milliseconds it takes to close.
    pub close: u32,
    /// What its cells show behind nothing.
    pub bg: Rgb,
    /// The glyph its rim is drawn with.
    pub rim: char,
    /// The colour its rim is drawn in.
    pub rim_color: Rgb,
    /// Percent of the close after which whatever stands at its centre is
    /// no longer drawn.
    pub hides_at: u8,
}

/// What a step's cell is drawn as until its step comes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Before {
    /// The glyph.
    pub glyph: char,
    /// The foreground.
    pub fg: Rgb,
    /// The background.
    pub bg: Rgb,
}

/// The listed cells, each playing its own parts `delay` after the cell
/// before.
///
/// Its parts play on the step's cell, so each is written `on: Cells`, and
/// each starts from its step, so only a wait is written in its `start`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StepsPart {
    /// When the first step comes.
    #[serde(default)]
    pub start: Start,
    /// Where it plays, which for steps is the listed cells.
    pub on: On,
    /// Milliseconds from one cell's step to the next.
    pub delay: u32,
    /// What a cell is drawn as until its step comes; absent, as it is.
    #[serde(default)]
    pub before: Option<Before>,
    /// What each cell plays at its step.
    pub parts: Vec<Part>,
}

/// The cell where it plays tinted toward colours, fading back.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tint {
    /// When it starts.
    #[serde(default)]
    pub start: Start,
    /// Where it plays.
    pub on: On,
    /// The foreground it tints toward; absent, left alone.
    #[serde(default)]
    pub fg: Option<Rgb>,
    /// The background it tints toward; absent, left alone.
    #[serde(default)]
    pub bg: Option<Rgb>,
    /// Percent of the way toward them at first.
    pub percent: u8,
    /// Milliseconds it takes to fade back.
    pub ms: u32,
}

/// An actor not drawn where it stands, or drawn where it is not: a body
/// dissolving where it left and forming where it arrives.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActorPart {
    /// When it starts.
    #[serde(default)]
    pub start: Start,
    /// Whose: the user, or each actor struck.
    pub on: On,
    /// How long it is not drawn at its real cell.
    #[serde(default)]
    pub hide: Option<Hide>,
    /// Where it is drawn instead, and as what.
    #[serde(default)]
    pub ghost: Option<Ghost>,
}

/// How long an actor is not drawn at its real cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum Hide {
    /// Milliseconds from the part's start.
    For(u32),
    /// Until the phase it plays in is over, however long its path made it.
    Throughout,
}

/// An actor drawn at a cell it is not on, changing as it goes.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ghost {
    /// Where: `Origin`, `Stop` or `Struck`, the cell it was struck on.
    pub at: On,
    /// Milliseconds from the part's start it appears.
    #[serde(default)]
    pub from: u32,
    /// Milliseconds from the part's start it is gone.
    pub until: u32,
    /// The glyph ramp from `from` to `until`; absent, its own glyph.
    #[serde(default = "own_glyph")]
    pub glyphs: Vec<Face>,
    /// The colour ramp from `from` to `until`; empty, its own colour.
    #[serde(default)]
    pub colors: Vec<Rgb>,
}

fn own_glyph() -> Vec<Face> {
    vec![Face::Own]
}

/// One glyph of a ghost's ramp.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum Face {
    /// The actor's own glyph, whatever it is.
    Own,
    /// This glyph.
    Glyph(char),
}

/// Which half of a use a part plays in.
///
/// A use is seen as a flight, which its landing waits on, then an impact
/// played as it lands; a game's own effect may play a look whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LookPhase {
    /// Before the use lands: the path, what rides it, and what plays where
    /// the user stood.
    Flight,
    /// As the use lands, after what it does has moved or struck whoever
    /// it does it to.
    Impact,
    /// Both, at once: a look a game's own effect plays.
    Whole,
}

impl Part {
    /// When it starts.
    pub fn start(&self) -> Start {
        match self {
            Part::Path(p) => p.start,
            Part::Spray(p) => p.start,
            Part::Converge(p) => p.start,
            Part::Ripple(p) => p.start,
            Part::Sink(p) => p.start,
            Part::Flash(p) => p.start,
            Part::Void(p) => p.start,
            Part::Steps(p) => p.start,
            Part::Tint(p) => p.start,
            Part::Actor(p) => p.start,
        }
    }

    /// Where it plays.
    pub fn on(&self) -> On {
        match self {
            Part::Path(p) => p.on,
            Part::Spray(p) => p.on,
            Part::Converge(p) => p.on,
            Part::Ripple(p) => p.on,
            Part::Sink(p) => p.on,
            Part::Flash(p) => p.on,
            Part::Void(p) => p.on,
            Part::Steps(p) => p.on,
            Part::Tint(p) => p.on,
            Part::Actor(p) => p.on,
        }
    }

    /// What a message calls it.
    pub fn kind(&self) -> &'static str {
        match self {
            Part::Path(_) => "Path",
            Part::Spray(_) => "Spray",
            Part::Converge(_) => "Converge",
            Part::Ripple(_) => "Ripple",
            Part::Sink(_) => "Sink",
            Part::Flash(_) => "Flash",
            Part::Void(_) => "Void",
            Part::Steps(_) => "Steps",
            Part::Tint(_) => "Tint",
            Part::Actor(_) => "Actor",
        }
    }

    /// Milliseconds from its own start to its end, along a path of
    /// `path_cells` and over `cells` listed cells.
    fn span(&self, path_cells: u32, cells: u32) -> u32 {
        match self {
            Part::Path(p) => p.pace * path_cells + p.life.max(p.forks.map_or(0, |f| f.life)),
            Part::Spray(p) => p.life.1,
            Part::Converge(p) => p.ms,
            Part::Ripple(p) => p.count.saturating_sub(1) * p.interval + p.ms,
            Part::Sink(p) => p.lasting + (p.height * 1000).div_ceil(p.speed.max(1)),
            Part::Flash(p) => p.ms + p.fade,
            Part::Void(p) => p.open + p.hold + p.close,
            Part::Steps(p) => {
                let last = p.parts.iter().map(|s| s.start().after + s.span(path_cells, cells)).max().unwrap_or(0);
                cells.saturating_sub(1) * p.delay + last
            }
            Part::Tint(p) => p.ms,
            Part::Actor(p) => {
                let hidden = match p.hide {
                    Some(Hide::For(ms)) => ms,
                    Some(Hide::Throughout) | None => 0,
                };
                hidden.max(p.ghost.as_ref().map_or(0, |g| g.until))
            }
        }
    }
}

impl LookDef {
    /// The phase part `index` plays in: the flight when it starts with the
    /// path, at `Begin` or as the head reaches its cell, or plays where the
    /// user stood; the impact otherwise.
    ///
    /// Panics when there is no part `index`.
    pub fn phase_of(&self, index: usize) -> LookPhase {
        let part = &self.parts[index];
        match (part.start().at, part.on()) {
            (Moment::Begin | Moment::Reached, _) | (_, On::Origin) => LookPhase::Flight,
            _ => LookPhase::Impact,
        }
    }

    /// The path part, which the moments `Reached` and `Arrived` are its
    /// head's.
    pub fn path(&self) -> Option<&PathPart> {
        self.parts.iter().find_map(|p| match p {
            Part::Path(p) => Some(p),
            _ => None,
        })
    }

    /// Milliseconds from the look's start to when its head reaches the
    /// last of `path_cells`; 0 for a look with no path.
    pub fn arrived_ms(&self, path_cells: u32) -> u32 {
        self.path().map_or(0, |p| p.start.after + p.pace * path_cells)
    }

    /// Milliseconds the whole look plays for along a path of `path_cells`
    /// and over `cells` listed cells: the latest end of any of its parts,
    /// a part started as its head reaches a cell counted as late as the
    /// last.
    pub fn duration_ms(&self, path_cells: u32, cells: u32) -> u32 {
        let arrived = self.arrived_ms(path_cells);
        self.parts
            .iter()
            .map(|part| {
                let start = part.start();
                let at = match start.at {
                    Moment::Begin => 0,
                    Moment::Reached | Moment::Arrived => arrived,
                };
                at + start.after + part.span(path_cells, cells)
            })
            .max()
            .unwrap_or(0)
    }
}

/// Loads looks from RON, refusing every problem in the file at once, each
/// naming the look and the part it is in.
///
/// Looks name nothing yet, but are read through `names` as every content
/// file is, so one that comes to will not change how it is loaded.
pub fn load(text: &str, names: &Names<'_>) -> Result<Registry<LookDef>, ContentError> {
    names.load_checked_with(Extensions::IMPLICIT_SOME | Extensions::UNWRAP_VARIANT_NEWTYPES, text, problems)
}

/// Everything wrong with `look`, each line naming the part.
fn problems(look: &LookDef) -> Vec<String> {
    let mut out = Vec::new();
    if look.parts.is_empty() {
        out.push("a look with no parts shows nothing".to_string());
    }
    let paths = look.parts.iter().filter(|p| matches!(p, Part::Path(_))).count();
    for (i, part) in look.parts.iter().enumerate() {
        let at = format!("part {} ({})", i + 1, part.kind());
        let mut said = Vec::new();
        check(part, paths > 0, &mut said);
        if let Part::Steps(steps) = part {
            for (j, sub) in steps.parts.iter().enumerate() {
                let mut by_sub = Vec::new();
                if matches!(sub, Part::Path(_) | Part::Steps(_)) {
                    by_sub.push(format!("a step plays on one cell, so it cannot hold a {}", sub.kind()));
                } else {
                    check(sub, paths > 0, &mut by_sub);
                }
                if sub.on() != On::Cells {
                    by_sub.push("a step plays on its cell, so it is written on: Cells".to_string());
                }
                if sub.start().at != Moment::Begin {
                    by_sub.push("a step's part starts from its step, so it waits only with after".to_string());
                }
                said.extend(by_sub.into_iter().map(|e| format!("sub-part {} ({}): {e}", j + 1, sub.kind())));
            }
        }
        out.extend(said.into_iter().map(|e| format!("{at}: {e}")));
    }
    if paths > 1 {
        out.push(format!("{paths} paths, and a look's head travels one"));
    }
    out
}

/// What is wrong with one part, alone.
fn check(part: &Part, has_path: bool, out: &mut Vec<String>) {
    let ramp = |out: &mut Vec<String>, what: &str, empty: bool| {
        if empty {
            out.push(format!("its {what} ramp is empty, so it has nothing to draw"));
        }
    };
    let percent = |out: &mut Vec<String>, what: &str, n: u8| {
        if n > 100 {
            out.push(format!("its {what} is {n} percent, above 100"));
        }
    };
    let start = part.start();
    if start.at != Moment::Begin && !has_path {
        out.push(format!("it starts at {:?}, a moment of the path's head, and the look has no Path", start.at));
    }
    if start.at == Moment::Reached && !matches!(part.on(), On::Path | On::Struck | On::Cells) {
        out.push(format!("it starts when the head reaches its cell, and on {:?} has no cell the head reaches", part.on()));
    }
    match part {
        Part::Path(p) => {
            if p.on != On::Path {
                out.push("a path plays on the path".to_string());
            }
            if p.start.at != Moment::Begin {
                out.push("a path starts at Begin, since the other moments are its own".to_string());
            }
            ramp(out, "glyphs", p.glyphs.is_empty());
            ramp(out, "colors", p.colors.is_empty());
            percent(out, "flicker", p.flicker);
            if let Some(light) = p.light {
                if light.every == 0 {
                    out.push("its light is on every 0th cell, which is none; leave it out instead".to_string());
                }
                percent(out, "light's strength", light.strength);
            }
            if let Some(light) = p.head_light {
                percent(out, "head light's strength", light.strength);
            }
        }
        Part::Spray(p) => {
            if p.count == 0 {
                out.push("a spray of no particles shows nothing".to_string());
            }
            if let Some(spread) = p.spread
                && spread > 360
            {
                out.push(format!("its cone is {spread} degrees, wider than all round"));
            }
            if p.speed.0 > p.speed.1 {
                out.push(format!("its speed runs from {} down to {}", p.speed.0, p.speed.1));
            }
            if p.life.0 > p.life.1 {
                out.push(format!("its life runs from {} down to {}", p.life.0, p.life.1));
            }
            ramp(out, "glyphs", p.glyphs.is_empty());
            ramp(out, "colors", p.colors.is_empty());
            if let Some(light) = p.light {
                percent(out, "light's strength", light.strength);
            }
        }
        Part::Converge(p) => {
            if p.count == 0 {
                out.push("a converge of no particles shows nothing".to_string());
            }
            ramp(out, "glyphs", p.glyphs.is_empty());
            ramp(out, "colors", p.colors.is_empty());
        }
        Part::Ripple(p) => {
            if p.count == 0 {
                out.push("a ripple of no rings shows nothing".to_string());
            }
            if p.to < p.from {
                out.push(format!("its rings shrink, from {} to {}", p.from, p.to));
            }
            if p.fg.is_none() && p.bg.is_none() {
                out.push("its rings tint neither fg nor bg, so they show nothing".to_string());
            }
            percent(out, "tint", p.percent);
        }
        Part::Sink(p) => {
            if p.every == 0 {
                out.push("a particle every 0 ms is no pace at all".to_string());
            }
            if p.speed == 0 {
                out.push("its particles fall at no speed, so they never land".to_string());
            }
            ramp(out, "glyphs", p.glyphs.is_empty());
            ramp(out, "colors", p.colors.is_empty());
        }
        Part::Flash(p) => {
            if let Some(light) = p.light {
                percent(out, "light's strength", light.strength);
            }
        }
        Part::Void(p) => percent(out, "hides_at", p.hides_at),
        Part::Steps(p) => {
            if p.on != On::Cells {
                out.push("steps play on the listed cells, so they are written on: Cells".to_string());
            }
            if p.parts.is_empty() {
                out.push("steps with no parts show nothing".to_string());
            }
        }
        Part::Tint(p) => {
            if p.fg.is_none() && p.bg.is_none() {
                out.push("it tints neither fg nor bg, so it shows nothing".to_string());
            }
            percent(out, "tint", p.percent);
        }
        Part::Actor(p) => {
            if !matches!(p.on, On::User | On::Struck) {
                out.push(format!("an actor part is on the user or whoever was struck, not {:?}", p.on));
            }
            if p.hide.is_none() && p.ghost.is_none() {
                out.push("it neither hides nor ghosts, so it does nothing".to_string());
            }
            if let Some(ghost) = &p.ghost {
                if !matches!(ghost.at, On::Origin | On::Stop | On::Struck) {
                    out.push(format!("its ghost is at Origin, Stop or Struck, not {:?}", ghost.at));
                }
                if ghost.until <= ghost.from {
                    out.push(format!("its ghost is gone at {} before it appears at {}", ghost.until, ghost.from));
                }
                ramp(out, "ghost's glyphs", ghost.glyphs.is_empty());
            }
        }
    }
}

/// What an ability's or a trigger's `look` holds: a look by name, or the
/// older inline glyph and colour, which plays as it always has.
///
/// Read from a string, `look: "bolt"`, resolved at load as every name is,
/// or from `look: (glyph: '*', color: (r: 255, g: 128, b: 0))`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LookRef {
    /// A look from the game's `looks.ron`.
    Named(LookId),
    /// One glyph and one colour, as every look was before there were
    /// named ones.
    Inline(ParticleLook),
}

impl LookRef {
    /// The inline look, when it is one.
    pub fn inline(self) -> Option<ParticleLook> {
        match self {
            LookRef::Inline(look) => Some(look),
            LookRef::Named(_) => None,
        }
    }
}

impl From<ParticleLook> for LookRef {
    fn from(look: ParticleLook) -> Self {
        LookRef::Inline(look)
    }
}

impl<'de> Deserialize<'de> for LookRef {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match Written::deserialize(deserializer)? {
            Written::Name(name) => NameRef::<LookDef>::deserialize(name.into_deserializer()).map(|r| LookRef::Named(r.id())),
            Written::Inline(look) => Ok(LookRef::Inline(look)),
        }
    }
}

/// A look as a file writes it, before its name is resolved: for a loader
/// that resolves names by hand rather than in a [`Names`] scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Written {
    /// A look's name.
    Name(String),
    /// A glyph and a colour.
    Inline(ParticleLook),
}

impl Written {
    /// What it refers to, its name resolved through `names`.
    pub(crate) fn resolve(&self, names: &Names<'_>) -> Result<LookRef, String> {
        match self {
            Written::Name(name) => names.look(name).map(LookRef::Named),
            Written::Inline(look) => Ok(LookRef::Inline(*look)),
        }
    }
}

impl<'de> Deserialize<'de> for Written {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Either;

        impl<'de> Visitor<'de> for Either {
            type Value = Written;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a look's name, or (glyph:, color:)")
            }

            fn visit_str<E: de::Error>(self, name: &str) -> Result<Written, E> {
                Ok(Written::Name(name.to_string()))
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Written, A::Error> {
                ParticleLook::deserialize(de::value::MapAccessDeserializer::new(map)).map(Written::Inline)
            }
        }

        deserializer.deserialize_any(Either)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ability;

    const FIVE: &str = include_str!("../tests/looks/delve_five.ron");

    fn five() -> Registry<LookDef> {
        load(FIVE, &Names::new()).unwrap_or_else(|e| panic!("the five load: {e}"))
    }

    fn white() -> Rgb {
        Rgb::new(255, 255, 255)
    }

    /// Delve's five staff and wand looks, written as its spec reads them,
    /// load: the parts are enough to say them.
    #[test]
    fn delves_five_looks_load() {
        let looks = five();
        assert_eq!(looks.len(), 5);
        let lightning = looks.get(looks.expect("lightning"));
        let Part::Path(path) = &lightning.parts[1] else { panic!("lightning's second part is its path") };
        assert_eq!((path.pace, path.glyphs.len(), path.reroll, path.head, path.life, path.flicker), (14, 8, 45, None, 460, 35));
        assert_eq!(path.forks, Some(Forks { count: 4, length: 2, life: 368 }));
        assert_eq!(path.light.map(|l| (l.every, l.radius)), Some((2, 30)));
        assert!(path.head_light.is_none(), "the head has no light of its own");
        let Part::Flash(flash) = &lightning.parts[2] else { panic!("then a flash on whoever is struck") };
        assert_eq!((flash.start.at, flash.on, flash.fg, flash.ms), (Moment::Reached, On::Struck, white(), 140));
        let Part::Spray(sparks) = &lightning.parts[3] else { panic!("and a spray of sparks") };
        assert_eq!(sparks.count, 12);

        let blinking = looks.get(looks.expect("blinking"));
        let kinds: Vec<_> = blinking.parts.iter().map(Part::kind).collect();
        assert_eq!(kinds, ["Actor", "Spray", "Path", "Converge", "Actor"]);
        let Part::Converge(converge) = &blinking.parts[3] else { unreachable!() };
        assert_eq!((converge.count, converge.ms, converge.on), (12, 230, On::Stop));

        let tunneling = looks.get(looks.expect("tunneling"));
        let Part::Steps(steps) = &tunneling.parts[1] else { panic!("tunneling steps over its cells") };
        assert_eq!((steps.on, steps.delay), (On::Cells, 28));
        assert!(matches!(&steps.parts[1], Part::Spray(s) if s.count == 5 && s.spread.is_some() && s.gravity > 0));
        assert!(matches!(&steps.parts[2], Part::Tint(t) if t.ms == 1400));

        let slowness = looks.get(looks.expect("slowness"));
        assert!(matches!(&slowness.parts[0], Part::Path(p) if p.pace == 28 && p.glyphs.len() == 2 && p.head.is_some() && p.life == 300));
        assert!(matches!(&slowness.parts[1], Part::Ripple(r) if (r.count, r.interval, r.from, r.to, r.ms) == (3, 350, 10, 45, 900)));
        assert!(matches!(&slowness.parts[2], Part::Sink(s) if (s.every, s.lasting) == (110, 1500)));

        let teleport = looks.get(looks.expect("teleport other"));
        assert!(matches!(&teleport.parts[2], Part::Void(v) if (v.open, v.close, v.radius, v.hides_at) == (160, 300, 26, 50)));
        assert!(matches!(&teleport.parts[4], Part::Spray(s) if s.count == 18 && s.start == Start { at: Moment::Arrived, after: 460 }));
    }

    /// A file with four broken looks is refused once, with one line for
    /// each, every line naming the look and the part.
    #[test]
    fn every_problem_in_a_look_file_is_refused_at_once_by_name() {
        let text = r#"[
            (name: "grey", parts: [Spray(on: User, count: 3, speed: (1, 2), life: (1, 2), glyphs: ['*'], colors: [])]),
            (name: "fan", parts: [Spray(on: User, count: 3, spread: 400, speed: (1, 2), life: (1, 2), glyphs: ['*'], colors: [(r: 1, g: 2, b: 3)])]),
            (name: "idle", parts: [Path(pace: 5, glyphs: ['-'], colors: [(r: 1, g: 2, b: 3)], life: 9), Steps(on: Cells, delay: 20, parts: [])]),
            (name: "shrink", parts: [Ripple(on: Origin, count: 2, interval: 9, from: 30, to: 10, ms: 50, bg: (r: 1, g: 2, b: 3), percent: 40)]),
        ]"#;
        let Err(ContentError::Invalid(lines)) = load(text, &Names::new()) else { panic!("the file is refused") };
        assert_eq!(lines.len(), 4, "{lines:#?}");
        assert!(lines[0].starts_with("grey: part 1 (Spray): ") && lines[0].contains("colors"), "{}", lines[0]);
        assert!(lines[1].starts_with("fan: part 1 (Spray): ") && lines[1].contains("400"), "{}", lines[1]);
        assert!(lines[2].starts_with("idle: part 2 (Steps): ") && lines[2].contains("no parts"), "{}", lines[2]);
        assert!(lines[3].starts_with("shrink: part 1 (Ripple): ") && lines[3].contains("shrink"), "{}", lines[3]);
    }

    /// An ability's look is a look's name, resolved at load, or the inline
    /// glyph and colour every game wrote before there were named looks.
    #[test]
    fn an_ability_names_a_look_or_writes_one_inline() {
        let looks = five();
        let names = Names::new().looks(&looks);
        let abilities = ability::load(
            r#"#![enable(implicit_some)]
            [
                (name: "zap", look: "lightning", mode: Bolt(range: 6)),
                (name: "spit", look: (glyph: '*', color: (r: 255, g: 128, b: 0)), mode: Bolt(range: 6)),
                (name: "stare", mode: Adjacent),
            ]"#,
            &names,
        )
        .unwrap();
        let look = |name| abilities.get(abilities.expect(name)).look;
        assert_eq!(look("zap"), Some(LookRef::Named(looks.expect("lightning"))));
        assert_eq!(look("spit"), Some(LookRef::Inline(ParticleLook { glyph: '*', color: Rgb::new(255, 128, 0) })));
        assert_eq!(look("stare"), None);

        let triggers: Vec<ability::TriggerSpec> =
            names.load_list(r#"[(on: "use", look: "slowness"), (on: "land", look: (glyph: '!', color: (r: 1, g: 2, b: 3)))]"#).unwrap();
        assert_eq!(triggers[0].look, Some(LookRef::Named(looks.expect("slowness"))));
        assert_eq!(triggers[1].look, Some(LookRef::Inline(ParticleLook { glyph: '!', color: Rgb::new(1, 2, 3) })));
    }

    /// A look's name that names nothing is refused at load, naming the
    /// ability or the trigger and the look, as any unknown name is.
    #[test]
    fn an_ability_naming_an_unknown_look_is_refused() {
        let looks = five();
        let names = Names::new().looks(&looks);
        let refused = ability::load(r#"#![enable(implicit_some)] [(name: "zap", look: "lightnin", mode: Bolt(range: 6))]"#, &names).unwrap_err().to_string();
        assert!(refused.contains("zap") && refused.contains("unknown look \"lightnin\""), "{refused}");
        let refused = names.load_list::<ability::TriggerSpec>(r#"[(on: "use", look: "slow")]"#).expect_err("refused").to_string();
        assert!(refused.contains("unknown look \"slow\""), "{refused}");
    }

    /// A part belongs to the flight when it starts with the path, at the
    /// look's start or as the head reaches its cell, or plays where the
    /// user stood; to the impact when it waits for the head to arrive.
    #[test]
    fn a_part_is_in_the_flight_phase_when_it_starts_with_the_path_or_plays_at_the_origin() {
        let looks = five();
        let lightning = looks.get(looks.expect("lightning"));
        let phases: Vec<_> = (0..lightning.parts.len()).map(|i| lightning.phase_of(i)).collect();
        assert_eq!(phases, [LookPhase::Flight; 4], "an origin flash, the path, and a flash and sparks as it reaches whoever it strikes");

        let blinking = looks.get(looks.expect("blinking"));
        let phases: Vec<_> = (0..blinking.parts.len()).map(|i| blinking.phase_of(i)).collect();
        assert_eq!(phases, [LookPhase::Flight, LookPhase::Flight, LookPhase::Flight, LookPhase::Impact, LookPhase::Impact]);

        let teleport = looks.get(looks.expect("teleport other"));
        assert!((1..teleport.parts.len()).all(|i| teleport.phase_of(i) == LookPhase::Impact), "the creature is gone when its void opens");

        let at_origin_late = LookDef {
            name: "late".into(),
            parts: vec![Part::Tint(Tint { start: Start { at: Moment::Arrived, after: 0 }, on: On::Origin, fg: Some(white()), bg: None, percent: 50, ms: 100 })],
        };
        assert_eq!(at_origin_late.phase_of(0), LookPhase::Flight, "the origin is behind the use once it lands");
    }

    /// A look lasts until the last of its parts has ended, a part's end
    /// counted from the moment it waits for along the path it is given.
    #[test]
    fn a_looks_duration_is_the_latest_end_of_its_parts() {
        let looks = five();
        let lightning = looks.get(looks.expect("lightning"));
        // 10 cells at 14 a cell, then 460 for the last cell to fade.
        assert_eq!(lightning.duration_ms(10, 0), 140 + 460);

        let teleport = looks.get(looks.expect("teleport other"));
        // 5 cells at 12, then the sparkles 460 after arriving, at most 520 long.
        assert_eq!(teleport.duration_ms(5, 0), 60 + 460 + 520);

        let tunneling = looks.get(looks.expect("tunneling"));
        // 6 cells, the last stepping 5 × 28 in, its haze 1400 long.
        assert_eq!(tunneling.duration_ms(6, 6), 5 * 28 + 1400);

        let slowness = looks.get(looks.expect("slowness"));
        // 4 cells at 28, then motes for 1500, the last taking 500 to fall,
        // outlasting three rings 350 apart each 900 long, done at 1600.
        assert_eq!(slowness.duration_ms(4, 0), 112 + 1500 + 500);
    }
}
