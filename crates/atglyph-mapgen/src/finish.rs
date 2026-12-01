//! Finishing passes over rock, corners, liquids and doors: facing rock with
//! wall, opening the corners two walkers could not slip between, merging
//! liquids a thin wall parts, and finishing the doors.
//!
//! All four come from Brogue, which runs them as the clean-up of a level.
//! [`ExposeWalls`] leaves wall only where it can be seen,
//! [`OpenDiagonals`] removes every place two passable cells touch at a
//! corner alone, [`MergeLiquids`] dissolves the walls one cell thick
//! inside a body of liquid and joins touching bodies of one kind, and
//! [`FinishDoors`] opens the doors that guard nothing and keeps and hides
//! the rest at a share.

use atglyph_core::{Grid2D, GridRect, Point, Steps};
use atglyph_grid::{BitGrid, TileId};
use rand::Rng;

use crate::accrete::Opening;
use crate::chain::{BuildError, Pass, Phase};
use crate::context::BaseContext;
use crate::dungeon::lock_cells;
use crate::lakes::take_out_of_areas;
use crate::prefab::Stamped;
use crate::secrets::SecretCell;
use crate::solid::TileReading;

/// Faces rock with wall: rock beside open ground becomes wall, and wall
/// with no open ground beside it goes back to rock, as Brogue finishes its
/// walls.
///
/// A neighbour is open ground unless it blocks both sight and movement,
/// that is, unless it is opaque and not passable (the registry's
/// `passable`, walkable now or once opened).
/// A door is opaque but passable, so it exposes; deep water or a chasm is
/// not opaque, so it exposes too.
/// Brogue runs it once after carving, with `diagonals` off, and once at
/// the very end with it on, so its [`phase`](Self::phase) is a field.
#[derive(Debug, Clone, Copy)]
pub struct ExposeWalls {
    /// A stable name, needed because the pass runs twice in one chain,
    /// where no two passes may share one.
    pub name: &'static str,
    /// The unseen solid tile, which becomes `wall` beside open ground.
    pub rock: TileId,
    /// The seen solid tile, which becomes `rock` beside none.
    pub wall: TileId,
    /// Whether the four diagonal neighbours count as well as the four
    /// beside.
    pub diagonals: bool,
    /// The phase it runs in.
    pub phase: Phase,
}

impl Pass for ExposeWalls {
    fn name(&self) -> &'static str {
        self.name
    }
    fn phase(&self) -> Phase {
        self.phase
    }
    fn apply(&self, ctx: &mut BaseContext) -> Result<(), BuildError> {
        let tables = ctx.tiles().tables();
        let steps = if self.diagonals { Steps::Eight } else { Steps::Four };
        let terrain = ctx.terrain();
        let mut changes = Vec::new();
        for (p, tile) in terrain.iter() {
            if tile != self.rock && tile != self.wall {
                continue;
            }
            let exposed = terrain.grid().neighbours(p, steps).any(|n| !tables.solid(terrain.get_idx(terrain.grid().point_idx(n))));
            let to = if exposed { self.wall } else { self.rock };
            if to != tile {
                changes.push((p, to));
            }
        }
        for (p, to) in changes {
            ctx.terrain_mut().set(p, to);
        }
        Ok(())
    }
}

/// Opens every corner where two passable cells touch and nothing joins
/// them but the corner, as Brogue does so nobody has to squeeze past a
/// wall's edge.
///
/// Where two passable cells, walkable or a door, touch only at a corner
/// and both cells between them stop a diagonal move, one of those two
/// cells, at even chance, takes the ground tile of the passable cell
/// beside it in its row. A cell stops one when it is neither passable nor
/// a liquid underfoot: the movers' corner rule, which slips past a
/// liquid's corner, with a door read as passable, as every door is here.
/// So a liquid is never paved over, as Brogue never touches one. A cell
/// drawn inside a [`Stamped`] piece's bounds is left as the piece drew it,
/// its draw still spent, as Brogue leaves its machines. It repeats until
/// none is left, at most once for each cell of the map, stopping as soon
/// as a sweep changes nothing. Only the ground is read and changed; what
/// lies on it is left.
#[derive(Debug, Clone, Copy)]
pub struct OpenDiagonals;

impl Pass for OpenDiagonals {
    fn name(&self) -> &'static str {
        "open_diagonals"
    }
    fn phase(&self) -> Phase {
        Phase::Structures
    }
    fn apply(&self, ctx: &mut BaseContext) -> Result<(), BuildError> {
        let tables = ctx.tiles().tables();
        let stamps: Vec<GridRect> = ctx.outputs().iter::<Stamped>().map(|s| s.bounds).collect();
        let (w, h) = (ctx.terrain().width(), ctx.terrain().height());
        for _ in 0..ctx.terrain().len() {
            let mut changed = false;
            for y in 0..h - 1 {
                for x in 0..w - 1 {
                    for k in 0..=1 {
                        // The passable pair is (x + k, y) and (x + 1 - k, y + 1).
                        let at = |ctx: &BaseContext, dx: i32, dy: i32| ctx.terrain().get(Point::new(x + dx, y + dy)).expect("inside the map");
                        let open = |t: TileId| tables.passable[t.index()];
                        let stops = |t: TileId| !open(t) && !tables.lets_diagonal_past(t);
                        let (top_open, top_shut) = (at(ctx, k, 0), at(ctx, 1 - k, 0));
                        let (bottom_shut, bottom_open) = (at(ctx, k, 1), at(ctx, 1 - k, 1));
                        if open(top_open) && stops(top_shut) && stops(bottom_shut) && open(bottom_open) {
                            let (cell, from) =
                                if ctx.rng().random_bool(0.5) { (Point::new(x + 1 - k, y), top_open) } else { (Point::new(x + k, y + 1), bottom_open) };
                            if !stamps.iter().any(|b| b.contains(cell)) {
                                ctx.terrain_mut().set(cell, from);
                                changed = true;
                            }
                        }
                    }
                }
            }
            if !changed {
                break;
            }
        }
        Ok(())
    }
}

/// Merges liquids a thin wall parts, as Brogue cleans up its lakes'
/// boundaries.
///
/// A cell that is not passable, whatever it is, so rock, wall, or a
/// liquid nobody walks whether in the list or not, or that is another of
/// the [`liquids`](Self::liquids), standing between two cells of one of
/// them across, or else down, becomes that liquid. So a wall one cell thick
/// inside a body dissolves, and two bodies of one kind that touch through
/// one become one. A sweep covers the map less its outer ring, changing
/// cells as it goes, and sweeps alternate forward and backward, up to
/// [`most_passes`](Self::most_passes), stopping at the first that changes
/// nothing.
///
/// A cell a pass has hidden, named by any [`SecretCell`], is never
/// changed, nor is a passable cell not in the list. Only the ground is
/// read and changed; a cell that was walkable and is now a liquid nobody
/// walks leaves its area, and each [`Lake`](crate::Lake) is left as it was
/// laid.
#[derive(Debug, Clone)]
pub struct MergeLiquids {
    /// The ground tiles that are liquids here; Brogue's are the ones that
    /// block a walk, deep water, lava, a chasm and brimstone.
    pub liquids: Vec<TileId>,
    /// The most sweeps; Brogue's is 100.
    pub most_passes: u32,
}

impl Pass for MergeLiquids {
    fn name(&self) -> &'static str {
        "merge_liquids"
    }
    fn phase(&self) -> Phase {
        Phase::Structures
    }
    fn apply(&self, ctx: &mut BaseContext) -> Result<(), BuildError> {
        let passable = ctx.tiles().tables().passable;
        let (w, h) = (ctx.terrain().width(), ctx.terrain().height());
        let mut secret = BitGrid::new(w, h);
        for s in ctx.outputs().iter::<SecretCell>() {
            secret.insert(s.at);
        }
        let liquid = |t: TileId| self.liquids.contains(&t);
        let mut left_its_area = BitGrid::new(w, h);
        for sweep in 0..self.most_passes {
            let mut changed = false;
            // Columns outer, as Brogue sweeps, every other sweep backward.
            let (xs, ys): (Vec<i32>, Vec<i32>) = ((1..w - 1).collect(), (1..h - 1).collect());
            let backward = sweep % 2 == 1;
            let order = |v: &[i32]| if backward { v.iter().rev().copied().collect() } else { v.to_vec() };
            for x in order(&xs) {
                for y in order(&ys) {
                    let p = Point::new(x, y);
                    let at = |q: Point| ctx.terrain().get(q).expect("inside the map");
                    let here = at(p);
                    if secret.contains(p) || (passable[here.index()] && !liquid(here)) {
                        continue;
                    }
                    let between = |a: Point, b: Point| Some(at(a)).filter(|t| *t == at(b) && *t != here && liquid(*t));
                    let across = between(Point::new(x - 1, y), Point::new(x + 1, y));
                    let Some(to) = across.or_else(|| between(Point::new(x, y - 1), Point::new(x, y + 1))) else { continue };
                    if passable[here.index()] && !passable[to.index()] {
                        left_its_area.insert(p);
                    }
                    ctx.terrain_mut().set(p, to);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        if !left_its_area.is_clear() {
            take_out_of_areas(ctx, |c| left_its_area.contains(c));
        }
        Ok(())
    }
}

/// Finishes the doors growth left: a door that guards nothing is opened,
/// the rest are kept at a share and some of those hidden, as Brogue lays
/// its doors and later finishes them.
///
/// Each cell whose ground is [`door`](Self::door), row by row, takes the
/// first of these that holds, but for a door inside a [`Stamped`] piece's
/// bounds, which was drawn by hand and is left as it was, as Brogue leaves
/// its machines' doors, and for a cell of an [`Opening`] joined
/// [`Locked`](crate::Join::Locked) or [`Sealed`](crate::Join::Sealed),
/// which a game may lay as its door tile and which stays the lock it is:
///
/// 1. Open both across and down, a cell either side across and a cell
///    either side down being not solid, that is not both opaque and
///    impassable, as [`ExposeWalls`] reads it: it stands at
///    a corner or in the open, not in a wall, so it becomes `floor`.
/// 2. Three or more of its four neighbours blocking a walk, solid or a
///    liquid underfoot: it stands at the end of nothing, so it becomes
///    `floor`.
/// 3. Else at [`keep_pct`](Self::keep_pct) it stays a door, and otherwise
///    becomes `floor`; a door kept becomes [`wall`](Self::wall) at
///    [`secret_pct`](Self::secret_pct), published as a [`SecretCell`] that
///    is a door, numbered after every secret published before it, joining
///    what the [`Opening`] it stands on joins or `(0, 0)` where none does.
///
/// Brogue's two steps are one pass here: the share kept is its turning a
/// door site into a door at 60% once the level is carved, and the rest
/// its finishing of doors at the end, whose secret share rises with depth
/// from nought to 67%. A cell beyond the map counts as solid. Each cell
/// is changed as it is reached, so a door opened or hidden is what the
/// doors after it see, and the draws come from the pass's own stream in
/// that order, so a seed hides the same doors.
///
/// Unlike [`HideOpenings`](crate::HideOpenings), it makes no promise that
/// a secret door is not the only way on, as Brogue makes none; a game
/// that wants that promise keeps `secret_pct` at nought and hides with
/// `HideOpenings`. [`Survey`](crate::Survey) reads every secret as found,
/// so a room behind one is measured as the room it is.
/// Only the ground is read and changed, and every [`Opening`] is left as
/// it was published.
#[derive(Debug, Clone, Copy)]
pub struct FinishDoors {
    /// The door tile; no other cell is touched, nor a door a stamp drew,
    /// nor a lock or a seal laid as it.
    pub door: TileId,
    /// What a door opened or not kept becomes.
    pub floor: TileId,
    /// What a hidden door is laid as.
    pub wall: TileId,
    /// Percent chance a door that guards something stays a door; Brogue's
    /// is 60, and 100 keeps every one.
    pub keep_pct: u32,
    /// Percent chance a door kept is hidden; Brogue's is
    /// `clamp((depth - 1) * 67 / 25, 0, 67)`.
    pub secret_pct: u32,
    /// The [`SecretCell::spot`] of every door hidden.
    pub spot: u8,
}

impl Pass for FinishDoors {
    fn name(&self) -> &'static str {
        "finish_doors"
    }
    fn phase(&self) -> Phase {
        Phase::Connect
    }
    fn apply(&self, ctx: &mut BaseContext) -> Result<(), BuildError> {
        let tables = ctx.tiles().tables();
        let blocks = |t: Option<TileId>| t.is_none_or(|t| tables.solid(t) || tables.footing[t.index()].is_liquid());
        let openings: Vec<Opening> = ctx.outputs().iter::<Opening>().cloned().collect();
        let stamps: Vec<GridRect> = ctx.outputs().iter::<Stamped>().map(|s| s.bounds).collect();
        let locks = lock_cells(ctx);
        let mut group = ctx.outputs().iter::<SecretCell>().map(|s| s.group + 1).max().unwrap_or(0);
        let (w, h) = (ctx.terrain().width(), ctx.terrain().height());
        for y in 0..h {
            for x in 0..w {
                let p = Point::new(x, y);
                if ctx.terrain().get(p) != Some(self.door) || stamps.iter().any(|b| b.contains(p)) || locks.contains(p) {
                    continue;
                }
                let at = |dx: i32, dy: i32| ctx.terrain().get(Point::new(x + dx, y + dy));
                let open = |t: Option<TileId>| t.is_some_and(|t| !tables.solid(t));
                let (left, right, up, down) = (at(-1, 0), at(1, 0), at(0, -1), at(0, 1));
                let orphan = (open(left) || open(right)) && (open(up) || open(down));
                let blocked = [left, right, up, down].into_iter().filter(|t| blocks(*t)).count();
                let to = if orphan || blocked >= 3 || ctx.rng().random_range(0..100) >= self.keep_pct {
                    self.floor
                } else if ctx.rng().random_range(0..100) < self.secret_pct {
                    let joins = openings.iter().find(|o| o.cells.contains(&p)).map_or((0, 0), |o| o.areas);
                    ctx.emit(SecretCell { at: p, is: self.door, spot: self.spot, group, joins });
                    group += 1;
                    self.wall
                } else {
                    continue;
                };
                ctx.terrain_mut().set(p, to);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chain::Chain;
    use crate::testing::{par_seeds, seeds};
    use atglyph_core::RunSeed;
    use atglyph_grid::TileRegistry;

    struct Rig {
        ctx: BaseContext,
        rock: TileId,
        wall: TileId,
        floor: TileId,
        door: TileId,
        shallows: TileId,
        chasm: TileId,
        lava: TileId,
        /// Each tile's letter in a drawing.
        legend: Vec<(char, TileId)>,
    }

    /// A registry whose rock and wall are both solid, plus floor, and
    /// a map drawn from `rows`: `.` floor, `#` rock, `W` wall, `+` a shut
    /// door, `~` shallow water (walkable and not opaque), `:` a chasm and
    /// `=` lava (each neither opaque nor passable, and each a liquid
    /// underfoot).
    fn drawn(rows: &[&str]) -> Rig {
        use atglyph_grid::TileProps;
        let mut tiles = TileRegistry::standard();
        let rock = tiles.register(TileProps::wall("rock")).unwrap();
        let shallows = tiles.register(TileProps::floor("shallows")).unwrap();
        let chasm = tiles.register(TileProps::named("chasm").footing(atglyph_grid::Footing::Drop)).unwrap();
        let lava = tiles.register(TileProps::named("lava").footing(atglyph_grid::Footing::Molten)).unwrap();
        let (wall, floor, door) = (tiles.expect("wall"), tiles.expect("floor"), tiles.expect("door_closed"));
        let legend = vec![('.', floor), ('#', rock), ('W', wall), ('+', door), ('~', shallows), (':', chasm), ('=', lava)];
        let mut ctx = BaseContext::blank(rows[0].len() as i32, rows.len() as i32, tiles, rock);
        for (y, row) in rows.iter().enumerate() {
            for (x, c) in row.chars().enumerate() {
                let t = legend.iter().find(|(l, _)| *l == c).unwrap_or_else(|| panic!("unknown {c}")).1;
                ctx.terrain_mut().set(Point::new(x as i32, y as i32), t);
            }
        }
        Rig { ctx, rock, wall, floor, door, shallows, chasm, lava, legend }
    }

    fn expose(rig: &mut Rig, diagonals: bool) {
        let pass = ExposeWalls { name: "expose", rock: rig.rock, wall: rig.wall, diagonals, phase: Phase::Finish };
        Chain::new().then(pass).run(&mut rig.ctx, RunSeed(1)).unwrap();
    }

    fn picture(ctx: &BaseContext, rig: &Rig) -> Vec<String> {
        let t = ctx.terrain();
        (0..t.height())
            .map(|y| {
                (0..t.width())
                    .map(|x| {
                        let id = t.get(Point::new(x, y)).unwrap();
                        rig.legend.iter().find(|(_, t)| *t == id).map_or('?', |(c, _)| *c)
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn rock_beside_open_ground_is_wall_and_wall_with_none_is_rock() {
        let mut rig = drawn(&["#######", "#..W###", "#######", "WWWWWWW"]);
        expose(&mut rig, true);
        // Rock beside the floor is wall, the wall cell beside only rock goes
        // back to rock, and so does the bottom row of wall.
        assert_eq!(picture(&rig.ctx, &rig), ["WWWW###", "W..W###", "WWWW###", "#######"].map(String::from));
    }

    #[test]
    fn exposing_by_four_leaves_rock_that_touches_floor_only_at_a_corner() {
        let mut four = drawn(&["###", "#.#", "###"]);
        expose(&mut four, false);
        assert_eq!(picture(&four.ctx, &four), ["#W#", "W.W", "#W#"].map(String::from));
        let mut eight = drawn(&["###", "#.#", "###"]);
        expose(&mut eight, true);
        assert_eq!(picture(&eight.ctx, &eight), ["WWW", "W.W", "WWW"].map(String::from));
    }

    #[test]
    fn a_door_or_a_cell_that_does_not_block_sight_exposes_the_rock_beside_it() {
        // A door, shallows and a chasm, each with rock above and below it
        // that touches nothing else.
        let mut rig = drawn(&["#######", "#+#~#:#", "#######"]);
        expose(&mut rig, false);
        let p = picture(&rig.ctx, &rig);
        for row in [0, 2] {
            assert_eq!([&p[row][1..2], &p[row][3..4], &p[row][5..6]], ["W", "W", "W"], "row {row}");
        }
    }

    #[test]
    fn no_two_passable_cells_touch_only_at_a_corner_after_opening_diagonals() {
        par_seeds(seeds(0..64), |seed| {
            let rig = drawn(&["#".repeat(24).as_str(); 16]);
            let (mut ctx, floor) = (rig.ctx, rig.floor);
            // Scatter floor from a stream of the seed's own, dense enough
            // to leave plenty of corners.
            let mut rng = RunSeed(seed).rng(atglyph_core::SeedDomain::new(b"test_scatter"), 0);
            for y in 0..16 {
                for x in 0..24 {
                    if rng.random_range(0..100) < 40 {
                        ctx.terrain_mut().set(Point::new(x, y), floor);
                    }
                }
            }
            Chain::new().then(OpenDiagonals).run(&mut ctx, RunSeed(seed)).unwrap();
            let passable = ctx.tiles().tables().passable;
            let open = |x: i32, y: i32| passable[ctx.terrain().get(Point::new(x, y)).unwrap().index()];
            for y in 0..15 {
                for x in 0..23 {
                    assert!(!(open(x, y) && !open(x + 1, y) && !open(x, y + 1) && open(x + 1, y + 1)), "seed {seed}: corner at {x},{y}");
                    assert!(!(!open(x, y) && open(x + 1, y) && open(x, y + 1) && !open(x + 1, y + 1)), "seed {seed}: corner at {x},{y}");
                }
            }
        });
    }

    #[test]
    fn opening_a_diagonal_copies_a_neighbouring_floor_cell_over_one_of_the_two_solid_cells() {
        let mut seen = [false; 2];
        for seed in 0..32 {
            let mut rig = drawn(&[".#", "#."]);
            Chain::new().then(OpenDiagonals).run(&mut rig.ctx, RunSeed(seed)).unwrap();
            let p = picture(&rig.ctx, &rig);
            match p.iter().map(String::as_str).collect::<Vec<_>>()[..] {
                ["..", "#."] => seen[0] = true,
                [".#", ".."] => seen[1] = true,
                ref other => panic!("{other:?}"),
            }
        }
        assert_eq!(seen, [true, true], "both solid cells are chosen across seeds");
    }

    #[test]
    fn opening_diagonals_leaves_a_liquid_between_two_passable_cells_alone() {
        // A mover slips past a liquid's corner, so a corner with a liquid
        // on either side needs no opening, and the liquid stays.
        for rows in [[".=", "=."], [".#", "=."], [".:", "#."], [":.", ".="]] {
            for seed in 0..32 {
                let mut rig = drawn(&rows);
                Chain::new().then(OpenDiagonals).run(&mut rig.ctx, RunSeed(seed)).unwrap();
                assert_eq!(picture(&rig.ctx, &rig), pictured(&rows), "seed {seed}");
            }
        }
    }

    #[test]
    fn opening_diagonals_never_changes_a_cell_inside_a_stamped_piece() {
        let stamped = |rig: &mut Rig, bounds| rig.ctx.emit(crate::prefab::Stamped { bounds, marks: Vec::new(), prefab: None });
        let mut seen_open = false;
        for seed in 0..32 {
            // The whole corner stamped: left as drawn.
            let mut rig = drawn(&[".#", "#."]);
            stamped(&mut rig, atglyph_core::GridRect::new(0, 0, 2, 2));
            Chain::new().then(OpenDiagonals).run(&mut rig.ctx, RunSeed(seed)).unwrap();
            assert_eq!(picture(&rig.ctx, &rig), pictured(&[".#", "#."]), "seed {seed}");
            // Only the top solid cell stamped: it is never the one opened.
            let mut rig = drawn(&[".#", "#."]);
            stamped(&mut rig, atglyph_core::GridRect::new(1, 0, 1, 1));
            Chain::new().then(OpenDiagonals).run(&mut rig.ctx, RunSeed(seed)).unwrap();
            let p = picture(&rig.ctx, &rig);
            assert_eq!(p[0], ".#", "seed {seed}");
            seen_open |= p[1] == "..";
        }
        assert!(seen_open, "the cell outside the stamp is still opened at some seed");
    }

    /// `rows` merged with `liquids` the liquids, drawn again.
    fn merged(rows: &[&str], liquids: impl Fn(&Rig) -> Vec<TileId>, secret: &[Point]) -> Vec<String> {
        let mut rig = drawn(rows);
        for at in secret {
            rig.ctx.emit(crate::secrets::SecretCell { at: *at, is: rig.door, spot: 5, group: 0, joins: (0, 0) });
        }
        let pass = MergeLiquids { liquids: liquids(&rig), most_passes: 100 };
        Chain::new().then(pass).run(&mut rig.ctx, RunSeed(1)).unwrap();
        picture(&rig.ctx, &rig)
    }

    fn pictured(rows: &[&str]) -> Vec<String> {
        rows.iter().map(|r| r.to_string()).collect()
    }

    #[test]
    fn a_one_cell_wall_between_two_cells_of_one_liquid_becomes_that_liquid() {
        let both = |r: &Rig| vec![r.chasm, r.lava];
        // Rock between two cells of a liquid, across and down.
        assert_eq!(merged(&[".....", ".:#:.", "....."], both, &[]), pictured(&[".....", ".:::.", "....."]));
        assert_eq!(merged(&["...", ".:.", ".#.", ".:.", "..."], both, &[]), pictured(&["...", ".:.", ".:.", ".:.", "..."]));
        // Another liquid of the list between two of one.
        assert_eq!(merged(&[".....", ".:=:.", "....."], both, &[]), pictured(&[".....", ".:::.", "....."]));
        // Rock two cells thick, floor and a liquid off the list stay.
        let kept = [".......", ".:##:..", ".:.:...", "......."];
        assert_eq!(merged(&kept, both, &[]), pictured(&kept));
        assert_eq!(merged(&[".....", ".:#:.", "....."], |r: &Rig| vec![r.lava], &[]), pictured(&[".....", ".:#:.", "....."]));
    }

    #[test]
    fn merging_never_changes_a_secret_cell() {
        let rows = [".....", ".:#:.", ".....", ".:#:.", "....."];
        let after = merged(&rows, |r: &Rig| vec![r.chasm], &[Point::new(2, 1)]);
        assert_eq!(after, pictured(&[".....", ".:#:.", ".....", ".:::.", "....."]), "only the cell not hidden merges");
    }

    #[test]
    fn a_walkable_liquid_merged_into_one_nobody_walks_leaves_its_area() {
        let mut rig = drawn(&[".....", ".:~:.", "....."]);
        let cells: Vec<Point> = (0..5).map(|x| Point::new(x, 1)).collect();
        let bounds = atglyph_core::GridRect::new(0, 1, 5, 1);
        let area = crate::accrete::Area { index: 0, shape: "row".into(), district: "all".into(), cells, bounds, inner: bounds, entries: None };
        rig.ctx.emit(area);
        let pass = MergeLiquids { liquids: vec![rig.chasm, rig.shallows], most_passes: 100 };
        Chain::new().then(pass).run(&mut rig.ctx, RunSeed(1)).unwrap();
        assert_eq!(rig.ctx.terrain().get(Point::new(2, 1)), Some(rig.chasm));
        let area = rig.ctx.outputs().first::<crate::accrete::Area>().unwrap();
        assert!(!area.cells.contains(&Point::new(2, 1)), "the merged cell left its area");
    }

    /// `rows` with its doors finished at `keep_pct` and `secret_pct`, run
    /// at `seed`, with `before` emitted first.
    fn finished(rows: &[&str], keep_pct: u32, secret_pct: u32, seed: u64, before: impl FnOnce(&mut Rig)) -> Rig {
        let mut rig = drawn(rows);
        before(&mut rig);
        let pass = FinishDoors { door: rig.door, floor: rig.floor, wall: rig.wall, keep_pct, secret_pct, spot: 7 };
        Chain::new().then(pass).run(&mut rig.ctx, RunSeed(seed)).unwrap();
        rig
    }

    /// `rows` finished keeping every door and hiding none, drawn again.
    fn kept(rows: &[&str]) -> Vec<String> {
        let rig = finished(rows, 100, 0, 1, |_| {});
        picture(&rig.ctx, &rig)
    }

    #[test]
    fn a_door_open_both_across_and_down_becomes_floor() {
        // Open to the right and above: an orphan, though only two of its
        // neighbours are solid.
        assert_eq!(kept(&["#.#", "#+.", "###"]), pictured(&["#.#", "#..", "###"]));
        // A chasm is not solid though nobody walks it, so a door with one
        // across and floor below is open both ways too, with only two
        // neighbours blocking a walk.
        assert_eq!(kept(&["#.#", ":+#", "#.#"]), pictured(&["#.#", ":.#", "#.#"]));
        // A shut door is not solid either, so a door beside one across is
        // open that way.
        assert_eq!(kept(&["#.#", "#++", "#.#"]), pictured(&["#.#", "#..", "#.#"]));
        // A door in a wall, open across alone, stays.
        let wall = [".#.", ".+.", ".#."];
        assert_eq!(kept(&wall), pictured(&wall));
    }

    #[test]
    fn a_door_with_three_blocked_neighbours_becomes_floor() {
        // Three walls round it.
        assert_eq!(kept(&["###", "#+.", "###"]), pictured(&["###", "#..", "###"]));
        // Two walls and a liquid underfoot across, whether a chasm or lava.
        assert_eq!(kept(&["###", ":+.", "###"]), pictured(&["###", ":..", "###"]));
        assert_eq!(kept(&["###", "=+.", "###"]), pictured(&["###", "=..", "###"]));
        // Shallows are ground, so two walls and shallows leave the door.
        let shallows = ["###", "~+.", "###"];
        assert_eq!(kept(&shallows), pictured(&shallows));
    }

    /// A row of rooms, each wall between two of them holding a door.
    const DOORS: [&str; 3] = [".........", "#+#+#+#+#", "........."];

    #[test]
    fn doors_are_kept_at_their_share_and_hidden_at_theirs() {
        for seed in 0..8 {
            let all = |keep, secret| {
                let rig = finished(&DOORS, keep, secret, seed, |_| {});
                picture(&rig.ctx, &rig)[1].clone()
            };
            assert_eq!(all(100, 0), "#+#+#+#+#", "seed {seed}: every door kept, none hidden");
            assert_eq!(all(0, 100), "#.#.#.#.#", "seed {seed}: no door kept, so none is hidden");
            assert_eq!(all(100, 100), "#W#W#W#W#", "seed {seed}: every door kept and every one hidden");
        }
        // At a share between, the same seed finishes the same doors.
        let once = |seed| {
            let rig = finished(&DOORS, 50, 50, seed, |_| {});
            picture(&rig.ctx, &rig)
        };
        for seed in 0..8 {
            assert_eq!(once(seed), once(seed), "seed {seed}");
        }
    }

    #[test]
    fn every_hidden_door_is_published_as_a_secret_of_the_door_it_is() {
        let rig = finished(&DOORS, 100, 100, 3, |rig| {
            // A secret some pass hid before, and openings on two of the
            // four doors.
            rig.ctx.emit(SecretCell { at: Point::new(0, 0), is: rig.floor, spot: 2, group: 0, joins: (4, 4) });
            for (x, areas) in [(3, (1, 2)), (7, (3, 4))] {
                let cells = vec![Point::new(x, 1)];
                rig.ctx.emit(crate::accrete::Opening { cells, facing: atglyph_core::Direction::South, areas, join: crate::accrete::Join::Door });
            }
        });
        let secrets: Vec<SecretCell> = rig.ctx.outputs().iter::<SecretCell>().copied().skip(1).collect();
        let door = |x: i32, group: u32, joins: (usize, usize)| SecretCell { at: Point::new(x, 1), is: rig.door, spot: 7, group, joins };
        // Numbered after the secret already there, in the order scanned,
        // each joining what the opening it stands on joins, or nothing.
        assert_eq!(secrets, [door(1, 1, (0, 0)), door(3, 2, (1, 2)), door(5, 3, (0, 0)), door(7, 4, (3, 4))]);
        for s in &secrets {
            assert_eq!(rig.ctx.terrain().get(s.at), Some(rig.wall), "{:?} is laid as wall", s.at);
        }
    }

    #[test]
    fn a_locked_or_sealed_door_laid_as_the_door_tile_is_never_opened_or_hidden() {
        for join in [crate::accrete::Join::Locked(3), crate::accrete::Join::Sealed] {
            for ((keep, secret), row) in [((0, 0), "#.#+#.#.#"), ((100, 100), "#W#+#W#W#")] {
                for seed in 0..8 {
                    let rig = finished(&DOORS, keep, secret, seed, |rig| {
                        // The game laid the lock on the second door as its door tile.
                        let cells = vec![Point::new(3, 1)];
                        rig.ctx.emit(crate::accrete::Opening { cells, facing: atglyph_core::Direction::South, areas: (1, 2), join });
                    });
                    assert_eq!(picture(&rig.ctx, &rig)[1], row, "{join:?} keep {keep} secret {secret} seed {seed}");
                    assert!(rig.ctx.outputs().iter::<SecretCell>().all(|s| s.at != Point::new(3, 1)), "{join:?}: the lock is never a secret");
                }
            }
        }
    }

    #[test]
    fn a_door_inside_a_stamped_piece_is_left_as_it_was_drawn() {
        let rig = finished(&DOORS, 0, 100, 1, |rig| {
            // A piece stamped over the second door.
            let bounds = atglyph_core::GridRect::new(2, 0, 3, 3);
            rig.ctx.emit(crate::prefab::Stamped { bounds, marks: Vec::new(), prefab: None });
        });
        assert_eq!(picture(&rig.ctx, &rig)[1], "#.#+#.#.#", "only the stamped door is a door still");
        // An orphan inside a stamp is left too.
        let rig = finished(&["#.#", "#+.", "###"], 100, 0, 1, |rig| {
            rig.ctx.emit(crate::prefab::Stamped { bounds: atglyph_core::GridRect::new(0, 0, 3, 3), marks: Vec::new(), prefab: None });
        });
        assert_eq!(picture(&rig.ctx, &rig), pictured(&["#.#", "#+.", "###"]));
    }
}
