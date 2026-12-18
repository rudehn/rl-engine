<!-- documents:
     plugins: AbilitiesPlugin, ThrowingPlugin
     files: crates/atglyph-rules/src/ability.rs
            crates/atglyph-rules/src/look.rs
            crates/atglyph-grid/src/targeting.rs
            crates/atglyph-rules/src/ai/snapshot.rs
            crates/atglyph-rules/src/ai/tactics.rs
            crates/atglyph-bevy/src/ability.rs
            crates/atglyph-bevy/src/effects/mod.rs
            crates/atglyph-bevy/src/effects/engine.rs
            crates/atglyph-bevy/src/throwing.rs
            crates/atglyph-bevy/src/combat.rs
            crates/atglyph-bevy/src/parts.rs
            crates/atglyph-rules/src/parts.rs
            crates/atglyph-bevy/src/cue.rs
            crates/atglyph-bevy/src/items.rs
            crates/atglyph-bevy/src/props.rs
            crates/atglyph-bevy/src/fire.rs
            crates/atglyph-bevy/src/gas.rs
            crates/atglyph-bevy/src/noise.rs
            crates/atglyph-ui/src/view/target.rs
            crates/atglyph-ui/src/view/inventory.rs
            crates/atglyph-save/src/engine.rs
            crates/atglyph-bevy/src/hotbar.rs
            crates/atglyph-bevy/src/turn.rs
            crates/atglyph-rules/src/ai/valuation.rs
            crates/atglyph-rules/src/ai/brain.rs
     fingerprint: 424ce5a0 -->

# Abilities

An ability is the second thing an actor can spend a turn on, and the first is a blow.
It is that same sentence with every part named by data: a shape, what it wants under that shape, what it spends, what must be true of whoever uses it, what the turn costs, how long before it comes round again, and what lands.
A game writes them in a file and compiles nothing to add one.
What an ability *does* is a Rust type, because something has to know that a damage roll becomes a `DamageEvent` per actor in a footprint; everything else about it is a line of RON.

## Turning it on

`AbilitiesPlugin` declares `needs::<Abilities>`, hinting that one comes from `Abilities::load(ron, &EffectKinds, &names)`, and `needs::<Registries>` for the stats its costs and requirements name.
In `finish` it declares `depends_on::<CombatPlugin>`, since an ability's damage goes down the pipeline a sword's does.
It adds `EffectsPlugin` if the game has not, whose `EffectRng` is the stream every effect in the engine is rolled from whatever landed it, so writing one more ability cannot shift the combat stream and change every monster's rolls in a run that was going fine.
It takes the `ReflectRng` stream and adds `offer_abilities` in `DecideSet::Offer`, `perceive_abilities` in `PerceiveSet::Annotate`, `refresh_known` in `TurnSet::React`, and `land_abilities` in `LandSet::Ability` chained ahead of `resolve_abilities` in `ResolveSet::Act`, because what is already in the air comes down before anything else is loosed.
`weigh_self_abilities` chained ahead of `predict_abilities` in `PerceiveSet::Weigh` is scheduled once by whichever of `AbilitiesPlugin` and `ItemsPlugin` is added first, so a game with things to carry and no abilities still foresees what its minds carry.
`EffectsPlugin` registers `ApplyStatus`, `RemoveStatus`, `DamageEvent` and `Heal`: `EffectWorld` writes all four, a writer for an unregistered message fails its system at startup, and a game with abilities should not have to add the status and combat plugins to find that out.
Every `Actor` is given an empty `Known`, `Pools` and `Cooldowns` as it is spawned, so an actor carrying nothing but `Grants` can use what it was granted.
The `Player` is given a `Hotbar` the same way, kept filled from `Known` and from what it carries in `Update` before `EngineSet::Input`; any other actor that should arrange its own is given one by the game.
`keep_hotbars` registers that keeping once however many plugins ask, and `HotbarViewPlugin` asks too, so a game with things on a bar and no abilities still has a dropped staff leave its slot.
The engine's own effects are registered separately, by `add_engine_effects()` for the seven that need no subsystem, or `add_effect::<Teleport>()` for a game that wants only the blink, and by `FirePlugin`, `GasPlugin` and `NoisePlugin` for the three that do, so an ability file naming `Ignite`, `Emit` or `Noise` loads exactly when the game has fire, gas or hearing.
`ThrowingPlugin` is its own opt-in and depends on items and combat both, because a throw is an item leaving a bag and a blow down the damage pipeline, and neither of those plugins has to know the other exists; it registers `Throw`, the `Fired` a landing reports, the `FiredStruck` beside it and `Launched`.

## The model

`AbilityDef` is what an ability file says: a `name`, a `description` for a menu, an optional `look`, an `Aim`, a `TargetMode` with its range inside it, `sight`, `shown`, `requires`, `costs`, `time`, `cooldown` and `effects`.
`AbilityDef::targeting` gathers the mode, the aim and `sight` into a `Targeting`, the form a thing's aimed use is written in, `(mode: Bolt(range: 7), aim: Ground, sight: false)`, under the same three words, so a bolt an actor knows and a bolt sent from the pack are pointed by one rule.
Every id in it is a name resolved through `Names` at load, so an ability calls a stat, a status, a tag, a slot or a damage kind by the name the rest of the content does, and a typo is a startup failure listing every one it found.
A field an ability does not have, `cooldwon` for `cooldown`, is refused at load naming the field, where it would otherwise be read as nothing.
`Aim` is `SelfOnly`, `Foe`, `Ally`, `AllyOrSelf`, `Ground` or `Anyone`, closed because it enumerates the questions the faction matrix can answer about a cell rather than a taxonomy of content.
It is what lets a mind fire an ability it cannot understand, through five predicates: `Aim::wants` says whether a cell holds the kind of thing it is after and the rest are built on it, `hits` says who a footprint catches, `worth_aiming_at` who is worth pointing it at (an ally is, when the ability is foreseen to do it good by `ai::helps`, a mend on one that is hurt or a boon on one that lacks it and could hold it, and when nothing can be foreseen, when it is hurt), `cycles_to` who a player's cursor stops on, and `needs_cursor` whether there is anywhere to point at all.
The user is its own ally whatever the matrix says, so a spray aimed `AllyOrSelf` mends whoever sprays it and a burst on the ground burns whoever stands in it, while a foe-aimed shape never catches its user, and nor does one aimed `Ally`, a boon for the rest of a band that a mind never casts with no ally in reach.
`Cost` is `Pool`, `Health` or `Item`, all or nothing, and closed for the same reason: each arm is something the engine already knows how to decrement.
A game that wants a sixth kind of fuel registers a stat and spends it with `Pool`, which is what mana, stamina, power, nerve, heat and powder all turn out to be.
`Requirement` is `Has`, `Lacks`, `Wielding`, `InSlot` or `Above`, each reading a table the engine owns, which is how a shield bash learns it needs a shield without the engine learning the word.
`blocked(def, &Gates, &Purse, now, ready_at)` returns every reason at once as a `Vec<Blocked>` rather than the first, so a row greyed in a menu says all of what is wrong with it, and `Gates` and `Purse` are borrowed views the caller fills from its own components.
A cooldown is an absolute time on the turn queue's clock rather than a countdown, so a save that restores the clock restores every cooldown with it and nothing has to be ticked.
`Use { ability, aim }` is an `Action` like any other, aimed at a cell because most shapes land on ground; one whose aim needs no cursor is aimed at the user's own feet.
`resolve_abilities` lands the aim first and then gates on the union of what the user cannot do and what the aim refuses, so one refusal carries both; then it pays, sets the cooldown, spends the user's time at `Pace::Cast` and hands the ability's `Effects` the `Landing` to run over, and reports `AbilityEvent::Used` or `Refused`.
A refusal costs the player nothing and keeps the turn, and costs anyone else the turn, which is what stops a monster retrying forever what it cannot pay for.
`Pace::Cast` times a use at the user's own `CastSpeed`, given through `ActorParts::cast_speed`, plus the haste stat, held to the bounds `TurnRules::casting(bounds)` sets once paces are split; a game that never calls `casting` has every use timed at `Pace::Other`, as it always was, and a `CastSpeed` changes nothing, as [The turn loop](turn-loop.md) says.
A `Ball` flies as a bolt and bursts where it lands with `atglyph::grid::burst`, which stops at walls and not at whoever stands in the way, and bursts on the near side of a wall it flew into.
A `Ray` is the line a `Beam` draws that nothing stops but a wall: it covers every cell from the user towards the aim to its range, stopping in front of the first wall, and strikes everyone standing on them, friend and foe, whoever stands in front of another, never its user, whose cell it starts from.
Its footprint is those cells, so a mind weighing a use counts a friend on the line as harm as it does in any shape, and the aim is reached when it lies on the line, so a ray is pointed at anyone on it rather than only at the last cell.
`Bystanders::land` is the one answer to where a use goes, handed an `Aimed`: who, a `Source`, a `Targeting`, from where and at what, which `Aimed::ability` builds for an ability and the effects subsystem builds for a thing's aimed use, so nothing past it can tell the two apart.
Whoever the user spares, by `CombatRules::spares` and asked through `Bystanders::spares`, is not there to it: a projectile flies past one, and nothing lands on one but what is aimed at allies or at the user alone, since an ally's aim is the one a landing can be sure is help; the cursor's preview flies past one the same way, and its Tab passes over one for any aim that is not an ally's.
A body carrying `Reflects { percent }` turns an aimed use or an ability back on whoever aimed it at that chance, 50 by default, rolled on `ReflectRng`, a stream of its own.
`land` never reflects: `Bystanders::reflect(landing, targeting, map)` is a second step the two resolvers take once an aim is no longer refused, and the cursor's preview never does, so it spares the reflecting body and lands its share on the user instead, writing a `Reflected { by, onto, source }` for each one turned.
Only its own share turns: the rest of a burst still lands where it was aimed, on whoever else it caught, and the ground it covers stays there; when the turned-back share leaves nobody standing where it was aimed, as a bolt at one body does, the whole use lands on its user instead, its cells the shape `mode` draws on the user's own cell, a bolt lighting the user's cell and a ball bursting round them, from wherever the projectile stopped.
`aim_blocked(targeting, aim, shape, sees_aim)` is the other half of the gate: whether an ability may be used at all against whether it may be used *here*, handed the aimed cell and the whole `Footprint` it resolved to.
A projectile stopped short of where it was pointed is `Blocked::OutOfReach`, first among the reasons, rather than a burst on a spot nobody chose; one that reached a wall it was aimed at did get there.
It is one rule for everyone who asks: both resolvers refuse by it, the targeting cursor previews through it, so the cells it paints are the cells that will be hit, and a mind's tactic asks it as `TacticCtx::lands(targeting, at)`, the footprint where the aim would land or `None` where it would be refused.
`Landing` is the result: the user, what landed it, the origin, the aim, every cell covered, the flight path, where a projectile stopped, everyone under it the aim wanted there, a `bonus`, the default `EffectBonus` that adds nothing for an ability, which only a thing's own carries more than, as [Effects](effects.md) says, the thing a use was made `on`, and every body that `turned_by` its share.
Its `source` says what landed it, `Source::Ability`, `Trigger` or `Offer`, so an effect can tell a spell from a trap without assuming either, and the harm it lands carries it as its `DamageRoute`, so a narrator says whose bolt it was.
An ability's `look` is a `LookRef`: the name of a look in the game's `looks.ron`, `look: "bolt"`, resolved at load as every name is, or the inline `(glyph:, color:)`, a `ParticleLook`, which plays as it always has.
An ability with an inline look, and a thing's aimed use with one, is seen to fly to where its projectile stopped and bursts over its footprint as a blast going out from there, or from its user when it had none, so a ball goes off where it lands and a nova, a cone or a line goes out from whoever cast it.
One with a named look plays that look in its place, its flight phase cued where the flight would be and waited on as a flight is, so the use lands as the look's path arrives, and its impact phase cued as it lands, before its effects, where the burst would be; a phase the look has no part in is not cued, and [Rendering](rendering.md) says what the parts are.
An ability written `shown: false` is drawn by neither: nothing flies, nothing bursts, no look plays, and it lands at once with something watching, so what is seen of it is only what its effects cue themselves, a `Cue::Beam` from whom a drain takes to whom it gives, drawn in the ability's look through `Landing::ability`.
`shown` is true unless written, so every ability flies and bursts as it did.
An `Effect` is a type with `apply(&self, &Landing, &mut EffectWorld)` and a `describe(&self, &Registries, EffectBonus)` a menu reads with that bonus added, and `FromArgs` is its constructor, kept separate so the trait a game writes stays object-safe.
`EffectWorld` asks for what another subsystem owns rather than doing it: damage, a heal, a status on, a status off, along with the effect stream, cues, and `Commands` for whatever the engine never thought of.
Asking is what keeps a fireball mitigated by the same armor a sword is, and moving an actor is the one exception, since no other subsystem owns it: `position`, `is_free`, `is_transition`, `place` and `slide` are methods on it, and `slide` is what keeps a shove out of a wall.
`Shove` and `Pull` roll their `cells`, a number or dice, for each target, push from or draw toward the user when the target stands on the landing's origin, and write a `Cue::Slide` over every cell a target passed, so whoever they moved is seen to travel there, as [Effects](effects.md) says.
`app.add_effect::<E>()` files `E` under its `KIND` in `EffectKinds`, and an `EffectSpec` is the `(kind, chance, args)` every content file that lands effects is read for, its arguments left as text for whoever registered the kind and a chance above 100 refused at load as the typo it is wherever it appears.
`Effects` is a list of those built, and the one thing three carriers share: an ability an actor knows, an offer a prop makes, and the triggers a prop or an item carries, which [Effects](effects.md) describes.
`Effects::build` builds every spec or reports every one that would not build, and `Abilities::build` runs it once per ability, keeps the results as a `Vec<Effects>` parallel to the ids and puts the ability's name in front of each failure.
`Effects::land` rolls each entry against its own chance from `EffectRng` before applying it, so a trap and a stim are dealt from the same deck a spell is, and `Effects::describe` is the fold a menu prints: one line per effect that has something to say, with its chance in front when it is not certain; `Abilities::describe` reads it with the default bonus, since an ability's own numbers are not a thing's to grow.
The effects module holds `Effects` and ten effects: `add_engine_effects()` registers the seven that need no subsystem, `Harm`, `Mend`, `Inflict`, `Cleanse`, `Shove`, `Pull` and `Teleport`, and `Ignite`, `Emit` and `Noise` sit beside them to be registered by fire, gas and hearing instead; all ten live in that one module rather than each in the module it asks, so effects depend on combat, statuses, fire, gas and noise and none of the five depends back.
`Known` is the set of abilities an actor knows, rebuilt every `TurnSet::React` from its own `Grants` and nothing else: a thing in the bag never lends an ability, because what an item does is its own triggers.
`UsableAbilities` is the turn-holder's abilities sorted into usable and refused once a pass by the gate the resolver uses, read through `why_for`, which answers only for the actor it was worked out for.
`perceive_abilities` puts each usable ability at the front of `Snapshot::uses`, ahead of what the mind carries, as a `UseView { key, targeting, mends }` built by `UseView::ability`, and writes the mind's `CastWeights` into its view of itself; `predict_abilities` adds what each use would do, below.
A `UseView` is one shape for an ability and a carried thing's use, `UseView::thing`, keyed `UseKey::Ability` or `UseKey::Item`, so a tactic weighs a rod as it weighs an ability: `pointing()` says how it is pointed and `decision(at)` what making it is, an ability aimed there, a thing used where its user stands, or a thing used at a cell.
A `Hotbar([Option<Slotted>; 9])` keeps where an actor's abilities and things sit, each slot a `Slotted::Ability` the actor knows or a `Slotted::Thing` it carries.
A newly known ability takes the first empty slot and a forgotten one leaves its slot, so a game never moves an ability onto the bar by hand, and `slot(what, at)` swaps it with whatever was at `at`.
A carried thing whose use keeps it, a `use` trigger and a `Consumable` that is `WhenEmpty::Kept` such as a staff or a wand, takes the first empty slot when it comes into the bag, and any thing leaves its slot when it leaves the bag; one slotted by hand stays where it was put while it is carried.
A thing not yet known fills the bar like any other, so a game whose reusable and single-use things share a look gives the difference away by which of them took a slot.
A game that wants the bar left to the player sets `HotbarRules { fill_with_kept_uses: false }`.
Nothing on it is a rule: using an ability's slot is the same `AimAt` a menu row writes, so a cooldown or a cost refuses it in its own words, and using a thing's slot is the same `AimUse` a bag row writes, refused in the words [Uses and charges](uses.md) gives.
A slotted thing stays the thing's own: its use is its own `use` trigger, and it is never in `Known`, so the abilities screen never lists it.
Throwing is the smaller half: `Throwable::new(range, strike)` is an item made to be thrown, with an optional `effective` range a hit model reads, `Throw { item, at }` its action, and `flight` the one answer to where it goes, shared with the cursor that previews it.
Its `range` is an `Option`: a thing that names one flies that far whoever throws it, and one with `None` flies as far as its thrower reaches, `CombatRules::reach(base, stat)`, a `ThrowReach` of `base` cells plus the thrower's value of `stat` when one is named; with no reach set, a thing with no range of its own cannot be thrown at all.
How far a thing flies therefore depends on who throws it, so `Throws::of(thrower, item)` is the one answer, a `ThrowAs` of its range, its effective range, its own or a third of how far it flies, its strike, whether it is `aimed`, rolled to hit and met by a shield, what launches it, and the penetration, scaling stat, accuracy and level scale it strikes with, as [Combat](combat.md) says, or `None` when that thrower cannot throw it, and the throw, its odds, the aiming cursor, the pack's rows and every mind weighing a missile read it rather than the item's `Throwable`; `ThrowRules::by(thrower, item, worn)` is the same answer for a system already holding what is worn.
A `Launcher { ammo, effective, range, strike }` on a wearable thing, spawned from a `LaunchDef` in `Attacks::launch`, launches what its wearer throws that is tagged `ammo`: the first worn launcher in slot order for one of the thing's tags makes the shot, out to its `range`, with no range penalty to `effective`, striking for its `strike` alone, whatever the thing's own range and roll thrown by hand, and in the pack it launches nothing.
A thing with no strike is `aimed` only when one of its `land` triggers is written `struck: true`, landing on whoever the throw struck alone, as [Effects](effects.md) says; any other strikeless throw, a flask that only breaks where it comes down, is never rolled and cannot miss.
A launched thing flies, strikes and lands as any throw does and lies where it came down to be picked up again, and `Launched { actor, item, launcher }` is written beside its `ItemEvent::Thrown`, so whatever tells of throws can tell a shot.
A mind is told what it could throw as `Snapshot::missiles`, each a `Missile` of the thing, its range and whether a worn launcher looses it, and never a thing it wears, which it fights with, nor anything a `Trader` carries, which is its stock.
A thrown knife and a bolt stop at the same first wall or body, and each hangs in the air until whatever is watching has seen it fly.

### Choosing by outcome

A mind chooses an ability by what it would do wherever the ability's effects can say, and by its footprint wherever they cannot.
`predict_abilities` runs after `weigh_self_abilities` for the mind holding the turn: for each usable ability and each actor it could be pointed at, its user alone for one aimed `SelfOnly` and otherwise the user and everyone it sees, it asks the ability's `Effects::predict`, as [Effects](effects.md) describes, and writes a `Prediction { key, on, effects }` into `Snapshot::predicted`, `key` a `UseKey::Ability`, one `Expected { chance, outcome }` per effect in the ability's order.
It predicts each carried thing's use the same way, keyed `UseKey::Item(thing)` and with the thing's own `EffectBonus`, and `weigh_self_abilities` drops a carried use aimed at its user alone that would act on nothing; a carried use never joins `Known`, the usable abilities or the `Hotbar`.
An ability and an actor every effect of which answers unknown is left out, and nothing is rolled or changed in asking, so foreseeing cannot move the run.
What the effects read is the `ActorView` the mind sees, which carries each actor's `resists` and `armor`, its armor's average roll, filled by combat, and the `statuses` it holds and the ones it is `immune_to`, filled by statuses in `PerceiveSet::Annotate`; a game without either plugin leaves them empty, and `ActorView::of` builds one with the rest empty.
`UseAbility` weighs the abilities a mind knows; `with_carried` makes each thing it carries a candidate beside them, for a mind with `Wits::USES`, aimed by the thing's own `Targeting` and scored by the same foresight under the same chance, and `carried_only` weighs what it carries and leaves what it knows alone.
`Standard::uses_carried`, false by default, builds the standard chain's one `UseAbility` that way for such a kind.
`UseAbility` scores an aim by summing, over everyone its footprint strikes by `Aim::hits`, each effect's chance times what a `Valuation` says its outcome is worth, to the one struck and to the user.
The aims it tries are the ones the footprint rule tries, then everyone the aim could strike, bystanders included, so a use aimed at `Anyone` goes to whoever it does most good on, foe or friend, and the player's cursor opens, for one aimed at allies, on a friend it would help, whole or hurt, by the same foresight (`Abilities::helps`, made when `AimAt` is written and kept while the cursor is open), and a bolt that would heal the foe it is aimed at is worth less than nothing and never loosed.
Where anyone struck has no prediction, or any half of any effect on them is unknown, that aim is weighed by its footprint as before, and passed over when the footprint rule would not have tried it, each footprint point counted as two and a half points of health, so an ability nobody can foresee still competes with one that is foreseen, and a game whose effects predict nothing chooses exactly as it did.
A self-aimed ability is still used only with a foe in sight, foreseen or not, so a boon is not spent before its fight.
What a use does by the cell it is aimed at, which no actor under it stands for, is asked of `Effect::predict_at` through the tactic's `TacticCtx::predict_at`, a `PredictAt` the engine answers from each effect: the engine's `Teleport` foresees its user carried to where its flight came to rest.
For a use whose aim foresees something of its user, `UseAbility` tries ground cells after the cells its actors stand on, toward and then straight away from each foe in sight, nearest first, or the last known foe cell, at the use's reach, so a brawler out of reach blinks to its foe and a runner blinks away.
A mind is pressed when it stands nearer its nearest foe than its band allows and no step the move resolver would let it take ends farther from whichever foe is then nearest, so one between two foes is pressed too.
A pressed mind also tries every cell in reach it may stand on, inside its band first, then nearest the band, then with its foe in a clear line, then farthest from it, and a ready use foreseen certain to carry it into its band is its escape, made ahead of every other use, the best landing first, whatever its `Valuation` and `CastWeights` would say, once its chance of reaching for an ability has come up.
`UseAbility::leaving_walking()` makes a move of the user's own worth nothing while some step would gain the same way, farther for a mind too near and nearer for one too far, so a mind with a keep beneath it saves its blink for where no step will do; `Standard::keep_after_abilities` builds it that way, as [Minds](minds.md) says.
A use whose targeting wants its cell seen is never pointed at a cell the mind does not see, by `TacticCtx::sees`, since the resolver would refuse it and a refused use costs a monster its turn.
`Valuation` is a trait of four answers, `damage`, `heal`, `status` and `cleanse`, each handed the amount or the status, the `Party` it lands on, `Foe`, `Ally`, `Neutral` or `Myself`, and a `Recipient` of its health, side, resistances and statuses, and answering a score in hundredths of a point of health, positive for worth doing.
`StandardValuation` is the engine's: damage is worth what it takes, no more than what is left, to a foe, and costs half again as much on an ally or the user and as much on a neutral; a heal is worth what it gives back, no more than is missing, more the more is missing, to an ally or the user, and costs as much on a foe; a status put on or taken off is worth `STATUS_WORTH`, three points, for or against by whether it helps whoever it lands on, and a neutral's boon is worth nothing.
A move and cells opened are worth what they do for the distance the mind wants from its foes, its `Snapshot::wanted`: `band_gain` counts the cells a move puts it nearer its band, as the crow flies to the nearest foe in sight or else its last known cell, the gap outside the band before less the gap after, or the distance gained while it runs, and nothing for a move of its own when a step already reaches the band; `opens_way` says whether cells opened let it walk to its band when it could not.
`Valuation` prices those by three provided answers, `moved`, `sent_away` and `opened`: by `StandardValuation` a cell gained, by the mind or a foe it moved, is `STEP_WORTH`, one point, an ally or a bystander moved nothing; a foe sent far off is its health as damage while the mind runs and nothing while it fights; and cells that open its way are `STATUS_WORTH`.
`Weighted` counts a move of its own and cells opened as a boon, and a foe moved or sent away as a bane.
A game gives one brain its own judgement with `UseAbility::new(chance).valuing(Arc::new(values))`, or `StandardBrain::valuing` for a standard brain, whose `UseAbility` it hands the valuation, so two of one kind can prize different things.
A creature may want some outcomes more than others: `CastWeights { harm, mend_self, mend_ally, boon, bane }`, percents defaulting to a hundred, set on a kind as `ActorParts::cast_weights` (the `Weighs` component) and read into its mind's view of itself, scale the worth of damage to a foe, a mend of itself, a mend of an ally, a boon on a friend or a bane off one, and a bane on a foe or a boon off one, whichever `Valuation` scores them, by the `Weighted` wrapper `UseAbility` lays over it.
Only what is worth doing is scaled, so a cost keeps its full weight and a weight makes a creature eager, never careless; a creature with none, or every weight at a hundred, is scored as it always was.

## Using it

An ability is a line of RON naming its aim, its shape, what it costs, how long it cools and what lands, and Warren's two are a screech that bursts where it lands and a crust eaten to mend.

<!-- include: ../../../../examples/tutorial/assets/knacks.ron -->
```ron
// The one knack the warren gives you.
//
// Every field (the ones marked "optional" may be left out):
//   name:        unique; what the game looks it up by
//   description: optional; what it is, in a sentence, for the knack list
//   look:        optional; what flies and bursts: a look's name from a looks
//                file, or (glyph:, color: (r:, g:, b:))
//   aim:         Foe (default) | Ally | AllyOrSelf | SelfOnly | Ground | Anyone
//   mode:        Own | Adjacent | Bolt(range:) | Ball(range:, radius:) |
//                Beam(range:) | Ray(range:) | Cone(length:)
//   costs:       optional; this one costs no pool, only the wait
//   cooldown:    optional; hundredths of a step before it may be used again
//   effects:     each (kind:, chance:, args:); "Harm" takes a damage kind
//                this game registered and a dice roll
#![enable(implicit_some)]
[
    (
        name: "screech",
        description: "A shriek that goes through a rat like a nail. It carries, and it hurts.",
        look: (glyph: '*', color: (r: 220, g: 220, b: 255)),
        aim: Foe,
        mode: Ball(range: 6, radius: 1),
        cooldown: 300,
        effects: [(kind: "Harm", args: (kind: "din", roll: "1d6"))],
    ),
    (
        name: "gnaw",
        description: "Eat the crust you are carrying. A ratling knows to do this; a rat does not.",
        aim: SelfOnly,
        mode: Own,
        costs: [Item("bread", 1)],
        effects: [(kind: "Mend", args: (roll: "1d6"))],
    ),
]
```

A verb the engine does not ship is a type with two impls, `Effect` and `FromArgs`, and one registration line, `app.add_effect::<E>()`, after which a file names it by its `KIND` as these name `Harm` and `Mend`.

## The line

The engine decides whether an ability may be used, what it spends, where it lands and who is under it; what a verb it does not ship means is the game's, written as an effect and registered by name.
There is no enum of effect kinds and no `Custom { id }`, so a game's own effect sits beside the engine's and the resolver cannot tell them apart.
The boundary is drawn at the verb and nowhere further in: making a damage roll into data too would mean shipping an expression language, an interpreter and a debugger for it, and the interesting half of every game would be written where there are no types and no stack traces.
An ability is content and its vocabulary is code, so a fireball, a smoke bomb or a rally is a RON edit, and `Bribe` or `Hack` is one file a game writes once and then never again.
Untyped arguments are what that buys, and validating them at load is what pays for them: a bad argument fails at startup naming the ability, not the first time somebody presses the key.
An ability is something an actor knows, so an item never lends one: a medkit or a grenade costs no ability id, takes no row on the screen beside what its carrier actually knows, and says that it is used up as a fact about the item rather than as a cost of an ability.
A thing used at somewhere, a staff's bolt, is still the thing's own `use` trigger and not an ability it lends: it is written in an ability's words and landed, previewed and refused through the same `Bystanders::land` and `aim_blocked`, so the two cannot drift, while what it lands and what it spends stay the thing's.
A thing not yet known is landed through them too, but neither previewed nor refused by its targeting, since either would tell what it is, as [Uses](uses.md) says.
A key aims nothing itself; it writes `AimAt`, or `AimUse` for a thing, and stops, and whether a cursor opens, where it opens and what the use costs are the engine's, which is why a game's input never learns what a broadside does.
A mind is handed only what the gate already allowed, which is why it cannot loop on something it cannot afford, and it scores by what the ability's effects foresee and by `Aim` where they foresee nothing, so a monster given a new ability needs no new tactic.
What a foreseen outcome is worth is the game's to judge, through its `Valuation`; what an effect would do is the effect's to say, through `predict`, and the tactic never learns what either means.
A self-aimed one is weighed once more before that, by `weigh_self_abilities`, which keeps only those `Effect::would_act` says would act on something landed now, a mend kept for an actor that is hurt and a mend with nobody hurt left out, so a mind never spends its turn casting one that does nothing.
How far a throw flies and the shot a worn launcher makes of it are the engine's to work out, once, for the throw and everything that forecasts it; what each thing's range is, or that it has none, what a thrower's reach is built from, and which tag a launcher is for are the game's content.
An ability is never rolled to hit: it lands unconditionally, where a blow and a shot are rolled by `HitRules`, as [Combat](combat.md) says.
Ability trees, schools, levelling, spell failure and casting interrupted by a blow are each a game's rule over this data, and the engine should not guess which of them a game wants.
Saving is the engine's: `EngineSave` writes each actor's pools and cooldowns, so a game that saves keeps a cooling ability cooling without writing a line for it.
It writes the hotbar too, since the arrangement is the player's and nothing else can rebuild it.
A load marks a restored bar `HotbarLoaded`, which keeps it as saved until the first rebuild of its actor's `Known`, since until then `Known` says nothing.
A slot that held an ability is written as that ability, as it always was, so a save from before things could be slotted still reads.
A slot that held a thing is written as the thing's save id, and put back as the thing the bag was rebuilt with.
A thing the save did not hold leaves its slot empty.
What an ability was called on for is never asked; a use is an `AbilityEvent`, and a game reads one and counts whatever its run is about.

## Where it lives

`atglyph-rules` is tier 1 and has no Bevy in it: `ability.rs` decides and never acts, answering whether a use is permitted over borrowed views of the user, so the whole gate is tested against a `Gates` and a `Purse` filled by hand with no `App` anywhere.
`Aim`'s five predicates live there too, which is what lets the resolver, the cursor's preview and the scoring in `tactics.rs` share one rule rather than drifting four ways apart.
`ai/valuation.rs` holds `Impact`, `Prospect`, `Prediction`, `Valuation` and `helps`, so a tactic weighing foreseen outcomes is tested over a snapshot whose predictions are written by hand.
`atglyph-bevy` is tier 2 and owns everything that touches the world: `ability.rs` is the action, the resolver and the state a use spends, `hotbar.rs` where the player keeps them, and the effects module is the seam every effect is registered through, `Effects`, and the ten the engine ships through that seam.
The seam sits there rather than in `ability.rs` because an ability is not the only thing that lands a list: what an ability, a prop and an item share is how a list is built, rolled and described, never when it lands or on whom, and that much was written three times before it was written once.
The effects sit in a module of their own rather than each in the subsystem it asks, because `Harm` in `combat.rs` would make combat depend on abilities to implement a trait, and the dependency is meant to run the other way.
`throwing.rs` is beside them rather than inside items or combat, for that same reason in two directions at once.
`atglyph-ui` owns the aiming and the menu and `atglyph-save` the save kind, so nothing below either has to know they exist.
