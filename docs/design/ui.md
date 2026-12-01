# UI

Status: phases A to G built 2026-09-12; H proposed.
Written 2026-09-11 against `main` at `1264a69`, when `atglyph-ui` held a message log, a status line and a list menu.
It reads the 17.6k lines across 31 modules of `fantasy-rogue/src/ui/` as the evidence of what a roguelike UI is made of, and decides which third of that belongs to an engine.

## 0. Summary

The reusable half of a roguelike panel is not the drawing.
It is the query into a model.
"Every actor in the player's viewshed, sorted by distance, with a health fraction, a relation and the badges on it" is engine work, and it is the same in every game the engine will ever carry.
"A gold-ruled rail with a small-caps header" is one game's work and must never leave that game.

Three decisions shape everything else:

1. **Every panel splits into a view, a collector and a presenter.**
   The view is the data, the collector is the system that keeps it fresh, the presenter is one way of drawing it.
   A game takes all three, or the first two and draws its own, or none of them.
2. **The engine names no content and no colour.**
   A row carries a `Label` the game set, a glyph the game set, and a `ToneId` interned in a registry.
   Anything the engine cannot know, a wielded weapon or an AI state, arrives as a facet the game pushes after the collector ran.
3. **Opt-in is per panel, not per crate.**
   `EnginePlugins` gains nothing.
   A delve that wants no rail adds no rail.

The engine never says monster, weapon, spell or torch.
It knows actors, items, slots and tones, and a game maps its vocabulary onto them exactly as it already maps tiles and statuses.

## 1. What the split buys

- **The nearby list, for every game at once.**
  Every input already exists: `Viewshed`, `Position`, `Health`, `Faction` with `Factions::relation`, `ActiveStatuses`, and the glyph.
  `atglyph-rules::balance::threat` already scores danger.
  The view is a query; the reason no game has one yet is that nobody wanted to write it twice.
- **The status line stops being a string each game builds by hand.**
  `StatusLine` is a `String` today, so Corsair rebuilds it every frame in a system over a nine-field `SystemParam`, and the delve and Lamplight each wrote their own `update_status` beside it.
  That is the failure the plan was written against: the engine shipped the data structure and left the behaviour in the game.
- **Equipment rows are nearly free.**
  `atglyph-rules/src/equip.rs` owns the slot graph, so a view is "walk the slots in declared order, emit filled or empty".
  What is worn and what is not are equally readable, which is the whole content of that panel.
- **Inspect gets its arithmetic tested once.**
  The top third of `fantasy-rogue/src/ui/examine_panel.rs` is pure derivation: hit chance, expected damage, turns to kill, a speed tier, a threat tier.
  That is combat maths sitting in a UI file because there was nowhere else to put it.
  In this engine it belongs in `atglyph-rules` beside `threat`, under property tests, and the panel becomes a rendering of numbers somebody else proved.
- **Modal input ownership, which every game gets wrong alone.**
  One modal at a time, input gated while one is open, a stack that returns to the parent.
  `fantasy-rogue` solves it with a closed enum and a single-slot return pointer guarded by a `debug_assert` against double-push.
  An open registry of ids and a real stack is both simpler and more general.
- **Badges, bars and hints stop being re-derived.**
  Corsair's `statuses::badges` walks `Afflicted` and folds it to a string.
  Every game with statuses writes that function.

## 2. The model

```rust
/// One entity a panel lists.
pub struct Row {
    /// What it is, for hover and selection.
    pub entity: Entity,
    /// The name the game gave it.
    pub label: String,
    /// Its own glyph and colour, not the theme's.
    pub glyph: Glyph,
    /// Chebyshev tiles from the subject.
    pub distance: i32,
    /// How it stands to the subject.
    pub relation: Relation,
    /// Current and maximum, when it has them.
    pub health: Option<(i32, i32)>,
    /// What the game added that the engine cannot know.
    pub facets: Vec<Facet>,
}

/// A game-authored note on a row: a wielded item, an AI state, a resist chip.
pub struct Facet {
    /// Which kind of note, a word the game's code names.
    pub key: &'static str,
    /// The words.
    pub text: String,
    /// Its semantic role, which the palette turns into a colour.
    pub tone: ToneId,
}

/// Everything the player can see, rebuilt when the turn advances.
#[derive(Resource, Default)]
pub struct NearbyView {
    /// Actors, nearest first.
    pub actors: Vec<Row>,
    /// Items and props on visible ground, nearest first.
    pub things: Vec<Row>,
}
```

A view holds no `Color`, no rectangle, no layout and no string the game did not supply.
A facet's key was planned as an id interned in a `Facets` registry, and was one until 2026-10-23; it is a plain `&'static str`, since a key is a word the game's own code names and the registry bought nothing but a resource every system that pushed one had to borrow.
It names `Entity`, so it lives in tier 2 with the rest of the Bevy layer; its derivations do not, and they live in `atglyph-rules` where they can be tested without an `App`.

The collector runs in `PresentSet::Narrate`, which the reaction-phase commit named for exactly this: what a frame works out once, before the chrome draws it.
The presenter runs in `PresentSet::Chrome`, or `PresentSet::Overlay` for a modal.
A game's facet systems sit between them, ordered after the collector by name.

## 3. Labels, and why not a trait

There is no `Name` component anywhere in the engine.
Corsair resolves a name through `armory.defs.get(kind.0).name`, and the engine must never see that path.

`Label(String)` is an engine component the game writes when it spawns and rewrites when the name changes.
The alternative, a `Describe` trait object the game installs, costs a dynamic dispatch per row, forces a game to implement a wide trait to hand back one string, and is the shape that grows a `Custom { id }` variant six months later.
A component is data, and games already attach a `Glyph` at the same spawn.

The cost is honest and worth stating: a game whose names change at runtime, an unidentified thing that becomes identified, must write the `Label` when it changes.
The engine will not guess, and a stale label is the game's bug to see in its first playtest.

## 4. Tones, not colours

`Theme` is nine fixed `Color` fields and `LogCategory` is a closed five-variant enum.
That is the piece that forces a fork: `fantasy-rogue` already needs a lethal tier distinct from danger, a crit yellow distinct from an accent gold, an XP fill, and a header rule.
A closed enum of five is a closed taxonomy for content, which the house rules already forbid everywhere else.

```rust
/// A semantic role. Interned, so a game adds its own.
pub type ToneId = Id<Tone>;

/// The roles in play, ordered by first use.
#[derive(Resource, Default)]
pub struct Tones(Interner<Tone>);

/// A colour per tone, indexed by the id's dense raw.
#[derive(Resource)]
pub struct Palette(Vec<Color>);
```

The engine interns a small set on startup (`text`, `muted`, `good`, `bad`, `notice`, `frame`, `title`, `select`) so nothing has to be authored to get a working screen.
A game interns `deadly`, sets its colour, and every widget that takes a tone honours it without a line changing in `atglyph-ui`.
`LogCategory` becomes `ToneId` and `Theme::log_color` becomes an index.

Ids are dense and handed out first come first served, so the palette is a `Vec` and not a map, and iteration order is registration order.
Registration happens in plugin build, which is deterministic, and a game that wants a fixed order registers its tones in one place.

This gives four escapes, each cheaper than the one below it:

0. Retitle and rearrange: a panel takes its rect and its title in its constructor.
1. Swap the palette, including tones the engine never heard of.
   Layout unchanged.
2. Keep the view and the collector, write the presenter.
   Data unchanged.
3. Add neither plugin.

## 5. The backend question

Section 3.12 of the plan says `atglyph-ui` is Bevy UI ported from `fantasy-rogue/src/ui/`.
What was built draws on the glyph `Terminal`.
Those diverged, and the view split is what makes the divergence stop mattering.

- Terminal only: one typeface, exact-text snapshot tests, a palette swap restyles everything, no layout engine to fight.
  No wrapping, no hover, no sub-cell bars, and `fantasy-rogue`'s node trees are rewritten rather than ported.
- Bevy UI only: layout, wrapping, mouse and tooltips for free, and the existing code ports.
  It forces `bevy_ui` on the delve and on Lamplight, which want a terminal and nothing else.
- Both, over one view layer.
  `atglyph-ui` ships the views, the collectors and terminal presenters.
  A `node` feature, or `atglyph-ui-node` if the dependency weight justifies a crate by the rule in section 4 of the plan, ships Bevy UI presenters over the same views.

The third is the decision, because the expensive half is the half that does not care.
A presenter is a few hundred lines against a settled model; the model is the part that took a game to discover.
The `node` half is last in the phases and is built when a game asks for it, not before.

The map view stays a glyph grid in every case.
An ASCII game's map is a glyph grid.

## 6. Where each piece lives

### atglyph-rules (tier 1, no Bevy)

The derivations, beside `balance::threat`:
hit chance and expected damage from the damage pipeline's own numbers, turns to kill, a speed tier from an integer delay, a bar bucketed to `n` cells, a stat formatted with its sign.
Pure functions over plain numbers, unit-tested without an `App`, and usable by a balance report as readily as by a panel.

### atglyph-ui (tier 2)

`tone.rs`: `Tones`, `Palette`, the engine's starting set.
`view/`: `NearbyView`, `VitalsView`, `EquipView`, `InspectView`, the `Row` and `Facet` types, and one collector plugin each.
`panel/`: a terminal presenter per view, each its own plugin taking a `GridRect` and a title.
`modal.rs`: `ModalId`, the `Modals` stack, `modal_is` and `no_modal` run conditions.
`panel::wrap`: a screen presenter wraps where a strip clips, because on a strip a cut line is a cut line, while on a screen the reader opened in order to read, losing the end of a sentence is worse than spending a second row on it. Two presenters over one view is the case that proves the split: `LogPanel` and `ScrollbackPanel` draw the same `MessageLog` and neither knows the other exists.
`log.rs` and `menu.rs` stay where they are and move onto tones.

`ChromeLayout` goes.
A single resource holding every panel's rectangle is a god object that grows a field per panel; a panel takes its own rectangle, and a `Dock` helper splits a `GridRect` for the games that want the split written once.

### atglyph-bevy (tier 2)

`Label`, next to `Position` and `Blocks`.
Nothing else: the engine layer gains a component, not a dependency on the UI.

## 7. Modals and input

```rust
/// The modals open, innermost last. Empty means the world has input.
#[derive(Resource, Default)]
pub struct Modals(Vec<ModalId>);
```

`push` opens one over another, `pop` returns to the parent or to the world, `is_open` answers for one id, `top` answers for the drawing order.
`modal_is(id)` gates a modal's own systems and `no_modal()` gates the engine's input, so a game cannot forget the gate and discover its player walking while the inventory is open.
A stack rather than a single-slot pointer because a stack cannot be double-pushed, which is the bug `fantasy-rogue`'s `debug_assert` exists to catch.

The look cursor is the same shape: moving the cursor, cycling to the next visible target and clearing the selection are engine behaviour over the viewshed, what the cursor reports is `InspectView`, and how that is drawn is a presenter.

What is cycled is written once, in `atglyph-ui`'s `focus` module.
`InSight` is what the player can see, actors nearest first and then things, the order the nearby rail prints; `Focus` is the one entity picked out of it.
With nothing open, Tab steps the focus down that list, and the nearby panel draws the row and its map tile on the selection tone.
The look cursor and the targeting cursor cycle the same list, entity by entity, open on the focus when they can take it, and move it as they go, so the row highlighted, the thing looked at and the thing aimed at are one choice.
An aim narrows the list by `Aim::cycles_to`, and an aim at the ground cycles what is in sight rather than cells, which the direction keys already reach.

The keys themselves are one registry, `Controls`.
A game declares each key it answers to once, as a group, an action and the keys, and reads a frame's keys through `ControlInput` by the id it got back; the engine's own screens declare theirs the same way, from the resources that bind them, in `finish` so the game's groups are listed first.
`ControlsPanel` draws that registry, so what `?` shows is what the game reads, and a key the game stops reading leaves the screen with its declaration.

The keys every game read the same way, walking, the way underfoot, waiting, picking up, firing and throwing, are `PlayerKeysPlugin`, since five games wrote them line for line.
It is a plugin because a game turns it on or off whole: one with another scheme, or the tutorial's early steps, leave it out.
A game names each verb it wants with the words `?` lists it by, and the engine supplies no line of its own: a key with nothing to act on says the game's line or nothing, and writes a `Declined` for a game whose reason depends on its own state, as [Foundry](https://github.com/rudehn/foundry)'s hot or dry gun does.
A game's own verbs stay in its own system, ordered against `PlayerKeysSet` rather than against the engine's function.

## 8. What the engine does not get

- Main menu, settings, save slots, key rebinding screens.
  Those are an application's, not a roguelike's.
- Text entry, scrollbars, drag, focus traversal.
  The moment the engine owns a widget toolkit it owns a widget toolkit forever.
- Hover and tooltips.
  `atglyph-render` maps a cursor to a cell and a tile since 2026-10-02, as `Pointer`, so nothing is in the way; no panel reads it yet, and a game hit-tests its own rectangles with `Pointer::within`.
- Key hints from hand-typed strings in a panel's border.
  A hint was worth engine space only once it could be generated from a keybind registry; `Controls` is that registry now, and the controls screen and its `? controls` hint are generated from it.
  A border hint such as the scrollback's is still a phrase the game may replace, not a list.

## 9. Phases

- **A. Tones and labels.**
  `Tones`, `Palette`, the engine's starting set, `Label` in `atglyph-bevy`, `LogCategory` becomes `ToneId`.
  All three examples look identical afterwards; this phase is the one that changes nothing on screen.
- **B. Nearby, with facets.**
  `NearbyView`, the collector, `NearbyPanel`, and Corsair pushing a facet for what an enemy wields.
  This is the slice that proves the extension mechanism on the case that motivated the doc, and it should not be split.
- **C. Vitals.**
  `VitalsView` and its panel, and `StatusLine` as a hand-built string goes.
  Corsair, the delve and Lamplight each lose a system.
- **D. Modals.**
  The stack, the run conditions, engine input gated on an empty stack, and Corsair's inventory and ledger moved onto it.
- **E. Equipment.**
  `EquipView` over the slot graph, and the sea chest's folded numbers come from it.
- **F. Inspect.**
  The derivations into `atglyph-rules` with their property tests, `InspectView`, the look cursor, the panel.
- **G. The log grows up.** Built.
  Run-length folding, turn separators, a scrollback modal on the stack from D, filtering by tone.
  The scrollback is a second presenter over `MessageLog` and keeps its own cursor and filter, which is the split proving itself: two screens, one view, neither aware of the other.
  Lines wrap rather than clip, since a screen opened in order to read should not lose the end of a sentence, and the filter cycles only the tones the log holds rather than every role declared.
- **H. Node presenters.**
  Only when a game asks.

## 10. Tests

- A headless `App` with a hand-built world asserts the rows: three actors placed, one out of the viewshed, and the view holds two in distance order.
- A facet pushed by a test system appears on the row it names and on no other.
- A property over a seed range: for any scattered world, every row's distance is non-decreasing and every row is in the subject's viewshed.
- A presenter test asserts exact terminal text, the idiom `atglyph-ui`'s log test already uses, including the case that a shorter line does not keep the tail of a longer one.
- A palette with a tone the engine never interned renders in the game's colour; the engine's own tones are untouched.
- Input is refused while a modal is on the stack and accepted when it empties.
- The derivations in `atglyph-rules` are tested there, without Bevy, and the panel tests do not re-assert arithmetic.

## 11. Cost

A collector allocating a `Vec<Row>` of forty rows every frame at the window's refresh rate is waste, and the rows change only when the turn does.
Collectors run on a turn-advanced run condition with a `dirty` flag for the cases that change without a turn, and reuse their `Vec` rather than rebuilding it.
Terminal presenters stay immediate mode and redraw every frame, which costs a memory write per cell and is not worth guarding.

## 11b. What the build changed

Five decisions came out differently, and the reasons are worth keeping.

- **`Name`, not `Label`.** Section 3 argued for an engine component and got the argument right and the name wrong: `Label` collides with `bevy_ui`'s, which every game globbing both preludes would have hit. Bevy's own `Name` is exactly "what to call this entity", so the engine defines nothing and a game that already names entities gets panels for free. The reasoning in section 3 against a `Describe` trait stands unchanged.
- **Views are tier 2, not tier 1.** A row carries an `Entity` for hover and selection, and `Entity` is Bevy. Only the derivations are Bevy-free, and those went to `atglyph-rules::forecast` where they are tested without an `App`. Section 2 said as much; section 0 overstated it.
- **Every frame, not on a turn boundary.** Section 11 planned a turn-advanced run condition. A frame already rewrites every cell of the map, so a few dozen rows beside it is not the cost worth being wrong about, and a panel that is a turn stale is the kind of bug that survives to a release. The collectors clear and refill their `Vec`s instead.
- **An unset tone is reported at startup, not on use.** Section 4's "warns once" needed interior mutability to mean anything; a check at `OnEnter(Playing)` names every uncoloured tone at once and cannot spam a frame.
- **`ChromeLayout` went and nothing replaced it.** Section 6 said a panel takes its own rectangle, and that was enough: `panel::split_*` hand back both halves of a cut, and a game keeps the pieces in a struct of its own. No layout resource exists.
  Every game then cut the same screen, a map, a log under it and a rail of vitals, gear, what is in sight and a hint, from the same half-dozen numbers, so `RailLayout` does that cut and hands back a `RailScreen` of plain rectangles, still kept in the game's own struct and still no resource or plugin.
  `RailScreen::panels` is a group of the panels always on screen in the rail, which a game edits with `set` and `disable`; the targeting box, the controls screen and every screen over the map stay the game's to add, because the order panels with keys are added in is the order the controls screen lists their keys in, and a group that added them would reorder every game's list.

More came later, from what the games built on the panels:

- **A number the player does not know is a `Seems`, not a second collector.** [Undermere](https://github.com/rudehn/undermere) hid a worn thing's level by working the vitals' armor, the look cursor's forecast and the targeting box's chance out again in `Annotate`, through copies of `Marksmanship` and the forecast's assembly. The engine cannot know what an unknown thing seems to be, but it can take a number off: a `Seems` on an actor says how much more armor, blow, shot and accuracy, for every attack or for a blow or a shot alone, it truly has, and how much evasion, which comes off its side of every chance to hit against it, and how many levels of what it strikes or shoots with it does not know, than it seems to, the collectors count it as it seems, and each view's `seeming` flag says they did, so the game's words stay a facet. Absent, the numbers are the true ones, so a game without identification pays nothing.
- **Followers on the nearby rail are a game's choice.** A follower is in sight, so the rail lists it by default, which is right for a game with no party panel; `NearbyPanel::without_followers`, or `NearbyFollowers::LeftOut` for a game drawing the view itself, leaves out whoever the party view lists, for a game whose party panel already shows them. A setting on the view rather than a filter in the panel, so Tab steps past them as the rail does.
- **A death on the player's side is a loss.** The narrator told every uncredited death as good news, and [Undermere](https://github.com/rudehn/undermere) re-toned its mercenaries' deaths in `Annotate`. `AllyDies`, `KillsAlly` and `YouKillAlly` are chosen when `CombatRules` puts the dead on the player's side, in the bad tone, and a game rewords or silences them as any phrase.

Found on the way, both fixed: `VitalsViewPlugin` asserted on `StatusRules`, which made a game with no statuses insert an empty registry to have a health bar; and the look cursor would settle on the player when nothing else was in sight, so the inspect panel forecast a duel with yourself.

## 12. Risks

- **The engine ends up owning a widget toolkit.**
  Section 8 is the line, and it is worth re-reading before each phase.
  The test for a panel belonging here is whether it needs engine state to build: nearby needs the viewshed, a settings screen needs nothing.
- **`Label` drifting from the game's registry.**
  The engine will not guess a name, so a game that renames a thing and forgets the component shows a stale row.
  Opt-in per panel limits the blast radius, and a game without panels never writes a `Label` at all.
- **Facets as an escape hatch that swallows the panel.**
  If a game's rows are mostly facets, the view is the wrong shape and the answer is to move the field into the view, not to grow the facet list.
  Two games wanting the same facet key is the signal.
- **A palette a game half-fills.**
  Interning a tone and not colouring it must not be a panic in a shipped game.
  `Palette` returns the `text` colour for an unset tone and warns once, which is visible in a playtest and survives a release.
- **Phase B is the real test of the whole design.**
  If Corsair's weapon facet needs anything the model does not have, the model is wrong, and that is the moment to find out rather than after four more panels are built on it.
