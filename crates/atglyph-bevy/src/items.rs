//! Items: on the ground, in a bag, or worn.
//!
//! An item is an entity. On the ground it has a [`Position`] and the
//! [`OnMap`] it lies on; in a bag it is listed in the carrier's
//! [`Inventory`] and has neither, since a carried thing goes wherever its
//! carrier does; worn, it is also claimed in the carrier's [`Equipped`]
//! slots. The engine resolves the moves between those three states and
//! charges a turn for each. What an item does when used is its `use`
//! trigger, landed by the effects subsystem, and what a use costs it is its
//! [`Consumable`](crate::consumable::Consumable); a use is reported both as
//! [`ItemEvent::Used`], for the game, and as the `use` moment, for the
//! triggers. A use lands on its user where they stand, or, for a thing
//! whose `use` trigger carries a targeting, at a cell it is pointed at with
//! [`UseItemAt`], refused by the rule an ability's aim is, or, for one whose
//! `use` trigger asks for another of its user's things, on the thing chosen
//! with [`UseOn`], refused by [`may_use_on`]. An item never lends an
//! ability: the aimed use is still the thing's own trigger. A thing that
//! can be worn is used only while it is worn.
//!
//! A thing may name its use, [`UseWord`], and a game its wearing,
//! [`PackWords`], so the pack and the log say `drink` and `equip` where the
//! engine would say `use` and `wear`; [`LeftAlone`] keeps a thing out of
//! every mind's hands.
//!
//! Two markers are the game's to put on and take off. [`Unknown`] keeps a
//! thing's numbers and what it does off every panel and changes nothing it
//! does; [`Stuck`] keeps a worn thing on, refusing whatever would take it
//! off and saying so with [`ItemEvent::WouldNotComeOff`].
//!
//! What wearing an item does is the item's to say and the engine's to
//! apply. Its combat components are read straight off it by
//! [`Loadout`](crate::combat::Loadout) whenever a blow is struck or met,
//! and what it [`Bestows`] on the registered stats is folded into the
//! wearer's [`StatBlock`] by `fold_gear` the moment its slots change.
//! Nothing is copied onto the wearer and nothing has to be remembered
//! when it comes off. A status a worn thing's trigger put on its wearer
//! may be held by the thing, and `end_unworn_statuses` cures it in the pass
//! the thing is no longer worn.
//!
//! What else a worn thing lends is kept in
//! [`ReactSet::Lend`](crate::plugin::ReactSet::Lend), read every pass off
//! what is worn now: the statuses its [`WornStatuses`] holds on its wearer
//! (`put_on_worn_statuses`), the sight in the dark its
//! [`WornDarkSight`] lends, folded with the wearer's own
//! [`OwnDarkSight`] into its [`DarkSight`] unless a game has it
//! [`DarkSightSuppressed`] (`lend_dark_sight`), and a light that shines
//! only while worn, its [`LitWhenWorn`] (`light_worn_things`).
//!
//! Throwing one is [`throwing`](crate::throwing), which needs combat as well.

use crate::app::EngineApp;
use atglyph_core::Point;
use atglyph_core::turn::BASE_ACTION_COST;
use atglyph_rules::items::{ItemAsk, ItemFacts, ItemOutcome, ItemRefusal, fill_stacks, resolve_item};
use atglyph_rules::stats::{Modifier, ModifierSource, Op};
use atglyph_rules::{EquipShape, Equipment, StatId, StatusId};
use bevy::prelude::*;

use crate::ability::{Aimed, Bystanders};
use crate::combat::DeathEvent;
use crate::components::{MyTurn, Player, Position, Viewshed};
use crate::effects::Triggers;
use crate::lighting::{DarkSight, DarkSightSuppressed, LightSource, OwnDarkSight, WornDarkSight};
use crate::minds::{Sight, Thinking};
use crate::places::{MapId, OnMap};
use crate::status::{ActiveStatuses, RemoveStatus, StatBlock};
use crate::turn::{Action, Intent, Occupancy, Resolution, Turns};
use crate::world::WorldMap;

/// An item.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct Item;

/// What an actor carries, in pickup order. Worn items stay listed here.
#[derive(Component, Debug, Clone, Default)]
pub struct Inventory {
    /// The items.
    pub items: Vec<Entity>,
}

impl Inventory {
    /// Whether `item` is carried.
    pub fn contains(&self, item: Entity) -> bool {
        self.items.contains(&item)
    }

    /// Drops `item` from the list. Returns whether it was there.
    pub fn remove(&mut self, item: Entity) -> bool {
        let before = self.items.len();
        self.items.retain(|i| *i != item);
        before != self.items.len()
    }
}

/// What an actor wears.
#[derive(Component, Debug, Clone, Deref, DerefMut)]
pub struct Equipped(pub Equipment<Entity>);

/// Where an item goes when worn. Items without this cannot be equipped.
#[derive(Component, Debug, Clone)]
pub struct Wearable(pub EquipShape);

/// How much wearing an item is worth, in the game's own units, so a mind
/// can tell better gear from worse without knowing what armor is.
///
/// A mind weighs an item lying in sight against the worn items it would
/// displace, and a thing whose blow it would strike with in place of its
/// own against its [`OwnBlowScore`] as well; one worth more than all of
/// that together is worth putting on. Gear without a score is never worth
/// changing into; only the comparison matters, so any scale the game likes
/// will do.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct GearScore(pub i32);

/// What a thing with a blow is worth worn behind another worn thing with
/// one, in the game's [`GearScore`] units, in place of its `GearScore`:
/// the engine strikes with the first worn blow, so a second one is struck
/// with only as a game's own rule strikes it, an off-hand dagger's now and
/// then, or never. Without it the thing is worth its `GearScore` there too,
/// as it was before a game could say.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct BesideScore(pub i32);

/// What a thing is worth beyond its [`GearScore`] while `slot` is empty,
/// in the game's units: a versatile weapon's roll in both hands while the
/// other hand is free. A mind weighing a thing for that slot counts what
/// filling it would cost this one, and one weighing this thing counts the
/// more only where the slot would be empty.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct WhileFreeScore {
    /// The slot that must be empty.
    pub slot: atglyph_rules::SlotId,
    /// What it is worth beyond while it is.
    pub more: i32,
}

/// How much the blow an actor strikes with by itself is worth, in the
/// game's [`GearScore`] units: what a mind gives up when it puts on a thing
/// with a blow and strikes with that instead.
///
/// The engine strikes with the first worn thing that has a blow, and with
/// an actor's own only while it wears none, so a worn blow replaces the
/// actor's own rather than adding to it. A mind weighing a thing whose
/// blow would become the one it strikes with counts this beside what the
/// thing displaces, so an actor with a heavy blow of its own does not
/// trade it for a lighter one. Without it an actor's own blow is worth
/// nothing, which is right for one that barely strikes at all and was the
/// only rule before.
///
/// Not counted for an actor marked
/// [`AddsOwnBlow`](crate::combat::AddsOwnBlow), whose own blow lands
/// beside a worn one and so is never given up: a game scoring gear for
/// one counts its own blow in the thing's [`GearScore`] instead, if it
/// likes.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct OwnBlowScore(pub i32);

/// What an item does to its wearer's registered stats while it is worn.
///
/// A ring that sharpens the eye or a coat that hardens the skin is a
/// change to a stat, and this is where the item says so. It is written
/// when the item is spawned, its level already applied, since a level is
/// one thing's own, by the game or by
/// [`insert_parts`](crate::parts::insert_parts); `fold_gear` puts every worn item's onto the
/// wearer's [`StatBlock`] tagged with the item, and takes them off again
/// with it. An item whose worth is a blow or armor carries a
/// [`MeleeAttack`](crate::combat::MeleeAttack) or an
/// [`Armor`](crate::combat::Armor) instead, which need no stat at all.
#[derive(Component, Debug, Clone, Default, PartialEq, Eq)]
pub struct Bestows(pub Vec<(StatId, Op)>);

/// What an item counts as.
///
/// Abilities read tags to ask whether a shield is on the arm or a powder
/// charge is in the bag, and loot and ammunition draw and spend by them,
/// so they live on the item rather than in a table only the game can
/// read.
#[derive(Component, Debug, Clone, Default, Deref, DerefMut)]
pub struct Tagged(pub Vec<atglyph_rules::TagId>);

/// What an actor will not put on: a thing carrying any of these tags is
/// refused it, whichever way it is offered to wear.
///
/// The game's rule, not the engine's, so the tags and the words are the
/// game's: a class that fights in no heavy armor lists the armor's tag and
/// says why. Read from the wearer, so a monster's bans are its own and an
/// actor without the component wears anything. The tags are those of the
/// item's [`Tagged`], the same ones a use is asked by.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct WearBans(pub Vec<WearBan>);

/// One tag a [`WearBans`] bars, and what the player is told of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WearBan {
    /// What a barred thing carries.
    pub tag: atglyph_rules::TagId,
    /// The line the log gets, a template of the narrator's, in which
    /// `{item}` is the barred thing's name with no article, so a game
    /// writes `The {item} chafes.` and is not left to fix a grammar.
    pub says: String,
}

/// The first of `bans`, in the order they are listed, whose tag
/// `item_tags` carries; `None` when the thing may be worn.
///
/// The one rule every way of putting a thing on is refused by, public so a
/// game's own screen can tell the same things apart as the resolver does.
pub fn banned<'a>(bans: &'a WearBans, item_tags: &[atglyph_rules::TagId]) -> Option<&'a WearBan> {
    bans.0.iter().find(|ban| item_tags.contains(&ban.tag))
}

/// Whether an actor carries `tag`, by [`atglyph_rules::tag::carries`]: its own
/// tags, `own`, or a thing in its `bag` that `tags_of` reads as tagged with
/// it. `tags_of` reads through whatever query the caller already holds.
pub(crate) fn carries_tag<'a>(
    tag: atglyph_rules::TagId,
    own: Option<&Tagged>,
    bag: Option<&Inventory>,
    tags_of: impl Fn(Entity) -> Option<&'a Tagged>,
) -> bool {
    let held = bag.into_iter().flat_map(|bag| &bag.items).filter_map(|item| tags_of(*item)).map(|t| t.0.as_slice());
    atglyph_rules::tag::carries(tag, own.map_or(&[][..], |t| t.0.as_slice()), held)
}

/// A countable item: picking one up merges it into a carried item with the
/// same key instead of adding an entry. The key is the game's, usually
/// the definition id.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stack {
    /// What it is a stack of.
    pub key: u64,
    /// How many.
    pub count: u32,
}

/// The most units one [`Stack`] of a thing holds: a merge into a carried
/// stack fills it this far and leaves the rest a stack of its own.
///
/// A component of its own rather than a field of [`Stack`], so a stack
/// with no limit, every stack before limits, is written as it always was.
/// The engine never splits a stack bigger than its limit: the limit is
/// what a merge keeps to.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct StackLimit(pub u32);

/// The stacks one bag holds, as a run of arrivals fills them.
///
/// Counts are kept here as they are set, since what a command sets lands
/// only when the commands run, and a second arrival in the same pass,
/// a pile picked up whole, must find the stack the first one filled.
pub(crate) struct Filling {
    held: Vec<(Entity, Stack, Option<u32>)>,
}

impl Filling {
    /// The stacks in `bag`, read through `stack_of`.
    pub(crate) fn of(bag: &Inventory, stack_of: impl Fn(Entity) -> Option<(Stack, Option<u32>)>) -> Self {
        Self { held: bag.items.iter().filter_map(|&e| stack_of(e).map(|(s, limit)| (e, s, limit))).collect() }
    }

    /// Takes `item` into `bag`: a stack fills the carried stacks of its key
    /// in bag order, each to its limit, by [`fill_stacks`], and what is
    /// left joins the bag as `item`, holding the rest; anything else joins
    /// the bag as it is. The stack it was wholly merged into, the last one
    /// filled, when it was, and it is despawned.
    pub(crate) fn arrive(&mut self, commands: &mut Commands, bag: &mut Inventory, item: Entity, stack: Option<(Stack, Option<u32>)>) -> Option<Entity> {
        let Some((stack, limit)) = stack else {
            bag.items.push(item);
            return None;
        };
        let same: Vec<usize> = (0..self.held.len()).filter(|&i| self.held[i].1.key == stack.key).collect();
        let (takes, left) = fill_stacks(&same.iter().map(|&i| (self.held[i].1.count, self.held[i].2)).collect::<Vec<_>>(), stack.count);
        let mut last = None;
        for (&i, take) in same.iter().zip(takes) {
            if take > 0 {
                let (into, held, _) = &mut self.held[i];
                held.count += take;
                commands.entity(*into).insert(*held);
                last = Some(*into);
            }
        }
        if left == 0 && last.is_some() {
            commands.entity(item).despawn();
            return last;
        }
        let rest = Stack { count: left, ..stack };
        commands.entity(item).insert(rest);
        bag.items.push(item);
        self.held.push((item, rest, limit));
        None
    }
}

/// A thing not yet known: shown by its name and where it is worn, and
/// nothing else, until the game says it is known.
///
/// The bag, the look cursor's panel and the targeting box leave out what
/// its triggers do, its numbers and its charges, and say it is unknown in
/// their place, so identification is a game's choice of name and this
/// marker rather than a redaction every game writes over every panel. It
/// changes nothing the thing does: an unknown draught drunk does what it
/// does, and an unknown blade strikes for what it strikes for. The game's
/// to put on, take off and keep in its own save, since what makes a thing
/// known, a use, a reading, a long wear, is the game's.
///
/// Nor is its use refused, or its aim previewed, by anything only its
/// kind, its reach or its charges would explain, since a refusal for
/// nothing tells as much as a panel: [`may_use`] lets it be used empty,
/// to spend the turn and land nothing; [`UseItemAt`] is refused for no
/// reach, sight or shape of its targeting, and lands by that targeting
/// where its flight stops; and the targeting cursor draws it as a plain
/// line to the cell pointed at and cycles to anyone. What is refused still
/// is what does not depend on the thing: one not carried, or worn to be
/// used and not worn.
///
/// It is the player's not knowing and nobody else's. Anyone else using a
/// thing, a mind using what it carries, knows what it carries, and is
/// aimed and refused by everything the thing truly is, as for a thing
/// known.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct Unknown;

/// A thing that will not come off while it is worn.
///
/// Taking it off, dropping it, throwing it and putting on anything that
/// would push it off are each refused, as an impossible item action is, and
/// reported as [`ItemEvent::WouldNotComeOff`] so the log can say why. Only
/// being worn holds it: in the bag it is put on, dropped and thrown as
/// anything else is, and dying lets it fall. What frees it is the game's,
/// whose own effect takes this off, and so is keeping that in its save.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct Stuck;

/// The word for using a thing, `drink` for a flask and `read` for a scroll,
/// said in the pack's footer and in the log: `You drink the flask.`,
/// `The rat drinks the flask.`
///
/// The engine cannot know what using a thing is called, so a thing with no
/// word is `use`. The word is the bare present-tense verb; the third person
/// is made from it.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct UseWord(pub &'static str);

/// What the pack's footer calls putting a thing on and taking it off.
///
/// The default is `wear` and `take off`, what the footer said before a game
/// could choose; a game whose gear is equipped says `equip` and `unequip`.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct PackWords {
    /// Putting a thing on.
    pub wear: &'static str,
    /// Taking a worn thing off.
    pub take_off: &'static str,
}

impl Default for PackWords {
    fn default() -> Self {
        Self { wear: "wear", take_off: "take off" }
    }
}

/// A thing no mind goes for, picks up or throws.
///
/// Minds that scavenge walk past it, one that picks up what lies under it
/// leaves it, and one that carries it never throws it. It is for what the
/// game would rather the player found, a potion or a scroll, and changes
/// nothing for the player or for what a mind may use of its own.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct LeftAlone;

/// A worn thing's own clock: its `pulse` moment comes round every `every`
/// hundredths of a step it is worn, with `progress` counted towards the
/// next.
///
/// What a pulse does is the thing's `pulse` trigger, landed on whoever
/// stands on the wearer's cell, which is the wearer: a plate that knits
/// wounds is a pulse that mends. The clock runs only while the thing is
/// worn and starts again from nothing each time it is put on, so a wearer
/// cannot wear it most of a period, swap, and swap back for a pulse on the
/// next turn. `every` is written when the thing is spawned, with the
/// thing's level already applied, as [`Bestows`] is.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct WornTimer {
    /// Hundredths of a step between pulses.
    pub every: u32,
    /// Hundredths counted towards the next.
    pub progress: u32,
}

impl WornTimer {
    /// A clock coming round every `every` hundredths, with nothing counted yet.
    pub fn every(every: u32) -> Self {
        Self { every, progress: 0 }
    }
}

/// What happened to an item, for narration and for the game's own
/// reactions. Written in [`TurnSet::Resolve`](crate::plugin::TurnSet::Resolve).
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemEvent {
    /// `actor` took `item` off the ground. `merged_into` names the carried
    /// stack it joined wholly, in which case `item` no longer exists; part
    /// of it filling a stack to its limit leaves `item` holding the rest.
    PickedUp {
        /// Who.
        actor: Entity,
        /// What.
        item: Entity,
        /// The stack it was merged into, if any.
        merged_into: Option<Entity>,
        /// How many were picked up: the stack's count as it arrived, or one.
        count: u32,
    },
    /// `actor` put `item` on the ground at `at`, or let it fall there on
    /// dying.
    Dropped {
        /// Who.
        actor: Entity,
        /// What.
        item: Entity,
        /// Where.
        at: Position,
    },
    /// `actor` put `item` on.
    Equipped {
        /// Who.
        actor: Entity,
        /// What.
        item: Entity,
    },
    /// `actor` took `item` off, whether by choice or because something
    /// else took its slot.
    Unequipped {
        /// Who.
        actor: Entity,
        /// What.
        item: Entity,
    },
    /// `actor` could not get `item` off, because it is [`Stuck`]: taking
    /// it off, dropping or throwing it, or putting on something that would
    /// have pushed it off, was refused. The refusal's reason, for the log;
    /// the action itself was refused as any impossible one is.
    WouldNotComeOff {
        /// Who.
        actor: Entity,
        /// What stayed on.
        item: Entity,
    },
    /// `actor` would not put `item` on: it carries `tag`, which the
    /// actor's [`WearBans`] bar. Nothing was moved, the action was refused
    /// as any impossible one is, and the narrator says the ban's own words.
    WouldNotWear {
        /// Who.
        actor: Entity,
        /// What stayed off.
        item: Entity,
        /// The banned tag it carries.
        tag: atglyph_rules::TagId,
    },
    /// `actor` used `item`. The game decides what that means.
    Used {
        /// Who.
        actor: Entity,
        /// What.
        item: Entity,
    },
    /// `actor` threw `item`, which came to rest at `at` after striking
    /// `struck`, if it met anyone on the way. A throw from a stack names the
    /// one that left the hand, which is an entity of its own from then on.
    Thrown {
        /// Who.
        actor: Entity,
        /// What.
        item: Entity,
        /// Where it came to rest.
        at: Position,
        /// Whoever it struck.
        struck: Option<Entity>,
    },
}

/// The actor holding the turn, as the item resolver sees it: where it
/// stands, what it carries and wears, and what it sees, for a use it
/// points somewhere.
type Carrier<'w, 's> = Query<'w, 's, (&'static Position, &'static mut Inventory, Option<&'static mut Equipped>, Option<&'static Viewshed>), With<MyTurn>>;

/// Items on the ground.
type Ground<'w, 's> = Query<'w, 's, (Entity, &'static Position, Option<&'static OnMap>), With<Item>>;

/// What the item resolver reads to gather the facts of an ask.
#[derive(bevy::ecs::system::SystemParam)]
pub struct ItemWorld<'w, 's> {
    ground: Ground<'w, 's>,
    stacks: Query<'w, 's, (&'static Stack, Option<&'static StackLimit>)>,
    wearables: Query<'w, 's, &'static Wearable>,
    consumables: Query<'w, 's, &'static crate::consumable::Consumable>,
    map: Res<'w, WorldMap>,
    /// What a thing does, for how its use is pointed.
    triggers: Query<'w, 's, &'static Triggers>,
    /// Who stands where, and how they stand to a user: what an aimed use is
    /// refused by, through the call the targeting cursor previews it by.
    occupancy: Res<'w, Occupancy>,
    bystanders: Bystanders<'w, 's>,
    /// What will not come off while it is worn.
    stuck: Query<'w, 's, (), With<Stuck>>,
    /// What no mind picks up.
    left_alone: Query<'w, 's, (), With<LeftAlone>>,
    /// What a thing counts as, for whether a use may be made on it and
    /// whether it may be worn.
    tagged: Query<'w, 's, &'static Tagged>,
    /// What each wearer will not put on.
    bans: Query<'w, 's, &'static WearBans>,
    /// What the player does not know yet, which the player's use is
    /// refused for nothing only what it is would explain.
    unknown: Query<'w, 's, (), With<Unknown>>,
    /// The one user a thing is ever unknown to: anyone else knows what it
    /// carries.
    players: Query<'w, 's, (), With<Player>>,
}

/// What the item resolver writes: what happened to the things, and the
/// `use` moments for the triggers.
#[derive(bevy::ecs::system::SystemParam)]
pub struct ItemWrites<'w> {
    events: MessageWriter<'w, ItemEvent>,
    fired: MessageWriter<'w, crate::effects::Fired>,
    /// What a use made on a thing was made on, for its landing.
    fired_on: MessageWriter<'w, crate::effects::FiredOn>,
}

/// Take everything lying on the actor's cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PickUp;
impl Action for PickUp {}

/// Take one thing lying on the actor's cell, or `count` of its stack.
///
/// A count below the stack's splits that many off, which joins the bag as
/// a pick-up does, and leaves the rest lying; `None`, or a count at or
/// above the stack's, takes it whole. A count of nothing is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PickUpItem {
    /// What is picked up.
    pub item: Entity,
    /// How many of its stack, or `None` for all of it.
    pub count: Option<u32>,
}
impl Action for PickUpItem {}

/// Put a carried item on the ground, or `count` of its stack, keeping the
/// rest in the bag. A count of nothing is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DropItem {
    /// What is dropped.
    pub item: Entity,
    /// How many of its stack, or `None` for all of it.
    pub count: Option<u32>,
}
impl Action for DropItem {}

impl DropItem {
    /// `item`, all of it.
    pub const fn all(item: Entity) -> Self {
        Self { item, count: None }
    }
}

/// Splits `count` off `item`, a stack of `stack`, as a thing of its own,
/// leaving the rest as `item`: the part split off, which is every
/// component of `item` with its own count.
pub(crate) fn split_off(commands: &mut Commands, item: Entity, stack: Stack, count: u32) -> Entity {
    commands.entity(item).insert(Stack { count: stack.count - count, ..stack });
    commands.entity(item).clone_and_spawn().insert(Stack { count, ..stack }).id()
}

/// Put a carried item on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Equip(pub Entity);
impl Action for Equip {}

/// Put two carried items on in one action, all or nothing.
///
/// The first and then the second, as two [`Equip`]s would, but for one
/// equip's cost: taking up a sword and a shield together is one turn. If
/// either is refused, or the second would push the first off again, the
/// wearer is left as it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EquipBoth(pub Entity, pub Entity);
impl Action for EquipBoth {}

/// Take an item lying on the actor's cell and put it on, in one action.
///
/// It costs what [`ItemRules::equip_from_ground`] says, by default half as
/// much again as picking up or putting on alone: quicker than doing both,
/// dearer than either, so taking up a sword in the middle of a fight is a
/// real choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EquipFromGround(pub Entity);
impl Action for EquipFromGround {}

/// The numbers the items resolver charges by that a game may set:
/// inserted before or after [`ItemsPlugin`], which inserts the default
/// when there is none.
///
/// Only what the engine itself would otherwise have to fix. Every other
/// item action costs one step, [`BASE_ACTION_COST`], the cost of every
/// action the engine resolves; a game that wants a dearer use charges it
/// from the use's own effects.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ItemRules {
    /// What [`EquipFromGround`] costs, in hundredths of a step. By default
    /// `BASE_ACTION_COST * 3 / 2`.
    pub equip_from_ground: u32,
}

impl Default for ItemRules {
    fn default() -> Self {
        Self { equip_from_ground: BASE_ACTION_COST * 3 / 2 }
    }
}

/// Take a worn item off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unequip(pub Entity);
impl Action for Unequip {}

/// Use a carried item.
///
/// The engine charges the turn, reports [`ItemEvent::Used`] and the `use`
/// moment, and the item's triggers do the rest. A use of an empty
/// [`Consumable`](crate::consumable::Consumable) is refused, and the
/// player keeps the turn. A thing that can be worn is used only while it
/// is worn, and a use of one in the bag is refused the same way. A thing
/// whose use is aimed is used with [`UseItemAt`], and refused here: used
/// where its user stands it would land somewhere its targeting says it does
/// not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UseItem(pub Entity);
impl Action for UseItem {}

/// Use a carried thing whose use is aimed, pointed at a cell: a bolt sent
/// from the pack at a foe.
///
/// [`UseItem`]'s sibling rather than a cell on it, since every thing used
/// where it stands, which is most of them, would otherwise carry a cell it
/// never reads. Refused, and the player keeps the turn, for everything
/// that refuses a [`UseItem`], for a thing whose use is not aimed, and for
/// an aim the use's own [`Targeting`](atglyph_rules::Targeting) refuses: a bolt
/// with nowhere to fly, a cell out of reach or out of sight. That is
/// [`Bystanders::land`], the call the targeting cursor previews the use by,
/// so a use the cursor shows as legal is one this takes. Reported as the
/// `use` moment at the cell it was pointed at, where its trigger lands.
///
/// A thing the player does not know yet, [`Unknown`], is refused the
/// player for none of what its targeting says, which a refusal would tell:
/// pointed at a cell it wants seen and is not, it is made at the farthest
/// seen cell on the line there, by [`made_at`](atglyph_rules::ability::made_at),
/// and anywhere else where it was pointed; its trigger then lands by its
/// true targeting, stopping at its reach along the line and catching nobody
/// its aim does not want. Anyone else is refused it as a thing known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UseItemAt {
    /// What is used.
    pub item: Entity,
    /// Where it is pointed.
    pub at: Point,
}
impl Action for UseItemAt {}

/// Use a carried thing whose use asks for another of its user's own
/// things, on the one chosen: a polish worked into a coat.
///
/// [`UseItem`]'s sibling, as [`UseItemAt`] is, for the same reason. Refused,
/// and the player keeps the turn, for everything that refuses a
/// [`UseItem`], for a thing whose use asks for nothing, and for a choice
/// [`may_use_on`] refuses, the rule the bag offers its choices by. Reported
/// as the `use` moment where its user stands, beside a
/// [`FiredOn`](crate::effects::FiredOn) naming `on`, which the trigger's
/// landing carries to its effects as [`Landing::on`](crate::effects::Landing::on).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UseOn {
    /// What is used.
    pub item: Entity,
    /// What it is used on.
    pub on: Entity,
}
impl Action for UseOn {}

/// One item action as the resolver handles it.
type Which = ItemAsk<Entity>;

/// What `ask` costs under `rules`, done or failed.
fn cost(ask: Which, rules: &ItemRules) -> u32 {
    match ask {
        ItemAsk::EquipFromGround(_) => rules.equip_from_ground,
        _ => BASE_ACTION_COST,
    }
}

impl ItemWorld<'_, '_> {
    /// `item`'s stack and the most it holds, if it stacks.
    fn stack_of(&self, item: Entity) -> Option<(Stack, Option<u32>)> {
        self.stacks.get(item).ok().map(|(s, limit)| (*s, limit.map(|l| l.0)))
    }

    /// Whether `actor` does not know `item`, which only the player ever
    /// does: `Unknown` is the player's ignorance, so a mind using what it
    /// carries is refused for everything the thing truly is.
    fn unknown_to(&self, actor: Entity, item: Entity) -> bool {
        self.unknown.contains(item) && self.players.contains(actor)
    }

    /// The thing `ask` would put on that `actor`'s [`WearBans`] bar, and the
    /// tag that bars it; `None` for any other ask and for a wearer with no
    /// bans. Every way of wearing, [`Equip`], [`EquipBoth`] and
    /// [`EquipFromGround`], is asked here, so none is a way round.
    fn barred(&self, actor: Entity, ask: Which) -> Option<(Entity, atglyph_rules::TagId)> {
        let (first, second) = match ask {
            ItemAsk::Equip(item) | ItemAsk::EquipFromGround(item) => (item, None),
            ItemAsk::EquipBoth(first, second) => (first, Some(second)),
            _ => return None,
        };
        let bans = self.bans.get(actor).ok()?;
        [Some(first), second].into_iter().flatten().find_map(|item| {
            let tags = self.tagged.get(item).ok()?;
            Some((item, banned(bans, tags)?.tag))
        })
    }

    /// Whether `item` lies on the current map, on the cell `at`.
    fn lies_at(&self, item: Entity, at: Point) -> bool {
        let here = self.map.current();
        self.ground.get(item).is_ok_and(|(_, p, on)| p.0 == at && on.map(|m| m.0).unwrap_or(MapId::ZERO) == here)
    }

    /// The facts [`resolve_item`] decides `ask` by, for `actor` standing
    /// at `pos` with `bag`, `worn` and `sight`, and the cell a use made
    /// lands at: where it stands, or where an aimed one was pointed.
    fn gather(
        &self,
        actor: Entity,
        ask: Which,
        pos: Point,
        bag: &Inventory,
        worn: Option<&Equipped>,
        sight: Option<&Viewshed>,
    ) -> (ItemFacts<'_, Entity>, Point) {
        let mut facts = ItemFacts {
            stuck: worn.map(|w| w.worn().map(|(_, i)| i).filter(|i| self.stuck.contains(*i)).collect()).unwrap_or_default(),
            ..ItemFacts::default()
        };
        let mut at = pos;
        let usable = |item: Entity| may_use(item, bag, worn, self.consumables.get(item).ok(), self.wearables.contains(item), self.unknown_to(actor, item));
        // How `item`'s use is pointed, when it is pointed somewhere, and what
        // it asks for, when it is made on a thing.
        let targeting_of = |item: Entity| self.triggers.get(item).ok().and_then(Triggers::targeting);
        let asks_of = |item: Entity| self.triggers.get(item).ok().and_then(Triggers::asks);
        match ask {
            ItemAsk::PickUp => {
                let here = self.map.current();
                // A mind takes up what it is left for it to take, and the
                // player everything.
                let mind = !self.players.contains(actor);
                facts.here = self
                    .ground
                    .iter()
                    .filter(|(e, p, on)| p.0 == pos && on.map(|m| m.0).unwrap_or(MapId::ZERO) == here && !(mind && self.left_alone.contains(*e)))
                    .map(|(e, _, _)| e)
                    .collect();
            }
            ItemAsk::Drop(item) | ItemAsk::Unequip(item) => facts.carried = bag.contains(item),
            ItemAsk::PickUpItem(item) => facts.underfoot = self.lies_at(item, pos),
            ItemAsk::EquipBoth(first, second) => {
                facts.carried = bag.contains(first);
                facts.second_carried = bag.contains(second);
                facts.shape = self.wearables.get(first).ok().map(|w| &w.0);
                facts.second_shape = self.wearables.get(second).ok().map(|w| &w.0);
            }
            ItemAsk::Equip(item) | ItemAsk::EquipFromGround(item) => {
                facts.carried = bag.contains(item);
                facts.underfoot = self.lies_at(item, pos);
                facts.shape = self.wearables.get(item).ok().map(|w| &w.0);
            }
            ItemAsk::Use(item) => {
                facts.usable = usable(item);
                facts.pointed = targeting_of(item).is_some();
                facts.asks = asks_of(item).is_some();
            }
            ItemAsk::UseAt(item, aim) => {
                facts.usable = usable(item);
                if let Some(targeting) = targeting_of(item) {
                    facts.pointed = true;
                    // Refused as an ability's aim is, before anything is
                    // spent, and by the one call the cursor previews it by:
                    // nowhere to go, out of reach, or out of sight. A thing
                    // the player does not know is refused the player for
                    // none of them, since each would tell what it is: made
                    // where it may still be pointed, it lands by its true
                    // targeting, stopping at its reach, and on nobody its
                    // aim does not want.
                    if self.unknown_to(actor, item) {
                        at = atglyph_rules::ability::made_at(targeting, pos, aim, |p| sight.is_none_or(|v| v.can_see(p)));
                    } else {
                        let source = crate::effects::Source::Trigger { on: item, moment: crate::effects::TriggerKinds::USE };
                        let aimed = Aimed { user: actor, source, targeting, origin: pos, aim, sees_aim: sight.map(|v| v.can_see(aim)) };
                        at = aim;
                        facts.aim_refused = !self.bystanders.land(aimed, &self.map, &self.occupancy).refused.is_empty();
                    }
                }
            }
            ItemAsk::UseOn(item, on) => {
                facts.usable = usable(item);
                if let Some(asks) = asks_of(item) {
                    facts.asks = true;
                    facts.choice_refused = !may_use_on(asks, item, on, bag, self.tagged.get(on).ok());
                }
            }
        }
        (facts, at)
    }
}

/// Every item intent written this pass.
#[derive(bevy::ecs::system::SystemParam)]
pub struct ItemIntents<'w, 's> {
    pick_ups: MessageReader<'w, 's, Intent<PickUp>>,
    pick_ones: MessageReader<'w, 's, Intent<PickUpItem>>,
    drops: MessageReader<'w, 's, Intent<DropItem>>,
    equips: MessageReader<'w, 's, Intent<Equip>>,
    equip_boths: MessageReader<'w, 's, Intent<EquipBoth>>,
    from_ground: MessageReader<'w, 's, Intent<EquipFromGround>>,
    unequips: MessageReader<'w, 's, Intent<Unequip>>,
    uses: MessageReader<'w, 's, Intent<UseItem>>,
    uses_at: MessageReader<'w, 's, Intent<UseItemAt>>,
    uses_on: MessageReader<'w, 's, Intent<UseOn>>,
}

impl ItemIntents<'_, '_> {
    /// Every ask, with how many of a stack it moves, `None` for all.
    fn drain(&mut self) -> Vec<(Entity, Which, Option<u32>)> {
        let mut out: Vec<(Entity, Which, Option<u32>)> = self.pick_ups.read().map(|i| (i.actor, Which::PickUp, None)).collect();
        out.extend(self.pick_ones.read().map(|i| (i.actor, Which::PickUpItem(i.action.item), i.action.count)));
        out.extend(self.drops.read().map(|i| (i.actor, Which::Drop(i.action.item), i.action.count)));
        out.extend(self.equips.read().map(|i| (i.actor, Which::Equip(i.action.0), None)));
        out.extend(self.equip_boths.read().map(|i| (i.actor, Which::EquipBoth(i.action.0, i.action.1), None)));
        out.extend(self.from_ground.read().map(|i| (i.actor, Which::EquipFromGround(i.action.0), None)));
        out.extend(self.unequips.read().map(|i| (i.actor, Which::Unequip(i.action.0), None)));
        out.extend(self.uses.read().map(|i| (i.actor, Which::Use(i.action.0), None)));
        out.extend(self.uses_at.read().map(|i| (i.actor, Which::UseAt(i.action.item, i.action.at), None)));
        out.extend(self.uses_on.read().map(|i| (i.actor, Which::UseOn(i.action.item, i.action.on), None)));
        out
    }
}

/// Whether `item` may be used out of `bag` by whoever wears `worn`, how its
/// use is pointed aside: carried, worn when it is `wearable`, and with a
/// charge to spend when it is `consumable`, unless it is `unknown` to its
/// user.
///
/// The one rule the items resolver refuses a use by, public so the
/// targeting cursor opens no aim the resolver would refuse before looking
/// at where it was pointed, and the minds are told of nothing it would
/// refuse. An empty thing is still a thing, and using one is a mistake the
/// player keeps the turn for, as for any impossible item action, but only
/// one whose emptiness its user knows: a thing the player does not know
/// yet, [`Unknown`], is used empty, spends the turn and lands nothing,
/// since a use refused for nothing would tell the player it was empty. A
/// mind knows what it carries, so for its use `unknown` is false. A thing
/// that can be worn is used by wearing it, known or not, since where it
/// goes is shown: one used from the bottom of the bag would let a wearer
/// keep one plate on and spend another's charge.
pub fn may_use(
    item: Entity,
    bag: &Inventory,
    worn: Option<&Equipped>,
    consumable: Option<&crate::consumable::Consumable>,
    wearable: bool,
    unknown: bool,
) -> bool {
    let known_empty = !unknown && consumable.is_some_and(|c| c.is_empty());
    let on_the_body = worn.is_some_and(|w| w.slot_of(item).is_some());
    atglyph_rules::equip::may_use(bag.contains(item), known_empty, wearable, on_the_body)
}

/// Whether `item`'s use, which `asks` for one of its user's things, may be
/// made on `on` out of `bag`, `on` counting as `tagged`: carried, not the
/// thing used, and carrying the tag the use asks for when it asks for one.
///
/// The one rule the items resolver refuses a choice by, public so the bag
/// offers exactly the things the resolver would take; whether `item` may
/// be used at all is [`may_use`]'s. Worn or not, known or not, a thing
/// carried may be chosen: a coat is polished on its wearer's back.
pub fn may_use_on(asks: &atglyph_rules::Asks, item: Entity, on: Entity, bag: &Inventory, tagged: Option<&Tagged>) -> bool {
    let counts = asks.tag.is_none_or(|tag| tagged.is_some_and(|t| t.contains(&tag.id())));
    on != item && bag.contains(on) && counts
}

/// Resolves pickups, drops, equips, unequips and uses, aimed somewhere,
/// made on a thing or neither, for the actor holding the turn. Each costs
/// one action, and equipping from the ground what the [`ItemRules`] say.
/// An impossible one, such as picking up from bare ground or a use aimed
/// where it cannot reach, is refused for the player and treated as a wait
/// for anyone else, like an impossible move.
///
/// Gathers the facts of each ask, has [`resolve_item`] decide it, and
/// applies what that returns: moving things between the ground and the
/// bag, merging stacks, and writing the events and the `use` moments.
/// A worn [`Stuck`] thing is not taken off, dropped, or pushed off by what
/// is put on over it, each refused that way and reported as
/// [`ItemEvent::WouldNotComeOff`].
pub(crate) fn resolve_items(
    mut commands: Commands,
    mut intents: ItemIntents,
    mut resolution: Resolution,
    world: ItemWorld,
    mut carriers: Carrier,
    rules: Res<ItemRules>,
    mut writes: ItemWrites,
) {
    for (actor, ask, count) in intents.drain() {
        // None of a stack is nothing to do: refused before the turn is
        // claimed, as nothing to pick up is.
        if count == Some(0) {
            resolution.refuse(actor, cost(ask, &rules));
            continue;
        }
        if !resolution.claim(actor) {
            continue;
        }
        // An actor with no bag to act on has failed like any other
        // impossible item action, rather than holding a claimed turn.
        let done = carriers.get_mut(actor).is_ok_and(|carrier| resolve_one(&mut commands, &world, carrier, actor, ask, count, &mut writes));
        if done {
            resolution.done(actor, cost(ask, &rules));
        } else {
            resolution.failed(actor, cost(ask, &rules));
        }
    }
}

/// The actor an ask is resolved for, as [`Carrier`] hands it out.
type Holding<'a> = (&'a Position, Mut<'a, Inventory>, Option<Mut<'a, Equipped>>, Option<&'a Viewshed>);

/// Decides `actor`'s `ask` and applies it, holding its carrier; whether it
/// was done.
fn resolve_one(commands: &mut Commands, world: &ItemWorld, carrier: Holding, actor: Entity, ask: Which, count: Option<u32>, writes: &mut ItemWrites) -> bool {
    let (pos, mut bag, mut worn, sight) = carrier;
    // Refused before anything is looked at or moved, so what is worn, what
    // is carried and what lies on the ground stay as they were.
    if let Some((item, tag)) = world.barred(actor, ask) {
        writes.events.write(ItemEvent::WouldNotWear { actor, item, tag });
        return false;
    }
    let (facts, at) = world.gather(actor, ask, pos.0, &bag, worn.as_deref(), sight);
    // Marked changed only when something went on or came off, so a refused
    // equip folds no gear again.
    let before = worn.as_deref().map(|w| w.0.clone());
    let decided = resolve_item(ask, &facts, worn.as_mut().map(|w| &mut w.bypass_change_detection().0));
    if let Some(w) = worn.as_mut()
        && before.as_ref() != Some(&w.0)
    {
        w.set_changed();
    }
    let outcomes = match decided {
        Ok(outcomes) => outcomes,
        Err(ItemRefusal::WouldNotComeOff(held)) => {
            writes.events.write(ItemEvent::WouldNotComeOff { actor, item: held });
            return false;
        }
        Err(ItemRefusal::CannotGoOn(e)) => {
            match ask {
                ItemAsk::EquipFromGround(item) => warn!("{actor:?} could not equip {item:?} from the ground: {e}"),
                ItemAsk::Equip(item) => warn!("{actor:?} could not equip {item:?}: {e}"),
                ItemAsk::EquipBoth(first, second) => warn!("{actor:?} could not equip {first:?} and {second:?}: {e}"),
                _ => {}
            }
            return false;
        }
        Err(_) => return false,
    };
    let this_map = world.map.current();
    let mut filling = Filling::of(&bag, |e| world.stack_of(e));
    for outcome in outcomes {
        match outcome {
            ItemOutcome::PickedUp(item) => {
                // Part of a stack is split off, and the rest lies where it was.
                let whole = world.stack_of(item);
                let (item, stack) = match (whole, count) {
                    (Some((s, limit)), Some(n)) if n < s.count => (split_off(commands, item, s, n), Some((Stack { count: n, ..s }, limit))),
                    _ => (item, whole),
                };
                commands.entity(item).remove::<(Position, OnMap)>();
                // Picked up, a stack fills those of its kind already
                // carried; a thing put on from the ground is taken as it is.
                let merged_into = match ask {
                    ItemAsk::PickUp | ItemAsk::PickUpItem(_) => filling.arrive(commands, &mut bag, item, stack),
                    _ => {
                        bag.items.push(item);
                        None
                    }
                };
                let count = stack.map_or(1, |(s, _)| s.count);
                writes.events.write(ItemEvent::PickedUp { actor, item, merged_into, count });
            }
            ItemOutcome::Dropped(item) => {
                // Part of a stack is split off, and the rest stays carried.
                let item = match (world.stack_of(item), count) {
                    (Some((stack, _)), Some(n)) if n < stack.count => split_off(commands, item, stack, n),
                    _ => {
                        bag.remove(item);
                        item
                    }
                };
                // On the map it is put down on, whichever it was picked up from.
                commands.entity(item).insert((*pos, OnMap(this_map)));
                writes.events.write(ItemEvent::Dropped { actor, item, at: *pos });
            }
            ItemOutcome::Equipped(item) => {
                writes.events.write(ItemEvent::Equipped { actor, item });
            }
            ItemOutcome::Unequipped(item) => {
                writes.events.write(ItemEvent::Unequipped { actor, item });
            }
            ItemOutcome::Used(item) => {
                writes.events.write(ItemEvent::Used { actor, item });
                // Where its user stands, or, aimed, at the cell it was
                // pointed at, which is where an aimed trigger lands; it
                // flies from its user. Made on a thing, it is made on the
                // thing chosen.
                writes.fired.write(crate::effects::Fired { on: item, moment: crate::effects::TriggerKinds::USE, by: Some(actor), at });
                if let ItemAsk::UseOn(_, on) = ask {
                    writes.fired_on.write(crate::effects::FiredOn { carrier: item, moment: crate::effects::TriggerKinds::USE, on });
                }
            }
        }
    }
    true
}

/// Folds what every worn item [`Bestows`] into its wearer's stats.
///
/// Rebuilt rather than edited, the way [`Known`](crate::ability::Known)
/// is: every modifier tagged [`ModifierSource::Item`] is dropped and each worn
/// item's put back, in slot order, so an item taken off takes its changes
/// with it and nothing has to remember that it did. A status's modifiers
/// carry their own tag and are left where they are.
///
/// Runs whenever [`Equipped`] changed, which is also the first pass after
/// a wearer is spawned with its slots filled: a run restored from a save
/// rebuilds its gear modifiers for nothing, and a save never has to write
/// them down. A game that changes what a worn item bestows touches the
/// wearer's `Equipped` to have it folded again.
pub(crate) fn fold_gear(mut wearers: Query<(&Equipped, &mut StatBlock), Changed<Equipped>>, items: Query<&Bestows, With<Item>>) {
    for (worn, mut stats) in &mut wearers {
        stats.0.retain_sources(|source| !source.is_item());
        for (_, item) in worn.0.worn() {
            let Ok(bestows) = items.get(item) else { continue };
            for (stat, op) in &bestows.0 {
                stats.0.add(Modifier::new(*stat, *op, ModifierSource::Item(item.to_bits())));
            }
        }
    }
}

/// Counts each worn [`WornTimer`] on by the time that passed since the last
/// pass, and reports its `pulse` moment for each full period, on the thing,
/// by its wearer, at the wearer's cell.
///
/// In [`ResolveSet::Triggers`](crate::plugin::ResolveSet::Triggers) before
/// the triggers land, so a pulse lands in the pass whose clock brought it.
/// Reads the clock rather than counting passes, as a recharge does, and a
/// clock that went backwards, a new run, counts as no time. Only wearers on
/// the current map: a moment lands on whoever stands on its cell here, and
/// a wearer on another map would mend a stranger at the same coordinates.
pub(crate) fn pulse_worn(
    turns: Res<Turns>,
    mut last: Local<Option<u32>>,
    map: Res<WorldMap>,
    wearers: Query<(Entity, &Position, Option<&OnMap>, &Equipped)>,
    mut pulses: Query<&mut WornTimer>,
    mut fired: MessageWriter<crate::effects::Fired>,
) {
    let now = turns.now();
    let passed = now.saturating_sub(last.unwrap_or(now));
    *last = Some(now);
    if passed == 0 {
        return;
    }
    let here = map.current();
    for (wearer, pos, on, worn) in &wearers {
        if on.map_or(MapId::ZERO, |m| m.0) != here {
            continue;
        }
        for (_, item) in worn.0.worn() {
            let Ok(mut pulse) = pulses.get_mut(item) else { continue };
            let (times, rest) = atglyph_rules::charges::periods(pulse.progress, pulse.every, passed);
            pulse.progress = rest;
            for _ in 0..times {
                fired.write(crate::effects::Fired { on: item, moment: crate::effects::TriggerKinds::PULSE, by: Some(wearer), at: pos.0 });
            }
        }
    }
}

/// Starts a [`WornTimer`] from nothing whenever its thing is put on.
///
/// In [`TurnSet::React`](crate::plugin::TurnSet::React), after the pass
/// counted whatever time it counted, so the thing's first period is a whole
/// one from the pass it went on in.
pub(crate) fn restart_pulses(mut events: MessageReader<ItemEvent>, mut pulses: Query<&mut WornTimer>) {
    for ev in events.read() {
        let ItemEvent::Equipped { item, .. } = *ev else { continue };
        if let Ok(mut pulse) = pulses.get_mut(item) {
            pulse.progress = 0;
        }
    }
}

/// Ends every status a worn thing holds on anyone not wearing that very
/// thing, through the ordinary [`RemoveStatus`].
///
/// A status is held when the [`ApplyStatus`](crate::status::ApplyStatus) that put
/// it on named a holder, which an `Inflict` written `while_worn` does for
/// the thing whose trigger landed it. Nothing here asks how the thing came
/// off: taken off, dropped, displaced by another in its slot, used up or
/// despawned, the question is only whether the holder still wears it, so
/// a way of losing a thing added later is covered without a line here.
/// A cure takes a status off whole, so a status that stacks loses an
/// unheld instance beside the held one; no game stacks a held status, and
/// a cure that picked one instance is a change to the status model this
/// does not need yet.
///
/// In [`ResolveSet::Effects`](crate::plugin::ResolveSet::Effects) before
/// the statuses resolve, so in the pass the thing comes off, which
/// resolved in [`ResolveSet::Act`](crate::plugin::ResolveSet::Act), the
/// cure lands, [`StatusEvent::Cured`](crate::status::StatusEvent) is
/// written, and a status that hid its holder stops hiding it before the
/// next actor decides. Here rather than in the status plugin because
/// wearing is this plugin's to know; statuses never learn what an item
/// is. A game with items and no statuses has no [`ActiveStatuses`] to look at
/// and the queue it writes stays empty.
pub(crate) fn end_unworn_statuses(
    holders: Query<(Entity, &ActiveStatuses, Option<&Equipped>)>,
    items: Query<(), With<Item>>,
    mut cure: MessageWriter<RemoveStatus>,
) {
    for (who, afflicted, worn) in &holders {
        for status in afflicted.iter() {
            let Some(bits) = status.held_by else { continue };
            let item = Entity::try_from_bits(bits);
            let worn = item.is_some_and(|item| items.contains(item) && worn.is_some_and(|w| w.slot_of(item).is_some()));
            if !worn {
                cure.write(RemoveStatus { target: who, status: status.id });
            }
        }
    }
}

/// On an item: the statuses it holds on whoever wears it, until cured,
/// for as long as it is worn, which `put_on_worn_statuses` puts on and
/// `end_unworn_statuses` takes off. Put on by
/// [`insert_parts`](crate::parts::insert_parts) from
/// [`ItemParts::worn_statuses`](crate::parts::ItemParts::worn_statuses).
#[derive(Component, Debug, Clone, Default, PartialEq, Eq)]
pub struct WornStatuses(pub Vec<StatusId>);

/// On an item: the light it sheds only while it is worn, which
/// `light_worn_things` puts on it as its [`LightSource`] while it is and
/// takes off when it is not. Put on by
/// [`insert_parts`](crate::parts::insert_parts) for a light that is
/// [`LightWhen::Worn`](crate::parts::LightWhen::Worn).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct LitWhenWorn(pub LightSource);

/// On an actor whose [`DarkSight`] [`lend_dark_sight`] set from what it
/// wears with no [`OwnDarkSight`] of its own: what lets taking the last
/// such thing off take the sight away again, while an actor the fold never
/// touched keeps a `DarkSight` a game set by hand.
#[derive(Component, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct LentDarkSight;

/// Each worn thing once, though a two-hander fills two slots.
fn worn_once(equipped: &Equipped) -> Vec<Entity> {
    let mut worn: Vec<Entity> = Vec::new();
    for (_, item) in equipped.0.worn() {
        if !worn.contains(&item) {
            worn.push(item);
        }
    }
    worn
}

/// Puts each worn thing's [`WornStatuses`] statuses on its wearer, held by
/// the thing, [`UNTIL_CURED`](atglyph_rules::UNTIL_CURED), unless a thing it
/// wears that holds them already does.
///
/// Asked for through [`ApplyStatus`](crate::status::ApplyStatus) every pass rather
/// than when the thing goes on, so a thing worn however it came to be, put
/// on, handed over or put back by a save, is read as it stands; what takes
/// the status off again is [`end_unworn_statuses`], the pass the thing is no
/// longer worn. A wearer that holds no statuses at all is lent none.
pub(crate) fn put_on_worn_statuses(
    wearers: Query<(Entity, &Equipped, &ActiveStatuses)>,
    holders: Query<&WornStatuses>,
    mut afflict: MessageWriter<crate::status::ApplyStatus>,
) {
    for (wearer, equipped, afflicted) in &wearers {
        let worn: Vec<(Entity, &WornStatuses)> = worn_once(equipped).into_iter().filter_map(|item| Some((item, holders.get(item).ok()?))).collect();
        let held_by_what_it_wears = |by: u64| worn.iter().any(|(holder, _)| holder.to_bits() == by);
        for (item, held) in &worn {
            for status in &held.0 {
                if !afflicted.iter().any(|s| s.id == *status && s.held_by.is_some_and(held_by_what_it_wears)) {
                    afflict.write(crate::status::ApplyStatus {
                        target: wearer,
                        status: *status,
                        turns: atglyph_rules::UNTIL_CURED,
                        by: None,
                        held_by: Some(*item),
                    });
                }
            }
        }
    }
}

/// An actor [`lend_dark_sight`] keeps: its own sight, what it wears, the
/// sight it reads now, whether a game has suppressed it, and whether the
/// fold lent it what it reads.
type Seer = (Entity, Option<&'static OwnDarkSight>, Option<&'static Equipped>, Option<&'static DarkSight>, Has<DarkSightSuppressed>, Has<LentDarkSight>);
/// Anyone with sight of its own, something worn that might lend some, or
/// sight the fold lent it to take back.
type MaySee = Or<(With<OwnDarkSight>, With<Equipped>, With<LentDarkSight>)>;

/// Keeps every actor's [`DarkSight`] at the best of its [`OwnDarkSight`]
/// and the best [`WornDarkSight`] among what it wears, or none while it is
/// [`DarkSightSuppressed`] or when that comes to nothing.
///
/// Derived every pass from what stands now rather than answered as a thing
/// goes on or comes off, so a thing swapped while the sight was suppressed
/// is read as it stands the pass the suppression ends. An actor with no
/// sight of its own that wears nothing lending any, and was lent none, is
/// never touched, so a game that sets `DarkSight` by hand keeps it.
/// Idempotent: an actor already reading right is left alone, so nothing
/// recasts for it.
///
/// In [`ReactSet::Lend`](crate::plugin::ReactSet::Lend), where a game that
/// suppresses sight in its own reactions orders those before it, so the
/// sight is folded as that pass leaves them.
pub(crate) fn lend_dark_sight(mut commands: Commands, seers: Query<Seer, MaySee>, lending: Query<&WornDarkSight>) {
    for (seer, own, equipped, now, suppressed, lent) in &seers {
        let worn = equipped.and_then(|e| worn_once(e).into_iter().filter_map(|item| lending.get(item).ok()).map(|s| s.0).max());
        if own.is_none() && worn.is_none() && !lent {
            continue;
        }
        let best = atglyph_rules::equip::dark_sight(own.map(|o| o.0), worn, suppressed);
        let mut e = commands.entity(seer);
        if now.map(|d| d.0) != best {
            match best {
                Some(tiles) => drop(e.insert(DarkSight(tiles))),
                None => drop(e.remove::<DarkSight>()),
            }
        }
        // Marked while what it wears is what it sees by, so the sight goes
        // with the thing; an actor with sight of its own needs no mark, its
        // own is always what is left.
        let lends = own.is_none() && worn.is_some();
        if lends != lent {
            if lends {
                e.insert(LentDarkSight);
            } else {
                e.remove::<LentDarkSight>();
            }
        }
    }
}

/// Lights every [`LitWhenWorn`] thing while someone wears it, its light its
/// [`LightSource`] shed from its wearer, and puts it out when nobody does.
///
/// A component put on and taken off rather than a rule in the cast, so the
/// light is recast the way any light lit or put out is, and what lights a
/// carried thing needs no second case. Leaves alone what already reads
/// right.
pub(crate) fn light_worn_things(mut commands: Commands, wearers: Query<&Equipped>, things: Query<(Entity, &LitWhenWorn, Option<&LightSource>)>) {
    let mut worn: Vec<Entity> = Vec::new();
    for equipped in &wearers {
        worn.extend(equipped.0.worn().map(|(_, item)| item));
    }
    for (thing, lit, now) in &things {
        match (worn.contains(&thing), now) {
            (true, Some(now)) if *now == lit.0 => {}
            (true, _) => drop(commands.entity(thing).insert(lit.0)),
            (false, Some(_)) => drop(commands.entity(thing).remove::<LightSource>()),
            (false, None) => {}
        }
    }
}

/// Drops despawned items from every bag and every slot.
pub(crate) fn forget_removed_items(mut removed: RemovedComponents<Item>, mut carriers: Query<(&mut Inventory, Option<&mut Equipped>)>) {
    let gone: Vec<Entity> = removed.read().collect();
    if gone.is_empty() {
        return;
    }
    for (mut bag, worn) in &mut carriers {
        bag.items.retain(|i| !gone.contains(i));
        if let Some(mut worn) = worn {
            for item in &gone {
                worn.unequip(*item);
            }
        }
    }
}

/// Lets whatever a dead actor carried fall where it died.
///
/// Otherwise a monster that picked up a knife takes it out of the world
/// with it, since the dead are despawned and a carried item has no place of
/// its own. The player is left to the game, which may yet revive it.
pub(crate) fn drop_what_the_dead_carried(
    mut commands: Commands,
    mut deaths: MessageReader<DeathEvent>,
    map: Res<WorldMap>,
    mut carriers: Query<(&mut Inventory, Option<&mut Equipped>)>,
    mut events: MessageWriter<ItemEvent>,
) {
    for death in deaths.read() {
        if death.was_player {
            continue;
        }
        let Ok((mut bag, worn)) = carriers.get_mut(death.entity) else { continue };
        if let Some(mut worn) = worn {
            for item in &bag.items {
                worn.unequip(*item);
            }
        }
        let at = Position(death.at);
        for item in bag.items.drain(..) {
            commands.entity(item).insert((at, OnMap(map.current())));
            events.write(ItemEvent::Dropped { actor: death.entity, item, at });
        }
    }
}

/// An item lying about, as a mind weighs it.
type Lying = (Entity, &'static Position, Option<&'static OnMap>, Option<&'static Wearable>, Option<&'static GearScore>);

/// What a mind carries and wears, and what it might see lying about.
#[derive(bevy::ecs::system::SystemParam)]
pub struct Belongings<'w, 's> {
    bags: Query<'w, 's, (Option<&'static Inventory>, Option<&'static Equipped>)>,
    /// How far the thinker throws each thing, by its own reach.
    throws: crate::throwing::Throws<'w, 's>,
    scores: Query<'w, 's, &'static GearScore>,
    /// What a thing with a blow is worth behind another, where a game says.
    besides: Query<'w, 's, &'static BesideScore>,
    /// What a thing is worth beyond while a slot is empty, where a game says.
    while_free: Query<'w, 's, &'static WhileFreeScore>,
    lying: Query<'w, 's, Lying, With<Item>>,
    blows: Query<'w, 's, (), (With<Item>, With<crate::combat::MeleeAttack>)>,
    own: Query<'w, 's, &'static OwnBlowScore>,
    /// Who keeps its own blow beside a worn one, and so gives none up.
    adds: Query<'w, 's, (), With<crate::combat::AddsOwnBlow>>,
    /// What will not come off, which no gain pushes off.
    stuck: Query<'w, 's, (), With<Stuck>>,
    /// What no mind goes for or throws.
    left_alone: Query<'w, 's, (), With<LeftAlone>>,
    /// What a carried thing does when used, how it is pointed and whether
    /// it asks for another thing, and what its use spends.
    uses: Query<'w, 's, &'static Triggers>,
    charges: Query<'w, 's, &'static crate::consumable::Consumable>,
    wearables: Query<'w, 's, (), With<Wearable>>,
    /// Who trades, and so carries a stock that is not its own to spend.
    traders: Query<'w, 's, (), With<crate::trade::Trader>>,
}

impl Belongings<'_, '_> {
    /// What `thinker` carries that it could throw, and does not wear: what
    /// it wields it fights with, so a blade in its hand that would fly is
    /// never thrown, as a DCSS monster throws only its spare missiles.
    ///
    /// Nothing, for a [`Trader`](crate::trade::Trader): what it carries and
    /// does not wear is its stock, for sale, and a keeper that threw its
    /// shelves at a foe would hand them out free on its own floor.
    fn missiles(&self, thinker: Entity) -> Vec<atglyph_rules::Missile<Entity>> {
        let Ok((Some(bag), worn)) = self.bags.get(thinker) else { return Vec::new() };
        if self.traders.contains(thinker) {
            return Vec::new();
        }
        let spare = |item: &&Entity| worn.is_none_or(|w| !w.contains(**item)) && !self.left_alone.contains(**item);
        bag.items
            .iter()
            .filter(spare)
            .filter_map(|item| self.throws.of(thinker, *item).map(|t| atglyph_rules::Missile { item: *item, range: t.range, launched: t.launched.is_some() }))
            .collect()
    }

    /// What `thinker` carries that it could use, by [`may_use`], the rule
    /// the resolver refuses a use by, asked as one that knows what it
    /// carries: a thing the player has not learnt is empty is empty to the
    /// mind that carries it. A thing with no `use` trigger is the game's to
    /// answer and one whose use asks for another thing has nothing to
    /// choose that thing for a mind, so neither is told of. A
    /// [`Trader`](crate::trade::Trader) is told only of what it wears,
    /// since the rest is its stock, for sale and not its own to use.
    fn carried(&self, thinker: Entity) -> Vec<atglyph_rules::UseView<Entity>> {
        let Ok((Some(bag), worn)) = self.bags.get(thinker) else { return Vec::new() };
        let trades = self.traders.contains(thinker);
        let own = |item: &&Entity| !trades || worn.is_some_and(|w| w.contains(**item));
        let usable = |item: Entity| may_use(item, bag, worn, self.charges.get(item).ok(), self.wearables.contains(item), false);
        let told = |item: Entity| {
            let does = self.uses.get(item).ok()?;
            let uses = || does.on(crate::effects::TriggerKinds::USE);
            (Self::choosable(does) && usable(item)).then(|| atglyph_rules::UseView::thing(item, does.targeting(), uses().any(|t| t.effects.mends())))
        };
        bag.items.iter().filter(own).filter_map(|item| told(*item)).collect()
    }

    /// Whether a thing doing `does` has a use a mind may choose: it has a
    /// `use` trigger and that use asks for no other thing.
    fn choosable(does: &Triggers) -> bool {
        does.on(crate::effects::TriggerKinds::USE).next().is_some() && does.asks().is_none()
    }

    /// Whether `item`, lying about, would be a use `thinker` could make
    /// once it carried it: [`Belongings::carried`]'s rule, asked of a thing
    /// not yet in the bag and so not worn. Nothing for what is
    /// [`LeftAlone`], which the caller leaves out, nor for a thing that can
    /// be worn, which is used by wearing it, nor for anything at all to a
    /// [`Trader`](crate::trade::Trader), since what it picks up and does
    /// not wear is stock, which it is never told it may use.
    fn usable_lying(&self, thinker: Entity, item: Entity) -> bool {
        if self.traders.contains(thinker) {
            return false;
        }
        let Ok(does) = self.uses.get(item) else { return false };
        let known_empty = self.charges.get(item).ok().is_some_and(|c| c.is_empty());
        Self::choosable(does) && atglyph_rules::equip::may_use(true, known_empty, self.wearables.contains(item), false)
    }

    /// How much better `thinker` would be for wearing `item` in `shape`
    /// than for what it wears now, every thing worth its [`GearScore`]
    /// as it would be worn, its [`BesideScore`] behind another blow and
    /// its [`WhileFreeScore`] more while that slot is empty, and, for a
    /// thing whose blow it would strike with where it strikes with its own
    /// now, less its [`OwnBlowScore`], unless it is marked
    /// [`AddsOwnBlow`](crate::combat::AddsOwnBlow) and loses no blow by it;
    /// `None` when it wears nothing, or putting it on would push off a
    /// [`Stuck`] thing, which the resolver would refuse.
    fn gain(&self, thinker: Entity, item: Entity, shape: &Wearable) -> Option<i32> {
        let Ok((_, Some(worn))) = self.bags.get(thinker) else { return None };
        let own_blow = if self.adds.contains(thinker) { 0 } else { self.own.get(thinker).map_or(0, |o| o.0) };
        let worth = |thing: Entity| {
            let score = self.scores.get(thing).map_or(0, |s| s.0);
            atglyph_rules::equip::GearWorth {
                score,
                beside: self.besides.get(thing).map_or(score, |b| b.0),
                while_free: self.while_free.get(thing).ok().map(|w| (w.slot, w.more)),
                blow: self.blows.contains(thing),
            }
        };
        atglyph_rules::equip::gain(&worn.0, item, &shape.0, |other| self.stuck.contains(other), worth, own_blow)
    }
}

/// Tells the mind holding the turn what it carries to throw and to use,
/// and what lies in sight worth having.
///
/// Items' contribution to a mind's knowledge, in
/// [`PerceiveSet::Annotate`](crate::plugin::PerceiveSet::Annotate). Only a
/// mind with the wits to pick up or put on is told what lies about; what
/// it stands on it can feel, and anything else it has to see. Only one
/// with the wits to use things is told what it could use. How far its
/// shot reaches is combat's to tell, in
/// `perceive_reach`, since a gun a mind
/// was built with needs no items at all.
pub(crate) fn perceive_belongings(mut thinking: ResMut<Thinking>, sight: Sight, belongings: Belongings) {
    let Some(thinker) = thinking.actor() else { return };
    let missiles = belongings.missiles(thinker);
    let wits = thinking.snapshot().map(|s| s.wits).unwrap_or_default();
    let carried = if wits.has(atglyph_rules::Wits::USES) { belongings.carried(thinker) } else { Vec::new() };
    let mut items = Vec::new();
    let uses = wits.has(atglyph_rules::Wits::PICKS_UP.with(atglyph_rules::Wits::USES));
    if wits.has(atglyph_rules::Wits::PICKS_UP) || wits.has(atglyph_rules::Wits::EQUIPS) {
        for (item, pos, on, wearable, score) in belongings.lying.iter().filter(|(item, ..)| !belongings.left_alone.contains(*item)) {
            let underfoot = pos.0 == thinking.at() && on.map(|m| m.0).unwrap_or(MapId::ZERO) == sight.current_map();
            if !underfoot && !sight.perceives(&thinking, pos.0, on) {
                continue;
            }
            let gain = wearable.filter(|_| score.is_some()).and_then(|shape| belongings.gain(thinker, item, shape));
            let throw_range = belongings.throws.of(thinker, item).map(|t| t.range);
            let usable = uses && belongings.usable_lying(thinker, item);
            items.push(atglyph_rules::ItemView { id: item, pos: pos.0, throw_range, gain, usable });
        }
    }
    if let Some(snapshot) = thinking.snapshot_mut() {
        snapshot.missiles = missiles;
        // After any abilities, whichever annotator runs first.
        snapshot.uses.retain(|u| u.item().is_none());
        snapshot.uses.extend(carried);
        snapshot.items.extend(items);
    }
}

/// Items: on the ground, in a bag, in a slot, the actions that move them
/// between the three and use them, and the fold of what worn items bestow.
///
/// What worn gear lends lands on the [`StatBlock`] every
/// [`Actor`](crate::components::Actor) is given as it is spawned, by
/// [`CorePlugin`](crate::plugin::CorePlugin)'s statuses.
///
/// A worn [`WornTimer`] reports its `pulse` moment on its own clock, and a
/// status a worn thing holds ends when it is no longer worn, in
/// `end_unworn_statuses`. What a use costs the thing used, its
/// [`Consumable`](crate::consumable::Consumable) charges, is part of it
/// too: see [`consumable`](crate::consumable).
pub struct ItemsPlugin;

impl Plugin for ItemsPlugin {
    fn build(&self, app: &mut App) {
        use crate::app::EngineApp;
        use crate::plugin::{CleanupSet, ResolveSet, Turn, TurnSet};
        // What a mind carries is foreseen with or without abilities.
        crate::ability::foresee(app);
        app.init_resource::<ItemRules>()
            .init_resource::<PackWords>()
            .add_message::<ItemEvent>()
            // Read to let the dead drop what they carried. A game without
            // combat has no deaths, and the reader reads nothing.
            .add_message::<DeathEvent>()
            .add_action::<PickUp>()
            .add_action::<DropItem>()
            .add_action::<PickUpItem>()
            .add_action::<Equip>()
            .add_action::<EquipBoth>()
            .add_action::<EquipFromGround>()
            .add_action::<Unequip>()
            .add_action::<UseItem>()
            .add_action::<UseItemAt>()
            .add_action::<UseOn>()
            // What a use reports, for the triggers it sets off. Registered
            // here as well as by the effects plugin, since a game may have
            // items and no effects, and then the queue simply stays empty.
            .add_message::<crate::effects::Fired>()
            .add_message::<crate::effects::FiredOn>()
            .add_systems(Turn, perceive_belongings.in_set(crate::plugin::PerceiveSet::Annotate))
            .add_systems(Turn, resolve_items.in_set(ResolveSet::Act))
            // Before the triggers land, so a pulse lands in the pass that
            // brought it; a game with no effects has nothing to land it.
            // After a use aimed somewhere lands, which may move the clock a
            // pulse counts by, and so after the remnants report too: the
            // moments of one pass reach `land_triggers` in one order.
            .add_systems(Turn, pulse_worn.in_set(ResolveSet::Triggers).after(crate::effects::pulse_actors).before(crate::effects::land_triggers))
            // What ending a held status writes, registered here as well as
            // by the status plugin, since a game may have items and no
            // statuses, and then nobody is afflicted and nothing is written.
            .add_message::<RemoveStatus>()
            // Before the statuses resolve, so a held status ends in the pass
            // its thing came off; see `end_unworn_statuses`.
            // Before the stealth plugin's own cures, so the cures of one
            // pass are written, and their `Cured` lines told, in one order.
            .add_systems(
                Turn,
                end_unworn_statuses.in_set(ResolveSet::Effects).before(crate::status::resolve_afflictions).before(crate::stealth::reveal_attackers),
            )
            // In the pass the slots changed in, so gear counts from the
            // moment it is worn. Before a sleeper wakes, which edits the
            // same stats, so their modifiers stand in one order every run.
            .add_systems(Turn, fold_gear.in_set(crate::plugin::ReactSet::Settle).before(crate::status::wake_on_harm))
            // What else a worn thing lends, as what is worn stands once the
            // pass's slots have settled.
            .add_systems(Turn, (put_on_worn_statuses, lend_dark_sight, light_worn_things).chain().in_set(crate::plugin::ReactSet::Lend))
            .add_systems(Turn, restart_pulses.in_set(TurnSet::React))
            .add_systems(Turn, drop_what_the_dead_carried.in_set(CleanupSet::Remove))
            .add_systems(Turn, forget_removed_items.in_set(CleanupSet::Requeue));
        crate::consumable::build(app);
    }

    fn finish(&self, app: &mut App) {
        app.depends_on::<crate::plugin::CorePlugin>("ItemsPlugin");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::{Actor, Blocks, Player, RevealsMap, Viewshed};
    use crate::state::EngineState;
    use crate::testing::headless_app;
    use crate::turn::Turns;
    use atglyph_rules::Registry;
    use atglyph_rules::SlotDef;

    struct Rig {
        app: App,
        player: Entity,
        start: Point,
        main: atglyph_rules::SlotId,
        off: atglyph_rules::SlotId,
    }

    fn rig() -> Rig {
        let mut app = headless_app();
        app.add_plugins((crate::fov::FovPlugin, ItemsPlugin));
        let start = crate::testing::ground(&mut app);
        let slots = Registry::from_defs(vec![SlotDef::new("main"), SlotDef::new("off")]).unwrap();
        let (main, off) = (slots.expect("main"), slots.expect("off"));
        let player = app
            .world_mut()
            .spawn((Actor, Player, Blocks, Position(start), Viewshed::new(6), RevealsMap, Inventory::default(), Equipped(Equipment::for_slots(&slots))))
            .id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
        assert!(app.world().get::<MyTurn>(player).is_some());
        Rig { app, player, start, main, off }
    }

    fn act<A: Action>(rig: &mut Rig, action: A) -> Vec<ItemEvent> {
        rig.app.world_mut().write_message(Intent { actor: rig.player, action });
        rig.app.update();
        let mut events = rig.app.world_mut().resource_mut::<Messages<ItemEvent>>();
        events.drain().collect()
    }

    #[test]
    fn pick_up_carry_wear_and_drop() {
        let mut r = rig();
        let sword = r.app.world_mut().spawn((Item, Position(r.start), Wearable(EquipShape::in_slot(r.main)))).id();
        let axe = r.app.world_mut().spawn((Item, Position(r.start), Wearable(EquipShape::in_slot(r.main).and_claims(r.off)))).id();
        let events = act(&mut r, PickUp);
        assert_eq!(events.len(), 2);
        assert!(r.app.world().get::<Position>(sword).is_none(), "off the ground");
        assert!(r.app.world().get::<OnMap>(sword).is_none(), "and on no map while carried");
        assert_eq!(r.app.world().get::<Inventory>(r.player).unwrap().items, vec![sword, axe]);
        assert_eq!(r.app.world().resource::<Turns>().now(), 100, "picking up cost a turn");

        assert_eq!(act(&mut r, Equip(sword)), vec![ItemEvent::Equipped { actor: r.player, item: sword }]);
        assert_eq!(
            act(&mut r, Equip(axe)),
            vec![ItemEvent::Unequipped { actor: r.player, item: sword }, ItemEvent::Equipped { actor: r.player, item: axe }],
            "the two-hander pushed the sword out"
        );
        let worn = r.app.world().get::<Equipped>(r.player).unwrap();
        assert_eq!(worn.in_slot(r.off), Some(axe));
        assert!(r.app.world().get::<Inventory>(r.player).unwrap().contains(sword), "still carried");

        let events = act(&mut r, DropItem::all(axe));
        assert_eq!(
            events,
            vec![ItemEvent::Unequipped { actor: r.player, item: axe }, ItemEvent::Dropped { actor: r.player, item: axe, at: Position(r.start) }]
        );
        assert_eq!(r.app.world().get::<Position>(axe).unwrap().0, r.start);
        assert!(!r.app.world().get::<Inventory>(r.player).unwrap().contains(axe));
        assert!(r.app.world().get::<Equipped>(r.player).unwrap().is_free(r.main));
    }

    #[test]
    fn equipping_from_the_ground_is_one_action_and_half_again() {
        let mut r = rig();
        let sword = r.app.world_mut().spawn((Item, Position(r.start), Wearable(EquipShape::in_slot(r.main)))).id();
        r.app.update();
        let events = act(&mut r, EquipFromGround(sword));
        assert_eq!(
            events,
            vec![ItemEvent::PickedUp { actor: r.player, item: sword, merged_into: None, count: 1 }, ItemEvent::Equipped { actor: r.player, item: sword }]
        );
        assert_eq!(r.app.world().get::<Equipped>(r.player).unwrap().in_slot(r.main), Some(sword), "worn");
        assert!(r.app.world().get::<Inventory>(r.player).unwrap().contains(sword), "and carried");
        assert!(r.app.world().get::<Position>(sword).is_none(), "and off the ground");
        assert_eq!(
            r.app.world().resource::<Turns>().now(),
            ItemRules::default().equip_from_ground,
            "for a turn and a half: less than picking up and equipping on two"
        );
    }

    #[test]
    fn equipping_from_the_ground_costs_half_again_a_step_unless_a_game_says_otherwise() {
        assert_eq!(ItemRules::default().equip_from_ground, BASE_ACTION_COST * 3 / 2);
    }

    #[test]
    fn equipping_from_the_ground_costs_what_the_item_rules_say() {
        let mut r = rig();
        r.app.insert_resource(ItemRules { equip_from_ground: 250 });
        let sword = r.app.world_mut().spawn((Item, Position(r.start), Wearable(EquipShape::in_slot(r.main)))).id();
        r.app.update();
        act(&mut r, EquipFromGround(sword));
        assert_eq!(r.app.world().resource::<Turns>().now(), 250);
    }

    #[test]
    fn equipping_from_the_ground_takes_only_what_lies_underfoot() {
        let mut r = rig();
        let beside = r.app.world_mut().spawn((Item, Position(r.start.offset(1, 0)), Wearable(EquipShape::in_slot(r.main)))).id();
        let plain = r.app.world_mut().spawn((Item, Position(r.start))).id();
        r.app.update();
        assert!(act(&mut r, EquipFromGround(beside)).is_empty(), "a step away is not underfoot");
        assert!(act(&mut r, EquipFromGround(plain)).is_empty(), "and what cannot be worn is not put on");
        assert_eq!(r.app.world().resource::<Turns>().now(), 0, "refusals cost nothing");
        assert_eq!(r.app.world().get::<Position>(beside).unwrap().0, r.start.offset(1, 0));
    }

    /// A stack of `count` under key 7, at most 50 to a stack, lying where
    /// the player stands, or carried by them.
    fn pellets(r: &mut Rig, count: u32, carried: bool) -> Entity {
        let e = r.app.world_mut().spawn((Item, Stack { key: 7, count }, StackLimit(50))).id();
        if carried {
            r.app.world_mut().get_mut::<Inventory>(r.player).unwrap().items.push(e);
        } else {
            r.app.world_mut().entity_mut(e).insert(Position(r.start));
        }
        e
    }

    fn counts(r: &Rig) -> Vec<u32> {
        let bag = &r.app.world().get::<Inventory>(r.player).unwrap().items;
        bag.iter().map(|e| r.app.world().get::<Stack>(*e).unwrap().count).collect()
    }

    #[test]
    fn a_pickup_fills_the_carried_stack_to_its_limit_and_keeps_the_rest_apart() {
        let mut r = rig();
        let held = pellets(&mut r, 45, true);
        let more = pellets(&mut r, 10, false);
        let events = act(&mut r, PickUp);
        assert_eq!(counts(&r), vec![50, 5]);
        assert_eq!(r.app.world().get::<Inventory>(r.player).unwrap().items, vec![held, more], "the rest is the arriving stack");
        assert_eq!(events, vec![ItemEvent::PickedUp { actor: r.player, item: more, merged_into: None, count: 10 }], "not wholly merged");
    }

    #[test]
    fn a_pickup_fills_two_part_stacks_in_bag_order() {
        let mut r = rig();
        pellets(&mut r, 48, true);
        pellets(&mut r, 30, true);
        let more = pellets(&mut r, 5, false);
        assert_eq!(
            act(&mut r, PickUp),
            vec![ItemEvent::PickedUp { actor: r.player, item: more, merged_into: Some(r.app.world().get::<Inventory>(r.player).unwrap().items[1]), count: 5 }]
        );
        assert_eq!(counts(&r), vec![50, 33]);
    }

    #[test]
    fn two_piles_picked_up_at_once_never_overfill_a_stack() {
        let mut r = rig();
        pellets(&mut r, 45, true);
        pellets(&mut r, 4, false);
        pellets(&mut r, 4, false);
        act(&mut r, PickUp);
        assert_eq!(counts(&r), vec![50, 3]);
    }

    #[test]
    fn a_stack_with_no_limit_merges_whole_as_before() {
        let mut r = rig();
        let held = r.app.world_mut().spawn((Item, Stack { key: 7, count: 90 })).id();
        r.app.world_mut().get_mut::<Inventory>(r.player).unwrap().items.push(held);
        r.app.world_mut().spawn((Item, Position(r.start), Stack { key: 7, count: 30 }));
        act(&mut r, PickUp);
        assert_eq!(counts(&r), vec![120]);
    }

    fn lying(r: &mut Rig) -> Vec<Entity> {
        let start = r.start;
        let world = r.app.world_mut();
        let mut q = world.query_filtered::<(Entity, &Position), With<Item>>();
        q.iter(world).filter(|(_, p)| p.0 == start).map(|(e, _)| e).collect()
    }

    #[test]
    fn picking_up_part_of_a_stack_leaves_the_rest_on_the_ground() {
        let mut r = rig();
        let pile = pellets(&mut r, 20, false);
        act(&mut r, PickUpItem { item: pile, count: Some(7) });
        assert_eq!(counts(&r), vec![7]);
        assert_eq!(lying(&mut r), vec![pile], "the pile is still there");
        assert_eq!(r.app.world().get::<Stack>(pile).unwrap().count, 13, "holding the rest");
        assert_eq!(r.app.world().resource::<Turns>().now(), 100, "for one turn");
    }

    #[test]
    fn picking_up_part_of_a_stack_merges_it_into_one_carried() {
        let mut r = rig();
        pellets(&mut r, 10, true);
        let pile = pellets(&mut r, 20, false);
        act(&mut r, PickUpItem { item: pile, count: Some(7) });
        assert_eq!(counts(&r), vec![17]);
    }

    #[test]
    fn picking_up_one_thing_of_three_leaves_two() {
        let mut r = rig();
        let things: Vec<Entity> = (0..3).map(|_| r.app.world_mut().spawn((Item, Position(r.start))).id()).collect();
        act(&mut r, PickUpItem { item: things[1], count: None });
        assert_eq!(r.app.world().get::<Inventory>(r.player).unwrap().items, vec![things[1]]);
        assert_eq!(lying(&mut r).len(), 2);
    }

    #[test]
    fn picking_up_what_is_not_underfoot_or_none_of_it_is_refused_for_free() {
        let mut r = rig();
        let beside = r.app.world_mut().spawn((Item, Position(r.start.offset(1, 0)))).id();
        let pile = pellets(&mut r, 20, false);
        r.app.update();
        assert!(act(&mut r, PickUpItem { item: beside, count: None }).is_empty());
        assert!(act(&mut r, PickUpItem { item: pile, count: Some(0) }).is_empty());
        assert_eq!(r.app.world().resource::<Turns>().now(), 0);
    }

    #[test]
    fn dropping_part_of_a_stack_keeps_the_rest_in_the_bag() {
        let mut r = rig();
        let held = pellets(&mut r, 20, true);
        let events = act(&mut r, DropItem { item: held, count: Some(5) });
        assert_eq!(counts(&r), vec![15]);
        let dropped = lying(&mut r);
        assert_eq!(dropped.len(), 1);
        assert_eq!(r.app.world().get::<Stack>(dropped[0]).unwrap().count, 5);
        assert_eq!(events, vec![ItemEvent::Dropped { actor: r.player, item: dropped[0], at: Position(r.start) }]);
    }

    #[test]
    fn stacks_merge_and_impossible_actions_are_refused_for_free() {
        let mut r = rig();
        let coins = r.app.world_mut().spawn((Item, Position(r.start), Stack { key: 7, count: 5 })).id();
        act(&mut r, PickUp);
        let more = r.app.world_mut().spawn((Item, Position(r.start), Stack { key: 7, count: 3 })).id();
        let events = act(&mut r, PickUp);
        assert_eq!(events, vec![ItemEvent::PickedUp { actor: r.player, item: more, merged_into: Some(coins), count: 3 }]);
        assert_eq!(r.app.world().get::<Stack>(coins).unwrap().count, 8);
        assert!(r.app.world().get_entity(more).is_err(), "the merged stack is gone");
        assert_eq!(r.app.world().get::<Inventory>(r.player).unwrap().items, vec![coins]);

        let before = r.app.world().resource::<Turns>().now();
        assert!(act(&mut r, PickUp).is_empty(), "nothing here");
        assert!(act(&mut r, Equip(coins)).is_empty(), "not wearable");
        assert_eq!(r.app.world().resource::<Turns>().now(), before, "refusals cost nothing");
        assert!(r.app.world().get::<MyTurn>(r.player).is_some());

        assert_eq!(act(&mut r, UseItem(coins)), vec![ItemEvent::Used { actor: r.player, item: coins }]);
        assert_eq!(r.app.world().resource::<Turns>().now(), before + 100, "using is the game's, the turn is ours");
    }

    /// A thing that is worn is used by wearing it: in the bag its use is
    /// refused and costs nothing, and once it is on the use goes through.
    #[test]
    fn a_wearable_thing_is_used_only_while_it_is_worn() {
        let mut r = rig();
        let plate = r.app.world_mut().spawn((Item, Position(r.start), Wearable(EquipShape::in_slot(r.main)))).id();
        act(&mut r, PickUp);
        let before = r.app.world().resource::<Turns>().now();
        assert!(act(&mut r, UseItem(plate)).is_empty(), "in the bag, it is not used");
        assert_eq!(r.app.world().resource::<Turns>().now(), before, "and the refusal is free");
        act(&mut r, Equip(plate));
        assert_eq!(act(&mut r, UseItem(plate)), vec![ItemEvent::Used { actor: r.player, item: plate }], "worn, it is");
    }

    #[test]
    fn a_despawned_item_leaves_the_bag_and_the_slots() {
        let mut r = rig();
        let sword = r.app.world_mut().spawn((Item, Position(r.start), Wearable(EquipShape::in_slot(r.main)))).id();
        act(&mut r, PickUp);
        act(&mut r, Equip(sword));
        r.app.world_mut().entity_mut(sword).despawn();
        r.app.update();
        assert!(r.app.world().get::<Inventory>(r.player).unwrap().items.is_empty());
        assert!(r.app.world().get::<Equipped>(r.player).unwrap().is_free(r.main));
    }

    /// What a ring bestows is on the wearer's stats while it is worn and
    /// gone when it is not; a status's modifier on the same stat is left
    /// alone by both; and a wearer spawned already dressed, the way a
    /// restored run spawns one, has its gear folded on the first pass with
    /// nothing written down for it.
    #[test]
    fn what_worn_gear_bestows_is_folded_while_worn_and_a_status_is_left_alone() {
        use atglyph_rules::stats::Op;
        use atglyph_rules::{StatDef, StatusDef};
        let mut app = headless_app();
        app.add_plugins((crate::fov::FovPlugin, crate::combat::CombatPlugin, ItemsPlugin));
        let start = crate::testing::ground(&mut app);
        let sides = crate::testing::two_sides(&mut app);
        let stats = Registry::from_defs(vec![StatDef::new("might", 10)]).unwrap();
        let might = stats.expect("might");
        let statuses = Registry::from_defs(vec![StatusDef::new("weak").modifies(might, Op::Add(-3))]).unwrap();
        let weak = statuses.expect("weak");
        {
            let mut registries = app.world_mut().resource_mut::<crate::registries::Registries>();
            registries.stats = stats.clone();
            registries.statuses = statuses;
        }
        let finger = atglyph_rules::SlotId::from_raw(0);
        let ring = app.world_mut().spawn((Item, Position(start), Wearable(EquipShape::in_slot(finger)), Bestows(vec![(might, Op::Add(5))]))).id();
        let player = app
            .world_mut()
            .spawn((
                Actor,
                Player,
                Blocks,
                Position(start),
                Viewshed::new(6),
                RevealsMap,
                crate::combat::Health::full(30),
                crate::combat::Faction(sides.ours),
                Inventory::default(),
                Equipped(Equipment::with_slot_count(1)),
            ))
            .id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
        let might_of = |app: &App, who: Entity| app.world().get::<StatBlock>(who).map(|s| s.0.value(might, &stats));
        assert_eq!(might_of(&app, player), Some(10), "the plugin gave the player stats, and nothing is on them yet");

        app.world_mut().write_message(Intent::new(player, PickUp));
        app.update();
        app.world_mut().write_message(Intent::new(player, Equip(ring)));
        app.update();
        assert_eq!(might_of(&app, player), Some(15), "the ring's five, folded the pass it went on");
        app.world_mut().write_message(crate::status::ApplyStatus { target: player, status: weak, turns: 9, by: None, held_by: None });
        app.update();
        assert_eq!(might_of(&app, player), Some(12), "and the status's three off");

        app.world_mut().write_message(Intent::new(player, Unequip(ring)));
        app.update();
        assert_eq!(might_of(&app, player), Some(7), "the ring's went with the ring, the status's stayed");
        let sources: Vec<ModifierSource> = app.world().get::<StatBlock>(player).unwrap().0.modifiers().iter().map(|m| m.source).collect();
        assert_eq!(sources, vec![ModifierSource::Status { status: weak, instance: 0 }]);

        // Dressed as it is spawned: what a save restores.
        let band = app.world_mut().spawn((Item, Bestows(vec![(might, Op::Add(2))]))).id();
        let mut worn = Equipment::with_slot_count(1);
        worn.equip(band, &EquipShape::in_slot(finger)).unwrap();
        let restored = app
            .world_mut()
            .spawn((
                Actor,
                Blocks,
                Position(start.offset(2, 0)),
                crate::combat::Health::full(10),
                crate::combat::Faction(sides.theirs),
                Inventory { items: vec![band] },
                Equipped(worn),
            ))
            .id();
        app.update();
        assert_eq!(might_of(&app, restored), Some(12), "folded on the first pass, from the slots alone");
    }

    /// A stuck thing stays on: taking it off and dropping it are each
    /// refused for nothing and said, and once the game frees it, it comes
    /// off as anything does.
    #[test]
    fn a_stuck_thing_is_neither_taken_off_nor_dropped_and_says_why() {
        let mut r = rig();
        let ring = r.app.world_mut().spawn((Item, Position(r.start), Wearable(EquipShape::in_slot(r.main)), Stuck)).id();
        act(&mut r, PickUp);
        act(&mut r, Equip(ring));
        let before = r.app.world().resource::<Turns>().now();
        let held = vec![ItemEvent::WouldNotComeOff { actor: r.player, item: ring }];
        assert_eq!(act(&mut r, Unequip(ring)), held, "taking it off is refused, and says why");
        assert_eq!(act(&mut r, DropItem::all(ring)), held, "and so is dropping it");
        assert_eq!(r.app.world().get::<Equipped>(r.player).unwrap().in_slot(r.main), Some(ring), "still worn");
        assert!(r.app.world().get::<Inventory>(r.player).unwrap().contains(ring), "and carried");
        assert_eq!(r.app.world().resource::<Turns>().now(), before, "for nothing");
        r.app.world_mut().entity_mut(ring).remove::<Stuck>();
        assert_eq!(act(&mut r, Unequip(ring)), vec![ItemEvent::Unequipped { actor: r.player, item: ring }], "freed, it comes off");
    }

    /// A bow in both hands, a sword for the main hand and a shield for the
    /// off hand, all carried, the bow worn.
    fn bow_sword_shield(r: &mut Rig) -> (Entity, Entity, Entity) {
        let bow = r.app.world_mut().spawn((Item, Position(r.start), Wearable(EquipShape::in_slot(r.main).and_claims(r.off)))).id();
        let sword = r.app.world_mut().spawn((Item, Position(r.start), Wearable(EquipShape::in_slot(r.main)))).id();
        let shield = r.app.world_mut().spawn((Item, Position(r.start), Wearable(EquipShape::in_slot(r.off)))).id();
        act(r, PickUp);
        act(r, Equip(bow));
        (bow, sword, shield)
    }

    #[test]
    fn equip_both_puts_a_sword_and_a_shield_on_for_one_equip() {
        let mut r = rig();
        let (bow, sword, shield) = bow_sword_shield(&mut r);
        let before = r.app.world().resource::<Turns>().now();
        let events = act(&mut r, EquipBoth(sword, shield));
        let spent = r.app.world().resource::<Turns>().now() - before;
        assert_eq!(
            events,
            vec![
                ItemEvent::Unequipped { actor: r.player, item: bow },
                ItemEvent::Equipped { actor: r.player, item: sword },
                ItemEvent::Equipped { actor: r.player, item: shield },
            ]
        );
        let worn = r.app.world().get::<Equipped>(r.player).unwrap();
        assert_eq!((worn.in_slot(r.main), worn.in_slot(r.off)), (Some(sword), Some(shield)));
        // The same one equip costs when asked of the bow alone.
        let before = r.app.world().resource::<Turns>().now();
        act(&mut r, Equip(bow));
        assert_eq!(spent, r.app.world().resource::<Turns>().now() - before, "one equip's cost");
    }

    #[test]
    fn equip_both_refuses_two_things_for_one_hand() {
        let mut r = rig();
        let (bow, sword, _) = bow_sword_shield(&mut r);
        let other = r.app.world_mut().spawn((Item, Position(r.start), Wearable(EquipShape::in_slot(r.main)))).id();
        act(&mut r, PickUp);
        assert!(act(&mut r, EquipBoth(sword, other)).is_empty());
        let worn = r.app.world().get::<Equipped>(r.player).unwrap();
        assert_eq!((worn.in_slot(r.main), worn.in_slot(r.off)), (Some(bow), Some(bow)), "the bow stays on");
    }

    #[test]
    fn equip_both_refuses_whole_when_one_is_stuck_out() {
        let mut r = rig();
        let (_, sword, shield) = bow_sword_shield(&mut r);
        let ring = r.app.world_mut().spawn((Item, Position(r.start), Wearable(EquipShape::in_slot(r.off)), Stuck)).id();
        act(&mut r, PickUp);
        act(&mut r, Unequip(ring));
        act(&mut r, Equip(ring));
        // The bow came off for the ring, which will not come off for a shield.
        let events = act(&mut r, EquipBoth(sword, shield));
        assert_eq!(events, vec![ItemEvent::WouldNotComeOff { actor: r.player, item: ring }]);
        let worn = r.app.world().get::<Equipped>(r.player).unwrap();
        assert_eq!((worn.in_slot(r.main), worn.in_slot(r.off)), (None, Some(ring)), "the sword was not put on");
    }

    /// Waits one turn for the rig's player, so a pass runs.
    fn wait(r: &mut Rig) {
        act(r, crate::turn::Wait);
    }

    fn sight(r: &Rig, who: Entity) -> Option<i32> {
        r.app.world().get::<DarkSight>(who).map(|d| d.0)
    }

    /// A thing in the rig's player's bag, worn in the main hand, with `extra`.
    fn carried(r: &mut Rig, extra: impl Bundle) -> Entity {
        let main = r.main;
        let thing = r.app.world_mut().spawn((Item, Wearable(EquipShape::in_slot(main)), extra)).id();
        r.app.world_mut().get_mut::<Inventory>(r.player).unwrap().items.push(thing);
        thing
    }

    /// A wearer sees in the dark by the best of its own sight and what it
    /// wears, by nothing while a game suppresses it, and by its own again
    /// once the thing comes off.
    #[test]
    fn a_wearer_sees_in_the_dark_by_the_best_of_its_own_and_what_it_wears_and_by_nothing_while_suppressed() {
        let mut r = rig();
        r.app.world_mut().entity_mut(r.player).insert((OwnDarkSight(2), DarkSight(2)));
        let goggles = carried(&mut r, WornDarkSight(5));
        wait(&mut r);
        assert_eq!(sight(&r, r.player), Some(2), "carried, its own");
        act(&mut r, Equip(goggles));
        assert_eq!(sight(&r, r.player), Some(5), "worn, the goggles' in the pass they go on");
        r.app.world_mut().entity_mut(r.player).insert(DarkSightSuppressed);
        wait(&mut r);
        assert_eq!(sight(&r, r.player), None, "suppressed, none at all");
        r.app.world_mut().entity_mut(r.player).remove::<DarkSightSuppressed>();
        wait(&mut r);
        assert_eq!(sight(&r, r.player), Some(5), "and the goggles' again");
        act(&mut r, Unequip(goggles));
        assert_eq!(sight(&r, r.player), Some(2), "taken off, its own");
    }

    /// A wearer with no sight of its own loses what it wore with the thing,
    /// and an actor the fold never lent anything keeps a sight set by hand.
    #[test]
    fn sight_lent_by_a_worn_thing_goes_with_it_and_a_sight_set_by_hand_is_left_alone() {
        let mut r = rig();
        let rat = r.app.world_mut().spawn((Actor, Blocks, Position(r.start.offset(3, 0)), DarkSight(9))).id();
        let goggles = carried(&mut r, WornDarkSight(5));
        act(&mut r, Equip(goggles));
        assert_eq!(sight(&r, r.player), Some(5));
        act(&mut r, Unequip(goggles));
        assert_eq!(sight(&r, r.player), None, "nothing of its own to fall back on");
        wait(&mut r);
        assert_eq!(sight(&r, rat), Some(9), "set by hand and never lent, it is kept");
    }

    /// A worn thing holds its statuses on its wearer, until cured, for as
    /// long as it is worn, and the pass it comes off they end.
    #[test]
    fn a_worn_thing_holds_its_statuses_on_its_wearer_until_it_comes_off() {
        let mut r = rig();
        let statuses = Registry::from_defs(vec![atglyph_rules::StatusDef::new("warded")]).unwrap();
        let warded = statuses.expect("warded");
        r.app.insert_resource(crate::registries::Registries { statuses, ..Default::default() });
        let charm = carried(&mut r, WornStatuses(vec![warded]));
        let held = |r: &Rig| r.app.world().get::<ActiveStatuses>(r.player).unwrap().iter().find(|s| s.id == warded).map(|s| (s.turns, s.held_by));
        wait(&mut r);
        assert_eq!(held(&r), None, "carried, it holds nothing");
        act(&mut r, Equip(charm));
        wait(&mut r);
        assert_eq!(held(&r), Some((atglyph_rules::UNTIL_CURED, Some(charm.to_bits()))), "worn, held by the charm until cured");
        wait(&mut r);
        assert_eq!(r.app.world().get::<ActiveStatuses>(r.player).unwrap().iter().filter(|s| s.id == warded).count(), 1, "and asked for once");
        act(&mut r, Unequip(charm));
        wait(&mut r);
        assert_eq!(held(&r), None, "taken off, it ended");
    }

    /// A light lit only while worn is dark in the bag, lit on the wearer,
    /// and dark again once taken off.
    #[test]
    fn a_light_lit_while_worn_shines_only_while_it_is_worn() {
        let mut r = rig();
        let glow = crate::lighting::LightSource::new(200, 4, atglyph_grid::Rgb::WHITE);
        let lamp = carried(&mut r, LitWhenWorn(glow));
        wait(&mut r);
        assert_eq!(r.app.world().get::<LightSource>(lamp), None, "dark in the bag");
        act(&mut r, Equip(lamp));
        assert_eq!(r.app.world().get::<LightSource>(lamp), Some(&glow), "lit, worn");
        act(&mut r, Unequip(lamp));
        assert_eq!(r.app.world().get::<LightSource>(lamp), None, "dark again");
    }

    /// A rig whose player may not wear `heavy` or `medium` things, with
    /// those tags and one nobody banned, `light`, registered.
    fn barred_rig() -> (Rig, atglyph_rules::TagId, atglyph_rules::TagId, atglyph_rules::TagId) {
        let mut r = rig();
        let tags =
            Registry::from_defs(vec![atglyph_rules::TagDef::new("medium"), atglyph_rules::TagDef::new("heavy"), atglyph_rules::TagDef::new("light")]).unwrap();
        let (medium, heavy, light) = (tags.expect("medium"), tags.expect("heavy"), tags.expect("light"));
        let bans = WearBans(vec![
            WearBan { tag: heavy, says: "The {item} chafes. You will not fight in it.".into() },
            WearBan { tag: medium, says: "The {item} chafes. You will not fight in it.".into() },
        ]);
        r.app.world_mut().entity_mut(r.player).insert(bans);
        (r, medium, heavy, light)
    }

    /// Everything the refused refuses to touch, read as the test sees it.
    fn refusals(r: &mut Rig) -> usize {
        r.app.world_mut().resource_mut::<Messages<crate::turn::ActionRefused>>().drain().count()
    }

    #[test]
    fn a_banned_tag_refuses_the_wear_and_spends_no_turn() {
        let (mut r, medium, heavy, _) = barred_rig();
        let plate = r.app.world_mut().spawn((Item, Position(r.start), Wearable(EquipShape::in_slot(r.main)), Tagged(vec![heavy]))).id();
        let shield = r.app.world_mut().spawn((Item, Position(r.start), Wearable(EquipShape::in_slot(r.off)))).id();
        let mail = r.app.world_mut().spawn((Item, Position(r.start), Wearable(EquipShape::in_slot(r.main)), Tagged(vec![medium]))).id();
        act(&mut r, PickUp);
        refusals(&mut r);
        let before = r.app.world().resource::<Turns>().now();
        let player = r.player;
        let barred = move |item, tag| vec![ItemEvent::WouldNotWear { actor: player, item, tag }];

        assert_eq!(act(&mut r, Equip(plate)), barred(plate, heavy), "refused, and says which tag");
        assert_eq!(refusals(&mut r), 1, "the player is told no");
        assert_eq!(act(&mut r, Equip(mail)), barred(mail, medium), "the other ban too");
        refusals(&mut r);
        // Either way round, the shield with it stays off: all or nothing.
        assert_eq!(act(&mut r, EquipBoth(shield, plate)), barred(plate, heavy));
        assert_eq!(act(&mut r, EquipBoth(plate, shield)), barred(plate, heavy));
        assert_eq!(refusals(&mut r), 2);
        let worn = r.app.world().get::<Equipped>(r.player).unwrap();
        assert!(worn.is_free(r.main) && worn.is_free(r.off), "nothing went on");
        assert_eq!(r.app.world().resource::<Turns>().now(), before, "and no turn passed");
        assert!(r.app.world().get::<MyTurn>(r.player).is_some(), "the turn is still the player's");

        // From the ground the thing is not even picked up.
        let lying = r.app.world_mut().spawn((Item, Position(r.start), Wearable(EquipShape::in_slot(r.main)), Tagged(vec![heavy]))).id();
        r.app.update();
        assert_eq!(act(&mut r, EquipFromGround(lying)), barred(lying, heavy));
        assert_eq!(refusals(&mut r), 1);
        assert!(r.app.world().get::<Position>(lying).is_some(), "still on the ground");
        assert!(!r.app.world().get::<Inventory>(r.player).unwrap().contains(lying), "and not in the pack");
        assert_eq!(r.app.world().resource::<Turns>().now(), before, "no turn");
    }

    #[test]
    fn the_first_ban_in_the_order_given_whose_tag_the_item_carries_is_the_one_found() {
        let tags = Registry::from_defs(vec![atglyph_rules::TagDef::new("a"), atglyph_rules::TagDef::new("b"), atglyph_rules::TagDef::new("c")]).unwrap();
        let (a, b, c) = (tags.expect("a"), tags.expect("b"), tags.expect("c"));
        let bans = WearBans(vec![WearBan { tag: b, says: "b".into() }, WearBan { tag: a, says: "a".into() }]);
        assert_eq!(banned(&bans, &[a, b]).map(|ban| ban.says.as_str()), Some("b"), "the ban order, not the item's");
        assert_eq!(banned(&bans, &[c, a]).map(|ban| ban.says.as_str()), Some("a"));
        assert!(banned(&bans, &[c]).is_none() && banned(&bans, &[]).is_none());
    }

    #[test]
    fn an_item_without_a_banned_tag_is_worn_as_before() {
        let (mut r, _, _, light) = barred_rig();
        let sword = r.app.world_mut().spawn((Item, Position(r.start), Wearable(EquipShape::in_slot(r.main)))).id();
        let shield = r.app.world_mut().spawn((Item, Position(r.start), Wearable(EquipShape::in_slot(r.off)), Tagged(vec![light]))).id();
        act(&mut r, PickUp);
        let before = r.app.world().resource::<Turns>().now();
        assert_eq!(act(&mut r, Equip(sword)), vec![ItemEvent::Equipped { actor: r.player, item: sword }]);
        assert_eq!(act(&mut r, Equip(shield)), vec![ItemEvent::Equipped { actor: r.player, item: shield }], "a tag nobody banned is nothing");
        assert_eq!(r.app.world().resource::<Turns>().now() - before, 200, "a turn each");
        let worn = r.app.world().get::<Equipped>(r.player).unwrap();
        assert_eq!((worn.in_slot(r.main), worn.in_slot(r.off)), (Some(sword), Some(shield)));
    }
}

/// A thing used at somewhere: the resolver's refusals and where the use
/// lands, through the engine's own intents.
#[cfg(test)]
mod aimed {
    use super::*;
    use crate::app::EngineApp;
    use crate::combat::{CombatPlugin, Faction, Health};
    use crate::components::{Actor, Blocks, Player, RevealsMap, Viewshed};
    use crate::consumable::{Consumable, WhenEmpty};
    use crate::cue::{Anchor, Cue, CueWait, Cued, LookOf};
    use crate::effects::{EffectBonus, EffectKinds, TriggerKinds, Triggers};
    use crate::registries::Registries;
    use crate::state::EngineState;
    use crate::testing::TwoSides;
    use crate::testing::headless_app;

    /// A rod that throws a bolt of four reaching six, at a foe.
    const BOLT: &str = r#"[(on: "use", targeting: (mode: Bolt(range: 6)), effects: [(kind: "Harm", args: (kind: "kinetic", roll: "4"))])]"#;

    /// A player holding the first turn, with combat, the engine's effects
    /// and charges, and two sides at war.
    struct Rig {
        app: App,
        player: Entity,
        start: Point,
        sides: TwoSides,
    }

    impl Rig {
        fn new() -> Self {
            let mut app = headless_app();
            app.add_plugins((crate::fov::FovPlugin, CombatPlugin, ItemsPlugin, crate::effects::EffectsPlugin));
            app.add_engine_effects();
            let start = crate::testing::ground(&mut app);
            let sides = crate::testing::two_sides(&mut app);
            let player = app
                .world_mut()
                .spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), RevealsMap, Health::full(30), Faction(sides.ours), Inventory::default()))
                .id();
            app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
            app.update();
            app.update();
            assert!(app.world().get::<MyTurn>(player).is_some(), "the player holds the turn a use needs");
            Self { app, player, start, sides }
        }

        /// A thing in the player's bag doing `triggers`, with three charges
        /// kept when spent.
        fn carry(&mut self, triggers: &str) -> Entity {
            let built = {
                let world = self.app.world();
                let names = world.resource::<Registries>().names();
                let specs: Vec<atglyph_rules::TriggerSpec> = names.load_list(triggers).expect("the triggers parse");
                Triggers::build(&specs, &[], world.resource::<TriggerKinds>(), world.resource::<EffectKinds>(), &names).expect("the triggers build")
            };
            let thing = self.app.world_mut().spawn((Item, Name::new("rod"), built, Consumable::new(3, WhenEmpty::Kept))).id();
            self.app.world_mut().get_mut::<Inventory>(self.player).expect("a bag").items.push(thing);
            thing
        }

        /// Someone standing `dx, dy` off the player, on `side`.
        fn stand(&mut self, dx: i32, dy: i32, side: atglyph_rules::FactionId) -> Entity {
            let at = self.start.offset(dx, dy);
            let e = self.app.world_mut().spawn((Actor, Blocks, Position(at), Health::full(20), Faction(side))).id();
            self.app.update();
            e
        }

        fn foe(&mut self, dx: i32, dy: i32) -> Entity {
            let theirs = self.sides.theirs;
            self.stand(dx, dy, theirs)
        }

        /// Writes `action` for the player and runs the frame that resolves
        /// it, returning what the items resolver reported.
        fn act<A: Action>(&mut self, action: A) -> Vec<ItemEvent> {
            let player = self.player;
            self.app.world_mut().write_message(Intent::new(player, action));
            self.app.update();
            self.app.world_mut().resource_mut::<Messages<ItemEvent>>().drain().collect()
        }

        fn hp(&self, who: Entity) -> i32 {
            self.app.world().get::<Health>(who).expect("health").current
        }

        fn charges(&self, thing: Entity) -> u16 {
            self.app.world().get::<Consumable>(thing).expect("charges").left
        }

        fn now(&self) -> u32 {
            self.app.world().resource::<Turns>().now()
        }

        fn cues(&mut self) -> Vec<Cue> {
            self.app.world_mut().resource_mut::<Messages<Cued>>().drain().map(|c| c.cue).collect()
        }
    }

    /// The whole of it: the use is pointed at a foe three cells off, lands
    /// its bolt there and not on whoever used it, spends a charge and the
    /// turn, and is reported as a use like any other.
    #[test]
    fn an_aimed_use_lands_on_the_footprint_where_it_was_pointed_and_not_on_its_user() {
        let mut rig = Rig::new();
        let rod = rig.carry(BOLT);
        let foe = rig.foe(3, 0);
        let at = rig.start.offset(3, 0);
        let events = rig.act(UseItemAt { item: rod, at });
        assert_eq!(events, vec![ItemEvent::Used { actor: rig.player, item: rod }], "a use like any other");
        assert_eq!(rig.hp(foe), 16, "the bolt landed where it was pointed");
        assert_eq!(rig.hp(rig.player), 30, "and not on its user");
        assert_eq!(rig.charges(rod), 2, "for one charge");
        assert_eq!(rig.now(), 100, "and the turn");
    }

    /// Who a use's footprint catches is the ability rule: a burst on the
    /// ground takes no sides, and a bolt aimed at foes passes an ally by.
    #[test]
    fn the_aim_of_a_use_decides_who_its_footprint_catches_as_an_abilitys_does() {
        let mut rig = Rig::new();
        let burst = rig.carry(
            r#"[(on: "use", targeting: (mode: Ball(range: 6, radius: 1), aim: Ground), effects: [(kind: "Harm", args: (kind: "kinetic", roll: "3"))])]"#,
        );
        let bolt = rig.carry(BOLT);
        let foe = rig.foe(4, 0);
        let ours = rig.sides.ours;
        let ally = rig.stand(4, 1, ours);
        rig.act(UseItemAt { item: burst, at: rig.start.offset(4, 0) });
        assert_eq!((rig.hp(foe), rig.hp(ally)), (17, 17), "the ground takes no sides");
        rig.act(UseItemAt { item: bolt, at: rig.start.offset(4, 1) });
        assert_eq!(rig.hp(ally), 17, "a bolt aimed at foes passes an ally by");
        assert_eq!(rig.charges(bolt), 2, "though it was used");
    }

    /// What a thing's level adds to what it lands, it adds to a use aimed
    /// somewhere as to one that lands on its user.
    #[test]
    fn an_aimed_use_lands_with_its_things_effect_bonus() {
        let mut rig = Rig::new();
        let rod = rig.carry(BOLT);
        rig.app.world_mut().entity_mut(rod).insert(EffectBonus { turns: 0, amount: 2 });
        let foe = rig.foe(3, 0);
        rig.act(UseItemAt { item: rod, at: rig.start.offset(3, 0) });
        assert_eq!(rig.hp(foe), 14, "four and the bonus's two");
    }

    /// An aim its own targeting refuses is refused before anything is
    /// spent: a bolt pointed at its user's feet has nowhere to fly, and one
    /// pointed past its reach would land somewhere nobody chose.
    #[test]
    fn an_aim_the_use_would_refuse_costs_the_player_nothing() {
        let mut rig = Rig::new();
        let rod = rig.carry(BOLT);
        let far = rig.foe(8, 0);
        assert!(rig.act(UseItemAt { item: rod, at: rig.start }).is_empty(), "nowhere to fly");
        assert!(rig.act(UseItemAt { item: rod, at: rig.start.offset(8, 0) }).is_empty(), "out of reach");
        assert_eq!(rig.hp(far), 20);
        assert_eq!((rig.charges(rod), rig.now()), (3, 0), "nothing spent, no time passed");
        assert!(rig.app.world().get::<MyTurn>(rig.player).is_some(), "and the turn is still the player's");
    }

    /// A thing is used the way its use is written: one aimed somewhere is
    /// not used without a cell, and one that lands on its user is not
    /// pointed anywhere, each refused for nothing; and the second, used as
    /// it always was, lands on its user where they stand.
    #[test]
    fn a_use_is_refused_unless_it_is_made_the_way_the_thing_is_used() {
        let mut rig = Rig::new();
        let rod = rig.carry(BOLT);
        let draught = rig.carry(r#"[(on: "use", effects: [(kind: "Mend", args: (roll: "5"))])]"#);
        rig.app.world_mut().get_mut::<Health>(rig.player).expect("health").current = 20;
        let foe = rig.foe(1, 0);
        assert!(rig.act(UseItem(rod)).is_empty(), "an aimed thing used with no cell");
        assert!(rig.act(UseItemAt { item: draught, at: rig.start.offset(1, 0) }).is_empty(), "a draught pointed at a foe");
        assert_eq!((rig.charges(rod), rig.charges(draught), rig.now()), (3, 3, 0), "both refused for nothing");
        assert_eq!(rig.act(UseItem(draught)), vec![ItemEvent::Used { actor: rig.player, item: draught }]);
        assert_eq!((rig.hp(rig.player), rig.hp(foe)), (25, 20), "an unaimed use lands on its user, as it always did");
    }

    /// With something watching, a use aimed somewhere is in the air until
    /// its flight, in the trigger's own look, has been seen: the charge and
    /// the turn are spent on the use, nothing is hurt and nobody is dealt a
    /// turn until the hold lets go, and then it lands, bursts in the same
    /// look, and is waited on again before the turn comes round.
    #[test]
    fn watched_an_aimed_use_flies_in_its_triggers_look_and_lands_once_the_flight_is_seen() {
        let mut rig = Rig::new();
        let rod = rig.carry(
            r#"[(on: "use", targeting: (mode: Bolt(range: 6)), look: (glyph: '*', color: (r: 255, g: 80, b: 0)), effects: [(kind: "Harm", args: (kind: "kinetic", roll: "4"))])]"#,
        );
        let look = atglyph_rules::ability::ParticleLook { glyph: '*', color: atglyph_grid::Rgb::new(255, 80, 0) };
        let foe = rig.foe(3, 0);
        let at = rig.start.offset(3, 0);
        rig.cues();
        rig.app.world_mut().resource_mut::<CueWait>().watch();

        rig.act(UseItemAt { item: rod, at });
        assert_eq!(rig.hp(foe), 20, "in the air");
        let flight = Cue::Flight { from: Anchor::on(rig.player, rig.start), to: Anchor::on(foe, at), look: LookOf::Given(look) };
        assert_eq!(rig.cues(), vec![flight], "the flight, in the trigger's look, and nothing else yet");
        let cue_wait = *rig.app.world().resource::<CueWait>();
        assert!(cue_wait.is_waiting() && cue_wait.in_flight(), "held for the flight, with one in the air");
        assert_eq!(rig.charges(rod), 2, "spent on the use");
        rig.app.update();
        assert_eq!(rig.hp(foe), 20, "still, while held");

        rig.app.world_mut().resource_mut::<CueWait>().release();
        rig.app.update();
        assert_eq!(rig.hp(foe), 16, "seen to fly, it lands");
        let burst = rig.cues();
        let [Cue::Burst { from, look: shown, .. }] = burst.as_slice() else { panic!("and bursts where it did: {burst:?}") };
        assert_eq!((*from, *shown), (Some(Anchor::on(foe, at)), LookOf::Given(look)), "on whoever it landed on, in the same look");
        let cue_wait = *rig.app.world().resource::<CueWait>();
        assert!(cue_wait.is_waiting() && !cue_wait.in_flight(), "held again for the burst, nothing in the air");
        assert!(rig.app.world().get::<MyTurn>(rig.player).is_none(), "no turn dealt while the burst is seen");

        rig.app.world_mut().resource_mut::<CueWait>().release();
        rig.app.update();
        assert!(rig.app.world().get::<MyTurn>(rig.player).is_some(), "then the turn comes round");
    }

    /// Watched, a use a reflecting body turns back is seen to fly to that
    /// body and back to its user, as a reflected ability is, since both are
    /// seen by the one landing; one that is not turned back flies once.
    /// One rig for each outcome.
    #[test]
    fn watched_an_aimed_use_turned_back_is_seen_to_fly_to_the_body_and_back() {
        use crate::ability::Reflects;
        for (reflects, turned) in [(Reflects::ALWAYS, true), (Reflects::NEVER, false)] {
            let mut rig = Rig::new();
            let rod = rig.carry(
                r#"[(on: "use", targeting: (mode: Bolt(range: 6)), look: (glyph: '*', color: (r: 255, g: 80, b: 0)), effects: [(kind: "Harm", args: (kind: "kinetic", roll: "4"))])]"#,
            );
            let look = LookOf::Given(atglyph_rules::ability::ParticleLook { glyph: '*', color: atglyph_grid::Rgb::new(255, 80, 0) });
            let at = rig.start.offset(3, 0);
            let foe = rig.foe(3, 0);
            rig.app.world_mut().entity_mut(foe).insert(reflects);
            rig.cues();
            rig.app.world_mut().resource_mut::<CueWait>().watch();

            rig.act(UseItemAt { item: rod, at });
            let (user, body) = (Anchor::on(rig.player, rig.start), Anchor::on(foe, at));
            let out = Cue::Flight { from: user, to: body, look };
            let written = !rig.app.world_mut().resource_mut::<Messages<crate::ability::Reflected>>().drain().collect::<Vec<_>>().is_empty();
            assert_eq!(written, turned, "{reflects:?}: a Reflected written exactly when it is turned back");
            if turned {
                assert_eq!(rig.cues(), vec![out, Cue::Flight { from: body, to: user, look }], "out to the body, and back");
            } else {
                assert_eq!(rig.cues(), vec![out], "once, to the body it lands on");
            }
        }
    }

    /// Watched, a use aimed somewhere in a named look cues the look's
    /// flight phase as it is made, in place of a flight, and waits in the
    /// air until it has played; it then lands, cueing the impact phase in
    /// place of a burst, as an ability in a named look does.
    #[test]
    fn an_aimed_use_with_a_named_look_cues_both_phases() {
        let mut rig = Rig::new();
        let looks = atglyph_rules::look::load(
            r#"[(name: "zap", parts: [
                Path(pace: 10, glyphs: ['-'], colors: [(r: 255, g: 255, b: 255)], life: 40),
                Flash(start: (at: Arrived), on: Stop, glyph: '*', ms: 60),
            ])]"#,
            &atglyph_rules::Names::new(),
        )
        .expect("the look loads");
        let zap = looks.expect("zap");
        rig.app.world_mut().resource_mut::<Registries>().looks = looks;
        let rod = rig.carry(r#"[(on: "use", targeting: (mode: Bolt(range: 6)), look: "zap", effects: [(kind: "Harm", args: (kind: "kinetic", roll: "4"))])]"#);
        let foe = rig.foe(3, 0);
        let at = rig.start.offset(3, 0);
        rig.cues();
        rig.app.world_mut().resource_mut::<CueWait>().watch();

        rig.act(UseItemAt { item: rod, at });
        let (player, start) = (rig.player, rig.start);
        let seen = |phase| Cue::Look {
            look: zap,
            phase,
            user: Anchor::on(player, start),
            origin: start,
            path: vec![start.offset(1, 0), start.offset(2, 0), at],
            stop: Some(at),
            struck: vec![Anchor::on(foe, at)],
            cells: vec![at],
        };
        assert_eq!(rig.cues(), vec![seen(atglyph_rules::LookPhase::Flight)], "the flight phase, and no flight");
        let cue_wait = *rig.app.world().resource::<CueWait>();
        assert!(cue_wait.is_waiting() && cue_wait.in_flight(), "held for it, with one in the air");
        assert_eq!(rig.hp(foe), 20, "in the air");

        rig.app.world_mut().resource_mut::<CueWait>().release();
        rig.app.update();
        assert_eq!(rig.hp(foe), 16, "played, it lands");
        assert_eq!(rig.cues(), vec![seen(atglyph_rules::LookPhase::Impact)], "the impact phase as it lands, and no burst");
    }

    /// A trigger with no look shows nothing, aimed or not, so a use with no
    /// look is not waited on and lands as it is made.
    #[test]
    fn an_aimed_use_with_no_look_is_not_waited_on() {
        let mut rig = Rig::new();
        let rod = rig.carry(BOLT);
        let foe = rig.foe(3, 0);
        rig.app.world_mut().resource_mut::<CueWait>().watch();
        rig.act(UseItemAt { item: rod, at: rig.start.offset(3, 0) });
        assert_eq!(rig.hp(foe), 16, "landed as it was made");
        assert!(!rig.app.world().resource::<CueWait>().in_flight(), "with nothing in the air");
    }

    /// A burst on the ground reaching six, landing three on all round it.
    const LOB: &str =
        r#"[(on: "use", targeting: (mode: Ball(range: 6, radius: 1), aim: Ground), effects: [(kind: "Harm", args: (kind: "kinetic", roll: "3"))])]"#;

    /// A thing not yet known pointed past its reach is not refused, which
    /// would tell its reach: it is used and spent, and lands where its own
    /// flight stops, at its reach along the line it was pointed down.
    #[test]
    fn an_unknown_thing_pointed_past_its_reach_is_used_and_lands_at_its_reach() {
        let mut rig = Rig::new();
        let lob = rig.carry(LOB);
        rig.app.world_mut().entity_mut(lob).insert(Unknown);
        let (near, pointed) = (rig.foe(7, 0), rig.foe(9, 0));
        let events = rig.act(UseItemAt { item: lob, at: rig.start.offset(9, 0) });
        assert_eq!(events, vec![ItemEvent::Used { actor: rig.player, item: lob }], "used, not refused");
        assert_eq!((rig.hp(near), rig.hp(pointed)), (17, 20), "burst at its reach of six, beside the near one, short of the one pointed at");
        assert_eq!((rig.charges(lob), rig.now()), (2, 100), "for a charge and the turn");
    }

    /// A thing not yet known whose use wants a foe, pointed at a friend or
    /// at bare ground, is used and spent and lands on nobody, as its aim
    /// says, rather than being refused for what its aim would tell.
    #[test]
    fn an_unknown_foe_only_thing_pointed_at_a_friend_or_bare_ground_lands_on_nobody_spent() {
        let mut rig = Rig::new();
        let rod = rig.carry(BOLT);
        rig.app.world_mut().entity_mut(rod).insert(Unknown);
        let ours = rig.sides.ours;
        let friend = rig.stand(3, 0, ours);
        assert_eq!(rig.act(UseItemAt { item: rod, at: rig.start.offset(3, 0) }), vec![ItemEvent::Used { actor: rig.player, item: rod }]);
        assert_eq!((rig.hp(friend), rig.charges(rod)), (20, 2), "at a friend: nobody hurt, a charge spent");
        let before = rig.now();
        assert_eq!(rig.act(UseItemAt { item: rod, at: rig.start.offset(0, 4) }), vec![ItemEvent::Used { actor: rig.player, item: rod }]);
        assert_eq!((rig.charges(rod), rig.now() - before), (1, 100), "at bare ground: a charge and the turn");
    }

    /// An empty thing its user knows is refused for nothing, but one not
    /// yet known is used, since a refusal would say it was empty: the use
    /// spends the turn, lands nothing, and is reported as any use is.
    #[test]
    fn an_empty_unknown_thing_is_used_for_a_turn_and_lands_nothing() {
        let mut rig = Rig::new();
        let (known, unknown) = (rig.carry(BOLT), rig.carry(BOLT));
        for rod in [known, unknown] {
            rig.app.world_mut().entity_mut(rod).insert(Consumable { left: 0, ..Consumable::new(3, WhenEmpty::Kept) });
        }
        rig.app.world_mut().entity_mut(unknown).insert(Unknown);
        let foe = rig.foe(3, 0);
        let at = rig.start.offset(3, 0);
        assert!(rig.act(UseItemAt { item: known, at }).is_empty(), "a known empty rod is refused");
        assert_eq!(rig.now(), 0, "for nothing");
        assert_eq!(rig.act(UseItemAt { item: unknown, at }), vec![ItemEvent::Used { actor: rig.player, item: unknown }], "an unknown one is used");
        assert_eq!((rig.hp(foe), rig.charges(unknown), rig.now()), (20, 0, 100), "landing nothing, still empty, for the turn");
    }

    /// A bolt reaching twelve, which wants its cell seen.
    const LONG: &str = r#"[(on: "use", targeting: (mode: Bolt(range: 12)), effects: [(kind: "Harm", args: (kind: "kinetic", roll: "4"))])]"#;

    /// Pointed at a cell out of its user's sight, which its targeting wants
    /// seen, a known thing is refused for nothing and one not yet known is
    /// used, stopping at the farthest cell on the line it could have been
    /// pointed at: its user sees eight cells, so a bolt reaching twelve
    /// pointed eleven off comes down at eight, short of a foe at ten.
    #[test]
    fn an_unknown_thing_pointed_out_of_sight_stops_at_the_farthest_cell_it_may_go() {
        let mut rig = Rig::new();
        let (known, unknown) = (rig.carry(LONG), rig.carry(LONG));
        rig.app.world_mut().entity_mut(unknown).insert(Unknown);
        let beyond = rig.foe(10, 0);
        let at = rig.start.offset(11, 0);
        assert!(rig.act(UseItemAt { item: known, at }).is_empty(), "out of sight, a known bolt is refused");
        assert_eq!(rig.now(), 0, "for nothing");
        assert_eq!(rig.act(UseItemAt { item: unknown, at }), vec![ItemEvent::Used { actor: rig.player, item: unknown }], "an unknown one is used");
        assert_eq!((rig.hp(beyond), rig.charges(unknown)), (20, 2), "and comes down short of what its user cannot see");
    }

    /// `ReflectRng` is derived by whichever of `AbilitiesPlugin` or
    /// `EffectsPlugin` adds the stream first; this rig carries neither
    /// `AbilitiesPlugin` nor a game that adds it, only items and
    /// `EffectsPlugin`, so a body that always reflects must still turn an
    /// aimed use back on its user, rather than never, which is what an
    /// unset stream would silently do.
    #[test]
    fn an_aimed_use_reflects_off_a_reflecting_body_with_no_abilities_plugin_in_the_app() {
        let mut rig = Rig::new();
        let rod = rig.carry(BOLT);
        let foe = rig.foe(3, 0);
        rig.app.world_mut().entity_mut(foe).insert(crate::ability::Reflects::ALWAYS);
        let at = rig.start.offset(3, 0);
        rig.act(UseItemAt { item: rod, at });
        assert!(rig.hp(rig.player) < 30, "the user is hurt by its own use turned back");
        assert_eq!(rig.hp(foe), 20, "and the reflecting body is not");
    }
}

/// A thing used on another of its user's things: the resolver's refusals
/// and what the landing is made on, through the engine's own intents.
#[cfg(test)]
mod chosen {
    use super::*;
    use crate::app::EngineApp;
    use crate::components::{Actor, Blocks, Player, RevealsMap};
    use crate::consumable::{Consumable, WhenEmpty};
    use crate::effects::{Effect, EffectKinds, EffectWorld, FromArgs, Landing, TriggerKinds};
    use crate::registries::Registries;
    use crate::state::EngineState;
    use crate::testing::headless_app;

    /// What a game's own effect leaves on the thing a use was made on.
    #[derive(Component)]
    struct Polished;

    /// A game's own effect, as one that raises a thing's level is: it reads
    /// what the use was made on off the landing.
    struct Polish;

    impl Effect for Polish {
        fn apply(&self, landing: &Landing, world: &mut EffectWorld<'_, '_>) {
            if let Some(on) = landing.on {
                world.commands.entity(on).insert(Polished);
            }
        }
    }

    impl FromArgs for Polish {
        const KIND: &'static str = "Polish";
        fn from_args(_: &atglyph_rules::ability::RawValue, _: &atglyph_rules::Names<'_>) -> Result<Self, String> {
            Ok(Self)
        }
    }

    /// A polish whose use asks for a thing counted as kit.
    const POLISH: &str = r#"[(on: "use", asks: (prompt: "Polish which?", tag: "kit"), effects: [(kind: "Polish")])]"#;

    /// A player holding the first turn, with the engine's effects, the
    /// game's polish among them, charges, and one tag, `kit`.
    struct Rig {
        app: App,
        player: Entity,
        start: Point,
    }

    impl Rig {
        fn new() -> Self {
            let mut app = headless_app();
            app.add_plugins((crate::fov::FovPlugin, ItemsPlugin, crate::effects::EffectsPlugin));
            app.add_engine_effects();
            app.add_effect::<Polish>().init_resource::<Registries>().insert_resource(crate::seed::Seed(crate::testing::TEST_SEED));
            app.world_mut().resource_mut::<Registries>().tags = atglyph_rules::Registry::from_defs(vec![atglyph_rules::TagDef::new("kit")]).unwrap();
            let start = crate::testing::ground(&mut app);
            let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), RevealsMap, Inventory::default())).id();
            app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
            app.update();
            app.update();
            assert!(app.world().get::<MyTurn>(player).is_some(), "the player holds the turn a use needs");
            Self { app, player, start }
        }

        /// A thing in the player's bag doing `triggers`, with three charges
        /// kept when spent.
        fn carry(&mut self, triggers: &str) -> Entity {
            let built = {
                let world = self.app.world();
                let names = world.resource::<Registries>().names();
                let specs: Vec<atglyph_rules::TriggerSpec> = names.load_list(triggers).expect("the triggers parse");
                Triggers::build(&specs, &[], world.resource::<TriggerKinds>(), world.resource::<EffectKinds>(), &names).expect("the triggers build")
            };
            let thing = self.app.world_mut().spawn((Item, built, Consumable::new(3, WhenEmpty::Kept))).id();
            self.app.world_mut().get_mut::<Inventory>(self.player).expect("a bag").items.push(thing);
            thing
        }

        /// A plain thing in the bag, counted as kit or not.
        fn thing(&mut self, kit: bool) -> Entity {
            let tags = if kit { vec![self.app.world().resource::<Registries>().tags.expect("kit")] } else { Vec::new() };
            let thing = self.app.world_mut().spawn((Item, Tagged(tags))).id();
            self.app.world_mut().get_mut::<Inventory>(self.player).expect("a bag").items.push(thing);
            thing
        }

        fn act<A: Action>(&mut self, action: A) -> Vec<ItemEvent> {
            let player = self.player;
            self.app.world_mut().write_message(Intent::new(player, action));
            self.app.update();
            self.app.world_mut().resource_mut::<Messages<ItemEvent>>().drain().collect()
        }

        fn charges(&self, thing: Entity) -> u16 {
            self.app.world().get::<Consumable>(thing).expect("charges").left
        }

        fn now(&self) -> u32 {
            self.app.world().resource::<Turns>().now()
        }

        fn polished(&self, thing: Entity) -> bool {
            self.app.world().get::<Polished>(thing).is_some()
        }
    }

    /// The whole of it: a polish used on a coat lands with the coat as what
    /// it was made on, for the game's effect to find, and spends a charge
    /// and the turn like any other use.
    #[test]
    fn a_use_made_on_a_thing_lands_on_that_thing_for_a_charge_and_the_turn() {
        let mut rig = Rig::new();
        let polish = rig.carry(POLISH);
        let coat = rig.thing(true);
        assert_eq!(rig.act(UseOn { item: polish, on: coat }), vec![ItemEvent::Used { actor: rig.player, item: polish }], "a use like any other");
        assert!(rig.polished(coat), "the game's own effect found the coat on the landing");
        assert_eq!((rig.charges(polish), rig.now()), (2, 100), "for a charge and the turn");
    }

    /// A choice the use would not take is refused before anything is
    /// spent: a thing without the tag it asks for, the thing used itself,
    /// a thing lying on the ground; nor is a thing that asks used on
    /// nothing, or one that asks for nothing used on a thing.
    #[test]
    fn a_use_made_on_what_it_does_not_ask_for_is_refused_for_nothing() {
        let mut rig = Rig::new();
        let polish = rig.carry(POLISH);
        let draught = rig.carry(r#"[(on: "use", effects: [(kind: "Polish")])]"#);
        let coat = rig.thing(true);
        let stone = rig.thing(false);
        let kit = rig.app.world().resource::<Registries>().tags.expect("kit");
        let lying = rig.app.world_mut().spawn((Item, Tagged(vec![kit]), Position(rig.start))).id();
        assert!(rig.act(UseOn { item: polish, on: stone }).is_empty(), "not kit");
        assert!(rig.act(UseOn { item: polish, on: polish }).is_empty(), "not itself");
        assert!(rig.act(UseOn { item: polish, on: lying }).is_empty(), "not carried");
        assert!(rig.act(UseItem(polish)).is_empty(), "not on nothing");
        assert!(rig.act(UseOn { item: draught, on: coat }).is_empty(), "nor a use that asks for nothing on a thing");
        assert_eq!((rig.charges(polish), rig.charges(draught), rig.now()), (3, 3, 0), "nothing spent, no time passed");
        assert!(!rig.polished(coat) && !rig.polished(stone) && !rig.polished(lying));
        assert!(rig.app.world().get::<MyTurn>(rig.player).is_some(), "and the turn is still the player's");
    }

    /// A thing not yet known is used as what it is: its real trigger lands.
    #[test]
    fn a_thing_not_yet_known_still_does_what_it_does() {
        let mut rig = Rig::new();
        let polish = rig.carry(POLISH);
        rig.app.world_mut().entity_mut(polish).insert(Unknown);
        let coat = rig.thing(true);
        rig.act(UseOn { item: polish, on: coat });
        assert!(rig.polished(coat));
    }
}
