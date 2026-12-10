//! The map, drawn from the player's point of view.
//!
//! Visible tiles are drawn lit, remembered tiles in the colours of memory,
//! unknown tiles blank. A tile [revealed](atglyph_bevy::Knowledge::reveal)
//! and not yet seen is drawn in a memory of its own,
//! [`TileAppearance::revealed`], until it is seen. A remembered tile shows
//! the still thing last seen on it, an item, a prop or a way through, faded
//! with it; a creature is never remembered, since where one stood says
//! nothing of where it is. What a tile looks like is the game's business:
//! it fills a [`TileAppearance`] table keyed by [`TileId`], with a glyph or
//! several each cell picks among by its world position, both colours, and
//! how the tile varies from cell to cell; the standard tiles it leaves out
//! are drawn in the engine's plain look. With lighting turned on, a visible
//! tile's glyph and background and whatever stands on it are coloured by
//! the light that lands there; see [`shade`](crate::shade) for how. A game
//! may draw a place brighter or darker cell by cell with a
//! [`CellBrightness`], high ground brighter than low, say, which scales a
//! tile's colours before light and memory touch them, so a cell remembered
//! is as bright as it was seen.
//!
//! Of a cell's ground and what lies on it, the one of stronger
//! [`rank`](atglyph_grid::TileProps::rank) is drawn, a tie going to what
//! lies there ([`TileStack::drawn`](atglyph_grid::TileStack::drawn)): what
//! lies on a ground that outranks it is not drawn at all, seen, remembered
//! or warning, though it is still there.
//!
//! A tile in sight with a [`warning`](atglyph_grid::TileProps::warning)
//! look is drawn in it, under light as any tile is, from the turns the
//! [`TileCycles`] say its cycle warns at that cell through its on phase:
//! the uppermost tile drawn there, what lies on the surface if it shows. The
//! turn asked about is the next, the one about to be spent, so the screen
//! before an on phase always warns, and the look is chosen as the cell is
//! drawn, so it keeps nothing. A remembered tile is drawn in its own look,
//! since memory holds what a tile is rather than the turn it was seen on.
//!
//! Fire and gas are drawn over the tiles they are on, from
//! [`FieldAppearance`]: a flame over every burning cell with embers rising
//! off it, and the ground tinted by the densest gas on it, thick enough to
//! hide behind drawn as a haze that grows heavier the thicker it is. What
//! is drawn is what [`ShownFields`] shows,
//! blended in and stirred, rather than the fields as they stand. Only on
//! tiles in sight; memory holds no smoke.
//!
//! An actor [`Sensed`] beyond sight is drawn where it stands, over
//! whatever its cell draws, its glyph in [`TileAppearance::sensed`]: the
//! player perceives it there without seeing it, so it is drawn by
//! [`PlayerSight::senses`] and never by the question of sight.
//!
//! Who the map drew this frame is kept in [`DrawnActors`], for whatever is
//! drawn over it after, a cursor, to leave them showing. Someone only
//! sensed is not kept, since it is not seen.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::sync::Arc;

use atglyph_bevy::Recalled;
use atglyph_bevy::prelude::*;
use atglyph_core::{GridRect, Point};
use atglyph_grid::{Light, Rgb, TileGlyphs, TileId};
use atglyph_rules::GasId;
use atglyph_rules::cycle::CycleState;
use bevy::color::Mix;
use bevy::prelude::*;

use crate::fields::{ShownFields, Wavefronts, churn, track_fields};
use crate::flare::{Flares, draw_flares};
use crate::shade::{Memory, Shading, Side, Vary, brighten};
use crate::terminal::{Cell, Terminal};

/// How an entity is drawn.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct Glyph {
    /// The character.
    pub ch: char,
    /// Its colour.
    pub fg: Color,
    /// Draw order among entities on one tile; higher wins.
    pub layer: i32,
}

impl Glyph {
    /// A glyph on the default layer.
    pub fn new(ch: char, fg: Color) -> Self {
        Self { ch, fg, layer: 0 }
    }

    /// The same glyph on `layer`.
    pub fn on_layer(mut self, layer: i32) -> Self {
        self.layer = layer;
        self
    }
}

/// How bright the game draws each cell of a map, as a share of its tile's
/// colours: 1 as authored, more brighter and less darker. A tile cannot
/// say it, since the same tile stands in a valley and on a ridge. It is
/// cosmetic, as the rest of shading is, and no rule reads it.
///
/// Absent, every cell is drawn as authored.
#[derive(Resource, Clone)]
pub struct CellBrightness(Arc<dyn Fn(MapId, Point) -> f32 + Send + Sync>);

impl CellBrightness {
    /// The brightness `at` gives the cell `p` of a map. It is asked of
    /// every cell drawn, every frame, so it should be cheap: a lookup, not
    /// a generation.
    pub fn new(at: impl Fn(MapId, Point) -> f32 + Send + Sync + 'static) -> Self {
        Self(Arc::new(at))
    }

    /// How bright the cell `p` of `map` is drawn.
    pub fn at(&self, map: MapId, p: Point) -> f32 {
        (self.0)(map, p)
    }
}

/// `cell` with both its colours scaled by `by`.
fn brighter(cell: Cell, by: f32) -> Cell {
    Cell { fg: brighten(cell.fg, by), bg: brighten(cell.bg, by), ..cell }
}

/// What each tile looks like in full light, indexed by [`TileId`], and
/// how light and memory change it.
///
/// Built from the looks a game's tiles carry by
/// [`from_tiles`](Self::from_tiles). The standard tiles a game gives no
/// look are drawn in the engine's, by [`fill_standard`](Self::fill_standard).
/// A tile whose look names several glyphs draws in each cell the one
/// [`TileGlyphs::at`] picks for its world position, seen or remembered
/// alike; a look [`set`](Self::set) by hand is drawn in its cell's one glyph.
/// A tile's [`warning`](atglyph_grid::TileProps::warning) look is kept
/// beside its own, for the turns a cycle it runs on warns or is on.
#[derive(Resource, Debug, Clone)]
pub struct TileAppearance {
    looks: Vec<Option<Look>>,
    /// Each tile's warning look, by id, beside `looks`.
    warnings: Vec<Option<Look>>,
    /// How a remembered tile is drawn.
    pub memory: Memory,
    /// How a tile [revealed](atglyph_bevy::Knowledge::reveal) and not yet
    /// seen is drawn, and the still thing remembered on it:
    /// [`Memory::REVEALED`] unless the game sets its own.
    pub revealed: Memory,
    /// How an actor [sensed](atglyph_bevy::Sensed) beyond sight is drawn:
    /// its glyph's colour, over whatever its cell draws, recalled by this,
    /// [`Memory::SENSED`] unless the game sets its own.
    pub sensed: Memory,
    /// How light, flicker and jitter become colour.
    pub shading: Shading,
}

/// One tile's entry in the table: its cell in full light, the glyphs a
/// cell picks among, the cell's own glyph first, and how it varies.
#[derive(Debug, Clone)]
pub(crate) struct Look {
    pub(crate) cell: Cell,
    pub(crate) glyphs: TileGlyphs,
    pub(crate) vary: Vary,
    /// It wrote no background, so laid on the surface it shows the ground's.
    pub(crate) clear: bool,
}

impl Look {
    /// `cell` in every cell, varying by `vary`.
    fn plain(cell: Cell, vary: Vary) -> Self {
        Self { cell, glyphs: TileGlyphs::from(cell.glyph), vary, clear: false }
    }

    /// The cell at `p` before any jitter: the glyph picked there, in the
    /// authored colours.
    fn at(&self, p: Point) -> Cell {
        Cell { glyph: self.glyphs.at(p), ..self.cell }
    }
}

/// Sets `table`'s entry for `id`, growing it to hold one.
fn put_in(table: &mut Vec<Option<Look>>, id: TileId, look: Look) {
    let i = id.index();
    if table.len() <= i {
        table.resize(i + 1, None);
    }
    table[i] = Some(look);
}

/// What a tile nobody described is drawn as: a magenta question mark, so
/// the gap is visible rather than blank.
fn missing() -> Look {
    Look::plain(Cell::new('?', Color::srgb(1.0, 0.0, 1.0)), Vary::NONE)
}

impl Default for TileAppearance {
    fn default() -> Self {
        Self::new()
    }
}

impl TileAppearance {
    /// An empty table.
    pub fn new() -> Self {
        Self {
            looks: Vec::new(),
            warnings: Vec::new(),
            memory: Memory::default(),
            revealed: Memory::REVEALED,
            sensed: Memory::SENSED,
            shading: Shading::default(),
        }
    }

    /// Sets the appearance of `id`, the same in every cell.
    pub fn set(&mut self, id: TileId, cell: Cell) {
        self.set_varied(id, cell, Vary::NONE);
    }

    /// Sets the appearance of `id`, varying from cell to cell by `vary`.
    pub fn set_varied(&mut self, id: TileId, cell: Cell, vary: Vary) {
        self.put(id, Look::plain(cell, vary));
    }

    /// Sets the whole entry of `id`, its glyphs with it.
    pub(crate) fn put(&mut self, id: TileId, look: Look) {
        put_in(&mut self.looks, id, look);
    }

    /// Sets the whole warning entry of `id`.
    pub(crate) fn put_warning(&mut self, id: TileId, look: Look) {
        put_in(&mut self.warnings, id, look);
    }

    /// Gives each of [`TileRegistry::standard`](atglyph_grid::TileRegistry::standard)'s
    /// five tiles among `names`, a world's tile names indexed by id, the
    /// engine's standard look, unless the game gave it one.
    ///
    /// So a game built on the standard tiles draws without describing them,
    /// and one that named a tile `wall` and drew it its own way keeps its
    /// way. Matched by name rather than by id, since a game's registry may
    /// hold the standard names anywhere among its own. Any other name keeps
    /// the missing look, which is how a gap shows.
    pub fn fill_standard(&mut self, names: &[String]) {
        for (i, name) in names.iter().enumerate() {
            let has_look = self.looks.get(i).is_some_and(Option::is_some);
            if let (false, Some(look), Ok(raw)) = (has_look, standard_look(name), u16::try_from(i)) {
                self.put(TileId(raw), look);
            }
        }
    }

    /// The authored appearance of `id`, its first glyph for a tile of
    /// several; a magenta question mark for an id the game never
    /// described, so the gap is visible rather than blank.
    pub fn lit(&self, id: TileId) -> Cell {
        self.looks.get(id.index()).and_then(Option::as_ref).map_or_else(|| missing().cell, |look| look.cell)
    }

    /// The authored warning look of `id`, its first glyph for a look of
    /// several; `None` for a tile that never warns.
    pub fn warning(&self, id: TileId) -> Option<Cell> {
        self.warnings.get(id.index()).and_then(Option::as_ref).map(|look| look.cell)
    }

    /// Calls `draw` with the look of `id`, or the missing one.
    fn with_look<T>(&self, id: TileId, draw: impl FnOnce(&Look) -> T) -> T {
        match self.looks.get(id.index()).and_then(Option::as_ref) {
            Some(look) => draw(look),
            None => draw(&missing()),
        }
    }

    /// `id` as seen at `p` at time `t`, before light: its glyph picked for
    /// `p` and its colours jittered there.
    pub(crate) fn seen(&self, id: TileId, p: Point, t: f32) -> Cell {
        self.with_look(id, |look| self.jittered(look, p, t))
    }

    /// `id` as remembered at `p`, faded by `memory`: the glyph and jitter
    /// it was seen with, held still. A shimmer is left out, and a dance is
    /// frozen where it stood at the first moment, so a remembered lake keeps
    /// its grain. Brogue does the same in kind: it stores a remembered cell
    /// with a fresh lift rolled within the range and held, unlit
    /// (`storeColorComponents`); the moment at nought is a lift within the
    /// range too, and the same every time it is drawn.
    pub(crate) fn remembered_with(&self, memory: Memory, id: TileId, p: Point) -> Cell {
        self.with_look(id, |look| {
            let cell = look.at(p);
            let still = Vary { shimmer: 0.0, ..look.vary };
            let fade = |c, side| memory.recall(self.shading.vary(c, still, side, p, 0.0));
            Cell { fg: fade(cell.fg, Side::Fore), bg: fade(cell.bg, Side::Back), ..cell }
        })
    }

    /// `look` as seen at `p` at time `t`, before light: its glyph picked
    /// for `p` and its colours jittered there.
    fn jittered(&self, look: &Look, p: Point, t: f32) -> Cell {
        let cell = look.at(p);
        Cell { fg: self.shading.vary(cell.fg, look.vary, Side::Fore, p, t), bg: self.shading.vary(cell.bg, look.vary, Side::Back, p, t), ..cell }
    }

    /// `drawn`, a look lying on the surface, over `under`, the ground's: on
    /// the ground's background when the look wrote none, `clear`.
    fn laid_on(clear: bool, drawn: Cell, under: Cell) -> Cell {
        let bg = if clear { under.bg } else { drawn.bg };
        Cell { bg, ..drawn }
    }

    /// `ground` with `top` lying on it, as seen at `p` at time `t`.
    pub(crate) fn seen_stacked(&self, ground: TileId, top: Option<TileId>, p: Point, t: f32) -> Cell {
        let under = self.seen(ground, p, t);
        top.map_or(under, |top| Self::laid_on(self.with_look(top, |look| look.clear), self.seen(top, p, t), under))
    }

    /// [`seen_stacked`](Self::seen_stacked) with the uppermost tile, `top`
    /// if anything lies there and else the ground, in its warning look;
    /// `None` when that tile has none.
    pub(crate) fn seen_warning_stacked(&self, ground: TileId, top: Option<TileId>, p: Point, t: f32) -> Option<Cell> {
        let warning = self.warnings.get(top.unwrap_or(ground).index()).and_then(Option::as_ref)?;
        let drawn = self.jittered(warning, p, t);
        Some(if top.is_some() { Self::laid_on(warning.clear, drawn, self.seen(ground, p, t)) } else { drawn })
    }

    /// `ground` with `top` lying on it, as remembered at `p` and faded by
    /// `memory`.
    pub(crate) fn remembered_stacked_with(&self, memory: Memory, ground: TileId, top: Option<TileId>, p: Point) -> Cell {
        let under = self.remembered_with(memory, ground, p);
        top.map_or(under, |top| Self::laid_on(self.with_look(top, |look| look.clear), self.remembered_with(memory, top, p), under))
    }

    /// `ground`, a remembered tile, with `thing` drawn on it in `memory`,
    /// the colours its ground was faded by, the way the tile's own glyph is.
    pub(crate) fn recalled_with(&self, memory: Memory, ground: Cell, thing: Recalled) -> Cell {
        let Rgb { r, g, b } = thing.color;
        Cell { glyph: thing.glyph, fg: memory.recall(Color::srgb_u8(r, g, b)), bg: ground.bg }
    }

    /// `cell` under `light` at `p` at time `t`: both colours coloured by it.
    pub(crate) fn under(&self, cell: Cell, light: Light, p: Point, t: f32) -> Cell {
        Cell { glyph: cell.glyph, fg: self.shading.light(cell.fg, light, p, t), bg: self.shading.light(cell.bg, light, p, t) }
    }
}

/// The engine's look for a tile of [`TileRegistry::standard`](atglyph_grid::TileRegistry::standard),
/// by its name: the look that tile carries.
fn standard_look(name: &str) -> Option<Look> {
    let standard = atglyph_grid::TileRegistry::standard();
    standard.id(name).and_then(|id| standard.get(id).look.as_ref()).map(crate::looks::drawn)
}

/// Gives the standard tiles of a world just come up the standard look
/// where the game gave them none.
///
/// When the world is added rather than every frame, since a run's tiles are
/// fixed once its world stands; after a restart the new world is added
/// again, and a game that set its looks anew in its start keeps them.
pub(crate) fn fill_standard_looks(map: Res<WorldMap>, mut look: ResMut<TileAppearance>) {
    look.fill_standard(&map.tables().names);
}

/// How fire and gas look over the tiles they are on.
///
/// Fire is the engine's, so it has a look of its own a game only recolours;
/// gases are the game's, and each is a tint the game names, grey until it
/// does.
#[derive(Resource, Debug, Clone)]
pub struct FieldAppearance {
    /// A burning cell: the flame's glyph and colour over the embers.
    pub flame: Cell,
    /// The colour a flame flickers toward, and embers rise in.
    pub flare: Color,
    /// The glyphs gas thick enough to hide behind is drawn with, thinnest
    /// first: the thicker the gas, the further along.
    pub haze: Vec<char>,
    /// What rises off a flame now and then into the cell over it.
    pub ember: char,
    gases: Vec<Option<Color>>,
}

impl Default for FieldAppearance {
    fn default() -> Self {
        Self {
            flame: Cell::new('^', Color::srgb(1.0, 0.55, 0.15)).on(Color::srgb(0.4, 0.09, 0.02)),
            flare: Color::srgb(1.0, 0.9, 0.4),
            // No heavier shade: in a terminal font the heavy blocks leave a
            // gap between columns, and a thick cloud drawn in them reads as
            // bars.
            haze: vec!['░', '▒'],
            ember: '\'',
            gases: Vec::new(),
        }
    }
}

impl FieldAppearance {
    /// Tints the ground under `gas` toward `tint`.
    pub fn set_gas(&mut self, gas: GasId, tint: Color) {
        if self.gases.len() <= gas.index() {
            self.gases.resize(gas.index() + 1, None);
        }
        self.gases[gas.index()] = Some(tint);
    }

    /// The tint of `gas`, grey for a gas nobody coloured.
    pub(crate) fn gas(&self, gas: GasId) -> Color {
        self.gases.get(gas.index()).copied().flatten().unwrap_or(Color::srgb(0.62, 0.62, 0.6))
    }

    /// `cell` as `amount` of a gas tinted `tint` over it; `hides` when it is
    /// thick enough to hide what is behind it, and then drawn in the haze
    /// its thickness picks, the heaviest only near full.
    pub(crate) fn under_gas(&self, cell: Cell, tint: Color, amount: u8, hides: bool) -> Cell {
        self.under_gas_lit(cell, tint, amount, hides, |c| c)
    }

    /// [`under_gas`](Self::under_gas) with the cloud's own colours passed
    /// through `lit`. A gas's haze is otherwise drawn at full strength over
    /// a tile already lit, which for a gas that takes the light would light
    /// the very cell it darkens.
    pub(crate) fn under_gas_lit(&self, mut cell: Cell, tint: Color, amount: u8, hides: bool, lit: impl Fn(Color) -> Color) -> Cell {
        let share = f32::from(amount) / 255.0;
        cell.bg = cell.bg.mix(&lit(tint), 0.15 + share * 0.6);
        if hides && !self.haze.is_empty() {
            let step = ((share * share * self.haze.len() as f32) as usize).min(self.haze.len() - 1);
            cell.glyph = self.haze[step];
            cell.fg = lit(tint.mix(&Color::WHITE, 0.3));
        }
        cell
    }

    /// `cell`, over a burning one, at `p` at time `t`: now and then an
    /// ember rising through it, a few cells in a dozen at any moment.
    pub(crate) fn over_flame(&self, mut cell: Cell, p: Point, t: f32) -> Cell {
        if atglyph_core::seed::position_hash((t * 8.0) as u64, p.x, p.y).is_multiple_of(9) {
            cell.glyph = self.ember;
            cell.fg = self.flare;
        }
        cell
    }

    /// A burning cell at `p` at time `t`, flickering cell by cell.
    pub(crate) fn burning(&self, p: Point, t: f32) -> Cell {
        let beat = atglyph_core::seed::position_hash((t * 12.0) as u64, p.x, p.y) % 100;
        Cell { glyph: self.flame.glyph, fg: self.flame.fg.mix(&self.flare, beat as f32 / 160.0), bg: self.flame.bg }
    }
}

/// Where on the terminal the map is drawn, which world tile sits at its
/// top-left, and how many cells across a tile is.
///
/// A tile is one cell unless the view is [`across`](Self::across) more:
/// a terminal's cells are narrow so that text reads well, and a map of
/// square tiles on it wants each tile two cells wide. Everything that
/// draws on the map asks the view where a tile is, so a wide tile is the
/// view's business and nobody else's.
#[derive(Resource, Debug, Clone, Copy)]
pub struct MapView {
    /// The terminal cells the map occupies.
    pub viewport: GridRect,
    /// The world tile drawn at the viewport's top-left.
    pub origin: Point,
    /// How many cells across one tile is drawn. At least one.
    across: i32,
}

impl MapView {
    /// A view filling `viewport`, a cell to a tile.
    pub fn new(viewport: GridRect) -> Self {
        Self { viewport, origin: Point::ZERO, across: 1 }
    }

    /// Draws each tile `cells` cells across: two, for square tiles on
    /// cells half as wide as they are tall.
    pub fn across(mut self, cells: i32) -> Self {
        self.across = cells.max(1);
        self
    }

    /// How many cells across one tile is drawn.
    #[cfg(test)]
    pub(crate) fn tile_width(&self) -> i32 {
        self.across
    }

    /// How many tiles the viewport is wide. Cells left over at its right
    /// edge, too few for a whole tile, show nothing.
    pub(crate) fn tiles_wide(&self) -> i32 {
        self.viewport.width / self.across
    }

    /// Centres the view on `p`.
    pub(crate) fn center_on(&mut self, p: Point) {
        self.origin = Point::new(p.x - self.tiles_wide() / 2, p.y - self.viewport.height / 2);
    }

    /// Pulls the view back inside `bounds`, so it never shows void past
    /// the edge of the map.
    ///
    /// Centring alone is not enough on a map close to the size of the
    /// viewport: standing near an edge puts the map's rim mid-screen and
    /// spends the rest on nothing. A map smaller than the viewport is
    /// centred in it instead, since there is nothing to scroll.
    pub(crate) fn clamp_to(&mut self, bounds: GridRect) {
        let slack = Point::new(bounds.width - self.tiles_wide(), bounds.height - self.viewport.height);
        self.origin.x = if slack.x <= 0 { bounds.x + slack.x / 2 } else { self.origin.x.clamp(bounds.x, bounds.x + slack.x) };
        self.origin.y = if slack.y <= 0 { bounds.y + slack.y / 2 } else { self.origin.y.clamp(bounds.y, bounds.y + slack.y) };
    }

    /// The terminal cell a world tile is drawn at, its first when it is
    /// more than one across, if inside the viewport.
    pub fn to_screen(&self, p: Point) -> Option<Point> {
        let tile = p - self.origin;
        let inside = (0..self.tiles_wide()).contains(&tile.x) && (0..self.viewport.height).contains(&tile.y);
        inside.then(|| Point::new(self.viewport.x + tile.x * self.across, self.viewport.y + tile.y))
    }

    /// The world tile drawn at a terminal cell, if inside the viewport.
    pub(crate) fn to_world(self, s: Point) -> Option<Point> {
        let local = s - self.viewport.origin();
        let tile = Point::new(local.x.div_euclid(self.across), local.y);
        (self.viewport.contains(s) && tile.x < self.tiles_wide()).then(|| tile + self.origin)
    }

    /// Every terminal cell a world tile is drawn in, left to right; none
    /// when it is outside the viewport.
    pub fn cells(&self, p: Point) -> impl Iterator<Item = Point> + use<> {
        let across = self.across;
        self.to_screen(p).into_iter().flat_map(move |first| (0..across).map(move |i| Point::new(first.x + i, first.y)))
    }

    /// Every world tile in the viewport, row by row.
    pub fn tiles(&self) -> impl Iterator<Item = Point> + use<> {
        let (origin, wide, high) = (self.origin, self.tiles_wide(), self.viewport.height);
        (0..high).flat_map(move |y| (0..wide).map(move |x| origin + Point::new(x, y)))
    }

    /// Writes `cell` over the whole of a world tile, as one wide cell of
    /// the terminal: the glyph drawn centred across the tile's cells, and
    /// the same colours in every one.
    pub fn set(&self, terminal: &mut Terminal, p: Point, cell: Cell) {
        if let Some(at) = self.to_screen(p) {
            terminal.set_wide(at.x, at.y, self.across, cell);
        }
    }

    /// Repaints the background of a world tile, every cell of it, leaving
    /// whatever glyph is drawn there: a highlight that marks without
    /// hiding.
    pub fn wash(&self, terminal: &mut Terminal, p: Point, bg: Color) {
        for at in self.cells(p) {
            terminal.set_bg(at.x, at.y, bg);
        }
    }

    /// Writes a glyph and its colour over a world tile, keeping its
    /// colours: what stands on the tile, drawn on it as the tile's own
    /// glyph is, centred across it.
    pub fn put(&self, terminal: &mut Terminal, p: Point, glyph: char, fg: Color) {
        if let Some(at) = self.to_screen(p) {
            terminal.put(at.x, at.y, glyph, fg);
        }
    }

    /// What is drawn for a world tile: its first cell.
    pub fn get(&self, terminal: &Terminal, p: Point) -> Option<Cell> {
        self.to_screen(p).and_then(|at| terminal.get(at.x, at.y))
    }
}

/// Draws the map and the entities on it into the terminal every frame.
///
/// Takes the rectangle it draws in, the way every panel does, so a game
/// has no [`MapView`] of its own to insert and cannot forget one. Needs
/// field of view: without it no tile is ever seen or remembered, so the
/// map would draw as nothing at all.
pub struct MapViewPlugin {
    viewport: GridRect,
    across: i32,
}

impl MapViewPlugin {
    /// The map, drawn in the terminal cells of `viewport`, a cell to a
    /// tile.
    pub fn new(viewport: GridRect) -> Self {
        Self { viewport, across: 1 }
    }

    /// Draws each tile `cells` cells across, and has the terminal draw a
    /// glyph or a picture centred across them: two, for square tiles on
    /// cells half as wide as they are tall.
    pub fn across(mut self, cells: i32) -> Self {
        self.across = cells.max(1);
        self
    }
}

impl Plugin for MapViewPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<TileAppearance>()
            .init_resource::<FieldAppearance>()
            .init_resource::<ShownFields>()
            .init_resource::<Wavefronts>()
            .init_resource::<DrawnActors>()
            .init_resource::<Sliding>()
            .init_resource::<Hiding>()
            .init_resource::<Flares>()
            .insert_resource(MapView::new(self.viewport).across(self.across))
            .add_systems(
                Update,
                (fill_standard_looks.run_if(resource_added::<WorldMap>), follow_player, track_fields, remember_still_things, draw_map, draw_flares)
                    .chain()
                    .in_set(PresentSet::Map),
            )
            // In `Update` rather than in a play-only set, because props are
            // put down while a place is built and `Added` matches for one
            // frame only. After the turns, which put a place's props down
            // the frame it is first entered, and before anything is drawn
            // or remembered, so a prop is never drawn bare for a frame and
            // a place known by heart remembers every prop in it.
            .add_systems(Update, (dress_props, redress_emptied, dress_stairs).after(EngineSet::Turns).before(EngineSet::Present));
    }

    fn finish(&self, app: &mut App) {
        app.depends_on::<CorePlugin>("MapViewPlugin");
        app.depends_on::<FovPlugin>("MapViewPlugin");
    }
}

/// A prop nobody has dressed yet, and which definition to dress it from.
type Undressed<'w, 's> = Query<'w, 's, (Entity, &'static PropKind), (Added<PropKind>, Without<Glyph>)>;

/// A container that has just been emptied, and which definition says what
/// an emptied one looks like.
type JustEmptied<'w, 's> = Query<'w, 's, (Entity, &'static PropKind), Added<Emptied>>;

/// Gives an emptied container the look its definition keeps for one that
/// is done, so a crate already gone through reads as done at a glance.
pub(crate) fn redress_emptied(mut commands: Commands, registries: Option<Res<Registries>>, emptied: JustEmptied) {
    let Some(registries) = registries else { return };
    for (entity, kind) in &emptied {
        let Some(look) = registries.props.get(kind.0).container.as_ref().and_then(|c| c.opened) else { continue };
        commands.entity(entity).insert(Glyph { ch: look.glyph, fg: Color::srgb_u8(look.color.r, look.color.g, look.color.b), layer: look.layer });
    }
}

/// Gives a prop the glyph its definition asks for.
///
/// A prop is described twice, as a tile is: what it is, in `props.ron`,
/// which `atglyph-bevy` reads and which knows nothing of colours on a screen,
/// and how it looks, which is this. The engine spawns a prop with its
/// [`PropKind`] and no glyph, and whoever draws dresses it, so nothing
/// below this crate has to name a `Color`.
///
/// A prop a game dressed itself keeps what it was given: the query asks
/// for those with no glyph, so a game that wants one crate to look
/// different says so and is not overruled.
pub(crate) fn dress_props(mut commands: Commands, registries: Option<Res<Registries>>, bare: Undressed) {
    let Some(registries) = registries else { return };
    for (entity, kind) in &bare {
        let look = registries.props.get(kind.0).look;
        commands.entity(entity).insert(Glyph { ch: look.glyph, fg: Color::srgb_u8(look.color.r, look.color.g, look.color.b), layer: look.layer });
    }
}

/// A stair nobody has drawn yet.
type UndrawnStairs<'w, 's> = Query<'w, 's, (Entity, &'static Stair), (Added<Stair>, Without<Glyph>)>;

/// The layer a stair is drawn on: over the floor and under whatever is
/// dropped on it or stands on it, as a prop is by default.
pub(crate) const STAIR_LAYER: i32 = 1;

/// Gives a stair the engine laid the glyph its look asks for, as
/// [`dress_props`] gives a prop its definition's, so the engine that lays
/// it names no `Color`. A stair a game drew itself keeps what it was
/// given.
pub(crate) fn dress_stairs(mut commands: Commands, bare: UndrawnStairs) {
    for (entity, stair) in &bare {
        let c = stair.look.color;
        commands.entity(entity).insert(Glyph { ch: stair.look.glyph, fg: Color::srgb_u8(c.r, c.g, c.b), layer: STAIR_LAYER });
    }
}

/// What the map draws that stands still: anything but a creature, and
/// nothing nobody has spotted, since a hidden prop is not seen and so
/// cannot be remembered either.
type StillThings<'w, 's> = Query<'w, 's, (&'static Position, &'static Glyph, Option<&'static OnMap>), (Without<Actor>, Without<Hidden>)>;

/// `c` at eight bits a channel, the way [`Knowledge`] keeps a colour.
pub(crate) fn rgb(c: Color) -> Rgb {
    let c = c.to_srgba();
    let channel = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Rgb::new(channel(c.red), channel(c.green), channel(c.blue))
}

/// Remembers the still things the player sees, so that the map draws each
/// where it was seen once its tile is out of sight.
///
/// Part of the map view rather than a plugin of its own: a map that
/// forgets the stairs behind the player is a broken map, not a simpler
/// one. The memory itself is [`Knowledge`]'s, so it is kept per map and
/// saved with the rest of what the player knows.
///
/// Once a frame, just before the map is drawn, rather than once a turn:
/// memory is what the player was shown, and this is the frame shown. Of
/// several things on one tile the one remembered is the one drawn, the
/// highest layer.
pub fn remember_still_things(map: Res<WorldMap>, mut knowledge: ResMut<Knowledge>, player: Query<&Viewshed, With<Player>>, still: StillThings) {
    let Ok(sight) = player.single() else { return };
    let here = map.current();
    let mut top: BTreeMap<Point, (i32, Recalled)> = BTreeMap::new();
    for (pos, glyph, on) in &still {
        if on.map_or(MapId::ZERO, |m| m.0) != here {
            continue;
        }
        let look = (glyph.layer, Recalled { glyph: glyph.ch, color: rgb(glyph.fg) });
        match top.entry(pos.0) {
            Entry::Vacant(v) => {
                v.insert(look);
            }
            Entry::Occupied(mut o) if o.get().0 < glyph.layer => {
                o.insert(look);
            }
            Entry::Occupied(_) => {}
        }
    }
    knowledge.see_still(|p| sight.can_see(p), top.into_iter().map(|(p, (_, look))| (p, look)));
}

/// Keeps the view centred on the player, and inside the map.
pub(crate) fn follow_player(mut view: ResMut<MapView>, map: Res<WorldMap>, player: Query<&Position, With<Player>>) {
    let Ok(pos) = player.single() else { return };
    view.center_on(pos.0);
    if let Some(place) = map.place(map.current()) {
        view.clamp_to(place.bounds());
    }
}

/// Whether to draw light intensity as a digit over every visible tile.
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct LightOverlay(pub bool);

/// How often per second flickering, shimmering and dancing cells are redrawn: fast
/// enough to read as motion, slow enough that a still frame costs nothing.
const ANIMATION_RATE: f32 = 12.0;

/// What a thing on the map is drawn by: where, as what, on which map,
/// whether it is [`Concealed`] in the dark, and whether it is [`Sensed`]
/// beyond sight.
type Drawn = (Entity, &'static Position, &'static Glyph, Option<&'static OnMap>, Has<Concealed>, Has<Actor>, Has<Sensed>);

/// Where an actor shoved or pulled is drawn while it is seen on its way, in
/// place of the cell it stands on: refilled every frame by the particles,
/// and empty when nothing slides.
#[derive(Resource, Debug, Default)]
pub struct Sliding(pub(crate) Vec<(Entity, Point)>);

impl Sliding {
    /// Where `who` is drawn this frame, if it is sliding.
    pub fn at(&self, who: Entity) -> Option<Point> {
        self.0.iter().find(|(e, _)| *e == who).map(|(_, p)| *p)
    }
}

/// The actors a look playing keeps the map from drawing this frame,
/// wherever they stand: refilled every frame by the particles, and empty
/// when no look hides anyone.
#[derive(Resource, Debug, Default)]
pub struct Hiding(pub(crate) Vec<Entity>);

impl Hiding {
    /// Whether `who` is not drawn this frame.
    pub fn hides(&self, who: Entity) -> bool {
        self.0.contains(&who)
    }
}

/// Where the actors are drawn this frame, by what plays over them: one
/// parameter of [`Scene`]'s, so the map's system stays within Bevy's count.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Staging<'w> {
    sliding: Option<Res<'w, Sliding>>,
    hiding: Option<Res<'w, Hiding>>,
}

/// The tiles the map drew someone on this frame: every actor the player
/// sees, the player among them, and none it only senses, refilled by
/// `draw_map`.
///
/// What a mark drawn over the map after it asks so as not to cover
/// anyone, a cursor's ticks above all: a tick standing on the player's
/// own cell, the commonest neighbour of whatever they look at, hides
/// where they are. The map answers it rather than the world, since it
/// is what decided who was shown, by the one question of sight a panel
/// listing them asks too. Anyone, not anything: a tick may stand on a
/// thing lying about or a table as it does on a wall, for a cursor
/// framed on fewer sides in every furnished room would read as no
/// cursor.
#[derive(Resource, Debug, Default)]
pub struct DrawnActors(Vec<Point>);

impl DrawnActors {
    /// Whether the map drew someone on `p` this frame.
    pub fn at(&self, p: Point) -> bool {
        self.0.contains(&p)
    }
}

/// When a tile is drawn in its warning look: the cycles tiles run on, the
/// run's seed their rhythms are hashed from, and the clock. One parameter
/// of [`Scene`]'s, so the map's system stays within Bevy's count.
///
/// Absent, as [`TileCycles`] is without the gas plugin, nothing warns.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Rhythm<'w> {
    cycles: Option<Res<'w, TileCycles>>,
    seed: Option<Res<'w, Seed>>,
    clock: Option<Res<'w, Turns>>,
}

impl Rhythm<'_> {
    /// Whether `tile`, at the cell `p` of `map`, is drawn in its warning
    /// look: when the turn about to be spent, the next whole turn, finds
    /// its cycle warning or on. The look holds from the warning turns
    /// through the on phase, so the screen before an on phase always
    /// warns, and only an off turn is plain.
    fn warns(&self, map: MapId, p: Point, tile: TileId) -> bool {
        let (Some(cycles), Some(seed), Some(clock)) = (&self.cycles, &self.seed, &self.clock) else { return false };
        matches!(cycles.state_at(seed, map, p, tile, u64::from(clock.turn_number()) + 1), Some(CycleState::Warning | CycleState::On))
    }
}

/// What the map is drawn from.
#[derive(bevy::ecs::system::SystemParam)]
pub struct Scene<'w, 's> {
    time: Res<'w, Time>,
    view: Res<'w, MapView>,
    map: Res<'w, WorldMap>,
    look: Res<'w, TileAppearance>,
    knowledge: Res<'w, Knowledge>,
    lighting: Option<Res<'w, Lighting>>,
    overlay: Option<Res<'w, LightOverlay>>,
    player: Query<'w, 's, &'static Viewshed, With<Player>>,
    /// What is drawn on the map. A prop nobody has spotted is not: being
    /// unseen is the whole of what `Hidden` means, and it is one filter
    /// here rather than a second drawing path.
    glyphs: Query<'w, 's, Drawn, Without<Hidden>>,
    /// Which of them the player sees, the question the list of what is in
    /// sight asks too, so the map never draws as seen a thing no panel
    /// names; and which it only senses, drawn in a look of their own.
    sight: PlayerSight<'w, 's>,
    fields: Res<'w, FieldAppearance>,
    shown: Res<'w, ShownFields>,
    registries: Option<Res<'w, Registries>>,
    brightness: Option<Res<'w, CellBrightness>>,
    staging: Staging<'w>,
    rhythm: Rhythm<'w>,
}

/// Paints the viewport: lit where the player sees, dim where remembered.
pub(crate) fn draw_map(mut terminal: ResMut<Terminal>, mut actors: ResMut<DrawnActors>, scene: Scene) {
    let Scene { time, view, map, look, knowledge, lighting, overlay, player, glyphs, sight, fields, shown, registries, brightness, staging, rhythm } = &scene;
    let now = time.elapsed_secs();
    let t = (now * ANIMATION_RATE).floor() / ANIMATION_RATE;
    let viewshed = player.single().ok();
    let lighting = lighting.as_deref();
    let overlay = overlay.as_deref().is_some_and(|o| o.0) && lighting.is_some();
    let sees = |p: Point| viewshed.is_some_and(|v| v.can_see(p));
    let cloud = shown.clouds_in_sight(view.tiles(), now, sees, |p| knowledge.is_explored(p));
    for p in view.tiles() {
        let bright = brightness.as_deref().map_or(1.0, |b| b.at(map.current(), p));
        // What is drawn of the cell's two tiles, decided once for every look
        // below: what lies on the ground is left out under a stronger ground.
        let stack = map.stack(p).map(|s| s.drawn(map.tables()));
        let lying = stack.and_then(|s| s.surface);
        let mut cell = match (stack.map(|s| s.ground), viewshed.is_some_and(|v| v.can_see(p))) {
            (Some(id), true) => {
                let warning = look.seen_warning_stacked(id, lying, p, t).filter(|_| rhythm.warns(map.current(), p, lying.unwrap_or(id)));
                let seen = brighter(warning.unwrap_or_else(|| look.seen_stacked(id, lying, p, t)), bright);
                match lighting {
                    Some(l) => look.under(seen, l.at(p), p, t),
                    None => seen,
                }
            }
            (Some(id), false) if knowledge.is_explored(p) => {
                let memory = if knowledge.is_revealed(p) { look.revealed } else { look.memory };
                let ground = brighter(look.remembered_stacked_with(memory, id, lying, p), bright);
                match knowledge.recalled(p) {
                    Some(thing) => look.recalled_with(memory, ground, thing),
                    None => ground,
                }
            }
            _ => Cell::default(),
        };
        let here = shown.at(p, now);
        if let Some((gas, amount)) = here.gas.filter(|_| cloud.contains(&p)) {
            // Hazed by how thick it shows, not by how it stirs, so the haze
            // does not blink on and off at the edge of a cloud.
            let def = registries.as_deref().map(|r| r.gases.get(gas));
            let hides = def.is_some_and(|d| d.veils(amount));
            let stirred = (f32::from(amount) * (1.0 + 0.45 * churn(p, now))).clamp(1.0, 255.0) as u8;
            cell = match lighting.filter(|_| def.is_some_and(|d| d.darkens.is_some())) {
                Some(l) => fields.under_gas_lit(cell, fields.gas(gas), stirred, hides, |c| look.shading.light(c, l.at(p), p, t)),
                None => fields.under_gas(cell, fields.gas(gas), stirred, hides),
            };
        }
        if sees(p) {
            if here.burning {
                cell = fields.burning(p, t);
            } else if shown.at(p.offset(0, 1), now).burning {
                cell = fields.over_flame(cell, p, t);
            }
        }
        if overlay && viewshed.is_some_and(|v| v.can_see(p)) {
            let level = (lighting.map(|l| l.at(p).intensity).unwrap_or(0) as u32 * 10 / 256) as u8;
            cell.glyph = (b'0' + level) as char;
            cell.fg = Color::WHITE;
        }
        view.set(&mut terminal, p, cell);
    }
    let mut drawn: Vec<(Point, i32)> = Vec::new();
    actors.0.clear();
    for (entity, pos, glyph, on, concealed, actor, sensed) in glyphs {
        // One a look hides is not drawn, wherever it stands.
        if staging.hiding.as_deref().is_some_and(|h| h.hides(entity)) {
            continue;
        }
        // A shoved actor is drawn where it is seen on its way.
        let at = staging.sliding.as_deref().and_then(|s| s.at(entity)).unwrap_or(pos.0);
        let seen = sight.shows(at, on, concealed);
        if !seen && !sight.senses(at, on, concealed, sensed) {
            continue;
        }
        if view.to_screen(at).is_none() {
            continue;
        }
        // Only someone seen is kept as drawn: a cursor's ticks leave what
        // is seen showing, and no cursor stops on what is only sensed.
        if actor && seen {
            actors.0.push(at);
        }
        if let Some(existing) = drawn.iter_mut().find(|(q, _)| *q == at) {
            if existing.1 >= glyph.layer {
                continue;
            }
            existing.1 = glyph.layer;
        } else {
            drawn.push((at, glyph.layer));
        }
        // Lit only when seen: light is what sight sees by, so what is
        // only sensed is drawn in its own look whatever lies on it.
        let fg = if !seen {
            look.sensed.recall(glyph.fg)
        } else {
            match lighting {
                Some(l) => look.shading.light(glyph.fg, l.at(at), at, t),
                None => glyph.fg,
            }
        };
        view.put(&mut terminal, at, glyph.ch, fg);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn standard_names() -> Vec<String> {
        atglyph_grid::TileRegistry::standard().tables().names
    }

    fn id(name: &str) -> TileId {
        atglyph_grid::TileRegistry::standard().expect(name)
    }

    #[test]
    fn a_standard_tile_the_game_gave_no_look_is_drawn_in_the_standard_look() {
        let mut look = TileAppearance::new();
        look.fill_standard(&standard_names());
        assert_eq!(look.lit(id("wall")), Cell::new('#', Color::srgb(0.60, 0.60, 0.60)).on(Color::srgb(0.15, 0.15, 0.15)));
        assert_eq!(look.lit(id("floor")), Cell::new('.', Color::srgb(0.45, 0.45, 0.45)).on(Color::srgb(0.05, 0.05, 0.05)));
        assert_eq!(look.lit(id("door_closed")).glyph, '+');
        assert_eq!(look.lit(id("door_open")).glyph, '\'');
        assert_eq!(look.lit(id("void")), Cell::new(' ', Color::srgb(0.0, 0.0, 0.0)).on(Color::srgb(0.0, 0.0, 0.0)));
    }

    #[test]
    fn a_look_the_game_set_is_never_replaced() {
        let mut look = TileAppearance::new();
        let mine = Cell::new('X', Color::srgb(0.1, 0.9, 0.1));
        look.set(id("wall"), mine);
        look.fill_standard(&standard_names());
        assert_eq!(look.lit(id("wall")), mine, "the game's wall");
        assert_eq!(look.lit(id("floor")).glyph, '.', "beside the standard floor it gave no look");
    }

    #[test]
    fn a_tile_with_another_name_keeps_the_missing_look() {
        let mut tiles = atglyph_grid::TileRegistry::standard();
        let moss = tiles.register(atglyph_grid::TileProps::floor("moss")).unwrap();
        let mut look = TileAppearance::new();
        look.fill_standard(&tiles.tables().names);
        assert_eq!(look.lit(moss), Cell::new('?', Color::srgb(1.0, 0.0, 1.0)), "a tile the engine has no look for still shows the gap");
    }

    #[test]
    fn a_world_coming_up_fills_the_standard_looks_the_game_left() {
        let mut app = App::new();
        app.add_systems(Update, fill_standard_looks.run_if(resource_added::<WorldMap>));
        let mut mine = TileAppearance::new();
        mine.set(id("wall"), Cell::new('X', Color::WHITE));
        app.insert_resource(mine).insert_resource(WorldMap::new(atglyph_grid::TileRegistry::standard().tables()));
        app.update();
        let look = app.world().resource::<TileAppearance>();
        assert_eq!((look.lit(id("wall")).glyph, look.lit(id("floor")).glyph), ('X', '.'));
    }

    /// A stair the engine laid is drawn as its look says, in bytes made a
    /// colour here, and a stair a game drew itself keeps its own glyph.
    #[test]
    fn a_stair_is_drawn_from_its_look_and_one_already_drawn_is_left_alone() {
        let mut app = App::new();
        app.add_systems(Update, dress_stairs);
        let stair = Stair { climb: atglyph_bevy::Climb::Up, look: atglyph_bevy::StairLook::new('<', Rgb::new(235, 219, 158), "stairs up") };
        let bare = app.world_mut().spawn(stair.clone()).id();
        let drawn = app.world_mut().spawn((stair, Glyph { ch: '^', fg: Color::WHITE, layer: 4 })).id();
        app.update();
        assert_eq!(app.world().get::<Glyph>(bare), Some(&Glyph { ch: '<', fg: Color::srgb_u8(235, 219, 158), layer: STAIR_LAYER }));
        assert_eq!(app.world().get::<Glyph>(drawn).map(|g| g.ch), Some('^'));
    }

    /// A prop is described twice, and this is the second half: the engine
    /// spawns it knowing nothing of colours, and the renderer dresses it.
    #[test]
    fn a_prop_is_dressed_from_its_definition_and_one_already_dressed_is_left_alone() {
        let mut app = App::new();
        app.add_systems(Update, dress_props);
        let props =
            atglyph_rules::prop::load(r#"[(name: "supply crate", glyph: '&', color: (r: 190, g: 165, b: 115), layer: 2)]"#, &atglyph_rules::Names::new())
                .expect("the props load");
        let id = props.expect("supply crate");
        let registries = Registries { props, ..Default::default() };
        app.insert_resource(registries);

        let bare = app.world_mut().spawn((Prop, PropKind(id))).id();
        let dressed = app.world_mut().spawn((Prop, PropKind(id), Glyph { ch: '#', fg: Color::WHITE, layer: 9 })).id();
        app.update();

        let glyph = app.world().get::<Glyph>(bare).expect("it was dressed");
        assert_eq!((glyph.ch, glyph.layer), ('&', 2), "the definition's glyph and layer");
        assert_eq!(glyph.fg, Color::srgb_u8(190, 165, 115), "and its colour");
        assert_eq!(app.world().get::<Glyph>(dressed).map(|g| g.ch), Some('#'), "a game that dressed its own is not overruled");
    }

    /// The map as drawn for whoever is the player at `start`, with a wall
    /// two tiles east of it and something standing behind that wall:
    /// the glyphs drawn at the wall, behind it and on the thing.
    fn drawn_for(sight: Viewshed) -> [char; 3] {
        use atglyph_bevy::components::RevealsMap;
        let mut app = atglyph_bevy::testing::headless_app();
        app.add_plugins((FovPlugin, MapViewPlugin::new(GridRect::new(0, 0, 40, 20))));
        app.insert_resource(Terminal::new(40, 20, Vec2::ONE));
        let start = atglyph_bevy::testing::ground(&mut app);
        let tiles = atglyph_grid::TileRegistry::standard();
        let (wall, floor) = (tiles.expect("wall"), tiles.expect("floor"));
        let mut look = TileAppearance::new();
        look.set(wall, Cell::new('#', Color::WHITE));
        look.set(floor, Cell::new('.', Color::WHITE));
        app.insert_resource(look);
        app.world_mut().spawn((Player, Position(start), sight, RevealsMap));
        app.world_mut().spawn((Actor, Position(start.offset(4, 0)), Glyph { ch: 'g', fg: Color::WHITE, layer: 1 }));
        app.world_mut().resource_mut::<NextState<atglyph_bevy::state::EngineState>>().set(atglyph_bevy::state::EngineState::Playing);
        app.update();
        app.update();
        // A wall the height of the sight, so nothing sees round its ends.
        for dy in -9..=9 {
            app.world_mut().resource_mut::<WorldMap>().set_tile(start.offset(2, dy), wall);
        }
        app.update();
        app.update();
        let view = *app.world().resource::<MapView>();
        let terminal = app.world().resource::<Terminal>();
        let at = |dx: i32| {
            let s = view.to_screen(start.offset(dx, 0)).expect("on screen");
            terminal.get(s.x, s.y).expect("a cell").glyph
        };
        [at(2), at(3), at(4)]
    }

    /// An onlooker, a player that sees everywhere, is drawn the whole map:
    /// the same view code, asked by a viewshed no wall stops.
    #[test]
    fn the_map_is_drawn_whole_for_a_player_that_sees_everywhere() {
        assert_eq!(
            drawn_for(Viewshed::new(8)),
            ['#', '.', '.'],
            "an ordinary sight stops at the wall: the ground behind is remembered, and the creature seen standing on it is not"
        );
        assert_eq!(drawn_for(Viewshed::everywhere()), ['#', '.', 'g'], "one that sees everywhere is shown what is behind it");
    }

    /// The same tile stands high and low, so how bright a cell is drawn is
    /// the game's to say: its colours scaled by it, in sight and in memory.
    #[test]
    fn a_cell_is_drawn_as_bright_as_the_game_says_in_sight_and_remembered() {
        let (mut app, start, player) = open_ground();
        let (raised, beside) = (start.offset(2, 0), start.offset(2, 1));
        let red = |c: Cell| c.fg.to_linear().red;
        let (plain, plain_beside) = (drawn_at(&app, raised), drawn_at(&app, beside));
        app.insert_resource(CellBrightness::new(move |_, p| if p == raised { 1.5 } else { 1.0 }));
        app.update();
        assert!((red(drawn_at(&app, raised)) - red(plain) * 1.5).abs() < 1e-5, "half as bright again in sight");
        assert_eq!(drawn_at(&app, beside), plain_beside, "and the cell beside it as authored");
        stand_at(&mut app, player, start.offset(-12, 0));
        let remembered = red(drawn_at(&app, raised));
        app.world_mut().remove_resource::<CellBrightness>();
        app.update();
        assert!((remembered - red(drawn_at(&app, raised)) * 1.5).abs() < 1e-5, "and as bright again remembered");
    }

    /// A player with ordinary sight on open ground, drawn on a terminal,
    /// the way `drawn_for` draws one: the app, where the player started,
    /// and the player.
    fn open_ground() -> (App, Point, Entity) {
        use atglyph_bevy::components::RevealsMap;
        let mut app = atglyph_bevy::testing::headless_app();
        app.add_plugins((FovPlugin, MapViewPlugin::new(GridRect::new(0, 0, 60, 30))));
        app.insert_resource(Terminal::new(60, 30, Vec2::ONE));
        let start = atglyph_bevy::testing::ground(&mut app);
        let tiles = atglyph_grid::TileRegistry::standard();
        let mut look = TileAppearance::new();
        look.set(tiles.expect("wall"), Cell::new('#', Color::WHITE));
        look.set(tiles.expect("floor"), Cell::new('.', Color::srgb(0.5, 0.5, 0.5)));
        app.insert_resource(look);
        let player = app.world_mut().spawn((Actor, Player, Position(start), Viewshed::new(6), RevealsMap)).id();
        app.world_mut().resource_mut::<NextState<atglyph_bevy::state::EngineState>>().set(atglyph_bevy::state::EngineState::Playing);
        app.update();
        app.update();
        (app, start, player)
    }

    /// Stands the player at `at` and lets sight and the map catch up.
    fn stand_at(app: &mut App, player: Entity, at: Point) {
        app.world_mut().get_mut::<Position>(player).expect("a player").0 = at;
        app.world_mut().get_mut::<Viewshed>(player).expect("eyes").dirty = true;
        app.update();
        app.update();
    }

    /// What the map draws at the world tile `p`.
    fn drawn_at(app: &App, p: Point) -> Cell {
        let view = *app.world().resource::<MapView>();
        view.get(app.world().resource::<Terminal>(), p).expect("on screen")
    }

    /// Whether the player sees `p` now.
    fn sees(app: &mut App, p: Point) -> bool {
        app.world_mut().query_filtered::<&Viewshed, With<Player>>().single(app.world()).expect("a player").can_see(p)
    }

    /// The bug a playtest found: the stairs vanished from the map the
    /// moment they left sight, since only tiles were remembered. A thing
    /// seen lying somewhere is drawn there out of sight, in the colours of
    /// memory, so it reads as remembered rather than seen.
    #[test]
    fn a_still_thing_once_seen_is_drawn_where_it_lay_after_it_leaves_sight() {
        let (mut app, start, player) = open_ground();
        let bright = Color::srgb_u8(242, 217, 77);
        let stairs = start.offset(3, 0);
        app.world_mut().spawn((Position(stairs), Glyph::new('>', bright).on_layer(1)));
        app.update();
        assert_eq!(drawn_at(&app, stairs).glyph, '>', "in sight it is drawn");
        stand_at(&mut app, player, start.offset(-12, 0));
        assert!(!sees(&mut app, stairs), "the player has walked out of sight of it");
        let drawn = drawn_at(&app, stairs);
        assert_eq!(drawn.glyph, '>', "and it is still drawn where it was seen");
        let memory = app.world().resource::<TileAppearance>().memory;
        assert_eq!(drawn.fg, memory.recall(bright), "in the colours of memory");
    }

    /// Where a creature stood says nothing of where it is, so one seen and
    /// walked away from leaves the ground it stood on drawn bare.
    #[test]
    fn a_creature_seen_is_never_remembered() {
        let (mut app, start, player) = open_ground();
        let rat = start.offset(3, 0);
        app.world_mut().spawn((Actor, Position(rat), Glyph::new('r', Color::WHITE).on_layer(5)));
        app.update();
        assert_eq!(drawn_at(&app, rat).glyph, 'r');
        stand_at(&mut app, player, start.offset(-12, 0));
        assert_eq!(drawn_at(&app, rat).glyph, '.', "the ground, and nothing on it");
    }

    /// The map keeps who it drew, for whatever is drawn over it after: a
    /// creature in sight, and neither one out of sight nor a thing lying
    /// in sight.
    #[test]
    fn the_map_keeps_the_tiles_it_drew_someone_on_and_only_those() {
        let (mut app, start, _) = open_ground();
        let (rat, far, lying) = (start.offset(3, 0), start.offset(20, 0), start.offset(2, 1));
        app.world_mut().spawn((Actor, Position(rat), Glyph::new('r', Color::WHITE)));
        app.world_mut().spawn((Actor, Position(far), Glyph::new('r', Color::WHITE)));
        app.world_mut().spawn((Position(lying), Glyph::new('!', Color::WHITE)));
        app.update();
        assert_eq!(drawn_at(&app, rat).glyph, 'r', "the rat is drawn");
        let drawn = app.world().resource::<DrawnActors>();
        assert!(drawn.at(rat), "and kept as drawn");
        assert!(!drawn.at(far), "not the one out of sight");
        assert!(!drawn.at(lying), "nor a thing lying about");
    }

    /// An actor [`Sensed`] out of sight is drawn where it stands, its
    /// glyph in the sensed look over whatever the cell draws, and is not
    /// kept as someone the map drew, since a cursor's ticks are for what
    /// is seen.
    #[test]
    fn a_sensed_actor_out_of_sight_is_drawn_in_the_sensed_look() {
        let (mut app, start, _) = open_ground();
        let far = start.offset(12, 0);
        let bright = Color::srgb(0.9, 0.3, 0.2);
        let under = drawn_at(&app, far);
        app.world_mut().spawn((Actor, Sensed, Position(far), Glyph::new('r', bright).on_layer(5)));
        app.update();
        assert!(!sees(&mut app, far), "the player does not see it");
        let sensed = app.world().resource::<TileAppearance>().sensed;
        let drawn = drawn_at(&app, far);
        assert_eq!((drawn.glyph, drawn.fg, drawn.bg), ('r', sensed.recall(bright), under.bg), "drawn in the sensed look, on the cell's own ground");
        assert!(!app.world().resource::<DrawnActors>().at(far), "and not kept as someone seen");
    }

    /// Out of sight and not sensed, an actor is not drawn at all.
    #[test]
    fn an_actor_out_of_sight_and_not_sensed_is_not_drawn() {
        let (mut app, start, _) = open_ground();
        let far = start.offset(12, 0);
        let under = drawn_at(&app, far);
        app.world_mut().spawn((Actor, Position(far), Glyph::new('r', Color::WHITE).on_layer(5)));
        app.update();
        assert_eq!(drawn_at(&app, far), under, "the cell as it was, and nobody on it");
    }

    /// In sight, a [`Sensed`] actor is drawn as anyone seen is, in its own
    /// colour, and kept as drawn.
    #[test]
    fn a_sensed_actor_in_sight_is_drawn_as_seen() {
        let (mut app, start, _) = open_ground();
        let near = start.offset(3, 0);
        let bright = Color::srgb(0.9, 0.3, 0.2);
        app.world_mut().spawn((Actor, Sensed, Position(near), Glyph::new('r', bright).on_layer(5)));
        app.update();
        assert_eq!((drawn_at(&app, near).glyph, drawn_at(&app, near).fg), ('r', bright), "drawn as seen");
        assert!(app.world().resource::<DrawnActors>().at(near), "and kept as drawn");
    }

    /// Memory is what was seen, not what is true: a thing taken away
    /// behind the player's back is drawn until its tile is seen again, and
    /// forgotten from then on; a thing put down out of sight on ground the
    /// player knows is not drawn until it is seen.
    #[test]
    fn what_comes_or_goes_out_of_sight_changes_nothing_until_its_tile_is_seen_again() {
        let (mut app, start, player) = open_ground();
        let (lying, dropped) = (start.offset(3, 0), start.offset(3, 1));
        let thing = app.world_mut().spawn((Position(lying), Glyph::new('!', Color::WHITE).on_layer(2))).id();
        app.update();
        stand_at(&mut app, player, start.offset(-12, 0));
        app.world_mut().despawn(thing);
        app.world_mut().spawn((Position(dropped), Glyph::new('?', Color::WHITE).on_layer(2)));
        app.update();
        assert!(!sees(&mut app, lying) && !sees(&mut app, dropped));
        assert_eq!(drawn_at(&app, lying).glyph, '!', "gone, but not seen to go");
        assert_eq!(drawn_at(&app, dropped).glyph, '.', "put down, but not seen put down");

        stand_at(&mut app, player, start);
        assert_eq!((drawn_at(&app, lying).glyph, drawn_at(&app, dropped).glyph), ('.', '?'), "in sight, what is there");
        stand_at(&mut app, player, start.offset(-12, 0));
        assert_eq!(drawn_at(&app, lying).glyph, '.', "and what went is forgotten once seen gone");
        assert_eq!(drawn_at(&app, dropped).glyph, '?', "and what came is remembered once seen");
    }

    /// Of a prop and a thing lying on it, the one remembered is the one
    /// drawn: the higher layer.
    #[test]
    fn of_two_things_on_a_tile_the_one_drawn_on_top_is_the_one_remembered() {
        let (mut app, start, player) = open_ground();
        let p = start.offset(3, 0);
        app.world_mut().spawn((Position(p), Glyph::new('&', Color::WHITE).on_layer(1)));
        app.world_mut().spawn((Position(p), Glyph::new('/', Color::WHITE).on_layer(2)));
        app.update();
        stand_at(&mut app, player, start.offset(-12, 0));
        assert_eq!(drawn_at(&app, p).glyph, '/');
    }

    /// A hidden prop is not seen, so it is not remembered either; once
    /// spotted it is a prop like any other.
    #[test]
    fn a_hidden_prop_is_remembered_only_once_it_is_spotted() {
        let (mut app, start, player) = open_ground();
        let p = start.offset(3, 0);
        let trap = app.world_mut().spawn((Position(p), Glyph::new('^', Color::WHITE).on_layer(1), Hidden { spot: 0 })).id();
        app.update();
        stand_at(&mut app, player, start.offset(-12, 0));
        assert_eq!(drawn_at(&app, p).glyph, '.', "never seen, so never remembered");

        app.world_mut().entity_mut(trap).remove::<Hidden>();
        stand_at(&mut app, player, start);
        stand_at(&mut app, player, start.offset(-12, 0));
        assert_eq!(drawn_at(&app, p).glyph, '^', "spotted, and remembered");
    }

    /// A tile learned rather than seen, as a game writes in a place the
    /// player knows by heart, remembers what stands on it as it stands,
    /// though the player has never been in sight of it.
    #[test]
    fn a_tile_learned_unseen_remembers_what_stands_on_it() {
        let (mut app, start, _) = open_ground();
        let (far, beside) = (start.offset(15, 0), start.offset(15, 1));
        app.world_mut().spawn((Position(far), Glyph::new('>', Color::WHITE).on_layer(1)));
        app.world_mut().spawn((Position(beside), Glyph::new('&', Color::WHITE).on_layer(1)));
        app.world_mut().resource_mut::<Knowledge>().learn(far);
        app.update();
        assert!(!sees(&mut app, far));
        assert_eq!(drawn_at(&app, far).glyph, '>', "known by heart, and drawn from memory");
        assert!(!app.world().resource::<Knowledge>().is_explored(beside), "and nothing more than was learned");
    }

    /// A tile revealed is known before it is seen, and drawn in a memory of
    /// its own, the still thing the game put on it too, so the player tells
    /// it from a tile once seen; the first sight of it makes it one.
    #[test]
    fn a_revealed_tile_out_of_sight_is_drawn_in_the_revealed_memory_and_a_seen_one_in_the_ordinary() {
        let (mut app, start, player) = open_ground();
        let (far, bare, seen) = (start.offset(15, 0), start.offset(15, 1), start.offset(3, 0));
        let grey = Color::srgb(0.5, 0.5, 0.5);
        let mut knowledge = app.world_mut().resource_mut::<Knowledge>();
        knowledge.reveal(far);
        knowledge.reveal(bare);
        knowledge.see_still(|p| p == far, [(far, Recalled { glyph: '>', color: Rgb::new(242, 217, 77) })]);
        stand_at(&mut app, player, start.offset(-12, 0));
        assert!(!sees(&mut app, far) && !sees(&mut app, bare) && !sees(&mut app, seen));
        let look = app.world().resource::<TileAppearance>().clone();
        assert_ne!(look.revealed, look.memory, "the two memories are told apart by default");
        let (drawn_far, drawn_bare, drawn_seen) = (drawn_at(&app, far), drawn_at(&app, bare), drawn_at(&app, seen));
        assert_eq!((drawn_bare.glyph, drawn_bare.fg), ('.', look.revealed.recall(grey)), "a revealed tile in the revealed memory");
        assert_eq!((drawn_far.glyph, drawn_far.fg), ('>', look.revealed.recall(Color::srgb_u8(242, 217, 77))), "the thing on it in the revealed memory");
        assert_eq!(drawn_seen.fg, look.memory.recall(grey), "a tile once seen in the ordinary memory");

        stand_at(&mut app, player, far.offset(-2, 0));
        assert!(sees(&mut app, far));
        stand_at(&mut app, player, start.offset(-12, 0));
        let drawn = drawn_at(&app, far);
        assert_eq!((drawn.glyph, drawn.fg), ('.', look.memory.recall(grey)), "once seen, it is remembered as any tile is");
    }

    #[test]
    fn view_maps_between_world_and_screen() {
        let mut v = MapView::new(GridRect::new(10, 2, 40, 20));
        v.center_on(Point::new(100, 100));
        assert_eq!(v.origin, Point::new(80, 90));
        assert_eq!(v.to_screen(Point::new(100, 100)), Some(Point::new(30, 12)));
        assert_eq!(v.to_world(Point::new(10, 2)), Some(Point::new(80, 90)));
        assert_eq!(v.to_screen(Point::new(0, 0)), None);
        assert_eq!(v.to_world(Point::new(0, 0)), None);
    }

    /// A view two cells to a tile: a tile is found at its first cell, any
    /// of its cells is that tile, and a write covers both.
    #[test]
    fn a_wide_view_maps_a_tile_to_its_cells_and_any_of_them_back() {
        let mut v = MapView::new(GridRect::new(10, 2, 41, 20)).across(2);
        v.origin = Point::new(100, 50);
        assert_eq!((v.tile_width(), v.tiles_wide()), (2, 20), "forty-one cells hold twenty tiles and one cell over");
        assert_eq!(v.to_screen(Point::new(100, 50)), Some(Point::new(10, 2)));
        assert_eq!(v.to_screen(Point::new(103, 51)), Some(Point::new(16, 3)), "three tiles along is six cells along");
        assert_eq!(v.to_screen(Point::new(120, 50)), None, "the twenty-first tile is off the view");
        assert_eq!(v.to_world(Point::new(16, 3)), Some(Point::new(103, 51)));
        assert_eq!(v.to_world(Point::new(17, 3)), Some(Point::new(103, 51)), "its second cell is the same tile");
        assert_eq!(v.to_world(Point::new(50, 3)), None, "the cell left over is no tile");
        assert_eq!(v.cells(Point::new(103, 51)).collect::<Vec<_>>(), vec![Point::new(16, 3), Point::new(17, 3)]);
        assert_eq!(v.tiles().count(), 20 * 20);
        v.center_on(Point::new(200, 200));
        assert_eq!(v.origin, Point::new(190, 190), "centred by tiles, not by cells");
        v.clamp_to(GridRect::new(0, 0, 10, 10));
        assert_eq!(v.origin, Point::new(-5, -5), "a map of ten tiles is centred in a view of twenty");

        let mut terminal = Terminal::new(60, 30, Vec2::ONE);
        v.origin = Point::new(100, 50);
        v.set(&mut terminal, Point::new(103, 51), Cell::new('@', Color::WHITE).on(Color::srgb(0.2, 0.2, 0.2)));
        assert_eq!(terminal.get(16, 3).map(|c| c.glyph), Some('@'));
        assert_eq!(terminal.get(17, 3).map(|c| (c.glyph, c.bg)), Some((' ', Color::srgb(0.2, 0.2, 0.2))), "the glyph once, the colours across");
        assert_eq!((terminal.span(16, 3), terminal.span(17, 3)), (Some(2), Some(0)), "one glyph drawn across the tile's two cells");
        v.wash(&mut terminal, Point::new(103, 51), Color::srgb(1.0, 0.0, 0.0));
        assert_eq!(terminal.get(16, 3).map(|c| (c.glyph, c.bg)), Some(('@', Color::srgb(1.0, 0.0, 0.0))), "a wash keeps the glyph");
        assert_eq!(terminal.get(17, 3).map(|c| c.bg), Some(Color::srgb(1.0, 0.0, 0.0)), "and covers the whole tile");
        assert_eq!(terminal.span(16, 3), Some(2), "and keeps it one tile");
        v.put(&mut terminal, Point::new(103, 51), 'g', Color::WHITE);
        assert_eq!((v.get(&terminal, Point::new(103, 51)).map(|c| c.glyph), terminal.span(16, 3)), (Some('g'), Some(2)), "what stands on it, across it");
        v.put(&mut terminal, Point::new(103, 51), '@', Color::WHITE);
        assert_eq!(v.get(&terminal, Point::new(103, 51)).map(|c| c.glyph), Some('@'));
    }

    #[test]
    fn gas_tints_the_ground_thicker_for_more_and_a_haze_hides_the_glyph_heavier_the_thicker_it_is() {
        let fields = FieldAppearance::default();
        let ground = Cell::new('.', Color::WHITE).on(Color::BLACK);
        let tint = Color::srgb(0.2, 0.9, 0.2);
        let thin = fields.under_gas(ground, tint, 40, false);
        let thick = fields.under_gas(ground, tint, 220, false);
        assert_eq!(thin.glyph, '.', "thin gas leaves the ground showing");
        assert!(thick.bg.to_linear().green > thin.bg.to_linear().green, "more gas, more tint");
        assert_eq!(fields.under_gas(ground, tint, 90, true).glyph, '░', "what hides is drawn as haze");
        assert_eq!(fields.under_gas(ground, tint, 170, true).glyph, '░', "the lighter haze until it is thick");
        assert_eq!(fields.under_gas(ground, tint, 200, true).glyph, '▒', "and heavier near full");
        let mut coloured = FieldAppearance::default();
        coloured.set_gas(GasId::from_raw(2), tint);
        assert_eq!(coloured.gas(GasId::from_raw(2)), tint);
        assert_ne!(coloured.gas(GasId::from_raw(0)), tint, "a gas nobody coloured is grey");
        assert_eq!(fields.burning(Point::new(3, 4), 0.5).glyph, fields.flame.glyph);
    }

    /// A cloud that takes the light must not light the cell it darkens with
    /// its own haze, however pale its tint: the same cloud over the same lit
    /// ground is darker for darkening, its ground and its haze both, and
    /// darker than the ground with no cloud on it at all.
    #[test]
    fn a_cell_a_darkening_gas_fills_is_drawn_darker_than_one_a_plain_gas_fills() {
        use atglyph_bevy::components::RevealsMap;
        use atglyph_bevy::gas::{GasPlugin, Release};
        use atglyph_bevy::lighting::{Lighting, LightingPlugin};
        use atglyph_bevy::registries::Registries;
        use atglyph_bevy::turn::{Intent, Wait};
        use atglyph_rules::gas::GasDef;
        let drawn = |darkens: Option<(u8, u8)>| {
            let mut app = atglyph_bevy::testing::headless_app();
            app.add_plugins((FovPlugin, LightingPlugin, GasPlugin, MapViewPlugin::new(GridRect::new(0, 0, 60, 30))));
            app.insert_resource(Terminal::new(60, 30, Vec2::ONE));
            // A clock of its own, so the cloud has finished blending in
            // however fast the frames below run.
            app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(std::time::Duration::from_millis(100)));
            app.insert_resource(atglyph_bevy::seed::Seed(atglyph_bevy::testing::TEST_SEED));
            let start = atglyph_bevy::testing::ground(&mut app);
            let tiles = atglyph_grid::TileRegistry::standard();
            let mut look = TileAppearance::new();
            look.set(tiles.expect("wall"), Cell::new('#', Color::WHITE));
            look.set(tiles.expect("floor"), Cell::new('.', Color::srgb(0.5, 0.5, 0.5)).on(Color::srgb(0.4, 0.4, 0.4)));
            app.insert_resource(look);
            let mut def = GasDef::new("cloud").spread(0).fade(0).veils_at(1);
            if let Some((pct, full_at)) = darkens {
                def = def.darkens(pct, full_at);
            }
            let gases = atglyph_rules::Registry::from_defs(vec![def]).expect("the gas");
            let gas = gases.expect("cloud");
            app.insert_resource(Registries { gases, ..Default::default() });
            app.world_mut().resource_mut::<FieldAppearance>().set_gas(gas, Color::srgb(0.8, 0.8, 0.8));
            let player = app.world_mut().spawn((Actor, Player, Position(start), Viewshed::new(6), RevealsMap)).id();
            app.world_mut().resource_mut::<NextState<atglyph_bevy::state::EngineState>>().set(atglyph_bevy::state::EngineState::Playing);
            app.update();
            app.update();
            app.world_mut().resource_mut::<Lighting>().ambient = atglyph_grid::Light::white(200);
            let beside = start.offset(1, 0);
            app.update();
            let bare = drawn_at(&app, beside);
            app.world_mut().write_message(Release { gas, at: beside, amount: 255 });
            app.world_mut().write_message(Intent::new(player, Wait));
            for _ in 0..8 {
                app.update();
            }
            (bare, drawn_at(&app, beside))
        };
        let ((bare, plain), (_, shrouded)) = (drawn(None), drawn(Some((100, 255))));
        assert_ne!(plain.bg, bare.bg, "the plain cloud is drawn on the ground it fills");
        let brightness = |c: Color| {
            let l = c.to_linear();
            l.red + l.green + l.blue
        };
        assert!(brightness(shrouded.bg) < brightness(plain.bg) / 2.0, "its ground: {:?} against {:?}", shrouded.bg, plain.bg);
        assert!(brightness(shrouded.bg) < brightness(bare.bg), "darker than bare ground: {:?} against {:?}", shrouded.bg, bare.bg);
        assert!(brightness(shrouded.fg) < brightness(plain.fg) / 2.0, "its haze: {:?} against {:?}", shrouded.fg, plain.fg);
    }

    /// A vent, drawn `^` and warning `o`, a cell's own tile until it is
    /// laid on the surface.
    fn vent_tile() -> atglyph_grid::TileProps {
        use atglyph_grid::{TileLook, TileProps};
        TileProps::floor("vent").look(TileLook::new('^', (0.6, 0.6, 0.6))).warning(TileLook::new('o', (1.0, 1.0, 1.0)))
    }

    /// A player on open ground with a vent lying two cells east, whose gas
    /// runs on a cycle on for one turn, off for four and warning for the
    /// last two of them: the app, the player, the vent's cell and its tile.
    fn venting() -> (App, Entity, Point, TileId) {
        venting_at(vec![vent_tile().on_surface()], "floor", Some("vent"))
    }

    /// [`venting`]'s scene with `extra` tiles registered, the vent among
    /// them, and the cell two east of the player holding the tile named
    /// `ground` with the one named `lying` on it.
    fn venting_at(extra: Vec<atglyph_grid::TileProps>, ground: &str, lying: Option<&str>) -> (App, Entity, Point, TileId) {
        venting_by(extra, ground, lying, &["vent"])
    }

    /// [`venting_at`] with a gas of its own vented by each tile named in
    /// `vented`, every one on the vent's cycle, each cell and tile keeping
    /// its own rhythm.
    fn venting_by(extra: Vec<atglyph_grid::TileProps>, ground: &str, lying: Option<&str>, vented: &[&str]) -> (App, Entity, Point, TileId) {
        use atglyph_bevy::components::RevealsMap;
        use atglyph_bevy::gas::GasPlugin;
        use atglyph_bevy::registries::Registries;
        use atglyph_core::DiceRoll;
        use atglyph_rules::cycle::Cycle;
        use atglyph_rules::gas::{GasDef, GasVent};
        let mut tiles = atglyph_grid::TileRegistry::standard();
        tiles.register_all(extra).unwrap();
        let (vent, ground, lying) = (tiles.expect("vent"), tiles.expect(ground), lying.map(|l| tiles.expect(l)));
        let mut app = atglyph_bevy::testing::headless_app();
        app.add_plugins((FovPlugin, GasPlugin, MapViewPlugin::new(GridRect::new(0, 0, 60, 30))));
        app.insert_resource(Terminal::new(60, 30, Vec2::ONE));
        app.insert_resource(atglyph_bevy::seed::Seed(atglyph_bevy::testing::TEST_SEED));
        app.insert_resource(TileAppearance::from_tiles(&tiles).unwrap());
        let start = atglyph_bevy::testing::ground_with(&mut app, tiles);
        let cycle = Cycle { on: DiceRoll::flat(1), off: DiceRoll::flat(4), warns: 2 };
        let gases = vented
            .iter()
            .map(|tile| GasDef { vent: Some(GasVent { tile: (*tile).into(), amount: 1, cycle: Some(cycle) }), ..GasDef::new(format!("{tile} gas")) });
        app.insert_resource(Registries { gases: atglyph_rules::Registry::from_defs(gases.collect()).unwrap(), ..Default::default() });
        let at = start.offset(2, 0);
        let mut map = app.world_mut().resource_mut::<WorldMap>();
        map.set_tile(at, ground);
        map.set_surface(at, lying);
        let player = app.world_mut().spawn((Actor, Player, Position(start), Viewshed::new(6), RevealsMap)).id();
        app.world_mut().resource_mut::<NextState<atglyph_bevy::state::EngineState>>().set(atglyph_bevy::state::EngineState::Playing);
        app.update();
        app.update();
        (app, player, at, vent)
    }

    /// Lets one whole turn pass, and returns where the vent at `at` stands
    /// for the turn about to be spent.
    fn wait_a_turn(app: &mut App, player: Entity, at: Point, vent: TileId) -> atglyph_rules::cycle::CycleState {
        app.world_mut().write_message(atglyph_bevy::turn::Intent::new(player, atglyph_bevy::turn::Wait));
        app.update();
        let w = app.world();
        let next = u64::from(w.resource::<Turns>().turn_number()) + 1;
        w.resource::<TileCycles>().state_at(w.resource::<Seed>(), MapId::ZERO, at, vent, next).expect("the vent runs on a cycle")
    }

    /// The rhythm is read off the map: from the warning turns before each
    /// burst through the burst, the vent is drawn in its warning look, and
    /// plain only when the turn about to be spent finds it off.
    #[test]
    fn a_vent_is_drawn_in_its_warning_look_from_its_warning_turns_through_its_burst_and_plain_only_when_off() {
        use atglyph_rules::cycle::CycleState;
        let (mut app, player, at, vent) = venting();
        assert!(sees(&mut app, at));
        let mut warned = 0;
        let mut before = CycleState::Off;
        for turn in 0..15 {
            let state = wait_a_turn(&mut app, player, at, vent);
            let drawn = drawn_at(&app, at).glyph;
            assert_eq!(drawn, if state == CycleState::Off { '^' } else { 'o' }, "turn {turn}, {state:?}");
            if before == CycleState::Warning && state == CycleState::On {
                assert_eq!(drawn, 'o', "the screen before a burst warns: turn {turn}");
            }
            warned += usize::from(state != CycleState::Off);
            before = state;
        }
        assert_eq!(warned, 9, "three turns in every five warn or burst");
    }

    /// Memory holds what a tile is, not the moment it was seen in: a vent
    /// out of sight is drawn in its own look through every phase.
    #[test]
    fn a_remembered_vent_is_drawn_in_its_own_look_whatever_its_phase() {
        use atglyph_rules::cycle::CycleState;
        let (mut app, player, at, vent) = venting();
        assert!(sees(&mut app, at));
        let away = at.offset(-16, 0);
        stand_at(&mut app, player, away);
        assert!(!sees(&mut app, at));
        let mut phases = Vec::new();
        for turn in 0..15 {
            let state = wait_a_turn(&mut app, player, at, vent);
            assert_eq!(drawn_at(&app, at).glyph, '^', "turn {turn}, {state:?}");
            phases.push(state);
        }
        assert!(phases.contains(&CycleState::Warning), "the vent warned while remembered: {phases:?}");
    }

    /// Hidden under a ground that outranks it, a vent's warning is not
    /// drawn either: the cell is the ground's, whatever the vent's phase.
    #[test]
    fn a_surface_tile_s_warning_look_is_not_drawn_over_a_ground_that_outranks_it() {
        use atglyph_grid::{TileLook, TileProps};
        use atglyph_rules::cycle::CycleState;
        let grate = TileProps::floor("grate").rank(10).look(TileLook::new('+', (0.5, 0.5, 0.5)));
        let (mut app, player, at, vent) = venting_at(vec![vent_tile().on_surface(), grate], "grate", Some("vent"));
        assert!(sees(&mut app, at));
        let mut phases = Vec::new();
        for turn in 0..15 {
            let state = wait_a_turn(&mut app, player, at, vent);
            assert_eq!(drawn_at(&app, at).glyph, '+', "turn {turn}, {state:?}");
            phases.push(state);
        }
        assert!(phases.contains(&CycleState::Warning), "the vent warned under the grate: {phases:?}");
    }

    /// A ground that outranks what lies on it is drawn in its own look,
    /// its warning look included, as if nothing lay there.
    #[test]
    fn a_ground_that_outranks_what_lies_on_it_warns_in_its_own_warning_look() {
        use atglyph_grid::{TileLook, TileProps};
        use atglyph_rules::cycle::CycleState;
        let spill = TileProps::floor("spill").on_surface().look(TileLook::new('~', (0.7, 0.1, 0.1)));
        let (mut app, player, at, vent) = venting_at(vec![vent_tile().rank(10), spill], "vent", Some("spill"));
        assert!(sees(&mut app, at));
        let mut warned = 0;
        for turn in 0..15 {
            let state = wait_a_turn(&mut app, player, at, vent);
            assert_eq!(drawn_at(&app, at).glyph, if state == CycleState::Off { '^' } else { 'o' }, "turn {turn}, {state:?}");
            warned += usize::from(state != CycleState::Off);
        }
        assert_eq!(warned, 9, "three turns in every five warn or burst");
    }

    /// Both tiles warn, each on a cycle of its own, and the ground
    /// outranks what lies on it: the cell is drawn in the ground's warning
    /// look on the ground's rhythm, and never in the surface's.
    #[test]
    fn a_ground_that_outranks_a_warning_surface_warns_in_its_own_look_and_never_in_the_surface_s() {
        use atglyph_grid::{TileLook, TileProps};
        use atglyph_rules::cycle::CycleState;
        let hiss = TileProps::floor("hiss").on_surface().look(TileLook::new('~', (0.7, 0.1, 0.1))).warning(TileLook::new('O', (1.0, 1.0, 1.0)));
        let (mut app, player, at, vent) = venting_by(vec![vent_tile().rank(10), hiss], "vent", Some("hiss"), &["vent", "hiss"]);
        let hiss = app.world().resource::<WorldMap>().tables().names.iter().position(|n| n == "hiss").map(|i| TileId(i as u16)).expect("hiss");
        assert!(sees(&mut app, at));
        let mut surface_warned = 0;
        for turn in 0..15 {
            let state = wait_a_turn(&mut app, player, at, vent);
            let w = app.world();
            let next = u64::from(w.resource::<Turns>().turn_number()) + 1;
            let lying = w.resource::<TileCycles>().state_at(w.resource::<Seed>(), MapId::ZERO, at, hiss, next).expect("hiss runs on a cycle");
            assert_eq!(drawn_at(&app, at).glyph, if state == CycleState::Off { '^' } else { 'o' }, "turn {turn}: the ground {state:?}, the surface {lying:?}");
            surface_warned += usize::from(lying != CycleState::Off);
        }
        assert!(surface_warned > 0, "the surface's own cycle warned beneath the ground");
    }

    /// A player on open ground whose cells east hold `plate`, a ground of
    /// rank 50 drawn `_`, under a tile of each rank against it: `seal` (30)
    /// one east, `film` (50) two east and `spill` (the default, 100) three
    /// east; and four east `spill` on the plain floor, where no rank is set
    /// on either. The app, the player and those cells.
    fn ranked() -> (App, Entity, [Point; 4]) {
        use atglyph_bevy::components::RevealsMap;
        use atglyph_grid::{TileLook, TileProps};
        let mut tiles = atglyph_grid::TileRegistry::standard();
        tiles
            .register_all([
                TileProps::floor("plate").rank(50).look(TileLook::new('_', (0.5, 0.5, 0.5))),
                TileProps::floor("seal").on_surface().rank(30).look(TileLook::new('=', (0.6, 0.6, 0.2))),
                TileProps::floor("film").on_surface().rank(50).look(TileLook::new('-', (0.2, 0.6, 0.6))),
                TileProps::floor("spill").on_surface().look(TileLook::new('~', (0.7, 0.1, 0.1))),
            ])
            .unwrap();
        let mut app = atglyph_bevy::testing::headless_app();
        app.add_plugins((FovPlugin, MapViewPlugin::new(GridRect::new(0, 0, 60, 30))));
        app.insert_resource(Terminal::new(60, 30, Vec2::ONE));
        app.insert_resource(TileAppearance::from_tiles(&tiles).unwrap());
        let (plate, floor) = (tiles.expect("plate"), tiles.expect("floor"));
        let cells = [("seal", plate), ("film", plate), ("spill", plate), ("spill", floor)].map(|(lying, ground)| (tiles.expect(lying), ground));
        let start = atglyph_bevy::testing::ground_with(&mut app, tiles);
        let at = [1, 2, 3, 4].map(|dx| start.offset(dx, 0));
        let mut map = app.world_mut().resource_mut::<WorldMap>();
        for (p, (lying, ground)) in at.iter().zip(cells) {
            map.set_tile(*p, ground);
            map.set_surface(*p, Some(lying));
        }
        let player = app.world_mut().spawn((Actor, Player, Position(start), Viewshed::new(6), RevealsMap)).id();
        app.world_mut().resource_mut::<NextState<atglyph_bevy::state::EngineState>>().set(atglyph_bevy::state::EngineState::Playing);
        app.update();
        app.update();
        (app, player, at)
    }

    /// Of a cell's ground and what lies on it, the stronger rank is drawn,
    /// a tie going to what lies there, in sight and remembered alike.
    #[test]
    fn a_surface_tile_of_equal_or_stronger_rank_is_drawn_over_the_ground_and_one_of_weaker_rank_is_not_seen_and_remembered() {
        let (mut app, player, at) = ranked();
        assert!(at.iter().all(|p| sees(&mut app, *p)));
        let glyphs = |app: &App| at.map(|p| drawn_at(app, p).glyph);
        assert_eq!(glyphs(&app)[..3], ['=', '-', '_'], "seen: the stronger, the equal, and the plate over the weaker");
        stand_at(&mut app, player, at[0].offset(-20, 0));
        assert!(at.iter().all(|p| !sees(&mut app, *p)));
        assert_eq!(glyphs(&app)[..3], ['=', '-', '_'], "remembered the same");
    }

    /// A revealed tile is drawn by rank as a seen one is, in the revealed
    /// memory: the stronger of its ground and what lies on it, and the
    /// still thing the game put on it over whichever that is.
    #[test]
    fn a_revealed_tile_draws_the_stronger_of_its_ground_and_surface_and_the_thing_on_it_in_the_revealed_memory() {
        let (mut app, player, at) = ranked();
        stand_at(&mut app, player, at[0].offset(-20, 0));
        // Unseen cells a row below, holding the seal over the plate, and
        // the spill under it twice, once with a still thing on it.
        let below = [(at[0], 10), (at[2], 10), (at[2], 11)].map(|(p, dy)| (p, p.offset(0, dy)));
        let mut map = app.world_mut().resource_mut::<WorldMap>();
        for (from, to) in below {
            let (ground, lying) = (map.tile(from).expect("a ground"), map.surface(from));
            map.set_tile(to, ground);
            map.set_surface(to, lying);
        }
        let [(_, sealed), (_, bare), (_, holding)] = below;
        let gold = Rgb::new(242, 217, 77);
        let mut knowledge = app.world_mut().resource_mut::<Knowledge>();
        for p in [sealed, bare, holding] {
            knowledge.reveal(p);
        }
        knowledge.see_still(|p| p == holding, [(holding, Recalled { glyph: '>', color: gold })]);
        app.update();
        assert!([sealed, bare, holding].iter().all(|p| !sees(&mut app, *p)), "none of them seen");
        let revealed = app.world().resource::<TileAppearance>().revealed;
        let (s, b, h) = (drawn_at(&app, sealed), drawn_at(&app, bare), drawn_at(&app, holding));
        assert_eq!((s.glyph, s.fg), ('=', revealed.recall(Color::srgb(0.6, 0.6, 0.2))), "the seal over the weaker plate");
        assert_eq!((b.glyph, b.fg), ('_', revealed.recall(Color::srgb(0.5, 0.5, 0.5))), "the plate over the weaker spill");
        assert_eq!((h.glyph, h.fg, h.bg), ('>', revealed.recall(Color::srgb_u8(242, 217, 77)), b.bg), "the thing on the plate, on the plate's ground");
    }

    /// Tiles that set no rank all have the default, so whatever lies on the
    /// ground is drawn over it, as it was before ranks were drawn by.
    #[test]
    fn with_no_ranks_set_anywhere_every_surface_is_drawn_over_its_ground_as_before() {
        let (mut app, player, at) = ranked();
        assert!(sees(&mut app, at[3]));
        assert_eq!(drawn_at(&app, at[3]).glyph, '~', "seen");
        stand_at(&mut app, player, at[3].offset(-20, 0));
        assert!(!sees(&mut app, at[3]));
        assert_eq!(drawn_at(&app, at[3]).glyph, '~', "remembered");
    }

    #[test]
    fn appearance_table_grows_varies_and_remembers() {
        let mut look = TileAppearance::new();
        look.set(TileId(3), Cell::new('.', Color::WHITE));
        look.set_varied(TileId(4), Cell::new('#', Color::WHITE).on(Color::srgb(0.3, 0.3, 0.3)), Vary::new(0.2, 0.0));
        assert_eq!(look.lit(TileId(3)).glyph, '.');
        assert_eq!(look.lit(TileId(1)).glyph, '?');
        assert!(look.remembered_with(look.memory, TileId(3), Point::ZERO).fg.to_linear().red < 0.5);
        let a = look.seen(TileId(4), Point::new(1, 1), 0.0);
        let b = look.seen(TileId(4), Point::new(2, 1), 0.0);
        assert_ne!(a.bg, b.bg, "each cell its own shade");
        assert_eq!(look.seen(TileId(3), Point::new(1, 1), 0.0), look.seen(TileId(3), Point::new(2, 1), 0.0));
    }
}

#[cfg(test)]
mod view_tests {
    use super::*;

    /// A map barely larger than the viewport still fills it: standing at
    /// the rim pulls the view back rather than showing what is not there.
    #[test]
    fn the_view_never_runs_off_the_edge_of_the_map() {
        let mut v = MapView::new(GridRect::new(0, 0, 80, 40));
        let map = GridRect::new(0, 0, 84, 42);
        v.center_on(Point::new(77, 11));
        v.clamp_to(map);
        // Centring wants (37, -9); the map allows 4 of slack across and 2
        // down, so x comes back to the far edge and y up to the near one.
        assert_eq!(v.origin, Point::new(4, 0), "pulled back inside the map on both axes");
        v.center_on(Point::new(2, 2));
        v.clamp_to(map);
        assert_eq!(v.origin, Point::new(0, 0), "and to its near corner");
    }

    /// A map smaller than the viewport has nothing to scroll, so it sits
    /// in the middle instead of in a corner.
    #[test]
    fn a_map_smaller_than_the_view_is_centred_in_it() {
        let mut v = MapView::new(GridRect::new(0, 0, 80, 40));
        v.center_on(Point::new(5, 5));
        v.clamp_to(GridRect::new(0, 0, 60, 20));
        assert_eq!(v.origin, Point::new(-10, -10), "half the difference on each side");
    }

    /// What lies on the ground shows the ground's background unless it
    /// wrote its own, seen or remembered, and nothing on it leaves the
    /// ground's look alone.
    #[test]
    fn a_tile_on_the_surface_is_drawn_on_the_ground_s_background_unless_it_has_its_own() {
        let tiles = atglyph_rules::tiles::load(
            r#"[
                (tile: "flags", walkable: true, glyph: '.', fg: (0.5, 0.5, 0.5), bg: (0.1, 0.2, 0.3)),
                (tile: "ferns", surface: true, walkable: true, glyph: '"', fg: (0.2, 0.8, 0.2)),
                (tile: "rug", surface: true, walkable: true, glyph: '~', fg: (0.8, 0.2, 0.2), bg: (0.4, 0.1, 0.1)),
            ]"#,
        )
        .unwrap();
        let look = TileAppearance::from_tiles(&tiles).unwrap();
        let (flags, ferns, rug) = (tiles.expect("flags"), tiles.expect("ferns"), tiles.expect("rug"));
        let p = Point::new(3, 3);
        let ground = look.seen(flags, p, 0.0);
        let laid = look.seen_stacked(flags, Some(ferns), p, 0.0);
        assert_eq!((laid.glyph, laid.fg, laid.bg), ('"', look.seen(ferns, p, 0.0).fg, ground.bg));
        let own = look.seen_stacked(flags, Some(rug), p, 0.0);
        assert_eq!((own.glyph, own.bg), ('~', look.seen(rug, p, 0.0).bg));
        assert_eq!(look.seen_stacked(flags, None, p, 0.0), ground);
        let recalled = look.remembered_stacked_with(look.memory, flags, Some(ferns), p);
        assert_eq!((recalled.glyph, recalled.bg), ('"', look.remembered_with(look.memory, flags, p).bg));
    }

    /// A warning look lying on the surface is laid as the tile's own look
    /// is: on the ground's background unless it wrote its own; and only
    /// the uppermost tile's warning is drawn, so a ground that warns under
    /// something lying on it is not.
    #[test]
    fn a_warning_look_on_the_surface_shows_the_ground_s_background_unless_it_has_its_own() {
        let tiles = atglyph_rules::tiles::load(
            r#"[
                (tile: "flags", walkable: true, glyph: '.', fg: (0.5, 0.5, 0.5), bg: (0.1, 0.2, 0.3), warning: (glyph: '!', fg: (1.0, 1.0, 1.0))),
                (tile: "hiss", surface: true, walkable: true, glyph: '^', fg: (0.6, 0.6, 0.6), warning: (glyph: 'o', fg: (1.0, 1.0, 1.0))),
                (tile: "glow", surface: true, walkable: true, glyph: '^', fg: (0.6, 0.6, 0.6), warning: (glyph: 'O', fg: (1.0, 1.0, 1.0), bg: (0.5, 0.1, 0.1))),
                (tile: "ferns", surface: true, walkable: true, glyph: '"', fg: (0.2, 0.8, 0.2)),
            ]"#,
        )
        .unwrap();
        let look = TileAppearance::from_tiles(&tiles).unwrap();
        let (flags, hiss, glow, ferns) = (tiles.expect("flags"), tiles.expect("hiss"), tiles.expect("glow"), tiles.expect("ferns"));
        let p = Point::new(3, 3);
        let ground = look.seen(flags, p, 0.0);
        let clear = look.seen_warning_stacked(flags, Some(hiss), p, 0.0).expect("hiss warns");
        assert_eq!((clear.glyph, clear.bg), ('o', ground.bg));
        let own = look.seen_warning_stacked(flags, Some(glow), p, 0.0).expect("glow warns");
        assert_eq!((own.glyph, own.bg), ('O', look.warning(glow).unwrap().bg));
        assert_eq!(look.seen_warning_stacked(flags, None, p, 0.0).map(|c| c.glyph), Some('!'), "bare ground warns in its own warning look");
        assert_eq!(look.seen_warning_stacked(flags, Some(ferns), p, 0.0), None, "under ferns, which never warn, nothing does");
    }
}
