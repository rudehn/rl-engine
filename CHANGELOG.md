# Changelog

All notable changes to atglyph are documented here.
The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
atglyph is not on crates.io yet, so a game depends on a release by its git tag, as the README shows.

## [Unreleased]

### Added

- A modal may be held, `UiApp::add_held_modal(name)` or `Modals::declare_held`, and `Modals::is_held` says whether one is: the close key passes over a held modal on top and leaves it, and whatever is under it, open, for a choice that must be made once it is up, which the game closes itself. **Breaking:** a game that implements `UiApp` for a type of its own adds `add_held_modal`.
- An actor may be sensed, `Sensed`, which the game puts on and takes off: on the current map and not seen, out of the player's sight or concealed in the dark within it (`PlayerSight::senses(at, on, concealed, sensed)`), the map draws it where it stands over whatever its cell draws, its glyph's colour recalled by `TileAppearance::sensed`, a `Memory` defaulting to `Memory::SENSED`, a bright magenta, and leaves it out of `DrawnActors`, and the look cursor on it names it, `InspectView::subject` holding its name, glyph and distance alone with `InspectView::sensed` true and nothing else read, and reads one seen on the same cell first; `PlayerSight::shows` never reads it, so nothing sensed is ever in sight, listed, cycled to, aimed at or narrated, and one in sight is seen as anyone is. **Breaking:** a game that writes an `InspectView` literal adds `sensed: false`.
- A tile may be revealed, known before it is seen: `Knowledge::reveal(p)` makes `p` of the current map explored and revealed (`Knowledge::is_revealed`) until the first sight of it (`Knowledge::mark`) makes it a tile like any other, leaves a tile already seen as it is, and remembers nothing standing on it, which is the game's to put through `Knowledge::see_still`; the map draws a revealed tile out of sight, and the still thing remembered on it, in `TileAppearance::revealed`, a `Memory` defaulting to `Memory::REVEALED`, a cool green beside the default memory's cool blue; a save keeps every map's revealed tiles (`KnowledgeSave::revealed`), and one written before them loads with none. **Breaking:** a game that writes a `KnowledgeSave` literal adds `revealed: Vec::new()`.
- A `land` trigger may land only on whoever the throw struck, `struck: true` in a trigger (`TriggerSpec::struck`, `Trigger::struck`), and on nobody when it missed, a shield turned it aside or it struck nobody, whatever stands where it came to rest, its cells and so what it gives off still where it came to rest; a throw reports whom it struck beside its `land` as `FiredStruck { carrier, struck }`, and a `struck` on any other moment is refused by the trigger's moment. **Breaking:** a game that writes a `Trigger` or `TriggerSpec` literal adds `struck: false`.
- A throw with no strike whose thing has a `struck` landing is an attack on whoever it meets: rolled to hit and met by a shield as a throw that strikes is, dealing no damage of its own, so `ItemEvent::Thrown::struck` and `FiredStruck::struck` are the one it hit and `None` on a miss or a block; `ThrowAs::aimed` says whether a throw is rolled (a strike, or a landing that acts on whoever it struck, `Triggers::lands_on_struck`), and a strikeless throw without such a landing is never rolled, as before. **Breaking:** a game that writes a `ThrowAs` literal adds `aimed`.
- A tile may have a warning look, `warning: (glyph: 'o', fg: (1.0, 1.0, 1.0), bg: (0.3, 0.3, 0.3))` in a tiles file with a look's own fields or `TileProps::warning`, a line with a warning and no look of its own refused by the tile's name; `TileAppearance::from_tiles` keeps it beside the tile's look (`TileAppearance::warning`), and the map draws a cell in sight in its uppermost tile's warning look, the surface's if anything lies there, under light as any cell is, from the warning turns through the on phase, for each turn `TileCycles::state_at` says that tile's cycle is in `CycleState::Warning` or `CycleState::On` there for the turn about to be spent, `Turns::turn_number() + 1`, so the screen before an on phase always warns, a remembered cell always in its own look. **Breaking:** a game that writes a `TileProps` literal adds `warning: None`.
- A gas may be vented by a tile: `vent: (tile: "vent", amount: 400, cycle: (on: "2d4", off: "2d10+9", warns: 2))` in a gas file (`GasDef::vent`, a `GasVent`), every cell of that tile on the map being played giving off `amount` each whole turn its `Cycle` is on, or every turn with no `cycle`; a `Cycle` (`atglyph_rules::cycle`) is an on phase then an off phase, each rolled from its dice for every cycle and at least one turn, the last `warns` turns of an off phase in `CycleState::Warning`, cycle 0 beginning at an offset so a cell may be anywhere in it at turn 0, and `Cycle::state_at` walks to a turn from cycle 0 or a `CycleCursor`; each cell's rolls are hashed from the seed, the map, the cell and the cycle's number (`TileCycles::state_at`, the domain `atglyph.cycle`), so vents run out of step, about one in five is on at arrival at the design's dice, and nothing goes into a save; `gas::load` refuses, by the gas's name, an `amount` of 0, an `on` or `off` that could come to less than one turn and a cycle with no `warns` on a gas that `inflicts`, and `GasPlugin` refuses play naming the gas and the tile when no tile has the vent's name. **Breaking:** a game that writes a `GasDef` literal adds `vent: None`.
- A surface tile may name what a body on it tramples it to, `trample: "flat"` in a tiles file or `TileProps::tramples_to`, and what it becomes by chance each whole turn, `becomes: (chance: 100, to: "tall")` or `TileProps::becomes`, the chance out of `CHANCE_IN` (10,000); `TileChangePlugin` decides each pass every change these call for and then makes them, trampling under every actor however it got there and rolling each turn from the seed, the turn and the cell on the current map only, a change into a trampling tile waiting while a body stands on it. **Breaking:** a `TileProps` or `TileTables` written as a struct literal adds `trample` and `becomes`.
- A tile has a `rank`, `rank: 19` in a tiles file or `TileProps::rank`, lower holding the surface against what is laid over it and `DEFAULT_RANK` (100) when left out, and `WorldMap::lay_surface` lays a tile only where nothing lies or the tile's rank is no weaker than what lies there. **Breaking:** a `TileProps` or `TileTables` written as a struct literal adds `rank`.
- A recipe may hold rock out of growth at the middle of the map, `reserve: (w: (44, 56), h: (28, 34))` in a layout file or `Accrete::reserve`, published as `Reserved`, and `Basin` fills it with a great body of liquid ringed by a shore, with an optional narrow `Spit` running out to its middle.
- `Veins` wanders across a map dropping blobs of a liquid, each kept only where the dry floor stays whole, so what refuses a blob leaves narrow fords.
- `Ruins` builds derelict buildings over a grown floor, embedded in rock, standing free or in clusters, eroded so the caves look to have swallowed them, each kept only if the dry floor stays whole and published as a `Ruin`.
- A recipe may open with a shape, `opening: "great cavern"` in a layout file or `Accrete::opening`: the first piece is drawn from it wherever on the map it fits, for a shape too large to find room once growth is under way, which no district need draw.
- `Patches` lays clusters of a tile over open ground, on the surface layer when the tile lies there, keeping off liquids, bridges, openings and the ways in and out; `DepthCurve` says how many a depth gets by Brogue's autogenerator formula.
- `Winding`, a tunnel drawn as a drunkard's walk held to a heading, is a shape a layout file can name: `Winding(width: (1, 2), length: (8, 24), wander_pct: 35, bulge_pct: 15)`.
- `Liquids` lays water, chasms and lava as Brogue does: blobs of a cellular automaton tried across rock and rooms, kept only where the dry floor stays joined, merged into bodies that each roll a `LiquidKind` and lay its edge.
- What comes to rest on a liquid goes where that liquid takes it: deep water washes it to the nearest dry cell, a chasm drops it a floor, and lava destroys it unless it is `Unburnable`. Whoever stands on a tile that `douses` stops burning at once, and no fire catches there.
- A `Shove` or a `Pull` carries a body across deep water and onto the first cell of a chasm or of lava (`atglyph_grid::slide::carry`), a forced move ending on lava being a `Plunged` for the game to answer. A mind put where it cannot stand does nothing but `Flounder` toward the nearest cell it can, and waits while every way out is taken.
- A body on a `Drop` cell falls to the floor below on the game's `Ladder`, to the nearest open cell (`Arrive::Near`, `atglyph_grid::landing::nearest`), and `Fell` says where. The player's `Bump` at a chasm is refused with the turn kept and said as `Balked`, the same bump again being a `Leap`; at lava it is always refused. `PlaceEntered` gains `arrived`, the cell the player came to, and `Ladder::below` is public.
- `Passes` gains `deep`, a swimmer that steps onto deep water, and `only_deep`, a creature held to it. A diagonal slips past a liquid's corner, what passes rock stops at a liquid, and a mind whose prey is out of its reach across a liquid walks to the nearest cell it can stand on and waits there.
- A tile says what a body finds underfoot and whether it puts out fire: `footing: Deep`, `Drop` or `Molten` and `douses: true` in a tiles file, or `TileProps::footing` and `TileProps::douses`, read through `WorldMap::footing`, `footing_on` and `douses`. A liquid is refused unless it is a cell's own tile that nobody walks and that sight and shots cross.
- A cell can hold a tile on its ground as well as its own: `surface: true` in a tiles file or `TileProps::on_surface` makes a tile one that lies in a `SurfaceLayer`, laid in generation through `BaseContext::surface_mut` (carried by `PlaceBuild::surface`) and in play with `WorldMap::set_surface`, read with `WorldMap::surface` and `WorldMap::stack`, a `TileStack` that blocks sight, a shot or a body if either tile does, costs the dearer step, is cover if either is and burns its top first; the map draws it on the ground's background unless it wrote its own, the look names it, the light it sheds comes and goes with it, a streamed place keeps it while its chunk is away and a save keeps it; a surface tile may burn away to the bare ground by leaving out `leaves` (`TileProps::burns_away`), each burn writing `FireEvent::SurfaceBurnt`, and `TileRegistry::layer_problems`, which the tiles loader and `tables` enforce, refuses a cell's own tile that burns to nothing, a burn that crosses layers and a surface tile that opens or closes. **Breaking:** a game that writes a `PlaceBuild` literal adds `surface: Default::default()`, one that reads `Burn::leaves` or `Kindling::leaves` reads an `Option`, one that writes a `TileProps`, `TileTables`, `Burn` or `Kindling` literal adds `surface` or wraps the name in `Some`, and one that matches `FireEvent` without a wildcard adds the new arm.
- A gas may darken what it fills: `darkens: (90, 40)` in a gas file with `implicit_some` (`Some((90, 40))` without it, a `full_at` of 0 refused by the gas's name), or `GasDef::darkens(90, 40)`, a `Darkens { pct, full_at }`, takes that percent of the light in its cell at a concentration of `full_at` or more and in proportion below it, rounded down (`GasDef::shade`, a share out of 255), by the rule a `LightSource::darkness` takes by: from the ambient and every light alike, a carried one included, never below nothing and never moving who owns shadow, so `Lighting::at`, `band` and what a viewer sees all read it and `in_shadow` does not; sight is recast as the cloud spreads and fades, the frame a floor holding one is come back to or a save puts one back it is dark, the map draws such a cloud's tint and haze in the light it leaves rather than lighting the cell it darkens, and a game with no darkening gas pays nothing (`LightField::darken` is public).
- A sleep may be too deep for any sound to wake: `deep: true` in a status file, or `StatusDef::deep()`, on a status that `sleeps` (refused, by the status's name, on one that does not); no noise wakes its holder and none rolls to, so it draws nothing from the wake stream and adding one changes no other sleeper's rolls, while harm still wakes it and it wears off as any status does; a holder of both a deep sleep and an ordinary one is cured of the ordinary one by a noise that wakes it and stays asleep under the deep one (`Statuses::rouse`, `Statuses::sleeping_lightly`).
- A thing may name its use and a game its wearing, and a thing may be left alone by every mind: `UseWord("drink")` on an item is what the pack's footer offers in place of `use` (`ItemRow::use_word`), what leads the lines of its use on its row in the pack and on a trade's counter, `drink: mends 5` and `drink or thrown: mends 5`, and what the log says, `You drink the flask.` and `The rat drinks the flask.` (the phrasebook's `{use}` and `{uses}`, and `noun::third_person`); `PackWords { wear, take_off }`, a resource defaulting to `wear` and `take off`, is what the footer calls putting on and taking off; `LeftAlone` on an item keeps it out of what a scavenging mind goes for, picks up and throws, while the player picks it up as any other. **Breaking:** a game that writes an `ItemRow` or `Said` literal adds `use_word` (`"use"`, `None`).
- `Hotbar([Option<AbilityId>; 9])` keeps an actor's abilities in nine slots: `Player` is given one, it is kept filled from `Known` (a newly known ability takes the first empty slot, a forgotten one leaves its slot), and `slot(ability, at)` swaps with the slot an ability already holds or puts out what was at `at`; `HotbarKeys`, the digits 1 to 9 by default and listed on the controls screen under `Abilities` (`EngineKey::UseSlot`, `Bindings::hotbar`), use the ability in a slot through `AimAt` while no screen is up, so a cooldown or a cost refuses it in its own words, and say `Nothing on 1.` with no turn spent when the slot is empty; in the ability menu a digit slots the row picked out and each row shows its slot (`AbilityRow::slot`); `HotbarView { rows }` of `HotbarRow { key, name, cooling }`, one per filled slot in slot order with `cooling` in hundredths, is kept by `HotbarViewPlugin`, which `AbilityPanel` adds; a save keeps the bar as the player arranged it (`AbilityState::hotbar`, absent in an older save, which loads a default bar), a load marks the restored bar `HotbarLoaded`, which keeps it as saved until the first rebuild of its actor's `Known` takes the mark off. **Breaking:** a game that writes an `AbilityRow` or `Bindings` literal adds `slot: None` or `hotbar: None`, and one that matches `EngineKey` without a wildcard adds the new arm.
- `WearBans(Vec<WearBan>)` on an actor bars it from putting on a thing carrying a banned tag: `Equip`, `EquipBoth` and `EquipFromGround` are each refused before anything moves, as any impossible item action is, with no turn spent, and the log says the ban's own `says`, in which `{item}` is the thing's bare name (`ItemEvent::WouldNotWear { actor, item, tag }`); `banned(bans, item_tags)` finds the first ban, in the listed order, whose tag the item carries, and the pack draws a row the player may not wear in the muted tone (`ItemRow::barred`). **Breaking:** a game that writes an `ItemEvent` match without a wildcard adds the new arm.
- `Steadfast` is a marker that holds its bearer where it stands: a `Shove` or a `Pull` that lands on it moves it nowhere and writes no `Slide` cue, while the others in the same landing move as before. The game gives and takes it away.
- `Undying(charges)` lets a creature refuse to fall: a hit that would bring its holder to nought or below, while it is alive, leaves it at 1 health instead and spends a charge, writing `Endured { who }` in place of the `DeathEvent`, and the component is removed with the last charge; each hit is judged against the health the ones before it in the pass left, so a second killing hit spends another charge or kills; the narrator says `You refuse to fall.` and `{Who} refuses to fall.` (`Phrase::YouEndure`, `Phrase::Endures`). The game gives and refills the charges.
- `BestOfRolls(n)` on an attacker rolls each of its melee blows' damage, its own dice and its weapon's as one total with the attack bonus in each, `n` times on `CombatRng` and keeps the highest; `0` and `1` roll once, and shots, throws and a blow's extra strikes are untouched; `Loadout::blow_rolls` reads it.
- `CombatRules::accuracy_stat_for(delivery, stat)` and `attack_stat_for(delivery, stat)` read accuracy and the attack bonus from a stat of their own for a blow, a throw and a shot, each falling back to `accuracy_stat` and `attack_stat` where none is named for it; `accuracy_for` and `attack_for` answer which. A throw adds the attack stat named for it to its damage, as a blow and a shot do.
- Moving and attacking can keep paces of their own, every other action the common one, and haste quickens them all: `TurnRules::split_paces(moving, attacking)` times a step and a swap (`Pace::Move`) at `Speed` plus `move_speed_stat` plus the haste `speed_stat`, held to `moving`, a blow, a shot or a throw made (`Pace::Attack`) at a hundred plus what each own and worn `AttackSpeed` is above or below a hundred (`AttackSpeed::added`) plus `attack_speed_stat` plus haste, held to `attacking`, and everything else (`Pace::Other`), a failed attack and a stranded turn included, at a hundred plus haste, so an attack is scaled once; `Speeds::pace` reads each, `Speeds::of` is the movement pace, `Resolution::done_as` and `failed_as` report one, and the fight forecast and the pack's attack speed (`AttackSpeed::total`) count them as the fight does; without it one speed times every turn as before.
- A blow, a shot or a throw can grow with a stat, a percent of the whole hit: `MeleeAttack`, `RangedAttack`, `Throwable` and `Launcher` carry `scales_with: Option<StatId>` (`scaled_by` sets it), `ThrowAs` carries the one in force, the resolvers scale the whole hit, each extra strike too, by the attacker's value of the stat after the unaware multiplier and before armor (`arms::scale_pct`, never below nought; an attacker without the stat reads its registry base), `ItemParts::scale_blow`, `scale_shot` and `scale_throw` set it per attack in code (`Attacks::scales_with`, a `Scaling`), and the fight forecast counts it (`Combatant::scaled`, `Arms::melee_scale_pct` and `ranged_scale_pct`, `combat::attack_scale_pct`). **Breaking:** a game that writes a `Combatant`, `Arms`, `Launcher`, `ThrowAs`, `MeleeAttack`, `RangedAttack`, `Throwable` or `Attacks` literal adds the new field (`scales_with: None`, `scale_pct: 0`).
- A weapon can pierce armour, ignoring a share of its roll: `Hit::piercing(pct)` and `Hit::penetration` (percent, 0 by default) make `SubtractArmor` take `armor - armor * penetration / 100` off, `MeleeAttack`, `RangedAttack`, `Throwable`, `Launcher` and `ThrowAs` carry `penetration` (`piercing` sets it), a blow's `BonusDamage` strikes carry the blow's, a launcher's shot carries the launcher's, `ItemParts::penetration` sets it on every attack an item makes and `ItemParts::check` refuses one above 100, and the fight forecast counts it (`Combatant::piercing`). **Breaking:** a game that writes a `Combatant`, `Launcher`, `ThrowAs`, `Hit` or `Attacks` literal adds `penetration: 0`.
- `ArmorRoll` (`atglyph_rules::arms`), the armor a blow meets as the pieces it is rolled from, with `roll`, `average` rounded half up, `is_none`, `is_flat` and a `Display` that merges dice of one size, `1d8+2d4+1`, in `prelude::combat`.
- `TieredResistance`, a `DamageStage` that reads a kind's resistance as tiers on a ladder of percents taken, adds them, caps the sum to the ladder, scales the hit rounded half up, and stops it whole at or above `immune_at`.
- `CombatRules::dodge_first` rolls a blow, a shot or a throw to hit before a shield is asked to turn it aside, so a dodged attack spends no block and draws no block roll; the default asks the shield first, as before.
- `CombatRules::unaware_cannot_dodge` leaves a target that has not noticed its attacker, a sleeper included, with no evasion, in the roll and in every chance a panel or cursor shows, since both come from `Marksmanship::odds`.
- A pace stat's multipliers scale the whole pace: with paces split, `Speeds::pace` reads the movement, attack and haste stats with `Stats::change`, their adds counted in points of the common hundred and their `MulPct`s compounded and applied to the sum, so a status with `MulPct(50)` on the movement stat halves every walker, 120 to 60 and 200 to 100, where `Add(-50)` takes fifty off each; `StatChange` is a stat read as a change (`add`, `pct`, `and`), and `turn::paced` takes the percent.
- `DoorRules { open_cost }` (a resource, optional, `BASE_ACTION_COST` when absent) sets what opening a door costs, charged at the common pace so a game that splits paces can make an opening part of the step through; a refused opening stays free.
- `Names::load_checked(text, check)` loads a registry as `Names::load` does with a game's own check of each definition joining the report, its lines prefixed with the definition's name, so a file's unparsed entries, unknown names and broken rules are told at once; `load` is it with a check that finds nothing.
- `Percent::bounded(floor, ceiling)` holds every chance of a percent hit model between a floor and a ceiling, so a game can say never certain and never hopeless; the default stays 0 and 100.
- A throw that stops short of the cursor says so in the targeting box, on a line of its own in the tone for bad news, `falls short of the rat` naming whoever the thrower sees standing at the cursor in the tone of what they are to it, or `falls short` with nobody seen there; `TargetView::falls_short`, a `FallsShort` whose `of` is that one's `Row`, carries it, `None` for a throw that gets there and for anything not thrown.
- Shadow: `KeepsShadow`, on an entity with a `LightSource`, marks its light as its carrier's own, which lights and is seen by as any light and takes no tile out of shadow; `Lighting::in_shadow(p)` is true unless a light not so marked reaches `p` with any light at all, by the same shadowcast and radius it lights by (a fixture, a glowing tile, a fire, an actor's or a carried light), the ambient never lifting it and outside the window true (`LightField::in_shadow`, `Emitter::keeps_shadow` and `Emitter::keeping_shadow` beneath it); a source marked or unmarked is recast in the pass; the by-range stealth rule reads it as `Standing::shadow`, dividing the range by `RangeRules::shadow_divisor`, rounding down, before the dark divisor, and `RangeRules::check` holds it to at least 1.
- `noise::earshot(map, at, loudness, ear, asleep, rules)` gives every cell where a listener hearing by `ear`, asleep or not, hears a sound of `loudness` made at `at`, in row-major order, by the very flood and rule `resolve_noise` tells listeners by, for a game drawing how far a sound carries; `hearing::SoundFlood` is that flood, the cheapest way to each cell within a limit for each count of closed doors passed, `SoundFlood::left_at(p, loudness, pct)` what a listener there has left by the way that leaves the most, and `NoiseRules::reach_pct(ear, asleep)` the percent a listener hears at.
- `SleeperSight`, a resource `CorePlugin` puts in at `SleeperSight::Stirs`, the rule as before; a game that inserts `SleeperSight::Shut` has sleepers that notice nobody and wake to nothing they see, with or without stealth and under either noticing rule, so only harm and a sound they hear wake them, and what a sleeper knew it forgets as it would out of sight.

### Changed

- A cell draws the stronger of its ground and what lies on it by `rank`, a tie going to what lies there, so a ground with a lower rank than what is laid on it shows through it whole, warning look and all, in sight and remembered (`TileStack::drawn`), and the look names what is drawn; what is hidden is still there for every rule, and laying by rank is unchanged. Tiles that set no rank draw as before, but a surface tile ranked above 100 (weaker than `DEFAULT_RANK`), as a game may have ranked one to let anything replace it, is now never drawn on a ground that sets no rank, so a game checks its surface ranks as well as its ground ranks.
- **Breaking:** `Patches` lays by a placement form, `on: PatchOn`, open ground by default or a tile's own cells (`Tile`, the one form that may lie on a lake or its shore), open ground beside a tile (`Beside`), a surface tile it replaces (`Lying`) or the corners and the cells along the walls (`Corners`), with `PatchOn::admits` the test of one cell; it keeps `clear` steps from the ways in and out and only to the cells of an optional mask (`within`, a `BitGrid`), publishes a `Patch { tile, cells }` for each one laid, and grows on any `PatchGround` through `Patches::grow`, the map being built or the live `WorldMap`, laying in play what it lays in generation from the same draws and keeping off what a `KeepOff` names (`KeepOff::of` reads it from a floor's outputs); a game that writes a `Patches` literal writes `Patches::new(name, tile, count, size)` and the builders `on`, `clear` and `within`.
- A `TileLook` reads `bg`, `vary` and `shimmer` as optional, a look leaving them out having no fill, no variation and no shimmer, and writes each only when it is set, so a game that serializes a look no longer writes `bg: None`, `vary: None` or `shimmer: 0.0`.
- `AmmoSet::Resolve` runs after `ReactSet::Settle`, where it had straddled it by the accident of a sync point, so the order of spending and syncing ammunition against what a pass settles no longer moves when another system is ordered in `React`.
- **Breaking:** Hearing reaches by percent: `HearingStats` has the field `reach_pct`, how far it hears in percent of a sound's loudness (100 when a file leaves it out, and in `Default`), so a listener at 200 hears a sound of 6 twelve steps off; a game that writes a `HearingStats` literal adds `reach_pct: 100` to hear as before. `hearing::left_after(loudness, pct, travelled)` takes the listener's percent, and `NoiseHeard::left` is what is left of the listener's own reach.
- **Breaking:** A sleeper hears by its own share and a closed door can halve what passes it: `NoiseRules` has the field `asleep_pct`, the percent of its waking reach a sleeper hears at, and `door_muffle` is a `Muffle`, `Muffle::Steps(n)` taking `n` steps off as the number did, or `Muffle::Halves`, under which every step after the k-th closed door on a sound's way costs 2^k, so a sound of 20 with 18 left at a door has 9 left past it and carries 9 steps, for every listener alike, and what is left (`NoiseHeard::left`, which a threshold comes off and the loudest arrival is chosen by) is halved at each door; a game that writes a `NoiseRules` literal writes `door_muffle: Muffle::Steps(n)` and adds `asleep_pct: 100` to hear exactly as before. `hearing::carries(blocks_projectiles, opens)` says what a tile does to a sound as a `SoundCell` rather than a cost.
- **Breaking:** A sleeper wakes to sound on a chance a turn: `NoiseRules` has the field `wake_pct`, the percent a sleeper that heard anything in a whole turn of the clock (`Turns::turn_number`) wakes that turn, rolled once however many sounds and passes the turn held, on a stream of the run's seed (`atglyph.noise.wake`), which the plugin then asks for; 100 wakes it at the first sound and draws nothing, nought never; one that sleeps on forgets what it heard (its `Heard` is set unaware), and one that wakes goes to look as before; `hearing::wakes_to_sound(wake_pct, roll)` is the rule. A game that writes a `NoiseRules` literal adds `wake_pct: 100` to wake exactly as before.
- The ability menu's footer says `enter use` while the ability picked out aims at nothing (`Aim::SelfOnly`) and `enter aim` otherwise.
- **Breaking:** `RangeRules` has the field `shadow_divisor`; a game that writes a `RangeRules` literal or file adds `shadow_divisor: 1` to play as before, one that writes a `by_range::Standing` literal adds `shadow: false`, and one that writes an `Emitter` literal adds `keeps_shadow: false` or builds it with `Glow::at`.
- **Breaking:** Armor is rolled: `Armor` holds a `DiceRoll`, and every piece and a creature's own hide roll their dice for each hit, on `CombatRng`, the rolls added, so a blow and its extra strike each meet a roll of their own; a game that constructs `Armor(n)` writes `Armor::flat(n)`, which rolls its own value and draws nothing, so flat armor plays and draws exactly as before. `ItemParts::armor` is a `DiceRoll` and `ActorParts::armor` an `Option<DiceRoll>`, read from a file as dice or a bare number; `Loadout::armor` returns an `ArmorRoll`, whose `average` the forecast reckons with; `ItemRow::armor` and `InspectView::armor` are a `DiceRoll` and `SheetView::armor` an `Option<ArmorRoll>`; `arms::armor_total` is gone, `ArmorRoll::of` in its place.
- The pack, the trade screen, the look and the character sheet say armor with dice in it as its dice, `armor 1d8`, a swap weighing the two by their means, `armor 1d3 -> 1d8 (+2.5 avg)`, and the vitals rail as its average marked with a tilde, `armor ~7` (`VitalsView::armor_rolled`); flat armor reads as it always did.
- **Breaking:** `ActionDone` carries the `Pace` its cost is scaled at; a game that writes one itself adds `pace: Pace::Other`, the pace every action was timed at before.
- **Breaking:** `TurnRules` is no longer `Copy`, since its `PaceBounds` hold `RangeInclusive`s; a game that copied one clones it (`.clone()`) or borrows it.
- **Breaking:** `TurnRules` has the public fields `paces`, `move_speed` and `attack_speed`; a game that wrote it as a struct literal builds it with `TurnRules::new()` and its builders (`speed_stat`, `split_paces`, `move_speed_stat`, `attack_speed_stat`) or adds `..Default::default()`.
- **Breaking:** `Speeds` reads `AttackSpeed` and `Equipped`, and `Loadout` reads `TurnRules`; a game system that takes `Speeds` beside a `&mut AttackSpeed` or `&mut Equipped` query, or `Loadout` beside `ResMut<TurnRules>`, now panics at startup with a system-param conflict; it moves the mutable query or resource to a system of its own, or puts the two in a `ParamSet`.
- The look lists three or more things someone wields or wears as a sentence lists them, `wearing a cap, a jerkin and leggings`, where it joined every one with `and`.

### Fixed

- The aim names, rows and reads odds only for what the player sees, `PlayerSight::shows`: `TargetView::targets`, `TargetView::odds` and the throw's chance leave out anyone out of sight, concealed in the dark or only sensed, and a shot is confirmed only at someone seen, so the box no longer tells the health of a creature the map does not show; a throw or an aimed use at such a cell still flies and lands by its resolver's rules.
- A thrown thing with no strike, a flask that only breaks where it comes down, is no longer turned aside by a shield, unless its landing acts on whoever it struck: no block is rolled, spent or reported, and it lands on its target's cell as it would on anyone's.
- `CombatRules::unaware_cannot_dodge` takes away only the good of a target's evasion: an evasion below nothing still reaches the hit model, so what has made a target easier to hit counts whether or not it has noticed its attacker.
- The look wraps what someone wields and wears onto as many rows as it takes, in place of cutting it short at the panel's edge, so a gatherer wearing three things reads all of them; the fitted panel grows to hold them.
- The targeting box keeps a cell between its lines and its frame on either side, as every other framed panel does, in place of writing against the border; a box loses two cells of its lines' width.

## [0.6.0] - 2026-11-15

### Added

- `ParticleStyle::instant()`: every pace nought, so nothing holds the turns, the one way to write an instant style that a pace added later cannot leave behind.
- Spawn and loot groups are dice, `group: "1d3+1"` or `group: 2`, rolled at least one; a group that could come to none is refused at load. `DiceRoll::between(fewest, most)` reads a range as one even die, and `DiceRoll::min` is public.
- A gas's breath may last dice of turns, `inflicts: Some((40, "infected", "1d3+1"))`, rolled from the seed, the turn and the cell; dice that could come to less than a turn are refused at load.
- `FireRules::kindled_by(status)`: whoever holds the status sets alight what can burn where it stands, the ground if its tile burns, a flammable thing there or a vapour that burns, and never bare stone; fuel already alight is left to burn down, so a burning creature lights the door it walks through once, and the fire it lit ends when the fuel does.
- A status may `lifts` others, named from the same file: as it lands they come off, reported as cured, so a burning burns away a web whoever set it alight.
- `FireRules::inflicts` takes dice of turns, rolled from the seed, the turn and the cell.
- A status may have `tiers`, each `(from: n, name, color)`: it is shown by the name of the last tier its count reaches, in that tier's colour, "poisoned" then "badly poisoned" in a deadlier green. `StatusDef::shown(count)` answers it, and the UI declares a tone per tier from the status file, so a game sets no colour again; the nearby rail paints a status in its own tone beside a name in the row's, and the vitals list a tiered status by name.
- A shove or a pull is seen: `Shove` and `Pull` write a `Cue::Slide { who, path }` over every cell the actor passed, and the particles draw it travelling them, `ParticleStyle::slide_secs` a cell, the map showing it on its way rather than on the cell it landed on, as `map_view::Sliding` says, while the turns wait. Nothing slides that did not move.
- Shove and pull distances may be dice, `cells: "1d3"`, rolled for each target; dice that could move nobody are refused at load.
- A status may tick and mend dice, `ticks: ("fire", "1d3")`, rolled for each instance each turn from the seed, the turn and the holder's cell, so every holder is dealt the same whatever order they are ticked in and a save keeps no generator for it; a fixed number draws nothing. Dice that could come to less than nothing, or mend nothing, are refused at load.
- A status may be `lasting`: every instance lasts until it is cured, whatever turns it was put on for, so an infection whose stacks never wear off is one line of content whoever puts it on.
- `Statuses::count(id)`: how many instances of one status are held.
- A `DiceRoll` is made from an `i32` as a fixed roll, so `StatusDef::ticks(kind, 2)` still reads.
- A damage kind written `told: false` is not told by the narrator, for a kind a game tells itself or not at all: a price paid in health, a fall worded in its own line. A death it deals is told all the same.
- `InspectPanel::fitted` draws the panel's frame round what it holds, no taller than its rectangle, keeping the edge nearer the screen's: a monster with two lines takes no more room than one with ten.
- `Landing::ability` and `Landing::reach` are public, so a game's own effect draws its ability's look and lands harm told as the engine's `Harm` is.
- An ability written `shown: false` is not drawn by the resolver, neither flying nor bursting, and lands at once: its effects show what it does, a drain's beam or a body standing up.
- `Brain::names` lists a brain's tactics in priority order, for a game that assembles its brains from parts to check what it built.
- Casting by predicted outcome: `Effect::predict(on, user, ctx)` says what an effect would do to whoever it lands on and to its user, as an `Impact` each (damage or a heal in hundredths, a status put on or taken off, nothing, or unknown, the default); `Harm` predicts through the game's own damage stages roll by roll, `Mend` no more than is missing, `Inflict` nothing on a holder or an immune target, `Cleanse` only on a holder. The ability contributor hands each usable ability's predictions to the mind as `Snapshot::predicted`.
- `Valuation` turns a predicted impact into a score by who it lands on (`Party`: foe, ally, neutral, the user), and `StandardValuation` is the engine's; a game gives a brain its own with `UseAbility::valuing` or `StandardBrain::valuing`.
- A mind's `ActorView` carries what each actor resists, its armor, the statuses it holds and the ones it can never be given, filled by combat and statuses; `ActorView::of` builds one, and `Snapshot::views` and `views_mut` walk the user and everyone it sees.
- A beam cue, `Cue::Beam { from, to, look, pulse }`: a line held between two anchors, following them, with a pulse running along it from the first to the second, so a drain is seen to flow from whom it takes to whom it gives; held for `ParticleStyle::beam_secs`, by default as long as a flight over the same cells and never less than a burst.
- A walker can pass rock or shut doors, `Passes { solid, shut_doors }` (`ActorParts::passes`): it steps into them, a shut door staying shut, squeezes past their corners, and its mind's ways are flooded through them, never off the map nor onto a cell somebody stands in; a swap never puts either walker where it cannot stand.
- An inflicted status lasts dice of turns rolled as it lands, written `turns: "1d3+2"` beside `turns: 2`, and described as "paralysed for 1d3+2 turns"; dice that could come to less than a turn are refused at load.
- A `DiceRoll` reads from a bare number as a fixed roll as well as from notation, so any count content writes as dice may be `3` or `"1d3+2"`.
- Status immunity: `StatusImmunities` on an actor, and `ActorParts::immune_to`, refuses a status before it lands, with nothing of it installed, and reports `StatusEvent::Refused`, which the narrator tells as "The zombie is not paralysed." and "You are not paralysed.".
- `Teller` tells a game's own line from outside the turns, a deal struck at a counter or a key answered before any turn is spent, among the rows the frame speaks, so its names wear their colours as a `Tell`'s do; a `Tell` written then waited for the next pass.
- `Tell::counting` names as many of `{what}` as the line is about, `You sell 3 arrows.`, whatever its stack holds by the time the line is read.
- The look says what its subject wields and what else it wears: `InspectView::wields`, every worn thing it strikes or shoots with, a launcher with nothing to launch among them, and `InspectView::wears`, the rest, each as a sentence names it, `an axe` or `iron greaves`; `InspectPanel` says `o orc, wielding an axe` beside the name, or whole on the row under it when the two do not fit, and `wearing a cap` under where it stands, in its `gear` templates.
- `EquipBoth` puts two carried things on in one action, all or nothing.
- The pack and the trade screen say what a shield blocks and an attack speed, `blocks 1 a turn at 50%` and `attack speed 95`, and weigh both before it goes on.
- The fight forecast counts a guard's shield (`Combatant::guarding`), and the inspect panel names it.
- A worn `Shield` (`ItemParts::shield`, `ShieldDef { chance, blocks }`) turns a blow, a shot or a throw aside whole at its chance, up to `blocks` a turn, never an effect and never for a defender unaware of its attacker; written as `AttackBlocked` and read by stealth as a miss.
- A block is narrated, told shield first, `Your round shield turns aside the goblin's blow.`, and between two others without the attacker, `The goblin's round shield catches a knife.`, so it fits a narrow log; the nine `Phrase` block variants carry the lines.
- The narrator's `{whose what}` names a thing as `{whom}`'s own, `{whose with}` the thing `{who}` did it with (`Said::with`) as `{who}`'s own, and `{with}` that thing as `{what}` is said, the owner's name and the thing each in its own colour.
- `AttackSpeed::combined` is public: the percent a set of attack speeds come to together, for a game that totals them where it cannot hold a `Loadout`.
- `ItemParts::check` refuses a shield that blocks nothing a turn, a shield whose chance is over a hundred percent and an attack speed of nothing.
- The inspect panel says of a shield or an attack speed lying under the cursor what the bag would say of it once carried, `blocks 1 a turn at 50%` and `attack speed 95` (`InspectView::blocks` and `attack_speed`).
- A worn `AttackSpeed` slows every blow, shot and throw its wearer makes by `scaled_cost`, never a step; `ItemParts::attack_speed` authors it and the fight forecast counts it.
- `RoguelikePlugins::fit_screen` and `FitScreenPlugin`: the window opens as large as the screen allows rather than at the cells' declared size, keeping the grid's shape, centred in what the system leaves to windows (on macOS the screen less its menu bar and dock), and is sized before it is shown; a window that opens fullscreen, a capture and the web are left as they were; under reactive updates it asks for each frame it needs, so a hidden window never waits on input, and a window made on a monitor of another scale than the primary's is placed in its own scale.
- `Fields::descents_away_within` and `TacticCtx::step_away_within`: a field away from goals flooded only over the square a radius round the mind, any goal beyond it standing on its edge, for a flight; the whole field by default.
- `Grounded(inner)` holds any tactic to the mind's ground, as `Idle` and `WalkRounds` keep to it: a step it would take from the ground off it becomes a wait, so a watchman whose hunt or search is wrapped holds the line facing a foe past its edge rather than chasing it or pacing in and out; a blow over the line goes through, a mind with no ground is unaffected, and one already off its ground is let back on.
- `BumpRules::offers_first`: a bump into a neutral of a giving-way side that offers something is dealt with (taken up as an `Interact`, or a `Bumped` with `offers` when it offers several) before it gives way, so walking into a store keeper opens the trade; one offering nothing is still swapped with.
- `dress::dress_room` dresses one room's cells on a terrain with no chain, by the rules `Dress` keeps, for a game that lays its own buildings.
- Dressing rules for furnishing houses: a rule lays an exact `count` (`count: 1` or `count: (fewest, most)`) in place of `density_pct`, keeps `from_door` `Near` or `Far` by the path in from the nearest opening, or `Behind('c')` another thing by the path round the things laid as `'c'`, so a shop whose counter ends in the far corner has shelves along the whole far wall, and the spreads `Beside('c')`, `Across(gap: n)` for a line across the room with a gap, as a shop's counter, and `OutsideDoor` for a cell flanking the way out, never cutting the ground outside, read five cells round the area so a barrel by a door with a post two cells out stands where the street goes round it, and never joined to the street only through the room and out by another door.
- `Keep` can keep away from the others: `Station::Others` is the actors neither allied nor hostile, and `Keep::away(station, distance)` backs off inside `distance` and never closes in, named `keep_away`; a keep on the others steps by near fields, as `GiveWay` does.
- `Keep::watching`: a keep that waits in its band while the nearest of its station is in sight, so a wary animal that has backed off far enough stands and watches rather than wandering back in.
- A mind keeps to its ground: an actor's `Ground` id, read through the game's `GroundRule`, holds its idle steps to the cells the game names, and one off its ground walks back. Herds: actors sharing a `Herd` id keep together with no leader, by `Keep::herd` on the middle of their living mates.
- Carving a place out of solid rock a cell at a time: `DrunkardsWalk` opens a broad hall with rock standing in it, and `Aggregate`, diffusion-limited aggregation, grows branching tunnels; both open the share of the map asked for in one piece, from an `Origin`, with a brush width, a margin and, for aggregation, a pull toward the middle.
- `CellBrightness`: a game draws each cell of a map brighter or darker than its tile, as high ground brighter than low, in sight and in memory alike.
- Near fields: `Fields::descents_toward_near` and `Fields::descents_away_near` flood only the box round a mind and its goals, a margin wider, for a step among those a few cells off; the engine floods them afresh and keeps them out of the shared fields, and a `Fields` of a game's own answers them from its whole fields unless it says otherwise.
- `RangeRules::check` names every divisor under one and multiplier under nought, and `StealthPlugin::by_range` refuses rules that fail it, naming each; a multiplier too large for a range saturates.
- Cover: a tile may be `cover: true` in a tiles file, `TileProps::cover` and `TileTables::cover`, for a rule that makes an actor standing in it harder to notice.
- Stealth by range: `StealthPlugin::by_range(RangeRules)` judges noticing by the subject's own `StealthRange`, within which anything not allied may notice it by the game's chance a turn and beyond which nothing does, an alert observer holding it in view within `hold` times the range; the plugin gives every actor a range at the base and every mind an `Aware` as each appears, and a neutral is hidden from a mind's others until noticed. `Hides` marks whatever can hide under either rule. Each `StealthRange` is worked out every turn from the actor's `LastDeed` and where it stands: waiting divides it, attacking multiplies it, the dark band and cover each divide it.
- `namegen::reads_well` holds a name put together outside a set to a set's rejections.
- `CombatRules::spares(by, spared)` and `spares_side`: a side harms nobody of another, whatever the two are to each other; an attack by one of `by` on one of `spared` is refused before it is made, as a bump into a neutral is, a throw, a launch, a shot or a bolt of theirs flies past one as if nobody stood there, no area of theirs lands on one but what is aimed at allies, and a mind of `by` never makes one its target. `Bystanders::spares` answers it for two actors.
- Rounds: an actor's `Rounds { route, next }` walks to each point of its route in turn and from the last back to the first, a route of one point a post it keeps, by the `WalkRounds` tactic named `walk_rounds` through the `OnRounds` sense; its steps keep to its `Ground`, a point somebody else stands on is passed once beside it, a brain that hunts above it breaks off and comes back to the point it was walking to, and a save keeps it with the actor.
- `Streamed::slack`: a streamed place's window stays where it is while the player stands within that many tiles of the chunk it was made round, and moves only once the player is that far into another, so pacing along a chunk's edge loads and lets go of nothing; `Streamed::window_of` and `Streamed::centre_following` answer the window and the chunk it follows from.
- `GearView::lines`: a game pushes `GearLine`s in `ViewSet::Annotate` and the gear panel draws them under the slots, in the slots' column, as something kept ready that no slot holds: a second weapon a turn away, or what a throw will take.
- The bag and the trade screen weigh gear before it goes on: under the row picked out, a thing that could be worn says what it would replace in the slot it goes in, or that nothing is worn there, the hand a two-hander takes from what holds it and the hand a one-hander frees, a stuck thing in the way, and each number that changes, old to new and by how much (`armor 1 -> 2 (+1)`, `blow dagger 1d4 -> own 1d6 (+1 avg)`, `arrow roll 1d4 -> none (-2.5 avg)`), a gain in the good tone and a loss in the bad, and `no change` for a thing put on in place of its like. What adds up (armor, extra rolls, resistances, stats) is weighed thing against thing; the blow, the shot, each launcher's shot, as roll and range, and sight in the dark are weighed by what the wearer would have before and after, as a fight decides them, the wearer's own blow named by `InventoryPanel::own` and `TradeWords::own`. The trade screen draws the same under its two lists, after a blank row, for a ware or a thing of the pack, against what the customer wears, in a pane as tall as the longest description on the screen. `Equipment::swap` works out what putting a thing on would change without putting it on, by the rule `equip_keeping` equips by, as a `Swap`; the view's `Replacing`, `TakenOff`, `Kit`, `Wielding`, `LaunchLine` and `Bestowed` carry it; `LaunchLine` holds a launcher's shot, its roll, `kind` and `range`; the bag also describes the shot a launcher makes, `launches arrow 1d4 pierce to 10`, and the sight in the dark a thing lends.
- `Throws::launched(thrower, carried)`: the shot a worn launcher has ready, the first carried thing it launches and how it flies, which the look forecasts a launcher's wearer by.
- `StatDef::lower_is_better`: a stat less of which is better, so a screen weighing gear tones its rise as a loss.
- `TradeView::described_mut`: a game annotates what the trade screen's pane describes in `ViewSet::Annotate`, as it annotates the bag's rows.
- The trade screen lists things alike and not stacked as one counted row, `3 daggers`, priced for one: confirm deals one of them and the whole-row key each of them; a thing with `MassNoun` is counted as written, `2 leather leggings`. Things are counted in the new `ViewSet::Settle`, after the game annotates, so a thing it notes (the other weapon among daggers) stays a row of its own; a counted row's price always says `each`, giving up the refusal and then the end of its name for room, never the word.
- A blow can be versatile: `Melee::versatile` rolls a bigger die while a named slot is free, in the fight, the pack and the inspect panel alike.
- `ItemParts::check` refuses a versatile blow on a thing that takes the slot it needs free, a two-hander or a thing held only in that slot, since it could never strike its bigger roll.
- `AddsOwnBlow`: an actor whose worn weapon's blow adds to its own, as a monster's does in DCSS, the player untouched.
  `Loadout::melee` puts its own roll in the blow's new `MeleeAttack::also` (a versatile weapon's bigger roll and its own together), the fight rolls the two as one hit so armor meets them once, a shot and a throw carry none of it, the forecast counts it, the sheet and the pack say it as `1d4+1d2`, and a mind weighing gear for one gives up none of its `OwnBlowScore` by putting a blade on; `arms::own_blow_added` is the one rule all of them read.
- `GearPanel::held_as`, and a versatile item's free slot shown as held: a slot another slot's item holds, a two-hander's claimed hand or the free hand a versatile blade is swung in, reads the game's label in the muted tone, `╰ both hands`, in place of the item a second time; `GearView` fills a versatile blade's free slot with its row, not primary, as it fills a two-hander's, the slot still free to fill.

### Changed

- **Breaking:** `ParticleStyle` gains `slide_secs`, so a style written out in full gains one, and a style made instant by zeroing its paces holds the turns on every shove unless it zeroes `slide_secs` too; `ParticleStyle::instant()` zeroes them all.
- **Breaking:** `StatusDef` gains `lasting`, `tiers` and `lifts`, so a definition written out in full gains them; the sheet's `StatusLine` gains `held`, how many of it are held.
- The sheet lists a status once, named by the tier how many are held reaches and counting them, `badly poisoned ×5`, with the longest time left, where it listed one line an instance.
- A tier's tone is named for its status and the tier together, so two statuses whose tiers share a name keep their own colours.
- A slide plays in the animation of whoever slides, so two shoves on one creature in one pass are seen one after the other, and an anchor that follows a creature follows where it is drawn, so a blow's flash on a creature then shoved plays where it was struck.
- A dice roll made from the seed with no seed in place comes to its average rather than to a roll from a constant.
- **Breaking:** `BandedEntry::min_group` and `max_group` are one `group: DiceRoll`, `BandedEntry::group` and `LootRow::group` take a number or dice, `LootRow::group` is a `DiceRoll`, and a spawn or loot file's `group: (fewest, most)` is written as dice: `(2, 4)` is `"1d3+1"`, which deals the same as the range did.
- **Breaking:** `Breath::turns` is a `DiceRoll`, and `GasDef::inflicts` takes a number or dice.
- A gas file refuses a field a gas does not have, naming it, where it was read as nothing.
- A gas inflicts its status once for every whole turn spent in it, where it was once for every pass however many turns the pass ended, so a stacking status gathers a stack a turn.
- **Breaking:** `FireRules::inflicts` is `Option<(StatusId, DiceRoll)>`, and `FireRules` has a `kindled_by` field a struct literal must give.
- **Breaking:** `Shove::cells` and `Pull::cells` are `DiceRoll`s, and `Cue` has a `Slide` variant a match on it must cover.
- **Breaking:** `StatusDef::tick_damage` is `Option<(DamageKindId, DiceRoll)>` and `tick_mend` is `Option<DiceRoll>`; the rules' `Tick` and `Mended` carry the `roll` their resolver rolls, where they carried an `amount`, and the sheet's `StatusLine` its `ticks` and `mends` as dice.
- **Breaking:** `DamageKind` has a public `told` field; a game that writes one as a struct literal adds `told: true`, or builds it with `DamageKind::new`.
- **Breaking:** `ActorParts` has public `immune_to` and `passes` fields and `Snapshot` a public `predicted` field; a game that writes either as a struct literal adds them, or builds from `ActorParts::default()` and `Snapshot::alone`.
- **Breaking:** `AbilityDef` has a public `shown` field; a game that writes one as a struct literal adds `shown: true` to keep it drawn.
- **Breaking:** A status or an ability written with a field it does not have, `hold` for `holds` or `cooldwon` for `cooldown`, is refused at load naming the field, where it was read as nothing; a content file carrying a stray field fixes or drops it.
- `StatusImmunities` is in the prelude beside the other status types.
- `UseAbility` chooses by predicted outcome wherever an ability's effects foresee themselves: a bolt that would heal its foe is never loosed, and an ability aimed at anyone goes to whoever it does most good on, foe or friend. Where they cannot tell it weighs the footprint as before, so a game whose effects predict nothing chooses exactly as it did.
- **Breaking:** `ActorView` has four more fields and is no longer `Copy`, so a view written out in full gains them (or is built with `ActorView::of`) and one copied out of a snapshot is cloned; `UseAbility` has a `values` field and is no longer `Copy` (`UseAbility::new(chance)` builds one); `UseAbility` and `StandardBrain` ask `A: PartialEq` of the actor id.
- **Breaking:** `Cue` has a `Beam` variant, and `ParticleStyle` a `beam_secs` field; a `match` on `Cue` or a `ParticleStyle` written out in full gains one.
- **Breaking:** `Inflict::turns` is a `DiceRoll`, `DiceRoll::flat(n)` for a number; a game building an `Inflict` in code wraps its turns.
- **Breaking:** `StatusEvent` has a `Refused` variant, with `aimed` saying whether somebody put the status on, rather than a cloud or a worn thing asking for it every turn; a game matching it exhaustively adds an arm. The narrator tells only an aimed refusal.
- `ThrowAtRange` reaches for a missile a worn launcher looses before one thrown by hand, and rolls its chance only once it has a throw to make, so a mind with nothing to throw draws nothing from its stream.
- **Breaking:** `Missile` has a public `launched` field, whether a worn launcher looses it; a game that writes one as a struct literal adds `launched: false`.
- `LogPanel` wraps a line too long for its strip onto the rows it needs, names keeping their colours across the break, in place of clipping it with an ellipsis; a line is shown whole or not at all, so the strip never starts partway through a sentence, and only a line taller than the whole strip is cut.
- A thing thrown that strikes someone is told in one line, the throw folded into its harm: launched from a worn launcher it is a shot, `You shoot the goblin for 5.` and `The bandit shoots you for 2.`, and thrown by hand a throw at them, `You throw the dagger at the goblin for 1.`; a throw that misses, is blocked or strikes nobody keeps its own line. The narrator's `{the with}` names the thing as one already spoken of, `the dagger`.
- A thing thrown that misses or is caught is told in one line too: `You shoot at the goblin and miss.`, `You throw the dagger at the goblin and miss.`, and `The goblin's round shield catches your arrow.` alone, with no `You shoot an arrow.` before it; a shot made without a thing thrown that misses reads `You shoot at the goblin and miss.` and `The droid shoots at you and misses.`, where it read as a blow's miss.
- **Breaking:** `Phrase` has the six variants `YouShootAndMiss`, `ShootsAtYouAndMisses`, `OthersShootAndMiss`, `YouThrowAndMiss`, `ThrowsAtYouAndMisses` and `OthersThrowAndMiss`; a game that matches it exhaustively names them.
- **Breaking:** `Phrase` has the six variants `YouThrowAt`, `YouThrowAtNothing`, `ThrowsAtYou`, `ThrowsAtYouForNothing`, `OthersThrowAt` and `OthersThrowAtNothing`; a game that matches it exhaustively names them.
- **Breaking:** `Tell` has a public `count` field; a game that writes one as a struct literal adds `count: None`.
- `Names::load` names an entry that does not parse by its position and the `name:` it writes, `entry 3 (rapier): ...`, rather than its position alone, so a misspelt variant deep in a long file says which definition it is in; an entry with no readable name is still named by position.
- **Breaking:** A launcher's range, effective range and roll are the shot's, in place of the launched thing's own; `LaunchDef` takes `effective`, `range` and `kind`, and `ThrowAs::launched` names only the launcher.
- **Breaking:** `Melee` has a public `versatile` field, a `VersatileDef`, and `MeleeAttack` a public `versatile` field, an `arms::Versatile`; a game that writes either as a struct literal adds `versatile: None`.
- **Breaking:** `MeleeAttack` has a public `also` field, the wielder's own roll landing in a worn blow's hit, `forecast::Combatant` an `also` and `forecast::Arms` a `melee_also` for the same; a game that writes one as a struct literal adds `also: None` or `melee_also: None`.
- **Breaking:** The view's `Strike::also` is no longer a launcher's roll beside a launched thing's, since that strike is the launcher's alone, but the wielder's own roll landing in a worn blow's hit, as `MeleeAttack::also` is.
- **Breaking:** `ItemParts` has public `attack_speed` and `shield` fields; a game that writes one as a struct literal adds `attack_speed: None, shield: None`.
- **Breaking:** `Combatant` has a public `guard` field, `None` for no shield; a game that writes one as a struct literal adds `guard: None`, or builds it with `Combatant::guarding`.
- **Breaking:** `ItemFacts` has public `second_carried` and `second_shape` fields; a game that writes one as a struct literal adds `second_carried: false, second_shape: None`.
- **Breaking:** `ItemAsk` has the variant `EquipBoth`, `ItemRefusal` the variant `NotTogether` and `Phrase` the nine block variants (`YourBlowIsBlocked`, `YourShotIsBlocked`, `YourThrowIsBlocked`, `YouBlockBlow`, `YouBlockShot`, `YouBlockThrow`, `OthersBlockBlow`, `OthersBlockShot`, `OthersBlockThrow`); a game that matches one of the three exhaustively names the new variants.
- **Breaking:** `InspectView` has public `shield`, `blocks` and `attack_speed` fields; a game that writes one as a struct literal adds `shield: None, blocks: None, attack_speed: None`.
- A thing picked out in the bag or across the trade counter that takes two hands says it `goes on the right hand and the left hand`, as a worn one already said, rather than `goes on the right hand, and takes the left hand`, so the line fits a narrow pane whole.
- **Breaking:** `ItemRow` has public `shield` and `attack_speed` fields, and `Kit` has `shield` and `attack_speed`, so a game that builds either by hand names them.
- **Breaking:** `Said` has public `with` and `called_with` fields; a game that writes one as a struct literal adds `with: None, called_with: None`.
- **Breaking:** `ItemRow` has public `launches`, `dark_sight` and `replacing` fields and its `bestows` is a `Vec<Bestowed>` rather than `(name, op)` pairs; `TradeRow` has public `described` and `items` fields; `TradeWords` a public `own` field; `StatDef` a public `lower_is_better` field. A game that writes one as a struct literal adds `launches: None, dark_sight: None, replacing: None`, `described: None, items: vec![entity]`, `own: "own".into()` or `lower_is_better: false`, and one that reads `bestows` reads `stat` and `op` off each.
- `WorldMap::view` and `opening_view` find the window and the current place once, when made, rather than for every cell a shadowcast or a flood reads, which was most of what reading a cell cost.
- **Breaking:** `Marksmanship::at_distance` takes `launched`, the throw a worn launcher has ready, as `Throws::launched` answers, its shot when it has no gun; a game that calls it passes `None` to keep a gun's shot alone.
- **Breaking:** `FleeWhenHurt` has a public `within` field, how far round itself a mind looks for its way away, and runs down a field over that square alone rather than the whole loaded window, so a flight costs the same however much is loaded; `FleeWhenHurt::at(pct)` gives `FleeWhenHurt::WITHIN`, 20 cells, and a game that writes the struct literal adds `within: FleeWhenHurt::WITHIN`.
- **Breaking:** `Streamed` has a public `slack` field; a game that writes one as a struct literal adds `slack: 0` to keep its window moving at every chunk's edge, and a save written before reads it as 0: a run restored from such a save keeps the slack of 0 its saved layout carries, safe with any sight a game's reach allows, its window only moving at every edge as before.
- A streamed place keeps the chunks that left its window last whole, twice a window's worth, so walking back over ground just left builds nothing; `PlaceRules::build_chunk` is asked again only for a chunk left longer ago, and its edits are laid back on it as before.
- A streamed place's window moving no longer moves the map's opacity and cost epochs: a viewshed whose sight lies in what the window holds before and after is kept as it was cast, the lighting marks only the viewers whose sight a move lit or darkened, and the rest are cast again as before, so a move no longer recasts every viewer in the window.
- A mind's flow field toward its goals outlives a move of a streamed place's window wherever it provably leads as one flooded over the new window would, its cost from the mind's cell and those round it below the least any way through the ground that moved could cost, and is flooded again elsewhere; a field leading away is flooded again at once. Nothing a mind decides changes because the window moved under it.
- **Breaking:** `CombatRules` has a public `spares` field, `BumpRules` a public `offers_first` field and `atglyph_save::EntityState` a public `rounds` field; a game that writes one of them as a struct literal adds `spares: Vec::new()`, `offers_first: false` or `rounds: None` to keep it as it was, and a save written before reads `rounds` as `None`.
- **Breaking:** `shot`, `line_of_fire` and `flight` take `past`, whoever the flight goes by, the shooter's spared as `Bystanders::spares` answers; a game that calls one passes `|_| false` to keep anyone in the way stopping it.
- **Breaking:** `dress::Thing` has `count` and `from_door` fields, and `dress::Spread` has the variants `Beside`, `Across` and `OutsideDoor`; a game that writes a `Thing` literal adds `count: None, from_door: None` to lay as before, and one that matches a `Spread` names the new variants.
- Waking the struck to whoever struck them runs in `ReactSet::Settle`: a game that reads `Noticed` or writes an `Aware` in `TurnSet::React` orders itself after that set, so a blow's notice is read in the pass it lands and the two never write in an order the scheduler picks.
- **Breaking:** `Keep` has a `watch` field, false for every constructor; a game that writes a `Keep` literal adds `watch: false` to keep it as it was.
- **Breaking:** `NoticeStats`, `StealthStats`, `notices`, `certain_radius` and `notice_chance` moved from `atglyph_rules::ai::awareness` to `atglyph_rules::ai::awareness::per_observer`; a game naming them by the old path names the new one, and `atglyph_rules::ai` and the prelude keep their names.
- **Breaking:** `awareness::observe` takes the `Glimpse` a rule judges and whether the rule holds the subject, `observe(state, glimpse, holds, spots, at, memory)`, in place of a bare `in_view`; a game calling it passes `Glimpse { in_view, .. }` and `holds` as `in_view` to keep the per-observer answer.
- **Breaking:** `StealthPlugin` is built with the rule it notices by: a game that added `StealthPlugin` adds `StealthPlugin::per_observer()`, and plays as before.
- **Breaking:** A mind's idle moves are one tactic, `Idle`, moving by the `Movement` its actor carries in `Moves`: `Wander`, `Hold(cell)` or `Roam { at, reach }`. It replaces `KeepPost`, `Wander`, `Posted` and the `Post` component, and the standard chain's `keep_post` and `wander_chance` become one `idle_chance`, with `before_wander` renamed `before_idle`. A mind with no `Moves` has no idle move. A game moving over gives `Hold` where it gave `Post` and `Wander` to every actor that drifted. Saves are format 2.
- **Breaking:** `Scatter` and `ScatterBy` have a `phase`, `Phase::Growth` to cover the ground before anything is built and `Phase::Finish` to strew over what was; a literal adds `phase: Phase::Growth` to scatter as before.
- What is in sight, the nearby list and the look and target cursors, is only what the `MapView` draws: a player who sees the whole place no longer lists things far off the screen.
- Flow fields read the loaded window's costs once each time the map's costs or its window change, rather than asking the map at every step of every flood, which made each flood several times slower.
- Noticing looks only at the subjects an observer could see this turn, on its map and within its reach, and at those it already knows of, and works out whether one stands in the light only for the per-observer rule, which reads it: a turn costs a look per subject nearby, not per subject loaded, and plays as before.
- By range, a pass works out only the stealth ranges that could have changed, of an actor that moved or finished an action and of every actor when the light or the map changed, and a pass that relights nothing no longer marks `Lighting` changed.
- A `Keep` backing off a mind that stands on its ground keeps to that ground, as `Idle` does, and a watching keep waits only on it, leaving one off its ground to `Idle` to walk back.
- `Keep::herd` and `GiveWay` step by near fields, and `GiveWay` gives way only to those within its `space` and 8 cells past it: a herd closing up or a crowd of bystanders no longer floods every loaded cell for each member's step.
- The look cursor forecasts no fight, no duel and no odds, with one of a side the player's `CombatRules::spares`, whose blows never land on them, as with an ally.
- The aim's Tab passes over one the user spares when aiming harm, as the cursor's opening already did, so cycling a shot or a throw goes from foe to foe.
- The trade screen lists the rows of one name together, where the first of them stands, and otherwise in the bag's order, so a thing sold to a trader goes in beside the trader's own of its name rather than to the foot of the list.

### Fixed

- The turn loop wrote one `TurnEnd` when the clock crossed two whole turns at once, as it does when every actor is slow, so a tick, a fire and a breath of gas counted one turn where two had passed. It writes one for every whole turn crossed.
- A creature burning over fuel lit it a turn short of fuel that caught from a neighbour, so a vapour it lit went out before it could burn away.
- A creature's own `hit` that shoves threw nobody: its moment lands where the struck one stands, and a shove pushed away from that very cell, which is no way at all. A shove pushes, and a pull draws, from the user when the target stands on the landing's origin.
- A status held several times was listed once per instance: the nearby rail said "poisoned · poisoned · poisoned" and the vitals drew a badge for each. Both list a status once.
- A dressing no longer cuts an area through a slot an earlier area laid outside its door: that slot's cell was counted as a way round the area's own things, so a cave beside a dressed house could be laid in two halves, each reached by a different opening. It now blocks as the area's own things do.
- The look gives the chance of a shot from a worn launcher and forecasts it: a player with a bow and arrows sees the chance the shot rolls at a foe in the bow's range, and both sides' duel counts the launcher's strike to its range, rather than the wearer's own blow once it had closed, so an archer is no longer forecast as a brawler.
- A mind that is a `Trader` no longer throws or uses its stock: what it carries and does not wear is for sale, so its `Snapshot::missiles` are empty and its `Snapshot::carried` only what it wears, and a store keeper that sees a foe across its floor no longer throws its wares there for anyone to pick up, nor eats the bread it sells when hurt.
- A mind no longer throws what it wears: its `Snapshot::missiles` are the throwable things it carries and does not have on, so a goblin wielding a dagger strikes with it rather than throwing it away, and still throws a spare one it carries.
- A mind with `Rounds` to walk steps past one that gives way, neutral or of its own side, even when its own side gives way too, under `BumpRules::minds_too`, so a villager boxed into a one-wide lane beside a post no longer shuts a round out for good; it passes only one off duty, never another walking a round or holding a cell (`Moves` `Hold`), so two on rounds do not swap back and forth for ever and a post is not traded out of, and two minds with no rounds still never push past each other.
- A mind that opens doors no longer panics reading a flow field kept through a move of a streamed place's window, and a fleer whose foe is beyond its reach flees from the nearest open cell of its reach's edge toward it rather than from one that may be a wall or under a prop.
- An ambient a game writes in the middle of a streamed place stands while the window moves round the player, as it does on a place built whole, rather than going back to the place's own at every move.
- A glowing tile on a chunk of a streamed place that left the window and came back is lit once, not once more for every return.
- The terminal's cells reach the screen before Bevy lays the new text out, works out what is shown and moves what moved in `PostUpdate`, so a step no longer leaves last frame's glyphs standing in the new colour for a frame, white where a cell turned blank, nor a picture where it was.
- A herd member standing on its herd's middle steps off it, as its `no_closer_than` says, rather than asking for a field and then doing nothing.

## [0.5.0] - 2026-10-29

### Added

- Streamed places: `PlaceRules::streamed` names a place built a chunk at a time, a `Streamed` layout, and `PlaceRules::build_chunk` builds each chunk. The chunks within the layout's `reach` of the player are kept loaded, a chunk that leaves keeps only what was changed on it and has it laid back when it returns, an actor on a chunk not loaded is dealt no turn, `ChunkLoaded` is written for every chunk that loads with `first` the first time, and a save keeps a streamed place's changes rather than its tiles. `WorldMap::stream`, `install_streamed` and `is_loaded_on`, `PlaceMap::bounds`, `tile`, `terrain` and `streamed`, and `testing::streamed_ground`.
- A tile drawn in several glyphs: a tiles file's `glyph` takes one character, `glyph: '.'`, as before, or a list, `glyph: ['"', '"', ',']`, and `TileLook::new` a `char` or an array. Each cell draws the glyph `TileGlyphs::at` picks by a hash of its world position, alike every frame and in memory, a glyph listed twice picked twice as often; under a `Tileset` each glyph is its own picture.
- A tile carries its look: `TileProps::look`, a `TileLook` of glyph and colours, set with a builder or read from a tiles file. `atglyph::rules::tiles::load` reads a whole `TileRegistry` from the file, one line a tile, and `TileAppearance::from_tiles` builds the colour table from it.
- A stack's limit: `ItemParts::stack_limit`, spawned as `StackLimit`, the most one stack of a thing holds. Picking up, taking from a container and buying fill the carried stacks of a kind to their limits in bag order and keep the rest a stack of its own, and `atglyph::rules::items::fill_stacks` is that rule.
- A thrower's reach: `CombatRules::reach(base, stat)`, a `ThrowReach`. A thing whose throw names no range flies as far as its thrower reaches, a base plus the thrower's value of a stat. `Throws::of(thrower, item)` answers how a thrower throws a thing, a `ThrowAs`, and the throw, its odds, the aim, the pack's rows and every mind weighing a missile read it.
- Launchers: a `LaunchDef` part in `Attacks::launch`, spawned as `Launcher`, worn, adds its range to how far a thing it launches flies and its roll to what that strikes for; the thing lands as any throw does, `Launched` is written beside its `ItemEvent::Thrown`, the narrator says it as shot, the aim names the launcher in `TargetView::launcher`, and a pack row's `Strike::also` holds the launcher's roll. `ThrowRules` answers as `Throws` does for a system already holding what is worn.
- `PickUpItem { item, count }`: one thing lying underfoot, or part of its stack, the rest left lying; `DropItem`'s count drops part of a stack and keeps the rest carried.
- The ground screen and the count prompt: `GroundPanel` (with `GroundView`, `GroundViewPlugin`, `GroundMenu` and `ground_modal`) lists what lies underfoot under `All` when the pick-up key finds more than one plain thing, and `Counting` asks how many of a stack to pick up, or to drop from the pack, starting at all of it, on `CountKeys`.

### Changed

- **Breaking:** `PlaceMap::terrain` is no longer a field; read `place.bounds()` for its extent, `place.tile(p)` for a tile, and `place.terrain()` for every tile of a place built whole, `None` for a streamed one.
- **Breaking:** `TileLook::glyph` is a `TileGlyphs` rather than a `char`, and `TileLook` is no longer `Copy`, nor `TileLook::new` a `const fn`; read one glyph as `look.glyph.first()` or compare `look.glyph == '#'`, borrow a look with `.as_ref()` where it was copied, and a literal writes `glyph: '#'.into()`.
- [Undermere](https://github.com/rudehn/undermere) and [Foundry](https://github.com/rudehn/foundry) moved to repositories of their own; a game changes nothing.
- The tutorial's nine steps share the starter template's shape, one game plugin that `main` and the tests both add, and each step only adds to the one before; its chapters are shorter.
- **Breaking:** `ItemParts` has a `stack_limit` field; a literal adds `stack_limit: None`, or ends in `..ItemParts::default()`.
- **Breaking:** `Throwable::range` and `ThrowDef::range` are `Option<i32>`, `None` flying as far as the thrower's reach; write `Throwable::new(Some(n), strike)`, and a RON throw keeps `range: n` under `implicit_some`.
- **Breaking:** `Attacks` has a `launch` field and `Strike` an `also` field; a literal adds `launch: None` or `also: None`.
- **Breaking:** `DropItem(item)` is `DropItem { item, count }`; write `DropItem::all(item)`.
- **Breaking:** `ItemEvent::PickedUp` has a `count`, how many were picked up, which the narrator names the thing at; a pattern adds `count` or `..`.
- **Breaking:** `PlayerKeysPlugin::pick_up` takes an `Otherwise`, said when nothing lies underfoot; write `Otherwise::Nothing` to say nothing.
- **Breaking:** `Throwable::effective_range` is gone, since how far a thing flies depends on its thrower; read `Throws::of(thrower, item)`'s `effective`. `Attempt::Throw` takes the `ThrowAs`.

### Removed

- **Breaking:** `atglyph::bevy`; name `bevy::` from the game's own `bevy = "0.19"` dependency, which Bevy's derive macros need anyway.
- **Breaking:** `TileAppearance::load(text, &tiles)`; read the tiles with `atglyph::rules::tiles::load(text)`, moving each tile's properties into its line, and call `TileAppearance::from_tiles(&tiles)`.
- **Breaking:** `atglyph::rules::tiles::light_tiles`; a tile's `light` is read with the rest of its line by `tiles::load`, or set in code with `TileProps::light`.
- **Breaking:** `TileProps` is no longer `Eq`, since a look holds colours.

### Fixed

- The tutorial's steps 4 to 6 draw the aiming cursor with `TargetPanel`, where `r` and `a` opened an unseen cursor that held the arrow keys, and steps 7 to 9 keep throwing, the screech and ratlings.

## [0.4.0] - 2026-10-24

### Added

- Work: an actor doing one thing across many turns, `WorkPlugin` with `app.add_work("word")`, for monsters and the player alike.
- Trade between two actors: `TradePlugin`, `TradePanel`, and priced offers with `Offering::priced`.
- Actors offer verbs as props do (`Offers`), and an offer may ask a question before it is taken up.
- A party: `Keep::leader`, `PartyPanel`, and followers that travel behind whoever went through.
- Remains keep a twin of the actor they were, and `remains::revive` stands one back up.
- Grown places: `Accrete`, `OpenLoops`, `Survey`, cave shapes, barriers and landmark pieces, read from layout files.
- Lakes and bridges, hidden openings and secret cells, and areas dressed from a file.
- Pool files, `atglyph_rules::pool::load`, and load-time checks that every content entry can show up.
- Prefabs as RON files, which turn, mirror and mark their entries.
- The engine lays the stairs between floors from `PlaceRules::ladder`.
- A title screen (`TitlePanel`), run records (`RecordsPlugin`, `RecordsPanel`), settings (`SettingsPanel`, `SettingsSavePlugin`), and fullscreen as a setting.
- `atglyph-tty` and `TtyRoguelikePlugins`: play in a text terminal, locally or over SSH, with per-user saves.
- Tilesets, so a game can be drawn in pictures, and a game's own typeface.
- Loot is the engine's (`LootPlugin`), with containers that ask for things by tag and enchant levels by band.
- Statuses that hold their holder's turns, put it to sleep, last until cured, hide it, or count as boons.
- Worn things that lend statuses, resists and charges, and things not yet known.
- Attacks that miss (`HitRules`), attack shapes, and ammunition (`Ammo`).
- Light from tiles and props, coloured light, three light bands, and ambient light per place.
- Names drawn from syllables, `atglyph_rules::namegen`.
- What every game wrote for itself: `RailLayout`, `PlayerKeysPlugin`, the `Standard` brain, and `atglyph::testing`.
- Rules as tier 1 functions in `atglyph-rules`, testable without an `App`: damage, faction stance, bumps, trade, equipping, work and more.
- `atglyph::bevy` and `atglyph::rand` re-export the Bevy and the `rand` the engine is built on.
- Every crate packages for crates.io.

### Changed

- **Breaking:** the engine is `atglyph`: `rl_engine::` is `atglyph::`, the crates are `atglyph::primitives`, `ecs`, `grid`, `mapgen`, `rules`, `render`, `ui`, `save` and `tty`, and `RL_*` variables are `ATGLYPH_*`.
- **Breaking:** every seed plays differently; re-baseline fingerprints and seed-pinned tests once.
- **Breaking:** `use atglyph::prelude::*` holds only what a first game names; `atglyph::prelude::all::*` is everything, and topic modules hold the rest.
- **Breaking:** each crate's `App` methods come through one trait, `EngineApp`, `UiApp` or `SaveApp`, which the prelude brings.
- **Breaking:** `Afflict`, `Cure` and `Afflicted` are `ApplyStatus`, `RemoveStatus` and `ActiveStatuses`; `Strikes` is `BonusDamage`; `Rect` is `GridRect`; `Moment` is `TriggerKind`.
- **Breaking:** `TurnHold` is `CueWait`, with `hold` and `is_held` written `wait` and `is_waiting`.
- **Breaking:** in `atglyph-bevy`, `Reach` is `DamageRoute` and `Offered` is `UsableAbilities`.
- **Breaking:** in `atglyph-rules`, `Source` is `ModifierSource` and `Look` is `ParticleLook`; in `atglyph-ui`, `Heard` is `NarratedEvents`, `Change` is `ModifierRow` and the targeting view's `Reach` is `TargetReach`.
- **Breaking:** a system writes to the log through the `Log` param, `log.notice(text)`, in place of `ResMut<MessageLog>`.
- **Breaking:** a facet is `Facet::new("key", text)`, and the `Facets` resource is gone.
- **Breaking:** `PlaceRules::build(map, seed)` is handed the place's own `PlaceSeed` and no world, and the new required `PlaceRules::tiles` names the tiles a place is built of.
- **Breaking:** the place model is tier 1, in `atglyph::mapgen::place`.
- **Breaking:** `app.places(rules)` and `commands.spawn_player(map, bundle)` replace setting up the world by hand, and play begins on its own.
- **Breaking:** a draw is `seed.rng(DOMAIN, index)` over a `SeedDomain`, and `CombatRules::new()` takes no registry.
- **Breaking:** what every run stands on goes in the new `PrepareRun` schedule and what a continued run does after its restore in `RunResumed`; `SavePlugin` continues a run itself, so a game's own load-and-restore goes.
- **Breaking:** `LaunchArgs::from_env()` replaces `replay::seed` and `replay::args`.
- **Breaking:** a test imports from `atglyph::testing`, in place of `atglyph::ecs::testing` and `atglyph::ui::testing`.

### Removed

- **Breaking:** the open world (`rl-world`, `rl-overworld`, `StreamingPlugin`), `BuildContext`, the affix model, charts, and `OnUse`, which a `use` trigger replaces.
- **Breaking:** `ConsumablesPlugin`, `StatusPlugin`, `UnloadPlugin` and `InteractKey` are parts of the plugins they belong to; delete them from a game's plugin list.
- **Breaking:** the engine's system functions are private; order against the system sets they run in.
- The Corsair, Delve and Heist example games.

Full detail: [CHANGELOG.md at v0.4.0](https://github.com/rudehn/rl-engine/blob/v0.4.0/CHANGELOG.md).

## [0.3.0] - 2026-09-23

### Added

- Props, `PropsPlugin`: crates, levers, plates and consoles as content in a `props.ron`.
- Remains, `RemainsPlugin` with `LeavesRemains` per actor: what dies stays where it fell.
- `Effects`, one built list of effects from `EffectSpec`, which a game's content file can carry.
- `OnUse` and `Consumable`, through `ConsumablesPlugin`.
- `OffersPanel`, the screen that asks which of several things the player meant.
- `Tell`, a game's own log line said inside a turn.
- `CursorStyle`, how a screen marks the cell it points at.
- Nearby rows say what something is doing about the player (`Row::alert`), and wash with its health.
- A noise reading on the vitals strip.
- `MeleeAttack` and `RangedAttack` gain a `cost`, a `look`, and `new` constructors.
- The `ShootAtRange` and `Shadow` tactics.
- Prefabs turn and mirror, marks included.
- `app.reset_on_new_run::<R>()`, `app.reads::<M>()`, `ViewSet::Sight`, `TurnSet::Record` and `LandSet`.
- A reference page for every system in the guide.
- Benches for a turn, a pass and a frame.

### Changed

- **Breaking:** `Follow` and `Shadow` are one tactic, `Keep`.
- **Breaking:** `Morgue` and `Obituary` are gone; the run's end is a screen.
- **Breaking:** one airborne queue, `cue::Airborne<L>` with `Lands` and `app.add_airborne::<L>()`.
- `DamageStages` defaults to `SubtractArmor`.
- `CombatRng` and `AbilityRng` left the prelude.
- The `Turn` schedule runs on one thread.

### Fixed

- A mind no longer decides, turn after turn, on a step the move resolver refuses.
- A shot is narrated as a shot, and a shooter the player never saw is not named.
- A key held when the window lost focus no longer stays held.
- A prop can no longer seal a room off.

Full detail: [CHANGELOG.md at v0.3.0](https://github.com/rudehn/rl-engine/blob/v0.3.0/CHANGELOG.md).

## [0.2.0] - 2026-09-16

### Added

- Doors that open and close, throwing (`ThrowingPlugin`), equipping from the ground, and `GearScore`.
- `Wits`, what a mind is able to do whatever its brain would like, with `MINDLESS`, `ANIMAL` and `SAPIENT` presets.
- Fire and gas, `FirePlugin` and `GasPlugin` over `TileField<T>`, with the `Ignite` and `Emit` effects.
- `InSight` and `Focus`; look and targeting cursors that stop on things as well as actors; `AimFire`.
- `Controls`, the registry of every key a game answers to, and `ControlsPanel`; a held direction key repeats.
- Seed replay, `Recording` and `ReplayPlugin`, and screenshot capture.
- Particles and cues: a projectile lands after it is seen to fly.
- The character sheet, the inventory view, the ability menu and the game menu.
- `Loadout` and `Bestows`: what an actor fights with, and what worn things lend.
- `Bump(Direction)`: walking into a cell steps, opens or attacks, and `BumpRules` swaps with allies.
- The `NewRun` and `EndRun` schedules.
- The narrator, `NarratorPlugin` and `Phrasebook`.
- The save seam: `Saveable`, `RunSave` and `Stash`.
- `TileAppearance::load`, tile looks from RON.
- Every actor has its own sight, flow fields lead to any goal, and `Decision::Own` decides a game's own action.
- A fingerprint test, the tripwire for determinism.

### Changed

- **Breaking:** `Health` is `current` and `max`; the field was `hp`.
- **Breaking:** `Decision::Own(Box<dyn Choice>)` replaces `Decision::Game(u32)`.

### Removed

- `is_status_source`, and the door branch of `resolve_moves`.

### Fixed

- An item carried to another map and put down there stays on that map.
- The first turn of a run goes to the player, not to a monster spawned after it.

Full detail: [CHANGELOG.md at v0.2.0](https://github.com/rudehn/rl-engine/blob/v0.2.0/CHANGELOG.md).

## [0.1.0] - 2026-09-14

### Added

- The engine's crates in four tiers, the lower two free of Bevy.
- `RoguelikePlugins`, and a plugin per subsystem: combat, minds, statuses, items, abilities and light.
- `Seed`, from which every subsystem derives its stream.
- `Registries`, and `Names` with `NameRef<T>`, so a game's content names content and holds ids.
- `CombatRules`, with `hostile`, `hunts` and `allied`.
- Panels as views, collectors and presenters, over `UiPlugin`.
- `templates/starter`, a game to generate with `cargo generate`.
- The guide, and three examples: the tutorial, the delve and Corsair.

[Unreleased]: https://github.com/rudehn/rl-engine/compare/v0.6.0...HEAD
[0.6.0]: https://github.com/rudehn/rl-engine/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/rudehn/rl-engine/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/rudehn/rl-engine/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/rudehn/rl-engine/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/rudehn/rl-engine/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/rudehn/rl-engine/releases/tag/v0.1.0
