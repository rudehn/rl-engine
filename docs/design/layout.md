# Layout

Status: built 2026-10-01, against `main` at `235f864`; grown on for [Undermere](https://github.com/rudehn/undermere)'s dungeon from 2026-10-08, as section 10 lists; given Brogue CE's rules as options from 2026-11-28, as section 11 lists.
The reasoning is here; `docs/OVERVIEW.md` lists what exists, and `docs/guide/src/systems/layout.md` is the reference.
The research behind it is `docs/research/gridsage-mapgen.md`, read for its concepts and not for its algorithms.

## 0. Summary

A place built by `Rooms` is rectangles scattered in rock and joined by whichever corridor reached the last one.
It reads as a dungeon, it is the same everywhere, and nothing about it can be asked a question: no pass knows which room is a dead end, which door is the only way through, or which corner is far from the way out.

This subsystem builds a place by accretion instead.
A first piece is laid down, and every later piece is attached to a wall of what already stands, with an opening between, so the place is connected by construction and its rooms share walls the way a built thing's do.
Which shapes are drawn depends on where on the map the piece is going, so a place has regions that differ, and after growth the longest detours are cut through so there is more than one way round.

Then the place is surveyed, and the survey is published: every area, every door, and for each what a later pass needs to decide what belongs there.
A place that fails what its recipe requires is thrown away and built again from the next attempt of the same seed.

It was the first of four pieces of work, and the other three key on what it publishes: a furnisher that fills an area to its size, a director that decides what a run holds and where, and tells that show a thing before it is reached.
The furnisher and the director are built, as the dressing and the pool of section 10; the tells are not.

## 1. What it is for

Six things make a generated place worth exploring, and each section below serves one or more of them.

1. The player learns rules, never layouts: a grammar that can be reasoned about, with an instance that cannot be guessed.
2. A place is decisions and not an area to cover, so it may hold more than a visit sees.
3. Geography has a gradient: what is off the direct route is worth more, there is more than one way round, and a dead end pays.
4. Places have identity and contrast, in the scale of a room and in the scale of a region.
5. Rarity comes in layers over a quiet baseline.
6. Anticipation beats surprise.

This piece of work delivers the structure for the first four: unpredictable growth, loops, contrast between regions, and the survey that lets later work put the right thing in the right place.
The fifth and sixth are the director's and the tells'.

A layout plan that carves the circulation first and subdivides what is left was considered and refused: it is one plan, and a player has learned it by the second place.

## 2. Growth

### 2.1 Shapes

A `Shape` draws one `Piece` from a stream: the floor cells of its body, relative to its own corner, and its sites.
A site is a wall cell just outside the body, with the direction that leads out of the body through it, where the piece may be joined to another.
A shape also says how it is joined: by a door, by an open arch one cell wide, or by a mouth as wide as the piece allows.

`Shape` is a trait, so a game draws a piece the engine never thought of.
The engine ships three:

- a rectangle, between a smallest and a largest side;
- a cross, two rectangles overlapped on their centers;
- a passage, a width, a length and a chance of one bend.

A hall is not a fourth: it is a rectangle drawn from a larger range and joined by a mouth, which a game's file says in one row.
A shape also says whether what it draws is a room, somewhere a piece may be stamped; a passage is not.

A prefab as a shape, attached by a door drawn in the piece, is the director's and is not built here.
The trait is the seam it will use.

A shape has a name, interned as the game's other names are.
An area remembers the name of the shape that drew it, and nothing in the engine reads a meaning into that name: "hall" is a string in a game's file.
There is no enum of area kinds, for the reason there is none of content.

### 2.2 The loop

`Accrete` is a pass in `Phase::Structures`.
It runs over a map filled with solid tile and keeps a one-cell border solid.

1. Draw a piece from the district at a random point of the map and lay it there, as the first area.
2. Draw a site from the frontier: the sites of every area laid so far that still face solid tile.
3. Draw a shape from the district the site is in, and a piece from the shape.
4. For each of the new piece's sites that faces the opposite way, in a drawn order, place the piece so the two sites are the same cell, which is the wall between them.
   It fits when every cell of its body, and the ring one cell round it, is solid and inside the border, the joining cell excepted.
5. When it fits, carve the body, open the joining cell as the shape says, and record the area and the opening.
   When no site fits, the attempt is spent.
6. Stop when the share of the map that is open reaches the recipe's target, or when a run of consecutive attempts as long as the recipe allows has all been spent.

7. Turn every passage with one way in back into what it was carved from, with the opening into it, and take growth up again from step 2 to refill the share, for a few rounds at most; the last round's trim stands, and a place then short of its share fails.

Every area is joined to one that was already joined, so every open cell can be walked to from every other, before any check is made.
The ring in step 4 is what keeps one wall between two areas and never none.

Step 7 was not in the first design.
The first decks printed had service passages ending at walls all over them, and a passage is the one area nothing is ever put in, so a dead end that is a passage can never pay; a dead end that is a room can.
Trimming before the place is handed on, and not as a later pass, is what keeps an area's index its place in the list for everything that reads it.
A game that wants a blind corridor draws it as a shape that is a room.

How full the place is grown and how many districts it has are a share and a density, never a count of cells of map.
The same recipe therefore builds a small place and a large one, and the tests in section 7 build both.

### 2.3 Districts

Before growth, district seeds are scattered: as many as the recipe's density per ten thousand cells gives, at least one, each drawn a district from the recipe's weighted list.
A cell is in the district of its nearest seed, by squared distance, ties to the earlier seed.

A district is a name and a weighted list of shapes.
It biases a draw and builds nothing: no wall follows a district's edge, and a piece drawn in one district may reach into the next.
So a region of wide halls gives way to a knot of narrow passages without a seam, and a recipe with one district is the generator with none.

Districts are kept, at a size where each holds perhaps ten areas, because the cost is a nearest-seed lookup and the alternative is a place whose mix is the same in every corner, which shows most as a place grows.
An area records its district, so the furnisher can theme a region and the director can keep an encounter to the kind of region it belongs in.

### 2.4 Loops

Accretion alone builds a tree: one way to anywhere.
`OpenLoops` is its own pass, straight after `Accrete`, with its own stream.
After growth, every wall cell with open floor on two opposite sides, belonging to two different areas, is a candidate.
Its detour is the walking distance between those two floor cells as the place stands.
The candidate with the longest detour is opened, as a door, while that detour is at least the recipe's threshold; distances are measured again after each, since one opening shortens others.
The recipe also caps how many are opened, and no pair of areas gains two.
The threshold, the cap and the bounds a recipe requires are plain counts and not shares, so a recipe moved to a much larger map wants them raised with it.
A door only shortens a walk, so a detour measured before the last door is a ceiling on what it is now, and only the candidates whose ceiling could still be the longest are measured again; measuring every one after every door took seconds on a map of four hundred cells a side.

Longest first is what makes a loop worth having: an opening that saves three steps is a second door, and one that saves sixty is another way round.

## 3. What growth publishes

- `Area`, one per piece: an index, the shape's name, the district's name, its cells, their bounds, and the largest rectangle that fits inside it.
- `Opening`, one per join and per loop: its cell, its facing, the two areas it joins, and how it was joined.
- `Room`, the existing output, one per area whose shape draws rooms, holding the area's largest inner rectangle.

`Room` is what `StampPrefab`, `StampOneOf` and `StampEachRoom` already read, so every existing stamp works on an accreted place unchanged, and a passage, which emits none, is never furnished or chosen for a vault.
`Doors` is not used with `Accrete`, which opens its own.

## 4. The survey

`Survey` is a pass in `Phase::Exits`, run after the start and the exit are known.
It reads the areas, the openings and the terrain, and emits one `Surveyed`.

For each area:

- how many openings it has;
- whether it is a dead end, which is one opening;
- whether it is a chokepoint, which is an area whose removal leaves two others with no way between them;
- its seclusion: the walking distance from its nearest opening to the nearest cell of the shortest route from the start to the exit.

For the place:

- the junctions: areas with three or more openings;
- the number of independent loops in the graph of areas and openings, which is openings less areas plus one;
- the share of the map that is open;
- the walking distance from the start to the exit.

Seclusion is the one a reward keys on: what is far from the direct route is what a player chose to go and find.
A place with no exit has no route, and its seclusion is the distance from the start.

The survey decides nothing.
It is in the engine because every game that places anything by where it is would otherwise measure the same things again, differently.

## 5. Requirements and retry

`Require` is a pass in `Phase::Finish` holding the bounds a recipe states:

- the open share, at least and at most;
- the fewest areas drawn by a named shape, for as many names as the recipe lists;
- the fewest loops;
- the largest share of areas that may be dead ends;
- the shortest walking distance from the start to the exit.

It fails with the first bound the survey does not meet, naming the bound and both numbers.

A loose generator is only safe if what it gets wrong is thrown away, and the module docs of `atglyph-mapgen` already say a caller retries a failed chain with a different index.
Nothing does: `Chain::run` draws every pass's stream at index nought, and every game propagates the error.
So `Chain::run_retrying(make, seed, attempts)` is added: it builds a fresh context with `make`, runs the chain with every pass's stream derived at the attempt's index, and returns the first that succeeds, or the last error once the attempts are spent.
The same seed therefore builds the same place however many attempts it took, and `Chain::run` is attempt nought.

## 6. The recipe file

A recipe is data, and its file is the engine's, as a prefab's is.
`atglyph-rules` owns the file and what is wrong with it, reading its barriers straight into `atglyph_mapgen::Barrier` and refusing one by the pass's own `Barrier::may_cut`, and `atglyph_rules::grow::passes` turns a loaded recipe into the passes, the way `PrefabLibrary::piece` turns a loaded prefab into an `atglyph_mapgen::Prefab`.
So a recipe loads, every mistake in it is reported by name, and a place is grown from it, with no `App`: a tool or a terminal game grows the places the framework does.

A layout file holds the shapes, the districts and the recipes:

- a shape: a name, and one of the three the engine ships with its ranges and how it is joined;
- a district: a name and `(shape, weight)` rows;
- a recipe: a name, a width and a height, the target open share, the run of failed attempts allowed, the district density, `(district, weight)` rows, the loop threshold and cap, and its requirements.

Checked at load: no name is used twice, every name resolves, every list has a weight more than nought, every range starts at one or more and has its smallest no larger than its largest, a cross's bars are thinner than they are long, a mouth has a width, every share is within a hundred, patience is more than nought, the requirements' shape names are shapes some district of the recipe can draw, and the recipe's size holds some shape it draws and every shape it requires, a rectangle the way up it is drawn, no weights overflow, no size, range or density is past any map, and no more loops are required than may be opened.
Whether a recipe's requirements can be met at all is not checked at load, since only growing a place can say; a game's test over a span of seeds is what finds a recipe that asks too much.
The file carries the top-of-file comment listing every field and every option.

A game with a `Shape` of its own builds its `Accrete` in code; naming one from a file waits for a game that has one.

## 7. [Foundry](https://github.com/rudehn/foundry)

`assets/layout.ron` holds [Foundry](https://github.com/rudehn/foundry)'s five shapes, three districts and two recipes.
The districts are halls, cells and service passages, and each recipe weights all three: `assembly`, which favors halls, for decks one to three, and `warren`, tighter and with more loops required, for the seven below.
Each deck names its recipe, so a deck's size is data and the `70, 40` that was in `decks.rs` is gone.

A deck starts at 84 by 48, about 1.4 times the area it has now.
Accretion wastes no rock between rooms, so that holds noticeably more than the scatter does, and it stays small while there is little to put in it.
The map view already follows the player and clamps to the map, so a deck larger than the screen needs nothing new.

The deck's chain swaps `Rooms` and `Doors` for `Accrete` and `OpenLoops`, and adds `Survey` after `FarthestExit` and `Require` last.
The armory, the store, the guard post, the reactor, the core and the furnishing stay as they are, stamped into the rooms accretion emits, until the furnisher and the director replace them.
Its place builder runs the chain retrying, forty attempts at most, and its `--deck N --seed S` prints a deck as rows of glyphs, which is how the recipes were read before they were called done.
One test that ran a script on a fixed seed moved to another seed, and the fingerprint tripwire was re-baselined on a seed whose deck still brings a droid into sight.

## 8. Testing

In `atglyph-mapgen`, with no `App`, over a range of seeds and at two sizes, 84 by 48 and 160 by 90:

- every open cell of an accreted place can be walked to from every other;
- no opening has rock on either side of the way through it;
- two areas never share a cell, and there is a wall between any two that are not joined;
- the open share reaches the target or the place fails, never neither;
- a recipe with one district and a recipe with three both build;
- opening loops never lengthens a walk, and with a threshold the place has at least one loop;
- the same seed builds the same place twice, and builds it the same after a pass is added to the chain;
- `run_retrying` returns the place attempt nought builds when attempt nought succeeds, and a failing first attempt followed by a passing second is the second's place on every run.

For the survey, on small maps drawn by hand: a dead end, a chokepoint, a junction of three openings, the loop count and the seclusion of a room off the route are each what the drawing says.

In `atglyph-rules`: the recipe file loads, and each mistake section 6 lists is refused by name.

In [Foundry](https://github.com/rudehn/foundry): every deck builds within the retry bound on every seed of the range and meets its requirements, and every deck test that was there before passes unchanged.

In `atglyph-mapgen` again, since the trim: no passage of a grown place is left with one way in, and areas are numbered in the order they are emitted.

A layout that meets every bound can still read badly, so sample decks are printed as text across seeds and looked at before the recipes are called done.

## 9. What is not here

- States and rare events: the director's, still to come.
- Larger decks: a number in a file, raised when there is content to fill them.

## 10. What grew since

[Undermere](https://github.com/rudehn/undermere)'s dungeon, from 2026-10-08, asked for more than rectangles and doors, and each addition is a pass or a field a chain that does not ask for it never sees, so no earlier place moved.
The module docs of `atglyph-mapgen` and `atglyph-rules` are the reference; the reasons are here.

- **A cave is a shape.** `Cave` draws a piece by the cellular automaton inside a box and keeps its largest region, so `Accrete` lays, joins and surveys it as it does a rectangle, and a place mixes caves and halls with no second generator.
- **Barriers.** Rock across a share of the map that growth goes round, laid at a chance and shifted as a whole, so a floor has a wall to walk round without a hand-drawn piece; a barrier some shift could lay from one edge to the other is refused at load, since it would part the place.
- **A drawn piece as an area.** A `PrefabShape` is a prefab grown as an area of its own, painted rather than carved and entered only at the entries its file draws, so a vault keeps its shape; joined `Locked` to a tag or `Sealed`, it grows nothing past its spare entries, so a lock keeps the piece alone, and the survey, the loops and the exit never walk through it.
- **A landmark.** A `FirstPiece` is laid before anything grows and the place grows out from it, so what a floor is remembered by stands where its entry says rather than wherever growth left room, and the way in and the way down may keep to opposite `Sides` of it.
- **Lakes and bridges.** By default a lake is a pond that never parts the floor; with `cut` one may, since ponds alone never make an island, and `Bridges` joins every part again by a straight crossing or fails the place for `run_retrying`.
- **Secrets.** `HideOpenings` walls over a dead end's only door or a loop's shortcut and publishes the cell as a `SecretCell`, never one the way down needs, so a hidden room is always optional; a secret is a record on its place's map rather than an entity, since a wall nobody has found is the map's, not a thing standing on it.
- **The pool, which is the director.** A run's pieces are drawn once, at its start, from one pool file, by floor, tag, weight, limits per place and per run, a group and a budget per kind, so no limit is passed whichever floor is built first and a floor grown again after a failed attempt is another layout holding the same pieces; `StampPicks` lays each in the area it prefers, from what the survey published.
- **The dressing, which is the furnisher.** A dressing is a legend and rules for where each glyph goes, along walls, in corners, in rows or scattered, rather than rows of a fixed piece, so one dressing fills a closet, a hall and a cave; `Dress` works on an area's own cells, never beside an opening, and takes back anything that would cut an area in two or shut a slot in.
- **Walking through a shut door.** The survey, the loops and the farthest exit walk every cell the registry marks passable, a shut door included, and never through a lock, where they had read `walkable` and so stopped at the first closed door.
- **Tier 1 throughout.** Reading the files and turning them into passes is `atglyph_rules::grow`, over `atglyph-mapgen`'s own types, so a place is grown from its files with no `App` and no copy of a mapgen type to keep in step.

## 11. Brogue's rules

From 2026-11-28 the engine builds a place by the rules [Brogue CE](https://github.com/tmewett/BrogueCE) builds its levels by, for Delve and a sister project, brogue-clone, as options on the passes of sections 2 to 5 and as new passes beside them.
The design it carries out is brogue-clone's "Dungeon layout, built the way Brogue CE builds it" (`docs/superpowers/specs/2026-11-27-dungeon-layout-design.md` there), whose items E1 to E14 are what this section lists; Delve's own design added a search, a flare and a door that shuts by itself, which close the section.
The module docs of `atglyph-mapgen` are the reference, and each option names Brogue as where its rule came from.

### 11.1 Why options, and not a second generator

Two other ways were weighed and refused.

- **A Brogue generator beside `Accrete`**, following Brogue's steps and nothing else, would be the most faithful.
  It was refused because it would be a second copy of growth to keep, and it would publish none of the areas and openings that the survey, the secrets, the dressing and the pool's picks read, so every pass after growth would need writing again for it.
- **Brogue's shapes added alone**, with growth as it was, would be the least work.
  It was refused because a place would still fill to an open share, join a piece by any site along its wall, and cut its loops longest first, one per pair of areas, and would look near Brogue but not like it.

So `Accrete` stays the one generator, Brogue's rules become choices on it and on the passes after it, and the steps Brogue has that the engine had not become passes of their own.
Every option's default is how the engine built before, so [Foundry](https://github.com/rudehn/foundry), [Undermere](https://github.com/rudehn/undermere) and every place a game already builds is the same place, and a game asks for each rule by name.
Each new pass is a pass a chain that does not name it never runs, with its own stream keyed by its name.
The layout file of section 6 reads none of the options yet, so a game that wants them builds those passes in code; naming them from a file waits for a game that asks.

### 11.2 Growth

- **A seed every place shares.** `PlaceSeed::shared()` is the same in every place of a run and different in every run, for what two places must agree on, such as where the stairs of neighbouring floors meet; a place's own streams are unchanged, and it reaches no other stream of the run.
- **A budget of attempts.** `GrowthBudget::Attempts` grows for a number of attempts, each drawing one piece and trying it against every frontier site in an order shuffled afresh, until the attempts are spent or the most pieces stand; `GrowthBudget::Open` is the open share of section 2.2.
  An attempts budget asks for no share and trims nothing, since Brogue keeps every room it lays.
- **The opening piece.** The first piece is drawn from weighted shapes and laid anywhere it fits or centred on the map, as Brogue lays its first room about the middle.
- **One door a side.** `DoorSites::OnePerSide` keeps, once for each drawn piece, the sites whose ray of a given length straight out crosses neither the piece nor a site already kept, and draws one of those facing each way, so a room is joined by a door Brogue would have drawn; every site of a laid piece still goes on the frontier, so later pieces may meet it anywhere along its wall.
- **Hallways.** A `Hallway` is rolled at a chance on each attempt but the last few, leaves the piece straight out from one of its joining sites by an arch, and joins the pair to the place only at its far end, so a room may be reached down a corridor; the hallway is an area of its own that is not a room, so nothing is ever stamped in it.
- **New shapes.** `Circle` is a round room, now and then of a larger radius and past a radius sometimes a ring round a pillar of rock; `Chunky` is small circles each centred on a cell already in the room; `Blob` is a room grown by a cellular automaton, by the one `grow_blob` that `Liquids` and `Veins` also grow their bodies by, so the engine has one blob routine.

### 11.3 Loops

`LoopOrder::Shuffled` walks every wall cell once, in an order drawn from the pass's stream, and opens it when the walk between its two sides is then longer than the threshold; `LoopPairs::Any` lets the floor either side be any area's, the same area's included.
Brogue opens loops this way, and so a place has more and shorter ones than longest first gives; `LoopOrder::LongestFirst` and `LoopPairs::OnePerPair` are section 2.4's.

### 11.4 The passes that finish a place

These are Brogue's clean-up of a level, which the engine did not have, so each is a new pass in `atglyph_mapgen::finish` rather than a change to one that was there.

- **`ExposeWalls`** faces rock with wall where something beside it lets sight or a walker through, and turns wall with nothing so beside it back into rock, by four neighbours or eight; Brogue runs it after carving and again at the very end, so the phase is a field and the pass may run twice.
- **`OpenDiagonals`** opens every corner where two passable cells touch only diagonally, giving one of the two cells between them the ground beside it where both stop a diagonal move, so no walker is shown a way the corner rule refuses; a liquid's corner does not stop one, so a lake is never paved, and a cell a stamp drew is left.
- **`MergeLiquids`** turns a solid cell, or another liquid's, that stands between two cells of one liquid, across or down, into that liquid, so a body has no wall one cell thick inside it and two bodies of one kind that touch become one; it never changes a hidden cell.
- **`FinishDoors`** opens a door that is open both across and down, or shut in on three of its four sides and so guarding nothing, keeps the rest at a share and opens the others, and hides some of those kept as secret doors published as `SecretCell`s.
  It makes no promise that a secret door is not the only way on, which is faithful to Brogue, where searching is how a stuck player finds it; `HideOpenings` remains for a game that wants that promise.

### 11.5 Liquids and bridges

- **`LiquidsOver::Anything`** lets a body lie over rock and openings alike, kept only while the dry ways stay in as many parts as before, each keeping a cell, as Brogue lays its lakes across whatever is there; `LiquidsOver::Floor` is the liquids of section 10.
  Its blob is laid whole, as `designLakes` copies every cell of its blob: one wholly in rock is laid and spends its canvas, and no part of it is trimmed for lying away from the floor.
  Nothing else is asked of the areas, so a body may drown a room whole, as Brogue's `designLakes` refuses a lake only when it leaves dry floor cut off.
  The drowned `Area` stays published at its index with no cells, since the survey names areas by index, and its `Room` is dropped, which renumbers the rooms after it.
  Every opening into it is published no more, though its door may stand dry, and `Survey` and `Require` count only the areas with cells, so a drowned room is neither a dead end nor a shape a recipe asked for.
  That dry door is then no opening a bridge is kept from landing on, nor one a pass that keeps off openings keeps clear, and `FinishDoors` turns it to floor as a door guarding nothing.
  What lies behind a lock is still read off the area graph as it was grown: every opening a liquid stops publishing is kept aside for it, since otherwise a drowned first area, where growth began, would leave every other area reached from nowhere and so behind a lock, and the stairs, the bridges and every pass after that keeps off what lies behind one would keep off the whole floor.
  Deciding it over the ground instead, from the first area's cells, was refused for the same reason: a drowned first area has none, and no other area is known to lie on the free side of every lock.
  As in Brogue, a pocket of liquid may lie in rock with no floor beside it, and a blob may eat a room's wall without touching its floor.
  Keeping every area some floor was weighed and refused: on Delve's floors it sank about one lake canvas in ten that Brogue lands, and left the liquid share short of Brogue's.
- **`edge_opens_doors`** lets a body's edge lie on a door it reaches, the door taking the edge tile and its opening becoming an arch.
- **`BridgeWorth::Ratio`** judges a crossing by how long the walk round is against its own span, a ratio drawn per round across and down, banks tried in an order drawn afresh, the walk counted in moves eight ways that slip past a liquid's corner and never a wall's, as Brogue counts it and the engine's movers move; `BridgeFlanks::LiquidOrSolid` lets a wall stand beside a bridge in place of the liquid; `shortest` is the fewest cells a bridge spans.
  `BridgeWorth::Detour` and `BridgeFlanks::Liquid` are the bridges laid before.

### 11.6 Stairs

`WallStairs` sets the way in and the way out into walls, each in the qualifying cell nearest a target, by rings of growing distance, with a fallback onto open floor and a failure for `Chain::run_retrying` when there is neither, and publishes the cell a traveller arrives on in front of each as a `StairLanding`, which the place keeps and saves.
It is a pass of its own because no exit pass before it put a stair in a wall, and a place built by `FarthestExit` is unchanged.
With the shared seed of 11.2 a game draws each target once for both floors a stair joins, so the way down from one floor and the way up from the next are drawn to the same point.

### 11.7 Where it parts from Brogue

The rules are Brogue's, written for the engine and not translated from its source, and where Brogue's letter would break an engine rule, or say something only Brogue's map could want, the engine says it its own way.

- **Draws are bounded.** Brogue draws a blob until it is large enough, without end; `Blob` gives up after `BLOB_TRIES` boxes and lays a rectangle, and a liquid draws its body at most eight times a canvas, since no pass of the engine may loop for ever.
- **A chunky room's box is a field.** Brogue holds its chunky rooms inside its own 79 by 29 map; `Chunky::within` is the place's size, since Delve's map is 80 by 50 and another game's is its own.
- **The most pieces counts the first.** Brogue's 35 attempts and 35 rooms are `attempts: 35, most: 36`, since the engine's count includes the opening piece and Brogue's does not.
- **A shuffled loop never goes round a lock.** Under `Shuffled` the walk is measured with every lock and seal shut, so a loop never gives a way round what a key keeps, as the engine's lock rule asks; Brogue lays its locked vaults after its loops, so has none to keep.
- **A lake keeps off what Brogue lays after it.** Brogue designs its lakes before its machines, so nothing is there to keep off; under `LiquidsOver::Anything` a blob is bent round a stamp and the ring round it, a piece painted from a prefab and the wall round it, what lies behind a lock or a seal and every cell round one, and a blob left with no cell by that is tried elsewhere, as there is nothing to lay.
- **A lake is held to every region, not one flood.** Brogue floods from one dry cell and refuses a lake that leaves any dry cell unreached; the engine reads the dry ways with every lock and seal shut, so a place may be in several regions, and asks that they stay as many, each keeping a cell. So on a place with floor behind a lock a lake that drowns a whole region of its own is refused, as `Lakes` refuses one, and Brogue's single flood, which would refuse every lake there, is never run.
- **A lake may reach one cell nearer the far edges.** Brogue places a blob's box so that it reaches no nearer the right and bottom edges than their third column and row; the engine lets it reach the second, as it reaches the second from the left and the top.
- **A drowned room's door stays a door until the doors are finished.** Brogue has no openings to publish; the engine stops publishing one into a room a body drowned whole, so its dry door is no landing a bridge is kept off, and `FinishDoors` turns it to floor as Brogue's `finishDoors` turns a door guarding nothing.
- **A door under a body takes the edge tile.** Brogue lays shallows over the floor a door becomes; on the engine's one layer of ground the door simply becomes the edge tile, and a door beside a lock or a seal never does.
- **A bridge's ratio is drawn evenly.** The ratio is drawn evenly over its range, where Brogue draws one of eleven values, and Brogue's skipping of the map's edge rows and columns is left out.
- **Stairs keep off stamped pieces and locks.** A stair never stands beside a cell of a `Stamped` piece, a painted one, a hidden cell, or anything behind a lock or a seal, as Brogue keeps its stairs off its machines, since otherwise a traveller could arrive inside a vault past its lock.
- **The survey reads every published secret as found.** `FinishDoors` hides doors before `Survey` runs, and a game stocks a place from what the survey says, so a room behind a secret door is surveyed as reached, as `HideOpenings` already promised; Brogue has no survey.
- **A drawn door is left as drawn.** `FinishDoors` skips a door inside a `Stamped` piece's bounds, as Brogue skips the doors of its machines, and a lock or a seal a game lays as its door tile, since Brogue's locks stand in the machines it skips.

### 11.8 Beside the layout

Three things came with this work that are not part of building a place, and each is opt-in elsewhere in the engine.

- **A search of a strength.** `SearchPlugin` adds `Search { strength }`, which finds a group of secrets the searcher sees, lit and in reach, at a chance falling with distance, and with `SearchPlugin::light` a light search at the end of each of the player's turns from a cell not searched from before, kept by the place and saved with it.
  Brogue casts the light search from the vision before the move; the engine casts it from the cell the turn ended on, a step's difference that has it read the sight the player now has.
- **A flare.** `Flare` brightens the drawn map round a cell for a moment, as Brogue flares a secret door found; it never enters `Lighting`, so no rule sees by it.
- **A door that shuts by itself.** A tile with `shuts` closes once a pass when nothing stands or lies in it and something did at the end of the pass before.
  Brogue shuts an open door whenever its cell is empty, but the engine's opener opens from beside the door and steps in on its next turn, so Brogue's rule would shut the door before anyone could pass; shutting once the last thing leaves keeps Brogue's look, a door left open by nobody stays open, and a mind still walks through.
