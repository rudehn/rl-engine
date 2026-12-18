<!-- documents:
     plugins: EffectsPlugin
     files: crates/atglyph-bevy/src/effects/mod.rs
            crates/atglyph-bevy/src/effects/triggers.rs
            crates/atglyph-bevy/src/effects/engine.rs
            crates/atglyph-bevy/src/consumable.rs
            crates/atglyph-bevy/src/parts.rs
            crates/atglyph-bevy/src/plugin.rs
            crates/atglyph-bevy/src/items.rs
            crates/atglyph-bevy/src/throwing.rs
            crates/atglyph-bevy/src/combat.rs
            crates/atglyph-bevy/src/props.rs
            crates/atglyph-bevy/src/fire.rs
            crates/atglyph-bevy/src/gas.rs
            crates/atglyph-bevy/src/noise.rs
            crates/atglyph-bevy/src/registries.rs
            crates/atglyph-rules/src/ability.rs
            crates/atglyph-rules/src/look.rs
            crates/atglyph-bevy/src/ability.rs
            crates/atglyph-bevy/src/cue.rs
            crates/atglyph-grid/src/targeting.rs
            crates/atglyph-ui/src/narrate.rs
            crates/atglyph-grid/src/slide.rs
            crates/atglyph-bevy/src/falling.rs
            crates/atglyph-save/src/engine.rs
     fingerprint: 4a03b2fc -->

# Effects

An effect is one thing that happens to a cell or to whoever stands in it: harm, a mend, a status, a shove, a fire, a cloud of gas.
Three kinds of thing land them, an ability an actor knows, a prop in the world and an item in a bag, and this is the subsystem all three use as peers.
It owns what an effect is, how a list of them is built, rolled and described, the one stream they roll from, and the moments at which a prop or an item does what it does.
What an effect costs the thing that carried it is not here; that is `ItemsPlugin`'s charges, which read the same messages.

## Turning it on

`EffectsPlugin` is added by any plugin that lands effects, `AbilitiesPlugin` and `PropsPlugin`, when the game has not added it, so a game rarely names it and the order a game lists its plugins in never matters.
It initializes `EffectKinds` and `TriggerKinds`, takes the `EffectRng` and `ReflectRng` streams, registers `Fired`, `FiredOn`, `FiredStruck`, `Reflected`, `LandedOn` and the `DamageEvent`, `Heal`, `ApplyStatus` and `RemoveStatus` every landing may write, reads `Cued`, adds `Airborne<UseLanding>` for a use in the air, observes `Triggers` and `Actor` going on and off to keep each actor's `PulseTimer`, and runs `report_remnants`, `land_aimed_uses`, `pulse_actors` and `land_triggers`, chained, in `ResolveSet::Triggers`, `report_died` in `TurnSet::React` and `bury_remnants` in `EndOfFrame::Bury`.
It is not unique and builds once, so a game that adds it by hand as well gets one copy and no error.
That stage sits between `ResolveSet::Act` and `ResolveSet::Fields`: after every action that reports a moment, and before fire, gas, statuses and damage, so a grenade's fire spreads and a stim's mend is applied in the pass that set them off.
`add_engine_effects()` registers the seven effects that need no subsystem (a game that wants only a blink registers the public `Teleport` alone with `add_effect::<Teleport>()`), and `FirePlugin`, `GasPlugin` and `NoisePlugin` register `Ignite`, `Emit` and `Noise`, so a content file naming one loads exactly when the game has fire, gas or hearing.
A game registers an effect of its own with `app.add_effect::<E>()` and a moment of its own with `app.add_trigger_kind(name)`, both while the app is built.

## The model

`Effect` is a type with `apply(&self, &Landing, &mut EffectWorld)`, a `describe(&self, &Registries, EffectBonus)` a menu reads with that bonus added, `FromArgs` to build one from the text arguments a content file gave it, and a `would_act(&self, &Landing, &World)` that answers true unless an effect says otherwise, read from the world without changing it: the engine's `Mend` says true only with someone hurt among the landing's targets, so a game answering it for an effect of its own says the same of whatever its own effect needs there to act on.
Its last method is `predict(&self, on, user, &PredictCtx)`, what landing it on the actor `on` would do to it and to `user`, both `ActorView`s as a mind sees them, answered as a `Prospect { on_target, on_user }` of two `Impact`s: `Damage` or `Heal` on average in hundredths of a point, `Status` or `Cleanse` of a status with whether it is a boon, `Moves { to }`, carried to a cell or, with `None`, far off and out of reach, `Opens { from, to }`, the cells along that line made passable, `Nothing`, or `Unknown`.
Beside it, `predict_at(&self, user, &Footprint, &PredictCtx)` says what landing as that shape would do to its user by the cell it was aimed at, which no actor under it stands for: a blink's user carried to where its flight came to rest, a tunnel's ground opened.
A mind's tactic asks it once for each cell it tries and reads only its `on_user`; it answers unknown unless an effect says otherwise, and `Effects::predict_at` gathers it with each effect's chance.
It answers `Prospect::UNKNOWN` unless an effect says otherwise, and `PredictCtx` hands it the world, the `Registries` and the carrier's `EffectBonus` to read, never to change, so asking rolls nothing and cannot move the run.
`Harm` predicts through the game's own `DamageStages` against the target's armor at its average roll and its resistances, with the even draw a stage that rounds by chance is handed in a forecast, roll by roll, every sum its dice can make weighed by how often it comes up, so a floor or a threshold in a stage bites as it would, and a roll with too many ways to fall to weigh, `24d32`, is taken at its average; what comes out is damage, a heal where the target absorbs the kind, or nothing where it is immune.
`Mend` predicts no more than the target is missing, nothing on one unhurt or without health; `Inflict` predicts its status, a boon or a bane by its definition, and nothing on one that holds it already or is immune to it; `Cleanse` predicts the status taken off only on one that holds it; `Shove` and `Pull` predict `Moves` to where their slide would carry the target, away from or toward its user, at the average of their cells, rounded half up, over the same footing a slide is carried by, and nothing on one that is `Steadfast` or would not move; `Teleport` predicts nothing on whoever it lands on and, by `predict_at`, its user carried to where its flight came to rest when that cell is open ground nobody stands on; and `Ignite`, `Emit` and `Noise` answer unknown.
A game's own effect that takes from one and gives to its user says both halves, `on_target` and `on_user`.
`Effects::predict` asks every effect of a list and pairs each answer with its chance as an `Expected`, the form [Abilities](abilities.md) hands a mind.
Every engine effect's arguments refuse a field they do not name, so a typo fails the load naming it rather than leaving a number at its default.
`EffectKinds` files each under its `KIND`, and `Effects::build` turns a list of `EffectSpec` into built effects or reports every spec that would not build.
`Landing` is what an effect sees: the user, what landed it as a `Source` of `Ability`, `Trigger { on, moment }` or `Offer`, the origin and aim, every cell covered and every actor under them, `bonus`, the `EffectBonus` of whatever landed it, which `land_triggers` copies off the carrier and which is the default, adding nothing, for an ability, an offer or a plain thing, and `on`, the thing a use was made on when the use asked its user for one.
The harm it lands arrives by a `DamageRoute`, `Ability` for an ability, `Thing` for the trigger of a thing other than its own user, a rod zapped or a flask broken, and `Effect` for anything else, a prop springing its own trap among them, and `Harm` stamps it on every `DamageEvent` it writes so the narrator names what did it.
`Landing::reach` answers that route and `Landing::ability` the ability that landed it, if one did, both public, so a game's own effect that harms is told as `Harm` is and one that cues draws in its ability's look, `LookOf::Ability`.
`Landing::look_cue(world, look, phase)` is a named look played over a landing, from its user along the cells it flew to where it stopped, on whoever it struck and over the cells it covered; a game's own effect writes it `LookPhase::Whole`, with `cells` changed to its own when it has some, as a dig cues the cells it dug, and it holds the turns as any cue does.
`EffectBonus { turns, amount }` is a component written on a thing when it is spawned, by `insert_parts` from its `Level` or by the game itself, whatever made it stronger already applied, as `Armor` and `Bestows` are: `Harm` and `Mend` add its `amount` to the roll's bonus through `roll_with` and `Inflict` adds its `turns` through `turns_with`, and every other engine effect ignores it, so the engine never learns what a level is.
`Noise { sound, loudness }` makes one `MakeNoise` by the landing's user where a projectile stopped, else where it was aimed, however many cells the footprint covers, and describes itself as nothing, since a bag line saying a grenade makes a noise would crowd out what it does.
Its sound is resolved at load against the names it is built with, and those carry the sounds only when a loader chains `SoundNames::sounds` onto them, since sounds are interned while the app is built and `Registries::names` has none; a sound nobody declared, or a `loudness` below one, is a load error naming it.
`Inflict`'s `turns` is a `DiceRoll`, written `turns: 2` for a fixed number or `turns: "1d3+2"` for dice rolled on `EffectRng` for each target as it lands, a fixed number drawing nothing, its bonus added to the dice; dice that could come to less than a turn are refused at load, and the bag says `paralysed for 1d3+2 turns`.
`Inflict` also takes `while_worn`, false unless written: landed by a trigger, its `ApplyStatus` is then held by the thing the trigger is on, and the status ends when that thing is no longer worn; landed by an ability or an offer, it is not held.
It is meant for a trigger that only ever lands on its own wearer, since a held refresh reaching an area's or a hit's bystander who already carries the status unheld takes their instance over and the very next pass cures it for not wearing the thing.
It describes itself with ` while worn` after the turns, so the bag says so under the thing.
`Shove` pushes each target away from the landing's origin and `Pull` draws it toward it, by `cells`, a `DiceRoll` written `cells: 2` or `cells: "1d3"` and rolled on `EffectRng` for each target; dice that could move nobody are refused at load, and the bag says `shoves 1d3 cells back` or `pulls a cell closer`.
A target standing on the origin itself, as whoever an actor's own `hit` struck stands where that moment lands, is pushed from, or drawn toward, the landing's user instead, since its own cell is no way to push from.
Either carries the target along the line by force, through `atglyph::grid::slide::carry`: over ground and deep water alike, stopping in front of a wall or a body, and no further than the first cell of a chasm, which it falls down, or of lava, where it writes a `Plunged { actor, at }` for the game to answer.
A mind carried where it cannot stand does nothing but `Flounder` toward the nearest cell it can.
A target carrying `Steadfast`, a marker the game puts on and takes off, is moved nowhere and shown no slide, while everyone else in the same landing moves as before.
A target that moved is written a `Cue::Slide { who, path }` over every cell it passed, from where it stood to where it landed, so it is seen to travel them rather than to jump; one that did not move is not seen to slide.
`EffectWorld` asks the subsystem that owns a thing to do it, damage, a heal, a status on or off, a cue, and moves an actor itself, since nothing else owns that.
`Effects::land` rolls each entry against its own chance from `EffectRng`, drawn under its own domain, `atglyph.effects`, so a trap, a stim and a spell are dealt from one deck and no other stream's draws move when one is added.
`TriggerKinds` interns the names of moments, the engine's `use`, `land`, `fire`, `hit`, `entered`, `destroyed`, `pulse`, `struck` and `died` first so their ids are constants on the type.
`TriggerSpec`, in `atglyph-rules` beside `EffectSpec`, is the authored form: `on`, a moment by name; `area`, `Here` or `Burst { radius }`; `fires`, how many times before it stops; `effects`, a list of its own; `look`, what shows over the cells it lands on and, for an aimed use, what flies there, a `LookRef` of a look's name from the game's `looks.ron` or the inline `(glyph:, color:)`; `every`, the hundredths between pulses, which a `pulse` trigger must carry and no other may; `targeting`, a `Targeting` for a `use` pointed at somewhere, written in an ability's words; `struck`, false unless written, for a `land` that lands on whoever its throw struck alone; and `asks`, an `Asks` of a prompt and an optional tag, for a `use` made on another of its user's things.
`Triggers::build(specs, shared, moments, kinds, names)` builds a definition's triggers once, sharing each list through an `Arc`, and fails on a moment nobody registered, a pulse with no `every` or an `every` of nought, an `every` on any other moment, a `targeting` or an `asks` on anything but a `use`, the two together, a targeting aimed at nobody but its user, a `struck` on anything but a `land`, and a second `use` trigger beside one that aims or asks, naming each.
The built `Trigger` keeps its `every`, which `insert_parts` reads back for a worn thing's `WornTimer` rather than keeping a second copy, and `Triggers::targeting` and `Triggers::asks` read back how a carrier's use is pointed and what it asks for.
A spec with no list takes the definition's `shared` one, and a spec with neither fails, since a trigger that does nothing is a typo.
`Triggers` is the component, and each copy counts its own `fires`, so springing one cable spends nothing of another.
`Fired { on, moment, by, at }` is how a subsystem reports a moment, and all it does: items report `use` on an accepted use, where its user stands or at the cell an aimed one was pointed at, and `pulse` for each worn `WornTimer` whose period came round, throwing reports `land` where a throw comes to rest, with a `FiredStruck { carrier, struck }` beside it naming whom the throw struck, if anyone, combat reports `fire` for each attack made with a worn thing, `hit` at each struck actor's cell and the attacker's own `hit` beside it, and `struck` for the one struck, before its damage lands, and props and actors alike report `entered`, `destroyed` and `died`.
The effects report an actor's own `pulse`, by `pulse_actors`, for each `PulseTimer` whose period came round, over its own cell, while it is alive and on the current map, asleep or held as much as awake.
An actor carrying `Triggers` with a `pulse` trigger is given a `PulseTimer` of the first one's period however the triggers were put on, by `ActorParts`, by the game or by a load; the same triggers put on again keep its count, triggers with no pulse take it off, and it counts from the first pass the actor stands in, so a new arrival's first period is a whole one.
An actor that carries `Triggers` answers its own `hit`, `struck` and `died`, credited to it directly rather than to whoever it names `by`, since an actor is the one a thing is used by rather than a thing used: a `struck` aura spares the actor it is on, unlike a prop's or a thing's area, which catches everyone standing in it.
`land_triggers` reads each `Fired` in the order written, takes the entity's triggers for that moment in list order, skips any spent, cues a blast over the cells for one with an inline `look`, going out from the cell the moment happened on, or plays a named look whole there, since nothing was in the air to wait on, lands the list over `area_cells`, the one cell or the burst `atglyph::grid::burst` works out inside the loaded window, with everyone in the area as a target, the one who set it off included, but for whoever the landing's user spares by `CombatRules::spares`, so a grenade passes over anyone its thrower's side spares, and counts `fires` down.
A `struck` landing covers the same cells, so what it gives off still goes where the thing came to rest, but its one target is whoever its `FiredStruck` names, if they still stand and are not spared, and nobody at all for a throw that missed, was turned aside by a shield or struck nobody.
`Triggers::lands_on_struck` says a carrier has one, which makes a throw of it an attack rolled to hit even with no strike, as [Abilities](abilities.md) says.
A `use` of a carrier whose `Consumable` has nothing left lands nothing at all, read before that use's charge is spent, since only a thing not yet known is let be used empty.
The landing's user, who a hit is credited to, is `by`, or the carrier itself when it is `LandsAsItself`, which every armed prop is.
A use made on one of its user's things is reported beside its `Fired` by a `FiredOn { carrier, moment, on }`, its own message so no other moment carries a field it never fills, and `land_triggers` pairs the two and lands the use where its user stands with the thing as `Landing::on`, for the game's own effect that reads it.
A use with a `targeting` is landed as an ability is, by `Bystanders::land` from wherever its user stands to the cell it was pointed at, on whoever its aim wants under its shape, the landing worked out as the use is made.
With a look it is seen to fly there and to burst in the same look, or, with a named one, to play its flight phase and then its impact phase, as an ability in a named look does, and while something watches it waits in `Airborne<UseLanding>` until its flight has been seen, when `land_aimed_uses` lands it ahead of the pass's other triggers; without a look it lands at once.
A `Remnant` is a carrier that lands its triggers once and is despawned, for something gone by the time they land: it holds its moment, `by` and `at` as data, and `report_remnants` writes its `Fired` in the pass that lands it, so a pass held back while something is shown loses nothing.
A broken prop leaves one for its `destroyed` moment, a dead actor one for its `died`, and a watched shot from a thing its last charge spent leaves one for its `hit`; each `LandsAsItself`, so what it lands is credited to the thing or the actor it stands in for rather than to its killer.
What a remnant carries beyond its triggers is `RemnantKeeps`, a resource of the components it copies across, the `Name` by default so the log and a record of a death can still say whose, and a plugin adds to it with `app.keep_on_remnant::<C>()`, the narrator's own `NarratorPlugin` adding `Glyph` so a dead actor's or a broken prop's name keeps the colour a living one's would have.
`bury_remnants`, in `Last`, despawns a remnant once every system has read this frame's landings, so whatever names it later in the same pass, the log among them, still finds it.

## Using it

A trigger is a moment, an area and a list, written on whatever carries it: a grenade is one `land` trigger with a `Burst { radius }` area whose list harms and makes a `Noise` heard from there, spent by its one `fires`, and a stim is one `use` trigger landed `Here`, whose list mends.

A game builds its definitions' triggers once when it reads the file, with `Triggers::build` against the moments and kinds the run registered and names with its sounds chained on, and gathers every definition's failures before it refuses the file, so a typo is a startup failure and not a grenade that lands nothing.

## The line

The engine decides what an effect does to the world, when a moment's triggers land, over which cells and with what dice; what a thing is, and which moments it answers, is the game's content.
A subsystem that owns a moment reports it and does nothing else, so "find the list, build the area, land it" is written once and a game's own moment lands exactly as an engine one does.
Moments are an open registry and not an enum, for the reason every other name in the engine is: a blaster that does something when it overheats is a line of the game's, not a fork.
One list can be delivered several ways, which is the whole of the potion model: what a bottle holds is written once as the item's `effects`, and a `use` trigger and a `land` trigger each deliver it to different people.
A thing's use may be aimed, and it is aimed by an ability's rule rather than one of its own: its `targeting` is the `Targeting` an ability's mode, aim and sight make, landed by the same `Bystanders::land`, so a bolt from the pack and a bolt an actor knows reach the same cells and catch the same people, while the list it lands is still the thing's.
A use made on a thing carries the thing to its effects and no further, since the engine's effects land on `targets` and never read `Landing::on`: what makes a thing better or known is the game's, written as an effect of its own.
A burst stops at walls and not at whoever stands in it, and it is the call an ability's `Ball` bursts with, so a grenade and a fireball of one radius reach the same cells and neither reaches round a wall.
A trap lands in the pass it was stepped on, and a prop's or an actor's `destroyed` or `died` trigger a pass after the blow, since a death is known only after damage; an actor's `struck` lands before that, in the same pass as the blow, so a killing blow sets off `struck` and then, the pass after, `died`.
Whether a self-aimed ability or use would act on anything at all is the engine's own question to ask and the effect's to answer: a game's effect that needs something there to act on says so through `would_act`, and one that needs nothing is kept by every tactic that asks, as it always was.
What an effect would do is the effect's to say and what that is worth the game's to judge: `predict` answers in the engine's plain terms, damage, a heal, a status on or off, and a mind's `Valuation` scores them, so an effect never learns who is a foe and a valuation never learns what an effect is.
An effect that cannot tell says nothing and is weighed by its footprint, so a game adds `predict` to its own effects one at a time, and an ability is weighed by what it does once every effect it lands can say.
A trap's harm is the trap's own and not the doing of whoever stepped on it, so the log never says they hurt themselves; who stepped on it is still on the report.
Charges are not here: a thing with triggers and no `Consumable` costs nothing, and `spend_charges` reads `Fired` after `land_triggers` so what the last charge did lands before the thing is gone.
The engine carries a bonus on the carrier and never learns what a level is: the game writes the `EffectBonus` with the level applied when it spawns the thing, and an effect adds it without asking where it came from, so an enchant, a blessing and a curse are one number to the engine and three rules to the game.
Only what changes in play is saved, a trigger's fires left beside a consumable's charges and how far a `WornTimer` or a `PulseTimer` has counted towards its next pulse, and the lists are rebuilt from the definitions.
A carrier's `EffectBonus` is not saved either: the spawn writes it again from the saved level, the way it wrote it the first time.

## Where it lives

`atglyph-rules` is tier 1 and has no Bevy in it: `EffectSpec` and `TriggerSpec` are the authored forms any game's own file can deserialize, so a content file is checked for shape without an `App`.
`atglyph-bevy` is tier 2 and holds the rest in one module, because an effect needs the world to land: the machinery and the plugin, the engine's ten effects beside it, and the triggers with the moments they answer.
The effects sit in their own module rather than each in the subsystem it asks, so combat, statuses, fire, gas and hearing never depend on the code that asks them, and abilities, props and items depend on effects rather than on each other.
That split is what let a prop's trap stop reaching into abilities to land anything, and what lets a triggers test build a floor, report a moment by hand and read the damage without an ability, a prop or an item anywhere.
