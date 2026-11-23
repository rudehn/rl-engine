//! What grows on a floor, and how much of it a depth gets.
//!
//! [`Patches`] lays clusters of a tile over the open floor: moss, fungus,
//! rubble, bones, ash. A tile that lies on the surface is laid there, with
//! the ground left under it and whatever already lies there left alone; any
//! other replaces the ground. Either way it keeps off liquids and their edges, bridges, openings and the ways in and
//! out.
//!
//! [`DepthCurve`] is how many of something a floor gets, by the formula of
//! Brogue's autogenerators: a straight line in the depth, then a bonus roll
//! repeated until it fails or the most is reached. So what grows on a floor
//! fades in and out with depth rather than switching at a boundary.

use atglyph_core::{Direction, Grid2D, Point};
use atglyph_grid::{BitGrid, Footing, TileId};
use rand::Rng;
use serde::Deserialize;

use crate::accrete::Opening;
use crate::chain::{BuildError, Pass, Phase};
use crate::context::BaseContext;
use crate::dungeon::ExitPoint;
use crate::lakes::{Bridge, Lake};
use crate::passes::StartPoint;

/// How many of something a floor at a depth gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DepthCurve {
    /// The first and last floor it appears on, both included.
    pub floors: (u32, u32),
    /// The line's value at depth nought, in hundredths of one.
    pub intercept: i32,
    /// What each floor of depth adds to it, in hundredths of one.
    pub slope: i32,
    /// The chance in a hundred of one more, rolled until it fails.
    pub chance_pct: u32,
    /// The most a floor gets.
    pub max: u32,
}

impl DepthCurve {
    /// How many a floor at `depth` gets before any bonus roll: none off its
    /// floors, and otherwise `(intercept + depth * slope) / 100`, within
    /// nought and the most.
    pub fn base(&self, depth: u32) -> u32 {
        if depth < self.floors.0 || depth > self.floors.1 {
            return 0;
        }
        ((self.intercept + depth as i32 * self.slope) / 100).clamp(0, self.max as i32) as u32
    }

    /// How many a floor at `depth` gets: [`base`](Self::base), and one more
    /// for each bonus roll that succeeds, up to the most. None off its
    /// floors, whatever the rolls.
    pub fn count(&self, depth: u32, rng: &mut impl Rng) -> u32 {
        if depth < self.floors.0 || depth > self.floors.1 {
            return 0;
        }
        let mut count = self.base(depth);
        while count < self.max && rng.random_range(0..100) < self.chance_pct {
            count += 1;
        }
        count
    }
}

/// Lays `count` clusters of [`tile`](Self::tile), each grown from a random
/// cell of open ground to a size drawn from [`size`](Self::size).
#[derive(Debug, Clone)]
pub struct Patches {
    /// A stable name, which keys its stream, so two patchings in one chain
    /// draw differently.
    pub name: &'static str,
    /// What is laid.
    pub tile: TileId,
    /// How many clusters.
    pub count: u32,
    /// The fewest and the most cells a cluster grows to.
    pub size: (u32, u32),
}

/// Every cell a patch may lie on: walkable ground and none of what it
/// keeps off.
fn open_ground(ctx: &BaseContext) -> BitGrid {
    let tables = ctx.tiles().tables();
    let terrain = ctx.terrain();
    let mut ground = BitGrid::new(terrain.width(), terrain.height());
    for (p, t) in terrain.iter() {
        ground.set(p, tables.walkable[t.index()] && tables.footing[t.index()] == Footing::Ground);
    }
    let outputs = ctx.outputs();
    let kept = outputs
        .iter::<Lake>()
        .flat_map(|l| l.cells.iter().chain(&l.wreath).copied())
        .chain(outputs.iter::<Bridge>().flat_map(|b| b.cells.iter().copied()))
        .chain(outputs.iter::<Opening>().flat_map(|o| o.cells.iter().copied()))
        .chain(outputs.iter::<StartPoint>().map(|s| s.0))
        .chain(outputs.iter::<ExitPoint>().map(|e| e.0))
        .collect::<Vec<Point>>();
    for p in kept {
        ground.set(p, false);
    }
    ground
}

impl Pass for Patches {
    fn name(&self) -> &'static str {
        self.name
    }

    fn phase(&self) -> Phase {
        Phase::Finish
    }

    fn apply(&self, ctx: &mut BaseContext) -> Result<(), BuildError> {
        let ground = open_ground(ctx);
        let on_surface = ctx.tiles().tables().surface[self.tile.index()];
        // On the surface a cell holds one thing, so a patch leaves what
        // already lies there rather than burying a smaller one whole.
        let free = |ctx: &BaseContext, p: Point| ground.contains(p) && !(on_surface && ctx.surface().get(p).is_some());
        for _ in 0..self.count {
            let cells: Vec<Point> = ground.iter().filter(|p| free(ctx, *p)).collect();
            if cells.is_empty() {
                break;
            }
            let size = ctx.rng().random_range(self.size.0..=self.size.1);
            let mut frontier = vec![cells[ctx.rng().random_range(0..cells.len())]];
            let mut seen = BitGrid::new(ground.width(), ground.height());
            seen.insert(frontier[0]);
            let mut laid = 0;
            while laid < size && !frontier.is_empty() {
                let at = ctx.rng().random_range(0..frontier.len());
                let p = frontier.swap_remove(at);
                if on_surface {
                    ctx.surface_mut().set(p, Some(self.tile));
                } else {
                    ctx.terrain_mut().set(p, self.tile);
                }
                laid += 1;
                for d in Direction::CARDINALS {
                    let n = p + d.offset();
                    if free(ctx, n) && !seen.contains(n) {
                        seen.insert(n);
                        frontier.push(n);
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chain::Chain;
    use atglyph_core::RunSeed;
    use atglyph_grid::{TileProps, TileRegistry};
    use rand::SeedableRng;
    use rand::rngs::StdRng;

    #[test]
    fn a_depth_curve_counts_as_the_design_tables_say() {
        let fungus = DepthCurve { floors: (5, 26), intercept: -200, slope: 60, chance_pct: 15, max: 10 };
        assert_eq!([2, 10, 20, 26].map(|d| fungus.base(d)), [0, 4, 10, 10]);
        let moss = DepthCurve { floors: (2, 20), intercept: 600, slope: -25, chance_pct: 15, max: 6 };
        assert_eq!([2, 10, 20, 26].map(|d| moss.base(d)), [5, 3, 1, 0]);
        let roots = DepthCurve { floors: (2, 4), intercept: 500, slope: -100, chance_pct: 0, max: 3 };
        assert_eq!([2, 10, 20, 26].map(|d| roots.base(d)), [3, 0, 0, 0]);
        let rubble = DepthCurve { floors: (6, 26), intercept: -100, slope: 30, chance_pct: 30, max: 6 };
        assert_eq!([2, 10, 20, 26].map(|d| rubble.base(d)), [0, 2, 5, 6]);
        let bones = DepthCurve { floors: (12, 26), intercept: 0, slope: 15, chance_pct: 30, max: 4 };
        assert_eq!([2, 10, 20, 26].map(|d| bones.base(d)), [0, 0, 3, 3]);
        let ash = DepthCurve { floors: (18, 26), intercept: -1700, slope: 100, chance_pct: 15, max: 8 };
        assert_eq!([2, 10, 20, 26].map(|d| ash.base(d)), [0, 0, 3, 8]);
    }

    #[test]
    fn a_bonus_roll_never_lifts_a_count_past_its_most() {
        let always = DepthCurve { floors: (3, 9), intercept: 0, slope: 0, chance_pct: 100, max: 4 };
        let mut rng = StdRng::seed_from_u64(1);
        assert_eq!(always.count(5, &mut rng), 4, "every roll succeeds, up to the most");
        assert_eq!(always.count(2, &mut rng), 0, "and none off its floors");
        assert_eq!(always.count(10, &mut rng), 0);
        let never = DepthCurve { chance_pct: 0, intercept: 200, ..always };
        assert_eq!(never.count(5, &mut rng), 2, "no roll, the line alone");
    }

    /// Open floor with a lake and its shore, a bridge, an opening, and the
    /// ways in and out, and the tile laid over it.
    fn patched(tile: &str, on_surface: bool) -> (BaseContext, Vec<Point>) {
        let mut tiles = TileRegistry::standard();
        let props = if on_surface { TileProps::floor(tile).on_surface() } else { TileProps::floor(tile) };
        let laid = tiles.register(props).unwrap();
        tiles.register(TileProps::floor("bones").on_surface()).unwrap();
        let water = tiles.register(TileProps::named("water").footing(Footing::Deep)).unwrap();
        let mut ctx = BaseContext::blank(30, 20, tiles.clone(), tiles.expect("floor"));
        let lake: Vec<Point> = (5..9).map(|x| Point::new(x, 5)).collect();
        for p in &lake {
            ctx.terrain_mut().set(*p, water);
        }
        let shore: Vec<Point> = (5..9).map(|x| Point::new(x, 6)).collect();
        let bridge = vec![Point::new(12, 5)];
        let ways = [Point::new(1, 1), Point::new(28, 18)];
        ctx.emit(Lake { cells: lake.clone(), wreath: shore.clone() });
        ctx.emit(Bridge { cells: bridge.clone(), facing: Direction::East, detour: 0 });
        ctx.emit(StartPoint(ways[0]));
        ctx.emit(ExitPoint(ways[1]));
        Chain::new().then(Patches { name: "patches", tile: laid, count: 12, size: (40, 60) }).run(&mut ctx, RunSeed(3)).unwrap();
        let kept = lake.into_iter().chain(shore).chain(bridge).chain(ways).collect();
        (ctx, kept)
    }

    #[test]
    fn a_patch_lies_on_walkable_ground_and_on_no_liquid_or_way() {
        let (ctx, kept) = patched("moss", false);
        let moss = ctx.tiles().expect("moss");
        assert!(ctx.terrain().iter().filter(|(_, t)| *t == moss).count() > 40, "it laid a good deal");
        assert!(kept.iter().all(|p| ctx.terrain().get(*p) != Some(moss)), "and none of it on what it keeps off");
    }

    #[test]
    fn a_surface_patch_leaves_what_already_lies_there() {
        let (mut ctx, _) = patched("ash", true);
        let ash = ctx.tiles().expect("ash");
        let lying = |ctx: &BaseContext| ctx.terrain().iter().filter(|(p, _)| ctx.surface().get(*p) == Some(ash)).count();
        let before = lying(&ctx);
        let other = ctx.tiles().expect("bones");
        Chain::new().then(Patches { name: "more", tile: other, count: 40, size: (40, 60) }).run(&mut ctx, RunSeed(4)).unwrap();
        assert_eq!(lying(&ctx), before, "none of the first patch was buried");
        assert!(ctx.terrain().iter().any(|(p, _)| ctx.surface().get(p) == Some(other)), "and the second lay beside it");
    }

    #[test]
    fn a_surface_patch_leaves_the_ground_under_it() {
        let (ctx, kept) = patched("ash", true);
        let (ash, floor) = (ctx.tiles().expect("ash"), ctx.tiles().expect("floor"));
        let lying: Vec<Point> = ctx.terrain().iter().map(|(p, _)| p).filter(|p| ctx.surface().get(*p) == Some(ash)).collect();
        assert!(lying.len() > 40, "it laid a good deal");
        assert!(lying.iter().all(|p| ctx.terrain().get(*p) == Some(floor)), "and the ground is as it was");
        assert!(kept.iter().all(|p| ctx.surface().get(*p).is_none()), "and none of it on what it keeps off");
    }
}
