//! Tile identity and semantics, kept apart.
//!
//! A [`TileId`] is two bytes of identity. Everything the engine needs to know
//! about a tile is a [`TileProps`] record in a [`TileRegistry`] the game
//! fills at startup, usually from RON. Lookup is one array index. The
//! engine ships a [`TileRegistry::standard`] set so a game gets walls,
//! floors and doors for free; a game that wants vacuum, force fields or
//! lava registers them and they are first-class from the first frame.
//!
//! A tile carries its own look, a [`TileLook`] of plain data: a glyph, or
//! several a cell picks among by where it is, and its colours. Keeping it
//! on the record means a tile is defined in one
//! place, a line of a file or a builder in code, and read once; the map's
//! hot tables never hold it, and a renderer turns it into colour. The
//! light a tile sheds is a [`Glow`] on the record too, which the Bevy
//! layer's lighting hangs on every cell of the kind.
//!
//! A tiles file is a list of [`TileProps`], one a line, the look's fields
//! written beside the rest: `(tile: "roots", walkable: true, opaque: true,
//! glyph: '+', fg: (0.55, 0.74, 0.45))`, or `glyph: ['"', '"', ',']` for a
//! tile drawn in several. A tile may have a second look, its
//! [`warning`](TileProps::warning), shown from the turns a rhythm it runs on warns through its on phase.
//!
//! A tile on the surface may change into another: under a body, its
//! [`trample`](TileProps::trample), and by chance each whole turn, its
//! [`becomes`](TileProps::becomes). The tile says what it becomes; when,
//! and what stands there, is the Bevy layer's to judge. A door may shut by
//! itself, its [`shuts`](TileProps::shuts), which the Bevy layer's doors
//! judge the same way.

use std::collections::BTreeMap;

use atglyph_core::Point;
use atglyph_core::seed::position_hash;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::light::Glow;

/// A dense index into a [`TileRegistry`].
///
/// Two bytes rather than four because a large world stores millions of
/// these; 65,535 tile kinds is plenty.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default, Serialize, Deserialize)]
pub struct TileId(pub u16);

impl TileId {
    /// The raw index, for indexing a parallel table.
    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

/// The normal movement cost, in the same hundredths the turn clock uses.
pub const NORMAL_MOVE_COST: u16 = 100;

/// The rank of a tile that does not say: see [`TileProps::rank`].
pub const DEFAULT_RANK: u8 = 100;

/// What a [`Becomes::chance`] is out of: ten thousand, a whole turn, as
/// fine as a rare change wants.
pub const CHANCE_IN: u16 = 10_000;

/// What a body finds underfoot on a tile: ground, or one of the liquids
/// that take it.
///
/// A liquid is never walkable, so everything that asks where someone can
/// stand keeps out of it by asking that alone, and never hides what is
/// beyond it, so sight, a shot and a sound all cross it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Footing {
    /// Ground, walkable or not by the tile's own say.
    #[default]
    Ground,
    /// Deep enough to swim, by a body that can.
    Deep,
    /// Nothing there: a body on it falls.
    Drop,
    /// Molten: no body steps onto it.
    Molten,
}

impl Footing {
    /// Whether this is one of the liquids rather than ground.
    pub const fn is_liquid(self) -> bool {
        !matches!(self, Footing::Ground)
    }
}

/// What the engine needs to know about a kind of tile.
///
/// The distinction between `walkable` and `passable` is load-bearing for
/// connectivity: a closed door is not walkable this turn but is passable in
/// the sense that a corridor through it still connects two rooms.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "TileLine", into = "TileLine")]
pub struct TileProps {
    /// The name content files refer to it by.
    pub name: String,
    /// Whether an actor can stand on it right now.
    pub walkable: bool,
    /// Whether a route may go through it eventually (doors, shallow water).
    /// Defaults to `walkable` when omitted.
    pub passable: Option<bool>,
    /// Whether it blocks line of sight.
    pub opaque: bool,
    /// Whether it stops projectiles and thrown things.
    pub blocks_projectiles: bool,
    /// Whether an actor standing on it is harder to notice: cover.
    pub cover: bool,
    /// Whether it lies on the ground, in a [`SurfaceLayer`](crate::SurfaceLayer),
    /// rather than being a cell's own tile.
    ///
    /// Said by the tile because the two kinds differ in what they may do:
    /// only what lies on the ground can burn away to nothing, there being a
    /// ground left under it, and it cannot open or close.
    pub surface: bool,
    /// How strongly it holds its cell, lower being stronger, [`DEFAULT_RANK`]
    /// when it does not say.
    ///
    /// A tile [`on_surface`](Self::on_surface) holds the surface against
    /// what is laid over it, and only by a rule that lays by rank: a tile
    /// laid over one of equal or weaker rank replaces it, over a stronger
    /// one does not. A cell is drawn as the stronger of its own tile and what
    /// lies on it, a tie going to what lies there
    /// ([`TileStack::drawn`](crate::TileStack::drawn)), so a cell's own tile
    /// shows through what lies on it only when its rank is the stronger.
    /// Tiles that set no rank tie, and what lies on the ground is drawn;
    /// but a tile laid on the ground with a rank above [`DEFAULT_RANK`],
    /// weaker than the default, is never drawn on a ground that sets none.
    /// Laying never asks the ground: anything may be laid on any ground,
    /// and what a stronger ground hides is still there.
    pub rank: u8,
    /// What a body finds underfoot: ground, unless it is one of the liquids.
    pub footing: Footing,
    /// Whether it puts out whoever is burning on it, and nothing catches
    /// fire there: water, deep or shallow.
    pub douses: bool,
    /// Cost to enter, in hundredths of a normal step. `0` is treated as normal.
    pub move_cost: u16,
    /// The tile this becomes when it is opened, by name: a closed door names
    /// its open self. Stepping into it opens it, for an actor able to, and a
    /// mind that opens doors paths through it.
    pub opens_to: Option<String>,
    /// The tile this becomes when it is closed, by name: an open door names
    /// its closed self.
    pub closes_to: Option<String>,
    /// Whether it shuts by itself into its [`closes_to`](Self::closes_to)
    /// once the last thing standing or lying in it has left, as Brogue's
    /// open door does. Only on a tile that closes.
    pub shuts: bool,
    /// How it burns, when it does. Nothing burns unless it says so.
    pub burn: Option<Burn>,
    /// The tile this becomes, by name, while a body is on it: tall grass
    /// that a step flattens. Only a tile on the surface, into another.
    pub trample: Option<String>,
    /// The tile this becomes by chance each whole turn, when it does:
    /// flattened grass growing back. Only a tile on the surface, into
    /// another.
    pub becomes: Option<Becomes>,
    /// The light every cell of it sheds by itself: lava, a lit window, a
    /// wall lamp. `None`, as most tiles are, sheds nothing.
    pub light: Option<Glow>,
    /// How it looks in full light. `None` draws as the renderer's
    /// placeholder, and a renderer building its table from the registry
    /// names every tile left without one.
    pub look: Option<TileLook>,
    /// How it looks while it warns of what it is about to do: a vent
    /// brighter before it bursts, and through the burst. When it warns is
    /// a rhythm's to say, a cycle the tile runs on, from its warning turns
    /// through its on phase; the tile says only how it looks then.
    /// `None`, as most tiles are, never warns. Only beside a `look`.
    pub warning: Option<TileLook>,
}

/// How a tile looks in full light: a glyph and its colours, plain data a
/// renderer turns into colour. Colours are `(r, g, b)` in `0..=1`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TileLook {
    /// The character drawn, or the characters a cell picks among by where
    /// it is.
    pub glyph: TileGlyphs,
    /// The glyph's colour.
    pub fg: (f32, f32, f32),
    /// The cell's fill; black when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bg: Option<(f32, f32, f32)>,
    /// How far each cell strays from the authored colour, `(brightness,
    /// hue)` in `0..=1` each; none when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vary: Option<(f32, f32)>,
    /// Brightness drifting over time, `0..=1`, for water and anything else
    /// that should not sit still.
    #[serde(default, skip_serializing_if = "is_still")]
    pub shimmer: f32,
    /// Colour drifting over time, as Brogue's lava and deep water drift:
    /// a range a channel for the glyph and for the fill; none by default.
    #[serde(default, skip_serializing_if = "TileDance::is_still")]
    pub dance: TileDance,
}

/// How a look's colours drift over time, the way Brogue's "dancing"
/// colours do: the glyph's and the fill's each by a range of their own,
/// drawn from values of their own, so the two drift apart.
///
/// Written in a file as `dance: (fg: (r: 0.0, g: 0.04, b: 0.15, all: 0.1),
/// bg: (...))`, either side and any channel left out being nought.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct TileDance {
    /// How the glyph's colour drifts.
    #[serde(default, skip_serializing_if = "DanceRange::is_still")]
    pub fg: DanceRange,
    /// How the fill drifts.
    #[serde(default, skip_serializing_if = "DanceRange::is_still")]
    pub bg: DanceRange,
}

impl TileDance {
    /// No drift on either side.
    pub const STILL: Self = Self { fg: DanceRange::STILL, bg: DanceRange::STILL };

    /// The glyph drifting by `fg` and the fill by `bg`.
    pub const fn new(fg: DanceRange, bg: DanceRange) -> Self {
        Self { fg, bg }
    }

    /// Whether neither side drifts.
    pub fn is_still(&self) -> bool {
        self.fg.is_still() && self.bg.is_still()
    }
}

/// How far one colour may drift, in colour units, `0..=1` each: Brogue's
/// random components, its 0 to 100 read as 0 to 1. A cell's colour is its
/// own plus a drift in `[0, r)` on red, `[0, g)` on green and `[0, b)` on
/// blue, each on its own, plus one drift in `[0, all)` added to all three,
/// a brightening the channels share; added, not multiplied, as Brogue adds
/// them, so a channel with nothing in it can still be lifted.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct DanceRange {
    /// The red channel's own range.
    #[serde(default, skip_serializing_if = "is_still")]
    pub r: f32,
    /// The green channel's own range.
    #[serde(default, skip_serializing_if = "is_still")]
    pub g: f32,
    /// The blue channel's own range.
    #[serde(default, skip_serializing_if = "is_still")]
    pub b: f32,
    /// The range of the one drift added to all three channels.
    #[serde(default, skip_serializing_if = "is_still")]
    pub all: f32,
}

impl DanceRange {
    /// No drift.
    pub const STILL: Self = Self { r: 0.0, g: 0.0, b: 0.0, all: 0.0 };

    /// A drift of up to `r`, `g` and `b` on each channel and `all` on the
    /// three together.
    pub const fn new(r: f32, g: f32, b: f32, all: f32) -> Self {
        Self { r, g, b, all }
    }

    /// Whether this drifts not at all.
    pub fn is_still(&self) -> bool {
        *self == Self::STILL
    }
}

impl TileLook {
    /// `glyph` in `fg` on black, the same in every cell: one character, or
    /// an array of them a cell picks among, as [`TileGlyphs`] says.
    pub fn new(glyph: impl Into<TileGlyphs>, fg: (f32, f32, f32)) -> Self {
        Self { glyph: glyph.into(), fg, bg: None, vary: None, shimmer: 0.0, dance: TileDance::STILL }
    }

    /// Builder: the cell's fill.
    pub const fn on(mut self, bg: (f32, f32, f32)) -> Self {
        self.bg = Some(bg);
        self
    }

    /// Builder: how far each cell strays in brightness and hue.
    pub const fn vary(mut self, brightness: f32, hue: f32) -> Self {
        self.vary = Some((brightness, hue));
        self
    }

    /// Builder: brightness drifting over time.
    pub const fn shimmer(mut self, shimmer: f32) -> Self {
        self.shimmer = shimmer;
        self
    }

    /// Builder: colour drifting over time, the glyph's and the fill's each
    /// by its own range.
    pub const fn dance(mut self, dance: TileDance) -> Self {
        self.dance = dance;
        self
    }
}

/// The glyphs a tile is drawn in: one, or several interchangeable ones each
/// cell picks among, so a meadow reads as grass rather than as one
/// character repeated to the horizon.
///
/// A cell's pick is a hash of its world position, never the time or a
/// draw, so a tile looks the same every frame, in memory as in sight, and
/// does not shimmer as the view scrolls over it; nor does it spend a draw
/// from any stream, since how a tile looks is cosmetic. A glyph listed
/// twice is picked twice as often. Never empty.
///
/// Written in a file as one character, `glyph: '.'`, or a list of them,
/// `glyph: ['"', '"', ',']`, and read back the same way; in code, a `char`
/// or an array of them converts into one.
///
/// ```
/// use atglyph_core::Point;
/// use atglyph_grid::TileGlyphs;
///
/// let grass = TileGlyphs::from(['"', '"', ',']);
/// let here = Point::new(12, 7);
/// assert_eq!(grass.at(here), grass.at(here), "the same cell, the same glyph");
/// assert!(grass.as_slice().contains(&grass.at(here)));
/// assert_eq!(TileGlyphs::from('.').at(here), '.');
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TileGlyphs(Vec<char>);

/// Salt for the pick, so which glyph a cell draws owes nothing to any
/// other hash of its position, a renderer's jitter among them.
const GLYPH_SALT: u64 = 0x6c79_7068_7069_636b;

impl TileGlyphs {
    /// The glyphs of `glyphs`, in order, repeats kept as weight; `None`
    /// when there are none.
    pub fn new(glyphs: impl IntoIterator<Item = char>) -> Option<Self> {
        let glyphs: Vec<char> = glyphs.into_iter().collect();
        (!glyphs.is_empty()).then_some(Self(glyphs))
    }

    /// The glyph drawn where a cell's place does not matter: a key, a
    /// legend, a tile named rather than shown. The only one, for a tile of
    /// one.
    pub fn first(&self) -> char {
        self.0[0]
    }

    /// The glyph the cell at world position `p` draws.
    pub fn at(&self, p: Point) -> char {
        match self.0.as_slice() {
            [one] => *one,
            many => many[(position_hash(GLYPH_SALT, p.x, p.y) % many.len() as u64) as usize],
        }
    }

    /// Every glyph, in the order written and with its repeats: for a check
    /// that each can be drawn, say that the font has it.
    pub fn as_slice(&self) -> &[char] {
        &self.0
    }
}

impl From<char> for TileGlyphs {
    fn from(glyph: char) -> Self {
        Self(vec![glyph])
    }
}

impl<const N: usize> From<[char; N]> for TileGlyphs {
    fn from(glyphs: [char; N]) -> Self {
        // An empty array fails to compile where it is converted, rather than
        // at the first cell drawn.
        const { assert!(N > 0, "a tile is drawn in at least one glyph") };
        Self(glyphs.to_vec())
    }
}

/// A tile of one glyph is that glyph, so a check written against one
/// character reads as it did; a tile of several is no single character.
impl PartialEq<char> for TileGlyphs {
    fn eq(&self, other: &char) -> bool {
        self.0 == [*other]
    }
}

impl Serialize for TileGlyphs {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0.as_slice() {
            [one] => serializer.serialize_char(*one),
            many => many.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for TileGlyphs {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Glyphs;
        impl<'de> serde::de::Visitor<'de> for Glyphs {
            type Value = TileGlyphs;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a glyph, or a list of at least one")
            }

            fn visit_char<E: serde::de::Error>(self, glyph: char) -> Result<TileGlyphs, E> {
                Ok(TileGlyphs::from(glyph))
            }

            // A one-character string, for a format with no characters of its own.
            fn visit_str<E: serde::de::Error>(self, text: &str) -> Result<TileGlyphs, E> {
                let mut chars = text.chars();
                match (chars.next(), chars.next()) {
                    (Some(glyph), None) => Ok(TileGlyphs::from(glyph)),
                    _ => Err(E::invalid_value(serde::de::Unexpected::Str(text), &self)),
                }
            }

            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<TileGlyphs, A::Error> {
                let mut glyphs = Vec::new();
                while let Some(glyph) = seq.next_element::<char>()? {
                    glyphs.push(glyph);
                }
                TileGlyphs::new(glyphs).ok_or_else(|| serde::de::Error::invalid_length(0, &self))
            }
        }
        deserializer.deserialize_any(Glyphs)
    }
}

/// One line of a tiles file: a tile with its look's fields written beside
/// the rest, which is how [`TileProps`] reads and writes itself.
///
/// The full option space: `tile` always; `walkable`, `opaque`,
/// `blocks_projectiles`, `cover`, `surface` and `douses`, false when left out; `passable`, as `walkable`;
/// `footing`, `Ground`; `rank`, `100`, lower holding the surface against what is laid over it and, on a cell's own tile, showing through what lies on it; `move_cost`, normal; `opens_to`, `closes_to`, `burn`,
/// `trample`, a tile's name, `shuts`, false, and only beside `closes_to`, `becomes`, `(chance:, to:)` with `chance` out of 10,000 a whole turn, and `light`, none;
/// and the look, `glyph` and `fg` together or neither, with `bg`, `vary`,
/// `shimmer` and `dance`, `(fg: (r:, g:, b:, all:), bg: (...))`, only beside
/// them, a shimmer and every range of a dance in `0..=1`. `glyph` is one character, `'.'`, or a
/// list of at least one a cell picks among, `['"', '"', ',']`. `warning`,
/// only beside a look, is a look of its own written with the same fields,
/// `(glyph: 'o', fg: (1.0, 1.0, 1.0), bg: (0.3, 0.3, 0.3))`, none when left out.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct TileLine {
    #[serde(alias = "name")]
    tile: String,
    #[serde(default)]
    walkable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    passable: Option<bool>,
    #[serde(default)]
    opaque: bool,
    #[serde(default)]
    blocks_projectiles: bool,
    #[serde(default)]
    cover: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    surface: bool,
    #[serde(default = "default_rank", skip_serializing_if = "is_default_rank")]
    rank: u8,
    #[serde(default, skip_serializing_if = "is_ground")]
    footing: Footing,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    douses: bool,
    #[serde(default = "normal_move_cost")]
    move_cost: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    opens_to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    closes_to: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    shuts: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    burn: Option<Burn>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    trample: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    becomes: Option<Becomes>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    light: Option<Glow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    glyph: Option<TileGlyphs>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fg: Option<(f32, f32, f32)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bg: Option<(f32, f32, f32)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    vary: Option<(f32, f32)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    shimmer: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    dance: Option<TileDance>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    warning: Option<TileLook>,
}

impl TryFrom<TileLine> for TileProps {
    type Error = String;

    fn try_from(line: TileLine) -> Result<Self, String> {
        let look = match (line.glyph, line.fg) {
            (Some(glyph), Some(fg)) => {
                Some(TileLook { glyph, fg, bg: line.bg, vary: line.vary, shimmer: line.shimmer.unwrap_or(0.0), dance: line.dance.unwrap_or_default() })
            }
            (None, None) if line.bg.is_none() && line.vary.is_none() && line.shimmer.is_none() && line.dance.is_none() => None,
            _ => return Err(format!("{}: a look needs a glyph and an fg, both", line.tile)),
        };
        if look.is_none() && line.warning.is_some() {
            return Err(format!("{}: a warning look needs a look of its own", line.tile));
        }
        if let Some(out) = look.as_ref().and_then(out_of_range) {
            return Err(format!("{}: {out}", line.tile));
        }
        if let Some(out) = line.warning.as_ref().and_then(out_of_range) {
            return Err(format!("{}: its warning's {out}", line.tile));
        }
        Ok(Self {
            name: line.tile,
            walkable: line.walkable,
            passable: line.passable,
            opaque: line.opaque,
            blocks_projectiles: line.blocks_projectiles,
            cover: line.cover,
            surface: line.surface,
            rank: line.rank,
            footing: line.footing,
            douses: line.douses,
            move_cost: line.move_cost,
            opens_to: line.opens_to,
            closes_to: line.closes_to,
            shuts: line.shuts,
            burn: line.burn,
            trample: line.trample,
            becomes: line.becomes,
            light: line.light,
            look,
            warning: line.warning,
        })
    }
}

impl From<TileProps> for TileLine {
    fn from(t: TileProps) -> Self {
        let (glyph, fg, bg, vary, shimmer, dance) = match t.look {
            Some(l) => (Some(l.glyph), Some(l.fg), l.bg, l.vary, Some(l.shimmer).filter(|s| *s != 0.0), Some(l.dance).filter(|d| !d.is_still())),
            None => (None, None, None, None, None, None),
        };
        Self {
            tile: t.name,
            walkable: t.walkable,
            passable: t.passable,
            opaque: t.opaque,
            blocks_projectiles: t.blocks_projectiles,
            cover: t.cover,
            surface: t.surface,
            rank: t.rank,
            footing: t.footing,
            douses: t.douses,
            move_cost: t.move_cost,
            opens_to: t.opens_to,
            closes_to: t.closes_to,
            shuts: t.shuts,
            burn: t.burn,
            trample: t.trample,
            becomes: t.becomes,
            light: t.light,
            glyph,
            fg,
            bg,
            vary,
            shimmer,
            dance,
            warning: t.warning,
        }
    }
}

/// What of `look` lies outside `0..=1` where only that means anything: its
/// shimmer, or a range of its dance; `None` when nothing does. A shimmer
/// past 1 would turn a cell's colour negative, and a dance range is a share
/// of the full colour, so neither is a value a file means to write.
fn out_of_range(look: &TileLook) -> Option<String> {
    let outside = |v: f32| !(0.0..=1.0).contains(&v);
    if outside(look.shimmer) {
        return Some(format!("shimmer {} is outside 0..=1", look.shimmer));
    }
    for (side, d) in [("fg", look.dance.fg), ("bg", look.dance.bg)] {
        for (channel, v) in [("r", d.r), ("g", d.g), ("b", d.b), ("all", d.all)] {
            if outside(v) {
                return Some(format!("dance {side}.{channel} {v} is outside 0..=1"));
            }
        }
    }
    None
}

/// Whether a look's shimmer or a dance range sits still, for serde.
fn is_still(drift: &f32) -> bool {
    *drift == 0.0
}

/// What a tile left without a cost costs, for serde.
fn normal_move_cost() -> u16 {
    NORMAL_MOVE_COST
}

/// What a tile left without a rank has, for serde.
fn default_rank() -> u8 {
    DEFAULT_RANK
}

/// Whether a tile's rank is the one left unsaid, for serde.
fn is_default_rank(rank: &u8) -> bool {
    *rank == DEFAULT_RANK
}

/// Whether a tile's footing is the one left unsaid, for serde.
fn is_ground(footing: &Footing) -> bool {
    *footing == Footing::Ground
}

/// How a tile burns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Burn {
    /// Percent chance each turn that it catches from each burning neighbour.
    pub catch_pct: u8,
    /// Turns it burns once alight.
    pub turns: u8,
    /// The tile it leaves once burnt out, by name, on the layer it burnt on;
    /// `None`, written by leaving it out, for a tile on the surface that
    /// burns away to the bare ground under it.
    ///
    /// Never the tile itself: a tile that stayed itself could catch again
    /// from the neighbour it had just lit, and two such tiles would pass one
    /// fire between them forever. Burning uses the fuel up, which is what
    /// makes every fire end, and so a cell's own tile, with nothing under it
    /// to leave, must name what it becomes.
    #[serde(default, skip_serializing_if = "Option::is_none", with = "left_tile")]
    pub leaves: Option<String>,
}

/// How [`Burn::leaves`] is written: a bare name, as it was when every tile
/// had to leave one, so no tiles file changes, whether or not it reads with
/// implicit `Some`.
mod left_tile {
    use serde::{Deserialize, Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(leaves: &Option<String>, to: S) -> Result<S::Ok, S::Error> {
        match leaves {
            Some(name) => to.serialize_str(name),
            None => to.serialize_none(),
        }
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Option<String>, D::Error> {
        String::deserialize(from).map(Some)
    }
}

/// How a tile burns, with the tile it leaves resolved to an id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kindling {
    /// Percent chance each turn that it catches from each burning neighbour.
    pub catch_pct: u8,
    /// Turns it burns once alight, at least one.
    pub turns: u8,
    /// What it leaves on its layer; `None` for a tile on the surface that
    /// burns away.
    pub leaves: Option<TileId>,
}

/// How a tile changes by chance, each whole turn.
///
/// Out of [`CHANCE_IN`] rather than a percent, as Brogue's are, because
/// a change worth having is often rarer than one turn in a hundred: grass
/// regrowing over a few hundred turns is `chance: 100`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Becomes {
    /// The chance in 10,000 each whole turn, `1..=10_000`.
    pub chance: u16,
    /// The tile it becomes, by name, on the surface as it is.
    pub to: String,
}

/// How a tile changes by chance, with the tile it becomes resolved to an
/// id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Becoming {
    /// The chance in 10,000 each whole turn.
    pub chance: u16,
    /// What it becomes.
    pub to: TileId,
}

impl TileProps {
    /// A tile with the given name and every flag off.
    pub fn named(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            walkable: false,
            passable: None,
            opaque: false,
            blocks_projectiles: false,
            cover: false,
            surface: false,
            rank: DEFAULT_RANK,
            footing: Footing::Ground,
            douses: false,
            move_cost: NORMAL_MOVE_COST,
            opens_to: None,
            closes_to: None,
            shuts: false,
            burn: None,
            trample: None,
            becomes: None,
            light: None,
            look: None,
            warning: None,
        }
    }

    /// A walkable, transparent tile.
    pub fn floor(name: impl Into<String>) -> Self {
        Self { walkable: true, ..Self::named(name) }
    }

    /// An impassable, opaque, projectile-stopping tile.
    pub fn wall(name: impl Into<String>) -> Self {
        Self { opaque: true, blocks_projectiles: true, ..Self::named(name) }
    }

    /// Builder: sets `walkable`.
    pub fn walkable(mut self, v: bool) -> Self {
        self.walkable = v;
        self
    }

    /// Builder: sets `passable`.
    pub fn passable(mut self, v: bool) -> Self {
        self.passable = Some(v);
        self
    }

    /// Builder: sets `opaque`.
    pub fn opaque(mut self, v: bool) -> Self {
        self.opaque = v;
        self
    }

    /// Builder: sets `blocks_projectiles`.
    pub fn blocks_projectiles(mut self, v: bool) -> Self {
        self.blocks_projectiles = v;
        self
    }

    /// Builder: sets `cover`.
    pub fn cover(mut self, v: bool) -> Self {
        self.cover = v;
        self
    }

    /// Builder: sets `move_cost`.
    pub fn move_cost(mut self, v: u16) -> Self {
        self.move_cost = v;
        self
    }

    /// Builder: opening this makes it the tile called `name`.
    pub fn opens_to(mut self, name: impl Into<String>) -> Self {
        self.opens_to = Some(name.into());
        self
    }

    /// Builder: closing this makes it the tile called `name`.
    pub fn closes_to(mut self, name: impl Into<String>) -> Self {
        self.closes_to = Some(name.into());
        self
    }

    /// Builder: it shuts by itself once nothing stands or lies in it: see
    /// [`shuts`](Self::shuts).
    pub fn shuts(mut self) -> Self {
        self.shuts = true;
        self
    }

    /// Builder: it catches from each burning neighbour with `catch_pct`
    /// percent a turn, burns `turns` turns, and leaves the tile called
    /// `leaves`.
    pub fn burns(mut self, catch_pct: u8, turns: u8, leaves: impl Into<String>) -> Self {
        self.burn = Some(Burn { catch_pct, turns, leaves: Some(leaves.into()) });
        self
    }

    /// Builder: it catches and burns as [`burns`](Self::burns) does and
    /// leaves nothing, the ground under it bare. Only a tile
    /// [`on_surface`](Self::on_surface) can, a cell's own tile having
    /// nothing under it to leave.
    pub fn burns_away(mut self, catch_pct: u8, turns: u8) -> Self {
        self.burn = Some(Burn { catch_pct, turns, leaves: None });
        self
    }

    /// Builder: a body on it makes it the tile called `name`.
    pub fn tramples_to(mut self, name: impl Into<String>) -> Self {
        self.trample = Some(name.into());
        self
    }

    /// Builder: each whole turn, with `chance` in 10,000, it becomes the
    /// tile called `name`.
    pub fn becomes(mut self, chance: u16, name: impl Into<String>) -> Self {
        self.becomes = Some(Becomes { chance, to: name.into() });
        self
    }

    /// Builder: it lies on the ground, in a
    /// [`SurfaceLayer`](crate::SurfaceLayer), rather than being a cell's own
    /// tile.
    pub fn on_surface(mut self) -> Self {
        self.surface = true;
        self
    }

    /// Builder: how strongly it holds its cell, lower being stronger: see
    /// [`rank`](Self::rank).
    pub fn rank(mut self, rank: u8) -> Self {
        self.rank = rank;
        self
    }

    /// Builder: what a body finds underfoot on it.
    pub fn footing(mut self, footing: Footing) -> Self {
        self.footing = footing;
        self
    }

    /// Builder: it puts out whoever is burning on it, and nothing catches
    /// fire there.
    pub fn douses(mut self) -> Self {
        self.douses = true;
        self
    }

    /// Builder: every cell of it sheds `light`.
    pub fn light(mut self, light: Glow) -> Self {
        self.light = Some(light);
        self
    }

    /// Builder: how it looks in full light.
    pub fn look(mut self, look: TileLook) -> Self {
        self.look = Some(look);
        self
    }

    /// Builder: how it looks while it warns, beside its own
    /// [`look`](Self::look).
    pub fn warning(mut self, look: TileLook) -> Self {
        self.warning = Some(look);
        self
    }

    /// Whether a route may go through it, defaulting to `walkable`.
    pub(crate) fn is_passable(&self) -> bool {
        self.passable.unwrap_or(self.walkable)
    }

    /// The effective entry cost, never zero.
    pub(crate) fn effective_move_cost(&self) -> u32 {
        if self.move_cost == 0 { NORMAL_MOVE_COST as u32 } else { self.move_cost as u32 }
    }
}

/// Every kind of tile a game knows about.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TileRegistry {
    props: Vec<TileProps>,
    by_name: BTreeMap<String, TileId>,
}

/// Why a registration was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegisterError {
    /// A tile with this name already exists.
    Duplicate(String),
    /// The registry is full.
    Full,
}

impl std::fmt::Display for RegisterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RegisterError::Duplicate(n) => write!(f, "tile {n:?} is already registered"),
            RegisterError::Full => write!(f, "tile registry is full"),
        }
    }
}

impl std::error::Error for RegisterError {}

impl TileRegistry {
    /// An empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// The engine's conventional starting set: `void`, `wall`, `floor`,
    /// `door_closed`, `door_open`.
    ///
    /// `void` is id 0 and is what an unwritten cell holds: not walkable,
    /// opaque, so an unfinished map is a solid block rather than an open
    /// field. The two doors open and close into each other.
    pub fn standard() -> Self {
        // Plain greys, so they read as placeholders a game replaces, and
        // doors in a warm brown so a way through stands out.
        let floor_bg = (0.05, 0.05, 0.05);
        let door = (0.70, 0.50, 0.30);
        let mut r = Self::new();
        r.register(TileProps::wall("void").look(TileLook::new(' ', (0.0, 0.0, 0.0)).on((0.0, 0.0, 0.0)))).expect("empty registry");
        r.register(TileProps::wall("wall").look(TileLook::new('#', (0.60, 0.60, 0.60)).on((0.15, 0.15, 0.15)))).expect("fresh name");
        r.register(TileProps::floor("floor").look(TileLook::new('.', (0.45, 0.45, 0.45)).on(floor_bg))).expect("fresh name");
        let shut = TileProps::named("door_closed").passable(true).opaque(true).blocks_projectiles(true).opens_to("door_open");
        r.register(shut.look(TileLook::new('+', door).on(floor_bg))).expect("fresh name");
        r.register(TileProps::floor("door_open").closes_to("door_closed").look(TileLook::new('\'', door).on(floor_bg))).expect("fresh name");
        r
    }

    /// Adds a tile kind. Names must be unique.
    pub fn register(&mut self, props: TileProps) -> Result<TileId, RegisterError> {
        if self.by_name.contains_key(&props.name) {
            return Err(RegisterError::Duplicate(props.name));
        }
        if self.props.len() > u16::MAX as usize {
            return Err(RegisterError::Full);
        }
        let id = TileId(self.props.len() as u16);
        self.by_name.insert(props.name.clone(), id);
        self.props.push(props);
        Ok(id)
    }

    /// Adds every tile in `defs`, stopping at the first error.
    pub fn register_all(&mut self, defs: impl IntoIterator<Item = TileProps>) -> Result<(), RegisterError> {
        for d in defs {
            self.register(d)?;
        }
        Ok(())
    }

    /// The properties of `id`.
    ///
    /// # Panics
    /// Panics if `id` was not issued by this registry.
    pub fn get(&self, id: TileId) -> &TileProps {
        &self.props[id.index()]
    }

    /// The id registered under `name`.
    pub fn id(&self, name: &str) -> Option<TileId> {
        self.by_name.get(name).copied()
    }

    /// The id registered under `name`.
    ///
    /// # Panics
    /// Panics if no such tile exists. For content the game knows it
    /// registered; use [`id`](Self::id) for user input.
    pub fn expect(&self, name: &str) -> TileId {
        self.id(name).unwrap_or_else(|| panic!("no tile named {name:?}"))
    }

    /// Sets the light every cell of `id` sheds, or with `None` takes it
    /// away: for a game that registers its tiles in code and writes their
    /// light in a file beside their looks, read once the names exist.
    ///
    /// # Panics
    /// Panics if `id` was not issued by this registry.
    pub fn set_light(&mut self, id: TileId, light: Option<Glow>) {
        self.props[id.index()].light = light;
    }

    /// Number of kinds registered.
    pub fn len(&self) -> usize {
        self.props.len()
    }

    /// Whether nothing is registered.
    pub fn is_empty(&self) -> bool {
        self.props.is_empty()
    }

    /// Every id in registration order with its properties.
    pub fn iter(&self) -> impl Iterator<Item = (TileId, &TileProps)> {
        self.props.iter().enumerate().map(|(i, p)| (TileId(i as u16), p))
    }

    /// Every way a tile breaks the rules of the two layers, each line
    /// starting with its name: a cell's own tile that burns away to nothing,
    /// with nothing under it to leave; one that burns into a tile of the
    /// other layer, which could not be laid where it burnt; a tile on the
    /// surface that opens or closes, which only a cell's own tile does; one
    /// that shuts by itself with nothing to close into; and
    /// a change by trampling or by chance on or into a cell's own tile, into
    /// the tile itself, or with a chance of none or past [`CHANCE_IN`].
    pub fn layer_problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        for tile in &self.props {
            self.change_problems(tile, &mut problems);
            if tile.surface && (tile.opens_to.is_some() || tile.closes_to.is_some()) {
                problems.push(format!("{}: lies on the surface, where nothing opens or closes", tile.name));
            }
            if tile.shuts && tile.closes_to.is_none() {
                problems.push(format!("{}: shuts by itself, which only a tile that closes can", tile.name));
            }
            if tile.footing.is_liquid() && (tile.is_passable() || tile.opaque || tile.blocks_projectiles || tile.surface) {
                problems.push(format!("{}: a liquid is a cell's own tile that nobody walks, and sight and shots cross it", tile.name));
            }
            let Some(burn) = &tile.burn else { continue };
            match &burn.leaves {
                None if !tile.surface => problems.push(format!("{}: burns away to nothing, which only a tile on the surface can", tile.name)),
                Some(left) if self.id(left).is_some_and(|id| self.get(id).surface != tile.surface) => {
                    problems.push(format!("{}: burn leaves {left:?}, a tile of the other layer", tile.name));
                }
                _ => {}
            }
        }
        problems
    }

    /// Every way `tile`'s changes break the rules of the surface, onto
    /// `problems`: each change is a tile on the surface becoming another,
    /// since a cell's own tile has nothing under it to become and one that
    /// became itself would change nothing for its cost.
    fn change_problems(&self, tile: &TileProps, problems: &mut Vec<String>) {
        let changes = [("tramples to", tile.trample.as_deref()), ("becomes", tile.becomes.as_ref().map(|b| b.to.as_str()))];
        for (verb, to) in changes {
            let Some(to) = to else { continue };
            if !tile.surface {
                problems.push(format!("{}: {verb} {to:?}, which only a tile on the surface can", tile.name));
            }
            if to == tile.name {
                problems.push(format!("{}: {verb} itself, which changes nothing", tile.name));
            } else if self.id(to).is_some_and(|id| !self.get(id).surface) {
                problems.push(format!("{}: {verb} {to:?}, a cell's own tile, which cannot lie on the surface", tile.name));
            }
        }
        if let Some(b) = tile.becomes.as_ref().filter(|b| b.chance == 0 || b.chance > CHANCE_IN) {
            problems.push(format!("{}: becomes {:?} with a chance of {} in {CHANCE_IN}, where it must be 1 to {CHANCE_IN}", tile.name, b.to, b.chance));
        }
    }

    /// The flags every algorithm consults, as parallel tables indexed by id.
    ///
    /// Built once per registry and cached by the callers that sit in hot
    /// loops, so a FOV or a flood never chases a `Vec<TileProps>` pointer.
    ///
    /// # Panics
    /// Panics naming the tile if one opens, closes, burns, tramples or
    /// becomes into a name nobody registered, or breaks a rule of [`layer_problems`](Self::layer_problems).
    /// Names are resolved here rather than at registration so a door may be
    /// registered before the tile it opens into.
    pub fn tables(&self) -> TileTables {
        if let Some(problem) = self.layer_problems().first() {
            panic!("tile {problem}");
        }
        let named = |props: &TileProps, name: &str, verb: &str| {
            self.id(name).unwrap_or_else(|| panic!("tile {:?} {verb} {name:?}, which is not registered", props.name))
        };
        let resolve = |props: &TileProps, into: &Option<String>, verb: &str| into.as_ref().map(|name| named(props, name, verb));
        let kindling = |props: &TileProps| {
            props.burn.as_ref().map(|b| Kindling {
                catch_pct: b.catch_pct.min(100),
                turns: b.turns.max(1),
                leaves: b.leaves.as_ref().map(|name| named(props, name, "burns to")),
            })
        };
        TileTables {
            names: self.props.iter().map(|p| p.name.clone()).collect(),
            walkable: self.props.iter().map(|p| p.walkable).collect(),
            passable: self.props.iter().map(|p| p.is_passable()).collect(),
            opaque: self.props.iter().map(|p| p.opaque).collect(),
            blocks_projectiles: self.props.iter().map(|p| p.blocks_projectiles).collect(),
            cover: self.props.iter().map(|p| p.cover).collect(),
            surface: self.props.iter().map(|p| p.surface).collect(),
            rank: self.props.iter().map(|p| p.rank).collect(),
            footing: self.props.iter().map(|p| p.footing).collect(),
            douses: self.props.iter().map(|p| p.douses).collect(),
            move_cost: self.props.iter().map(|p| p.effective_move_cost()).collect(),
            opens: self.props.iter().map(|p| resolve(p, &p.opens_to, "opens to")).collect(),
            closes: self.props.iter().map(|p| resolve(p, &p.closes_to, "closes to")).collect(),
            shuts: self.props.iter().map(|p| p.shuts).collect(),
            burns: self.props.iter().map(kindling).collect(),
            trample: self.props.iter().map(|p| resolve(p, &p.trample, "tramples to")).collect(),
            becomes: self.props.iter().map(|p| p.becomes.as_ref().map(|b| Becoming { chance: b.chance, to: named(p, &b.to, "becomes") })).collect(),
            lights: self.props.iter().map(|p| p.light).collect(),
        }
    }
}

/// Dense per-id flag tables, see [`TileRegistry::tables`].
#[derive(Debug, Clone, Default)]
pub struct TileTables {
    /// What each tile is called, for whatever describes one to a player.
    pub names: Vec<String>,
    /// Walkable now.
    pub walkable: Vec<bool>,
    /// Passable eventually.
    pub passable: Vec<bool>,
    /// Blocks sight.
    pub opaque: Vec<bool>,
    /// Blocks projectiles.
    pub blocks_projectiles: Vec<bool>,
    /// Cover: an actor standing on it is harder to notice.
    pub cover: Vec<bool>,
    /// Lies on the ground, in a [`SurfaceLayer`](crate::SurfaceLayer).
    pub surface: Vec<bool>,
    /// How strongly each holds its cell, lower being stronger.
    pub rank: Vec<u8>,
    /// What a body finds underfoot.
    pub footing: Vec<Footing>,
    /// Puts out whoever burns on it.
    pub douses: Vec<bool>,
    /// Entry cost in hundredths of a step.
    pub move_cost: Vec<u32>,
    /// What each tile becomes when opened, if it opens.
    pub opens: Vec<Option<TileId>>,
    /// What each tile becomes when closed, if it closes.
    pub closes: Vec<Option<TileId>>,
    /// Shuts by itself into what it closes to, once nothing is in it.
    pub shuts: Vec<bool>,
    /// How each tile burns, if it does.
    pub burns: Vec<Option<Kindling>>,
    /// What each tile becomes under a body, if it is trampled.
    pub trample: Vec<Option<TileId>>,
    /// What each tile becomes by chance, if it changes on its own.
    pub becomes: Vec<Option<Becoming>>,
    /// The light each tile sheds by itself, if it sheds any.
    pub lights: Vec<Option<Glow>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_set_has_void_first_and_sane_flags() {
        let r = TileRegistry::standard();
        assert_eq!(r.expect("void"), TileId(0));
        assert!(!r.get(TileId(0)).walkable);
        assert!(r.get(TileId(0)).opaque);
        assert!(r.get(r.expect("floor")).walkable);
        let door = r.get(r.expect("door_closed"));
        assert!(!door.walkable && door.is_passable() && door.opaque);
        assert_eq!(r.len(), 5);
    }

    #[test]
    fn names_are_unique_and_looked_up() {
        let mut r = TileRegistry::new();
        let lava = r.register(TileProps::floor("lava").move_cost(300)).unwrap();
        assert_eq!(r.id("lava"), Some(lava));
        assert_eq!(r.id("ice"), None);
        assert_eq!(r.register(TileProps::floor("lava")), Err(RegisterError::Duplicate("lava".into())));
        assert_eq!(r.get(lava).effective_move_cost(), 300);
        assert_eq!(TileProps::floor("x").move_cost(0).effective_move_cost(), 100);
    }

    #[test]
    fn a_tile_s_rank_is_a_hundred_unless_it_says_and_reads_back_from_its_line() {
        assert_eq!(TileProps::floor("plain").rank, 100);
        let thread = TileProps::floor("thread").on_surface().rank(19);
        assert_eq!(ron::from_str::<TileProps>(&ron::to_string(&thread).unwrap()).unwrap(), thread);
        assert!(!ron::to_string(&TileProps::floor("plain")).unwrap().contains("rank"));
        let mut r = TileRegistry::new();
        r.register(thread).unwrap();
        r.register(TileProps::floor("plain")).unwrap();
        assert_eq!(r.tables().rank, vec![19, DEFAULT_RANK]);
    }

    #[test]
    fn shuts_on_a_tile_that_closes_to_nothing_is_refused_by_name() {
        let mut r = TileRegistry::standard();
        r.register(TileProps::floor("arch").shuts()).unwrap();
        r.register(TileProps::floor("swing_open").closes_to("door_closed").shuts()).unwrap();
        assert_eq!(r.layer_problems(), ["arch: shuts by itself, which only a tile that closes can"]);
    }

    #[test]
    fn a_tiles_line_writes_shuts_only_when_it_shuts_and_reads_it_back() {
        let swing = TileProps::floor("swing_open").closes_to("door_closed").shuts();
        let written = ron::to_string(&swing).unwrap();
        assert!(written.contains("shuts:true"), "{written}");
        assert_eq!(ron::from_str::<TileProps>(&written).unwrap(), swing);
        let open = ron::to_string(&TileProps::floor("door_open").closes_to("door_closed")).unwrap();
        assert!(!open.contains("shuts"), "a door that stays open says nothing new: {open}");
        let mut r = TileRegistry::standard();
        let swing = r.register(swing).unwrap();
        let tables = r.tables();
        assert!(tables.shuts[swing.index()]);
        assert!(!tables.shuts[r.expect("door_open").index()]);
    }

    #[test]
    fn a_tiles_line_writes_what_it_tramples_to_and_becomes_and_reads_back_the_same() {
        let tall = TileProps::named("tall").on_surface().opaque(true).tramples_to("flat");
        let flat = TileProps::floor("flat").on_surface().becomes(100, "tall");
        for tile in [&tall, &flat] {
            assert_eq!(&ron::from_str::<TileProps>(&ron::to_string(tile).unwrap()).unwrap(), tile);
        }
        assert_eq!(flat.becomes, Some(Becomes { chance: 100, to: "tall".into() }));
        let plain = ron::to_string(&TileProps::floor("plain")).unwrap();
        assert!(!plain.contains("trample") && !plain.contains("becomes"), "a tile that does neither says neither: {plain}");
        let mut r = TileRegistry::new();
        let (tall, flat) = (r.register(tall).unwrap(), r.register(flat).unwrap());
        let tables = r.tables();
        assert_eq!(tables.trample, vec![Some(flat), None]);
        assert_eq!(tables.becomes, vec![None, Some(Becoming { chance: 100, to: tall })]);
    }

    /// A warning look is written with a look's own fields, and a tile
    /// with none says nothing of one.
    #[test]
    fn a_tiles_line_writes_its_warning_look_and_reads_back_the_same() {
        let options = ron::Options::default().with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME);
        let line = r#"(tile: "vent", surface: true, walkable: true, glyph: '^', fg: (0.6, 0.6, 0.6), warning: (glyph: 'o', fg: (1.0, 1.0, 1.0), bg: (0.3, 0.3, 0.3)))"#;
        let vent: TileProps = options.from_str(line).unwrap();
        let warning = TileLook::new('o', (1.0, 1.0, 1.0)).on((0.3, 0.3, 0.3));
        assert_eq!(vent, TileProps::floor("vent").on_surface().look(TileLook::new('^', (0.6, 0.6, 0.6))).warning(warning));
        assert_eq!(ron::from_str::<TileProps>(&ron::to_string(&vent).unwrap()).unwrap(), vent);
        let plain = ron::to_string(&TileProps::floor("plain").look(TileLook::new('.', (0.5, 0.5, 0.5)))).unwrap();
        assert!(!plain.contains("warning"), "a tile with no warning says none: {plain}");
    }

    /// A dance is written beside a look's other fields, a range a side,
    /// and read back the same; a side or a channel left out is nought, and a
    /// look that does not dance says nothing of one.
    #[test]
    fn a_tiles_line_writes_its_dance_and_reads_back_the_same() {
        let options = ron::Options::default().with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME);
        let line = r#"(tile: "lava", walkable: true, glyph: '~', fg: (1.0, 0.5, 0.1), shimmer: 0.2, dance: (fg: (b: 0.15, all: 0.1)))"#;
        let lava: TileProps = options.from_str(line).unwrap();
        let dance = TileDance::new(DanceRange::new(0.0, 0.0, 0.15, 0.1), DanceRange::STILL);
        assert_eq!(lava, TileProps::floor("lava").look(TileLook::new('~', (1.0, 0.5, 0.1)).shimmer(0.2).dance(dance)));
        let written = ron::to_string(&lava).unwrap();
        assert!(written.contains("dance:Some((fg:(b:0.15,all:0.1)))"), "what is nought is left out: {written}");
        assert_eq!(ron::from_str::<TileProps>(&written).unwrap(), lava);
        let plain = ron::to_string(&TileProps::floor("plain").look(TileLook::new('.', (0.5, 0.5, 0.5)))).unwrap();
        assert!(!plain.contains("dance"), "a still look says nothing of a dance: {plain}");
        let err = options.from_str::<TileProps>(r#"(name: "bare", dance: (fg: (r: 0.4)))"#).unwrap_err();
        assert!(err.to_string().contains("bare: a look needs a glyph and an fg, both"), "{err}");
    }

    /// A dance range or a shimmer outside `0..=1` is refused, naming the
    /// tile and what is out, on its look and its warning look alike.
    #[test]
    fn a_dance_or_shimmer_out_of_range_is_refused_by_name() {
        let options = ron::Options::default().with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME);
        let refused = |line: &str, says: &str| {
            let err = options.from_str::<TileProps>(line).unwrap_err().to_string();
            assert!(err.contains(says), "{line}: {err}");
        };
        refused(r#"(tile: "lava", glyph: '~', fg: (1.0, 0.5, 0.1), dance: (bg: (g: 1.5)))"#, "lava: dance bg.g 1.5 is outside 0..=1");
        refused(r#"(tile: "lava", glyph: '~', fg: (1.0, 0.5, 0.1), dance: (fg: (all: -0.1)))"#, "lava: dance fg.all -0.1 is outside 0..=1");
        refused(r#"(tile: "pool", glyph: '~', fg: (0.1, 0.2, 0.6), shimmer: 2.0)"#, "pool: shimmer 2 is outside 0..=1");
        refused(
            r#"(tile: "vent", glyph: '^', fg: (0.6, 0.6, 0.6), warning: (glyph: 'o', fg: (1.0, 1.0, 1.0), dance: (fg: (r: 3.0))))"#,
            "vent: its warning's dance fg.r 3 is outside 0..=1",
        );
        assert!(
            options.from_str::<TileProps>(r#"(tile: "lava", glyph: '~', fg: (1.0, 0.5, 0.1), shimmer: 1.0, dance: (fg: (r: 1.0), bg: (all: 0.0)))"#).is_ok()
        );
    }

    /// A warning is a change of look, so a tile drawn in none has nothing
    /// to change from.
    #[test]
    fn a_warning_look_on_a_tile_with_no_look_of_its_own_is_refused_by_name() {
        let err = ron::from_str::<TileProps>(r#"(name: "bare", warning: Some((glyph: 'o', fg: (1.0, 1.0, 1.0))))"#).unwrap_err();
        assert!(err.to_string().contains("bare: a warning look needs a look of its own"), "{err}");
    }

    #[test]
    fn a_change_on_or_into_a_cell_s_own_tile_or_into_itself_is_refused_by_name() {
        let mut r = TileRegistry::standard();
        r.register(TileProps::floor("lying").on_surface()).unwrap();
        r.register(TileProps::floor("rooted").tramples_to("lying")).unwrap();
        r.register(TileProps::floor("sinking").on_surface().becomes(10, "floor")).unwrap();
        r.register(TileProps::floor("pressed").on_surface().tramples_to("floor")).unwrap();
        r.register(TileProps::floor("still").on_surface().becomes(10, "still")).unwrap();
        let problems = r.layer_problems();
        assert_eq!(problems.len(), 4, "{problems:?}");
        for (problem, name) in problems.iter().zip(["rooted:", "sinking:", "pressed:", "still:"]) {
            assert!(problem.starts_with(name), "{problem}");
        }
    }

    #[test]
    fn a_change_of_no_chance_or_of_more_than_ten_thousand_is_refused_by_name() {
        let mut r = TileRegistry::new();
        r.register(TileProps::floor("bare").on_surface()).unwrap();
        r.register(TileProps::floor("never").on_surface().becomes(0, "bare")).unwrap();
        r.register(TileProps::floor("always").on_surface().becomes(10_000, "bare")).unwrap();
        r.register(TileProps::floor("past").on_surface().becomes(10_001, "bare")).unwrap();
        let problems = r.layer_problems();
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems[0].starts_with("never:") && problems[1].starts_with("past:"), "{problems:?}");
    }

    #[test]
    fn a_tiles_line_writes_its_footing_and_whether_it_douses_and_reads_back_the_same() {
        let deep = TileProps::named("deep").footing(Footing::Deep).douses();
        let text = ron::to_string(&deep).unwrap();
        assert_eq!(ron::from_str::<TileProps>(&text).unwrap(), deep);
        assert_eq!(TileProps::floor("plain").footing, Footing::Ground, "ground unless it says");
        assert!(!TileProps::floor("plain").douses, "and it puts out nothing");
        let plain = ron::to_string(&TileProps::floor("plain")).unwrap();
        assert!(!plain.contains("footing") && !plain.contains("douses"), "and says neither when written: {plain}");
        let tables = {
            let mut r = TileRegistry::new();
            r.register(deep).unwrap();
            r.tables()
        };
        assert_eq!((tables.footing[0], tables.douses[0]), (Footing::Deep, true));
    }

    #[test]
    fn a_liquid_that_could_be_walked_seen_past_or_stopped_at_is_refused_by_name() {
        let mut r = TileRegistry::new();
        r.register(TileProps::floor("wet").footing(Footing::Deep)).unwrap();
        r.register(TileProps::wall("dark").footing(Footing::Drop)).unwrap();
        r.register(TileProps::named("through").passable(true).footing(Footing::Deep)).unwrap();
        r.register(TileProps::named("lying").on_surface().footing(Footing::Molten)).unwrap();
        r.register(TileProps::named("fine").footing(Footing::Molten)).unwrap();
        let problems = r.layer_problems();
        assert_eq!(problems.len(), 4, "{problems:?}");
        for (problem, name) in problems.iter().zip(["wet:", "dark:", "through:", "lying:"]) {
            assert!(problem.starts_with(name), "{problem}");
        }
    }

    #[test]
    fn only_a_liquid_footing_is_a_liquid() {
        assert!(!Footing::Ground.is_liquid());
        assert!(Footing::Deep.is_liquid() && Footing::Drop.is_liquid() && Footing::Molten.is_liquid());
    }

    #[test]
    fn a_tile_on_the_surface_may_burn_away_and_written_out_it_reads_back_the_same() {
        let mut r = TileRegistry::standard();
        let straw = r.register(TileProps::floor("straw").on_surface().burns_away(90, 2)).unwrap();
        let t = r.tables();
        assert!(t.surface[straw.index()] && !t.surface[r.expect("floor").index()]);
        assert_eq!(t.burns[straw.index()], Some(Kindling { catch_pct: 90, turns: 2, leaves: None }));
        let text = ron::to_string(r.get(straw)).unwrap();
        assert!(!text.contains("leaves"), "burning away is written by leaving it out: {text}");
        assert_eq!(&ron::from_str::<TileProps>(&text).unwrap(), r.get(straw));
        let ground = ron::to_string(r.get(r.expect("floor"))).unwrap();
        assert!(!ground.contains("surface"), "and a cell's own tile writes nothing new: {ground}");
    }

    #[test]
    fn the_two_layers_each_keep_to_what_they_can_do() {
        let mut r = TileRegistry::standard();
        r.register(TileProps::floor("ash")).unwrap();
        r.register(TileProps::floor("soot").on_surface()).unwrap();
        r.register(TileProps::floor("turf").burns_away(10, 1)).unwrap();
        r.register(TileProps::floor("straw").on_surface().burns(10, 1, "ash")).unwrap();
        r.register(TileProps::floor("peat").burns(10, 1, "soot")).unwrap();
        r.register(TileProps::floor("flap").on_surface().opens_to("ash")).unwrap();
        assert_eq!(
            r.layer_problems(),
            [
                "turf: burns away to nothing, which only a tile on the surface can",
                "straw: burn leaves \"ash\", a tile of the other layer",
                "peat: burn leaves \"soot\", a tile of the other layer",
                "flap: lies on the surface, where nothing opens or closes",
            ]
        );
    }

    #[test]
    #[should_panic(expected = "turf: burns away to nothing")]
    fn tables_refuse_a_tile_that_breaks_a_layer_rule() {
        let mut r = TileRegistry::standard();
        r.register(TileProps::floor("turf").burns_away(10, 1)).unwrap();
        let _ = r.tables();
    }

    #[test]
    fn tables_mirror_the_registry() {
        let r = TileRegistry::standard();
        let t = r.tables();
        for (id, props) in r.iter() {
            assert_eq!(t.walkable[id.index()], props.walkable);
            assert_eq!(t.opaque[id.index()], props.opaque);
            assert_eq!(t.passable[id.index()], props.is_passable());
        }
    }

    #[test]
    fn a_door_opens_into_the_tile_it_names_and_closes_back() {
        let r = TileRegistry::standard();
        let t = r.tables();
        let (closed, open) = (r.expect("door_closed"), r.expect("door_open"));
        assert_eq!(t.opens[closed.index()], Some(open));
        assert_eq!(t.closes[open.index()], Some(closed));
        assert_eq!(t.opens[r.expect("wall").index()], None, "a wall opens into nothing");
        let gate: TileProps = ron::from_str(r#"(name: "gate", passable: Some(true), opens_to: Some("gate_open"))"#).unwrap();
        assert_eq!(gate.opens_to.as_deref(), Some("gate_open"));
    }

    #[test]
    fn a_tile_that_burns_leaves_the_tile_it_names() {
        let mut r = TileRegistry::standard();
        let ash = r.register(TileProps::floor("ash")).unwrap();
        let grass = r.register(TileProps::floor("grass").burns(60, 3, "ash")).unwrap();
        let t = r.tables();
        assert_eq!(t.burns[grass.index()], Some(Kindling { catch_pct: 60, turns: 3, leaves: Some(ash) }));
        assert_eq!(t.burns[ash.index()], None, "ash does not burn, so the fire ends");
        let hay: TileProps = ron::from_str(r#"(name: "hay", walkable: true, burn: Some((catch_pct: 90, turns: 2, leaves: "ash")))"#).unwrap();
        assert_eq!(hay.burn.and_then(|b| b.leaves), Some("ash".to_string()));
    }

    #[test]
    #[should_panic(expected = "tile \"thatch\" burns to \"ahs\", which is not registered")]
    fn a_tile_that_burns_into_a_tile_nobody_registered_is_refused_by_name() {
        let mut r = TileRegistry::standard();
        r.register(TileProps::floor("thatch").burns(50, 2, "ahs")).unwrap();
        r.tables();
    }

    #[test]
    #[should_panic(expected = "tile \"hatch\" opens to \"hatch_opne\", which is not registered")]
    fn a_door_into_a_tile_nobody_registered_is_refused_by_name() {
        let mut r = TileRegistry::standard();
        r.register(TileProps::named("hatch").opens_to("hatch_opne")).unwrap();
        r.tables();
    }

    #[test]
    fn props_load_from_ron_with_defaults() {
        let p: TileProps = ron::from_str(r#"(name: "grass", walkable: true)"#).unwrap();
        assert!(p.walkable && !p.opaque && p.is_passable());
        assert_eq!(p.effective_move_cost(), 100);
        let list: Vec<TileProps> = ron::from_str(r#"[(name: "a", walkable: true), (name: "b", opaque: true, move_cost: 250)]"#).unwrap();
        let mut r = TileRegistry::new();
        r.register_all(list).unwrap();
        assert_eq!(r.get(r.expect("b")).effective_move_cost(), 250);
    }

    /// A tile may be cover, and says so in the file that says what it is; the
    /// tables carry it beside the flags, and a tile that says nothing is none.
    #[test]
    fn cover_is_read_from_the_tile_and_defaults_to_none() {
        let list: Vec<TileProps> = ron::from_str(r#"[(name: "bush", walkable: true, cover: true), (name: "grass", walkable: true)]"#).unwrap();
        let mut r = TileRegistry::new();
        r.register_all(list).unwrap();
        assert_eq!(r.tables().cover, [true, false]);
    }

    /// A tile says what light it sheds in the same file that says what it
    /// is, and the tables carry it beside the flags; a tile that says
    /// nothing sheds nothing.
    #[test]
    fn a_tiles_light_reaches_the_tables_and_a_tile_without_one_sheds_none() {
        let list: Vec<TileProps> = ron::from_str(
            r#"[(name: "rock", opaque: true), (name: "lava", walkable: true, light: Some((intensity: 200, radius: 3, color: (r: 255, g: 133, b: 38), flicker: 77)))]"#,
        )
        .unwrap();
        let mut r = TileRegistry::new();
        r.register_all(list).unwrap();
        let lava = Glow::new(200, 3, crate::light::Rgb::new(255, 133, 38)).flickering(77);
        let tables = r.tables();
        assert_eq!(tables.lights[r.expect("lava").index()], Some(lava));
        assert_eq!(tables.lights[r.expect("rock").index()], None);
        r.set_light(r.expect("rock"), Some(Glow::darkness(255, 2)));
        assert_eq!(r.tables().lights[r.expect("rock").index()], Some(Glow::darkness(255, 2)), "and a light set after registering lands too");
    }

    /// A tile of one glyph draws it everywhere and reads and writes as the
    /// one character it always was.
    #[test]
    fn a_tile_of_one_glyph_draws_it_in_every_cell_and_round_trips_as_one_character() {
        let p: TileProps = ron::from_str(r#"(name: "floor", walkable: true, glyph: Some('.'), fg: Some((0.5, 0.5, 0.5)))"#).unwrap();
        let look = p.look.clone().expect("a look");
        assert_eq!(look, TileLook::new('.', (0.5, 0.5, 0.5)));
        assert!(look.glyph == '.', "a single glyph compares as its character");
        assert!((-20..20).all(|x| look.glyph.at(Point::new(x, x * 3 - 7)) == '.'));
        let written = ron::to_string(&p).unwrap();
        assert!(written.contains("glyph:Some('.')"), "written as one character, not a list: {written}");
        assert_eq!(ron::from_str::<TileProps>(&written).unwrap(), p);
    }

    /// A list is picked from by position alone, so the same cell draws the
    /// same glyph however often it is asked, every glyph turns up across a
    /// patch of ground, and one listed twice turns up about twice as often.
    #[test]
    fn a_tile_of_several_glyphs_picks_one_by_position_and_shows_every_one_in_its_weight() {
        let p: TileProps = ron::from_str(r#"(name: "grass", walkable: true, glyph: Some(['"', '"', ',']), fg: Some((0.3, 0.6, 0.2)))"#).unwrap();
        let glyphs = p.look.as_ref().expect("a look").glyph.clone();
        assert_eq!(glyphs.as_slice(), ['"', '"', ','], "in the order written, repeats kept");
        assert_eq!(glyphs.first(), '"');
        assert!(glyphs != '"', "several glyphs are no one character");
        let patch: Vec<Point> = (-16..16).flat_map(|y| (-16..16).map(move |x| Point::new(x, y))).collect();
        assert!(patch.iter().all(|&at| glyphs.at(at) == glyphs.at(at)));
        let (quotes, commas) = (patch.iter().filter(|&&at| glyphs.at(at) == '"').count(), patch.iter().filter(|&&at| glyphs.at(at) == ',').count());
        assert_eq!(quotes + commas, patch.len(), "only listed glyphs are drawn");
        assert!(commas > 0, "every glyph turns up");
        assert!((1.6..2.4).contains(&(quotes as f64 / commas as f64)), "twice listed, about twice as often: {quotes} to {commas}");
        let written = ron::to_string(&p).unwrap();
        assert_eq!(ron::from_str::<TileProps>(&written).unwrap(), p, "and it reads back as written: {written}");
        assert_eq!(TileLook::new(['"', '"', ','], (0.3, 0.6, 0.2)).glyph, glyphs, "in code, an array of them");
    }

    #[test]
    fn a_tile_drawn_in_no_glyph_at_all_is_refused() {
        let err = ron::from_str::<TileProps>(r#"(name: "nothing", glyph: Some([]), fg: Some((1.0, 1.0, 1.0)))"#).unwrap_err();
        assert!(err.to_string().contains("at least one"), "{err}");
        assert_eq!(TileGlyphs::new([]), None);
        assert_eq!(TileGlyphs::new("ab".chars()).map(|g| g.as_slice().to_vec()), Some(vec!['a', 'b']));
    }
}
