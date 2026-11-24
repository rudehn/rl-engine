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
//! Rock goes under a body only where every open cell beside it, corners too,
//! is under the body as well. So a lake eats the wall between two rooms it
//! covers both sides of, and never opens a new way, or a diagonal past a
//! corner, between floor it leaves dry.

use std::cmp::Reverse;
use std::collections::VecDeque;

use atglyph_core::{Grid, Grid2D, Point, Steps, geometry};
use atglyph_grid::region::label_regions;
use atglyph_grid::{BitGrid, TileId};
use rand::Rng;

use crate::accrete::Area;
use crate::chain::{BuildError, Pass, Phase};
use crate::context::BaseContext;
use crate::lakes::{Lake, kept_dry, passable_cells, take_out_of_areas, ways};

/// How many places a blob is tried at before it is given up.
const PLACEMENTS: u32 = 20;
/// How many blobs are drawn for a canvas before it is given up.
const DRAWS: u32 = 8;
/// The share of a canvas seeded before the automaton runs.
const SEEDED_PCT: u32 = 55;
/// How many rounds the automaton runs.
const ROUNDS: u32 = 5;
/// How many of its eight neighbours bring an empty cell to life.
const BORN: u8 = 5;
/// How many of its eight neighbours keep a live cell alive.
const SURVIVES: u8 = 4;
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
/// ways in and out, which then never land in a liquid. It keeps off what
/// [`Lakes`](crate::Lakes) keeps off: every opening and the cells beside it,
/// a stamp and the ring round it, what lies behind a lock, and the map's
/// edge. A liquid a body can walk still counts as wet here, so the way
/// between any two dry cells never has to cross one.
#[derive(Debug, Clone)]
pub struct Liquids {
    /// A stable name, which keys its stream.
    pub name: &'static str,
    /// The `(width, height)` of each blob to try for.
    pub canvases: Vec<(i32, i32)>,
    /// What a body may be.
    pub liquids: Vec<LiquidKind>,
}

/// One blob of a canvas, its cells from its own corner, or `None` if the
/// automaton leaves nothing wide and tall enough.
fn blob(rng: &mut impl Rng, w: i32, h: i32) -> Option<Vec<Point>> {
    if w < SMALLEST || h < SMALLEST {
        return None;
    }
    (0..DRAWS).find_map(|_| {
        let mut live = BitGrid::new(w, h);
        for i in 0..(w * h) as usize {
            live.set_idx(i, rng.random_range(0..100) < SEEDED_PCT);
        }
        for _ in 0..ROUNDS {
            let was = live.clone();
            for y in 0..h {
                for x in 0..w {
                    let p = Point::new(x, y);
                    let around = geometry::square(p, 1).filter(|q| *q != p && was.contains(*q)).count() as u8;
                    live.set(p, around >= if was.contains(p) { SURVIVES } else { BORN });
                }
            }
        }
        largest(&live).filter(|cells| {
            let (x0, x1) = (cells.iter().map(|p| p.x).min().unwrap_or(0), cells.iter().map(|p| p.x).max().unwrap_or(0));
            let (y0, y1) = (cells.iter().map(|p| p.y).min().unwrap_or(0), cells.iter().map(|p| p.y).max().unwrap_or(0));
            x1 - x0 + 1 >= SMALLEST && y1 - y0 + 1 >= SMALLEST
        })
    })
}

/// The cells of the largest region of `live`, moved to its own corner.
fn largest(live: &BitGrid) -> Option<Vec<Point>> {
    let regions = label_regions(live, |i| live.get_idx(i), Steps::Four);
    let mut sizes = vec![0usize; regions.count() + 1];
    for i in live.iter_indices() {
        sizes[regions.label_idx(i).expect("a live cell has a region") as usize] += 1;
    }
    let top = (1..sizes.len()).max_by_key(|l| (sizes[*l], Reverse(*l)))? as u32;
    let cells: Vec<Point> = live.iter().filter(|p| regions.label(*p) == Some(top)).collect();
    let (x0, y0) = (cells.iter().map(|p| p.x).min()?, cells.iter().map(|p| p.y).min()?);
    Some(cells.into_iter().map(|p| p.offset(-x0, -y0)).collect())
}

/// What a blob is tried against.
struct Ground {
    /// What no body covers.
    kept: BitGrid,
    /// Every cell a body may enter.
    passable: BitGrid,
    /// Every way a walker who opens doors has.
    open: BitGrid,
    /// How many regions those ways are in, before any liquid.
    regions: usize,
    /// Whose floor each cell is, an area's index and one; nought for none.
    owner: Grid<u32>,
    /// What the bodies kept so far cover.
    wet: BitGrid,
}

impl Ground {
    /// `blob` laid with its corner at `at`, bent round what no body covers
    /// and with the rock it may not take trimmed off, if the floor stays
    /// whole under it. Bent rather than refused, since a blob the size of a
    /// few rooms nearly always lies over a doorway somewhere; one that
    /// leaves that doorway cut off is refused by the test of the floor.
    fn fit(&self, blob: &[Point], at: Point) -> Option<BitGrid> {
        let (w, h) = (self.open.width(), self.open.height());
        let mut laid = BitGrid::new(w, h);
        for p in blob.iter().map(|c| *c + at).filter(|p| !self.kept.contains(*p)) {
            laid.insert(p);
        }
        let under = |q: Point| laid.contains(q) || self.wet.contains(q);
        let stays = |p: Point| self.passable.contains(p) || geometry::square(p, 1).all(|q| !self.passable.contains(q) || under(q));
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
    /// were, and every area it touches keeps some floor.
    fn keeps_whole(&self, body: &BitGrid) -> bool {
        let mut after = self.open.clone();
        for p in body.iter().chain(self.wet.iter()) {
            after.set(p, false);
        }
        let parts = label_regions(&after, |i| after.get_idx(i), Steps::Four);
        if parts.count() != self.regions {
            return false;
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

impl Ground {
    /// The map as it stands, with nothing yet laid over it.
    fn read(ctx: &BaseContext) -> Self {
        let bounds = ctx.terrain().bounds();
        let (w, h) = (bounds.width, bounds.height);
        let passable = passable_cells(ctx);
        let open = ways(ctx, &passable);
        let regions = label_regions(&open, |i| open.get_idx(i), Steps::Four).count();
        let mut owner = Grid::filled(w, h, 0u32);
        for area in ctx.outputs().iter::<Area>().filter(|a| a.entries.is_none()) {
            for c in &area.cells {
                owner.set(*c, area.index as u32 + 1);
            }
        }
        Ground { kept: kept_dry(ctx), passable, open, regions, owner, wet: BitGrid::new(w, h) }
    }

    /// Lays what was kept: each body rolls what it is from `kinds`, takes
    /// its edge on the open floor round it, and is published as a [`Lake`].
    fn pour(&self, ctx: &mut BaseContext, kinds: &[LiquidKind]) {
        let total: u32 = kinds.iter().map(|kind| kind.weight).sum();
        let bounds = ctx.terrain().bounds();
        let (w, h) = (bounds.width, bounds.height);
        let mut edged = BitGrid::new(w, h);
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
                        let open = self.passable.contains(q) && !self.wet.contains(q) && !self.kept.contains(q);
                        if dx * dx + dy * dy <= width * width && open && !edged.contains(q) {
                            edged.insert(q);
                            shore.push(q);
                            ctx.terrain_mut().set(q, edge);
                        }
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
        let mut ground = Ground::read(ctx);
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
        ground.pour(ctx, &self.liquids);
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
        let mut ground = Ground::read(ctx);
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
        ground.pour(ctx, &[self.liquid]);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accrete::Opening;
    use crate::accrete::tests::{accrete, rig};
    use crate::chain::Chain;
    use crate::loops::OpenLoops;
    use crate::testing::{first_seeds, par_seeds, seeds};
    use atglyph_core::RunSeed;
    use atglyph_grid::{Footing, TileProps, TileRegistry};

    /// The accretion rig's tiles with water and shallows, a chasm and its
    /// brink, and coals a body can walk.
    struct Rig {
        tiles: TileRegistry,
        wall: TileId,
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
        Rig { tiles, wall: base.wall, door: base.door, water, shallow, chasm, brink, coals }
    }

    /// A floor's worth of canvases, large lakes and ponds.
    const CANVASES: [(i32, i32); 8] = [(30, 26), (28, 24), (26, 22), (14, 10), (12, 9), (10, 8), (8, 6), (6, 5)];

    fn water_and_chasm(r: &Rig) -> Vec<LiquidKind> {
        vec![LiquidKind { tile: r.water, edge: Some((r.shallow, 2)), weight: 3 }, LiquidKind { tile: r.chasm, edge: Some((r.brink, 1)), weight: 2 }]
    }

    /// A floor grown at `seed`, with `liquids` laid over it if any.
    fn laid(seed: u64, r: &Rig, liquids: Option<Vec<LiquidKind>>) -> BaseContext {
        let base = rig();
        let mut chain = Chain::new().then(accrete(&base, 3)).then(OpenLoops { door: r.door, min_detour: 20, max: 6 });
        if let Some(liquids) = liquids {
            chain = chain.then(Liquids { name: "liquids", canvases: CANVASES.to_vec(), liquids });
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
    fn every_area_keeps_floor_and_its_cells_stay_true() {
        let r = rigged();
        par_seeds(seeds(0..48), |seed| {
            let ctx = laid(seed, &r, Some(water_and_chasm(&r)));
            let tables = ctx.tiles().tables();
            for area in ctx.outputs().iter::<Area>() {
                assert!(!area.cells.is_empty(), "seed {seed}: area {} lost all its floor", area.index);
                assert!(
                    area.cells.iter().all(|c| ctx.terrain().get(*c).is_some_and(|t| tables.passable[t.index()])),
                    "seed {seed}: area {} holds a cell under liquid",
                    area.index
                );
            }
        });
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
        let liquids = Liquids { name: "liquids", canvases: CANVASES.to_vec(), liquids: water_and_chasm(&r) };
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
            let chain = Chain::new().then(accrete(&base, 3)).then(OpenLoops { door: r.door, min_detour: 20, max: 6 }).then(veins);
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
