# The ability bar holds carried things Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A `Hotbar` slot holds an ability or a carried thing; a kept-use thing fills a slot by itself; a slotted thing is used through `AimUse`, shown with its charges, and saved.

**Architecture:** `Slotted` replaces `AbilityId` as what a slot holds (atglyph-bevy `hotbar.rs`); the fill system also watches the bag; atglyph-ui's hotbar keys and pack write and read `Slotted`; atglyph-save keeps a thing slot by `SaveId`.

**Tech Stack:** Rust workspace, Bevy, cargo test.

**Spec:** `docs/superpowers/specs/2026-12-07-hotbar-holds-items-design.md`

## Global Constraints

- Work in a worktree made with `scripts/worktree.sh hotbar-things`; never switch the main checkout's branch.
- `scripts/gate.sh` passes before every commit; one subject line a commit; no co-author line.
- `#![deny(missing_docs)]`; doc-tests run; docs one sentence per line in Markdown; no em dash.
- `Hotbar` changing what a slot holds is a `**Breaking:**` CHANGELOG line saying what a game changes; every change a game sees gets a CHANGELOG line.
- `docs/design/items.md` §1: a slotted thing never enters `Known`, `AbilityView` or the abilities screen.
- `HotbarRules { fill_with_kept_uses: bool }` defaults to `true`.

## Review Focus

1. **A slotted thing that is used up and destroyed (a potion slotted by hand).** Expect its slot emptied on the frame it leaves the bag, never a slot pointing at a despawned entity. Test in Task 1.
2. **A thing slotted while unknown, then learned.** Expect the row to show its true name and charges once known, with no re-slotting. Test in Task 2.
3. **A full bar when a staff is picked up.** Expect the staff unslotted and nothing displaced. Test in Task 1.
4. **A thing moved between slots by hand, then the bag changes.** Expect the fill to keep the player's arrangement. Test in Task 1.
5. **A save whose slotted thing was dropped before saving.** Expect the slot empty after load, never an error. Test in Task 3.

---

### Task 1: A slot holds an ability or a thing, and kept-use things fill it

**Files:**
- Modify: `crates/atglyph-bevy/src/hotbar.rs` (`Slotted`, `Hotbar`, `HotbarRules`, `keep_hotbars_filled`), every `Hotbar` call site the compiler names (`atglyph-ui` `panel/ability.rs`, `view/ability.rs`, `view/hotbar.rs`; `atglyph-save` `engine.rs` compiles with `Slotted::Ability` until Task 3), `crates/atglyph-bevy/src/lib.rs` and `crates/atglyph/src/prelude.rs` re-exports, `CHANGELOG.md`
- Test: `hotbar.rs` tests

**Interfaces:**
- Produces: `pub enum Slotted { Ability(AbilityId), Thing(Entity) }` (`Copy, Eq, Debug`); **Breaking:** `Hotbar(pub [Option<Slotted>; SLOTS])`, `Hotbar::slot(&mut self, what: Slotted, at: usize) -> Option<Slotted>`, `Hotbar::at(&self, i: usize) -> Option<Slotted>`, `Hotbar::fill(&mut self, known: &[AbilityId])` (keeps `Thing` slots); `pub fn Hotbar::fill_things(&mut self, carried: &[Entity], kept: impl Fn(Entity) -> bool)` (empties `Thing` slots not in `carried`; puts each `kept` carried thing not yet slotted in the first empty slot, in bag order); `#[derive(Resource)] pub struct HotbarRules { pub fill_with_kept_uses: bool }` (default true).

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn a_staff_picked_up_takes_the_first_empty_slot_and_leaves_it_when_dropped()
#[test] fn a_potion_picked_up_takes_no_slot()
#[test] fn with_filling_off_a_picked_up_staff_takes_no_slot()
#[test] fn a_slotted_thing_used_up_leaves_its_slot_empty()             // Review Focus 1: a potion slotted by hand, drunk to nothing
#[test] fn a_full_bar_leaves_a_picked_up_staff_unslotted()             // Review Focus 3
#[test] fn a_thing_moved_by_hand_keeps_its_slot_as_the_bag_changes()  // Review Focus 4
#[test] fn abilities_still_fill_and_leave_as_known_changes()          // existing behaviour, now through Slotted::Ability
```

"Kept use": the thing has a `use` trigger in `Triggers` and a `Consumable` with `when_empty == WhenEmpty::Kept`.

- [ ] **Step 2: Run them to see them fail.**
- [ ] **Step 3: Implement.** `keep_hotbars_filled` also runs on `Changed<Inventory>` and calls `fill_things` with the actor's bag; `HotbarLoaded` still holds a loaded bar until the first rebuild.
- [ ] **Step 4: Run them, and every crate's tests, to see them pass.**
- [ ] **Step 5: CHANGELOG lines, gate, commit.**

---

### Task 2: Using, slotting and showing a thing

**Files:**
- Modify: `crates/atglyph-ui/src/panel/ability.rs` (`hotbar_keys`, `menu_slot_keys`), `crates/atglyph-ui/src/panel/inventory.rs` (slot key on a picked-out row; the row shows its slot), `crates/atglyph-ui/src/view/hotbar.rs` (`HotbarRow::charges`, `collect_hotbar`), `crates/atglyph-ui/src/view/inventory.rs` (`ItemRow::slot`), the bar's drawing, `CHANGELOG.md`
- Test: `atglyph-ui` panel and view tests

**Interfaces:**
- Consumes: `Slotted`, `Hotbar::slot/at` (Task 1).
- Produces: **Breaking:** `HotbarRow { key, name, cooling, charges: Option<(u16, u16)> }`; `ItemRow::slot: Option<usize>`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn a_slot_key_on_an_aimed_thing_opens_the_cursor()          // AimUse written; the targeting cursor opens
#[test] fn a_slot_key_on_a_self_use_thing_uses_it_at_once()
#[test] fn a_slot_key_on_a_spent_thing_is_refused_and_spends_no_turn()
#[test] fn a_hotbar_key_in_the_pack_slots_the_picked_out_thing_and_its_row_says_so()
#[test] fn the_bar_shows_a_things_name_and_charges()                 // ("wand", Some((2, 3))), cooling 0
#[test] fn an_unknown_thing_on_the_bar_shows_its_disguise_and_no_charges()
#[test] fn a_thing_learned_while_slotted_shows_its_true_name_and_charges() // Review Focus 2
#[test] fn the_abilities_screen_never_lists_a_slotted_thing()
```

- [ ] **Step 2: Run them to see them fail.**
- [ ] **Step 3: Implement.** `hotbar_keys` writes `AimUse { user, item }` for `Slotted::Thing` (in `AimAsk`), `AimAt` for `Slotted::Ability`, and says "Nothing on N." for an empty slot. The pack's hotbar key is read only with a row picked out and no count prompt up.
- [ ] **Step 4: Run them to see them pass.**
- [ ] **Step 5: CHANGELOG lines, gate, commit.**

---

### Task 3: Saving a thing slot, and the pages

**Files:**
- Modify: `crates/atglyph-save/src/engine.rs` (`AbilityState`, `SavedSlot`, `of`, `restore`, `EngineSave::capture/restore` pass the remap), `crates/atglyph-bevy/src/hotbar.rs` module doc, `docs/guide/src/systems/abilities.md` and `uses.md`, `docs/OVERVIEW.md` hotbar lines, `CHANGELOG.md`
- Test: `atglyph-save` engine tests

**Interfaces:**
- Consumes: `Slotted` (Task 1).
- Produces: `pub enum SavedSlot { Ability(AbilityId), Thing(SaveId) }`; `AbilityState::hotbar: Vec<Option<SavedSlot>>`; `AbilityState::of(world, entity, remap: &EntityRemap)`, `restore(&self, world, entity, remap: &EntityRemap)`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn a_saved_run_keeps_a_thing_on_the_bar_where_the_player_put_it()
#[test] fn a_slot_whose_thing_was_not_saved_comes_back_empty()    // Review Focus 5
#[test] fn a_save_written_before_things_could_be_slotted_still_loads_its_abilities()
```

- [ ] **Step 2: Run them to see them fail.**
- [ ] **Step 3: Implement,** saving a thing by `remap.saved(entity)` and restoring by `remap.entity(id)`, as `Leader` is (`crates/atglyph-save/src/run.rs`); an older save's ability list loads (an untagged serde form or the crate's version rule, whichever `Versioned` allows); amend the hotbar module doc ("a slot only names an ability") and the guide pages.
- [ ] **Step 4: Run them, `scripts/check-overview.sh`, to see them pass.**
- [ ] **Step 5: CHANGELOG line, gate, commit.**
