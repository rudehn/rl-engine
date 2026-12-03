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
//! [`LiquidsOver::Anything`] is Brogue's own rule: a body lies over rock
//! and openings alike, and may drown a room whole, as long as the dry floor
//! stays joined.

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
use crate::lakes::{Lake, kept_dry, kept_from_building, painted_or_locked, passable_cells, take_out_of_areas, ways};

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
    /// before. An opening a body covers whole with a liquid nobody walks
    /// is no way between its areas any more, and is published no more.
    /// Nothing else is asked of the areas, so a body may drown one whole,
    /// as a Brogue lake fills a room: the [`Area`] stays published at its
    /// index, since openings and the survey name it by that, with no
    /// cells, and its [`Room`](crate::dungeon::Room) is dropped.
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
    /// `blob` laid with its corner at `at`, bent round what no body covers
    /// and, over the floor, with the rock it may not take trimmed off, if
    /// the floor stays whole under it. Bent rather than refused, since a
    /// blob the size of a few rooms nearly always lies over a doorway
    /// somewhere; one that leaves that doorway cut off is refused by the
    /// test of the floor.
    fn fit(&self, blob: &[Point], at: Point) -> Option<BitGrid> {
        let (w, h) = (self.open.width(), self.open.height());
        let mut laid = BitGrid::new(w, h);
        for p in blob.iter().map(|c| *c + at).filter(|p| !self.kept.contains(*p)) {
            laid.insert(p);
        }
        let under = |q: Point| laid.contains(q) || self.wet.contains(q);
        let stays = |p: Point| {
            self.over == LiquidsOver::Anything || self.passable.contains(p) || geometry::square(p, 1).all(|q| !self.passable.contains(q) || under(q))
        };
        // What stays and is joined to floor under it: a tongue of it lost
        // in solid rock is nothing anyone would see.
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
    /// were: in as many parts, each region keeping a cell. Taking cells
    /// away only parts regions, so a region gone whole while another is
    /// parted in two would leave the count the same.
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
        let parts = label_regions(&after, |i| after.get_idx(i), Steps::Four);
        if parts.count() != self.regions.count() {
            return false;
        }
        let mut kept = vec![false; self.regions.count()];
        for i in after.iter_indices() {
            if let Some(region) = self.regions.label_idx(i) {
                kept[region as usize - 1] = true;
            }
        }
        if kept.contains(&false) {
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
        // it no longer is.
        ctx.outputs_mut().retain::<Opening>(|o| !o.cells.iter().all(|c| gone.contains(*c)));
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
    use atglyph_core::RunSeed;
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

    #[test]
    fn a_body_over_anything_may_drown_a_small_room_whole_while_the_dry_floor_stays_joined() {
        let r = rigged();
        let water = vec![LiquidKind { tile: r.water, edge: None, weight: 1 }];
        let mut drowned = 0;
        for seed in 0..64 {
            for over in [LiquidsOver::Floor, LiquidsOver::Anything] {
                let mut ctx = corridor_and_room(&r);
                let liquids = Liquids { canvases: vec![(8, 7)], over, ..plan(water.clone()) };
                Chain::new().then(liquids).run(&mut ctx, RunSeed(seed)).unwrap();
                assert_eq!(dry_parts(&ctx), 1, "seed {seed}, {over:?}: the dry floor is in one piece");
                let room = ctx.outputs().iter::<Area>().find(|a| a.index == 1).expect("the room stays published at its index");
                if room.cells.is_empty() {
                    assert_eq!(over, LiquidsOver::Anything, "seed {seed}: a body over the floor drowned the room whole");
                    assert!(
                        (26..29).flat_map(|x| (4..7).map(move |y| Point::new(x, y))).all(|c| ctx.terrain().get(c) == Some(r.water)),
                        "seed {seed}: the room left no floor and is not all under water"
                    );
                    drowned += 1;
                }
            }
        }
        assert!(drowned > 0, "no body over anything drowned the room whole in 64 seeds");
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
                    let now = ctx.outputs().iter::<Opening>().find(|n| n.cells == o.cells).map(|n| n.join);
                    assert_eq!(now, Some(join), "seed {seed}: the opening at {c:?}, opened {open}");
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
