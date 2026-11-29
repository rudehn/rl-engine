//! Finishing passes over rock and corners: facing rock with wall, and
//! opening the corners two walkers could not slip between.
//!
//! Both come from Brogue, which runs them as the last clean-up of a level.
//! [`ExposeWalls`] leaves wall only where it can be seen, and
//! [`OpenDiagonals`] removes every place two passable cells touch at a
//! corner alone.

use atglyph_core::{Grid2D, Point, Steps};
use atglyph_grid::TileId;
use rand::Rng;

use crate::chain::{BuildError, Pass, Phase};
use crate::context::BaseContext;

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
    }

    /// A registry whose rock and wall are both solid, plus floor, and
    /// a map drawn from `rows`: `.` floor, `#` rock, `W` wall, `+` a shut
    /// door, `~` shallow water (walkable and not opaque), `:` a chasm
    /// (neither opaque nor passable).
    fn drawn(rows: &[&str]) -> Rig {
        use atglyph_grid::TileProps;
        let mut tiles = TileRegistry::standard();
        let rock = tiles.register(TileProps::wall("rock")).unwrap();
        let shallows = tiles.register(TileProps::floor("shallows")).unwrap();
        let chasm = tiles.register(TileProps::named("chasm")).unwrap();
        let (wall, floor, door) = (tiles.expect("wall"), tiles.expect("floor"), tiles.expect("door_closed"));
        let mut ctx = BaseContext::blank(rows[0].len() as i32, rows.len() as i32, tiles, rock);
        for (y, row) in rows.iter().enumerate() {
            for (x, c) in row.chars().enumerate() {
                let t = match c {
                    '.' => floor,
                    '#' => rock,
                    'W' => wall,
                    '+' => door,
                    '~' => shallows,
                    ':' => chasm,
                    _ => panic!("unknown {c}"),
                };
                ctx.terrain_mut().set(Point::new(x as i32, y as i32), t);
            }
        }
        Rig { ctx, rock, wall, floor }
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
                    .map(|x| match t.get(Point::new(x, y)).unwrap() {
                        id if id == rig.rock => '#',
                        id if id == rig.wall => 'W',
                        id if id == rig.floor => '.',
                        _ => '?',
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
}
