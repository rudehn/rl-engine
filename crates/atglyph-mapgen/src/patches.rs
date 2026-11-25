//! What grows on a floor, and how much of it a depth gets.
//!
//! [`Patches`] lays clusters of a tile, moss, fungus, rubble, bones, ash,
//! where its [`PatchOn`] form lets one lie: open ground by default, or a
//! tile's own cells, the ground beside one, what lies on the surface, or
//! the corners and the cells along the walls. A tile that lies on the
//! surface is laid there, with the ground left under it and whatever
//! already lies there left alone unless the form is to replace it; any
//! other replaces the ground. Every form keeps off the bridges, the
//! openings and the ways in and out, by as many steps as it is told, and
//! every form but a tile's own keeps off liquids and their edges: the
//! [`KeepOff`] a floor's outputs name.
//!
//! A patch grows on any [`PatchGround`], the map being generated or, in
//! the Bevy layer, the live map a game plays on, inside a mask of cells
//! when given one, so what a floor grows in generation it can grow again
//! in play, draw for draw. Each one laid is published as a [`Patch`].
//!
//! [`DepthCurve`] is how many of something a floor gets, by the formula of
//! Brogue's autogenerators: a straight line in the depth, then a bonus roll
//! repeated until it fails or the most is reached. So what grows on a floor
//! fades in and out with depth rather than switching at a boundary.

use atglyph_core::{Direction, Grid2D, GridRect, Point};
use atglyph_grid::{BitGrid, Footing, TileId, TileTables};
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

/// What a patch grows on: the map being generated, or a live one in play.
///
/// Cells are read and written in the ground's own coordinates, those of
/// [`bounds`](Self::bounds); a cell off it, or not there to read, has no
/// ground and nothing lying on it.
pub trait PatchGround {
    /// Every cell a patch may take, and the origin a mask is indexed from.
    fn bounds(&self) -> GridRect;
    /// The cell's own tile at `p`.
    fn ground(&self, p: Point) -> Option<TileId>;
    /// What lies on the surface at `p`.
    fn lying(&self, p: Point) -> Option<TileId>;
    /// Lays `tile` at `p`: on the surface for a tile that lies there,
    /// leaving the ground under it, and as the ground otherwise.
    fn lay(&mut self, p: Point, tile: TileId);
}

impl PatchGround for BaseContext {
    fn bounds(&self) -> GridRect {
        GridRect::new(0, 0, self.terrain().width(), self.terrain().height())
    }

    fn ground(&self, p: Point) -> Option<TileId> {
        self.terrain().get(p)
    }

    fn lying(&self, p: Point) -> Option<TileId> {
        self.surface().get(p)
    }

    fn lay(&mut self, p: Point, tile: TileId) {
        if self.tiles().get(tile).surface {
            self.surface_mut().set(p, Some(tile));
        } else {
            self.terrain_mut().set(p, tile);
        }
    }
}

/// Where a patch may lie: the test of one cell, for the cell it starts on
/// and each it grows onto.
///
/// One vocabulary for whatever places by the shape of the ground, so a
/// rule placing one thing asks [`admits`](Self::admits) of a single cell
/// as a patch asks it of its start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PatchOn {
    /// Open ground: a cell whose own tile is walked on, and no liquid.
    #[default]
    Open,
    /// Cells whose own tile is this one, walked on or not, such as deep
    /// water.
    Tile(TileId),
    /// Open ground with this tile, in either layer, on one of its eight
    /// neighbours.
    Beside(TileId),
    /// Cells where this tile lies on the surface, which a patch of a
    /// surface tile replaces.
    Lying(TileId),
    /// Open ground in a corner, a wall on two adjoining cardinal sides, to
    /// start; open ground with a wall on any cardinal side, to grow along.
    /// A wall is ground no body passes that is not a liquid.
    Corners,
}

impl PatchOn {
    /// Whether a patch may start at `p`, and, for one thing placed by this
    /// form, whether it may stand there. For every form but
    /// [`Corners`](Self::Corners) it is also where a patch may grow.
    pub fn admits(&self, at: &impl PatchGround, tables: &TileTables, p: Point) -> bool {
        match *self {
            PatchOn::Open => open(at, tables, p),
            PatchOn::Tile(t) => at.ground(p) == Some(t),
            PatchOn::Beside(t) => {
                open(at, tables, p) && Direction::ALL.iter().map(|d| p + d.offset()).any(|n| at.ground(n) == Some(t) || at.lying(n) == Some(t))
            }
            PatchOn::Lying(t) => at.lying(p) == Some(t),
            PatchOn::Corners => {
                open(at, tables, p)
                    && Direction::CARDINALS.iter().any(|d| wall(at, tables, p + d.offset()) && wall(at, tables, p + d.rotate_cw().rotate_cw().offset()))
            }
        }
    }

    /// Whether a patch already growing may take `p`.
    fn extends(&self, at: &impl PatchGround, tables: &TileTables, p: Point) -> bool {
        match self {
            PatchOn::Corners => open(at, tables, p) && Direction::CARDINALS.iter().any(|d| wall(at, tables, p + d.offset())),
            _ => self.admits(at, tables, p),
        }
    }
}

/// Whether `p` is open ground: walked on, and no liquid.
fn open(at: &impl PatchGround, tables: &TileTables, p: Point) -> bool {
    at.ground(p).is_some_and(|t| tables.walkable[t.index()] && tables.footing[t.index()] == Footing::Ground)
}

/// Whether `p` is a wall: ground no body passes, which a closed door is
/// not, and no liquid. Nothing off the ground is a wall.
fn wall(at: &impl PatchGround, tables: &TileTables, p: Point) -> bool {
    at.ground(p).is_some_and(|t| !tables.passable[t.index()] && tables.footing[t.index()] == Footing::Ground)
}

/// What a patch keeps off, as a floor's outputs name it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeepOff {
    /// The ways in and out, kept off by every form and by as many steps
    /// as a patch's [`clear`](Patches::clear) asks.
    pub ways: Vec<Point>,
    /// Every lake's cells and its wreath, kept off by every form but
    /// [`PatchOn::Tile`], which is how a patch lies on a liquid.
    pub shores: Vec<Point>,
    /// The bridges and openings, kept off by every form: what crosses or
    /// joins stays as it was built.
    pub fixed: Vec<Point>,
}

impl KeepOff {
    /// What `ctx`'s outputs name: its [`StartPoint`]s and [`ExitPoint`]s,
    /// [`Lake`]s, [`Bridge`]s and [`Opening`]s.
    pub fn of(ctx: &BaseContext) -> KeepOff {
        let outputs = ctx.outputs();
        KeepOff {
            ways: outputs.iter::<StartPoint>().map(|s| s.0).chain(outputs.iter::<ExitPoint>().map(|e| e.0)).collect(),
            shores: outputs.iter::<Lake>().flat_map(|l| l.cells.iter().chain(&l.wreath).copied()).collect(),
            fixed: outputs
                .iter::<Bridge>()
                .flat_map(|b| b.cells.iter().copied())
                .chain(outputs.iter::<Opening>().flat_map(|o| o.cells.iter().copied()))
                .collect(),
        }
    }
}

/// One patch laid: what, and every cell of it in the order it grew, the
/// first being where it started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Patch {
    /// The tile laid.
    pub tile: TileId,
    /// Every cell laid, in the order it grew.
    pub cells: Vec<Point>,
}

/// Lays `count` clusters of [`tile`](Self::tile), each grown from a random
/// cell its [`on`](Self::on) form admits to a size drawn from
/// [`size`](Self::size), publishing a [`Patch`] for each.
#[derive(Debug, Clone, PartialEq, Eq)]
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
    /// Where a cluster may lie.
    pub on: PatchOn,
    /// The fewest steps, counting a diagonal as one, between a way in or
    /// out and the nearest cell a cluster takes; the way itself is never
    /// taken, so 0 and 1 keep off only the way.
    pub clear: u32,
    /// The only cells a cluster may take, indexed from the origin of the
    /// ground's [`bounds`](PatchGround::bounds); `None` is all of them.
    pub within: Option<BitGrid>,
}

impl Patches {
    /// `count` clusters of `tile` on open ground, of `size` cells, kept off
    /// the ways themselves and nothing more, anywhere on the floor.
    pub fn new(name: &'static str, tile: TileId, count: u32, size: (u32, u32)) -> Self {
        Self { name, tile, count, size, on: PatchOn::Open, clear: 0, within: None }
    }

    /// Builder: where a cluster may lie.
    pub fn on(mut self, on: PatchOn) -> Self {
        self.on = on;
        self
    }

    /// Builder: how many steps a cluster keeps from the ways in and out.
    pub fn clear(mut self, steps: u32) -> Self {
        self.clear = steps;
        self
    }

    /// Builder: the only cells a cluster may take.
    pub fn within(mut self, mask: BitGrid) -> Self {
        self.within = Some(mask);
        self
    }

    /// Grows every cluster on `at`, keeping off `keep`, and returns each
    /// one laid; fewer than [`count`](Self::count) when no cell is left to
    /// start one. The one way a patch is grown, in generation and in play
    /// alike, so the two lay the same cells from the same draws.
    pub fn grow(&self, at: &mut impl PatchGround, tables: &TileTables, keep: &KeepOff, rng: &mut impl Rng) -> Vec<Patch> {
        let bounds = at.bounds();
        let room = self.room(bounds, keep);
        // On the surface a cell holds one thing, so a patch leaves what
        // already lies there rather than burying a smaller one whole,
        // unless its form is to replace it.
        let leaves = tables.surface[self.tile.index()] && !matches!(self.on, PatchOn::Lying(_));
        let free = |at: &_, p: Point| room.contains(p - bounds.origin()) && !(leaves && PatchGround::lying(at, p).is_some());
        let mut patches = Vec::new();
        for _ in 0..self.count {
            let starts: Vec<Point> = bounds.cells().filter(|p| free(&*at, *p) && self.on.admits(&*at, tables, *p)).collect();
            if starts.is_empty() {
                break;
            }
            let size = rng.random_range(self.size.0..=self.size.1);
            let mut frontier = vec![starts[rng.random_range(0..starts.len())]];
            let mut seen = BitGrid::new(bounds.width, bounds.height);
            seen.insert(frontier[0] - bounds.origin());
            let mut cells = Vec::new();
            while (cells.len() as u32) < size && !frontier.is_empty() {
                let p = frontier.swap_remove(rng.random_range(0..frontier.len()));
                at.lay(p, self.tile);
                cells.push(p);
                for d in Direction::CARDINALS {
                    let n = p + d.offset();
                    if free(&*at, n) && !seen.contains(n - bounds.origin()) && self.on.extends(&*at, tables, n) {
                        seen.insert(n - bounds.origin());
                        frontier.push(n);
                    }
                }
            }
            patches.push(Patch { tile: self.tile, cells });
        }
        patches
    }

    /// The cells of `bounds` a cluster may take before its form is asked,
    /// indexed from its origin: the mask, less what is kept off.
    fn room(&self, bounds: GridRect, keep: &KeepOff) -> BitGrid {
        let mut room = self.within.clone().unwrap_or_else(|| {
            let mut all = BitGrid::new(bounds.width, bounds.height);
            all.fill();
            all
        });
        let shores = if matches!(self.on, PatchOn::Tile(_)) { &[][..] } else { &keep.shores[..] };
        let reach = self.clear.max(1) as i32 - 1;
        let near_ways = keep.ways.iter().flat_map(|w| GridRect::new(w.x - reach, w.y - reach, 2 * reach + 1, 2 * reach + 1).cells());
        for p in keep.fixed.iter().chain(shores).copied().chain(near_ways) {
            room.set(p - bounds.origin(), false);
        }
        room
    }
}

impl Pass for Patches {
    fn name(&self) -> &'static str {
        self.name
    }

    fn phase(&self) -> Phase {
        Phase::Finish
    }

    fn apply(&self, ctx: &mut BaseContext) -> Result<(), BuildError> {
        let tables = ctx.tiles().tables();
        let keep = KeepOff::of(ctx);
        let mut rng = ctx.rng().clone();
        let patches = self.grow(ctx, &tables, &keep, &mut rng);
        ctx.set_rng(rng);
        for patch in patches {
            ctx.emit(patch);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chain::Chain;
    use atglyph_core::RunSeed;
    use atglyph_core::geometry::chebyshev;
    use atglyph_grid::{Terrain, TileProps, TileRegistry};
    use rand::SeedableRng;
    use rand::rngs::StdRng;
    use std::collections::BTreeSet;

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

    /// What [`floor`] keeps patches off, by why.
    struct Kept {
        lake: Vec<Point>,
        shore: Vec<Point>,
        fixed: Vec<Point>,
        ways: [Point; 2],
    }

    impl Kept {
        fn all(&self) -> Vec<Point> {
            self.lake.iter().chain(&self.shore).chain(&self.fixed).chain(&self.ways).copied().collect()
        }
    }

    /// Open floor walled round, with a deep lake and its shallow shore, a
    /// bridge, a walled nook whose doorway is an opening, and the ways in
    /// and out in two of the corners. Moss is a cell's own tile; ash,
    /// bones, embers and scum lie on the surface.
    fn floor() -> (BaseContext, Kept) {
        let mut tiles = TileRegistry::standard();
        tiles.register(TileProps::floor("moss")).unwrap();
        for lying in ["ash", "bones", "embers", "scum"] {
            tiles.register(TileProps::floor(lying).on_surface()).unwrap();
        }
        let water = tiles.register(TileProps::named("water").footing(Footing::Deep)).unwrap();
        let shallow = tiles.register(TileProps::floor("shallow")).unwrap();
        let wall = tiles.expect("wall");
        let mut ctx = BaseContext::blank(30, 20, tiles.clone(), tiles.expect("floor"));
        let nook = GridRect::new(15, 10, 8, 7);
        let doorway = Point::new(18, 10);
        for p in GridRect::new(0, 0, 30, 20).border().chain(nook.border().filter(|p| *p != doorway)) {
            ctx.terrain_mut().set(p, wall);
        }
        let lake: Vec<Point> = (5..9).map(|x| Point::new(x, 5)).collect();
        let shore: Vec<Point> = (5..9).map(|x| Point::new(x, 6)).collect();
        for (p, t) in lake.iter().map(|p| (p, water)).chain(shore.iter().map(|p| (p, shallow))) {
            ctx.terrain_mut().set(*p, t);
        }
        let bridge = Point::new(12, 5);
        let ways = [Point::new(1, 1), Point::new(28, 18)];
        ctx.emit(Lake { cells: lake.clone(), wreath: shore.clone() });
        ctx.emit(Bridge { cells: vec![bridge], facing: Direction::East, detour: 0 });
        ctx.emit(Opening { cells: vec![doorway], facing: Direction::North, areas: (0, 1), join: crate::accrete::Join::Arch });
        ctx.emit(StartPoint(ways[0]));
        ctx.emit(ExitPoint(ways[1]));
        (ctx, Kept { lake, shore, fixed: vec![bridge, doorway], ways })
    }

    /// Runs `patches` over `ctx` as a pass of its own, and every patch it
    /// published.
    fn lay(ctx: &mut BaseContext, patches: Patches, seed: u64) -> Vec<Patch> {
        let before = ctx.outputs().iter::<Patch>().count();
        Chain::new().then(patches).run(ctx, RunSeed(seed)).unwrap();
        ctx.outputs().iter::<Patch>().skip(before).cloned().collect()
    }

    /// Every cell any of `patches` laid.
    fn laid(patches: &[Patch]) -> BTreeSet<Point> {
        patches.iter().flat_map(|p| p.cells.iter().copied()).collect()
    }

    /// The floor with `tile` patched over it by the open form.
    fn patched(tile: &str) -> (BaseContext, Kept) {
        let (mut ctx, kept) = floor();
        let tile = ctx.tiles().expect(tile);
        lay(&mut ctx, Patches::new("patches", tile, 12, (40, 60)), 3);
        (ctx, kept)
    }

    /// Whether `p` of `terrain` is a wall to the corner form: ground no
    /// body passes, and not a liquid.
    fn is_wall(terrain: &Terrain, tables: &TileTables, p: Point) -> bool {
        terrain.get(p).is_some_and(|t| !tables.passable[t.index()] && tables.footing[t.index()] == Footing::Ground)
    }

    #[test]
    fn a_patch_lies_on_walkable_ground_and_on_no_liquid_or_way() {
        let (ctx, kept) = patched("moss");
        let moss = ctx.tiles().expect("moss");
        assert!(ctx.terrain().iter().filter(|(_, t)| *t == moss).count() > 40, "it laid a good deal");
        assert!(kept.all().iter().all(|p| ctx.terrain().get(*p) != Some(moss)), "and none of it on what it keeps off");
    }

    #[test]
    fn a_surface_patch_leaves_what_already_lies_there() {
        let (mut ctx, _) = patched("ash");
        let ash = ctx.tiles().expect("ash");
        let lying = |ctx: &BaseContext| ctx.terrain().iter().filter(|(p, _)| ctx.surface().get(*p) == Some(ash)).count();
        let before = lying(&ctx);
        let other = ctx.tiles().expect("bones");
        lay(&mut ctx, Patches::new("more", other, 40, (40, 60)), 4);
        assert_eq!(lying(&ctx), before, "none of the first patch was buried");
        assert!(ctx.terrain().iter().any(|(p, _)| ctx.surface().get(p) == Some(other)), "and the second lay beside it");
    }

    #[test]
    fn a_surface_patch_leaves_the_ground_under_it() {
        let (ctx, kept) = patched("ash");
        let (ash, floor) = (ctx.tiles().expect("ash"), ctx.tiles().expect("floor"));
        let lying: Vec<Point> = ctx.terrain().iter().map(|(p, _)| p).filter(|p| ctx.surface().get(*p) == Some(ash)).collect();
        assert!(lying.len() > 40, "it laid a good deal");
        assert!(lying.iter().all(|p| ctx.terrain().get(*p) == Some(floor)), "and the ground is as it was");
        assert!(kept.all().iter().all(|p| ctx.surface().get(*p).is_none()), "and none of it on what it keeps off");
    }

    #[test]
    fn a_patch_on_a_tile_lies_only_where_the_ground_is_that_tile() {
        let (mut ctx, kept) = floor();
        let (water, scum) = (ctx.tiles().expect("water"), ctx.tiles().expect("scum"));
        assert!(!ctx.tiles().get(water).walkable, "the lake is no ground to walk");
        let cells = laid(&lay(&mut ctx, Patches::new("scum", scum, 40, (40, 60)).on(PatchOn::Tile(water)), 5));
        assert_eq!(cells, kept.lake.iter().copied().collect(), "it covers the lake, which no other form may, and nothing else");
        assert!(cells.iter().all(|p| ctx.terrain().get(*p) == Some(water)), "and leaves the water under it");
    }

    #[test]
    fn a_patch_beside_a_tile_lies_only_on_open_ground_touching_it() {
        let (mut ctx, kept) = floor();
        let (moss, shallow, floor) = (ctx.tiles().expect("moss"), ctx.tiles().expect("shallow"), ctx.tiles().expect("floor"));
        let before = ctx.terrain().clone();
        let cells = laid(&lay(&mut ctx, Patches::new("moss", moss, 40, (40, 60)).on(PatchOn::Beside(shallow)), 6));
        assert!(!cells.is_empty(), "it laid some");
        assert!(cells.iter().all(|p| before.get(*p) == Some(floor)), "only on open ground, the shallows themselves kept off as a shore");
        assert!(cells.iter().all(|p| kept.shore.iter().any(|s| chebyshev(*s, *p) == 1)), "and only beside the shallows");
    }

    #[test]
    fn a_patch_lying_on_a_tile_replaces_only_that_tile() {
        let (mut ctx, _) = patched("ash");
        let (ash, bones, embers) = (ctx.tiles().expect("ash"), ctx.tiles().expect("bones"), ctx.tiles().expect("embers"));
        lay(&mut ctx, Patches::new("bones", bones, 40, (40, 60)), 7);
        let before = ctx.surface().clone();
        let cells = laid(&lay(&mut ctx, Patches::new("embers", embers, 40, (40, 60)).on(PatchOn::Lying(ash)), 8));
        assert!(!cells.is_empty(), "it laid some");
        assert!(cells.iter().all(|p| before.get(*p) == Some(ash) && ctx.surface().get(*p) == Some(embers)), "each over ash, replacing it");
        let changed: BTreeSet<Point> = ctx.terrain().iter().map(|(p, _)| p).filter(|p| before.get(*p) != ctx.surface().get(*p)).collect();
        assert_eq!(changed, cells, "and nothing else changed, the bones least of all");
    }

    #[test]
    fn a_patch_in_corners_starts_between_two_walls_and_keeps_to_cells_against_one() {
        let (mut ctx, _) = floor();
        let (moss, floor) = (ctx.tiles().expect("moss"), ctx.tiles().expect("floor"));
        let (before, tables) = (ctx.terrain().clone(), ctx.tiles().tables());
        let patches = lay(&mut ctx, Patches::new("moss", moss, 40, (3, 8)).on(PatchOn::Corners), 9);
        assert!(!patches.is_empty(), "it laid some");
        let walls = |p: Point| Direction::CARDINALS.map(|d| is_wall(&before, &tables, p + d.offset()));
        for patch in &patches {
            let [n, e, s, w] = walls(patch.cells[0]);
            assert!((n || s) && (e || w), "{:?} starts in a corner", patch.cells);
            assert!(patch.cells.iter().all(|p| before.get(*p) == Some(floor) && walls(*p).contains(&true)), "{:?} keeps to the walls", patch.cells);
        }
    }

    #[test]
    fn a_patch_kept_clear_of_the_ways_lies_no_nearer_to_them_than_it_is_told() {
        let (mut ctx, kept) = floor();
        let moss = ctx.tiles().expect("moss");
        let cells = laid(&lay(&mut ctx, Patches::new("moss", moss, 40, (40, 60)).clear(3), 10));
        let nearest = cells.iter().map(|p| kept.ways.map(|w| chebyshev(w, *p)).into_iter().min().unwrap()).min();
        assert_eq!(nearest, Some(3), "it comes as near as three steps and no nearer");
    }

    #[test]
    fn every_form_keeps_off_bridges_openings_and_the_ways() {
        let [ground, ash] = ["floor", "ash"].map(|t| floor().0.tiles().expect(t));
        for on in [PatchOn::Open, PatchOn::Tile(ground), PatchOn::Beside(ground), PatchOn::Lying(ash), PatchOn::Corners] {
            let (mut ctx, kept) = floor();
            let (ash, moss, embers) = (ctx.tiles().expect("ash"), ctx.tiles().expect("moss"), ctx.tiles().expect("embers"));
            let everywhere: Vec<Point> = ctx.terrain().iter().map(|(p, _)| p).collect();
            for p in everywhere {
                ctx.surface_mut().set(p, Some(ash));
            }
            let tile = if matches!(on, PatchOn::Lying(_)) { embers } else { moss };
            let cells = laid(&lay(&mut ctx, Patches::new("any", tile, 60, (40, 60)).on(on), 11));
            assert!(!cells.is_empty(), "{on:?} laid some");
            let off: Vec<&Point> = kept.fixed.iter().chain(&kept.ways).filter(|p| cells.contains(p)).collect();
            assert!(off.is_empty(), "{on:?} lay on {off:?}");
        }
    }

    #[test]
    fn a_patch_in_a_mask_lays_nothing_outside_it_and_nothing_at_all_in_an_empty_one() {
        let (mut ctx, _) = floor();
        let moss = ctx.tiles().expect("moss");
        let mut left = BitGrid::new(30, 20);
        for p in GridRect::new(0, 0, 10, 20).cells() {
            left.insert(p);
        }
        let cells = laid(&lay(&mut ctx, Patches::new("moss", moss, 40, (40, 60)).within(left), 12));
        assert!(!cells.is_empty(), "it laid some");
        assert!(cells.iter().all(|p| p.x < 10), "and all of it inside the mask");

        let (mut ctx, _) = floor();
        let before = ctx.terrain().clone();
        assert!(lay(&mut ctx, Patches::new("moss", moss, 40, (40, 60)).within(BitGrid::new(30, 20)), 13).is_empty(), "no patch in an empty mask");
        assert_eq!(ctx.terrain(), &before, "and no cell changed");
    }

    #[test]
    fn every_patch_laid_is_published_with_its_cells() {
        let (mut ctx, _) = floor();
        let moss = ctx.tiles().expect("moss");
        let patches = lay(&mut ctx, Patches::new("moss", moss, 12, (40, 60)), 14);
        assert_eq!(patches.len(), 12, "one for each patch");
        assert!(patches.iter().all(|p| p.tile == moss && (1..=60).contains(&p.cells.len())), "each of the tile, at most its size");
        let mossy: BTreeSet<Point> = ctx.terrain().iter().filter(|(_, t)| *t == moss).map(|(p, _)| p).collect();
        assert_eq!(laid(&patches), mossy, "and together every cell laid");
    }

    #[test]
    fn a_patch_reads_the_same_from_a_literal_and_from_new() {
        let moss = floor().0.tiles().expect("moss");
        let literal = Patches { name: "moss", tile: moss, count: 12, size: (40, 60), on: PatchOn::Open, clear: 0, within: None };
        assert_eq!(Patches::new("moss", moss, 12, (40, 60)), literal);
    }
}
