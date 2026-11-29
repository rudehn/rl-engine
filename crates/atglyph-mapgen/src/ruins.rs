//! Buildings the caves have swallowed.
//!
//! [`Ruins`] runs over a floor already grown, after its liquids and bridges.
//! Each building is drawn whole, a wall, a floor and doors, and then eroded:
//! a share of its wall is lost, most at the corners and on the side facing
//! the open cave, the breaks are worn to look natural, and up to a quarter
//! of it goes back to what was there before, from one corner. A wall that
//! is lost is whatever stood there first, so an embedded building's missing
//! walls are the cave's own rock, and a freestanding one's are open ground
//! strewn with rubble.
//!
//! A building is tried against the floor and kept only if every dry cell is
//! as joined after it as before, a door counted as open, so a ruin never
//! parts a floor. One that cannot be placed is dropped.

use atglyph_core::{Direction, Grid2D, GridRect, Point, Steps, geometry};
use atglyph_grid::region::label_regions;
use atglyph_grid::{BitGrid, TileId};
use rand::Rng;

use crate::chain::{BuildError, Pass, Phase};
use crate::context::BaseContext;
use crate::lakes::{Bridge, Lake, kept_from_building, passable_cells, take_out_of_areas, ways};

/// How many places a building is tried at before it is given up.
const PLACES: u32 = 40;
/// How many buildings in a row may fail before the floor is done.
const MISSES: u32 = 24;
/// The least and most of an embedded footprint in rock, in a hundred.
const EMBEDDED_ROCK_PCT: (usize, usize) = (40, 70);
/// The least and most of a building's wall lost, in a hundred.
const WALL_LOST_PCT: (usize, usize) = (25, 50);
/// How much likelier a corner is to be lost, on a roll of a hundred.
const CORNER_WEAR: u32 = 40;
/// How much likelier a wall facing open ground is to be lost.
const FACING_WEAR: u32 = 25;
/// The chance in a hundred that a one-cell gap in a straight wall closes.
const GAP_CLOSES_PCT: u32 = 50;
/// The chance in a hundred that a breach spills rubble.
const BREACH_SPILLS_PCT: u32 = 60;
/// How far rubble is thrown from a breach, in cells.
const SPILL: i32 = 2;
/// The fewest and most buildings a cluster tries for.
const CLUSTER: (u32, u32) = (2, 6);
/// The size of the patch a cluster stands on.
const PATCH: (i32, i32) = (28, 18);
/// The chance in a hundred that open ground is paved, one, two and three
/// cells from a building of a cluster.
const PAVED_PCT: [u32; 3] = [55, 35, 15];
/// The fewest cells of wall and of floor a building keeps to be one.
const FEWEST: usize = 4;

/// One size of building.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuinSize {
    /// How often it is drawn, against the others.
    pub weight: u32,
    /// The fewest and most cells wide.
    pub w: (i32, i32),
    /// The fewest and most cells tall.
    pub h: (i32, i32),
    /// Whether it gains inner walls or rows of columns. A size with them
    /// is too grand for a cluster.
    pub inner: bool,
}

/// How often a building is put each way, against the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuinPlacing {
    /// Part in the rock, so the cave wall has a face of masonry.
    pub embedded: u32,
    /// Whole, in an open cave.
    pub freestanding: u32,
    /// Several together on one broken patch of paving.
    pub cluster: u32,
}

/// What a ruin is built of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuinTiles {
    /// Its walls.
    pub wall: TileId,
    /// Its floors, and a cluster's paving.
    pub floor: TileId,
    /// Its doors.
    pub door: TileId,
    /// What is spilled from a breach, a tile of the surface layer.
    pub rubble: TileId,
}

/// One building kept on the floor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ruin {
    /// Its footprint.
    pub bounds: GridRect,
    /// Its floor cells, flooded ones included, row by row.
    pub floor: Vec<Point>,
    /// Its standing wall, row by row.
    pub walls: Vec<Point>,
    /// Its doors, row by row.
    pub doors: Vec<Point>,
}

/// Builds derelict buildings over a floor, up to a share of its open ground.
///
/// It runs in [`Phase::Connect`], after liquids and bridges and before the
/// ways in and out. It keeps off what is locked or sealed, painted pieces,
/// stamps and bridges, and off liquids and their shores unless it
/// [`wades`](Self::wades).
#[derive(Debug, Clone)]
pub struct Ruins {
    /// A stable name, which keys its stream.
    pub name: &'static str,
    /// The most of the floor's open cells its footprints cover, in a hundred.
    pub share_pct: u32,
    /// The sizes a building is drawn from.
    pub sizes: Vec<RuinSize>,
    /// How buildings are put.
    pub placing: RuinPlacing,
    /// What they are built of.
    pub tiles: RuinTiles,
    /// Whether a building may stand in a liquid: its walls rise from it and
    /// its floors stay flooded.
    pub wades: bool,
}

/// What one cell of a drawn building has become.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    /// Nothing of the building: whatever was there stays.
    Left,
    /// Standing wall.
    Wall,
    /// Its floor.
    Floor,
    /// A door.
    Door,
    /// Wall that was lost: whatever was there stays, and it is a breach if
    /// that was open ground.
    Lost,
}

/// A building drawn at its place, before it is laid.
struct Plan {
    rect: GridRect,
    marks: Vec<Mark>,
}

impl Plan {
    fn index(&self, p: Point) -> Option<usize> {
        self.rect.contains(p).then(|| ((p.y - self.rect.y) * self.rect.width + p.x - self.rect.x) as usize)
    }

    fn at(&self, p: Point) -> Option<Mark> {
        self.index(p).map(|i| self.marks[i])
    }

    fn set(&mut self, p: Point, mark: Mark) {
        if let Some(i) = self.index(p) {
            self.marks[i] = mark;
        }
    }

    fn cells(&self) -> impl Iterator<Item = (Point, Mark)> + '_ {
        self.rect.cells().zip(self.marks.iter().copied())
    }

    fn on_edge(&self, p: Point) -> bool {
        self.rect.is_border(p)
    }

    fn is_corner(&self, p: Point) -> bool {
        let r = self.rect;
        (p.x == r.x || p.x == r.right() - 1) && (p.y == r.y || p.y == r.bottom() - 1)
    }

    /// A wall round a floor, with inner walls or columns if it is `inner`.
    fn drawn(rng: &mut impl Rng, rect: GridRect, inner: bool) -> Self {
        let mut plan = Plan { rect, marks: vec![Mark::Floor; rect.area() as usize] };
        for p in rect.cells().filter(|p| rect.is_border(*p)) {
            plan.set(p, Mark::Wall);
        }
        if inner {
            if rng.random_range(0..2) == 0 {
                for y in (rect.y + 2..rect.bottom() - 2).step_by(3) {
                    for x in (rect.x + 2..rect.right() - 2).step_by(3) {
                        plan.set(Point::new(x, y), Mark::Wall);
                    }
                }
            } else if rect.width >= rect.height {
                let x = rect.x + rect.width / 2 + rng.random_range(-1..=1);
                let gap = rng.random_range(rect.y + 1..rect.bottom() - 1);
                for y in rect.y + 1..rect.bottom() - 1 {
                    plan.set(Point::new(x, y), if y == gap { Mark::Door } else { Mark::Wall });
                }
            } else {
                let y = rect.y + rect.height / 2 + rng.random_range(-1..=1);
                let gap = rng.random_range(rect.x + 1..rect.right() - 1);
                for x in rect.x + 1..rect.right() - 1 {
                    plan.set(Point::new(x, y), if x == gap { Mark::Door } else { Mark::Wall });
                }
            }
        }
        plan
    }

    /// Whether `p`, on the wall, has open ground straight outside it.
    fn faces_open(&self, p: Point, open: &BitGrid) -> bool {
        Direction::CARDINALS.iter().any(|d| {
            let q = p + d.offset();
            !self.rect.contains(q) && open.contains(q)
        })
    }

    /// Hangs one or two doors in the outer wall where open ground lies
    /// straight outside and the building's floor straight inside.
    fn hang_doors(&mut self, rng: &mut impl Rng, open: &BitGrid) {
        let mut spots: Vec<Point> = self
            .rect
            .cells()
            .filter(|p| self.on_edge(*p) && !self.is_corner(*p) && self.faces_open(*p, open))
            .filter(|p| Direction::CARDINALS.iter().any(|d| self.at(*p + d.offset()) == Some(Mark::Floor)))
            .collect();
        for _ in 0..rng.random_range(1..=2) {
            if spots.is_empty() {
                break;
            }
            let door = spots.swap_remove(rng.random_range(0..spots.len()));
            self.set(door, Mark::Door);
            spots.retain(|p| geometry::chebyshev(*p, door) > 1);
        }
    }

    /// Whether every one of `dirs` from `p` holds standing wall.
    fn walled(&self, p: Point, dirs: &[Direction]) -> bool {
        dirs.iter().all(|d| self.at(p + d.offset()) == Some(Mark::Wall))
    }

    /// Wears the building down: its wall lost, the breaks worn, and a part
    /// of it from one corner given back.
    fn erode(&mut self, rng: &mut impl Rng, open: &BitGrid) {
        let mut walls: Vec<(u32, Point)> = Vec::new();
        for (p, mark) in self.cells() {
            if mark == Mark::Wall {
                let wear = u32::from(self.is_corner(p)) * CORNER_WEAR + u32::from(self.faces_open(p, open)) * FACING_WEAR;
                walls.push((rng.random_range(0..100) + wear, p));
            }
        }
        walls.sort_unstable_by_key(|(score, p)| (std::cmp::Reverse(*score), p.y, p.x));
        let lost = walls.len() * rng.random_range(WALL_LOST_PCT.0..=WALL_LOST_PCT.1) / 100;
        for (_, p) in walls.into_iter().take(lost) {
            self.set(p, Mark::Lost);
        }
        for _ in 0..rng.random_range(1..=2) {
            let was: Vec<(Point, Mark)> = self.cells().collect();
            let before = Plan { rect: self.rect, marks: was.iter().map(|(_, m)| *m).collect() };
            for (p, mark) in was {
                match mark {
                    Mark::Wall if !Direction::ALL.iter().any(|d| matches!(before.at(p + d.offset()), Some(Mark::Wall | Mark::Door))) => self.set(p, Mark::Lost),
                    Mark::Lost
                        if (before.walled(p, &[Direction::North, Direction::South]) || before.walled(p, &[Direction::East, Direction::West]))
                            && rng.random_range(0..100) < GAP_CLOSES_PCT =>
                    {
                        self.set(p, Mark::Wall);
                    }
                    _ => {}
                }
            }
        }
        let r = self.rect;
        let corner = Point::new(if rng.random_range(0..2) == 0 { r.x } else { r.right() - 1 }, if rng.random_range(0..2) == 0 { r.y } else { r.bottom() - 1 });
        let given_back = rng.random_range(0..=r.area() as usize / 4);
        let mut order: Vec<(i32, i32, i32)> = r.cells().map(|p| ((p.x - corner.x).abs() + (p.y - corner.y).abs() + rng.random_range(0..3), p.y, p.x)).collect();
        order.sort_unstable();
        for (_, y, x) in order.into_iter().take(given_back) {
            self.set(Point::new(x, y), Mark::Left);
        }
        self.settle_doors(open);
    }

    /// A door left with no wall either side, or nothing to open onto, is
    /// open floor.
    fn settle_doors(&mut self, open: &BitGrid) {
        let doors: Vec<Point> = self.cells().filter(|(_, m)| *m == Mark::Door).map(|(p, _)| p).collect();
        for p in doors {
            let wall = |q: Point| match self.at(q) {
                Some(Mark::Wall) => true,
                Some(Mark::Floor | Mark::Door) => false,
                _ => !open.contains(q),
            };
            let clear = |q: Point| match self.at(q) {
                Some(Mark::Floor | Mark::Door) => true,
                Some(Mark::Wall) => false,
                _ => open.contains(q),
            };
            let (n, s, e, w) = (p.offset(0, -1), p.offset(0, 1), p.offset(1, 0), p.offset(-1, 0));
            let hung = (wall(n) && wall(s) && clear(e) && clear(w)) || (wall(e) && wall(w) && clear(n) && clear(s));
            if !hung {
                self.set(p, Mark::Floor);
            }
        }
    }

    fn holds_enough(&self) -> bool {
        let count = |wanted: Mark| self.marks.iter().filter(|m| **m == wanted).count();
        count(Mark::Wall) >= FEWEST && count(Mark::Floor) >= FEWEST
    }
}

/// How a building sits in the rock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sit {
    Embedded,
    Freestanding,
    /// Either, as a cluster's buildings do.
    Either,
}

impl Sit {
    fn allows(self, rock: usize, area: usize) -> bool {
        let pct = rock * 100;
        match self {
            Sit::Embedded => pct >= EMBEDDED_ROCK_PCT.0 * area && pct <= EMBEDDED_ROCK_PCT.1 * area,
            Sit::Freestanding => rock == 0,
            Sit::Either => pct <= EMBEDDED_ROCK_PCT.1 * area,
        }
    }
}

/// The floor as the buildings so far have left it.
struct Site {
    /// Every cell a body may enter.
    passable: BitGrid,
    /// Every way a walker has that is not under a liquid.
    dry: BitGrid,
    /// What lies under a liquid.
    wet: BitGrid,
    /// The shores of those liquids, which a building's floor leaves as they are.
    shore: BitGrid,
    /// What no building touches.
    barred: BitGrid,
    /// What has been walled over.
    walled: BitGrid,
    /// How many parts the dry floor was in before any building.
    regions: usize,
    /// Every footprint so far.
    built: Vec<GridRect>,
    /// The cells those cover.
    spent: usize,
    /// The most they may.
    budget: usize,
}

impl Site {
    /// Whether nothing keeps a building off `rect`.
    fn clear(&self, rect: GridRect) -> bool {
        rect.cells().all(|p| !self.barred.contains(p)) && !self.built.iter().any(|r| r.inflate(1).intersects(&rect))
    }

    /// The dry floor with `plan` laid, if it is as joined as it was.
    fn with(&self, plan: &Plan) -> Option<BitGrid> {
        let mut after = self.dry.clone();
        for (p, mark) in plan.cells() {
            match mark {
                Mark::Wall => {
                    after.set(p, false);
                }
                Mark::Floor | Mark::Door => {
                    after.set(p, !self.wet.contains(p));
                }
                Mark::Left | Mark::Lost => {}
            }
        }
        (label_regions(&after, |i| after.get_idx(i), Steps::Four).count() <= self.regions).then_some(after)
    }
}

impl Ruins {
    /// One size by weight from those `allowed`, if any is.
    fn size(&self, rng: &mut impl Rng, allowed: impl Fn(&RuinSize) -> bool) -> Option<RuinSize> {
        let total: u32 = self.sizes.iter().filter(|s| allowed(s)).map(|s| s.weight).sum();
        if total == 0 {
            return None;
        }
        let mut left = rng.random_range(0..total);
        for size in self.sizes.iter().filter(|s| allowed(s)) {
            if left < size.weight {
                return Some(*size);
            }
            left -= size.weight;
        }
        None
    }

    /// Tries to put one building of `size` inside `within`.
    fn place(&self, ctx: &mut BaseContext, site: &mut Site, sit: Sit, size: RuinSize, within: GridRect) -> bool {
        let w = ctx.rng().random_range(size.w.0..=size.w.1);
        let h = ctx.rng().random_range(size.h.0..=size.h.1);
        let area = (w * h) as usize;
        if site.spent + area > site.budget || within.width < w || within.height < h {
            return false;
        }
        for _ in 0..PLACES {
            let at = Point::new(ctx.rng().random_range(within.x..=within.right() - w), ctx.rng().random_range(within.y..=within.bottom() - h));
            let rect = GridRect::new(at.x, at.y, w, h);
            if !site.clear(rect) {
                continue;
            }
            let rock = rect.cells().filter(|p| !site.passable.contains(*p)).count();
            if !sit.allows(rock, area) {
                continue;
            }
            let mut plan = Plan::drawn(ctx.rng(), rect, size.inner);
            plan.hang_doors(ctx.rng(), &site.dry);
            plan.erode(ctx.rng(), &site.dry);
            if !plan.holds_enough() {
                continue;
            }
            if let Some(after) = site.with(&plan) {
                self.lay(ctx, site, &plan, after);
                return true;
            }
        }
        false
    }

    /// Lays `plan` on the floor, spills its rubble and publishes it.
    fn lay(&self, ctx: &mut BaseContext, site: &mut Site, plan: &Plan, after: BitGrid) {
        let mut ruin = Ruin { bounds: plan.rect, floor: Vec::new(), walls: Vec::new(), doors: Vec::new() };
        let mut breaches = Vec::new();
        for (p, mark) in plan.cells() {
            let wet = site.wet.contains(p);
            match mark {
                Mark::Wall => {
                    ctx.terrain_mut().set(p, self.tiles.wall);
                    ctx.surface_mut().set(p, None);
                    site.passable.set(p, false);
                    site.wet.set(p, false);
                    site.walled.insert(p);
                    ruin.walls.push(p);
                }
                Mark::Floor => {
                    if !wet && !site.shore.contains(p) {
                        ctx.terrain_mut().set(p, self.tiles.floor);
                        site.passable.insert(p);
                    }
                    ruin.floor.push(p);
                }
                Mark::Door if !wet => {
                    ctx.terrain_mut().set(p, self.tiles.door);
                    site.passable.insert(p);
                    ruin.doors.push(p);
                }
                Mark::Lost if !wet && site.passable.contains(p) => breaches.push(p),
                _ => {}
            }
        }
        site.dry = after;
        site.built.push(plan.rect);
        site.spent += plan.rect.area() as usize;
        for b in breaches {
            if ctx.rng().random_range(0..100) >= BREACH_SPILLS_PCT {
                continue;
            }
            for _ in 0..ctx.rng().random_range(1..=2) {
                let q = b.offset(ctx.rng().random_range(-SPILL..=SPILL), ctx.rng().random_range(-SPILL..=SPILL));
                let bare = site.dry.contains(q) && ctx.surface().get(q).is_none() && ctx.terrain().get(q) != Some(self.tiles.door);
                if bare {
                    ctx.surface_mut().set(q, Some(self.tiles.rubble));
                }
            }
        }
        ctx.emit(ruin);
    }

    /// Tries for several buildings together and paves the ground round them.
    fn cluster(&self, ctx: &mut BaseContext, site: &mut Site, whole: GridRect) {
        let dry: Vec<Point> = site.dry.iter().collect();
        if dry.is_empty() {
            return;
        }
        let anchor = dry[ctx.rng().random_range(0..dry.len())];
        let patch = GridRect::new(anchor.x - PATCH.0 / 2, anchor.y - PATCH.1 / 2, PATCH.0, PATCH.1);
        let Some(patch) = patch.intersection(&whole) else { return };
        let first = site.built.len();
        for _ in 0..ctx.rng().random_range(CLUSTER.0..=CLUSTER.1) {
            if let Some(size) = self.size(ctx.rng(), |s| !s.inner) {
                self.place(ctx, site, Sit::Either, size, patch);
            }
        }
        let standing = site.built[first..].to_vec();
        if standing.is_empty() {
            return;
        }
        for p in patch.cells() {
            let from = standing
                .iter()
                .map(|r| (r.x - p.x).max(p.x - (r.right() - 1)).max(0).max((r.y - p.y).max(p.y - (r.bottom() - 1)).max(0)))
                .min()
                .unwrap_or(i32::MAX);
            let Some(&chance) = usize::try_from(from - 1).ok().and_then(|i| PAVED_PCT.get(i)) else { continue };
            let bare = site.dry.contains(p) && !site.barred.contains(p) && !site.shore.contains(p) && ctx.terrain().get(p) != Some(self.tiles.door);
            if bare && ctx.rng().random_range(0..100) < chance {
                ctx.terrain_mut().set(p, self.tiles.floor);
            }
        }
    }
}

impl Pass for Ruins {
    fn name(&self) -> &'static str {
        self.name
    }

    fn phase(&self) -> Phase {
        Phase::Connect
    }

    fn apply(&self, ctx: &mut BaseContext) -> Result<(), BuildError> {
        let p = self.placing;
        let total = p.embedded + p.freestanding + p.cluster;
        let bounds = ctx.terrain().bounds();
        let (w, h) = (bounds.width, bounds.height);
        if total == 0 || self.share_pct == 0 || self.sizes.iter().all(|s| s.weight == 0) || w < 8 || h < 8 {
            return Ok(());
        }
        let passable = passable_cells(ctx);
        let mut dry = ways(ctx, &passable);
        let mut wet = BitGrid::new(w, h);
        let mut shore = BitGrid::new(w, h);
        let mut barred = kept_from_building(ctx);
        for lake in ctx.outputs().iter::<Lake>() {
            for c in &lake.cells {
                wet.insert(*c);
                dry.set(*c, false);
                if !self.wades {
                    barred.insert(*c);
                }
            }
            for c in &lake.wreath {
                shore.insert(*c);
                if !self.wades {
                    barred.insert(*c);
                }
            }
        }
        for bridge in ctx.outputs().iter::<Bridge>() {
            for c in &bridge.cells {
                barred.insert(*c);
            }
        }
        let regions = label_regions(&dry, |i| dry.get_idx(i), Steps::Four).count();
        let budget = passable.count() * self.share_pct as usize / 100;
        let mut site = Site { passable, dry, wet, shore, barred, walled: BitGrid::new(w, h), regions, built: Vec::new(), spent: 0, budget };
        let whole = GridRect::new(1, 1, w - 2, h - 2);
        let mut misses = 0;
        while misses < MISSES && site.spent < site.budget {
            let before = site.built.len();
            let roll = ctx.rng().random_range(0..total);
            if roll < p.cluster {
                self.cluster(ctx, &mut site, whole);
            } else {
                let sit = if roll < p.cluster + p.embedded { Sit::Embedded } else { Sit::Freestanding };
                if let Some(size) = self.size(ctx.rng(), |_| true) {
                    self.place(ctx, &mut site, sit, size, whole);
                }
            }
            misses = if site.built.len() == before { misses + 1 } else { 0 };
        }
        let walled = site.walled;
        for lake in ctx.outputs_mut().iter_mut::<Lake>() {
            lake.cells.retain(|c| !walled.contains(*c));
            lake.wreath.retain(|c| !walled.contains(*c));
        }
        take_out_of_areas(ctx, |c| walled.contains(c));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accrete::tests::{accrete, rig};
    use crate::chain::Chain;
    use crate::liquids::{LiquidKind, Liquids, LiquidsOver};
    use crate::loops::{LoopOrder, LoopPairs, OpenLoops};
    use crate::prefab::Stamped;
    use crate::testing::{par_seeds, seeds};
    use atglyph_core::RunSeed;
    use atglyph_grid::{Footing, TileProps, TileRegistry};

    struct Rig {
        tiles: TileRegistry,
        wall: TileId,
        floor: TileId,
        door: TileId,
        built: RuinTiles,
        water: TileId,
    }

    fn rigged() -> Rig {
        let base = rig();
        let mut tiles = base.tiles.clone();
        let old = tiles.register(TileProps::wall("old wall")).unwrap();
        let paving = tiles.register(TileProps::floor("paving")).unwrap();
        let old_door = tiles.register(TileProps::floor("old door")).unwrap();
        let rubble = tiles.register(TileProps::floor("rubble").on_surface()).unwrap();
        let water = tiles.register(TileProps::named("water").footing(Footing::Deep)).unwrap();
        Rig { tiles, wall: base.wall, floor: base.floor, door: base.door, built: RuinTiles { wall: old, floor: paving, door: old_door, rubble }, water }
    }

    fn sizes() -> Vec<RuinSize> {
        vec![
            RuinSize { weight: 5, w: (5, 8), h: (4, 6), inner: false },
            RuinSize { weight: 3, w: (8, 12), h: (6, 9), inner: false },
            RuinSize { weight: 2, w: (14, 24), h: (9, 14), inner: true },
        ]
    }

    fn ruins(r: &Rig, share_pct: u32, wades: bool) -> Ruins {
        Ruins { name: "ruins", share_pct, sizes: sizes(), placing: RuinPlacing { embedded: 45, freestanding: 30, cluster: 25 }, tiles: r.built, wades }
    }

    fn grown(seed: u64, r: &Rig, share_pct: u32) -> BaseContext {
        let base = rig();
        let chain = Chain::new()
            .then(accrete(&base, 3))
            .then(OpenLoops { door: r.door, min_detour: 20, max: 6, order: LoopOrder::LongestFirst, pairs: LoopPairs::OnePerPair })
            .then(ruins(r, share_pct, false));
        chain.run_retrying(|| BaseContext::blank(80, 50, r.tiles.clone(), r.wall), RunSeed(seed), 20).unwrap_or_else(|e| panic!("seed {seed}: {e}"))
    }

    fn parts(ctx: &BaseContext) -> usize {
        let open = passable_cells(ctx);
        label_regions(&open, |i| open.get_idx(i), Steps::Four).count()
    }

    #[test]
    fn a_ruined_floor_is_as_joined_as_it_was() {
        let r = rigged();
        par_seeds(seeds(0..48), |seed| {
            let ctx = grown(seed, &r, 35);
            assert!(ctx.outputs().iter::<Ruin>().next().is_some(), "seed {seed}: no ruin stands");
            assert_eq!(parts(&ctx), 1, "seed {seed}: the floor was parted");
        });
    }

    #[test]
    fn a_floor_s_ruins_never_pass_its_share() {
        let r = rigged();
        par_seeds(seeds(0..48), |seed| {
            let before = {
                let base = rig();
                let chain = Chain::new().then(accrete(&base, 3)).then(OpenLoops {
                    door: r.door,
                    min_detour: 20,
                    max: 6,
                    order: LoopOrder::LongestFirst,
                    pairs: LoopPairs::OnePerPair,
                });
                let ctx = chain.run_retrying(|| BaseContext::blank(80, 50, r.tiles.clone(), r.wall), RunSeed(seed), 20).unwrap();
                passable_cells(&ctx).count()
            };
            let ctx = grown(seed, &r, 10);
            let covered: i32 = ctx.outputs().iter::<Ruin>().map(|ruin| ruin.bounds.area()).sum();
            assert!(covered as usize <= before / 10, "seed {seed}: {covered} of {before} open cells");
        });
    }

    #[test]
    fn no_share_builds_nothing() {
        let r = rigged();
        assert_eq!(grown(1, &r, 0).outputs().iter::<Ruin>().count(), 0);
    }

    #[test]
    fn every_door_of_a_ruin_stands_in_a_wall_between_two_open_cells() {
        let r = rigged();
        let tables = r.tiles.tables();
        let doors = std::sync::atomic::AtomicUsize::new(0);
        par_seeds(seeds(0..48), |seed| {
            let ctx = grown(seed, &r, 35);
            let open = |p: Point| ctx.terrain().get(p).is_some_and(|t| tables.passable[t.index()]);
            for ruin in ctx.outputs().iter::<Ruin>() {
                for d in &ruin.doors {
                    doors.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let (n, s, e, w) = (open(d.offset(0, -1)), open(d.offset(0, 1)), open(d.offset(1, 0)), open(d.offset(-1, 0)));
                    assert!((!n && !s && e && w) || (!e && !w && n && s), "seed {seed}: the door at {d:?} hangs in no wall");
                }
            }
        });
        assert!(doors.into_inner() > 0, "no door stood on any floor");
    }

    #[test]
    fn a_ruin_keeps_off_a_stamp_and_the_ring_round_it() {
        let r = rigged();
        let stamp = GridRect::new(30, 20, 12, 8);
        for seed in 0..16 {
            let mut ctx = BaseContext::blank(80, 50, r.tiles.clone(), r.wall);
            for p in GridRect::new(2, 2, 76, 46).cells() {
                ctx.terrain_mut().set(p, r.floor);
            }
            ctx.emit(Stamped { bounds: stamp, marks: Vec::new(), prefab: None });
            Chain::new().then(ruins(&r, 35, false)).run(&mut ctx, RunSeed(seed)).unwrap();
            assert!(ctx.outputs().iter::<Ruin>().next().is_some(), "seed {seed}: no ruin stands");
            assert!(ctx.outputs().iter::<Ruin>().all(|ruin| !ruin.bounds.intersects(&stamp.inflate(1))), "seed {seed}");
        }
    }

    #[test]
    fn an_embedded_building_is_part_rock_and_a_freestanding_one_is_none() {
        assert!(Sit::Embedded.allows(40, 100) && Sit::Embedded.allows(70, 100));
        assert!(!Sit::Embedded.allows(39, 100) && !Sit::Embedded.allows(71, 100));
        assert!(Sit::Freestanding.allows(0, 100) && !Sit::Freestanding.allows(1, 100));
    }

    #[test]
    fn a_ruin_that_wades_keeps_its_floor_flooded_and_a_dry_one_keeps_out() {
        let r = rigged();
        let lake = |seed: u64, wades: bool| {
            let base = rig();
            let liquids = Liquids {
                name: "liquids",
                canvases: vec![(30, 26), (28, 24), (26, 22)],
                liquids: vec![LiquidKind { tile: r.water, edge: None, weight: 1 }],
                over: LiquidsOver::Floor,
                edge_opens_doors: false,
                floor: None,
            };
            let chain = Chain::new()
                .then(accrete(&base, 3))
                .then(OpenLoops { door: r.door, min_detour: 20, max: 6, order: LoopOrder::LongestFirst, pairs: LoopPairs::OnePerPair })
                .then(liquids)
                .then(ruins(&r, 35, wades));
            chain.run_retrying(|| BaseContext::blank(80, 50, r.tiles.clone(), r.wall), RunSeed(seed), 20).unwrap()
        };
        let mut flooded = 0;
        for seed in 0..24 {
            let wading = lake(seed, true);
            for ruin in wading.outputs().iter::<Ruin>() {
                flooded += ruin.floor.iter().filter(|p| wading.terrain().get(**p) == Some(r.water)).count();
            }
            let dry = lake(seed, false);
            for ruin in dry.outputs().iter::<Ruin>() {
                assert!(ruin.bounds.cells().all(|p| dry.terrain().get(p) != Some(r.water)), "seed {seed}: a dry ruin over water");
            }
        }
        assert!(flooded > 0, "no ruin stood in water over twenty-four floors");
    }

    #[test]
    fn the_same_seed_builds_the_same_ruins() {
        let r = rigged();
        let (a, b) = (grown(5, &r, 35), grown(5, &r, 35));
        assert!(a.terrain().iter().eq(b.terrain().iter()));
        assert!(a.outputs().iter::<Ruin>().eq(b.outputs().iter::<Ruin>()));
    }
}
