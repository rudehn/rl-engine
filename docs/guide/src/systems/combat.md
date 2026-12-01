<!-- documents:
     plugins: CombatPlugin, ShieldsPlugin
     files: crates/atglyph-bevy/src/combat.rs
            crates/atglyph-bevy/src/shields.rs
            crates/atglyph-bevy/src/bump.rs
            crates/atglyph-bevy/src/cue.rs
            crates/atglyph-bevy/src/plugin.rs
            crates/atglyph-bevy/src/state.rs
            crates/atglyph-bevy/src/turn.rs
            crates/atglyph-rules/src/damage.rs
            crates/atglyph-rules/src/arms.rs
            crates/atglyph-rules/src/faction.rs
            crates/atglyph-rules/src/forecast.rs
            crates/atglyph-rules/src/accuracy.rs
            crates/atglyph-bevy/src/accuracy.rs
            crates/atglyph-bevy/src/throwing.rs
            crates/atglyph-bevy/src/stealth.rs
            crates/atglyph-bevy/src/ammo.rs
            crates/atglyph-bevy/src/effects/mod.rs
            crates/atglyph-bevy/src/effects/engine.rs
     fingerprint: 71788fc2 -->

# Combat and loadout

A blow is an `Attack` on an entity: struck in reach with what the attacker wields, fired at range down a clear line of fire, and a spent turn when neither is possible.
What it rolls is never read off the attacker alone, because `Loadout` sums it at the moment it matters from the actor's own components, every worn item's, and the stats `CombatRules` names.
The roll becomes a `Hit`, the hit goes down a pipeline of stages the game composed, and what comes out the far end is taken off `Health`.
Above that line everything is the game's: who hates whom, what a kind of damage is, what stops it, and what a death means beyond a body on the floor.

## Turning it on

`CombatPlugin` declares `needs::<CombatRules>`, hinting that one comes from `CombatRules::new()`, and `needs::<Registries>` for the damage kinds a blow can deal.
It takes `CombatRng`, a stream of its own derived from the run's seed, so a game never inserts one and a weapon added late cannot shift the rolls of a run that was going fine.
It registers `Attack` as an action, `DamageEvent`, `DamageDealt`, `Heal`, `Healed`, `DeathEvent`, `Struck`, `Missed` and `AttackBlocked` as messages, `ShotLanding` as something that can be in the air, and `DamageStages`, whose default is `SubtractArmor` alone, and `HitRules` as resources.
`AttackBlocked` is registered here as well as by `ShieldsPlugin`, because the resolvers hold a writer for it whether or not a game has shields, and without them nothing is ever written to it.
Its systems are `perceive_reach` and `perceive_defences` in `PerceiveSet::Annotate`, `land_shots` in `LandSet::Shot` chained ahead of `resolve_attacks` and `keep_shooters` in `ResolveSet::Act`, `apply_damage` chained ahead of `apply_healing` in `ResolveSet::Damage`, `end_run_on_player_death` in `TurnSet::React` and `process_deaths` in `CleanupSet::Remove`.
`bury_the_dead` is the exception and runs in `Last`'s `EndOfFrame::Bury`, after the run is saved and before a restart or a leaving for the title, which is how the dead are promised to linger until the frame ends without naming one of the systems that has to see them go.
`Resists` is a component rather than a requirement, so an actor with none meets an empty ladder and a game with no resistances pays nothing.
Nothing here decides who strikes whom: minds choose for monsters, `Bump` turns a walk key into an `Attack` when a foe is in the way, and an ability's damage arrives as the same `DamageEvent` a sword's does.
`CorePlugin` registers `Intent<Attack>` itself so that a bump into a foe runs in a game with no combat at all, and `add_action::<Attack>` adds the sweeper that refuses one nobody resolved.

## The model

`Health` is `current` and `max`, and `Health::full(n)` is both.
`Faction` puts an actor on a side, and `CombatRules` holds who hates whom: `hostile` sets a pair both ways, `hunts` sets one way only, and `allied` sets help both ways, into a `Factions` that keeps only the pairs named and works out the rest, a side allied with itself and neutral to everyone else, so it needs no registry and is asymmetric because a grudge need not be returned.
`CombatRules` also carries `armor` and `attack`, each an optional `StatId`, `unaware`, an optional percent a blow on the unaware lands at, `death_ends_run`, which `death_is_not_the_end()` clears for a game that revives or plays on as a ghost, and `reach`, a `ThrowReach` set by `reach(base, stat)`, how far an actor throws a thing that names no range of its own, as [Abilities](abilities.md) says.
It carries `spares` too, the `(by, spared)` pairs `spares(by, spared)` adds: a side that harms nobody of another, whatever the two are to each other, and need not be spared back.
An attack by one of `by` on one of `spared` is refused before it is made, as a bump into a neutral is, so the player keeps the turn; a thing of theirs thrown, launched, shot or cast flies past one of `spared` as if nobody stood there and can strike what is behind; no area of theirs lands on one but what is aimed at allies; and a mind of `by` never makes one its target.
It is a rule beside the relations rather than a fourth relation, because it says what one side may do to another and not how it regards it: a foe it spares is still hated, so it still wakes a sleeper and is still watched for, and a bump and a mind read it as a neutral when choosing whom to strike.
`spares_side` answers it for two sides and `Bystanders::spares` for two actors, and fire and gas are nobody's once lit, so they burn and choke whoever stands in them.
`MeleeAttack` is a `kind`, a `dice` roll, an optional `cost` in hundredths of a step, an optional `look`, an optional `shape`, an optional `unaware` percent of its own and an optional `versatile` roll; `RangedAttack` is the same with a `range` and no `unaware` or `versatile`, built by `new` and narrowed by `costing`, `looking`, `shaped` and, for a blow, `unaware` and `versatile`, so a field only some games want is added without touching every call site.
`AttackShape` is who else an attack strikes besides its target, read from RON as `Sweep`, every foe beside the attacker, or `Pierce(n)`, the target and every foe in the next `n` cells beyond it in line, short of a wall or a shut door and, for a shot, of its range.
`RangedAttack` and `Throwable` also carry an optional `effective` range, which is as far as a hit model charges nothing for distance: left out, a third of a shot's `range`, and a third of how far a throw flies from its thrower, which `Throws::of` works out and `Attempt::Throw` carries as a `ThrowAs`.
`HitRules` holds the game's `HitModel`, `Certain` unless the game inserts another, and `Marksmanship` gathers what a model reads into a `Shot`: how the attack travels, the distance, the effective range and reach, the `LightBand` at the target, and the stats `accuracy_stat` and `evasion_stat` name.
`Armor` is flat damage removed and `BonusDamage` is a list of extra rolls every hit carries, a flaming blade's fire or a venomed edge's poison.
All four sit on an actor or on an item, and that is the whole of how gear fights: a jerkin is an item with `Armor(1)` and nothing copies the 1 onto whoever puts it on.
`Loadout` is the one answer to what an entity fights with, in three layers: the actor's own components, the same components on every item in its `Equipped` slots in slot order, and the value of the stat `CombatRules` names.
A worn blow or shot replaces the actor's own, since a cutlass is swung in place of a fist, while armor, resistances and extra strikes add up.
An actor marked `AddsOwnBlow` keeps its own blow beside a worn one, as a monster's is in DCSS, so a goblin with a dagger strikes for the dagger's roll and its own: `Loadout::melee` puts the own roll in the blow's `also`, and the fight rolls the two as one hit, so armor meets them once.
Only a blow carries it, never a shot or a throw, and an actor without the marker, a player among them, swings the worn blow alone; `arms::own_blow_added` is the rule the fight, the forecast and the bag all read.
A versatile blow, `MeleeAttack::versatile`, strikes its bigger roll while the slot it names is free on the wearer, a longsword in both hands while the left holds nothing, and its own `dice` once anything fills that slot; it claims nothing, so the slot stays free to fill and the blade stays on.
`arms::versatile_roll` makes the choice, and the bag weighs gear by it on the equipment a thing would leave, so the fight, the forecast and the bag strike the same roll.
A worn thing whose `Consumable` is empty lends no blow or shot, so a spent wand is not fired and its wearer falls back on what is left, and neither does one whose attack is put by as a `BenchedAttack`, a weapon gone dry or one a game benched for its own reason, such as heat; `Loadout::dry` says by name whether a worn thing is dry, and [Ammunition](ammunition.md) is what dries it.
`armor`, `mending`, `resistances`, `melee` and `ranged` are the sums; `melee_with` and `ranged_with` also say which worn item it came from; `blows` is the melee roll followed by the bonus damage, which is every roll one blow lands.
`AttackSpeed` is how quickly an actor or a worn thing strikes, shoots and throws, in percent with a hundred ordinary, and `Loadout::attack_speed` multiplies the actor's own with every one worn, each step rounded down, so `95` and `90` worn together make `85`.
`Loadout::attack_cost` is what one blow, shot or throw costs, the weapon's `cost` or an ordinary turn scaled by that speed through `scaled_cost`, and the resolvers charge it and the forecast reads it; it is not `Speed`, which scales every turn, so a heavy shield slows its wearer's attacks and never a step.
`AttackSpeed::combined` is the same rule for a caller that holds no `Loadout`, the throw resolver and a screen weighing gear among them.
The attack resolver strikes with it, `apply_damage` defends with it, and `blows` and its ranged twin `shots` are what a forecast is filled from, so what a panel says a fight will cost is worked out from the numbers the fight uses.
`Loadout::arms` packs both of those, both costs, the shot's reach and the blow's `also` into a `forecast::Arms`, and `Combatant::armed` reads it at the distance the caller passes: one cell away is the melee rolls, further is the shot while the shot reaches, and past its reach is nothing at all.
That is `atglyph_rules::arms::choose_reach`, the rule `resolve_attacks` picks by too, kept in one place, so an actor carrying only a gun forecasts as dangerous across the room and harmless once you are beside it rather than as harmless everywhere.
`Combatant::closing` and `Arms::closing` are the same fight as the two would have it once in reach: where nothing reaches from where they stand, a side is counted with its shot if it has one and its blow if not, so an inspect panel says how many turns a brawler across the room needs rather than never, and only a side with no attack at all reads never.
`resolve_attacks` refuses an attack on one the attacker spares, then picks melee when the two are adjacent and otherwise a shot filtered by `line_of_fire`; an attack with nothing that reaches still spends an ordinary turn, since what was spent was the aim.
It writes `Struck` before any damage, naming the worn item the attack came from, because what a weapon does to itself happens at the trigger rather than at the target.
A shaped attack strikes its target and every foe its shape reaches, each rolled for on its own, the target first, passing over anyone the attacker is not hostile to; it is still one swing, one `Struck`, one `fire` moment and one flight, while the weapon's `hit` triggers land on each one struck, where it stands.
A blow on a target that has not noticed its attacker, as stealth's `Watchers::unaware` answers it, lands at the blow's own `unaware` percent or the house's, on every roll it carries, decided as it is rolled and before the blow wakes the target; it can still miss, its `hit` triggers land as they would on anyone, and a shot is never multiplied.
A rolled attack that misses still writes `Struck` and the `fire` moment, since the weapon fired, and then writes `Missed` where it would have landed instead of any damage or `hit` moment; a thrown miss rests where a hit would have and reports that it struck nobody.
For a worn item it also reports the `fire` moment at the attacker's cell, and the `hit` moment at the target's cell when the blow or shot lands, so a wand's charge is spent and its effects land through [Effects](effects.md) without combat knowing what either is.
Since that moment lands on the cell the struck one stands on, a `Shove` or a `Pull` among the `hit` effects, a weapon's or an actor's own, pushes the struck one away from whoever struck it, or draws it towards them, rather than from the cell it stands on, which is no way at all.
A shot takes its item's triggers with it as it is fired, so a watched shot from a thing its last charge spent still lands what its hits carry, from a remnant in its place.
Every roll is floored at zero where it is rolled, so a weapon with a bad bonus that rolls low has missed, and `resolve` reads a hit offered below zero as nothing.
An attack with a `look` is seen: a shot cues a `Cue::Flight` and a blow a `Cue::Burst`, and while something watches the cues a shot's hits wait in `Airborne<ShotLanding>` until the flight has been seen, and `land_shots` then drops them on a target still standing, so one killed while the shot flew is missed rather than hurt twice.
`shot` is where a projectile goes and `line_of_fire` is that call landing on the cell it was pointed at; a targeting preview draws the same call, so what the player is shown and what the resolver decides cannot disagree.
Both take `past`, whoever the flight goes by, the shooter's spared as `Bystanders::spares` answers, and `|_| false` keeps anyone in the way stopping it.
A `DamageEvent` carries a `Hit`, which separates `attacker`, who triggers on-hit riders, from `credit`, who gets the kill, so a poison tick credits whoever applied it without recursing its own riders; `critical` and `status` are there for the stages and narrators that care.
It also carries a `DamageRoute`, which is how the damage got there: `DamageEvent::new` is `Effect`, what did not travel as a weapon, and `arriving` names `Melee`, `Shot` or `Thrown` instead, or `Ability(id)` or `Thing(entity)`, which the engine's `Harm` effect stamps from its landing so a rod's bolt is told as the rod's and not as its user's blow, carried through to `DamageDealt` for whoever puts it into words and read by nothing in the pipeline.
`apply_damage` builds a `Defender` and the resistances from the target's `Loadout`, runs `resolve` over the game's `DamageStages`, takes the result off health capped at `max`, and writes `DamageDealt`, with what was `dealt` and the health `lost`, and, at zero, `DeathEvent`.
An `Invulnerable` target, and anyone standing in a place its builder made `peaceful`, takes no harm: the hit is still written to `DamageDealt`, with nothing dealt, so a narrator says it had no effect rather than saying nothing.
A `DamageKind` is a name, whether armor applies to it, `armored`, and whether the narrator tells a hit of it, `told`, both true unless content writes them false and both true from `DamageKind::new`.
`told: false` is for a kind a game tells itself or not at all, a price paid in health or a fall it words in its own line: the hit still lands and is still written to `DamageDealt`, and a death it deals is told all the same.
`Resistances` is a percentage per kind: 100 is immunity, a negative number is vulnerability, and above 100 absorbs the hit, restoring the share past a hundred.
The engine ships three stages, `SubtractArmor`, `ApplyResistance` and `HalveIfBlocked`, and the default list holds the first alone.
A mend is not a hit and has no kind: a `Heal` names a target, an amount and who did it, `apply_healing` restores it after the pass's damage, never to the dead and never past `max`, and `Healed` reports what was restored, which at full health is nought.
Nothing mitigates a heal; what scales it is `CombatRules::mending_stat`, the stat whose value is a percentage added to a hundred and never taken below nothing, so minus a hundred on it is a thing nothing can patch up.
`process_deaths` takes a dead non-player out of the world, the queue and the occupancy index and marks it `Dead`; `end_run_on_player_death` writes `RunOver` inside the turn, so the monster that would have struck the corpse never gets its move.
`perceive_reach` and `perceive_defences` are combat's word to a mind: the first is how far its own shot reaches, read from `Loadout::ranged` whether the gun is worn or is the monster itself.
The second writes the `armor` and `resists` of the mind's own `ActorView` and of everyone it sees, from each one's `Loadout`, gear included, so an effect foreseeing a hit reads what the hit would meet, as [Minds](minds.md) says.

## Shields

`ShieldsPlugin` turns shields on: a worn `Shield` turns a blow, a shot or a throw aside whole, at its chance, a few times a turn.
It inserts `BlocksSpent`, emptied when a new run begins, and adds `raise_shields` in `TurnSet::Decide`, and it declares `depends_on::<CombatPlugin>`, whose resolvers roll the block.
Without it nothing is ever blocked, a `Shield` is only carried, and the combat stream draws what it always did; with it, a world where nobody wears a shield draws the same.
`Shield` is a component on an item holding a `ShieldDef`, `chance`, the whole percent of the attacks it is raised against that it turns aside, and `blocks`, how many it is raised against in its bearer's turn, whether it turns them or not.
Content writes one as `ItemParts::shield`, `(chance: 50, blocks: 1)`, and `ItemParts::check` refuses one on a thing that is never worn, one of no blocks and one over a hundred percent.
A shield has no armor of its own, since a shield and a helm are two answers to a blow, and a game that wants both on one thing gives it an `Armor` as well.
The shield an actor raises is the first worn item, in slot order, that has one, and `Loadout::shield` names it, so a panel shows the shield a block is rolled for.
`Guarding` is the one roll, a system param whose `block(defender, attacker, reach, rng)` answers which shield turned the attack aside, if any.
It answers `None` and draws nothing for a `DamageRoute` that is not `Melee`, `Shot` or `Thrown`, so an effect, an ability, a fire or a trap always gets through, and the same for a defender with no shield worn, one whose blocks this turn are spent, and one unaware of its attacker as `Watchers::unaware` says, so a sleeper never blocks and neither does one a hider surprises.
Otherwise one block is spent and one roll is drawn from `CombatRng`, whether the shield turns the attack or not, so whether a shield was raised and not how good it is decides how the stream goes on.
`resolve_attacks` asks it for every foe a blow or a shot reaches, the shape's others among them, as the attack is made and before the hit model's roll, so a blow turned aside is never rolled to land and draws no damage dice.
The throw resolver asks it for whoever a throw comes down on, as it lands, so a watched throw meets the count its bearer has then and not the count it had when the thing left the hand.
A block lands nothing: the attack still spent its time and wrote `Struck` and its `fire` moment, and no damage, no `hit` and no `struck` moment are written.
In their place is `AttackBlocked`, naming the `attacker`, the `target`, the `shield`, the item the attack was made `with` and its `reach`, written where a hit would have landed, as `Missed` is: at once for a blow or an unseen shot, once the flight is seen for a watched shot, and as the thing comes down for a throw, which then rests at the bearer's feet as one that struck nobody.
Stealth reads it as it reads a miss, since the one it was aimed at knows where it came from, and the narrator tells it shield first, as [Narration](narration.md) says.
`BlocksSpent` is how many blocks each bearer has tried since it last held the turn, `spent(who)` for one, and `raise_shields` empties it for every actor dealt a turn in the pass and forgets whoever has left the world.
It is in `TurnSet::Decide`, after the turn is dealt and before anything resolves, so a blow struck at the bearer in the same pass meets the shield raised again.
The count is the bearer's rather than the shield's, so a shield swapped for another in the middle of a round does not raise it again: a round shield's one block spent and a kite shield of two put on leaves one of the kite's two.
The forecast counts a shield through `Combatant::guarding`: a shield meets `blocks` attacks in its bearer's turn, so a foe that attacks more often than that in one of them is met only in part, the share `blocks` over the attacks the foe makes in that span, both lengths scaled as the turn loop charges them, and whatever it meets it turns aside at its chance.
It leaves out the two cases the resolver exempts, an effect and an attacker the bearer is unaware of, so it reads a little kinder to the guard than play does.

## Using it

What a game hands combat is two registries and its rules, which is the whole of it in the tutorial's third step, since the default stages are the ones it wants.

<!-- include: ../../../../examples/tutorial/src/bin/step03_blows.rs:combat -->
```rust,no_run
    // What damage can be, and who hates whom: the game's content, which
    // the engine knows only by id.
    let kinds = Registry::from_defs(vec![DamageKind::new("bite"), DamageKind::new("kick")]).unwrap();
    let sides = Registry::from_defs(vec![FactionDef::new("you"), FactionDef::new("vermin")]).unwrap();
    let (you, vermin) = (sides.expect("you"), sides.expect("vermin"));
    commands.insert_resource(CombatRules::new().hostile(you, vermin));
    commands.insert_resource(Registries { damage_kinds: kinds.clone(), factions: sides, ..default() });
```

Turning accuracy on is one resource, and a game with no stats of its own needs no more than `HitRules(Box::new(Percent::new(5, 16, 30)))`: five points lost a tile past the weapon's effective range, sixteen at a target in dim light and thirty at one in the dark.

## The line

The engine decides whether a blow is in reach, whether a shot has a line, what it is struck with, what it costs, what it rolls, the order the stages run in, what comes off health and who died.
Which of an actor's two attacks a forecast counts is the engine's for the same reason: a panel hands over both sets of rolls and how far apart the two stand, and `Arms::at` picks, so what a screen says about a fight and what the resolver does in it cannot drift apart.
The game decides what a damage kind is and whether armor applies to it, who hates whom, what mitigates a hit, how well a thing mends, and what a hit or a death is worth beyond health reaching zero.
`DamageStages` is a list of boxed `DamageStage`s, so there is no enum of mitigations and no `Custom` arm: a game's critical rule sits in the list beside `SubtractArmor` and `resolve` cannot tell them apart.
`Defender::blocked` is never set by the engine, which builds one with `blocked: false` every time and the draw only when a stage asks (`DamageStage::draws`, then a uniform `Defender::draw` below ten thousand taken once per hit, `Defender::EVEN_DRAW` in a forecast), so `HalveIfBlocked` is for a caller that fills its own and a game whose block takes part of a hit off rolls it inside a stage of its own.
The engine's shields are not that: a block turns the attack aside whole before it is a hit, which is what armor is not for, so armor is worth most against many small blows and a shield against a few big ones.
When a shield is raised is the engine's, against a blow, a shot or a throw, a fixed number of times in its bearer's turn and never by a bearer caught unaware, so a bigger shield buys cover against more attackers at once; how often it turns one aside and how many it meets are content.
Who a side spares is the game's, and what sparing means is the engine's, the same at every resolver: no blow, shot, throw or harmful area of the sparing side lands on the spared, and no attack on one is made.
Whether an attack lands is the game's model and the engine's roll: `HitRules` holds whatever `HitModel` the game chose, `Marksmanship` hands it the same facts whoever asks, and the resolver draws once from `CombatRng`, so a panel's chance and the attack's outcome cannot disagree.
What a miss spends is the engine's call, the weapon's `fire` moment and nothing after it; what accuracy is made of, which stats, what range and light cost, whether anything is ever certain, is the model's.
`armor_stat` and `attack_stat` are the whole seam between the registered stats and a blow, which is why a status that hardens the skin and a ring that sharpens the hand both work by moving a stat and neither is named in combat; a game that registered no stats names neither, and its armor is components alone.
What a weapon does to itself is hung on `Struck`, a message that already names the item, so no game recomputes which weapon the loadout would have chosen: ammunition is the engine's, and heat or wear is the game's, benching the weapon through the same `BenchedAttack`.
Who a shape strikes is the engine's, foes only and each its own roll, so a sweep beside a friend never lands on the friend; which weapons have a shape is content.
Who is unaware is stealth's to say and what surprise is worth the game's percent, and it multiplies blows alone, because what it pays for is the walk up to the target unnoticed, which a shot from across the room never takes.
Neither is in a forecast: a shape does to the one subject of a duel what the same blow does with none, and a blow from hiding lands once before the subject is awake for every blow after it.
The player's death ends the run unless `death_is_not_the_end()` says otherwise, because a game that revives keeps the ending for itself.
Experience, levels, kill credit beyond `Hit::credit`, wound locations and morale are each a game's rule over these messages, and the engine should not guess which of them a game wants.
Arithmetic that is really about the rules lives in `atglyph-rules`, and what that buys is a test with no `App` in it: a game's own stage is proved against a `Hit` and a `Defender` filled by hand, and a panel's verdict about a fight is proved against the same call a real blow makes.

## Where it lives

`atglyph-rules` is tier 1 and has no Bevy in it: `damage.rs` is `Hit`, `Defender`, the `DamageStage` trait, a `resolve` that is a fold over stages and `apply_hit`, `heal` and `mitigate`, what a hit and a heal do to health, all of it tested against ids made out of thin air.
`faction.rs` is the table of named pairs and `stance`, the one answer to how one side regards another, and `arms.rs` is which weapon an attack is made with and the armor it meets, none of which needs a world.
`forecast.rs` is where the split earns its keep: `expected_damage` calls the same `resolve` with the average roll in place of a real one and through the game's own stages, so a panel that says a fight is deadly got the word from the arithmetic the fight will use.
A `Combatant` also carries the chance its attacks land, 100 unless a hit model says otherwise, and `expected_damage` counts the misses by it, so a fight that is deadly on paper and a coin toss at the trigger reads as the coin toss.
`Arms` is what a fight fought at a distance costs it: both sets of rolls, both costs and the shot's reach, with `Arms::at` the one place the choice between them is made and `Combatant` still one set already chosen.
The distance is an argument because only the caller knows where the two stand, and the one thing `Arms::at` will not check is whether the line of fire is clear, since a forecast a wall may yet block is still the right forecast for the fight the two would have.
`atglyph-bevy` is tier 2 and owns everything that touches the world: `combat.rs` is the components, `Loadout`, the resolver, the pipeline runner and the deaths, in one file because a blow is one decision and not six.
`shields.rs` is the shield, the count of blocks spent and the one roll, in a plugin of its own because a game with no shields has no count to keep; `ShieldDef` is content's, in `atglyph-rules`' `parts.rs`, with `raised` and `turns_aside`, tested with no world.
`bump.rs` is beside it rather than inside it, since a walk key that comes to a blow is the turn loop's redirection and works the same in a game with doors and no foes.
