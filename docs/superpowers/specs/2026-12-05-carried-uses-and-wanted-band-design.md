# Carried uses, the wanted band, and outcomes that move

A mind that picks up a thing it could use scores that use beside the abilities it knows, by one valuation, and a use that moves someone or opens the ground is scored by how much nearer it leaves the mind to the distance it wants.
Asked for by [Delve](https://github.com/rudehn/delve)'s staffs and wands, its design `docs/superpowers/specs/2026-12-03-staffs-and-wands-design.md`, changes E1, E2, E3 and E5.
The ability bar holding a carried item (E4) and looks as data (E6) are specs of their own.

## Intent

A monster that finds a staff of lightning, a staff of blinking or a wand that sends its target away should use it as a player would, and choose between it and its own spells by the same arithmetic.
Today it cannot: carried things are scored by `UseCarried`, which knows only whether a thing mends and whose aim is meant for foes, and leaves a use aimed at the ground alone, since no tactic has reasoned about where it carries anyone (`docs/design/minds.md` §7).
And no effect that moves someone predicts anything, so `UseAbility` scores a shove or a blink as nothing.

The design is three layers, each knowing one thing:

1. an effect predicts what changes, with no notion of who wants it;
2. each mind has one wanted band, read from the numbers its own tactics were given;
3. one scoring turns a change into worth against that band.

Adding a movement effect is its prediction; adding a tactic that keeps a distance is the band it states; neither touches the other.

## Goals

- A carried thing's use is scored with the abilities a mind knows, by `UseAbility`, through the same predictions and the same `Valuation`, and chosen as `Decision::UseItem` or `Decision::UseItemAt`.
- An effect that moves its user or its target, or opens cells, predicts it, and the prediction is scored against the mind's wanted band.
- A mind that can use things picks up a thing whose use it could make.
- Nothing reaches `Known`, the abilities screen or `AbilityView`: an item's use stays the item's (`docs/design/items.md` §1).
- A game that opts into none of E2 and E5 plays as before, except that a shove, a pull or a teleport its minds cast is now scored by where it carries someone rather than as nothing (E3 is engine-wide: those effects scored nothing before, a defect, not a choice); its fingerprints may move only where such an ability is cast (my call).

## Non-goals

- A utility AI: tactics stay an ordered list, and scoring decides only which use to make.
- The ability bar holding an item (E4) and data-driven looks (E6).
- Retiring `UseCarried`: it stays, for the games that place it.

## Anti-goals

- AI written per effect or per item: a rule of the shape "if a blink and a melee mind, blink toward" fails the design.
- A rule number the engine chose: the band comes only from numbers a game gave its tactics, and the worth of a cell gained is the `StandardValuation`'s, as its `STATUS_WORTH` is, replaceable by a game's own valuation.

## Constraints

- Tier 0 and 1 stay Bevy-free: the band, the keys and the scoring live in `atglyph-rules`.
- One contributor per field of the snapshot (`crates/atglyph-bevy/src/ambiguity.rs`).
- A prediction reads the world and rolls nothing; ties go to the first tried.
- Every new trait method has a default, so a game's `Effect`, `Tactic` and `Valuation` still compile.
- A breaking change to a public type is a `**Breaking:**` line in `CHANGELOG.md`.

## Approaches

How an effect predicts a change that depends on the cell it is aimed at (blinking lands where it was aimed; tunneling opens cells, whoever stands there) was weighed three ways.

- **A per-aim prediction for the effects that need one (chosen).** A new `Effect` method with a default of nothing; only effects that move their user or open cells write it. Every other effect keeps the per-actor path.
- **Per-actor predictions only, guessing a destination.** No reversal of `docs/design/abilities.md` §6.1, but a blink at an empty cell and a tunnel could never be scored, so a mind would never use them.
- **A tactic per movement item.** The per-effect AI the anti-goals rule out.

`abilities.md` §6.1 rejected predicting per aim because it would copy the tactic's footprint rule into the contributor.
The chosen approach keeps that: the contributor still predicts per actor, and the per-aim method is called by the tactic itself, on the footprint it already computes for each cell it tries, so there is still one footprint rule.
§6.1 is amended to say so.

## The design

### E1: the wanted band

`atglyph-rules`:

- `pub struct Band { pub near: i32, pub far: i32 }`, cells, `near <= far`, `far` may be `i32::MAX` for "no farther than it can get".
- `pub enum Wanted { Within(Band), Away, Anywhere }`: what distance from its foes a mind wants this turn.
- `pub struct Wants { pub band: Option<Band>, pub flees_at: Option<i32> }`: what a brain states, before this turn's health is known.
- `Tactic::wants(&self) -> Wants`, default nothing. `Keep` with `on: Station::Enemies` states `Band { near: no_closer_than, far: keep_within }`; `MeleeAdjacent` states `Band { near: 1, far: 1 }`; `FleeWhenHurt` states `flees_at: Some(at_pct)`. `Leashed`, `Grounded` and `OutOfSight` forward it.
- `Brain::wants(&self) -> Wants`, worked out when the brain is built (`then`, `with_all`), in brain order: the first band any tactic states is the band, and the first `flees_at` is the flight. Brain order is priority, so an archer's `Keep` before its `MeleeAdjacent` gives the archer's band, as its turn would.
- `Snapshot::wanted: Wanted`, filled by `begin_thinking` alone from the mind's brain and its health: `Away` when it has a `flees_at`, `Wits::FLEES`, and health at or under it; else `Within(band)`; else `Anywhere`.

No tactic changes how it moves: the band is read from the tactics' own numbers, so walking and scoring cannot disagree.

### E2: carried uses in `UseAbility`'s pool

- `pub enum UseKey<A> { Ability(AbilityId), Item(A) }`.
- **Breaking:** `Prediction<A>` keys by `key: UseKey<A>` in place of `ability: AbilityId`.
- `predict_abilities` also predicts each `Snapshot::carried` use, through its `use` trigger's `Effects::predict` with `PredictCtx::new(world, bonus)`, the carrier's `EffectBonus`; `weigh_self_abilities` prunes a self-aimed carried use by `would_act` on a `Source::Trigger` landing, as it does an ability's.
- `UseAbility::with_carried(self) -> Self` opts a mind's casting into its carried uses; without it `UseAbility` plays as today.
- `Standard` gains `uses_carried: bool` (default false). When true and the kind's wits have `Wits::USES`, the standard chain's `UseAbility` is built `with_carried`; a kind with no abilities still gets the one `UseAbility`, in the same place, at `ability_chance` or, when that is unset, whenever its scoring finds a use worth something. A caster never gets two (my call). With it, each `Carried` is a candidate beside each `Usable`, its aim and mode from its `Targeting` (a use with none is `SelfOnly`), scored by `best_foreseen_aim`, keyed by `UseKey`, and chosen as `Decision::UseItem` for a self use or `Decision::UseItemAt` otherwise. The chance `UseAbility` already rolls covers the whole pool.
- A carried use is never added to `Known`, `UsableAbilities`, `AbilityView` or the abilities screen.
- `UseCarried`'s mending when hurt, with no foe in sight and no chance rolled, is not folded in: a game that wants it keeps placing `UseCarried` beside a `with_carried` mind (my call).
- `docs/design/minds.md` §7 and `docs/guide/src/systems/uses.md` say what effects foresee is now read for carried uses that `UseAbility` weighs.

### E3: outcomes that move, and opened cells

- `Impact` gains `Moves { to: Option<Point> }`, the one it lands on carried to a cell, or far off and out of reach when `None`, and `Opens { from: Point, to: Point }`, the cells along that line made passable. **Breaking** for a game that matches `Impact` exhaustively.
- Per actor, as now: `Shove` and `Pull` predict `Moves { to }` on their target from the user's and target's positions and the average of their cells, carried by the pure `atglyph_grid::slide::carry` over the world's footing, and nothing on a `Steadfast` target.
- Per aim, new: `Effect::predict_at(&self, user: &ActorView<Entity>, shape: &Footprint, ctx: &PredictCtx<'_>) -> Prospect`, default `Prospect::UNKNOWN`. The engine's `Teleport` returns `on_user: Moves { to: shape.landing }`. A game's own effect writes it the same way: a blink, `Moves` to the last free cell; a tunnel, `Opens`; a sending away, `Moves { to: None }` on its target per actor.
- `best_foreseen_aim` calls `predict_at` for each cell it tries, through a `PredictAt` the Bevy layer hands the tactic beside the snapshot, and adds it to the per-actor worth. A footprint with no actor in it is scored by `predict_at` alone, which is how a blink at an empty cell is weighed.
- The cells tried for a use aimed at the ground (my call), after the actor cells tried today, in this order so ties stay deterministic: for each foe in sight, nearest first, then the mind's last known foe cell when none is in sight, the cell its line toward that foe reaches at the use's range, and the cell straight away from that foe at the use's range, each clipped to the map. That is at most two footprints a foe, never every cell in range, and it is the two directions a band can want: toward and away. A blink toward a foe stops short of the body; a tunnel toward a foe behind a wall opens that wall.
- `Valuation` gains provided methods, each with the `StandardValuation`'s default (all my calls):
  - `fn moved(&self, nearer: i32, to: Party) -> i32`: worth of `nearer` cells gained toward the band by the mover, `Myself` or `Foe`; `STEP_WORTH` a cell, and nothing for an ally or a neutral moved.
  - `fn sent_away(&self, who: &Recipient<'_>, wanted: Wanted) -> i32`: a foe carried far off and out of reach (`Moves { to: None }`); while the mind is `Away` it is worth what killing the foe would be, its health as damage to a foe, since the threat is gone; otherwise nothing, since the mind wanted the fight.
  - `fn opened(&self, reaches: bool) -> i32`: `STATUS_WORTH` when the mind could not walk to its band before and the opened line lets it, nothing otherwise; an `Opens` is on the user's half, for `Myself`.
  `Weighted` forwards all three, a move of its own and cells opened counting as a boon and a foe moved or sent away as a bane.
- `band_gain(snapshot, mover, to) -> i32`, in `atglyph-rules`, the arithmetic (my calls):
  - distance is Chebyshev to the nearest foe in sight, or to the last known foe cell when none is, as `Keep::enemies` measures;
  - `Within(band)`: the gap is how far the distance is outside `near..=far`, nought inside; `nearer` is the gap before minus the gap after, for the mind moving, and the gap after minus before, negated, for a foe moved;
  - `Away`: `nearer` is the gain in distance to the nearest foe;
  - `Anywhere`: nought;
  - a self-move is worth nothing when some cell `can_step` allows beside the mind already lies in the band, so a blink never stands in for a step.
- Reaching for `Opens` (my call): the mind can walk to its band when `Fields::on_foot` from it to the cells of its band round the nearest foe answers; the opened line lets it when that walk is missing and `to`, the far end of the line, is within the band or has such a walk. No search with hypothetical walls is made.

### E5: picking up what it could use

- `ItemView` gains `usable: bool`, filled by `perceive_belongings` for a mind with `Wits::USES` and `Wits::PICKS_UP`, by the same `may_use` rule `Belongings::carried` applies, so a thing whose use asks for another thing, or that is `LeftAlone`, is never wanted.
- `Scavenge` gains `pub uses: bool`; when true it wants such a thing (`Worth::Use`), fetched as a missile is, by `Decision::PickUp`. **Breaking** for a `Scavenge { reach }` literal. `Standard`'s `uses_carried` sets it, so only an opted-in kind walks to usable things (my call).
- `Wits::takes_things` counts `USES | PICKS_UP`, so a standard brain gives such a mind `Scavenge`.

## Testing

- Unit, in `atglyph-rules`: `Brain::wants` across brain orders and wrappers; `Snapshot::wanted` by health; `band_gain` for a melee mind, a keeping archer and a fleeing mind; `StandardValuation::moved` and `opened`; `Weighted` forwarding.
- `App`, in `atglyph-bevy`: a mind with `with_carried` and a bolt-of-harm item uses it on a foe in reach; prefers its own spell when the spell scores higher, and the item when it does; a melee mind with a blink item blinks toward a foe it cannot reach this turn and steps when it can; a keeping mind blinks back into its band; a fleeing mind blinks away; a mind with a shove spell shoves a foe out of its way by the band; a mind with no `with_carried` ignores what it carries; a `USES | PICKS_UP` mind walks to a usable thing in reach and takes it.
- Every existing fingerprint unmoved for a game that opts into nothing; the ambiguity test passes with `wanted` written by `begin_thinking` alone.

## Left to the builder

- The exact name of the Bevy-side `PredictAt` handle and how it reaches the tactic, as long as tier 1 stays Bevy-free and the tactic computes each footprint once.
- `STEP_WORTH`'s value, set so a cell gained is worth less than a hit of average damage in the tests' terms, and said in its doc.
- The CHANGELOG lines and the guide and design pages the gate's checks name.
