//! Looks: what a use is seen to do, as content.
//!
//! A look is a named entry in a game's `looks.ron`, built from a few
//! parts the engine knows how to draw: a head travelling a path, sprays of
//! particles, particles drawn in, rings, sinking motes, a cell flashing, a
//! void opening, a cell's colours tinted, an actor hidden or drawn as a
//! ghost, and a run of steps over listed cells. An ability's `look` and a
//! trigger's `look` name one, so each use can look like what it does with
//! no code per effect. The older inline look, one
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
//!   Path(pace, glyphs, by_age, reroll, head, behind, colors, flicker, life, forks, light, head_light, ends)
//!   Spray(count, spread, speed, life, gravity, glyphs, colors, light)
//!   Converge(count, radius, ms, glyphs, colors, light)
//!   Ripple(count, interval, from, to, ms, crosses, fg, bg, percent, fg_percent)
//!   Sink(every, lasting, height, spread, speed, life, glyphs, colors)
//!   Flash(glyph, fg, bg, ms, fade, light: (color, radius, strength: [percent, ...]), ends)
//!   Void(radius, open, hold, close, bg, rim, rim_color, hides_at, centre_bg)
//!   Steps(delay, before, parts)
//!   Tint(fg, bg, percent, fg_percent, ms)
//!   Actor(hide, ghost)
//!
//! and every part also takes:
//!
//!   start: (at: Begin | Reached | Arrived, after: ms), default (at: Begin, after: 0)
//!   on: User | Origin | Stop | Struck | Cells | Path, required but on a Path, where it is Path
//!
//! the rest:
//!
//!   forks: (count, length, life, colors)
//!   light on a Path: (every, color, radius, strength)
//!   light elsewhere, head_light: (color, radius, strength)
//!   crosses: All | Open | Walls, default All
//!   fg_percent: the glyph's percent, absent the same as percent
//!   before: (glyph, fg, bg)
//!   hide: For(ms) | Throughout
//!   ghost: (at: Origin | Stop | Struck, from, until, glyphs: [Own | Glyph(c)], colors: [Own | Rgb(r:, g:, b:)], ends)
//!   ends, on a Path, a Flash or a ghost: (at:, after:) as a start is, the moment it is gone;
//!     inside a Steps, (after:) past its step
//! ```
//!
//! Parts draw in the order written, a later one over an earlier, and each
//! part of a `Steps` over every step's cell before the next part, so a
//! look lays a haze under a flash by writing the haze first.
//!
//! A ramp runs from a thing's start to its end. A glyph ramp steps: its
//! `n` glyphs each hold for an even `n`th of the time. A colour ramp
//! glides: its colours are stops spaced evenly over the time, and between
//! two the colour is mixed linearly in sRGB. One entry is a ramp that never
//! changes.
//!
//! `Own` in a ghost's ramps is the actor's own glyph or colour as it was
//! when the look was cued, taken then, since by the time a part plays the
//! actor may have moved, died or been taken off the map.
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

/// The most forks a path may have at once: each is picked again every
/// reroll, so more crowd a trail into a smear; Delve's lightning has 4.
pub const MAX_FORKS: u32 = 16;

/// The farthest from where it plays, in cells, a part is drawn: what the
/// renderer reads the walls round a look as far as, so a converge's ring
/// is drawn in from no farther, and a ring may grow to a cell short of it,
/// its band reaching the last.
pub const MAX_REACH: u32 = 8;

/// The longest a fork may be, in cells: past that it is a second path
/// rather than a branch, and it bounds the cells round a path the renderer
/// reads for where a branch may go; Delve's lightning's are 2.
pub const MAX_FORK_LENGTH: u32 = 8;

/// Short side branches off the cells a path has reached.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Forks {
    /// How many at most at once, at most [`MAX_FORKS`].
    pub count: u32,
    /// Cells long, at most; at most [`MAX_FORK_LENGTH`].
    pub length: u32,
    /// Milliseconds one lives.
    pub life: u32,
    /// The colour ramp over its life, from fresh to old.
    pub colors: Vec<Rgb>,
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
    /// The glyphs a cell is drawn with, one picked per cell, or with
    /// `by_age` a ramp over the cell's life.
    pub glyphs: Vec<char>,
    /// Whether `glyphs` is a ramp from fresh to old rather than a set to
    /// pick from.
    #[serde(default)]
    pub by_age: bool,
    /// Milliseconds between picks; 0 never picks again. A ramp by age is
    /// never picked.
    #[serde(default)]
    pub reroll: u32,
    /// The head's own glyph; absent, the head is drawn as any cell is.
    #[serde(default)]
    pub head: Option<char>,
    /// Whether a cell is drawn, and lit, only once the head has left it, a
    /// pace after it reached it, its age still counted from then: a trail
    /// with no head to see. The head stops on the last cell and never
    /// leaves it, so that cell is never drawn, and a branch leaves and runs
    /// beside only cells already drawn. The arrival is the same either way.
    #[serde(default)]
    pub behind: bool,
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
    /// The moment the whole trail is gone, its light and its forks too, whatever its own time says, counted as a
    /// start is: `(at: Arrived, after: 260)` ends it 260 after the path
    /// arrives, however long the path; absent, it plays out its time.
    #[serde(default)]
    pub ends: Option<Start>,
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
    /// Light on each particle.
    #[serde(default)]
    pub light: Option<Shine>,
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
    /// Which of the cells a ring passes it tints.
    #[serde(default)]
    pub crosses: Crosses,
    /// The foreground a ring tints toward; absent, left alone.
    #[serde(default)]
    pub fg: Option<Rgb>,
    /// The background a ring tints toward; absent, left alone.
    #[serde(default)]
    pub bg: Option<Rgb>,
    /// Percent of the way toward them, fading as the ring grows.
    pub percent: u8,
    /// Percent of the way toward `fg` for the glyph; absent, `percent`.
    #[serde(default)]
    pub fg_percent: Option<u8>,
}

/// Which cells a ring tints: the walls round where it plays, as the map
/// stood when the look was cued, or the cells between them, or both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
pub enum Crosses {
    /// Every cell it passes.
    #[default]
    All,
    /// Only the cells a thrown thing passes, not the walls.
    Open,
    /// Only the walls.
    Walls,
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
    /// Tenths of a cell to either side they appear, each a cell of its own
    /// by the part's hash; 0 straight above.
    #[serde(default)]
    pub spread: u32,
    /// Tenths of a cell a second they fall at.
    pub speed: u32,
    /// Milliseconds one lives at most; absent, until it lands.
    #[serde(default)]
    pub life: Option<u32>,
    /// The glyph ramp over a particle's life.
    pub glyphs: Vec<char>,
    /// The colour ramp over a particle's life.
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
    /// The foreground; absent, the cell keeps its own, for a flash that is
    /// only its light.
    #[serde(default)]
    pub fg: Option<Rgb>,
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
    pub light: Option<Glare>,
    /// The moment it is gone, whatever its own time says, counted as a
    /// start is: `(at: Arrived, after: 260)` ends it 260 after the path
    /// arrives, however long the path; inside a step, only `after`, past
    /// the step; absent, it plays out its time.
    #[serde(default)]
    pub ends: Option<Start>,
}

/// A flash's light: a [`Shine`] whose strength runs down a ramp over the
/// flash's time, its glyph shown and eased back alike.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Glare {
    /// Its colour.
    pub color: Rgb,
    /// Tenths of a cell it reaches.
    pub radius: u32,
    /// Percent of its colour added at its centre, a ramp of stops spaced
    /// evenly over the flash's time and mixed linearly between, at most
    /// [`MAX_GLARE`]; one stop holds.
    pub strength: Vec<u8>,
}

/// The most percent a flash's light may add: a light past full brightens
/// a lit cell further, as the mockups' brightest flashes do.
pub const MAX_GLARE: u8 = 200;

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
    /// no longer drawn, an actor or a ghost drawn there alike.
    pub hides_at: u8,
    /// What its centre shows behind whoever stands there once it starts to
    /// close; absent, `bg` throughout.
    #[serde(default)]
    pub centre_bg: Option<Rgb>,
}

impl Void {
    /// Milliseconds from its start whatever stands at its centre is no
    /// longer drawn: `hides_at` percent through its close.
    pub fn hides_ms(&self) -> u32 {
        self.open + self.hold + self.close * u32::from(self.hides_at) / 100
    }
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
    /// Percent of the way toward `fg` for the glyph at first; absent,
    /// `percent`.
    #[serde(default)]
    pub fg_percent: Option<u8>,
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
    /// The colour ramp from `from` to `until`; absent, its own colour.
    #[serde(default = "own_hue")]
    pub colors: Vec<Hue>,
    /// The moment it is gone, before its `until` if that comes first, counted as a
    /// start is: `(at: Arrived, after: 260)` ends it 260 after the path
    /// arrives, however long the path; absent, it plays out its time.
    #[serde(default)]
    pub ends: Option<Start>,
}

fn own_glyph() -> Vec<Face> {
    vec![Face::Own]
}

fn own_hue() -> Vec<Hue> {
    vec![Hue::Own]
}

/// One glyph of a ghost's ramp.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum Face {
    /// The actor's own glyph, whatever it is.
    Own,
    /// This glyph.
    Glyph(char),
}

/// One colour of a ghost's ramp.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum Hue {
    /// The actor's own colour, whatever it is.
    Own,
    /// This colour.
    Rgb(Rgb),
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
            // Behind its head, the last cell, where the head stops, never shows.
            Part::Path(p) => p.pace * path_cells.saturating_sub(u32::from(p.behind)) + p.life.max(p.forks.as_ref().map_or(0, |f| f.life)),
            Part::Spray(p) => p.life.1,
            Part::Converge(p) => p.ms,
            Part::Ripple(p) => p.count.saturating_sub(1) * p.interval + p.ms,
            Part::Sink(p) => {
                let fall = (p.height * 1000).div_ceil(p.speed.max(1));
                p.lasting + p.life.map_or(fall, |life| life.min(fall))
            }
            Part::Flash(p) => p.ms + p.fade,
            Part::Void(p) => p.open + p.hold + p.close,
            Part::Steps(_) => self.end(0, path_cells, cells, &|ends| ends.after),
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

    /// Milliseconds to when it ends, begun at `begins`: its own time, or
    /// the moment it is cut at, whichever comes first, `moment` saying when
    /// a moment comes on the clock `begins` is on. Inside a step every
    /// moment is the step's, so a part there is cut its `after` past it.
    fn end(&self, begins: u32, path_cells: u32, cells: u32, moment: &dyn Fn(Start) -> u32) -> u32 {
        let cut = |own: u32| self.cut_at().map_or(own, |ends| own.min(moment(ends)));
        match self {
            Part::Actor(p) => {
                // The ghost is cut, never the hide.
                let hidden = match p.hide {
                    Some(Hide::For(ms)) => ms,
                    Some(Hide::Throughout) | None => 0,
                };
                (begins + hidden).max(p.ghost.as_ref().map_or(begins, |g| cut(begins + g.until)))
            }
            Part::Steps(p) => {
                let last = p.parts.iter().map(|s| s.end(s.start().after, path_cells, cells, &|ends| ends.after)).max().unwrap_or(0);
                begins + cells.saturating_sub(1) * p.delay + last
            }
            _ => cut(begins + self.span(path_cells, cells)),
        }
    }

    /// The moment it is gone whatever its own time says, if it states one:
    /// a path's, a flash's or an actor's ghost's `ends`.
    fn cut_at(&self) -> Option<Start> {
        match self {
            Part::Path(p) => p.ends,
            Part::Flash(p) => p.ends,
            Part::Actor(p) => p.ghost.as_ref().and_then(|g| g.ends),
            _ => None,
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
        (0..self.parts.len()).map(|i| self.end_ms(i, path_cells, cells)).max().unwrap_or(0)
    }

    /// Whether any part plays in `phase`; every part plays in
    /// [`LookPhase::Whole`].
    pub fn plays_in(&self, phase: LookPhase) -> bool {
        match phase {
            LookPhase::Whole => !self.parts.is_empty(),
            _ => (0..self.parts.len()).any(|i| self.phase_of(i) == phase),
        }
    }

    /// Milliseconds `phase` plays for along a path of `path_cells` and over
    /// `cells` listed cells: the latest end of its own parts, the flight's
    /// counted from the look's start and the impact's from when the head
    /// arrived, which is when the use lands and its impact is cued; the
    /// whole look's for [`LookPhase::Whole`]. Nought for a phase no part
    /// plays in.
    pub fn phase_ms(&self, phase: LookPhase, path_cells: u32, cells: u32) -> u32 {
        let from = match phase {
            LookPhase::Whole => return self.duration_ms(path_cells, cells),
            LookPhase::Flight => 0,
            LookPhase::Impact => self.arrived_ms(path_cells),
        };
        (0..self.parts.len()).filter(|i| self.phase_of(*i) == phase).map(|i| self.end_ms(i, path_cells, cells).saturating_sub(from)).max().unwrap_or(0)
    }

    /// Milliseconds `phase` holds what waits on it along a path of
    /// `path_cells` and over `cells` listed cells: for the flight of a look
    /// with a path, until the head arrives, since that is when the use
    /// lands and its impact begins, a flight part that outlasts the arrival
    /// playing on beside the impact; [`phase_ms`](Self::phase_ms)
    /// otherwise.
    pub fn hold_ms(&self, phase: LookPhase, path_cells: u32, cells: u32) -> u32 {
        match phase {
            LookPhase::Flight if self.path().is_some() => self.arrived_ms(path_cells),
            _ => self.phase_ms(phase, path_cells, cells),
        }
    }

    /// Milliseconds from the look's start to when part `index` ends: its
    /// own time, or the moment it `ends`, whichever comes first.
    fn end_ms(&self, index: usize, path_cells: u32, cells: u32) -> u32 {
        let part = &self.parts[index];
        part.end(self.moment_ms(part.start(), path_cells), path_cells, cells, &|ends| self.moment_ms(ends, path_cells))
    }

    /// Milliseconds from the look's start to `start` along a path of
    /// `path_cells`, a cell's `Reached` taken as late as the arrival.
    fn moment_ms(&self, start: Start, path_cells: u32) -> u32 {
        let at = match start.at {
            Moment::Begin => 0,
            Moment::Reached | Moment::Arrived => self.arrived_ms(path_cells),
        };
        at + start.after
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
                if sub.cut_at().is_some_and(|ends| ends.at != Moment::Begin) {
                    by_sub.push("a step's part ends from its step, so its ends gives only after".to_string());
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
    let reach = |out: &mut Vec<String>, what: &str, radius: u32| {
        if radius == 0 {
            out.push(format!("its {what} reaches no cell, a radius of 0; leave it out instead"));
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
            if let Some(forks) = &p.forks {
                ramp(out, "forks' colors", forks.colors.is_empty());
                if forks.count > MAX_FORKS {
                    out.push(format!("its forks number {}, above the {MAX_FORKS} a trail can show", forks.count));
                }
                if forks.length > MAX_FORK_LENGTH {
                    out.push(format!("its forks are {} cells long, above the {MAX_FORK_LENGTH} a branch can be", forks.length));
                }
            }
            if let Some(light) = p.light {
                if light.every == 0 {
                    out.push("its light is on every 0th cell, which is none; leave it out instead".to_string());
                }
                percent(out, "light's strength", light.strength);
                reach(out, "light", light.radius);
            }
            if let Some(light) = p.head_light {
                percent(out, "head light's strength", light.strength);
                reach(out, "head light", light.radius);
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
                reach(out, "light", light.radius);
            }
        }
        Part::Converge(p) => {
            if p.count == 0 {
                out.push("a converge of no particles shows nothing".to_string());
            }
            let most = MAX_REACH * 10;
            if p.radius > most {
                out.push(format!("its ring is {} tenths of a cell out, past the {most} a part can reach", p.radius));
            }
            ramp(out, "glyphs", p.glyphs.is_empty());
            ramp(out, "colors", p.colors.is_empty());
            if let Some(light) = p.light {
                percent(out, "light's strength", light.strength);
                reach(out, "light", light.radius);
            }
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
            let most = (MAX_REACH - 1) * 10;
            if p.to > most {
                out.push(format!("its rings grow to {} tenths of a cell, past the {most} a ring can reach", p.to));
            }
            percent(out, "tint", p.percent);
            if let Some(fg) = p.fg_percent {
                percent(out, "glyph's tint", fg);
            }
        }
        Part::Sink(p) => {
            if p.every == 0 {
                out.push("a particle every 0 ms is no pace at all".to_string());
            }
            if p.speed == 0 {
                out.push("its particles fall at no speed, so they never land".to_string());
            }
            if p.life == Some(0) {
                out.push("its particles live no time, so they never show".to_string());
            }
            ramp(out, "glyphs", p.glyphs.is_empty());
            ramp(out, "colors", p.colors.is_empty());
        }
        Part::Flash(p) => {
            if p.glyph.is_none() && p.fg.is_none() && p.bg.is_none() && p.light.is_none() {
                out.push("it changes no glyph, fg or bg and sheds no light, so it shows nothing".to_string());
            }
            if let Some(light) = &p.light {
                ramp(out, "light's strength", light.strength.is_empty());
                if let Some(over) = light.strength.iter().find(|s| **s > MAX_GLARE) {
                    out.push(format!("its light's strength is {over} percent, above the {MAX_GLARE} a flash can add"));
                }
                reach(out, "light", light.radius);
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
            if let Some(fg) = p.fg_percent {
                percent(out, "glyph's tint", fg);
            }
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
                ramp(out, "ghost's colors", ghost.colors.is_empty());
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
    /// The named look, when it is one.
    pub fn named(self) -> Option<LookId> {
        match self {
            LookRef::Named(look) => Some(look),
            LookRef::Inline(_) => None,
        }
    }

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

    /// Delve's five looks, written as its spec and mockups play them,
    /// load: the parts are enough to say them.
    #[test]
    fn delves_five_looks_load() {
        let looks = five();
        assert_eq!(looks.len(), 5);
        let lightning = looks.get(looks.expect("lightning"));
        let kinds: Vec<_> = lightning.parts.iter().map(Part::kind).collect();
        assert_eq!(kinds, ["Flash", "Path", "Flash", "Tint", "Spray"]);
        let Part::Flash(origin) = &lightning.parts[0] else { unreachable!() };
        assert_eq!((origin.on, origin.glyph, origin.fg, origin.light.as_ref().map(|l| l.radius)), (On::Origin, None, None, Some(30)), "a light alone");
        let Part::Path(path) = &lightning.parts[1] else { unreachable!() };
        assert_eq!((path.pace, path.glyphs.len(), path.by_age, path.reroll, path.head, path.life, path.flicker), (14, 8, false, 45, None, 460, 35));
        assert_eq!(path.forks.as_ref().map(|f| (f.count, f.length, f.life, f.colors.len())), Some((4, 2, 368, 2)));
        assert_eq!(path.light.map(|l| (l.every, l.radius)), Some((2, 30)));
        assert!(path.head_light.is_none(), "the head has no light of its own");
        let Part::Flash(flash) = &lightning.parts[2] else { unreachable!() };
        assert_eq!((flash.start.at, flash.on, flash.fg, flash.ms), (Moment::Reached, On::Struck, Some(white()), 140));
        let Part::Tint(fade) = &lightning.parts[3] else { unreachable!() };
        assert_eq!(fade.start, Start { at: Moment::Reached, after: 140 }, "then fades from cyan");
        let Part::Spray(sparks) = &lightning.parts[4] else { unreachable!() };
        assert_eq!((sparks.count, sparks.speed, sparks.light.is_some()), (12, (80, 220), true));

        let blinking = looks.get(looks.expect("blinking"));
        let kinds: Vec<_> = blinking.parts.iter().map(Part::kind).collect();
        assert_eq!(kinds, ["Actor", "Actor", "Actor", "Flash", "Flash", "Spray", "Path", "Actor", "Converge", "Flash"]);
        let Part::Actor(leaving) = &blinking.parts[0] else { unreachable!() };
        let ghost = leaving.ghost.as_ref().expect("a ghost where it stood");
        assert_eq!(leaving.hide, Some(Hide::Throughout), "not seen until it lands");
        assert_eq!((ghost.at, ghost.until, ghost.glyphs[0], ghost.glyphs[3], ghost.colors[0]), (On::Origin, 107, Face::Own, Face::Glyph('∙'), Hue::Own));
        let Part::Actor(mote) = &blinking.parts[1] else { unreachable!() };
        assert_eq!(mote.ghost.as_ref().map(|g| (g.from, g.until)), Some((107, 160)), "then a mote until the streak leaves");
        let Part::Actor(left) = &blinking.parts[2] else { unreachable!() };
        assert_eq!(left.ghost.as_ref().map(|g| (g.from, g.until, g.glyphs.len())), Some((160, 580, 14)), "the streak from where it stood");
        assert!(matches!(&blinking.parts[3], Part::Flash(f) if f.start.after == 160 && f.ms == 420 && f.light.as_ref().is_some_and(|l| l.strength == [35, 0])));
        let Part::Path(streak) = &blinking.parts[6] else { unreachable!() };
        assert_eq!((streak.start.after, streak.pace, streak.by_age), (160, 7, true), "the streak waits for the dissolve");
        let Part::Actor(forming) = &blinking.parts[7] else { unreachable!() };
        let formed = forming.ghost.as_ref().expect("a ghost where it lands");
        assert_eq!((forming.hide, formed.from, formed.until, formed.glyphs.len()), (Some(Hide::For(220)), 0, 220, 20));
        assert_eq!(formed.glyphs.iter().filter(|g| **g == Face::Glyph('∙')).count(), 9, "a mote for 45 percent of it");
        let Part::Converge(converge) = &blinking.parts[8] else { unreachable!() };
        assert_eq!((converge.count, converge.ms, converge.on, converge.light.is_some()), (12, 230, On::Stop, true), "drawn in over it");

        let tunneling = looks.get(looks.expect("tunneling"));
        let Part::Steps(steps) = &tunneling.parts[1] else { panic!("tunneling steps over its cells") };
        assert_eq!((steps.start.at, steps.on, steps.delay), (Moment::Arrived, On::Cells, 28), "the walls crack once the bolt arrives");
        let kinds: Vec<_> = steps.parts.iter().map(Part::kind).collect();
        assert_eq!(kinds, ["Ripple", "Tint", "Flash", "Spray"], "the glow and the haze under the flash and the debris");
        assert!(matches!(&steps.parts[0], Part::Ripple(r) if (r.from, r.to, r.ms) == (10, 10, 300)), "the walls beside glow");
        assert!(matches!(&steps.parts[1], Part::Tint(t) if t.ms == 1400));
        assert!(matches!(&steps.parts[3], Part::Spray(s) if s.count == 5 && s.spread == Some(100) && s.speed == (100, 250) && s.gravity > 0));

        let slowness = looks.get(looks.expect("slowness"));
        assert!(matches!(&slowness.parts[0], Part::Path(p) if p.pace == 28 && p.glyphs.len() == 2 && p.head.is_some() && p.life == 300));
        assert!(matches!(&slowness.parts[1], Part::Ripple(r) if (r.count, r.interval, r.from, r.to, r.ms) == (3, 350, 10, 45, 900)));
        assert!(matches!(&slowness.parts[2], Part::Sink(s) if (s.every, s.lasting, s.spread, s.speed, s.life) == (110, 1500, 15, 12, Some(900))));

        let teleport = looks.get(looks.expect("teleport other"));
        let Part::Actor(taken) = &teleport.parts[2] else { unreachable!() };
        let ghost = taken.ghost.as_ref().expect("a ghost where it was struck");
        assert_eq!(taken.hide, Some(Hide::For(460)), "not seen where it was sent until the void pops");
        assert_eq!(
            (ghost.until, ghost.glyphs.as_slice(), ghost.colors.as_slice()),
            (160, [Face::Own].as_slice(), [Hue::Own, Hue::Rgb(Rgb::new(60, 40, 90))].as_slice()),
            "its own glyph, darkening from its own colour as the void opens"
        );
        let Part::Actor(dim) = &teleport.parts[3] else { unreachable!() };
        let dim = dim.ghost.as_ref().expect("dim while it closes");
        assert!(
            matches!(&teleport.parts[1], Part::Void(v) if (v.open, v.close, v.radius, v.hides_at, v.centre_bg) == (160, 300, 26, 50, Some(Rgb::new(0, 0, 0))))
        );
        assert_eq!((dim.from, dim.until), (160, 160 + 300 * 50 / 100), "the ghost ends as the void hides its centre");
        assert!(matches!(&teleport.parts[4], Part::Flash(f) if f.glyph == Some('*') && f.light.is_some()));
        assert!(matches!(&teleport.parts[5], Part::Spray(s) if s.count == 18 && s.speed == (60, 200) && s.start == Start { at: Moment::Arrived, after: 460 }));
    }

    /// A file with five broken looks is refused once, with one line for
    /// each, every line naming the look and the part.
    #[test]
    fn every_problem_in_a_look_file_is_refused_at_once_by_name() {
        let text = r#"[
            (name: "grey", parts: [Spray(on: User, count: 3, speed: (1, 2), life: (1, 2), glyphs: ['*'], colors: [])]),
            (name: "fan", parts: [Spray(on: User, count: 3, spread: 400, speed: (1, 2), life: (1, 2), glyphs: ['*'], colors: [(r: 1, g: 2, b: 3)])]),
            (name: "idle", parts: [Path(pace: 5, glyphs: ['-'], colors: [(r: 1, g: 2, b: 3)], life: 9), Steps(on: Cells, delay: 20, parts: [])]),
            (name: "shrink", parts: [Ripple(on: Origin, count: 2, interval: 9, from: 30, to: 10, ms: 50, bg: (r: 1, g: 2, b: 3), percent: 40)]),
            (name: "blank", parts: [Flash(on: Origin, ms: 60)]),
        ]"#;
        let Err(ContentError::Invalid(lines)) = load(text, &Names::new()) else { panic!("the file is refused") };
        assert_eq!(lines.len(), 5, "{lines:#?}");
        assert!(lines[0].starts_with("grey: part 1 (Spray): ") && lines[0].contains("colors"), "{}", lines[0]);
        assert!(lines[1].starts_with("fan: part 1 (Spray): ") && lines[1].contains("400"), "{}", lines[1]);
        assert!(lines[2].starts_with("idle: part 2 (Steps): ") && lines[2].contains("no parts"), "{}", lines[2]);
        assert!(lines[3].starts_with("shrink: part 1 (Ripple): ") && lines[3].contains("shrink"), "{}", lines[3]);
        assert!(lines[4].starts_with("blank: part 1 (Flash): ") && lines[4].contains("shows nothing"), "{}", lines[4]);
    }

    /// A path's forks are refused past the most a trail can show at once
    /// and past the longest a branch can be, each naming the bound.
    #[test]
    fn forks_past_their_bounds_are_refused() {
        let path = |forks: &str| format!(r#"[(name: "p", parts: [Path(pace: 5, glyphs: ['-'], colors: [(r: 1, g: 2, b: 3)], life: 9, forks: {forks})])]"#);
        let refused = |text: String| match load(&text, &Names::new()) {
            Err(ContentError::Invalid(lines)) => lines,
            other => panic!("refused: {other:?}"),
        };
        let many = refused(path(r#"(count: 17, length: 2, life: 9, colors: [(r: 1, g: 2, b: 3)])"#));
        assert!(many.len() == 1 && many[0].starts_with("p: part 1 (Path): ") && many[0].contains("17") && many[0].contains("16"), "{many:?}");
        let long = refused(path(r#"(count: 4, length: 9, life: 9, colors: [(r: 1, g: 2, b: 3)])"#));
        assert!(long.len() == 1 && long[0].contains("9 cells long") && long[0].contains('8'), "{long:?}");
        assert!(load(&path(r#"(count: 16, length: 8, life: 9, colors: [(r: 1, g: 2, b: 3)])"#), &Names::new()).is_ok(), "the bounds themselves load");
    }

    /// A ring that would grow past what the renderer reads round a look,
    /// and a flash's light past the most it may add, are refused, each
    /// naming its bound; the bounds themselves load.
    #[test]
    fn a_ripple_past_its_reach_and_a_glare_past_its_most_are_refused() {
        let ripple = |to: u32| {
            format!(r#"[(name: "r", parts: [Ripple(on: Origin, count: 1, interval: 0, from: 10, to: {to}, ms: 50, bg: (r: 1, g: 2, b: 3), percent: 40)])]"#)
        };
        let flash = |strength: &str| {
            format!(r#"[(name: "f", parts: [Flash(on: Origin, ms: 60, light: (color: (r: 1, g: 2, b: 3), radius: 10, strength: {strength}))])]"#)
        };
        let refused = |text: String| match load(&text, &Names::new()) {
            Err(ContentError::Invalid(lines)) => lines,
            other => panic!("refused: {other:?}"),
        };
        let far = refused(ripple(71));
        assert!(far.len() == 1 && far[0].starts_with("r: part 1 (Ripple): ") && far[0].contains("71") && far[0].contains("70"), "{far:?}");
        let bright = refused(flash("[100, 201]"));
        assert!(bright.len() == 1 && bright[0].contains("201") && bright[0].contains("200"), "{bright:?}");
        let dark = refused(flash("[]"));
        assert!(dark.len() == 1 && dark[0].contains("empty"), "{dark:?}");
        assert!(load(&ripple(70), &Names::new()).is_ok() && load(&flash("[0, 200]"), &Names::new()).is_ok(), "the bounds themselves load");
    }

    /// A converge drawn in from past the reach is refused, naming its
    /// radius and the most, and one from the reach itself loads.
    #[test]
    fn a_converge_from_past_its_reach_is_refused() {
        let converge = |radius: u32| {
            format!(r#"[(name: "c", parts: [Converge(on: Origin, count: 4, radius: {radius}, ms: 100, glyphs: ['*'], colors: [(r: 1, g: 2, b: 3)])])]"#)
        };
        let far = match load(&converge(81), &Names::new()) {
            Err(ContentError::Invalid(lines)) => lines,
            other => panic!("refused: {other:?}"),
        };
        assert!(far.len() == 1 && far[0].starts_with("c: part 1 (Converge): ") && far[0].contains("81") && far[0].contains("80"), "{far:?}");
        assert!(load(&converge(80), &Names::new()).is_ok(), "the bound itself loads");
    }

    /// A void hides its centre `hides_at` percent through its close.
    #[test]
    fn a_void_hides_its_centre_its_percent_through_its_close() {
        let void = Void {
            start: Start::default(),
            on: On::Stop,
            radius: 26,
            open: 160,
            hold: 40,
            close: 300,
            bg: white(),
            rim: '.',
            rim_color: white(),
            hides_at: 50,
            centre_bg: None,
        };
        assert_eq!(void.hides_ms(), 160 + 40 + 150);
    }

    /// A light of no radius reaches no cell and is refused, wherever a
    /// light is written.
    #[test]
    fn a_light_of_no_radius_is_refused() {
        let text = r#"[
            (name: "trail", parts: [Path(pace: 5, glyphs: ['-'], colors: [(r: 1, g: 2, b: 3)], life: 9, light: (every: 1, color: (r: 1, g: 2, b: 3), radius: 0, strength: 50))]),
            (name: "head", parts: [Path(pace: 5, glyphs: ['-'], colors: [(r: 1, g: 2, b: 3)], life: 9, head_light: (color: (r: 1, g: 2, b: 3), radius: 0, strength: 50))]),
            (name: "flash", parts: [Flash(on: Origin, ms: 60, light: (color: (r: 1, g: 2, b: 3), radius: 0, strength: [50]))]),
        ]"#;
        let Err(ContentError::Invalid(lines)) = load(text, &Names::new()) else { panic!("the file is refused") };
        assert_eq!(lines.len(), 3, "{lines:#?}");
        assert!(lines.iter().all(|l| l.contains("radius of 0")), "{lines:#?}");
        assert!(
            lines[0].starts_with("trail: ") && lines[1].starts_with("head: ") && lines[1].contains("head light") && lines[2].starts_with("flash: "),
            "{lines:#?}"
        );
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
        assert_eq!(phases, [LookPhase::Flight; 5], "an origin flash, the path, and a flash, a fade and sparks as it reaches whoever it strikes");

        let blinking = looks.get(looks.expect("blinking"));
        let Part::Path(streak) = &blinking.parts[6] else { unreachable!() };
        assert_eq!(streak.ends, Some(Start { at: Moment::Arrived, after: 260 }));
        let phases: Vec<_> = (0..blinking.parts.len()).map(|i| blinking.phase_of(i)).collect();
        let flight = LookPhase::Flight;
        let impact = LookPhase::Impact;
        assert_eq!(
            phases,
            [flight, flight, flight, flight, flight, flight, flight, impact, impact, impact],
            "dissolve and streak, then form and converge at the far end"
        );

        let teleport = looks.get(looks.expect("teleport other"));
        assert!((1..teleport.parts.len()).all(|i| teleport.phase_of(i) == LookPhase::Impact), "the creature is gone when its void opens");

        let at_origin_late = LookDef {
            name: "late".into(),
            parts: vec![Part::Tint(Tint {
                start: Start { at: Moment::Arrived, after: 0 },
                on: On::Origin,
                fg: Some(white()),
                bg: None,
                percent: 50,
                fg_percent: None,
                ms: 100,
            })],
        };
        assert_eq!(at_origin_late.phase_of(0), LookPhase::Flight, "the origin is behind the use once it lands");
    }

    /// A look lasts until the last of its parts has ended, a part's end
    /// counted from the moment it waits for along the path it is given.
    #[test]
    fn a_looks_duration_is_the_latest_end_of_its_parts() {
        let looks = five();
        let lightning = looks.get(looks.expect("lightning"));
        // 10 cells at 14 a cell, then 460 for the last cell to fade, as
        // long as the flash and the fade from cyan on a creature struck there.
        assert_eq!(lightning.duration_ms(10, 0), 140 + 460);
        assert_eq!(lightning.duration_ms(10, 0), 140 + 140 + 320);

        let teleport = looks.get(looks.expect("teleport other"));
        // 5 cells at 12, then the sparkles 460 after arriving, at most 520 long.
        assert_eq!(teleport.duration_ms(5, 0), 60 + 460 + 520);

        let tunneling = looks.get(looks.expect("tunneling"));
        // A bolt of 3 cells at 8 arrives at 24, then 6 cells dug, the last
        // stepping 5 × 28 in, its haze 1400 long.
        assert_eq!(tunneling.duration_ms(3, 6), 24 + 5 * 28 + 1400);

        let slowness = looks.get(looks.expect("slowness"));
        // 4 cells at 28, then motes for 1500, the last living its 900
        // before it could fall its 1250, outlasting three rings 350 apart
        // each 900 long, done at 1600.
        assert_eq!(slowness.duration_ms(4, 0), 112 + 1500 + 900);

        let blinking = looks.get(looks.expect("blinking"));
        // The streak waits 160 for the dissolve and crosses 5 cells at 7,
        // and is gone 260 after it arrives, as the landing's light is.
        assert_eq!(blinking.duration_ms(5, 0), 160 + 35 + 260);
        // Across 16 the streak's first cells would outlive that, and are
        // cut to it too.
        assert_eq!(blinking.duration_ms(16, 0), 160 + 16 * 7 + 260);
    }

    /// A phase plays until the last of its own parts ends: the flight
    /// counted from the look's start, the impact from when the head
    /// arrived, which is when the use lands and the impact is cued.
    #[test]
    fn a_phase_lasts_until_the_last_of_its_own_parts_ends() {
        let looks = five();
        let blinking = looks.get(looks.expect("blinking"));
        // The streak waits 160, crosses 5 cells at 7 and is gone 260 after
        // it arrives; at the far end, the landing's light ends then too, as
        // its mockup holds it.
        assert_eq!(blinking.phase_ms(LookPhase::Flight, 5, 0), 160 + 35 + 260);
        assert_eq!(blinking.phase_ms(LookPhase::Impact, 5, 0), 260, "counted from the arrival");
        assert_eq!(blinking.phase_ms(LookPhase::Whole, 5, 0), blinking.duration_ms(5, 0));
        // The use lands as the motes arrive, after the 160 wait and 5 cells
        // at 7, and its landing plays then, the streak fading beside it.
        assert_eq!(blinking.hold_ms(LookPhase::Flight, 5, 0), 160 + 35, "held until the head arrives, not until its trail fades");
        assert_eq!(blinking.hold_ms(LookPhase::Impact, 5, 0), 260);
        assert!(blinking.plays_in(LookPhase::Flight) && blinking.plays_in(LookPhase::Impact) && blinking.plays_in(LookPhase::Whole));

        let lightning = looks.get(looks.expect("lightning"));
        assert!(!lightning.plays_in(LookPhase::Impact), "all of it plays with the path");
        assert_eq!(lightning.phase_ms(LookPhase::Impact, 10, 0), 0);
        assert_eq!(lightning.hold_ms(LookPhase::Flight, 10, 0), 140, "its damage lands as its path arrives");

        let flash = LookDef {
            name: "flash".into(),
            parts: vec![Part::Tint(Tint { start: Start::default(), on: On::Origin, fg: Some(white()), bg: None, percent: 50, fg_percent: None, ms: 100 })],
        };
        assert_eq!(flash.hold_ms(LookPhase::Flight, 0, 0), 100, "with no path, the flight holds until its parts end");
    }

    /// A part of a run of steps cut by its `ends` is counted to its cut,
    /// as it is drawn, each step's cut that long after its step comes;
    /// and one cut at a moment of the head is refused, since inside a step
    /// every moment is the step's.
    #[test]
    fn a_steps_part_cut_by_its_ends_is_counted_to_its_cut() {
        let steps = |ends: &str| {
            format!(
                r#"[(name: "s", parts: [Path(pace: 10, glyphs: ['-'], colors: [(r: 1, g: 2, b: 3)], life: 20),
                    Steps(start: (at: Arrived), on: Cells, delay: 30, parts: [Flash(on: Cells, glyph: '*', ms: 500, ends: {ends})])])]"#
            )
        };
        let looks = load(&steps("(after: 100)"), &Names::new()).expect("a cut step loads");
        let look = looks.get(looks.expect("s"));
        // 2 cells at 10, then the third of 3 steps 2 × 30 in, its flash cut 100 after it.
        assert_eq!(look.duration_ms(2, 3), 20 + 60 + 100);
        assert_eq!(look.phase_ms(LookPhase::Impact, 2, 3), 60 + 100);
        let Err(ContentError::Invalid(lines)) = load(&steps("(at: Arrived, after: 100)"), &Names::new()) else {
            panic!("a cut at the head's moment is refused")
        };
        assert!(lines.len() == 1 && lines[0].starts_with("s: part 2 (Steps): sub-part 1 (Flash): ") && lines[0].contains("ends"), "{lines:?}");
    }

    /// A path drawn behind its head never shows the cell it stops on, so
    /// it is over once the cell before has lived its life.
    #[test]
    fn a_path_drawn_behind_its_head_ends_as_the_cell_before_its_last_fades() {
        let looks = five();
        let teleport = looks.get(looks.expect("teleport other"));
        // 10 cells at 12: the ninth left at 120, fading over 280.
        assert_eq!(teleport.phase_ms(LookPhase::Flight, 10, 0), 9 * 12 + 280);
        let lightning = looks.get(looks.expect("lightning"));
        assert_eq!(lightning.phase_ms(LookPhase::Flight, 10, 0), 10 * 14 + 460, "and one drawn on its head fades from its last");
    }
}
