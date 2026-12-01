//! Cutting loops through the walls of a grown place, so there is more
//! than one way round.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use atglyph_core::{Direction, Grid, Grid2D, Point};
use atglyph_grid::{BitGrid, Terrain, TileId};
use rand::Rng;
use rand::seq::SliceRandom;

use crate::accrete::{Area, Join, Opening};
use crate::chain::{BuildError, Pass, Phase};
use crate::context::BaseContext;
use crate::dungeon::{DoorWalk, lock_cells};
use crate::walk::{UNREACHED, steps_between, walks_under};

/// Opens doors through walls whose two sides are a step apart across the
/// wall and far apart on foot.
///
/// Accretion alone builds a tree, one way to anywhere. A candidate is a
/// wall cell with an area's floor on opposite sides and solid wall on the
/// other two, not beside an opening already there, so a loop never widens
/// a way through. Which areas a door may join is [`pairs`](Self::pairs),
/// and the order candidates are tried in is [`order`](Self::order). The
/// detour is the walk between the two floor cells as the place stands,
/// through every cell the registry marks passable, a shut door included,
/// and never through an opening joined locked or sealed, as the exit is
/// drawn; a door counts for every detour measured after it, since one
/// door shortens the others. No door is cut between floor that only a
/// lock or a seal parts, so a loop never reaches round one.
///
/// Each door is an [`Opening`] joined [`Join::Door`], facing from the area
/// behind it into the area ahead; one cut through an area's own wall names
/// that area twice. It reads [`Area`]s and does nothing on a map with
/// none, and never cuts into one painted from a prefab, whose
/// [`Area::entries`] are its only ways in.
#[derive(Debug, Clone, Copy)]
pub struct OpenLoops {
    /// The tile a loop opens as.
    pub door: TileId,
    /// The detour, in orthogonal steps, a loop is cut for: longest first
    /// cuts one of at least this many, and shuffled one of more, as
    /// Brogue's rule reads.
    pub min_detour: u32,
    /// The most loops to open; `u32::MAX` for no most, which is Brogue's.
    pub max: u32,
    /// The order the candidates are tried in.
    pub order: LoopOrder,
    /// Which floor a loop may join.
    pub pairs: LoopPairs,
}

/// The order [`OpenLoops`] tries its candidates in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LoopOrder {
    /// The longest detour first, each measured again after every door,
    /// until the longest left is shorter than the threshold: the engine's
    /// own rule. It is what makes a capped number of loops worth having: a
    /// door that saves three steps is a second door, and one that saves
    /// sixty is another way round. A candidate with no walk at all between
    /// its sides is never cut.
    #[default]
    LongestFirst,
    /// Every wall cell once, in one order drawn from the pass's stream,
    /// the pair across it tried before the pair down, each cut when its
    /// detour as it is reached is longer than the threshold or there is no
    /// walk between its sides at all. From Brogue, where loops land
    /// wherever a long way round is met, not only at the longest ones.
    Shuffled,
}

/// Which floor [`OpenLoops`] may join through a wall.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LoopPairs {
    /// Two different areas not already joined, one door a pair at most,
    /// whichever side of a wall each lies on, so a piece that wraps
    /// another's corner and meets it along two walls still gains one: the
    /// engine's own rule. Longest first draws one candidate per pair.
    #[default]
    OnePerPair,
    /// Any area's floor on both sides, the same area included, as many
    /// doors to a pair as qualify. From Brogue, where a cave that curls
    /// round is cut through its own wall.
    Any,
}

fn passable_at(terrain: &Terrain, passable: &[bool], p: Point) -> bool {
    terrain.get(p).is_some_and(|t| passable[t.index()])
}

/// A pair of areas, whichever is named first: a piece that wraps
/// another's corner meets it along two walls, and is still one pair.
fn pair((a, b): (usize, usize)) -> (usize, usize) {
    (a.min(b), a.max(b))
}

impl Pass for OpenLoops {
    fn name(&self) -> &'static str {
        "open_loops"
    }
    fn phase(&self) -> Phase {
        Phase::Structures
    }
    fn apply(&self, ctx: &mut BaseContext) -> Result<(), BuildError> {
        let bounds = ctx.terrain().bounds();
        if bounds.width < 3 || bounds.height < 3 {
            return Ok(());
        }
        let mut owner = Grid::<u32>::filled(bounds.width, bounds.height, 0);
        // A painted piece is entered only at its entries, by its own join,
        // so no wall of one is a candidate.
        for a in ctx.outputs().iter::<Area>().filter(|a| a.entries.is_none()) {
            for c in &a.cells {
                owner.set(*c, a.index as u32 + 1);
            }
        }
        // A `BTreeSet` so it is walked in one order on every run.
        let joined: BTreeSet<(usize, usize)> = ctx.outputs().iter::<Opening>().map(|o| pair(o.areas)).collect();
        // Every opening's cells and the cells beside them: where a door
        // would widen a way through that is already there.
        let mut barred = BitGrid::new(bounds.width, bounds.height);
        for o in ctx.outputs().iter::<Opening>() {
            for c in &o.cells {
                bar(&mut barred, *c);
            }
        }
        let cutting = Cutting { passable: ctx.tiles().tables().passable, owner, barred, joined, pairs: self.pairs };
        match self.order {
            LoopOrder::LongestFirst => self.longest_first(ctx, cutting),
            LoopOrder::Shuffled => self.shuffled(ctx, cutting),
        }
        Ok(())
    }
}

impl OpenLoops {
    fn longest_first(&self, ctx: &mut BaseContext, mut cutting: Cutting) {
        let bounds = ctx.terrain().bounds();
        let (w, h) = (bounds.width, bounds.height);
        let found = bounds.inflate(-1).cells().flat_map(|p| [Direction::East, Direction::South].map(|facing| (p, facing)));
        let found: Vec<Candidate> = found.filter_map(|(p, facing)| cutting.candidate(ctx.terrain(), p, facing)).collect();
        let mut candidates: Vec<Candidate> = match self.pairs {
            // One drawn per pair, so no pair gains two doors. A `BTreeMap`
            // so the pairs are walked in one order on every run.
            LoopPairs::OnePerPair => {
                let mut by_pair: BTreeMap<(usize, usize), Vec<Candidate>> = BTreeMap::new();
                for c in found {
                    by_pair.entry(pair(c.areas)).or_default().push(c);
                }
                by_pair.into_values().map(|cells| cells[ctx.rng().random_range(0..cells.len())]).collect()
            }
            LoopPairs::Any => found,
        };

        // The walk between a candidate's two sides as the place stands,
        // by the rule the exit is drawn by: through shut doors and never
        // through a lock. A side a later pass has built over is no way
        // through at all.
        let rule = DoorWalk::new(ctx, true);
        let measure = |terrain: &Terrain, c: &Candidate| {
            let open = |q: Point| rule.open(terrain, q);
            steps_between(w, h, open, c.at - c.facing.offset(), c.at + c.facing.offset())
        };
        for c in &mut candidates {
            c.detour = measure(ctx.terrain(), c);
        }
        candidates.retain(|c| c.detour != UNREACHED);

        let mut opened = 0;
        while opened < self.max {
            candidates.retain(|c| !cutting.barred.contains(c.at));
            // A door only ever shortens a walk, so a detour measured before
            // the last door is a ceiling on what it is now. Longest ceiling
            // first, each measured again, until the longest found is no
            // shorter than every ceiling left: that one is the longest, and
            // most candidates were never measured twice. `sort_by_key` is
            // stable, so equal ceilings keep the order they were found in.
            candidates.sort_by_key(|c| Reverse(c.detour));
            let mut best: Option<usize> = None;
            for i in 0..candidates.len() {
                if best.is_some_and(|b| candidates[b].detour >= candidates[i].detour) {
                    break;
                }
                candidates[i].detour = measure(ctx.terrain(), &candidates[i]);
                if best.is_none_or(|b| candidates[i].detour > candidates[b].detour) {
                    best = Some(i);
                }
            }
            let Some(best) = best else { break };
            if candidates[best].detour < self.min_detour {
                break;
            }
            cutting.cut(ctx, self.door, candidates.remove(best));
            opened += 1;
        }
    }

    fn shuffled(&self, ctx: &mut BaseContext, mut cutting: Cutting) {
        let rule = DoorWalk::new(ctx, true);
        let locks = lock_cells(ctx);
        let mut cells: Vec<Point> = ctx.terrain().bounds().inflate(-1).cells().collect();
        cells.shuffle(ctx.rng());
        let mut opened = 0;
        for p in cells {
            if opened >= self.max {
                break;
            }
            for facing in [Direction::East, Direction::South] {
                let Some(c) = cutting.candidate(ctx.terrain(), p, facing) else { continue };
                if self.far_apart(ctx.terrain(), &rule, &locks, &c) {
                    cutting.cut(ctx, self.door, c);
                    opened += 1;
                    break;
                }
            }
        }
    }

    /// Whether `c`'s two sides are walked on and the walk between them as
    /// the place stands is longer than the threshold, or there is none at
    /// all: none even through every lock and seal, since floor a lock
    /// parts is kept apart by it, not out of reach.
    fn far_apart(&self, terrain: &Terrain, rule: &DoorWalk, locks: &BitGrid, c: &Candidate) -> bool {
        let (w, h) = (terrain.width(), terrain.height());
        let (from, to) = (c.at - c.facing.offset(), c.at + c.facing.offset());
        let open = |q: Point| rule.open(terrain, q);
        if !open(from) || !open(to) {
            return false;
        }
        // Most walls part floor a few steps apart round a corner, so the
        // flood stops at the threshold, and only the few far apart are
        // walked whole.
        if walks_under(w, h, open, from, to, self.min_detour.saturating_add(1)) {
            return false;
        }
        locks.is_clear() || steps_between(w, h, open, from, to) != UNREACHED || steps_between(w, h, |q| open(q) || locks.contains(q), from, to) == UNREACHED
    }
}

/// What a loop is cut through, and where it may not be, as the pass has
/// left the place so far.
struct Cutting {
    passable: Vec<bool>,
    /// Each cell's area, by [`Area::index`] plus one; nought for none, or
    /// for one painted from a prefab.
    owner: Grid<u32>,
    /// The cells of every opening and the cells beside them.
    barred: BitGrid,
    /// Every pair of areas with an opening between them.
    joined: BTreeSet<(usize, usize)>,
    pairs: LoopPairs,
}

impl Cutting {
    /// The candidate at `p` with its way through `facing`, if it is one: a
    /// solid cell beside no opening, an area's floor on either side as
    /// [`LoopPairs`] allows, and solid square to the way through.
    fn candidate(&self, terrain: &Terrain, p: Point, facing: Direction) -> Option<Candidate> {
        let solid = |q: Point| !passable_at(terrain, &self.passable, q);
        if !solid(p) || self.barred.contains(p) {
            return None;
        }
        let area = |q: Point| self.owner.get(q).copied().filter(|a| *a != 0).map(|a| a as usize - 1);
        let areas = (area(p - facing.offset())?, area(p + facing.offset())?);
        let takes = match self.pairs {
            LoopPairs::OnePerPair => areas.0 != areas.1 && !self.joined.contains(&pair(areas)),
            LoopPairs::Any => true,
        };
        let walled = facing.perpendicular().iter().all(|s| solid(p + s.offset()));
        (takes && walled).then_some(Candidate { at: p, facing, areas, detour: 0 })
    }

    /// Opens `c` as `door` and publishes it.
    fn cut(&mut self, ctx: &mut BaseContext, door: TileId, c: Candidate) {
        ctx.terrain_mut().set(c.at, door);
        bar(&mut self.barred, c.at);
        self.joined.insert(pair(c.areas));
        ctx.emit(Opening { cells: vec![c.at], facing: c.facing, areas: c.areas, join: Join::Door });
    }
}

/// Bars `p` and the four cells beside it from becoming a door.
fn bar(barred: &mut BitGrid, p: Point) {
    barred.insert(p);
    for d in Direction::CARDINALS {
        barred.insert(p + d.offset());
    }
}

/// A wall cell that could become a door: where, which way through, the
/// area behind it and the area ahead, and the walk a door would save, as
/// last measured.
#[derive(Debug, Clone, Copy)]
struct Candidate {
    at: Point,
    facing: Direction,
    areas: (usize, usize),
    detour: u32,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accrete::tests::{accrete, fold, rig, walkable};
    use crate::accrete::{Accrete, Rectangle};
    use crate::chain::Chain;
    use crate::context::BaseContext;
    use crate::testing::{par_seeds, seeds};
    use crate::walk::steps_from;
    use atglyph_core::{GridRect, RunSeed};

    fn grown(seed: u64, w: i32, h: i32, loops: Option<OpenLoops>) -> BaseContext {
        let rig = rig();
        let chain = Chain::new().then(accrete(&rig, 3));
        let chain = match loops {
            Some(l) => chain.then(l),
            None => chain,
        };
        chain.run_retrying(|| BaseContext::blank(w, h, rig.tiles.clone(), rig.wall), RunSeed(seed), 20).unwrap()
    }

    fn pass() -> OpenLoops {
        OpenLoops { door: rig().door, min_detour: 20, max: 6, order: LoopOrder::LongestFirst, pairs: LoopPairs::OnePerPair }
    }

    /// Brogue's loops: every wall cell in a shuffled order, any floor
    /// either side, and no most.
    fn shuffled() -> OpenLoops {
        OpenLoops { max: u32::MAX, order: LoopOrder::Shuffled, pairs: LoopPairs::Any, ..pass() }
    }

    /// The two sides of every wall cell a door could still be cut through:
    /// solid, beside no opening, an area's floor before and after it, and
    /// solid square to the way through.
    fn walls_between_floor(ctx: &BaseContext) -> Vec<(Point, Point)> {
        let passable = ctx.tiles().tables().passable;
        let solid = |q: Point| !passable_at(ctx.terrain(), &passable, q);
        let (w, h) = (ctx.terrain().width(), ctx.terrain().height());
        let mut floor = BitGrid::new(w, h);
        for c in ctx.outputs().iter::<Area>().flat_map(|a| a.cells.iter()) {
            floor.insert(*c);
        }
        let mut barred = BitGrid::new(w, h);
        for c in ctx.outputs().iter::<Opening>().flat_map(|o| o.cells.iter()) {
            bar(&mut barred, *c);
        }
        let mut walls = Vec::new();
        for p in ctx.terrain().bounds().inflate(-1).cells().filter(|p| solid(*p) && !barred.contains(*p)) {
            for facing in [Direction::East, Direction::South] {
                let (from, to) = (p - facing.offset(), p + facing.offset());
                if floor.contains(from) && floor.contains(to) && facing.perpendicular().iter().all(|s| solid(p + s.offset())) {
                    walls.push((from, to));
                }
            }
        }
        walls
    }

    /// Every wall is tried once, in the shuffled order, against the place
    /// as it stood when it was reached; a door since only shortened the
    /// walk round it. So a wall left whole is one no further round than
    /// the threshold, and every wall further round was cut.
    #[test]
    fn shuffled_loops_open_every_wall_whose_detour_is_past_the_threshold_as_it_is_reached() {
        par_seeds(seeds(0..40), |s| {
            let (tree, looped) = (grown(s, 84, 48, None), grown(s, 84, 48, Some(shuffled())));
            let cut = looped.outputs().iter::<Opening>().count() - tree.outputs().iter::<Opening>().count();
            assert!(cut > 0, "seed {s}: no loop was cut");
            let rule = DoorWalk::new(&looped, true);
            for (from, to) in walls_between_floor(&looped) {
                let round = steps_between(84, 48, |q| rule.open(looped.terrain(), q), from, to);
                assert!(round <= 20, "seed {s}: the wall between {from:?} and {to:?} is {round} steps round and was left whole");
            }
        });
    }

    #[test]
    fn shuffled_loops_open_no_more_than_the_most() {
        par_seeds(seeds(0..40), |s| {
            let tree = grown(s, 84, 48, None).outputs().iter::<Opening>().count();
            let looped = grown(s, 84, 48, Some(OpenLoops { max: 2, ..shuffled() })).outputs().iter::<Opening>().count();
            assert!(looped - tree <= 2, "seed {s}: {} loops past the most of 2", looped - tree);
        });
    }

    /// A ring of floor round a solid block, one area, broken at one cell
    /// of its top so its two ends meet across that wall, fourteen steps
    /// apart the long way round.
    fn ring() -> BaseContext {
        let r = rig();
        let mut ctx = BaseContext::blank(9, 9, r.tiles.clone(), r.wall);
        let bounds = GridRect::new(2, 2, 5, 5);
        let edge = |p: &Point| p.x == 2 || p.x == 6 || p.y == 2 || p.y == 6;
        let cells: Vec<Point> = bounds.cells().filter(|p| edge(p) && *p != Point::new(4, 2)).collect();
        for c in &cells {
            ctx.terrain_mut().set(*c, r.floor);
        }
        ctx.emit(Area { index: 0, shape: "ring".into(), district: "d".into(), cells, bounds, inner: GridRect::new(2, 6, 5, 1), entries: None });
        ctx
    }

    #[test]
    fn any_pair_loops_may_join_a_room_to_itself() {
        let gap = Point::new(4, 2);
        for order in [LoopOrder::LongestFirst, LoopOrder::Shuffled] {
            let mut ctx = ring();
            Chain::new().then(OpenLoops { min_detour: 10, order, pairs: LoopPairs::Any, ..pass() }).run(&mut ctx, RunSeed(0)).unwrap();
            let cut: Vec<(Vec<Point>, (usize, usize))> = ctx.outputs().iter::<Opening>().map(|o| (o.cells.clone(), o.areas)).collect();
            assert_eq!(cut, vec![(vec![gap], (0, 0))], "{order:?}: the ring is cut across its own wall");
            assert_eq!(ctx.terrain().get(gap), Some(rig().door), "{order:?}");

            let mut ctx = ring();
            Chain::new().then(OpenLoops { min_detour: 10, order, ..pass() }).run(&mut ctx, RunSeed(0)).unwrap();
            assert_eq!(ctx.outputs().iter::<Opening>().count(), 0, "{order:?}: one per pair never joins an area to itself");
        }
    }

    /// The ring's two ends are fourteen steps apart round it. Longest first
    /// cuts a detour of at least its threshold and shuffled one of more,
    /// so at fourteen only longest first cuts, at thirteen both do, and a
    /// detour no longer than the threshold is left whole.
    #[test]
    fn shuffled_loops_cut_only_a_detour_longer_than_the_threshold_and_longest_first_one_as_long() {
        let cuts = |order: LoopOrder, min_detour: u32| {
            let mut ctx = ring();
            Chain::new().then(OpenLoops { min_detour, order, pairs: LoopPairs::Any, ..pass() }).run(&mut ctx, RunSeed(0)).unwrap();
            ctx.outputs().iter::<Opening>().count()
        };
        assert_eq!(cuts(LoopOrder::LongestFirst, 14), 1, "longest first cuts a detour as long as its threshold");
        assert_eq!(cuts(LoopOrder::Shuffled, 14), 0, "shuffled leaves a detour no longer than its threshold whole");
        for order in [LoopOrder::LongestFirst, LoopOrder::Shuffled] {
            assert_eq!(cuts(order, 13), 1, "{order:?} cuts a detour longer than its threshold");
        }
    }

    /// Floor only a lock parts is kept apart by it, not out of reach: in
    /// either order, a walker who never opens a lock reaches no cell after
    /// the loops that was not reached before them.
    #[test]
    fn no_loop_reaches_round_a_lock() {
        let r = rig();
        let vaulted = || {
            let mut pass = accrete(&r, 3);
            pass.shapes.push(Box::new(Rectangle { name: "vault".into(), w: (5, 8), h: (5, 7), join: Join::Locked(5) }));
            let vault = pass.shapes.len() - 1;
            for d in &mut pass.districts {
                d.shapes.push((vault, 2));
            }
            pass.locked = r.tiles.id("locked").expect("registered by the rig");
            pass
        };
        let run = |loops: Option<OpenLoops>, s: u64| {
            let chain = Chain::new().then(vaulted());
            let chain = match loops {
                Some(l) => chain.then(l),
                None => chain,
            };
            chain.run_retrying(|| BaseContext::blank(84, 48, r.tiles.clone(), r.wall), RunSeed(s), 20).unwrap()
        };
        let reached = |ctx: &BaseContext| {
            let rule = DoorWalk::new(ctx, true);
            let start = ctx.outputs().first::<Area>().unwrap().cells[0];
            let walk = steps_from(84, 48, |q| rule.open(ctx.terrain(), q), [start]);
            let cells: Vec<Point> =
                ctx.outputs().iter::<Area>().flat_map(|a| a.cells.iter().copied()).filter(|c| *walk.get(*c).unwrap() != UNREACHED).collect();
            (cells, ctx.outputs().iter::<Area>().map(|a| a.cells.len()).sum::<usize>())
        };
        let mut locked_away = 0;
        for s in seeds(0..40) {
            let (before, all) = reached(&run(None, s));
            locked_away += usize::from(before.len() < all);
            for loops in [OpenLoops { max: u32::MAX, pairs: LoopPairs::Any, ..pass() }, shuffled()] {
                let (after, _) = reached(&run(Some(loops), s));
                assert_eq!(after, before, "seed {s} {:?}: a loop reached round a lock", loops.order);
            }
        }
        assert!(locked_away > 0, "no place locked an area away, so this proves nothing");
    }

    #[test]
    fn opening_loops_never_lengthens_a_walk_and_shortens_some() {
        for (w, h, seeds) in [(84, 48, 0..30u64), (160, 90, 0..6)] {
            let mut shortened = 0;
            for s in seeds {
                let (tree, looped) = (grown(s, w, h, None), grown(s, w, h, Some(pass())));
                let start = tree.outputs().first::<Area>().unwrap().cells[0];
                let before = steps_from(w, h, |p| walkable(&tree, p), [start]);
                let after = steps_from(w, h, |p| walkable(&looped, p), [start]);
                for (p, b) in before.iter() {
                    if *b != UNREACHED {
                        let a = *after.get(p).unwrap();
                        assert!(a <= *b, "{w}x{h} seed {s}: {p:?} went from {b} steps to {a}");
                        shortened += usize::from(a < *b);
                    }
                }
            }
            assert!(shortened > 0, "{w}x{h}: no walk on any seed got shorter");
        }
    }

    #[test]
    fn with_a_threshold_most_places_gain_a_loop_and_none_gains_more_than_the_cap() {
        let mut with_loops = 0;
        for s in 0..40 {
            let ctx = grown(s, 84, 48, Some(pass()));
            let (areas, openings) = (ctx.outputs().iter::<Area>().count(), ctx.outputs().iter::<Opening>().count());
            let loops = openings + 1 - areas;
            assert!(loops <= 6, "seed {s}: {loops} loops past the cap of 6");
            with_loops += usize::from(loops > 0);
        }
        assert!(with_loops >= 30, "{with_loops} of 40 places gained a loop");
    }

    /// A loop is never opened beside another opening, so a wall never
    /// gains a two-wide gap nobody asked for.
    #[test]
    fn no_loop_is_opened_orthogonally_beside_another_opening() {
        for s in 0..40 {
            let ctx = grown(s, 84, 48, Some(pass()));
            let all: Vec<&Opening> = ctx.outputs().iter::<Opening>().collect();
            for (i, a) in all.iter().enumerate() {
                for b in &all[i + 1..] {
                    if a.join == Join::Door || b.join == Join::Door {
                        for p in &a.cells {
                            for q in &b.cells {
                                assert!(atglyph_core::geometry::manhattan(*p, *q) > 1, "seed {s}: openings at {p:?} and {q:?} sit side by side");
                            }
                        }
                    }
                }
            }
        }
    }

    /// A game's shut door is passable but not walkable this moment. Grown
    /// with one, a place gains its loops as it does with a door that is
    /// floor: the detour is walked through the doors, not stopped at them.
    #[test]
    fn a_detour_through_shut_doors_is_measured_and_cut() {
        let rig = rig();
        let shut = rig.tiles.expect("door_closed");
        let mut with_loops = 0;
        for s in 0..40 {
            let grow = Accrete { door: shut, ..accrete(&rig, 3) };
            let chain = Chain::new().then(grow).then(OpenLoops { door: shut, ..pass() });
            let ctx = chain.run_retrying(|| BaseContext::blank(84, 48, rig.tiles.clone(), rig.wall), RunSeed(s), 20).unwrap();
            let (areas, openings) = (ctx.outputs().iter::<Area>().count(), ctx.outputs().iter::<Opening>().count());
            with_loops += usize::from(openings + 1 > areas);
        }
        assert!(with_loops >= 30, "{with_loops} of 40 places behind shut doors gained a loop");
    }

    #[test]
    fn a_threshold_no_detour_reaches_opens_nothing() {
        let tree = grown(3, 84, 48, None);
        let none = grown(3, 84, 48, Some(OpenLoops { min_detour: 100_000, ..pass() }));
        assert_eq!(tree.terrain(), none.terrain());
    }

    /// One way through per pair of areas, whichever side of the wall each
    /// lies on: a piece that wraps another's corner touches it along two
    /// walls, and still gets one door.
    #[test]
    fn no_pair_of_areas_is_joined_twice() {
        let mut bent = 0;
        for (w, h, seeds) in [(84, 48, 0..200u64), (160, 90, 0..12)] {
            for s in seeds {
                let ctx = grown(s, w, h, Some(OpenLoops { min_detour: 4, max: 40, ..pass() }));
                let mut pairs: Vec<(usize, usize)> = ctx.outputs().iter::<Opening>().map(|o| (o.areas.0.min(o.areas.1), o.areas.0.max(o.areas.1))).collect();
                let all = pairs.len();
                pairs.sort();
                pairs.dedup();
                assert_eq!(pairs.len(), all, "{w}x{h} seed {s}: a pair of areas has two ways through");
                bent += 1;
            }
        }
        assert!(bent > 0);
    }

    /// A tripwire, labelled as one: a fingerprint of the places longest
    /// first and one per pair opened loops in before the order and the
    /// pairing were options, at today's threshold and at a low one with
    /// many loops, and the test fails when any change moves it, so the
    /// loops the engine has always cut are proven unchanged. A change that
    /// means to move it re-baselines the number and says so.
    #[test]
    fn longest_first_one_per_pair_is_as_before() {
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        for s in 0..4 {
            for loops in [pass(), OpenLoops { min_detour: 4, max: 40, ..pass() }] {
                let ctx = grown(s, 84, 48, Some(loops));
                for p in ctx.terrain().bounds().cells() {
                    fold(&mut hash, i64::from(ctx.terrain().get(p).expect("on the map").index() as u32));
                }
                for o in ctx.outputs().iter::<Opening>() {
                    let step = o.facing.offset();
                    for v in [o.cells[0].x, o.cells[0].y, step.x, step.y, o.areas.0 as i32, o.areas.1 as i32] {
                        fold(&mut hash, i64::from(v));
                    }
                }
            }
        }
        assert_eq!(hash, 12_533_333_419_631_688_641, "longest first, one per pair, moved");
    }

    /// A door is cut from an area into the one beyond it: its facing leads
    /// from the first of its areas to the second, as a join's does.
    #[test]
    fn a_loop_faces_from_its_first_area_into_its_second() {
        for s in 0..40 {
            let ctx = grown(s, 84, 48, Some(pass()));
            let areas: Vec<&Area> = ctx.outputs().iter::<Area>().collect();
            for o in ctx.outputs().iter::<Opening>() {
                let at = o.cells[0];
                assert!(areas[o.areas.0].cells.contains(&(at - o.facing.offset())), "seed {s}: {at:?}");
                assert!(areas[o.areas.1].cells.contains(&(at + o.facing.offset())), "seed {s}: {at:?}");
            }
        }
    }
}
