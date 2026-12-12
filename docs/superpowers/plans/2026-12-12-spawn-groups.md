# Spawn Groups Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** One spawn loader in the engine whose row key is the caller's word, which reads groups of several kinds led by the first written, and which can refuse bands past a deepest one.

**Architecture:** All in `crates/atglyph-rules/src/content/table.rs` (tier 1).
A group type with a `roll`, two loaders that share one row-checking pass, and `load_spawns` kept as the single-kind loader keyed `monster:`.

**Tech Stack:** Rust, serde/RON through `Names::load_list`, `rand`.

**Spec:** `docs/superpowers/specs/2026-12-12-spawn-groups-design.md`

## Global Constraints

- Tier 1: no Bevy. `#![deny(missing_docs)]`; every new public item has a doc-test that runs.
- No `HashMap`/`HashSet`; draws through `&mut impl Rng`.
- No theme words in new types, docs or constants. Doc-test names stay made up, as `load_spawns`' are (`rat`, `wolf`).
- `load_spawns` and `BandedTable`/`BandedEntry` keep their signatures and behaviour. Existing callers compile unchanged.
- Every problem in a file is reported at once, each naming its entry as `entry N (name)`. Unknown names are reported first, as today.
- One line in `CHANGELOG.md` under `## [Unreleased]`, `### Added`, for what a game now has.
- `scripts/gate.sh` passes before the commit. The commit message is one subject line in the repo's style (see `git log`), with no co-author line.

## Review Focus

- A list group with a kind that does not resolve, beside other problems in the file: every problem is reported, not only the name. Test in Task 1.
- A group whose leader's dice roll could come to 0, such as `"1d2-1"`: it is refused, because a group with no leader has nothing to place. Test in Task 1.
- `deepest` with a row exactly at it is accepted, and one past it is refused. Test in Task 1.
- A single-kind row read through the group loader is a group of one kind, carrying that kind's dice. Test in Task 1.

---

### Task 1: The group type and the loaders

**Files:**
- Modify: `crates/atglyph-rules/src/content/table.rs`
- Modify: `crates/atglyph-rules/src/lib.rs` and `crates/atglyph/src/prelude.rs` (re-export the new public items wherever `load_spawns` is re-exported)
- Modify: `CHANGELOG.md`

**Interfaces (produces):**
- `pub struct SpawnGroup<T> { members: Vec<(T, DiceRoll)> }`, non-empty, with:
  - `pub fn leader(&self) -> &T`
  - `pub fn members(&self) -> &[(T, DiceRoll)]`
  - `pub fn roll(&self, rng: &mut impl Rng) -> Vec<T> where T: Copy`: each member in written order, repeated by its roll (at least 1), so the leader comes first.
- `pub struct SpawnFile<'a> { key: &'a str, deepest: Option<i32> }`
  - `SpawnFile::keyed(key)`
  - `.deepest(n)`
  - `Default`, which is keyed `"monster"` with no deepest.
- `pub fn load_spawn_rows<D>(text, file: SpawnFile, names, defs) -> Result<BandedTable<Id<D>>, ContentError>`: one kind a row. A list group in this loader is refused with "a group of several kinds needs load_spawn_groups".
- `pub fn load_spawn_groups<D>(text, file: SpawnFile, names, defs) -> Result<BandedTable<SpawnGroup<Id<D>>>, ContentError>`: one kind or several a row.
- `load_spawns(text, names, defs)` becomes `load_spawn_rows(text, SpawnFile::default(), names, defs)`.
- The names may be bettered by the implementer if a reviewer would read the new ones as clearer. Record any rename in the report.

- [ ] **Step 1: Write the failing tests**, unit tests in `table.rs` on a made-up registry, as in the existing tests:
  - `a_row_is_keyed_by_the_callers_word`: `(item: "rat", bands: (1, 3), weight: 2)` loads with `SpawnFile::keyed("item")`. The same text keyed `"monster"` is refused.
  - `a_group_of_several_kinds_rolls_its_leader_first`: `(group: [("wolf", "1"), ("rat", "1d3")], bands: (1, 5), weight: 1)`. Over 200 rolls the first id is always wolf, rats count 1 to 3, and every count from 1 to 3 turns up.
  - `a_lone_kind_with_dice_is_a_group_of_one_kind`: `(monster: "rat", group: "1d3+1", ..)` through `load_spawn_groups` gives a group with members `[(rat, 1d3+1)]`.
  - `every_problem_in_a_group_file_is_reported`: one file with all of these, and the error lists each with its entry number:
    - both a name and a list
    - neither
    - an empty list
    - a list kind with dice `"1d2-1"`
    - bands `(5, 2)`
    - weight 0
  - `an_unknown_kind_in_a_list_is_named`: `group: [("wolf", "1"), ("wyrm", "1")]` is refused, naming `wyrm`.
  - `the_deepest_band_is_checked`: with `.deepest(10)`, bands `(1, 10)` load and `(9, 11)` is refused with a message naming 11 and 10.
  - `load_spawns_reads_as_it_did`: the existing doc-test still passes unchanged. Add no new test for this.

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p atglyph-rules table`
Expected: compile errors for the missing items.

- [ ] **Step 3: Implement.**
  - One authored-row type read by both loaders, deserialized with the caller's key. Serde cannot take a runtime field name, so read each row as a RON map or value, take the `key` field and `group` field by name, and refuse any other unknown field.
  - One function checks a row and returns its members with every problem it finds.
  - Doc-tests on `SpawnGroup`, `SpawnFile`, `load_spawn_rows` and `load_spawn_groups`.

- [ ] **Step 4: Run the tests and the gate**

Run: `cargo test -p atglyph-rules table`, then `scripts/gate.sh`
Expected: PASS, `gate: passed`.

- [ ] **Step 5: Changelog and commit**

`CHANGELOG.md`, Unreleased, Added: one line naming `SpawnGroup`, `SpawnFile`, `load_spawn_rows` and `load_spawn_groups`. It says what a game does with them: a row keyed by its own word, groups of several kinds led by the first, and a deepest band.

```bash
git add crates CHANGELOG.md
git commit -m "A spawn file's rows are keyed by the game's word, a row may be a group of several kinds led by the first, and a file may be held to a deepest band"
```
