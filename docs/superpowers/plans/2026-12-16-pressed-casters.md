# Pressed Casters Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A monster that keeps its distance casts while it is chased, uses an escape spell when it is cornered, and strikes when it can do neither.

**Architecture:** A switch on the engine's `Standard` chain puts `UseAbility` ahead of a `Keep` that only steps where it gains ground, with the full `Keep` after the attacks.
`UseAbility` gains an escape rule ahead of its scoring, for a mind too near its foe with no step that gains ground, aimed by a search of every cell in reach.
The game turns the switch on, gives the lich blink, and tunes its feeding with a split mend weight.

**Tech Stack:** Rust, Bevy 0.19 (in `atglyph-bevy` only), RON content.

**Spec:** `docs/superpowers/specs/2026-12-16-pressed-casters-design.md`

## Global Constraints

- Engine work: `/Users/nathanrude/Development/rl-engine/.claude/worktrees/pressed-casters`, branch `pressed-casters`.
- Game work: `/Users/nathanrude/Development/dungeon-crawler-pressed-casters`, branch `pressed-casters`, made in Task 1.
- Read each repo's `AGENTS.md` before touching it.
- `scripts/gate.sh` prints `gate: passed` before every commit, in the repo committed to.
- Engine rules stay in tier 1 (`atglyph-rules`), no Bevy there, no `HashMap`, no theme words in types, docs or constants.
- The number of random draws a chain makes does not change.
- One `CHANGELOG.md` line per engine change under `## [Unreleased]`; a new public struct field or a renamed one is marked `**Breaking:**` and says what a game changes.
- The game uses only atglyph's public API; `cargo tree -d` shows no second `bevy`.
- No em dashes anywhere; one sentence per line in Markdown; no `Co-Authored-By` line in commits.
- Never push, tag or merge without Nate's word.
- With the switch off, every chain is what it is today, tactic by tactic.

## Review Focus

1. A caster walled in by its own minions, not by rock: it counts as cornered and blinks out. (Task 2)
2. The only open neighbour is a diagonal between two walls, which the move resolver refuses: the caster counts as cornered rather than standing frozen. (Task 2)
3. Two foes, one on each side: a landing clear of one but beside the other is not clear. (Task 2)
4. Someone the caster cannot see stands on the best landing: the next best cell is used, not a wasted turn. (Task 2)
5. A caster held in place beside its foe, with an escape ready: it casts something else or strikes, and never spends the turn on nothing. (Task 2)

## Files

| File | What changes |
|---|---|
| engine `crates/atglyph-rules/src/ai/tactics.rs` | `Keep::gains_only`, `UseAbility::leaves_walking`, the escape rule and its landing search |
| engine `crates/atglyph-rules/src/ai/standard.rs` | `Standard::keep_after_abilities` and the order it gives |
| engine `crates/atglyph-rules/src/ai/valuation.rs` | `mend` split into `mend_self` and `mend_ally` |
| engine `crates/atglyph-bevy/src/effects/engine.rs`, `src/lib.rs` | `Teleport` public |
| engine `docs/design/minds.md`, `docs/design/abilities.md`, `CHANGELOG.md` | the reasons and the notes |
| game `src/monsters.rs`, `src/main.rs`, `assets/*.ron` | the switch, the weights, blink |
| game `src/tests/blink.rs`, `chase.rs`, `drain.rs`, `raised.rs` | the behaviour through the real turn loop |
| game `docs/bestiary.md`, the monster spells spec | how the casters now play |

---

### Task 1: Reproduce it in the game

**Files:**
- Modify: game `Cargo.toml`, `assets/abilities.ron`, `src/main.rs` (from the stash)
- Create: game `src/tests/blink.rs` (from the stash), `src/tests/chase.rs`

**Interfaces:**
- Produces: `chase.rs` with `fn chased(kind: &str, from: i32, n: usize) -> Vec<Pressed>` and `struct Pressed { act: Act, before: i32, after: i32 }`, the gaps in cells just before the player's step and just after the monster's action.

This task commits nothing: its tests fail by design, and the gate must pass before a commit.
Task 6 finishes and commits it.

- [ ] **Step 1: Make the game's worktree** with `git -C /Users/nathanrude/Development/dungeon-crawler worktree add -b pressed-casters /Users/nathanrude/Development/dungeon-crawler-pressed-casters main`, and in it set the patch to `atglyph = { path = "../rl-engine/.claude/worktrees/pressed-casters/crates/atglyph" }`.
- [ ] **Step 2: Bring in the stash** with `git stash apply stash@{0}` in the new worktree (never `pop` or `drop`), and check `mod blink;` is declared once in `src/main.rs`'s tests.
- [ ] **Step 3: Write `src/tests/chase.rs`**, declared beside `mod blink;`.
  `chased` lays the kind `from` cells ahead of a sturdy player on an open line with room behind the monster (`alone_on_a_line`, `along`, `watch`), then `n` times has the player step one cell straight toward it with a movement key, or wait when already beside it, until the monster has acted once more.

```rust
/// Chased across open floor, the necromancer casts whenever a spell is
/// ready and steps back when none is, and never stands idle.
#[test]
fn a_chased_necromancer_casts_and_steps_back_between() {
    a_chased_caster_casts_between_steps("necromancer", 3);
}

/// So does the lich, which lets the player one cell nearer.
#[test]
fn a_chased_lich_casts_and_steps_back_between() {
    a_chased_caster_casts_between_steps("lich", 2);
}

fn a_chased_caster_casts_between_steps(kind: &str, from: i32) {
    let all = chased(kind, from, 7);
    let casts = all.iter().filter(|p| p.act.cast.is_some()).count();
    assert!(casts >= 2, "it casts while chased: {all:?}");
    assert!(casts < all.len(), "and steps too: {all:?}");
    for p in all.iter().filter(|p| p.act.cast.is_none()) {
        assert!(p.after > p.before - 1, "with nothing ready it steps back: {all:?}");
    }
}
```

  The comparison is `before - 1` because the player's own step closes one cell between the two readings; a turn on which the player waited beside it compares with `before`, so record `before` after the player's step instead if that reads more simply, and assert `after > before`.
- [ ] **Step 4: Run** `cargo test chase` and `cargo test blink`.
  Expected: both chase tests FAIL with no casts; `a_cornered_lich_blinks_out_of_reach` and `blink_never_lands_on_a_wall_or_a_monster` FAIL; the other two blink tests PASS.
  If a chase test fails for another reason, fix the test until it fails for want of a cast.
- [ ] **Step 5: Record** the failing output in the task report. Leave the changes uncommitted.

---

### Task 2: The escape rule

**Files:**
- Modify: engine `crates/atglyph-rules/src/ai/tactics.rs` (`UseAbility`, `best_foreseen_aim`, beside `ground_aims`), `CHANGELOG.md`
- Test: the `tests` module of the same file

**Interfaces:**
- Produces, all private to `tactics.rs`:
  - `fn step_gains<A: Copy>(ctx: &TacticCtx<'_, A>) -> bool`
  - `fn pressed<A: Copy>(ctx: &TacticCtx<'_, A>) -> Option<Band>`, the band it wants when pressed
  - `fn best_landing<A: Copy + PartialEq>(key: UseKey<A>, pointing: Targeting, band: Band, ctx: &TacticCtx<'_, A>) -> Option<(Point, bool)>`, the cell, and whether its landing is an escape

What each decides:

- `step_gains`: the mind's `wanted` is `Within(band)`, and some cell beside it passes `steps_to`, so a diagonal squeezing between walls does not count, and lies on the ground `Keep` would keep to by the `Moving` sense, and changes the distance to the nearest foe the way the band asks: farther for a mind nearer than `band.near`, nearer for one beyond `band.far`.
  False within the band, and for any other `wanted`.
  Distance is Chebyshev to the nearest of every foe in sight, or the last known cell when none is, as `band::foes` gives; make that `pub(crate)`.
- `pressed`: `Within(band)`, distance under `band.near`, and not `step_gains`.
- `best_landing`: only for `Aim::Ground`.
  Candidates are the cells within `reach(mode)` of the mind, inside `ctx.bounds`, other than its own, that pass `can_step`.
  Sorted by `(band.gap(d), no clear line to the nearest foe, -d, y, x)`, `d` being the distance to the nearest foe, and the clear line measured as `Keep` measures its own.
  The first whose `ctx.lands` shape `ctx.predict_at` foresees as `Impact::Moves { to: Some(that cell) }` on the user, at any chance, is the answer; it is an escape when `band.holds(d)` and that effect's chance is 100.
- In `UseAbility::evaluate`, after the chance is drawn and before scoring: when `pressed`, take the use whose `best_landing` is an escape, the best by the same sort key among several, and the first known on a tie.
  `CastWeights` and the `Valuation` are not asked.
- In `best_foreseen_aim`, a pressed mind's `best_landing` cell is tried after the `ground_aims`, so one that only comes nearer its band is scored as any other aim.

- [ ] **Step 1: Write the failing tests**, each a mind at the top left of a walled arena (walls by `can_step`, `blocks_shot` and `blocks_burst`), `wanted` `Within(Band { near: 2, far: 6 })`, a blink of `Bolt { range: 6 }` aimed at `Ground` foreseen by the existing `Blinks`, and, where named, a bolt foreseen to do `Impact::Damage(900)`:

| Test | Set up | Asserts |
|---|---|---|
| `a_cornered_mind_escapes_ahead_of_a_stronger_use` | in the corner, foe diagonally beside, bolt and blink known | the blink, at a cell 2 to 6 from the foe |
| `a_mind_with_a_step_that_gains_ground_does_not_escape` | open floor, foe beside, `near` 2 and again `near` 3 | the bolt |
| `an_escape_looks_past_the_cell_straight_away` | corner, with the straight-away cells walled and one side open | a cell along the open side |
| `an_escape_keeps_its_foe_in_a_clear_line_before_it_goes_farther` | a hidden cell farther than a clear one | the clear one |
| `an_escape_never_lands_on_a_wall_a_body_or_a_cell_it_may_not_stand_on` | property over `seeds`-style random walls, bodies and refused cells | every aim passes `can_step`, holds nobody, and `lands` there |
| `a_mind_walled_in_by_its_allies_escapes` | allies on every other neighbour, blocking steps but not flights | the blink |
| `a_lone_diagonal_between_walls_is_no_step_away` | the one free neighbour squeezes between two walls | the blink |
| `a_landing_beside_a_second_foe_is_not_clear` | two foes; the farthest cell from the nearer is beside the other | a landing 2 or more from both |
| `a_landing_foreseen_to_fail_is_passed_over_for_the_next` | a predictor that answers `Impact::Nothing` for the best cell, as for a body unseen | the next best cell |
| `a_held_mind_with_an_escape_ready_uses_something_else` | `can_step` false everywhere, bolt and blink | the bolt |
| `an_uncertain_blink_is_weighed_and_not_taken_first` | the blink foreseen at chance 50, with the bolt | the bolt |
| `a_running_mind_and_one_with_no_band_choose_as_before` | `Wanted::Away`, then `Wanted::Anywhere`, in the corner with bolt and blink | the bolt |

- [ ] **Step 2: Run** `cargo test -p atglyph-rules escape` and the other names. Expected: FAIL, the bolt chosen or no blink found.
- [ ] **Step 3: Implement** the three functions and the two call sites above. Doc comments say why escape is a rule: a cell is priced at one point of health, and any price is beaten by a big enough use.
- [ ] **Step 4: Run** `cargo test -p atglyph-rules` and `cargo test -p atglyph-bevy blink`. Expected: PASS, every existing blink test unchanged.
- [ ] **Step 5: CHANGELOG**, under `Changed`: a mind too near its foe with no step that gains ground uses a ready use certain to carry it into its band, ahead of every other, aimed at any cell in reach.
- [ ] **Step 6: Gate and commit**: "A cornered mind uses a ready escape ahead of every other use, aimed at any cell in reach".

---

### Task 3: The order

**Files:**
- Modify: engine `crates/atglyph-rules/src/ai/tactics.rs` (`Keep`, `UseAbility`), `crates/atglyph-rules/src/ai/standard.rs`, `CHANGELOG.md`
- Modify: engine `crates/atglyph-bevy/src/minds.rs:3483,3517` (the two `Keep` literals)
- Test: the `tests` modules of `tactics.rs` and `standard.rs`

**Interfaces:**
- Consumes: `step_gains` from Task 2.
- Produces:
  - `Keep { .., pub gains_only: bool }`, false in every constructor, and `pub fn gaining(self) -> Self`
  - `UseAbility { .., pub leaves_walking: bool }`, false in `new`, and `pub fn leaving_walking(self) -> Self`
  - `Standard { .., pub keep_after_abilities: bool }`, false in `NONE`

What each decides:

- `gains_only`: backing off tries the steps that widen the gap and not those that only hold it. Closing a wide gap, the band, and `watch` are unchanged.
- `leaves_walking`: while `step_gains`, a move of the user's own is worth nothing above nought.
  Do it by wrapping the valuation, outermost over `Weighted`, with a private one that passes every method through and answers `moved(n, Party::Myself)` with the inner answer's minimum with nought.
- `keep_after_abilities`, in `build`: `first`, flee, `before_attacks`, the ability tactic `leaving_walking`, `Keep::enemies(..).gaining()`, melee, shoot, throw, flee when it flees after, `Keep::enemies(..)`, then scavenge onward as today.
  Only a kind with `keep_away` in a chain with `keep_away` gets `leaving_walking`; any other kind's brain is the same with the switch on or off.

- [ ] **Step 1: Write the failing tests.**

```rust
#[test]
fn a_chain_that_keeps_after_its_abilities_casts_then_steps_back_then_strikes_then_sidesteps() {
    let chain = Standard { keep_after_abilities: true, ..EVERY };
    let brain: Brain<u32> = chain.brain(capable()).before_attacks(Hover).build();
    assert_eq!(
        names(&brain),
        ["flee_when_hurt", "hover", "use_ability", "shadow", "melee_adjacent", "shoot_at_range", "throw_at_range", "shadow", "scavenge", "hunt", "search_last_known", "idle"]
    );
}
```

  Also in `standard.rs`:
  - `fleeing_after_the_attacks_comes_before_the_last_keep`: with both switches, `flee_when_hurt` sits between `throw_at_range` and the second `shadow`.
  - `a_kind_that_keeps_no_span_is_the_same_whichever_way_the_keep_goes`: names equal with the switch on and off for `Repertoire { keep_away: None, ..capable() }`, and a brawler of that kind with a foe 8 off still blinks to it.

  In `tactics.rs`:
  - `a_gaining_keep_steps_only_where_it_gains_ground`: in the open it gives the step `Keep` gives; against a wall where only a sideways step is open it gives `None`, and the plain keep still sidesteps.
  - `a_use_that_leaves_walking_does_not_blink_where_a_step_gains`: band 3 to 6, foe beside, open floor, `None` with blink alone; band 2 to 6, foe 9 off, `None`; and with no step that gains toward the far foe, the blink.
- [ ] **Step 2: Run** `cargo test -p atglyph-rules`. Expected: FAIL to compile for want of the fields.
- [ ] **Step 3: Implement**, with the module docs of `standard.rs` giving both orders, and `before_attacks`'s doc saying where it falls in each.
- [ ] **Step 4: Run** `cargo test -p atglyph-rules` and `cargo test -p atglyph-bevy minds`. Expected: PASS.
- [ ] **Step 5: CHANGELOG**, under `Added`, one line per field, each ending with its `**Breaking:**` literal note.
- [ ] **Step 6: Gate and commit**: "A chain may cast before it steps back, stepping back only where that gains ground".

---

### Task 4: Teleport on its own, and the two mend weights

**Files:**
- Modify: engine `crates/atglyph-bevy/src/effects/engine.rs:493`, `crates/atglyph-bevy/src/lib.rs:129`, `crates/atglyph-rules/src/ai/valuation.rs`, `crates/atglyph-rules/src/ai/tactics.rs:3335,3344,3346`, `docs/guide/src/systems/abilities.md:138`, `CHANGELOG.md`
- Test: `valuation.rs` tests, and a test beside `Teleport`

**Interfaces:**
- Produces: `atglyph::ecs::Teleport`; `CastWeights { harm, mend_self, mend_ally, boon, bane }`, each `u32`, a hundred by default.

- [ ] **Step 1: Write the failing tests.**

```rust
#[test]
fn a_mend_is_weighed_apart_on_the_mind_itself_and_on_an_ally() {
    let hurt = at(5, 10);
    let heal = |weights: CastWeights, to| Weighted::new(&StandardValuation, weights).heal(300, to, &hurt.recipient());
    let even = CastWeights::default();
    let kind = CastWeights { mend_ally: 200, ..even };
    assert_eq!(heal(kind, Party::Ally), 2 * heal(even, Party::Ally));
    assert_eq!(heal(kind, Party::Myself), heal(even, Party::Myself));
    let selfish = CastWeights { mend_self: 200, ..even };
    assert_eq!(heal(selfish, Party::Myself), 2 * heal(even, Party::Myself));
    assert_eq!(heal(selfish, Party::Ally), heal(even, Party::Ally));
}
```

  And `a_game_registers_teleport_alone`: an app with `EffectsPlugin` and `add_effect::<crate::Teleport>()` only builds an ability naming `Teleport`, and refuses one naming `Shove`.
- [ ] **Step 2: Run** them. Expected: FAIL to compile.
- [ ] **Step 3: Implement**: `pub struct Teleport` exported in the list at `lib.rs:129`; `mend` replaced everywhere, `Party::Myself` reading `mend_self` and every other party `mend_ally`.
- [ ] **Step 4: Run** `cargo test -p atglyph-rules` and `cargo test -p atglyph-bevy effects`. Expected: PASS.
- [ ] **Step 5: CHANGELOG**: `Added` for `Teleport`; `Changed`, `**Breaking:**`, for the weights, saying a game that wrote `mend` writes `mend_self`, `mend_ally` or both.
- [ ] **Step 6: Gate and commit**: "Teleport is registered on its own, and a kind weighs mending itself and its allies apart".

---

### Task 5: The engine's design notes

**Files:**
- Modify: engine `docs/design/minds.md` (sections 9 and 11), `docs/design/abilities.md` (section 6)

- [ ] **Step 1: Write**, in the documents' own style:
  - minds section 9: the new order, why a game asks for it, why the keep is in it twice, and the two rejected approaches from the spec with their reasons.
  - minds section 11, at line 265: the effect is not refused, but a mind never chooses it, since `can_step` answers no for every cell while it is held.
  - abilities section 6: the escape rule, why it is not a price, where it is aimed, and why walking is left to the keep in the new order alone.
- [ ] **Step 2: Gate and commit**: "The design notes say how a pressed caster chooses".

---

### Task 6: The game's casters

**Files:**
- Modify: game `src/monsters.rs` (`CHAIN` and its doc, `Weights`), `src/main.rs`, `assets/monsters.ron` (header and lich), `assets/abilities.ron` (header and blink), `src/tests/drain.rs`, `src/tests/raised.rs` and `src/tests/saving.rs` if they shift
- Commit with: `src/tests/blink.rs`, `src/tests/chase.rs` from Task 1

**Interfaces:**
- Consumes: `Standard::keep_after_abilities`, `atglyph::ecs::Teleport`, `CastWeights::{mend_self, mend_ally}`.

- [ ] **Step 1: Change the feed tests first.**
  In `the_lich_feeds_its_skeleton_at_half_health_or_worse`, leave the figures as they are.
  Replace `a_hurt_lich_drains_the_player_before_it_feeds` with `a_hurt_lich_feeds_a_failing_skeleton_until_it_is_badly_hurt_itself`, its cases `(skeleton, lich, fed)`:

```rust
[
    (5, 45, true),
    (5, 44, false),
    (3, 40, true),
    (3, 39, false),
    (1, 32, true),
    (1, 31, false),
]
```

  These come from the engine's scoring at 200: a feed of `n` is worth `n * (100 + missing%) * 2 - 1.5 * n`, against a drain's 7 and what it mends the lich.
  If a case next to its turning point differs by one health from this, pin what the engine gives and say so in the report; if it differs by more, stop and report.
  In `a_kind_s_traits_and_weights_are_put_on`, the wight writes `mend_ally: 200`.
- [ ] **Step 2: Make the changes.**
  - `CHAIN` gains `keep_after_abilities: true`, and its doc gives the new order.
  - `Weights` has `mend_self` and `mend_ally` in place of `mend`.
  - `main.rs` drops the stash's `add_engine_effects()` and registers `Mend`, `Inflict`, `Harm` and `Teleport` by name, with a comment in the file's style.
  - `monsters.ron`: the lich is `spells: ["raise dead", "drain life", "death bolt", "blink"]` and `cast_weights: (mend_ally: 200)`; the header documents both weights and that a caster casts before it steps back.
  - `abilities.ron`: the header lists `Teleport`, and blink's comment says what the spell does and no longer how the engine scores it.
- [ ] **Step 3: Add** to `blink.rs`, for the game's own lich rather than the test kind:
  - `the_lich_cornered_with_its_spells_cooling_strikes`: in the corner, every spell on cooldown, its first act is a blow, and over enough acts one lands and leaves the player `chilled`.
  - `the_lich_walks_in_rather_than_blink`: the player 9 cells off in its sight, no blink cast while it closes to 6.
  - Update the module doc, which says the game's own lich comes later.
- [ ] **Step 4: Run** `cargo test`. Expected: PASS, the four stashed blink tests and both chase tests included. For any other test that shifts, say in the report why the new number is right before pinning it.
- [ ] **Step 5: Gate**, then check `cargo tree -d` shows no second `bevy`.
- [ ] **Step 6: Commit**: "The lich blinks out of a corner, and a chased caster casts between its steps".

---

### Task 7: The game's documents, and playing it

**Files:**
- Modify: game `docs/bestiary.md:92-131`, `docs/superpowers/specs/2026-12-14-monster-spells-design.md` ("What waits for the engine", "Engine pressure", the drain life paragraphs), `README.md` if it describes the casters

- [ ] **Step 1: Bestiary.**
  Both casters: pressed, it casts whenever a spell is ready and steps back when none is, so each cast is the player's opening.
  The lich: it knows blink, and uses it only when no step gains ground; its touch lands when it is cornered with nothing ready; its feeding is as Task 6's tests pin it.
- [ ] **Step 2: The spec.** Remove "A cornered caster never blinks", "Keeping off silences a caster" and "One weight for every mend" from the pressure list, remove blink from what waits, and bring the lich's spell list and weights up to date. Leave the duel outlook and the saves by raw id.
- [ ] **Step 3: Play it** in the text terminal with `cargo run -- --tty`, reaching each caster with the cheat menu: chase a necromancer across open floor, chase a lich into a corner, and stand back from one with a hurt skeleton beside it. Record what was seen in the report, and stop if anything looks wrong.
- [ ] **Step 4: Gate and commit**: "The bestiary and the spec say how a pressed caster plays".

---

### Task 8: Landing, each step on Nate's word

- [ ] **Step 1:** Rebase both branches on their `main`, and run both gates again if anything landed.
- [ ] **Step 2: Ask Nate** whether to merge both branches locally. On a yes, merge the engine, set the game's patch path back to `../rl-engine/crates/atglyph` in its own last commit with the gate passed, and merge the game.
- [ ] **Step 3:** Drop the game's `stash@{0}` once its work is on `main`, after checking it is still the blink stash. Remove both worktrees and delete both branches.
- [ ] **Step 4: Ask Nate** whether to release: the engine's documentation pass (`docs/RELEASING.md`), push, one tag, then one game commit that moves the pin and drops the patch.
