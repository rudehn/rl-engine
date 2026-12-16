# Ally aims, a tethering status, and remains that rise

Written 2026-12-15 for [Dungeon Crawler](https://github.com/rudehn/dungeon-crawler)'s undead, its "project 3".
The game's own design is its `docs/superpowers/specs/2026-12-14-monster-spells-design.md`, and its bestiary is `docs/bestiary.md`.

## Intent

Dungeon Crawler's undead need three things a game cannot honestly build on the engine's public API, and any other game would want them too.

- A necromancer's haste is aimed at an ally and must never land on the necromancer itself; today `Aim::Ally` counts the user as its own ally.
- A zombie's blow may grab: for a few turns the one it grabbed cannot step out of the zombie's reach.
- A fallen skeleton reassembles: its bones lie on the floor, the rail shows them "reassembling" with a progress bar, and after 5 turns it stands up, unless an enemy steps on the pile and scatters it.

## Decided by Nate

- `Aim::Ally` comes to mean an ally that is not the user, and a new `Aim::AllyOrSelf` takes today's meaning.
- The grab is a status: while it is held, a step that would end out of the grabber's reach is refused.
- The rise is a property of remains, counted by the engine, shown on the rail with the word and a bar.
- Idle looks and looks on melee and ranged attacks wait for a monster that needs them; they are not part of this or the looks project.
- The order: this project first, then the game's part 2 on top of it, built against a local engine checkout through a `[patch]` (the game's `AGENTS.md`); the looks project after it, alongside the game.
  Nothing is tagged until Nate says so.

## Goals

- A game can aim an ability at allies only, or at allies and the user, and the ability tactic and the targeting cursor treat each as written.
- A status can tether its holder to whoever put it on, from data, with no game code.
- Remains can rise on their own after a number of turns, can be scattered, and say so on the rail, from data, with no game code.
- Each survives a save and a continue.

## Non-goals

- A way for the held to break free early (a strength roll, an action spent struggling).
  Not asked for; the bestiary's grab lasts its 1dN turns.
- Pulling the held along when the grabber moves.
- Decay, stacking or ranking of remains in "Of note" (recorded as engine pressure in the game's spec).
- Any look; the reassembling look is the looks project's.

## Anti-goals

- A game-specific rule in the engine: nothing names a zombie, a skeleton or haste.
- A change that alters a game which writes none of the new fields, beyond the `Ally` rename that the changelog calls breaking.
- A step refused without the player being told why.

## Constraints

- The engine's existing rules (`AGENTS.md`): the gate, one changelog line per change a game sees, the tier and prelude checks, a game uses only the public API.
- Remains are the actor kept (`docs/design/remains.md`): a body has no `Actor` and takes no turns, and `revive` gives it back its twin.
- Work (`docs/design/work.md`) is an actor's own many-turn action; a body is not an actor, so a rise is not a `Work`, but it is shown the way work is.
- Randomness only from the engine's streams; time in the engine's units.

## Approaches

For the grab:

1. **A status that tethers (chosen).**
   One field on `StatusDef`, read where steps are resolved and where a mind's steps are offered.
   The status's existing `source` names the grabber, so no new link is needed.
2. **A tether component a game puts on.**
   More general (a chain, a leash on a pet), but a game would have to put it on and take it off in code, where a status already has turns, a source, a save and a display.
3. **A move-speed of nought while held.**
   Wrong: the held could not step to another cell beside the grabber, and the rail would read it as slowness.

For the rise:

1. **A rise on remains, counted by the engine (chosen).**
   A component on the body with turns done and needed, ticked once a turn by the engine's clock, which revives the body when it is done.
2. **The game counts and calls `revive`.**
   Honest but every game that wants a rise writes the same timer, the same scattering and the same rail line.
3. **The body does `Work` on itself.**
   A body has no turns to spend, so it cannot work; making remains actors again undoes the remains design.

## The design

### Ally aims

- `Aim::Ally`: an actor allied to the user, never the user.
- `Aim::AllyOrSelf`: what `Ally` was, the user counting as its own ally.
- Every reader of `Aim` follows: the relation checks in `atglyph-rules/src/ability.rs` (`wants`, `hits`, `worth_aiming_at`), the ability tactic's candidates, the targeting cursor's help and bystander rules (`atglyph-ui/src/view/target.rs`), the ability panel's words ("at an ally", "at an ally or yourself"), and `atglyph-bevy/src/ability.rs`.
- An `Ally` ability with no ally in reach is not chosen and not cast; the user is never a fallback.
- The changelog line is `**Breaking:**`, and says a game rewrites `Ally` as `AllyOrSelf` where it meant the user too.
  The engine's own examples and tests move the same way.

### A tethering status

- `StatusDef` gains `tethers: Option<u8>`, written `tethers: 1` in a status file: the reach, in Chebyshev cells, from the status's source.
  Left out, nothing changes.
- While its holder has a live instance whose source is a living actor on the same map, a step whose end is farther than the reach from that source is refused.
  A step that stays within reach is allowed, so the held can circle the grabber.
  The check is one rule, called from every resolver that moves an actor of its own will: `resolve_moves` and `resolve_swaps` (a held player cannot trade places with an ally out of reach either).
  Being moved (knocked back, blinked by another) is not refused, and ends the hold if it leaves the reach (my call).
- A refused step costs no time, as a step into a wall costs none, and is told: the narrator says "{source} holds you." for the player, and nothing for a monster.
- The instance ends early, the pass it is found so, when its source is dead, gone, on another map, or farther than the reach (blinked, knocked away), as a held status ends when its holder is not worn.
- A mind sees it: the snapshot marks the steps the tether refuses, so a held monster's tactics do not choose them (fleeing, keeping away, wandering).
- An instance put on with no source tethers nothing.
- A second tethering instance of the same status takes over the source: the newest grabber holds, as `held_by` already follows the newest holder on a refresh (my call).
  Only a status with `tethers` changes its source on a refresh.
- Saved with its source.
  Today a save keeps a status's name and turns and drops its `source`, so every status comes back from a continue with no source, which loses a tick's credit as well as a tether.
  The save keeps the source of every status, as an entity the save already maps (my call: a continue should play as the unsaved run would).
  The changelog line is `Fixed`, and a save written before reads with no source, as today.

### Remains that rise

- `LeavesRemains` gains an optional rise, `LeavesRemains::rising(turns)`, and a game's kind data can say it (the game builds the component).
- When such an actor dies, its body carries `Rising { done: u16, needed: u16 }`.
- Each turn of the engine's clock (once per 100 time, the unit a status's turn is), `done` counts one; when it reaches `needed`, the engine revives the body with its twin's most health and sends `Rose { body }`.
- An actor hostile to the body's faction on its cell at the end of a pass scatters it, however it got there (stepped, swapped, knocked or blinked onto it, fell there): `Rising` is removed, the engine sends `Scattered { body, by }`, and the body stays remains.
  My call: who stands there is checked each pass, so a hostile can never stall a rise without scattering it.
  The narrator says "You scatter the {name}." for the player.
- A body revived another way (a game's `revive`, a raise) loses its `Rising` with its remains.
- A rise whose cell is held by a friendly actor when it is due waits, counting nothing more, and rises on the first turn the cell is free.
- A rise counts only on the map the player is on, as statuses tick (my call: bones left on floor 3 are at the same count when the player comes back, and nothing is revived on a map that is not loaded).
- A rise sends `Revived` as every revival does, and `Rose` beside it, so a game's answers to `Revived` run on a rise too.
- On the rail, a rising body's "Of note" row shows the rise as work is shown, with a bar: the game names the word (`RemainsPlugin::rising_word("reassembling")`), and the bar is `needed` cells at most 5 wide, filled by `done`.

  ```
  % skeleton bones  reassembling ██░░░
  ```

- Saved with the body: `done` and `needed`.
- A mind sees a rising body as remains, as today.

## Tests

- Ally: an `Ally` heal or boon never lands on its user, with and without an ally in reach; an `AllyOrSelf` one does as `Ally` did, in every existing test moved to it; the targeting cursor offers the user for `AllyOrSelf` only; the ability panel's words.
- Tether: a held player's step or swap out of reach is refused at no time with the line told, and one within reach is taken; a second grabber takes over the hold; a held monster never tries a refused step; the status ends the pass its source dies, leaves the map, or ends up out of reach; a save and a continue keep it, with its source.
- Rise: a body rises after its turns, through the real turn loop, at its twin's most health, and sends `Rose`; a hostile on the cell scatters it however it got there, and it stays remains; a friendly one does not; it does not count while the player is on another floor; an occupied cell delays it; a save and a continue keep `done`; the rail row draws the word and bar, rendered to text.
- A game that writes none of the new fields changes by nothing (the existing suites).

## Left to the builder

- The exact names of fields and messages, in the engine's style.
- Where the snapshot marks refused steps.
- The narrator's words beyond the two lines above.
- Whether the bar's glyphs are `█░` or the rail's own.
