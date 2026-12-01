//! Throwing: a carried item flies at a cell, strikes whoever it meets
//! first, and comes to rest.
//!
//! Its own plugin, because a throw is both an item and a blow: the item
//! leaves a bag the way a dropped one does, and whoever it strikes is hurt
//! down the same damage pipeline a sword's blow goes down. So neither
//! [`ItemsPlugin`](crate::items::ItemsPlugin) nor
//! [`CombatPlugin`](crate::combat::CombatPlugin) has to know the other
//! exists.
//!
//! [`flight`] is the one answer to where a throw goes. The resolver throws
//! with it and the targeting cursor previews with it, so the cells a player
//! is shown are the cells the item will fly through. A throw flies past
//! whoever its thrower [`spares`](crate::combat::CombatRules::spares).

use crate::app::EngineApp;
use atglyph_core::turn::BASE_ACTION_COST;
use atglyph_core::{DiceRoll, Point};
use atglyph_grid::{Footprint, TargetMode};
use atglyph_rules::Hit;
use atglyph_rules::arms::Scale;
use atglyph_rules::damage::DamageKindId;
use bevy::prelude::*;

use crate::combat::{CombatRng, DamageEvent, Dead, Health};
use crate::components::{MyTurn, Position};
use crate::cue::{AddAirborne, Airborne, Anchor, Cue, CueWait, Cued, LookOf};
use crate::effects::{Fired, FiredStruck, TriggerKinds};
use crate::items::{Equipped, Inventory, Item, ItemEvent, Stack, Tagged};
use crate::places::{MapId, OnMap};
use crate::turn::{Action, Intent, Occupancy, Resolution};
use crate::world::WorldMap;
use atglyph_rules::{Equipment, StatId, TagId};

/// An item made to be thrown: how far it goes, and what it does to whoever
/// it strikes.
///
/// Items without one cannot be thrown. A flask that should only shatter
/// where it lands has no strike, and the game answers
/// [`ItemEvent::Thrown`] to spill whatever was in it; it is never rolled
/// to hit nor met by a shield, unless its landing acts on whoever it struck
/// ([`Trigger::struck`](crate::effects::Trigger::struck)), when it is
/// aimed as a throw that strikes is and lands no damage of its own. How far one actually
/// flies from a given thrower is [`Throws::of`]'s to say, since a thing
/// with no range of its own goes as far as its thrower reaches.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Throwable {
    /// The furthest cell it reaches whoever throws it, or `None` to fly as
    /// far as its thrower's reach, [`CombatRules::reach`](crate::combat::CombatRules::reach).
    pub range: Option<i32>,
    /// The kind of damage and the roll it deals whoever it strikes, if any.
    pub strike: Option<(DamageKindId, DiceRoll)>,
    /// The furthest cell with no range penalty, for a hit model that reads
    /// one. `None` is a third of how far it flies.
    pub effective: Option<i32>,
    /// The share of its target's armor roll it ignores, in percent.
    pub penetration: u32,
    /// The stat its throw grows with, as [`MeleeAttack::scales_with`](crate::combat::MeleeAttack::scales_with).
    pub scales_with: Option<StatId>,
}

impl Throwable {
    /// Reaching `range`, or its thrower's reach for `None`, and striking
    /// with `strike`, its effective range a third of how far it flies. A
    /// constructor rather than a literal, so a field only some games want
    /// is added without touching every call site.
    pub const fn new(range: Option<i32>, strike: Option<(DamageKindId, DiceRoll)>) -> Self {
        Self { range, strike, effective: None, penetration: 0, scales_with: None }
    }

    /// The throw `part` describes: the authored throw made a component.
    pub fn from_part(part: &atglyph_rules::parts::ThrowDef) -> Self {
        Self { effective: part.effective, ..Self::new(part.range, part.strike.map(|(roll, kind)| (kind.id(), roll))) }
    }

    /// No range penalty out to `cells`.
    pub const fn effective_to(mut self, cells: i32) -> Self {
        self.effective = Some(cells);
        self
    }

    /// It ignores `percent` percent of its target's armor roll.
    pub const fn piercing(mut self, percent: u32) -> Self {
        self.penetration = percent;
        self
    }

    /// Its throw grows by the percent its thrower has of `stat`.
    pub const fn scaled_by(mut self, stat: StatId) -> Self {
        self.scales_with = Some(stat);
        self
    }
}

/// What a worn thing launches, the things tagged `ammo`, and the shot it
/// makes of them: out to `range`, with no range penalty to `effective`,
/// striking with `strike`.
///
/// The shot is the launcher's alone. What a thing launched would do thrown
/// by hand, its own range, effective range and strike, and how far its
/// thrower reaches, play no part, so an arrow from a bow flies and hurts
/// as the bow says and not as the arrow thrown would. On a wearable thing,
/// and only worn does it launch anything, so a launcher in the pack is a
/// thing carried. A thrown thing it launches flies, strikes and lands as
/// any throw does, and can be picked up where it comes down.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Launcher {
    /// What it launches.
    pub ammo: TagId,
    /// The furthest cell its shot reaches with no range penalty.
    pub effective: i32,
    /// The furthest cell its shot reaches.
    pub range: i32,
    /// The kind of damage and the roll its shot deals whoever it strikes.
    pub strike: (DamageKindId, DiceRoll),
    /// The share of its target's armor roll its shot ignores, in percent.
    pub penetration: u32,
    /// The stat its shot grows with, as [`MeleeAttack::scales_with`](crate::combat::MeleeAttack::scales_with).
    pub scales_with: Option<StatId>,
}

impl Launcher {
    /// Its shot grows by the percent its shooter has of `stat`.
    pub const fn scaled_by(mut self, stat: StatId) -> Self {
        self.scales_with = Some(stat);
        self
    }

    /// Its shot ignores `percent` percent of its target's armor roll.
    pub const fn piercing(mut self, percent: u32) -> Self {
        self.penetration = percent;
        self
    }

    /// The launcher `part` describes: the authored launcher made a component.
    pub fn from_part(part: &atglyph_rules::parts::LaunchDef) -> Self {
        Self { ammo: part.ammo.id(), effective: part.effective, range: part.range, strike: (part.kind.id(), part.damage), penetration: 0, scales_with: None }
    }
}

/// A thing was launched rather than thrown by hand: written beside its
/// [`ItemEvent::Thrown`], so whatever tells of throws can tell a shot.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Launched {
    /// Who launched it.
    pub actor: Entity,
    /// What was launched, as it lies where it came down.
    pub item: Entity,
    /// What launched it.
    pub launcher: Entity,
}

/// A throw as it flies from one thrower: how far, how far before its aim
/// falls off, what it strikes with, and what launches it.
///
/// What every reader of a throw reads rather than the item's
/// [`Throwable`], so the aim, the throw itself, the odds and every mind
/// weighing a missile agree on it: [`Throws::of`] makes one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThrowAs {
    /// The furthest cell it reaches.
    pub range: i32,
    /// The furthest cell with no range penalty.
    pub effective: i32,
    /// The kind of damage and the roll it deals whoever it strikes, if any.
    pub strike: Option<(DamageKindId, DiceRoll)>,
    /// Whether it is an attack on whoever it meets: rolled to hit and met
    /// by a shield. A throw with a strike is, and so is one whose landing
    /// acts on whoever it struck, since what either does depends on
    /// striking; any other, a flask that only breaks where it lands, is
    /// never rolled and cannot miss.
    pub aimed: bool,
    /// The worn [`Launcher`] that launches it, when one does, whose shot
    /// the range, effective range and strike are.
    pub launched: Option<Entity>,
    /// The share of its target's armor roll it ignores, in percent: the
    /// launcher's for a shot, its own for a throw by hand.
    pub penetration: u32,
    /// The stat it grows with: the launcher's for a shot, its own for a
    /// throw by hand.
    pub scales_with: Option<StatId>,
    /// What it adds to the throw's accuracy: the launcher's
    /// [`Accuracy`](crate::combat::Accuracy) for a shot, its own for a
    /// throw by hand. Nought from [`resolve`], which reads no item's;
    /// [`ThrowRules::by`] fills it in.
    pub accuracy: i32,
    /// What its whole strike and its accuracy are scaled by for the level
    /// of what it is made with, as [`Loadout::attack_scale`](crate::combat::Loadout::attack_scale)
    /// reads one: the launcher's for a shot, its own for a throw by hand,
    /// and [`Scale::WHOLE`] for a thing that does not compound. Whole from
    /// [`resolve`], which reads no item's; [`ThrowRules::by`] fills it in.
    pub scale: Scale,
}

/// How `own` flies from a thrower who reaches `reach`, launched by
/// `launcher` when one is worn for it, if it can be thrown.
///
/// Launched, it flies and strikes as the launcher's shot, and its own
/// range, effective range and strike and the reach are not read. Thrown by
/// hand, its own range, or the reach for a thing with none; its effective
/// range its own, or a third of how far it flies; and its own strike,
/// aimed when it has one. Only what `own` says is read, so a landing that
/// makes a strikeless throw aimed is [`Throws::of`]'s to add.
/// `None` for a thing with no range thrown by hand by someone with no
/// reach, which nobody can throw.
pub fn resolve(own: &Throwable, reach: Option<i32>, launcher: Option<(Entity, &Launcher)>) -> Option<ThrowAs> {
    if let Some((e, l)) = launcher {
        return Some(ThrowAs {
            range: l.range,
            effective: l.effective,
            strike: Some(l.strike),
            aimed: true,
            launched: Some(e),
            penetration: l.penetration,
            scales_with: l.scales_with,
            accuracy: 0,
            scale: Scale::WHOLE,
        });
    }
    let range = own.range.or(reach)?;
    Some(ThrowAs {
        range,
        effective: own.effective.unwrap_or(range / 3),
        strike: own.strike,
        aimed: own.strike.is_some(),
        launched: None,
        penetration: own.penetration,
        scales_with: own.scales_with,
        accuracy: 0,
        scale: Scale::WHOLE,
    })
}

/// How a thrower throws a thing, given what it wears: the rules
/// [`Throws`] answers by, for a system that already holds what is worn,
/// as the throw resolver does.
#[derive(bevy::ecs::system::SystemParam)]
pub struct ThrowRules<'w, 's> {
    combat: Option<Res<'w, crate::combat::CombatRules>>,
    registries: Option<Res<'w, crate::registries::Registries>>,
    stats: Query<'w, 's, &'static crate::status::StatBlock>,
    missiles: Query<'w, 's, &'static Throwable>,
    /// What a thing does where it comes down, which makes a throw with no
    /// strike aimed when it acts on whoever it struck.
    landings: Query<'w, 's, &'static crate::effects::Triggers>,
    launchers: Query<'w, 's, &'static Launcher>,
    tagged: Query<'w, 's, &'static Tagged>,
    accuracies: Query<'w, 's, &'static crate::combat::Accuracy>,
    levels: Query<'w, 's, &'static crate::parts::ItemLevel>,
    compounds: Query<'w, 's, &'static crate::combat::Compounds>,
    requires: Query<'w, 's, &'static crate::combat::Requires>,
    meets: Query<'w, 's, (), With<crate::combat::MeetsRequirements>>,
}

impl ThrowRules<'_, '_> {
    /// The percent a hit by `thrower` is scaled by for `stat`, as
    /// [`attack_scale_pct`](crate::combat::attack_scale_pct) reads it.
    fn scale_pct(&self, thrower: Entity, stat: Option<StatId>) -> i32 {
        crate::combat::attack_scale_pct(self.stats.get(thrower).ok().map(|s| &s.0), self.registries.as_deref(), stat)
    }

    /// The attack stat `thrower` adds to the roll of a throw: the value
    /// of the stat the game names for a throw, as
    /// [`attack_bonus`](crate::combat::attack_bonus) reads it.
    fn attack_bonus(&self, thrower: Entity) -> i32 {
        crate::combat::attack_bonus(
            self.combat.as_deref(),
            self.stats.get(thrower).ok().map(|s| &s.0),
            self.registries.as_deref(),
            atglyph_rules::accuracy::Delivery::Thrown,
        )
    }

    /// What an attack `thrower` makes with `item` is scaled by, by the rule
    /// [`Loadout::attack_scale`](crate::combat::Loadout::attack_scale)
    /// reads, which needs what is worn and so is not to be had here.
    fn scale(&self, thrower: Entity, item: Entity) -> Scale {
        let Ok(rate) = self.compounds.get(item) else { return Scale::WHOLE };
        let level = self.levels.get(item).map_or(0, |l| l.0);
        let wielder = crate::combat::Wielder { stats: self.stats.get(thrower).ok().map(|s| &s.0), meets: self.meets.contains(thrower) };
        let quarters = crate::combat::quarters_at(level, self.requires.get(item).ok(), wielder, self.combat.as_deref(), self.registries.as_deref());
        Scale::compounding(rate.0, quarters)
    }

    /// Whether the game rolls a throw to hit before its target's shield is asked.
    fn dodge_first(&self) -> bool {
        self.combat.as_deref().is_some_and(|c| c.dodge_first)
    }

    /// How far `thrower` throws a thing with no range of its own, or `None`
    /// when the game gives throws no reach.
    pub fn reach(&self, thrower: Entity) -> Option<i32> {
        let rule = self.combat.as_ref()?.reach?;
        let stat = rule.stat.and_then(|stat| Some(self.stats.get(thrower).ok()?.value(stat, &self.registries.as_ref()?.stats)));
        Some(rule.base + stat.unwrap_or(0))
    }

    /// How `item` flies when `thrower`, wearing `worn`, throws it: launched
    /// by the first worn launcher, in slot order, for one of its tags, and
    /// aimed when it strikes or its landing acts on whoever it struck.
    pub fn by(&self, thrower: Entity, item: Entity, worn: Option<&Equipment<Entity>>) -> Option<ThrowAs> {
        let tags = self.tagged.get(item).map(|t| t.0.as_slice()).unwrap_or_default();
        let launcher = worn.and_then(|w| w.worn().find_map(|(_, e)| self.launchers.get(e).ok().filter(|l| tags.contains(&l.ammo)).map(|l| (e, l))));
        let thrown = resolve(self.missiles.get(item).ok()?, self.reach(thrower), launcher)?;
        let lands_on_struck = self.landings.get(item).is_ok_and(crate::effects::Triggers::lands_on_struck);
        // What it is made with: the launcher for a shot, itself by hand.
        let with = thrown.launched.unwrap_or(item);
        let accuracy = self.accuracies.get(with).map_or(0, |a| a.0);
        Some(ThrowAs { aimed: thrown.aimed || lands_on_struck, accuracy, scale: self.scale(thrower, with), ..thrown })
    }
}

/// The one answer to how far and how hard a thrower throws a thing.
///
/// A parameter rather than a function of the item, because the answer
/// depends on who throws: its reach, by [`CombatRules::reach`](crate::combat::CombatRules::reach),
/// is a base plus one of its stats, and a [`Launcher`] it wears shoots
/// what it launches as far and as hard as the launcher says.
#[derive(bevy::ecs::system::SystemParam)]
pub struct Throws<'w, 's> {
    rules: ThrowRules<'w, 's>,
    worn: Query<'w, 's, &'static Equipped>,
}

impl Throws<'_, '_> {
    /// How far `thrower` throws a thing with no range of its own, or `None`
    /// when the game gives throws no reach.
    pub fn reach(&self, thrower: Entity) -> Option<i32> {
        self.rules.reach(thrower)
    }

    /// How `item` flies when `thrower` throws it, or `None` when it cannot
    /// throw it: the item is not [`Throwable`], or has no range and the
    /// game gives throws no reach.
    pub fn of(&self, thrower: Entity, item: Entity) -> Option<ThrowAs> {
        self.rules.by(thrower, item, self.worn.get(thrower).ok().map(|w| &w.0))
    }

    /// The shot `thrower` has ready from what it wears: the first of
    /// `carried`, in order, that a worn [`Launcher`] launches, and how it
    /// flies. `None` with no launcher worn, or nothing carried for one.
    ///
    /// What a look forecasts a launcher's wearer shooting, as a fight
    /// would: the launcher's range and strike, whichever of its ammunition
    /// is loosed.
    pub fn launched(&self, thrower: Entity, carried: &[Entity]) -> Option<(Entity, ThrowAs)> {
        carried.iter().find_map(|&item| self.of(thrower, item).filter(|t| t.launched.is_some()).map(|t| (item, t)))
    }
}

/// Throw a carried item at a cell.
///
/// At a cell rather than at an actor, for the reason an ability is: a throw
/// goes where it is aimed whether or not anyone is standing there. One from
/// a stack is thrown and the rest stay in the bag; a worn item is taken off
/// first. Refused when the item is not carried, cannot be thrown, or is
/// aimed at the thrower's own feet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Throw {
    /// What is thrown.
    pub item: Entity,
    /// Where it is aimed.
    pub at: Point,
}
impl Action for Throw {}

/// Where a throw goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Flight {
    /// The cells it flies through, the one it comes to rest in last.
    pub path: Vec<Point>,
    /// Whoever it meets first, if it meets anyone.
    pub struck: Option<Entity>,
    /// Where it comes to rest: at the feet of whoever it struck, short of a
    /// wall it hit, or at the end of its flight.
    pub rests: Point,
}

/// Where an item thrown from `from` at `at`, reaching `range`, goes: the
/// flight a bolt takes, as [`shot`](crate::combat::shot) answers it, so a
/// thrown thing and a spell agree about what is in the way and where they
/// come to rest.
///
/// It flies by whoever `past` lets it, the thrower's spared as
/// [`Bystanders::spares`](crate::ability::Bystanders::spares) answers, and
/// strikes nobody `past` names: aimed at one, it comes down at their feet.
pub fn flight(map: &WorldMap, occupancy: &Occupancy, from: Point, at: Point, range: i32, past: impl Fn(Entity) -> bool) -> Flight {
    let Footprint { path, reached, landing, .. } = crate::combat::projectile(map, occupancy, TargetMode::Bolt { range }, from, at, &past);
    let struck = reached.and_then(|end| occupancy.at(end).iter().copied().find(|who| !past(*who)));
    Flight { path, struck, rests: landing.unwrap_or(from) }
}

/// What a throw reads and moves.
#[derive(bevy::ecs::system::SystemParam)]
pub struct Launch<'w, 's> {
    map: Res<'w, WorldMap>,
    occupancy: Res<'w, Occupancy>,
    rng: ResMut<'w, CombatRng>,
    throwers: Query<'w, 's, (&'static Position, &'static mut Inventory), With<MyTurn>>,
    /// What everyone wears: the thrower's, which a thing thrown comes off,
    /// and whoever it lands on, whose shield may turn it aside.
    equipped: Query<'w, 's, &'static mut Equipped>,
    missiles: Query<'w, 's, (&'static Throwable, Option<&'static mut Stack>), With<Item>>,
    alive: Query<'w, 's, (), (With<Health>, Without<Dead>)>,
    cues: MessageWriter<'w, Cued>,
    cue_wait: ResMut<'w, CueWait>,
    airborne: ResMut<'w, Airborne<ThrowLanding>>,
    /// The odds of striking whoever the flight meets.
    marks: crate::accuracy::Marksmanship<'w, 's>,
    /// How far and how hard the thrower throws it, given what it wears.
    throws: ThrowRules<'w, 's>,
    /// Everyone's side, for whom the thrower spares, by the rules
    /// [`ThrowRules`] holds. Not a `Bystanders`, which writes what a
    /// reflection writes and would tie the throw to every resolver that
    /// lands a use.
    sides: Query<'w, 's, &'static crate::combat::Faction>,
    /// What slows a throw: the thrower's own and its worn attack speeds,
    /// and whether the paces are split, when the turn loop's attack pace
    /// counts them in place of the throw.
    paces: (Query<'w, 's, &'static crate::combat::AttackSpeed>, Option<Res<'w, crate::turn::TurnRules>>),
    /// Whether a shield turns it aside where it lands. Not a
    /// [`Guarding`](crate::shields::Guarding), whose read of what is worn
    /// would stand beside `equipped`, which takes the thing thrown off.
    guard: crate::shields::Guard<'w, 's>,
}

/// A throw that has left the hand and not yet come down: what it will do
/// when it does.
#[derive(Debug, Clone)]
pub(crate) struct ThrowLanding {
    actor: Entity,
    item: Entity,
    rests: Point,
    struck: Option<Entity>,
    strike: Option<(DamageKindId, DiceRoll)>,
    /// Whether it is an attack on whoever it meets, as [`ThrowAs::aimed`].
    aimed: bool,
    /// What launched it, when something did: its shot is `strike`.
    launched: Option<Entity>,
    /// The odds against whoever it struck, read as it left the hand and
    /// rolled as it lands, where the damage is rolled.
    odds: Option<atglyph_rules::Odds>,
    /// The percent of its target's armor roll it ignores.
    penetration: u32,
    /// The percent its hit is scaled by, read as it left the hand, `None`
    /// for a throw that scales with no stat.
    scale_pct: Option<i32>,
    /// What its strike's roll is scaled by for the level of what it is
    /// made with, as [`ThrowAs::scale`].
    scale: Scale,
}

impl crate::cue::Lands for ThrowLanding {}

/// Resolves [`Throw`] for the actor holding the turn: the flight, the one
/// that leaves the hand, the blow if it strikes anyone, and where it lands.
///
/// A worn thing thrown comes off, so a [`Stuck`](crate::items::Stuck) one
/// is refused, as any impossible throw is, and said as
/// [`ItemEvent::WouldNotComeOff`].
pub(crate) fn resolve_throws(
    mut commands: Commands,
    mut intents: MessageReader<Intent<Throw>>,
    mut resolution: Resolution,
    launch: Launch,
    mut reports: ThrowReports,
    stuck: Query<(), With<crate::items::Stuck>>,
) {
    let Launch {
        map,
        occupancy,
        mut rng,
        mut throwers,
        mut equipped,
        mut missiles,
        alive,
        mut cues,
        mut cue_wait,
        mut airborne,
        marks,
        throws,
        sides,
        paces,
        mut guard,
    } = launch;
    for intent in intents.read() {
        let (actor, Throw { item, at }) = (intent.actor, intent.action);
        if !resolution.claim(actor) {
            continue;
        }
        let thrown_as = throws.by(actor, item, equipped.get(actor).ok().map(|w| &w.0));
        let worn = equipped.get_mut(actor).ok();
        let (Ok((pos, mut bag)), Ok((_, stack)), Some(thrown_as)) = (throwers.get_mut(actor), missiles.get_mut(item), thrown_as) else {
            resolution.failed(actor, BASE_ACTION_COST);
            continue;
        };
        if !bag.contains(item) || at == pos.0 {
            resolution.failed(actor, BASE_ACTION_COST);
            continue;
        }
        if stuck.contains(item) && worn.as_ref().is_some_and(|w| w.contains(item)) {
            reports.events.write(ItemEvent::WouldNotComeOff { actor, item });
            resolution.failed(actor, BASE_ACTION_COST);
            continue;
        }
        // Read before the thing thrown comes off, since a thrown shield is
        // still on the arm that throws it. With the paces split the turn
        // loop times the throw at the attack pace instead, read once the
        // throw is made.
        let (speeds, turns) = &paces;
        let cost = if turns.as_deref().is_some_and(crate::turn::TurnRules::splits_paces) {
            BASE_ACTION_COST
        } else {
            let pace = crate::combat::AttackSpeed::combined(
                speeds.get(actor).into_iter().chain(worn.iter().flat_map(|w| w.worn()).filter_map(|(_, e)| speeds.get(e).ok())).copied(),
            );
            atglyph_core::turn::scaled_cost(BASE_ACTION_COST, pace)
        };
        let ThrowAs { range, strike, aimed, launched, penetration, scales_with, scale, .. } = thrown_as;
        let spares = |who: Entity| crate::combat::spared(throws.combat.as_deref(), &sides, actor, who);
        let Flight { struck, rests, .. } = flight(&map, &occupancy, pos.0, at, range, spares);

        // One leaves the hand: off the top of a stack, which makes it a
        // thing of its own, or the item itself.
        let thrown = match stack {
            Some(stack) if stack.count > 1 => crate::items::split_off(&mut commands, item, *stack, 1),
            _ => {
                bag.remove(item);
                if let Some(mut worn) = worn
                    && worn.unequip(item)
                {
                    reports.events.write(ItemEvent::Unequipped { actor, item });
                }
                item
            }
        };
        // The flight, in the item's own glyph, landing on whoever it struck
        // wherever they are by the time it is seen.
        let struck = struck.filter(|who| alive.contains(*who));
        let odds = struck.and_then(|who| marks.odds(actor, who, crate::accuracy::Attempt::Throw(&thrown_as), 0, scale, 0));
        let to = struck.map(|who| Anchor::on(who, rests)).unwrap_or(Anchor::cell(rests));
        cues.write(Cued { actor, cue: Cue::Flight { from: Anchor::on(actor, pos.0), to, look: LookOf::Item(thrown) } });
        let scale_pct = scales_with.map(|stat| throws.scale_pct(actor, Some(stat)));
        // On the roll's bonus, as a blow's is, so it is floored where it is rolled.
        let bonus = throws.attack_bonus(actor);
        let strike = strike.map(|(kind, dice)| (kind, DiceRoll { bonus: dice.bonus + bonus, ..dice }));
        let landing = ThrowLanding { actor, item: thrown, rests, struck, strike, aimed, launched, odds, penetration, scale_pct, scale };
        resolution.done_as(actor, cost, crate::turn::Pace::Attack);
        // The turn is spent on the throw. With something watching, the
        // knife is in the air until its flight has been seen, and lies
        // nowhere until it comes down.
        let Some(landing) = airborne.launched(&mut cue_wait, landing) else { continue };
        let mut on = Defenders { alive: &alive, worn: &equipped, guard: &mut guard, dodge_first: throws.dodge_first() };
        land(landing, map.current(), &mut commands, &mut rng, &mut on, &mut reports);
    }
}

/// What a throw reports: the blow it strikes, the item's own event, and
/// the `land` moment, with whom it struck beside it, for whatever its
/// triggers do where it comes down.
#[derive(bevy::ecs::system::SystemParam)]
pub struct ThrowReports<'w> {
    damage: MessageWriter<'w, DamageEvent>,
    events: MessageWriter<'w, ItemEvent>,
    fired: MessageWriter<'w, Fired>,
    fired_struck: MessageWriter<'w, FiredStruck>,
    missed: MessageWriter<'w, crate::accuracy::Missed>,
    blocked: MessageWriter<'w, crate::shields::AttackBlocked>,
    launched: MessageWriter<'w, Launched>,
}

/// Lands every throw in the air, on the first pass after its flight has
/// been seen. Landing counts as progress, so the loop goes on to deal the
/// next turn.
pub(crate) fn land_throws(mut commands: Commands, launch: Launch, mut reports: ThrowReports, mut turns: ResMut<crate::turn::Turns>) {
    let Launch { map, mut rng, alive, equipped, mut cue_wait, mut airborne, mut guard, throws, .. } = launch;
    let mut on = Defenders { alive: &alive, worn: &equipped, guard: &mut guard, dodge_first: throws.dodge_first() };
    for landing in airborne.landing(&mut cue_wait, &mut turns) {
        land(landing, map.current(), &mut commands, &mut rng, &mut on, &mut reports);
    }
}

/// Whoever a throw may come down on, as it lands: whether they still stand,
/// and whether their shield turns it aside.
struct Defenders<'a, 'w, 's> {
    alive: &'a Query<'w, 's, (), (With<Health>, Without<Dead>)>,
    worn: &'a Query<'w, 's, &'static mut Equipped>,
    guard: &'a mut crate::shields::Guard<'w, 's>,
    /// Whether the hit is rolled before the shield is asked: [`CombatRules::dodge_first`](crate::combat::CombatRules::dodge_first).
    dodge_first: bool,
}

impl Defenders<'_, '_, '_> {
    /// The shield of `target` that turns aside what `thrower` threw, if
    /// one does.
    fn block(&mut self, target: Entity, thrower: Entity, rng: &mut CombatRng) -> Option<Entity> {
        let worn = self.worn.get(target).ok().map(|w| &w.0);
        self.guard.block_wearing(target, worn, thrower, crate::combat::DamageRoute::Thrown, rng)
    }
}

/// Where the thrown thing comes down: on the ground where it rests, into
/// whoever it struck, and as the `land` moment. A consumable one is spent
/// by that moment and gone before anyone could pick it up; anything else
/// lies where it came to rest.
fn land(landing: ThrowLanding, map: MapId, commands: &mut Commands, rng: &mut CombatRng, on: &mut Defenders, reports: &mut ThrowReports) {
    let ThrowLanding { actor, item, rests, struck, strike, aimed, launched, odds, penetration, scale_pct, scale } = landing;
    commands.entity(item).insert((Position(rests), OnMap(map)));
    let target = struck.filter(|who| on.alive.contains(*who));
    // Rolled where the damage is rolled, as it lands, so a watched throw
    // and an unwatched one draw in the same order, and a shield is raised
    // from the blocks its bearer has then. The shield first, so a throw
    // turned aside is never rolled to land. A block or a miss reports whom
    // it was at and then lands as a throw that struck nobody, at their feet.
    // A throw that is not aimed, no strike and a landing that does not ask
    // whom it struck, is no blow to raise a shield to.
    let thrown = crate::combat::DamageRoute::Thrown;
    let shielded = target.filter(|_| aimed);
    let (blocked, missed) = if on.dodge_first {
        let missed = target.is_some() && odds.is_some_and(|o| !o.roll(&mut **rng));
        (if missed { None } else { shielded.and_then(|target| Some((target, on.block(target, actor, rng)?))) }, missed)
    } else {
        let blocked = shielded.and_then(|target| Some((target, on.block(target, actor, rng)?)));
        let missed = blocked.is_none() && target.is_some() && odds.is_some_and(|o| !o.roll(&mut **rng));
        (blocked, missed)
    };
    if let Some((target, shield)) = blocked {
        reports.blocked.write(crate::shields::AttackBlocked { attacker: actor, target, shield, with: Some(item), reach: thrown });
    }
    if let (true, Some(target)) = (missed, target) {
        reports.missed.write(crate::accuracy::Missed { attacker: actor, target, with: Some(item), reach: thrown });
    }
    let struck = if missed || blocked.is_some() { None } else { target };
    if let (Some(target), Some((kind, dice))) = (struck, strike) {
        // Floored where it is rolled, as a blow is: a throw that rolls
        // below nothing has missed, not healed. The whole roll is the
        // thing's, so its level scales all of it.
        let amount = scale.of(dice.roll(&mut **rng)).max(0);
        let amount = scale_pct.map_or(amount, |pct| atglyph_rules::arms::scale_pct(amount, pct));
        reports.damage.write(DamageEvent::arriving(target, Hit::by(actor, kind, amount).piercing(penetration), crate::combat::DamageRoute::Thrown));
    }
    reports.events.write(ItemEvent::Thrown { actor, item, at: Position(rests), struck });
    if let Some(launcher) = launched {
        reports.launched.write(Launched { actor, item, launcher });
    }
    reports.fired.write(Fired { on: item, moment: TriggerKinds::LAND, by: Some(actor), at: rests });
    reports.fired_struck.write(FiredStruck { carrier: item, struck });
}

/// Throwing: [`Throw`], resolved beside every other action, down combat's
/// damage pipeline.
///
/// Needs [`ItemsPlugin`](crate::items::ItemsPlugin) for the bag a throw
/// leaves and [`CombatPlugin`](crate::combat::CombatPlugin) for the blow it
/// strikes. Minds throw when their wits allow and their brain holds
/// [`ThrowAtRange`](atglyph_rules::ai::tactics::ThrowAtRange).
pub struct ThrowingPlugin;

impl Plugin for ThrowingPlugin {
    fn build(&self, app: &mut App) {
        use crate::app::EngineApp;
        use crate::plugin::{ResolveSet, Turn};
        app.add_airborne::<ThrowLanding>()
            // What a landing reports, for the triggers it sets off. A game may
            // throw and have no effects, and then the queue simply stays empty.
            .add_message::<Fired>()
            .add_message::<FiredStruck>()
            .add_message::<Launched>()
            .add_action::<Throw>()
            .add_systems(Turn, (land_throws.in_set(crate::plugin::LandSet::Throw), resolve_throws.in_set(ResolveSet::Act)).chain());
    }

    fn finish(&self, app: &mut App) {
        app.depends_on::<crate::items::ItemsPlugin>("ThrowingPlugin");
        app.depends_on::<crate::combat::CombatPlugin>("ThrowingPlugin");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::combat::{CombatPlugin, Faction};
    use crate::components::{Actor, Blocks, Player, RevealsMap, Viewshed};
    use crate::items::ItemsPlugin;
    use crate::state::EngineState;
    use crate::testing::headless_app;
    use crate::turn::Turns;
    use atglyph_grid::TileId;

    struct Rig {
        app: App,
        player: Entity,
        start: Point,
        sides: crate::testing::TwoSides,
    }

    impl Rig {
        fn new() -> Self {
            let mut app = headless_app();
            app.add_plugins((crate::fov::FovPlugin, CombatPlugin, ItemsPlugin, ThrowingPlugin, crate::effects::EffectsPlugin));
            crate::app::EngineApp::add_engine_effects(&mut app);
            let start = crate::testing::ground(&mut app);
            let sides = crate::testing::two_sides(&mut app);
            let player = app
                .world_mut()
                .spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), RevealsMap, Health::full(30), Faction(sides.ours), Inventory::default()))
                .id();
            app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
            app.update();
            app.update();
            Self { app, player, start, sides }
        }

        /// A stack of `count` knives in the player's bag.
        fn knives(&mut self, count: u32) -> Entity {
            let knife = Throwable::new(Some(5), Some((self.sides.kind, DiceRoll::flat(3))));
            let stack = self.app.world_mut().spawn((Item, knife, Stack { key: 1, count }, Name::new("knife"))).id();
            self.app.world_mut().get_mut::<Inventory>(self.player).unwrap().items.push(stack);
            stack
        }

        /// A stack of `count` grenades in the player's bag: thrown rather
        /// than struck with, one charge each, gone when spent, and a burst
        /// of four where one comes down.
        fn grenades(&mut self, count: u32) -> Entity {
            let triggers = {
                let specs: Vec<atglyph_rules::TriggerSpec> = atglyph_rules::Names::new()
                    .load_list(r#"[(on: "land", area: Burst(radius: 1), effects: [(kind: "Harm", args: (kind: "kinetic", roll: "4"))])]"#)
                    .expect("the trigger parses");
                let world = self.app.world();
                let registries = world.resource::<crate::registries::Registries>();
                crate::effects::Triggers::build(
                    &specs,
                    &[],
                    world.resource::<crate::effects::TriggerKinds>(),
                    world.resource::<crate::effects::EffectKinds>(),
                    &registries.names(),
                )
                .expect("the trigger builds")
            };
            let spent = crate::consumable::Consumable::new(1, crate::consumable::WhenEmpty::Destroyed);
            let stack = self.app.world_mut().spawn((Item, Throwable::new(Some(6), None), spent, triggers, Stack { key: 2, count }, Name::new("grenade"))).id();
            self.app.world_mut().get_mut::<Inventory>(self.player).unwrap().items.push(stack);
            stack
        }

        /// A stone in the player's bag: no range of its own, so it flies as
        /// far as its thrower reaches, and struck for 2.
        fn stone(&mut self) -> Entity {
            let stone = Throwable::new(None, Some((self.sides.kind, DiceRoll::flat(2))));
            let e = self.app.world_mut().spawn((Item, stone, Name::new("stone"))).id();
            self.app.world_mut().get_mut::<Inventory>(self.player).unwrap().items.push(e);
            e
        }

        /// Throws reach `base` plus a stat, which the player holds at `stat`.
        fn reach(&mut self, base: i32, stat: i32) {
            let stats = atglyph_rules::Registry::from_defs(vec![atglyph_rules::StatDef::new("heft", 0)]).unwrap();
            let heft = stats.expect("heft");
            self.app.world_mut().resource_mut::<crate::registries::Registries>().stats = stats;
            self.app.world_mut().resource_mut::<crate::combat::CombatRules>().reach = Some(crate::combat::ThrowReach { base, stat: Some(heft) });
            let mut block = atglyph_rules::stats::Stats::new();
            block.set_base(heft, stat);
            self.app.world_mut().entity_mut(self.player).insert(crate::status::StatBlock(block));
        }

        /// A missile in the player's bag, tagged `tag`, with no range of its
        /// own and struck for 2.
        fn missile(&mut self, tag: u32) -> Entity {
            let e = self.stone();
            self.app.world_mut().entity_mut(e).insert(crate::items::Tagged(vec![atglyph_rules::TagId::from_raw(tag)]));
            e
        }

        /// A launcher for things tagged `tag`, shooting them 9 and striking
        /// for 3, worn by the player, or only carried.
        fn launcher(&mut self, tag: u32, worn: bool) -> Entity {
            let shape = atglyph_rules::EquipShape::in_slot(atglyph_rules::SlotId::from_raw(0));
            let launcher = Launcher {
                ammo: atglyph_rules::TagId::from_raw(tag),
                effective: 3,
                range: 9,
                strike: (self.sides.kind, DiceRoll::flat(3)),
                penetration: 0,
                scales_with: None,
            };
            let e = self.app.world_mut().spawn((Item, launcher, crate::items::Wearable(shape.clone()), Name::new("launcher"))).id();
            self.app.world_mut().get_mut::<Inventory>(self.player).unwrap().items.push(e);
            let mut equipment = atglyph_rules::Equipment::with_slot_count(1);
            if worn {
                equipment.equip(e, &shape).unwrap();
            }
            self.app.world_mut().entity_mut(self.player).insert(Equipped(equipment));
            e
        }

        /// Every item lying on `at`.
        fn lying_at(&mut self, at: Point) -> Vec<Entity> {
            let world = self.app.world_mut();
            let mut q = world.query_filtered::<(Entity, &Position), With<Item>>();
            q.iter(world).filter(|(_, p)| p.0 == at).map(|(e, _)| e).collect()
        }

        /// Someone to throw at, `dx` east of the player.
        fn mark(&mut self, dx: i32) -> Entity {
            let at = self.start.offset(dx, 0);
            let theirs = self.sides.theirs;
            let e = self.app.world_mut().spawn((Actor, Blocks, Position(at), Health::full(20), Faction(theirs))).id();
            self.app.update();
            e
        }

        fn throw(&mut self, item: Entity, dx: i32) -> Vec<ItemEvent> {
            let at = self.start.offset(dx, 0);
            self.app.world_mut().write_message(Intent::new(self.player, Throw { item, at }));
            self.app.update();
            self.app.world_mut().resource_mut::<Messages<ItemEvent>>().drain().collect()
        }

        fn hp(&self, who: Entity) -> i32 {
            self.app.world().get::<Health>(who).unwrap().current
        }

        fn now(&self) -> u32 {
            self.app.world().resource::<Turns>().now()
        }
    }

    /// Always misses.
    struct Never;
    impl atglyph_rules::accuracy::HitModel for Never {
        fn odds(&self, _: &atglyph_rules::accuracy::Shot) -> Option<atglyph_rules::Odds> {
            Some(atglyph_rules::Odds::new(0, 100, Vec::new()))
        }
    }

    /// Hits only at exactly this distance, and misses everywhere else.
    struct OnlyAt(i32);
    impl atglyph_rules::accuracy::HitModel for OnlyAt {
        fn odds(&self, shot: &atglyph_rules::accuracy::Shot) -> Option<atglyph_rules::Odds> {
            Some(atglyph_rules::Odds::new(u32::from(shot.distance == self.0), 1, Vec::new()))
        }
    }

    #[test]
    fn a_worn_attack_speed_slows_a_throw() {
        let cost = |worn: Option<u32>| {
            let mut rig = Rig::new();
            if let Some(percent) = worn {
                let shape = atglyph_rules::EquipShape::in_slot(atglyph_rules::SlotId::from_raw(0));
                let item = rig.app.world_mut().spawn((Item, crate::combat::AttackSpeed(percent), crate::items::Wearable(shape.clone()))).id();
                let mut equipment = atglyph_rules::Equipment::with_slot_count(1);
                equipment.equip(item, &shape).unwrap();
                rig.app.world_mut().entity_mut(rig.player).insert(Equipped(equipment));
            }
            rig.reach(5, 0);
            let stone = rig.stone();
            let before = rig.now();
            rig.throw(stone, 3);
            rig.now() - before
        };
        assert_eq!(cost(None), 100);
        assert_eq!(cost(Some(90)), 112);
    }

    /// With paces split, a throw is timed at the attack pace alone: two
    /// worn speeds of 80 add to 60, and the thrower's own fast feet do not
    /// quicken it.
    #[test]
    fn with_split_paces_a_throw_is_timed_at_the_attack_pace_once() {
        let mut rig = Rig::new();
        rig.app.insert_resource(crate::turn::TurnRules::new().split_paces(20..=300, 25..=400));
        let mut equipment = atglyph_rules::Equipment::with_slot_count(2);
        for slot in 0..2 {
            let shape = atglyph_rules::EquipShape::in_slot(atglyph_rules::SlotId::from_raw(slot));
            let item = rig.app.world_mut().spawn((Item, crate::combat::AttackSpeed(80), crate::items::Wearable(shape.clone()))).id();
            equipment.equip(item, &shape).unwrap();
        }
        rig.app.world_mut().entity_mut(rig.player).insert((Equipped(equipment), crate::components::Speed(200)));
        rig.reach(5, 0);
        let stone = rig.stone();
        let before = rig.now();
        rig.throw(stone, 3);
        assert_eq!(rig.now() - before, 167, "scaled_cost(100, 60), and not again by the movement speed of 200");
    }

    #[test]
    fn a_throw_with_no_range_resolves_to_its_throwers_reach_and_one_with_a_range_keeps_it() {
        let kind = atglyph_rules::damage::DamageKindId::from_raw(0);
        let strike = Some((kind, DiceRoll::flat(1)));
        let rangeless = Throwable::new(None, strike);
        assert_eq!(
            resolve(&rangeless, Some(6), None),
            Some(ThrowAs { range: 6, effective: 2, strike, aimed: true, launched: None, penetration: 0, scales_with: None, accuracy: 0, scale: Scale::WHOLE })
        );
        assert_eq!(resolve(&rangeless, None, None), None, "no range and no reach: it cannot be thrown");
        let ranged = Throwable::new(Some(9), strike).effective_to(4);
        assert_eq!(
            resolve(&ranged, Some(6), None),
            Some(ThrowAs { range: 9, effective: 4, strike, aimed: true, launched: None, penetration: 0, scales_with: None, accuracy: 0, scale: Scale::WHOLE })
        );
        assert_eq!(
            resolve(&ranged, None, None),
            Some(ThrowAs { range: 9, effective: 4, strike, aimed: true, launched: None, penetration: 0, scales_with: None, accuracy: 0, scale: Scale::WHOLE })
        );
    }

    /// A stone thrown at a mark three cells off by a thrower whose stats `a`
    /// and `b` stand at 2 and `b_value`, under `rules`: what the mark loses.
    fn stone_damage(b_value: i32, rules: impl FnOnce(crate::combat::CombatRules, StatId, StatId) -> crate::combat::CombatRules) -> i32 {
        let mut rig = Rig::new();
        let stats = atglyph_rules::Registry::from_defs(vec![atglyph_rules::StatDef::new("a", 0), atglyph_rules::StatDef::new("b", 0)]).unwrap();
        let (a, b) = (stats.expect("a"), stats.expect("b"));
        rig.app.world_mut().resource_mut::<crate::registries::Registries>().stats = stats;
        let mut combat = rig.app.world_mut().resource_mut::<crate::combat::CombatRules>();
        let named = rules(crate::combat::CombatRules::new(), a, b);
        combat.reach = Some(crate::combat::ThrowReach { base: 5, stat: None });
        combat.attack_by = named.attack_by;
        combat.attack = named.attack;
        let mut block = atglyph_rules::stats::Stats::new();
        block.set_base(a, 2);
        block.set_base(b, b_value);
        rig.app.world_mut().entity_mut(rig.player).insert(crate::status::StatBlock(block));
        let stone = rig.stone();
        let mark = rig.mark(3);
        rig.throw(stone, 3);
        20 - rig.hp(mark)
    }

    #[test]
    fn a_throw_adds_its_attack_stat_to_its_damage() {
        use atglyph_rules::accuracy::Delivery;
        assert_eq!(stone_damage(4, |r, _, b| r.attack_stat_for(Delivery::Thrown, b)), 2 + 4, "its dice and the throw's stat");
        assert_eq!(stone_damage(4, |r, a, _| r.attack_stat_for(Delivery::Melee, a)), 2, "a stat named for blows alone adds nothing to a throw");
        assert_eq!(stone_damage(4, |r, _, b| r.attack_stat(b)), 2 + 4, "the all-delivery stat reaches a throw too");
        assert_eq!(stone_damage(-5, |r, _, b| r.attack_stat_for(Delivery::Thrown, b)), 0, "floored at nothing, as a blow is, never a heal");
    }

    #[test]
    fn a_stone_with_no_range_flies_as_far_as_its_throwers_reach() {
        let mut rig = Rig::new();
        rig.reach(3, 2);
        let near = rig.mark(5);
        let stone = rig.stone();
        rig.throw(stone, 5);
        assert_eq!(rig.hp(near), 18, "five away is in reach");

        let mut rig = Rig::new();
        rig.reach(3, 2);
        let far = rig.mark(6);
        let stone = rig.stone();
        rig.throw(stone, 6);
        assert_eq!(rig.hp(far), 20, "six away is not");
        let short = rig.start.offset(5, 0);
        assert_eq!(rig.lying_at(short), vec![stone], "it came down at the end of its reach");
    }

    #[test]
    fn an_item_with_its_own_range_keeps_it_whatever_its_thrower_reaches() {
        let mut rig = Rig::new();
        rig.reach(9, 0);
        let far = rig.mark(6);
        let knife = rig.knives(1);
        rig.throw(knife, 6);
        assert_eq!(rig.hp(far), 20, "the knife flies five, not nine");
    }

    #[test]
    fn with_no_reach_rule_a_rangeless_throw_is_refused() {
        let mut rig = Rig::new();
        let stone = rig.stone();
        assert!(rig.throw(stone, 2).is_empty(), "nothing thrown");
        assert!(rig.app.world().get::<Inventory>(rig.player).unwrap().contains(stone), "still carried");
    }

    #[test]
    fn a_launched_thing_flies_and_strikes_as_its_launcher_says_not_as_it_would_by_hand() {
        let kind = atglyph_rules::damage::DamageKindId::from_raw(0);
        let arrow = Throwable::new(Some(6), Some((kind, DiceRoll::new(1, 2)))).effective_to(2);
        let launcher = Launcher {
            ammo: atglyph_rules::TagId::from_raw(0),
            effective: 4,
            range: 10,
            strike: (kind, DiceRoll::new(1, 6)),
            penetration: 0,
            scales_with: None,
        };
        let bow = Entity::from_bits(7);
        assert_eq!(
            resolve(&arrow, None, Some((bow, &launcher))),
            Some(ThrowAs {
                range: 10,
                effective: 4,
                strike: Some((kind, DiceRoll::new(1, 6))),
                aimed: true,
                launched: Some(bow),
                penetration: 0,
                scales_with: None,
                accuracy: 0,
                scale: Scale::WHOLE
            })
        );
        assert_eq!(
            resolve(&arrow, None, None),
            Some(ThrowAs {
                range: 6,
                effective: 2,
                strike: Some((kind, DiceRoll::new(1, 2))),
                aimed: true,
                launched: None,
                penetration: 0,
                scales_with: None,
                accuracy: 0,
                scale: Scale::WHOLE
            })
        );
    }

    /// Whatever the thing launched is, and whoever launches it, the
    /// launcher's numbers are the shot's: a thing with no range of its own
    /// shot by a thrower with no reach still flies, and one with no strike
    /// strikes for the launcher's roll.
    #[test]
    fn a_launcher_gives_its_range_and_roll_whatever_the_thing_launched_and_the_throwers_reach() {
        let kind = atglyph_rules::damage::DamageKindId::from_raw(0);
        let launcher = Launcher {
            ammo: atglyph_rules::TagId::from_raw(0),
            effective: 4,
            range: 10,
            strike: (kind, DiceRoll::new(1, 4)),
            penetration: 0,
            scales_with: None,
        };
        let e = Entity::from_bits(7);
        let shot = Some(ThrowAs {
            range: 10,
            effective: 4,
            strike: Some((kind, DiceRoll::new(1, 4))),
            aimed: true,
            launched: Some(e),
            penetration: 0,
            scales_with: None,
            accuracy: 0,
            scale: Scale::WHOLE,
        });
        let rangeless = Throwable::new(None, Some((kind, DiceRoll::flat(2))));
        assert_eq!(resolve(&rangeless, Some(5), Some((e, &launcher))), shot, "not the reach added to");
        assert_eq!(resolve(&rangeless, None, Some((e, &launcher))), shot, "nor wanting one");
        assert_eq!(
            resolve(&Throwable::new(Some(6), None).effective_to(5), Some(5), Some((e, &launcher))),
            shot,
            "nor its own range, effective range or lack of a strike"
        );
    }

    #[test]
    fn a_missile_thrown_by_hand_flies_its_throwers_reach_for_its_own_roll() {
        let mut rig = Rig::new();
        rig.reach(5, 0);
        let near = rig.mark(5);
        let missile = rig.missile(0);
        rig.throw(missile, 5);
        assert_eq!(rig.hp(near), 18);
    }

    /// A thing thrown by hand flies at its own [`Accuracy`], and one
    /// launched at its launcher's, whatever its own.
    #[test]
    fn a_throw_counts_its_own_accuracy_and_a_shot_its_launchers() {
        let mut rig = Rig::new();
        rig.reach(5, 0);
        let stone = rig.stone();
        rig.app.world_mut().entity_mut(stone).insert(crate::combat::Accuracy(7));
        let launcher = rig.launcher(0, true);
        rig.app.world_mut().entity_mut(launcher).insert(crate::combat::Accuracy(4));
        let missile = rig.missile(0);
        rig.app.world_mut().entity_mut(missile).insert(crate::combat::Accuracy(9));
        let player = rig.player;
        let mut state = bevy::ecs::system::SystemState::<Throws>::new(rig.app.world_mut());
        let throws = state.get(rig.app.world()).expect("the throws");
        assert_eq!(throws.of(player, stone).map(|t| t.accuracy), Some(7), "by hand, its own");
        assert_eq!(throws.of(player, missile).map(|t| t.accuracy), Some(4), "launched, the launcher's");
    }

    #[test]
    fn a_missile_thrown_with_its_launcher_worn_flies_the_launchers_range_for_its_roll() {
        let mut rig = Rig::new();
        rig.reach(5, 0);
        rig.launcher(0, true);
        let far = rig.mark(9);
        let missile = rig.missile(0);
        rig.throw(missile, 9);
        assert_eq!(rig.hp(far), 17, "nine away, struck for the launcher's 3 and not the missile's 2");
        assert_eq!(rig.lying_at(rig.start.offset(9, 0)), vec![missile], "and it lies where it struck, to be picked up");
        let launched: Vec<Launched> = rig.app.world_mut().resource_mut::<Messages<Launched>>().drain().collect();
        assert_eq!(launched.len(), 1, "a launch is said as one");
    }

    /// Armor stands in the way of a throw by the share its penetration does
    /// not ignore, and of a launched shot by the launcher's, whatever the
    /// arrow's own: armor of four against a hit of ten.
    #[test]
    fn a_throw_ignores_the_armor_its_penetration_names_and_a_shot_the_launchers() {
        let mut rig = Rig::new();
        let kind = rig.sides.kind;
        let target = rig.mark(4);
        rig.app.world_mut().entity_mut(target).insert(crate::combat::Armor::flat(4));
        let ten = DiceRoll { num: 0, sides: 0, bonus: 10 };
        let knife = rig.app.world_mut().spawn((Item, Throwable::new(Some(6), Some((kind, ten))).piercing(50), Name::new("knife"))).id();
        rig.app.world_mut().get_mut::<Inventory>(rig.player).unwrap().items.push(knife);
        rig.throw(knife, 4);
        assert_eq!(rig.hp(target), 19 - 8 + 1, "half of four ignored, so two comes off ten");
        let bow = rig.launcher(0, true);
        let five = Launcher { ammo: atglyph_rules::TagId::from_raw(0), effective: 3, range: 9, strike: (kind, ten), penetration: 100, scales_with: None };
        rig.app.world_mut().entity_mut(bow).insert(five);
        let arrow = Throwable::new(Some(6), Some((kind, ten))).piercing(0);
        let missile = rig.app.world_mut().spawn((Item, arrow, crate::items::Tagged(vec![atglyph_rules::TagId::from_raw(0)]), Name::new("arrow"))).id();
        rig.app.world_mut().get_mut::<Inventory>(rig.player).unwrap().items.push(missile);
        let before = rig.hp(target);
        rig.throw(missile, 4);
        assert_eq!(rig.hp(target), before - 10, "the launcher ignores all of it, the arrow's own none");
    }

    /// A throw is scaled by the stat its own scaling names and a shot by
    /// the launcher's, each a percent of the whole hit: a flat ten thrown
    /// at twenty on one stat deals twelve, and shot at minus twenty on
    /// another deals eight.
    #[test]
    fn a_throw_and_a_shot_scale_by_their_own_stats() {
        let mut rig = Rig::new();
        let kind = rig.sides.kind;
        let stats = atglyph_rules::Registry::from_defs(vec![atglyph_rules::StatDef::new("vigor", 0), atglyph_rules::StatDef::new("aim", 0)]).unwrap();
        let (vigor, aim) = (stats.expect("vigor"), stats.expect("aim"));
        rig.app.world_mut().resource_mut::<crate::registries::Registries>().stats = stats;
        let mut block = atglyph_rules::stats::Stats::new();
        block.set_base(vigor, 20);
        block.set_base(aim, -20);
        rig.app.world_mut().entity_mut(rig.player).insert(crate::status::StatBlock(block));
        let ten = DiceRoll::flat(10);
        let target = rig.mark(4);
        rig.app.world_mut().entity_mut(target).insert(Health::full(100));
        let knife = rig.app.world_mut().spawn((Item, Throwable::new(Some(6), Some((kind, ten))).scaled_by(vigor), Name::new("knife"))).id();
        rig.app.world_mut().get_mut::<Inventory>(rig.player).unwrap().items.push(knife);
        rig.throw(knife, 4);
        assert_eq!(rig.hp(target), 100 - 12, "ten, twenty percent more");

        let bow = rig.launcher(0, true);
        let shot = Launcher { ammo: atglyph_rules::TagId::from_raw(0), effective: 3, range: 9, strike: (kind, ten), penetration: 0, scales_with: Some(aim) };
        rig.app.world_mut().entity_mut(bow).insert(shot);
        let arrow = Throwable::new(Some(6), Some((kind, ten))).scaled_by(vigor);
        let missile = rig.app.world_mut().spawn((Item, arrow, crate::items::Tagged(vec![atglyph_rules::TagId::from_raw(0)]), Name::new("arrow"))).id();
        rig.app.world_mut().get_mut::<Inventory>(rig.player).unwrap().items.push(missile);
        let before = rig.hp(target);
        rig.throw(missile, 4);
        assert_eq!(rig.hp(target), before - 8, "the launcher's stat, not the arrow's: ten, twenty percent less");
    }

    /// A shot is scaled by its launcher's level and a throw by hand by the
    /// level of the thing thrown, each the whole of its strike: a flat ten
    /// at plus one is eleven, shot from a bow at plus one whatever the
    /// arrow's own, or thrown as a dagger at plus one; a stone, which does
    /// not compound, strikes for its ten.
    #[test]
    fn a_launched_shot_scales_by_its_launcher_and_a_throw_by_the_thing_thrown() {
        use crate::combat::Compounds;
        use crate::parts::ItemLevel;
        let mut rig = Rig::new();
        let kind = rig.sides.kind;
        let ten = DiceRoll::flat(10);
        let target = rig.mark(4);
        rig.app.world_mut().entity_mut(target).insert(Health::full(100));
        let bag = |rig: &mut Rig, bundle: (Throwable, Name)| {
            let e = rig.app.world_mut().spawn((Item, bundle)).id();
            rig.app.world_mut().get_mut::<Inventory>(rig.player).unwrap().items.push(e);
            e
        };
        let bow = rig.launcher(0, true);
        let shot = Launcher { ammo: atglyph_rules::TagId::from_raw(0), effective: 3, range: 9, strike: (kind, ten), penetration: 0, scales_with: None };
        rig.app.world_mut().entity_mut(bow).insert((shot, ItemLevel(1), Compounds(65)));
        let arrow = bag(&mut rig, (Throwable::new(Some(6), Some((kind, ten))), Name::new("arrow")));
        rig.app.world_mut().entity_mut(arrow).insert((crate::items::Tagged(vec![atglyph_rules::TagId::from_raw(0)]), ItemLevel(10), Compounds(65)));
        let dagger = bag(&mut rig, (Throwable::new(Some(6), Some((kind, ten))), Name::new("dagger")));
        rig.app.world_mut().entity_mut(dagger).insert((ItemLevel(1), Compounds(65)));
        let stone = bag(&mut rig, (Throwable::new(Some(6), Some((kind, ten))), Name::new("stone")));
        let dealt = |rig: &mut Rig, item: Entity| {
            let before = rig.hp(target);
            rig.throw(item, 4);
            before - rig.hp(target)
        };
        assert_eq!(dealt(&mut rig, arrow), 11, "the bow's level, not the arrow's");
        assert_eq!(dealt(&mut rig, dagger), 11, "the dagger's own");
        assert_eq!(dealt(&mut rig, stone), 10, "nothing to scale by");
    }

    /// A launched thing strikes for the launcher's roll alone: its own,
    /// however large, is only for throwing it by hand.
    #[test]
    fn a_launched_missiles_hit_deals_only_the_launchers_roll() {
        let mut rig = Rig::new();
        let bow = rig.launcher(0, true);
        let kind = rig.sides.kind;
        let five = Launcher {
            ammo: atglyph_rules::TagId::from_raw(0),
            effective: 3,
            range: 9,
            strike: (kind, DiceRoll { num: 0, sides: 0, bonus: 5 }),
            penetration: 0,
            scales_with: None,
        };
        rig.app.world_mut().entity_mut(bow).insert(five);
        let target = rig.mark(4);
        let arrow = Throwable::new(Some(6), Some((kind, DiceRoll { num: 0, sides: 0, bonus: 100 })));
        let missile = rig.app.world_mut().spawn((Item, arrow, crate::items::Tagged(vec![atglyph_rules::TagId::from_raw(0)]), Name::new("arrow"))).id();
        rig.app.world_mut().get_mut::<Inventory>(rig.player).unwrap().items.push(missile);
        rig.throw(missile, 4);
        assert_eq!(rig.hp(target), 15, "it lost exactly the launcher's 5");
    }

    #[test]
    fn a_launched_missile_that_misses_lands_where_its_flight_ends() {
        let mut rig = Rig::new();
        rig.app.insert_resource(crate::accuracy::HitRules(Box::new(Never)));
        rig.reach(5, 0);
        rig.launcher(0, true);
        let far = rig.mark(9);
        let missile = rig.missile(0);
        rig.throw(missile, 9);
        assert_eq!(rig.hp(far), 20);
        assert_eq!(rig.lying_at(rig.start.offset(9, 0)), vec![missile]);
    }

    #[test]
    fn a_launcher_launches_only_what_it_is_for_and_only_when_worn() {
        let mut rig = Rig::new();
        rig.reach(5, 0);
        rig.launcher(1, true);
        let far = rig.mark(9);
        let missile = rig.missile(0);
        rig.throw(missile, 9);
        assert_eq!(rig.hp(far), 20, "a launcher for something else launches nothing");

        let mut rig = Rig::new();
        rig.reach(5, 0);
        rig.launcher(0, false);
        let far = rig.mark(9);
        let missile = rig.missile(0);
        rig.throw(missile, 9);
        assert_eq!(rig.hp(far), 20, "nor one in the pack");
    }

    #[test]
    fn a_missed_throw_rests_where_a_hit_would_have_and_hurts_nobody() {
        let mut rig = Rig::new();
        rig.app.insert_resource(crate::accuracy::HitRules(Box::new(Never)));
        let target = rig.mark(3);
        let knife = rig.knives(1);
        let events = rig.throw(knife, 3);
        assert_eq!(rig.hp(target), 20, "a miss deals nothing");
        assert_eq!(rig.lying_at(rig.start.offset(3, 0)), vec![knife], "and lies where a hit would have left it");
        assert!(events.iter().any(|e| matches!(e, ItemEvent::Thrown { struck: None, .. })), "the item event says it struck nobody: {events:?}");
    }

    /// A worn thing thrown would come off, so a stuck one is not thrown:
    /// refused for nothing, said, and still in hand.
    #[test]
    fn a_stuck_thing_worn_is_not_thrown() {
        let mut rig = Rig::new();
        let target = rig.mark(3);
        let knife = rig.knives(1);
        let hand = atglyph_rules::EquipShape::in_slot(atglyph_rules::SlotId::from_raw(0));
        let mut worn = crate::items::Equipped(atglyph_rules::Equipment::with_slot_count(1));
        worn.equip(knife, &hand).expect("the slot exists");
        let player = rig.player;
        rig.app.world_mut().entity_mut(player).insert(worn);
        rig.app.world_mut().entity_mut(knife).insert((crate::items::Wearable(hand), crate::items::Stuck));
        assert_eq!(rig.throw(knife, 3), vec![ItemEvent::WouldNotComeOff { actor: player, item: knife }], "refused, and said");
        assert_eq!((rig.hp(target), rig.now()), (20, 0), "for nothing");
        assert!(rig.app.world().get::<crate::items::Equipped>(player).unwrap().contains(knife), "and still in hand");
        assert!(rig.app.world().get::<Inventory>(player).unwrap().contains(knife));
    }

    #[test]
    fn a_throw_that_strikes_a_body_in_between_is_rolled_against_that_body_at_its_distance() {
        let mut rig = Rig::new();
        rig.app.insert_resource(crate::accuracy::HitRules(Box::new(OnlyAt(2))));
        let near = rig.mark(2);
        let far = rig.mark(4);
        let knife = rig.knives(1);
        rig.throw(knife, 4);
        assert_eq!(rig.hp(near), 17, "rolled against the near mark at two cells, and it hit for the knife's three");
        assert_eq!(rig.hp(far), 20);
    }

    /// A grenade bursts where it comes down and is gone, not left lying
    /// there to be picked up again.
    #[test]
    fn a_thrown_consumable_lands_its_trigger_where_it_comes_down_and_is_gone() {
        let mut rig = Rig::new();
        let target = rig.mark(3);
        let grenade = rig.grenades(1);
        rig.throw(grenade, 3);
        rig.app.update();
        assert_eq!(rig.hp(target), 16, "the burst landed on whoever stood there");
        assert!(rig.app.world().get_entity(grenade).is_err(), "and the grenade is spent");
        let at = rig.start.offset(3, 0);
        assert!(rig.lying_at(at).is_empty(), "nothing lies where it burst");
    }

    /// Throwing one of a stack spends that one: the rest stay in the bag,
    /// one fewer, and not two.
    #[test]
    fn throwing_one_of_a_stack_spends_that_one_and_leaves_the_rest_in_the_bag() {
        let mut rig = Rig::new();
        let grenades = rig.grenades(3);
        rig.throw(grenades, 3);
        rig.app.update();
        assert_eq!(rig.app.world().get::<Stack>(grenades).map(|s| s.count), Some(2), "one thrown, two left");
        let at = rig.start.offset(3, 0);
        assert!(rig.lying_at(at).is_empty(), "and the one thrown is gone");
    }

    /// With something watching, a knife that has left the hand lies
    /// nowhere and hurts nobody until its flight has been seen.
    #[test]
    fn watched_a_thrown_knife_comes_down_only_after_its_flight_has_been_seen() {
        let mut rig = Rig::new();
        let knife = rig.knives(1);
        let near = rig.mark(2);
        rig.app.world_mut().resource_mut::<CueWait>().watch();

        let events = rig.throw(knife, 4);
        assert!(events.is_empty(), "nothing has landed");
        assert!(!rig.app.world().get::<Inventory>(rig.player).unwrap().contains(knife), "it left the hand");
        assert!(rig.app.world().get::<Position>(knife).is_none(), "and lies nowhere");
        assert_eq!(rig.hp(near), 20);
        assert_eq!(rig.now(), 0, "no turn is dealt while it flies, so the clock waits with it");
        assert!(rig.app.world().resource::<CueWait>().in_flight());

        rig.app.world_mut().resource_mut::<CueWait>().release();
        rig.app.update();
        let events: Vec<ItemEvent> = rig.app.world_mut().resource_mut::<Messages<ItemEvent>>().drain().collect();
        assert!(matches!(events.as_slice(), [ItemEvent::Thrown { struck: Some(who), .. }] if *who == near), "{events:?}");
        assert_eq!(rig.app.world().get::<Position>(knife).map(|p| p.0), Some(rig.start.offset(2, 0)), "at their feet");
        assert_eq!(rig.hp(near), 17, "and it hurt");
        assert!(!rig.app.world().resource::<CueWait>().in_flight());
        assert_eq!(rig.now(), 100, "and the turn the throw spent goes by");
    }

    #[test]
    fn a_thrown_knife_strikes_the_first_body_in_its_way_and_lies_at_its_feet() {
        let mut rig = Rig::new();
        let knives = rig.knives(3);
        let (near, far) = (rig.mark(2), rig.mark(4));

        let events = rig.throw(knives, 4);
        let [ItemEvent::Thrown { actor, item, at, struck, .. }] = events.as_slice() else { panic!("one throw: {events:?}") };
        assert_eq!((*actor, *at, *struck), (rig.player, Position(rig.start.offset(2, 0)), Some(near)), "the near one was in the way");
        assert_eq!((rig.hp(near), rig.hp(far)), (17, 20), "and took the knife");
        assert_ne!(*item, knives, "one left the stack as a thing of its own");
        assert_eq!(rig.app.world().get::<Stack>(*item).map(|s| s.count), Some(1));
        assert_eq!(rig.app.world().get::<Stack>(knives).map(|s| s.count), Some(2), "and two stay in hand");
        assert!(rig.app.world().get::<Inventory>(rig.player).unwrap().contains(knives));
        assert_eq!(rig.app.world().get::<Name>(*item).map(|n| n.as_str()), Some("knife"), "it is still a knife");
        assert_eq!(rig.now(), 100, "a throw is one action");
    }

    /// Someone of a third side, neutral to both and spared by the
    /// player's, `dx` east of the player.
    fn spared(rig: &mut Rig, dx: i32) -> Entity {
        let side = atglyph_rules::FactionId::from_raw(2);
        let rules = std::mem::take(&mut *rig.app.world_mut().resource_mut::<crate::combat::CombatRules>());
        rig.app.insert_resource(rules.spares(rig.sides.ours, side));
        let e = rig.app.world_mut().spawn((Actor, Blocks, Position(rig.start.offset(dx, 0)), Health::full(20), Faction(side))).id();
        rig.app.update();
        e
    }

    /// A thing thrown or launched by a side flies past one it spares as if
    /// nobody stood there, and strikes the foe behind; aimed at one it
    /// spares, it comes down at their feet and strikes nobody.
    #[test]
    fn a_missile_flies_past_a_spared_actor_and_strikes_what_is_behind() {
        let mut rig = Rig::new();
        let knives = rig.knives(3);
        let near = spared(&mut rig, 2);
        let far = rig.mark(4);

        let events = rig.throw(knives, 4);
        let [ItemEvent::Thrown { at, struck, .. }] = events.as_slice() else { panic!("one throw: {events:?}") };
        assert_eq!((*at, *struck), (Position(rig.start.offset(4, 0)), Some(far)), "past the spared one to the foe");
        assert_eq!((rig.hp(near), rig.hp(far)), (20, 17));

        rig.reach(4, 0);
        let arrow = rig.missile(7);
        rig.launcher(7, true);
        let events = rig.throw(arrow, 4);
        let [ItemEvent::Thrown { struck, .. }] = events.as_slice() else { panic!("one launch: {events:?}") };
        assert_eq!(*struck, Some(far), "a launched one too");
        assert_eq!((rig.hp(near), rig.hp(far)), (20, 14));

        let events = rig.throw(knives, 2);
        let [ItemEvent::Thrown { at, struck, .. }] = events.as_slice() else { panic!("one throw: {events:?}") };
        assert_eq!((*at, *struck), (Position(rig.start.offset(2, 0)), None), "aimed at the spared one, it lies at their feet");
        assert_eq!(rig.hp(near), 20);
    }

    /// What bursts where a thing a side threw comes down lands on nobody
    /// that side spares, and on everyone else it catches.
    #[test]
    fn a_burst_where_a_sparing_sides_throw_comes_down_passes_over_whom_it_spares() {
        let mut rig = Rig::new();
        let grenades = rig.grenades(1);
        let near = spared(&mut rig, 3);
        let far = rig.mark(4);
        rig.throw(grenades, 4);
        assert_eq!((rig.hp(near), rig.hp(far)), (20, 16));
    }

    #[test]
    fn a_throw_falls_short_of_a_wall_and_lands_at_the_end_of_its_reach() {
        let mut rig = Rig::new();
        let knives = rig.knives(2);
        rig.app.world_mut().resource_mut::<WorldMap>().set_tile(rig.start.offset(3, 0), TileId(1));
        rig.app.update();
        let events = rig.throw(knives, 5);
        assert!(
            matches!(events.as_slice(), [ItemEvent::Thrown { at, struck: None, .. }] if *at == Position(rig.start.offset(2, 0))),
            "short of the wall: {events:?}"
        );

        rig.app.world_mut().resource_mut::<WorldMap>().set_tile(rig.start.offset(3, 0), TileId(2));
        rig.app.update();
        let last = rig.app.world().get::<Inventory>(rig.player).unwrap().items[0];
        let events = rig.throw(last, 7);
        assert!(
            matches!(events.as_slice(), [ItemEvent::Thrown { at, item, .. }] if *at == Position(rig.start.offset(5, 0)) && *item == last),
            "at its reach, and the last one is the stack itself: {events:?}"
        );
        assert!(rig.app.world().get::<Inventory>(rig.player).unwrap().items.is_empty(), "the hand is empty");
    }

    #[test]
    fn a_throw_of_nothing_carried_or_at_your_own_feet_is_refused_for_free() {
        let mut rig = Rig::new();
        let knives = rig.knives(2);
        assert!(rig.throw(knives, 0).is_empty(), "not at your own feet");
        let lying = rig.app.world_mut().spawn((Item, Position(rig.start.offset(1, 0)), Throwable::new(Some(3), None))).id();
        assert!(rig.throw(lying, 3).is_empty(), "not what lies on the ground");
        let stone = rig.app.world_mut().spawn(Item).id();
        rig.app.world_mut().get_mut::<Inventory>(rig.player).unwrap().items.push(stone);
        assert!(rig.throw(stone, 3).is_empty(), "not what was never made to be thrown");
        assert_eq!(rig.now(), 0);
    }

    #[test]
    fn what_the_dead_carried_falls_where_they_died() {
        let mut rig = Rig::new();
        let mark = rig.mark(2);
        let purse = rig.app.world_mut().spawn(Item).id();
        rig.app.world_mut().entity_mut(mark).insert(Inventory { items: vec![purse] });
        rig.app.world_mut().write_message(DamageEvent::new(mark, Hit::by(rig.player, rig.sides.kind, 99)));
        rig.app.world_mut().write_message(Intent::new(rig.player, crate::turn::Wait));
        rig.app.update();
        assert_eq!(rig.app.world().get::<Position>(purse).map(|p| p.0), Some(rig.start.offset(2, 0)), "it lies where its carrier fell");
        assert_eq!(rig.app.world().get::<OnMap>(purse).map(|m| m.0), Some(rig.app.world().resource::<WorldMap>().current()));
    }

    /// Every cell gas was released on, heard by a reader, since a headless
    /// app may swap its message buffers before a test can peek at them.
    #[derive(Resource, Default)]
    struct Released(Vec<Point>);

    fn hear_releases(mut releases: MessageReader<crate::gas::Release>, mut heard: ResMut<Released>) {
        heard.0.extend(releases.read().map(|r| r.at));
    }

    /// A flask in the player's bag whose landing, over a burst of one, puts
    /// `marked` on whoever the throw struck when `struck` and on everyone
    /// under it when not, and gives off mist where it came to rest; struck
    /// for 1 when `strike` and for nothing when not; with both registered
    /// and every release heard.
    fn flask_of(rig: &mut Rig, strike: bool, struck: bool) -> (Entity, atglyph_rules::StatusId) {
        // Once, however many flasks the test makes.
        if !rig.app.world().contains_resource::<Released>() {
            let mut registries = rig.app.world_mut().resource_mut::<crate::registries::Registries>();
            registries.statuses = atglyph_rules::Registry::from_defs(vec![atglyph_rules::StatusDef::new("marked")]).unwrap();
            registries.gases = atglyph_rules::Registry::from_defs(vec![atglyph_rules::GasDef::new("mist")]).unwrap();
            rig.app
                .add_effect::<crate::effects::Emit>()
                .add_message::<crate::gas::Release>()
                .init_resource::<Released>()
                .add_systems(PostUpdate, hear_releases);
        }
        let lands = format!(
            r#"[(on: "land", area: Burst(radius: 1), struck: {struck}, effects: [
            (kind: "Inflict", args: (status: "marked", turns: 10)),
            (kind: "Emit", args: (gas: "mist", amount: 100)),
        ])]"#
        );
        let triggers = {
            let specs: Vec<atglyph_rules::TriggerSpec> = atglyph_rules::Names::new().load_list(&lands).expect("the trigger parses");
            let world = rig.app.world();
            let registries = world.resource::<crate::registries::Registries>();
            let (moments, kinds) = (world.resource::<crate::effects::TriggerKinds>(), world.resource::<crate::effects::EffectKinds>());
            crate::effects::Triggers::build(&specs, &[], moments, kinds, &registries.names()).expect("the trigger builds")
        };
        let marked = rig.app.world().resource::<crate::registries::Registries>().statuses.expect("marked");
        let strike = strike.then_some((rig.sides.kind, DiceRoll::flat(1)));
        let flask = rig.app.world_mut().spawn((Item, Throwable::new(Some(6), strike), triggers, Name::new("flask"))).id();
        rig.app.world_mut().get_mut::<Inventory>(rig.player).unwrap().items.push(flask);
        (flask, marked)
    }

    /// A flask struck for 1 whose landing acts on whoever the throw struck.
    fn flask(rig: &mut Rig) -> (Entity, atglyph_rules::StatusId) {
        flask_of(rig, true, true)
    }

    fn holds(rig: &Rig, who: Entity, status: atglyph_rules::StatusId) -> bool {
        rig.app.world().get::<crate::status::ActiveStatuses>(who).is_some_and(|a| a.has(status))
    }

    /// A landing that answers to whom the throw struck lands on the one it
    /// struck and on nobody else its burst covers, while what it gives off
    /// still goes over every cell of the burst.
    #[test]
    fn a_struck_land_trigger_lands_on_the_one_struck() {
        let mut rig = Rig::new();
        let (flask, marked) = flask(&mut rig);
        let target = rig.mark(3);
        let beside = rig.mark(4);
        rig.throw(flask, 3);
        rig.app.update();
        assert!(holds(&rig, target, marked), "the one it struck is marked");
        assert!(!holds(&rig, beside, marked) && !holds(&rig, rig.player, marked), "and nobody else is, though the burst covers them");
        let released = &rig.app.world().resource::<Released>().0;
        assert!(released.contains(&rig.start.offset(3, 0)) && released.contains(&rig.start.offset(4, 0)), "the mist goes over the burst: {released:?}");
    }

    /// A throw that missed struck nobody, so a landing that answers to whom
    /// it struck lands on nobody, though it came to rest at the feet of the
    /// one it was thrown at; what it gives off still goes where it rests.
    #[test]
    fn a_struck_land_trigger_that_missed_lands_on_nobody() {
        let mut rig = Rig::new();
        rig.app.insert_resource(crate::accuracy::HitRules(Box::new(Never)));
        let (flask, marked) = flask(&mut rig);
        let target = rig.mark(3);
        let events = rig.throw(flask, 3);
        rig.app.update();
        assert!(events.iter().any(|e| matches!(e, ItemEvent::Thrown { struck: None, .. })), "it missed: {events:?}");
        assert!(!holds(&rig, target, marked) && !holds(&rig, rig.player, marked), "so nobody is marked");
        let released = &rig.app.world().resource::<Released>().0;
        assert!(released.contains(&rig.start.offset(3, 0)), "and the mist still goes where it came to rest: {released:?}");
    }

    /// A flask that strikes for nothing but acts on whoever it struck is
    /// aimed at them as a throw that strikes is: rolled to hit, it may
    /// miss, and then lands on nobody; when it hits it lands on the one it
    /// struck and deals them nothing.
    #[test]
    fn a_strikeless_throw_with_a_struck_land_trigger_rolls_to_hit_and_can_miss() {
        let mut rig = Rig::new();
        rig.app.insert_resource(crate::accuracy::HitRules(Box::new(OnlyAt(2))));
        let (flask, marked) = flask_of(&mut rig, false, true);
        let missed = rig.mark(3);
        let events = rig.throw(flask, 3);
        rig.app.update();
        assert!(matches!(events.as_slice(), [ItemEvent::Thrown { struck: None, .. }]), "rolled at three cells, where it never hits: {events:?}");
        assert!(!holds(&rig, missed, marked), "so the one it was thrown at is not marked");
        let (flask, _) = flask_of(&mut rig, false, true);
        let hit = rig.mark(2);
        let events = rig.throw(flask, 2);
        rig.app.update();
        assert!(matches!(events.as_slice(), [ItemEvent::Thrown { struck: Some(who), .. }] if *who == hit), "rolled at two, where it always hits: {events:?}");
        assert!(holds(&rig, hit, marked), "and the one it struck is marked");
        assert_eq!(rig.hp(hit), 20, "dealt nothing, having no strike");
    }

    /// A flask that strikes for nothing and lands on everyone where it
    /// comes down is no attack on anyone: never rolled, it cannot miss.
    #[test]
    fn a_strikeless_throw_without_one_is_never_rolled_as_before() {
        let mut rig = Rig::new();
        rig.app.insert_resource(crate::accuracy::HitRules(Box::new(Never)));
        let (flask, marked) = flask_of(&mut rig, false, false);
        let target = rig.mark(3);
        let events = rig.throw(flask, 3);
        rig.app.update();
        assert!(matches!(events.as_slice(), [ItemEvent::Thrown { struck: Some(who), .. }] if *who == target), "never rolled, so never missed: {events:?}");
        assert!(holds(&rig, target, marked), "and it landed on whoever stood there");
    }
}
