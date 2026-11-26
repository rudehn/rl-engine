//! The cycles tiles run on: which tile runs on which [`Cycle`], and where
//! each cell of one stands on a turn.
//!
//! A cell's phases are rolled from the run's seed, the map, the cell, the
//! cycle's number and which roll it is, so whether a cell is on is a pure
//! function of the run's turn, two cells of one tile run out of step, and
//! nothing goes into a save. What is kept is a cursor per cell, how far its
//! last walk got, so a turn deep into a run walks on from the turn before
//! rather than from turn 0; it is never saved, since a walk from the start
//! answers the same, and it is forgotten when the run's seed changes.
//!
//! [`GasPlugin`](crate::gas::GasPlugin) gives each tile that vents a gas on
//! a cycle its cycle here when play begins, and moves the cursors as it
//! steps the turns; a reader asks [`TileCycles::state_at`], as a map that
//! draws a tile's warning look, from its warning turns through its on
//! phase, does.

use std::collections::BTreeMap;

use atglyph_core::{DiceRoll, Point, RunSeed};
use atglyph_grid::TileId;
use atglyph_rules::cycle::{Cycle, CycleCursor, CycleState};
use bevy::prelude::*;

use crate::places::MapId;
use crate::seed::{CYCLE, Seed, hashed_roll};

/// Every tile that runs on a cycle, and how far each cell's walk of its
/// cycle has got.
#[derive(Resource, Debug, Default)]
pub struct TileCycles {
    /// Each tile's cycle, by tile.
    cycles: BTreeMap<TileId, Cycle>,
    /// The run the cursors were walked for, since another seed is another
    /// rhythm.
    run: Option<RunSeed>,
    /// Where each cell's last walk got, and the tile it walked, so a cell
    /// whose tile changed walks afresh. Ordered, as everything a turn reads
    /// is.
    cursors: BTreeMap<(MapId, Point), (TileId, CycleCursor)>,
}

impl TileCycles {
    /// The cycle `tile` runs on, if it runs on one.
    pub fn cycle(&self, tile: TileId) -> Option<&Cycle> {
        self.cycles.get(&tile)
    }

    /// Where the cell `p` of `map`, holding `tile`, stands in its cycle on
    /// `turn`; `None` for a tile that runs on none.
    ///
    /// Walked on from the cell's cursor without moving it, so asking costs
    /// a cycle's walk at most for a turn at or just after the last one
    /// stepped, and answers the same as a walk from the start for any turn.
    pub fn state_at(&self, seed: &Seed, map: MapId, p: Point, tile: TileId, turn: u64) -> Option<CycleState> {
        let cycle = self.cycles.get(&tile)?;
        Some(cycle.state_at(turn, self.cursor(seed, map, p, tile), rolls(seed, map, p)).0)
    }

    /// Runs `tile` on `cycle` from now on.
    pub(crate) fn insert(&mut self, tile: TileId, cycle: Cycle) {
        self.cycles.insert(tile, cycle);
    }

    /// [`state_at`](Self::state_at), moving the cell's cursor to `turn`: for
    /// the system that steps each turn, so the next turn's walk is short.
    pub(crate) fn step(&mut self, seed: &Seed, map: MapId, p: Point, tile: TileId, turn: u64) -> Option<CycleState> {
        let cycle = self.cycles.get(&tile)?;
        if self.run != Some(seed.0) {
            self.cursors.clear();
            self.run = Some(seed.0);
        }
        let (state, cursor) = cycle.state_at(turn, self.cursor(seed, map, p, tile), rolls(seed, map, p));
        self.cursors.insert((map, p), (tile, cursor));
        Some(state)
    }

    /// The cursor of the cell `p` of `map` for `tile`, if it was walked for
    /// this run and this tile.
    fn cursor(&self, seed: &Seed, map: MapId, p: Point, tile: TileId) -> Option<CycleCursor> {
        if self.run != Some(seed.0) {
            return None;
        }
        self.cursors.get(&(map, p)).filter(|(walked, _)| *walked == tile).map(|(_, cursor)| *cursor)
    }
}

/// The rolls of the cell `p` of `map`: hashed from the seed, the cycle's
/// number and the cell, three rolls a cycle on each map, so no two cells
/// and no two maps share a rhythm.
fn rolls(seed: &Seed, map: MapId, p: Point) -> impl Fn(DiceRoll, u64, u64) -> i32 + '_ {
    move |dice, cycle, which| hashed_roll(Some(seed), CYCLE, cycle, p, u64::from(map.0) * 3 + which, dice)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cycles() -> (TileCycles, TileId) {
        let mut cycles = TileCycles::default();
        let tile = TileId(7);
        cycles.insert(tile, Cycle { on: "2d4".parse().unwrap(), off: "2d10+9".parse().unwrap(), warns: 2 });
        (cycles, tile)
    }

    /// The cursor is a shortcut and nothing more: what a cell says on any
    /// turn is the same whether it was stepped there, asked fresh, or last
    /// stepped under another seed or while another tile stood there.
    #[test]
    fn a_cell_s_state_is_the_same_however_far_its_cursor_has_walked() {
        let (mut stepped, tile) = cycles();
        let (fresh, _) = cycles();
        let (seed, other) = (Seed(RunSeed(3)), Seed(RunSeed(4)));
        let (map, p) = (MapId(2), Point::new(5, 9));
        let fresh_at = |turn| fresh.state_at(&seed, map, p, tile, turn);
        for turn in 0..300 {
            stepped.step(&other, map, p, tile, turn);
        }
        assert!((0..300).all(|turn| stepped.state_at(&seed, map, p, tile, turn) == fresh_at(turn)), "a cursor of another run is no guide");
        for turn in 0..300 {
            assert_eq!(stepped.step(&seed, map, p, tile, turn), fresh_at(turn), "turn {turn}, stepped");
            assert_eq!(stepped.state_at(&seed, map, p, tile, turn + 40), fresh_at(turn + 40), "turn {}, asked ahead", turn + 40);
        }
        stepped.cursors.insert((map, p), (TileId(8), CycleCursor { cycle: 9_000, began: 0 }));
        assert!((0..300).all(|turn| stepped.state_at(&seed, map, p, tile, turn) == fresh_at(turn)), "nor one another tile walked");
        assert_eq!(fresh.state_at(&seed, map, p, TileId(8), 0), None, "and a tile with no cycle is in none");
    }

    #[test]
    fn one_cell_on_two_maps_runs_two_rhythms() {
        let (cycles, tile) = cycles();
        let seed = Seed(RunSeed(3));
        let p = Point::new(5, 9);
        let on = |map: MapId| (0..400).filter(|t| cycles.state_at(&seed, map, p, tile, *t) == Some(CycleState::On)).collect::<Vec<_>>();
        assert_ne!(on(MapId(0)), on(MapId(1)));
    }
}
