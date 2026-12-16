//! The turn loop.
//!
//! Four sets make one pass of the [`Turn`](crate::plugin::Turn) schedule:
//! the scheduler deals a turn, minds decide what to do with it, the engine
//! resolves what it knows how to resolve, and the scheduler puts the actor
//! back. The runner in [`plugin`](crate::plugin) repeats the pass within a
//! frame until the player holds a turn or nothing moves, so every monster
//! due before the player's next turn acts in the frame the player did. An
//! actor holding [`MyTurn`] is out of the queue until something reports
//! [`ActionDone`] or [`ActionRefused`] for it, and is put back as far ahead
//! as its action costs at its speed, as [`Speeds`] reads it: its own
//! [`Speed`], and the stat [`TurnRules`] names, which is what makes haste
//! and slowness statuses. A game that splits the paces times each action
//! at the speed of its [`Pace`] instead: moving, attacking, or the common
//! one.

pub use atglyph_core::turn::Pace;
use atglyph_core::turn::{BASE_ACTION_COST, paced, scaled_cost, step_cost};
use atglyph_core::{Direction, Point, TurnQueue};
use atglyph_grid::{Footing, SpatialGrid};
use atglyph_rules::{StatChange, StatId};
use bevy::prelude::*;
use std::ops::RangeInclusive;

use crate::combat::AttackSpeed;
use crate::components::{Actor, Blocks, CastSpeed, MyTurn, Player, Position, Speed, Viewshed};
use crate::cue::CueWait;
use crate::items::Equipped;
use crate::places::{MapId, OnMap};
use crate::registries::Registries;
use crate::status::StatBlock;
use crate::world::WorldMap;

/// The scheduler.
#[derive(Resource, Debug, Default, Deref, DerefMut)]
pub struct Turns {
    #[deref]
    queue: TurnQueue<Entity>,
    /// The last whole turn a [`TurnEnd`] was emitted for.
    last_turn: u32,
    /// Whether the current pass dealt, advanced or requeued anything. The
    /// runner clears it before a pass and stops when a pass leaves it clear.
    pub(crate) progress: bool,
    /// Actors spawned somewhere play is not, waiting to be admitted until
    /// it is: see [`admit_new_actors`]. In the order they were spawned.
    arriving: Vec<Entity>,
}

impl Turns {
    /// Whole turns elapsed.
    pub fn turn_number(&self) -> u32 {
        self.queue.now() / BASE_ACTION_COST
    }

    /// Marks this pass as having done something, so the runner deals
    /// another rather than reading it as an idle queue.
    ///
    /// For a resolver whose work lands a pass later than the turn that
    /// started it: see [`Airborne`](crate::cue::Airborne), whose landings
    /// are the only ones in the engine.
    pub(crate) fn made_progress(&mut self) {
        self.progress = true;
    }

    /// The clock and every waiting entry, for saving.
    pub fn export(&self) -> (u32, Vec<(Entity, u32)>) {
        (self.queue.now(), self.queue.entries().collect())
    }

    /// Replaces the clock and the queue with a saved one. Entries keep
    /// their times; ties among them fall back to the order given.
    pub fn import(&mut self, now: u32, entries: impl IntoIterator<Item = (Entity, u32)>) {
        self.queue = TurnQueue::new();
        self.queue.set_now(now);
        for (e, time) in entries {
            self.queue.insert_at(e, time);
        }
        self.last_turn = self.turn_number();
    }
}

/// How fast the turns run while nobody is waited on.
///
/// The loop stops for a player holding a turn, which is the only pace a
/// game somebody plays needs: the world moves when the player does. A run
/// nobody plays has nothing to stop for, and unpaced it is over in a few
/// frames. A pace is game time allowed per second of the wall clock: the
/// loop earns it each frame and spends it as the turn clock advances, so a
/// fight is watched at the speed it is set to whatever the frame rate.
///
/// Passes that do not move the clock are free, so everyone due at one
/// reading acts in one frame, and a pass that jumps the clock a long way
/// is paid off over the frames after it rather than refused. The pace only
/// decides how many passes a frame runs, never what a pass does, so the
/// same seed plays the same run at any pace, stopped and started or not.
///
/// A spent pace stops turns being dealt and nothing else: every frame
/// still runs a pass, so a turn already dealt is resolved, a player's
/// intent is answered in the frame it was written, and a warp or a
/// reaction asked for while the turns are stopped is still answered.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct WatchPace {
    /// Hundredths of a step per second, or `None` for as fast as the loop
    /// runs.
    rate: Option<u32>,
    /// Game time earned and not yet spent, in millionths of a hundredth of
    /// a step, so a frame of a few milliseconds earns a whole number.
    credit: i64,
}

impl WatchPace {
    /// The most a slow frame earns, in microseconds of wall clock: a hitch
    /// is not answered by a burst of turns nobody saw.
    const MOST_EARNED_MICROS: i64 = 250_000;

    /// As fast as the loop runs, which is the default and what a game
    /// somebody plays wants.
    #[cfg(test)]
    pub(crate) const fn unpaced() -> Self {
        Self { rate: None, credit: 0 }
    }

    /// `hundredths` of a step of game time for each second watched: 100 is
    /// one ordinary step a second.
    #[cfg(test)]
    pub(crate) const fn per_second(hundredths: u32) -> Self {
        Self { rate: Some(hundredths), credit: 0 }
    }

    /// No turn is dealt until the pace is changed.
    #[cfg(test)]
    pub(crate) const fn stopped() -> Self {
        Self::per_second(0)
    }

    /// Earns what `elapsed` of the wall clock allows.
    pub(crate) fn earn(&mut self, elapsed: std::time::Duration) {
        let Some(rate) = self.rate else { return };
        let micros = i64::try_from(elapsed.as_micros()).unwrap_or(i64::MAX).min(Self::MOST_EARNED_MICROS);
        // Never above what one capped frame earns: a pace left idle, with
        // nothing to deal, does not save up a burst for when there is.
        self.credit = (self.credit + i64::from(rate) * micros).min(i64::from(rate) * Self::MOST_EARNED_MICROS);
    }

    /// Pays for the turn clock having advanced by `hundredths`.
    pub(crate) fn spend(&mut self, hundredths: u32) {
        if self.rate.is_some() {
            self.credit -= i64::from(hundredths) * 1_000_000;
        }
    }

    /// Whether the pace allows no more game time this frame.
    pub(crate) fn is_spent(&self) -> bool {
        self.rate.is_some() && self.credit <= 0
    }
}

/// Who is standing where on the current map. Only entities with
/// [`Blocks`] are indexed. Other maps' indexes are kept aside and swapped
/// in when the player goes there.
///
/// A body stands in one place, so the index holds each entity at most
/// once, across every map: indexing one already indexed moves it rather
/// than adding a second entry. Two writers that each index the same body,
/// as a continued run's restore and the first frame's admission both do,
/// would otherwise leave a phantom behind when it steps away, since a
/// removal takes out one entry. Reads go through to the current map's
/// [`SpatialGrid`]; writes go through here, which keeps the reverse index
/// that makes the rule cheap.
#[derive(Resource, Debug, Default, Deref)]
pub struct Occupancy {
    #[deref]
    grid: SpatialGrid<Entity>,
    current: MapId,
    stash: std::collections::BTreeMap<MapId, SpatialGrid<Entity>>,
    /// Where each indexed entity stands. A `BTreeMap` for an order that is
    /// the same every run.
    standing: std::collections::BTreeMap<Entity, (MapId, Point)>,
}

impl Occupancy {
    /// The map the index is of.
    pub fn current(&self) -> MapId {
        self.current
    }

    /// Indexes `e` at `p` on `map`, whether or not that is the current map.
    /// One already indexed is moved: off wherever it stood, onto `p`, and
    /// indexing it where it already stands changes nothing.
    pub fn insert_on(&mut self, map: MapId, p: Point, e: Entity) {
        if let Some((was_map, was)) = self.standing.insert(e, (map, p)) {
            if (was_map, was) == (map, p) {
                return;
            }
            self.grid_mut(was_map).remove(was, e);
        }
        self.grid_mut(map).insert(p, e);
    }

    /// Indexes `e` at `p` on the current map, moving it if it stood
    /// anywhere else, as [`insert_on`](Self::insert_on).
    pub fn insert(&mut self, p: Point, e: Entity) {
        self.insert_on(self.current, p, e);
    }

    /// Takes `e` off `p` on `map`, whether or not that is the current map.
    /// Returns whether it stood there.
    pub(crate) fn remove_on(&mut self, map: MapId, p: Point, e: Entity) -> bool {
        if self.standing.get(&e) != Some(&(map, p)) {
            return false;
        }
        self.standing.remove(&e);
        self.grid_mut(map).remove(p, e)
    }

    /// Takes `e` off `p` on the current map. Returns whether it stood there.
    pub fn remove(&mut self, p: Point, e: Entity) -> bool {
        self.remove_on(self.current, p, e)
    }

    /// Moves `e` from `from` to `to` on the current map. Returns whether it
    /// stood at `from`; one that did not is left where it was.
    pub fn relocate(&mut self, e: Entity, from: Point, to: Point) -> bool {
        if !self.remove(from, e) {
            return false;
        }
        self.insert(to, e);
        true
    }

    /// The index of `map`, made empty if it had none.
    fn grid_mut(&mut self, map: MapId) -> &mut SpatialGrid<Entity> {
        if map == self.current { &mut self.grid } else { self.stash.entry(map).or_default() }
    }

    /// Whether anything stands on `p` on `map`, whether or not that is the
    /// current map.
    pub fn is_occupied_on(&self, map: MapId, p: Point) -> bool {
        if map == self.current { self.grid.is_occupied(p) } else { self.stash.get(&map).is_some_and(|grid| grid.is_occupied(p)) }
    }

    /// Swaps in the index for `map`, keeping the current one aside.
    pub fn switch(&mut self, map: MapId) {
        if map == self.current {
            return;
        }
        let incoming = self.stash.remove(&map).unwrap_or_default();
        let outgoing = std::mem::replace(&mut self.grid, incoming);
        self.stash.insert(self.current, outgoing);
        self.current = map;
    }
}

/// One thing an actor can do with its turn.
///
/// The engine ships the actions every roguelike needs, each owned by the
/// module that owns the mechanic: [`Step`] and [`Wait`] here,
/// [`Attack`](crate::combat::Attack) in combat, the item actions in
/// items, [`Open`](crate::doors::Open) and `Close`
/// in doors, [`GoThrough`](crate::places::GoThrough) in places. A game
/// adds its own by implementing this on a type of its own, registering it
/// with [`EngineApp::add_action`](crate::app::EngineApp::add_action), and resolving it in
/// [`TurnSet::Resolve`](crate::plugin::TurnSet::Resolve). There is no
/// list of actions anywhere for a new one to be added to.
///
/// An action may instead be an alternate: one that comes to another. It is
/// read in [`ResolveSet::Redirect`](crate::plugin::ResolveSet::Redirect),
/// the intent it comes to is written, and nothing is claimed, so the
/// resolver of that intent spends the turn. [`Bump`](crate::bump::Bump),
/// which comes to a step, an opening or a blow, is the engine's own.
pub trait Action: Send + Sync + 'static {}

/// A decision for the actor holding [`MyTurn`]: written by the game's input
/// system in [`EngineSet::Input`](crate::plugin::EngineSet::Input) for the
/// player, and by minds in [`TurnSet::Decide`](crate::plugin::TurnSet::Decide)
/// for everyone else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Intent<A: Action> {
    /// Who.
    pub actor: Entity,
    /// What.
    pub action: A,
}

impl<A: Action> Message for Intent<A> {}

impl<A: Action> Intent<A> {
    /// An intent for `actor` to do `action`.
    pub fn new(actor: Entity, action: A) -> Self {
        Self { actor, action }
    }
}

/// Step one cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step(pub Direction);
impl Action for Step {}

/// Do nothing for one action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wait;
impl Action for Wait {}

/// Who has already chosen and who has already acted, this pass.
///
/// One turn is one action. A resolver claims the actor before it resolves,
/// so a second intent in the same pass finds the turn spent, whatever kind
/// of action it is. A game's own decider claims in
/// [`TurnSet::Decide`](crate::plugin::TurnSet::Decide) so the minds leave
/// that actor alone.
#[derive(Resource, Debug, Default)]
pub struct Acting {
    decided: Vec<Entity>,
    acted: Vec<Entity>,
    /// Players refused by [`Resolution::refuse`] this pass: answered, so
    /// the sweep does not refuse them again, but not claimed, so another
    /// intent from the same press may still spend the turn.
    refused: Vec<Entity>,
}

impl Acting {
    /// Claims the right to choose for `actor` this pass. False if
    /// something already chose.
    pub(crate) fn claim_decision(&mut self, actor: Entity) -> bool {
        Self::mark(&mut self.decided, actor)
    }

    /// Whether something has already chosen for `actor` this pass.
    pub(crate) fn has_decided(&self, actor: Entity) -> bool {
        self.decided.contains(&actor)
    }

    /// Claims the actor's turn for resolution. False if it already acted.
    pub(crate) fn claim_action(&mut self, actor: Entity) -> bool {
        Self::mark(&mut self.acted, actor)
    }

    /// Whether `actor` has already acted this pass.
    pub(crate) fn has_acted(&self, actor: Entity) -> bool {
        self.acted.contains(&actor)
    }

    /// Whether the player `actor` asked for something this pass that was
    /// refused by [`Resolution::refuse`]: answered without its turn being
    /// spent, so [`has_acted`](Self::has_acted) does not see it, though
    /// the player did ask.
    pub(crate) fn was_refused(&self, actor: Entity) -> bool {
        self.refused.contains(&actor)
    }

    fn mark(list: &mut Vec<Entity>, actor: Entity) -> bool {
        if list.contains(&actor) {
            return false;
        }
        list.push(actor);
        true
    }
}

/// How a resolver spends a turn: the claim that keeps one turn to one
/// action, and the outcome that puts the actor back in the queue.
///
/// Every resolver has one shape, the engine's and a game's alike: claim
/// the actor holding the turn, attempt the action, say how it went. The
/// rule for a failure lives here and nowhere else. The player keeps its
/// turn and may try something else, and anyone else is charged and moves
/// on, because a monster handed a free retry asks again forever. A
/// resolver that wrote [`ActionRefused`] itself had to remember that; one
/// that calls [`failed`](Self::failed) cannot get it wrong.
#[derive(bevy::ecs::system::SystemParam)]
pub struct Resolution<'w, 's> {
    acting: ResMut<'w, Acting>,
    finished: MessageWriter<'w, ActionDone>,
    refusals: MessageWriter<'w, ActionRefused>,
    holding: Query<'w, 's, (), With<MyTurn>>,
    players: Query<'w, 's, (), With<Player>>,
}

impl Resolution<'_, '_> {
    /// Claims `actor`'s turn for this resolver. False when it holds no turn
    /// or something already spent this one, and the intent is then stale
    /// or a second choice: skip it.
    pub fn claim(&mut self, actor: Entity) -> bool {
        self.holding.contains(actor) && self.acting.claim_action(actor)
    }

    /// Refuses an intent that found nothing to act on, without claiming
    /// the player's turn: a game may read one key as two asks, a way
    /// through and what is here, and the press should still do the one
    /// that found something. The player is noted as refused for the pass,
    /// once, so [`sweep_unclaimed`] does not refuse the same ask again.
    /// Anyone else is claimed and charged as by [`failed`](Self::failed),
    /// so a monster's refusal is never a second action beside another of
    /// the same pass.
    pub(crate) fn refuse(&mut self, actor: Entity, cost: u32) {
        if !self.holding.contains(actor) || self.acting.has_acted(actor) {
            return;
        }
        if self.players.contains(actor) {
            if Acting::mark(&mut self.acting.refused, actor) {
                self.refusals.write(ActionRefused { actor });
            }
        } else if self.acting.claim_action(actor) {
            self.finished.write(ActionDone { actor, cost, pace: Pace::Other });
        }
    }

    /// Whether something already spent `actor`'s turn this pass.
    pub(crate) fn spent(&self, actor: Entity) -> bool {
        self.acting.has_acted(actor)
    }

    /// Whether `actor` was answered this pass, its turn spent or refused
    /// by [`refuse`](Self::refuse), so a sweep owes it nothing.
    fn answered(&self, actor: Entity) -> bool {
        self.acting.has_acted(actor) || self.acting.refused.contains(&actor)
    }

    /// The action happened and owes `cost` hundredths of a step, before
    /// speed, at the common pace: [`done_as`](Self::done_as) with
    /// [`Pace::Other`].
    pub fn done(&mut self, actor: Entity, cost: u32) {
        self.done_as(actor, cost, Pace::Other);
    }

    /// The action happened and owes `cost` hundredths of a step, before
    /// the speed of `pace`: a step reports [`Pace::Move`] and a blow
    /// struck [`Pace::Attack`], which only a game that splits its paces
    /// tells apart.
    pub fn done_as(&mut self, actor: Entity, cost: u32, pace: Pace) {
        self.finished.write(ActionDone { actor, cost, pace });
    }

    /// The action could not be done. The player keeps its turn at no
    /// cost; anyone else is charged `cost`, what the attempt would have
    /// taken, and moves on, at the common pace: [`failed_as`](Self::failed_as)
    /// with [`Pace::Other`].
    pub fn failed(&mut self, actor: Entity, cost: u32) {
        self.failed_as(actor, cost, Pace::Other);
    }

    /// [`failed`](Self::failed), charging anyone but the player `cost` at
    /// the speed of `pace`: a step into a wall takes a mover as long as a
    /// step would.
    pub fn failed_as(&mut self, actor: Entity, cost: u32, pace: Pace) {
        if self.players.contains(actor) {
            self.refusals.write(ActionRefused { actor });
        } else {
            self.finished.write(ActionDone { actor, cost, pace });
        }
    }
}

/// Forgets the pass that just ended. First thing in every pass.
pub(crate) fn start_pass(mut acting: ResMut<Acting>) {
    acting.decided.clear();
    acting.acted.clear();
    acting.refused.clear();
}

/// An actor finished an action and owes `cost` of game time, at the speed
/// of `pace`.
#[derive(Message, Debug, Clone, Copy)]
pub struct ActionDone {
    /// Who.
    pub actor: Entity,
    /// In hundredths of a normal step, before speed.
    pub cost: u32,
    /// Which of the actor's speeds `cost` is scaled by, as [`Speeds::pace`]
    /// reads it: one and the same unless [`TurnRules::split_paces`] is set.
    pub pace: Pace,
}

/// An actor tried something that could not be done. No time passes, and
/// the actor keeps its turn.
///
/// Only ever written for the player: a non-player handed a free retry loops
/// forever. Write it through [`Resolution::failed`], which checks that.
#[derive(Message, Debug, Clone, Copy)]
pub struct ActionRefused {
    /// Who.
    pub actor: Entity,
}

/// An actor stepped from one cell to the next under its own power.
///
/// Written by the move resolver for every step it lets through, and only
/// then: a warp, a shove or a swap is not a step. What reads it is what
/// cares that someone walked, such as the noise their feet made.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stepped {
    /// Who.
    pub actor: Entity,
    /// From where.
    pub from: Point,
    /// To where.
    pub to: Point,
}

/// A whole turn has passed. Per-turn simulations subscribe to this.
#[derive(Message, Debug, Clone, Copy)]
pub struct TurnEnd {
    /// Whole turns elapsed.
    pub turn: u32,
}

/// Whether an actor at `pos` on `on` stands where play is: on the current
/// map, inside its bounds. Anywhere else it can neither act nor be seen,
/// and an unset [`OnMap`] is map zero.
fn where_play_is(map: &WorldMap, pos: Point, on: Option<&OnMap>) -> bool {
    on.map(|m| m.0).unwrap_or(MapId::ZERO) == map.current() && map.is_loaded(pos)
}

/// What stops a turn being dealt though the queue has one due.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Brakes<'w> {
    cue_wait: Res<'w, CueWait>,
    pace: Res<'w, WatchPace>,
    /// The free strikes asked for and not yet landed, in a game with combat.
    follow_ups: Option<Res<'w, Messages<crate::combat::FreeStrike>>>,
}

impl Brakes<'_> {
    /// Whether nothing is to be dealt this pass.
    ///
    /// While something flies: what it does when it lands comes before
    /// whatever the next actor would do. While a free strike waits: it
    /// belongs to the round of the blow it follows, so it lands, with its
    /// damage, before anyone moves or raises a shield again. And while the
    /// pace has no game time left to give: the rest of the pass still
    /// runs, so what was asked for is answered, but nobody new is given a
    /// turn and the clock stays where it is.
    fn on(&self) -> bool {
        self.cue_wait.in_flight() || self.follow_ups.as_ref().is_some_and(|asked| !asked.is_empty()) || self.pace.is_spent()
    }
}

/// Deals the next turn if nobody holds one.
///
/// Actors that were admitted and have since been left behind, on another
/// map or outside the loaded window, are frozen: they are put back for a
/// full step without acting, so a distant crowd costs nothing per pass.
/// An actor that has never been where play is was never admitted at all;
/// see [`admit_new_actors`].
/// The clock advances at most once per pass, so a queue holding only
/// frozen actors moves time forward one step at a time rather than racing
/// ahead inside the loop.
pub(crate) fn schedule(
    mut commands: Commands,
    mut turns: ResMut<Turns>,
    mut ends: MessageWriter<TurnEnd>,
    holding: Query<Entity, With<MyTurn>>,
    actors: Query<(&Position, Option<&OnMap>), With<Actor>>,
    map: Res<WorldMap>,
    brakes: Brakes,
) {
    if !holding.is_empty() || brakes.on() {
        return;
    }
    let mut advanced = false;
    // Bounded: an actor frozen outside the window is requeued each pass,
    // so a queue of only frozen actors would otherwise spin.
    for _ in 0..64 {
        match turns.queue.pop_due(|e| actors.contains(e)) {
            Some(entity) => {
                let Ok((pos, on)) = actors.get(entity) else { continue };
                if !where_play_is(&map, pos.0, on) {
                    debug!("actor {entity:?} at {:?} is on another map or outside the loaded window; frozen", pos.0);
                    turns.queue.insert_after(entity, BASE_ACTION_COST);
                    continue;
                }
                commands.entity(entity).insert(MyTurn);
                turns.progress = true;
                return;
            }
            None => {
                if advanced || !turns.queue.advance_to_next() {
                    return;
                }
                advanced = true;
                turns.progress = true;
                // One end for every whole turn crossed, so a jump of two,
                // when everyone is slow, is two turns to whatever counts
                // them: a tick, a fire, a breath of gas.
                let turn = turns.queue.now() / BASE_ACTION_COST;
                for ended in turns.last_turn + 1..=turn {
                    ends.write(TurnEnd { turn: ended });
                }
                turns.last_turn = turns.last_turn.max(turn);
            }
        }
    }
}

/// Every actor, as admission asks whether it has arrived: whether it is
/// the player, and where it stands, if anywhere yet.
type Arrivals<'w, 's> = Query<'w, 's, (Has<Player>, Option<&'static Position>, Option<&'static OnMap>), With<Actor>>;

/// Puts newly spawned actors into the queue and the occupancy index.
///
/// An actor is admitted when it first stands where play is, on the current
/// map inside the loaded window, which for most is the pass after it was
/// spawned. One spawned anywhere else waits, out of the queue, and is
/// admitted the pass it arrives: a player spawned at the origin and warped
/// onto its first map as a run begins, or a crowd placed on a map nobody
/// has gone to yet. Admitted at once and left to [`schedule`], such an
/// actor would be frozen a step forward each time it came due before it
/// got there, and the player would arrive a step or two behind the
/// monsters its own arrival put there.
///
/// Actors admitted in one pass go in with the player first and the rest in
/// the order of where they stand, by row and then column. A query's
/// iteration order follows the archetypes as they happened to be created,
/// which a new component anywhere in the engine can reorder, and an
/// entity's number is not the order it was spawned in, since Bevy hands a
/// freed number to the next spawn, so a light made a moment earlier would
/// renumber every monster after it; the first turn of a run must depend on
/// neither. Two that block never share a cell, and the number settles only
/// two that do not, admitted together where they stand together.
pub(crate) fn admit_new_actors(
    mut turns: ResMut<Turns>,
    mut occupancy: ResMut<Occupancy>,
    map: Res<WorldMap>,
    added_actors: Query<Entity, Added<Actor>>,
    actors: Arrivals,
    added_blockers: Query<(Entity, &Position, Option<&OnMap>), Added<Blocks>>,
) {
    let mut waiting = std::mem::take(&mut turns.arriving);
    waiting.extend(added_actors.iter());
    let mut fresh: Vec<(bool, i32, i32, Entity)> = Vec::new();
    for e in waiting {
        // Despawned, no longer an actor, already queued, or seen twice:
        // nothing to admit.
        let Ok((player, pos, on)) = actors.get(e) else { continue };
        if turns.queue.contains(e) || fresh.iter().any(|(.., f)| *f == e) || turns.arriving.contains(&e) {
            continue;
        }
        match pos {
            Some(pos) if where_play_is(&map, pos.0, on) => fresh.push((!player, pos.0.y, pos.0.x, e)),
            _ => turns.arriving.push(e),
        }
    }
    fresh.sort();
    for (.., e) in fresh {
        turns.queue.insert_now(e);
    }
    let here = occupancy.current();
    for (e, pos, on) in &added_blockers {
        occupancy.insert_on(on.map(|m| m.0).unwrap_or(here), pos.0, e);
    }
}

/// The actor holding the turn, as the resolver sees it.
pub(crate) type TurnHolder<'w, 's> = Query<'w, 's, (&'static mut Position, Option<&'static mut Viewshed>, Has<Blocks>, Option<&'static Passes>), With<MyTurn>>;

/// The actor holding the turn, as the cleanup sees it.
type Holding<'w, 's> = Query<'w, 's, (Entity, Has<Player>), With<MyTurn>>;

/// Whether the mover is held in place, and where everyone but the actor
/// holding the turn stands, which is where its grappler is asked for.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Grasp<'w, 's> {
    held: crate::status::HeldInPlace<'w, 's>,
    bystanders: Query<'w, 's, &'static Position, Without<MyTurn>>,
}

impl Grasp<'_, '_> {
    /// Whether the mover, standing at `at`, is held in place; when it is,
    /// the refusal is written as [`Grappled`](crate::status::Grappled).
    pub(crate) fn refuses(&mut self, actor: Entity, at: Point) -> bool {
        let bystanders = &self.bystanders;
        self.held.refuses(actor, at, |e| bystanders.get(e).ok().map(|p| p.0))
    }
}

/// Resolves a move.
///
/// A move into an unwalkable or occupied cell is refused for the player
/// and treated as a wait for anyone else, which is what keeps a blocked
/// monster from retrying forever. A shut door is unwalkable: opening one
/// is [`Open`](crate::doors::Open), which a [`Bump`](crate::bump::Bump)
/// comes to when that is what is in the way. So is every step of a mover
/// held in place by a grapple, told as [`Grappled`](crate::status::Grappled).
pub(crate) fn resolve_moves(
    mut intents: MessageReader<Intent<Step>>,
    mut resolution: Resolution,
    map: Res<WorldMap>,
    mut occupancy: ResMut<Occupancy>,
    mut actors: TurnHolder,
    mut stepped: MessageWriter<Stepped>,
    mut grasp: Grasp,
) {
    for intent in intents.read() {
        if !resolution.claim(intent.actor) {
            debug!("actor {:?} holds no turn or already acted this pass; dropped {:?}", intent.actor, intent.action);
            continue;
        }
        let Ok((mut pos, viewshed, blocks, passes)) = actors.get_mut(intent.actor) else {
            resolution.failed_as(intent.actor, BASE_ACTION_COST, Pace::Move);
            continue;
        };
        if grasp.refuses(intent.actor, pos.0) {
            resolution.failed_as(intent.actor, BASE_ACTION_COST, Pace::Move);
            continue;
        }
        let dir = intent.action.0;
        let target = pos.0 + dir.offset();
        let passes = passes.copied().unwrap_or_default();
        // Nobody steps off a chasm they are already falling into.
        let falling = map.footing(pos.0) == Footing::Drop;
        if falling || occupancy.is_occupied(target) || !corner_ok(&map, pos.0, dir, passes) || !stands(&map, target, passes) {
            resolution.failed_as(intent.actor, BASE_ACTION_COST, Pace::Move);
            continue;
        }
        let cost = step_cost(map.cost(target).unwrap_or(BASE_ACTION_COST), dir.is_diagonal());
        if blocks {
            occupancy.relocate(intent.actor, pos.0, target);
        }
        stepped.write(Stepped { actor: intent.actor, from: pos.0, to: target });
        pos.0 = target;
        if let Some(mut v) = viewshed {
            v.dirty = true;
        }
        resolution.done_as(intent.actor, cost, Pace::Move);
    }
}

/// What a walker steps through that stops everyone else: rock, which is
/// every cell nobody stands on that is neither a door nor a liquid, shut
/// doors, which it passes without opening, and deep water, which it swims.
/// One held to deep water stands nowhere else.
///
/// The move resolver and every mind read it: a walker that has it steps
/// where [`Passes::through`] says and squeezes past a corner beside any
/// such cell, and a mind's ways are flooded over the same ground, so one
/// that passes rock takes the straight line to its prey. Never off the
/// map, and never onto a cell somebody stands in, rock or not. Absent,
/// or all `false`, a walker walks as everyone does.
#[derive(Component, Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Passes {
    /// Steps into rock: a cell nobody can stand on that is neither a door
    /// nor a liquid.
    pub solid: bool,
    /// Steps onto a shut door, locked or not, and leaves it shut.
    pub shut_doors: bool,
    /// Swims: steps onto deep water as onto floor.
    pub deep: bool,
    /// Stands on deep water and on nothing else, a creature of the water.
    pub only_deep: bool,
}

impl Passes {
    /// Whether nothing is passed: a walker that walks as everyone does.
    pub fn is_none(&self) -> bool {
        !self.solid && !self.shut_doors && !self.deep && !self.only_deep
    }

    /// Whether a walker passing this can stand on `p` of the current map:
    /// deep water alone if it is held to that; otherwise a cell on the map
    /// that anyone can stand on, deep water if it swims, a shut door if it
    /// passes those, or rock if it passes that. Never a chasm or lava,
    /// which are no rock to pass.
    pub fn through(&self, map: &WorldMap, p: Point) -> bool {
        if !map.is_loaded(p) {
            return false;
        }
        let footing = map.footing(p);
        if self.only_deep {
            return footing == Footing::Deep;
        }
        if map.is_walkable(p) {
            return true;
        }
        match footing {
            Footing::Deep => self.deep,
            Footing::Drop | Footing::Molten => false,
            Footing::Ground => match map.opens(p) {
                Some(_) => self.shut_doors,
                None => self.solid,
            },
        }
    }
}

/// A diagonal step may squeeze only between two orthogonals that let it
/// past, by [`WorldMap::lets_diagonal_past`], the rule every view a mind
/// paths over answers too; or, for a walker that passes something, between
/// two it could stand on itself, since what it walks through has no
/// corner to catch it.
pub(crate) fn corner_ok(map: &WorldMap, from: Point, dir: Direction, passes: Passes) -> bool {
    if !dir.is_diagonal() {
        return true;
    }
    let (dx, dy) = dir.delta();
    let past = |p: Point| map.lets_diagonal_past(p) || (!passes.is_none() && passes.through(map, p));
    past(from.offset(dx, 0)) && past(from.offset(0, dy))
}

/// Whether a walker passing `passes` can stand on `p`: where anyone can,
/// or, if it passes something, wherever [`Passes::through`] says.
pub(crate) fn stands(map: &WorldMap, p: Point, passes: Passes) -> bool {
    if passes.is_none() { map.is_walkable(p) } else { passes.through(map, p) }
}

/// Resolves a wait: the turn passes and nothing else happens.
pub(crate) fn resolve_waits(mut intents: MessageReader<Intent<Wait>>, mut resolution: Resolution) {
    for intent in intents.read() {
        if resolution.claim(intent.actor) {
            resolution.done(intent.actor, BASE_ACTION_COST);
        }
    }
}

/// Refuses an action nobody resolved.
///
/// Registered once per action type by [`EngineApp::add_action`](crate::app::EngineApp::add_action). Without
/// it a game that registers an action and forgets its resolver leaves the
/// player holding a turn nothing will ever spend, which reads as a frozen
/// game rather than a mistake.
pub(crate) fn sweep_unclaimed<A: Action>(mut intents: MessageReader<Intent<A>>, mut resolution: Resolution) {
    for intent in intents.read() {
        if resolution.answered(intent.actor) {
            continue;
        }
        warn!("nothing resolved {} for actor {:?}", std::any::type_name::<A>(), intent.actor);
        resolution.failed(intent.actor, BASE_ACTION_COST);
    }
}

/// Which stat makes an actor faster or slower than its own [`Speed`], and
/// whether moving and attacking keep paces of their own.
///
/// A rule rather than content, as the stats a blow reads are
/// [`CombatRules`](crate::combat::CombatRules)': the stat is a registry
/// entry, and this says it is the one the turn loop reads, so haste and
/// slowness are statuses that put a modifier on it, and a worn thing that
/// quickens its wearer bestows one. Optional data: without it, or with no
/// stat named, every actor is as fast as its own `Speed`.
///
/// By default one speed times every turn: the actor's `Speed`, raised or
/// lowered by a percent of itself for each add on the haste stat, then
/// scaled by the stat's multipliers. A worn [`AttackSpeed`] slows a blow
/// on top of that. [`split_paces`](Self::split_paces) gives each [`Pace`]
/// a speed of its own instead, as [`Speeds::pace`] reads them.
#[derive(Resource, Debug, Clone, PartialEq, Eq, Default)]
pub struct TurnRules {
    /// The stat whose adds are a percentage added to the hundred of every
    /// actor's [`Speed`], and whose multipliers scale the sum, if any:
    /// haste and slowness, which quicken every pace alike when paces are
    /// split.
    pub speed: Option<StatId>,
    /// The bounds of each split pace, or `None` for one speed timing every
    /// turn.
    pub paces: Option<PaceBounds>,
    /// The stat whose value is added to the movement pace, if any. Read
    /// only when paces are split.
    pub move_speed: Option<StatId>,
    /// The stat whose value is added to the attack pace, if any. Read only
    /// when paces are split.
    pub attack_speed: Option<StatId>,
}

/// How slow and how fast the movement and attack paces go, in percent of
/// the common hundred, when [`TurnRules::split_paces`] splits them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaceBounds {
    /// The movement pace's bounds.
    pub moving: RangeInclusive<u32>,
    /// The attack pace's bounds.
    pub attacking: RangeInclusive<u32>,
    /// The cast pace's bounds, set by [`TurnRules::casting`]; `None` times
    /// a cast at the common pace.
    pub casting: Option<RangeInclusive<u32>>,
}

impl TurnRules {
    /// No stat read: every actor as fast as its own [`Speed`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Times each [`Pace`] at a speed of its own, every modifier a percent
    /// of the common hundred added, then the sum scaled by the `MulPct`
    /// multipliers on the pace's stats, before the total is held to its
    /// bounds:
    ///
    /// - [`Pace::Move`], a step or a change of places: the actor's own
    ///   [`Speed`], plus the [`move_speed_stat`](Self::move_speed_stat) and
    ///   the haste [`speed_stat`](Self::speed_stat), held to `moving`.
    /// - [`Pace::Attack`], a blow, a shot or a throw made: a hundred, plus
    ///   what each of its own and its worn [`AttackSpeed`]s
    ///   is above or below a hundred, plus the
    ///   [`attack_speed_stat`](Self::attack_speed_stat) and the haste, held
    ///   to `attacking`; so two rings of 80 make 60 where multiplied they
    ///   made 64, and a blow is scaled once, by this.
    /// - [`Pace::Cast`], an ability's use, when [`casting`](Self::casting)
    ///   gave it bounds: the actor's own [`CastSpeed`] plus the haste, held
    ///   to them. Without them it is [`Pace::Other`].
    /// - [`Pace::Other`], everything else: a hundred plus the haste, at
    ///   least one, so `Speed` makes no use of a thing quicker.
    ///
    /// A pace stat is read with [`Stats::change`](atglyph_rules::Stats::change):
    /// its `Add`s count in points and its `MulPct`s scale the whole pace, so
    /// a status with `MulPct(50)` on the movement stat halves a walker of
    /// 120 to 60 and one of 200 to 100, where `Add(-50)` would leave 70 and
    /// 150.
    ///
    /// Called again, it sets the two bounds anew and keeps any
    /// [`casting`](Self::casting) bounds already given.
    ///
    /// Panics on bounds that hold nothing or reach nought, since a pace of
    /// nought deals no turn.
    pub fn split_paces(mut self, moving: RangeInclusive<u32>, attacking: RangeInclusive<u32>) -> Self {
        for (what, bounds) in [("moving", &moving), ("attacking", &attacking)] {
            assert!(!bounds.is_empty() && *bounds.start() >= 1, "the {what} pace's bounds {bounds:?} must hold a speed of one or more");
        }
        let casting = self.paces.take().and_then(|paces| paces.casting);
        self.paces = Some(PaceBounds { moving, attacking, casting });
        self
    }

    /// Times an ability's use at [`Pace::Cast`] when paces are split: the
    /// caster's own [`CastSpeed`] plus the haste
    /// [`speed_stat`](Self::speed_stat), the sum scaled by the stat's
    /// multipliers, held to `bounds`. Without it a use is timed at
    /// [`Pace::Other`], as it always was, and a [`CastSpeed`] changes
    /// nothing.
    ///
    /// Panics on bounds that hold nothing or reach nought, and when paces
    /// are not split yet, since the bounds would have no pace to join.
    pub fn casting(mut self, bounds: RangeInclusive<u32>) -> Self {
        assert!(!bounds.is_empty() && *bounds.start() >= 1, "the casting pace's bounds {bounds:?} must hold a speed of one or more");
        let paces = self.paces.as_mut().expect("casting is a split pace: call split_paces first");
        paces.casting = Some(bounds);
        self
    }

    /// Reads `stat` as a change to the movement pace when paces are split:
    /// its adds a percent of the common hundred added, its multipliers
    /// scaling the whole pace.
    pub fn move_speed_stat(mut self, stat: StatId) -> Self {
        self.move_speed = Some(stat);
        self
    }

    /// Reads `stat` as a change to the attack pace when paces are split:
    /// its adds a percent of the common hundred added, its multipliers
    /// scaling the whole pace.
    pub fn attack_speed_stat(mut self, stat: StatId) -> Self {
        self.attack_speed = Some(stat);
        self
    }

    /// Whether moving and attacking keep paces of their own.
    pub fn splits_paces(&self) -> bool {
        self.paces.is_some()
    }

    /// Reads `stat` as how much faster an actor is than its own [`Speed`]:
    /// its adds are a percentage added to the hundred of it, so a hundred
    /// is twice as fast and minus fifty half as fast, whatever the actor's
    /// own speed, and its `MulPct`s then scale the sum, so `MulPct(50)`
    /// halves it, `MulPct(200)` doubles it, and the two compound to as fast
    /// as it was. A stat whose base is nought, then, so an actor with
    /// nothing on it is as fast as it always was; the stat's own bounds,
    /// which hold its adds, are where a game says how fast is fastest and
    /// how slow is slowest. With paces split its adds are added to every
    /// pace's total instead, the same percent of the common hundred each,
    /// and its multipliers scale every pace.
    pub fn speed_stat(mut self, stat: StatId) -> Self {
        self.speed = Some(stat);
        self
    }
}

/// How fast every actor is, as the turn loop reads it: its own [`Speed`],
/// with the stat [`TurnRules`] names on top, and with paces split each
/// [`Pace`]'s speed.
///
/// The one reader, so the queue and whatever shows a speed, a sheet or a
/// forecast, never disagree about who is hasted.
#[derive(bevy::ecs::system::SystemParam)]
pub struct Speeds<'w, 's> {
    rules: Option<Res<'w, TurnRules>>,
    registries: Option<Res<'w, Registries>>,
    actors: Query<'w, 's, (Option<&'static Speed>, Option<&'static StatBlock>)>,
    /// What each actor and each thing it wears adds to its attack pace.
    attack_speeds: Query<'w, 's, &'static AttackSpeed>,
    /// What each actor casts at, when casting has a pace of its own.
    cast_speeds: Query<'w, 's, &'static CastSpeed>,
    worn: Query<'w, 's, &'static Equipped>,
}

impl Speeds<'_, '_> {
    /// `who`'s speed in percent of normal: its own [`Speed`], a hundred
    /// when it has none, with the adds of the stat [`TurnRules`] names
    /// added as a percentage of it and the sum scaled by the stat's
    /// multipliers, read with [`Stats::change`](atglyph_rules::Stats::change),
    /// and nothing changed when no stat is named or `who` has no stats.
    /// With paces split, its movement pace, since its `Speed` is then how
    /// fast it moves.
    ///
    /// Never below one, the slowest the queue deals a turn to: an actor
    /// that is not to act at all is held by a status, not slowed to
    /// nothing.
    pub fn of(&self, who: Entity) -> u32 {
        if self.rules.as_deref().is_some_and(TurnRules::splits_paces) {
            return self.pace(who, Pace::Move);
        }
        let own = self.actors.get(who).ok().and_then(|(speed, _)| speed).map_or(Speed::default().0, |s| s.0);
        quickened(own, self.change(who, self.rules.as_deref().and_then(|r| r.speed)))
    }

    /// `who`'s speed at `pace`, in percent of normal: what an action timed
    /// at that pace is scaled by. Without split paces every pace is
    /// [`of`](Self::of); with them each is as
    /// [`TurnRules::split_paces`] says.
    pub fn pace(&self, who: Entity, pace: Pace) -> u32 {
        let Some(rules) = self.rules.as_deref() else { return self.of(who) };
        let Some(bounds) = &rules.paces else { return self.of(who) };
        let haste = self.change(who, rules.speed);
        let at = |base: i64, change: StatChange, bounds: RangeInclusive<u32>| paced(base, i64::from(change.add), i64::from(change.pct), bounds);
        match pace {
            Pace::Move => {
                let own = self.actors.get(who).ok().and_then(|(speed, _)| speed).map_or(Speed::default().0, |s| s.0);
                at(i64::from(own), self.change(who, rules.move_speed).and(haste), bounds.moving.clone())
            }
            Pace::Attack => {
                let worn = self.worn.get(who).ok().into_iter().flat_map(|e| e.0.worn()).filter_map(|(_, item)| self.attack_speeds.get(item).ok());
                let gear = AttackSpeed::added(self.attack_speeds.get(who).ok().into_iter().chain(worn).copied());
                at(gear, self.change(who, rules.attack_speed).and(haste), bounds.attacking.clone())
            }
            Pace::Cast => match &bounds.casting {
                Some(casting) => {
                    let own = self.cast_speeds.get(who).ok().copied().unwrap_or_default().0;
                    at(i64::from(own), haste, casting.clone())
                }
                None => self.pace(who, Pace::Other),
            },
            Pace::Other => at(i64::from(BASE_ACTION_COST), haste, 1..=u32::MAX),
        }
    }

    /// What `stat` does to a pace on `who`, read with
    /// [`Stats::change`](atglyph_rules::Stats::change): its adds in percent
    /// of the common hundred and its multipliers on the whole pace; no
    /// change when no stat is named, there is no registry, or `who` has no
    /// stats.
    fn change(&self, who: Entity, stat: Option<StatId>) -> StatChange {
        let stats = self.actors.get(who).ok().and_then(|(_, stats)| stats);
        match (stat, self.registries.as_deref(), stats) {
            (Some(stat), Some(registries), Some(stats)) => stats.change(stat, &registries.stats),
            _ => StatChange::NONE,
        }
    }
}

/// `speed` changed by the haste stat when paces are not split: its adds
/// a percent of `speed` itself, so a hundred doubles it and minus fifty
/// halves it, then the sum scaled by its multipliers, so `MulPct(50)`
/// halves it too and two multipliers compound. Nothing takes it below
/// one, as [`scaled_cost`] already reads a speed of nothing.
///
/// The adds are turned into points of `speed` rounded down, then
/// [`paced`] does the rest as it does for a split pace; rounded down
/// before the sum, so a stat with no multiplier gives exactly the
/// `speed * (100 + add) / 100` it always did.
fn quickened(speed: u32, change: StatChange) -> u32 {
    let added = (i64::from(speed) * i64::from(change.add)).div_euclid(100);
    paced(i64::from(speed), added, i64::from(change.pct), 1..=u32::MAX)
}

/// Requeues actors that finished, keeps the turn of actors that were
/// refused, and recovers any non-player still holding a turn nobody used.
///
/// One turn is requeued once: a second [`ActionDone`] for the same actor
/// in one pass is ignored, so two resolvers answering two intents for one
/// holder cannot put it in the queue twice. Every cost is scaled by the
/// actor's speed at the action's [`Pace`] as [`Speeds`] reads it, so a
/// stat [`TurnRules`] names counts wherever a turn is put back, and a
/// stranded turn is charged a wait at the common pace.
pub(crate) fn cleanup_turns(
    mut commands: Commands,
    mut turns: ResMut<Turns>,
    mut done: MessageReader<ActionDone>,
    mut refused: MessageReader<ActionRefused>,
    holding: Holding,
    speeds: Speeds,
) {
    let mut handled: Vec<Entity> = Vec::new();
    for d in done.read() {
        if handled.contains(&d.actor) {
            continue;
        }
        if let Ok((e, _)) = holding.get(d.actor) {
            let cost = scaled_cost(d.cost, speeds.pace(e, d.pace));
            debug!("actor {e:?} finished an action costing {cost}");
            turns.queue.insert_after(e, cost);
            turns.progress = true;
            commands.entity(e).remove::<MyTurn>();
            handled.push(e);
        }
    }
    for r in refused.read() {
        // The actor keeps its turn: nothing to do but note it was seen.
        handled.push(r.actor);
    }
    // A non-player still holding a turn after Decide and Resolve had their
    // say is stranded. Charge it a wait rather than freeze the game.
    for (e, is_player) in &holding {
        if is_player || handled.contains(&e) {
            continue;
        }
        let cost = scaled_cost(BASE_ACTION_COST, speeds.pace(e, Pace::Other));
        debug!("actor {e:?} held a turn nobody used; charged a wait");
        turns.queue.insert_after(e, cost);
        turns.progress = true;
        commands.entity(e).remove::<MyTurn>();
    }
}

/// Drops despawned actors from the occupancy index.
pub(crate) fn forget_removed_blockers(mut occupancy: ResMut<Occupancy>, mut removed: RemovedComponents<Blocks>) {
    let gone: Vec<Entity> = removed.read().collect();
    if gone.is_empty() {
        return;
    }
    let stale: Vec<(Point, Entity)> = occupancy.iter().filter(|(_, e)| gone.contains(e)).collect();
    for (p, e) in stale {
        occupancy.remove(p, e);
    }
}

/// The body of [`EngineApp::add_action`](crate::app::EngineApp::add_action).
pub(crate) fn add_action<A: Action>(app: &mut App) -> &mut App {
    // The message alone is not proof of a sweeper: a plugin may
    // register the message so it can write intents it does not resolve,
    // as the minds do, so the sweeper is what is remembered.
    if app.world().contains_resource::<Swept<A>>() {
        return app;
    }
    app.insert_resource(Swept::<A>(std::marker::PhantomData));
    app.add_message::<Intent<A>>().add_systems(crate::plugin::Turn, sweep_unclaimed::<A>.in_set(crate::plugin::TurnSet::Sweep))
}

/// Present once `A` has a sweeper, so a second registration adds none.
#[derive(Resource)]
struct Swept<A: Action>(std::marker::PhantomData<A>);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::combat::Health;
    use crate::plugin::{Turn, TurnSet};
    use crate::registries::Registries;
    use crate::state::EngineState;
    use crate::status::ApplyStatus;
    use crate::testing::headless_app;
    use atglyph_rules::{Op, Registry, StatDef, StatusDef, StatusId, UNTIL_CURED};

    #[test]
    fn a_body_indexed_twice_stands_in_the_occupancy_index_once_wherever_it_was_indexed() {
        let (e, p, q) = (Entity::from_bits(7), Point::new(2, 2), Point::new(5, 5));
        let mut occupancy = Occupancy::default();
        occupancy.insert(p, e);
        occupancy.insert_on(MapId::ZERO, p, e);
        assert_eq!(occupancy.iter().collect::<Vec<_>>(), vec![(p, e)], "indexed again where it stands, it is there once");
        occupancy.insert_on(MapId(3), q, e);
        assert!(!occupancy.is_occupied(p), "indexed on another map, it left this one");
        assert!(occupancy.is_occupied_on(MapId(3), q));
        assert!(!occupancy.remove(p, e), "nothing is taken off a cell it no longer stands on");
        occupancy.insert(q, e);
        assert!(!occupancy.is_occupied_on(MapId(3), q), "and back here, it left the other map");
        assert!(occupancy.relocate(e, q, p) && occupancy.remove(p, e));
        assert!(occupancy.iter().next().is_none(), "one removal empties a body indexed twice");
    }

    /// A world with statuses in it and a stat, `quickness`, that `hasted`
    /// adds a hundred to and `slowed` takes fifty from, read as speed when
    /// `rules` says so; and a player to pass the turns, holding the first.
    fn quick_arena(rules: bool) -> (App, Point, Entity, [StatusId; 2]) {
        let mut app = headless_app();
        app.add_plugins((crate::fov::FovPlugin, crate::combat::CombatPlugin));
        let start = crate::testing::ground(&mut app);
        crate::testing::two_sides(&mut app);
        let stats = Registry::from_defs(vec![StatDef::new("quickness", 0)]).unwrap();
        let quickness = stats.expect("quickness");
        let statuses =
            Registry::from_defs(vec![StatusDef::new("hasted").modifies(quickness, Op::Add(100)), StatusDef::new("slowed").modifies(quickness, Op::Add(-50))])
                .unwrap();
        let both = [statuses.expect("hasted"), statuses.expect("slowed")];
        {
            let mut registries = app.world_mut().resource_mut::<Registries>();
            registries.stats = stats;
            registries.statuses = statuses;
        }
        if rules {
            app.insert_resource(TurnRules::new().speed_stat(quickness));
        }
        app.init_resource::<Dealt>().add_systems(Turn, record_deals.in_set(TurnSet::Decide));
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), Health::full(30))).id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
        (app, start, player, both)
    }

    /// Every turn dealt: to whom, and when.
    #[derive(Resource, Default)]
    struct Dealt(Vec<(Entity, u32)>);

    fn record_deals(fresh: Query<Entity, Added<MyTurn>>, turns: Res<Turns>, mut dealt: ResMut<Dealt>) {
        dealt.0.extend(fresh.iter().map(|e| (e, turns.now())));
    }

    /// How many turns `who` was dealt before the clock read `before`.
    fn dealt_before(app: &App, who: Entity, before: u32) -> usize {
        app.world().resource::<Dealt>().0.iter().filter(|(e, at)| *e == who && *at < before).count()
    }

    fn afflict(app: &mut App, target: Entity, status: StatusId) {
        app.world_mut().write_message(ApplyStatus { target, status, turns: UNTIL_CURED, by: None, held_by: None });
    }

    /// Nobody decides for the three, so each is charged a wait for every
    /// turn it is dealt, at the speed the loop reads: over twenty of the
    /// player's turns the hasted one is dealt twice the turns of the one
    /// with nothing on it, and the slowed one half, whatever speed the
    /// three share, give or take the turn a rounded cost moves.
    #[test]
    fn a_speed_stat_of_a_hundred_doubles_how_often_an_actor_acts_and_one_of_minus_fifty_halves_it() {
        for speed in [50, 75, 100, 150, 200] {
            let (mut app, start, player, [hasted, slowed]) = quick_arena(true);
            let [plain, quick, slow] = [2, 3, 4].map(|dx| app.world_mut().spawn((Actor, Blocks, Position(start.offset(dx, 2)), Speed(speed))).id());
            afflict(&mut app, quick, hasted);
            afflict(&mut app, slow, slowed);
            for _ in 0..20 {
                app.world_mut().write_message(Intent::new(player, Wait));
                app.update();
            }
            let span = 20 * BASE_ACTION_COST;
            assert_eq!(app.world().resource::<Turns>().now(), span, "speed {speed}: twenty of the player's turns");
            let [plain, quick, slow] = [plain, quick, slow].map(|e| dealt_before(&app, e, span));
            assert!(plain >= 10, "speed {speed}: dealt {plain}");
            assert!(quick.abs_diff(2 * plain) <= 1, "speed {speed}: the hasted one was dealt {quick} against {plain}");
            assert!((2 * slow).abs_diff(plain) <= 1, "speed {speed}: the slowed one was dealt {slow} against {plain}");
        }
    }

    /// The player's own wait is spent by its resolver rather than charged
    /// by the recovery net, and is scaled the same way; and a stat no rule
    /// names is only a number, whatever is on it.
    #[test]
    fn the_stat_the_rules_name_scales_what_the_players_wait_costs_and_one_they_do_not_name_changes_nothing() {
        for (rules, which, next) in [(false, 0, 100), (true, 0, 50), (true, 1, 200)] {
            let (mut app, _, player, statuses) = quick_arena(rules);
            afflict(&mut app, player, statuses[which]);
            app.update();
            app.world_mut().write_message(Intent::new(player, Wait));
            app.update();
            assert!(app.world().get::<MyTurn>(player).is_some(), "the player holds its next turn");
            assert_eq!(app.world().resource::<Turns>().now(), next, "named {rules}, status {which}");
        }
    }

    /// One act of the player's, each timed at a different pace when paces
    /// are split.
    #[derive(Debug, Clone, Copy)]
    enum Act {
        Step,
        Blow,
        Eat,
    }

    /// What one `act` of a player at `speed` costs on the clock, in a world
    /// whose turn rules read `haste` as the haste stat and, if `split`, split
    /// the paces at Greywold's bounds; `hasted` puts fifty on the player's
    /// haste. A foe stands west to strike and a thing waits in the bag to
    /// eat; the step goes east.
    fn act_cost(split: bool, speed: u32, hasted: bool, act: Act) -> u32 {
        let mut app = headless_app();
        app.add_plugins((crate::fov::FovPlugin, crate::combat::CombatPlugin, crate::items::ItemsPlugin));
        let start = crate::testing::ground(&mut app);
        let sides = crate::testing::two_sides(&mut app);
        let stats = Registry::from_defs(vec![StatDef::new("haste", 0)]).unwrap();
        let haste = stats.expect("haste");
        let statuses = Registry::from_defs(vec![StatusDef::new("hasted").modifies(haste, Op::Add(50))]).unwrap();
        let hasted_id = statuses.expect("hasted");
        {
            let mut registries = app.world_mut().resource_mut::<Registries>();
            registries.stats = stats;
            registries.statuses = statuses;
        }
        let rules = TurnRules::new().speed_stat(haste);
        app.insert_resource(if split { rules.split_paces(20..=300, 25..=400) } else { rules });
        let meal = app.world_mut().spawn(crate::items::Item).id();
        let player = app
            .world_mut()
            .spawn((
                Actor,
                Player,
                Blocks,
                Position(start),
                Viewshed::new(8),
                Health::full(30),
                Speed(speed),
                crate::combat::Faction(sides.ours),
                crate::combat::MeleeAttack::new(sides.kind, atglyph_core::DiceRoll::flat(1)),
                crate::items::Inventory { items: vec![meal] },
            ))
            .id();
        let foe = app.world_mut().spawn((Actor, Blocks, Position(start.offset(-1, 0)), Health::full(50), crate::combat::Faction(sides.theirs))).id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
        if hasted {
            afflict(&mut app, player, hasted_id);
            app.update();
        }
        assert!(app.world().get::<MyTurn>(player).is_some(), "the player holds the first turn");
        let before = app.world().resource::<Turns>().now();
        match act {
            Act::Step => drop(app.world_mut().write_message(Intent::new(player, Step(Direction::East)))),
            Act::Blow => drop(app.world_mut().write_message(Intent::new(player, crate::combat::Attack(foe)))),
            Act::Eat => drop(app.world_mut().write_message(Intent::new(player, crate::items::UseItem(meal)))),
        }
        app.update();
        assert!(app.world().get::<MyTurn>(player).is_some(), "{act:?} was spent and the player holds its next turn");
        app.world().resource::<Turns>().now() - before
    }

    /// With paces split, the actor's own speed is how fast it moves and
    /// nothing else: twice as fast steps in half the time and strikes in
    /// the common hundred.
    #[test]
    fn with_split_paces_speed_times_steps_but_not_blows() {
        assert_eq!(act_cost(true, 200, false, Act::Step), 50, "a step at a movement speed of 200");
        assert_eq!(act_cost(true, 200, false, Act::Blow), 100, "a blow at the attack speed of a hundred");
    }

    /// Haste is added to every pace alike: fifty on the common hundred is
    /// 150 for a step, a blow and a use, each `scaled_cost(100, 150)`.
    #[test]
    fn haste_quickens_every_pace() {
        for act in [Act::Step, Act::Blow, Act::Eat] {
            assert_eq!(act_cost(true, 100, true, act), 67, "{act:?} with haste of fifty, rounded up");
        }
    }

    /// The common pace reads no movement speed: whatever its `Speed`, an
    /// actor eats in an ordinary turn.
    #[test]
    fn an_item_use_costs_the_base_whatever_the_speed() {
        assert_eq!(act_cost(true, 300, false, Act::Eat), 100, "eating at a movement speed of 300");
        assert_eq!(act_cost(true, 20, false, Act::Eat), 100, "and at the slowest");
    }

    /// A game that does not split the paces keeps the one speed timing
    /// every turn, haste multiplying it, as before.
    #[test]
    fn without_split_paces_one_speed_times_everything() {
        for act in [Act::Step, Act::Blow, Act::Eat] {
            assert_eq!(act_cost(false, 200, false, act), 50, "{act:?} at a speed of 200");
            assert_eq!(act_cost(false, 200, true, act), 34, "{act:?} at 200 hasted by half again, 300");
        }
    }

    /// What a step east costs a player of movement `speed` holding a status
    /// that puts `op` on the movement speed stat, with the paces split.
    fn slowed_step(speed: u32, op: Op) -> u32 {
        let mut app = headless_app();
        let start = crate::testing::ground(&mut app);
        let stats = Registry::from_defs(vec![StatDef::new("move speed", 0)]).unwrap();
        let moving = stats.expect("move speed");
        let statuses = Registry::from_defs(vec![StatusDef::new("held").modifies(moving, op)]).unwrap();
        let held = statuses.expect("held");
        app.init_resource::<Registries>();
        {
            let mut registries = app.world_mut().resource_mut::<Registries>();
            registries.stats = stats;
            registries.statuses = statuses;
        }
        app.insert_resource(TurnRules::new().move_speed_stat(moving).split_paces(20..=500, 25..=400));
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), Health::full(30), Speed(speed))).id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
        afflict(&mut app, player, held);
        app.update();
        let before = app.world().resource::<Turns>().now();
        app.world_mut().write_message(Intent::new(player, Step(Direction::East)));
        app.update();
        assert!(app.world().get::<MyTurn>(player).is_some(), "the step was spent and the player holds its next turn");
        app.world().resource::<Turns>().now() - before
    }

    /// A multiplier on the movement speed stat scales the whole pace, so a
    /// status that halves it halves a quick walker and a slow one alike,
    /// where an add takes the same points off each.
    #[test]
    fn a_multiplier_on_a_pace_stat_scales_the_whole_pace() {
        assert_eq!(slowed_step(120, Op::MulPct(50)), scaled_cost(BASE_ACTION_COST, 60), "120 halved is 60");
        assert_eq!(slowed_step(200, Op::MulPct(50)), scaled_cost(BASE_ACTION_COST, 100), "200 halved is 100");
        assert_eq!(slowed_step(120, Op::Add(-50)), scaled_cost(BASE_ACTION_COST, 70), "fifty points off 120 is 70");
    }

    /// How fast `Speeds::of` reads a player of `speed` holding one status
    /// for each of `ops`, every one on the haste stat, with the paces not
    /// split; and what a step east then costs it on the clock, so the queue
    /// is seen to agree.
    fn unsplit_speed(speed: u32, ops: &[Op]) -> (u32, u32) {
        let mut app = headless_app();
        let start = crate::testing::ground(&mut app);
        let stats = Registry::from_defs(vec![StatDef::new("haste", 0)]).unwrap();
        let haste = stats.expect("haste");
        let defs = ops.iter().enumerate().map(|(i, &op)| StatusDef::new(format!("status {i}")).modifies(haste, op)).collect();
        let statuses = Registry::from_defs(defs).unwrap();
        let held: Vec<_> = (0..ops.len()).map(|i| statuses.expect(&format!("status {i}"))).collect();
        app.init_resource::<Registries>();
        {
            let mut registries = app.world_mut().resource_mut::<Registries>();
            registries.stats = stats;
            registries.statuses = statuses;
        }
        app.insert_resource(TurnRules::new().speed_stat(haste));
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), Health::full(30), Speed(speed))).id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
        for status in held {
            afflict(&mut app, player, status);
        }
        app.update();
        let mut state: bevy::ecs::system::SystemState<Speeds> = bevy::ecs::system::SystemState::new(app.world_mut());
        let read = state.get(app.world()).expect("every input is optional").of(player);
        let before = app.world().resource::<Turns>().now();
        app.world_mut().write_message(Intent::new(player, Step(Direction::East)));
        app.update();
        assert!(app.world().get::<MyTurn>(player).is_some(), "the step was spent and the player holds its next turn");
        (read, app.world().resource::<Turns>().now() - before)
    }

    /// Without split paces a multiplier on the haste stat scales the
    /// actor's own speed, so halving and doubling are statuses, and two of
    /// them compound rather than add: 75% and 200% make 150%.
    #[test]
    fn without_split_paces_a_multiplier_on_the_speed_stat_scales_the_actors_own_speed() {
        for (speed, ops, expected, why) in [
            (100, vec![Op::MulPct(50)], 50, "a hundred halved"),
            (120, vec![Op::MulPct(50)], 60, "120 halved"),
            (100, vec![Op::MulPct(200)], 200, "a hundred doubled"),
            (75, vec![Op::MulPct(200)], 150, "75 doubled"),
            (100, vec![Op::MulPct(75), Op::MulPct(200)], 150, "a hundred chilled and hastened"),
            (75, vec![Op::MulPct(75), Op::MulPct(200)], 112, "75 chilled and hastened, rounded down"),
            (100, vec![Op::Add(50), Op::MulPct(50)], 75, "the add first, as a percent of its own, then the multiplier"),
        ] {
            let (read, step) = unsplit_speed(speed, &ops);
            assert_eq!(read, expected, "{why}");
            assert_eq!(step, scaled_cost(BASE_ACTION_COST, expected), "{why}: the queue times the step at the speed read");
        }
    }

    /// A status that only adds to the haste stat gives exactly what it
    /// gave before multipliers counted, and nothing takes a speed below
    /// one.
    #[test]
    fn without_split_paces_an_add_on_the_speed_stat_is_a_percent_of_the_actors_own_speed() {
        for (speed, ops, expected) in [
            (100, vec![Op::Add(-25)], 75),
            (75, vec![Op::Add(-25)], 56),
            (75, vec![Op::Add(-25), Op::Add(100)], 131),
            (150, vec![Op::Add(-50)], 75),
            (100, vec![Op::Add(-100)], 1),
            (100, vec![Op::MulPct(0)], 1),
            (100, vec![], 100),
        ] {
            assert_eq!(unsplit_speed(speed, &ops).0, expected, "{speed} with {ops:?}");
        }
    }

    /// A turn nobody spends is charged a wait at the common pace, so with
    /// paces split a fast mover left standing is dealt no more turns than
    /// anyone else; without them it is dealt twice as many.
    #[test]
    fn a_stranded_turn_is_charged_a_wait_at_the_common_pace() {
        for (split, dealt) in [(true, 10), (false, 20)] {
            let (mut app, start, player, _) = quick_arena(false);
            app.insert_resource(if split { TurnRules::new().split_paces(20..=300, 25..=400) } else { TurnRules::new() });
            let runner = app.world_mut().spawn((Actor, Blocks, Position(start.offset(3, 2)), Speed(200))).id();
            for _ in 0..10 {
                app.world_mut().write_message(Intent::new(player, Wait));
                app.update();
            }
            let span = 10 * BASE_ACTION_COST;
            assert!(dealt_before(&app, runner, span).abs_diff(dealt) <= 1, "split {split}: dealt {} in ten turns", dealt_before(&app, runner, span));
        }
    }

    /// The bounds a pace is held to must hold a speed a turn can be dealt
    /// at.
    #[test]
    #[should_panic(expected = "must hold a speed of one or more")]
    fn split_paces_refuse_bounds_that_reach_nought() {
        let _ = TurnRules::new().split_paces(0..=300, 25..=400);
    }

    /// What the haste stat's `add` and multiplier `pct` make of a speed.
    fn quick(speed: u32, add: i32, pct: i32) -> u32 {
        quickened(speed, StatChange { add, pct })
    }

    #[test]
    fn a_speed_stat_is_a_percentage_of_the_actors_own_speed_and_never_takes_it_below_the_slowest_there_is() {
        assert_eq!(quick(100, 0, 100), 100);
        assert_eq!(quick(150, 100, 100), 300);
        assert_eq!(quick(150, -50, 100), 75);
        assert_eq!(quick(100, -100, 100), 1, "an actor that is not to act is held, not slowed to nothing");
        assert_eq!(quick(100, -500, 100), 1);
        assert_eq!(quick(0, 0, 100), 1, "as `scaled_cost` reads a speed of nothing");
        assert_eq!(quick(u32::MAX, 100, 100), u32::MAX, "and nothing wraps");
        assert_eq!(quick(u32::MAX, 0, 200), u32::MAX, "nor does a multiplier");
        assert_eq!(quick(100, 0, 0), 1, "a multiplier of nothing is held at one too");
    }

    /// A stat with no multiplier makes of every speed exactly what the
    /// percent-of-own formula always did, rounding and the floor of one
    /// included, so a game that only adds sees no change.
    #[test]
    fn a_speed_stat_with_no_multiplier_quickens_exactly_as_its_value_always_did() {
        for speed in 0..=400u32 {
            for add in -250..=400i32 {
                let before = (i64::from(speed) * (100 + i64::from(add)) / 100).clamp(1, i64::from(u32::MAX)) as u32;
                assert_eq!(quick(speed, add, 100), before, "speed {speed}, add {add}");
            }
        }
    }

    /// Multipliers scale the sum after the adds, and compound: 75% and
    /// 200% make 150% of a speed of 75 and of 100, rounded down.
    #[test]
    fn a_speed_stats_multipliers_scale_the_quickened_speed() {
        assert_eq!(quick(100, 0, 50), 50);
        assert_eq!(quick(100, 0, 200), 200);
        let both = StatChange { add: 0, pct: 75 }.and(StatChange { add: 0, pct: 200 });
        assert_eq!((quickened(75, both), quickened(100, both)), (112, 150));
        assert_eq!(quick(100, 50, 50), 75, "the add first, then the multiplier");
    }

    /// A player passing what `passes` says, alone on the test ground, and
    /// the cell it starts on.
    fn passer(passes: Option<Passes>) -> (App, Point, Entity) {
        passer_on(atglyph_grid::TileRegistry::standard(), passes)
    }

    /// [`passer`] on a ground of `tiles`.
    fn passer_on(tiles: atglyph_grid::TileRegistry, passes: Option<Passes>) -> (App, Point, Entity) {
        let mut app = headless_app();
        let start = crate::testing::ground_with(&mut app, tiles);
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start))).id();
        if let Some(passes) = passes {
            app.world_mut().entity_mut(player).insert(passes);
        }
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
        (app, start, player)
    }

    /// Where `who` stands after it tries a step `dir`.
    fn try_step(app: &mut App, who: Entity, dir: Direction) -> Point {
        app.world_mut().write_message(Intent::new(who, Step(dir)));
        app.update();
        app.world().get::<Position>(who).unwrap().0
    }

    #[test]
    fn a_walker_that_passes_solid_steps_into_rock_and_out() {
        let (mut app, start, player) = passer(Some(Passes { solid: true, shut_doors: false, ..Default::default() }));
        let rock = [start.offset(1, 0), start.offset(2, 0)];
        crate::testing::wall_off(&mut app, &rock);
        assert_eq!(try_step(&mut app, player, Direction::East), rock[0], "into the rock");
        assert_eq!(try_step(&mut app, player, Direction::East), rock[1], "through it");
        assert_eq!(try_step(&mut app, player, Direction::East), start.offset(3, 0), "and out the far side");

        // Onto the map's own edge, a wall, and no further: off the map is
        // nowhere to stand.
        let edge = Point::new(0, start.y);
        crate::testing::stand_on(&mut app, player, edge.offset(1, 0));
        assert_eq!(try_step(&mut app, player, Direction::West), edge, "onto the wall at the edge");
        assert_eq!(try_step(&mut app, player, Direction::West), edge, "but never off the map");
        assert_eq!(try_step(&mut app, player, Direction::NorthWest), edge, "nor off it on a diagonal");

        // Nor into rock somebody already stands in.
        let other = app.world_mut().spawn((Actor, Blocks, Position(rock[0]))).id();
        crate::testing::stand_on(&mut app, player, start);
        assert_eq!(try_step(&mut app, player, Direction::East), start, "the rock's cell is taken");
        assert!(app.world().get_entity(other).is_ok());
    }

    #[test]
    fn a_walker_that_passes_nothing_is_refused_by_rock_as_ever() {
        let (mut app, start, player) = passer(Some(Passes::default()));
        crate::testing::wall_off(&mut app, &[start.offset(1, 0)]);
        assert_eq!(try_step(&mut app, player, Direction::East), start);
    }

    #[test]
    fn a_shut_door_is_passed_without_opening() {
        let (mut app, start, player) = passer(Some(Passes { solid: false, shut_doors: true, ..Default::default() }));
        let (door, wall) = (atglyph_grid::TileRegistry::standard().expect("door_closed"), start.offset(1, 1));
        crate::testing::lay_tile(&mut app, &[start.offset(1, 0)], door);
        crate::testing::wall_off(&mut app, &[wall]);
        assert_eq!(try_step(&mut app, player, Direction::East), start.offset(1, 0), "into the doorway");
        assert_eq!(app.world().resource::<WorldMap>().tile(start.offset(1, 0)), Some(door), "and the door is still shut");
        crate::testing::stand_on(&mut app, player, start);
        assert_eq!(try_step(&mut app, player, Direction::SouthEast), start, "rock is still rock to it");
    }

    /// The standard tiles, with deep water, a chasm and lava.
    fn liquids() -> (atglyph_grid::TileRegistry, [atglyph_grid::TileId; 3]) {
        let mut tiles = atglyph_grid::TileRegistry::standard();
        let mut liquid = |name: &str, footing| tiles.register(atglyph_grid::TileProps::named(name).footing(footing)).unwrap();
        let laid = [liquid("deep", Footing::Deep), liquid("chasm", Footing::Drop), liquid("lava", Footing::Molten)];
        (tiles, laid)
    }

    #[test]
    fn a_walker_stops_at_deep_water_and_a_swimmer_crosses_it() {
        let (tiles, [deep, ..]) = liquids();
        let (mut app, start, walker) = passer_on(tiles.clone(), None);
        crate::testing::lay_tile(&mut app, &[start.offset(1, 0)], deep);
        assert_eq!(try_step(&mut app, walker, Direction::East), start, "a walker stops at the water");

        let (mut app, start, swimmer) = passer_on(tiles, Some(Passes { deep: true, ..Default::default() }));
        crate::testing::lay_tile(&mut app, &[start.offset(1, 0)], deep);
        assert_eq!(try_step(&mut app, swimmer, Direction::East), start.offset(1, 0), "a swimmer goes in");
        assert_eq!(try_step(&mut app, swimmer, Direction::East), start.offset(2, 0), "and out the far side");
    }

    #[test]
    fn a_water_only_creature_never_steps_onto_dry_ground() {
        let (tiles, [deep, ..]) = liquids();
        let (mut app, start, eel) = passer_on(tiles, Some(Passes { deep: true, only_deep: true, ..Default::default() }));
        crate::testing::lay_tile(&mut app, &[start, start.offset(1, 0)], deep);
        assert_eq!(try_step(&mut app, eel, Direction::East), start.offset(1, 0), "through the water");
        assert_eq!(try_step(&mut app, eel, Direction::East), start.offset(1, 0), "and never onto the floor beyond it");
    }

    #[test]
    fn a_diagonal_slips_past_the_corner_of_a_liquid() {
        let (tiles, laid) = liquids();
        for liquid in laid {
            let (mut app, start, walker) = passer_on(tiles.clone(), None);
            crate::testing::lay_tile(&mut app, &[start.offset(1, 0)], liquid);
            assert_eq!(try_step(&mut app, walker, Direction::SouthEast), start.offset(1, 1), "past the liquid's corner");
        }
        let (mut app, start, walker) = passer_on(tiles, None);
        crate::testing::wall_off(&mut app, &[start.offset(1, 0)]);
        assert_eq!(try_step(&mut app, walker, Direction::SouthEast), start, "and never past a wall's");
    }

    #[test]
    fn what_passes_rock_stops_at_lava_and_at_a_chasm() {
        let (tiles, [deep, chasm, lava]) = liquids();
        for liquid in [deep, chasm, lava] {
            let (mut app, start, ghost) = passer_on(tiles.clone(), Some(Passes { solid: true, ..Default::default() }));
            crate::testing::lay_tile(&mut app, &[start.offset(1, 0)], liquid);
            assert_eq!(try_step(&mut app, ghost, Direction::East), start, "a liquid is no rock to pass");
        }
    }
}
