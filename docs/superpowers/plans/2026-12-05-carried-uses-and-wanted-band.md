# Carried uses, the wanted band, and outcomes that move Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A mind scores what it carries beside its spells by one valuation, and a use that moves someone or opens cells is scored against the distance its own tactics keep.

**Architecture:** Tier 1 (`atglyph-rules`) gains the band (`Band`, `Wanted`, `Wants`, `Tactic::wants`, `Brain::wants`), the use key (`UseKey`), the new outcomes (`Impact::Moves`, `Impact::Opens`), the scoring (`band_gain`, three provided `Valuation` methods) and the ground-cell candidates in `best_foreseen_aim`. Tier 2 (`atglyph-bevy`) fills `Snapshot::wanted`, predicts carried uses, implements the new predictions on `Shove`, `Pull` and `Teleport`, hands the tactic a per-aim predictor, and offers usable things to `Scavenge`.

**Tech Stack:** Rust workspace, Bevy (atglyph-bevy only), cargo test.

**Spec:** `docs/superpowers/specs/2026-12-05-carried-uses-and-wanted-band-design.md`

## Global Constraints

- Work in a worktree made with `scripts/worktree.sh carried-uses`; never switch the main checkout's branch.
- Tier 0 and 1 crates stay Bevy-free; `scripts/check-tiers.sh` passes.
- `#![deny(missing_docs)]`; doc-tests compile and run, never `ignore`.
- Each commit runs `scripts/gate.sh` and it passes; a commit message is one subject line and, if needed, a short body.
- A change a game sees adds one line to `CHANGELOG.md` under `## [Unreleased]` in its group; a breaking one starts `**Breaking:**` and says what a game changes.
- One contributor per field of the snapshot (`crates/atglyph-bevy/src/ambiguity.rs`); `Snapshot::wanted` is written by `begin_thinking` alone.
- A prediction reads the world and rolls nothing; candidates are tried in a fixed order and ties go to the first tried.
- Every new trait method (`Tactic::wants`, `Effect::predict_at`, `Valuation::moved`, `sent_away`, `opened`) has a default, so a game's impls still compile.
- No engine rule numbers but the `StandardValuation`'s own (`STATUS_WORTH`, new `STEP_WORTH`); no `HashMap`/`HashSet`; no theme words.
- A game that opts into neither `with_carried` nor `Scavenge::uses` keeps its fingerprints, except where it casts a shove, pull or teleport ability (spec, Goals).
- Tests stay under two seconds each.

## Review Focus

1. **A wrapper tactic that does not forward `wants`.** Expect the band to survive every engine wrapper (`Leashed`, `Grounded`, `OutOfSight`); a test per wrapper in Task 1.
2. **A carried use whose item is spent or dropped between perceive and decide.** Expect the decision refused by the resolver for free, never a panic; a test in Task 3.
3. **A blink aimed toward a foe standing next to the mind.** Expect it scored nothing (a step already reaches the band), never a blink onto or through the foe; a test in Task 5.
4. **A shove at a `Steadfast` target, or into a wall.** Expect `Moves` only where the target would really end, and nothing for a steadfast one; a test in Task 4.
5. **A mind with no foe in sight and no last known foe.** Expect no ground-cell candidates and no `band_gain` worth, never a division or a panic; a test in Task 5.

---

### Task 1: The wanted band

**Files:**
- Create: `crates/atglyph-rules/src/ai/band.rs` (declared and re-exported from `ai/mod.rs` and the prelude as the crate does for `valuation`)
- Modify: `crates/atglyph-rules/src/ai/brain.rs` (`Tactic::wants`, `Brain::wants`, computed in `then` and `with_all`), `crates/atglyph-rules/src/ai/tactics.rs` (`Keep`, `MeleeAdjacent`, `FleeWhenHurt`, `Leashed`, `Grounded`, `OutOfSight`), `crates/atglyph-rules/src/ai/snapshot.rs` (`Snapshot::wanted`, set in `alone`), `crates/atglyph-bevy/src/minds.rs` (`begin_thinking`)
- Test: unit tests in `band.rs` and `brain.rs`; an `App` test in `minds.rs`

**Interfaces:**
- Produces: `pub struct Band { pub near: i32, pub far: i32 }`; `pub enum Wanted { Within(Band), Away, Anywhere }` (default `Anywhere`); `pub struct Wants { pub band: Option<Band>, pub flees_at: Option<i32> }` (default empty); `Wants::then(self, later: Wants) -> Wants` (each field the first that is set); `Wants::now(&self, wits: Wits, hp_pct: Option<i32>) -> Wanted`; `Tactic::wants(&self) -> Wants`; `Brain::wants(&self) -> Wants`; `Snapshot::wanted: Wanted`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn a_keep_on_enemies_wants_its_own_band() // Keep::enemies(6, 3).wants().band == Some(Band { near: 3, far: 6 })
#[test] fn a_keep_on_allies_wants_no_band()       // Keep::allies(4, 1).wants().band == None
#[test] fn melee_wants_to_stand_beside()          // MeleeAdjacent.wants().band == Some(Band { near: 1, far: 1 })
#[test] fn a_flight_wants_away_once_hurt()        // FleeWhenHurt { at_pct: 30, .. }.wants().flees_at == Some(30)
#[test] fn the_first_band_in_brain_order_is_the_brains() // Brain: Keep::enemies(6,3) then MeleeAdjacent -> band 3..=6; reversed -> 1..=1
#[test] fn every_wrapper_keeps_the_band_it_wraps()        // Leashed, Grounded, OutOfSight around Keep::enemies(6,3) -> 3..=6
#[test] fn a_mind_wants_away_at_or_under_its_flight()     // Wants { band: Some(1..=1), flees_at: Some(30) }.now(Wits::ANIMAL, Some(30)) == Away; Some(31) -> Within(1..=1); Wits::MINDLESS at 10 -> Within
#[test] fn a_mind_with_no_band_wants_anywhere()
```

`App` test in `minds.rs`: a mind whose brain is `FleeWhenHurt { at_pct: 50, .. }` then `MeleeAdjacent`, at full health, records `Snapshot::wanted == Within(1..=1)` through a listening tactic, and at 40% records `Away`.

- [ ] **Step 2: Run them to see them fail.** Run: `cargo test -p atglyph-rules band` and `cargo test -p atglyph-bevy wanted`. Expected: FAIL, no such types.
- [ ] **Step 3: Implement.** `Brain` stores its `Wants`, folded with `Wants::then` in brain order as tactics are added. `begin_thinking` reads the `Mind`'s brain and the thinker's health and sets `snapshot.wanted`; the ambiguity test stays green.
- [ ] **Step 4: Run them to see them pass,** and `cargo test -p atglyph-bevy ambiguity`.
- [ ] **Step 5: CHANGELOG `Added` line, gate, commit.**

---

### Task 2: Carried uses are predicted, keyed apart from abilities

**Files:**
- Modify: `crates/atglyph-rules/src/ability.rs` or `ai/valuation.rs` (where `Prediction` lives: `UseKey`), `crates/atglyph-rules/src/ai/tactics.rs` (`foreseen_worth`, `helped` take a `UseKey`), `crates/atglyph-bevy/src/ability.rs` (`predict_abilities`, `weigh_self_abilities`), test hooks at `ability.rs` ~2223
- Test: `crates/atglyph-bevy/src/ability.rs` tests

**Interfaces:**
- Consumes: `Snapshot::carried: Vec<Carried<A>>` (filled by `perceive_belongings` for `Wits::USES`).
- Produces: `pub enum UseKey<A> { Ability(AbilityId), Item(A) }` (`Copy, Eq, Debug`); **Breaking:** `Prediction<A> { key: UseKey<A>, on: A, effects: Vec<Expected> }`; `foreseen_worth(key: UseKey<A>, ...)`; `helped(snapshot, key, on)`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn a_carried_bolt_of_harm_is_predicted_on_every_foe_in_sight()   // predicted has UseKey::Item(rod) on each enemy, a Damage outcome
#[test] fn a_carried_use_is_predicted_with_its_carriers_bonus()          // EffectBonus(amount 3) on the rod -> predicted damage 3 higher
#[test] fn a_self_aimed_carried_use_that_would_do_nothing_is_dropped()   // a full-health mind carrying a self-aimed mend: no UseKey::Item prediction
#[test] fn a_carried_use_never_reaches_known_or_the_usable_abilities()   // Known and UsableAbilities unchanged by carrying the rod
```

- [ ] **Step 2: Run them to see them fail.**
- [ ] **Step 3: Implement.** `predict_abilities` also walks `snapshot.carried`, predicting each use trigger's `Effects` with `PredictCtx::new(world, bonus)`; `weigh_self_abilities` prunes self-aimed carried uses with a `Source::Trigger { on: item, moment: use }` landing. Every existing caller of `Prediction::ability` moves to `key`.
- [ ] **Step 4: Run them, and `cargo test -p atglyph-rules` and `-p atglyph-bevy`, to see them pass.**
- [ ] **Step 5: CHANGELOG `**Breaking:**` line (`Prediction::ability` is `key: UseKey`), gate, commit.**

---

### Task 3: `UseAbility::with_carried` and `Standard::uses_carried`

**Files:**
- Modify: `crates/atglyph-rules/src/ai/tactics.rs` (`UseAbility`), `crates/atglyph-rules/src/ai/standard.rs` (`Standard`, `StandardBrain::build`), `examples/tutorial` brains that write `Standard { .. }` literals
- Test: `tactics.rs` and `standard.rs` unit tests; `crates/atglyph-bevy/src/minds.rs` `App` tests

**Interfaces:**
- Consumes: `UseKey`, `Prediction.key` (Task 2).
- Produces: `UseAbility::with_carried(self) -> Self`; `Standard::uses_carried: bool` (default false).

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn a_mind_using_what_it_carries_points_its_rod_at_a_foe()            // Decision::UseItemAt { item: rod, at: foe }
#[test] fn a_mind_using_what_it_carries_mends_itself_with_a_self_use()       // hurt, foe in sight, self mend -> Decision::UseItem(draught)
#[test] fn a_better_spell_wins_over_a_weaker_carried_use_and_the_reverse()
#[test] fn without_with_carried_a_mind_ignores_what_it_carries()
#[test] fn a_standard_brain_that_uses_carried_things_has_one_use_ability_with_carried()   // caster: one "use_ability"; kind with no abilities: one, in the ability slot
#[test] fn a_carried_use_spent_before_it_lands_is_refused_for_free()        // Review Focus 2: item despawned after perceive; no panic, turn not spent
```

- [ ] **Step 2: Run them to see them fail.**
- [ ] **Step 3: Implement.** With `with_carried`, each `Carried` is a candidate beside each `Usable` (aim and mode from its `Targeting`, `SelfOnly` with none), scored by `best_foreseen_aim` with its `UseKey`, chosen as `UseItem` or `UseItemAt`; the existing chance roll covers the pool. `StandardBrain::build` builds the one `UseAbility` `with_carried` when `uses_carried` and `Wits::USES`, at `ability_chance` or always when unset.
- [ ] **Step 4: Run them, and the `standard.rs` name tests, to see them pass.**
- [ ] **Step 5: CHANGELOG `Added` line (and `**Breaking:**` for a `Standard` literal), gate, commit.**

---

### Task 4: Outcomes that move, scored against the band

**Files:**
- Modify: `crates/atglyph-rules/src/ai/valuation.rs` (`Impact`, `Valuation`, `StandardValuation`, `Weighted`), `crates/atglyph-rules/src/ai/band.rs` (`band_gain`), `crates/atglyph-rules/src/ai/tactics.rs` (`foreseen_worth` scores `Moves` and `Opens`), `crates/atglyph-bevy/src/effects/engine.rs` (`Shove::predict`, `Pull::predict`)
- Test: unit tests in `valuation.rs`, `band.rs`; `engine.rs` tests

**Interfaces:**
- Consumes: `Wanted`, `Snapshot::wanted` (Task 1).
- Produces: **Breaking:** `Impact::Moves { to: Option<Point> }`, `Impact::Opens { from: Point, to: Point }`; `Valuation::moved(&self, nearer: i32, to: Party) -> i32`, `Valuation::sent_away(&self, who: &Recipient<'_>, wanted: Wanted) -> i32`, `Valuation::opened(&self, reaches: bool) -> i32`; `pub const STEP_WORTH: i32`; `pub fn band_gain<A: Copy + PartialEq>(snapshot: &Snapshot<A>, mover: A, to: Point, can_step: &dyn Fn(Point) -> bool) -> i32`; `pub fn opens_way<A: Copy>(snapshot: &Snapshot<A>, fields: &mut dyn Fields, to: Point) -> bool`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn a_melee_mind_gains_by_closing_on_its_foe()         // me (0,0), foe (6,0), Within(1..=1): band_gain(me, (4,0)) == 4; to (5,0) -> 5
#[test] fn a_step_already_in_reach_makes_a_move_worth_nothing() // Review Focus 3: foe at (2,0), Within(1..=1), (1,0) steppable: band_gain == 0
#[test] fn a_keeping_mind_gains_by_backing_into_its_band()   // foe (1,0), Within(3..=6): to (-4,0) gains 2 (gap 2 -> 0)
#[test] fn a_fleeing_mind_gains_by_distance()                // Away, foe (2,0): to (-5,0) gains 5
#[test] fn a_foe_shoved_out_of_a_keeping_minds_band_is_a_gain() // foe moved from (1,0) to (4,0), Within(3..=6) -> gain 2
#[test] fn with_no_foe_and_no_trail_nothing_is_gained()      // Review Focus 5
#[test] fn sending_a_foe_away_is_worth_its_death_only_while_fleeing() // StandardValuation::sent_away: Away -> same as damage(foe's health); Within -> 0
#[test] fn opened_cells_are_worth_a_status_only_when_they_open_the_way()
#[test] fn weighted_forwards_moves_as_boon_and_bane()
#[test] fn a_shove_predicts_where_its_target_ends()          // Shove(2) on a target beside the user in the open -> Moves { to: two cells on }
#[test] fn a_shove_into_a_wall_predicts_the_cell_before_it()
#[test] fn a_steadfast_target_is_predicted_not_to_move()     // Review Focus 4: Prospect has no Moves
```

- [ ] **Step 2: Run them to see them fail.**
- [ ] **Step 3: Implement.** `band_gain` measures Chebyshev to the nearest foe in sight, else `snapshot.last_known`; the arithmetic is the spec's E3 list exactly. `STEP_WORTH` is set below an average hit and its doc says the scale. `Shove`/`Pull` predict with `atglyph_grid::slide::carry` over the world's footing, at the average of their cells. Match arms that were exhaustive (`worth`, `helps`) gain the two variants.
- [ ] **Step 4: Run them to see them pass.**
- [ ] **Step 5: CHANGELOG lines (`**Breaking:**` for `Impact`), gate, commit.** Fingerprints that move only because a shove or pull is now scored are re-baselined in this commit, each named in its body.

---

### Task 5: Predicting by the aim, and the cells a ground use tries

**Files:**
- Modify: `crates/atglyph-bevy/src/effects/mod.rs` (`Effect::predict_at`, `Effects::predict_at`), `crates/atglyph-bevy/src/effects/engine.rs` (`Teleport::predict_at`), `crates/atglyph-rules/src/ai/brain.rs` (`TacticCtx` gains the per-aim predictor, or the snapshot carries it; see Step 3), `crates/atglyph-rules/src/ai/tactics.rs` (`best_foreseen_aim`), `crates/atglyph-bevy/src/minds.rs` (`decide_minds` hands it over)
- Test: `tactics.rs` unit tests; `App` tests in `minds.rs`

**Interfaces:**
- Consumes: `band_gain`, `opens_way`, `Valuation::moved`/`opened` (Task 4); `UseKey` (Task 2).
- Produces: `Effect::predict_at(&self, user: &ActorView<Entity>, shape: &Footprint, ctx: &PredictCtx<'_>) -> Prospect` (default `UNKNOWN`); in tier 1, `pub trait PredictAt<A> { fn at(&self, key: UseKey<A>, shape: &Footprint) -> Prospect; }` and a no-op impl for tests and games that give none.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn a_ground_use_tries_toward_then_away_from_each_foe_nearest_first() // candidate order for foes at (3,0) and (0,5), range 6
#[test] fn a_ground_use_with_no_foe_tries_toward_the_last_known_cell()
#[test] fn the_engines_teleport_predicts_its_user_lands_where_it_stopped()
```

`App` tests (a mind `with_carried` carrying a thing whose use is the engine's `Teleport` on a `Bolt(range: 6)`, aim `Ground`):

```rust
#[test] fn a_melee_mind_blinks_toward_a_foe_it_cannot_reach_this_turn()
#[test] fn a_melee_mind_steps_rather_than_blinks_when_a_step_reaches()
#[test] fn a_keeping_mind_blinks_back_into_its_band()
#[test] fn a_fleeing_mind_blinks_away()
```

- [ ] **Step 2: Run them to see them fail.**
- [ ] **Step 3: Implement.** Keep tier 1 Bevy-free: tier 1 defines `PredictAt<A>`; `decide_minds` builds one over the world for the thinking mind and hands it to the tactic (a `TacticCtx` field `predict_at: &dyn PredictAt<A>`; every `TacticCtx` literal in the workspace and examples gains it, a `**Breaking:**` line). `best_foreseen_aim` adds the ground candidates after today's actor cells, in the spec's order, builds each footprint once, and adds `predict_at`'s prospect, scored through `band_gain`, `opens_way` and the valuation, to the per-actor worth.
- [ ] **Step 4: Run them to see them pass.**
- [ ] **Step 5: CHANGELOG lines, gate, commit.**

---

### Task 6: Picking up what it could use

**Files:**
- Modify: `crates/atglyph-rules/src/ai/snapshot.rs` (`ItemView::usable`), `crates/atglyph-rules/src/ai/tactics.rs` (`Scavenge::uses`, `Worth::Use`), `crates/atglyph-rules/src/ai/wits.rs` (`takes_things`), `crates/atglyph-rules/src/ai/standard.rs` (sets `uses` from `uses_carried`), `crates/atglyph-bevy/src/items.rs` (`perceive_belongings`), `examples/tutorial` `Scavenge { reach }` literals
- Test: `tactics.rs`, `wits.rs` unit tests; an `App` test in `items.rs` or `minds.rs`

**Interfaces:**
- Consumes: `Standard::uses_carried` (Task 3).
- Produces: `ItemView::usable: bool`; **Breaking:** `Scavenge { reach, uses: bool }`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn a_scavenger_that_uses_things_walks_to_a_usable_thing_in_reach()
#[test] fn a_scavenger_that_does_not_use_things_leaves_it_lying()      // uses: false
#[test] fn a_thing_left_alone_or_that_asks_for_another_is_never_wanted()
#[test] fn a_mind_that_uses_and_picks_up_takes_things()               // Wits::USES | Wits::PICKS_UP -> takes_things()
#[test] fn a_standard_brain_that_uses_carried_things_scavenges_for_them()
```

- [ ] **Step 2: Run them to see them fail.**
- [ ] **Step 3: Implement.** `perceive_belongings` sets `usable` by `may_use` for a mind with `USES` and `PICKS_UP`, in the lying-items loop, which now also runs for such a mind.
- [ ] **Step 4: Run them to see them pass.**
- [ ] **Step 5: CHANGELOG `**Breaking:**` line, gate, commit.**

---

### Task 7: The design pages say what is now true

**Files:**
- Modify: `docs/design/abilities.md` §6.1, `docs/design/minds.md` §7 and the `UseCarried` doc in `tactics.rs`, `docs/guide/src/systems/uses.md` and `minds.md`, `crates/atglyph-rules/src/ai/wits.rs` (`USES` doc), `docs/OVERVIEW.md` rows for the touched plugins

- [ ] **Step 1: Amend each page,** one sentence per line, no em dash: §6.1 keeps its rejection for per-actor outcomes and says why a per-aim prediction now exists and how it keeps one footprint rule; §7 says a ground-aimed carried use is now weighed by `UseAbility::with_carried` while `UseCarried` still leaves it alone; `uses.md` says foresight is read for carried uses too.
- [ ] **Step 2: Run `scripts/check-systems.py` and `scripts/check-overview.sh`;** bless each system page whose diff is only this work, after reading the diff.
- [ ] **Step 3: Gate and commit.**
