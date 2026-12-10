<!-- documents:
     plugins: TileChangePlugin
     files: crates/atglyph-core/src/point.rs
            crates/atglyph-core/src/grid.rs
            crates/atglyph-core/src/direction.rs
            crates/atglyph-core/src/geometry.rs
            crates/atglyph-grid/src/tile.rs
            crates/atglyph-grid/src/surface.rs
            crates/atglyph-grid/src/terrain.rs
            crates/atglyph-grid/src/bitgrid.rs
            crates/atglyph-grid/src/spatial.rs
            crates/atglyph-grid/src/astar.rs
            crates/atglyph-grid/src/dijkstra.rs
            crates/atglyph-grid/src/region.rs
            crates/atglyph-grid/src/targeting.rs
            crates/atglyph-bevy/src/tile_change.rs
            crates/atglyph-bevy/src/world.rs
            crates/atglyph-bevy/src/doors.rs
     fingerprint: 622322d1 -->

# Grids and tiles

Everything in the engine that has a place is at a `Point`, on a grid addressed row-major, with `y` growing downward.
A tile is two bytes of identity, and everything the engine knows about one is a record in a registry the game filled before play.
An algorithm never asks what a tile is; it asks a grid one of two questions, does this cell block sight and what does it cost to enter, and both answers come from that registry through parallel tables of flags.
This is the vocabulary every other system's page is written in.

## Turning it on

The vocabulary has no plugin and no system, because there is nothing to run: `atglyph-core` and `atglyph-grid` are tier 1 and below, with no Bevy in them at all.
A game turns them on by building a `TileRegistry`, calling `tables()` on it once, and handing the `TileTables` to whatever holds the map.
`TileRegistry::standard` is the conventional starting set, `void`, `wall`, `floor`, `door_closed` and `door_open`, with `void` at id 0 so an unwritten cell is solid rather than an open field; `TileRegistry::new` is an empty one for a game that wants none of those names.
A registration is refused with `RegisterError::Duplicate` if the name is taken, and `tables()` panics naming the tile if one opens, closes, burns, tramples or becomes into a name nobody registered, or breaks a rule of the two layers that `TileRegistry::layer_problems` lists.
Names are resolved there rather than at registration, which is what lets a door be registered before the tile it opens into.
The one plugin is `TileChangePlugin`, opt-in, for a game whose surface tiles trample or change by chance; it declares `needs::<Seed>` for its rolls and `depends_on::<CorePlugin>`, and a game whose tiles do neither reads nothing for it.

## The model

`Point` is two `i32`s ordered on `y` and then `x`, so a sorted list of points reads top to bottom and left to right, and several generation passes lean on that to break ties the same way every run.
`GridRect` is half-open on the right and bottom, named apart from Bevy's `Rect`, and carries the predicates a layout pass wants: `contains`, `is_border`, `intersects`, `too_close` with a margin, `inflate`, `intersection`, `union`, and `cells`, `interior` and `border` as row-major iterators.
`Direction` is the eight compass points declared clockwise from north, with `index` pinned to that order so anything stored per direction is laid out the same way.
`Grid2D` is the addressing contract every map-shaped type implements: `width` and `height` are all an implementor writes, and `bounds`, `xy_idx`, `idx_point`, `in_bounds`, `checked_idx` and `neighbours` come with it, so an algorithm is written once against the trait and runs on a terrain, a scratch grid or the current place alike.
`Steps` picks four neighbours or eight, and `Grid<T>` is the dense row-major container every layer uses; a layer per grid rather than one grid of fat structs, so a sweep over one layer stays in cache.
`geometry` is the pure shape arithmetic over plain points: `chebyshev`, `euclidean_sq`, `octile_milli` as an integer heuristic scaled by a thousand, `line` by Bresenham, and `square`, `disc` and `cone` as iterators so a caller that only tests membership allocates nothing.
`TileId` is a `u16` index; `TileProps` is the record behind it, carrying `walkable`, `passable`, `opaque`, `blocks_projectiles`, `cover`, `move_cost`, `opens_to`, `closes_to`, an optional `Burn`, an optional `Glow`, the light it sheds, and an optional `TileLook`, the glyph and colours it is drawn in, which no rule reads; its `glyph` is a `TileGlyphs`, one glyph or several, each cell drawing the one `at` picks by its position, so a field of grass is `"` and `,` rather than one character repeated.
A look may also `dance`, a `TileDance` of a `DanceRange` for the glyph and one for the fill, drifting each colour channel as lava and deep water do, and a tile may carry a second look, its `warning`, which a cycle it runs on shows while it warns and through its on phase.
`TileProps` says as well what a body finds underfoot, its `footing`: `Footing::Ground`, or one of the liquids, `Deep` to swim, `Drop` to fall through and `Molten` that no body steps onto.
A liquid is refused unless it is a cell's own tile that nobody walks and that sight and shots cross, so everything that asks where someone can stand keeps out of it by asking that alone.
`douses` marks a tile that puts out whoever burns on it and on which nothing catches, and `shuts`, only on a tile with `closes_to`, an open door that `CorePlugin` closes by itself once the last thing standing or lying in it has left, judged once a pass on the current map and written as no `DoorEvent`, since nobody closed it.
`walkable` against `passable` is the load-bearing pair: a closed door is not walkable this turn but a corridor through it still connects two rooms, and a connectivity pass that confused the two would wall off half a map.
`TileTables` is what the hot loops actually read, a `Vec` per flag indexed by id, with `opens` and `closes` resolved to ids, `burns` resolved to a `Kindling`, `trample` and `becomes` resolved to ids, and `lights`.

A cell may hold a second tile on its ground as well as its own: a tile with `surface: true` in a tiles file, or `TileProps::on_surface`, lies in a `SurfaceLayer`, grass, debris or a stain that can come and go and leave the same ground under it.
The layer is dense over only the rectangle anything has been laid in, grown as needed, so a place with nothing on its ground holds nothing.
A `TileStack` is the one reading of a cell's two tiles, so that sight, movement, cover and fire cannot disagree about what a cell is: it blocks sight, a shot or a body if either tile does, a step onto it costs the dearer of the two, it is cover if either is, its footing is the ground's, and what lies on top burns first.
Only a tile on the surface may burn away to nothing, `TileProps::burns_away` or a `Burn` that leaves its `leaves` out, since there is ground under it to leave; a cell's own tile must still name the tile it burns into, and nothing on the surface opens or closes.
Each tile has a `rank`, `DEFAULT_RANK` (100) when it sets none, lower being stronger: `WorldMap::lay_surface` lays a tile only where nothing lies or what lies there is no stronger, where `WorldMap::set_surface` lays it regardless, and a cell is drawn and named as the stronger of its ground and what lies on it, a tie going to what lies there (`TileStack::drawn`), so a ground with the lower rank shows through whatever is laid on it while every rule still reads both.
`WorldMap::surface`, `stack`, `footing`, `footing_on` and `douses` read the current map, and `set_surface` panics naming a tile that does not lie on the surface.

A surface tile may change into another: `trample: "flat"` in a tiles file, or `TileProps::tramples_to`, is what a body on it flattens it to, and `becomes: (chance: 100, to: "tall")`, or `TileProps::becomes`, is what it turns into by chance each whole turn, the chance out of `CHANCE_IN`, ten thousand.
Both must be a tile on the surface turning into another one, and a chance of none or past `CHANCE_IN` is refused by the tile's name.
`TileChangePlugin` makes both happen, once a pass in `TurnSet::React`, after `PrefabSet::Fill` and `LootSet::Scatter` and before `ReactSet::Settle`, so whoever the pass put down is standing there already: every change the pass calls for is decided first, into one list, and then made, so no change feeds another in the same turn.
Trampling is judged by where actors stand, not by `Stepped`, so a shove, a warp or a swap tramples as a step does, and things lying about trample nothing.
A change by chance rolls once for every whole turn the pass ended, for each cell of the tile, hashed from the run's seed, the turn and the cell, as fire's rolls are, so it keeps nothing of its own in a save; a cell trampled this pass does not also roll, and a change into a tile that tramples waits while a body stands on the cell.
Only the map the player is on changes.
`Terrain` is a `Grid<TileId>` and nothing else, and `Terrain::view(&registry)` makes a `TerrainView` that answers the two questions from the tables.
Those two questions are the traits `OpacitySource` and `CostSource`, both supertraits of `Grid2D`, and both answer for an out-of-bounds cell without being asked: off the grid is opaque and impassable, so a scan stops at the edge rather than checking twice.
`CostSource` answers a third question, `lets_diagonal_past(p)`, which a search asks of both cells a diagonal step squeezes between: `is_passable(p)` unless a source says otherwise, so a cell may be priced enterable, a closed door at the cost of opening it, while still letting no diagonal cut past its corner while it is shut.
A newtype over a view that overrides one method is how smoke, a hazard or a swimmer's costs go on top without copying the terrain, and the doc-test on `TerrainView` is that pattern written out.
`BitGrid` is one bit per cell for viewsheds, visited sets and explored maps; `SpatialGrid<E>` is a `BTreeMap<Point, Vec<E>>` for who is standing where, kept out of the terrain so moving every turn does not mark the terrain changed.
`AStar` is one mover to one goal, holding its scratch buffers across searches, and returns a `Path` of steps and a total cost; `DijkstraMap` is one flood any number of movers descend, bounded to a `GridRect` so a big map is flooded only where it is wanted, with `UNREACHED` for what it did not reach, signed values so `scale` and `rescan` invert it into the safety map a fleeing monster follows, and `take_lower`, which makes the flood from several goals out of one flood from each.
`PathRules` says whether diagonals are allowed and whether one may cut a corner between two blocked orthogonals, off by default, and a diagonal costs 1414 to an orthogonal's 1000.
With `cut_corners` off, `step_cost`, which `AStar` and `DijkstraMap` both step through, refuses a diagonal unless `lets_diagonal_past` answers yes of both cells it squeezes between, so the one rule reaches a search and the move resolver alike and a mover never plans a step the resolver would refuse.
`region::flood` marks what is reachable into a `BitGrid` and `region::label_regions` numbers every connected component at once, both taking passability as a closure over flat indices so they run on anything.
`targeting::footprint` resolves a `TargetMode`, own cell, adjacent, bolt, ball, beam, ray or cone, into the `Footprint` of cells it covers and the path a projectile took, with blocking passed in as two closures because what blocks is the caller's to say: what stops a projectile, walls and whoever stands in the way, and what stops a burst, walls alone.
A `Ray { range }` is a line struck through everyone on it, stopped by a wall and by nothing else, which covers the cells up to the wall and never the wall, and comes to rest in front of it.
`targeting::burst` is the burst on its own, every cell in the radius a straight line from the centre reaches without crossing a wall, which a ball bursts with where it lands and a thrown thing's trigger with where it comes down; a ball that hits a wall bursts on the near side of it.

## Using it

A game's tile layer is a registry filled by name and a table of its own keyed by the same ids: the tutorial's sixth step registers a wall, a floor and a curtain of roots that can be walked through and not seen past, and keeps the colours they are drawn in beside the registry rather than in the props.

<!-- include: ../../../../examples/tutorial/src/bin/step06_descent.rs:tiles -->
```rust,no_run
/// The warren's tiles: what each one is, and how it looks in full light.
struct Floors {
    tiles: TileRegistry,
}

impl Floors {
    fn new() -> Self {
        let mut tiles = TileRegistry::new();
        tiles.register(TileProps::wall("earth").look(TileLook::new('#', (0.78, 0.66, 0.50)).on((0.34, 0.27, 0.21)).vary(0.20, 0.05))).unwrap();
        tiles.register(TileProps::floor("dirt").look(TileLook::new('.', (0.66, 0.58, 0.45)).on((0.18, 0.15, 0.12)).vary(0.28, 0.06))).unwrap();
        // Walkable, but you cannot see through it.
        let roots = TileLook::new('+', (0.55, 0.74, 0.45)).on((0.16, 0.22, 0.13)).vary(0.18, 0.05);
        tiles.register(TileProps::floor("roots").opaque(true).look(roots)).unwrap();
        Self { tiles }
    }

    /// The renderer's colour table, from the looks the tiles carry.
    fn appearance(&self) -> TileAppearance {
        TileAppearance::from_tiles(&self.tiles).expect("every tile has a look")
    }
}
```

## The line

Nothing on a gameplay or generation path is keyed by a `HashMap` or a `HashSet`.
`SpatialGrid` is a `BTreeMap`, `TileRegistry` looks names up through a `BTreeMap`, a viewshed is a `BitGrid` and a per-id table is a `Vec`, and the reason is the same one every time: a hash container iterates in an order that depends on the hasher, so a run would branch on something no seed controls and a fingerprint test would fail for no reason anyone could find.
The ordered container is also the faster one at these sizes, so the rule costs nothing to keep.
Costs are integers in hundredths of a step, the same unit as the turn clock, so a path's cost is the time it takes and `NORMAL_MOVE_COST` is 100.
`octile_milli` is scaled by a thousand rather than being a float for the same reason: two runs must never disagree over a last-bit compare.
The engine decides how a grid is addressed, what order neighbours come back in, which ring of cells `nearest_from` searches first, and how a tie in a path or a flood is broken; all of it is pinned by tests because a whole town's layout hangs off it.
The game decides what tiles exist, what each is called, which flags it carries, what it costs, what it opens into and how it burns.
The engine ships no tile enum, and there is nothing in it that matches on a tile: a game that wants ice, vacuum or a force field registers one and it is first-class from the first frame.
The game decides how each tile looks, and the look rides on its `TileProps` as plain data so one line of a tiles file says everything a tile is; anything else only the game cares about, a line of flavour text, belongs in a game-side table keyed by the same id.

## Where it lives

`atglyph-core` is tier 0: points, rectangles, directions, the `Grid2D` contract and the geometry, with no dependency on anything above it and none on Bevy, so the row-major arithmetic and the shape iterators are tested by value and proved by property over a range of inputs rather than by looking at a screenshot.
`atglyph-grid` is tier 1 and adds what runs over a grid: tiles, terrain, the surface layer and the stack that reads it, the two source traits, the bit grid, the spatial index, the two pathfinders, regions and targeting shapes.
Both build for `wasm32-unknown-unknown`, which `scripts/check-tiers.sh --wasm` checks, so nothing in them may reach for `std::time::Instant`.
A tile only says what it becomes; when, and what stands there, is `atglyph-bevy`'s to judge, tier 2: `tile_change.rs` is `TileChangePlugin`, `doors.rs` shuts a door that shuts, and `world.rs` is the `WorldMap` that lays and reads a surface on the current map.
The split that matters is the one between `Terrain` and `TileRegistry`: identity in the grid, meaning in the registry, joined only by a `TerrainView`.
That is what lets the same terrain be read under a swimmer's costs, a smoke overlay or a viewer's knowledge at the same time, and what keeps a pathfinder from ever needing to know what a door is.
