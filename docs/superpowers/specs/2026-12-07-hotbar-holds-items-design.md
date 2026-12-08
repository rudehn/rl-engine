# The ability bar holds carried things

A `Hotbar` slot may hold a carried thing as well as an ability, used by the same aimed use the pack's use key makes.
Asked for by [Delve](https://github.com/rudehn/delve)'s staffs and wands (`docs/superpowers/specs/2026-12-03-staffs-and-wands-design.md`, change E4): a staff found should be one key away.

## Intent and constraints

- `docs/design/items.md` §1 holds: a slot holding a thing never puts it in `Known`, `AbilityView` or the abilities screen; using it is the thing's own `use` trigger, through `AimUse`.
- `Hotbar` is a public type re-exported in the prelude, so changing what a slot holds is a `**Breaking:**` CHANGELOG line.
- One sentence per line in docs, no em dash; `scripts/gate.sh` passes on every commit.

## Approaches

- **A thing whose use keeps it fills the bar by itself (chosen, Nate, 2026-12-07).** A carried thing with a `use` trigger whose `Consumable` is `WhenEmpty::Kept` (a staff, a wand) takes the first empty slot when it comes into the bag and leaves it when it leaves; a game turns it off. Slots are still moved and cleared by hand.
- **Only by hand.** Nothing fills itself; the player slots a thing from the pack. Rejected: a found staff should be one key away.

## The design

- **Breaking:** `Hotbar(pub [Option<Slotted>; SLOTS])` with `pub enum Slotted { Ability(AbilityId), Thing(Entity) }`; `Hotbar::slot(&mut self, what: Slotted, at: usize) -> Option<Slotted>` swaps or replaces as today; `Hotbar::at(i) -> Option<Slotted>`; `Hotbar::fill(&mut self, known: &[AbilityId])` keeps every `Thing` slot and fills abilities as today.
- `HotbarRules { fill_with_kept_uses: bool }`, a resource, default `true`.
- `keep_hotbars_filled` also runs on `Changed<Inventory>`: a `Thing` slot whose entity is no longer in the actor's bag is emptied; when `fill_with_kept_uses`, every carried thing with a `use` trigger and a `Consumable` with `when_empty == WhenEmpty::Kept`, not already slotted, takes the first empty slot, in bag order. A loaded bar marked `HotbarLoaded` still waits for the first rebuild, then drops what is gone.
- **Slotting by hand:** in the pack, with a row picked out and no count prompt up, a hotbar key (`HotbarKeys`) slots that thing, as the ability menu slots an ability; any item may be slotted so, a potion included. A pack row says its slot, as an ability row does.
- **Using a slot:** `hotbar_keys` writes `AimUse { user, item }` for a `Thing` slot, the pack's own path (`AimAsk` set), so a self use lands at once, an aimed one opens the cursor, and one that cannot be used now is refused in its own words.
- **Showing a slot:** `HotbarRow` gains `charges: Option<(u16, u16)>`, `(left, max)` from the thing's `Consumable`, `None` for an ability and for a thing the player does not know (`Unknown`), whose name is the one it goes by; `cooling` is nought for a thing. The bar draws a thing's charges in place of a cooldown.
- **Saving:** `AbilityState::hotbar` becomes `Vec<Option<SavedSlot>>`, `enum SavedSlot { Ability(AbilityId), Thing(SaveId) }`; `AbilityState::of` and `restore` take the `EntityRemap`, as `Leader` is saved (`SV/run.rs`), a thing not saved dropping its slot. An older save's plain ability list still loads (serde untagged or a version note, the builder's call within `Versioned`'s rule).
- **Docs:** `crates/atglyph-bevy/src/hotbar.rs`'s module doc ("a slot only names an ability") and the guide's abilities and uses pages say a slot may hold a thing, which stays the thing's.

## Testing

- A staff picked up takes the first empty slot, and dropping it empties the slot; a potion picked up does not; with `fill_with_kept_uses: false` nothing fills.
- A slot key on a thing slot opens the cursor for an aimed use and uses a self use at once; on an empty or spent thing it is refused in its own words, no turn spent.
- In the pack, a hotbar key slots the picked-out thing; the row then shows its slot.
- `HotbarView` shows a thing's name and charges, and an unknown thing's disguise and no charges.
- A saved run keeps a thing slot through `SaveId`, and drops one whose thing was not saved.
- `Known`, `AbilityView` and the abilities screen never list a slotted thing.

## Left to the builder

- How the bar draws charges beside a name, within the existing row style.
- The old-save compatibility mechanism, within the save crate's versioning rule.
