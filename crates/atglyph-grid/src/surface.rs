//! What lies on the ground: a second tile a cell may hold over its own.
//!
//! A [`Terrain`](crate::Terrain) says what a cell is. A [`SurfaceLayer`] says
//! what lies on it, growth, debris or a stain, so the thing can come and go
//! and leave the same ground under it, and one tile of it serves every floor
//! it is laid on.
//!
//! A dense grid over only the rectangle anything has been laid in, grown as
//! needed, so it needs no size of its own: a place streamed a chunk at a time
//! keeps what lies on a chunk that has left the window with no second copy of
//! the chunk logic, and a place with nothing on it holds nothing. Dense because
//! field of view and every flood read it once a cell: a tree here made a field
//! of view nearly four times the cost on a floor one cell in five of which
//! held something. It iterates and saves row by row, one order on every
//! machine.
//!
//! A [`TileStack`] is the one reading of a cell's two tiles, so that sight,
//! movement, cover and fire cannot disagree about what a cell is:
//!
//! - it blocks sight, a shot or a body if either tile does;
//! - a step onto it costs the dearer of the two;
//! - it is cover if either tile is;
//! - what lies on top burns first, and the ground only once nothing above it
//!   will;
//! - it is drawn and named as the stronger [`rank`](crate::TileProps::rank)
//!   of the two, a tie going to what lies on top.
//!
//! ```
//! use atglyph_core::Point;
//! use atglyph_grid::{SurfaceLayer, TileProps, TileRegistry, TileStack};
//!
//! let mut tiles = TileRegistry::standard();
//! let reeds = tiles.register(TileProps::floor("reeds").on_surface().opaque(true).cover(true)).unwrap();
//! let floor = tiles.expect("floor");
//! let tables = tiles.tables();
//!
//! let mut surface = SurfaceLayer::default();
//! let at = Point::new(2, 3);
//! surface.set(at, Some(reeds));
//!
//! let stack = TileStack::new(floor, surface.get(at));
//! assert!(stack.opaque(&tables) && stack.cover(&tables) && stack.walkable(&tables));
//! assert_eq!(stack.top(), reeds);
//! surface.set(at, None);
//! assert!(!TileStack::new(floor, surface.get(at)).opaque(&tables), "and the same ground is there under it");
//! ```

use atglyph_core::Point;
use serde::{Deserialize, Serialize};

use crate::tile::{Kindling, TileId, TileTables};

/// What lies on the ground of one place, cell by cell.
///
/// Saved as a list of cells in order, so a format whose map keys must be
/// strings can hold it too.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(from = "Vec<(Point, TileId)>", into = "Vec<(Point, TileId)>")]
pub struct SurfaceLayer {
    /// The rectangle's north-west cell.
    origin: Point,
    width: i32,
    height: i32,
    /// The rectangle's cells, row by row.
    cells: Vec<Option<TileId>>,
    /// How many of them hold something.
    laid: usize,
}

/// The least a layer grows by on a side it has to grow, so laying a patch a
/// cell at a time does not copy the grid for every cell.
const MIN_GROWTH: i32 = 16;

impl SurfaceLayer {
    /// The index of `p` in the rectangle, if it is inside it.
    #[inline]
    fn index(&self, p: Point) -> Option<usize> {
        let (x, y) = (p.x - self.origin.x, p.y - self.origin.y);
        (x >= 0 && y >= 0 && x < self.width && y < self.height).then(|| (y * self.width + x) as usize)
    }

    /// What lies at `p`, if anything.
    #[inline]
    pub fn get(&self, p: Point) -> Option<TileId> {
        self.index(p).and_then(|i| self.cells[i])
    }

    /// Lays `tile` at `p`, or clears it with `None`, and answers what was
    /// there.
    pub fn set(&mut self, p: Point, tile: Option<TileId>) -> Option<TileId> {
        let i = match self.index(p) {
            Some(i) => i,
            None => {
                // Clearing a cell outside the rectangle has nothing to do.
                tile?;
                self.grow_to(p);
                self.index(p).expect("the rectangle was grown to hold the cell")
            }
        };
        let was = std::mem::replace(&mut self.cells[i], tile);
        self.laid = self.laid + usize::from(tile.is_some()) - usize::from(was.is_some());
        was
    }

    /// Grows the rectangle to hold `p`, by half again on each side that
    /// had to move, so a layer laid cell by cell is copied only a few times.
    fn grow_to(&mut self, p: Point) {
        let (origin, width, height) = if self.width == 0 {
            (Point::new(p.x - MIN_GROWTH, p.y - MIN_GROWTH), 2 * MIN_GROWTH + 1, 2 * MIN_GROWTH + 1)
        } else {
            let (across, down) = (MIN_GROWTH.max(self.width / 2), MIN_GROWTH.max(self.height / 2));
            let left = if p.x < self.origin.x { p.x - across } else { self.origin.x };
            let top = if p.y < self.origin.y { p.y - down } else { self.origin.y };
            let right = self.origin.x + self.width;
            let bottom = self.origin.y + self.height;
            let right = if p.x >= right { p.x + 1 + across } else { right };
            let bottom = if p.y >= bottom { p.y + 1 + down } else { bottom };
            (Point::new(left, top), right - left, bottom - top)
        };
        let mut grown = Self { origin, width, height, cells: vec![None; (width * height) as usize], laid: self.laid };
        for (at, tile) in self.iter() {
            let i = grown.index(at).expect("the grown rectangle holds the old one");
            grown.cells[i] = Some(tile);
        }
        *self = grown;
    }

    /// Everything laid, row by row.
    pub fn iter(&self) -> impl Iterator<Item = (Point, TileId)> + '_ {
        self.cells.iter().enumerate().filter_map(move |(i, tile)| {
            let (x, y) = (i as i32 % self.width, i as i32 / self.width);
            tile.map(|tile| (Point::new(self.origin.x + x, self.origin.y + y), tile))
        })
    }

    /// How many cells hold something.
    pub fn len(&self) -> usize {
        self.laid
    }

    /// Whether nothing is laid anywhere.
    pub fn is_empty(&self) -> bool {
        self.laid == 0
    }
}

/// Two layers are equal when the same things lie in the same cells, however
/// far each happened to grow.
impl PartialEq for SurfaceLayer {
    fn eq(&self, other: &Self) -> bool {
        self.laid == other.laid && self.iter().eq(other.iter())
    }
}

impl Eq for SurfaceLayer {}

impl From<Vec<(Point, TileId)>> for SurfaceLayer {
    fn from(cells: Vec<(Point, TileId)>) -> Self {
        let mut layer = Self::default();
        for (p, tile) in cells {
            layer.set(p, Some(tile));
        }
        layer
    }
}

impl From<SurfaceLayer> for Vec<(Point, TileId)> {
    fn from(layer: SurfaceLayer) -> Self {
        layer.iter().collect()
    }
}

/// A cell's two tiles, read as the one thing the rules see.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TileStack {
    /// The cell's own tile.
    pub ground: TileId,
    /// What lies on it, if anything.
    pub surface: Option<TileId>,
}

impl TileStack {
    /// The stack of `surface` over `ground`.
    pub fn new(ground: TileId, surface: Option<TileId>) -> Self {
        Self { ground, surface }
    }

    /// The tile on top, whether or not it shows: what lies there, or else
    /// the ground. What is seen and named there is the top of
    /// [`drawn`](Self::drawn).
    pub fn top(self) -> TileId {
        self.surface.unwrap_or(self.ground)
    }

    /// The stack as it is drawn and named: what lies on the ground left out
    /// when the ground's [`rank`](crate::TileProps::rank) is the stronger,
    /// numerically lower, so the cell shows its ground alone, as if nothing
    /// lay there. A tie goes to what lies there, so tiles that set no rank
    /// draw it over the ground.
    ///
    /// Only how the cell looks: what is hidden is still there, and every
    /// other reading here takes the stack whole.
    pub fn drawn(self, tables: &TileTables) -> Self {
        let shows = |lying: &TileId| tables.rank[lying.index()] <= tables.rank[self.ground.index()];
        Self { surface: self.surface.filter(shows), ..self }
    }

    /// Whether either tile answers yes in `table`.
    fn either(self, table: &[bool]) -> bool {
        table[self.ground.index()] || self.surface.is_some_and(|s| table[s.index()])
    }

    /// Whether an actor can stand here now: both tiles must let it.
    pub fn walkable(self, tables: &TileTables) -> bool {
        tables.walkable[self.ground.index()] && self.surface.is_none_or(|s| tables.walkable[s.index()])
    }

    /// Whether it blocks sight.
    pub fn opaque(self, tables: &TileTables) -> bool {
        self.either(&tables.opaque)
    }

    /// Whether it stops a projectile.
    pub fn blocks_projectiles(self, tables: &TileTables) -> bool {
        self.either(&tables.blocks_projectiles)
    }

    /// Whether whoever stands here is harder to notice.
    pub fn cover(self, tables: &TileTables) -> bool {
        self.either(&tables.cover)
    }

    /// What a body finds underfoot: the ground's say, since a liquid is
    /// never a tile that lies on another.
    pub fn footing(self, tables: &TileTables) -> crate::Footing {
        tables.footing[self.ground.index()]
    }

    /// Whether it puts out whoever is burning here.
    pub fn douses(self, tables: &TileTables) -> bool {
        self.either(&tables.douses)
    }

    /// What a step onto it costs, in hundredths: the dearer of the two, so
    /// laying something on the ground never makes it quicker to cross.
    pub fn move_cost(self, tables: &TileTables) -> u32 {
        let ground = tables.move_cost[self.ground.index()];
        self.surface.map_or(ground, |s| ground.max(tables.move_cost[s.index()]))
    }

    /// How it burns now: what lies on top if that burns, or else the ground.
    pub fn kindling(self, tables: &TileTables) -> Option<Kindling> {
        self.surface.and_then(|s| tables.burns[s.index()]).or(tables.burns[self.ground.index()])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{TileProps, TileRegistry};

    fn tiles() -> (TileRegistry, TileTables) {
        let mut tiles = TileRegistry::standard();
        tiles.register(TileProps::floor("mud").move_cost(200)).unwrap();
        tiles.register(TileProps::floor("embers").on_surface()).unwrap();
        tiles.register(TileProps::floor("reeds").on_surface().opaque(true).cover(true).move_cost(150).burns(60, 2, "embers")).unwrap();
        tiles.register(TileProps::named("boulder").on_surface().blocks_projectiles(true)).unwrap();
        let tables = tiles.tables();
        (tiles, tables)
    }

    #[test]
    fn a_cell_with_nothing_on_it_reads_as_its_ground() {
        let (tiles, tables) = tiles();
        let wall = TileStack::new(tiles.expect("wall"), None);
        let floor = TileStack::new(tiles.expect("floor"), None);
        assert!(wall.opaque(&tables) && !wall.walkable(&tables) && wall.blocks_projectiles(&tables));
        assert!(!floor.opaque(&tables) && floor.walkable(&tables) && !floor.cover(&tables));
        assert_eq!((floor.top(), floor.move_cost(&tables), floor.kindling(&tables)), (tiles.expect("floor"), 100, None));
    }

    #[test]
    fn what_lies_on_a_cell_adds_what_it_blocks_and_takes_nothing_the_ground_blocks_away() {
        let (tiles, tables) = tiles();
        let reeds = TileStack::new(tiles.expect("floor"), Some(tiles.expect("reeds")));
        assert!(reeds.opaque(&tables) && reeds.cover(&tables) && reeds.walkable(&tables), "reeds hide and can be walked");
        let boulder = TileStack::new(tiles.expect("floor"), Some(tiles.expect("boulder")));
        assert!(!boulder.walkable(&tables) && boulder.blocks_projectiles(&tables), "a boulder stops a body and a shot");
        let on_a_wall = TileStack::new(tiles.expect("wall"), Some(tiles.expect("embers")));
        assert!(on_a_wall.opaque(&tables) && !on_a_wall.walkable(&tables), "a clear thing on a wall leaves it a wall");
    }

    #[test]
    fn a_step_costs_the_dearer_of_the_two_tiles() {
        let (tiles, tables) = tiles();
        let reeds = Some(tiles.expect("reeds"));
        assert_eq!(TileStack::new(tiles.expect("floor"), reeds).move_cost(&tables), 150, "the reeds are the dearer");
        assert_eq!(TileStack::new(tiles.expect("mud"), reeds).move_cost(&tables), 200, "the mud is the dearer");
    }

    #[test]
    fn what_lies_on_top_burns_before_the_ground() {
        let mut registry = TileRegistry::standard();
        registry.register(TileProps::floor("ash")).unwrap();
        registry.register(TileProps::floor("turf").burns(10, 5, "ash")).unwrap();
        registry.register(TileProps::floor("straw").on_surface().burns_away(90, 1)).unwrap();
        registry.register(TileProps::floor("stain").on_surface()).unwrap();
        let tables = registry.tables();
        let turf = registry.expect("turf");
        let burns = |s: Option<&str>| TileStack::new(turf, s.map(|n| registry.expect(n))).kindling(&tables).map(|k| k.catch_pct);
        assert_eq!(burns(Some("straw")), Some(90), "the straw burns first");
        assert_eq!(burns(Some("stain")), Some(10), "what does not burn leaves the ground to");
        assert_eq!(burns(None), Some(10));
    }

    /// Of a cell's two tiles the stronger rank is drawn, a tie going to
    /// what lies on top, so tiles that set no rank draw as they always did.
    #[test]
    fn a_cell_draws_the_stronger_of_its_ground_and_what_lies_on_it_ties_to_what_lies_on_it() {
        let mut registry = TileRegistry::standard();
        registry.register(TileProps::floor("plate").rank(50)).unwrap();
        registry.register(TileProps::floor("strong").on_surface().rank(30)).unwrap();
        registry.register(TileProps::floor("even").on_surface().rank(50)).unwrap();
        registry.register(TileProps::floor("weak").on_surface()).unwrap();
        let tables = registry.tables();
        let drawn = |ground: &str, lying: &str| {
            let stack = TileStack::new(registry.expect(ground), Some(registry.expect(lying)));
            let drawn = stack.drawn(&tables);
            assert_eq!(drawn.ground, stack.ground, "the ground is always drawn under it");
            registry.get(drawn.top()).name.clone()
        };
        assert_eq!(drawn("plate", "strong"), "strong", "a stronger rank is drawn over the ground");
        assert_eq!(drawn("plate", "even"), "even", "an equal one is too");
        assert_eq!(drawn("plate", "weak"), "plate", "a weaker one is not");
        assert_eq!(drawn("floor", "weak"), "weak", "with no rank set on either, what lies there is drawn, as before");
        let bare = TileStack::new(registry.expect("plate"), None);
        assert_eq!(bare.drawn(&tables), bare, "and a cell with nothing on it is its ground");
    }

    #[test]
    fn a_layer_keeps_one_tile_a_cell_and_answers_what_it_replaced() {
        let (tiles, _) = tiles();
        let (reeds, embers) = (tiles.expect("reeds"), tiles.expect("embers"));
        let mut layer = SurfaceLayer::default();
        let at = Point::new(4, 1);
        assert_eq!(layer.set(at, Some(reeds)), None);
        assert_eq!(layer.set(at, Some(embers)), Some(reeds));
        assert_eq!((layer.get(at), layer.len()), (Some(embers), 1));
        assert_eq!(layer.set(at, None), Some(embers));
        assert!(layer.is_empty() && layer.get(at).is_none());
    }

    /// Laid in every direction from the first cell, past every edge the
    /// rectangle had, it keeps all of it, and reading or clearing outside
    /// the rectangle grows nothing.
    #[test]
    fn a_layer_grows_any_way_and_keeps_everything_laid() {
        let (tiles, _) = tiles();
        let reeds = tiles.expect("reeds");
        let cells: Vec<Point> = [(0, 0), (500, 3), (-200, 7), (4, 900), (9, -300), (-200, -300), (500, 900)].map(|(x, y)| Point::new(x, y)).to_vec();
        let mut layer = SurfaceLayer::default();
        for p in &cells {
            assert_eq!(layer.set(*p, Some(reeds)), None);
            assert_eq!(layer.get(*p), Some(reeds));
        }
        assert!(cells.iter().all(|p| layer.get(*p) == Some(reeds)), "every cell is still there");
        assert_eq!((layer.len(), layer.iter().count()), (cells.len(), cells.len()));
        assert_eq!(layer.get(Point::new(1, 1)), None);

        let mut empty = SurfaceLayer::default();
        assert_eq!((empty.get(Point::new(3, 3)), empty.set(Point::new(3, 3), None)), (None, None));
        assert_eq!(empty.cells.len(), 0, "clearing what was never laid allocates nothing");
    }

    /// However differently two layers grew, the same things in the same
    /// cells are the same layer.
    #[test]
    fn layers_holding_the_same_cells_are_equal_however_they_grew() {
        let (tiles, _) = tiles();
        let reeds = tiles.expect("reeds");
        let (a, b) = (Point::new(2, 2), Point::new(90, 40));
        let mut grown = SurfaceLayer::default();
        grown.set(Point::new(-50, -50), Some(reeds));
        grown.set(a, Some(reeds));
        grown.set(b, Some(reeds));
        grown.set(Point::new(-50, -50), None);
        let mut plain = SurfaceLayer::default();
        plain.set(b, Some(reeds));
        plain.set(a, Some(reeds));
        assert_eq!(grown, plain);
        plain.set(a, None);
        assert_ne!(grown, plain);
    }

    #[test]
    fn a_layer_saves_and_comes_back_cell_for_cell() {
        let (tiles, _) = tiles();
        let mut layer = SurfaceLayer::default();
        layer.set(Point::new(9, 2), Some(tiles.expect("reeds")));
        layer.set(Point::new(1, 7), Some(tiles.expect("embers")));
        let back: SurfaceLayer = ron::from_str(&ron::to_string(&layer).unwrap()).unwrap();
        assert_eq!(back, layer);
    }
}
