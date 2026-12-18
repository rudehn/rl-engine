<!-- documents:
     plugins: none
     files: crates/atglyph-bevy/src/places.rs
            crates/atglyph-mapgen/src/place.rs
            crates/atglyph-bevy/src/app.rs
            crates/atglyph-bevy/src/title.rs
            crates/atglyph-rules/src/travel.rs
            crates/atglyph-grid/src/landing.rs
            crates/atglyph-bevy/src/world.rs
            crates/atglyph-bevy/src/turn.rs
            crates/atglyph-bevy/src/plugin.rs
            crates/atglyph-bevy/src/knowledge.rs
            crates/atglyph-bevy/src/minds.rs
            crates/atglyph-bevy/src/falling.rs
            crates/atglyph-core/src/seed.rs
     fingerprint: ade23507 -->

# Places

A game's maps are places, and everything that reads tiles reads them through one resource.
A place is bounded, built once by the game's rules the first time something enters it, and kept whole from then on, actors and items included; or, too large for that, streamed: built a chunk at a time round the player.
Every entity with a position is on exactly one map, and the turn loop freezes whatever is not on the one being played.

## Turning it on

Places need no plugin: `CorePlugin` puts `resolve_warps` and `stream_places` in `ResolveSet::Travel`, `stream_places` again in `EngineSet::Stream`, and `tag_new_positions` in `TurnSet::Schedule` before anyone is dealt a turn, and declares `needs::<WorldMap>`, so a game that sets play going with no map is told so by name; one whose run's start builds no map and names no places stays idle, unreported.
What a game adds is its `PlaceRules`, handed over once with `app.places(rules)` where the game is put together, which also says the game needs a `Seed`; the engine calls them the first time a map id is entered.
A run whose start makes no `WorldMap` gets one built over `PlaceRules::tiles`, a start that makes its own keeps it, and `commands.spawn_player(map, bundle)` spawns the player as a blocking actor warped to that place's entry.

## The model

`MapId` is a `u32`, and a game numbers its places however it likes; `MapId::FIRST` is map one, and `MapId::ZERO` is where an entity with no `OnMap` stands.
`OnMap` is the component saying which; it is missing until something first gains a position, and `tag_new_positions` fills it in with the current map.
`WorldMap` is the resource every reader reads: `tile`, `set_tile`, `is_walkable`, `opens`, `closes` and `is_loaded` all answer for the current map, and `None` or impassable for a cell outside it.
`tile` is a cell's own tile; what lies on its ground is `surface`, both together are `stack`, and what a body finds underfoot is `footing`, or `footing_on` for another map, as [Grids and tiles](grids.md) tells.
`current`, `window_tiles`, `to_world` and `to_local` say which map and what it covers; `view` and `opening_view` hand a `WindowView` to a grid algorithm, the second costing a closed door as the turn spent opening it plus the step onto what it opens into, so a flood routes through a door when that is shorter.
Three counters the engine keeps tell its readers when to recompute without anyone asking them: one moves when the map changes, one when an edit changes what blocks sight, and one when an edit changes where an actor may walk or what a step costs.
A streamed place's window moving moves the first and neither of the others, since no tile changed: a viewshed whose sight lies in what the window holds before and after is kept, and a mind's flow field is kept wherever it provably leads as one flooded over the new window would.
A veil is the fourth case, a set of cells that hide what is behind them for a reason other than their tile, as thick gas does, rewritten each turn by whatever makes it and lifted whenever the map under it changes.
`lock` says what is shut on a cell and `unlock` takes a lock or a seal off, `secrets` lists what a place still hides and `find_secret` lays the real tiles of a found secret's whole group, and `is_peaceful` says whether a map's builder made it a place where nobody is harmed.
The place model is `atglyph::mapgen::place`, tier 1: `PlaceRules::build` takes a `MapId` and the place's own `PlaceSeed`, derived from the run's seed and the map's number alone, and returns a `PlaceBuild`: a `Terrain`, the `surface` laid on it, an `entry`, an optional `exit`, the `landings` of any stairs set into walls, a `Vec<Spot>` of points of interest tagged in the game's own numbering, the `locks` and `secrets` its chain laid, its `ambient` light and whether it is `peaceful`.
A `PlaceSeed` also carries the run's `SharedSeed`, from `PlaceSeed::shared()`, the same in every place of a run and different in every run, whose `rng(domain, index)` is for what two places must agree on, such as where the stairs of neighbouring floors meet; a place's own streams are not drawn from it.
`PlaceRules::tiles` names the tile tables places are built of, and `ladder` is `None` unless the game's places are floors one under another.
`PlaceBuild::from_context` is the usual way to make one from a finished chain, taking the chain's `StartPoint` as the entry, its `ExitPoint` as the exit, what the chain laid on the ground as the surface, every `StairLanding` as a stair and the cell an arrival by it stands on, and every prefab mark as a `Spot` tagged with its character.
A mark inside the bounds of a stamp emitted after its own is dropped, keyed or not, because the piece drawn on top owns its cells.
A `Spot` from a keyed piece carries its `prefab`, the key set on the `Prefab` that stamped it, so the game can trace it back to what defined it; `None` for a spot a game made itself or a mark of an unkeyed piece.
`Transition` is a component on an entity standing on a cell, holding the `Destination` it leads to: a place with an `Arrive` of its entry, its exit, a named cell, or `Near` a cell, the open cell nearest it.
An arrival by the entry or the exit stands on it, or, where `WallStairs` set that stair into a wall, on the landing in front of it, `PlaceMap::landing`.
`GoThrough` is the action that takes an actor through the one it is standing on, refused at no cost off one, and `WarpRequest::new(actor, to)` does the same from anywhere for a portal or a first arrival, resolved without charging a turn so the game charges what it likes.
The player always may go through; anyone else is refused unless its `Intelligence` has `Wits::FLEES_THROUGH`, which no preset has, while a `WarpRequest` moves anyone, since that is the game doing the moving.
A mind that `FOLLOWS_THROUGH`, stood beside an actor as it went through, and was after it or beside it on its own last turn goes through behind it in the same pass, nearest first by `atglyph_rules::travel::followers`; a warp is never followed, though one may name whom it goes `after`, so a party a game warps behind its leader is told as following and is skipped when the leader was refused.
An actor a grapple holds in place, as [Statuses](statuses.md) says, has its `GoThrough` refused as a step is and follows nobody through, while a warp, being the game's doing, still takes it.
An arrival on a taken cell lands on the nearest free one that can be walked to from it, by `atglyph_grid::landing`, so a follower stands beside whom it followed, and never on a stair round it, `PlaceMap::is_stair` being a place's entry, its exit or a stair set into a wall; an arrival that asked for a stair's own cell still stands on it.
A body on a cell whose footing is `Drop` when a pass's moves are done falls to the floor below on the game's `Ladder`, `Ladder::below`, warped there with `Arrive::Near` the cell it fell from: the nearest free cell that is no stair and is floor, or deep water for a swimmer that can reach dry ground from it, searched through solid rock by `atglyph_grid::landing::nearest`.
`Fell` says where it came down, for the game to hurt it by its own rule, and a floor with nothing below it holds a body up.
A warp that lands on a map nobody has built calls the rules and installs the result with `install_place`, whoever arrived; `PlaceEntered` is written for the player alone, with `first` true on the player's first arrival, which is the one arrival on which a game populates a floor, and `arrived` the cell the player came to.
`MapChanged` is written when the player changes map and `Travelled` when anyone does, naming the cell it left and whom it went after.
An actor that changes map loses its `Moves` unless it is `Wander`, since a held cell or a roamed area is cells of the map it left.
The player's warp also switches the per-map indexes with the map: `Occupancy` swaps its `SpatialGrid` for the arriving map's and stashes the one it had, `Knowledge` does the same with explored tiles and the still things last seen on them, and `FlowFields` is invalidated so the next mind rebuilds.
A place too large to build whole is streamed: `PlaceRules::streamed` returns a `Streamed` layout for its map, chunks `chunk` tiles a side, `chunks` across and down, the `reach` of chunks kept loaded each way round the player's, its `slack`, and the `entry`, `ambient` and `peaceful` a whole build would carry, and `PlaceRules::build_chunk` builds one chunk from the place's seed, a pure function of the two since a chunk left long enough is built again when it comes back.
`slack` keeps the window where it is while the player stands within that many tiles of the chunk it was made round, and moves it only once the player is that far into another, so pacing along a chunk's edge loads and lets go of nothing; it is cut to a tile short of a chunk, and a save written before it was named reads it as nothing.
`Streamed::centre_following` answers the chunk the window follows and `Streamed::window_of` the window round it.
The warp installs such a place with `install_streamed` and loads the chunks round the player's landing with `WorldMap::stream`; `stream_places` keeps them round the player once a frame in `EngineSet::Stream` and again in each turn pass after the warps.
A chunk leaving the window is kept whole among the last to leave, two windows' worth, so walking back over ground just left builds nothing; one that left longer ago keeps only what was changed on it, laid back when it is built again, and `ChunkLoaded` is written for every chunk that loads, its `first` true the once it is first built, which is when a game puts on it what its tiles do not say.
The window of a streamed place is the loaded chunks, so `window_tiles`, `is_loaded` and every reader cover those alone, and an actor on a chunk not loaded is frozen as one on another map is.
`PlaceMap::bounds` is a place's whole extent, `tile` one of its tiles, and `terrain` every tile of a place built whole, `None` for a streamed one.
`export` and `import` are the save shape: every place built whole with its tiles, every streamed place with what was changed on it and which chunks were ever built, and which one is current.

## Using it

A game reaches a place by spawning a `Transition` on a cell, and where those cells are is the game's to decide; a game whose places are floors one under another describes them as a `Ladder` from `PlaceRules::ladder` instead, and the engine lays a stair up on each floor's entry and down on its exit when the floor is built, as it does Warren's stairs.

<!-- include: ../../../../examples/tutorial/src/bin/step09_panels.rs:ladder -->
```rust,no_run
    /// The floors, top first, and how their stairs look. The engine lays a
    /// stair up at each floor's start and a stair down at its far point.
    /// The last floor's far point is the game's: the way out.
    fn ladder(&self) -> Option<Ladder> {
        let stone = Rgb::new(204, 204, 219);
        let (up, down) = (StairLook::new('<', stone, "stairs up"), StairLook::new('>', stone, "stairs down"));
        Some(Ladder::new((1..=FLOORS).map(map_of), up, down).bottom(LadderEnd::Game))
    }
```

## The line

The engine decides when a place is built, which is the first time anything enters it, and that it is never built twice.
It decides that a place is kept whole once built, so leaving one freezes what is in it and returning finds it as it was; and for a streamed place, which chunks are loaded, when one is let go, and that what was changed on it comes back with it.
It decides that the map being read follows the player and nobody else, that an actor on another map is frozen and requeued a full step without acting, and that such an actor can neither act nor be seen.
It decides who follows whom through a way and where each lands; the game decides which kinds travel at all, by writing `follows_through`, `flees_through` or `travels`, both, in their wits.
The game decides what a map id means, what is built there, whether it is built whole or streamed and how, where the transitions stand and what they lead to, what an arrival costs, and everything that goes in a place on the arrival `PlaceEntered` marks as its first, or on a chunk the first time `ChunkLoaded` says it loaded.

## Where it lives

The place model is tier 1, in `atglyph-mapgen`: `MapId`, `PlaceRules`, `PlaceBuild`, `Streamed`, `Spot`, `Lock` and `Ladder` need nothing but a terrain and a chain, so a terminal game or a tool builds the same places as the framework with no Bevy, and the generator is tested without a frame.
`atglyph-bevy` is tier 2 and owns only what the running game is reading right now: which map is current, the warps, and which indexes have to be swapped when that changes, which is not a question a lower tier can answer.
