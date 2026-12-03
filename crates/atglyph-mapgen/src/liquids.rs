//! Water, chasms and lava laid as Brogue lays them.
//!
//! [`Lakes`](crate::Lakes) draws a pond inside one area, or a blob that may
//! part the floor for [`Bridges`](crate::Bridges) to join again. [`Liquids`]
//! is Brogue's plan, from its `designLakes`, `fillLakes` and `createWreath`,
//! and does neither. Blobs of a cellular automaton, the largest first, are
//! tried at random over the whole map, rock and rooms alike, and one is kept
//! only if all the dry floor is as joined after it as before, so a lake runs
//! through the walls between rooms and is still always walked round.
//!
//! The shape comes first and the liquid after: blobs lying within a few
//! cells of each other are one body, and each body rolls what it is from a
//! weighted list, so one plan makes water, chasms and lava. A body's edge,
//! shallows or a brink, is laid on the open floor round it.
//!
//! By default rock goes under a body only where every open cell beside it,
//! corners too, is under the body as well. So a lake eats the wall between
//! two rooms it covers both sides of, and never opens a new way, or a
//! diagonal past a corner, between floor it leaves dry.
//! [`LiquidsOver::Anything`] is Brogue's own rule: a blob is laid whole,
//! over rock and openings alike, in rock alone too, and may drown a room
//! whole, as long as the dry floor stays joined.

use std::cmp::Reverse;
use std::collections::VecDeque;

use atglyph_core::{Grid, Grid2D, Point, Steps, geometry};
use atglyph_grid::region::{Regions, label_regions};
use atglyph_grid::{BitGrid, TileId};
use rand::{Rng, RngCore};

use crate::accrete::{Area, Join, Opening};
use crate::blob::{BlobRule, grow_blob_within};
use crate::chain::{BuildError, Pass, Phase};
use crate::context::BaseContext;
use crate::dungeon::lock_cells;
use crate::lakes::{Lake, Unpublished, as_joined, kept_dry, kept_from_building, painted_or_locked, passable_cells, take_out_of_areas, ways};

/// How many places a blob is tried at before it is given up.
const PLACEMENTS: u32 = 20;
/// How many blobs are drawn for a canvas before it is given up.
const DRAWS: u32 = 8;
/// How a canvas grows its blob: Brogue's lakes, 55 in a hundred seeded,
/// five rounds, born at five neighbours and surviving at four.
const RULE: BlobRule = BlobRule { seeded_pct: 55, rounds: 5, born: 5, survives: 4 };
/// The fewest cells a blob is across, either way.
const SMALLEST: i32 = 4;
/// How near two blobs lie, in cells, to be one body.
const ONE_BODY: i32 = 4;

/// One liquid a body may be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiquidKind {
    /// What a body of it is made of.
    pub tile: TileId,
    /// What is laid on the open floor round it, and how many cells wide.
    pub edge: Option<(TileId, i32)>,
    /// How often a body is this, against the others.
    pub weight: u32,
}

/// Lays bodies of liquid over the map as Brogue does, never parting the
/// floor. Each is published as a [`Lake`]; none is required, so a canvas
/// with nowhere to lie is dropped.
///
/// It runs in [`Phase::Structures`], after growth and loops and before the
/// ways in and out, which then never land in a liquid. It always keeps off
/// a stamp and the ring round it, what lies behind a lock or is painted
/// from a prefab, every opening joined locked or sealed and the cells
/// beside it, and the map's edge; what else it keeps off is its
/// [`over`](Self::over). A liquid a body can walk still counts as wet
/// here, so the way between any two dry cells never has to cross one.
///
/// Brogue's recipe is six canvases from 30x15 down to 20x10, each two
/// cells narrower and one shorter than the last, with
/// [`LiquidsOver::Anything`] and `edge_opens_doors`; each body's liquid
/// and its edge, by depth, is the game's list.
/// What it shares with Brogue unasked: 20 placements a canvas, blobs
/// within four cells one body, and the blob grown at 55 in a hundred
/// seeded, five rounds, born at five and surviving at four, at least 4x4.
#[derive(Debug, Clone)]
pub struct Liquids {
    /// A stable name, which keys its stream.
    pub name: &'static str,
    /// The `(width, height)` of each blob to try for, tried largest first.
    pub canvases: Vec<(i32, i32)>,
    /// What a body may be.
    pub liquids: Vec<LiquidKind>,
    /// What a body may lie over besides the floor.
    pub over: LiquidsOver,
    /// Whether a body's edge lies on a door it reaches as on any open
    /// floor, as Brogue lays its shallows over a doorway and turns the door
    /// beneath to floor: the cell takes the edge tile and is one of the
    /// [`Lake::wreath`], and the door's [`Opening`] is then published as a
    /// [`Join::Arch`].
    /// Without it a door is left as it is, and no edge lies on it.
    /// A door of a stamp, of a piece painted from a prefab or of what lies
    /// behind a lock, or beside a lock or a seal, is always left.
    pub edge_opens_doors: bool,
}

/// What a body of [`Liquids`] may lie over besides the floor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiquidsOver {
    /// Rock only where every open cell beside it, corners too, is under
    /// the body as well, and never an opening or a cell beside one.
    /// A blob is bent round what it may not cover, so it only ever eats
    /// the wall between floor it covers.
    Floor,
    /// Rock and openings alike, as Brogue's lakes eat the walls and doors
    /// under them, kept only while the dry floor stays joined: the ways
    /// left dry, an ordinary opening among them, stay in as many parts as
    /// before, each keeping a cell. On a place in more than one region,
    /// such as one with floor behind a lock, a body that would drown a
    /// whole region of its own is refused, as [`Lakes`](crate::Lakes)
    /// refuses one.
    ///
    /// A blob is laid whole, as Brogue's `designLakes` copies every cell
    /// of its blob: one wholly in rock is laid and spends its canvas, and
    /// nothing of it is trimmed for lying away from the floor. It is only
    /// bent round what it keeps off, below, which Brogue, laying its lakes
    /// before any of it, never meets.
    ///
    /// An opening a body covers whole with a liquid nobody walks is no way
    /// between its areas any more, and is published no more. Nothing else
    /// is asked of the areas, so a body may drown one whole, as a Brogue
    /// lake fills a room: the [`Area`] stays published at its index, since
    /// openings and the survey name it by that, with no cells and its
    /// rectangles `GridRect(0, 0, 0, 0)`; every opening into it is
    /// published no more, though its door may stand dry, while what lies
    /// behind a lock is still read off the area graph as it was grown; its
    /// [`Room`](crate::dungeon::Room) is dropped, which renumbers the rooms
    /// after it; and [`Survey`](crate::Survey) and
    /// [`Require`](crate::Require) leave it out.
    ///
    /// It keeps off the wall round what lies behind a lock or is painted
    /// from a prefab, and every cell round a lock or a seal, so a liquid
    /// that may be walked never opens a way in round a lock or an entry.
    Anything,
}

/// One blob of a canvas, its cells from its own corner, or `None` if the
/// automaton leaves nothing wide and tall enough in [`DRAWS`] tries.
fn blob(rng: &mut dyn RngCore, w: i32, h: i32) -> Option<Vec<Point>> {
    grow_blob_within(rng, (w, h), (SMALLEST, SMALLEST), RULE, DRAWS)
}

/// What a blob is tried against.
struct Ground {
    /// What no body covers.
    kept: BitGrid,
    /// Every cell a body may enter.
    passable: BitGrid,
    /// Every way a walker who opens doors has.
    open: BitGrid,
    /// The regions those ways are in, before any liquid.
    regions: Regions,
    /// Whose floor each cell is, an area's index and one; nought for none.
    owner: Grid<u32>,
    /// What the bodies kept so far cover.
    wet: BitGrid,
    /// What a body may lie over.
    over: LiquidsOver,
}

impl Ground {
    /// `blob` laid with its corner at `at`, bent round what no body
    /// covers, if the floor stays whole under it.
    ///
    /// Over anything that is the whole blob but the cells kept, as Brogue's
    /// `designLakes` copies every cell of its blob, over rock or floor: a
    /// blob wholly in rock is laid, and so spends its canvas, and a part cut
    /// off from the floor by a kept cell is laid with the rest. The bend
    /// round what is kept is the engine's own, since Brogue's lakes are laid
    /// before its stamps, locks and painted pieces; a blob left with no cell
    /// by it is tried elsewhere, as there is nothing to lay.
    ///
    /// Over the floor, the rock it may not take is trimmed off as well, and
    /// what is left must lie over some floor and is only what is joined to
    /// it: a tongue of it lost in solid rock is nothing anyone would see.
    /// Bent rather than refused, since a blob the size of a few rooms nearly
    /// always lies over a doorway somewhere; one that leaves that doorway
    /// cut off is refused by the test of the floor.
    fn fit(&self, blob: &[Point], at: Point) -> Option<BitGrid> {
        let (w, h) = (self.open.width(), self.open.height());
        let mut laid = BitGrid::new(w, h);
        for p in blob.iter().map(|c| *c + at).filter(|p| !self.kept.contains(*p)) {
            laid.insert(p);
        }
        if self.over == LiquidsOver::Anything {
            return (!laid.is_clear() && self.keeps_whole(&laid)).then_some(laid);
        }
        let under = |q: Point| laid.contains(q) || self.wet.contains(q);
        let stays = |p: Point| self.passable.contains(p) || geometry::square(p, 1).all(|q| !self.passable.contains(q) || under(q));
        let mut body = BitGrid::new(w, h);
        let mut queue: VecDeque<Point> = laid.iter().filter(|p| self.passable.contains(*p)).collect();
        if queue.is_empty() {
            return None;
        }
        for p in &queue {
            body.insert(*p);
        }
        while let Some(p) = queue.pop_front() {
            for q in geometry::square(p, 1) {
                if laid.contains(q) && !body.contains(q) && stays(q) {
                    body.insert(q);
                    queue.push_back(q);
                }
            }
        }
        self.keeps_whole(&body).then_some(body)
    }

    /// Whether the ways left dry with `body` laid are as joined as they
    /// were: in as many parts, each region keeping a cell, by
    /// [`as_joined`]. So on a place in more than one region, such as one
    /// with floor behind a lock, a body that drowns a whole region of its
    /// own is refused, as [`Lakes`](crate::Lakes) refuses one.
    ///
    /// Over the floor, every area the body touches keeps some floor too.
    /// Over anything it need not: Brogue's lakes refuse only what leaves
    /// dry floor cut off, so a body may drown a room whole, which then
    /// stays published at its index with no cells.
    fn keeps_whole(&self, body: &BitGrid) -> bool {
        let mut after = self.open.clone();
        for p in body.iter().chain(self.wet.iter()) {
            after.set(p, false);
        }
        if !as_joined(&after, &self.regions) {
            return false;
        }
        if self.over == LiquidsOver::Anything {
            return true;
        }
        let areas = self.owner.iter().map(|(_, o)| *o as usize).max().unwrap_or(0);
        let mut left = vec![false; areas + 1];
        for i in after.iter_indices() {
            left[self.owner.cells()[i] as usize] = true;
        }
        body.iter().all(|p| self.owner.get(p).is_none_or(|o| *o == 0 || left[*o as usize]))
    }
}

/// Every body of `wet`: cells within [`ONE_BODY`] of each other are one.
fn bodies(wet: &BitGrid) -> Vec<Vec<Point>> {
    let mut seen = BitGrid::new(wet.width(), wet.height());
    let mut found = Vec::new();
    for start in wet.iter() {
        if seen.contains(start) {
            continue;
        }
        seen.insert(start);
        let mut body = vec![start];
        let mut next = 0;
        while next < body.len() {
            let p = body[next];
            next += 1;
            for q in geometry::square(p, ONE_BODY) {
                if wet.contains(q) && !seen.contains(q) {
                    seen.insert(q);
                    body.push(q);
                }
            }
        }
        body.sort_by_key(|p| (p.y, p.x));
        found.push(body);
    }
    found
}

/// One liquid of `kinds`, by weight out of `total`.
fn roll(kinds: &[LiquidKind], rng: &mut impl Rng, total: u32) -> LiquidKind {
    let mut left = rng.random_range(0..total);
    for kind in kinds {
        if left < kind.weight {
            return *kind;
        }
        left -= kind.weight;
    }
    unreachable!("a roll under the total lands on a weight")
}

/// What a body over anything keeps off: what a building does, the cells
/// beside a lock or a seal, so the way to one is never drowned, and the
/// wall round what lies behind one or is painted from a prefab, so a
/// liquid that may be walked never opens a way in round its lock or its
/// entries.
fn kept_from_anything(ctx: &BaseContext) -> BitGrid {
    let mut kept = kept_from_building(ctx);
    for c in lock_cells(ctx).iter().chain(painted_or_locked(ctx).iter()) {
        for q in geometry::square(c, 1) {
            kept.insert(q);
        }
    }
    kept
}

impl Ground {
    /// The map as it stands, with nothing yet laid over it.
    fn read(ctx: &BaseContext, over: LiquidsOver) -> Self {
        let bounds = ctx.terrain().bounds();
        let (w, h) = (bounds.width, bounds.height);
        let passable = passable_cells(ctx);
        let open = ways(ctx, &passable);
        let regions = label_regions(&open, |i| open.get_idx(i), Steps::Four);
        let mut owner = Grid::filled(w, h, 0u32);
        for area in ctx.outputs().iter::<Area>().filter(|a| a.entries.is_none()) {
            for c in &area.cells {
                owner.set(*c, area.index as u32 + 1);
            }
        }
        let kept = match over {
            LiquidsOver::Floor => kept_dry(ctx),
            LiquidsOver::Anything => kept_from_anything(ctx),
        };
        Ground { kept, passable, open, regions, owner, wet: BitGrid::new(w, h), over }
    }

    /// Lays what was kept: each body rolls what it is from `kinds`, takes
    /// its edge on the open floor round it, and on a door it reaches if it
    /// `opens` doors, and is published as a [`Lake`].
    fn pour(&self, ctx: &mut BaseContext, kinds: &[LiquidKind], opens: bool) {
        let total: u32 = kinds.iter().map(|kind| kind.weight).sum();
        let bounds = ctx.terrain().bounds();
        let (w, h) = (bounds.width, bounds.height);
        // Every door, and the ones an edge may open: never one a body over
        // anything keeps off, such as a stamp's, a painted piece's, or one
        // beside a lock.
        let mut doors = BitGrid::new(w, h);
        for o in ctx.outputs().iter::<Opening>().filter(|o| o.join == Join::Door) {
            for c in &o.cells {
                doors.insert(*c);
            }
        }
        let guarded = if opens { kept_from_anything(ctx) } else { BitGrid::new(w, h) };
        let mut edged = BitGrid::new(w, h);
        let mut opened = BitGrid::new(w, h);
        for body in bodies(&self.wet) {
            let kind = roll(kinds, ctx.rng(), total);
            for p in &body {
                ctx.terrain_mut().set(*p, kind.tile);
            }
            let mut shore = Vec::new();
            if let Some((edge, width)) = kind.edge {
                for p in &body {
                    for q in geometry::square(*p, width) {
                        let (dx, dy) = (q.x - p.x, q.y - p.y);
                        if dx * dx + dy * dy > width * width || !self.passable.contains(q) || self.wet.contains(q) || edged.contains(q) {
                            continue;
                        }
                        // A door the edge may open takes it as floor does;
                        // any other door, or a cell kept, does not.
                        let door = doors.contains(q);
                        if door && opens && !guarded.contains(q) {
                            opened.insert(q);
                        } else if door || self.kept.contains(q) {
                            continue;
                        }
                        edged.insert(q);
                        shore.push(q);
                        ctx.terrain_mut().set(q, edge);
                    }
                }
            }
            shore.sort_by_key(|p| (p.y, p.x));
            ctx.emit(Lake { cells: body, wreath: shore });
        }
        // What a liquid made impassable leaves its area; one a body can
        // walk is floor of it still.
        let tables = ctx.tiles().tables();
        let mut gone = BitGrid::new(w, h);
        for p in self.wet.iter() {
            if ctx.terrain().get(p).is_some_and(|t| !tables.passable[t.index()]) {
                gone.insert(p);
            }
        }
        take_out_of_areas(ctx, |c| gone.contains(c));
        // So no opening says it joins what it no longer joins, or is a door
        // it no longer is: neither one under the liquid, nor one into an
        // area drowned whole, whose door may stand dry before the water.
        // Each is kept aside as `Unpublished`, so what lies behind a lock
        // is still read off the area graph as it was grown.
        let drowned: Vec<usize> = ctx.outputs().iter::<Area>().filter(|a| a.cells.is_empty()).map(|a| a.index).collect();
        let joins = |o: &Opening| !o.cells.iter().all(|c| gone.contains(*c)) && !drowned.contains(&o.areas.0) && !drowned.contains(&o.areas.1);
        let unpublished: Vec<Opening> = ctx.outputs().iter::<Opening>().filter(|o| !joins(o)).cloned().collect();
        ctx.outputs_mut().retain::<Opening>(joins);
        if !unpublished.is_empty() {
            ctx.emit(Unpublished(unpublished));
        }
        for o in ctx.outputs_mut().iter_mut::<Opening>() {
            if o.join == Join::Door && o.cells.iter().all(|c| opened.contains(*c)) {
                o.join = Join::Arch;
            }
        }
    }
}

impl Pass for Liquids {
    fn name(&self) -> &'static str {
        self.name
    }

    fn phase(&self) -> Phase {
        Phase::Structures
    }

    fn apply(&self, ctx: &mut BaseContext) -> Result<(), BuildError> {
        let total: u32 = self.liquids.iter().map(|kind| kind.weight).sum();
        let bounds = ctx.terrain().bounds();
        let (w, h) = (bounds.width, bounds.height);
        if total == 0 || w < SMALLEST + 2 || h < SMALLEST + 2 {
            return Ok(());
        }
        let mut ground = Ground::read(ctx, self.over);
        let mut canvases = self.canvases.clone();
        canvases.sort_by_key(|(cw, ch)| Reverse(cw * ch));
        for (cw, ch) in canvases {
            let Some(cells) = blob(ctx.rng(), cw.min(w - 2), ch.min(h - 2)) else { continue };
            let (bw, bh) = (cells.iter().map(|p| p.x).max().unwrap_or(0) + 1, cells.iter().map(|p| p.y).max().unwrap_or(0) + 1);
            for _ in 0..PLACEMENTS {
                let at = Point::new(ctx.rng().random_range(1..=w - 1 - bw), ctx.rng().random_range(1..=h - 1 - bh));
                if let Some(body) = ground.fit(&cells, at) {
                    ground.wet.union_with(&body);
                    break;
                }
            }
        }
        ground.pour(ctx, &self.liquids, self.edge_opens_doors);
        Ok(())
    }
}

/// The chance in a hundred that a vein's walk steps aside.
const VEIN_WANDERS_PCT: u32 = 30;

/// Wanders across the map from one edge to the opposite, dropping a blob of
/// a liquid every few steps. A blob is kept only where the dry floor stays
/// as joined as it was, so what is refused leaves the narrow fords across.
#[derive(Debug, Clone)]
pub struct Veins {
    /// A stable name, which keys its stream.
    pub name: &'static str,
    /// How many walks cross the map; none lays nothing.
    pub walks: u32,
    /// The fewest and most cells wide a blob is drawn.
    pub blob_w: (i32, i32),
    /// The fewest and most cells tall a blob is drawn.
    pub blob_h: (i32, i32),
    /// The fewest and most steps between two blobs.
    pub every: (u32, u32),
    /// What they are made of.
    pub liquid: LiquidKind,
}

impl Pass for Veins {
    fn name(&self) -> &'static str {
        self.name
    }

    fn phase(&self) -> Phase {
        Phase::Structures
    }

    fn apply(&self, ctx: &mut BaseContext) -> Result<(), BuildError> {
        let bounds = ctx.terrain().bounds();
        let (w, h) = (bounds.width, bounds.height);
        if self.walks == 0 || w < self.blob_w.1 + 4 || h < self.blob_h.1 + 4 {
            return Ok(());
        }
        let mut ground = Ground::read(ctx, LiquidsOver::Floor);
        for _ in 0..self.walks {
            let along_x = ctx.rng().random_range(0..2) == 0;
            let forward = if ctx.rng().random_range(0..2) == 0 { 1 } else { -1 };
            let (len, across) = if along_x { (w, h) } else { (h, w) };
            let mut side = ctx.rng().random_range(across / 4..=across * 3 / 4);
            let mut until = ctx.rng().random_range(self.every.0..=self.every.1);
            let mut along = if forward > 0 { 1 } else { len - 2 };
            while (1..len - 1).contains(&along) {
                if ctx.rng().random_range(0..100) < VEIN_WANDERS_PCT {
                    side = (side + if ctx.rng().random_range(0..2) == 0 { 1 } else { -1 }).clamp(2, across - 3);
                } else {
                    along += forward;
                }
                until = until.saturating_sub(1);
                if until > 0 {
                    continue;
                }
                until = ctx.rng().random_range(self.every.0..=self.every.1);
                let (cw, ch) = (ctx.rng().random_range(self.blob_w.0..=self.blob_w.1), ctx.rng().random_range(self.blob_h.0..=self.blob_h.1));
                let Some(cells) = blob(ctx.rng(), cw, ch) else { continue };
                let (bw, bh) = (cells.iter().map(|p| p.x).max().unwrap_or(0) + 1, cells.iter().map(|p| p.y).max().unwrap_or(0) + 1);
                let (x, y) = if along_x { (along, side) } else { (side, along) };
                let at = Point::new((x - bw / 2).clamp(1, w - 1 - bw), (y - bh / 2).clamp(1, h - 1 - bh));
                if let Some(body) = ground.fit(&cells, at) {
                    ground.wet.union_with(&body);
                }
            }
        }
        ground.pour(ctx, &[self.liquid], false);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accrete::tests::{accrete, rig};
    use crate::accrete::{Join, Opening};
    use crate::chain::Chain;
    use crate::loops::{LoopOrder, LoopPairs, OpenLoops};
    use crate::testing::{first_seeds, par_seeds, seeds};
    use atglyph_core::{GridRect, RunSeed};
    use atglyph_grid::{Footing, TileProps, TileRegistry};
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    /// The accretion rig's tiles with water and shallows, a chasm and its
    /// brink, and coals a body can walk.
    struct Rig {
        tiles: TileRegistry,
        wall: TileId,
        floor: TileId,
        door: TileId,
        water: TileId,
        shallow: TileId,
        chasm: TileId,
        brink: TileId,
        coals: TileId,
    }

    fn rigged() -> Rig {
        let base = rig();
        let mut tiles = base.tiles.clone();
        let water = tiles.register(TileProps::named("water").footing(Footing::Deep)).unwrap();
        let shallow = tiles.register(TileProps::floor("shallow")).unwrap();
        let chasm = tiles.register(TileProps::named("gap").footing(Footing::Drop)).unwrap();
        let brink = tiles.register(TileProps::floor("brink")).unwrap();
        let coals = tiles.register(TileProps::floor("coals")).unwrap();
        Rig { tiles, wall: base.wall, floor: base.floor, door: base.door, water, shallow, chasm, brink, coals }
    }

    /// A floor's worth of canvases, large lakes and ponds.
    const CANVASES: [(i32, i32); 8] = [(30, 26), (28, 24), (26, 22), (14, 10), (12, 9), (10, 8), (8, 6), (6, 5)];

    fn water_and_chasm(r: &Rig) -> Vec<LiquidKind> {
        vec![LiquidKind { tile: r.water, edge: Some((r.shallow, 2)), weight: 3 }, LiquidKind { tile: r.chasm, edge: Some((r.brink, 1)), weight: 2 }]
    }

    /// Today's plan of `liquids`: over the floor, the doors left.
    fn plan(liquids: Vec<LiquidKind>) -> Liquids {
        Liquids { name: "liquids", canvases: CANVASES.to_vec(), liquids, over: LiquidsOver::Floor, edge_opens_doors: false }
    }

    /// A floor grown at `seed`, with `liquids` laid over it by today's plan
    /// if any.
    fn laid(seed: u64, r: &Rig, liquids: Option<Vec<LiquidKind>>) -> BaseContext {
        laid_by(seed, r, liquids.map(plan))
    }

    /// A floor grown at `seed`, with `plan` laid over it if any.
    fn laid_by(seed: u64, r: &Rig, plan: Option<Liquids>) -> BaseContext {
        laid_from(seed, r, accrete(&rig(), 3), plan)
    }

    /// A floor grown at `seed` by `growth`, with `plan` laid over it if any.
    fn laid_from(seed: u64, r: &Rig, growth: crate::Accrete, plan: Option<Liquids>) -> BaseContext {
        let mut chain =
            Chain::new().then(growth).then(OpenLoops { door: r.door, min_detour: 20, max: 6, order: LoopOrder::LongestFirst, pairs: LoopPairs::OnePerPair });
        if let Some(plan) = plan {
            chain = chain.then(plan);
        }
        chain.run_retrying(|| BaseContext::blank(80, 50, r.tiles.clone(), r.wall), RunSeed(seed), 20).unwrap_or_else(|e| panic!("seed {seed}: {e}"))
    }

    fn wet_of(ctx: &BaseContext) -> BitGrid {
        let mut wet = BitGrid::new(ctx.terrain().width(), ctx.terrain().height());
        for lake in ctx.outputs().iter::<Lake>() {
            for c in &lake.cells {
                wet.insert(*c);
            }
        }
        wet
    }

    /// How many parts the passable cells no body covers are in.
    fn dry_parts(ctx: &BaseContext) -> usize {
        let mut dry = passable_cells(ctx);
        for p in wet_of(ctx).iter() {
            dry.set(p, false);
        }
        label_regions(&dry, |i| dry.get_idx(i), Steps::Four).count()
    }

    #[test]
    fn a_body_of_liquid_never_parts_the_dry_floor() {
        let r = rigged();
        par_seeds(seeds(0..48), |seed| {
            let ctx = laid(seed, &r, Some(water_and_chasm(&r)));
            assert!(ctx.outputs().first::<Lake>().is_some(), "seed {seed}: a floor this open takes a lake");
            assert_eq!(dry_parts(&ctx), 1, "seed {seed}: the dry floor is in one piece");
        });
    }

    #[test]
    fn a_body_crosses_rock_and_rooms_where_the_floor_stays_whole() {
        let r = rigged();
        // Over a span, since any one floor may lay its lakes inside a room.
        let crossed = first_seeds(0..24, 24).any(|seed| {
            let (before, after) = (laid(seed, &r, None), laid(seed, &r, Some(water_and_chasm(&r))));
            after.outputs().iter::<Lake>().any(|lake| {
                let rock = lake.cells.iter().any(|c| before.terrain().get(*c) == Some(r.wall));
                let rooms = before.outputs().iter::<Area>().filter(|a| a.cells.iter().any(|c| lake.cells.contains(c))).count();
                rock && rooms >= 2
            })
        });
        assert!(crossed, "some lake runs through a wall between two areas");
    }

    #[test]
    fn no_body_covers_an_opening_or_the_map_edge() {
        let r = rigged();
        par_seeds(seeds(0..48), |seed| {
            let ctx = laid(seed, &r, Some(water_and_chasm(&r)));
            let wet = wet_of(&ctx);
            for o in ctx.outputs().iter::<Opening>() {
                for c in &o.cells {
                    assert!(!wet.contains(*c), "seed {seed}: an opening at {c:?} went under");
                }
            }
            let inner = ctx.terrain().bounds().inflate(-1);
            assert!(wet.iter().all(|p| inner.contains(p)), "seed {seed}: a body reached the edge");
        });
    }

    #[test]
    fn an_area_keeps_floor_under_a_body_over_the_floor_and_its_cells_stay_true_under_either() {
        let r = rigged();
        par_seeds(seeds(0..48), |seed| {
            for over in [LiquidsOver::Floor, LiquidsOver::Anything] {
                let ctx = laid_by(seed, &r, Some(Liquids { over, ..plan(water_and_chasm(&r)) }));
                let tables = ctx.tiles().tables();
                for area in ctx.outputs().iter::<Area>() {
                    if over == LiquidsOver::Floor {
                        assert!(!area.cells.is_empty(), "seed {seed}, {over:?}: area {} lost all its floor", area.index);
                    }
                    assert!(
                        area.cells.iter().all(|c| ctx.terrain().get(*c).is_some_and(|t| tables.passable[t.index()])),
                        "seed {seed}, {over:?}: area {} holds a cell under liquid",
                        area.index
                    );
                }
            }
        });
    }

    /// A corridor running east to a door and a room three cells square
    /// behind it, each its own area: a body over the room and its door
    /// leaves the rest of the corridor joined, and a body over the
    /// corridor's middle parts it.
    fn corridor_and_room(r: &Rig) -> BaseContext {
        let mut ctx = BaseContext::blank(31, 11, r.tiles.clone(), r.wall);
        let corridor: Vec<Point> = (1..25).map(|x| Point::new(x, 5)).collect();
        let room: Vec<Point> = (26..29).flat_map(|x| (4..7).map(move |y| Point::new(x, y))).collect();
        for (index, cells) in [(0usize, corridor), (1, room)] {
            for c in &cells {
                ctx.terrain_mut().set(*c, r.floor);
            }
            let bounds = crate::accrete::bounds_of(&cells);
            ctx.emit(Area { index, shape: "piece".into(), district: "all".into(), cells, bounds, inner: bounds, entries: None });
        }
        let door = Point::new(25, 5);
        ctx.terrain_mut().set(door, r.door);
        ctx.emit(Opening { cells: vec![door], facing: atglyph_core::Direction::East, areas: (0, 1), join: Join::Door });
        ctx
    }

    /// The cells of [`corridor_and_room`]'s room.
    fn the_room() -> impl Iterator<Item = Point> {
        (26..29).flat_map(|x| (4..7).map(move |y| Point::new(x, y)))
    }

    /// [`corridor_and_room`] with one canvas of water laid over it by `over`
    /// at `seed`.
    fn poured(r: &Rig, over: LiquidsOver, seed: u64) -> BaseContext {
        let mut ctx = corridor_and_room(r);
        let water = vec![LiquidKind { tile: r.water, edge: None, weight: 1 }];
        Chain::new().then(Liquids { canvases: vec![(8, 7)], over, ..plan(water) }).run(&mut ctx, RunSeed(seed)).unwrap();
        ctx
    }

    #[test]
    fn a_body_over_anything_may_drown_a_small_room_whole_while_the_dry_floor_stays_joined() {
        let r = rigged();
        par_seeds(seeds(0..64), |seed| {
            for over in [LiquidsOver::Floor, LiquidsOver::Anything] {
                let ctx = poured(&r, over, seed);
                assert_eq!(dry_parts(&ctx), 1, "seed {seed}, {over:?}: the dry floor is in one piece");
                let room = ctx.outputs().iter::<Area>().find(|a| a.index == 1).expect("the room stays published at its index");
                if room.cells.is_empty() {
                    assert_eq!(over, LiquidsOver::Anything, "seed {seed}: a body over the floor drowned the room whole");
                    assert!(the_room().all(|c| ctx.terrain().get(c) == Some(r.water)), "seed {seed}: the room left no floor and is not all under water");
                    assert_eq!((room.bounds, room.inner), (GridRect::new(0, 0, 0, 0), GridRect::new(0, 0, 0, 0)), "seed {seed}: a drowned room's rectangles");
                }
            }
        });
        // Over a span, since one canvas over a map mostly of rock lands on
        // the room on few seeds.
        let drowned = first_seeds(0..64, 64).any(|seed| poured(&r, LiquidsOver::Anything, seed).outputs().iter::<Area>().any(|a| a.cells.is_empty()));
        assert!(drowned, "no body over anything drowned the room whole in 64 seeds");
    }

    #[test]
    fn a_room_drowned_behind_a_dry_door_is_joined_by_no_opening_and_left_out_of_the_survey_and_its_requirements() {
        use crate::passes::StartPoint;
        use crate::survey::{AreaFacts, Require, Survey, Surveyed};
        let r = rigged();
        let door = Point::new(25, 5);
        /// A body over anything laid on the room and nothing else, its door
        /// left dry, as a drawn blob rarely lies.
        struct OverTheRoom(TileId);
        impl Pass for OverTheRoom {
            fn name(&self) -> &'static str {
                "over the room"
            }
            fn phase(&self) -> Phase {
                Phase::Structures
            }
            fn apply(&self, ctx: &mut BaseContext) -> Result<(), BuildError> {
                let mut ground = Ground::read(ctx, LiquidsOver::Anything);
                let room: Vec<Point> = (0..3).flat_map(|x| (0..3).map(move |y| Point::new(x, y))).collect();
                let body = ground.fit(&room, Point::new(26, 4)).expect("the corridor stays joined");
                ground.wet.union_with(&body);
                ground.pour(ctx, &[LiquidKind { tile: self.0, edge: None, weight: 1 }], false);
                Ok(())
            }
        }
        let mut ctx = corridor_and_room(&r);
        Chain::new().then(OverTheRoom(r.water)).run(&mut ctx, RunSeed(0)).unwrap();
        assert_eq!(ctx.terrain().get(door), Some(r.door), "the door stands dry");
        assert!(ctx.outputs().iter::<Area>().find(|a| a.index == 1).is_some_and(|a| a.cells.is_empty()), "the room is drowned whole");
        assert!(ctx.outputs().iter::<Opening>().all(|o| o.areas != (0, 1)), "the door into the drowned room is published no more");
        // Surveyed even with the opening published again, as a game's own
        // pass might, so the survey keeps it out by itself.
        ctx.emit(Opening { cells: vec![door], facing: atglyph_core::Direction::East, areas: (0, 1), join: Join::Door });
        ctx.emit(StartPoint(Point::new(1, 5)));
        Chain::new().then(Survey).run(&mut ctx, RunSeed(0)).unwrap();
        let s = ctx.outputs().first::<Surveyed>().expect("surveyed").clone();
        let none = AreaFacts { openings: 0, dead_end: false, chokepoint: false, junction: false, seclusion: u32::MAX };
        assert_eq!(s.areas[1], none, "the drowned room");
        assert!(!s.areas[0].dead_end, "the corridor has no way into another area left");
        assert_eq!(s.loops, 0, "one area with cells and no opening between two such");
        let require = |pieces: u32, dead_end_pct: u32| Require { open_pct: (0, 100), areas: vec![("piece".into(), pieces)], loops: 0, dead_end_pct, route: 0 };
        let err = Chain::new().then(require(2, 100)).run(&mut ctx, RunSeed(0)).unwrap_err();
        assert!(err.reason.contains("1 areas drawn by \"piece\""), "{}", err.reason);
        Chain::new().then(require(1, 0)).run(&mut ctx, RunSeed(0)).unwrap();
    }

    /// A corridor along row 2 and, apart from it, a room three cells square:
    /// two regions.
    fn corridor_beside_a_room(r: &Rig) -> (BaseContext, Vec<Point>) {
        let mut ctx = BaseContext::blank(16, 10, r.tiles.clone(), r.wall);
        let room: Vec<Point> = (1..4).flat_map(|x| (5..8).map(move |y| Point::new(x, y))).collect();
        for c in (1..13).map(|x| Point::new(x, 2)).chain(room.iter().copied()) {
            ctx.terrain_mut().set(c, r.floor);
        }
        (ctx, room)
    }

    fn grid_of(ctx: &BaseContext, cells: impl IntoIterator<Item = Point>) -> BitGrid {
        let mut grid = BitGrid::new(ctx.terrain().width(), ctx.terrain().height());
        for c in cells {
            grid.insert(c);
        }
        grid
    }

    #[test]
    fn a_body_that_drowns_a_whole_region_is_refused_even_where_it_parts_another_so_the_count_holds() {
        let r = rigged();
        let (ctx, room) = corridor_beside_a_room(&r);
        let ground = Ground::read(&ctx, LiquidsOver::Anything);
        assert_eq!(ground.regions.count(), 2, "the corridor and the room");
        // The room drowned and the corridor parted: two regions still, so
        // only each region keeping a cell refuses it.
        let both = grid_of(&ctx, room.iter().copied().chain([Point::new(6, 2)]));
        let mut after = ground.open.clone();
        for p in both.iter() {
            after.set(p, false);
        }
        assert_eq!(label_regions(&after, |i| after.get_idx(i), Steps::Four).count(), 2, "the count alone would pass it");
        assert!(!ground.keeps_whole(&both), "the room is gone and the corridor in two");
        assert!(!ground.keeps_whole(&grid_of(&ctx, room.iter().copied())), "the room alone is a region drowned whole");
        assert!(ground.keeps_whole(&grid_of(&ctx, [Point::new(1, 2)])), "the corridor's end leaves both regions joined");
    }

    #[test]
    fn a_blob_over_anything_is_laid_whole_in_rock_or_cut_off_from_the_floor_by_what_is_kept() {
        let r = rigged();
        // A room down the west side, and a stamp whose ring is a band of
        // kept cells, columns 8 to 10, down the middle.
        let mut ctx = BaseContext::blank(20, 12, r.tiles.clone(), r.wall);
        for x in 1..6 {
            for y in 1..9 {
                ctx.terrain_mut().set(Point::new(x, y), r.floor);
            }
        }
        ctx.emit(crate::prefab::Stamped { bounds: GridRect::new(9, 1, 1, 10), marks: Vec::new(), prefab: None });
        let anything = Ground::read(&ctx, LiquidsOver::Anything);
        let floor = Ground::read(&ctx, LiquidsOver::Floor);

        // Four by four in rock alone: laid over anything, not over the floor.
        let square: Vec<Point> = (0..4).flat_map(|x| (0..4).map(move |y| Point::new(x, y))).collect();
        let rock = anything.fit(&square, Point::new(12, 4)).expect("a blob in rock alone is laid over anything");
        assert_eq!(rock.iter().count(), 16, "the whole blob");
        assert!(floor.fit(&square, Point::new(12, 4)).is_none(), "over the floor a blob must lie over some floor");

        // Eleven by four from the room's east edge across the band: the
        // part past the band touches no floor and is laid with the rest.
        let wide: Vec<Point> = (0..11).flat_map(|x| (0..4).map(move |y| Point::new(x, y))).collect();
        let body = anything.fit(&wide, Point::new(4, 3)).expect("the room stays joined round it");
        let blob = grid_of(&ctx, wide.iter().map(|c| *c + Point::new(4, 3)));
        let expect: Vec<Point> = blob.iter().filter(|p| !(8..11).contains(&p.x)).collect();
        assert_eq!(body.iter().collect::<Vec<_>>(), expect, "the blob but the kept band, nothing trimmed");
        assert!(body.contains(Point::new(14, 6)), "past the band");
        let trimmed = floor.fit(&wide, Point::new(4, 3));
        assert!(trimmed.is_none_or(|b| !b.contains(Point::new(14, 6))), "over the floor what lies away from it is trimmed");
    }

    #[test]
    fn a_blob_over_anything_wholly_in_rock_is_laid_and_spends_its_canvas() {
        let r = rigged();
        let before = corridor_and_room(&r).terrain().clone();
        let in_rock = |ctx: &BaseContext| ctx.outputs().iter::<Lake>().any(|l| l.cells.iter().all(|c| before.get(*c) == Some(r.wall)));
        par_seeds(seeds(0..64), |seed| {
            let ctx = poured(&r, LiquidsOver::Floor, seed);
            assert!(!in_rock(&ctx), "seed {seed}: a body over the floor lay in rock alone");
        });
        // One canvas, so a lake wholly in rock is the one its canvas laid,
        // where before it was tried again until it lay over floor. Over a
        // span, since the corridor and the room are not all of the map.
        let laid = first_seeds(0..64, 64).any(|seed| in_rock(&poured(&r, LiquidsOver::Anything, seed)));
        assert!(laid, "no blob over anything lay in rock alone in 64 seeds");
    }

    /// The vault below [`drowned_hub`]'s room, behind its lock.
    fn the_vault() -> impl Iterator<Item = Point> {
        (2..7).flat_map(|x| (12..15).map(move |y| Point::new(x, y)))
    }

    /// The cells of [`drowned_hub`]'s room, area 1.
    fn the_side_room() -> impl Iterator<Item = Point> {
        (1..13).flat_map(|x| (1..11).map(move |y| Point::new(x, y))).filter(|p| !((5..9).contains(&p.x) && p.y < 8))
    }

    /// Area 0, where growth began, a hall drowned whole by water over
    /// anything; area 1, a room beside it through a door, with a chasm in
    /// it walked round below; and area 2, a vault below the room behind a
    /// lock. Then `more`.
    fn drowned_hub(r: &Rig, more: impl FnOnce(Chain) -> Chain) -> Result<BaseContext, BuildError> {
        /// Water over anything laid on the first area and nothing else.
        struct DrownTheFirst(TileId);
        impl Pass for DrownTheFirst {
            fn name(&self) -> &'static str {
                "drown the first"
            }
            fn phase(&self) -> Phase {
                Phase::Structures
            }
            fn apply(&self, ctx: &mut BaseContext) -> Result<(), BuildError> {
                let mut ground = Ground::read(ctx, LiquidsOver::Anything);
                let hall: Vec<Point> = ctx.outputs().iter::<Area>().find(|a| a.index == 0).expect("a first area").cells.clone();
                let body = ground.fit(&hall, Point::new(0, 0)).expect("the rest stays joined");
                ground.wet.union_with(&body);
                ground.pour(ctx, &[LiquidKind { tile: self.0, edge: None, weight: 1 }], false);
                Ok(())
            }
        }
        let mut ctx = BaseContext::blank(24, 16, r.tiles.clone(), r.wall);
        let hall: Vec<Point> = (14..22).flat_map(|x| (1..11).map(move |y| Point::new(x, y))).collect();
        let room: Vec<Point> = the_side_room().collect();
        for (index, cells) in [(0usize, hall), (1, room), (2, the_vault().collect())] {
            for c in &cells {
                ctx.terrain_mut().set(*c, r.floor);
            }
            let bounds = crate::accrete::bounds_of(&cells);
            ctx.emit(Area { index, shape: "piece".into(), district: "all".into(), cells, bounds, inner: bounds, entries: None });
        }
        for c in (5..9).flat_map(|x| (1..8).map(move |y| Point::new(x, y))) {
            ctx.terrain_mut().set(c, r.chasm);
        }
        let (door, lock) = (Point::new(13, 5), Point::new(4, 11));
        ctx.terrain_mut().set(door, r.door);
        ctx.terrain_mut().set(lock, r.tiles.id("locked").expect("registered by the rig"));
        ctx.emit(Opening { cells: vec![door], facing: atglyph_core::Direction::East, areas: (1, 0), join: Join::Door });
        ctx.emit(Opening { cells: vec![lock], facing: atglyph_core::Direction::South, areas: (1, 2), join: Join::Locked(5) });
        more(Chain::new().then(DrownTheFirst(r.water))).run(&mut ctx, RunSeed(1))?;
        Ok(ctx)
    }

    #[test]
    fn a_place_whose_first_area_drowned_whole_still_lays_its_wall_stairs_and_its_bridges() {
        let r = rigged();
        let ctx = drowned_hub(&r, |chain| {
            let bridges = crate::Bridges {
                name: "bridges",
                across: r.chasm,
                tile: r.brink,
                shortest: 3,
                longest: 40,
                worth: crate::BridgeWorth::Ratio { across: (0, 0), down: (0, 0) },
                detour: 0,
                flanks: crate::BridgeFlanks::LiquidOrSolid,
            };
            let stairs = crate::dungeon::WallStairs { entry: Point::new(1, 1), exit: Some(Point::new(12, 10)), stair: r.floor, flank: None, apart: 5 };
            chain.then(bridges).then(stairs)
        })
        .expect("the stairs find their walls");
        assert!(ctx.outputs().iter::<Area>().any(|a| a.index == 0 && a.cells.is_empty()), "the first area drowned whole");
        assert!(ctx.outputs().first::<crate::Bridge>().is_some(), "a bridge crosses the chasm in the room");
    }

    #[test]
    fn a_lock_still_marks_what_lies_behind_it_when_the_first_area_drowned_whole() {
        let r = rigged();
        let ctx = drowned_hub(&r, |chain| chain).unwrap();
        let barred = painted_or_locked(&ctx);
        assert!(the_vault().all(|c| barred.contains(c)), "the vault lies behind its lock");
        assert!(!the_side_room().any(|c| barred.contains(c)), "the room beside the drowned hall is reached without a key");
    }

    #[test]
    fn blobs_within_four_cells_are_one_body_of_one_liquid() {
        let r = rigged();
        par_seeds(seeds(0..48), |seed| {
            let ctx = laid(seed, &r, Some(water_and_chasm(&r)));
            let lakes: Vec<&Lake> = ctx.outputs().iter::<Lake>().collect();
            for (i, a) in lakes.iter().enumerate() {
                let tile = ctx.terrain().get(a.cells[0]);
                assert!(a.cells.iter().all(|c| ctx.terrain().get(*c) == tile), "seed {seed}: a body of two liquids");
                for b in &lakes[i + 1..] {
                    let near = a.cells.iter().any(|p| b.cells.iter().any(|q| geometry::chebyshev(*p, *q) <= ONE_BODY));
                    assert!(!near, "seed {seed}: two bodies within {ONE_BODY} cells");
                }
            }
        });
    }

    #[test]
    fn an_edge_lies_on_open_floor_within_its_width_of_the_body() {
        let r = rigged();
        par_seeds(seeds(0..48), |seed| {
            let before = laid(seed, &r, None);
            let ctx = laid(seed, &r, Some(water_and_chasm(&r)));
            let tables = ctx.tiles().tables();
            for lake in ctx.outputs().iter::<Lake>() {
                let (edge, width) = if ctx.terrain().get(lake.cells[0]) == Some(r.water) { (r.shallow, 2) } else { (r.brink, 1) };
                for c in &lake.wreath {
                    assert_eq!(ctx.terrain().get(*c), Some(edge), "seed {seed}: the edge at {c:?}");
                    assert!(before.terrain().get(*c).is_some_and(|t| tables.passable[t.index()]), "seed {seed}: an edge on rock at {c:?}");
                    let close = lake.cells.iter().any(|p| (p.x - c.x).pow(2) + (p.y - c.y).pow(2) <= width * width);
                    assert!(close, "seed {seed}: an edge beyond its width at {c:?}");
                }
            }
        });
    }

    #[test]
    fn a_body_over_anything_may_cover_rock_and_still_leaves_the_dry_floor_joined() {
        let r = rigged();
        let beside_dry = AtomicUsize::new(0);
        par_seeds(seeds(0..48), |seed| {
            let before = laid(seed, &r, None);
            let ctx = laid_by(seed, &r, Some(Liquids { over: LiquidsOver::Anything, ..plan(water_and_chasm(&r)) }));
            assert!(ctx.outputs().first::<Lake>().is_some(), "seed {seed}: a floor this open takes a lake");
            assert_eq!(dry_parts(&ctx), 1, "seed {seed}: the dry floor is in one piece");
            // Rock under a body with dry floor beside it, which a body
            // over the floor alone never leaves.
            let wet = wet_of(&ctx);
            let mut dry = passable_cells(&ctx);
            for p in wet.iter() {
                dry.set(p, false);
            }
            let found = wet.iter().any(|c| before.terrain().get(c) == Some(r.wall) && geometry::square(c, 1).any(|q| dry.contains(q)));
            beside_dry.fetch_add(usize::from(found), Relaxed);
        });
        assert!(beside_dry.into_inner() > 0, "some body lies over rock beside floor it leaves dry");
    }

    #[test]
    fn a_body_over_anything_may_cover_an_opening_which_is_then_published_no_more() {
        let r = rigged();
        let covered = AtomicUsize::new(0);
        par_seeds(seeds(0..48), |seed| {
            let before = laid(seed, &r, None);
            let ctx = laid_by(seed, &r, Some(Liquids { over: LiquidsOver::Anything, ..plan(water_and_chasm(&r)) }));
            let wet = wet_of(&ctx);
            let under = before.outputs().iter::<Opening>().filter(|o| o.cells.iter().all(|c| wet.contains(*c))).count();
            covered.fetch_add(under, Relaxed);
            for o in ctx.outputs().iter::<Opening>() {
                assert!(!o.cells.iter().all(|c| wet.contains(*c)), "seed {seed}: an opening at {:?} under a body is still published", o.cells[0]);
            }
        });
        assert!(covered.into_inner() > 0, "some body covers an opening");
    }

    #[test]
    fn a_body_s_edge_over_a_door_lies_on_it_as_on_floor() {
        let r = rigged();
        let opened = AtomicUsize::new(0);
        par_seeds(seeds(0..48), |seed| {
            let before = laid(seed, &r, None);
            let anything = || Liquids { over: LiquidsOver::Anything, ..plan(water_and_chasm(&r)) };
            let opens = laid_by(seed, &r, Some(Liquids { edge_opens_doors: true, ..anything() }));
            let keeps = laid_by(seed, &r, Some(anything()));
            for (ctx, open) in [(&opens, true), (&keeps, false)] {
                let wet = wet_of(ctx);
                let reached = |c: Point| {
                    ctx.outputs().iter::<Lake>().any(|lake| {
                        let width = if ctx.terrain().get(lake.cells[0]) == Some(r.water) { 2 } else { 1 };
                        lake.cells.iter().any(|p| (p.x - c.x).pow(2) + (p.y - c.y).pow(2) <= width * width)
                    })
                };
                for o in before.outputs().iter::<Opening>().filter(|o| o.join == Join::Door) {
                    let c = o.cells[0];
                    if wet.contains(c) || !reached(c) {
                        continue;
                    }
                    // The edge of the first body whose wreath holds it, as
                    // the first edge laid on a cell keeps it.
                    let shore = ctx.outputs().iter::<Lake>().find(|lake| lake.wreath.contains(&c));
                    let edge = shore.map(|lake| if ctx.terrain().get(lake.cells[0]) == Some(r.water) { r.shallow } else { r.brink });
                    let (tile, join) = if open { (edge, Join::Arch) } else { (Some(r.door), Join::Door) };
                    assert!(open == shore.is_some(), "seed {seed}: the door at {c:?} in a wreath, opened {open}");
                    assert_eq!(ctx.terrain().get(c), tile, "seed {seed}: the door at {c:?}, opened {open}");
                    // An opening into an area drowned whole is published
                    // no more, its door left as it is.
                    let drowned = |a: usize| ctx.outputs().iter::<Area>().any(|area| area.index == a && area.cells.is_empty());
                    let join = (!drowned(o.areas.0) && !drowned(o.areas.1)).then_some(join);
                    let now = ctx.outputs().iter::<Opening>().find(|n| n.cells == o.cells).map(|n| n.join);
                    assert_eq!(now, join, "seed {seed}: the opening at {c:?}, opened {open}");
                    opened.fetch_add(usize::from(open), Relaxed);
                }
            }
        });
        assert!(opened.into_inner() > 0, "some edge reaches a door");
    }

    #[test]
    fn a_body_over_anything_never_opens_a_way_round_a_lock_nor_lies_beside_one() {
        use crate::accrete::Rectangle;
        let r = rigged();
        // Growth with rooms joined by a lock among its pieces.
        let growth = || {
            let base = rig();
            let mut growth = accrete(&base, 3);
            growth.shapes.push(Box::new(Rectangle { name: "vault".into(), w: (5, 8), h: (5, 7), join: Join::Locked(5) }));
            let vault = growth.shapes.len() - 1;
            for d in &mut growth.districts {
                d.shapes.push((vault, 2));
            }
            growth.locked = base.tiles.id("locked").expect("registered by the rig");
            growth
        };
        // Walkable, edged with walkable shallows, opening doors: the most a
        // body could open.
        let coals = vec![LiquidKind { tile: r.coals, edge: Some((r.shallow, 2)), weight: 1 }];
        let plan = Liquids { over: LiquidsOver::Anything, edge_opens_doors: true, ..plan(coals) };
        let locked = AtomicUsize::new(0);
        par_seeds(seeds(0..48), |seed| {
            let before = laid_from(seed, &r, growth(), None);
            let ctx = laid_from(seed, &r, growth(), Some(plan.clone()));
            let locks = lock_cells(&ctx);
            if locks.is_clear() {
                return;
            }
            locked.fetch_add(1, Relaxed);
            // What a walker without the key reaches from the first area,
            // before the liquids and after.
            let walk = |c: &BaseContext| {
                let mut open = passable_cells(c);
                for p in locks.iter() {
                    open.set(p, false);
                }
                let start = before.outputs().iter::<Area>().find(|a| a.index == 0).expect("a first area").cells[0];
                let parts = label_regions(&open, |i| open.get_idx(i), Steps::Four);
                let mut reached = BitGrid::new(open.width(), open.height());
                let first = parts.label(start).expect("the first area's cell stays walkable");
                for p in open.iter().filter(|p| parts.label(*p) == Some(first)) {
                    reached.insert(p);
                }
                reached
            };
            let (was, now) = (walk(&before), walk(&ctx));
            for p in passable_cells(&before).iter().filter(|p| !locks.contains(*p) && !was.contains(*p)) {
                assert!(!now.contains(p), "seed {seed}: {p:?} behind a lock is reached without the key");
            }
            let wet = wet_of(&ctx);
            let shore: Vec<Point> = ctx.outputs().iter::<Lake>().flat_map(|l| l.wreath.iter().copied()).collect();
            for p in locks.iter().flat_map(|c| geometry::square(c, 1)) {
                assert!(!wet.contains(p) && !shore.contains(&p), "seed {seed}: {p:?} beside a lock is under a body or its edge");
            }
        });
        assert!(locked.into_inner() > 0, "some floor grows a lock");

        // A door beside a lock, which no grown floor above happens to have:
        // two open halls either side of a wall, joined by a lock and, just
        // below it, a door.
        let (lock_at, door_at) = (Point::new(20, 10), Point::new(20, 11));
        let lock_tile = r.tiles.id("locked").expect("registered by the rig");
        let mut reached = 0;
        for seed in 0..32 {
            let mut ctx = BaseContext::blank(40, 30, r.tiles.clone(), r.wall);
            for (index, xs) in [(0usize, 1..20), (1, 21..39)] {
                let cells: Vec<Point> = xs.flat_map(|x| (1..29).map(move |y| Point::new(x, y))).collect();
                for c in &cells {
                    ctx.terrain_mut().set(*c, r.floor);
                }
                let bounds = crate::accrete::bounds_of(&cells);
                ctx.emit(Area { index, shape: "hall".into(), district: "all".into(), cells, bounds, inner: bounds, entries: None });
            }
            ctx.terrain_mut().set(lock_at, lock_tile);
            ctx.terrain_mut().set(door_at, r.door);
            ctx.emit(Opening { cells: vec![lock_at], facing: atglyph_core::Direction::East, areas: (0, 1), join: Join::Locked(5) });
            ctx.emit(Opening { cells: vec![door_at], facing: atglyph_core::Direction::East, areas: (0, 1), join: Join::Door });
            let walkable = Liquids { canvases: vec![(30, 26), (20, 14)], ..plan.clone() };
            Chain::new().then(walkable).run(&mut ctx, RunSeed(seed)).unwrap();
            let near = wet_of(&ctx).iter().any(|p| (p.x - door_at.x).pow(2) + (p.y - door_at.y).pow(2) <= 4);
            reached += usize::from(near);
            assert_eq!(ctx.terrain().get(door_at), Some(r.door), "seed {seed}: the door beside the lock took the edge");
        }
        assert!(reached > 0, "some body lies within its edge of the door");
    }

    #[test]
    fn walkable_liquid_counts_as_wet_for_the_dry_floor_test() {
        let r = rigged();
        par_seeds(seeds(0..48), |seed| {
            let ctx = laid(seed, &r, Some(vec![LiquidKind { tile: r.coals, edge: None, weight: 1 }]));
            assert!(ctx.outputs().first::<Lake>().is_some(), "seed {seed}: it laid some");
            assert_eq!(dry_parts(&ctx), 1, "seed {seed}: no way between dry cells needs the coals");
        });
    }

    #[test]
    fn a_canvas_with_nowhere_to_lie_is_dropped_and_the_place_still_builds() {
        let r = rigged();
        let liquids = plan(water_and_chasm(&r));
        let mut solid = BaseContext::blank(40, 30, r.tiles.clone(), r.wall);
        Chain::new().then(liquids.clone()).run(&mut solid, RunSeed(1)).unwrap();
        assert!(solid.outputs().first::<Lake>().is_none(), "no floor, no lake");
        let mut tiny = BaseContext::blank(4, 4, r.tiles.clone(), r.wall);
        Chain::new().then(liquids).run(&mut tiny, RunSeed(1)).unwrap();
    }

    #[test]
    fn veins_lay_their_liquid_and_never_part_the_floor() {
        let r = rigged();
        let lava = LiquidKind { tile: r.chasm, edge: None, weight: 1 };
        let mut laid = 0;
        for seed in 0..32 {
            let base = rig();
            let veins = Veins { name: "veins", walks: 2, blob_w: (6, 14), blob_h: (4, 9), every: (6, 10), liquid: lava };
            let chain = Chain::new()
                .then(accrete(&base, 3))
                .then(OpenLoops { door: r.door, min_detour: 20, max: 6, order: LoopOrder::LongestFirst, pairs: LoopPairs::OnePerPair })
                .then(veins);
            let ctx = chain.run_retrying(|| BaseContext::blank(80, 50, r.tiles.clone(), r.wall), RunSeed(seed), 20).unwrap();
            laid += ctx.terrain().iter().filter(|(_, t)| *t == r.chasm).count();
            assert_eq!(dry_parts(&ctx), 1, "seed {seed}: the veins parted the floor");
        }
        assert!(laid > 0, "no vein was laid over thirty-two floors");
    }

    #[test]
    fn the_same_seed_lays_the_same_liquids() {
        let r = rigged();
        let (a, b) = (laid(7, &r, Some(water_and_chasm(&r))), laid(7, &r, Some(water_and_chasm(&r))));
        assert!(a.terrain().iter().eq(b.terrain().iter()), "the same seed, the same map");
    }
}
