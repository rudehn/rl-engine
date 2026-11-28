# The pack beside its detail, and the look line: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The look cursor draws a pulsing line from the player to what it is on, and the pack becomes two framed boxes (list and detail) over a dimmed map, walked with the arrows and acted on with the action keys at once.

**Architecture:** All engine work is in `crates/atglyph-ui` (`panel/inspect.rs`, `view/inspect.rs`, `panel/inventory.rs`, `layout.rs`), on branch `pack-and-look` in the worktree `rl-engine/.claude/worktrees/pack-and-look`.
Delve then pins the new engine commit and sets its two pack rectangles, in a Delve worktree on branch `pack-and-look`.

**Tech Stack:** Rust, Bevy (the engine's), the engine's `Stage` test harness (`crate::harness::Stage`), Delve's headless `KeyScriptPlugin` tests.

**Spec:** `docs/superpowers/specs/2026-11-28-pack-and-look-line-design.md` (in this worktree).

## Global Constraints

- The look line's tone is never one of the aim's three (`Tones::NOTICE`, `Tones::BAD`, `Tones::SELECT` for cells hit); default `Tones::MUTED`.
- The look line uses `pulsed(tone, index, t, palette)` from `panel/target.rs`, index 0 at the cell next to the player.
- On the lettered list a plain letter is a row's; while navigating a letter is an action's. No key means two things on one screen.
- Only the map is dimmed while the pack is up; the rail, bar and log keep their brightness.
- One pack layout: no fallback to the stacked look.
- Every commit that changes what a game sees adds one `CHANGELOG.md` line under `## [Unreleased]`; a breaking one starts `**Breaking:**` and says what a game changes.
- Engine gate before each commit: `scripts/gate.sh` (fmt, names, prelude, clippy `-D warnings`, `cargo test --workspace`, tiers). While iterating: `cargo test -p atglyph-ui <filter>`.
- Delve gate: `scripts/gate.sh` in the Delve worktree.
- No em dashes anywhere; one sentence per line in Markdown.
- Commit messages: one subject line, no co-author line naming the agent.

## Review Focus

- A pack longer than its list box, walked past the last visible row while navigating: the list scrolls to keep the highlight in view, and the detail box shows the walked-to row (test in Task 2).
- Walking past the last row while navigating wraps to the first, as the list does (test in Task 2).
- An empty pack: the list box alone, saying the empty words, the close key in its border, no detail box (test in Task 3).
- The look cursor near the edge of a scrolled map: line cells outside the viewport are skipped without panic, and the inspect panel drawn over the line covers it (test in Task 1).
- The count prompt for dropping part of a stack sits over the list box and is not dimmed (test in Task 4).

---

### Task 1: The look line

**Files:**
- Modify: `crates/atglyph-ui/src/view/inspect.rs` (`InspectView`, `collect_inspect`)
- Modify: `crates/atglyph-ui/src/panel/inspect.rs` (`InspectLayout`, `InspectPanel`, `draw_inspect`, module doc, tests)
- Modify: `CHANGELOG.md`

**Interfaces:**
- Produces: `InspectView::from: Option<Point>`, where the player stands while the cursor is up, `None` otherwise.
- Produces: `InspectPanel::line(self, tone: Option<ToneId>) -> Self`; `None` draws no line. `InspectLayout::line: Option<ToneId>`, default `Some(Tones::MUTED)`.

- [ ] **Step 1: Write the failing tests** in `panel/inspect.rs`'s tests, on the existing `staged()` stage, reading backgrounds the way `panel/target.rs`'s `bg_at` does.

```rust
/// The line runs from the player out to what is looked at, each cell on
/// the aim's pulse in the line's tone, and neither end is tinted.
#[test]
fn the_look_line_pulses_from_the_player_to_the_cursor_and_leaves_both_ends() {
    // actor 'c' at offset (3, 0); record bg of at.offset(1..=3, 0) before looking
    // press look; t = Time::elapsed_secs
    // bg(at.offset(1,0)) == pulsed(Tones::MUTED, 0, t), bg(at.offset(2,0)) == pulsed(Tones::MUTED, 1, t)
    // bg(at) and bg(at.offset(3,0)) unchanged from before
}

/// With the cursor on the player's own cell there is no line.
#[test]
fn the_look_line_is_not_drawn_with_the_cursor_on_the_player() {
    // nothing in sight; press look (the cursor starts on the player)
    // the eight cells round the player keep their backgrounds
}

/// A game may turn the line off.
#[test]
fn a_game_may_turn_the_look_line_off() {
    // InspectPanel::new(..).line(None); actor at (3,0); press look
    // bg(at.offset(1,0)) unchanged
}

/// The line is cut where the map's viewport ends, and the panel drawn
/// over the map covers it.
#[test]
fn the_look_line_stops_at_the_viewport_and_under_the_panel() {
    // move the cursor with the direction keys to a cell whose line crosses the panel's rows
    // no panic; a cell under the panel's rectangle has the panel's surface background
}
```

- [ ] **Step 2: Run them to see them fail.**
Run: `cargo test -p atglyph-ui look_line`
Expected: FAIL (no `line` method, no tint).

- [ ] **Step 3: Implement.**
Set `view.from` in `collect_inspect` from the player's position it already reads (`origin`), and clear it with the rest at the top.
Add `line` to `InspectLayout` and the builder.
In `draw_inspect`, before `map.mark`, when `layout.line` is `Some(tone)`, `view.from` is `Some(from)` and `from != view.cursor`: take `atglyph_core::line(from, view.cursor)`, drop the first and last cells, and `wash` each through `map.view()` with `pulsed(tone, i, t, &palette)`.
Say the line in the module doc's opening paragraph and in `draw_inspect`'s doc.

- [ ] **Step 4: Run them to see them pass.**
Run: `cargo test -p atglyph-ui inspect`
Expected: PASS, the existing inspect tests included.

- [ ] **Step 5: CHANGELOG and commit.**
`Added`: "The look cursor draws a line from the player to the cell it is on, pulsing outward as the aim's does, in a tone `InspectPanel::line` sets (`MUTED` by default) or turns off; `InspectView::from` says where the player stands."
Run `scripts/gate.sh`, then commit: `The look cursor draws a pulsing line from the player to what it is on`.

### Task 2: The pack walks and acts in one step

**Files:**
- Modify: `crates/atglyph-ui/src/panel/inventory.rs` (`pick`, `inventory_keys`, the row tone in `draw_inventory`, module doc, `InventoryMenu` docs, tests)
- Modify: `CHANGELOG.md`

**Interfaces:**
- Consumes: nothing from Task 1.
- Produces: `InventoryMenu::opened` keeps its name and meaning ("navigating"); no public signature changes.

- [ ] **Step 1: Change and add tests**, on the existing `carrying(n)` and `staged()` stages, using `menu(&stage) -> (usize, bool)`.

```rust
/// An arrow on the fresh list moves the highlight and starts navigating.
#[test]
fn an_arrow_on_the_list_moves_the_highlight_and_starts_navigating() {
    // carrying(3); press I; press ArrowDown  => menu == (1, true)
}

/// While navigating the arrows walk the rows, wrapping at the ends, and
/// the action keys act on the row walked to.
#[test]
fn walking_while_navigating_moves_the_row_the_action_keys_act_on() {
    // carrying(3); press I; press KeyA => (0, true); ArrowDown => (1, true); ArrowUp, ArrowUp => (2, true)
    // press the drop key => one Intent<DropItem> for item 2
}

/// A row walked to past the bottom of the list box is scrolled into view.
#[test]
fn a_row_walked_to_past_the_list_box_is_scrolled_into_view() {
    // a bag with more rows than its list box holds; press I, ArrowDown until past the last visible row
    // the highlighted row's label is on screen inside the list box
}

/// A direction bound to a letter does not walk while navigating, so the
/// use key is never also a step.
#[test]
fn a_letter_bound_direction_does_not_walk_while_navigating() {
    // bind KeyK as North in the cursor bindings; press I, KeyB, KeyK => (1, true)
}
```

Rewrite `enter_on_the_list_opens_the_row_under_the_cursor_and_uses_nothing` as `enter_on_the_list_starts_navigating_and_uses_nothing`: after `ArrowDown` the bag is already navigating on row 1; `Enter` uses the tonic.
Keep `esc_goes_back_from_an_opened_row_to_the_list_and_from_the_list_out` as it is: the toggle behaviour does not change.

- [ ] **Step 2: Run to see them fail.**
Run: `cargo test -p atglyph-ui inventory`
Expected: the new tests FAIL.

- [ ] **Step 3: Implement.**
In `pick`, a walk that moves the highlight also sets `opened`.
In `inventory_keys`, while opened and not choosing, `walked(&keys)` moves `menu.selected` over `view.rows.len()` and returns before the action keys.
In `draw_inventory`, drop the `(true, ..) => Tones::MUTED` arm: no row steps back while navigating.
Rewrite the module doc's second paragraph for the two states (the list, and navigating) as the spec's Flow says.

- [ ] **Step 4: Run to see them pass.**
Run: `cargo test -p atglyph-ui inventory`
Expected: PASS.

- [ ] **Step 5: CHANGELOG and commit.**
`Changed`: "The bag starts navigating on an arrow as on a letter, and while navigating the arrows walk the rows and the action keys act on the row walked to; no row steps back."
Gate, commit: `The bag walks with the arrows while a row is open, and an arrow on the list opens the row it moves to`.

### Task 3: The pack as two framed boxes

**Files:**
- Modify: `crates/atglyph-ui/src/panel/inventory.rs` (`InventoryLayout`, `InventoryPanel::new`, `BagIntents` count prompt rect, `hints`, `draw_inventory`, `more`, test stages and helpers)
- Modify: `crates/atglyph-ui/benches/frame.rs:79`
- Modify: `CHANGELOG.md`

**Interfaces:**
- Consumes: Task 2's flow.
- Produces: `InventoryPanel::new(list: GridRect, detail: GridRect) -> Self`; `InventoryLayout { list: GridRect, detail: GridRect, .. }` in place of `rect`.
- Produces: `fn buttons(row: &ItemRow, binds: &InventoryKeys, words: PackWords) -> Vec<(String, String)>`, `(key label, word)` in the order wear or take off, use (the use key, `binds.use_it.label()`), throw, drop, with today's exclusions (a stuck worn thing: no take-off, no drop, no throw).

Drawing, all in `draw_inventory`:
- Both rectangles are upper bounds anchored at their top-left: the list box's height is `min(list.height, rows + 2)`; the detail box's is `min(detail.height, 2 + 2 + described lines + 2)` (name, blank, `describe` lines, blank, buttons).
- List box: `frame` with the title (or the choosing prompt) and, in its bottom border, the fresh list's hint as today (`{letters} {confirm} open • {close} close`), the choosing hint while choosing, nothing while navigating.
  Rows as today, the highlighted one on `Tones::SELECT`, scrolled as today but with the whole inside for rows.
  The more-above count stays on the top border after the title; the more-below count moves to the bottom border's left, starting at `rect.x + 2`.
- Detail box, whenever a row is highlighted: `frame` with no title and `{close} back` in its bottom border while navigating, nothing otherwise.
  Inside: the row's `label` (as listed, with its count) in `Tones::TITLE`, a blank row, `describe(row, width, &layout.own)` through `print_lines`, a blank row, then the buttons on the last inside row.
  Each button is `[` and `]` in `Tones::MUTED`, the key in `Tones::TITLE`, a space and the word in `Tones::TEXT`, on `Tones::SELECT`, one cell between buttons; on the fresh list every part is `Tones::MUTED`.
  While choosing, the detail box describes the highlighted choice and has one button, `[{confirm}] choose`.
- Empty pack: the list box alone, `layout.empty` inside, `{close} close` in its border.
- A box under 12 wide or 6 tall is not drawn.
- The count prompt sits over `layout.list`.
- `hints` keeps only the list's hints; the action words move to `buttons`.

- [ ] **Step 1: Re-stage the tests.**
Every test stage builds `InventoryPanel::new(list, detail)` with the detail box directly under the list box, the same width, so the row-based `inside()` helper still reads both: `carrying(n)` and `staged()` become `new(GridRect::new(0, 0, 52, 14), GridRect::new(0, 14, 52, 16))` on a `.screen(52, 30)`; the others likewise.
`described(stage)` reads the detail box's rows from its top + 3 to the row before the buttons; `detail(stage)` reads the detail box's inside.
Footer assertions that named action keys (the `stage.row(13)` "esc back" one and the footer-word tests) read the detail box's border and buttons row instead.

- [ ] **Step 2: Write the new tests.**

```rust
/// The detail box beside the list names the highlighted thing, describes
/// it and offers its actions as buttons, live while navigating.
#[test]
fn the_detail_box_names_describes_and_offers_buttons_for_the_highlighted_row() {
    // staged(); press I, KeyE (the blade, worn)
    // detail first inside row == the blade's label; second empty
    // buttons row == "[e] unequip  [t] throw  [d] drop" in the stage's PackWords, or the engine's words; key cells in TITLE
}

/// On the fresh list the buttons are there but muted.
#[test]
fn on_the_fresh_list_the_buttons_are_muted() { /* press I; every button cell fg is MUTED */ }

/// The boxes shrink to what they hold.
#[test]
fn each_box_shrinks_to_what_it_holds() {
    // carrying(2): the list box's bottom border is on row 3; a pebble's detail box is 2+2+lines+2 tall
}

/// Choosing describes the highlighted choice with one button to choose it.
#[test]
fn choosing_describes_the_choice_with_one_choose_button() { /* a use that asks; buttons row == "[enter] choose" */ }

/// An empty pack is the list box alone, saying so, with the close key.
#[test]
fn an_empty_pack_is_the_list_box_alone() { /* no detail frame drawn; border has "esc close" */ }
```

- [ ] **Step 3: Run to see them fail.**
Run: `cargo test -p atglyph-ui inventory`
Expected: FAIL (old `new(rect)`).

- [ ] **Step 4: Implement** as the drawing list above says; update `benches/frame.rs` to two rectangles; rewrite `draw_inventory`'s doc and the module doc's paragraph on what is drawn.

- [ ] **Step 5: Run to see them pass.**
Run: `cargo test -p atglyph-ui inventory`, then `cargo test -p atglyph-ui`.
Expected: PASS.

- [ ] **Step 6: CHANGELOG and commit.**
`Changed`: "**Breaking:** `InventoryPanel::new` takes two rectangles, the list's and the detail box's, each an upper bound the box shrinks in; the detail box names, describes and offers the highlighted thing's actions as buttons. A game passes its old rectangle split in two, or `RailScreen::pack`."
Gate, commit: `The bag is two framed boxes, the list and the highlighted thing's detail with its actions as buttons`.

### Task 4: The dimmed map and `RailScreen::pack`

**Files:**
- Modify: `crates/atglyph-ui/src/panel/inventory.rs` (`draw_inventory`, tests)
- Modify: `crates/atglyph-ui/src/layout.rs` (`RailScreen`, tests)
- Modify: `CHANGELOG.md`

**Interfaces:**
- Consumes: Task 3's `InventoryLayout { list, detail }`.
- Produces: `RailScreen::pack(&self, list_width: i32, detail_width: i32, height: i32) -> (GridRect, GridRect)`: the list one cell in from the map's top and right edges, `GridRect::new(map.right() - 1 - list_width, map.y + 1, list_width, height)`, and the detail box flush to its left at the same top.

- [ ] **Step 1: Write the failing tests.**

```rust
// panel/inventory.rs, on a stage with MapViewPlugin::new(GridRect::new(0, 0, 40, 20)) and the pack inside it
/// While the pack is up the map outside its boxes is dimmed, glyphs kept,
/// and the boxes and the count prompt are not.
#[test]
fn the_map_outside_the_boxes_is_dimmed_and_the_boxes_are_not() {
    // a map cell's (glyph, fg) before and after press I: same glyph, fg mixed towards SURFACE
    // a cell inside the list box has SURFACE bg; open the drop count on a stack: its cells are not dimmed
    // a terminal cell outside the map's viewport is unchanged
}

// layout.rs
#[test]
fn the_pack_stands_in_from_the_maps_top_right_corner_with_its_detail_to_the_left() {
    // screen.pack(34, 44, 30) == (r(map.right() - 35, map.y + 1, 34, 30), r(map.right() - 79, map.y + 1, 44, 30))
}
```

- [ ] **Step 2: Run to see them fail.**
Run: `cargo test -p atglyph-ui dimmed pack_stands`
Expected: FAIL.

- [ ] **Step 3: Implement.**
At the top of drawing an open pack, when `CursorMap::view()` is `Some(map)`, for every tile in `map.tiles()` and every cell in `map.cells(tile)`, mix the cell's foreground and background towards `Tones::SURFACE` by one fraction, `PACK_DIM` (start at `0.6`, settled by eye in Task 6), keeping its glyph; then draw the boxes.
Add `RailScreen::pack`.

- [ ] **Step 4: Run to see them pass.**
Run: `cargo test -p atglyph-ui`
Expected: PASS.

- [ ] **Step 5: CHANGELOG and commit.**
`Added`: "While the bag is up the map behind it is dimmed; `RailScreen::pack` gives the bag's two rectangles, the list in the map's top right corner and the detail box to its left."
Gate, commit: `The map is dimmed behind the bag, and RailScreen::pack places its two boxes`.

### Task 5: Engine branch ready

- [ ] **Step 1:** `git fetch` is not needed (local); `git rebase main` in the worktree if `main` moved, and run `scripts/gate.sh` again if it did.
- [ ] **Step 2:** `git log --oneline main..pack-and-look` lists the four commits plus the spec and plan commit; note the head hash for Delve.

### Task 6: Delve takes the new engine

**Files:**
- Modify: `Cargo.toml` (`atglyph` `rev`), `Cargo.lock`
- Modify: `src/lib.rs` (`item_screens`, its doc)
- Test: `tests/items.rs` (or the test file that already holds pack tests)

**Interfaces:**
- Consumes: `InventoryPanel::new(list, detail)`, `RailScreen::pack`, `InspectPanel::line` from the engine head of Task 5.

- [ ] **Step 1:** In a Delve worktree on branch `pack-and-look` (`git worktree add .claude/worktrees/pack-and-look -b pack-and-look`), set `rev` to the engine head, `cargo update -p atglyph`, and read the engine `CHANGELOG.md` `Unreleased` for every other change since the old rev (`f7cff4d4`); fix what moved.
- [ ] **Step 2:** `item_screens` builds `InventoryPanel::new` from `screen.pack(list_w, detail_w, h)`, keeping `.title("Pack").called("pack").empty("Nothing.").own(OWN_BLOW)`. Start at list 32, detail 46, height 40 (the two plus the inset fit the map's 80 columns); settle by eye in Step 5.
- [ ] **Step 3: Write the headless test** through the real keys:

```rust
/// In the pack, walking down with the arrows and pressing the drop key
/// drops the thing walked to.
#[test]
fn walking_the_pack_with_the_arrows_drops_the_thing_walked_to() {
    // game(seed); give the player two known things; press I, ArrowDown, then Delve's drop key
    // the second thing is on the floor under the player, the first is still carried
}
```

- [ ] **Step 4:** Run `scripts/gate.sh`. Expected: PASS, every existing pack test included (a test that pressed an arrow then Enter still lands on the same row).
- [ ] **Step 5: By eye.** `cargo run` and `cargo run -- --tty`: open the pack, walk it, read gear comparisons for a weapon, armour and a shield, a potion and a scroll; look at a monster with `x` and `tab`.
  Check: nothing clipped or overlapping, the detail box's table fits, the map dim reads as behind without being unreadable, the look line is visible over floor and does not hide glyphs.
  Adjust Delve's widths, and if needed the engine's `PACK_DIM` or the look line's default tone (`MUTED` or `SELECT`), in their own commits with their tests.
- [ ] **Step 6:** Update `src/lib.rs`'s `item_screens` doc for the two boxes; commit: `The pack is the engine's two boxes in the map's top right, the list and the thing's detail`.
