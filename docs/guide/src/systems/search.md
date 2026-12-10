<!-- documents:
     plugins: SearchPlugin
     files: crates/atglyph-bevy/src/search.rs
            crates/atglyph-rules/src/search.rs
            crates/atglyph-bevy/src/secrets.rs
            crates/atglyph-bevy/src/props.rs
            crates/atglyph-bevy/src/world.rs
            crates/atglyph-bevy/src/seed.rs
     fingerprint: 16456126 -->

# Searching

Searching is a turn spent looking for what a place hides, and, if a game wants it, a glance round made once from every cell the player stands on.
It finds a place's secrets, the walled-over doors and hidden rooms a builder published, as Brogue's searching does, and says what it found exactly as the spotting roll does, so a game that answers one answers both.

## Turning it on

`SearchPlugin` is opt-in and needs `CorePlugin`, which it checks for when the app finishes building.
It registers the `Search` action, the `Searched` and `Spotted` messages and its own stream, `SearchRng`, and resolves searches in `ResolveSet::Act` with every other action.
`SearchPlugin::light(strength)` is the same plugin with the light search added, and adds `SearchPlugin` itself unless something already has; Brogue's light search is 30.
The engine binds no key to it: a game's own key writes the `Search`, and a game that wants a long search writes a run of them.

## The model

`Search { strength }` is an action that costs a turn, `BASE_ACTION_COST`, whether or not anything was there to find.
An actor with nothing to search by, no `Position` or no `Viewshed`, is refused as any action with nothing to act on is: free for the player, charged to anyone else.
A search rolls once for each group of the current place's secrets that has a cell the searcher sees, that is lit, and that lies within `search_radius(strength)`, a tenth of the strength in cells by Chebyshev distance.
The roll is weighed by the group's nearest such cell, at `search_chance(strength, distance, blocks)`: the strength less ten a cell of distance, two thirds of that when the cell blocks movement, as a walled door does, and a hundred at most.
So a search of 60 finds a walled door beside it one time in three and reaches six cells, and one of 160 finds that door every time and reaches sixteen.
A cell is lit as `Lighting::is_lit` says, and everywhere in a game with no `Lighting`, so a secret beside a searcher in the dark, which its sight reaches by touch, is not found by looking.
A searcher whose sight is stale, because it just stepped, has it cast afresh for the search, so a search is made from where it stands now; the cast is the search's own and the `Viewshed` is left for the frame's pass.
Only a searcher on the current map searches anything; one elsewhere still spends its turn and finds nothing.
A search finds only secrets, never a hidden prop: those are the spotting roll's alone.
Each group found is laid as the tile it really is, through `WorldMap::find_secret`, and written as its own `Spotted` with `Finding::Secret`, the same message the spotting roll writes.
Every search, the action and the light search alike, then writes one `Searched { by, found }`, `found` the number of groups it found, nought included.
`SearchRng` is searching's own stream, so a player who searches as often as they like never moves a blow or what the spotting roll would have found, and a roll with no chance draws nothing.
The light search runs at the end of each of the player's turns, in `TurnSet::React` after `ReactSet::Lend` and `ReactSet::Statuses`, from the cell the turn ended on, whatever the turn was spent on.
It is made only from a cell of a place not searched from before, and the cell is noted whether or not anything was found, so standing still searches once and walking back over ground already looked over searches nothing.
`PlaceMap::searched_from(at)` says whether a cell has been searched from; the cells are kept by the place and saved with it in `PlaceSave::searched`, and a save written before they were kept reads as none searched.
The light search is the player's alone, since a secret is wall to every mind.

## Using it

A game turns searching on with `SearchPlugin`, or `SearchPlugin::light(30)` for Brogue's glance from every new cell, binds a key that writes `Intent` of a `Search { strength: 60 }` for the player, and reads `Searched` to stop a long search the turn one finds something.

## The line

The engine decides what a search can reach, the chance arithmetic, that a search takes a turn, which cells the light search has looked from, and that what it finds is the one `Spotted` the spotting roll writes.
The game decides whether there is searching at all, the strength of each search, whether there is a light search and how strong, which key searches and whether a long search is five turns of rising strength, as Brogue's is, or one.
A long search is the game's because it is a run of ordinary actions: each is a turn the clock sees and a monster may interrupt, so the engine needs no action that holds the player for five turns.
The spotting roll in `PropsPlugin` still runs beside searching, so a game with both finds a secret by either, and a line in the log written on `Spotted` covers both.
Nothing in the engine narrates `Searched`; a game that wants to say a turn was spent looking writes that line itself.

## Where it lives

`atglyph-rules` holds `search_chance` and `search_radius` as plain arithmetic, tier 1 with no Bevy, so the odds are tested without an `App`.
`atglyph-bevy` holds the rest in `search.rs`: gathering what is in sight and lit, rolling, laying what was found, and the light search, beside `secrets.rs`, where a secret is kept by its place rather than spawned as an entity, which is why the cells searched from are kept and saved by the place too.
