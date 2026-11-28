//! A great body of liquid at the heart of a place: a lake of lava in its
//! caldera.
//!
//! [`Accrete`](crate::Accrete) holds a block of rock out of growth with a
//! [`Reserve`](crate::Reserve), so the caves grow in a ring round it, and
//! [`Basin`] fills that block: an uneven oval of the liquid, a shore of open
//! ground round it, and ways cut from the shore out to the caves. It may run
//! a narrow [`Spit`] of rock from the shore to the middle of the liquid.

use std::collections::VecDeque;

use atglyph_core::{Direction, Grid, Grid2D, GridRect, Point, Steps, geometry};
use atglyph_grid::region::label_regions;
use atglyph_grid::{BitGrid, TileId};
use rand::Rng;

use crate::accrete::Reserved;
use crate::chain::{BuildError, Pass, Phase};
use crate::context::BaseContext;
use crate::lakes::{Lake, passable_cells};
use crate::prefab::Stamped;

/// The share of the oval's reach, squared, in a hundred, that is always liquid.
const CORE_PCT: i64 = 81;
/// The chance in a hundred that a cell beyond the core and inside the oval
/// starts as liquid, so the edge is uneven.
const EDGE_PCT: u32 = 65;
/// How many rounds the automaton runs.
const ROUNDS: u32 = 3;
/// How many of its eight neighbours bring an empty cell to life.
const BORN: usize = 5;
/// How many of its eight neighbours keep a live cell alive.
const SURVIVES: usize = 4;
/// How far the shore reaches from the liquid, squared.
const SHORE_SQ: i32 = 5;
/// The chance in a hundred that a spit steps aside.
const SPIT_WANDERS_PCT: u32 = 30;
/// How far a spit strays from its straight line, in cells.
const SPIT_SWAY: i32 = 3;
/// How many steps a spit tries before it is given up.
const SPIT_STEPS: u32 = 400;

/// The narrow way of rock [`Basin`] ran out into its liquid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spit {
    /// Its cells, from the shore to the tip and the few round the tip.
    pub cells: Vec<Point>,
    /// The cell at its end.
    pub tip: Point,
}

/// Fills the rock a [`Reserve`](crate::Reserve) held with a great body of
/// liquid, published as a [`Lake`], with a shore round it joined to the rest
/// of the floor. Stamps its block, so later liquids and ruins keep off it.
/// On a build with nothing reserved it does nothing.
///
/// It runs in [`Phase::Structures`], after growth and before other liquids.
#[derive(Debug, Clone)]
pub struct Basin {
    /// A stable name, which keys its stream.
    pub name: &'static str,
    /// What it is filled with.
    pub liquid: TileId,
    /// The open ground of its shore and spit.
    pub shore: TileId,
    /// Whether a [`Spit`] runs out to its middle.
    pub spit: bool,
}

/// An uneven oval inside `r`, two cells in from its edge so a shore fits.
fn oval(rng: &mut impl Rng, r: GridRect, map: GridRect) -> BitGrid {
    let inner = r.inflate(-2);
    let (w, h) = (i64::from(inner.width), i64::from(inner.height));
    let full = w * w * h * h;
    let mut live = BitGrid::new(map.width, map.height);
    for p in inner.cells() {
        let (ex, ey) = (2 * i64::from(p.x - inner.x) + 1 - w, 2 * i64::from(p.y - inner.y) + 1 - h);
        let reach = ex * ex * h * h + ey * ey * w * w;
        live.set(p, reach * 100 <= full * CORE_PCT || (reach <= full && rng.random_range(0..100) < EDGE_PCT));
    }
    for _ in 0..ROUNDS {
        let was = live.clone();
        for p in inner.cells() {
            let around = geometry::square(p, 1).filter(|q| *q != p && was.contains(*q)).count();
            live.set(p, around >= if was.contains(p) { SURVIVES } else { BORN });
        }
    }
    let regions = label_regions(&live, |i| live.get_idx(i), Steps::Four);
    let Some(top) = regions.largest() else { return live };
    let lesser: Vec<Point> = live.iter().filter(|p| regions.label(*p) != Some(top)).collect();
    for p in lesser {
        live.set(p, false);
    }
    live
}

impl Basin {
    /// Cuts a straight way from the shore out to open ground in direction
    /// `d` from the middle of the liquid, if there is any that way.
    fn cut_out(&self, ctx: &mut BaseContext, body: &BitGrid, shore: &BitGrid, open: &BitGrid, from: Point, d: Direction) {
        if !body.contains(from) {
            return;
        }
        let inner = ctx.terrain().bounds().inflate(-1);
        let mut at = from;
        while body.contains(at) {
            at += d.offset();
        }
        let mut path = Vec::new();
        loop {
            if !inner.contains(at) || body.contains(at) {
                return;
            }
            if open.contains(at) && !shore.contains(at) {
                break;
            }
            if !shore.contains(at) {
                path.push(at);
            }
            at += d.offset();
        }
        for p in path {
            ctx.terrain_mut().set(p, self.shore);
        }
    }

    /// Joins whatever open ground is still apart, by the shortest way
    /// through rock.
    fn join_the_rest(&self, ctx: &mut BaseContext, body: &BitGrid) -> Result<(), BuildError> {
        let bounds = ctx.terrain().bounds();
        let inner = bounds.inflate(-1);
        loop {
            let mut open = passable_cells(ctx);
            for p in body.iter() {
                open.set(p, false);
            }
            let parts = label_regions(&open, |i| open.get_idx(i), Steps::Four);
            if parts.count() <= 1 {
                return Ok(());
            }
            let main = parts.largest().expect("there are parts");
            let from = (1..=parts.count() as u32).find(|l| *l != main).expect("there are two parts");
            let mut came: Grid<Option<Point>> = Grid::filled(bounds.width, bounds.height, None);
            let mut seen = BitGrid::new(bounds.width, bounds.height);
            let mut queue: VecDeque<Point> = open.iter().filter(|p| parts.label(*p) == Some(from)).collect();
            for p in &queue {
                seen.insert(*p);
            }
            let mut reached = None;
            while let Some(p) = queue.pop_front() {
                if parts.label(p).is_some_and(|l| l != from) {
                    reached = Some(p);
                    break;
                }
                for d in Direction::CARDINALS {
                    let q = p + d.offset();
                    if inner.contains(q) && !body.contains(q) && !seen.contains(q) {
                        seen.insert(q);
                        came.set(q, Some(p));
                        queue.push_back(q);
                    }
                }
            }
            let Some(mut at) = reached else { return Err(BuildError::new(self.name, "a part of the floor no way could reach")) };
            while let Some(p) = came.get(at).copied().flatten() {
                if !open.contains(p) {
                    ctx.terrain_mut().set(p, self.shore);
                }
                at = p;
            }
        }
    }

    /// Runs a narrow way from the shore to the middle of `body`, taking its
    /// cells out of it, if `body` holds the middle.
    fn run_spit(&self, ctx: &mut BaseContext, body: &mut BitGrid, middle: Point) -> Option<Spit> {
        if !body.contains(middle) {
            return None;
        }
        let out = Direction::CARDINALS[ctx.rng().random_range(0..4)];
        let (dx, dy) = out.delta();
        let beside = out.perpendicular();
        let mut at = middle;
        while body.contains(at + out.offset()) {
            at += out.offset();
        }
        let along = |p: Point| (p.x - middle.x) * dx + (p.y - middle.y) * dy;
        let sway = |p: Point| (p.x - middle.x) * dy.abs() + (p.y - middle.y) * dx.abs();
        let mut cells = vec![at];
        for _ in 0..SPIT_STEPS {
            if along(at) <= 0 {
                break;
            }
            let step = if ctx.rng().random_range(0..100) < SPIT_WANDERS_PCT { beside[ctx.rng().random_range(0..2)] } else { out.opposite() };
            let next = at + step.offset();
            if sway(next).abs() > SPIT_SWAY || !body.contains(next) {
                continue;
            }
            at = next;
            if !cells.contains(&at) {
                cells.push(at);
            }
        }
        if along(at) > 0 {
            return None;
        }
        let tip = at;
        for d in Direction::CARDINALS {
            let q = tip + d.offset();
            if body.contains(q) && !cells.contains(&q) {
                cells.push(q);
            }
        }
        for p in &cells {
            body.set(*p, false);
            ctx.terrain_mut().set(*p, self.shore);
        }
        Some(Spit { cells, tip })
    }
}

impl Pass for Basin {
    fn name(&self) -> &'static str {
        self.name
    }

    fn phase(&self) -> Phase {
        Phase::Structures
    }

    fn apply(&self, ctx: &mut BaseContext) -> Result<(), BuildError> {
        let Some(r) = ctx.outputs().first::<Reserved>().map(|reserved| reserved.bounds) else { return Ok(()) };
        let map = ctx.terrain().bounds();
        let mut body = oval(ctx.rng(), r, map);
        if body.is_clear() {
            return Err(BuildError::new(self.name, "its oval came out empty"));
        }
        let open = passable_cells(ctx);
        let mut shore = BitGrid::new(map.width, map.height);
        for p in r.cells().filter(|p| !body.contains(*p)) {
            let near = geometry::square(p, 2).any(|q| (q.x - p.x).pow(2) + (q.y - p.y).pow(2) <= SHORE_SQ && body.contains(q));
            if near {
                shore.insert(p);
                ctx.terrain_mut().set(p, self.shore);
            }
        }
        for p in body.iter() {
            ctx.terrain_mut().set(p, self.liquid);
        }
        for d in Direction::CARDINALS {
            self.cut_out(ctx, &body, &shore, &open, r.center(), d);
        }
        self.join_the_rest(ctx, &body)?;
        if self.spit {
            let spit = self.run_spit(ctx, &mut body, r.center()).ok_or_else(|| BuildError::new(self.name, "no spit could reach its middle"))?;
            ctx.emit(spit);
        }
        ctx.emit(Lake { cells: body.iter().collect(), wreath: Vec::new() });
        ctx.emit(Stamped { bounds: r, marks: Vec::new(), prefab: None });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accrete::tests::{accrete, rig};
    use crate::accrete::{GrowthBudget, Reserve};
    use crate::chain::Chain;
    use crate::testing::{par_seeds, seeds};
    use atglyph_core::RunSeed;
    use atglyph_grid::{Footing, TileProps, TileRegistry};

    struct Rig {
        tiles: TileRegistry,
        wall: TileId,
        floor: TileId,
        lava: TileId,
    }

    fn rigged() -> Rig {
        let base = rig();
        let mut tiles = base.tiles.clone();
        let lava = tiles.register(TileProps::named("lava").footing(Footing::Molten)).unwrap();
        Rig { tiles, wall: base.wall, floor: base.floor, lava }
    }

    fn built(seed: u64, r: &Rig, spit: bool) -> BaseContext {
        let base = rig();
        let mut grow = accrete(&base, 3);
        grow.reserve = Some(Reserve { w: (36, 44), h: (22, 28) });
        grow.budget = GrowthBudget::Open { open_pct: 22, patience: 300 };
        grow.late_pct = 10;
        let chain = Chain::new().then(grow).then(Basin { name: "basin", liquid: r.lava, shore: r.floor, spit });
        chain.run_retrying(|| BaseContext::blank(80, 50, r.tiles.clone(), r.wall), RunSeed(seed), 24).unwrap_or_else(|e| panic!("seed {seed}: {e}"))
    }

    fn parts(ctx: &BaseContext) -> usize {
        let open = passable_cells(ctx);
        label_regions(&open, |i| open.get_idx(i), Steps::Four).count()
    }

    #[test]
    fn a_basin_is_filled_with_its_liquid_and_the_floor_round_it_is_whole() {
        let r = rigged();
        par_seeds(seeds(0..32), |seed| {
            let ctx = built(seed, &r, false);
            let block = ctx.outputs().first::<Reserved>().expect("rock was reserved").bounds;
            let filled = ctx.terrain().iter().filter(|(_, t)| *t == r.lava).count() as i32;
            assert!(filled * 2 > block.area(), "seed {seed}: only {filled} of {} cells are liquid", block.area());
            assert!(ctx.terrain().iter().filter(|(_, t)| *t == r.lava).all(|(p, _)| block.contains(p)), "seed {seed}: liquid outside its block");
            assert_eq!(parts(&ctx), 1, "seed {seed}: the floor is in parts");
        });
    }

    #[test]
    fn growth_stays_out_of_what_is_reserved() {
        let r = rigged();
        for seed in 0..16 {
            let base = rig();
            let mut grow = accrete(&base, 3);
            grow.reserve = Some(Reserve { w: (36, 44), h: (22, 28) });
            grow.budget = GrowthBudget::Open { open_pct: 22, patience: 300 };
            grow.late_pct = 10;
            let ctx = Chain::new().then(grow).run_retrying(|| BaseContext::blank(80, 50, r.tiles.clone(), r.wall), RunSeed(seed), 24).unwrap();
            let block = ctx.outputs().first::<Reserved>().expect("rock was reserved").bounds;
            assert!(block.cells().all(|p| ctx.terrain().get(p) == Some(r.wall)), "seed {seed}: growth took reserved rock");
        }
    }

    #[test]
    fn a_reserve_that_leaves_no_way_round_is_refused() {
        assert!(Reserve { w: (44, 56), h: (28, 34) }.fits(80, 50));
        assert!(!Reserve { w: (44, 74), h: (28, 34) }.fits(80, 50));
        assert!(!Reserve { w: (56, 44), h: (28, 34) }.fits(80, 50));
    }

    #[test]
    fn a_spit_runs_from_the_shore_to_the_middle_with_liquid_on_both_sides() {
        let r = rigged();
        par_seeds(seeds(0..32), |seed| {
            let ctx = built(seed, &r, true);
            let spit = ctx.outputs().first::<Spit>().expect("a spit");
            let block = ctx.outputs().first::<Reserved>().unwrap().bounds;
            assert!(geometry::chebyshev(spit.tip, block.center()) <= SPIT_SWAY, "seed {seed}: the tip is at {:?}", spit.tip);
            assert_eq!(ctx.terrain().get(spit.tip), Some(r.floor), "seed {seed}: the tip is no floor");
            let open = passable_cells(&ctx);
            let mut reached = BitGrid::new(80, 50);
            atglyph_grid::region::flood(&open, spit.tip, |i| open.get_idx(i), Steps::Four, &mut reached);
            assert_eq!(reached.count(), open.count(), "seed {seed}: the tip is cut off");
            let lava_near = geometry::square(spit.tip, 2).filter(|q| ctx.terrain().get(*q) == Some(r.lava)).count();
            assert!(lava_near >= 8, "seed {seed}: the tip stands in only {lava_near} cells of liquid");
        });
    }

    #[test]
    fn the_same_seed_fills_the_same_basin() {
        let r = rigged();
        assert!(built(3, &r, true).terrain().iter().eq(built(3, &r, true).terrain().iter()));
    }
}
