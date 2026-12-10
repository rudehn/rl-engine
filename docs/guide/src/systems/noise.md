<!-- documents:
     plugins: NoisePlugin
     files: crates/atglyph-rules/src/ai/hearing.rs
            crates/atglyph-rules/src/ai/awareness.rs
            crates/atglyph-rules/src/ai/tactics.rs
            crates/atglyph-bevy/src/noise.rs
            crates/atglyph-bevy/src/plugin.rs
            crates/atglyph-bevy/src/minds.rs
            crates/atglyph-bevy/src/stealth.rs
            crates/atglyph-bevy/src/turn.rs
            crates/atglyph-bevy/src/combat.rs
            crates/atglyph-bevy/src/doors.rs
            crates/atglyph-bevy/src/items.rs
            crates/atglyph-bevy/src/effects/engine.rs
            crates/atglyph-bevy/src/props.rs
            crates/atglyph-bevy/src/status.rs
            crates/atglyph-ui/src/view/nearby.rs
            crates/atglyph-ui/src/panel/nearby.rs
     fingerprint: 4b52ad55 -->

# Noise

A sound is made on a cell, floods once from it, and is over.
Walls stop it, a closed door muffles it, open ground spends a step of its loudness per step walked, and every listener it still reaches within its own reach goes to look at the place it came from.
A listener hears a place, never a who: it cannot tell a friend's footsteps from an enemy's, and whether it sees anything when it arrives is the ordinary sight and notice roll.
The engine writes the noise of its own actions and a game writes the rest, as one message, heard one way.

## Turning it on

`NoisePlugin::new(NoiseRules { step, strike, door, landing, door_muffle, asleep_pct, wake_pct })` is the whole of turning it on, and the rules have no defaults, because how loud a step is, is balance.
`door_muffle: Muffle::Steps(n)`, `asleep_pct: 100` and `wake_pct: 100` hear as the engine did before any of the three was a rule.
A loudness of zero makes no noise at all, which is how a game leaves one of the engine's four sources out without leaving the plugin out.
It chains `make_engine_noise`, `resolve_noise` and `wake_on_noise` in `TurnSet::Listen`, which sits after `TurnSet::React`: a noise a game writes answering the pass is heard in the same pass whichever way the executor ran the two, so a replay cannot tell a game's sound from the engine's.
`age_heard` goes in `DecideSet::Notice`, beside stealth's own aging, so a sound and a sighting grow stale at one point in a turn, and `follow_heard` in `PerceiveSet::Annotate`, where a mind's knowledge is filled in.
It declares `depends_on::<CorePlugin>` and nothing else: the `Thinking` it annotates, the `Stepped` the move resolver writes and the `DoorEvent` a door writes are all `CorePlugin`'s.
It registers `DamageEvent` and `ItemEvent` itself, because a game may have added neither combat nor items, and then those queues stay empty rather than panicking a reader.
It registers the `Noise` effect as well, so content that makes a sound loads exactly when the game can hear one.
`wake_on_noise`, last in that chain, wakes whoever heard a noise while asleep on `wake_pct` a turn: one roll a whole turn of the clock however many sounds and passes it held, so a fight's every blow is not another chance and a fast sleeper and a slow one wake alike.
A hundred wakes it at the first sound and draws nothing, nought sleeps through every sound, and anything between draws from a stream of its own, so only then does the plugin ask for a `Seed`.
A sleeper that wakes has the sound in mind and goes to look; one that sleeps on forgets it, since it is not on its way anywhere.
The system lives beside the other two that wake a sleeper, in `status.rs`, since only this plugin knows when a noise reached someone.
Without the plugin nothing is heard however close it is made, a `Hearing` on an actor sits there doing nothing, and a sleeper wakes to harm and sight alone.

## The model

`Hearing(HearingStats)` is the component, and an actor without one is deaf, which is how every actor behaved before noise existed.
`HearingStats` is three numbers: `threshold`, the whole steps of loudness that must still be on a sound when it arrives, zero hearing it to the last step it carries; `memory`, the turns it goes on looking before it forgets, six when a content file leaves it out; and `reach_pct`, how far it hears in percent of a sound's loudness, so keen ears at 200 hear a sound of eight sixteen steps off, a hundred when a content file leaves it out.
A sleeper hears `asleep_pct` of its own reach, rounded down, which `NoiseRules::reach_pct` works out; one woken earlier in the pass hears as the awake do.
`Hearing` requires `Heard(Awareness)`, so a listener is ready to remember the moment it is spawned, and what it remembers is stealth's own `Awareness`: `Alert { at, stale_turns }` is exactly "heard something there, this many turns ago", and a second type with those two variants would be a second thing to keep true.
`Footfall(i32)` is one actor's steps in place of `NoiseRules::step`, heavier for something that clatters and zero for something that pads.
`MakeNoise { at, loudness, sound, maker }` is a sound made this pass, `loudness` in whole steps of how far it carries over open ground.
The engine reads `maker` for one thing only, that its maker does not hear it: its own step is the one sound a listener knows the source of, and without that a listener walking toward a fight hears its own foot louder than the fight and forgets the fight for it.
`NoiseHeard { listener, at, sound, maker, left }` is written for every listener a sound reached, the player included, and `left` is how much of that listener's reach of it was still on it when it arrived, in hundredths of a step, so the same shout arrives louder next door than across a deck, and louder to keen ears than to dull ones.
`SoundId` is interned by `Sounds`, the engine's four first as `Sounds::STEP`, `STRIKE`, `DOOR` and `LANDING`; a game declares its own with `app.add_sound("shout")` and finds it again by name with `Sounds::get`, so there is no closed list of what can make a noise.
`SoundNames` puts every sound declared so far in scope where content is loaded, `registries.names().sounds(&sounds)`, since a sound is interned while the app is built and is not in `Registries`; the engine's prop loader chains it on itself, and a game with noise chains it wherever it builds its items' or abilities' effects.
`Noise { sound, loudness }` is the effect content makes a sound with, `(kind: "Noise", args: (sound: "blast", loudness: 14))`: one `MakeNoise` by the landing's user where a projectile stopped, else where it was aimed, one sound however wide the burst, and a sound nobody declared or a `loudness` below one refused at load.
`make_engine_noise` writes those four: every `Stepped` the move resolver let through, at the cell stepped to; one sound per attacker per pass however many strikes its `DamageEvent`s carried, at the attacker's cell, with damage that has no attacker making none; a `DoorEvent` opened or closed, at the door; and an `ItemEvent::Thrown` where the thing came to rest.
A door that shuts by itself once its doorway empties writes no `DoorEvent`, so it makes no sound: nobody closed it.
`resolve_noise` then floods each one.
It skips a noise no listener on this map, its maker aside, could hear in a straight line at its own reach, and otherwise floods it once as far as the farthest of those listeners could still hear it, so a whisper floods a handful of cells; what lies outside the loaded window stops it as a wall does.
The flood is a `SoundFlood`, kept as `Earshot` and reused by every sound so hearing allocates nothing once it has grown, eight-way with a diagonal only where both cells beside it carry sound, as a mover's corner rule is, and a diagonal step costing 141 hundredths.
What a cell does to a sound is `hearing::carries`, a `SoundCell` read off flags a tile already has rather than a field of its own: what a thrown thing passes, sound passes as `Open` ground at a step; what stops one and opens is a `ClosedDoor`; anything else that stops one is a wall and stops sound.
A closed door does what `door_muffle` says, the same for every listener: `Muffle::Steps(n)` makes it a step and `n` more to pass, and `Muffle::Halves` halves what is left of the sound, so a sound of 20 with 18 left at a door has 9 left in it and carries 9 steps beyond, and a second door halves what the first left.
`SoundFlood::left_at` is what a listener at a cell has left, its reach less the way's cost and halved once a door, by the way that leaves the most, and `heard` asks whether that reaches its threshold; `left_after` is the same over open ground, a reach in percent less what the way cost.
`earshot(map, at, loudness, ear, asleep, rules)` is every cell where a listener hearing by `ear` would be told of a sound made at `at`, by the same flood and the same rule, for a game drawing how far a sound carries; walls are never among them.
Listeners are told in row and column order, and one that heard several in a pass keeps the one `hearing::loudest` picks, the most left with a tie to the earlier cell in row-major order, so neither the order they were written in nor an entity's number can change where it goes.
Every listener is told, but only a listener that is not the player has its `Heard` set: the player's turn is the game's, so the engine says what was heard and decides nothing about it.
`follow_heard` offers what the mind holding the turn heard to `Thinking::offer_trail`, unless that mind can see the cell, in which case it forgets it, because seeing the place is having looked and that is what ends a search that arrived.
Stealth offers its lost trails to the same place, the freshest offer becomes `Snapshot::last_known` with ties to the lower cell, and so which contributor ran first cannot reach a tactic.
`NoiseRunning` answers whether the plugin was added at all, asked of a marker only the plugin inserts rather than of the components or the messages, since `Hearing` brings a `Heard` with it whether or not anything will ever fill it and a view registers `NoiseHeard` for itself.

## Using it

A game's own noise is the same message the engine writes, so an alarm is a `MakeNoise { at, loudness, sound, maker }` written where its sounder stands, its `sound` one the game declared in `Sounds`, and whoever is in earshot hears it by the engine's rules and nothing else.

And what the engine's own actions cost is one constant, handed to the plugin as it is added: `NoisePlugin::new(NoiseRules { step: 0, strike: 10, door: 0, landing: 0, door_muffle: Muffle::Steps(3), asleep_pct: 100, wake_pct: 100 })` is a place loud enough that only a blow or a shot carries, ten steps, where a shut door takes three off anything that passes it and a sleeper hears as far as it would awake and wakes at the first sound.

## The line

The engine decides how far a sound carries and who it reaches; a game decides what is worth making a sound about, and how loud.
A thing that makes a sound where it lands, a grenade or an alarm plate, says so in its content through `Noise` rather than in a system of the game's, so its loudness sits in the file beside what else it does and its thrower, as its maker, does not hear it.
A listener is told a place, and the engine tells it nothing about what happened there: `sound` and `maker` ride along for a game's own reactions and the engine reads neither, except to spare a listener its own.
Hearing and stealth are two levers that never read each other: `Stealth`'s `quiet`, or under `StealthPlugin::by_range` a `StealthRange`, is how hard you are to see and `Footfall` is how loud you are to walk, and all hearing does for noticing is bring a monster close, where the notice roll is likely to land.
What follows a sound is a tactic reading `last_known`: `SearchLastKnown` walks to the place, `Keep::enemies` keeps station on it once nothing is in sight and `Hover` holds while it is remembered, each of them only for a mind whose `Wits` hold `SEARCHES`, so a mind without the wit, or with none of those tactics in its brain, hears the sound and does nothing with it.
Nothing here persists between turns: a noise never outlives the pass it was made in, so there is no field to step and nothing to save, and `Heard` is lost on load the way awareness is, which is a monster on its way to look at a sound forgetting it.
A game that adds the plugin and authors no `Hearing` anywhere hears nothing at all, which is the right way round and the likely first report.
What the player reads off it is `Alert::Searching` on a nearby row: something on its way to a noise that has not seen you, named in the game's own words through `AlertWords`, and the same reading stealth gives something on its way to where it lost you to the unseen.
How keen an ear is, `reach_pct` and `threshold`, is the game's per kind, and how sleep dulls it and how surely a sound wakes, `asleep_pct` and `wake_pct`, the game's for the whole game.
Per-weapon loudness and per-tile deadening are not here: a knife and a pistol are both `strike`, and a thick carpet is a `TileProps` field on the day a game asks for one.

## Where it lives

`atglyph-rules` is tier 1 and has no Bevy in it: `ai/hearing.rs` has no world in it: the stats, what a cell does to a sound, the `Muffle`, the `SoundFlood` over a closure asking what each cell does, what is left after a walk, whether that reaches a threshold, which of several a listener goes to and whether a sleeper wakes, so the property the whole subsystem rests on, that a sound of loudness `n` reaches a threshold of zero at exactly `n` steps and not one more, is proved with no `App` under it, as is what a halving door leaves.
`ai/awareness.rs` is where `Awareness` lives, shared with stealth, so a heard place and a lost subject go stale by one state machine and a panel reading either reads one type.
`atglyph-bevy` is tier 2 and owns where a sound goes: `noise.rs` is the plugin, the components, the messages, `earshot`, the resolving of each sound and the two systems that reach into a mind's turn, and it asks `hearing::carries` what each cell does to a sound rather than deciding that itself.
`plugin.rs` fixes `TurnSet::Listen` between the pass's reactions and its record, which is the one ordering decision that makes a game's noises and the engine's indistinguishable in a replay.
