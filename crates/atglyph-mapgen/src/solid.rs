//! What the passes read a tile as, where more than one reads it alike, so
//! each reading is written once.

use atglyph_grid::{TileId, TileTables};

/// The readings of the tile tables the passes share.
pub(crate) trait TileReading {
    /// Solid: blocks both sight and a body, opaque and not passable even
    /// once opened, as rock and wall are and a room is cut from. A shut
    /// door is passable and a chasm or deep water lets sight through, so
    /// neither is solid.
    fn solid(&self, t: TileId) -> bool;

    /// Whether a diagonal move slips past the corner of a cell of this
    /// tile, the engine's movers' rule (`WorldMap::lets_diagonal_past`):
    /// walkable now, or a liquid underfoot, which has nothing to catch on.
    /// A wall's corner or a shut door's stops it.
    fn lets_diagonal_past(&self, t: TileId) -> bool;
}

impl TileReading for TileTables {
    fn solid(&self, t: TileId) -> bool {
        self.opaque[t.index()] && !self.passable[t.index()]
    }

    fn lets_diagonal_past(&self, t: TileId) -> bool {
        self.walkable[t.index()] || self.footing[t.index()].is_liquid()
    }
}
