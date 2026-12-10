<!-- documents:
     plugins: none
     files: crates/atglyph-mapgen/src/accrete.rs
            crates/atglyph-mapgen/src/loops.rs
            crates/atglyph-mapgen/src/survey.rs
            crates/atglyph-mapgen/src/walk.rs
            crates/atglyph-mapgen/src/chain.rs
            crates/atglyph-mapgen/src/cave.rs
            crates/atglyph-mapgen/src/winding.rs
            crates/atglyph-mapgen/src/blob.rs
            crates/atglyph-mapgen/src/basin.rs
            crates/atglyph-mapgen/src/prefab.rs
            crates/atglyph-rules/src/layout.rs
            crates/atglyph-rules/src/grow.rs
     fingerprint: 8bd0716d -->

# Layout

A layout is a place grown instead of scattered: a first piece laid down, and every later one attached to a wall of what already stands.
The place is walkable from end to end by construction, its rooms share walls, and what is drawn depends on where on the map it is going, so one place has regions that differ.
Once grown it is surveyed, and a place that falls short of what its recipe asked for is thrown away and grown again from the same seed.

## Turning it on

There is no plugin: the passes are `atglyph-mapgen`'s, tier 1 with no Bevy in it, and they run where a game runs any chain.
A game writes a layout file, loads it once with `atglyph::rules::layout::load`, and asks `atglyph::rules::grow::passes` for one recipe, handing it the floor, door, locked and sealed tiles as `LayoutTiles`, and gets back `LayoutPasses`: the map's size, an `Accrete`, an `OpenLoops` and a `Require`.
It puts `accrete` and `loops` first in its chain over a map filled with solid tile, then its own stamps, its start and its exit, then `Survey`, and `require` last.
It runs that chain with `Chain::run_retrying`, which is what turns a failed requirement into another attempt.
A game with a shape of its own builds its `Accrete` in code; a file names only the shapes the engine ships.

## The model

A `Shape` draws a `Piece` from the pass's stream: the cells of its floor, relative to its own corner, and its sites.
A site is a wall cell against the outside of the body that touches exactly one body cell, with the direction that leads out through it; a cell in a concave corner touches two and is not one.
A shape also has a name, a `Join`, and `is_room`, which says whether a prefab may be stamped in what it draws.
The engine ships `Rectangle`, `Cross`, two bars overlapped on their centers, `Passage`, a run of floor with a chance of one bend, `Winding`, a tunnel drawn as a drunkard's walk held to a heading that turns aside at `wander_pct` and opens a small bulge at `bulge_pct` each step, and `Cave`, a cellular automaton run inside a box and kept to its largest region; the two tunnels are the shapes that are not rooms.
Three more are Brogue's rooms, and are named in code alone: `Circle`, a round room whose radius is now and then drawn from a larger range and which past a radius may be cut to a ring round a pillar of rock; `Chunky`, small circles each centred on a cell already in the room; and `Blob`, a room grown by `grow_blob` under a `BlobRule`, a rectangle of its smallest size when no blob grows large enough in `BLOB_TRIES` boxes.
`grow_blob(rng, max, min, rule)` is public on its own: a box seeded at `seeded_pct`, run `rounds` times by a birth and survival count over each cell's eight neighbours, and kept to its largest region joined orthogonally, drawn again until it is at least `min` in size, and `None` after `BLOB_TRIES` boxes; `Liquids` and `Veins` grow their bodies by it too.
Rock any of them encloses offers no site.
`PrefabShape` is a drawn prefab as a shape, painted rather than carved and entered only at the entries its drawing marks, which is how a piece a place must hold is grown.
None of the shapes is in a prelude, since Bevy has a `Rectangle` of its own; a game names them from `atglyph::mapgen::accrete` where it builds a pass.
`Join` is `Door`, one cell of the door tile, `Arch`, one cell of floor, `Mouth(n)`, floor up to `n` cells wide along the wall the two pieces share, widened to either side of where they met in turn, `Locked(tag)`, the locked tile, a door only an opener carrying the tag opens, or `Sealed`, the sealed tile, shut until the game lifts it.
A `District` is a name and a weighted list of shapes.
`Accrete` scatters district seeds, as many as `districts_per_10k` gives for the map's area and never fewer than one, each drawn a district from `mix`, and a cell belongs to its nearest seed.
It lays a first piece anywhere it fits, then draws a site from the frontier, draws a shape from the district that site is in, and places the piece so one of its own sites is that same cell.
The first piece may instead be drawn from `opening`, shapes by index and weight, for one too large to find room once growth is under way, which no district need draw, laid wherever it fits or, with `opening_at: OpeningAt::Centred`, with its bounds centred on the map.
A piece fits where its body and the ring one cell round it are solid and inside the map's border, which leaves exactly one wall between any two areas.
`doors` says which of a drawn piece's sites may meet the frontier: `DoorSites::Any`, every one, or `DoorSites::OnePerSide { ray }`, at most one facing each way, chosen once for the piece among the sites whose ray of `ray` cells straight out crosses neither the piece nor a site already kept; either way, every site of a laid piece goes on the frontier.
How long growth goes on is its `budget`.
Under `GrowthBudget::Open { open_pct, patience }` growth stops when `open_pct` of the map is open, and fails when `patience` attempts in a row have fitted nothing.
Under `GrowthBudget::Attempts { attempts, most }`, as Brogue grows, each attempt draws one piece and tries it against every frontier site in an order shuffled afresh, laying it at the first fit or throwing it away, until `attempts` are spent or `most` pieces stand; no share is asked for, and the place fails only for a piece it owes and did not lay.
Only under `Attempts` may a piece come with a `Hallway`, rolled at its `chance_pct` by each attempt numbered from nought up to the attempts less `none_in_last`: a straight run, `across` or `down` cells long, leaving the piece by one of its joining sites as an arch, published as an `Area` named as the hallway says that is not a room, and joined to the place at its far end by the piece's own join; a hallway under `Open` is refused.
`reserve`, a `Reserve` of a width and a height range, holds a block of rock out of growth at the middle of the map, at least `Reserve::MARGIN` cells from each edge, so the place grows in a ring round it; its bounds are published as `Reserved`, for a later pass such as `Basin` to fill.
`Basin { name, liquid, shore, spit }`, in `Phase::Structures` after growth and before other liquids, fills the reserved block with an uneven oval of `liquid`, published as a `Lake`, rings it with a shore of `shore` and cuts ways from the shore out to the floor round it, and with `spit` runs a narrow way of `shore` ground, published as a `Spit` of its cells and its `tip`, from the shore to the middle of the liquid; it stamps its block, so later liquids and ruins keep off it, and does nothing on a build with nothing reserved.
`barriers` are segments of rock in shares of the map that growth goes round, `pieces` are shapes the place must hold, tried at every attempt once the open share passes `late_pct`, and `first`, a `FirstPiece`, is a landmark laid before anything else and grown round, published as a `Landmark` with the `Sides` it parts the place into.
Under `Open`, before it hands the place on, it turns every area that is not a room and has one way in back into what it was carved from, and takes growth up again to refill the share, so a recipe that draws mostly passages may never reach it; under `Attempts` nothing is taken back.
It emits an `Area` per piece, with its index, the names of its shape and its district, its cells, their bounds and the largest rectangle inside them, and an `Opening` per join, with its cells, its facing, its two areas and its `Join`.
It also emits a `Room` holding that inner rectangle for every area whose shape is a room, which is what the stamp passes read.
`OpenLoops` by its own rule, `order: LoopOrder::LongestFirst` and `pairs: LoopPairs::OnePerPair`, takes each pair of areas that touch across a wall and are not joined, draws one wall cell between them, and opens the one whose two sides are farthest apart on foot as a door, again and again, until the longest detour is under `min_detour` or `max` doors are open.
A door only shortens a walk, so after each it measures again only the candidates whose last measure could still be the longest; it never opens beside a way through that is already there, never between floor only a lock or a seal parts, and emits an `Opening` for each.
`LoopOrder::Shuffled`, as Brogue opens loops, tries every wall cell once in an order drawn from the pass's stream, the pair across it before the pair down, and cuts it when the walk between its sides as the place then stands is longer than `min_detour`, or there is none; `max: u32::MAX` is no most.
`LoopPairs::Any` lets the floor either side be any area's, the same area's included, as a cave that curls round is cut through its own wall, which is published as an `Opening` naming that area twice.
`Survey` runs in `Exits`, after the start and the exit, walks every passable cell, a shut door included, and never through an opening joined locked or sealed, and emits one `Surveyed`.
It reads every cell a `SecretCell` published before it names as the tile it is, so a room whose only door was hidden is surveyed as the room it is.
It holds an `AreaFacts` per area: how many openings lead into it from another area, a loop through its own wall being none of them, whether it is a `dead_end` with one, a `junction` with three or more, a `chokepoint` whose removal parts two others, and its `seclusion`, the steps from its nearest opening to the shortest route from the start to the exit, `u32::MAX` for an area a later pass walled off from it or reached only through a lock.
For the place it holds `loops`, openings less areas plus one, a loop through an area's own wall among them, `open_pct`, and `route`, the length of that shortest route, `None` where there is no exit.
An area with no cells, which a liquid laid over anything drowned whole, has no openings counted, is no dead end, chokepoint or junction, has a seclusion of `u32::MAX`, and is left out of the loops, of the areas `Require` counts by shape and of its share of dead ends.
`Require` runs in `Finish` and fails with the first bound the survey misses: the open share, the fewest areas drawn by a named shape, the fewest loops, the largest share of dead ends, the shortest route.
`Chain::run_retrying` takes a function that makes a fresh context, a seed and a number of attempts, and derives every pass's stream at the attempt's index, so `Chain::run` is attempt nought.
`LayoutDef` is the file: `ShapeDef`s, each a name, a `ShapeKind` with its ranges and a `JoinDef`, `DistrictDef`s, and `RecipeDef`s, with every name in it resolved to an index.
A recipe may name an `opening` shape, `opening: "great cavern"`, and a `reserve`, `reserve: (w: (44, 56), h: (28, 34))`, both optional, so a layout written before them loads unchanged; `grow::passes` hands such a recipe to `Accrete` under `GrowthBudget::Open`, with every site a door site, no hallway and loops by the engine's own rule, which a game wanting Brogue's growth sets in code.
`load` reports every mistake at once, by the name of the shape, district or recipe it is about: a `Winding` percent past 100, an opening of a shape there is not, and a reserve that runs backward or leaves no way round among them.

## Using it

A game's place builder is the chain laid out above, the recipe's passes at either end of it, run until an attempt meets the recipe.
It is grown from the place's own `PlaceSeed`, so building one place before another changes neither, and a game that grows no locked or sealed piece names its door for both in `LayoutTiles`.

## The line

The engine decides how a place grows: that a piece is attached and never dropped, that one wall stands between two areas, that a passage leading nowhere is taken back, which detour is cut first, and what is measured.
It decides that one seed builds one place however many attempts that took, because an attempt is only an index into each pass's stream.
The game decides everything a player would call the place: which shapes exist and how large, which districts favor which, how full the map is grown, how many loops, and the bounds a place must meet.
How full a place is grown and how many districts it has are a share and a density and never a count of cells of map, so a recipe grows a small map and a large one, and a place's size is one field.
The loops opened and the bounds required are plain counts, so a recipe moved to a much larger map wants those raised with it.
A shape's name means nothing to the engine.
There is no enumeration of what an area is: an area carries the name of the shape that drew it, and a requirement asks for areas by that name, so a hall is a rectangle a game's file called one.
A district builds nothing and no wall follows its edge; it weights a draw, and a recipe with one district is the generator with none.
The survey decides nothing either.
It is in the engine because every game that puts a thing somewhere for where that is would otherwise measure the same facts again, differently, and it is what a furnisher or a director reads to put a reward off the direct route or a guard at a chokepoint.
What goes in a room is not here: the stamp passes fill the `Room`s a grown place emits exactly as they fill the ones `Rooms` and `Bsp` do, and nothing is ever stamped in a passage.
A requirement a recipe can never meet is not found at load, since only growing a place can say; it is found by a test that builds every place over a span of seeds within the attempts a game allows.

## Where it lives

The passes are in `atglyph-mapgen`, so a place is grown, surveyed and held to its bounds in a test with no `App`, over a span of seeds and at more than one size, in seconds.
The file is in `atglyph-rules`, read straight into mapgen's own types such as `Barrier`, so a layout loads and every mistake in it is reported with no map at all.
`grow.rs` beside it turns a recipe into its passes, so a tool or a terminal game grows the same places the framework does without Bevy, and no system is added anywhere.
