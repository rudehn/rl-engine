//! Statuses on actors: applied by request, ticked by the turn, expired
//! by the clock.
//!
//! The rules crate holds the model: a registered status with stat
//! modifiers and damage per turn, and the instances an actor carries.
//! This module gives every actor a [`StatBlock`] the modifiers land in
//! and an [`ActiveStatuses`] list, resolves [`ApplyStatus`] requests, and on every
//! whole turn ticks the statuses of the actors on the current map,
//! sending their damage through the same pipeline a blow goes through.
//! A status that holds takes its holder's turns: `pass_held_turns`
//! spends each as a wait before its mind or its player is asked. A status
//! that sleeps holds as well, and ends the moment its holder is woken:
//! by harm landing on it (`wake_on_harm`), by a noise it hears, on a
//! chance a turn (`wake_on_noise`), or by a foe close by that it notices
//! (`wake_on_sight`), unless the game shut its eyes ([`SleeperSight`]).
//! `Sleepers` answers who is asleep, which a blow
//! asks before it lands, since a sleeper is unaware of whoever strikes it.
//!
//! What a status lends its holder while it lasts is kept in
//! [`ReactSet::Statuses`](crate::plugin::ReactSet::Statuses), read off
//! what it holds every pass so a status put back by a save does it again
//! with nothing else saved: the side it names (`keep_sides`, with
//! [`SideWas`] the side to go back to), what it resists
//! (`keep_status_resists`, into `StatusResists`), and what the
//! holder's own kind changes while it holds one (`keep_while_holding`,
//! from `WhileHolding`). A status that stumbles turns its holder's
//! chosen step a random open way (`stumble`, on `StumbleRng`). One that
//! falters loses its holder a share of its turns (`pass_held_turns`, on
//! `FalterRng`). One that grapples holds its holder in place while its
//! grappler stands beside it: the move and swap resolvers refuse the
//! holder's own steps and anyone's swap with it, written as [`Grappled`], a
//! mind is offered none, and `end_loose_grapples` ends it the pass its
//! grappler is not there to hold. Going through a way, a leap and a
//! flounder are refused it as a step is.
//! Part of [`CorePlugin`](crate::plugin::CorePlugin): the statuses
//! themselves are content, in [`Registries`], and a game that registers
//! none has nothing to tick, so there is nothing to turn on. Without
//! `Registries` at all nobody is afflicted.

use atglyph_core::turn::BASE_ACTION_COST;
use atglyph_core::{Direction, Point};
use atglyph_rules::faction::stance;
use atglyph_rules::stats::{Modifier, ModifierSource, Op};
use atglyph_rules::{Hit, Relation, Resistances, StatId, Stats, StatusId, Statuses};
use bevy::prelude::*;
use rand::Rng;

use crate::combat::{CombatRules, DamageDealt, DamageEvent, Dead, Faction, Heal};
use crate::components::{Actor, MyTurn, Position, Viewshed};
use crate::places::{MapId, OnMap};
use crate::registries::Registries;
use crate::turn::{Acting, ActionDone, Intent, Step, TurnEnd};
use crate::world::WorldMap;

/// An actor's stats: base values and every modifier from gear, statuses
/// and whatever else the game folds in.
#[derive(Component, Debug, Clone, Default, Deref, DerefMut)]
pub struct StatBlock(pub Stats);

/// The statuses an actor carries.
#[derive(Component, Debug, Clone, Default, Deref, DerefMut)]
pub struct ActiveStatuses(pub Statuses);

/// The statuses an actor can never be given: a put-on of one is refused
/// before it lands, with nothing installed and nothing of its modifiers
/// left behind, and reported as [`StatusEvent::Refused`].
///
/// What a creature is rather than something it wears, so a component
/// beside its statuses rather than a resistance: a resistance takes a
/// share off the damage a status ticks, where an immune actor never holds
/// the status at all, its holds, its modifiers and its turning of sides
/// included.
#[derive(Component, Debug, Clone, Default, PartialEq, Eq)]
pub struct StatusImmunities(pub Vec<StatusId>);

impl StatusImmunities {
    /// Whether `status` can never be put on.
    pub fn covers(&self, status: StatusId) -> bool {
        self.0.contains(&status)
    }
}

/// A request to put a status on an actor. Resolved in
/// [`TurnSet::Resolve`](crate::plugin::TurnSet::Resolve), before damage.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ApplyStatus {
    /// Who.
    pub target: Entity,
    /// Which.
    pub status: StatusId,
    /// For how many whole turns.
    pub turns: u32,
    /// Who did it, for credit on the damage it deals.
    pub by: Option<Entity>,
    /// The worn thing it lasts only while, or `None` for a status that runs
    /// its time whatever is worn.
    ///
    /// Held, it ends through the ordinary [`RemoveStatus`] in the pass its holder
    /// is not wearing that thing, however that came about; see
    /// `end_unworn_statuses`. One landed on
    /// somebody who is not wearing the thing, as an area use reaching a
    /// bystander, ends in the pass after it goes on. A refresh or an
    /// extension by a held request is held by the new thing, and one by an
    /// unheld request stays held by the old, which is why a held refresh
    /// reaching a bystander who already carries the same status unheld
    /// takes their instance over and cures it the very next pass: `held_by`
    /// is meant for a trigger that only ever lands on its own wearer, a
    /// `use` on oneself, not one that reaches an area or a `hit`.
    pub held_by: Option<Entity>,
}

/// A request to take a status off an actor.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemoveStatus {
    /// Who.
    pub target: Entity,
    /// Which.
    pub status: StatusId,
}

/// What happened to a status.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusEvent {
    /// It was put on, and was not on before: it began.
    Applied {
        /// Who.
        target: Entity,
        /// Which.
        status: StatusId,
    },
    /// It was put on again while it was still on: its time refreshed or
    /// extended, or another of it stacked beside the first.
    ///
    /// Apart from [`Applied`](Self::Applied) because a cloud keeps its
    /// status on whoever breathes it by putting it on every turn, and a
    /// reader that tells a status as news tells it when it begins, not
    /// every turn it is kept up. A put-on that changed nothing, a shorter
    /// refresh or an ignored second, is neither.
    Renewed {
        /// Who.
        target: Entity,
        /// Which.
        status: StatusId,
    },
    /// It took a turn from its holder, spent as a wait: a
    /// [`falters`](atglyph_rules::StatusDef::falters) status that came up.
    /// Not written for a status that
    /// [`skips_turns`](atglyph_rules::StatusDef::skips_turns), which takes
    /// every turn and says so once, when it begins.
    Faltered {
        /// Whose turn was lost.
        target: Entity,
        /// Which status took it.
        status: StatusId,
    },
    /// Its time ran out.
    Expired {
        /// Who.
        target: Entity,
        /// Which.
        status: StatusId,
    },
    /// It was taken off.
    Cured {
        /// Who.
        target: Entity,
        /// Which.
        status: StatusId,
    },
    /// It was put on an actor immune to it, and did not land.
    Refused {
        /// Who.
        target: Entity,
        /// Which.
        status: StatusId,
        /// Whether somebody put it on, rather than a cloud breathed or a
        /// thing worn asking for it again every turn: what a narrator tells.
        aimed: bool,
    },
}

/// A move was refused because `by` holds `actor` in place: it carries a
/// status that [`grapples`](atglyph_rules::StatusDef::grapples), put on by
/// `by`, who stands beside it. The move is the actor's own step, swap, way
/// through or leap, or another's swap with it, which would move it as
/// surely. Written by the move and swap resolvers, one for each refusal,
/// for the player and anyone else alike; whether the refusal is told is the
/// narrator's to say.
///
/// A message of its own rather than a reason on [`ActionRefused`](crate::turn::ActionRefused),
/// which is the player's alone: a monster refused a step is charged a
/// wait, and a game may still want to know who held it.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grappled {
    /// Who was held.
    pub actor: Entity,
    /// Who holds it.
    pub by: Entity,
    /// Whose move was refused: `actor` itself, or the one who would have
    /// changed places with it.
    pub mover: Entity,
}

/// Who holds an actor in place, the one rule every resolver of an actor's
/// own movement asks, and the pass that ends a grapple asks too.
///
/// A grapple holds while its grappler is an [`Actor`] with health left, so
/// neither dead, nor killed this pass and not yet taken out, nor remains
/// nor despawned; on the same map as the one it holds; and a step away
/// from it, by [`within_grasp`](atglyph_rules::status::within_grasp).
/// Where each stands is handed in rather than read here, since every
/// resolver that asks already holds the positions it moves, mutably, and
/// a second reader of them would be a conflict Bevy refuses.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Grips<'w, 's> {
    registries: Option<Res<'w, Registries>>,
    statuses: Query<'w, 's, &'static ActiveStatuses>,
    grasp: Grasping<'w, 's>,
}

/// Whether a grappler still holds: the half of [`Grips`] that reads no
/// statuses, for the pass that ends a grapple, which changes them.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Grasping<'w, 's> {
    alive: Query<'w, 's, Option<&'static crate::combat::Health>, With<Actor>>,
    maps: Query<'w, 's, &'static OnMap>,
}

impl Grasping<'_, '_> {
    /// Whether `by` holds `actor`, standing at `at`: alive, on its map and
    /// a step away.
    fn holds(&self, by: Entity, actor: Entity, at: Point, stands_at: impl Fn(Entity) -> Option<Point>) -> bool {
        let map = |e: Entity| self.maps.get(e).map_or(MapId::ZERO, |m| m.0);
        let alive = self.alive.get(by).is_ok_and(|health| health.is_none_or(|h| h.current > 0));
        alive && map(by) == map(actor) && stands_at(by).is_some_and(|there| atglyph_rules::status::within_grasp(at, there))
    }
}

impl Grips<'_, '_> {
    /// Who holds `actor`, standing at `at`, in place, if anyone does: the
    /// first grappler of its statuses that [`holds`](Self::holds) it, where
    /// `stands_at` says where an entity stands, `None` for nowhere.
    pub(crate) fn holder(&self, actor: Entity, at: Point, stands_at: impl Fn(Entity) -> Option<Point>) -> Option<Entity> {
        let registries = self.registries.as_deref()?;
        let statuses = self.statuses.get(actor).ok()?;
        statuses.grapplers(&registries.statuses).find_map(|(_, by)| Entity::try_from_bits(by).filter(|by| self.grasp.holds(*by, actor, at, &stands_at)))
    }
}

/// The grapple check every resolver of an actor's own movement makes
/// before anything else about the move, and the [`Grappled`] it writes for
/// each refusal: one rule, so a step and a swap are held alike.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct HeldInPlace<'w, 's> {
    grips: Grips<'w, 's>,
    told: MessageWriter<'w, Grappled>,
}

impl HeldInPlace<'_, '_> {
    /// Whether `actor`, standing at `at`, is held in place, where
    /// `stands_at` says where an entity stands; when it is, the refusal is
    /// written, and the caller refuses the move as it refuses any.
    pub(crate) fn refuses(&mut self, actor: Entity, at: Point, stands_at: impl Fn(Entity) -> Option<Point>) -> bool {
        self.refuses_for(actor, actor, at, stands_at)
    }

    /// Whether `held`, standing at `at`, is held in place against a move
    /// of `mover`'s that would move it too, a swap with it; when it is, the
    /// refusal is written with both, so the narrator can tell the mover who
    /// holds the other.
    pub(crate) fn refuses_for(&mut self, mover: Entity, held: Entity, at: Point, stands_at: impl Fn(Entity) -> Option<Point>) -> bool {
        let Some(by) = self.grips.holder(held, at, stands_at) else { return false };
        self.told.write(Grappled { actor: held, by, mover });
        true
    }

    /// Whether `actor`, standing at `at`, is held in place, writing nothing:
    /// for a move nobody pressed, as a follower going through behind the
    /// one it follows, which is left behind untold.
    pub(crate) fn holds(&self, actor: Entity, at: Point, stands_at: impl Fn(Entity) -> Option<Point>) -> bool {
        self.grips.holder(actor, at, stands_at).is_some()
    }
}

/// Ends every grapple whose grappler no longer holds its holder: dead,
/// killed this pass, despawned, on another map or no longer a step away,
/// however that came about, a blow, a blink, a shove or a step of the
/// grappler's own. Each status that grapples is asked whole: it ends when
/// none of its instances put on by someone is held by its grappler now, as
/// a cure takes a status off whole. An instance put on by nobody grapples
/// nothing, so a status with only those is left to run its time.
///
/// In [`ReactSet::Statuses`](crate::plugin::ReactSet::Statuses), after the
/// pass's damage, so a grappler killed in a pass frees its holder in that
/// pass, and cured here rather than through a [`RemoveStatus`], which would
/// be read only by the next pass's statuses; its [`StatusEvent::Cured`] is
/// told in the pass it ends, as a sleep woken by harm is.
pub(crate) fn end_loose_grapples(
    registries: Option<Res<Registries>>,
    grasp: Grasping,
    mut holders: Query<(Entity, &mut ActiveStatuses, &mut StatBlock)>,
    positions: Query<&Position>,
    mut events: MessageWriter<StatusEvent>,
) {
    let Some(registries) = registries.as_deref() else { return };
    let stands_at = |e: Entity| positions.get(e).ok().map(|p| p.0);
    for (who, mut statuses, mut stats) in &mut holders {
        let Some(at) = stands_at(who) else { continue };
        let mut loose: Vec<StatusId> = Vec::new();
        let mut held: Vec<StatusId> = Vec::new();
        for (status, by) in statuses.grapplers(&registries.statuses) {
            if Entity::try_from_bits(by).is_some_and(|by| grasp.holds(by, who, at, stands_at)) {
                held.push(status);
            } else if !loose.contains(&status) {
                loose.push(status);
            }
        }
        for status in loose.into_iter().filter(|s| !held.contains(s)) {
            if statuses.0.cure(status, &mut stats.0) {
                events.write(StatusEvent::Cured { target: who, status });
            }
        }
    }
}

/// Who was put to sleep this pass, kept from where the sleep is put on to
/// where harm would wake it, which takes the list.
///
/// A resource the two status systems share rather than the [`ApplyStatus`]s
/// read a second time: a second reader of those would be one more system
/// touching them unordered beside every game system that writes one.
#[derive(Resource, Debug, Default)]
pub struct FellAsleep(Vec<Entity>);

/// Applies and removes statuses as asked, and notes who was put to sleep
/// in [`FellAsleep`]. With no [`Registries`] there is no status to apply.
/// `FellAsleep` is read as optional so the system can run on its own, in a
/// game's test of what it afflicts, with nothing to wake anyone on harm.
pub(crate) fn resolve_afflictions(
    mut afflicts: MessageReader<ApplyStatus>,
    mut cures: MessageReader<RemoveStatus>,
    mut events: MessageWriter<StatusEvent>,
    mut fell: Option<ResMut<FellAsleep>>,
    registries: Option<Res<Registries>>,
    mut actors: Query<(&mut ActiveStatuses, &mut StatBlock, Option<&StatusImmunities>)>,
) {
    let Some(registries) = registries.as_deref() else { return };
    for a in afflicts.read() {
        if actors.get(a.target).is_ok_and(|(_, _, immune)| immune.is_some_and(|i| i.covers(a.status))) {
            events.write(StatusEvent::Refused { target: a.target, status: a.status, aimed: a.by.is_some() && a.held_by.is_none() });
            continue;
        }
        if let Some(fell) = fell.as_deref_mut()
            && registries.statuses.get(a.status).sleeps
        {
            fell.0.push(a.target);
        }
        let Ok((mut statuses, mut stats, _)) = actors.get_mut(a.target) else { continue };
        let by = a.by.map(|e| e.to_bits());
        let began = !statuses.0.has(a.status);
        let changed = match a.held_by {
            Some(item) => statuses.0.apply_held(a.status, a.turns, by, item.to_bits(), &registries.statuses, &mut stats.0),
            None => statuses.0.apply(a.status, a.turns, by, &registries.statuses, &mut stats.0),
        };
        if changed {
            let (target, status) = (a.target, a.status);
            events.write(if began { StatusEvent::Applied { target, status } } else { StatusEvent::Renewed { target, status } });
        }
        // What it lifts comes off as it lands, whether or not it was new.
        if statuses.0.has(a.status) {
            for &lifted in &registries.statuses.get(a.status).lifts {
                if lifted != a.status && statuses.0.cure(lifted, &mut stats.0) {
                    events.write(StatusEvent::Cured { target: a.target, status: lifted });
                }
            }
        }
    }
    for c in cures.read() {
        let Ok((mut statuses, mut stats, _)) = actors.get_mut(c.target) else { continue };
        if statuses.0.cure(c.status, &mut stats.0) {
            events.write(StatusEvent::Cured { target: c.target, status: c.status });
        }
    }
}

/// An afflicted actor as a tick reads it: its statuses, its stats, the map
/// it is on and the cell its rolls are hashed from.
type Ticked = (Entity, &'static mut ActiveStatuses, &'static mut StatBlock, Option<&'static OnMap>, Option<&'static Position>);

/// What a tick writes, and what its dice are hashed from.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Ticking<'w> {
    damage: MessageWriter<'w, DamageEvent>,
    heals: MessageWriter<'w, Heal>,
    events: MessageWriter<'w, StatusEvent>,
    seed: Option<Res<'w, crate::seed::Seed>>,
    clock: Option<Res<'w, crate::turn::Turns>>,
}

/// Once per whole turn, ticks every afflicted actor on the current map:
/// damage over time becomes [`DamageEvent`]s credited to whoever applied
/// the status, a status that mends becomes [`Heal`]s, and what ran out is
/// reported. Dice are rolled from the seed, the turn and the holder's cell,
/// so every holder is dealt the same whatever order they are ticked in.
pub(crate) fn tick_statuses(
    mut ends: MessageReader<TurnEnd>,
    ticking: Ticking,
    registries: Option<Res<Registries>>,
    map: Res<WorldMap>,
    mut actors: Query<Ticked, With<Actor>>,
) {
    let Ticking { mut damage, mut heals, mut events, seed, clock } = ticking;
    let turns = ends.read().count();
    let Some(registries) = registries.as_deref() else { return };
    if turns == 0 {
        return;
    }
    let here = map.current();
    // The turn each of these ends closed, as fire numbers its steps.
    let now = clock.as_deref().map_or(0, |c| u64::from(c.turn_number()));
    let first = (now + 1).saturating_sub(turns as u64);
    for (entity, mut statuses, mut stats, on, at) in &mut actors {
        if on.map(|m| m.0).unwrap_or(MapId::ZERO) != here {
            continue;
        }
        let at = at.map_or(atglyph_core::Point::new(0, 0), |p| p.0);
        for step in 0..turns as u64 {
            let report = statuses.0.tick(&registries.statuses, &mut stats.0);
            // Each tick and mend its own roll, numbered in the holder's
            // order, which a save keeps.
            let roll = |nth: usize, dice| crate::seed::hashed_roll(seed.as_deref(), crate::seed::STATUS_TICK, first + step, at, nth as u64, dice);
            for (nth, t) in report.ticks.into_iter().enumerate() {
                let credit = t.source.and_then(Entity::try_from_bits);
                damage.write(DamageEvent::new(entity, Hit::from_status(credit, t.status, t.kind, roll(nth, t.roll))));
            }
            for (nth, m) in report.mends.into_iter().enumerate() {
                let by = m.source.and_then(Entity::try_from_bits);
                heals.write(Heal { target: entity, amount: roll(nth + 1_000_000, m.roll), by, status: Some(m.status) });
            }
            for status in report.expired {
                events.write(StatusEvent::Expired { target: entity, status });
            }
        }
    }
}

/// Spends the turn of whoever holds it while a status that
/// [`holds`](atglyph_rules::StatusDef::holds) or
/// [`sleeps`](atglyph_rules::StatusDef::sleeps) is on them, as a wait costs,
/// before its mind or its player is asked; and a share of the turns of
/// whoever holds one that [`falters`](atglyph_rules::StatusDef::falters),
/// each lost turn told as [`StatusEvent::Faltered`].
///
/// In [`DecideSet::Sense`](crate::plugin::DecideSet::Sense), where work
/// claims a worker's turns, and for the player as for anyone. The decision
/// is claimed, so its mind is not asked what to do, though what it senses
/// still runs as on any turn it holds, its sight recast and its noticing
/// rolled. The turn is spent here rather than by an intent resolved later,
/// so a key the player pressed finds it spent and comes to nothing
/// whichever stage would have resolved it. Taken whatever claimed the
/// decision first, so a worker caught at its work loses the turn rather
/// than working it.
///
/// A falter is rolled once a turn, on [`FalterRng`], not once a pass: a
/// player's turn is held over the frames it waits for a key, and a turn
/// whose action something else claimed first is not spent here. So the
/// roll is remembered on its holder, [`Steadied`] for a turn kept and
/// [`LostTurn`] for one lost and not yet taken, until that turn is over:
/// `forget_falter_rolls` takes both off the moment its `MyTurn` goes, so
/// no wait between passes, a cue held over frames among them, can carry a
/// roll into the next turn.
///
/// A sleeper senses less than that. Its sight is recast, but it notices
/// only within [`SLEEPER_REACH`](atglyph_rules::SLEEPER_REACH), by its chance
/// and never by its certain radius, so a hider can stand over it; what it
/// notices there, or a foe that does not hide in its sight there, wakes it
/// ([`wake_on_sight`]), unless the game shut its eyes ([`SleeperSight`]).
/// It hears what anyone hears, and a noise it hears may wake it; harm
/// landing on it wakes it whenever it lands.
pub(crate) fn pass_held_turns(
    mut acting: ResMut<Acting>,
    mut spent: MessageWriter<ActionDone>,
    registries: Option<Res<Registries>>,
    mut falter: Faltering,
    holders: HeldTurns,
) {
    let Faltering { events, rng, commands } = &mut falter;
    let Some(registries) = registries.as_deref() else { return };
    for (actor, statuses, steadied, remembered) in &holders {
        let mut lost = None;
        if statuses.taking_turns(&registries.statuses).is_none() {
            let Some((status, pct)) = statuses.falters(&registries.statuses) else { continue };
            if steadied {
                continue;
            }
            if let Some(LostTurn(status)) = remembered {
                lost = Some(*status);
            } else {
                if pct < 100 {
                    let rng = &mut rng.as_deref_mut().expect("a status that stumbles or falters draws from the run's seed, which CorePlugin asks for").0;
                    if rng.random_range(0..100) >= pct {
                        commands.entity(actor).insert(Steadied);
                        continue;
                    }
                }
                lost = Some(status);
            }
        }
        acting.claim_decision(actor);
        if acting.claim_action(actor) {
            spent.write(ActionDone { actor, cost: BASE_ACTION_COST, pace: crate::turn::Pace::Other });
            if let Some(status) = lost {
                events.write(StatusEvent::Faltered { target: actor, status });
            }
        } else if let Some(status) = lost.filter(|_| remembered.is_none()) {
            commands.entity(actor).insert(LostTurn(status));
        }
    }
}

/// Whoever holds the turn, with their statuses and what is remembered of
/// their falter roll for it.
type HeldTurns<'w, 's> = Query<'w, 's, (Entity, &'static ActiveStatuses, Has<Steadied>, Option<&'static LostTurn>), With<MyTurn>>;

/// What a holder's lost turns are rolled and told with: the stream, the
/// event, and the commands that remember a roll.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Faltering<'w, 's> {
    events: MessageWriter<'w, StatusEvent>,
    rng: Option<ResMut<'w, FalterRng>>,
    commands: Commands<'w, 's>,
}

/// Marks a holder of a [`falters`](atglyph_rules::StatusDef::falters)
/// status whose roll for the turn it holds came up kept, until that turn is
/// over, so a player waiting for a key is rolled for once a turn rather
/// than once a frame. Not saved: a turn loaded mid-wait is rolled again.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct Steadied;

/// Marks a holder whose roll for the turn it holds came up lost, by this
/// status, in a pass where something else had already claimed its action:
/// the turn is taken, and told, the next pass it can be, rather than rolled
/// for again. Not saved, as [`Steadied`] is not.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct LostTurn(StatusId);

/// Forgets a holder's falter roll the moment its turn ends, by an observer
/// on `MyTurn` going rather than by reading the removals in the next pass:
/// a removal is kept for two frames, and a cue may hold the turns longer.
pub(crate) fn forget_falter_rolls(ended: On<Remove, MyTurn>, mut commands: Commands) {
    commands.entity(ended.entity).try_remove::<(Steadied, LostTurn)>();
}

/// Who is asleep: holding a status that [`sleeps`](atglyph_rules::StatusDef::sleeps).
///
/// Read off the statuses as they are now rather than kept in a marker
/// component beside them, so a sleeper woken by the blow of one pass is
/// awake to the blow of the next, whichever stage of a pass asks. Nobody is
/// asleep in a game with no [`Registries`].
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Sleepers<'w, 's> {
    registries: Option<Res<'w, Registries>>,
    statuses: Query<'w, 's, &'static ActiveStatuses>,
}

impl Sleepers<'_, '_> {
    /// Whether `actor` is asleep.
    pub(crate) fn asleep(&self, actor: Entity) -> bool {
        let Some(registries) = self.registries.as_deref() else { return false };
        self.statuses.get(actor).is_ok_and(|s| s.sleeping(&registries.statuses).is_some())
    }
}

/// Whether a sleeper's eyes are open to what stands around it: a rule of
/// the statuses, which [`CorePlugin`](crate::plugin::CorePlugin) puts in
/// at [`Stirs`](SleeperSight::Stirs) and a game replaces with
/// `app.insert_resource(SleeperSight::Shut)`.
///
/// A resource rather than a part of stealth's rule, because a sleeper wakes
/// on sight with or without stealth (`wake_on_sight`); and rather than a
/// part of the sleeping status, because it is how a game's sleep works, not
/// one sleep's flavour. Not saved: it is the game's setup, put back as the
/// app is built.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SleeperSight {
    /// A sleeper notices within its reach and wakes to what it notices or
    /// to a foe close by, as `wake_on_sight` says: the engine's rule
    /// before there was a choice.
    #[default]
    Stirs,
    /// A sleeper's eyes are shut: it notices nobody, forgets what it knew
    /// as it would out of sight, and nothing it sees wakes it, so only harm
    /// landing on it and a sound it hears do.
    Shut,
}

/// Wakes `target`: cures every status on it that sleeps and reports each.
fn wake(target: Entity, statuses: &mut Statuses, stats: &mut Stats, registries: &Registries, events: &mut MessageWriter<StatusEvent>) {
    for status in statuses.wake(&registries.statuses, stats) {
        events.write(StatusEvent::Cured { target, status });
    }
}

/// Wakes whoever harm landed on this pass: a blow, a shot, a throw, a burn
/// or a status ticking, one that armor stopped at nothing included, since
/// it was felt. A miss is not here: it landed nothing, and the noise of the
/// swing is the noise plugin's to carry.
///
/// In [`TurnSet::React`](crate::plugin::TurnSet::React), where a turn's
/// consequences land, so the blow that wakes a sleeper was rolled on a
/// sleeper and lands as on the unaware, and the sleeper's next turn is its
/// own. Its statuses are cured here rather than by a [`RemoveStatus`], which would
/// not be read until the next pass's statuses resolve.
///
/// Two harms wake nobody. A sleeping status's own tick: a sleep that also
/// bites would otherwise cure itself the first turn it bit. And harm that
/// lands in the pass the sleep was put on: a dart that wounds and sends to
/// sleep is one landing, its sleep resolved before its harm, and woken by
/// its own wound it never slept at all. Who was put to sleep this pass is
/// [`FellAsleep`], taken here so the next pass starts it empty.
pub(crate) fn wake_on_harm(
    mut dealt: MessageReader<DamageDealt>,
    mut fell: ResMut<FellAsleep>,
    mut events: MessageWriter<StatusEvent>,
    registries: Option<Res<Registries>>,
    mut actors: Query<(&mut ActiveStatuses, &mut StatBlock)>,
) {
    let fresh = std::mem::take(&mut fell.0);
    let Some(registries) = registries.as_deref() else { return };
    let sleeps = |status: StatusId| registries.statuses.get(status).sleeps;
    for d in dealt.read() {
        if !atglyph_rules::status::wakes_from_harm(d.hit.status.is_some_and(sleeps), fresh.contains(&d.target)) {
            continue;
        }
        let Ok((mut statuses, mut stats)) = actors.get_mut(d.target) else { continue };
        wake(d.target, &mut statuses.0, &mut stats.0, registries, &mut events);
    }
}

/// Wakes a sleeper that heard a noise this pass, which is a noise that
/// reached it with at least its [`Hearing`](crate::noise::Hearing)
/// threshold left on it, on [`NoiseRules::wake_pct`](crate::noise::NoiseRules::wake_pct)
/// a turn; a sleeper with no hearing sleeps through any noise. It wakes
/// with the sound in mind, as anyone who heard it, and goes to look.
///
/// One roll a whole turn of the clock, [`WakeRolls`] keeping who has rolled
/// this turn, so a turn of many passes and many blows is one chance and not
/// one a sound; rolled in the order the noise plugin tells its listeners,
/// which is where they stand, so the stream's draws do not depend on how
/// the world is numbered. One that sleeps on forgets what it heard: it
/// heard it in its sleep, and is not on its way to look, which is what a
/// remembered sound would say to the minds and to a panel.
///
/// Added by the [`NoisePlugin`](crate::noise::NoisePlugin), whose message
/// it reads and which only it may register, in
/// [`TurnSet::Listen`](crate::plugin::TurnSet::Listen) after the noise is
/// heard; cured directly for the reason [`wake_on_harm`] is. Nobody is
/// asleep in a game with noise and no statuses.
pub(crate) fn wake_on_noise(
    mut heard: MessageReader<crate::noise::NoiseHeard>,
    mut events: MessageWriter<StatusEvent>,
    registries: Option<Res<Registries>>,
    mut chance: WakeChance,
    mut actors: Query<(&mut ActiveStatuses, &mut StatBlock, Option<&mut crate::noise::Heard>)>,
) {
    let Some(registries) = registries else { return };
    for h in heard.read() {
        let Ok((mut statuses, mut stats, memory)) = actors.get_mut(h.listener) else { continue };
        if statuses.sleeping(&registries.statuses).is_none() {
            continue;
        }
        // A sleep too deep for sound draws no roll, so a deep sleeper
        // changes nobody else's.
        if statuses.sleeping_lightly(&registries.statuses) && chance.wakes(h.listener) {
            for status in statuses.rouse(&registries.statuses, &mut stats.0) {
                events.write(StatusEvent::Cured { target: h.listener, status });
            }
        }
        if statuses.sleeping(&registries.statuses).is_some()
            && let Some(mut memory) = memory
        {
            memory.0 = atglyph_rules::ai::awareness::Awareness::Unaware;
        }
    }
}

/// Everything a sleeper's roll to wake to a sound reads: the rule, the
/// clock it rolls once a turn of, who has rolled this turn, and the stream.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct WakeChance<'w> {
    rules: Res<'w, crate::noise::NoiseRules>,
    turns: Res<'w, crate::turn::Turns>,
    rolled: ResMut<'w, WakeRolls>,
    rng: Option<ResMut<'w, WakeRng>>,
}

impl WakeChance<'_> {
    /// Whether `sleeper`, which heard something, wakes to it: only on its
    /// first roll this turn, and then on the rule's chance.
    fn wakes(&mut self, sleeper: Entity) -> bool {
        let Self { rules, turns, rolled, rng } = self;
        rolled.first(turns.turn_number(), sleeper)
            && atglyph_rules::ai::hearing::wakes_to_sound(rules.wake_pct, || {
                rng.as_deref_mut()
                    .expect("a sleeper waking to a sound on a chance draws from the run's seed, which NoisePlugin asks for")
                    .0
                    .random_range(0..100)
            })
    }
}

/// Which sleepers have rolled to wake to a sound this turn of the clock, so
/// each rolls once a turn whatever the turn held.
///
/// Only this turn's, cleared as the next begins: a handful of entities at
/// most, so a list. Put back as a run ends, so a sleeper of the next run
/// numbered as one of the last is not taken to have rolled.
///
/// Transient, not saved, as what a listener has heard is not: a game loaded
/// part way through a turn starts that turn with no one rolled, so a sleeper
/// that rolled before the save may roll once more in it after the load.
#[derive(Resource, Debug, Default)]
pub(crate) struct WakeRolls {
    turn: u32,
    rolled: Vec<Entity>,
}

impl WakeRolls {
    /// Whether `sleeper` has yet to roll in `turn`, noting that it now has.
    fn first(&mut self, turn: u32, sleeper: Entity) -> bool {
        if self.turn != turn {
            self.turn = turn;
            self.rolled.clear();
        }
        if self.rolled.contains(&sleeper) {
            return false;
        }
        self.rolled.push(sleeper);
        true
    }
}

/// A sleeper holding the turn.
type Sleeper = (
    Entity,
    &'static Position,
    Option<&'static Faction>,
    Option<&'static Viewshed>,
    Option<&'static crate::stealth::Aware>,
    Option<&'static OnMap>,
    &'static mut ActiveStatuses,
    &'static mut StatBlock,
);
/// Anyone it might wake to.
type Stirring = (Entity, &'static Position, &'static Faction, Option<&'static OnMap>, Has<crate::stealth::Hides>, Has<crate::stealth::Unseen>);

/// Wakes the sleeper holding the turn if it notices a foe within
/// [`SLEEPER_REACH`](atglyph_rules::SLEEPER_REACH), or, under stealth's
/// by-range rule, anything it notices.
///
/// A foe is whoever the faction matrix calls hostile, standing on its map
/// within that reach, in its sight and not unseen. One that hides from a
/// sleeper that keeps an [`Aware`](crate::stealth::Aware), while stealth
/// runs, wakes it only once it has been noticed, which
/// [`update_awareness`](crate::stealth::update_awareness) rolls for a
/// sleeper by chance alone and only within the reach; any other it wakes to
/// on sight, as it would see them awake. A sleeper with no sight wakes only
/// to harm and noise.
///
/// By range, a sleeper that notices by the rule, one keeping an `Aware`
/// with a subject that hides, has no reach and no foe: it noticed by the
/// subject's own range, which is limit enough, and whatever it judges and
/// noticed wakes it, a neutral as surely as a foe. Which is which is asked
/// of stealth's rule, so the two rules share this one function. One that
/// notices by no rule, the player or a sleeper with no mind, wakes on
/// sight under either rule as without stealth: to a foe within the reach.
///
/// Under [`SleeperSight::Shut`] nothing wakes it here, under either rule
/// or none: its eyes are shut.
///
/// In [`DecideSet::Notice`](crate::plugin::DecideSet::Notice), after the
/// noticing, on the sleeper's own turn, which
/// [`pass_held_turns`] has already spent: waking takes the turn it happens
/// in, and the next is its own.
pub(crate) fn wake_on_sight(
    mut sleepers: Query<Sleeper, With<MyTurn>>,
    others: Query<Stirring, (With<Actor>, Without<Dead>)>,
    rules: Option<Res<CombatRules>>,
    stealth: crate::stealth::StealthRunning,
    eyes: Res<SleeperSight>,
    registries: Option<Res<Registries>>,
    mut events: MessageWriter<StatusEvent>,
) {
    if *eyes == SleeperSight::Shut {
        return;
    }
    let (Some(rules), Some(registries)) = (rules.as_deref(), registries.as_deref()) else { return };
    let rule = stealth.rule();
    for (sleeper, pos, faction, sight, aware, on, mut statuses, mut stats) in &mut sleepers {
        let (Some(mine), Some(sight)) = (faction, sight) else { continue };
        if statuses.sleeping(&registries.statuses).is_none() {
            continue;
        }
        let map = on.map(|m| m.0).unwrap_or(MapId::ZERO);
        let stirs = others.iter().any(|(other, at, theirs, other_on, hides, unseen)| {
            let in_sight = other != sleeper && !unseen && other_on.map(|m| m.0).unwrap_or(MapId::ZERO) == map && sight.can_see(at.0);
            let distance = atglyph_core::geometry::chebyshev(pos.0, at.0);
            let relation = stance(Some(&rules.factions), Some(mine.0), Some(theirs.0));
            in_sight
                && match aware {
                    // It notices by stealth's rule: what it noticed wakes it,
                    // within the reach and of the relations the rule says.
                    Some(aware) if hides && stealth.get() => {
                        aware.knows(other) && rule.sleeper_reach().is_none_or(|reach| distance <= reach) && rule.judges(relation)
                    }
                    // It sees on sight: a foe within the reach, whichever rule runs.
                    _ => distance <= atglyph_rules::SLEEPER_REACH && relation == Some(Relation::Hostile),
                }
        });
        if stirs {
            wake(sleeper, &mut statuses.0, &mut stats.0, registries, &mut events);
        }
    }
}

/// The side a holder fought for before a status put it on another, kept
/// while any status naming a side is on it and given back the pass the
/// last ends.
///
/// Public, and saved, because what a holder goes back to is nowhere else
/// once its [`Faction`] is the status's: a game writing down which side a
/// body is on reads this in place of the faction while it is here.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SideWas(pub Faction);

/// Takes every status off `who` at once, as though none had been put on:
/// what each lent its stats, and what its kind's rule changes while it
/// holds one, come off, the side one turned it to is given back, and what
/// the passes keep of them goes. Nothing is told, since nothing ran out or
/// was cured.
///
/// For a body that rises, whose twin keeps the statuses it died with: a
/// continued run's twin is taken from a body made alive again, with none,
/// so an unsaved run's rise stands up with none too. Not part of
/// [`revive`](crate::remains::revive), which stands a game's revived actor
/// up exactly as it died.
pub(crate) fn strip(world: &mut World, who: Entity) {
    let Ok(mut held) = world.get_entity_mut(who) else { return };
    if let Some(mut statuses) = held.take::<ActiveStatuses>() {
        let mut stats = held.take::<StatBlock>().unwrap_or_default();
        let ids: Vec<StatusId> = statuses.iter().map(|s| s.id).collect();
        for id in ids {
            statuses.0.cure(id, &mut stats.0);
        }
        for (status, _) in held.get::<WhileHolding>().map(|r| r.0.clone()).unwrap_or_default() {
            stats.0.remove_source(ModifierSource::Holding(status));
        }
        held.insert((statuses, stats));
    }
    if let Some(SideWas(side)) = held.take::<SideWas>() {
        held.insert(side);
    }
    held.remove::<(StatusResists, Steadied, LostTurn)>();
}

/// Keeps every holder of a status that names a
/// [`side`](atglyph_rules::StatusDef::side) on that side, and puts each back on
/// the side it was on, its [`SideWas`], the pass the last such status
/// ends.
///
/// Turned once, when the status comes on: a holder some other rule moves
/// while it lasts is left where that rule put it until the status ends.
/// The faction matrix is read live by every mind and every blow, so the
/// side is the whole of it; who is hostile to whom stays the game's. A
/// holder put back by a save, its status asked for again, is turned again
/// here from whatever side it was given back.
pub(crate) fn keep_sides(
    mut commands: Commands,
    registries: Option<Res<Registries>>,
    mut bodies: Query<(Entity, &ActiveStatuses, &mut Faction, Option<&SideWas>)>,
) {
    let Some(registries) = registries.as_deref() else { return };
    for (body, held, mut faction, was) in &mut bodies {
        let Some((side, kept)) = atglyph_rules::status::side_change(held.side(&registries.statuses), faction.0, was.map(|w| w.0.0)) else { continue };
        *faction = Faction(side);
        match kept {
            Some(kept) => commands.entity(body).insert(SideWas(Faction(kept))),
            None => commands.entity(body).remove::<SideWas>(),
        };
    }
}

/// What a holder resists because of the statuses on it, kept by
/// [`keep_status_resists`] and added to its own and its gear's by
/// [`Loadout::resistances`](crate::combat::Loadout::resistances).
///
/// Its own component rather than written into the holder's
/// [`Resists`](crate::combat::Resists), so taking it off is exact whatever
/// else changed those. Kept once a pass rather than read live from the
/// statuses where a blow is weighed: a status takes hold where the pass's
/// consequences land, after its damage, so a draught and a burn landed in
/// one pass are weighed as things stood before it, and the last tick of a
/// burn is resisted by a ward running out in the same pass.
#[derive(Component, Debug, Clone, Default, PartialEq)]
pub(crate) struct StatusResists(pub Resistances);

/// Keeps every holder's [`StatusResists`] at what its statuses
/// [`resist`](atglyph_rules::StatusDef::resists), and takes it off once they
/// resist nothing. Leaves alone what already reads right.
pub(crate) fn keep_status_resists(
    mut commands: Commands,
    registries: Option<Res<Registries>>,
    bodies: Query<(Entity, &ActiveStatuses, Option<&StatusResists>)>,
) {
    let Some(registries) = registries.as_deref() else { return };
    for (body, held, kept) in &bodies {
        let lent = held.resistances(&registries.statuses);
        let none = lent == Resistances::new();
        match kept {
            Some(_) if none => drop(commands.entity(body).remove::<StatusResists>()),
            Some(kept) if kept.0 == lent => {}
            None if none => {}
            _ => drop(commands.entity(body).insert(StatusResists(lent))),
        }
    }
}

/// What an actor's own kind changes about its stats while it holds a
/// status: for each status, the changes, kept by [`keep_while_holding`].
///
/// The kind's rule rather than the status's, which is why it is on the
/// actor and not on the [`StatusDef`](atglyph_rules::StatusDef): burning halts
/// one kind's mending and nobody else's. Put on from
/// [`ActorParts::while_holding`](crate::parts::ActorParts::while_holding),
/// or by hand.
#[derive(Component, Debug, Clone, Default, PartialEq)]
pub(crate) struct WhileHolding(pub Vec<(StatusId, Vec<(StatId, Op)>)>);

/// Puts each [`WhileHolding`] change on its actor's stats while it holds
/// the status, under [`ModifierSource::Holding`], and takes them off the pass it
/// no longer does.
///
/// Read off the stats as they stand rather than a marker beside them, so
/// a status put back by a save puts its changes back with nothing else
/// saved. Only the living: a body that keeps its kind's rule is not kept.
pub(crate) fn keep_while_holding(mut bodies: Query<(&WhileHolding, &ActiveStatuses, &mut StatBlock), With<Actor>>) {
    for (rule, held, mut stats) in &mut bodies {
        for (status, changes) in &rule.0 {
            let source = ModifierSource::Holding(*status);
            let on = stats.0.modifiers().iter().any(|m| m.source == source);
            match (held.has(*status), on) {
                (true, false) => {
                    for (stat, op) in changes {
                        stats.0.add(Modifier::new(*stat, *op, source));
                    }
                }
                (false, true) => drop(stats.0.remove_source(source)),
                _ => {}
            }
        }
    }
}

/// The draws a sleeper's waking to a sound is rolled from: a stream of the
/// run's own, so a sleeper stirring never shifts a blow's roll or a
/// stumble. Derived by the [`NoisePlugin`](crate::noise::NoisePlugin), whose
/// rule it rolls.
pub(crate) type WakeRng = crate::seed::RunRng<WakeDomain>;

/// The domain [`WakeRng`] draws under.
pub(crate) struct WakeDomain;

impl crate::seed::StreamDomain for WakeDomain {
    const DOMAIN: atglyph_core::SeedDomain = crate::seed::NOISE_WAKE;
}

/// The draws a stumbling holder's steps are turned by: a stream of the
/// run's own, so a stumble never shifts a blow's roll or a cloud's spread.
pub(crate) type StumbleRng = crate::seed::RunRng<StumbleDomain>;

/// The domain [`StumbleRng`] draws under.
pub(crate) struct StumbleDomain;

impl crate::seed::StreamDomain for StumbleDomain {
    const DOMAIN: atglyph_core::SeedDomain = crate::seed::STUMBLE;
}

/// The draws a faltering holder's lost turns are rolled from: a stream of
/// the run's own, so a lost turn never shifts a blow's roll or a stumble.
pub(crate) type FalterRng = crate::seed::RunRng<FalterDomain>;

/// The domain [`FalterRng`] draws under.
pub(crate) struct FalterDomain;

impl crate::seed::StreamDomain for FalterDomain {
    const DOMAIN: atglyph_core::SeedDomain = crate::seed::FALTER;
}

/// Turns a holder's chosen step or bump a random way among those open to
/// it, as often as the keenest status on it that
/// [`stumbles`](atglyph_rules::StatusDef::stumbles) says, the player's walk and
/// a mind's step alike: a walk into someone it did not mean to strike
/// strikes them.
///
/// Among the open ways, cells that can be walked on whoever stands there:
/// a way into a wall would be refused, which for the player costs nothing
/// and would only ask again. A holder walled in on every side steps as it
/// meant to, and no draw is made for it; nor is the percent rolled at a
/// hundred, so a holder that always stumbles spends one draw a step.
///
/// In [`DecideSet::Statuses`](crate::plugin::DecideSet::Statuses), after
/// every mind and the game have decided and before anything resolves, and
/// by rewriting the intent where it stands rather than replacing it, so
/// nothing else that reads it reads the old way. A game whose statuses
/// never stumble draws nothing.
pub(crate) fn stumble(
    mut steps: MessageMutator<Intent<Step>>,
    mut walks: MessageMutator<Intent<crate::bump::Bump>>,
    bodies: Query<(&ActiveStatuses, &Position)>,
    registries: Option<Res<Registries>>,
    map: Res<WorldMap>,
    mut rng: Option<ResMut<StumbleRng>>,
) {
    let Some(registries) = registries.as_deref() else { return };
    let mut way = |who: Entity| {
        let (held, at) = bodies.get(who).ok()?;
        let pct = held.stumbles(&registries.statuses)?;
        let open: Vec<Direction> = Direction::ALL.into_iter().filter(|d| map.is_walkable(at.0 + d.offset())).collect();
        if open.is_empty() {
            return None;
        }
        let rng = &mut rng.as_deref_mut().expect("a status that stumbles or falters draws from the run's seed, which CorePlugin asks for").0;
        atglyph_rules::status::stumble(Some(pct), &open, rng)
    };
    for step in steps.read() {
        if let Some(turned) = way(step.actor) {
            step.action.0 = turned;
        }
    }
    for walk in walks.read() {
        if let Some(turned) = way(walk.actor) {
            walk.action.0 = turned;
        }
    }
}

/// Whether any registered status stumbles or falters: what makes the run's
/// seed a requirement of the statuses, which otherwise draw nothing.
fn any_draws(world: &World) -> bool {
    world.get_resource::<Registries>().is_some_and(|r| r.statuses.iter().any(|(_, def)| def.stumbles.is_some() || def.falters.is_some()))
}

/// Statuses: what is afflicted, what it costs each turn, what cures it,
/// as [`CorePlugin`](crate::plugin::CorePlugin) registers them.
///
/// Ticks go through the damage pipeline, and so land only where the game
/// added combat to apply them; the messages are registered here either
/// way, so a game without combat has statuses that hold and sleep and
/// harm nobody. A sleeper wakes to harm and to a foe close by with this
/// alone, the latter unless [`SleeperSight`] shuts its eyes, and to a noise
/// where the game added the [`NoisePlugin`](crate::noise::NoisePlugin) as
/// well, which wakes it.
///
/// Every [`Actor`] is given an empty [`ActiveStatuses`] and [`StatBlock`] the
/// moment it is spawned, so a monster spawned without them still takes a
/// status rather than silently shrugging it off.
pub(crate) fn build(app: &mut App) {
    use crate::plugin::{DecideSet, ResolveSet, Turn};
    // Before anything spawns, which is when Bevy allows it: `CorePlugin`
    // is the first plugin a game adds.
    app.register_required_components::<Actor, ActiveStatuses>();
    app.register_required_components::<Actor, StatBlock>();
    app.add_message::<ApplyStatus>()
        .add_message::<RemoveStatus>()
        .add_message::<StatusEvent>()
        .add_message::<Grappled>()
        // What a tick deals and mends, and the harm that wakes a sleeper:
        // combat's, which a game without it never resolves.
        .add_message::<DamageEvent>()
        .add_message::<Heal>()
        .add_message::<DamageDealt>()
        .init_resource::<FellAsleep>()
        .init_resource::<SleeperSight>()
        .add_systems(Turn, pass_held_turns.in_set(DecideSet::Sense))
        .add_observer(forget_falter_rolls)
        // After the noticing, which is stealth's and runs only if the
        // game added it; with no stealth there is nothing to be after.
        .add_systems(Turn, wake_on_sight.in_set(DecideSet::Notice).after(crate::stealth::update_awareness))
        .add_systems(Turn, (resolve_afflictions, tick_statuses).chain().in_set(ResolveSet::Effects))
        .add_systems(Turn, wake_on_harm.in_set(crate::plugin::ReactSet::Settle))
        // A grapple ends first, so what it lent is let go in the pass it
        // ends, and before a worn thing puts its statuses on, so the two
        // edits of one pass stand in one order every run.
        .add_systems(
            Turn,
            (end_loose_grapples.before(crate::items::put_on_worn_statuses), keep_sides, keep_status_resists, keep_while_holding)
                .chain()
                .in_set(crate::plugin::ReactSet::Statuses),
        )
        .add_systems(Turn, stumble.in_set(DecideSet::Statuses))
        .add_systems(Turn, perceive_statuses.in_set(crate::plugin::PerceiveSet::Annotate));
    // Derived whenever a seed is given, and asked for only where a status
    // stumbles or falters: a game whose statuses never draw needs no seed
    // for them.
    crate::seed::derive_stream::<StumbleRng>(app);
    crate::seed::derive_stream::<FalterRng>(app);
    crate::plugin::needs_when::<crate::seed::Seed>(
        app,
        "CorePlugin's statuses",
        "`Seed(RunSeed(n))`, which a status that stumbles or falters draws from",
        any_draws,
    );
}

/// Tells the mind holding the turn which statuses it and everyone it sees
/// hold, and which each can never be given: what an effect foreseeing a
/// status reads, so a mind puts no status on one that holds it already or
/// can never hold it.
///
/// Statuses' contribution to the views, in
/// [`PerceiveSet::Annotate`](crate::plugin::PerceiveSet::Annotate), after
/// the roster has filled them.
pub(crate) fn perceive_statuses(mut thinking: ResMut<crate::minds::Thinking>, held: Query<(Option<&ActiveStatuses>, Option<&StatusImmunities>)>) {
    let Some(snapshot) = thinking.snapshot_mut() else { return };
    for view in snapshot.views_mut() {
        let Ok((active, immune)) = held.get(view.id) else { continue };
        view.statuses = active.map(|a| a.0.iter().map(|s| s.id).collect()).unwrap_or_default();
        view.immune_to = immune.map(|i| i.0.clone()).unwrap_or_default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::EngineApp;
    use crate::bump::Bump;
    use crate::combat::{Armor, Attack, CombatRules, DamageStages, Faction, Health, MeleeAttack};
    use crate::components::{Blocks, MyTurn, Player, Position, RevealsMap, Viewshed};
    use crate::minds::{Mind, Perception};
    use crate::noise::{Hearing, MakeNoise, NoisePlugin, NoiseRules, Sounds};
    use crate::state::EngineState;
    use crate::stealth::{Aware, Notice, Stealth, StealthPlugin};
    use crate::testing::headless_app;
    use crate::turn::Wait;
    use crate::turn::{Intent, Turns};
    use crate::work::{WorkKinds, Working};
    use atglyph_core::DiceRoll;
    use atglyph_core::turn::BASE_ACTION_COST;
    use atglyph_core::{Direction, Point, RunSeed};
    use atglyph_rules::ai::awareness::per_observer::NoticeStats;
    use atglyph_rules::ai::hearing::HearingStats;
    use atglyph_rules::ai::hearing::Muffle;
    use atglyph_rules::ai::{Brain, Decision, Tactic, TacticCtx};
    use atglyph_rules::damage::{DamageKind, SubtractArmor};
    use atglyph_rules::faction::FactionDef;
    use atglyph_rules::work::Work;
    use atglyph_rules::{Op, Registry, Stacking, StatDef, StatusDef, UNTIL_CURED};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    #[derive(Resource, Default)]
    struct Heard(Vec<StatusEvent>);

    fn hear(mut events: MessageReader<StatusEvent>, mut heard: ResMut<Heard>) {
        heard.0.extend(events.read().copied());
    }

    /// A status that lifts another takes it off as it lands, reported as
    /// cured, and leaves what it does not name.
    #[test]
    fn a_status_that_lifts_another_takes_it_off_as_it_lands() {
        let mut app = headless_app();
        app.add_plugins((crate::fov::FovPlugin, crate::combat::CombatPlugin));
        let start = crate::testing::ground(&mut app);
        let mut defs = vec![StatusDef::new("webbed"), StatusDef::new("dazed"), StatusDef::new("burning")];
        defs[2].lifts = vec![atglyph_rules::StatusId::from_raw(0)];
        let defs = Registry::from_defs(defs).unwrap();
        let (webbed, dazed, burning) = (defs.expect("webbed"), defs.expect("dazed"), defs.expect("burning"));
        app.insert_resource(CombatRules::new());
        app.insert_resource(DamageStages(Vec::new()));
        app.insert_resource(crate::seed::Seed(RunSeed(5)));
        let facs = Registry::from_defs(vec![FactionDef::new("us")]).unwrap();
        app.insert_resource(Registries { factions: facs, statuses: defs, ..Default::default() });
        let fly = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(6), RevealsMap, Health::full(20))).id();
        app.init_resource::<Heard>().add_systems(PostUpdate, hear);
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
        for status in [webbed, dazed] {
            app.world_mut().write_message(ApplyStatus { target: fly, status, turns: 9, by: None, held_by: None });
        }
        app.update();
        assert!(app.world().get::<ActiveStatuses>(fly).unwrap().has(webbed), "webbed to begin with");
        app.world_mut().write_message(ApplyStatus { target: fly, status: burning, turns: 3, by: None, held_by: None });
        app.update();
        let held = app.world().get::<ActiveStatuses>(fly).unwrap();
        assert!(held.has(burning) && !held.has(webbed) && held.has(dazed), "the web burnt off, the daze did not: {:?}", held.iter().collect::<Vec<_>>());
        assert!(app.world().resource::<Heard>().0.contains(&StatusEvent::Cured { target: fly, status: webbed }));
    }

    /// Every actor's health each turn while two of them hold a status that
    /// ticks `1d3`, spawned in the order given.
    fn health_while_burning(flip: bool) -> Vec<(Point, Vec<i32>)> {
        let mut app = headless_app();
        app.add_plugins((crate::fov::FovPlugin, crate::combat::CombatPlugin));
        let start = crate::testing::ground(&mut app);
        let kinds = Registry::from_defs(vec![DamageKind::new("fire")]).unwrap();
        let defs = Registry::from_defs(vec![StatusDef::new("burning").ticks(kinds.expect("fire"), DiceRoll::new(1, 3))]).unwrap();
        let burning = defs.expect("burning");
        app.insert_resource(CombatRules::new());
        app.insert_resource(DamageStages(Vec::new()));
        app.insert_resource(crate::seed::Seed(RunSeed(5)));
        let facs = Registry::from_defs(vec![FactionDef::new("us")]).unwrap();
        app.insert_resource(Registries { damage_kinds: kinds, factions: facs, statuses: defs, ..Default::default() });
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(6), RevealsMap, Health::full(200))).id();
        let spots = [start + Point::new(2, 0), start + Point::new(0, 2)];
        let order: Vec<Point> = if flip { spots.iter().rev().copied().collect() } else { spots.to_vec() };
        let others: Vec<Entity> = order.iter().map(|at| app.world_mut().spawn((Actor, Blocks, Position(*at), Health::full(200))).id()).collect();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
        for target in others.iter().copied().chain([player]) {
            app.world_mut().write_message(ApplyStatus { target, status: burning, turns: 30, by: None, held_by: None });
        }
        app.update();
        let mut seen: Vec<(Point, Vec<i32>)> = others.iter().chain([&player]).map(|e| (app.world().get::<Position>(*e).unwrap().0, Vec::new())).collect();
        for _ in 0..20 {
            app.world_mut().write_message(Intent::new(player, Wait));
            app.update();
            for (i, e) in others.iter().chain([&player]).enumerate() {
                seen[i].1.push(app.world().get::<Health>(*e).unwrap().current);
            }
        }
        seen.sort_by_key(|(p, _)| (p.y, p.x));
        seen
    }

    /// A status that ticks dice deals within them each turn, both ends
    /// turning up, and deals each actor the same whatever order the actors
    /// were spawned and visited in: the roll is the seed's, the turn's and
    /// the cell's, not a stream's next draw.
    #[test]
    fn a_tick_of_dice_rolls_within_them_the_same_whatever_order_actors_are_ticked_in() {
        let ahead = health_while_burning(false);
        assert_eq!(ahead, health_while_burning(true), "the same seed deals every actor the same");
        for (at, health) in &ahead {
            let lost: Vec<i32> = std::iter::once(200).chain(health.iter().copied()).collect::<Vec<_>>().windows(2).map(|w| w[0] - w[1]).collect();
            assert!(lost.iter().all(|d| (1..=3).contains(d)), "{at:?} lost {lost:?}");
            assert!(lost.contains(&1) && lost.contains(&3), "{at:?}: both ends of 1d3 in {lost:?}");
        }
        assert_ne!(ahead[0].1, ahead[1].1, "two cells roll apart");
    }

    #[test]
    fn a_status_ticks_damage_each_turn_modifies_stats_and_expires() {
        let mut app = headless_app();
        app.add_plugins((crate::fov::FovPlugin, crate::combat::CombatPlugin));
        let start = crate::testing::ground(&mut app);
        let kinds = Registry::from_defs(vec![DamageKind::new("venom")]).unwrap();
        let venom_kind = kinds.expect("venom");
        let facs = Registry::from_defs(vec![FactionDef::new("us")]).unwrap();
        let stats = Registry::from_defs(vec![StatDef::new("armor", 0)]).unwrap();
        let armor_stat = stats.expect("armor");
        let defs = Registry::from_defs(vec![
            StatusDef::new("venom").ticks(venom_kind, 2).stacking(Stacking::Refresh),
            StatusDef::new("hearty").modifies(armor_stat, Op::Add(3)),
        ])
        .unwrap();
        let (venom, hearty) = (defs.expect("venom"), defs.expect("hearty"));
        app.insert_resource(CombatRules::new());
        app.insert_resource(DamageStages(vec![Box::new(SubtractArmor)]));
        app.insert_resource(crate::seed::Seed(RunSeed(5)));
        app.insert_resource(Registries { damage_kinds: kinds, factions: facs, stats: stats.clone(), statuses: defs, ..Default::default() });
        let player = app
            .world_mut()
            .spawn((
                Actor,
                Player,
                Blocks,
                Position(start),
                Viewshed::new(6),
                RevealsMap,
                Health::full(30),
                Armor::flat(0),
                // No `ActiveStatuses` and no `StatBlock`: the plugin gives every
                // actor both, and the statuses below must still land.
            ))
            .id();
        // Every status event, recorded by a reader: when a headless app
        // swaps its message buffers depends on wall time, so peeking at the
        // buffer after an update can miss a message that was written.
        app.init_resource::<Heard>().add_systems(PostUpdate, hear);
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
        app.world_mut().write_message(ApplyStatus { target: player, status: venom, turns: 3, by: None, held_by: None });
        app.world_mut().write_message(ApplyStatus { target: player, status: hearty, turns: 2, by: None, held_by: None });
        app.update();
        {
            let w = app.world();
            assert!(w.get::<ActiveStatuses>(player).unwrap().has(venom));
            assert_eq!(w.get::<StatBlock>(player).unwrap().value(armor_stat, &stats), 3, "hearty's modifier landed");
            assert_eq!(w.get::<Health>(player).unwrap().current, 30, "nothing ticks until a turn passes");
        }
        // Each wait is a whole turn: venom deals 2 for three turns, hearty
        // lasts two.
        for turn in 1..=3u32 {
            assert!(app.world().get::<MyTurn>(player).is_some());
            app.world_mut().write_message(Intent::new(player, Wait));
            app.update();
            assert_eq!(app.world().resource::<Turns>().turn_number(), turn);
            assert_eq!(app.world().get::<Health>(player).unwrap().current, 30 - 2 * turn as i32, "turn {turn}");
        }
        let w = app.world();
        assert!(!w.get::<ActiveStatuses>(player).unwrap().has(venom), "venom ran out");
        assert!(!w.get::<ActiveStatuses>(player).unwrap().has(hearty));
        assert_eq!(w.get::<StatBlock>(player).unwrap().value(armor_stat, &stats), 0, "hearty's modifier left with it");
        let expired = &w.resource::<Heard>().0;
        assert!(expired.contains(&StatusEvent::Expired { target: player, status: venom }), "{expired:?}");
    }

    /// A status put on is `Applied` when it begins and `Renewed` when it is
    /// put on again while still on, refreshed longer or extended; a refresh
    /// no longer than what is left changes nothing and says nothing. So a
    /// reader tells a status beginning from one a cloud keeps up.
    #[test]
    fn a_status_begun_is_applied_one_kept_up_is_renewed_and_one_that_changed_nothing_is_neither() {
        let mut app = headless_app();
        app.add_plugins((crate::fov::FovPlugin, crate::combat::CombatPlugin));
        let start = crate::testing::ground(&mut app);
        crate::testing::two_sides(&mut app);
        let defs = Registry::from_defs(vec![StatusDef::new("dazed"), StatusDef::new("bleeding").stacking(Stacking::Extend)]).unwrap();
        let (dazed, bleeding) = (defs.expect("dazed"), defs.expect("bleeding"));
        app.world_mut().resource_mut::<Registries>().statuses = defs;
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(6), RevealsMap, Health::full(30))).id();
        app.init_resource::<Heard>().add_systems(PostUpdate, hear);
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
        for (status, turns) in [(dazed, 3), (dazed, 5), (dazed, 2), (bleeding, 2), (bleeding, 2)] {
            app.world_mut().write_message(ApplyStatus { target: player, status, turns, by: None, held_by: None });
            app.update();
        }
        let target = player;
        assert_eq!(
            app.world().resource::<Heard>().0,
            [
                StatusEvent::Applied { target, status: dazed },
                StatusEvent::Renewed { target, status: dazed },
                StatusEvent::Applied { target, status: bleeding },
                StatusEvent::Renewed { target, status: bleeding },
            ],
            "begun, refreshed longer, refreshed shorter for nothing, begun, extended"
        );
    }

    /// An actor immune to a status is never given it: no instance, none of
    /// its modifiers, and the put-on reported as refused, so a narrator can
    /// say it had no effect. A status it is not immune to lands as ever.
    #[test]
    fn an_immune_actor_refuses_the_status_and_keeps_no_modifiers() {
        let mut app = headless_app();
        app.add_plugins((crate::fov::FovPlugin, crate::combat::CombatPlugin));
        let start = crate::testing::ground(&mut app);
        crate::testing::two_sides(&mut app);
        let stats = Registry::from_defs(vec![StatDef::new("speed", 0)]).unwrap();
        let speed = stats.expect("speed");
        let defs = Registry::from_defs(vec![StatusDef::new("slowed").modifies(speed, Op::Add(-50)), StatusDef::new("dazed")]).unwrap();
        let (slowed, dazed) = (defs.expect("slowed"), defs.expect("dazed"));
        {
            let mut registries = app.world_mut().resource_mut::<Registries>();
            registries.stats = stats;
            registries.statuses = defs;
        }
        let player = app
            .world_mut()
            .spawn((Actor, Player, Blocks, Position(start), Viewshed::new(6), RevealsMap, Health::full(30), StatusImmunities(vec![slowed])))
            .id();
        app.init_resource::<Heard>().add_systems(PostUpdate, hear);
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
        for status in [slowed, dazed] {
            app.world_mut().write_message(ApplyStatus { target: player, status, turns: 5, by: None, held_by: None });
            app.update();
        }
        let held = &app.world().get::<ActiveStatuses>(player).unwrap().0;
        assert!(!held.has(slowed) && held.has(dazed), "refused the one it is immune to, took the other");
        let registries = app.world().resource::<Registries>();
        assert_eq!(app.world().get::<StatBlock>(player).unwrap().0.value(speed, &registries.stats), 0, "and kept none of its modifiers");
        let target = player;
        assert_eq!(
            app.world().resource::<Heard>().0,
            [StatusEvent::Refused { target, status: slowed, aimed: false }, StatusEvent::Applied { target, status: dazed }]
        );
        // Put on by somebody, it was aimed; held by a worn thing, it was not.
        app.world_mut().resource_mut::<Heard>().0.clear();
        for (by, held_by) in [(Some(player), None), (Some(player), Some(player))] {
            app.world_mut().write_message(ApplyStatus { target: player, status: slowed, turns: 5, by, held_by });
            app.update();
        }
        let aimed: Vec<bool> =
            app.world().resource::<Heard>().0.iter().filter_map(|e| if let StatusEvent::Refused { aimed, .. } = e { Some(*aimed) } else { None }).collect();
        assert_eq!(aimed, [true, false], "aimed when somebody put it on, not when a worn thing holds it");
    }

    /// A status that mends restores its amount every whole turn, to no
    /// more than the most its holder has, and is reported as a heal by
    /// whoever applied it and never as damage dealt: there is no kind for
    /// armor or a resistance to be asked about.
    #[test]
    fn a_status_that_mends_restores_health_each_turn_and_stops_at_the_most() {
        let mut app = headless_app();
        app.add_plugins((crate::fov::FovPlugin, crate::combat::CombatPlugin));
        let start = crate::testing::ground(&mut app);
        let facs = Registry::from_defs(vec![FactionDef::new("us")]).unwrap();
        let defs = Registry::from_defs(vec![StatusDef::new("mending").mends(4).boon()]).unwrap();
        let mending = defs.expect("mending");
        app.insert_resource(CombatRules::new());
        app.insert_resource(crate::seed::Seed(RunSeed(5)));
        app.insert_resource(Registries { factions: facs, statuses: defs, ..Default::default() });
        let player = app
            .world_mut()
            .spawn((Actor, Player, Blocks, Position(start), Viewshed::new(6), RevealsMap, Health { current: 21, max: 30 }, Armor::flat(50)))
            .id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
        app.world_mut().write_message(ApplyStatus { target: player, status: mending, turns: 3, by: Some(player), held_by: None });
        app.update();
        let mut healed = Vec::new();
        for want in [25, 29, 30] {
            app.world_mut().write_message(Intent::new(player, Wait));
            app.update();
            assert_eq!(app.world().get::<Health>(player).unwrap().current, want);
            healed.extend(app.world_mut().resource_mut::<Messages<crate::combat::Healed>>().drain());
            assert!(app.world_mut().resource_mut::<Messages<crate::combat::DamageDealt>>().drain().next().is_none(), "nothing was dealt");
        }
        assert_eq!(healed.iter().map(|h| (h.restored, h.by, h.status)).collect::<Vec<_>>(), [4, 4, 1].map(|n| (n, Some(player), Some(mending))).to_vec());
    }

    /// A world with minds and statuses in it, and `snared`, a status that
    /// holds, the only one; whatever else a test adds, added before the app
    /// first runs; and a player to pass the turns, holding the first.
    fn held_arena(extra: impl FnOnce(&mut App)) -> (App, Point, Entity, StatusId) {
        let mut app = headless_app();
        app.add_plugins((crate::fov::FovPlugin, crate::combat::CombatPlugin, crate::minds::MindsPlugin));
        extra(&mut app);
        let start = crate::testing::ground(&mut app);
        crate::testing::two_sides(&mut app);
        let statuses = Registry::from_defs(vec![StatusDef::new("snared").skips_turns()]).unwrap();
        let snared = statuses.expect("snared");
        app.world_mut().resource_mut::<Registries>().statuses = statuses;
        app.init_resource::<Spent>().add_systems(crate::plugin::Turn, record_spent.in_set(crate::plugin::TurnSet::Record));
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), Health::full(30))).id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
        (app, start, player, snared)
    }

    /// Every turn spent, by whom and for how much, in the order spent.
    #[derive(Resource, Default)]
    struct Spent(Vec<(Entity, u32)>);

    fn record_spent(mut done: MessageReader<crate::turn::ActionDone>, mut spent: ResMut<Spent>) {
        spent.0.extend(done.read().map(|d| (d.actor, d.cost)));
    }

    /// What `who` spent its turns on, so far.
    fn spent_by(app: &App, who: Entity) -> Vec<u32> {
        app.world().resource::<Spent>().0.iter().filter(|(actor, _)| *actor == who).map(|(_, cost)| *cost).collect()
    }

    /// One player turn: a wait, if the player holds the turn, and a frame.
    fn pass(app: &mut App, player: Entity) {
        if app.world().get::<MyTurn>(player).is_some() {
            app.world_mut().write_message(Intent::new(player, Wait));
        }
        app.update();
    }

    /// Steps south whenever it is asked, and counts each asking, so a test
    /// sees both whether the mind was asked and whether it acted.
    struct Walk(Arc<AtomicU32>);

    impl Tactic<Entity> for Walk {
        fn name(&self) -> &'static str {
            "walk"
        }
        fn evaluate(&self, ctx: &mut TacticCtx<'_, Entity>) -> Option<Decision<Entity>> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Some(Decision::Step(ctx.snapshot.me.pos.offset(0, 1)))
        }
    }

    /// An actor three cells from the player that walks whenever its mind
    /// is asked, and the count of the askings.
    fn walker(app: &mut App, start: Point) -> (Entity, Arc<AtomicU32>) {
        let asked = Arc::new(AtomicU32::new(0));
        let brain = Arc::new(Brain::new().then(Walk(asked.clone())));
        let walker = app.world_mut().spawn((Actor, Blocks, Position(start.offset(3, 0)), Health::full(5), Perception(6), Mind(brain))).id();
        (walker, asked)
    }

    /// Put on before the walker's first turn, a snare of three turns takes
    /// exactly three of them, each spent as a wait costs, with the mind
    /// never asked; the turn after it runs out is the walker's own.
    #[test]
    fn a_held_actors_turns_pass_as_waits_and_its_mind_is_not_asked_until_the_status_runs_out() {
        let (mut app, start, player, snared) = held_arena(|_| {});
        let (walker, asked) = walker(&mut app, start);
        app.world_mut().write_message(ApplyStatus { target: walker, status: snared, turns: 3, by: None, held_by: None });
        for _ in 0..3 {
            pass(&mut app, player);
        }
        assert!(!app.world().get::<ActiveStatuses>(walker).unwrap().has(snared), "the snare has run out");
        assert_eq!(spent_by(&app, walker), vec![BASE_ACTION_COST; 3], "three turns lost, each spent as a wait");
        assert_eq!(asked.load(Ordering::Relaxed), 0, "and its mind asked on none of them");
        assert_eq!(app.world().get::<Position>(walker).unwrap().0, start.offset(3, 0), "nor did it move");
        pass(&mut app, player);
        assert_eq!(asked.load(Ordering::Relaxed), 1, "free, it is asked again");
        assert_eq!(app.world().get::<Position>(walker).unwrap().0, start.offset(3, 1), "and walks");
    }

    /// A world as `held_arena` makes it with a seeded run and one status,
    /// `queasy`, that falters `pct` percent, and a walker that holds it.
    fn faltering_arena(pct: u32) -> (App, Entity, Entity, Arc<AtomicU32>, StatusId) {
        let (mut app, start, player, _) = held_arena(|app| {
            app.insert_resource(crate::seed::Seed(RunSeed(7)));
        });
        let statuses = Registry::from_defs(vec![StatusDef::new("queasy").falters(pct)]).unwrap();
        let queasy = statuses.expect("queasy");
        app.world_mut().resource_mut::<Registries>().statuses = statuses;
        let (walker, asked) = walker(&mut app, start);
        app.world_mut().write_message(ApplyStatus { target: walker, status: queasy, turns: UNTIL_CURED, by: None, held_by: None });
        (app, player, walker, asked, queasy)
    }

    /// Every `Faltered` the app has written since it was last drained.
    fn faltered(app: &mut App) -> Vec<StatusEvent> {
        app.world_mut().resource_mut::<Messages<StatusEvent>>().drain().filter(|e| matches!(e, StatusEvent::Faltered { .. })).collect()
    }

    #[test]
    fn a_holder_that_always_falters_loses_every_turn_and_is_told_so() {
        let (mut app, player, walker, asked, queasy) = faltering_arena(100);
        let mut told = Vec::new();
        for _ in 0..3 {
            pass(&mut app, player);
            told.extend(faltered(&mut app));
        }
        assert_eq!(told, vec![StatusEvent::Faltered { target: walker, status: queasy }; 3]);
        assert_eq!(spent_by(&app, walker), vec![BASE_ACTION_COST; 3], "three turns lost, each spent as a wait");
        assert_eq!(asked.load(Ordering::Relaxed), 0, "and its mind asked on none of them");
    }

    #[test]
    fn a_holder_that_falters_a_quarter_of_the_time_loses_about_a_quarter_of_its_turns() {
        let (mut app, player, _, asked, _) = faltering_arena(25);
        let mut lost = 0;
        for _ in 0..400 {
            pass(&mut app, player);
            lost += faltered(&mut app).len();
        }
        assert!((70..=130).contains(&lost), "{lost} of 400 turns lost");
        assert!(asked.load(Ordering::Relaxed) > 0, "and the turns it kept were its own");
    }

    /// Cues a burst on whoever spent a turn other than the player, as a
    /// shot or a bolt cues one, so a watched loop waits after every act.
    fn cue_every_act(mut done: MessageReader<crate::turn::ActionDone>, mut cued: MessageWriter<crate::cue::Cued>, players: Query<(), With<Player>>) {
        for d in done.read().filter(|d| !players.contains(d.actor)) {
            let on = vec![crate::cue::Anchor::cell(Point::new(0, 0))];
            cued.write(crate::cue::Cued { actor: d.actor, cue: crate::cue::Cue::Burst { on, look: crate::cue::LookOf::Plain, from: None } });
        }
    }

    /// A holder whose every act is cued, and watched for a few frames
    /// before the loop runs on, is rolled for afresh each turn: a kept roll
    /// is forgotten when its turn ends however long the cue holds the
    /// turns, so a quarter falter is still a quarter of its turns.
    #[test]
    fn a_holder_that_falters_a_quarter_of_the_time_and_cues_every_act_still_loses_about_a_quarter_of_its_turns() {
        let (mut app, player, walker, _, _) = faltering_arena(25);
        app.world_mut().resource_mut::<crate::cue::CueWait>().watch();
        app.add_systems(crate::plugin::Turn, cue_every_act.in_set(crate::plugin::TurnSet::Record));
        let mut lost = 0;
        // Two frames a round: the player's wait, then the walker's act.
        for _ in 0..800 {
            pass(&mut app, player);
            lost += faltered(&mut app).len();
            if app.world().resource::<crate::cue::CueWait>().is_waiting() {
                // The watcher plays the cue over a few frames, then lets go.
                for _ in 0..3 {
                    app.update();
                }
                app.world_mut().resource_mut::<crate::cue::CueWait>().release();
            }
        }
        let turns = spent_by(&app, walker).len();
        assert!(turns >= 300, "{turns} turns spent");
        assert!((lost * 100 / turns) > 15 && (lost * 100 / turns) < 35, "{lost} of {turns} turns lost");
    }

    /// The player holding `queasy`, a status that falters `pct` percent, in
    /// a seeded run.
    fn faltering_player(pct: u32) -> (App, Point, Entity) {
        let (mut app, start, player, _) = held_arena(|app| {
            app.insert_resource(crate::seed::Seed(RunSeed(7)));
        });
        let statuses = Registry::from_defs(vec![StatusDef::new("queasy").falters(pct), StatusDef::new("snared").skips_turns()]).unwrap();
        let queasy = statuses.expect("queasy");
        app.world_mut().resource_mut::<Registries>().statuses = statuses;
        app.world_mut().write_message(ApplyStatus { target: player, status: queasy, turns: UNTIL_CURED, by: None, held_by: None });
        app.update();
        faltered(&mut app);
        (app, start, player)
    }

    /// A player that always falters: its keys come to nothing, and each
    /// turn lost is told once, however many frames it takes.
    #[test]
    fn a_player_that_always_falters_loses_every_turn_to_one_event_a_turn_whatever_its_keys_do() {
        let (mut app, start, player) = faltering_player(100);
        let before = spent_by(&app, player).len();
        let mut told = 0;
        for _ in 0..5 {
            if app.world().get::<MyTurn>(player).is_some() {
                app.world_mut().write_message(Intent::new(player, Bump(Direction::East)));
            }
            app.update();
            told += faltered(&mut app).len();
        }
        assert_eq!(app.world().get::<Position>(player).unwrap().0, start, "no key did anything");
        let lost = spent_by(&app, player).len() - before;
        assert!(lost > 0, "turns were lost");
        assert_eq!(told, lost, "one event for each turn lost");
    }

    /// A player holding a turn that waits for a key over idle frames is
    /// rolled for once for the turn, not once a frame, so a quarter falter
    /// stays a quarter of its turns.
    #[test]
    fn a_player_that_falters_a_quarter_of_the_time_loses_a_quarter_of_its_turns_not_of_its_frames() {
        let (mut app, _, player) = faltering_player(25);
        let before = spent_by(&app, player).len();
        let mut lost = 0;
        for _ in 0..400 {
            for _ in 0..3 {
                app.update();
                lost += faltered(&mut app).len();
            }
            if app.world().get::<MyTurn>(player).is_some() {
                app.world_mut().write_message(Intent::new(player, Wait));
            }
            app.update();
            lost += faltered(&mut app).len();
        }
        let turns = spent_by(&app, player).len() - before;
        assert!(turns >= 300, "{turns} turns spent");
        assert!((lost * 100 / turns) > 15 && (lost * 100 / turns) < 35, "{lost} of {turns} turns lost");
    }

    /// Claims the player's action in the first pass of each of its turns
    /// without spending it, ahead of the statuses, as something that
    /// answers the turn before them might.
    fn claim_new_turns(mut acting: ResMut<Acting>, fresh: Query<Entity, (With<Player>, Added<MyTurn>)>) {
        for actor in &fresh {
            acting.claim_action(actor);
        }
    }

    /// A turn whose roll came up lost in a pass where something else had
    /// claimed it is remembered as lost, and taken the next pass it can
    /// be, rather than rolled for again: a quarter falter stays a quarter.
    #[test]
    fn a_lost_roll_on_a_turn_already_claimed_is_kept_and_not_rolled_again() {
        let (mut app, _, player) = faltering_player(25);
        app.add_systems(crate::plugin::Turn, claim_new_turns.in_set(crate::plugin::DecideSet::Sense).before(pass_held_turns));
        let before = spent_by(&app, player).len();
        let mut lost = 0;
        for _ in 0..400 {
            app.update();
            lost += faltered(&mut app).len();
            if app.world().get::<MyTurn>(player).is_some() {
                app.world_mut().write_message(Intent::new(player, Wait));
            }
            app.update();
            lost += faltered(&mut app).len();
        }
        let turns = spent_by(&app, player).len() - before;
        assert!(turns >= 300, "{turns} turns spent");
        assert!((lost * 100 / turns) > 15 && (lost * 100 / turns) < 35, "{lost} of {turns} turns lost");
    }

    /// A holder of a status that takes every turn and one that takes a
    /// share loses its turns to the first: `Faltered` is a share's alone.
    #[test]
    fn a_holder_that_is_snared_and_falters_loses_its_turns_to_the_snare_and_is_told_of_no_falter() {
        let (mut app, start, player) = faltering_player(100);
        let snared = status(&app, "snared");
        app.world_mut().write_message(ApplyStatus { target: player, status: snared, turns: UNTIL_CURED, by: None, held_by: None });
        app.update();
        faltered(&mut app);
        let before = spent_by(&app, player).len();
        for _ in 0..4 {
            pass(&mut app, player);
            assert!(faltered(&mut app).is_empty(), "the snare took the turn, and says nothing of each");
        }
        assert!(spent_by(&app, player).len() > before, "turns were lost");
        assert_eq!(app.world().get::<Position>(player).unwrap().0, start);
    }

    /// The run's seed is asked for by the statuses where one of them
    /// falters, and then loudly when play begins.
    #[test]
    #[should_panic(expected = "a status that stumbles or falters draws from")]
    fn a_game_with_a_status_that_falters_and_no_seed_is_told_so_when_play_begins() {
        let mut app = headless_app();
        app.add_plugins(crate::fov::FovPlugin);
        let start = crate::testing::ground(&mut app);
        app.insert_resource(Registries { statuses: Registry::from_defs(vec![StatusDef::new("queasy").falters(25)]).unwrap(), ..Default::default() });
        app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(6), RevealsMap));
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
    }

    /// The one way a key reaches a player who is held: the status landed
    /// while the player held its turn, after the decide stage had passed
    /// it by, so the player still holds the turn when the next frame reads
    /// the keys. The key is spent with that turn, and the turns after it
    /// pass with no key at all.
    #[test]
    fn a_held_players_keys_do_nothing_and_its_turns_pass_until_the_status_runs_out() {
        let (mut app, start, player, snared) = held_arena(|_| {});
        app.world_mut().write_message(ApplyStatus { target: player, status: snared, turns: 2, by: None, held_by: None });
        app.update();
        assert!(app.world().get::<ActiveStatuses>(player).unwrap().has(snared), "caught");
        assert!(app.world().get::<MyTurn>(player).is_some(), "holding its turn");
        app.world_mut().write_message(Intent::new(player, Bump(Direction::East)));
        app.update();
        assert_eq!(app.world().get::<Position>(player).unwrap().0, start, "the key did nothing");
        assert!(!app.world().get::<ActiveStatuses>(player).unwrap().has(snared), "the turns passed until the snare ran out");
        assert_eq!(spent_by(&app, player), vec![BASE_ACTION_COST; 3], "the turn it was caught in and the two the snare lasted, each a wait");
        assert!(app.world().get::<MyTurn>(player).is_some(), "free, it holds a turn again");
        app.world_mut().write_message(Intent::new(player, Bump(Direction::East)));
        app.update();
        assert_eq!(app.world().get::<Position>(player).unwrap().0, start.offset(1, 0), "and its keys work again");
    }

    #[test]
    fn a_status_that_holds_until_cured_frees_its_holder_on_the_turn_after_the_cure() {
        let (mut app, start, player, snared) = held_arena(|_| {});
        let (walker, asked) = walker(&mut app, start);
        app.world_mut().write_message(ApplyStatus { target: walker, status: snared, turns: UNTIL_CURED, by: None, held_by: None });
        for _ in 0..3 {
            pass(&mut app, player);
        }
        assert_eq!(asked.load(Ordering::Relaxed), 0, "held for as long as it is on");
        app.world_mut().write_message(RemoveStatus { target: walker, status: snared });
        pass(&mut app, player);
        assert_eq!(asked.load(Ordering::Relaxed), 1, "cured, its next turn is its own");
        assert_eq!(app.world().get::<Position>(walker).unwrap().0, start.offset(3, 1));
    }

    /// The hold takes the turn whatever claimed the decision first, so a
    /// worker caught at its work loses the turn rather than working it.
    #[test]
    fn a_worker_caught_by_a_status_that_holds_does_no_work_on_the_turns_it_loses() {
        let (mut app, start, player, snared) = held_arena(|app| {
            app.add_work("mending");
        });
        let kind = app.world().resource::<WorkKinds>().get("mending").expect("declared");
        let worker = app.world_mut().spawn((Actor, Blocks, Position(start.offset(3, 0)), Health::full(5), Working(Work::new(kind, 4)))).id();
        app.world_mut().write_message(ApplyStatus { target: worker, status: snared, turns: 3, by: None, held_by: None });
        for _ in 0..3 {
            pass(&mut app, player);
        }
        assert_eq!(app.world().get::<Working>(worker).map(|w| w.0.done), Some(0), "no work done on the turns it lost");
        for _ in 0..4 {
            pass(&mut app, player);
        }
        assert!(app.world().get::<Working>(worker).is_none(), "free, it works its four turns and is done");
    }

    /// A world for sleep: `asleep`, a status that sleeps, and `snared`, one
    /// that only holds; the player on our side with a blow of two, in a
    /// game whose blows on the unaware land at three times; whatever
    /// `extra` adds before the app first runs; the player holding the turn.
    struct Bedroom {
        app: App,
        start: Point,
        player: Entity,
        theirs: atglyph_rules::FactionId,
        asleep: StatusId,
        snared: StatusId,
        /// A sleep that bites every turn it lasts.
        drowsing: StatusId,
        /// A sleep no sound wakes.
        deep: StatusId,
        kind: atglyph_rules::damage::DamageKindId,
    }

    fn bedroom(extra: impl FnOnce(&mut App)) -> Bedroom {
        let mut app = headless_app();
        app.add_plugins((crate::fov::FovPlugin, crate::combat::CombatPlugin, crate::minds::MindsPlugin));
        extra(&mut app);
        let start = crate::testing::ground(&mut app);
        let sides = crate::testing::two_sides(&mut app);
        app.world_mut().resource_mut::<CombatRules>().unaware = Some(300);
        let defs = vec![
            StatusDef::new("asleep").sleeps(),
            StatusDef::new("snared").skips_turns(),
            StatusDef::new("drowsing").sleeps().ticks(sides.kind, 1),
            StatusDef::new("deep").sleeps().deep(),
        ];
        let statuses = Registry::from_defs(defs).unwrap();
        let (asleep, snared, drowsing, deep) = (statuses.expect("asleep"), statuses.expect("snared"), statuses.expect("drowsing"), statuses.expect("deep"));
        app.world_mut().resource_mut::<Registries>().statuses = statuses;
        app.init_resource::<Spent>().add_systems(crate::plugin::Turn, record_spent.in_set(crate::plugin::TurnSet::Record));
        let blow = MeleeAttack::new(sides.kind, DiceRoll::flat(2));
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), Health::full(30), Faction(sides.ours), blow)).id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
        Bedroom { app, start, player, theirs: sides.theirs, asleep, snared, drowsing, deep, kind: sides.kind }
    }

    impl Bedroom {
        /// A foe `dx` cells east of the player that waits whenever its mind
        /// is asked, put to sleep until something wakes it; and the count
        /// of the askings. Asleep from the next pass on.
        fn sleeper(&mut self, dx: i32) -> (Entity, Arc<AtomicU32>) {
            self.sleeper_under(dx, &[self.asleep])
        }

        /// As [`sleeper`](Self::sleeper), asleep under each of `statuses`.
        fn sleeper_under(&mut self, dx: i32, statuses: &[StatusId]) -> (Entity, Arc<AtomicU32>) {
            let asked = Arc::new(AtomicU32::new(0));
            let brain = Arc::new(Brain::new().then(Stand(asked.clone())));
            let at = Position(self.start.offset(dx, 0));
            let sleeper = self.app.world_mut().spawn((Actor, Blocks, at, Health::full(20), Perception(6), Faction(self.theirs), Mind(brain))).id();
            for status in statuses {
                self.app.world_mut().write_message(ApplyStatus { target: sleeper, status: *status, turns: UNTIL_CURED, by: None, held_by: None });
            }
            (sleeper, asked)
        }

        fn has(&self, who: Entity, status: StatusId) -> bool {
            self.app.world().get::<ActiveStatuses>(who).unwrap().has(status)
        }

        fn asleep(&self, who: Entity) -> bool {
            self.app.world().get::<ActiveStatuses>(who).unwrap().has(self.asleep)
        }

        fn health(&self, who: Entity) -> i32 {
            self.app.world().get::<Health>(who).unwrap().current
        }

        fn strike(&mut self, target: Entity) -> i32 {
            let before = self.health(target);
            self.app.world_mut().write_message(Intent::new(self.player, Attack(target)));
            self.app.update();
            before - self.health(target)
        }

        /// A noise of `loudness` where the player stands, made by nobody,
        /// heard in the pass the player waits.
        fn noise(&mut self, loudness: i32) {
            let at = self.start;
            self.app.world_mut().write_message(MakeNoise { at, loudness, sound: Sounds::STRIKE, maker: None });
            pass(&mut self.app, self.player);
        }
    }

    /// Waits whenever it is asked, and counts each asking.
    struct Stand(Arc<AtomicU32>);

    impl Tactic<Entity> for Stand {
        fn name(&self) -> &'static str {
            "stand"
        }
        fn evaluate(&self, _: &mut TacticCtx<'_, Entity>) -> Option<Decision<Entity>> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Some(Decision::Wait)
        }
    }

    /// Quiet, a foe three cells off in plain sight, and nothing else: the
    /// sleeper's turns pass as waits, its mind never asked, for as long as
    /// nothing wakes it.
    #[test]
    fn a_sleepers_turns_pass_held_and_it_sleeps_on_while_nothing_wakes_it() {
        let mut room = bedroom(|_| {});
        let (sleeper, asked) = room.sleeper(3);
        for _ in 0..5 {
            pass(&mut room.app, room.player);
        }
        assert!(room.asleep(sleeper), "a foe three cells off does not wake it");
        assert_eq!(spent_by(&room.app, sleeper), vec![BASE_ACTION_COST; 5], "five turns, each spent as a wait");
        assert_eq!(asked.load(Ordering::Relaxed), 0, "and its mind asked on none of them");
    }

    /// Hearing with every engine noise silent, so the only sound is the
    /// one a test makes.
    fn with_hearing(app: &mut App) {
        app.add_plugins(NoisePlugin::new(QUIET));
    }

    /// Every engine noise silent, and a sleeper hearing as far as awake.
    const QUIET: NoiseRules = NoiseRules { step: 0, strike: 0, door: 0, landing: 0, door_muffle: Muffle::Steps(2), asleep_pct: 100, wake_pct: 100 };

    /// A sleeper at half of what it would hear awake hears a sound of six
    /// three cells off and wakes, and sleeps through it four cells off; an
    /// ear awake at the same four hears it.
    #[test]
    fn a_sleeper_hears_by_its_share_of_its_reach_and_one_out_of_it_sleeps_on() {
        let mut room = bedroom(|app| {
            app.add_plugins(NoisePlugin::new(NoiseRules { asleep_pct: 50, ..QUIET }));
        });
        let ear = Hearing(HearingStats { threshold: 0, memory: 3, reach_pct: 100 });
        let (near, _) = room.sleeper(3);
        let (far, _) = room.sleeper(4);
        room.app.world_mut().entity_mut(near).insert(ear);
        room.app.world_mut().entity_mut(far).insert(ear);
        let awake = room.app.world_mut().spawn((Position(room.start.offset(0, 4)), ear)).id();
        pass(&mut room.app, room.player);
        assert!(room.asleep(near) && room.asleep(far), "both asleep before the sound");
        room.noise(6);
        assert!(!room.asleep(near), "half of six carries three steps");
        assert!(room.asleep(far), "and not four");
        assert!(room.app.world().get::<crate::noise::Heard>(awake).unwrap().is_alert(), "and an ear awake at four hears it");
    }

    /// A sleeper four cells off that hears a sound with three steps of it
    /// left: one of six arrives with two and is not heard, one of eight
    /// arrives with four and wakes it, and its next turn is its own. At a
    /// hundred percent it wakes to the first sound it hears, rolling
    /// nothing, so it plays with no seed.
    #[test]
    fn a_noise_heard_wakes_a_sleeper_and_one_too_quiet_to_hear_does_not() {
        let mut room = bedroom(with_hearing);
        let (sleeper, asked) = room.sleeper(4);
        room.app.world_mut().entity_mut(sleeper).insert(Hearing(HearingStats { threshold: 3, memory: 3, reach_pct: 100 }));
        pass(&mut room.app, room.player);
        room.noise(6);
        pass(&mut room.app, room.player);
        assert!(room.asleep(sleeper), "a sound it cannot hear does not wake it");
        room.noise(8);
        assert!(!room.asleep(sleeper), "one it hears does");
        assert_eq!(asked.load(Ordering::Relaxed), 1, "in the player's pass, so the turn after is its own");
    }

    /// Hearing that wakes a sleeper on a quarter of the turns it hears
    /// anything, rolled from the seed the test ground puts in.
    fn waking_at_a_quarter(app: &mut App) {
        app.add_plugins(NoisePlugin::new(NoiseRules { wake_pct: 25, ..QUIET }));
    }

    /// A sound of eight where the player stands, made in every pass while
    /// it has a sleeper, and the turn of each pass with whether the sleeper
    /// was asleep as it was made.
    #[derive(Resource, Default)]
    struct Din {
        sleeper: Option<Entity>,
        passes: Vec<(u32, bool)>,
    }

    fn din(mut din: ResMut<Din>, turns: Res<Turns>, sleepers: Sleepers, player: Query<&Position, With<Player>>, mut noise: MessageWriter<MakeNoise>) {
        let (Some(sleeper), Ok(at)) = (din.sleeper, player.single()) else { return };
        noise.write(MakeNoise { at: at.0, loudness: 8, sound: Sounds::STRIKE, maker: None });
        let asleep = sleepers.asleep(sleeper);
        din.passes.push((turns.turn_number(), asleep));
    }

    /// What a sleeper four cells off did over `turns` turns of a sound in
    /// every pass, put back to sleep each time it woke: the turns it heard
    /// the sound asleep in, how many of those held more than one such pass,
    /// and how many times it woke. Checks as it goes that one sleeping on
    /// keeps nothing of what it heard, so it never reads as on its way to
    /// look while it sleeps.
    fn din_for(room: &mut Bedroom, turns: usize) -> (std::collections::BTreeSet<u32>, usize, usize) {
        room.app.init_resource::<Din>().add_systems(crate::plugin::Turn, din.in_set(crate::plugin::TurnSet::React));
        room.app.init_resource::<Heard>().add_systems(PostUpdate, hear);
        let (sleeper, _) = room.sleeper(4);
        room.app.world_mut().entity_mut(sleeper).insert(Hearing(HearingStats { threshold: 0, memory: 3, reach_pct: 100 }));
        pass(&mut room.app, room.player);
        assert!(room.asleep(sleeper), "asleep before the din");
        room.app.world_mut().resource_mut::<Din>().sleeper = Some(sleeper);
        for _ in 0..turns {
            pass(&mut room.app, room.player);
            if room.asleep(sleeper) {
                assert!(!room.app.world().get::<crate::noise::Heard>(sleeper).unwrap().is_alert(), "a sleeper that slept on forgot the sound");
            } else {
                room.app.world_mut().write_message(ApplyStatus { target: sleeper, status: room.asleep, turns: UNTIL_CURED, by: None, held_by: None });
            }
        }
        let passes = &room.app.world().resource::<Din>().passes;
        let asleep: std::collections::BTreeSet<u32> = passes.iter().filter(|(_, asleep)| *asleep).map(|(turn, _)| *turn).collect();
        let crowded = asleep.iter().filter(|&&t| passes.iter().filter(|&&(turn, a)| turn == t && a).count() > 1).count();
        let woke = room.app.world().resource::<Heard>().0.iter().filter(|e| matches!(e, StatusEvent::Cured { target, .. } if *target == sleeper)).count();
        (asleep, crowded, woke)
    }

    /// How many draws the stream sleepers wake to sound by has made this
    /// run, up to `most`: replayed from the run's seed until its next word
    /// is the app's.
    fn wake_draws(app: &App, most: usize) -> usize {
        use crate::seed::Stream;
        use rand::Rng;
        let now = app.world().resource::<WakeRng>().0.clone().random::<u64>();
        let mut fresh = WakeRng::for_run(crate::testing::TEST_SEED).0;
        for drawn in 0..=most {
            if fresh.clone().random::<u64>() == now {
                return drawn;
            }
            fresh.random_range(0..100u32);
        }
        panic!("more than {most} draws");
    }

    /// At a quarter, a sleeper that hears a sound in every pass of a turn,
    /// the player's and its own, rolls once that turn, not once a pass:
    /// exactly as many draws as turns it heard anything in asleep.
    #[test]
    fn a_sleeper_hearing_a_sound_every_pass_of_a_turn_rolls_to_wake_once_that_turn() {
        let mut room = bedroom(waking_at_a_quarter);
        let (asleep, crowded, _) = din_for(&mut room, 20);
        assert!(crowded > 0, "some turn held two passes it heard the sound asleep in: the test can fail");
        assert_eq!(wake_draws(&room.app, 100), asleep.len(), "one draw a turn heard in, over {} turns", asleep.len());
    }

    /// At a quarter, over four hundred turns of a sound in every pass, a
    /// sleeper put back to sleep each time it wakes wakes on about a
    /// quarter of the turns it heard anything in.
    #[test]
    fn at_a_quarter_a_sleeper_wakes_on_about_a_quarter_of_the_turns_it_hears_anything_in() {
        let mut room = bedroom(waking_at_a_quarter);
        let (asleep, _, woke) = din_for(&mut room, 400);
        assert!(asleep.len() >= 390, "it heard the sound asleep nearly every turn: {}", asleep.len());
        let pct = woke * 100 / asleep.len();
        assert!((15..=35).contains(&pct), "woke on {woke} of {} turns, {pct}%", asleep.len());
    }

    /// Waking to sound on a chance draws from the run's seed, which is
    /// asked for when play begins.
    #[test]
    #[should_panic(expected = "a sleeper waking to a sound on a chance draws from")]
    fn a_game_whose_sleepers_wake_to_sound_on_a_chance_and_has_no_seed_is_told_so_when_play_begins() {
        play_without_a_seed(NoiseRules { wake_pct: 25, ..QUIET });
    }

    /// A sleeper in a sleep too deep for sound, hearing a sound in every
    /// turn of two hundred at a quarter, stays asleep and draws nothing from
    /// the wake stream, so adding it changes no other sleeper's rolls; one
    /// that sleeps on has forgotten what it heard.
    #[test]
    fn a_deep_sleeper_hearing_a_sound_every_turn_sleeps_on_and_draws_nothing_from_the_wake_stream() {
        let mut room = bedroom(waking_at_a_quarter);
        let (sleeper, _) = room.sleeper_under(4, &[room.deep]);
        room.app.world_mut().entity_mut(sleeper).insert(Hearing(HearingStats { threshold: 0, memory: 3, reach_pct: 100 }));
        pass(&mut room.app, room.player);
        for _ in 0..200 {
            room.noise(8);
            assert!(room.has(sleeper, room.deep), "no sound wakes it");
            assert!(!room.app.world().get::<crate::noise::Heard>(sleeper).unwrap().is_alert(), "and it keeps nothing of what it heard");
        }
        assert_eq!(wake_draws(&room.app, 10), 0, "it rolled nothing");
    }

    /// A blow wakes a deep sleeper, and its turns running out ends it.
    #[test]
    fn a_blow_wakes_a_deep_sleeper_and_its_turns_running_out_end_it() {
        let mut room = bedroom(|app| {
            with_hearing(app);
            app.insert_resource(SleeperSight::Shut);
        });
        let (sleeper, _) = room.sleeper_under(1, &[room.deep]);
        pass(&mut room.app, room.player);
        assert!(room.has(sleeper, room.deep));
        room.strike(sleeper);
        assert!(!room.has(sleeper, room.deep), "a blow woke it");

        let (brief, _) = room.sleeper_under(4, &[]);
        room.app.world_mut().write_message(ApplyStatus { target: brief, status: room.deep, turns: 3, by: None, held_by: None });
        pass(&mut room.app, room.player);
        assert!(room.has(brief, room.deep));
        for _ in 0..4 {
            pass(&mut room.app, room.player);
        }
        assert!(!room.has(brief, room.deep), "it wore off");
    }

    /// A sound that wakes a holder of both ends the ordinary sleep and
    /// leaves the deep one; a blow ends both.
    #[test]
    fn a_sound_cures_the_ordinary_sleep_of_a_holder_of_both_and_a_blow_cures_both() {
        let mut room = bedroom(|app| {
            with_hearing(app);
            app.insert_resource(SleeperSight::Shut);
        });
        let (sleeper, _) = room.sleeper_under(1, &[room.asleep, room.deep]);
        room.app.world_mut().entity_mut(sleeper).insert(Hearing(HearingStats { threshold: 0, memory: 3, reach_pct: 100 }));
        pass(&mut room.app, room.player);
        assert!(room.has(sleeper, room.asleep) && room.has(sleeper, room.deep));
        room.noise(8);
        assert!(!room.has(sleeper, room.asleep), "the sound cured the ordinary sleep");
        assert!(room.has(sleeper, room.deep), "and left the deep one");
        room.strike(sleeper);
        assert!(!room.has(sleeper, room.deep), "a blow cured it");
    }

    /// At nought or a hundred nothing is rolled, so nothing asks for a seed.
    #[test]
    fn a_game_whose_sleepers_wake_to_sound_at_once_or_never_plays_with_no_seed() {
        play_without_a_seed(QUIET);
        play_without_a_seed(NoiseRules { wake_pct: 0, ..QUIET });
    }

    /// Hearing by `rules` on ground with no seed, play begun.
    fn play_without_a_seed(rules: NoiseRules) {
        let mut app = headless_app();
        app.add_plugins((crate::fov::FovPlugin, NoisePlugin::new(rules)));
        let start = crate::testing::ground(&mut app);
        app.world_mut().remove_resource::<crate::seed::Seed>();
        app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(6), RevealsMap));
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
    }

    /// The ways a sleeper might see what stands beside it.
    #[derive(Debug, Clone, Copy)]
    enum Eyes {
        /// With no stealth, a foe within the reach on sight.
        Bare,
        /// Per observer, by a notice certain to pick out a hider.
        PerObserver,
        /// By range, at the player's own range, by a chance that never fails.
        ByRange,
    }

    /// The by-range rule with a chance that never fails, so a sleeper whose
    /// eyes are open notices the player beside it on its first turn.
    const SURE: atglyph_rules::ai::awareness::by_range::RangeRules = atglyph_rules::ai::awareness::by_range::RangeRules {
        base: 7,
        shadow_divisor: 1,
        dark_divisor: 2,
        cover_divisor: 2,
        still_divisor: 2,
        attack_multiplier: 2,
        floor: 2,
        chance_pct: 100,
        hold: 3,
        memory: 6,
    };

    /// A sleeper a step east of the player, foes in full view of each
    /// other, seeing by `eyes` while its eyes are as `sight` says.
    fn beside(eyes: Eyes, sight: SleeperSight) -> (Bedroom, Entity) {
        let mut room = bedroom(|app| {
            app.insert_resource(sight);
            match eyes {
                Eyes::Bare => {}
                Eyes::PerObserver => {
                    app.add_plugins(StealthPlugin::per_observer());
                }
                Eyes::ByRange => {
                    app.add_plugins(StealthPlugin::by_range(SURE));
                }
            }
        });
        let (sleeper, _) = room.sleeper(1);
        if let Eyes::PerObserver = eyes {
            room.app.world_mut().entity_mut(room.player).insert(Stealth::default());
            room.app.world_mut().entity_mut(sleeper).insert(Notice(NoticeStats { certain: 10, chance_pct: 100, lit_bonus: 0, memory: 6 }));
        }
        (room, sleeper)
    }

    /// Eyes shut, a sleeper with a foe beside it in full view sleeps on
    /// through two hundred turns knowing nothing of it, under every way of
    /// seeing; eyes open, the same sleeper wakes, as it always has; and
    /// eyes shut or not, a blow wakes it.
    #[test]
    fn with_its_eyes_shut_a_sleeper_neither_notices_nor_wakes_to_a_foe_beside_it_and_a_blow_still_wakes_it() {
        for eyes in [Eyes::Bare, Eyes::PerObserver, Eyes::ByRange] {
            let (mut room, sleeper) = beside(eyes, SleeperSight::Shut);
            for _ in 0..200 {
                pass(&mut room.app, room.player);
            }
            assert!(room.asleep(sleeper), "{eyes:?}: eyes shut, it slept on");
            let aware = room.app.world().get::<Aware>(sleeper);
            assert!(aware.is_none_or(|a| !a.knows(room.player)), "{eyes:?}: and knows nothing of the player");
            room.strike(sleeper);
            assert!(!room.asleep(sleeper), "{eyes:?}: until a blow woke it");

            let (mut room, sleeper) = beside(eyes, SleeperSight::Stirs);
            let woke = (0..200).any(|_| {
                pass(&mut room.app, room.player);
                !room.asleep(sleeper)
            });
            assert!(woke, "{eyes:?}: eyes open, it woke to the player beside it");
        }
    }

    /// The blow that wakes a sleeper is still a blow on a sleeper: decided
    /// as it is rolled, it lands at the house's three times, and only then
    /// does the sleeper wake, so the next lands as on anyone. Stealth runs
    /// and the player hides, and the sleeper's notice could not pick it
    /// out, so nothing but the blow wakes it.
    #[test]
    fn a_blow_on_a_sleeper_lands_as_on_the_unaware_and_then_wakes_it() {
        let mut room = bedroom(|app| {
            app.add_plugins(StealthPlugin::per_observer());
        });
        room.app.world_mut().entity_mut(room.player).insert(Stealth::default());
        let (sleeper, asked) = room.sleeper(1);
        room.app.world_mut().entity_mut(sleeper).insert(Notice(NoticeStats { certain: 10, chance_pct: 0, lit_bonus: 0, memory: 6 }));
        for _ in 0..2 {
            pass(&mut room.app, room.player);
        }
        assert!(room.asleep(sleeper), "a sleeper notices by chance alone, and this one has none");
        assert_eq!(room.strike(sleeper), 6, "the blow on a sleeper lands at three times");
        assert!(!room.asleep(sleeper), "and woke it");
        assert!(room.app.world().get::<Aware>(sleeper).unwrap().knows(room.player), "knowing who struck it");
        assert_eq!(asked.load(Ordering::Relaxed), 1, "its turn after the blow is its own");
        assert_eq!(room.strike(sleeper), 2, "so the next blow lands as on anyone");
    }

    /// A sleep that bites does not wake its holder with its own bite: the
    /// tick is harm, and harm wakes, but not harm that is the sleep itself.
    #[test]
    fn a_sleep_that_bites_every_turn_never_wakes_its_holder_by_its_own_bite() {
        let mut room = bedroom(|_| {});
        let (sleeper, _) = room.sleeper(4);
        let drowsing = room.drowsing;
        room.app.world_mut().write_message(ApplyStatus { target: sleeper, status: drowsing, turns: 10, by: None, held_by: None });
        pass(&mut room.app, room.player);
        room.app.world_mut().write_message(RemoveStatus { target: sleeper, status: room.asleep });
        for _ in 0..4 {
            pass(&mut room.app, room.player);
        }
        assert!(room.health(sleeper) < 20, "the sleep bit");
        assert!(room.app.world().get::<ActiveStatuses>(sleeper).unwrap().has(drowsing), "and its holder sleeps on through it");
    }

    /// A wound and a sleep landed in one pass, as a dart that does both
    /// lands them, leave the one they land on wounded and asleep: the sleep
    /// is put on before the wound in the pass, and the wound does not undo
    /// it. A blow in a later pass still wakes it.
    #[test]
    fn harm_landed_in_the_pass_a_sleep_is_put_on_does_not_wake_it() {
        let mut room = bedroom(|_| {});
        let (target, _) = room.sleeper(4);
        let (asleep, kind) = (room.asleep, room.kind);
        pass(&mut room.app, room.player);
        room.app.world_mut().write_message(RemoveStatus { target, status: asleep });
        pass(&mut room.app, room.player);
        assert!(!room.asleep(target), "awake to begin with");
        room.app.world_mut().write_message(ApplyStatus { target, status: asleep, turns: UNTIL_CURED, by: None, held_by: None });
        room.app.world_mut().write_message(DamageEvent::new(target, Hit::from_source(None, kind, 3)));
        pass(&mut room.app, room.player);
        assert_eq!(room.health(target), 17, "wounded");
        assert!(room.asleep(target), "and asleep");
        room.app.world_mut().write_message(DamageEvent::new(target, Hit::from_source(None, kind, 3)));
        pass(&mut room.app, room.player);
        assert!(!room.asleep(target), "until harm lands in a later pass");
    }

    /// Without stealth a sleeper sees on sight: a foe it can see within two
    /// cells wakes it on its own turn, which waking spends.
    #[test]
    fn a_foe_seen_within_two_cells_wakes_a_sleeper_on_its_turn() {
        let mut room = bedroom(|_| {});
        let (sleeper, asked) = room.sleeper(2);
        pass(&mut room.app, room.player);
        assert!(!room.asleep(sleeper), "it saw the player two cells off");
        assert_eq!(spent_by(&room.app, sleeper), vec![BASE_ACTION_COST], "on a turn that waking spent");
        pass(&mut room.app, room.player);
        assert_eq!(asked.load(Ordering::Relaxed), 1, "and the next is its own");
    }

    /// A sleeper notices only within two cells, and there only by its
    /// chance: one certain to notice anything stirs for the hider two cells
    /// off and knows nothing of the one three cells off, so it does not
    /// wake already knowing of something across the room.
    #[test]
    fn a_sleeper_notices_a_hider_within_two_cells_and_nothing_further() {
        let mut room = bedroom(|app| {
            app.add_plugins(StealthPlugin::per_observer());
        });
        room.app.world_mut().entity_mut(room.player).insert(Stealth::default());
        let keen = Notice(NoticeStats { certain: 10, chance_pct: 100, lit_bonus: 0, memory: 6 });
        let (near, _) = room.sleeper(2);
        let (far, _) = room.sleeper(-3);
        room.app.world_mut().entity_mut(near).insert(keen);
        room.app.world_mut().entity_mut(far).insert(keen);
        for _ in 0..3 {
            pass(&mut room.app, room.player);
        }
        assert!(!room.asleep(near), "two cells off, noticed, and woken");
        assert!(room.app.world().get::<Aware>(near).unwrap().knows(room.player));
        assert!(room.asleep(far), "three off, asleep");
        assert!(!room.app.world().get::<Aware>(far).unwrap().knows(room.player), "and knowing nothing of it");
    }

    /// Without `StealthPlugin` a sleeper that keeps an `Aware` still sees
    /// a hider on sight, though something else registered the message the
    /// plugin writes, as a narration view does: the `Aware` nothing fills
    /// is not read as the sleeper knowing nothing.
    #[test]
    fn without_stealth_a_sleeper_with_an_aware_wakes_to_a_hider_on_sight_though_its_message_is_registered() {
        let mut room = bedroom(|app| {
            app.add_message::<crate::stealth::Noticed>();
        });
        room.app.world_mut().entity_mut(room.player).insert(Stealth::default());
        let (sleeper, _) = room.sleeper(2);
        room.app.world_mut().entity_mut(sleeper).insert(Notice(NoticeStats { certain: 0, chance_pct: 0, lit_bonus: 0, memory: 6 }));
        pass(&mut room.app, room.player);
        pass(&mut room.app, room.player);
        assert!(!room.asleep(sleeper), "it saw the hider two cells off, as it would with no stealth at all");
    }

    /// A status with no `sleeps` behaves as it did: a noise heard and a
    /// blow taken leave a snare on, and the snared is struck as anyone.
    #[test]
    fn a_noise_and_a_blow_leave_a_status_that_only_holds_on() {
        let mut room = bedroom(with_hearing);
        let at = Position(room.start.offset(1, 0));
        let snared = room
            .app
            .world_mut()
            .spawn((Actor, Blocks, at, Health::full(20), Faction(room.theirs), Hearing(HearingStats { threshold: 0, memory: 3, reach_pct: 100 })))
            .id();
        room.app.world_mut().write_message(ApplyStatus { target: snared, status: room.snared, turns: UNTIL_CURED, by: None, held_by: None });
        pass(&mut room.app, room.player);
        room.noise(8);
        assert_eq!(room.strike(snared), 2, "struck as anyone");
        assert!(room.app.world().get::<ActiveStatuses>(snared).unwrap().has(room.snared), "and still snared");
    }

    /// A field with a player in it and two warring sides, where `defs` are
    /// the statuses, play begun.
    fn field(defs: Vec<StatusDef>) -> (App, crate::testing::TwoSides, Entity, Point) {
        let mut app = headless_app();
        app.add_plugins((crate::fov::FovPlugin, crate::combat::CombatPlugin));
        let start = crate::testing::ground(&mut app);
        let sides = crate::testing::two_sides(&mut app);
        app.world_mut().resource_mut::<Registries>().statuses = Registry::from_defs(defs).unwrap();
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(6), RevealsMap, Faction(sides.ours))).id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
        (app, sides, player, start)
    }

    fn status(app: &App, name: &str) -> StatusId {
        app.world().resource::<Registries>().statuses.expect(name)
    }

    /// A status naming a side puts its holder on it the pass it lands and
    /// back on its own side the pass it runs out, with the side it had kept
    /// beside it meanwhile.
    #[test]
    fn a_status_naming_a_side_turns_its_holder_until_it_ends_and_gives_its_own_side_back() {
        let theirs = atglyph_rules::FactionId::from_raw(1);
        let (mut app, sides, player, start) = field(vec![StatusDef::new("turned").sides_with(theirs)]);
        let other = app.world_mut().spawn((Actor, Blocks, Position(start.offset(3, 0)), Faction(sides.ours))).id();
        let turned = status(&app, "turned");
        app.world_mut().write_message(ApplyStatus { target: other, status: turned, turns: 2, by: None, held_by: None });
        app.update();
        assert_eq!(app.world().get::<Faction>(other), Some(&Faction(sides.theirs)), "turned the pass it landed");
        assert_eq!(app.world().get::<SideWas>(other), Some(&SideWas(Faction(sides.ours))));
        for _ in 0..2 {
            app.world_mut().write_message(Intent::new(player, Wait));
            app.update();
        }
        assert!(!app.world().get::<ActiveStatuses>(other).unwrap().has(turned), "run out");
        assert_eq!(app.world().get::<Faction>(other), Some(&Faction(sides.ours)), "and back on its own side");
        assert!(app.world().get::<SideWas>(other).is_none());
    }

    /// What a status resists is resisted where a blow is weighed while the
    /// status is on, and not once it is cured.
    #[test]
    fn what_a_status_resists_is_resisted_while_it_is_held_and_not_after() {
        let kind = atglyph_rules::damage::DamageKindId::from_raw(0);
        let (mut app, _, player, _) = field(vec![StatusDef::new("warded").resists(kind, 40)]);
        let warded = status(&app, "warded");
        let mut own = Resistances::new();
        own.add(kind, 10);
        app.world_mut().entity_mut(player).insert(crate::combat::Resists(own));
        let resisted = |app: &mut App| {
            use bevy::ecs::system::RunSystemOnce;
            app.world_mut().run_system_once(move |loadout: crate::combat::Loadout| loadout.resistances(player).get(kind)).unwrap()
        };
        assert_eq!(resisted(&mut app), 10, "its own");
        app.world_mut().write_message(ApplyStatus { target: player, status: warded, turns: UNTIL_CURED, by: None, held_by: None });
        app.update();
        assert_eq!(resisted(&mut app), 50, "its own and the ward's");
        app.world_mut().write_message(RemoveStatus { target: player, status: warded });
        app.update();
        assert_eq!(resisted(&mut app), 10, "its own again");
        assert!(app.world().get::<StatusResists>(player).is_none(), "nothing kept for a status that is gone");
    }

    /// A kind's own rule for a status changes its stats while it holds it
    /// and gives them back when it lets go, and an actor without the rule
    /// holding the same status is not changed.
    #[test]
    fn a_kind_holding_a_status_has_its_stats_changed_until_it_lets_go_and_nobody_else_does() {
        let (mut app, _, player, start) = field(vec![StatusDef::new("burning")]);
        let stat_defs = Registry::from_defs(vec![StatDef::new("mending", 0)]).unwrap();
        let mending = stat_defs.expect("mending");
        app.world_mut().resource_mut::<Registries>().stats = stat_defs.clone();
        let burning = status(&app, "burning");
        let kind = app.world_mut().spawn((Actor, Blocks, Position(start.offset(2, 0)), WhileHolding(vec![(burning, vec![(mending, Op::Add(-100))])]))).id();
        let value = |app: &App, who: Entity| app.world().get::<StatBlock>(who).unwrap().value(mending, &stat_defs);
        for who in [kind, player] {
            app.world_mut().write_message(ApplyStatus { target: who, status: burning, turns: UNTIL_CURED, by: None, held_by: None });
        }
        app.update();
        assert_eq!((value(&app, kind), value(&app, player)), (-100, 0), "only the kind with the rule");
        app.update();
        assert_eq!(value(&app, kind), -100, "put on once, not every pass");
        app.world_mut().write_message(RemoveStatus { target: kind, status: burning });
        app.update();
        assert_eq!(value(&app, kind), 0, "and given back");
    }

    /// A holder that always stumbles, walled in on every side but one,
    /// steps that one way whichever it meant; walled in on every side, it
    /// steps as it meant, into the wall, and goes nowhere.
    #[test]
    fn a_holder_that_always_stumbles_steps_the_one_open_way_and_a_walled_in_one_goes_nowhere() {
        let (mut app, _, player, start) = field(vec![StatusDef::new("reeling").stumbles(100)]);
        let reeling = status(&app, "reeling");
        app.world_mut().write_message(ApplyStatus { target: player, status: reeling, turns: UNTIL_CURED, by: None, held_by: None });
        app.update();
        let around: Vec<Point> = Direction::ALL.into_iter().map(|d| start + d.offset()).filter(|p| *p != start.offset(1, 0)).collect();
        crate::testing::wall_off(&mut app, &around);
        app.world_mut().write_message(Intent::new(player, Step(Direction::West)));
        app.update();
        assert_eq!(app.world().get::<Position>(player).unwrap().0, start.offset(1, 0), "turned the one open way");
        let all: Vec<Point> = Direction::ALL.into_iter().map(|d| start.offset(1, 0) + d.offset()).collect();
        crate::testing::wall_off(&mut app, &all);
        app.world_mut().write_message(Intent::new(player, Step(Direction::West)));
        app.update();
        assert_eq!(app.world().get::<Position>(player).unwrap().0, start.offset(1, 0), "walled in, it went nowhere");
    }

    /// The run's seed is asked for by the statuses only where one of them
    /// stumbles, and then loudly when play begins.
    #[test]
    #[should_panic(expected = "a status that stumbles or falters draws from")]
    fn a_game_with_a_status_that_stumbles_and_no_seed_is_told_so_when_play_begins() {
        let mut app = headless_app();
        app.add_plugins(crate::fov::FovPlugin);
        let start = crate::testing::ground(&mut app);
        app.insert_resource(Registries { statuses: Registry::from_defs(vec![StatusDef::new("reeling").stumbles(100)]).unwrap(), ..Default::default() });
        app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(6), RevealsMap));
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
    }

    #[test]
    fn a_game_whose_statuses_never_stumble_plays_with_no_seed() {
        let mut app = headless_app();
        app.add_plugins(crate::fov::FovPlugin);
        let start = crate::testing::ground(&mut app);
        app.insert_resource(Registries { statuses: Registry::from_defs(vec![StatusDef::new("dazed")]).unwrap(), ..Default::default() });
        app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(6), RevealsMap));
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
    }

    /// A world with sides, minds and statuses, `grabbed` the one status, a
    /// status that grapples; the player at its middle, striking for 3, an
    /// ally of the player's to its west and a foe to its east, with no mind
    /// of its own, to grab with; the bump swapping allies, and every
    /// [`Grappled`] heard.
    struct Grip {
        app: App,
        player: Entity,
        start: Point,
        ally: Entity,
        grabber: Entity,
        grabbed: StatusId,
    }

    #[derive(Resource, Default)]
    struct HeldFast(Vec<Grappled>);

    fn hear_grappled(mut events: MessageReader<Grappled>, mut heard: ResMut<HeldFast>) {
        heard.0.extend(events.read().copied());
    }

    impl Grip {
        fn new() -> Self {
            let mut app = headless_app();
            app.add_plugins((crate::fov::FovPlugin, crate::combat::CombatPlugin, crate::minds::MindsPlugin));
            app.insert_resource(crate::bump::BumpRules::new().swap_allies());
            app.init_resource::<Heard>().add_systems(PostUpdate, hear);
            app.init_resource::<HeldFast>().add_systems(PostUpdate, hear_grappled);
            let start = crate::testing::ground(&mut app);
            let sides = crate::testing::two_sides(&mut app);
            let statuses = Registry::from_defs(vec![StatusDef::new("grabbed").grapples()]).unwrap();
            let grabbed = statuses.expect("grabbed");
            app.world_mut().resource_mut::<Registries>().statuses = statuses;
            let player = app
                .world_mut()
                .spawn((
                    Actor,
                    Player,
                    Blocks,
                    Position(start),
                    Viewshed::new(8),
                    Health::full(30),
                    Faction(sides.ours),
                    MeleeAttack::new(sides.kind, DiceRoll::flat(3)),
                ))
                .id();
            let ally = app.world_mut().spawn((Actor, Blocks, Position(start.offset(-1, 0)), Health::full(20), Faction(sides.ours))).id();
            let grabber = app.world_mut().spawn((Actor, Blocks, Position(start.offset(1, 0)), Health::full(20), Faction(sides.theirs))).id();
            app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
            app.update();
            app.update();
            Self { app, player, start, ally, grabber, grabbed }
        }

        /// Puts the grapple on the player, by `by`, and lets it land.
        fn grab(&mut self, by: Option<Entity>) {
            self.app.world_mut().write_message(ApplyStatus { target: self.player, status: self.grabbed, turns: 20, by, held_by: None });
            self.app.update();
            assert!(self.held(), "the grapple is on");
        }

        fn held(&self) -> bool {
            self.app.world().get::<ActiveStatuses>(self.player).unwrap().has(self.grabbed)
        }

        fn at(&self, who: Entity) -> Point {
            self.app.world().get::<Position>(who).unwrap().0
        }

        fn now(&self) -> u32 {
            self.app.world().resource::<Turns>().now()
        }

        fn press(&mut self, intent: Intent<Bump>) {
            self.app.world_mut().write_message(intent);
            self.app.update();
        }

        fn told(&self) -> Vec<Grappled> {
            self.app.world().resource::<HeldFast>().0.clone()
        }

        fn cured(&self) -> bool {
            self.app.world().resource::<Heard>().0.contains(&StatusEvent::Cured { target: self.player, status: self.grabbed })
        }
    }

    /// Grappled, the player's every step and its swap with an ally are
    /// refused at no time, the turn kept, and each refusal says who holds
    /// it; the grapple holds on throughout, its grappler beside it.
    #[test]
    fn a_grappled_actor_cannot_step_or_swap() {
        let mut grip = Grip::new();
        grip.grab(Some(grip.grabber));
        let (player, start, now) = (grip.player, grip.start, grip.now());
        let ways: Vec<Direction> = Direction::ALL.into_iter().filter(|d| *d != Direction::East).collect();
        for &d in &ways {
            grip.press(Intent::new(player, Bump(d)));
            assert_eq!(grip.at(player), start, "a bump {d:?} moved nobody");
            assert_eq!(grip.at(grip.ally), start.offset(-1, 0), "nor swapped the ally");
            assert_eq!(grip.now(), now, "and cost nothing");
            assert!(grip.app.world().get::<MyTurn>(player).is_some(), "the turn is kept");
        }
        for d in Direction::ALL {
            grip.app.world_mut().write_message(Intent::new(player, Step(d)));
            grip.app.update();
            assert_eq!((grip.at(player), grip.now()), (start, now), "a step {d:?} is refused for nothing");
        }
        let told = grip.told();
        assert_eq!(told.len(), ways.len() + 8, "each refusal told once: {told:?}");
        assert!(told.iter().all(|g| *g == Grappled { actor: player, by: grip.grabber, mover: player }), "naming who holds: {told:?}");
        assert!(grip.held(), "still held");
    }

    /// Held, the player still strikes its grappler and waits, each for its
    /// time, and the grapple holds on.
    #[test]
    fn a_grappled_actor_still_attacks_and_waits() {
        let mut grip = Grip::new();
        grip.grab(Some(grip.grabber));
        let (player, grabber, now) = (grip.player, grip.grabber, grip.now());
        grip.press(Intent::new(player, Bump(Direction::East)));
        assert_eq!(grip.app.world().get::<Health>(grabber).unwrap().current, 17, "the blow landed");
        assert_eq!(grip.now(), now + BASE_ACTION_COST, "for a turn");
        grip.app.world_mut().write_message(Intent::new(player, Wait));
        grip.app.update();
        assert_eq!(grip.now(), now + 2 * BASE_ACTION_COST, "and a wait for another");
        assert!(grip.held() && grip.told().is_empty(), "held, and nothing refused");
    }

    /// A grappled ally is held from a swap too: the player bumping it, with
    /// swapping allowed, changes places with nobody, spends no time, and is
    /// told who holds the ally.
    #[test]
    fn a_grappled_ally_is_not_swapped_with() {
        let mut grip = Grip::new();
        let (player, ally, grabber, start) = (grip.player, grip.ally, grip.grabber, grip.start);
        let here = grip.app.world().resource::<WorldMap>().current();
        grip.app.world_mut().write_message(crate::places::WarpRequest {
            actor: grabber,
            to: crate::places::Destination::Place { map: here, arrive: crate::places::Arrive::At(start.offset(-2, 0)) },
            after: None,
        });
        grip.app.update();
        grip.app.world_mut().write_message(ApplyStatus { target: ally, status: grip.grabbed, turns: 20, by: Some(grabber), held_by: None });
        grip.app.update();
        assert!(grip.app.world().get::<ActiveStatuses>(ally).unwrap().has(grip.grabbed), "the ally is held");
        let now = grip.now();
        grip.press(Intent::new(player, Bump(Direction::West)));
        assert_eq!((grip.at(player), grip.at(ally)), (start, start.offset(-1, 0)), "nobody changed places");
        assert_eq!(grip.now(), now, "and it cost nothing");
        assert!(grip.app.world().get::<MyTurn>(player).is_some(), "the turn is kept");
        assert_eq!(grip.told(), vec![Grappled { actor: ally, by: grabber, mover: player }], "told who holds the ally");
    }

    /// A grapple ends the pass its grappler is no longer there to hold: the
    /// pass it is killed, gone to another map, or a step away no more, and
    /// the player walks off at once.
    #[test]
    fn a_grapple_ends_when_its_source_dies_leaves_or_is_not_beside_it() {
        for case in ["dies", "leaves", "is not beside"] {
            let mut grip = Grip::new();
            grip.grab(Some(grip.grabber));
            let grabber = grip.grabber;
            match case {
                "dies" => {
                    let kind = grip.app.world().resource::<Registries>().damage_kinds.expect("kinetic");
                    grip.app.world_mut().write_message(crate::combat::DamageEvent::new(grabber, atglyph_rules::Hit::from_source(None, kind, 1000)));
                }
                "leaves" => {
                    grip.app.world_mut().entity_mut(grabber).insert(OnMap(MapId(1)));
                }
                _ => {
                    let here = grip.app.world().resource::<WorldMap>().current();
                    let to = grip.start.offset(3, 0);
                    grip.app.world_mut().write_message(crate::places::WarpRequest {
                        actor: grabber,
                        to: crate::places::Destination::Place { map: here, arrive: crate::places::Arrive::At(to) },
                        after: None,
                    });
                }
            }
            grip.app.update();
            assert!(!grip.held() && grip.cured(), "{case}: the grapple ended in that pass");
            let player = grip.player;
            grip.press(Intent::new(player, Bump(Direction::South)));
            assert_eq!(grip.at(player), grip.start.offset(0, 1), "{case}: and the player walks");
        }
    }

    /// A grapple nobody put on holds nobody: the player walks as ever, and
    /// the status runs its time.
    #[test]
    fn a_grapple_with_no_source_holds_nothing() {
        let mut grip = Grip::new();
        grip.grab(None);
        let player = grip.player;
        grip.press(Intent::new(player, Bump(Direction::South)));
        assert_eq!(grip.at(player), grip.start.offset(0, 1), "it walked");
        assert!(grip.told().is_empty() && grip.held(), "refused nothing, and the status stays on");
    }

    /// A grappler killed in the very pass its grab lands never holds the
    /// player: the next press walks, and the grapple is gone.
    #[test]
    fn a_grappler_dying_the_pass_it_grapples_frees_the_held() {
        let mut grip = Grip::new();
        let (player, grabber, grabbed) = (grip.player, grip.grabber, grip.grabbed);
        let kind = grip.app.world().resource::<Registries>().damage_kinds.expect("kinetic");
        grip.app.world_mut().write_message(ApplyStatus { target: player, status: grabbed, turns: 20, by: Some(grabber), held_by: None });
        grip.app.world_mut().write_message(crate::combat::DamageEvent::new(grabber, atglyph_rules::Hit::from_source(None, kind, 1000)));
        grip.app.update();
        assert!(grip.app.world().get::<Actor>(grabber).is_none(), "the grappler died the pass its grab landed");
        assert!(!grip.held() && grip.cured(), "and the grapple ended with it, in that pass");
        grip.press(Intent::new(player, Bump(Direction::South)));
        assert_eq!(grip.at(player), grip.start.offset(0, 1), "the player was never frozen");
        assert!(grip.told().is_empty(), "nothing was refused");
        assert!(!grip.held(), "and the grapple is gone");
    }

    /// Grappled, the player goes through no way of its own will, refused at
    /// no time and told who holds it; free, the same press takes it through.
    #[test]
    fn a_grappled_player_cannot_go_through_a_way() {
        for grappled in [true, false] {
            let mut grip = Grip::new();
            let (player, start) = (grip.player, grip.start);
            let beyond = start.offset(5, 5);
            let way = crate::places::Destination::Place { map: MapId::ZERO, arrive: crate::places::Arrive::At(beyond) };
            grip.app.world_mut().spawn((Position(start), crate::places::Transition { to: way }));
            if grappled {
                grip.grab(Some(grip.grabber));
            } else {
                grip.app.update();
            }
            let now = grip.now();
            grip.app.world_mut().write_message(Intent::new(player, crate::places::GoThrough));
            grip.app.update();
            if grappled {
                assert_eq!((grip.at(player), grip.now()), (start, now), "held, it went nowhere, for nothing");
                assert_eq!(grip.told(), vec![Grappled { actor: player, by: grip.grabber, mover: player }], "and was told who holds it");
            } else {
                assert_eq!(grip.at(player), beyond, "free, it went through");
            }
        }
    }
}
