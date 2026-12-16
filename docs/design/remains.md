# Remains

Status: built 2026-09-21, against `main` at `43660f9`; revival (§9) designed 2026-09-23 and built 2026-09-29; rising (§10) designed 2026-12-15 and built 2026-12-16.
The reasoning is here; `docs/OVERVIEW.md` lists what exists.

## 0. Summary

A death used to be final in the most literal sense: `process_deaths` took the actor out of the world and `bury_the_dead` despawned it at the end of the frame.
A game that wanted a body on the floor had to spawn one, and every game that wanted one would have spawned it differently.
[Foundry](https://github.com/rudehn/foundry) wants four things from a body at once: a repair drone rebuilding a droid wreck, a salvager stripping it, a scrap crab carrying it off, and the commando searching it.
None of those four are the engine's business, and all four need the same thing underneath: something left where the actor fell, that minds can see and walk to, and that survives a save.

This is that thing, and no more than that thing.

## 1. The remains are the actor, kept

The obvious build is to spawn a corpse: a fresh entity at the death position, carrying what the engine copied off the dead actor.
That build forces the engine to decide what "what died" means.
A name? A glyph? Its drop table? Its side? Every answer is a guess about a game the engine has not seen, and every guess is a field that some game will find wrong.

So nothing is spawned and nothing is copied.
The remains are the dead entity itself, kept past the frame it died in.
Whatever the game put on that actor when it spawned it is still there, on the same entity, under the same save kind the game already registered.
A game reads what died by reading its own components, which it wrote and understands.

What the engine takes off is only what the engine put on, and only what means "this is alive and acting", named once as `WasLiving`:

- `Actor` and the turn queue, so a body is never dealt a turn.
- `Blocks`, so a body never holds a doorway shut.
- `Health`, so a body is not a defender: left with health at zero it would still answer the damage pass's query and could be killed a second time.
- `Mind`, `Perception` and `Viewshed`, so a body never thinks and nothing recasts sight for it.
- `Dead`, which is what keeps `bury_the_dead` from despawning it.

The cost is real and worth stating: a game that queries its own monsters by a component it added now also matches its bodies, and those queries need `Without<Remains>`.
Queries on `Actor` or `Mind`, which is most of them, are unaffected.
That cost buys the engine never guessing at content, which is the trade this repo makes everywhere else too.

## 2. Opt-in twice

`RemainsPlugin` is opt-in, as every subsystem is.
Within it, each actor is opt-in too, through `LeavesRemains` on the spawn.

Two levels rather than one because "does anything stay behind" is not a property of a game, it is a property of a kind of thing in a game.
A factory leaves wrecks behind its droids and nothing behind the vermin that get vaporised; a dungeon leaves bodies behind its orcs and nothing behind its summoned shades.
A game that wants bodies from everything puts the marker on every spawn, which is one line in the spawn it already writes.

Whether the plugin is added decides whether the system runs, and a marker on an actor in a game without the plugin does nothing at all, which is the rule the repo already holds everywhere.

## 3. What the engine refuses to know

There is no name, no glyph, no rot timer, no loot table, and no answer to whether remains can be searched, stripped, rebuilt, eaten or raised.
`Remains` carries two fields: what the clock read when it died, and who got the credit.
Both are things the engine already knew at the moment of death and neither is a claim about a world.

The engine also never removes remains of its own accord: a body is revived (§9) only when a game asks for it, and stands up by itself (§10) only when its kind asked for that.
How long the dead linger is a rule about a world, so a game that wants a body to fade despawns it on a clock of its own.
An engine-side decay timer would be a default every game would either accept without meaning to or have to switch off.

## 4. What a mind is told

`Snapshot::remains` is a `Vec<RemainsView>`, filled in `PerceiveSet::Annotate` by the plugin's own contributor, and sorted nearest first with the rest of the snapshot.
A view holds the entity, where it lies, and one thing more: whose it was.

The side is there because sides are the engine's own: it registered them, it holds the hostility matrix, and a mind asking "is that one of mine" is asking a question the engine can answer without learning a word of the game's vocabulary.
It is enough for the two tactics a body invites: a repair drone seeking its own side's wrecks, and a scavenger seeking anyone's.

Anything finer, a droid wreck against a rat's carcass, is the game's, and travels as a `Sense` the game pushes, exactly as the heist's relightable lamps do.

No wits are asked for.
Seeing a body takes no capability, and what a mind may do about one is its game's business rather than a capability the engine has a word for.

## 5. No tactic, yet

Walking to remains is `step_toward`, which exists.
What an actor does on arrival is always the game's, so there is nothing left for an engine tactic to own.
If a second game writes the same walk-and-act shape, that is the signal to lift it, which is the same rule `Facet` follows for panel fields.

## 6. Saving

A game writes down what a thing *is*, never that it is dead: that is the whole point of `Saveable`.
So the fact that this one is lying on the floor is the engine's to keep, as `EntityState` keeps position, health, bags and statuses.

`EntityState::remains` holds the clock reading and the killer's `SaveId`.
On restore the game's own `restore` spawns a living thing again, from its own record, and the engine then lays it back down exactly as the death did: `WasLiving` off, `Remains` on.
The killer comes back only if it was saved too, since credit for a blow is not worth keeping an entity alive for.

The field defaults, so a save written before this exists still loads.

## 7. Tests

- The opt-in, as one property: the marker decides, and a death without it is buried exactly as it always was.
- A body holds no turn, blocks nothing, and cannot be struck again.
- The game's own components come through untouched, which is the claim §1 rests on.
- Two deaths on one cell leave two bodies; the engine merges nothing.
- The player's death is left to the game, marked or not, since a run ends on it.
- A mind is told the remains it can see and no more.
- A body saved is a body continued, without the game's record of its kinds learning the word.

## 8. What is not here

- **Burning.** Remains burn if the game marked them `Flammable`, through the fire rules that already exist. The engine adds no flammability of its own, because whether a body burns is a fact about bodies in that world.
- **Remains of the player.** The player is left whole for the game, which may still want to draw it, read its health or say something about it on the screen the run ends on.
- **Bones files, or anything across runs.** Out of scope: nothing here outlives a save.

## 9. Revival

Status: designed 2026-09-23 with `docs/design/work.md`, built 2026-09-29.

[Foundry](https://github.com/rudehn/foundry)'s repair drone rebuilds a droid wreck into a droid, so remains must be able to stand up again.
The engine laid the body down, so standing it back up is the engine's too; a game that respawned a fresh droid in its place would lose what made it that droid, its bag, its statuses and every component the game put on it, and each game would lose a different part of it.

### 9.1 A copy of the living actor, taken at the moment of death

Revival is not built from a list of what death takes off.
A list goes stale the day someone adds to what death removes, and it cannot see what a game's own system removes when one of its actors dies.

Instead, the moment an actor that `LeavesRemains` dies, the engine copies the whole entity into a twin that is `Disabled`, which Bevy's default query filters skip, so no system and no panel ever sees it.
The copy is taken by a `RemainsPlugin` system in `ResolveSet::Damage` straight after `apply_damage`, which is where `DeathEvent` is written.
That is before `TurnSet::React`, where a game answers a death, and before `CleanupSet::Remove`, where the engine takes the actor out of the world, so the twin is the actor as it was when it died, whoever removes what afterwards.

Bevy copies a component only if it is `Clone`, and silently skips one that is not.
So the engine compares the twin's components with the living actor's as it copies, and reports any it could not copy by name, saying what to do: "`Patrol` cannot come back to life: derive `Clone`".
That is loud at runtime in every game, whether or not the game has a test that would notice.

Laying a body down again on load goes through the same function as a death does, which `leave_remains` and the save both call, so a body continued from a save has a twin too.
On that path the twin is the living thing the game's own record just spawned, which is all a save knows, so a droid revived after a load comes back without the statuses it died with.

### 9.2 The twin lives exactly as long as the body is remains

`Remains` gets an `on_remove` hook that despawns the twin.
Bevy runs it when the component is removed and when the entity is despawned, so every way a body stops being one takes its twin with it: consumed, destroyed, rotted on a game's clock, turned by a game into something else, or revived.
No path through the engine or a game can skip it, because the hook belongs to the component rather than to a system someone must remember to run.

### 9.3 What revival does

`commands.revive(body, health)` gives the body back the shape of its twin:

- Every component the twin has and the body lacks is put back, which is everything death took off and anything a game's death took off, named nowhere.
- Every component the body has and the twin lacks is taken off: `Remains`, whose hook then despawns the twin, `Prop`, and whatever the game added to the body, such as [Foundry](https://github.com/rudehn/foundry)'s `PropKind`.
- A component on both comes back with the twin's value, so a body dressed as something else while it lay there stands up as the actor it was: the name the engine gave the body, and the look the renderer wrote into the same `Glyph` when it dressed the body as a prop, both go back to the actor's own.
- `Position` and `OnMap` stay the body's, since where it lies is what the world did to it, and a body carried off stands up where it was carried.
- `Health` is set to `health`, capped at the twin's maximum.
- A body with something standing on it stands up on the nearest free cell within `RevivalRules::standing_room`, two by default and a rule value since 2026-10-22, ring by ring in reading order; with none free the revival is refused with a warning.

As designed, a component on both kept the body's value, with `Name` the one exception.
Seeing it in [Foundry](https://github.com/rudehn/foundry) turned that round: a revived line droid stood up drawn as its wreck, because dressing a body writes its look into the component the living actor's look was in.
The rule was only ever protecting what a body carries, which is handled on its own below, so the twin wins everywhere else and `Name` needs no exception.

In a game with items, death has already let fall everything the actor carried and wore: `drop_what_the_dead_carried` empties the bag and the slots onto the cell, for bodies as for everything else, so a revived actor stands up with nothing and its gear at its feet.
What its gear lent is folded again from what it wears now, since the twin's stats still hold the bonuses of everything worn at death.
The rules below are for a bag a game kept or put on a body, and they held as designed; the review of the built branch found that with `ItemsPlugin` no body keeps its own.

What it carries is the one place the twin is never trusted, because the twin's bag is a list of item entities that may since have gone anywhere.
`Inventory` and `Equipped` are never put back from the twin, even when the body has lost them:

- A looted body comes back without what was taken, because its bag was emptied in place and keeps the body's value like any other.
- A body whose bag a game took away altogether comes back carrying nothing, rather than holding a list of items that are now in the player's bag, which would be one item in two bags.
- What it still wears is what it still carries: taking a worn item from a body takes it out of `Equipped` too (`docs/design/work.md` §8, step 1), so no revived droid comes back wearing the player's armor.
- Revival never destroys an item either: a bag the body gained while it was a body, which the twin never had, is emptied onto the floor where it stands before it is taken off.

Putting `Actor` and `Blocks` back is what readmits it: `admit_new_actors` already admits anything that gains them, into the queue and the occupancy index.
It then writes `Revived { entity }`.

Rejected: making `Remains` a disabling marker and taking nothing off at death, so that revival would have nothing to put back.
Every system that should see a body, the renderer, the panels, props, fire and the minds, would have to opt back in to seeing it, and the turn queue and the occupancy index are not queries, so they would still be handled by hand in both directions.

### 9.4 The actor as it was, including what it was doing

The twin holds everything the actor had when it died, including what it was in the middle of, and revival brings all of it back.
Nothing is started fresh, and no plugin registers anything about revival or knows it exists.

That is the promise of §1 carried one step further: the remains are the actor, kept, and a revived actor is the same actor.
A drone that died mid-repair and stands up beside the same wreck carries on with it; if the wreck has gone, its work breaks as `OutOfReach` on the next pass, as anyone's would.
A droid that had noticed the player before it died still has.
Every system that points at another entity already copes with that entity disappearing, since living actors lose their targets all the time, so stale state from before a death is not a new case for any of them.
A game that wants a revived actor to forget something answers `Revived` in `TurnSet::React`.

### 9.5 Tests

- Kill an actor carrying every engine plugin's components and a game component of its own, revive it, and it has exactly the components it had when it died, less none and plus none.
- A component a game's own system removed at death comes back.
- A component that is not `Clone` is reported by name at the moment of death.
- No twin outlives its body, over every path: despawned, `Remains` removed, revived.
- A revived actor is dealt turns, blocks its cell, can be hurt and can die again, and leaves remains again.
- A body continued from a save can be revived.
- A looted body comes back without what was looted, worn or carried; one whose bag was taken away comes back with none; and no item is ever in two bags.
- Nothing carried or contained is lost to a revival.

## 10. Rising

Status: designed 2026-12-15 with `docs/superpowers/specs/2026-12-15-ally-grapple-rise-design.md`, built 2026-12-16.

[Dungeon Crawler](https://github.com/rudehn/dungeon-crawler) wants remains that stand up on their own after a few turns unless a foe treads on them first.
A game could count the turns and call `revive` itself, but every game that wants this would write the same timer, the same scattering and the same line on the rail, so the count is the engine's.
It is still opt-in per kind, so §3's rule holds: the engine never removes remains of its own accord, and a body stands up by itself only when its kind asked for that.

### 10.1 The model

- `LeavesRemains::rising(turns)` spawns `LeavesRemains` and `RisesAfter(turns)` beside it.
  Two components rather than a field on `LeavesRemains`, so a game that spawns the unit marker as it always did changes by nothing.
- When such an actor is laid down by a death, its body carries `Rising { done: 0, needed }`.
  Not when it is laid down by a continued save: the save puts back the count it was saved at.
- `Rising` comes off with `Remains`, through the same hook that takes the twin, so a body revived any other way, consumed or turned into something else rises no more.
  A revival takes it off anyway, since the twin never had it.

### 10.2 The count

`settle_rises` runs in `TurnSet::React` and counts one for each `TurnEnd` of the pass, which is once per 100 of the clock's time, the unit a status turn is.
It counts only bodies on the map the player is on, as statuses tick: a body left on another floor is where they were when the player comes back, and nothing stands up on a map that is not loaded.
`done` never passes `needed`.

### 10.3 Scattering

An actor hostile to the body's side standing on its cell at the end of any pass scatters it: `Rising` comes off, `Scattered { body, by }` is written, and the body stays remains for good.
The check reads who stands there, not how they got there, so a step, a swap, a knock, a blink, a fall and a warp all scatter alike, and a foe can never stand on the body through a pass and hold the rise without scattering it.
It is asked before the rise, so a foe arriving the pass the body comes due, the player among them, scatters it rather than being stood up beside.

The body's side is its twin's, the side it died on; hostility is the faction table's, read without the spared-side softening a blow takes, since treading on a body is not a blow.
With no table, or a stander or body of no side, nobody is a foe.

Rejected: scattering only on a step onto the cell.
A body knocked onto, or a foe warped onto, would then hold the rise and be stood up beside, which reads as the body ignoring whoever stood on it.

### 10.4 The rise

Due, the body is stood up through `revive` at its twin's most health, which writes `Revived` as every revival does, and `Rose { body }` beside it, so a game's answers to `Revived` run on a rise too.
It stands up with none of the statuses it died with: what each lent its stats and the side one turned it to come off, and nothing is told.
A run saved and continued while the body lay takes the twin from the body made alive again, with no statuses, so without this an unsaved run's rise would stand up with the twin's death-time statuses and a continued one's with none.
Only the rise does it: `revive` called by a game still stands an actor up exactly as it died.

A due rise whose cell holds anyone who is not a foe, anything that blocks, an actor or a prop, or a cell that has come to block, waits, counting nothing more, and rises the first pass the cell is free.
Two bodies due on one cell in one pass rise one at a time, the first laid down first: a body stood up enters the occupancy index only when it is admitted, so the pass keeps the cells it has queued a rise on, and the second waits under the first as under any friend.
It never relies on `revive`'s standing room to stand up beside its cell: remains getting up a cell away read as something else getting up.
A rise `revive` refuses all the same comes off, rather than being tried and warned of every pass.

### 10.5 Saving

`EntityState::rising` keeps `done` and `needed` beside `remains`, and is put back after the body is laid down again.
It defaults, so a save written before it reads with no rise, and that body lies there for good.

### 10.6 On the rail and in the log

A rising body's row on the nearby rail says what it is doing as work is said, in the game's word, and how soon on a bar: `% skeleton bones  reassembling ██░░░`.
The word is the game's, `RemainsPlugin::rising_word("reassembling")`, inserted as `RisingWord`; with none, a rising body is listed as any remains are, so a game that names no word sees nothing new.
The view carries it as `Row::rise`, a `RiseRow { doing, done, needed }`, a field rather than a facet for the reason `WorkRow` is one.
The bar is one cell a turn, five at most, filled in proportion to `done` and rounded down, so it reads full only on the turn the body is due; filled cells read in the row's tone and empty ones muted, the rail's own bar cells.
A rail too narrow for the row gives way in order: the name, down to four characters with its ellipsis, then the word, the bar kept beside whatever room the name is left, `% skeleton bones  ██░░░`, and only then the end, as any row is clipped.
Which remains they are can be read off the map and how soon they stand cannot, and the bar says what the word does.

The narrator tells the player's scattering, "You scatter the skeleton bones.", as `Phrase::YouScatter`, naming the body by its remains name as every line about remains does.
A monster's scattering is nobody's news, and a rise is told as any revival is, by whatever a game says to `Revived`.

### 10.7 Tests

- A body rises after its turns, through the real turn loop, at its twin's most health, telling `Rose` and `Revived`; at one turn short it is still remains.
- A foe on the cell scatters it, stepped onto or warped there, and it stays remains past its turns.
- The player on a body as it comes due scatters it, also in the very pass it comes due.
- A friend on the cell, a blocking prop on it, or a cell walled off, holds a due rise without counting, and it rises on its own cell once free.
- Two bodies due on one cell rise one at a time, and never stand on one cell together.
- A rise does not count off the player's map.
- A rise saved at two of five rises three turns after the continue; an older save reads with none.
- A body that died with statuses rises with none, its stats and side its own, saved and continued between or not.
- A body revived by a game, or whose remains a game takes away, loses its rise.
- The rail draws the word and the bar at 0, 2, 4 and 5 of 5 and at 3 and 9 of 10, rendered to text, gives up the name, then the word, then the end, with nothing given up coming back as the rail narrows, and draws nothing new with no word.
- The player's scattering is told and a monster's is not, and stepping onto rising bones through the real turns is told once, by their name.
