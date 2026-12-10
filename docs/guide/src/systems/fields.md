<!-- documents:
     plugins: FirePlugin, GasPlugin
     files: crates/atglyph-core/src/seed.rs
            crates/atglyph-grid/src/field.rs
            crates/atglyph-grid/src/tile.rs
            crates/atglyph-grid/src/surface.rs
            crates/atglyph-rules/src/fire.rs
            crates/atglyph-rules/src/gas.rs
            crates/atglyph-rules/src/cycle.rs
            crates/atglyph-bevy/src/fields.rs
            crates/atglyph-bevy/src/fire.rs
            crates/atglyph-bevy/src/gas.rs
            crates/atglyph-bevy/src/cycles.rs
            crates/atglyph-bevy/src/effects/engine.rs
            crates/atglyph-bevy/src/world.rs
            crates/atglyph-bevy/src/plugin.rs
     fingerprint: 4527ad94 -->

# Fire and gas

A field is one value per tile, stepped a whole turn at a time: a rule reads the grid as it stood and writes each cell's next value into a second buffer, and the two swap.
Fire is a field of the turns each burning cell has left, spread by rules the engine owns through whatever a cell has to burn.
Gas is one such field per registered gas, holding a concentration: let go at a point, it spills outward as far as it has to, and then spreads, swirls and fades by numbers a game's content names.
Both are kept per map, so smoke left hanging in a corridor is hanging there still on the way back, and both are stepped inside the turn that caused them.

## Turning it on

`FirePlugin` inserts `Fire` and steps it in `FieldSet::Fire`; `GasPlugin` inserts `Gases` and steps it in `FieldSet::Gas`.
Both of those sit inside `ResolveSet::Fields`, after the turn's actions and the triggers they set off, and before what ticks because a turn passed, so a status the flames or a cloud put on whoever stood in them lands and bites on the turn they stood there.
Fire runs before gas, so a fire that burns a vapour away and gives off smoke has that smoke spread on the same turn.
Each is opt-in on its own, because a game may want smoke and no fire, or fire and nothing in the air.
`FirePlugin` declares `needs::<FireRules>`, `needs::<Registries>` for which gases burn, and `needs::<Seed>` for the rolls of its spread and of what it inflicts; `GasPlugin` declares `needs::<Registries>` for the gases themselves and `needs::<Seed>` for what its spills, swirls and breaths are hashed from.
Fire checks again as play begins that what the content asks for can happen: fire that smokes wants `GasPlugin`, refused by name rather than left to do nothing.
`GasPlugin` likewise finds, as play begins, the tile each vented gas names among the map's tiles, and refuses play naming the gas and the tile when there is none by that name, or when two gases vent one tile on two cycles.
Adding `FirePlugin` registers the `Ignite` effect, which writes a `Kindle` for every cell a landing covers, and `GasPlugin` registers `Emit`, which writes a `Release`, so an ability, a trap or a grenade reaches either field without knowing there is a field.
Neither effect predicts what it would do to whoever it lands on, so a mind choosing by predicted outcome weighs an ability made of them by its footprint.
Both reset on a new run, and both declare `depends_on::<CorePlugin>`.

## The model

`TileField<T>` is the field: `step` asks a rule for every cell's next value through an `Around` that reads the grid as it stood, and then the buffers swap.
Nothing a step changes can move again within the same step, so a fire cannot run across a map in one turn and a cloud spreads the same way whichever order its cells were visited in; the second buffer is kept, so a step allocates nothing.
`MapFields<T>` holds one per map, follows the map readers read, sets a field aside when play crosses to another and takes it up again on return.
`Fire` is a `MapFields<u8>` of turns left, read through `is_burning` and `burning`.
`Kindle { at, turns }` asks for fire on a cell; a cell with nothing to burn still burns that long and goes out, which is a fireball scorching bare stone, and a cell that both refuses a thrown thing and does not burn refuses it, as does a cell that is wet, a liquid or a tile that `douses`.
`Flammable { catch_pct, turns }` is what a game puts on a crate or a corpse, and `Burning` is what is alight, `Burning::forever` for a brazier that keeps its own cell burning for good.
What a cell burns as comes from three places and the most flammable wins: the `Kindling` its tiles declare through `TileProps::burns`, a `Flammable` entity standing on it, and a gas in it whose `GasDef::burns` is set.
A cell's tiles are read as its `TileStack`, so what lies on its ground burns first, and the ground under it only once nothing above it will; a cell whose tiles douse never catches.
`fire::spread` burns every alight cell down one turn and rolls each unlit one against `catch_chance`, which compounds a chance for each of its eight neighbours that is burning.
The rolls are a `position_hash` of a seed derived for fire over the turn number, not draws from a stream, so the same cell rolls the same whatever order the step visited it in and a save carries no generator for it.
`FireRules` is the game's half of fire: `inflicts` a status on whoever stands in flames, `kindled_by` the status whose holder sets alight what it stands on, `smoke` a gas each burning cell gives off, and `glow` the light it sheds, a warm flicker unless a game says otherwise.
What fire inflicts lasts a number or dice of turns, rolled under `atglyph.fire.inflict` from the seed, the turn and the cell, as the spread's rolls are, and never less than one.
Whoever holds the `kindled_by` status lights what can burn where it stands, each turn before the flames catch and scorch: the ground if its tile burns, an unlit `Flammable` there, or a vapour there that burns, never bare stone.
Only an unlit cell is lit, for a turn over its fuel's own, so the fuel burns down as it would have and a vapour stays alight long enough to burn away; a burning creature lights the door it walks through once, and that fire ends when its fuel does rather than being lit again every turn the creature stands there.
When a cell burns out, what lay on top, if it burns, leaves what its `Burn` names, or nothing, the bare ground, for a tile that `burns_away`, reported as `SurfaceBurnt`; otherwise a ground that burns becomes the tile it names, reported as `TileBurnt`.
Whoever stands on a tile that `douses`, on the current map, is put out at the start of each fire step: the status `FireRules::inflicts` is taken off, and its own `Burning` with it.
`FireEvent` reports `Scorched`, `Caught`, `BurntOut`, `TileBurnt` and `SurfaceBurnt`.
`Gases` holds one `MapFields<u8>` of concentration per registered gas, read through `at`, `densest` and `cells`.
A `GasDef` carries `spread`, `fade`, `veils_at`, `darkens`, `burns`, `inflicts` and `vent`, and nothing else.
A cell holds at most `gas::FULL`, 255, and `gas::release` puts an amount down at a point: what the cell has room for stays, and the rest spills to the nearest cells at once, filling each and passing through the full ones, so a grenade's worth is a room of smoke in the open and a long plume down a corridor, and a second release over a cloud widens it rather than thickening it.
What no reachable cell has room for is lost, as it would be in a sealed room already full.
`gas::diffuse` steps a gas a turn, and `spread` drives both halves of it: most goes to an even exchange with every neighbour, and the rest to a swirl, a share of each cell pushed one way, the same way across a three-cell patch, so no two clouds spread alike.
No cell ends a turn denser than the densest cell around it began, and every cell holding gas then loses `fade` percent and never less than one unit, so the densest cell loses something every turn and every cloud clears whatever its shape.
Which cell of two nearly as near a spill fills first, and which way each patch swirls, are a `position_hash` of a seed derived for the turn, as fire's rolls are.
A tile that stops a thrown thing stops gas too, so walls and closed doors hold a cloud back and open water does not.
`Release { gas, at, amount }` asks for gas at a cell and `Vents { gas, amount }` gives some off wherever its entity stands, every whole turn, both as `gas::release` does, with an amount past 255 spilling.
A gas may be vented by a tile as well, its `vent` a `GasVent { tile, amount, cycle }`: every cell of that tile on the map being played gives off `amount` each whole turn, or, with a `Cycle`, only on its on turns.
A `Cycle { on, off, warns }` is an on phase and then an off phase, each a number or dice rolled for every cycle and at least a turn, the last `warns` turns of the off phase in `CycleState::Warning`; `TileCycles` rolls each cell's phases from the run's seed, the map, the cell and the cycle's number, under `atglyph.cycle`, so vents run out of step, a cell may be anywhere in its cycle at turn 0, and nothing goes into a save.
`TileCycles::state_at` is what a reader asks, and a tile with a `warning` look is drawn in it from its warning turns through its on phase.
Each gas is its own field, so gases overlap without pushing each other aside: sight stops where any of them veils, and whoever stands in two breathes both.
Gas at or above its `veils_at` is written into the map's veil with `set_veil`, and the window's `WorldMap::view` reads that veil beside the tile's own opacity, so sight and light both stop in thick smoke.
A gas that `darkens`, a `Darkens { pct, full_at }`, takes `pct` percent of the light in its cell at a concentration of `full_at` or more and in proportion below it, rounded down (`GasDef::shade`, a share out of 255), by the rule a light's darkness takes by: from the ambient and every light alike, so `Lighting::at`, its bands and what a viewer sees all read it, and `in_shadow` does not.
Sight is recast as such a cloud spreads and fades, and the frame a floor holding one is come back to, or a save puts one back, it is dark already; a game with no darkening gas, or no `Lighting`, pays nothing for it.
`Breathed` is sent for every actor standing in any gas at the end of a turn, whether or not the gas does anything to it.
A gas thick enough to `inflicts` puts its status on once for every whole turn the pass crossed, so a slow breather whose one wait takes two turns takes two breaths and a stacking status gathers a stack a turn.
A breath's `turns` is a `DiceRoll`, a number or dice, rolled for each breath under `atglyph.gas.breath` from the seed, the turn, the cell and the gas, so whoever stands in it is dealt the same whatever order they are visited in.
`gas::load` refuses dice that could come to less than a turn, and a field a gas does not have, naming it, where it was once read as nothing.

## Using it

Gases are content, and a game names them in `Registries::gases` with the seven fields the engine acts on: two rates, a threshold, how much light it takes, whether it catches, what breathing it does, and a tile that gives it off.
Each is a `GasDef` built from `GasDef::new(name)`, which spreads at half speed and fades a tenth a turn, with `spread`, `fade`, `veils_at`, `darkens(pct, full_at)`, `inflicts(at, status, turns)` and `burns` for what differs, so a confusing gas is `GasDef::new("confusing").inflicts(25, confused, 3)` and nothing more.
In a gas file the turns may be dice, `inflicts: Some((40, "infected", "1d3+1"))`, a darkness is `darkens: Some((90, 40))`, and a vent is `vent: Some((tile: "vent", amount: 400, cycle: Some((on: "2d4", off: "2d10+9", warns: 2))))`, or the same without the `Some`s in a file with `implicit_some`.
`gas::load` refuses, by the gas's name, a `full_at` of 0, a vent that gives off nothing, an `on` or `off` that could come to less than a turn, and a cycle with no `warns` on a gas that `inflicts`, since a rhythm that can hurt must be readable.

Fire takes one resource before play begins, saying what its flames do beyond burning, and it is one line: `FireRules::new().inflicts(scorched, 3).smoke(smoke, 30)` scorches whoever stands in a flame for three turns and has every burning cell give off thirty of a smoke gas a turn.
`.inflicts(scorched, DiceRoll::new(1, 3))` scorches for a roll of turns instead, and `.kindled_by(burning)` has whoever is burning light the grass, the crate or the spirits under it.

## The line

Whether anything burns at all is the game's: no tile burns unless its `TileProps` says how, and nothing else catches without a `Flammable` on it.
A cell's own tile that burns must name the tile it leaves, and only a tile lying on the surface may burn away to the bare ground under it, because a tile that burned and stayed itself could catch again from the neighbour it had lit a moment before, and two of them would pass one fire back and forth forever.
Using the fuel up is what makes every fire end, which is why the engine also takes `Flammable` off whatever burnt out and burns a vapour away where it caught.
What is left of a burnt crate is the game's answer: the engine writes `FireEvent::BurntOut` and leaves the entity standing, to be despawned, charred or looted.
The engine decides how fire catches and how gas moves; a game decides which gases exist, what each does beyond its `Breath`, and what standing in flames costs.
A concentration is a `u8` and a burning cell's clock is a `u8` of whole turns, so neither field anywhere carries a float; an amount let go may be larger than a cell holds, and spills rather than being cut off.
Every burning cell is marked a hazard for the mind holding the turn, which is the one opinion the engine has about what a field means to somebody deciding where to step.
Both fields are the engine's to save: each exports the cells that hold something on every map, and a restored field is laid out again over whatever window each map has when it is next followed.

## Where it lives

`atglyph-grid` is tier 1 and has no Bevy in it: `field.rs` is `TileField` and the double-buffered step, over which the rule that nothing moves twice in a step is tested on a five-cell grid, and `tile.rs` is where a tile declares how it burns and refuses by name a tile it would leave that nobody registered.
`atglyph-rules` is tier 1 too, and holds both rules as functions over a borrowed field: `fire::spread` takes its tinder and its rolls as closures, and `gas::release` and `gas::diffuse` take a test for what holds gas and a roll per cell.
Neither needs an `App`, which is why the properties they exist for are proved over seed ranges rather than watched: that a cloud of any shape and spread clears, that moving gas about never makes more of it, and that a firebreak holds whatever the rolls.
`atglyph-bevy` is tier 2 and owns where it burns: `fields.rs` keeps a field per map and per window, `fire.rs` and `gas.rs` are the two plugins with their components, messages and content checks, `cycles.rs` is `TileCycles`, over the pure `Cycle` in `atglyph-rules`, the effects module has the two effects that start them, and `plugin.rs` fixes the order of `ResolveSet::Fields`.
