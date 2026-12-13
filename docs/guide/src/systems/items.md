<!-- documents:
     plugins: ItemsPlugin, ContainerPanel, ContainerViewPlugin, GroundPanel,
              GroundViewPlugin, InventoryPanel, InventoryViewPlugin
     files: crates/atglyph-bevy/src/items.rs
            crates/atglyph-bevy/src/parts.rs
            crates/atglyph-bevy/src/lighting.rs
            crates/atglyph-bevy/src/combat.rs
            crates/atglyph-bevy/src/throwing.rs
            crates/atglyph-bevy/src/turn.rs
            crates/atglyph-bevy/src/props.rs
            crates/atglyph-rules/src/equip.rs
            crates/atglyph-rules/src/items.rs
            crates/atglyph-rules/src/parts.rs
            crates/atglyph-rules/src/tag.rs
            crates/atglyph-rules/src/stats.rs
            crates/atglyph-ui/src/view/inventory.rs
            crates/atglyph-ui/src/view/container.rs
            crates/atglyph-ui/src/view/inspect.rs
            crates/atglyph-ui/src/view/target.rs
            crates/atglyph-ui/src/view/gear.rs
            crates/atglyph-ui/src/view/vitals.rs
            crates/atglyph-ui/src/panel/inventory.rs
            crates/atglyph-ui/src/panel/container.rs
            crates/atglyph-ui/src/panel/ground.rs
            crates/atglyph-ui/src/view/ground.rs
            crates/atglyph-ui/src/player_keys.rs
            crates/atglyph-ui/src/narrate.rs
            crates/atglyph-ui/src/layout.rs
     fingerprint: e2d6928a -->

# Items and equipment

An item is an entity in one of three states: on the ground with a `Position` and the map it lies on, in a bag listed in a carrier's `Inventory`, or worn and also claimed in that carrier's `Equipped` slots.
The engine owns the moves between the three and charges a turn for each, and it owns nothing about what an item is.
What wearing one is worth is read off the item itself when a blow is struck, so nothing is copied onto the wearer and nothing has to be unwound when it comes off.
Two markers change how a thing is shown and held: one not yet known shows nothing of what it is worth, and one that will not come off refuses whatever would take it off.
What using, throwing or firing one does, and what that costs it, is [Uses and charges](uses.md); three screens and a count prompt come with this system, because an inventory panel belongs where inventory does.

## Turning it on

`ItemsPlugin` declares no `needs` at all: a game with items and no registries has a bag that works and rows with no names on them.
It inserts `ItemRules` and `PackWords`, registers `ItemEvent`, the ten actions `PickUp`, `PickUpItem`, `DropItem`, `Equip`, `EquipBoth`, `EquipFromGround`, `Unequip`, `UseItem`, `UseItemAt` and `UseOn`, and the `Fired` and `FiredOn` a use reports, and registers `DeathEvent` as a message it reads so that the dead can drop what they carried in a game with no combat plugin to write one, and `RemoveStatus` as one it writes, which in a game with no statuses nobody reads; it also runs the charges [Uses and charges](uses.md) describes.
Its systems are `perceive_belongings` in `PerceiveSet::Annotate`, `resolve_items` in `ResolveSet::Act`, `pulse_worn` in `ResolveSet::Triggers` before `land_triggers`, `end_unworn_statuses` in `ResolveSet::Effects` before `resolve_afflictions`, `fold_gear` in `ReactSet::Settle`, `put_on_worn_statuses`, `lend_dark_sight` and `light_worn_things` chained in `ReactSet::Lend` after it, `restart_pulses` in `TurnSet::React`, `drop_what_the_dead_carried` in `CleanupSet::Remove` and `forget_removed_items` in `CleanupSet::Requeue`.
It also schedules what a mind is told its uses would do, `weigh_self_abilities` chained ahead of `predict_abilities` in `PerceiveSet::Weigh`, once, whichever of it and `AbilitiesPlugin` is added first, so a game with things to carry and no abilities still foresees what its minds carry, as [Minds](minds.md) says.
Every `Actor` already carries an empty `StatBlock` from `CorePlugin`, so what worn gear bestows has somewhere to fold.
`InventoryPanel` takes its rectangle, adds `InventoryViewPlugin` behind it if the game has not, declares the `inventory` modal, and registers the intents the screen writes whether or not the plugin that resolves each was added, so a game without throwing still has a bag.
`ContainerPanel` does the same for the `container` modal and depends on `PropsPlugin`, since what it shows is a prop's contents.
`GroundPanel` does the same for the `ground` modal with `GroundViewPlugin`, and depends on `ItemsPlugin`; it and `InventoryPanel` each add the count prompt if the other has not, with its `count` modal, its `Counting` and `CountKeys`, and the `PickUpItem` and `DropItem` intents it writes.
Either view plugin can be added alone by a game that wants the data and draws it itself.

## The model

`Inventory` is a `Vec<Entity>` in pickup order, and a worn item stays listed in it, so a bag is the whole of what is carried rather than what is carried and not used.
`Equipped` wraps an `Equipment` over the slots the game registered as `SlotDef`s, and `Wearable` is the `EquipShape` that says where an item goes: `any_of` are the slots it may take, first free one wins, and `also` are the slots it claims wherever it went.
A two-hander is `EquipShape::in_slot(main).and_claims(off)` and a ring is `in_any([left, right])`, and `equip` answers with everything it displaced or with an `EquipError`, which is `NoSlot` for a shape that names nowhere to go, `UnknownSlot` for one that names a slot this wearer does not have, and `Kept` for one that would push off something that stays on.
`equip_keeping(item, shape, stays)` is the same equip displacing nothing `stays` holds on: of the slots a thing may take it picks a free one, else the first whose occupant may come off, so a ring goes on the finger whose ring may come off, and with no slot that will do it refuses with nothing moved.
`Equipment::swap(item, shape, stays)` works out what that equip would change without making it, as a `Swap`: the slot the thing goes in, what comes off and from which of its slots, the slots left bare, and what is worn after.
`Stack { key, count }` makes an item countable: picking one up merges it into a carried item with the same key instead of adding a row, and the key is the game's, usually the definition id.
`StackLimit(n)` beside it is the most one stack holds: picking up and taking from a container fill the carried stacks of the key to their limits in bag order, and what is left over joins the bag as a stack of its own, by `atglyph_rules::items::fill_stacks`, while a stack with no limit takes everything that reaches it, as every stack did before limits.
The limit is what a merge keeps to, never a rule that splits a stack a game made bigger: one already past it takes nothing more.
`PickUp` takes everything underfoot; `PickUpItem { item, count }` takes one thing lying there, or `count` of its stack, splitting that many off and leaving the rest lying, and `DropItem { item, count }` drops a carried thing or `count` of its stack, keeping the rest carried, `DropItem::all(item)` for the whole of it.
A count at or above the stack's moves it whole, and a count of nothing is refused before the turn is spent.
`Tagged` is what an item counts as, by registered tag; `ItemLevel` is its `+N`; `Bestows` is what it does to registered stats while worn, as `(StatId, Op)` pairs written when the item is spawned with its level already applied, and `EffectBonus` is what its triggers' effects land stronger by, written the same way.
`ItemParts` is every part of one kind of item, built once by a game from its own fields typed with `atglyph_rules::parts`, `Wear`, `Charges`, `Level`, `Melee`, `Ranged`, `ThrowDef`, `LaunchDef` and `ShieldDef` among them, with a `stack_limit` spawned as `StackLimit`, an `attack_speed` as `AttackSpeed` and a `shield` as `Shield`, which [Combat](combat.md) plays, and `check` names what the engine would never play, a stack limit on a thing that does not stack or of nothing, a launcher or a shield on a thing never worn, a shield that blocks nothing a turn or at over a hundred percent, an attack speed of nothing, a penetration above a hundred percent and a versatile blow that needs free a slot its own thing takes among them.
Its `armor` is a `DiceRoll`, which a file writes as dice or a bare number for flat armor, and a level's armor is added to the roll's flat part, so a coat of `1d8` two levels up rolls `1d8+2`.
Its `penetration` is set on every attack it makes, its blow, its shot, its throw by hand and what it launches; `scale_blow`, `scale_shot` and `scale_throw` name the stat each attack grows with, in code since a stat is a name the game registered, a launcher's shot growing with the shot's; and `requires`, a stat and the value of it that meets the need, is what its wielder needs, as [Combat](combat.md) says.
`insert_parts(e, parts, level)` puts on a spawned item every component its parts describe at that level, `Compounds` from its level part's `compound`, `Requires` from its `requires` and `Accuracy` from its level part's `accuracy` among them, and `level_up` fits a thing to a new level from the parts it was made of, its `Accuracy` with it, never lifting `Stuck`.
A worn thing may also lend what is not a stat, each optional: `worn_statuses` held on its wearer as `WornStatuses`, `dark_sight` lent as `WornDarkSight` unless a game put `DarkSightSuppressed` on the wearer, and a light lit only while worn, `LightWhen::Worn`.
`GearScore` is what wearing it is worth in the game's own units, and only the comparison matters: a mind weighs what it would wear after putting an item in sight on against what it wears now and, for a thing whose blow would replace its own, against its `OwnBlowScore` too (never for an `AddsOwnBlow` actor, whose own blow stays), and puts on what comes out ahead, never a thing that would push off something that stays on.
Each thing is weighed as it would be worn, an `equip::GearWorth`: `BesideScore` is what a thing with a blow is worth worn behind another worn blow, which the engine strikes with in its place, in place of its `GearScore`, and `WhileFreeScore { slot, more }` is what it is worth beyond while `slot` is empty, a versatile weapon's both hands, so a dagger put beside a sword gains its worth beside and one put in the hand a versatile sword wants free costs that sword its more.
`Unknown` is a thing not yet known: the bag, the look cursor's panel and the targeting box show its name and where it goes and say `unknown` in place of what it does and is worth, the gear rail shows none of its charges, and the vitals mark the armor total uncertain while one is worn, any one, since a mark set by what the thing truly gives would tell what it is.
A game that knows part of it, its kind and not its level, pushes what it seems as facets on `ItemRow::seems` or `InspectView::seems`, which the bag and the look cursor print in place of `unknown`, and may write the numbers it seems to have into its `ItemRow`.
Nor is its use refused by anything only its kind, its reach or its charges would explain: `may_use` lets it be used empty, for the turn and to land nothing, and its aim is previewed as a plain line, as [Uses](uses.md) says.
What it does is untouched, so an unknown draught drunk does what it does and an unknown blade strikes for what it strikes for.
`Stuck` is a thing that will not come off while it is worn: taking it off, dropping or throwing it, and putting on anything that would push it off are each refused as any impossible item action is, the player keeping the turn, and reported as `ItemEvent::WouldNotComeOff`, which the narrator says as `Your ring will not come off.`, and the bag and the gear rail both say `will not come off` beside it while it is worn.
Only being worn holds it, so in the bag a stuck thing is put on, dropped and thrown as anything else is, and dying lets it fall.
`EquipBoth(first, second)` puts two carried things on for one equip's cost, all or nothing: if either is refused, or the second would push the first off, which is `ItemRefusal::NotTogether`, the wearer is left as it was.
`EquipFromGround` costs `ItemRules::equip_from_ground`, by default half a step more than picking up or putting on alone, so taking up a sword in the middle of a fight is a real choice rather than a free one or two turns wasted.
`WearBans(Vec<WearBan>)` on an actor bars it from putting on a thing whose `Tagged` carries a banned tag: `Equip`, `EquipBoth` and `EquipFromGround` are each refused before anything moves, as any impossible item action is, and reported as `ItemEvent::WouldNotWear { actor, item, tag }`, which the narrator tells the player in the ban's own `says`, `{item}` standing for the thing's bare name.
`banned(bans, item_tags)` is that rule, the first ban in the listed order whose tag the thing carries, public so a game's own screen tells the same things apart, and the bag draws a row the player may not wear in the muted tone, `ItemRow::barred`, never for a thing not yet known.
`UseWord("drink")` on a thing is what using it is called, in the bag's buttons, at the head of its use's lines and in the log, `You drink the flask.` and `The rat drinks the flask.`, `use` for a thing with none; `PackWords { wear, take_off }`, `wear` and `take off` by default, is what the bag calls putting a thing on and taking it off.
`LeftAlone` on a thing keeps it out of every mind's hands: no mind goes for it, picks it up from under itself or throws it, while the player picks it up as anything else.
`resolve_items` reads all ten intents into one list, so one turn spends one item action whichever kind it is, and asks `atglyph_rules::items::resolve_item` what each comes to; an impossible one is refused for the player and charged as a wait to anyone else, the way an impossible move is, and what refuses a use is told in [Uses and charges](uses.md).
`ItemEvent` is what happened: `PickedUp` with how many were picked up, its `count`, and the stack it `merged_into` when it merged whole, the last one it filled, and `None` when some of it joined the bag as a stack of its own, `Dropped`, `Equipped`, `Unequipped` for an item taken off by choice or displaced, `Used`, `Thrown`, `WouldNotComeOff` and `WouldNotWear`.
`fold_gear` runs whenever `Equipped` changed and rebuilds rather than edits: every modifier tagged `Source::Item` is dropped and each worn item's `Bestows` put back in slot order, so an item taken off takes its changes with it and a run restored from a save rebuilds its gear modifiers for nothing, while a status's modifiers and anything the game filed under `Source::Game` carry tags of their own and are left where they are.
`Loadout` reads an item's `Armor`, `Resists`, `MeleeAttack`, `RangedAttack` and `BonusDamage` straight off it at the moment of a blow, which is the other half of wearing something and needs no fold at all.
`drop_what_the_dead_carried` lets a dead non-player's bag fall where it died, and `forget_removed_items` drops a despawned item from every bag and every slot.
`perceive_belongings` tells the mind holding the turn what it carries and does not wear that it could throw, and how far, by `Throws::of` from its own reach, so a wielded dagger is struck with and a spare one thrown, what it carries that it could use, to a mind with `Wits::USES`, among its `Snapshot::uses` after any abilities, and what lies in sight worth having, and only a mind with the wits to pick up or put on is told the last.
A thing lying there is marked `ItemView::usable` for a mind with both `Wits::USES` and `Wits::PICKS_UP` when it has a use the mind could make once it carried it, by the rule what it carries is told by, so never a thing whose use asks for another thing or a wearable, and nothing a `LeftAlone` thing is ever told of.
A `Trader` is told of nothing to throw and of nothing to use but what it wears, since the rest is its stock, as [Trade](trade.md) says.
`InventoryView` is the player's bag as plain data: an `ItemRow` per item with its label, glyph, count, the slot it is worn in, the slots it could go in and the ones it takes as well by name, how far it flies and what it strikes for thrown by the player, by `Throws::of`, so a thing with no range of its own reads the player's reach and one a worn launcher launches reads the launcher's range and roll alone, the launcher's own row saying them as its `LaunchLine`, its armor as the `DiceRoll` it rolls, the sight in the dark it lends, its `shield` and its `attack_speed`, what it resists by the damage kind's name, its blow, its shot, its extra strikes, what it bestows as a `Bestowed` per stat, named and marked when less of the stat is better by `StatDef::lower_is_better`, its tags, what its triggers do and how its use is aimed or what it asks for, its charges, whether it is empty, when its next charge is due and whether it is attuned, whether it is `unknown`, `stuck` or `barred`, its `use_word`, what a game says it seems while it is unknown, the facets a game pushed, and for a thing that could be put on and is not, what putting it on would change as its `replacing`.
`Replacing` is that `Swap` in words: the slot, each `TakenOff` thing with the slots it gives up, the slots left bare, and the wearer's `Kit` before and after, its blow, its shot, its launchers, its sight in the dark, its shield and its attack speed, as a fight would decide them.
Every number on a row is the item's own component, the one `Loadout` reads, so an item spawned to fight is described for free and a game says nothing twice; an unknown thing's row keeps its name, its look, its count and where it goes, and what the bag's keys act on, and drops the rest, whether it is empty among them, so its use key stays.
`used` is what its triggers say of themselves in the registries' names, one line per effect led by its moment, `use: mends 5` or `on landing: 3 kinetic in a burst of 1`, a use led by the thing's `UseWord` where it has one, `drink: mends 5`, with a `use` and a `land` that say the same lines said once under `use or thrown`, or `drink or thrown`, each described with the item's own `EffectBonus` added so a thing its game made stronger says what it does as it is.
`InventoryPanel::new(list, detail)` is a modal the engine runs end to end, lettered `a)` to `z)` and in two steps, so no key means two things on it: a letter, a direction key or the cursors' confirm opens a row, only an opened row takes `InventoryKeys`' wear, drop, use and throw, confirm on an opened row uses it, and the close key goes back to the list and then puts the bag away.
A hotbar key on an opened row, with no count prompt up, puts the thing on that slot of the player's `Hotbar`, or says `The knife has no use to put on the bar.` of one with no use, and the list draws a slotted thing's key at its row's right edge, after the slot it is worn in, from `ItemRow::hotbar_slot`.
While a row is opened the direction keys walk on through the rows, held as well as pressed, the row walked to opened in turn and acted on by the action keys at once.
It is drawn as two framed boxes, each only as tall as it needs within the rectangle it is given from its top left corner: the list, whose foot offers its letters, and beside it, only while a row is opened or the bag is choosing, the detail box, which names the thing, describes it and offers its actions as buttons along its last row, `[e] wear`, only those that do something to it, none that would take off a worn thing that is stuck, in the words of `PackWords` and the thing's `UseWord`.
`RailScreen::pack(list_width, detail_width, height)` gives the two rectangles, the list a cell in from the map's top right corner and the detail box flush to its left, and while the bag is up every map cell is dimmed towards the surface, glyphs kept.
A game opens the bag on one thing with `InventoryMenu::open(row)`.
The drop key on a stack of more than one asks how many first, over the bag, and the confirmed count is dropped and closes the bag.
In the detail box the row opened is described and, if it could be put on, weighed against what is worn: what it replaces in its slot or that nothing is worn there, the hands it takes and frees, a stuck thing in the way, and each number that changes, old to new and by how much, `armor 1 -> 2 (+1)`, armor with dice in it by its dice and their means, `armor 1d3 -> 1d8 (+2.5 avg)`, a gain in the good tone and a loss in the bad.
What adds up, armor, extra rolls, resistances and stats, is weighed thing against thing, and the blow, the shot, each launcher's shot and sight in the dark by what the wearer would have before and after, its own blow called by `InventoryPanel::own`, `own` unless a game says `fists`; nothing is weighed while either side is unknown.
The use key uses a thing the way its use is written, which [Uses and charges](uses.md) describes; aiming a throw is the throw key's, which opens the targeting cursor, and firing is combat's.
A bag taller than its rectangle counts the rows it has no room for, `▲ 2 more` on the frame over its list and `▼ 3 more` on the rule under it, in the muted tone, and its list moves only as far as keeps the row picked out in view.
The screen does not read a key in the frame it opened, so a game that opens the bag on one of the bag's own keys, a throw key say, opens it and no more.
Every action closes every screen, since it spends a turn and the turn loop assumes nothing is up while it runs.
`ContainerView` is what the open container holds, as the shared `Row`, and which one is open is `OpenContainer`, the screen's own state rather than the world's: a container is not open, it is being looked into.
`ContainerPanel` opens itself on an `Interacted` whose verb is `open` on a `Container`, walks the rows, writes `Take { from, item }` for one or for all of it, and closes when the container goes out of reach.
Taking does not close the screen, because opening already cost what the definition said and a crate emptied a piece at a time would otherwise cost a screen a time, and an emptied container is still shown, empty, until the screen closes, since a screen that vanished as the last thing came out would read as a fault.
`GroundView` is what lies on the player's own cell, a `GroundRow` per thing in the order things were made, so a pile reads the same from one frame to the next, each with its `Row`, its count and what one of it is called; the nearby rail lists what can be seen, and this what can be taken without a step.
The standard pick-up key opens `GroundPanel` when more than one thing lies underfoot, a stack of several counting as several, and with only one plain thing there, or with no ground screen added, picks up as before; the screen lists `All` first and then each thing, lettered as the bag is, with `GroundMenu::selected` the row picked out and `ground_modal` its id.
`All` writes `PickUp`, a single thing `PickUpItem`, and a stack of more than one asks how many; either take closes the screen, which also closes itself once nothing lies there, and backing out spends nothing.
The count prompt, `Counting`, asks `Pick up how many` or `Drop how many` as its `CountFor` says, starting at all of them: a typed number replaces the count and Backspace takes off its last digit, `CountKeys`' `less` and `more` step it by one or by ten with Shift and `fewest` and `most` jump to one and to all, the cursor's confirm answers with that count, never with none, and closes the screen under it too, and the cursor's close backs out to it.

## Using it

An item is an entity carrying the components that say what it is worth, and Warren's floor is littered with two of them.

<!-- include: ../../../../examples/tutorial/src/bin/step04_things.rs:litter -->
```rust,no_run
/// A crust of bread, and how much it heals.
#[derive(Component, Clone, Copy)]
struct Crust(i32);

/// Drops a crust or a rock at `p`.
fn litter(commands: &mut Commands, rats: &Rats, p: Point, bread: bool) {
    if bread {
        commands.spawn((Item, Crust(8), Name::new("crust of bread"), Position(p), Glyph::new('%', Color::srgb(0.85, 0.72, 0.40)).on_layer(2)));
    } else {
        // Thrown up to 7 cells, for 1d4.
        let flies = Throwable::new(Some(7), Some((rats.bite, DiceRoll::new(1, 4))));
        commands.spawn((Item, flies, Name::new("rock"), Position(p), Glyph::new('*', Color::srgb(0.66, 0.66, 0.70)).on_layer(2)));
    }
}
```

The three screens are added the way every other panel is, each with its own rectangle and the words the engine has none for: `InventoryPanel::new(list, detail).title("Pack").called("pack").empty("Nothing but dust.")` for the bag, its two rectangles as `RailScreen::pack` gives them, `ContainerPanel::new(rect).empty("Stripped already.")` for what a crate holds, and `GroundPanel::new(rect)`, titled `Here` unless `.title` says otherwise, for what lies underfoot.

## The line

The engine knows that an item exists, where it is, what moving it costs, what putting it on displaces and what its combat components are worth in a fight.
It does not know what an item *is*: there is no `ItemKind` enum, no `Custom { id }` and no table of categories, and a potion, a cutlass and a key are the same `Item` told apart by the components a game hung on them and by the ids those components hold.
Every one of those ids points into a registry the game filled, so slots, tags, stats and damage kinds are all content and adding a twelfth hardpoint or a fourth ring finger is a registry entry.
The engine never names anything either, which is why `InventoryLayout` carries a title, a word for the bag and a line for when it is empty; the engine has no word for a sea chest and will not invent one.
A level folds down to the vocabulary the rest of the rules already speak, armor, dice of a registered damage kind, registered stats, charges and a pulse's period, so an enchanted blade needs no new machinery on the way to a blow.
The engine applies a level as the thing is made: `insert_parts` writes its `Armor`, its dice, its `Accuracy`, its `Bestows`, its `WornTimer` and its `EffectBonus` with the level applied, `Level` adding the same for each level.
The one exception is a level that compounds: `Loadout::attack_scale` reads `ItemLevel` beside `Compounds` and `Requires` at the moment of an attack, since what a level is worth then hangs on the wielder's stats.
What one level adds is still the game's content, written once where the game chooses: a `level` block on each item beside numbers that stay what the thing is at `+0`, a default per tag that each line writes over, a table, a curse or nothing.
Whether a thing is known and whether it stays on are the engine's to honour and the game's to decide: what `Unknown` withholds is withheld on every panel alike, and what `Stuck` refuses is every path that would take a thing off, so a game writing identification or a curse writes when its marker goes on and comes off, not a redaction of every panel and a check on every key.
Neither marker is put on, taken off or saved by the engine, since what makes a thing known, a use, a reading or a long wear, and what frees it are the game's, and a game keeps both in its own save.
`Unknown` hides what a thing is worth and never what it does, because a game whose unknown draught did nothing until named would have to mirror every effect, and the armor total still counts an unknown worn thing, marked as uncertain, because the total is what a blow meets, until a game that knows what the thing seems to be counts it so in `ViewSet::Annotate`, and clears the mark there for an unknown thing it knows cannot move the figure.
How many a stack holds is the game's, a `StackLimit` or none, and the engine keeps to it whenever a stack arrives in a bag, picked up, taken from a container or, as [Trade](trade.md) says, bought.
The container screen is take-only, because putting things back is a stash mechanic and the engine has no opinion about stashes.
Weight, bulk, encumbrance, durability, prices, and what makes a thing known or lifts a curse are each a game's rule over these components and these messages, and none of them is assumed here.

## Where it lives

`atglyph-rules` is tier 1 and has no Bevy in it: `equip.rs` is generic over the item handle, so the slot algebra, what a shape claims, what an equip displaces and which slot keeps what stays on, is proved with integers standing in for items and no `App` anywhere.
`Equipped` is that same code at `Equipment<Entity>`, which is the whole of what the Bevy layer adds to it, and a tool that weighed a loadout of definition ids would add no more.
`parts.rs` is how a thing's wear, charges, level and attacks are written, read through `Names`, and `items.rs` is `resolve_item`, what picking up, dropping, wearing and using come to, and `fill_stacks`, how an arrival fills stacks to their limits, so a front end with no `App` plays the same rule and both are tested with plain numbers.
`atglyph-bevy` is tier 2 and owns the three states and the moves between them, in `items.rs`, with the components a kind's parts become in `parts.rs`, which is also where the fold of what worn gear bestows lives, since only that layer knows what is worn right now, and where the two markers sit beside the resolver that honours them.
`atglyph-ui` holds the three screens and the count prompt, each split the way every panel is: the view is plain data with no colour and no rectangle in it, the collector refills it in `ViewSet::Collect`, and the presenter takes its rectangle in its constructor and draws in `PresentSet::Overlay`.
The split is what lets a game that wants a different bag screen keep the view and write its own presenter, and what lets the view be tested with a bag filled by hand.
