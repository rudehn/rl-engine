<!-- documents:
     plugins: MindsPlugin
     files: crates/atglyph-rules/src/ai/brain.rs
            crates/atglyph-rules/src/ai/snapshot.rs
            crates/atglyph-rules/src/ai/tactics.rs
            crates/atglyph-rules/src/ai/standard.rs
            crates/atglyph-rules/src/ai/wits.rs
            crates/atglyph-bevy/src/minds.rs
            crates/atglyph-bevy/src/knowledge.rs
            crates/atglyph-bevy/src/plugin.rs
            crates/atglyph-bevy/src/fov.rs
            crates/atglyph-bevy/src/combat.rs
            crates/atglyph-bevy/src/stealth.rs
            crates/atglyph-bevy/src/items.rs
            crates/atglyph-bevy/src/throwing.rs
            crates/atglyph-bevy/src/ability.rs
            crates/atglyph-bevy/src/props.rs
            crates/atglyph-bevy/src/fire.rs
            crates/atglyph-bevy/src/noise.rs
            crates/atglyph-bevy/src/effects/mod.rs
            crates/atglyph-bevy/src/status.rs
            crates/atglyph-bevy/src/turn.rs
            crates/atglyph-rules/src/ai/band.rs
            crates/atglyph-rules/src/ai/valuation.rs
            crates/atglyph-bevy/src/falling.rs
     fingerprint: 3f3053f1 -->

# Minds

A mind is a priority list of tactics, asked in order, and the first that answers has spent the turn.
What it is asked about is a `Snapshot`, the world from one actor's point of view, opened when that actor's turn is dealt and filled by every plugin the game added that knows something a mind should.
The decision that comes back becomes the intent of the action that answers it, so a monster writes the same `Intent` a key does and is claimed and refused by the same resolvers.
Deciding is tier 1 and sees no world: a tactic reads the snapshot and asks for the way toward or away from cells, so what a monster does on a turn is settled by code with no `App` under it.

## Turning it on

`MindsPlugin` is every non-player deciding its own turn, and it is opt-in: a game that moves its monsters with systems of its own leaves it out.
It puts `sense` in `DecideSet::Sense`, `begin_thinking` in `PerceiveSet::Begin`, `perceive_roster` in `PerceiveSet::Roster`, `sense_moves`, `sense_rounds`, `sense_herds`, `sense_leaders` and `sense_ways` in `PerceiveSet::Annotate` and `decide_minds` in `DecideSet::Minds`, and adds `MindRng`, a stream of its own, so writing one more tactic cannot shift combat's rolls.
It declares `depends_on::<FovPlugin>` and nothing else, because a mind's sight is a `Viewshed` of its own cast by the function that casts the player's.
Not combat: without `CombatPlugin` there is no faction matrix, everyone a mind sees is one of the others, and it steps round them rather than at them.
It registers the `Attack` action itself, so a blow decided in a game with no combat is refused by the sweeper rather than left holding the turn, and it registers the messages for a use, a pickup, an equip, a throw and a use of a carried thing so that a brain reaching for one in a game without that subsystem writes into a message nobody reads.
`DecideSet::Perceive` runs under `a_mind_holds_the_turn`, so a pass for the player costs no contributor a dispatch.
A `Mind` put on an entity in a game with no `MindsPlugin` is reported once, by name, rather than leaving a monster that never moves.

## The model

`Mind(Arc<Brain<Entity>>)` is the component, shared because most monsters of a kind think alike, and it requires `Intelligence`, `CameFrom`, a `Viewshed`, `Trails`, whom a mind that travels was after or beside on its last turn, and `LastTactic`, the name of the tactic that decided its last turn, or `None` when none did, which a panel reads to say what the actor is doing.
`Brain::then` appends a tactic below the ones already there, `decide` returns the first `Decision` a tactic gave together with the name of the tactic that gave it, and `Brain::names` lists the tactics' names in priority order, for a game that assembles its brains from parts to check what it built.
A `Tactic` is a `name` for that trace, an `evaluate` returning a `Decision` or `None` to let the next one try, `keeps_with`, whose company its turn keeps, `None` unless it says, and `named(snapshot)`, the name the trace gives when the tactic acts under more than one, its `name` unless it says otherwise: `Idle` is traced as `wander`, `hold` or `roam` by how the mind moves.
`Decision` is `Step`, `Attack`, `Ability`, `Wait`, `GoThrough`, `PickUp`, `EquipFromGround`, `Equip`, `Throw`, `UseItem`, `UseItemAt`, `Work` to begin work of many turns, which the brain is not asked about again until it is done or broken, or `Own(Box<dyn Choice>)` for an action of the game's own; a step onto a shut door is written as an `Open` instead, since the mind knows what it is walking into, unless the mind passes shut doors and so steps onto it.
`Perception(i32)` is how far a mind sees and notices, `DEFAULT_PERCEPTION` of 8 without one, and the cast is a disc read through the light, so a monster in the dark sees what is lit, what its `DarkSight` reaches and what it is touching.
`Intelligence(Wits)` is what a mind is able to do whatever its brain would like: `FLEES`, `SEARCHES`, `OPENS_DOORS`, `PICKS_UP`, `EQUIPS`, `THROWS`, `USES`, `WARY`, `FOLLOWS_THROUGH` and `FLEES_THROUGH`, with `MINDLESS`, `ANIMAL` and `SAPIENT` presets, sapient unless the spawn says otherwise.
A `WARY` mind, which `SAPIENT` is and `ANIMAL` is not, prices a cell under a shown trap ten steps more in its flow fields, so it walks round one where there is a way round and over it where there is none.
`TRAVELS`, both of the last two, is in no preset: a mind that `FLEES_THROUGH` is told the ways to another map it can see, as the `Ways` sense, and takes one when `FleeWhenHurt` would reach it before any enemy, and one that `FOLLOWS_THROUGH` goes through behind whoever its `Trails` names, which a tactic fills by answering `Tactic::keeps_with`.
`Profile(MovementProfile)` is the movement class it paths with, and `CameFrom` the cell it stepped from last, so a wanderer drifts rather than dithers.
`Snapshot` carries `me`, `enemies`, `allies`, `others`, `items`, `props`, `missiles`, `uses`, `predicted`, `wanted`, `reach`, `last_known`, `came_from`, `wits` and the game's own `senses`.
`uses` is one list of what the mind could use this turn, each a `UseView` of a `UseKey`, its `targeting` and whether it `mends`: the abilities it knows and can afford first, then what it carries, so a tactic weighs a rod as it weighs an ability, `UseView::item` telling the two apart where a tactic cares and `UseView::decision(at)` saying what making either is.
An `ActorView` holds `health` and `faction` as options, so a civilian in a game with no combat is still someone a mind sees and steps round, and `is_hurt` is false when health is unknown rather than true, as `hp_pct` is `None`.
It also holds what the actor `resists`, its `armor`, the `statuses` it holds and those it is `immune_to`, empty until the plugin that owns each fills them: combat's `perceive_defences` the first two from the actor's `Loadout`, gear included, the armor as its roll's average rounded half up, and the statuses' `perceive_statuses` the last two, both in `PerceiveSet::Annotate`.
They are what an effect reads to say what it would do to the actor and what a valuation reads to say what that is worth, and a game without combat or statuses leaves them empty.
An `ActorView` is not `Copy`, since it holds lists: `ActorView::of(id, pos, health, faction)` builds one with nothing else known, one read out of a snapshot is cloned, and `Snapshot::views` and `views_mut` walk the actor deciding and then everyone it sees, enemies, allies and the others in that order, for a contributor that fills in what it owns of each.
`Thinking` is that snapshot while it is being filled, plus `mark_hazard` for a cell no mind will step on and `offer_trail` for something worth walking to, the freshest offer becoming `last_known` when the snapshot closes.
The five phases fill it in turn: `Begin` opens it, `Roster` sorts everyone in sight into the three lists by the faction matrix, a foe of a side the mind spares, as `CombatRules::spares` says, among the others so that no tactic makes one its target, `Filter` is where stealth drops the unseen, the hiders the mind has not noticed from its enemies and, under the by-range rule, from its others too, and offers what it lost, `Annotate` is where every subsystem says what it knows, and `Weigh` judges the abilities.
In `Annotate` combat says how far its own shot carries and what everyone in the snapshot resists and wears as armor, statuses what each holds and can never be given, items what it carries and sees lying about, each missile at the range `Throws::of` gives for that mind, its own reach for a thing with no range of its own, so a mind with no reach weighs no such thing as a missile, and, for a mind with `Wits::USES`, what it may use from its own pack, after the abilities in `uses`, abilities what they may use, props what stands about, fire where not to step, hearing where a sound came from, `sense_moves` how the mind moves and which cells round it are its ground, `sense_rounds` the point of its rounds it walks to, `sense_herds` where the rest of its herd stand, `sense_leaders` where its leader stands and `sense_ways` which ways out it sees.
A mind's `missiles` are the throwable things it carries less what it wears, which it fights with rather than throws, each marked `launched` when a worn launcher looses it, and a `Trader` has none and is told of only what it wears among its `uses`, since the rest is its stock.
A thing marked `LeftAlone` is never among a mind's missiles, never among what it sees lying about and never picked up from under it, so a game keeps a potion for the player to find.
Each `ItemView` of a thing lying about says whether the mind could use it once carried, `usable`, told only to a mind with `Wits::USES` and `Wits::PICKS_UP`, by the rule its carried uses are told by, never for a wearable, a thing whose use asks for another, or anything to a `Trader`.
`Weigh` then keeps a self-aimed ability only when `Effect::would_act` says its landing would act on something, and drops from `Snapshot::uses` a carried use aimed at its user alone that would act on nothing, and `predict_abilities` writes what each usable ability, and each carried thing's use, would do to everyone the mind sees and to itself into `Snapshot::predicted`, as [Abilities](abilities.md) describes.
The distance a mind wants from its foes is `Snapshot::wanted`, a `Wanted` of `Within(Band)`, `Away` or `Anywhere`, which `begin_thinking` alone writes from `Brain::wants`: the first band and the first flight among its tactics' `Tactic::wants`, so `Keep` on enemies states its `no_closer_than..=keep_within`, `MeleeAdjacent` one cell and `FleeWhenHurt` its share of health, and `Leashed`, `Grounded` and `OutOfSight` pass on what their inner tactic states.
A move, a foe sent away and cells opened are scored against that band, as [Abilities](abilities.md) describes.
`decide_minds` sorts the snapshot once, there and nowhere else, so the order the contributors ran in cannot reach a tactic.
It is an exclusive system in three steps: the fields are brought up to date and the snapshot closed, the mind decides over the world read and never changed, so a tactic may ask what a use would do by its aim of every effect's own prediction, and what it decided is carried out.
A mind put where it cannot stand, knocked into deep water it cannot swim, decides nothing: it writes a `Flounder` toward the nearest cell it can stand on, or waits while every way out is taken.
`TacticCtx` then offers `step_toward` and `step_away_from` over `FlowFields`, keyed by the goal cells, the movement class, whether the walker opens doors, whether it prices shown traps, which way it is going and what it `Passes`, stamped with the map's cost epoch and capped at `FIELD_CACHE`, the field asked for longest ago going first: fifty hunters after one player cost one flood.
It also hands a tactic `predict_at`, a `PredictAt` that says what a use would do to its user by the cell it is aimed at, answered from each effect's own `Effect::predict_at`: what a blink or a tunnel does hangs on the cell, which no actor stands for, so `Snapshot::predicted` cannot hold it, and a tactic asks through the trait so tier 1 stays free of the world; `NoPredictAt` answers nothing for a test or a game with no such use.
`sees` says whether the mind sees a cell, by the sight the resolver refuses an aim by, and `lands(targeting, at)` is the footprint an aim would land as, or `None` where the resolver would refuse it, so no tactic points a use where the turn it costs would be lost to a refusal it would only choose again.
The window's ground is read off the map once each time the map's costs or its window change, as a list of costs, rather than asked of the map for every cell of every flood.
A field toward goals outlives a move of a streamed place's window wherever it provably leads as one flooded over the new window would, its cost from the mind's cell and those round it below the least any way through the ground that moved could cost, and is flooded again elsewhere; a field leading away is flooded again at once, so nothing a mind decides changes because the window moved under it.
A step toward or away from a cell a few cells off that nobody else walks toward, a herd closing on its middle, a bystander giving way or a wary mind keeping away from the others, asks for a near field (`descents_toward_near` and `descents_away_near` on `Fields`) flooded afresh over the box round the mind and its goals only, never cached and never pushing out the fields hunters share; a flight asks for one too, `descents_away_within`, flooded over the square `FleeWhenHurt::within` cells round the fleer with any foe beyond it standing on its edge, so a hurt mind running costs the same however much is loaded; the default for a `Fields` with no such flood is the whole field.
A field floods round whatever stands that is no actor, a blocking prop above all, so a mind behind a rack takes a way round it rather than walking into it.
A field toward up to four goals is composed from one flood per goal, which is cell for cell the flood from all of them, so two hunters that see different enemies share the flood from each enemy both see.
A field toward goals the mover cannot stand on, prey swimming out of a land monster's reach across a liquid or standing ashore out of a water creature's, leads instead to the nearest cells the mover can stand on, so a hunter walks to the shore nearest what swims and waits there.
It also offers `can_step`, which refuses a cell the actor cannot stand on, an occupied cell unless everyone on it gives way to the mind, any cell marked a hazard and every cell while a grapple holds the mind, `blocks_shot` and `blocks_burst`, the two predicates the ability resolver flies and bursts by, and the turn's stream.
A mind a grapple holds, as [Statuses](statuses.md) says, therefore chooses no step and fights or waits, and `sense_ways` tells it of no way out.
`can_step` answers whether a cell may be stood on and says nothing about the way in, so a tactic that picks a neighbour for itself rather than taking one a field offered pairs it with the resolver's corner rule: a diagonal that squeezes between two cells the actor cannot stand on is refused silently, and a mind deciding on one would decide the same way again on every turn until something moved.
An actor with `Passes { solid, shut_doors, deep, only_deep }` steps into rock, onto a shut door, leaving it shut, or onto deep water as a swimmer, or is held to deep water alone, and its mind reads the same ground the move resolver does: `can_step` takes a cell it could stand on by `Passes::through`, the corner rule lets its diagonal squeeze past any cell it could stand on itself, since what it walks through has no corner to catch it, and its fields are flooded over a layer of costs of its own, beside the plain and the opening ones and keyed by what it passes, where each cell only it can stand on costs a plain step, so one that passes rock takes the straight line to its prey.
Neither is ever off the map or onto a cell somebody stands in, and a mind never swaps with one who could not stand where the mind stands, so a mind in rock trades its cell to nobody who cannot pass rock.
The fifteen shipped tactics are `MeleeAdjacent`, `Hunt`, `FleeWhenHurt`, `SearchLastKnown`, `Keep`, `Hover`, `Explore`, `Idle`, `WalkRounds`, `GiveWay`, `UseAbility`, `UseCarried`, `ThrowAtRange`, `ShootAtRange` and `Scavenge`, and three wrappers hold any of them: `Leashed { inner, reach }` keeps its step within `reach` of the leader, `OutOfSight(inner)` lets it decide only while the leader is out of sight, and `Grounded(inner)` holds it to the mind's ground.
`Standard` is the chain most monsters decide with, as a game's choices: which of `FleeWhenHurt`, `Keep::enemies`, `UseAbility`, `MeleeAdjacent`, `ShootAtRange`, `ThrowAtRange`, `Scavenge`, `Hunt`, `SearchLastKnown` and `Idle` it holds, in that order, whether running comes after the attacks instead, whether the keep comes after the abilities, and every chance and reach, none of them the engine's; `Standard::NONE` holds nothing.
With `keep_after_abilities` a kind that keeps a span uses what is ready first, its `UseAbility` built `leaving_walking`, then steps back only where that gains ground, by `Keep::enemies` made `gaining`, then strikes, and puts the whole `Keep::enemies` after its attacks, and after running when that comes after the attacks too, so a chased caster casts between its steps and strikes before it slides along a wall; a kind that keeps no span has the same brain with it on or off.
`Standard::brain(repertoire)` builds it for one kind, each step only where the kind's `Repertoire` can take it, a threshold to run at, a span to keep, an ability, a blow, a shot, wits that throw or take things up, and `StandardBrain` takes a game's own tactics `first`, `before_attacks`, `before_hunt`, `instead_of_hunt` and `before_idle`; `ActorParts::repertoire` reads one from a kind's parts.
`UseCarried`, only for a mind with `Wits::USES`, drinks what it carries to mend once it is down to `mend_at_pct` of its health, and otherwise points one aimed at foes at a foe or one that mends and is aimed at allies at a hurt ally, on `chance_pct` of the turns there is somewhere worth pointing it; a thing aimed at anyone or at the ground is never pointed by `UseCarried`, since it cannot tell what the first helps or where the second takes its user.
`UseAbility::with_carried` weighs those: each carried use is a candidate beside the abilities, aimed by its own targeting and scored by what its effects foresee, chosen as `Decision::UseItem` for a use with no targeting, which lands on its user, and as `Decision::UseItemAt` at its target for one with a targeting, a self-aimed one at the user's own cell; `UseAbility::carried_only` weighs what the mind carries and leaves what it knows alone.
`Standard::uses_carried`, false by default, builds the chain's one `UseAbility` `with_carried` for a kind with `Wits::USES`, a kind with no abilities included, at `ability_chance`, or `carried_only` every turn its scoring finds a use worth something when no chance is set, so a caster given no chance still never casts what it knows; it also gives a kind that uses and picks things up a `Scavenge` with `uses` set.
`Scavenge` with `uses` also fetches a thing lying in reach whose use the mind could make once it carried it, for a mind with `Wits::USES` and `Wits::PICKS_UP`.
`UseAbility` chooses by predicted outcome wherever an ability's effects foresee themselves, each effect's chance times what the mind's `Valuation` says its outcome is worth to everyone the footprint strikes and to the user, so a bolt that would mend its foe is never loosed and one aimed at anyone goes to whoever it does most good on.
Where they cannot tell it weighs the footprint as it always did, and a self-aimed ability is used only with a foe in sight, foreseen or not.
A mind too near its nearest foe with no step that gains ground is pressed, and takes a ready use certain to carry it into its band ahead of every other, whatever it values; [Abilities](abilities.md) has the scoring and the escape.
`UseAbility::new(chance)` builds one weighing by `StandardValuation`, and `UseAbility::valuing` or `StandardBrain::valuing` gives a brain a game's own, so two brains of one kind can prize different things.
A creature's `CastWeights`, in `ActorView::cast_weights` of its own view and set from `ActorParts::cast_weights`, scale what its mind is told a foreseen damage, mend of itself, mend of an ally, boon or bane is worth, through `Weighted` over whichever valuation it has, and never a cost.
`ThrowAtRange` reaches for a missile a worn launcher looses before one thrown by hand, and rolls its chance only once it has a throw to make, so a mind with nothing to throw draws nothing from its stream.
`Explore` steps toward the nearest cell of the `Uncharted` sense by the way there and passes when there is none it can reach; the engine keeps no record of what a mind has seen, so a game that wants explorers keeps its own and pushes `Uncharted` from it in `PerceiveSet::Annotate`.
`Moves(Movement)` on an actor is how it moves when it has nothing better to do, pushed into its snapshot as the `Moving` sense: `Wander` drifts anywhere, `Hold(cell)` stands on one cell, and `Roam { at, reach }` drifts but never further than `reach` from `at`.
`Idle` moves a mind that way, last in its brain, and passes for an actor with no `Moves`, so one brain serves a kind whether or not this one was told how to move.
A `Hold` walks back to its cell and waits there, waiting too beside a cell something else stands on, and a roamer out of its area walks back toward the middle of it.
An actor with a `Ground` id and a game's `GroundRule` resource keeps its idle steps to the cells the rule names for that id, and one off its ground steps back onto it; the sense carries the nine cells round it as `OnGround`.
`Rounds { route, next }` on an actor is a route it walks, to each point in turn and from the last back to the first, a route of one point a post it keeps, and `sense_rounds` pushes the point it walks to as the `OnRounds` sense, with its ground, having first moved `next` on past a point the mind stands on, and past one somebody else stands on once the mind is beside it.
`WalkRounds`, traced as `walk_rounds`, steps toward that point and waits on a post, low in a brain below hunting and searching, so a watchman fights what it meets and goes back to the point it was walking to; its steps keep to its ground, and it passes for an actor with no rounds.
`Rounds` is a component beside `Moves` rather than another `Movement`, because a round changes as it is walked and a movement is a fixed description, and a save keeps it with the actor.
`Grounded(inner)` holds any tactic to the mind's ground, the one `OnRounds` carries or else `Moving`'s: a one-cell step it would take from the ground off it becomes a wait, so a watchman whose hunt is wrapped holds the line facing a foe past its edge rather than chasing it or pacing in and out; a blow or a shot over the line goes through, a mind with no ground is unaffected, and one already off its ground is let back on.
A mind on its round steps past a bystander that gives way under `BumpRules::minds_too`, even one of its own side, but only one off duty, never another walking a round or holding a cell, so two on rounds do not swap back and forth for ever and a post is not traded out of.
Actors sharing a `Herd` id are told where their living mates on the map stand as the `Herded` sense, and `Keep::herd(keep_within, no_closer_than)` keeps a mind with them, on the middle of the mates and as the crow flies, with no leader.
`Keep` is one tactic for every kind of keeping station, parameterised by what it keeps within those distances of: `Keep::allies(keep_within, no_closer_than)` is what a companion is, `Keep::enemies(..)` what a spotter or a skirmisher is, and `Keep::leader(..)` what a follower is, closing past the first distance, backing off inside the second and leaving the band between to the next tactic, a leader's or allies' gap measured on foot and an enemy's as the crow flies unless `Keep::measured(gap)` says otherwise, and it reports itself as `follow` or `shadow`, because a trace that says `shadow` says more about what a probe did than one that says `keep`.
`Station::Others` keeps station on the actors in `Snapshot::others`, the ones neither allied nor hostile, nearest first and always in sight, and `Keep::away(station, distance)` keeps away from a station and nothing else: it backs off inside `distance`, holds outside it and never closes in, as the crow flies.
Any keep whose `keep_within` is `i32::MAX` reports itself as `keep_away`, so a game can name what a wary animal or an archer standing off is doing.
`Keep::watching` makes a keep wait in the band it would otherwise leave to the next tactic, while the nearest of its station is in sight, so a wary animal that has backed off far enough stands and watches rather than wandering back in; a keep that does not watch leaves that band alone, as an archer standing off needs to shoot from it.
`Keep::gaining()` backs off only by a step that ends farther from whichever of its station is then nearest, a diagonal past a body included, and passes the turn where a step could only hold the gap; closing in and watching are the whole keep's.
A mind standing on its ground backs off only across it, as its idle steps keep to it, and watches only while on it, so one off its ground is left to `Idle`, which walks it back.
A follower keeps on the one actor its `Leader(Entity)` component names, seen or not, through the `Led { at, in_sight }` sense `sense_leaders` pushes, and keeps with its allies instead, as `Keep::allies` would, while that leader is dead, on another map or gone; the leader lives on the follower rather than in the shared brain, so one brain serves a kind led or not, and a save keeps who leads whom.
`app.add_choice::<A>()` registers an action that is also a `Choice` and routes every `MindChose` carrying an `A` into its `Intent` in `DecideSet::Game`, and `Snapshot::add_sense` with `sense::<T>()` carries a game's own knowledge in by type, one per type.

## Using it

Warren's bestiary is a brain per kind, the standard chain at Warren's numbers built from what that kind can do, with a shove of Warren's own put first for a kind that shoves, and every rat of the kind is spawned carrying it.

<!-- include: ../../../../examples/tutorial/src/bin/step09_panels.rs:brain -->
```rust,no_run
            let wits = if def.clever { Wits::SAPIENT } else { Wits::ANIMAL };
            let can = Repertoire { flee_at: def.flee_at, melee: true, abilities: def.clever, wits, ..Repertoire::default() };
            let mut brain = if def.clever { CLEVER.brain(can) } else { WARREN.brain(can) };
            // A shover leads with its shove: Warren's own choice, routed to
            // Warren's own action.
            if def.shoves {
                brain = brain.first(ShoveAdjacent);
            }
            minds.push(Arc::new(brain.build()));
```

## The line

The engine owns when a mind is asked, what it is told and what becomes of the answer; the game owns the list of tactics, so what a monster is for is never the engine's opinion.
A mind knows only what the plugins the game added put in front of it, which is why a game with no stealth has minds that see on sight and a game with no combat has minds that see no sides.
Nothing a game extends this with is numbered: an action of its own arrives as a `Choice` found by type and knowledge of its own as a `Sense` found by type, so two games' additions cannot collide.
A game's own contributor goes in `PerceiveSet::Annotate`, its own answer to its own choice in `DecideSet::Game`, and neither orders itself after another crate's system function.
Two contributors in one phase never write the same list, and the sort at the head of the decision is the guard, so which one the executor ran first cannot reach a replay.
A game that decides one actor's turn itself claims that decision in `TurnSet::Decide`, and the stage never opens for it, so no contributor works for a decision nobody will make.
`Wits` are the engine's whole vocabulary for what a mind is able to do; anything finer, a pack that hunts together or a scent to follow, is a tactic and a `Sense` of the game's.
Moving, rounds and herding are senses the engine pushes itself: the engine decides how a movement or a round is kept, and the game decides which actors have one, where, and where `Idle` sits in a brain, last, after `SearchLastKnown`, and where `WalkRounds` does, below hunting and searching.
What a foreseen use is worth is the game's, through a `Valuation`, and what an effect would do is the effect's to say; the tactic only multiplies and sums, so a game whose effects foresee nothing chooses by footprint alone.

## Where it lives

`atglyph-rules` is tier 1 and has no Bevy in it: `brain.rs` is `Brain`, `Tactic`, `Decision`, `Choice` and the `Fields` trait a tactic asks for the way through, `snapshot.rs` is what an actor knows, `band.rs` the distance it wants from its foes, `valuation.rs` what a foreseen use is worth, `tactics.rs` the shipped list and `wits.rs` the capabilities.
A tactic never sees a `DijkstraMap` or an `Entity`, only a `Snapshot` and a `Fields`, so one is tested against a snapshot built by hand and `NoFields` with no `App` anywhere, and the whole priority contract is arithmetic over ids made up on the spot.
`atglyph-bevy` is tier 2 and owns the perceiving and the acting: `minds.rs` has the components, `Thinking`, `FlowFields`, `decide_minds` and `add_choice`, and `plugin.rs` fixes `DecideSet` and its five `PerceiveSet` phases, because the order the contributors run in is one decision and not six.
Each contributor lives with its own subsystem rather than here, so a subsystem added later adds a system to a phase and edits nothing in `minds.rs`.
