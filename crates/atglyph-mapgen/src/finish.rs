//! Finishing passes over rock, corners and liquids: facing rock with wall,
//! opening the corners two walkers could not slip between, and merging
//! liquids a thin wall parts.
//!
//! All three come from Brogue, which runs them as the clean-up of a level.
//! [`ExposeWalls`] leaves wall only where it can be seen,
//! [`OpenDiagonals`] removes every place two passable cells touch at a
//! corner alone, and [`MergeLiquids`] dissolves the walls one cell thick
//! inside a body of liquid and joins touching bodies of one kind.

use atglyph_core::{Grid2D, Point, Steps};
use atglyph_grid::{BitGrid, TileId};
use rand::Rng;

use crate::chain::{BuildError, Pass, Phase};
use crate::context::BaseContext;
use crate::lakes::take_out_of_areas;
use crate::secrets::SecretCell;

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
        let passable = ctx.tiles().tables().passable;
        let opaque = ctx.tiles().tables().opaque;
        let steps = if self.diagonals { Steps::Eight } else { Steps::Four };
        let terrain = ctx.terrain();
        let mut changes = Vec::new();
        for (p, tile) in terrain.iter() {
            if tile != self.rock && tile != self.wall {
                continue;
            }
            let exposed = terrain.grid().neighbours(p, steps).any(|n| {
                let i = terrain.get_idx(terrain.grid().point_idx(n)).index();
                !(opaque[i] && !passable[i])
            });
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
/// and both cells between them are solid, one of those two solid cells,
/// at even chance, takes the ground tile of the passable cell beside it in
/// its row. It repeats until none is left, at most once for each cell of
/// the map, stopping as soon as a sweep changes nothing. Only the ground
/// is read and changed; what lies on it is left.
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
        let passable = ctx.tiles().tables().passable;
        let (w, h) = (ctx.terrain().width(), ctx.terrain().height());
        for _ in 0..ctx.terrain().len() {
            let mut changed = false;
            for y in 0..h - 1 {
                for x in 0..w - 1 {
                    for k in 0..=1 {
                        // The passable pair is (x + k, y) and (x + 1 - k, y + 1).
                        let at = |ctx: &BaseContext, dx: i32, dy: i32| ctx.terrain().get(Point::new(x + dx, y + dy)).expect("inside the map");
                        let open = |t: TileId| passable[t.index()];
                        let (top_open, top_shut) = (at(ctx, k, 0), at(ctx, 1 - k, 0));
                        let (bottom_shut, bottom_open) = (at(ctx, k, 1), at(ctx, 1 - k, 1));
                        if open(top_open) && !open(top_shut) && !open(bottom_shut) && open(bottom_open) {
                            let (cell, from) =
                                if ctx.rng().random_bool(0.5) { (Point::new(x + 1 - k, y), top_open) } else { (Point::new(x + k, y + 1), bottom_open) };
                            ctx.terrain_mut().set(cell, from);
                            changed = true;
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
/// A cell that is solid (not passable) or of another of the
/// [`liquids`](Self::liquids), standing between two cells of one of them
/// across, or else down, becomes that liquid. So a wall one cell thick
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
    /// `=` lava (each neither opaque nor passable).
    fn drawn(rows: &[&str]) -> Rig {
        use atglyph_grid::TileProps;
        let mut tiles = TileRegistry::standard();
        let rock = tiles.register(TileProps::wall("rock")).unwrap();
        let shallows = tiles.register(TileProps::floor("shallows")).unwrap();
        let chasm = tiles.register(TileProps::named("chasm")).unwrap();
        let lava = tiles.register(TileProps::named("lava")).unwrap();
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
}
