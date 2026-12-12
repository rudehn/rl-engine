# Spawn tables keyed by the game's word, and groups of several kinds

Closes [#4](https://github.com/rudehn/rl-engine/issues/4).

## Intent

`load_spawns` reads rows whose name field is fixed as `monster:`, each naming one kind with a group of dice.
Two games have had to copy it:

- Delve loads its item table through a copy keyed `item:`, and its monster table through a second copy that adds hordes of several kinds.
- Dungeon Crawler copies both the same way, in `src/items.rs` and `src/monsters.rs`.

The copies have already drifted.
Only Delve's item table refuses a band past the last floor.
The engine owns this loader once, so no game keeps a copy.

## Goals

- **A row's name field is the caller's word.**
  `item:`, `monster:`, `crew:` or anything else, chosen by the call, with `monster:` kept as what `load_spawns` reads.
- **A row may be a group of several kinds.**
  `group: [("goblin chief", "1"), ("goblin", "1d3")]`, written with no name field, each kind with its own dice.
  The first kind written leads the group.
- **One kind with dice is the same group of one kind.**
  `(monster: "rat", group: "1d3+1")` reads as it does today.
- **Optionally, the deepest band a table may name**, so a game's floor count is checked once, in the loader: a row whose bands reach past it is refused.
- **Every problem in a file is reported at once**, each naming its entry, as the loader does today.
  The new problems:
  - a row with both a name field and a list of kinds
  - a row with neither
  - an empty list
  - a kind in the list that resolves to nothing
  - a count that could come to nothing
  - a band past the deepest

## Non-goals

- Where a group stands on the map.
  The game's population or a prefab's role decides that, as now.
- Any word for "leader" in a behaviour sense.
  The engine says only which member is written first.
  A game may treat it as the leader, for example with `Herded`/`Led`.
- Theme words: no "monster", "horde" or "goblin" in new types or docs, beyond `load_spawns`' existing `monster:` key and the doc-test's made-up names.

## Constraints

- The rules in `AGENTS.md`:
  - tier 1, no Bevy
  - `#![deny(missing_docs)]`, with doc-tests that run
  - no `HashMap`
  - draws through `&mut impl Rng`
  - every problem reported at once
- The changelog gets a line under `Unreleased`.
  This is additive if `load_spawns` and `BandedTable` keep their signatures.
  A change to either is `**Breaking:**` and says what a game changes.
- The guide's page for content tables is brought up to the code at release, as every system page is.

## Approach

There is one sensible way, since both copies already read this exact format:

- A group type in `atglyph-rules`: a non-empty list of `(kind, dice)`, its first member the leader.
  It has a `roll(&mut impl Rng)` that gives the kinds in written order, each as many times as its dice roll, at least one, with the leader first.
- A loader for it, keyed by the caller's word, that returns a `BandedTable` of groups.
- A loader for a single kind, keyed by the caller's word, returning `BandedTable<Id<D>>` with the dice in `BandedEntry::group` as now.
  `load_spawns` becomes that loader keyed `monster:`.
  The item table of both games uses this one, keyed `item:`.
- The deepest band is an option on both loaders.

The names, the option's shape, and whether the two loaders share one parsing pass are the builder's.
Exactly one place must hold the rules a row is checked by.

## Tests

- Unit tests on made-up registries:
  - a single kind under another word
  - a group of several kinds, in written order with the leader first
  - a lone kind written with dice
  - each refusal above, all reported together
  - a band past the deepest refused, and one at it accepted
- A doc-test on each new public item.
- A content-presence check needs nothing new: the loader refuses what can never appear.
