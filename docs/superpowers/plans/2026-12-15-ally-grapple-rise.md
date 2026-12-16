# Ally aims, a grappling status, and remains that rise: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `Aim::Ally` means allies only beside a new `Aim::AllyOrSelf`, a status can grapple its holder in place, and remains can rise after a number of turns unless a hostile is on them, each from data and each surviving a save.

**Architecture:** The aim split is in `atglyph-rules`' ability relations and every reader of `Aim`.
The grapple is one `StatusDef` flag, checked by one rule shared by `resolve_moves` and `resolve_swaps`, ended by a pass beside the held-status pass, and seen by minds through `can_step`.
The rise is a `Rising` component on a body, ticked on the player's map, revived through the existing `revive`, scattered by a hostile on the cell, and drawn on the rail's "Of note" row as work is.

**Tech Stack:** Rust, Bevy 0.19, the engine's own crates (`atglyph-rules`, `atglyph-bevy`, `atglyph-ui`, `atglyph-save`).

**Spec:** `docs/superpowers/specs/2026-12-15-ally-grapple-rise-design.md`

## Global Constraints

- Work in a worktree made with `scripts/worktree.sh ally-grapple-rise`, never on the main checkout's branch; do not push, tag or merge (Nate merges locally when it is done).
- `scripts/gate.sh` passes before every commit; each commit that changes what a game sees adds one `CHANGELOG.md` line under `## [Unreleased]` in its group, a breaking one starting `**Breaking:**`.
- Documentation pages (`docs/guide`, `docs/OVERVIEW.md`) are brought up at the release pass, not here; design pages (`docs/design/remains.md`, a status section) are updated in the task that changes them.
- A game that writes none of the new fields changes by nothing, except the `Ally` rename.
- Nothing names a zombie, a skeleton or haste.
- Randomness only from the engine's streams; a status turn is 100 of the clock's time.
- No em dashes; doc comments in the engine's style.
- Dungeon Crawler (`/Users/nathanrude/Development/dungeon-crawler`) builds against this worktree through its `[patch]`; it is changed only in the last task.

## Review Focus

- **A grappled player presses a key every turn:** each refused move costs no time and says why once per press, never a flood, and attacking the grappler still works. Test in Task 3.
- **The grappler dies on the same pass it grapples:** the grapple never outlives it, and the player is not left frozen. Test in Task 3.
- **The player stands on the bones when they are due:** the player is hostile, so the bones scatter rather than rise into the player's cell. Test in Task 4.
- **Bones under an ally or a closed-off cell:** a rise waits, and does not revive onto an occupied cell or into a wall. Test in Task 4.
- **An old save with statuses:** a save written before sources were saved still loads, its statuses with no source. Test in Task 2.

---

### Task 1: `Aim::Ally` for allies only, and `Aim::AllyOrSelf`

**Files:**
- Modify: `crates/atglyph-rules/src/ability.rs` (`Aim`, `wants`, `hits`, `worth_aiming_at`, the RON names), `crates/atglyph-bevy/src/ability.rs` (~550, ~625), `crates/atglyph-ui/src/view/target.rs` (~139, ~506), `crates/atglyph-ui/src/panel/ability.rs` (~280), every example and test that writes `Ally` meaning the user too, `CHANGELOG.md`
- Test: beside each in its own `tests` module

**Interfaces:**
- Produces: `Aim::Ally` (an ally, never the user) and `Aim::AllyOrSelf` (today's `Ally`), written `Ally` and `AllyOrSelf` in a RON ability.

- [ ] **Step 1: Write the failing tests**
  - `an_ally_aim_never_counts_its_user`: `Aim::Ally.hits(None, true)` is false; `Aim::AllyOrSelf.hits(None, true)` is true; `Aim::Ally.hits(Some(Relation::Allied), false)` is true.
  - `an_ally_aim_is_not_worth_its_hurt_user`: `!Aim::Ally.worth_aiming_at(None, true, true, None)`; `Aim::AllyOrSelf.worth_aiming_at(None, true, true, None)`.
  - In the bevy crate, `an_ally_boon_with_no_ally_in_reach_is_not_cast`: a mind knowing an `Ally` boon and alone does not cast it, and with an ally in reach casts it on the ally.
  - In the ui crate, the targeting cursor offers the user only for `AllyOrSelf`, and the ability panel says "at an ally" and "at an ally or yourself".
  - The existing `Aim::Ally` tests (`ability.rs` ~1001-1029) move to `AllyOrSelf` unchanged.
- [ ] **Step 2: Run them to see them fail** (`cargo test -p atglyph-rules ally`, compile error on `AllyOrSelf`).
- [ ] **Step 3: Implement** the variant and every reader; grep the workspace and `examples/` for `Ally` in RON and Rust and move each that means the user too.
- [ ] **Step 4: Run them to see them pass**, then `scripts/gate.sh`.
- [ ] **Step 5: Commit** with the changelog line `**Breaking:** \`Aim::Ally\` no longer counts the user; write \`AllyOrSelf\` where an ability means the user too.`

### Task 2: A status keeps its source across a save

**Files:**
- Modify: `crates/atglyph-save/src/run.rs` (`EntityState` statuses, ~566-575, capture and restore), `CHANGELOG.md`
- Test: `crates/atglyph-save` tests

**Interfaces:**
- Produces: a continued status has the `source` it had, mapped through the save's entity map; a save without sources reads with `source: None`.

- [ ] **Step 1: Write the failing tests**
  - `a_status_keeps_its_source_across_a_continue`: an actor with a status put on by another actor, saved and continued, has that status with `source` naming the continued other actor.
  - `a_status_whose_source_is_gone_continues_with_none`: its source despawned before the save; continued, `source` is `None`.
  - `a_save_written_before_sources_loads`: a fixture save string in the old shape (`statuses: [("chilled", 2)]`) loads with the status and no source.
- [ ] **Step 2: Run them to see them fail.**
- [ ] **Step 3: Implement**: store each status's source as the save's own entity reference beside its name and turns, `#[serde(default)]` so older saves read; held statuses keep theirs the same way.
- [ ] **Step 4: Run them to see them pass**, then `scripts/gate.sh`.
- [ ] **Step 5: Commit** with the changelog line under `Fixed`: a continued status keeps who put it on.

### Task 3: A grappling status

**Files:**
- Modify: `crates/atglyph-rules/src/status.rs` (`StatusDef.grapples`, the loader's `grapples: true`, `put` taking over the source on a refresh only when `grapples`), `crates/atglyph-bevy/src/turn.rs` (`resolve_moves`), `crates/atglyph-bevy/src/bump.rs` (`resolve_swaps`), `crates/atglyph-bevy/src/status.rs` (the pass that ends a grapple), `crates/atglyph-bevy/src/minds.rs` (`can_step` false for the grappled), `crates/atglyph-ui/src/narrate.rs` (the line), `CHANGELOG.md`
- Test: beside each

**Interfaces:**
- Consumes: Task 2's saved source.
- Produces: `StatusDef::grapples: bool`; `pub fn grappled_by(statuses: &ActiveStatuses, defs: &Registry<StatusDef>) -> Option<u64>` (or the engine's equivalent name) used by both resolvers; a refusal the narrator tells as "{source} holds you." (`Phrase` named in the engine's style).

- [ ] **Step 1: Write the failing tests**
  - Rules: `a_grappling_status_loads_and_takes_over_its_source_on_a_refresh` (a status file with `grapples: true`; a second `apply` with another source moves the source; a non-grappling status keeps its first source, as today).
  - Bevy, through the real turn loop: `a_grappled_actor_cannot_step_or_swap` (every direction and a swap with an ally refused, clock unmoved); `a_grappled_actor_still_attacks_and_waits`; `a_grapple_ends_when_its_source_dies_leaves_or_is_not_beside_it` (three cases, each ending the pass it happens); `a_grapple_with_no_source_holds_nothing`; `a_grappler_dying_the_pass_it_grapples_frees_the_held` (Review Focus); `a_grappled_mind_chooses_no_step` (a fleeing grappled monster attacks or waits).
  - UI: `a_refused_move_says_who_holds_you`, once per refused press.
  - Save: `a_grapple_continues_with_its_grappler`.
- [ ] **Step 2: Run them to see them fail.**
- [ ] **Step 3: Implement** one shared check used by both resolvers; the ending pass beside where a held status ends when its holder is not worn; `can_step` returning false for every cell while grappled.
- [ ] **Step 4: Run them to see them pass**, then `scripts/gate.sh`.
- [ ] **Step 5: Commit** with the changelog line under `Added`: `grapples: true` on a status holds its holder in place while its source stands beside it.

### Task 4: Remains that rise

**Files:**
- Modify: `crates/atglyph-bevy/src/remains.rs` (`LeavesRemains::rising(turns: u16)`, `Rising { done: u16, needed: u16 }`, the tick, `Rose { body }`, `Scattered { body, by }`), its save capture, `docs/design/remains.md` (a section on rising), `CHANGELOG.md`
- Test: `remains.rs` tests, through the real turn loop

**Interfaces:**
- Produces: `LeavesRemains::rising(turns)`; `Rising` on a body; messages `Rose { body }` and `Scattered { body, by }`; a rise sends `Revived` as every revival does.

- [ ] **Step 1: Write the failing tests**
  - `a_body_rises_after_its_turns`: a kind with `rising(5)` killed, 5 player turns waited, it stands with its twin's most health, `Rose` and `Revived` sent; at 4 it is still remains.
  - `a_hostile_on_the_cell_scatters_it`: stepped onto, and separately placed there by a relocate; `Scattered` sent, `Rising` gone, it stays remains past its turns.
  - `the_player_on_the_bones_when_they_are_due_scatters_them` (Review Focus).
  - `a_friendly_actor_on_the_cell_delays_the_rise`: due while an ally stands there, it waits without counting, and rises the turn the cell is free; it never revives into an occupied or blocking cell.
  - `a_rise_does_not_count_off_the_players_map`.
  - `a_rise_continues_its_count`: saved at 2 of 5 and continued, it rises 3 turns later.
  - `a_body_revived_by_a_game_loses_its_rise`.
- [ ] **Step 2: Run them to see them fail.**
- [ ] **Step 3: Implement**, ticking once per 100 of clock time on the player's map, reviving through `revive`.
- [ ] **Step 4: Run them to see them pass**, then `scripts/gate.sh`.
- [ ] **Step 5: Commit** with the changelog line under `Added`: remains may rise after a number of turns unless a hostile is on them.

### Task 5: A rising body on the rail, and its words

**Files:**
- Modify: `crates/atglyph-bevy/src/remains.rs` (`RemainsPlugin::rising_word(word)`), `crates/atglyph-ui/src/view/nearby.rs` (a thing row carries the rise as `WorkRow` does), `crates/atglyph-ui/src/panel/nearby.rs` (the word and the bar), `crates/atglyph-ui/src/narrate.rs` ("You scatter the {name}."), `CHANGELOG.md`
- Test: `panel/nearby.rs` and `narrate.rs` tests, rendered to text

**Interfaces:**
- Consumes: Task 4's `Rising` and `Scattered`.
- Produces: an "Of note" row drawn `% skeleton bones  reassembling ██░░░` (the bar `min(needed, 5)` cells, filled by `done` in proportion); `RemainsPlugin::rising_word`.

- [ ] **Step 1: Write the failing tests**: `a_rising_body_shows_its_word_and_bar` at 0, 2 and 4 of 5, and at 3 of 10 (the bar scaled to 5 cells); the row fits the panel width and clips the name before the bar; `a_scattering_is_told` for the player and not for a monster.
- [ ] **Step 2: Run them to see them fail.**
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run them to see them pass**, then `scripts/gate.sh`.
- [ ] **Step 5: Commit** with the changelog line under `Added`.

### Task 6: Dungeon Crawler builds against the branch

**Files:**
- Modify: `/Users/nathanrude/Development/dungeon-crawler/Cargo.toml` (`[patch]` path to `../rl-engine/.claude/worktrees/ally-grapple-rise/crates/atglyph` while this branch is open), only in a game worktree (`git worktree add ../dungeon-crawler-part-2 -b monster-spells-2`)

- [ ] **Step 1:** In the game worktree, point the patch at this engine worktree, run the game's `scripts/gate.sh`, and expect `gate: passed` with no game change (the game writes no `Ally`).
- [ ] **Step 2:** If anything fails, the engine is at fault unless the game wrote `Ally`; fix it in the engine.
- [ ] **Step 3:** Commit the patch path in the game worktree; the game's part 2 plan continues on that branch.
