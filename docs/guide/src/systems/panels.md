<!-- documents:
     plugins: UiPlugin, AbilityPanel, AbilityViewPlugin, GearPanel, GearViewPlugin,
              HotbarViewPlugin, InspectPanel, InspectViewPlugin, LogPanel, NearbyPanel, NearbyViewPlugin,
              OffersPanel, OffersViewPlugin, PartyPanel, PartyViewPlugin, ScrollbackPanel,
              SheetPanel, SheetViewPlugin,
              TargetPanel, TargetViewPlugin, VitalsPanel, VitalsViewPlugin
     files: crates/atglyph-ui/src/lib.rs
            crates/atglyph-ui/src/tone.rs
            crates/atglyph-ui/src/facet.rs
            crates/atglyph-ui/src/focus.rs
            crates/atglyph-ui/src/cursor.rs
            crates/atglyph-ui/src/modal.rs
            crates/atglyph-ui/src/controls.rs
            crates/atglyph-ui/src/menu.rs
            crates/atglyph-ui/src/log.rs
            crates/atglyph-ui/src/view/mod.rs
            crates/atglyph-ui/src/view/vitals.rs
            crates/atglyph-ui/src/view/gear.rs
            crates/atglyph-ui/src/view/nearby.rs
            crates/atglyph-ui/src/view/inspect.rs
            crates/atglyph-ui/src/view/ability.rs
            crates/atglyph-ui/src/view/hotbar.rs
            crates/atglyph-ui/src/view/target.rs
            crates/atglyph-ui/src/view/offers.rs
            crates/atglyph-ui/src/view/sheet.rs
            crates/atglyph-ui/src/view/party.rs
            crates/atglyph-ui/src/panel/mod.rs
            crates/atglyph-ui/src/panel/vitals.rs
            crates/atglyph-ui/src/panel/gear.rs
            crates/atglyph-ui/src/panel/nearby.rs
            crates/atglyph-ui/src/panel/inspect.rs
            crates/atglyph-ui/src/panel/ability.rs
            crates/atglyph-ui/src/panel/target.rs
            crates/atglyph-ui/src/panel/offers.rs
            crates/atglyph-ui/src/panel/sheet.rs
            crates/atglyph-bevy/src/remains.rs
            crates/atglyph-ui/src/panel/party.rs
            crates/atglyph-ui/src/panel/log.rs
            crates/atglyph-ui/src/panel/scrollback.rs
            crates/atglyph-rules/src/forecast.rs
            crates/atglyph-bevy/src/throwing.rs
            crates/atglyph-ui/src/view/inventory.rs
            crates/atglyph-bevy/src/plugin.rs
            crates/atglyph-bevy/src/turn.rs
            crates/atglyph-render/src/terminal.rs
            crates/atglyph-render/src/map_view.rs
     fingerprint: 6976839a -->

# Panels

A panel is three things and never one: a view, a collector and a presenter.
The view is a resource of plain data, the collector is the system that refills it each frame, and the presenter is one way of drawing it.
The query is the half worth sharing, because "every actor in the viewshed, nearest first, with a health fraction and a relation" is the same sentence in every roguelike and a gold-ruled rail with small-caps headings is one game's taste.
So a game takes all three, or the first two and draws its own, or neither.

## Turning it on

`UiPlugin` is the base every other plugin here needs, and it draws nothing: it holds `Tones`, the `Palette`, `Modals`, the direction and cursor bindings and the repeat pace, the `Focus` and the `Sighted` list, the `Controls` registry, and the `MessageLog`.
The log lives here rather than with the panels that draw it because a game writes to it from its own systems whether or not anything draws it, so a headless test adds this plugin and has a log with no panel in sight.
It chains `ViewSet::Sight`, `Collect`, `Annotate`, `Settle` and `Speak` inside `PresentSet::Narrate`, the frame's work-out-what-to-say phase, and `finish` declares `depends_on::<CorePlugin>`.
`ViewSet::Settle` is where the engine finishes a view from what the game pushed, after it has had its say: the trade screen counts things alike as one row there, only once the game has noted what tells one apart.
Each panel after that is its own plugin, constructed with the `Rect` it draws in and whatever titles and hints it carries, and it adds its view plugin behind it when the game did not.
A strip draws in `PresentSet::Chrome` and a screen in `PresentSet::Overlay`, which is what makes a modal cover the thing it is about; the settings and records screens are drawn after the whole of `EngineSet::Present`, and the title ahead of the input phase, for the reasons their own pages give.
`VitalsPanel`, `NearbyPanel`, `PartyPanel`, `GearPanel` and `LogPanel` are strips; `InspectPanel`, `AbilityPanel`, `SheetPanel`, `OffersPanel`, `ScrollbackPanel` and `TargetPanel` are screens, and every screen has a modal.
Which of the two layers declares it is not the same for all six, and the rule is that it goes wherever the behaviour is: the two cursors are the view's, so `InspectViewPlugin` and `TargetViewPlugin` declare the modal and the key themselves and a game that takes the view alone still gets a cursor it can open, while `AbilityPanel`, `SheetPanel`, `ScrollbackPanel` and `OffersPanel` declare theirs in the presenter.
A key that opens a screen is declared in `finish`, after the game's own so a controls screen lists the game's groups first; the offers screen is the one with no key of its own, since it opens on a crowded bump or on the interact key.
`LogPanel` and `ScrollbackPanel` have no view plugin at all: both draw `MessageLog`, one as the last few lines along the map and one as a whole scrollable screen, and neither knows the other exists.
What each collector cannot work without it declares: `GearViewPlugin`, `SheetViewPlugin` and `InspectViewPlugin` need `Registries`, `NearbyViewPlugin` and `InspectViewPlugin` need `CombatRules` for the relation a row carries, and `OffersViewPlugin` and `OffersPanel` depend on props.
What is optional is read as optional: `VitalsViewPlugin` reads `NoiseHeard` through `reads`, so a game with no noise shows no reading rather than failing to start.

## The model

`Row` is one entity as a panel reads it: the `entity` itself, the `label` from its `Name`, its own `Glyph`, which is content rather than theme so a green slime stays green in every palette, a Chebyshev `distance`, an optional `relation` and `health`, since a thing on the floor has neither, an optional `alert`, `work` and `doing`, and the `facets` a game pushed.
`RiseRow` is how far remains that will rise have come, the game's word for it from `RemainsPlugin::rising_word`, the turns lain and the turns needed, set on a thing's `rise` only while the game names that word; the rail draws it after the name as the word and a bar of a cell a turn, five at most, filled in proportion and rounded down, and a narrow rail clips the name to four characters first, then drops the word and keeps the bar, then clips from the end.
`WorkRow` is what an actor is working at, the kind's word, the target's name and the turns left, filled through `Workings`, and `doing` is the tactic that decided its last turn; the rail writes the work's word, else the game's word for that tactic through `ActivityWords`, keyed by tactic name, else the alert, so a monster that has you in sight and is running reads fleeing rather than hunting, and inspect adds a work line from `InspectPanel::working`'s templates, `"{doing} the {target}, {left} left"` by default.
`Alert` is `Unaware`, `Searching` or `Hunting`, three readings and no more because three is what the engine can say without guessing; what each is *called* is the presenter's, since one game's monsters sleep where another's stand idle.
`Bar` is a label, a value, a maximum and a tone, and `fraction` is how full it reads.
A view holds no `Color`, no `Rect` and no string the game did not supply, so the same data serves the terminal panels, a game's own drawing and a test that never opens a window.
A `Facet` is what the engine cannot know: `Facet::new(key, text)`, a key that is a plain word the game's code names, the words, and a tone, and as an escape hatch its use is a signal, since two games pushing the same key means the field belongs in the view.
The engine fills the row in `ViewSet::Collect`, a game's system pushes in `ViewSet::Annotate`, and the presenter prints what it finds in the order it was pushed.
`ToneId` is a semantic role interned in `Tones`, `Palette` is the colour per role, and eleven are interned before anything is authored, `text`, `muted`, `good`, `bad`, `notice`, `title`, `frame`, `surface`, `select`, `hit` and `kill`, and their ids are constants so nothing looks them up.
A tone with no colour falls back to `text` rather than panicking, and every uncoloured tone is named once at `OnEnter(Playing)`, which is visible in a playtest and cannot spam a frame.
A status's tiers bring tones of their own: whenever the `Registries` change, `UiPlugin` declares one per tier of every status, named `status: <status>: <tier>` so two statuses whose tiers share a name keep their own colours, and coloured from the tier's `color` in the status file, so a game never sets it again; `tone::tier_tone` hands back the id, `text` for a tier with none.
`Sighted` is refilled twice a frame rather than once, at the head of the input phase and again in `ViewSet::Sight`, because those are two different moments: the turns run between them, and a list collected before the player's key was resolved is not the list the panels draw.
`InSight` reads it as actors nearest first and then things nearest first, which is the order the nearby rail prints, by `PlayerSight::shows`, the question the map asks, so an actor `Concealed` in the dark is left out, as are a prop nobody has spotted and a prop that is only `Scenery`; an actor only `Sensed` beyond sight is drawn on the map but never in sight, so no panel lists it, Tab never stops on it and no aim opens on it.
It lists only what stands where the `MapView` draws, when there is one, so a viewer that sees the whole place, `Viewshed::everywhere()`, lists nothing off the screen; the inspect cursor reads what stands under it rather than the list, so it still names a machine the rail passes over.
`Focus` is the one entity picked out of that list, held by entity rather than by cell so two things on a tile are two stops, and a focus on something that has left sight is treated as none rather than as an error.
The rail highlights it, the look cursor opens on it and an aim opens on it when the aim can take it, so the row picked out and the thing aimed at are one choice.
An aim put away, fired or not, leaves nothing picked out, so the rail is not left pointing at what a grenade already landed on; what it was fired at is kept apart as `LastAimed`, and the next aim opens there when nothing is picked out.
`VitalsView` is the player: a label, a list of `Bar`s, armor, the true total less the `armor` the player's `Seems` takes off, with `seeming` when it took some and `armor_uncertain` while anything the player wears is `Unknown`, which the strip writes `armor 5?` since the figure is not settled while one is worn, and armor with dice in it is read as the average of the roll with `armor_rolled` set, which the strip writes `armor ~7`, and which a game clears in `ViewSet::Annotate` for unknown things it knows cannot move the figure, status badges, game facets, the turn, the position, whether the player is seen, for a player that `Hides` while stealth is running, the `LightBand` it stands in, and how loud it has been.
Each status the player holds is listed once however many of it are stacked: one with tiers as a facet keyed `status`, the name of the tier its count reaches in that tier's tone, `badly poisoned`, and one without tiers by its badge, if it has one.
`exposure` is `None` without lighting, and the strip prints it beside seen or hidden, since the same band decides how well a watcher sees the player and how hard it is to hit.
`Seems { armor, blow, shot, accuracy, blow_aim, shot_aim, blow_level, shot_level, evasion }`, kept by a game on an actor whose player does not know every number of what is worn, is how much more it truly has than it seems to (and, in levels, how many of a thing's it does not know), and the vitals, the look cursor's forecast and the targeting box each take it off and set their `seeming` for the game to say why.
`Seems::aim(seems, attacker, target)` reads both sides into the `AimShift` a chance to hit is reckoned with, the attacker's accuracy and levels and the target's `evasion`, which comes off the target's evasion stat among its adds, so a status holding the stat holds it still; a side with no `Seems` is taken as it truly is.
`NearbyView` is `actors` and `things` as `Row`s with the `focused` `Sighting` and `from`, where the player stands, the player's followers left out under `NearbyFollowers::LeftOut`, and `NearbyPanel::statuses` and `beneath` say on the rail what holds each actor and a facet's words on lines under its row.
`NearbyPanel::statuses` names each status with a badge or with tiers once beside its name however many are stacked, by the tier its count reaches, and a sleeper as doing its `asleep` word.
While a row is picked out, by Tab with no cursor open, the rail marks its tile in its `CursorStyle` and draws the look cursor's line from the player out to it, so Tab alone shows the way there that the look cursor shows; `NearbyPanel::line(tone)` sets its tone, `Tones::MUTED` by default, and `None` draws none.
The rail paints a facet whose tone is not `text` in its own tone, a tier's colour among the row's words, and the rest of the row in the row's tone; `paint_row` takes those spans as `Words`, so the party rail draws its rows by the same routine.
`PartyView` is a `Row` per actor whose `Leader` is the player, in the order they joined, with those on another map listed in `elsewhere`, and `PartyPanel` draws each with its health washed in the vitals' own tones, `health_tone`, and nothing at all while nobody follows.
`GearView` is a `GearSlot` per registered slot in declared order, filled or empty, since what is not worn reads as clearly as what is, with a worn thing's charges when it holds more than one and is known, `stuck` for one that will not come off, which the panel writes `will not come off` in the bad tone as the bag does, a fed weapon's rounds as the `ammo` facet [Ammunition](ammunition.md) describes, and `primary` false only on a two-hander's claimed hand and on the free slot a worn versatile blow names, whose row is the same item worn twice; the versatile blade's slot stays free to fill in `Equipped`.
`GearPanel::held_as(label)` draws such a slot as the game's `label` in the muted tone in the item column, `╰ both hands`, in place of the item a second time; without it the slot names the item again with nothing it notes.
`GearView::lines` are a game's own, a `GearLine::new(name, item)` each pushed in `ViewSet::Annotate` for something kept ready that no slot holds, a second weapon a turn away or what a throw will take, and the panel draws them under the slots in the slots' column, in the order pushed, one holding nothing as an empty slot reads.
`InspectView` is where the cursor is, `from`, where the player stands while the cursor is up, what the ground there is called, whether it burns, what gas hangs there, the `Row` under it, `unknown` when that is a thing not yet known, which the panel says in place of anything more, or what the game pushed on `seems` in its place, what someone there `wields`, every worn thing it strikes or shoots with, and what else it `wears`, each as a sentence names it, and a `Duel` fought at the distance the cursor stands from the player, each side counted as it would fight once in reach and at the speed `Speeds` gives it, so a monster across the room still reads in turns and a hasted one in its own; an actor only `Sensed` there is named by its name, glyph and distance alone with `sensed` set, since sensing says that it is there and nothing more; no duel and no odds are forecast with an ally, with one of a side the player's side `CombatRules::spares`, whose blows never land on it, or with anyone in a peaceful place.
`shield` is the one the subject holds raised, by its name and what it blocks, the one `Loadout::shield` says a blow is rolled against.
For an `Item` under the cursor the view reads what the bag would say of it once carried: the `blow` it is swung with, the `shot` it fires, the `armor` it rolls, a `DiceRoll` flat for flat armor, what it `blocks` while worn and the `attack_speed` it leaves its wearer, each kept back while it is not yet known.
Its collector builds `blows` and `shots` for both sides, packs each pair with `Loadout::arms` and hands that Chebyshev gap to `Combatant::armed`, so an actor carrying only a gun reads dangerous across the room and harmless once you are beside it.
One with no shot of its own that wears a launcher is counted shooting what `Throws::launched` says it has ready, the launcher's strike to the launcher's range, so an archer is forecast shooting rather than brawling.
Each side's attack is counted as the resolver makes it: `Combatant::piercing` for the share of armor it ignores, `scaled_pct` for the stat it grows with and `scaled` for the level of the thing it is made with, at the level its `Seems` says it seems to have, and rolled armor at its average, since a forecast rolls nothing.
Each side's shield is counted through `Combatant::guarding`, by the attacks it can meet in its bearer's turn, and each side's blow costs what `Loadout::attack_cost` charges it, so a worn `AttackSpeed` slows the forecast as it slows the fight.
Each side's chance of landing what it would attack with from there comes from `Marksmanship::at_distance` and scales its `Combatant` through `hitting`, and the player's own is kept as `odds` for the panel to print under the forecast, the same lines the targeting cursor prints.
Each side is counted at what it truly wears, as a fight would count it, less every figure its `Seems` takes off: its armor, its blow and its shot, the accuracy and the unknown levels of what it attacks with, and the evasion the other side's chance to hit is reckoned against, by `Seems::aim`; so a game that keeps a `Seems` on each wearer of a thing not yet known has both sides forecast as they seem, and `seeming` says something was taken off.
A `Prop` is named and never duelled, since a crate's health is there to be broken rather than fought, and `is_a_threat` is what a presenter of a game's own asks when it wants the forecast only against something the player is at odds with.
`InspectPanel` sits over the map but never over what it describes, which is the engine's rule since a panel hiding its subject is wrong in every game: `place_inspect` moves it into `InspectPlacement` at the mirror of its rectangle in the map, or where the game's `else_at` says, while any cell of the cursor's tile or of a tile a tick stands on would sit under it, and keeps it there until the cursor goes under it again so it does not swap sides at every step; it says how far off its subject stands, `here` for what lies where the player stands.
It says what the subject wields beside its name, `o orc, wielding an axe`, or wrapped onto the rows under it when the two do not fit, and what else it wears under where it stands, `wearing a cap`, wrapped onto as many rows as it takes rather than cut short, by its `gear(wielding, wearing)` templates with `{what}` for the things listed as a sentence lists them, `a cap and a jerkin` or `a cap, a jerkin and leggings`; an item's lines follow, `armor +1`, or `armor 1d8` for armor with dice in it, `blocks 1 a turn at 50%` and `attack speed 95`, and under the forecast the raised shield, `kite shield: blocks 2 a turn at 50%`.
While the cursor is up the panel draws a line from the player to the cell looked at, each cell between washed on the aim's pulse, a brightness running along the line, in a tone of its own, and neither end tinted, so the player's tile keeps its look and the cursor's its mark; it is cut where the map's viewport ends, the panel covers it, and with the cursor on the player's own cell there is none.
`InspectPanel::line(tone)` sets that tone, `Tones::MUTED` by default and any tone but the aim's so looking never reads as aiming, and `None` draws no line.
`InspectPanel::fitted` draws the frame round what the panel holds, no taller than its rectangle and never shorter than four rows, keeping whichever of the rectangle's top and bottom edges is nearer the screen's, its bottom on the lower half and its top on the upper, so a monster with two lines takes no more room than one with ten and the rows it leaves are not drawn over.
What it holds is measured by the same paint pass that draws it, run once into nothing, so the frame cannot disagree with what it frames; where the panel is placed is still worked out from the whole rectangle.
Each of `InspectView::facets` is drawn whole or not at all, wrapped on spaces onto as many lines as it takes rather than cut to one with an ellipsis, so a monster's five traits read as sentences; whichever the rectangle has no room for are counted on its last row in the muted tone, `InspectPanel::more("{n} more")` by default and a game's own words in its place.
A screen that points at a cell marks it in a `CursorStyle`, set with each panel's `cursor(style)`: `InspectPanel` in `CursorStyle::ticks()`, `-` either side and `|` above and below in the select tone breathing toward the title tone, `NearbyPanel` in `CursorStyle::glow(Tones::SELECT)` and `TargetPanel` in `CursorStyle::glow(Tones::TITLE)`.
A glow washes the tile's background and leaves whatever stands there drawn over it; ticks stand on the four tiles round it and leave the tile itself as the map drew it, never on a tile where the map drew someone, so the side someone stands on goes unmarked, and with someone on every side the tile is washed as a glow washes it.
`in_tone` and `breathing` change a style's tone and the tone it breathes toward, `None` to sit still, and `cursor::mark`, or `CursorMap::mark` as a system parameter, is the one drawing of either, so a game's own screen points at a cell as the engine's do.
`AbilityView` is an `AbilityRow` per ability the turn-holder knows, in registration order so a key bound to the third row stays bound to it, each carrying its costs, requirements and effects as sentences, every reason it is refused, and `slot`, the key of the hotbar slot it sits in when it is on the bar, which the menu draws at the row's right edge.
The hotbar is the player's `Hotbar`, nine slots each holding an ability or a carried thing, which [Abilities](abilities.md) keeps filled from what is known and what is carried, and `HotbarKeys` are the keys that use them, the digits 1 to 9 by default, listed on the controls screen under `Abilities` as `EngineKey::UseSlot`.
`AbilityPanel` adds them, and `HotbarViewPlugin` behind it: while no screen is up and the player holds the turn a slot's key aims the ability in it through `AimAt`, so a cooldown or a cost refuses it in its own words, uses the thing in it through `AimUse`, as the bag's use key does, and an empty slot says `Nothing on 1.` and spends no turn; while the ability menu is up, a slot's key puts the row picked out in that slot and leaves the menu open, and the menu's footer says `use` for an ability that opens no cursor and `aim` for one that does.
`HotbarView` is a `HotbarRow` per filled slot in slot order, its `key` as one character, its `name`, the ability's or the thing's own, its `cooling`, hundredths of a step until an ability is ready, nought when it is and for a thing, and its `charges`, a thing's charges left and most, `None` for an ability, for a thing of a single charge and for one not yet known, as in the bag; an empty slot has no row, so a rail drawing every row it is given draws the bar as it stands.
The engine draws no hotbar itself: `HotbarViewPlugin` keeps the view for a game's own rail, and in a game with no `Abilities` lists only the things slotted.
A system that writes `AimAt` runs in the `AimAsk` set, as the engine's own panels and hotbar do, so what an ability aimed at allies is foreseen to do each of them is worked out after the request and before the cursor reads it, and the cursor opens on an ally the ability would do good, the user among them only for `Aim::AllyOrSelf` and never for `Aim::Ally`, a boon it lacks as well as a mend on one that is hurt, by `Abilities::helps`, the rule a mind's tactic aims by; a writer outside the set may have its request read first, and the cursor then opens only on the hurt.
`TargetView` is what is being aimed, `using` when it is a thing's use, the cursor, the footprint, the flight, what lies beyond it, whether the aim is legal, why not, a `Row` per target, and `unknown` when what is named is not yet known, whose reach the box leaves out, and for a use whose footprint, refusals and targets as well, drawing a plain line to the cursor that cycles to anyone, and for a throw its chance to hit, since only a thing that strikes is rolled, `falls_short`, a `FallsShort` naming whoever the thrower sees at the cursor, or nobody, when a throw stops short of where it was aimed, since a throw is not refused for falling short, and `launcher`, the name of the worn launcher a thrown thing goes from, empty for a thing thrown by hand.
Its chance is reckoned with `Seems::aim`, the user's accuracy and levels and the target's evasion as they seem, and `seeming` says when that took anything off; its `facets` are what the game added about the aim in `ViewSet::Annotate`, which the box prints under the chance, as a game whose chance is `seeming` says why.
`TargetPanel` draws the footprint over the map and describes the aim in a framed box, drawn only while the cursor is up so a game sets it over the bottom of its rail: what is aimed, `throw knife`, or `shoot pellet from sling` for a thing a worn launcher launches, the range, the target in its relation's tone, then, for a throw that falls short, `falls short of the goblin` in the bad tone with the name in its relation's tone, or `falls short` alone, then the chance to hit and each of the model's lines, or the reason the aim is refused where the chance would be; a thing's use is boxed as an ability is, with no chance, since a use is never rolled, and a thing not yet known is boxed by its name and `unknown` alone, with no range or target.
The view also holds the `AimRange`, how far the aim reaches against how far the weapon reaches with no penalty and at all, and the `Odds` against whoever living a shot or a throw would strike, asked of `Marksmanship` as the resolver asks it, so a throw a body intercepts shows the chance against that body and the range to it; a throw's range is read from `Throws::of`, the thrower's own reach for a thing with no range of its own and a worn launcher's range for a thing it launches, as the throw itself is.
The aim names, rows and reads odds against only what the player sees, by `PlayerSight::shows`, so a shot is confirmed only at someone shown, and one only `Sensed` is neither named nor given a chance; a throw or a use at such a cell still flies there and lands by its resolver's own rules.
One the user spares is nothing to aim harm at: an aim that is not at allies, `Ally` or `AllyOrSelf`, never opens on one nor stops on one as Tab cycles, and the preview of a shot or a throw flies past one to whoever stands behind, as the resolvers fly it, so a shot at the spared one itself names nobody struck.
`AimAt`, `AimUse`, `AimThrow` and `AimFire` are how a key asks for a cursor, and the cursor writes the `Intent` itself on confirm; `AimUse` uses at once a thing whose use lands on its user, opens the bag choosing for one whose use asks for a thing, and opens nothing for one that cannot be used now, saying why in the log as [Uses and charges](uses.md) says, so a game's use key writes it for anything; `AimThrow` likewise opens nothing for a thing its thrower cannot throw, one with no range in a game with no reach.
`OffersView` is an `OfferRow` per verb the player is offered where it stands, with its cost in hundredths and the reason a refused one is refused.
`SheetView` is the character sheet: stats with every `ModifierRow` that made them what they are, resists, strikes, each a `Strike` of kind, dice, range and `also`, the wielder's own roll beside a worn blow for one marked `AddsOwnBlow`, said as `1d4+1d2`, its speed as `Speeds` reads it for the queue, statuses and what is worn.
Its armor is the `ArmorRoll` a blow meets, said as the dice it rolls, the hide's and the gear's together, where the vitals strip has room only for its average.
A `StatusLine` is one status however many of it are held, named by the tier `held` reaches, with the longest time left of them and what it ticks and mends as dice; the sheet writes the count after the name, `badly poisoned ×5 9 turns`, and a status put on until it is cured with no count of turns at all.
A presenter reads a view, reads the `Palette`, and writes cells to the `Terminal`; it owns no state and makes no decision a game might want made differently.
`panel::split_right`, `split_bottom` and `split_top` hand back both halves of a cut, and `RailLayout` makes the cuts of the screen most roguelikes draw, a map, a log and a rail, from a few numbers into a `RailScreen` of plain rectangles: no resource holds every panel's rectangle, and the game keeps the cut in its own struct.
`clear`, `frame`, `section` and `bar` are public so a game taking the view and drawing its own does not rewrite a box-drawing routine, and `ListMenu` is the selection a screen keeps.
A strip clips a long line and a screen wraps it, because on a strip a cut line is a cut line while on a screen the reader opened in order to read.
The log strip is the first exception, since the end of a line is as often what it was for as its start, how much a blow took or what a shield caught: `LogPanel` wraps each line onto the rows it needs, its names keeping their colours across the break, and shows as many of the newest as fit whole, so the strip never starts partway through a sentence, and only a line taller than the whole strip is cut, its start shown and an ellipsis where it was cut.
The gear panel's exception wraps a name too long for its row onto the rows it has spare, and moves its words to the line under it, rather than cut the name that says what the thing is, and never takes a row a slot below it needs, and the nearby rail's is to clip a long name from the end and keep what it is doing whole after it, `Grubnak the… (unaware)`, only clipping the two together when the row is too narrow to keep four characters of the name beside the state.

## Using it

Adding panels is the whole of the cheapest way in: each plugin holds its rectangle, reads a view the engine keeps current, and draws itself.

<!-- include: ../../../../examples/tutorial/src/bin/step09_panels.rs:panels -->
```rust,no_run
        // Each panel draws a view the engine keeps current, in its own
        // rectangle. Add the ones your game has a use for.
        .add_plugins((
            VitalsPanel::new(screen.vitals).heading("Vitals").bars(10),
            NearbyPanel::new(screen.nearby).titled("").headings("In sight", "On the floor"),
            LogPanel::new(screen.log),
            // `x` opens the look cursor; this says what it is on.
            InspectPanel::new(screen.over_map),
            // `p` opens the whole log, scrollable.
            ScrollbackPanel::new(screen.scrollback),
            // `?` lists every key, and the rail's last row says so.
            ControlsPanel::new(screen.controls).hint(screen.hint),
        ))
```

What the engine cannot know arrives the other way, as a facet pushed onto a row in `ViewSet::Annotate`.

<!-- include: ../../../../examples/tutorial/src/bin/step09_panels.rs:annotate -->
```rust,no_run
/// The rail has room for which floor this is.
fn note_floor(mut vitals: ResMut<VitalsView>, map: Res<WorldMap>) {
    let depth = floor_of(map.current());
    vitals.facets.push(Facet::new("floor", format!("floor {depth}/{FLOORS}: {}", name_of(depth))));
}

/// What a rat is up to, as a note on its row in the nearby list. Fleeing
/// is this game's rule, so the engine prints the note without knowing it.
fn note_what_a_rat_is_doing(mut nearby: ResMut<NearbyView>, tones: Res<Tones>, bestiary: Res<Bestiary>, rats: Query<(&Kind, &Health)>) {
    let fleeing = tones.get("fleeing").expect("declared in Warren");
    for row in nearby.actors.iter_mut() {
        let Ok((kind, health)) = rats.get(row.entity) else { continue };
        if health.current * 100 <= bestiary.defs.get(kind.0).flee_at * health.max {
            row.facets.push(Facet::new("mood", "fleeing").toned(fleeing));
        }
    }
}
```

## The line

The engine owns the query and the game owns the look, and every escape from the look is cheaper than the one below it: retitle and move the rectangle, swap the palette, keep the view and write the presenter, or add neither plugin.
Opt-in is per panel and not per crate, so a game with no equipment adds no gear panel and nothing in it ever runs.
A widget takes a `ToneId` and never a `Color`, because a widget that took a colour is a widget every game forks; there are no literals in a presenter and no colour in a view.
No engine type, doc or constant says weapon, spell or monster: a game's vocabulary reaches a panel as a `Name` on an entity or a `Facet` on a row, and nothing in between learns a word.
The engine will not guess a name, so a game that renames a thing and forgets the `Name` shows a stale row, which is the honest cost of a component over a trait a game would have to implement to hand back one string.
Arithmetic that is really about the rules is not a panel's: the inspect panel's forecast is `atglyph::rules::forecast`, resolved through the same mitigation pipeline a real blow goes through, so a duel that reads wrong is a rules bug with a test rather than a drawing bug.
Which of the two attacks that forecast counts is the resolver's own rule, held in `Arms::at`: the panel hands over both sets of rolls and the gap the two stand at and picks nothing for itself.
A game's annotate system names `ViewSet::Annotate` and never orders itself after a collector function, so the engine may split a collector in two without breaking it.
Views are rebuilt every frame rather than on a turn boundary: a frame already rewrites every cell of the map, and a panel that is one turn stale is the kind of bug that survives to a release.
The engine never opens or closes a modal; a key handler does, and the run conditions read the stack.
What the engine does not get is a widget toolkit: no text entry, no scrollbars, no drag, no focus traversal and no key-rebinding screen, because those belong to an application rather than to a roguelike.
The test for whether a panel belongs here is whether it needs engine state to build one: the nearby list needs the viewshed, the settings screen the registry three crates read, and the title the hold on the run and what its save slot holds.
A view carries an `Entity`, which is why views are tier 2 and only their arithmetic is not.

## Where it lives

`atglyph-rules` is tier 1 and holds the derivations, so `expected_damage`, `blows_to_fell`, `turns_for` and `duel` are property-tested over plain numbers with no `App`, and are as usable by a balance report as by a screen.
`atglyph-ui` is tier 2 and holds everything that names an `Entity`: `view/` is the data and the collectors, `panel/` is one terminal presenter each, and `tone.rs`, `facet.rs`, `modal.rs` and `focus.rs` are the four small registries they all share.
Keeping the presenters in a module of their own is what lets two of them draw one view, and what lets a game delete all of them and keep the data.
`atglyph-render` sits below and owns the surface: a presenter writes `Cell`s into a `Terminal`, and one that paints over the map writes a tile through `MapView`, which knows where the tile sits and how many cells it spans.
`atglyph-bevy` gains nothing from any of this; it fixes `PresentSet`, and the components a collector reads are the ones the engine already had.
