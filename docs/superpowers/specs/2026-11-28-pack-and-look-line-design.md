# The pack beside its detail, and a line to what is looked at

Asked for by the Delve player and owner, 2026-11-27.
Built in `atglyph-ui`; Delve takes it by moving its `rev`.

## Intent

Two UI improvements, both about reading the map and the pack at a glance.

1. When the look cursor (`x`, then `tab` through the nearby list) is on something, draw a line from the player to it that pulses outward, as the aim already does for a shot or a throw.
2. Make the pack (`InventoryPanel`) look and work like Brogue's item menu.
   What the owner likes about Brogue's is the look, and the flow: walk the list up and down and press the action key you want, with no separate step to open a row.

## Goals

- The look cursor draws a pulsing line from the `@` to the cell it is on.
- The pack is two framed boxes side by side over a dimmed map: the list, and a detail box for the highlighted row.
- Walking the list with the arrows keeps the detail box on the highlighted row, and the action keys act on that row at once.

## Non-goals

- Mouse support. The engine reads no mouse anywhere; the buttons are drawn, not clicked.
- Verb-first commands from the map (Brogue's "Throw what?" lists). Delve already has its own `f`/`v` and the engine's `AimUse` choosing.
- The ground screen, the container screen, the trade screen and the ability menu. They keep their look.
- Prose descriptions written per item. The detail box shows the lines `describe` already writes.

## Anti-goals

- A key that means two things on one screen. The engine's rule stands: on the lettered list a letter is a row's, and while navigating a letter is an action's.
- The look line reading as an aim. It must never wear the aim's flight, hit or out-of-reach colours.
- Two looks for the pack to maintain. There is one layout.

## Constraints

- Delve uses only the engine's public API (Delve's `CLAUDE.md`), so all of this is engine work, released by a new commit Delve pins.
- The engine's rules for UI hold: a view holds no cursor, panels draw in `PresentSet`, colours are palette tones.
- The look cursor's ticks stay ASCII (browser builds draw with Bevy's built-in font).

## Approaches

1. **In the engine (picked).**
   The inspect panel draws the line with the aim's own pulse; the inventory panel gets the new flow and layout; Delve moves its `rev` and sets the two rectangles.
   Every game on the engine gets the same pack, and Delve stays on the public API.
2. In Delve.
   Delve draws its own line and replaces the engine's bag with a copy of its 3,000 lines.
   Dropped: it breaks the public-API rule and the copy would drift from the engine.
3. File issues on `rl-engine` and wait.
   Dropped: the owner owns both repos and wants it now.

## The look line

- Drawn by the inspect panel (`panel/inspect.rs`) while the look cursor is up and not on the player's own cell, whether `tab` put it there or the direction keys did.
- The cells are the straight line from the player to the cursor (the engine's line between two points, both ends excluded: the `@` keeps its own look, and the cursor's cell keeps its ticks).
  It is a plain line, not a projectile path: it is not cut at walls and has no out-of-reach part, since looking is pointing, not reach.
  A monster sensed beyond sight still gets its line.
- Each cell's background is tinted as the aim tints its flight, with `pulsed(tone, index, t, palette)` from `panel/target.rs`, the crest running from the player out to the cursor, at the aim's speed, length and depth.
- The tone is the game's choice on `InspectPanel`, a new builder method, default `Tones::MUTED` (neutral, and none of the aim's three).
  A game may turn the line off.
- Drawn before the ticks, so the ticks stay on top.

## The pack

### Layout

- `InventoryPanel::new(list, detail)` takes two rectangles: the list box, and the detail box.
  This replaces `InventoryPanel::new(rect)`; it is a breaking change noted in `CHANGELOG.md`.
- Both rectangles are upper bounds, top-left anchored: each box shrinks in height to what it holds, as `InspectPanel::fitted` does (my call: a pebble's two lines never sit far above its buttons).
  So the detail box changes height as the list is walked, as Brogue's does.
- The list box is framed, the game's title in its top border (`Pack` in Delve).
  Each row is the letter, the glyph in its colour, the name, and what the engine already appends (worn, in hand).
  The highlighted row is a band in `Tones::SELECT` across the box's inside; nothing else in the list steps back.
  The list scrolls inside its box as today; the more-above and more-below marks move onto the list box's top and bottom borders, left of any hints.
- The list box's bottom border holds the list's hints (my call), as the bag's footer does today: on the fresh list, the letters, confirm and an arrow to start navigating and the close key; while choosing, the choosing hint and never mind; while navigating, nothing.
  An empty pack is the list box alone, saying the game's empty words, with the close key in its border.
- The detail box is framed, the back key in its bottom border while navigating and nothing there on the fresh list.
  Inside: the item's name in the title tone, a blank line, then the lines `describe` writes today (what it is, then what it would replace and each number that changes), then the actions as buttons on its last inside row.
  The detail box is drawn whenever a row is highlighted, on the fresh list as well as while navigating, so looking down the list shows each thing.
- While the pack is up, every map cell outside the two boxes is dimmed towards the surface tone, its glyph kept, as the aim repaints cells it reads back from the frame.
  Only the map: the rail, the ability bar and the log stay at full brightness, so the vitals and worn gear can be read while weighing a thing (the owner's call).
- `RailScreen` gains a helper giving the two rectangles from a list width, a detail width and a height: the list against the map's right edge from the map's top, the detail box to its left (the owner's call).
  So a game's move to this engine is a one-line change where it builds its pack.
- Choosing (a use asking for another thing, or an offer that chooses first) draws in the same two boxes, the list under the use's or the offer's prompt as its title, and the detail box describing the highlighted choice with one button, `[confirm key] choose` (my call), since wear, drop and throw do nothing there.
- The count prompt for dropping part of a stack is drawn over the list box, as it is over the bag today.

### Buttons

- One per action the highlighted row allows, in the order wear or take off, use, throw, drop: exactly the actions the footer offers today, with the same exclusions (a stuck worn thing offers no take-off and no drop).
- Each reads `[key] word`, with the words today's footer uses: the game's `PackWords` (Delve's `equip`/`unequip`) and the item's own `UseWord` (`quaff`, `read`), never a bare engine word where the game gave one.
  The keys come from `InventoryKeys` through `key_name`; the use button shows the use key (`u`), not confirm, though confirm still uses (my call: a button names its own key).
  The key is drawn in the title tone, the brackets muted, the word in the text tone, on a background a step up from the panel's.
- On the fresh list the buttons are drawn muted, since the keys are the rows' letters there; while navigating they are drawn live.

### Flow

The two states are today's `opened: false` and `opened: true`, renamed in prose as the list and navigating.

- `i` opens the pack on the list, the highlight on the first row, every row lettered.
  A letter moves the highlight to its row and starts navigating; it acts on nothing.
  `↑`/`↓` move the highlight one row and start navigating.
  Confirm starts navigating on the highlighted row, and uses nothing.
- While navigating:
  - `↑`/`↓` move the highlight, held as well as pressed, at the cursors' pace, and the detail box follows. Today an opened row ignores them; that changes.
  - The action keys (`wear`, `drop`, `use`, `throw`) and confirm act on the highlighted row, as they act on an opened row today.
  - Letters are not rows'.
  - Only the plain up and down direction keys walk. A direction bound to a letter (vi keys) does not, so `u` is never both use and a diagonal.
- Esc while navigating goes back to the list, highlight kept; Esc on the list closes the pack.
  The toggle closes it while navigating; on the list a toggle that is a plain letter (Delve's `i`) is that row's, as today, so only Esc closes it there.
- Choosing is unchanged: a letter or confirm picks and acts at once, since there is nothing else to do there.
- Every action still closes every screen, as today.

### Tests

- Existing tests that assert today's behaviour on purpose change with it, by name: an opened row staying put under `↑` becomes walking while navigating.
- New tests, named as sentences: an arrow on the fresh list starts navigating; walking while navigating moves the detail box; an action key acts on the row walked to; a vi-key direction does not walk while navigating; the detail box and buttons are drawn beside the list; the map outside the boxes is dimmed; the look line runs from the player to the cursor and pulses; the line is not drawn on the player's own cell; the line keeps the ticks on top.

## The other games

foundry, undermere and greywold build their packs with `InventoryPanel::new(rect)` from rectangles of their own.
They are not moved in this work: their pins stay, and each takes the new pack, through the `RailScreen` helper or its own two rectangles, when it next moves its engine.
The `CHANGELOG.md` entry says how.

## Delve's part

- Move `atglyph`'s `rev` to the engine commit, `cargo update -p atglyph`, and read the engine's `CHANGELOG.md`.
- In `item_screens` (`src/lib.rs`), the pack takes its two rectangles from the `RailScreen` helper: the list box against the map's right edge and the detail box to its left, both from the top of the map, sized to what Delve's longest rows and its gear comparison need (the mockup used a list 34 wide and a detail box 42 wide).
- The examine panel keeps its place; the line comes with the engine.
- Test headless through the real keys (`KeyScriptPlugin`, `press`) that the pack walks and acts as above in Delve.
- Look at it in the real game, by eye, at both the window and `--tty`.

## Left to the builder

- The exact sizes of Delve's two boxes, once the real rows are seen.
- How the dimming mixes (a fraction towards the surface tone that keeps the map readable but clearly behind).
- The builder method names on `InspectPanel` and `InventoryPanel`, in the engine's style.
