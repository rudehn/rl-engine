//! Minds: what decides the turn of everyone but the player.
//!
//! A [`Mind`] holds a brain, a priority list of tactics from
//! [`atglyph_rules::ai`]. On its turn the engine builds the [`Snapshot`] its
//! tactics read and turns the [`Decision`] that comes back into the intent
//! of the action that answers it: a step, an attack, a wait, an ability, a
//! pickup, a throw, a use of something carried, or a choice of the game's
//! own.
//!
//! The snapshot is not built here. [`Thinking`] holds it while it is
//! being filled, and every plugin that knows something a mind should adds
//! its part in [`DecideSet::Perceive`](crate::plugin::DecideSet::Perceive):
//! combat sorts who is seen into sides, stealth takes out what has not
//! been noticed, items say what is carried and what lies about, abilities
//! what may be used, fire where not to step, and a game pushes a [`Sense`](atglyph_rules::Sense)
//! of its own. This module opens the snapshot, closes it, and decides;
//! nothing here knows what a faction, a knife or a flame is. A subsystem
//! added later adds a contributor and edits nothing here.
//!
//! Its own plugin rather than part of combat, because this is the one place
//! every action a monster can choose meets. Combat resolves a blow whoever
//! struck it and abilities resolve a use whoever chose it; only a mind has to
//! know that both exist, so neither of them has to know about the other.

use std::sync::Arc;

use atglyph_core::{Direction, Grid2D, GridRect, Point, geometry};
use atglyph_grid::{BitGrid, CostSource, DijkstraMap, PathRules};
use atglyph_rules::ai::recent::Recent;
use atglyph_rules::ai::tactics::{Herded, Movement, Moving, OnGround, OnRounds, Station, Ways};
use atglyph_rules::ai::{StepAs, Trail, sort_roster, step_as};
use atglyph_rules::{ActorView, Brain, Choice, Decision, MovementProfile, Snapshot, TacticCtx, Wits};
use bevy::ecs::lifecycle::HookContext;
use bevy::ecs::system::SystemState;
use bevy::ecs::world::DeferredWorld;
use bevy::prelude::*;

use crate::ability::Use;
use crate::app::EngineApp;
use crate::combat::{Attack, CombatRules, Dead, Faction, Health};
use crate::components::{Actor, Blocks, MyTurn, Player, Position, Viewshed};
use crate::doors::Open;
use crate::items::{Equip, EquipFromGround, PickUp, UseItem, UseItemAt};
use crate::lighting::{DarkSight, Lighting};
use crate::places::{GoThrough, MapId, OnMap, Transition};
use crate::throwing::Throw;
use crate::turn::{Acting, Action, Intent, Occupancy, Passes, Step, Wait};
use crate::world::WorldMap;

/// How far a mind sees, in tiles: the range of its own [`Viewshed`], cast
/// the way the player's is. Eight when a mind carries none.
///
/// A disc, as the player's sight is, and read through the light, so a
/// monster in the dark sees what is lit, what is within its
/// [`DarkSight`], and what is adjacent, and nothing the player's line has
/// anything to do with.
#[derive(Component, Debug, Clone, Copy)]
pub struct Perception(pub i32);

/// What a mind sees when it carries no [`Perception`].
pub const DEFAULT_PERCEPTION: i32 = 8;

/// The movement class an actor paths with.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct Profile(pub MovementProfile);

/// The brain deciding a non-player's turns. Shared, since most monsters of
/// a kind think alike.
///
/// Requires [`Intelligence`], sapient unless the spawn says otherwise,
/// [`CameFrom`], so a wanderer knows not to step straight back, a
/// [`Viewshed`] of its own, sized by its [`Perception`] when it is cast,
/// and [`LastTactic`], what decided its last turn.
#[derive(Component, Clone)]
#[component(on_add = report_mind_without_plugin)]
#[require(Intelligence, CameFrom, LastTactic, Trails, Viewshed = Viewshed::new(DEFAULT_PERCEPTION))]
pub struct Mind(pub Arc<Brain<Entity>>);

/// The name of the tactic that decided this mind's last turn, `None` when
/// no tactic did and the turn was a wait.
///
/// So a panel can say what a monster is doing and not only whether it has
/// seen you: a monster that has you in sight and is running from you is
/// not hunting you. The name is the tactic's own trace name, the same one
/// a decision's trace prints; what a game calls it is the game's.
#[derive(Component, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LastTactic(pub Option<&'static str>);

/// Whom a mind was after or keeping beside when it last decided: the
/// enemies it saw, when the tactic that decided was one that closes on or
/// watches them, and the allies it saw, when its brain keeps it beside
/// them at all.
///
/// Read when one of them goes through a way to another map, which a mind
/// standing next to it then takes too. Kept only for a mind with
/// [`Wits::FOLLOWS_THROUGH`] and empty for every other, so a monster that
/// stays on its map pays nothing for those that do not. Not saved: it is
/// rewritten on the mind's next turn.
#[derive(Component, Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Trails(pub Vec<Entity>);

/// What an actor is able to do, whatever its brain would like: whether it
/// runs, searches, and works doors.
///
/// Every [`Mind`] carries one, sapient unless the spawn says otherwise, so a
/// monster nobody flagged does all its brain asks. Flag the ones that should
/// not: `Intelligence(Wits::ANIMAL)` stops at a door, and
/// `Intelligence(Wits::MINDLESS)` fights to the death and forgets what it
/// cannot see. On an actor with no mind, the player included, it still
/// decides what its moves may do, such as open a door.
#[derive(Component, Debug, Clone, Copy, Default, PartialEq, Eq, Deref)]
pub struct Intelligence(pub Wits);

/// The cell a mind stepped from on its last decision, if it stepped.
///
/// Written when a mind decides a step and read into
/// [`Snapshot::came_from`] on its next turn, so a wanderer drifts rather
/// than dithers. Nothing else reads it; a game that wants a longer trail
/// keeps its own.
#[derive(Component, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CameFrom(pub Option<Point>);

/// How an actor moves when it has nothing better to do: wander anywhere,
/// hold a cell, or roam an area. Read by the
/// [`Idle`](atglyph_rules::ai::tactics::Idle) tactic through the
/// [`Moving`] sense `sense_moves` pushes,
/// so a kind's shared brain moves only the ones given a way to. An actor with
/// none has no idle move. Saved by `atglyph-save` with the actor.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Moves(pub Movement);

/// The id of the ground an actor keeps to, which a game gives meaning to
/// through its [`GroundRule`]. With both, the actor's idle steps stay on the
/// cells the game names, and one off its ground walks back. Saved by
/// `atglyph-save` with the actor.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ground(pub u16);

/// The game's answer to whether a cell of a map is a given ground, by the id
/// an actor's [`Ground`] carries. Without one, no actor is kept to ground.
#[derive(Resource, Clone)]
pub struct GroundRule(pub Arc<dyn Fn(u16, MapId, Point) -> bool + Send + Sync>);

/// The herd an actor belongs to. Actors sharing an id keep together with no
/// leader, by [`Keep::herd`](atglyph_rules::ai::tactics::Keep::herd) on the
/// middle of their living mates, through the
/// [`Herded`] sense `sense_herds` pushes.
/// Saved by `atglyph-save` with the actor.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Herd(pub u64);

/// The rounds an actor walks: each point of `route` in turn, from the last
/// back to the first, and a route of one point is a post it keeps. Read by
/// the [`WalkRounds`](atglyph_rules::ai::tactics::WalkRounds) tactic through
/// the [`OnRounds`] sense
/// `sense_rounds` pushes, which moves `next` on past a point the actor
/// stands on, and past one somebody else stands on once the actor is beside
/// it, so a loiterer on a point never stops a round. With a [`Ground`] and
/// the game's [`GroundRule`], its steps keep to its ground. Saved by
/// `atglyph-save` with the actor.
///
/// A component of its own beside [`Moves`] rather than another
/// [`Movement`], because a round changes as it is walked and a movement is
/// a fixed description; an actor may have both, its brain saying which has
/// the turn.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct Rounds {
    /// The points walked, in order; empty walks nothing.
    pub route: Vec<Point>,
    /// Which of `route` is walked to next.
    pub next: usize,
}

/// The one actor a mind follows: a band's chief, a hireling's employer.
/// Read by [`Keep::leader`](atglyph_rules::ai::tactics::Keep::leader) through
/// the [`Led`](atglyph_rules::ai::tactics::Led) sense `sense_leaders`
/// pushes, so a kind's shared brain follows whoever each one was given.
///
/// On the follower rather than in its brain because a brain is a kind's
/// content, rebuilt from the definition when a run is continued, and the
/// leader is one particular entity that only the save's entity map can
/// carry across. Saved by `atglyph-save` with the actor, and dropped on the way
/// back when the leader was not saved with it. Kept when either of them
/// leaves the map: a leader elsewhere counts as gone until it is back.
///
/// Taking one stamps the follower with [`JoinStamp`], and losing it takes the
/// stamp off; inserting a new `Leader` over an old one keeps the stamp.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(on_add = stamp_joined, on_remove = forget_joined)]
pub struct Leader(pub Entity);

/// Where a follower comes in the order every follower began following:
/// one more than the latest stamp in the world when it took its
/// [`Leader`], so a list of one leader's followers sorted by it is the
/// order they joined in.
///
/// A stamp of its own rather than a field of `Leader`, because a game
/// writes `Leader(chief)` and should not have to know a count to do it;
/// the hook on `Leader` stamps it whoever inserted it. A counter rather
/// than the clock, because two followers taken on in one instant, a band
/// spawned whole, still have an order. Saved by `atglyph-save` with the actor,
/// so the order survives a load, and put back with the `Leader` so the
/// hook leaves it as it was; a follower that leaves and comes back joins
/// at the end.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct JoinStamp(pub u64);

/// Stamps a new follower with the next [`JoinStamp`], unless it already has
/// one: a load puts the saved stamp back with the `Leader`.
///
/// Through a command, since the next stamp is read off every follower and
/// a hook cannot query; by the time it runs the follower may have left
/// again, or been despawned, and then nothing is stamped.
fn stamp_joined(mut world: DeferredWorld, ctx: HookContext) {
    let follower = ctx.entity;
    world.commands().queue(move |world: &mut World| {
        let Ok(e) = world.get_entity(follower) else { return };
        if !e.contains::<Leader>() || e.contains::<JoinStamp>() {
            return;
        }
        let next = world.query::<&JoinStamp>().iter(world).map(|j| j.0).max().map_or(1, |n| n + 1);
        world.entity_mut(follower).insert(JoinStamp(next));
    });
}

/// Takes the [`JoinStamp`] stamp off a follower that stopped following, so
/// one that follows again joins at the end. Checked when the command runs,
/// so a `Leader` taken off and put back in one frame keeps its place.
fn forget_joined(mut world: DeferredWorld, ctx: HookContext) {
    let follower = ctx.entity;
    world.commands().queue(move |world: &mut World| {
        if let Ok(mut e) = world.get_entity_mut(follower)
            && !e.contains::<Leader>()
        {
            e.remove::<JoinStamp>();
        }
    });
}

/// What one field is for: the cells it leads to, in world coordinates and
/// sorted so two minds wanting the same cells share one flood; the movement
/// class it is walked by; whether that class opens doors, which changes
/// what a closed door costs; whether it prices shown traps, which only a
/// wary mind's does and only on a map with one, so a map with none floods
/// once for wary and unwary alike; and whether it leads away rather than
/// toward; and what the class passes, rock or shut doors, which changes what
/// those cost.
type FieldKey = (Vec<Point>, MovementProfile, bool, bool, bool, Passes);

/// What one flood is from: a single goal cell in world coordinates, the
/// movement class it is walked by, whether that class opens doors and
/// prices shown traps, and what it passes.
type FloodKey = (Point, MovementProfile, bool, bool, Passes);

/// What a cell under a shown trap costs a [`Wits::WARY`] mind on top of
/// its step: as much as ten more steps, so its ways go round a trap in a
/// room, where the way round is a step or two, and over one in a corridor,
/// where there is none and refusing the cell would leave it standing there
/// for good, a follower above all, whose leader walked over it.
const WARY_OF_A_TRAP: u32 = 10 * atglyph_core::turn::BASE_ACTION_COST;

/// The largest roster a field is composed for from one flood per goal; a
/// larger one is flooded once from all of its goals together. Composing is
/// what lets two minds that see different enemies share work, and it costs
/// a flood per goal that moved, so it pays while the goals are few: the
/// player and a companion or two. A companion looking at thirty monsters
/// that all moved is thirty floods composed and one flooded whole.
const COMPOSED_UP_TO: usize = 4;

/// Flow fields toward or away from any cells, built on demand and shared.
///
/// Keyed by goal and movement class rather than built toward the player:
/// a hunter asks for the way toward every enemy it sees, a companion toward
/// its allies, a searcher toward a remembered cell, and every mind that
/// asks the same question in the same movement class reads the same map.
/// A field lives until the map's cost epoch changes, the window moves, or
/// something standing changes, so a mind that did not move and a player
/// who did not move cost nothing the next pass.
///
/// A field toward a few goals is the lowest, cell for cell, of one flood
/// per goal, which is exactly the flood from all of them. So two hunters
/// that see different enemies share the flood from each enemy both see,
/// and a goal that stood still is not flooded again because another moved.
///
/// Fields flood round what stands: a blocker that is not an actor, a
/// blocking prop above all, is a wall to them as surely as a wall tile.
/// The map's tiles alone were what they flooded once, and a mind behind a
/// post took its field's way into the post, was refused, and stood there
/// for good while a way round was three steps off. Actors are not walls to
/// a field, since they step aside or are fought, and `can_step` refuses the
/// cell one stands in for the turn it stands there; what stands never
/// moves on its own, so it is part of the ground a field is flooded over.
/// What stands is read off [`Occupancy`] when that changes, and the fields
/// are thrown away only when the cells it stands on differ, so an actor's
/// step costs a walk over the index and never a flood.
///
/// Local to the window each was flooded over, like every grid the engine
/// keeps; the points a tactic hands in and gets back are translated at the
/// boundary, so no map is ever copied to shift its origin.
///
/// A field outlives a move of a streamed place's window where it leads
/// exactly as one flooded over the new window would: the move takes ground
/// away on one side and brings it in on the other, and a way through either
/// costs at least a step for every cell from the mind out to that ground
/// and back in to its goal. Where the field's own cost from a cell and its
/// neighbours is less than that, no way through the ground that moved could
/// be shorter, nor was the one it found through it, so the field gives the
/// steps a fresh flood would; elsewhere it is flooded again over the new
/// window. A field leading away reads the whole window, so any move
/// floods it again. Flooding every field again on every move cost a step
/// across a chunk's edge more than every other part of it together.
#[derive(Resource)]
pub struct FlowFields {
    /// The map's cost epoch and arrival the fields were built under: a
    /// change of either is a change of the ground under every field.
    epoch: Option<(u64, u64)>,
    /// The window, in world tiles, the ground below was read off.
    window: GridRect,
    /// Every cell of the current map something that is not an actor stands
    /// on and blocks, sorted, in world coordinates.
    standing: Vec<Point>,
    /// The same cells, window-local, as the floods read them.
    walls: BitGrid,
    /// Every cell of the current map under a trap anyone can see, sorted,
    /// in world coordinates: a prop shown, not [`Hidden`](crate::props::Hidden),
    /// that still goes off when walked onto.
    traps: Vec<Point>,
    /// The same cells, window-local.
    snares: BitGrid,
    /// The window's ground, read off the map for the epoch.
    footing: Walked,
    fields: Recent<FieldKey, Flooded>,
    floods: Recent<FloodKey, Flooded>,
    /// The last near field, flooded afresh for each mind that asks one.
    near: DijkstraMap,
}

impl Default for FlowFields {
    fn default() -> Self {
        Self {
            epoch: None,
            window: GridRect::new(0, 0, 0, 0),
            standing: Vec::new(),
            walls: BitGrid::new(0, 0),
            traps: Vec::new(),
            snares: BitGrid::new(0, 0),
            footing: Walked::default(),
            fields: Recent::default(),
            floods: Recent::default(),
            near: DijkstraMap::new(GridRect::new(0, 0, 0, 0)),
        }
    }
}

impl FlowFields {
    /// Throws every field away and reads the ground again if the map's cost
    /// epoch or arrival has moved since they were built, and reads the
    /// ground again, keeping the fields, if only the window moved.
    fn refresh(&mut self, map: &WorldMap) {
        let epoch = (map.cost_epoch(), map.arrival());
        let window = map.window_tiles();
        if self.epoch != Some(epoch) {
            self.fields.clear();
            self.floods.clear();
        }
        if self.epoch != Some(epoch) || self.window != window {
            self.epoch = Some(epoch);
            self.window = window;
            self.walls = BitGrid::new(window.width, window.height);
            for p in self.standing.iter().filter_map(|p| map.to_local(*p)) {
                self.walls.insert(p);
            }
            self.snares = BitGrid::new(window.width, window.height);
            for p in self.traps.iter().filter_map(|p| map.to_local(*p)) {
                self.snares.insert(p);
            }
            self.footing = Walked::read(map);
        }
    }

    /// The field toward or away from `goals` over `bound` alone, both
    /// window-local, flooded afresh and kept only until the next is asked.
    ///
    /// Not cached with the rest: it is asked for a step's worth of closing
    /// on a cell or giving way to somebody a few cells off, a question
    /// hardly ever asked twice from the same place of the same goals, and
    /// a flood over a few hundred cells costs less than finding it again.
    /// Kept apart, it never pushes out the field fifty hunters share.
    fn near(&mut self, goals: &[Point], bound: GridRect, walker: Walker, away: bool, map: &WorldMap) -> &DijkstraMap {
        let Walker { opens_doors, wary, passes } = walker;
        self.refresh(map);
        self.footing.read_for(map, opens_doors, passes);
        let view = AroundStanding {
            footing: &self.footing,
            costs: self.footing.costs(opens_doors, passes),
            corners: self.footing.corners(passes),
            walls: &self.walls,
            snares: wary.then_some(&self.snares),
            goals: goals.to_vec(),
        };
        self.near.reset(bound);
        self.near.build(&view, goals.iter().copied(), PathRules::default());
        if away {
            let view = AroundStanding { goals: Vec::new(), ..view };
            self.near.scale(-12, 10);
            self.near.rescan(&view, PathRules::default());
        }
        &self.near
    }

    /// The field for `key` as a mind at `from` reads it, and the world tile
    /// at the top-left of the window it was flooded over: the one kept, if
    /// it leads from `from` as a flood over the window now would, else one
    /// flooded now.
    fn ensure(&mut self, key: FieldKey, from: Point, map: &WorldMap) -> Option<(&DijkstraMap, Point)> {
        self.refresh(map);
        let window = map.window_tiles();
        // A kept field is judged by the ground as its mind walks it, so a
        // mind that opens doors or passes something needs those costs read
        // first.
        self.footing.read_for(map, key.2, key.5);
        let kept = self.fields.touch(&key) && self.fields.get(&key).is_some_and(|f| f.over == window || self.leads_as_flooded_now(f, &key, from, map));
        if !kept {
            let (goals, profile, opens_doors, wary, away, passes) = &key;
            let goals: Vec<(Point, Point)> = goals.iter().filter_map(|g| Some((*g, map.to_local(*g)?))).collect();
            if goals.is_empty() {
                return None;
            }
            let footing = &self.footing;
            let ground = |goals: &[Point]| AroundStanding {
                footing,
                costs: footing.costs(*opens_doors, *passes),
                corners: footing.corners(*passes),
                walls: &self.walls,
                snares: wary.then_some(&self.snares),
                goals: goals.to_vec(),
            };
            let mut field = if goals.len() <= COMPOSED_UP_TO {
                let mut field: Option<DijkstraMap> = None;
                for (goal, local) in goals {
                    let from = (goal, *profile, *opens_doors, *wary, *passes);
                    // A flood is composed only with floods over the same window.
                    if !(self.floods.touch(&from) && self.floods.get(&from).is_some_and(|f| f.over == window)) {
                        let view = ground(&[local]);
                        let mut flood = DijkstraMap::covering(&view);
                        flood.build(&view, [local], PathRules::default());
                        self.floods.insert(from, Flooded { map: flood, over: window });
                    }
                    let flood = &self.floods.get(&from)?.map;
                    match field.as_mut() {
                        Some(field) => field.take_lower(flood),
                        None => field = Some(flood.clone()),
                    }
                }
                field?
            } else {
                let locals: Vec<Point> = goals.iter().map(|(_, local)| *local).collect();
                let view = ground(&locals);
                let mut field = DijkstraMap::covering(&view);
                field.build(&view, locals.iter().copied(), PathRules::default());
                field
            };
            if *away {
                let view = ground(&[]);
                field.scale(-12, 10);
                field.rescan(&view, PathRules::default());
            }
            self.fields.insert(key.clone(), Flooded { map: field, over: window });
        }
        self.fields.get(&key).map(|f| (&f.map, f.over.origin()))
    }

    /// Whether `field`, flooded for `key` over a window the map's has since
    /// moved from, leads from `from` exactly as a flood over the window now
    /// would: at `from` and each cell round it, the cost it found is less
    /// than the least any way through ground that moved could cost, or the
    /// cell is one nothing walks in either window.
    ///
    /// A way through ground that moved leaves the ground both windows hold,
    /// so it costs at least a step, each no cheaper than the cheapest tile,
    /// for every cell from the cell out past that ground's edge and from
    /// there back in to the nearest goal. A cost found under that bound
    /// was found by a way inside the ground both hold, which is still
    /// there, and no way through what moved can beat it.
    fn leads_as_flooded_now(&self, field: &Flooded, key: &FieldKey, from: Point, map: &WorldMap) -> bool {
        let (goals, _, opens_doors, _, away, passes) = key;
        if *away {
            return false;
        }
        let window = map.window_tiles();
        let Some(both) = field.over.intersection(&window) else { return false };
        // How far each side of the ground both hold lies from ground that
        // moved: none past a side where neither window reaches further.
        let reaches = |a: &GridRect| (a.x < both.x, a.right() > both.right(), a.y < both.y, a.bottom() > both.bottom());
        let (over, now) = (reaches(&field.over), reaches(&window));
        let sides = (over.0 || now.0, over.1 || now.1, over.2 || now.2, over.3 || now.3);
        let out = |p: Point| -> i64 {
            let mut d = i64::MAX;
            if sides.0 {
                d = d.min(i64::from(p.x - both.x + 1));
            }
            if sides.1 {
                d = d.min(i64::from(both.right() - p.x));
            }
            if sides.2 {
                d = d.min(i64::from(p.y - both.y + 1));
            }
            if sides.3 {
                d = d.min(i64::from(both.bottom() - p.y));
            }
            d
        };
        if goals.iter().any(|g| !both.contains(*g)) {
            return false;
        }
        let Some(back) = goals.iter().map(|g| out(*g)).min() else { return false };
        let tables = map.tables();
        let Some(walked) = tables.move_cost.iter().zip(&tables.walkable).filter(|(_, w)| **w).map(|(c, _)| i64::from(*c)).min() else { return false };
        // A passer's step through what it passes costs a plain step, which
        // may be cheaper than any tile.
        let cheapest = if passes.is_none() { walked } else { walked.min(i64::from(atglyph_core::turn::BASE_ACTION_COST)) };
        let costs = self.footing.costs(*opens_doors, *passes);
        std::iter::once(from).chain(Direction::ALL.iter().map(|d| from + d.offset())).all(|p| {
            if !both.contains(p) {
                return !field.over.contains(p) && !window.contains(p);
            }
            match field.map.value(p - field.over.origin()) {
                Some(v) => i64::from(v) < cheapest.saturating_mul(out(p).saturating_add(back)),
                None => {
                    // Unreached: the same in both only where nothing walks.
                    let local = p - window.origin();
                    let idx = (local.y * window.width + local.x) as usize;
                    self.walls.get_idx(idx) || costs[idx].is_none()
                }
            }
        })
    }

    /// Takes `cells` as everything that stands on the current map, and
    /// throws every field away if that is not what stood before.
    fn see_standing(&mut self, mut cells: Vec<Point>) {
        cells.sort();
        cells.dedup();
        if cells != self.standing {
            self.standing = cells;
            self.invalidate();
        }
    }

    /// Takes `cells` as every shown trap on the current map, and throws
    /// every field away if those are not the traps shown before: one
    /// spotted, sprung for the last time or carried off.
    fn see_traps(&mut self, mut cells: Vec<Point>) {
        cells.sort();
        cells.dedup();
        if cells != self.traps {
            self.traps = cells;
            self.invalidate();
        }
    }

    /// Forgets every map, so the next mind rebuilds them: the player
    /// changed maps, or the terrain changed under everyone.
    pub fn invalidate(&mut self) {
        self.epoch = None;
        self.fields.clear();
        self.floods.clear();
    }
}

/// The window's ground as a flood reads it, read off the map once for its
/// epoch: what each cell costs to enter, for a mover that opens nothing and
/// for one that opens doors, and which cells let a diagonal past.
///
/// A flood asks a cell's cost for each of the eight steps into it, and
/// asked of the map every answer found the place and then the chunk the
/// cell is on; over a loaded window of thirty thousand cells that lookup
/// was most of what a flood cost, and a herd closing up asked for several
/// floods a turn. Read once, it is an index into a list. What opens is
/// read only once a mind that opens doors asks, since a map no such mind
/// walks never needs it.
///
/// A mover that passes rock or shut doors reads a layer of its own over
/// the plain or opening costs: each cell it could stand on that nobody
/// else can costs it a plain step, and a diagonal squeezes past any such
/// cell, as the move resolver lets it. Read only once such a mover asks.
struct Walked {
    width: i32,
    height: i32,
    plain: Vec<Option<u32>>,
    opening: Option<Vec<Option<u32>>>,
    corners: BitGrid,
    passing: Vec<Passing>,
}

/// The ground as a mover that passes something reads it: what it passes,
/// whether it opens doors too, and the costs and corners that come to.
struct Passing {
    passes: Passes,
    opens_doors: bool,
    costs: Vec<Option<u32>>,
    corners: BitGrid,
}

impl Default for Walked {
    fn default() -> Self {
        Self { width: 0, height: 0, plain: Vec::new(), opening: None, corners: BitGrid::new(0, 0), passing: Vec::new() }
    }
}

impl Walked {
    fn read(map: &WorldMap) -> Self {
        let view = map.view();
        let (width, height) = (view.width(), view.height());
        let cells = view.len();
        let mut corners = BitGrid::new(width, height);
        for idx in 0..cells {
            corners.set_idx(idx, view.lets_diagonal_past(view.idx_point(idx)));
        }
        Self { width, height, plain: (0..cells).map(|idx| view.cost_idx(idx)).collect(), opening: None, corners, passing: Vec::new() }
    }

    /// Reads what a mover that opens doors, or passes something, walks
    /// over, if it was not read already.
    fn read_for(&mut self, map: &WorldMap, opens_doors: bool, passes: Passes) {
        if opens_doors {
            self.read_opening(map);
        }
        if passes.is_none() || self.passing.iter().any(|l| l.passes == passes && l.opens_doors == opens_doors) {
            return;
        }
        let origin = map.window_tiles().origin();
        let under = self.costs(opens_doors, Passes::default());
        let mut corners = BitGrid::new(self.width, self.height);
        let mut costs = Vec::with_capacity(under.len());
        for (idx, cost) in under.iter().enumerate() {
            let p = Point::new(idx as i32 % self.width, idx as i32 / self.width) + origin;
            let through = passes.through(map, p);
            corners.set_idx(idx, through || map.lets_diagonal_past(p));
            costs.push(match (through, map.is_walkable(p)) {
                (true, false) => Some(atglyph_core::turn::BASE_ACTION_COST),
                // Floor is no way for what is held to the water.
                (false, _) if passes.only_deep => None,
                _ => *cost,
            });
        }
        self.passing.push(Passing { passes, opens_doors, costs, corners });
    }

    fn read_opening(&mut self, map: &WorldMap) {
        if self.opening.is_none() {
            let view = map.opening_view();
            self.opening = Some((0..self.plain.len()).map(|idx| view.cost_idx(idx)).collect());
        }
    }

    /// Each cell's cost for a mover that opens doors or one that does not,
    /// passing what `passes` says; any but the plain costs only once
    /// [`read_for`](Self::read_for) has run for the mover.
    fn costs(&self, opens_doors: bool, passes: Passes) -> &[Option<u32>] {
        if !passes.is_none() {
            return &self.passing(opens_doors, passes).costs;
        }
        match &self.opening {
            Some(opening) if opens_doors => opening,
            None if opens_doors => panic!("the costs of opening are read before a flood that opens doors"),
            _ => &self.plain,
        }
    }

    /// Which cells a diagonal squeezes past for a mover passing `passes`.
    fn corners(&self, passes: Passes) -> &BitGrid {
        match passes.is_none() {
            true => &self.corners,
            // Whether it opens doors never changes which cells it passes.
            false => &self.passing.iter().find(|l| l.passes == passes).expect("the ground a passer walks is read before a flood").corners,
        }
    }

    fn passing(&self, opens_doors: bool, passes: Passes) -> &Passing {
        self.passing.iter().find(|l| l.passes == passes && l.opens_doors == opens_doors).expect("the ground a passer walks is read before a flood")
    }
}

/// A field or a flood, and the window, in world tiles, it was flooded over.
struct Flooded {
    map: DijkstraMap,
    over: GridRect,
}

/// The window as a field floods it: the map's own costs, a wall wherever
/// something stands, and for a wary mind a trap's price on a shown trap's
/// cell; except under a goal, which is where the field leads and so is
/// never a wall nor priced, whoever stands on a trap to be followed or
/// fought.
///
/// A diagonal past what stands is the map's to allow, as the move
/// resolver allows it: a prop fills its cell, not the corners beside it.
struct AroundStanding<'a> {
    footing: &'a Walked,
    costs: &'a [Option<u32>],
    corners: &'a BitGrid,
    walls: &'a BitGrid,
    snares: Option<&'a BitGrid>,
    goals: Vec<Point>,
}

impl Grid2D for AroundStanding<'_> {
    fn width(&self) -> i32 {
        self.footing.width
    }

    fn height(&self) -> i32 {
        self.footing.height
    }
}

impl CostSource for AroundStanding<'_> {
    fn cost_idx(&self, idx: usize) -> Option<u32> {
        let snared = self.snares.is_some_and(|s| s.get_idx(idx));
        if !(self.walls.get_idx(idx) || snared) || self.goals.contains(&self.idx_point(idx)) {
            return self.costs[idx];
        }
        if self.walls.get_idx(idx) {
            return None;
        }
        self.costs[idx].map(|cost| cost + WARY_OF_A_TRAP)
    }

    fn lets_diagonal_past(&self, p: Point) -> bool {
        self.checked_idx(p).is_some_and(|idx| self.corners.get_idx(idx))
    }
}

/// The fields as one mind asks them: its movement class, over this map.
struct Walking<'a> {
    fields: &'a mut FlowFields,
    map: &'a WorldMap,
    profile: MovementProfile,
    opens_doors: bool,
    wary: bool,
    passes: Passes,
}

/// How a mind walks, as a flood near it is priced: whether it opens doors,
/// whether it prices shown traps, and what it passes.
#[derive(Clone, Copy)]
struct Walker {
    opens_doors: bool,
    wary: bool,
    passes: Passes,
}

impl Walking<'_> {
    /// The field toward or away from `goals`, priced for shown traps when
    /// `wary` and there is one, `from` in its coordinates, and the world
    /// tile at its top-left.
    fn field(&mut self, goals: &[Point], from: Point, away: bool, wary: bool) -> Option<(&DijkstraMap, Point, Point)> {
        let mut goals = goals.to_vec();
        goals.sort();
        goals.dedup();
        self.map.to_local(from)?;
        let priced = wary && !self.fields.traps.is_empty();
        let (field, origin) = self.fields.ensure((goals, self.profile, self.opens_doors, priced, away, self.passes), from, self.map)?;
        Some((field, from - origin, origin))
    }

    fn descents(&mut self, goals: &[Point], from: Point, away: bool) -> Vec<Point> {
        let wary = self.wary;
        match self.field(goals, from, away, wary) {
            Some((field, local, origin)) => field.descents(local).into_iter().map(|p| p + origin).collect(),
            None => Vec::new(),
        }
    }

    /// The descents from `from` of a field over the box round it and
    /// `goals`, `margin` cells wider on every side and no wider than the
    /// window.
    fn descents_near(&mut self, goals: &[Point], from: Point, margin: i32, away: bool) -> Vec<Point> {
        let window = self.map.window_tiles();
        let Some(local) = self.map.to_local(from) else { return Vec::new() };
        let mut goals: Vec<Point> = goals.iter().filter_map(|g| self.map.to_local(*g)).collect();
        if goals.is_empty() {
            return Vec::new();
        }
        goals.sort();
        goals.dedup();
        let spanned = goals.iter().fold(GridRect::from_corners(local, local), |rect, g| rect.union(&GridRect::from_corners(*g, *g)));
        let Some(bound) = spanned.inflate(margin).intersection(&GridRect::new(0, 0, window.width, window.height)) else { return Vec::new() };
        let priced = self.wary && !self.fields.traps.is_empty();
        let field = self.fields.near(&goals, bound, Walker { opens_doors: self.opens_doors, wary: priced, passes: self.passes }, away, self.map);
        field.descents(local).into_iter().map(|p| p + window.origin()).collect()
    }
}

impl Walking<'_> {
    /// The descents from `from` of a field away from `goals` over the
    /// square `radius` cells round it, cut to the window, each goal beyond
    /// it standing on the open cell of the square's edge nearest it.
    ///
    /// The open cell, not the one straight toward it: a flood ignores a
    /// goal on a wall, which left no field to run down, and a goal is
    /// exempt from what stands, which made a prop on that cell one to flee
    /// across.
    fn descents_within(&mut self, goals: &[Point], from: Point, radius: i32) -> Vec<Point> {
        let window = self.map.window_tiles();
        let Some(local) = self.map.to_local(from) else { return Vec::new() };
        let radius = radius.max(1);
        let square = GridRect::from_corners(local.offset(-radius, -radius), local.offset(radius, radius));
        let Some(bound) = square.intersection(&GridRect::new(0, 0, window.width, window.height)) else { return Vec::new() };
        self.fields.refresh(self.map);
        self.fields.footing.read_for(self.map, self.opens_doors, self.passes);
        let (footing, walls) = (&self.fields.footing, &self.fields.walls);
        let costs = footing.costs(self.opens_doors, self.passes);
        let open = |p: Point| {
            let idx = (p.y * window.width + p.x) as usize;
            costs[idx].is_some() && !walls.get_idx(idx)
        };
        let mut goals: Vec<Point> = goals
            .iter()
            .map(|g| *g - window.origin())
            .filter_map(|g| match bound.contains(g) {
                true => Some(g),
                false => bound.border().filter(|p| open(*p)).min_by_key(|p| (atglyph_core::geometry::chebyshev(*p, g), p.y, p.x)),
            })
            .collect();
        if goals.is_empty() {
            return Vec::new();
        }
        goals.sort();
        goals.dedup();
        let priced = self.wary && !self.fields.traps.is_empty();
        let field = self.fields.near(&goals, bound, Walker { opens_doors: self.opens_doors, wary: priced, passes: self.passes }, true, self.map);
        field.descents(local).into_iter().map(|p| p + window.origin()).collect()
    }
}

impl Walking<'_> {
    /// Whether some goal stands where this mover cannot, across open ground
    /// or a liquid rather than behind a wall: prey swimming out of a land
    /// monster's reach, or standing ashore out of a water creature's.
    fn out_of_reach(&self, goals: &[Point]) -> bool {
        goals.iter().any(|g| !crate::turn::stands(self.map, *g, self.passes) && self.map.lets_diagonal_past(*g))
    }

    /// The cells this mover can stand on nearest `goals`, in rings by how
    /// far they lie, reckoned straight over liquid and open ground.
    fn shores(&self, goals: &[Point]) -> Vec<Vec<Point>> {
        let window = self.map.window_tiles();
        let mut seen = BitGrid::new(window.width, window.height);
        let mut frontier: Vec<Point> = Vec::new();
        for g in goals {
            if let Some(local) = self.map.to_local(*g).filter(|l| !seen.contains(*l)) {
                seen.insert(local);
                frontier.push(*g);
            }
        }
        let mut rings = Vec::new();
        while !frontier.is_empty() {
            let (mut shore, mut next) = (Vec::new(), Vec::new());
            for p in frontier.drain(..) {
                for d in atglyph_core::Direction::ALL {
                    let n = p + d.offset();
                    let Some(local) = self.map.to_local(n).filter(|l| !seen.contains(*l)) else { continue };
                    if crate::turn::stands(self.map, n, self.passes) {
                        seen.insert(local);
                        shore.push(n);
                    } else if self.map.lets_diagonal_past(n) {
                        seen.insert(local);
                        next.push(n);
                    }
                }
            }
            if !shore.is_empty() {
                rings.push(shore);
            }
            frontier = next;
        }
        rings
    }

    /// The way to the nearest of `goals` this mover can reach, and when
    /// one is out of its reach, to the nearest cell it can stand on: a
    /// hunter walks to the shore nearest what swims and waits there.
    fn descents_to_reach(&mut self, goals: &[Point], from: Point, mut descend: impl FnMut(&mut Self, &[Point]) -> Vec<Point>) -> Vec<Point> {
        if !self.out_of_reach(goals) {
            return descend(self, goals);
        }
        let (dry, wet): (Vec<Point>, Vec<Point>) = goals.iter().partition(|g| crate::turn::stands(self.map, **g, self.passes));
        if !dry.is_empty() {
            let way = descend(self, &dry);
            if !way.is_empty() {
                return way;
            }
        }
        for ring in self.shores(&wet) {
            if ring.contains(&from) {
                return Vec::new();
            }
            let way = descend(self, &ring);
            if !way.is_empty() {
                return way;
            }
        }
        Vec::new()
    }
}

impl atglyph_rules::Fields for Walking<'_> {
    fn descents_toward(&mut self, goals: &[Point], from: Point) -> Vec<Point> {
        self.descents_to_reach(goals, from, |walking, goals| walking.descents(goals, from, false))
    }

    fn descents_away(&mut self, goals: &[Point], from: Point) -> Vec<Point> {
        self.descents(goals, from, true)
    }

    fn descents_toward_near(&mut self, goals: &[Point], from: Point, margin: i32) -> Vec<Point> {
        self.descents_to_reach(goals, from, |walking, goals| walking.descents_near(goals, from, margin, false))
    }

    fn descents_away_near(&mut self, goals: &[Point], from: Point, margin: i32) -> Vec<Point> {
        self.descents_near(goals, from, margin, true)
    }

    fn descents_away_within(&mut self, goals: &[Point], from: Point, radius: i32) -> Vec<Point> {
        self.descents_within(goals, from, radius)
    }

    /// The field toward `goals` at `from`, unpriced: the walk itself, so a
    /// shown trap between a wary follower and its leader is not ten steps
    /// of gap that sets it off over the trap. The same flood the mind walks
    /// down unless it is wary on a map with a trap shown.
    fn on_foot(&mut self, goals: &[Point], from: Point) -> Option<u32> {
        let (field, local, _) = self.field(goals, from, false, false)?;
        field.value(local).and_then(|v| u32::try_from(v).ok())
    }

    fn walks(&self) -> bool {
        true
    }

    /// The move resolver's own corner rule, so a mind that opens doors
    /// never picks the diagonal past a closed door it would be refused,
    /// and one that passes rock squeezes past the rock it could stand in.
    fn lets_diagonal_past(&self, p: Point) -> bool {
        self.map.lets_diagonal_past(p) || (!self.passes.is_none() && self.passes.through(self.map, p))
    }
}

/// The snapshot of the mind holding the turn, while the perceive stage
/// fills it.
///
/// Core state, inserted by `CorePlugin` beside `Acting` and `FlowFields`,
/// so a plugin that contributes to it in a game with no minds finds it
/// present and empty rather than gating on a resource that happens to be
/// there. Empty means no mind holds the turn this pass, or a game already
/// claimed the decision: every contributor asks [`snapshot_mut`](Self::snapshot_mut)
/// and gets `None`, and does nothing.
///
/// `hazards` is a `BitGrid` over the loaded window rather than a list of
/// cells, because [`TacticCtx::can_step`] is asked once per cell of a
/// scavenger's search and a fire is hundreds of cells.
///
/// The trail a search follows is offered rather than written: stealth
/// offers where it last saw something and hearing where it last heard
/// something, and the freshest becomes [`Snapshot::last_known`] when the
/// snapshot is closed, so neither has to know the other exists.
#[derive(Resource)]
pub struct Thinking {
    actor: Option<Entity>,
    snapshot: Option<Snapshot<Entity>>,
    at: Point,
    reach: i32,
    hazards: BitGrid,
    origin: Point,
    trail: Trail,
}

impl Default for Thinking {
    fn default() -> Self {
        Self { actor: None, snapshot: None, at: Point::ZERO, reach: 0, hazards: BitGrid::new(0, 0), origin: Point::ZERO, trail: Trail::default() }
    }
}

impl Thinking {
    /// The mind deciding this pass, if one is.
    pub fn actor(&self) -> Option<Entity> {
        self.actor
    }

    /// Where it stands.
    pub fn at(&self) -> Point {
        self.at
    }

    /// Whether `p` is within its reach.
    pub(crate) fn within_reach(&self, p: Point) -> bool {
        geometry::chebyshev(self.at, p) <= self.reach
    }

    /// The snapshot being filled, for a contributor.
    pub fn snapshot_mut(&mut self) -> Option<&mut Snapshot<Entity>> {
        self.snapshot.as_mut()
    }

    /// The snapshot as it stands, for a contributor that reads before it
    /// writes.
    pub(crate) fn snapshot(&self) -> Option<&Snapshot<Entity>> {
        self.snapshot.as_ref()
    }

    /// Marks the world cell `p` as somewhere no mind will step this pass.
    pub(crate) fn mark_hazard(&mut self, p: Point) {
        self.hazards.insert(p - self.origin);
    }

    /// Whether `p` was marked.
    pub(crate) fn is_hazard(&self, p: Point) -> bool {
        self.hazards.contains(p - self.origin)
    }

    /// Offers a trail the mind could follow: something it knows of at
    /// `at`, `stale_turns` ago. The freshest offered, ties to the lower
    /// cell, becomes [`Snapshot::last_known`], so which contributor offered
    /// first cannot reach a tactic.
    pub(crate) fn offer_trail(&mut self, at: Point, stale_turns: u32) {
        self.trail.offer(at, stale_turns);
    }

    fn open(&mut self, actor: Entity, snapshot: Snapshot<Entity>, at: Point, reach: i32, map: &WorldMap) {
        let window = map.window_tiles();
        if self.hazards.width() != window.width || self.hazards.height() != window.height {
            self.hazards = BitGrid::new(window.width, window.height);
        } else {
            self.hazards.clear();
        }
        self.origin = window.origin();
        self.actor = Some(actor);
        self.snapshot = Some(snapshot);
        self.at = at;
        self.reach = reach;
        self.trail.clear();
    }

    fn close(&mut self) -> Option<(Entity, Snapshot<Entity>)> {
        let actor = self.actor.take()?;
        let mut snapshot = self.snapshot.take()?;
        if let Some(at) = self.trail.take() {
            snapshot.last_known = Some(at);
        }
        Some((actor, snapshot))
    }
}

/// Whether the mind holding the turn can see a cell, for a contributor
/// deciding what goes into the snapshot.
///
/// Read off the mind's own [`Viewshed`], cast by `sense` at the head of
/// the pass, so a contributor, the notice roll and the panels all answer
/// from the same grid and cannot disagree about who could be seen.
#[derive(bevy::ecs::system::SystemParam)]
pub struct Sight<'w, 's> {
    viewsheds: Query<'w, 's, &'static Viewshed>,
    map: Res<'w, WorldMap>,
}

impl Sight<'_, '_> {
    /// The map every thinker this pass stands on.
    pub(crate) fn current_map(&self) -> MapId {
        self.map.current()
    }

    /// Whether the thinker in `thinking` sees `at` on the map `on`: the
    /// same map, within its reach, and in its sight.
    pub fn perceives(&self, thinking: &Thinking, at: Point, on: Option<&OnMap>) -> bool {
        if on.map(|m| m.0).unwrap_or(MapId::ZERO) != self.map.current() || !thinking.within_reach(at) {
            return false;
        }
        thinking.actor().and_then(|actor| self.viewsheds.get(actor).ok()).is_some_and(|sight| sight.can_see(at))
    }
}

/// A viewer holding the turn, as the pass recasts its sight.
type Seeing = (&'static Position, &'static mut Viewshed, Option<&'static DarkSight>, Option<&'static Perception>);

/// Recasts the sight of the mind holding the turn when it is stale.
///
/// The frame's field-of-view pass runs after the turns, and dozens of
/// minds move within one frame, so the one about to perceive casts here,
/// through the same function, if it moved or what blocks sight changed.
/// One that did not move pays nothing.
pub(crate) fn sense(map: Res<WorldMap>, lighting: Option<Res<Lighting>>, mut viewers: Query<Seeing, MindsTurn>) {
    let Ok((pos, mut viewshed, dark, perception)) = viewers.single_mut() else { return };
    if crate::fov::is_stale(&viewshed, &map, pos.0) {
        crate::fov::cast(&map, lighting.as_deref(), pos.0, dark.map(|d| d.0).unwrap_or(0), perception.map(|p| p.0), &mut viewshed);
    }
}

/// A mind holding the turn: not the player, whose turn is the game's.
type MindsTurn = (With<Mind>, With<MyTurn>, Without<Player>);

/// The mind holding the turn, as the stage opens it.
type Thinker = (
    Entity,
    &'static Mind,
    &'static Position,
    Option<&'static Health>,
    Option<&'static Faction>,
    Option<&'static Perception>,
    Option<&'static Intelligence>,
    &'static CameFrom,
);

/// Whether a mind holds the turn, which is when the perceive stage has
/// anything to do. A run condition on the whole stage, so a pass for the
/// player costs no contributor a dispatch.
pub(crate) fn a_mind_holds_the_turn(minds: Query<(), MindsTurn>) -> bool {
    !minds.is_empty()
}

/// Opens the snapshot for the mind holding the turn: who it is, where it
/// stands, what it can do and where it came from, and nothing it sees yet.
/// Leaves it closed when a game has already decided for the actor, so no
/// contributor works for a decision nobody will make.
pub(crate) fn begin_thinking(mut thinking: ResMut<Thinking>, acting: Res<Acting>, map: Res<WorldMap>, minds: Query<Thinker, MindsTurn>) {
    thinking.close();
    let Ok((actor, mind, pos, health, faction, perception, intelligence, came_from)) = minds.single() else { return };
    if acting.has_decided(actor) {
        return;
    }
    let me = ActorView::of(actor, pos.0, health.map(vitals), faction.map(|f| f.0));
    let mut snapshot = Snapshot::alone(me);
    snapshot.wits = intelligence.map(|i| i.0).unwrap_or_default();
    snapshot.wanted = mind.0.wants().now(snapshot.wits, snapshot.me.hp_pct());
    snapshot.came_from = came_from.0;
    let reach = perception.map(|p| p.0).unwrap_or(DEFAULT_PERCEPTION);
    thinking.open(actor, snapshot, pos.0, reach, &map);
}

/// Health as a mind reads it.
fn vitals(health: &Health) -> atglyph_rules::Vitals {
    atglyph_rules::Vitals { current: health.current, max: health.max }
}

/// Anyone a mind might see: alive, wherever it stands, whether or not it
/// has health to lose or a side to take.
type Seen = (Entity, &'static Position, Option<&'static Health>, Option<&'static Faction>, Option<&'static OnMap>);

/// Puts everyone the mind holding the turn can see into its snapshot,
/// sorted into enemies, allies and others.
///
/// The roster, in [`PerceiveSet::Roster`](crate::plugin::PerceiveSet::Roster).
/// With a [`CombatRules`] the faction matrix says who is a foe and who a
/// friend, and a neutral, a foe of a side the mind
/// [`spares`](CombatRules::spares), or anyone with no side, is one of the
/// others, so no tactic ever makes one its target;
/// without one, in a game with no combat, everyone seen is one of the
/// others, and a mind still steps round them.
pub(crate) fn perceive_roster(
    mut thinking: ResMut<Thinking>,
    sight: Sight,
    rules: Option<Res<CombatRules>>,
    actors: Query<Seen, (With<Actor>, Without<Dead>)>,
) {
    let Some(thinker) = thinking.actor() else { return };
    let Some(mine) = thinking.snapshot().map(|s| s.me.faction) else { return };
    let seen = actors.iter().filter(|(e, pos, _, _, on)| *e != thinker && sight.perceives(&thinking, pos.0, *on)).map(|(e, pos, health, faction, _)| {
        let view = ActorView::of(e, pos.0, health.map(vitals), faction.map(|f| f.0));
        (view, crate::combat::regard(rules.as_deref(), mine, faction.map(|f| f.0)))
    });
    let (enemies, allies, others) = sort_roster(seen);
    if let Some(snapshot) = thinking.snapshot_mut() {
        snapshot.enemies.extend(enemies);
        snapshot.allies.extend(allies);
        snapshot.others.extend(others);
    }
}

/// Tells the mind holding the turn how it moves, if it has a [`Moves`], and
/// which of the nine cells round it are its [`Ground`], if it has one and the
/// game gave a [`GroundRule`].
pub(crate) fn sense_moves(mut thinking: ResMut<Thinking>, sight: Sight, rule: Option<Res<GroundRule>>, moves: Query<(&Moves, &Position, Option<&Ground>)>) {
    let Some((Moves(movement), at, ground)) = thinking.actor().and_then(|actor| moves.get(actor).ok()) else { return };
    let movement = *movement;
    let ground = on_ground(&sight, rule.as_deref(), ground, at.0);
    if let Some(snapshot) = thinking.snapshot_mut() {
        snapshot.add_sense(Moving { movement, ground });
    }
}

/// Which of the nine cells round `me` are an actor's [`Ground`], when it has
/// one and the game gave a [`GroundRule`] to read it by.
fn on_ground(sight: &Sight, rule: Option<&GroundRule>, ground: Option<&Ground>, me: Point) -> Option<OnGround> {
    ground.zip(rule).map(|(Ground(id), rule)| {
        let map = sight.current_map();
        let on = |at: Point| (rule.0)(*id, map, at);
        OnGround { here: on(me), beside: std::array::from_fn(|i| on(me + Direction::from_index(i).offset())) }
    })
}

/// Tells the mind holding the turn the point of its [`Rounds`] it walks to,
/// and its [`Ground`] as `sense_moves` reads it.
///
/// Moves the round on first, past the point the mind stands on, and past
/// one somebody else stands on once it is beside it: here rather than in
/// the tactic, which reads a snapshot and changes nothing, and on the
/// mind's own turn, so a round moves on only for a mind that walks it. A
/// hunt that crosses the next point counts as coming to it, which is what
/// a watchman would say too.
pub(crate) fn sense_rounds(
    mut thinking: ResMut<Thinking>,
    sight: Sight,
    rule: Option<Res<GroundRule>>,
    occupancy: Res<Occupancy>,
    mut rounds: Query<(&mut Rounds, &Position, Option<&Ground>)>,
) {
    let Some((mut rounds, at, ground)) = thinking.actor().and_then(|actor| rounds.get_mut(actor).ok()) else { return };
    let (me, len) = (at.0, rounds.route.len());
    if len == 0 {
        return;
    }
    let mut next = rounds.next % len;
    let passed = |p: Point| p == me || (geometry::chebyshev(me, p) == 1 && occupancy.is_occupied(p));
    if len > 1 && passed(rounds.route[next]) {
        next = (next + 1) % len;
    }
    // Only a change is written, so a round standing still marks nothing changed.
    if rounds.next != next {
        rounds.next = next;
    }
    let to = rounds.route[next];
    let ground = on_ground(&sight, rule.as_deref(), ground, me);
    if let Some(snapshot) = thinking.snapshot_mut() {
        snapshot.add_sense(OnRounds { to, ground });
    }
}

/// Another of a herd: who it is, which herd, where it stands and on which map.
type Mate = (Entity, &'static Herd, &'static Position, Option<&'static OnMap>);

/// Tells the mind holding the turn where the rest of its [`Herd`] stand: every
/// other living actor with its herd id on its map, seen or not. A herd is a
/// handful, so the pass over it per mind's turn is cheap.
pub(crate) fn sense_herds(mut thinking: ResMut<Thinking>, sight: Sight, herds: Query<&Herd>, actors: Query<Mate, (With<Actor>, Without<Dead>)>) {
    let Some(thinker) = thinking.actor() else { return };
    let Ok(Herd(mine)) = herds.get(thinker).copied() else { return };
    let map = sight.current_map();
    let mates: Vec<Point> = actors
        .iter()
        .filter(|(e, Herd(id), _, on)| *e != thinker && *id == mine && on.map(|m| m.0).unwrap_or(MapId::ZERO) == map)
        .map(|(_, _, at, _)| at.0)
        .collect();
    if let Some(snapshot) = thinking.snapshot_mut() {
        snapshot.add_sense(Herded { mates });
    }
}

/// Tells the mind holding the turn where its [`Leader`] stands, if it has
/// one that is alive and on this map, and whether it can see it.
///
/// Seen or not: a band knows where its chief is, and a follower told only
/// of a leader in sight would lose it at the first corner, since nothing
/// remembers an ally that left. A leader dead, on another map or
/// despawned is not told at all, which is what turns the follower back to
/// its allies until the leader is back.
pub(crate) fn sense_leaders(mut thinking: ResMut<Thinking>, sight: Sight, led: Query<&Leader>, actors: Query<Seen, (With<Actor>, Without<Dead>)>) {
    let Some(thinker) = thinking.actor() else { return };
    let Ok(Leader(leader)) = led.get(thinker).copied() else { return };
    let Ok((_, at, _, _, on)) = actors.get(leader) else { return };
    if leader == thinker || on.map(|m| m.0).unwrap_or(MapId::ZERO) != sight.current_map() {
        return;
    }
    let in_sight = sight.perceives(&thinking, at.0, on);
    if let Some(snapshot) = thinking.snapshot_mut() {
        snapshot.add_sense(atglyph_rules::ai::tactics::Led { at: at.0, in_sight });
    }
}

/// Tells the mind holding the turn which ways to another map it can see,
/// if it is one that goes through of its own accord, [`Wits::FLEES_THROUGH`]:
/// a mind that does not is never told, so no tactic of its brain can send
/// it through one. One that only follows through is taken by whoever it
/// follows, and needs to see no way for it. Nor is one held in place by a
/// grapple, which could take none: told of the way it stands on, a fleeing
/// tactic would choose to go through before it asked about a step.
pub(crate) fn sense_ways(
    mut thinking: ResMut<Thinking>,
    sight: Sight,
    ways: Query<(&Position, Option<&OnMap>), With<Transition>>,
    grips: crate::status::Grips,
    standing: Query<&Position>,
) {
    if !thinking.snapshot().is_some_and(|snapshot| snapshot.wits.has(Wits::FLEES_THROUGH)) {
        return;
    }
    let stands_at = |e: Entity| standing.get(e).ok().map(|p| p.0);
    if thinking.actor().is_some_and(|me| stands_at(me).is_some_and(|at| grips.holder(me, at, stands_at).is_some())) {
        return;
    }
    let mut seen: Vec<Point> = ways.iter().filter(|(at, on)| sight.perceives(&thinking, at.0, *on)).map(|(at, _)| at.0).collect();
    if seen.is_empty() {
        return;
    }
    seen.sort();
    seen.dedup();
    if let Some(snapshot) = thinking.snapshot_mut() {
        snapshot.add_sense(Ways(seen));
    }
}

/// The minds' own stream, so adding a tactic cannot shift combat's rolls
/// and a game with no combat still has one to draw from.
pub(crate) type MindRng = crate::seed::RunRng<MindDomain>;

/// The domain [`MindRng`] draws under.
pub(crate) struct MindDomain;

impl crate::seed::StreamDomain for MindDomain {
    const DOMAIN: atglyph_core::SeedDomain = crate::seed::MINDS;
}

/// A shown prop as a wary mind reads it: where, on which map, and what it
/// does at its moments.
type Shown = (&'static Position, Option<&'static OnMap>, &'static crate::effects::Triggers);

/// What a mind reads as it decides, and nothing it changes, so what a use
/// would do by its aim can be asked of the whole world beside it.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct MindWorld<'w, 's> {
    /// The hazards a mind will not step on.
    thinking: Res<'w, Thinking>,
    map: Res<'w, WorldMap>,
    occupancy: Res<'w, Occupancy>,
    /// Whose side gives way, and whether to minds.
    bumps: Option<Res<'w, crate::bump::BumpRules>>,
    /// How sides stand to each other, for who is neutral to whom.
    rules: Option<Res<'w, CombatRules>>,
    /// Everyone's side.
    sides: Query<'w, 's, &'static Faction>,
    /// What anyone passes, for whether a swap puts the other where it can
    /// stand.
    passers: Query<'w, 's, &'static Passes>,
    /// Who is on duty: walking a round, or holding a cell.
    duties: Query<'w, 's, (Option<&'static Rounds>, Option<&'static Moves>)>,
    /// The mind holding the turn.
    minds: Query<'w, 's, Deciding, With<MyTurn>>,
    /// Who holds the mind in place, by the rule the move resolver refuses
    /// its steps by, and where everyone stands for it.
    grips: crate::status::Grips<'w, 's>,
    standing: Query<'w, 's, &'static Position>,
}

/// A mind chose something of the game's own: what its tactic returned,
/// and who chose it.
///
/// Written in [`DecideSet::Minds`](crate::plugin::DecideSet::Minds) and
/// answered in [`DecideSet::Game`](crate::plugin::DecideSet::Game). A game
/// rarely reads it: [`EngineApp::add_choice`] turns a choice that is also
/// an action into its intent, once, for every game. The actor's decision
/// is already claimed, so nothing else will decide for it this pass.
#[derive(Message, Debug)]
pub struct MindChose {
    /// Who chose.
    pub actor: Entity,
    /// What.
    pub choice: Box<dyn Choice>,
}

impl MindChose {
    /// The choice, if it is an `A`.
    pub(crate) fn as_choice<A: Choice>(&self) -> Option<&A> {
        let any: &dyn std::any::Any = &*self.choice;
        any.downcast_ref::<A>()
    }
}

/// The body of [`EngineApp::add_choice`](crate::app::EngineApp::add_choice).
pub(crate) fn add_choice<A: Action + Choice + Clone>(app: &mut App) -> &mut App {
    // Once: a game that already registered the action for its player
    // must not get a second sweeper.
    if !app.world().contains_resource::<Messages<Intent<A>>>() {
        app.add_action::<A>();
    }
    app.add_message::<MindChose>().add_systems(crate::plugin::Turn, route_choice::<A>.in_set(crate::plugin::DecideSet::Game))
}

/// Turns each choice of type `A` into the intent for it.
fn route_choice<A: Action + Choice + Clone>(mut chose: MessageReader<MindChose>, mut out: MessageWriter<Intent<A>>) {
    for c in chose.read() {
        if let Some(choice) = c.as_choice::<A>() {
            out.write(Intent::new(c.actor, choice.clone()));
        }
    }
}

/// What a mind writes when it decides.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct MindIntents<'w> {
    moves: MessageWriter<'w, Intent<Step>>,
    opens: MessageWriter<'w, Intent<Open>>,
    abilities: MessageWriter<'w, Intent<Use>>,
    attacks: MessageWriter<'w, Intent<Attack>>,
    waits: MessageWriter<'w, Intent<Wait>>,
    ways: MessageWriter<'w, Intent<GoThrough>>,
    pick_ups: MessageWriter<'w, Intent<PickUp>>,
    equips: MessageWriter<'w, Intent<EquipFromGround>>,
    wears: MessageWriter<'w, Intent<Equip>>,
    throws: MessageWriter<'w, Intent<Throw>>,
    uses: MessageWriter<'w, Intent<UseItem>>,
    uses_at: MessageWriter<'w, Intent<UseItemAt>>,
    begins: MessageWriter<'w, Intent<crate::work::BeginWork>>,
    swaps: MessageWriter<'w, Intent<crate::bump::Swap>>,
    flounders: MessageWriter<'w, Intent<crate::falling::Flounder>>,
    chose: MessageWriter<'w, MindChose>,
}

/// The mind holding the turn, as the decision reads it.
type Deciding = (&'static Mind, &'static Position, Option<&'static Profile>, Option<&'static Intelligence>, Option<&'static Passes>);

/// The mind holding the turn, as deciding changes it: where it stands and
/// what it passes, and what it keeps of its turns.
type Keeping = (&'static Position, Option<&'static Passes>, &'static mut CameFrom, &'static mut LastTactic, &'static mut Trails);

/// What deciding a turn changes: the fields walked by, the snapshot
/// closed, the turn claimed, the record of what the mind did and the
/// intent it writes.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Minding<'w, 's> {
    thinking: ResMut<'w, Thinking>,
    intents: MindIntents<'w>,
    acting: ResMut<'w, Acting>,
    fields: ResMut<'w, FlowFields>,
    map: Res<'w, WorldMap>,
    occupancy: Res<'w, Occupancy>,
    /// What blocks and is no actor: what stands, for the fields.
    standing: Query<'w, 's, (), (With<Blocks>, Without<Actor>)>,
    /// Every shown prop that does something at a moment, for the traps a
    /// wary mind steps round.
    traps: Query<'w, 's, Shown, (With<crate::props::Prop>, Without<crate::props::Hidden>)>,
    /// The mind holding the turn, and what it keeps of its turns.
    minds: Query<'w, 's, Keeping, With<MyTurn>>,
}

/// What a mind decided, with everything carrying it out needs that was
/// read while it decided.
struct Decided {
    decision: Decision<Entity>,
    /// The name of the tactic that decided.
    tactic: Option<&'static str>,
    /// Whom it would follow through a way to another map, for a mind that
    /// follows through.
    trail: Option<Vec<Entity>>,
    /// How a step is taken, and whom a swap trades places with.
    step: Option<(StepAs, Option<Entity>)>,
}

/// Lets the mind holding the turn decide it, from the snapshot the
/// perceive stage filled.
///
/// The snapshot is sorted here and nowhere else, so the order the
/// contributors ran in cannot reach a tactic. A game that decides for an
/// actor itself claims it in [`TurnSet::Decide`](crate::plugin::TurnSet::Decide),
/// and the stage never opens for that actor.
///
/// Exclusive, in three steps: the fields are brought up to date and the
/// snapshot closed; the mind decides over the world as it stands, read and
/// never changed, so a tactic may ask what a use would do by its aim of
/// every effect's own prediction, which reads the whole world; and what it
/// decided is carried out.
pub(crate) fn decide_minds(world: &mut World, minding: &mut SystemState<Minding>, reading: &mut SystemState<MindWorld>) -> Result {
    let Some((thinker, mut snapshot)) = begin_deciding(minding.get_mut(world)?) else { return Ok(()) };
    snapshot.sort();
    let decided = world.resource_scope(|world, mut fields: Mut<FlowFields>| {
        world.resource_scope(|world, mut rng: Mut<MindRng>| {
            let world: &World = world;
            Ok::<_, BevyError>(decide(world, reading.get(world)?, thinker, &snapshot, &mut fields, &mut rng.0))
        })
    })?;
    if let Some(decided) = decided {
        carry_out(minding.get_mut(world)?, thinker, decided);
    }
    Ok(())
}

/// Brings the fields up to what stands and the traps shown, and closes the
/// snapshot of the mind holding the turn, or gets it out of where it cannot
/// stand and closes nothing.
fn begin_deciding(mut m: Minding) -> Option<(Entity, Snapshot<Entity>)> {
    // Before anything returns early: a change is seen once, by the run of
    // this system that comes after it, whether or not a mind decides then.
    if m.occupancy.is_changed() {
        let standing = m.occupancy.iter().filter(|(_, e)| m.standing.contains(*e)).map(|(p, _)| p).collect();
        m.fields.see_standing(standing);
    }
    // Every run, and not on a change: a trap is shown, hidden, spent,
    // carried off or left behind on another map by as many different
    // changes, and a change filter missing one leaves a field pricing a
    // trap that is not there. The walk is over every armed prop, since
    // each carries `Triggers` whether it has a moment to answer or not: a
    // read of each, far cheaper than one flood, and the fields are thrown
    // away only when the cells it finds differ.
    let here = m.map.current();
    let live = |t: &crate::effects::Trigger| t.on == crate::effects::TriggerKinds::ENTERED && t.fires != Some(0);
    let traps =
        m.traps.iter().filter(|(_, on, triggers)| on.map_or(MapId::ZERO, |m| m.0) == here && triggers.0.iter().any(live)).map(|(at, ..)| at.0).collect();
    m.fields.see_traps(traps);
    let (thinker, snapshot) = m.thinking.close()?;
    let Ok((my_pos, passes, mut came_from, mut doing, _)) = m.minds.get_mut(thinker) else { return None };
    let passes = passes.copied().unwrap_or_default();
    // Put where it cannot stand, it thinks of nothing but getting out.
    if crate::falling::stranded(&m.map, my_pos.0, passes) {
        if m.acting.claim_decision(thinker) {
            came_from.0 = None;
            doing.0 = None;
            match crate::falling::ashore(&m.map, &m.occupancy, my_pos.0, passes) {
                Some(way) => {
                    m.intents.flounders.write(Intent::new(thinker, crate::falling::Flounder(way)));
                }
                None => {
                    m.intents.waits.write(Intent::new(thinker, Wait));
                }
            }
        }
        return None;
    }
    Some((thinker, snapshot))
}

/// What `thinker` decides over `snapshot`, reading `world` and changing
/// nothing in it but the fields it walks by and the stream it draws from.
fn decide(world: &World, r: MindWorld, thinker: Entity, snapshot: &Snapshot<Entity>, fields: &mut FlowFields, rng: &mut rand::rngs::StdRng) -> Option<Decided> {
    let MindWorld { thinking, map, occupancy, bumps, rules, sides, passers, duties, minds, grips, standing } = &r;
    let Ok((mind, my_pos, profile, intelligence, passes)) = minds.get(thinker) else { return None };
    let passes = passes.copied().unwrap_or_default();
    let (map, occupancy) = (&**map, &**occupancy);
    // Who gives way to this mind: one neutral to it of a side the bump
    // rules name, when they say minds step past too, and never to a mind
    // of such a side itself, so two of them do not shuffle round each other;
    // but one with a round to walk steps past all the same, since it has
    // somewhere to be and a boxed-in bystander in a one-wide lane would
    // otherwise keep it from it for good. It passes only one off duty,
    // never another walking a round or holding a post or a counter: two on
    // duty would swap back and forth for ever, and a post is not to be
    // traded out of.
    let side_of = |e: Entity| sides.get(e).ok().map(|f| f.0);
    let mine = side_of(thinker);
    // On duty is walking a round or holding a cell: a post, a counter.
    let on_duty = |e: Entity| {
        duties.get(e).is_ok_and(|(rounds, moves)| rounds.is_some_and(|r| !r.route.is_empty()) || moves.is_some_and(|m| matches!(m.0, Movement::Hold(_))))
    };
    let walking = duties.get(thinker).is_ok_and(|(rounds, _)| rounds.is_some_and(|r| !r.route.is_empty()));
    let passing = bumps.as_deref().filter(|r| r.minds_too && (walking || !r.gives_way(mine)));
    // One of its own side, allied to it, is passed too by a mind on its
    // round: the folk are one side, and a guard on rounds must get by a
    // villager as the player does.
    let neutral = |e: Entity| match crate::combat::regard(rules.as_deref(), mine, side_of(e)) {
        Some(atglyph_rules::Relation::Neutral) => true,
        Some(atglyph_rules::Relation::Allied) => walking,
        _ => false,
    };
    // Never one who could not stand where this mind stands, which the swap
    // would put it: a mind in rock trades it to no one who cannot pass it.
    let fits_here = |e: Entity| crate::turn::stands(map, my_pos.0, passers.get(e).copied().unwrap_or_default());
    let gives_way = |p: Point| {
        let here = occupancy.at(p);
        passing.is_some_and(|r| !here.is_empty() && here.iter().all(|e| r.gives_way(side_of(*e)) && neutral(*e) && !(walking && on_duty(*e)) && fits_here(*e)))
    };
    let wits = intelligence.map(|i| i.0).unwrap_or_default();
    let opens_doors = wits.has(Wits::OPENS_DOORS);

    // A closed door is a step for a mind that opens doors, since stepping
    // into one opens it, and a wall for one that does not; a locked one is
    // a wall to every mind, as the opening view has it, so none tries a
    // lock it would be refused at every turn. Nor is a cell some
    // contributor marked a hazard anywhere a mind will step. One that
    // passes rock or shut doors steps into them as the move resolver lets it.
    let opens = |p: Point| opens_doors && map.opens(p).is_some() && map.lock(p).is_none();
    // Held in place by a grapple, it may step nowhere, so every tactic
    // that steps chooses nothing and the mind fights or acts where it
    // stands: the resolver would refuse the step, and a refused step is
    // the turn spent waiting.
    let held = grips.holder(thinker, my_pos.0, |e| standing.get(e).ok().map(|p| p.0)).is_some();
    let can_step =
        |p: Point| !held && (crate::turn::stands(map, p, passes) || opens(p)) && (!occupancy.is_occupied(p) || gives_way(p)) && !thinking.is_hazard(p);
    // The predicate the ability resolver uses, so what a tactic thinks a
    // shape will cover is what it does cover: a shot flies past whoever the
    // mind spares.
    let spares = |e: Entity| crate::combat::spared(rules.as_deref(), sides, thinker, e);
    let blocks_shot = |p: Point| map.blocks_projectiles(p) || occupancy.at(p).iter().any(|e| !spares(*e));
    let blocks_burst = |p: Point| map.blocks_projectiles(p);
    let wary = wits.has(Wits::WARY);
    let mut walking = Walking { fields, map, profile: profile.map(|p| p.0).unwrap_or_default(), opens_doors, wary, passes };
    // What a use would do to it by the cell it is aimed at, asked of each
    // effect over the world as it stands.
    let foreseen = crate::ability::ForeseenAt { world, user: &snapshot.me };
    // The sight the resolver refuses an aim by: its own viewshed, and any
    // cell for a mind with none, which the resolver trusts.
    let sight = world.get::<Viewshed>(thinker);
    let sees = |p: Point| sight.is_none_or(|v| v.can_see(p));
    let mut ctx = TacticCtx {
        snapshot,
        fields: &mut walking,
        can_step: &can_step,
        blocks_shot: &blocks_shot,
        blocks_burst: &blocks_burst,
        bounds: map.window_tiles(),
        predict_at: &foreseen,
        sees: &sees,
        rng,
    };
    let (decision, which) = match mind.0.deciding(&mut ctx) {
        Some((decision, tactic)) => (decision, Some(tactic)),
        None => (Decision::Wait, None),
    };
    let trail = wits.has(Wits::FOLLOWS_THROUGH).then(|| {
        let after = which.and_then(|tactic| tactic.keeps_with()) == Some(Station::Enemies);
        let beside = mind.0.keeps_with_allies();
        let enemies = snapshot.enemies.iter().filter(|_| after);
        let allies = snapshot.allies.iter().filter(|_| beside);
        enemies.chain(allies).map(|seen| seen.id).collect()
    });
    // A step onto a shut door is the turn spent opening it: the door is
    // its own action, and the mind knows what it is walking into.
    let step = match decision {
        Decision::Step(to) => {
            let how = step_as(my_pos.0, to, gives_way(to), map.opens(to).is_some() && !passes.shut_doors);
            Some((how, matches!(how, StepAs::Swap).then(|| occupancy.at(to)[0])))
        }
        _ => None,
    };
    Some(Decided { decision, tactic: which.map(|tactic| tactic.name()), trail, step })
}

/// Claims `thinker`'s turn for what it `decided`, and writes it.
fn carry_out(mut m: Minding, thinker: Entity, decided: Decided) {
    if !m.acting.claim_decision(thinker) {
        return;
    }
    let Ok((my_pos, _, mut came_from, mut doing, mut trails)) = m.minds.get_mut(thinker) else { return };
    came_from.0 = None;
    doing.0 = decided.tactic;
    if let Some(trail) = decided.trail {
        trails.0 = trail;
    }
    let intents = &mut m.intents;
    match decided.decision {
        Decision::Step(_) => match decided.step {
            Some((StepAs::Swap, Some(other))) => {
                came_from.0 = Some(my_pos.0);
                intents.swaps.write(Intent::new(thinker, crate::bump::Swap(other)));
            }
            Some((StepAs::Open(d), _)) => {
                intents.opens.write(Intent::new(thinker, Open(d)));
            }
            Some((StepAs::Step(d), _)) => {
                came_from.0 = Some(my_pos.0);
                intents.moves.write(Intent::new(thinker, Step(d)));
            }
            _ => {
                intents.waits.write(Intent::new(thinker, Wait));
            }
        },
        Decision::Attack(target) => {
            intents.attacks.write(Intent::new(thinker, Attack(target)));
        }
        Decision::Ability { ability, aim } => {
            intents.abilities.write(Intent::new(thinker, Use { ability, aim }));
        }
        Decision::Wait => {
            intents.waits.write(Intent::new(thinker, Wait));
        }
        Decision::GoThrough => {
            intents.ways.write(Intent::new(thinker, GoThrough));
        }
        Decision::PickUp => {
            intents.pick_ups.write(Intent::new(thinker, PickUp));
        }
        Decision::EquipFromGround(item) => {
            intents.equips.write(Intent::new(thinker, EquipFromGround(item)));
        }
        Decision::Equip(item) => {
            intents.wears.write(Intent::new(thinker, Equip(item)));
        }
        Decision::Throw { item, at } => {
            intents.throws.write(Intent::new(thinker, Throw { item, at }));
        }
        Decision::UseItem(item) => {
            intents.uses.write(Intent::new(thinker, UseItem(item)));
        }
        Decision::UseItemAt { item, at } => {
            intents.uses_at.write(Intent::new(thinker, UseItemAt { item, at }));
        }
        Decision::Work(work) => {
            intents.begins.write(Intent::new(thinker, crate::work::BeginWork(work)));
        }
        // The game's own: hand it back and let the game act on it.
        Decision::Own(choice) => {
            intents.chose.write(MindChose { actor: thinker, choice });
        }
    }
}

/// Minds: every non-player carrying a [`Mind`] decides its own turn.
///
/// Needs the field of view, since a mind's sight is a [`Viewshed`] cast
/// the way the player's is, and the run's `Seed`, for the stream it rolls
/// from. Not combat: without it a mind sees everyone as one of the others
/// and steps round them, and a blow it decides is refused by the sweeper
/// rather than left holding the turn. What else a mind knows comes from
/// whichever plugins the game added: with combat it sees sides; with
/// abilities it is offered what it may use; and so on.
///
/// A game that decides every monster's turn with systems of its own leaves
/// this out. One that spawns a [`Mind`] without it is told so, once, rather
/// than left watching monsters that never move.
pub struct MindsPlugin;

impl Plugin for MindsPlugin {
    fn build(&self, app: &mut App) {
        use crate::plugin::{DecideSet, PerceiveSet, Turn};
        // The minds may choose an ability, a pickup, a throw, putting on or
        // a use of something carried, so the messages they would write them into
        // exist whether or not the game added abilities, items or throwing.
        // Registering one twice is what `add_message` is built for.
        use crate::app::EngineApp;
        app.init_resource::<MindsRunning>()
            .add_message::<Intent<Use>>()
            .add_message::<Intent<PickUp>>()
            .add_message::<Intent<EquipFromGround>>()
            .add_message::<Intent<Equip>>()
            .add_message::<Intent<Throw>>()
            .add_message::<Intent<UseItem>>()
            .add_message::<Intent<UseItemAt>>()
            .add_message::<MindChose>()
            // A blow a mind decides in a game without combat is refused,
            // not left to hang; combat's own registration is the same one.
            .add_action::<Attack>()
            .add_stream::<MindRng>("MindsPlugin")
            .add_systems(Turn, sense.in_set(DecideSet::Sense))
            .add_systems(Turn, begin_thinking.in_set(PerceiveSet::Begin))
            .add_systems(Turn, perceive_roster.in_set(PerceiveSet::Roster))
            .add_systems(Turn, (sense_moves, sense_rounds, sense_herds, sense_leaders, sense_ways).chain().in_set(PerceiveSet::Annotate))
            .add_systems(Turn, decide_minds.in_set(DecideSet::Minds));
    }

    fn finish(&self, app: &mut App) {
        app.depends_on::<crate::fov::FovPlugin>("MindsPlugin");
    }
}

/// Present while [`MindsPlugin`] is added, so a [`Mind`] spawned without it
/// can say so.
#[derive(Resource, Default)]
struct MindsRunning;

/// Set once a [`Mind`] without [`MindsPlugin`] has been reported, so the
/// report is made once and not per monster.
#[derive(Resource, Default)]
struct ToldMindsAreOff;

/// Reports the first [`Mind`] added to a world with no [`MindsPlugin`].
fn report_mind_without_plugin(mut world: DeferredWorld, _: HookContext) {
    if world.contains_resource::<MindsRunning>() || world.contains_resource::<ToldMindsAreOff>() {
        return;
    }
    world.commands().init_resource::<ToldMindsAreOff>();
    error!("an actor was given a `Mind`, but `MindsPlugin` was not added, so nothing will ever decide its turns; add `MindsPlugin` beside `CombatPlugin`");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::combat::{Armor, CombatPlugin, MeleeAttack};
    use crate::components::{Actor, Blocks};
    use crate::consumable::{Consumable, WhenEmpty};
    use crate::items::{Equipped, GearScore, Inventory, Item, ItemEvent, Wearable};
    use crate::state::EngineState;
    use crate::testing::headless_app;
    use crate::throwing::Throwable;
    use crate::turn::Resolution;
    use crate::turn::Turns;
    use atglyph_core::{DiceRoll, Direction};
    use atglyph_rules::ai::tactics::{Hunt, Idle, MeleeAdjacent, UseCarried};
    use atglyph_rules::damage::DamageKindId;

    fn arena() -> (App, Point, DamageKindId) {
        let mut app = headless_app();
        app.add_plugins((crate::fov::FovPlugin, CombatPlugin, MindsPlugin));
        let start = crate::testing::ground(&mut app);
        let sides = crate::testing::two_sides(&mut app);
        (app, start, sides.kind)
    }

    /// A tactic of the game's own, at the top of the priority list.
    struct Shove;
    impl atglyph_rules::ai::Tactic<Entity> for Shove {
        fn name(&self) -> &'static str {
            "shove"
        }
        fn evaluate(&self, ctx: &mut atglyph_rules::ai::TacticCtx<'_, Entity>) -> Option<Decision<Entity>> {
            ctx.snapshot.enemies.first().map(|e| Decision::own(Shoved(e.id)))
        }
    }

    /// The game's action, which the engine has never heard of, and the
    /// choice a tactic makes of it: one type, two traits.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct Shoved(Entity);
    impl crate::turn::Action for Shoved {}
    impl Choice for Shoved {
        fn name(&self) -> &'static str {
            "shoved"
        }
    }

    #[derive(Resource, Default)]
    struct Shoves(u32);

    fn resolve_shoves(mut intents: MessageReader<Intent<Shoved>>, mut resolution: Resolution, mut count: ResMut<Shoves>) {
        for intent in intents.read() {
            if !resolution.claim(intent.actor) {
                continue;
            }
            count.0 += 1;
            resolution.done(intent.actor, atglyph_core::turn::BASE_ACTION_COST);
        }
    }

    /// A mind keeps the name of the tactic that decided its last turn, so a
    /// panel can say what it is doing and not only whether it has seen you;
    /// a turn no tactic decided keeps nothing.
    #[test]
    fn a_mind_keeps_the_name_of_the_tactic_that_decided_its_turn() {
        let (mut app, start, _) = arena();
        app.init_resource::<Shoves>().add_choice::<Shoved>().add_systems(crate::plugin::Turn, resolve_shoves.in_set(crate::plugin::ResolveSet::Act));
        let (us, them) = (atglyph_rules::FactionId::from_raw(0), atglyph_rules::FactionId::from_raw(1));
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), Health::full(30), Faction(us))).id();
        let shover = app
            .world_mut()
            .spawn((Actor, Blocks, Position(start.offset(1, 0)), Health::full(5), Faction(them), Perception(8), Mind(Arc::new(Brain::new().then(Shove)))))
            .id();
        let idle = app
            .world_mut()
            .spawn((Actor, Blocks, Position(start.offset(-3, 0)), Health::full(5), Faction(them), Perception(8), Mind(Arc::new(Brain::new()))))
            .id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        for _ in 0..6 {
            if app.world().get::<MyTurn>(player).is_some() {
                app.world_mut().write_message(Intent::new(player, Wait));
            }
            app.update();
        }
        assert_eq!(app.world().get::<LastTactic>(shover), Some(&LastTactic(Some("shove"))), "the tactic that decided");
        assert_eq!(app.world().get::<LastTactic>(idle), Some(&LastTactic(None)), "and nothing for a turn no tactic decided");
    }

    /// Two sides of minds and an onlooker: what a watched fight is. Returns
    /// the app, the two fighters, and the clock reading each frame ended on.
    fn watched_fight(pace: crate::turn::WatchPace, frames: usize) -> (App, [Entity; 2], Vec<u32>) {
        let (mut app, start, blunt) = arena();
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(std::time::Duration::from_millis(50))).insert_resource(pace);
        let (us, them) = (atglyph_rules::FactionId::from_raw(0), atglyph_rules::FactionId::from_raw(1));
        app.world_mut().spawn((Player, Position(start), Viewshed::everywhere(), crate::components::RevealsMap));
        let brain = Arc::new(Brain::new().then(MeleeAdjacent).then(Hunt));
        let strong = app
            .world_mut()
            .spawn((Actor, Blocks, Position(start.offset(-3, 0)), Health::full(40), Faction(us), Perception(8), MeleeAttack::new(blunt, DiceRoll::flat(4))))
            .insert(Mind(brain.clone()))
            .id();
        let weak = app
            .world_mut()
            .spawn((Actor, Blocks, Position(start.offset(3, 0)), Health::full(12), Faction(them), Perception(8), MeleeAttack::new(blunt, DiceRoll::flat(2))))
            .insert(Mind(brain))
            .id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        let mut clock = Vec::new();
        for _ in 0..frames {
            app.update();
            clock.push(app.world().resource::<Turns>().now());
        }
        (app, [strong, weak], clock)
    }

    /// Nobody plays: an onlooker is no actor, so the loop waits on no one
    /// and the two sides close and fight until one of them is dead.
    #[test]
    fn two_sides_of_minds_fight_to_the_end_with_nobody_playing() {
        let (app, [strong, weak], _) = watched_fight(crate::turn::WatchPace::unpaced(), 6);
        assert!(app.world().get_entity(weak).is_err() || app.world().get::<Dead>(weak).is_some(), "the weaker side fell");
        let left = app.world().get::<Health>(strong).expect("the stronger still stands");
        assert!(left.current < 40 && left.current > 0, "having been struck on the way: {}", left.current);
    }

    /// The pace decides how many passes a frame runs and nothing a pass
    /// does: the fight watched at four steps a second ends as the fight
    /// run flat out does, only later.
    #[test]
    fn a_watched_fight_ends_the_same_at_any_pace_only_later() {
        let (flat_out, [strong, _], fast) = watched_fight(crate::turn::WatchPace::unpaced(), 6);
        let (paced, [strong_paced, weak_paced], slow) = watched_fight(crate::turn::WatchPace::per_second(400), 400);
        assert!(paced.world().get_entity(weak_paced).is_err() || paced.world().get::<Dead>(weak_paced).is_some(), "the paced fight ended too");
        assert_eq!(
            paced.world().get::<Health>(strong_paced).map(|h| h.current),
            flat_out.world().get::<Health>(strong).map(|h| h.current),
            "with the same wounds on the winner"
        );
        assert_eq!(paced.world().get::<Position>(strong_paced), flat_out.world().get::<Position>(strong), "standing on the same cell");
        // Twenty frames a second at four steps a second is twenty hundredths
        // a frame: after the first second the clock is near four steps, where
        // the unpaced run had long finished.
        assert!((300..=500).contains(&slow[19]), "about four steps in the first second, not {}", slow[19]);
        assert!(fast[0] > slow[19], "which the unpaced run passed in its first frame: {} against {}", fast[0], slow[19]);
    }

    #[test]
    fn a_mind_can_choose_an_action_the_engine_never_heard_of() {
        let (mut app, start, blunt) = arena();
        app.init_resource::<Shoves>().add_choice::<Shoved>().add_systems(crate::plugin::Turn, resolve_shoves.in_set(crate::plugin::ResolveSet::Act));
        let us = atglyph_rules::FactionId::from_raw(0);
        let them = atglyph_rules::FactionId::from_raw(1);
        let player = app
            .world_mut()
            .spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), Health::full(30), Faction(us), MeleeAttack::new(blunt, DiceRoll::flat(1))))
            .id();
        // Shove first, strike second: the game's tactic outranks the
        // engine's, which is what the priority list is for.
        let brain = Arc::new(Brain::new().then(Shove).then(MeleeAdjacent));
        app.world_mut().spawn((
            Actor,
            Blocks,
            Position(start.offset(1, 0)),
            Health::full(5),
            Faction(them),
            Perception(8),
            MeleeAttack::new(blunt, DiceRoll::flat(3)),
            Mind(brain),
        ));
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);

        for _ in 0..6 {
            if app.world().get::<MyTurn>(player).is_some() {
                app.world_mut().write_message(Intent::new(player, Wait));
            }
            app.update();
        }
        assert!(app.world().resource::<Shoves>().0 > 0, "the monster shoved");
        assert_eq!(app.world().get::<Health>(player).unwrap().current, 30, "and never struck, because shoving outranks it");
    }

    #[test]
    fn a_monster_hunts_strikes_and_dies() {
        let (mut app, start, blunt) = arena();
        let us = atglyph_rules::FactionId::from_raw(0);
        let them = atglyph_rules::FactionId::from_raw(1);
        let player = app
            .world_mut()
            .spawn((
                Actor,
                Player,
                Blocks,
                Position(start),
                Viewshed::new(8),
                Health::full(30),
                Faction(us),
                Armor::flat(1),
                MeleeAttack::new(blunt, DiceRoll::flat(50)),
            ))
            .id();
        let brain = Arc::new(Brain::new().then(MeleeAdjacent).then(Hunt));
        let monster = app
            .world_mut()
            .spawn((
                Actor,
                Blocks,
                Position(start.offset(4, 0)),
                Health::full(5),
                Faction(them),
                Perception(8),
                MeleeAttack::new(blunt, DiceRoll::flat(3)),
                Mind(brain),
            ))
            .id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        // The player waits; the monster closes and strikes.
        let mut hits = 0;
        for _ in 0..40 {
            if app.world().get::<MyTurn>(player).is_some() {
                app.world_mut().write_message(Intent::new(player, Wait));
            }
            app.update();
            let hp = app.world().get::<Health>(player).unwrap().current;
            if hp < 30 {
                hits = 30 - hp;
                break;
            }
        }
        assert_eq!(hits, 2, "3 damage minus 1 armor");
        let mpos = app.world().get::<Position>(monster).unwrap().0;
        assert!(geometry::is_adjacent(mpos, start), "the monster closed in: {mpos:?}");
        // The player strikes back and the monster is removed.
        for _ in 0..10 {
            if app.world().get::<MyTurn>(player).is_some() {
                app.world_mut().write_message(Intent::new(player, Attack(monster)));
            }
            app.update();
            if app.world().get_entity(monster).is_err() {
                break;
            }
        }
        assert!(app.world().get_entity(monster).is_err(), "the monster despawned by the end of the frame");
        assert!(!app.world().resource::<Occupancy>().is_occupied(mpos));
        assert!(!app.world().resource::<Turns>().contains(monster));
    }

    /// A mind of a side hostile to the player's, which spares it, never
    /// strikes or shoots the player however long it stands beside or in
    /// sight of it: the player is no foe of its to choose.
    #[test]
    fn a_mind_never_targets_a_side_it_spares() {
        let (mut app, start, blunt) = arena();
        let (us, them) = (atglyph_rules::FactionId::from_raw(0), atglyph_rules::FactionId::from_raw(1));
        let rules = std::mem::take(&mut *app.world_mut().resource_mut::<CombatRules>());
        app.insert_resource(rules.spares(them, us));
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), Health::full(30), Faction(us))).id();
        let brain = Arc::new(Brain::new().then(atglyph_rules::ai::tactics::ShootAtRange::default()).then(MeleeAdjacent).then(Hunt));
        let monsters = [(1, 0), (-4, 0)].map(|(dx, dy)| {
            let at = Position(start.offset(dx, dy));
            let arms = (MeleeAttack::new(blunt, DiceRoll::flat(3)), crate::combat::RangedAttack::new(blunt, DiceRoll::flat(3), 6));
            app.world_mut().spawn((Actor, Blocks, at, Health::full(5), Faction(them), Perception(8), arms, Mind(brain.clone()))).id()
        });
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        for _ in 0..20 {
            if app.world().get::<MyTurn>(player).is_some() {
                app.world_mut().write_message(Intent::new(player, Wait));
            }
            app.update();
        }
        assert_eq!(app.world().get::<Health>(player).unwrap().current, 30, "never struck or shot");
        for monster in monsters {
            let last = app.world().get::<LastTactic>(monster).and_then(|t| t.0);
            assert!(!matches!(last, Some("melee_adjacent" | "shoot_at_range" | "hunt")), "nor chosen as a target: {last:?}");
        }
    }

    /// The player, and a mind of `brain`, on the player's side or the other,
    /// five cells east of it among blocking props at `props` round it.
    fn among_props(brain: Brain<Entity>, ours: bool, props: &[(i32, i32)]) -> (App, Entity, Entity, Point) {
        let (mut app, start, _) = arena();
        let sides = crate::testing::two_sides(&mut app);
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), Health::full(30), Faction(sides.ours))).id();
        let at = start.offset(5, 0);
        for (dx, dy) in props {
            app.world_mut().spawn((crate::props::Prop, Blocks, Position(at.offset(*dx, *dy))));
        }
        let side = if ours { sides.ours } else { sides.theirs };
        let mind = app.world_mut().spawn((Actor, Blocks, Position(at), Health::full(20), Faction(side), Perception(8), Mind(Arc::new(brain)))).id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        (app, player, mind, start)
    }

    /// The player waits out `turns` turns, and the mind has as many.
    fn waiting(app: &mut App, player: Entity, turns: usize) {
        for _ in 0..turns * 4 {
            if app.world().get::<MyTurn>(player).is_some() {
                app.world_mut().write_message(Intent::new(player, Wait));
            }
            app.update();
        }
    }

    /// A cup of props open on the far side from the player: the straight
    /// way is through its wall, the way round out of its mouth and back.
    const CUP: [(i32, i32); 5] = [(-1, -1), (-1, 0), (-1, 1), (0, -1), (0, 1)];

    /// The player, and a mindless hunter passing `passes` east of it beyond a pane
    /// of glass from the top of the ground to a cell short of its foot, with
    /// a shut gate in the pane level with the player when `door`: the
    /// hunter sees the player through the glass, and the way round is the
    /// length of the ground.
    fn behind_glass(passes: Option<crate::turn::Passes>, door: bool) -> (App, Entity, Entity, Point) {
        let mut app = headless_app();
        app.add_plugins((crate::fov::FovPlugin, CombatPlugin, MindsPlugin));
        let mut tiles = atglyph_grid::TileRegistry::standard();
        let glass = tiles.register(atglyph_grid::TileProps::wall("glass").opaque(false)).unwrap();
        // A shut door that can be seen through, a gate, so the hunter keeps
        // the player in sight all the way.
        let shut = tiles.register(atglyph_grid::TileProps::named("gate").passable(true).blocks_projectiles(true).opens_to("door_open")).unwrap();
        let start = crate::testing::ground_with(&mut app, tiles);
        let sides = crate::testing::two_sides(&mut app);
        let foot = app.world().resource::<WorldMap>().window_tiles().bottom() - 2;
        let pane: Vec<Point> = (1..foot).map(|y| Point::new(start.x + 3, y)).collect();
        crate::testing::lay_tile(&mut app, &pane, glass);
        if door {
            crate::testing::lay_tile(&mut app, &[start.offset(3, 0)], shut);
        }
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(12), Health::full(30), Faction(sides.ours))).id();
        let at = Position(start.offset(6, 3));
        let hunter = app
            .world_mut()
            .spawn((
                Actor,
                Blocks,
                at,
                Health::full(20),
                Faction(sides.theirs),
                Perception(12),
                Intelligence(Wits::MINDLESS),
                Mind(Arc::new(Brain::new().then(Hunt))),
            ))
            .id();
        if let Some(passes) = passes {
            app.world_mut().entity_mut(hunter).insert(passes);
        }
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        (app, player, hunter, start)
    }

    #[test]
    fn a_mind_that_passes_rock_paths_straight_through_it() {
        let solid = crate::turn::Passes { solid: true, shut_doors: false, ..Default::default() };
        let (mut app, player, hunter, start) = behind_glass(Some(solid), false);
        waiting(&mut app, player, 10);
        let at = app.world().get::<Position>(hunter).unwrap().0;
        assert!(geometry::is_adjacent(at, start), "it came through the pane: {at:?} from {start:?}");

        let (mut app, player, hunter, start) = behind_glass(None, false);
        waiting(&mut app, player, 10);
        let at = app.world().get::<Position>(hunter).unwrap().0;
        assert!(geometry::chebyshev(at, start) > 5, "one that passes nothing goes the long way round: {at:?}");
    }

    /// The player swimming in the middle of a five-by-five lake, a mindless
    /// hunter ashore to its east, and how far the nearest shore lies.
    fn hunting_a_swimmer() -> (App, Entity, Entity, Point) {
        let mut app = headless_app();
        app.add_plugins((crate::fov::FovPlugin, CombatPlugin, MindsPlugin));
        let mut tiles = atglyph_grid::TileRegistry::standard();
        let deep = tiles.register(atglyph_grid::TileProps::named("deep").footing(atglyph_grid::Footing::Deep)).unwrap();
        let start = crate::testing::ground_with(&mut app, tiles);
        let sides = crate::testing::two_sides(&mut app);
        let lake: Vec<Point> = GridRect::new(start.x - 2, start.y - 2, 5, 5).cells().collect();
        crate::testing::lay_tile(&mut app, &lake, deep);
        let swims = Passes { deep: true, ..Default::default() };
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(12), Health::full(30), Faction(sides.ours), swims)).id();
        let hunter = app
            .world_mut()
            .spawn((
                Actor,
                Blocks,
                Position(start.offset(6, 0)),
                Health::full(20),
                Faction(sides.theirs),
                Perception(12),
                Intelligence(Wits::MINDLESS),
                Mind(Arc::new(Brain::new().then(Hunt))),
            ))
            .id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        (app, player, hunter, start)
    }

    #[test]
    fn a_land_monster_hunting_a_swimmer_waits_at_the_nearest_shore() {
        let (mut app, player, hunter, start) = hunting_a_swimmer();
        let before = app.world().resource::<crate::turn::Turns>().turn_number();
        waiting(&mut app, player, 12);
        let at = app.world().get::<Position>(hunter).unwrap().0;
        assert_eq!(app.world().resource::<WorldMap>().footing(at), atglyph_grid::Footing::Ground, "it stayed out of the water: {at:?}");
        assert_eq!(geometry::chebyshev(at, start), 3, "on the shore nearest its prey: {at:?} from {start:?}");
        assert!(app.world().resource::<crate::turn::Turns>().turn_number() > before + 5, "and the turns went on passing");
    }

    #[test]
    fn a_mind_that_passes_shut_doors_walks_through_one_and_leaves_it_shut() {
        let doors = crate::turn::Passes { solid: false, shut_doors: true, ..Default::default() };
        let (mut app, player, hunter, start) = behind_glass(Some(doors), true);
        let shut = app.world().resource::<WorldMap>().tile(start.offset(3, 0));
        waiting(&mut app, player, 10);
        let at = app.world().get::<Position>(hunter).unwrap().0;
        assert!(geometry::is_adjacent(at, start), "it came through the door: {at:?} from {start:?}");
        assert_eq!(app.world().resource::<WorldMap>().tile(start.offset(3, 0)), shut, "and the door is still shut");

        let (mut app, player, hunter, start) = behind_glass(None, true);
        waiting(&mut app, player, 10);
        let at = app.world().get::<Position>(hunter).unwrap().0;
        assert!(geometry::chebyshev(at, start) > 5, "a mindless one that passes nothing cannot open it: {at:?}");
    }

    #[test]
    fn a_hunter_cupped_in_blocking_props_walks_out_of_the_cup_and_round_to_its_prey() {
        let (mut app, player, hunter, start) = among_props(Brain::new().then(Hunt), false, &CUP);
        waiting(&mut app, player, 12);
        let at = app.world().get::<Position>(hunter).unwrap().0;
        assert!(geometry::is_adjacent(at, start), "it walked round the props to the player, not into them: {at:?} from {start:?}");
    }

    #[test]
    fn a_hunter_ringed_by_props_waits_and_comes_out_the_turn_one_is_taken_away() {
        let ring: Vec<(i32, i32)> = Direction::ALL.iter().map(|d| (d.offset().x, d.offset().y)).collect();
        let (mut app, player, hunter, start) = among_props(Brain::new().then(Hunt), false, &ring);
        waiting(&mut app, player, 4);
        let shut = app.world().get::<Position>(hunter).unwrap().0;
        assert_eq!(shut, start.offset(5, 0), "nowhere to go");
        // The east prop, away from the player: a hunter on a stale field,
        // with every prop still a wall in it, falls back on the steps
        // toward its prey, west, and never finds this way out.
        let east = shut.offset(1, 0);
        let mut props = app.world_mut().query_filtered::<(Entity, &Position), With<crate::props::Prop>>();
        let gone = props.iter(app.world()).find(|(_, p)| p.0 == east).map(|(e, _)| e).unwrap();
        app.world_mut().despawn(gone);
        waiting(&mut app, player, 2);
        assert_ne!(app.world().get::<Position>(hunter).unwrap().0, shut, "it was out within two turns");
        waiting(&mut app, player, 10);
        let at = app.world().get::<Position>(hunter).unwrap().0;
        assert!(geometry::is_adjacent(at, start), "it came out where the prop stood: {at:?} from {start:?}");
    }

    #[test]
    fn a_follower_cupped_in_blocking_props_walks_out_of_the_cup_and_round_to_keep_up() {
        let (mut app, player, follower, start) = among_props(Brain::new().then(atglyph_rules::ai::tactics::Keep::allies(1, 1)), true, &CUP);
        waiting(&mut app, player, 12);
        let at = app.world().get::<Position>(follower).unwrap().0;
        assert!(geometry::is_adjacent(at, start), "it walked round the props, measuring its gap on foot: {at:?} from {start:?}");
    }

    /// The player, a hunter of `wits` six cells east, and a line of traps
    /// across the straight way between them, shown or `hidden`; in a
    /// corridor one cell wide when `walled`, where there is no way round.
    /// Every cell the hunter stood on as it closed, and the traps.
    fn past_traps(wits: Wits, hidden: bool, walled: bool) -> (Vec<Point>, Vec<Point>, Point) {
        let (mut app, start, _) = arena();
        let sides = crate::testing::two_sides(&mut app);
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), Health::full(30), Faction(sides.ours))).id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        if walled {
            let wall = atglyph_grid::TileRegistry::standard().expect("wall");
            let mut map = app.world_mut().resource_mut::<WorldMap>();
            for dx in -1..=7 {
                map.set_tile(start.offset(dx, -1), wall);
                map.set_tile(start.offset(dx, 1), wall);
            }
        }
        let traps: Vec<Point> = if walled { vec![start.offset(3, 0)] } else { (-1..=1).map(|dy| start.offset(3, dy)).collect() };
        let trigger = crate::effects::Trigger {
            on: crate::effects::TriggerKinds::ENTERED,
            area: atglyph_rules::ability::EffectArea::Here,
            fires: None,
            effects: Arc::new(crate::effects::Effects::default()),
            look: None,
            every: None,
            targeting: None,
            asks: None,
            struck: false,
        };
        for at in &traps {
            let mut trap = app.world_mut().spawn((crate::props::Prop, Position(*at), crate::effects::Triggers(vec![trigger.clone()])));
            if hidden {
                trap.insert(crate::props::Hidden { spot: 0 });
            }
        }
        let hunter = app
            .world_mut()
            .spawn((
                Actor,
                Blocks,
                Position(start.offset(6, 0)),
                Health::full(20),
                Faction(sides.theirs),
                Perception(8),
                Intelligence(wits),
                Mind(Arc::new(Brain::new().then(Hunt))),
            ))
            .id();
        let mut walked = Vec::new();
        for _ in 0..60 {
            if app.world().get::<MyTurn>(player).is_some() {
                app.world_mut().write_message(Intent::new(player, Wait));
            }
            app.update();
            walked.push(app.world().get::<Position>(hunter).unwrap().0);
        }
        (walked, traps, start)
    }

    #[test]
    fn a_wary_mind_walks_round_a_trap_it_can_see_and_a_beast_walks_over_it() {
        let (walked, traps, start) = past_traps(Wits::SAPIENT, false, false);
        assert!(walked.iter().all(|p| !traps.contains(p)), "a sapient mind went round the traps: {walked:?}");
        assert!(geometry::is_adjacent(*walked.last().unwrap(), start), "and reached the player");
        let (walked, traps, _) = past_traps(Wits::ANIMAL, false, false);
        assert!(walked.iter().any(|p| traps.contains(p)), "a beast took the straight way over them: {walked:?}");
    }

    #[test]
    fn a_wary_mind_walks_over_a_trap_nobody_has_spotted_and_one_with_no_way_round() {
        let (walked, traps, _) = past_traps(Wits::SAPIENT, true, false);
        assert!(walked.iter().any(|p| traps.contains(p)), "a hidden trap is open floor to it: {walked:?}");
        let (walked, traps, start) = past_traps(Wits::SAPIENT, false, true);
        assert!(walked.iter().any(|p| traps.contains(p)), "in a corridor it crosses the one trap there is: {walked:?}");
        assert!(geometry::is_adjacent(*walked.last().unwrap(), start), "rather than standing behind it for good");
    }

    /// A wary follower in a corridor one cell wide, a shown trap between
    /// it and the leader it keeps within three of, two steps off: the walk
    /// is two, not the twelve the trap's price makes the field, so it rests
    /// where it is rather than closing over the trap.
    #[test]
    fn a_wary_follower_within_its_distance_of_its_leader_rests_behind_a_trap_between_them() {
        let (mut app, start, _) = arena();
        let sides = crate::testing::two_sides(&mut app);
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), Health::full(30), Faction(sides.ours))).id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        let wall = atglyph_grid::TileRegistry::standard().expect("wall");
        {
            let mut map = app.world_mut().resource_mut::<WorldMap>();
            for dx in -1..=4 {
                map.set_tile(start.offset(dx, -1), wall);
                map.set_tile(start.offset(dx, 1), wall);
            }
        }
        let trigger = crate::effects::Trigger {
            on: crate::effects::TriggerKinds::ENTERED,
            area: atglyph_rules::ability::EffectArea::Here,
            fires: None,
            effects: Arc::new(crate::effects::Effects::default()),
            look: None,
            every: None,
            targeting: None,
            asks: None,
            struck: false,
        };
        let trap = start.offset(1, 0);
        app.world_mut().spawn((crate::props::Prop, Position(trap), crate::effects::Triggers(vec![trigger])));
        let keeps = Mind(Arc::new(Brain::new().then(atglyph_rules::ai::tactics::Keep::leader(3, 1))));
        let follower = app
            .world_mut()
            .spawn((
                Actor,
                Blocks,
                Position(start.offset(2, 0)),
                Health::full(20),
                Faction(sides.ours),
                Perception(8),
                Intelligence(Wits::SAPIENT),
                keeps,
                Leader(player),
            ))
            .id();
        waiting(&mut app, player, 6);
        assert_eq!(app.world().get::<Position>(follower).unwrap().0, start.offset(2, 0), "two steps is within three: it stays off the trap");
    }

    /// In a running game, a pass in which only actors move keeps every
    /// field made before it, and one in which a blocking prop is put down
    /// throws them away: a field marked before the hunter walks is still
    /// there after it has walked, and gone once a prop stands.
    #[test]
    fn a_running_game_keeps_its_fields_while_only_actors_move_and_drops_them_when_a_prop_stands() {
        let (mut app, player, hunter, start) = among_props(Brain::new().then(Hunt), false, &[]);
        waiting(&mut app, player, 1);
        let marked = (vec![Point::new(-99, -99)], MovementProfile::default(), false, false, false, Passes::default());
        app.world_mut()
            .resource_mut::<FlowFields>()
            .fields
            .insert(marked.clone(), Flooded { map: DijkstraMap::new(atglyph_core::GridRect::new(0, 0, 1, 1)), over: atglyph_core::GridRect::new(0, 0, 1, 1) });
        let before = app.world().get::<Position>(hunter).unwrap().0;
        waiting(&mut app, player, 2);
        assert_ne!(app.world().get::<Position>(hunter).unwrap().0, before, "the hunter walked");
        assert!(app.world().resource::<FlowFields>().fields.get(&marked).is_some(), "and the field made before it was kept");
        app.world_mut().spawn((crate::props::Prop, Blocks, Position(start.offset(0, 3))));
        waiting(&mut app, player, 1);
        assert!(app.world().resource::<FlowFields>().fields.get(&marked).is_none(), "a prop stood, and it was thrown away");
    }

    #[test]
    fn an_actor_stepping_throws_no_field_away_and_something_standing_that_goes_does() {
        let mut fields = FlowFields::default();
        fields.see_standing(vec![Point::new(3, 3)]);
        fields.fields.insert(
            (vec![Point::ZERO], MovementProfile::default(), false, false, false, Passes::default()),
            Flooded { map: DijkstraMap::new(atglyph_core::GridRect::new(0, 0, 1, 1)), over: atglyph_core::GridRect::new(0, 0, 1, 1) },
        );
        fields.see_standing(vec![Point::new(3, 3)]);
        let held = (vec![Point::ZERO], MovementProfile::default(), false, false, false, Passes::default());
        assert!(fields.fields.get(&held).is_some(), "the same cells stand: the field is kept");
        fields.see_standing(Vec::new());
        assert!(fields.fields.get(&held).is_none(), "what stood is gone: the field is thrown away");
    }

    /// The player behind a ring of wall with one gate in it, a gate that can
    /// be seen through and, opened, `shuts` by itself or not, and a monster
    /// of `wits` outside it hunting.
    fn behind_a_gate(wits: Wits, shuts: bool) -> (App, Entity, Entity, Point, atglyph_grid::TileRegistry) {
        let mut app = headless_app();
        app.add_plugins((crate::fov::FovPlugin, CombatPlugin, MindsPlugin));
        let mut tiles = atglyph_grid::TileRegistry::standard();
        tiles.register(atglyph_grid::TileProps::named("gate").passable(true).opens_to("gate_open")).unwrap();
        let open = atglyph_grid::TileProps::floor("gate_open").closes_to("gate");
        tiles.register(if shuts { open.shuts() } else { open }).unwrap();
        let start = crate::testing::ground_with(&mut app, tiles.clone());
        let sides = crate::testing::two_sides(&mut app);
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
                MeleeAttack::new(sides.kind, DiceRoll::flat(1)),
            ))
            .id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        let gate = start.offset(3, 0);
        {
            let mut map = app.world_mut().resource_mut::<WorldMap>();
            for dy in -3..=3 {
                for dx in -3..=3 {
                    let p = start.offset(dx, dy);
                    if geometry::chebyshev(p, start) == 3 {
                        map.set_tile(p, if p == gate { tiles.expect("gate") } else { tiles.expect("wall") });
                    }
                }
            }
        }
        let monster = app
            .world_mut()
            .spawn((
                Actor,
                Blocks,
                Position(start.offset(6, 0)),
                Health::full(20),
                Faction(sides.theirs),
                Perception(8),
                MeleeAttack::new(sides.kind, DiceRoll::flat(3)),
                Mind(Arc::new(Brain::new().then(MeleeAdjacent).then(Hunt))),
                Intelligence(wits),
            ))
            .id();
        for _ in 0..40 {
            if app.world().get::<MyTurn>(player).is_some() {
                app.world_mut().write_message(Intent::new(player, Wait));
            }
            app.update();
        }
        (app, player, monster, gate, tiles)
    }

    #[test]
    fn a_mind_that_works_doors_comes_through_a_gate_an_animal_cannot() {
        let (app, player, monster, gate, tiles) = behind_a_gate(Wits::SAPIENT, false);
        assert_eq!(app.world().resource::<WorldMap>().tile(gate), Some(tiles.expect("gate_open")), "it opened the gate");
        assert!(app.world().get::<Health>(player).unwrap().current < 30, "and came through to strike");

        let (app, player, monster_outside, gate, tiles) = behind_a_gate(Wits::ANIMAL, false);
        assert_eq!(app.world().resource::<WorldMap>().tile(gate), Some(tiles.expect("gate")), "the gate held");
        assert_eq!(app.world().get::<Health>(player).unwrap().current, 30, "and nothing reached the player");
        let outside = app.world().get::<Position>(monster_outside).unwrap().0;
        let start = app.world().get::<Position>(player).unwrap().0;
        assert!(geometry::chebyshev(outside, start) > 3, "it waits outside the ring: {outside:?}");
        let _ = monster;
    }

    /// A gate that shuts by itself is opened, stood in on the next action
    /// and left, and only then shuts, behind the mind that came through.
    #[test]
    fn a_mind_opens_a_door_that_shuts_steps_through_and_it_shuts_behind_it() {
        let (app, player, monster, gate, tiles) = behind_a_gate(Wits::SAPIENT, true);
        assert!(app.world().get::<Health>(player).unwrap().current < 30, "it came through to strike");
        let inside = app.world().get::<Position>(monster).unwrap().0;
        let start = app.world().get::<Position>(player).unwrap().0;
        assert!(geometry::chebyshev(inside, start) < 3, "and stands inside the ring: {inside:?}");
        assert_eq!(app.world().resource::<WorldMap>().tile(gate), Some(tiles.expect("gate")), "the gate shut behind it");
    }

    /// Every `Open` anyone wrote, by who.
    #[derive(Resource, Default)]
    struct Tried(Vec<Entity>);

    fn tried(mut opens: MessageReader<Intent<Open>>, mut seen: ResMut<Tried>) {
        seen.0.extend(opens.read().map(|i| i.actor));
    }

    /// The player in a place, behind a ring of wall whose one gate a place
    /// joined `join`, and a door-working monster outside it hunting.
    fn behind_a_place_gate(join: atglyph_mapgen::Join) -> (App, Entity, Entity, Point, atglyph_grid::TileRegistry) {
        use atglyph_mapgen::{BaseContext, Opening};
        let mut app = headless_app();
        app.add_plugins((crate::fov::FovPlugin, CombatPlugin, MindsPlugin));
        app.init_resource::<Tried>().add_systems(PostUpdate, tried);
        let mut tiles = atglyph_grid::TileRegistry::standard();
        tiles.register(atglyph_grid::TileProps::named("gate").passable(true).opens_to("gate_open")).unwrap();
        tiles.register(atglyph_grid::TileProps::floor("gate_open").closes_to("gate")).unwrap();
        let (wall, floor) = (tiles.expect("wall"), tiles.expect("floor"));
        let mut ctx = BaseContext::blank(20, 11, tiles.clone(), floor);
        let start = Point::new(6, 5);
        let gate = start.offset(3, 0);
        for p in ctx.terrain().bounds().cells() {
            let edge = p.x == 0 || p.y == 0 || p.x == 19 || p.y == 10;
            if edge || (geometry::chebyshev(p, start) == 3 && p != gate) {
                ctx.terrain_mut().set(p, wall);
            }
        }
        ctx.terrain_mut().set(gate, tiles.expect("gate"));
        ctx.emit(Opening { cells: vec![gate], facing: Direction::East, areas: (0, 1), join });
        ctx.emit(atglyph_mapgen::passes::StartPoint(start));
        let place = MapId(1);
        let mut world = WorldMap::new(tiles.tables());
        world.install_place(place, crate::places::PlaceBuild::from_context(ctx).unwrap());
        world.switch_to(place);
        app.insert_resource(world);
        let sides = crate::testing::two_sides(&mut app);
        let player = app
            .world_mut()
            .spawn((
                Actor,
                Player,
                Blocks,
                Position(start),
                OnMap(place),
                Viewshed::new(8),
                Health::full(30),
                Faction(sides.ours),
                MeleeAttack::new(sides.kind, DiceRoll::flat(1)),
            ))
            .id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        let monster = app
            .world_mut()
            .spawn((
                Actor,
                Blocks,
                Position(start.offset(8, 0)),
                OnMap(place),
                Health::full(20),
                Faction(sides.theirs),
                Perception(8),
                MeleeAttack::new(sides.kind, DiceRoll::flat(3)),
                Mind(Arc::new(Brain::new().then(MeleeAdjacent).then(Hunt))),
                Intelligence(Wits::SAPIENT),
            ))
            .id();
        for _ in 0..40 {
            if app.world().get::<MyTurn>(player).is_some() {
                app.world_mut().write_message(Intent::new(player, Wait));
            }
            app.update();
        }
        (app, player, monster, gate, tiles)
    }

    /// The gate a door-working mind comes through when it is a plain door
    /// is a wall to it when the place locked it: it never walks up to try,
    /// so it is never refused there.
    #[test]
    fn a_door_working_mind_never_routes_through_a_locked_door() {
        let (app, player, _, gate, tiles) = behind_a_place_gate(atglyph_mapgen::Join::Door);
        assert_eq!(app.world().resource::<WorldMap>().tile(gate), Some(tiles.expect("gate_open")), "unlocked, it opened the gate");
        assert!(app.world().get::<Health>(player).unwrap().current < 30, "and came through to strike");

        let (mut app, player, monster, gate, tiles) = behind_a_place_gate(atglyph_mapgen::Join::Locked(5));
        assert_eq!(app.world().resource::<WorldMap>().tile(gate), Some(tiles.expect("gate")), "locked, the gate held");
        assert!(!app.world().resource::<Tried>().0.contains(&monster), "and it never tried the lock");
        let map = app.world().resource::<WorldMap>();
        let (view, beyond) = (map.opening_view(), map.to_local(gate.offset(1, 0)).unwrap());
        let mut flood = atglyph_grid::DijkstraMap::covering(&view);
        flood.build(&view, [map.to_local(gate.offset(-1, 0)).unwrap()], atglyph_grid::PathRules::default());
        assert_eq!(flood.value(beyond), None, "the opening view does not route through the lock");
        let epoch = map.cost_epoch();
        app.world_mut().resource_mut::<WorldMap>().unlock(MapId(1), gate);
        assert!(app.world().resource::<WorldMap>().cost_epoch() > epoch, "taking a lock off moves the cost epoch, so fields are built again");
        assert_eq!(app.world().get::<Health>(player).unwrap().current, 30, "and nothing reached the player");
    }

    #[test]
    fn a_mind_with_a_ranged_attack_of_its_own_shoots_in_a_game_with_combat_and_minds_but_no_items() {
        use crate::combat::RangedAttack;
        use atglyph_rules::ai::tactics::ShootAtRange;
        let mut app = headless_app();
        app.add_plugins((crate::fov::FovPlugin, CombatPlugin, MindsPlugin));
        let start = crate::testing::ground(&mut app);
        let sides = crate::testing::two_sides(&mut app);
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), Health::full(30), Faction(sides.ours))).id();
        // Built with its gun, and nothing in its brain but shooting: without
        // its reach it would only ever wait.
        app.world_mut().spawn((
            Actor,
            Blocks,
            Position(start.offset(4, 0)),
            Health::full(10),
            Faction(sides.theirs),
            Perception(8),
            RangedAttack::new(sides.kind, DiceRoll::flat(2), 6),
            Mind(Arc::new(Brain::new().then(ShootAtRange::default()))),
        ));
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        for _ in 0..6 {
            if app.world().get::<MyTurn>(player).is_some() {
                app.world_mut().write_message(Intent::new(player, Wait));
            }
            app.update();
        }
        assert!(app.world().get::<Health>(player).unwrap().current < 30, "it shot the player from four tiles off");
    }

    /// A thrower with nothing in hand, a knife a step away and the player six
    /// off, run for a dozen turns of the player waiting.
    fn with_a_knife_in_reach(wits: Wits) -> (App, Entity, Entity) {
        knife_scene(wits, Some(6), None)
    }

    /// As [`with_a_knife_in_reach`], the knife flying `range`, or its
    /// thrower's reach for `None`, and every thrower reaching `reach`, if
    /// throws reach at all.
    fn knife_scene(wits: Wits, range: Option<i32>, reach: Option<i32>) -> (App, Entity, Entity) {
        let (app, player, knife, _) = knife_scene_with(wits, range, reach, false, &[]);
        (app, player, knife)
    }

    /// As [`knife_scene`], the knife between them
    /// [`LeftAlone`](crate::items::LeftAlone) when `alone`, and a knife more
    /// lying `dx` steps from the player for each of `spare`, left alone where
    /// it says so; the entities of those knives in the order given.
    fn knife_scene_with(wits: Wits, range: Option<i32>, reach: Option<i32>, alone: bool, spare: &[(i32, bool)]) -> (App, Entity, Entity, Vec<Entity>) {
        use atglyph_rules::ai::tactics::{Scavenge, ThrowAtRange};
        let mut app = headless_app();
        app.add_plugins((crate::fov::FovPlugin, CombatPlugin, MindsPlugin, crate::items::ItemsPlugin, crate::throwing::ThrowingPlugin));
        let start = crate::testing::ground(&mut app);
        let sides = crate::testing::two_sides(&mut app);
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
                MeleeAttack::new(sides.kind, DiceRoll::flat(1)),
            ))
            .id();
        if let Some(base) = reach {
            app.world_mut().resource_mut::<crate::combat::CombatRules>().reach = Some(crate::combat::ThrowReach { base, stat: None });
        }
        let knife = app.world_mut().spawn((Item, Position(start.offset(5, 0)), Throwable::new(range, Some((sides.kind, DiceRoll::flat(4)))))).id();
        if alone {
            app.world_mut().entity_mut(knife).insert(crate::items::LeftAlone);
        }
        let spares: Vec<Entity> = spare
            .iter()
            .map(|(dx, alone)| {
                let spare = app.world_mut().spawn((Item, Position(start.offset(*dx, 0)), Throwable::new(range, Some((sides.kind, DiceRoll::flat(4)))))).id();
                if *alone {
                    app.world_mut().entity_mut(spare).insert(crate::items::LeftAlone);
                }
                spare
            })
            .collect();
        app.world_mut().spawn((
            Actor,
            Blocks,
            Position(start.offset(6, 0)),
            Health::full(10),
            Faction(sides.theirs),
            Perception(8),
            Inventory::default(),
            Mind(Arc::new(Brain::new().then(MeleeAdjacent).then(ThrowAtRange::default()).then(Scavenge { reach: 3, uses: false }))),
            Intelligence(wits),
        ));
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        for _ in 0..12 {
            if app.world().get::<MyTurn>(player).is_some() {
                app.world_mut().write_message(Intent::new(player, Wait));
            }
            app.update();
        }
        (app, player, knife, spares)
    }

    /// A knife beside the scavenger that is left alone is passed over for
    /// an ordinary one further off, and is where it lay at the end, never
    /// taken up with it where they lie together.
    #[test]
    fn a_scavenger_passes_over_a_thing_left_alone_for_an_ordinary_one_further_off() {
        // The knife a step off is left alone; one three steps off is not, and
        // another left alone lies on its cell, which a pick-up there takes
        // whole unless the scavenger is told what to leave.
        let (app, player, near, spares) = knife_scene_with(Wits::SAPIENT, Some(6), None, true, &[(9, false), (9, true)]);
        let start = app.world().get::<Position>(player).unwrap().0;
        let [far, far_alone] = spares[..] else { unreachable!() };
        assert_eq!(app.world().get::<Position>(near).map(|p| p.0), Some(start.offset(5, 0)), "the one beside it was left where it lay");
        assert_eq!(app.world().get::<Position>(far_alone).map(|p| p.0), Some(start.offset(9, 0)), "and so was the one lying with the ordinary one");
        assert!(app.world().get::<Position>(far).is_none(), "the ordinary one was fetched, and is carried now");
    }

    #[test]
    fn a_sapient_mind_fetches_a_knife_it_sees_and_throws_it_where_an_animal_walks_past() {
        let (app, player, knife) = with_a_knife_in_reach(Wits::SAPIENT);
        assert_eq!(app.world().get::<Health>(player).unwrap().current, 26, "it took the knife up and threw it");
        let at_player = app.world().get::<Position>(player).unwrap().0;
        assert_eq!(app.world().get::<Position>(knife).map(|p| p.0), Some(at_player), "and the knife lies at the player's feet");

        let (app, player, knife) = with_a_knife_in_reach(Wits::ANIMAL);
        assert_eq!(app.world().get::<Health>(player).unwrap().current, 30, "an animal has no use for a knife");
        let start = app.world().get::<Position>(player).unwrap().0;
        assert_eq!(app.world().get::<Position>(knife).map(|p| p.0), Some(start.offset(5, 0)), "which lies where it lay");
    }

    /// A thrower wielding a knife it could throw, and carrying `spares`
    /// more, a [`Trader`](crate::trade::Trader) when it `trades`, with the
    /// player four off, run for a dozen turns of the player waiting: the
    /// player, and the knife in its hand.
    fn wielding_a_knife(spares: usize, trades: bool) -> (App, Entity, Entity) {
        use atglyph_rules::ai::tactics::ThrowAtRange;
        use atglyph_rules::{EquipShape, Equipment, SlotId};
        let (mut app, start, _) = arena();
        app.add_plugins((crate::items::ItemsPlugin, crate::throwing::ThrowingPlugin));
        let sides = crate::testing::two_sides(&mut app);
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), Health::full(30), Faction(sides.ours))).id();
        let hand = EquipShape::in_slot(SlotId::from_raw(0));
        let knife = || (Item, Throwable::new(Some(6), Some((sides.kind, DiceRoll::flat(4)))));
        let held = app.world_mut().spawn((knife(), Wearable(hand.clone()))).id();
        let mut bag = vec![held];
        bag.extend((0..spares).map(|_| app.world_mut().spawn(knife()).id()));
        let mut worn = Equipment::with_slot_count(1);
        worn.equip(held, &hand).unwrap();
        let thrower = app
            .world_mut()
            .spawn((
                Actor,
                Blocks,
                Position(start.offset(4, 0)),
                Health::full(10),
                Faction(sides.theirs),
                Perception(8),
                Inventory { items: bag },
                Equipped(worn),
                Mind(Arc::new(Brain::new().then(ThrowAtRange::default()))),
                Intelligence(Wits::SAPIENT),
            ))
            .id();
        if trades {
            app.world_mut().entity_mut(thrower).insert(crate::trade::Trader::default());
        }
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        for _ in 0..12 {
            if app.world().get::<MyTurn>(player).is_some() {
                app.world_mut().write_message(Intent::new(player, Wait));
            }
            app.update();
        }
        (app, player, held)
    }

    /// What a mind wields is what it fights with, not a thing to throw: it
    /// throws only the spares it carries, as a DCSS monster throws only
    /// its missiles, and never the blade in its hand.
    #[test]
    fn a_mind_throws_the_spare_knives_it_carries_and_never_the_one_in_its_hand() {
        let (app, player, held) = wielding_a_knife(0, false);
        assert_eq!(app.world().get::<Health>(player).unwrap().current, 30, "nothing was thrown");
        assert!(app.world().get::<Position>(held).is_none(), "the knife it holds never left its hand");

        let (app, player, held) = wielding_a_knife(1, false);
        assert_eq!(app.world().get::<Health>(player).unwrap().current, 26, "it threw its spare");
        assert!(app.world().get::<Position>(held).is_none(), "and kept the one it holds");
    }

    /// What a trader carries and does not wear is its stock, for sale and
    /// not its own: it throws none of it, however many spare knives it has
    /// on its shelves, and still fights with the one in its hand.
    #[test]
    fn a_trader_never_throws_its_stock() {
        let (mut app, player, held) = wielding_a_knife(3, true);
        let trader = {
            let mut q = app.world_mut().query_filtered::<Entity, With<crate::trade::Trader>>();
            q.single(app.world()).expect("one trader")
        };
        assert_eq!(app.world().get::<Health>(player).unwrap().current, 30, "it threw nothing of its stock");
        assert!(app.world().get::<Position>(held).is_none(), "nor the knife it holds");
        assert_eq!(app.world().get::<Inventory>(trader).unwrap().items.len(), 4, "its stock is all there");
    }

    /// A thrower carrying one knife, [`LeftAlone`](crate::items::LeftAlone)
    /// when `alone`, with the player four off and in its range, run for a
    /// dozen turns of the player waiting: the player, and the knife.
    fn carrying_a_knife(alone: bool) -> (App, Entity, Entity) {
        use atglyph_rules::ai::tactics::ThrowAtRange;
        let (mut app, start, _) = arena();
        app.add_plugins((crate::items::ItemsPlugin, crate::throwing::ThrowingPlugin));
        let sides = crate::testing::two_sides(&mut app);
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), Health::full(30), Faction(sides.ours))).id();
        let knife = app.world_mut().spawn((Item, Throwable::new(Some(6), Some((sides.kind, DiceRoll::flat(4)))))).id();
        if alone {
            app.world_mut().entity_mut(knife).insert(crate::items::LeftAlone);
        }
        app.world_mut().spawn((
            Actor,
            Blocks,
            Position(start.offset(4, 0)),
            Health::full(10),
            Faction(sides.theirs),
            Perception(8),
            Inventory { items: vec![knife] },
            Mind(Arc::new(Brain::new().then(ThrowAtRange::default()))),
            Intelligence(Wits::SAPIENT),
        ));
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        for _ in 0..12 {
            if app.world().get::<MyTurn>(player).is_some() {
                app.world_mut().write_message(Intent::new(player, Wait));
            }
            app.update();
        }
        (app, player, knife)
    }

    /// What a mind is told to leave alone it does not throw, even carried
    /// with a target in range, where the same knife not so marked is thrown.
    #[test]
    fn a_mind_carrying_a_thing_left_alone_never_throws_it_at_a_target_in_range() {
        let (app, player, knife) = carrying_a_knife(false);
        assert_eq!(app.world().get::<Health>(player).unwrap().current, 26, "an ordinary knife is thrown");
        assert!(app.world().get::<Position>(knife).is_some(), "and lies where it came down");

        let (app, player, knife) = carrying_a_knife(true);
        assert_eq!(app.world().get::<Health>(player).unwrap().current, 30, "the one left alone never was");
        assert!(app.world().get::<Position>(knife).is_none(), "and is still carried");
    }

    #[test]
    fn a_mind_counts_a_rangeless_missile_by_its_own_reach() {
        let (app, player, _) = knife_scene(Wits::SAPIENT, None, Some(6));
        assert_eq!(app.world().get::<Health>(player).unwrap().current, 26, "it reaches six, so the knife was worth taking and throwing");
        let (app, player, _) = knife_scene(Wits::SAPIENT, None, None);
        assert_eq!(app.world().get::<Health>(player).unwrap().current, 30, "with no reach the knife flies nowhere, and is never thrown");
    }

    #[test]
    fn a_mind_that_equips_puts_on_better_gear_it_finds_and_leaves_worse_alone() {
        use atglyph_rules::ai::tactics::Scavenge;
        use atglyph_rules::{EquipShape, Equipment, SlotId};
        let (mut app, start, _) = arena();
        app.add_plugins(crate::items::ItemsPlugin);
        let sides = crate::testing::two_sides(&mut app);
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), Health::full(30), Faction(sides.ours))).id();
        let hand = EquipShape::in_slot(SlotId::from_raw(0));
        let old = app.world_mut().spawn((Item, Wearable(hand.clone()), GearScore(1))).id();
        let better = app.world_mut().spawn((Item, Position(start.offset(4, 0)), Wearable(hand.clone()), GearScore(3))).id();
        let worse = app.world_mut().spawn((Item, Position(start.offset(2, 0)), Wearable(hand.clone()), GearScore(0))).id();
        let mut worn = Equipment::with_slot_count(1);
        worn.equip(old, &hand).unwrap();
        let marine = app
            .world_mut()
            .spawn((
                Actor,
                Blocks,
                Position(start.offset(3, 0)),
                Health::full(10),
                Faction(sides.theirs),
                Perception(8),
                Inventory { items: vec![old] },
                Equipped(worn),
                Mind(Arc::new(Brain::new().then(Scavenge { reach: 3, uses: false }))),
                Intelligence(Wits::SAPIENT),
            ))
            .id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        for _ in 0..8 {
            if app.world().get::<MyTurn>(player).is_some() {
                app.world_mut().write_message(Intent::new(player, Wait));
            }
            app.update();
        }
        let w = app.world();
        assert_eq!(w.get::<Equipped>(marine).unwrap().in_slot(SlotId::from_raw(0)), Some(better), "it put on the better one");
        assert!(w.get::<Inventory>(marine).unwrap().contains(old), "and kept the old one in its bag");
        assert_eq!(w.get::<Position>(worse).map(|p| p.0), Some(start.offset(2, 0)), "and left the worse one lying");
    }

    /// A mind weighs a thing as it would be worn: a dagger worth two behind
    /// the sword it strikes with is put in the free hand beside a plain
    /// sword, and left lying beside a versatile one, worth ten more while
    /// that hand is free.
    #[test]
    fn a_mind_weighs_a_thing_as_it_would_be_worn_beside_what_it_strikes_with() {
        use atglyph_rules::ai::tactics::Scavenge;
        use atglyph_rules::{EquipShape, Equipment, SlotId};
        for versatile in [false, true] {
            let (mut app, start, kind) = arena();
            app.add_plugins(crate::items::ItemsPlugin);
            let sides = crate::testing::two_sides(&mut app);
            let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), Health::full(30), Faction(sides.ours))).id();
            let (right, left) = (SlotId::from_raw(0), SlotId::from_raw(1));
            let blow = MeleeAttack::new(kind, atglyph_core::DiceRoll::new(1, 4));
            let sword = app.world_mut().spawn((Item, Wearable(EquipShape::in_slot(right)), GearScore(45), blow)).id();
            if versatile {
                app.world_mut().entity_mut(sword).insert(crate::items::WhileFreeScore { slot: left, more: 10 });
            }
            let at = start.offset(4, 0);
            let dagger = app
                .world_mut()
                .spawn((Item, Position(at), Wearable(EquipShape::in_any([right, left])), GearScore(25), crate::items::BesideScore(2), blow))
                .id();
            let mut worn = Equipment::with_slot_count(2);
            worn.equip(sword, &EquipShape::in_slot(right)).unwrap();
            let marine = app
                .world_mut()
                .spawn((
                    Actor,
                    Blocks,
                    Position(start.offset(3, 0)),
                    Health::full(10),
                    Faction(sides.theirs),
                    Perception(8),
                    Inventory { items: vec![sword] },
                    Equipped(worn),
                    Mind(Arc::new(Brain::new().then(Scavenge { reach: 3, uses: false }))),
                    Intelligence(Wits::SAPIENT),
                ))
                .id();
            app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
            for _ in 0..8 {
                if app.world().get::<MyTurn>(player).is_some() {
                    app.world_mut().write_message(Intent::new(player, Wait));
                }
                app.update();
            }
            let w = app.world();
            if versatile {
                assert_eq!(w.get::<Position>(dagger).map(|p| p.0), Some(at), "beside the versatile sword it is left lying");
            } else {
                assert_eq!(w.get::<Equipped>(marine).unwrap().in_slot(left), Some(dagger), "beside the plain sword it goes in the free hand");
            }
        }
    }

    /// Better gear is worth nothing to a mind whose slot holds a thing that
    /// will not come off, by the rule the resolver equips by, so it leaves
    /// the gear lying rather than spending its turns being refused.
    #[test]
    fn a_mind_wants_nothing_that_would_push_off_a_stuck_thing() {
        use atglyph_rules::ai::tactics::Scavenge;
        use atglyph_rules::{EquipShape, Equipment, SlotId};
        let (mut app, start, _) = arena();
        app.add_plugins(crate::items::ItemsPlugin);
        let sides = crate::testing::two_sides(&mut app);
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), Health::full(30), Faction(sides.ours))).id();
        let hand = EquipShape::in_slot(SlotId::from_raw(0));
        let old = app.world_mut().spawn((Item, Wearable(hand.clone()), GearScore(1), crate::items::Stuck)).id();
        let better = app.world_mut().spawn((Item, Position(start.offset(4, 0)), Wearable(hand.clone()), GearScore(3))).id();
        let mut worn = Equipment::with_slot_count(1);
        worn.equip(old, &hand).unwrap();
        let marine = app
            .world_mut()
            .spawn((
                Actor,
                Blocks,
                Position(start.offset(3, 0)),
                Health::full(10),
                Faction(sides.theirs),
                Perception(8),
                Inventory { items: vec![old] },
                Equipped(worn),
                Mind(Arc::new(Brain::new().then(Scavenge { reach: 3, uses: false }))),
                Intelligence(Wits::SAPIENT),
            ))
            .id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        for _ in 0..8 {
            if app.world().get::<MyTurn>(player).is_some() {
                app.world_mut().write_message(Intent::new(player, Wait));
            }
            app.update();
        }
        let w = app.world();
        assert_eq!(w.get::<Equipped>(marine).unwrap().in_slot(SlotId::from_raw(0)), Some(old), "the stuck one stayed on");
        assert_eq!(w.get::<Position>(better).map(|p| p.0), Some(start.offset(4, 0)), "and the better one was left lying");
        assert_eq!(w.get::<Position>(marine).map(|p| p.0), Some(start.offset(3, 0)), "where it never went to try");
    }

    /// A mind whose own blow is worth five does not trade it for a worn
    /// blow worth three, which it would strike with in its place, and does
    /// put on one worth eight: a thing with a blow is weighed against the
    /// blow it replaces as well as against what it displaces.
    #[test]
    fn a_mind_puts_on_a_blow_only_when_it_beats_the_blow_of_its_own() {
        use atglyph_rules::ai::tactics::Scavenge;
        use atglyph_rules::{EquipShape, Equipment, SlotId};
        let (mut app, start, kind) = arena();
        app.add_plugins(crate::items::ItemsPlugin);
        let sides = crate::testing::two_sides(&mut app);
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), Health::full(30), Faction(sides.ours))).id();
        let hand = EquipShape::in_slot(SlotId::from_raw(0));
        let striking = |worth: i32| (Item, Wearable(hand.clone()), GearScore(worth), MeleeAttack::new(kind, atglyph_core::DiceRoll::new(1, 4)));
        let lighter = app.world_mut().spawn((striking(3), Position(start.offset(2, 0)))).id();
        let heavier = app.world_mut().spawn((striking(8), Position(start.offset(4, 0)))).id();
        let wearer = app
            .world_mut()
            .spawn((
                (Actor, Blocks, Position(start.offset(3, 0)), Health::full(10), Faction(sides.theirs), Perception(8)),
                (Inventory::default(), Equipped(Equipment::with_slot_count(1)), crate::items::OwnBlowScore(5)),
                (Mind(Arc::new(Brain::new().then(Scavenge { reach: 3, uses: false }))), Intelligence(Wits::SAPIENT)),
            ))
            .id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        for _ in 0..8 {
            if app.world().get::<MyTurn>(player).is_some() {
                app.world_mut().write_message(Intent::new(player, Wait));
            }
            app.update();
        }
        let w = app.world();
        assert_eq!(w.get::<Equipped>(wearer).unwrap().in_slot(SlotId::from_raw(0)), Some(heavier), "it put on the heavier blow");
        assert_eq!(w.get::<Position>(lighter).map(|p| p.0), Some(start.offset(2, 0)), "and left the lighter one, worse than its own, lying");
    }

    /// A mind that adds its own blow to a worn one gives nothing up by
    /// putting a blade on, however much its own blow is worth: one worth
    /// fifty wearing nothing puts on a blade worth ten.
    #[test]
    fn a_mind_that_adds_its_own_blow_puts_on_a_blade_worth_less_than_its_own_blow() {
        use atglyph_rules::ai::tactics::Scavenge;
        use atglyph_rules::{EquipShape, Equipment, SlotId};
        let (mut app, start, kind) = arena();
        app.add_plugins(crate::items::ItemsPlugin);
        let sides = crate::testing::two_sides(&mut app);
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), Health::full(30), Faction(sides.ours))).id();
        let hand = EquipShape::in_slot(SlotId::from_raw(0));
        let blade = app
            .world_mut()
            .spawn((Item, Wearable(hand), GearScore(10), MeleeAttack::new(kind, atglyph_core::DiceRoll::new(1, 4)), Position(start.offset(2, 0))))
            .id();
        let wearer = app
            .world_mut()
            .spawn((
                (Actor, Blocks, Position(start.offset(3, 0)), Health::full(10), Faction(sides.theirs), Perception(8)),
                (Inventory::default(), Equipped(Equipment::with_slot_count(1)), crate::items::OwnBlowScore(50), crate::combat::AddsOwnBlow),
                (Mind(Arc::new(Brain::new().then(Scavenge { reach: 3, uses: false }))), Intelligence(Wits::SAPIENT)),
            ))
            .id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        for _ in 0..8 {
            if app.world().get::<MyTurn>(player).is_some() {
                app.world_mut().write_message(Intent::new(player, Wait));
            }
            app.update();
        }
        assert_eq!(app.world().get::<Equipped>(wearer).unwrap().in_slot(SlotId::from_raw(0)), Some(blade), "it picked the blade up and put it on");
    }

    /// Mends six on its user where it stands.
    const MENDS: &str = r#"[(on: "use", effects: [(kind: "Mend", args: (roll: "6"))])]"#;

    /// A bolt reaching six that strikes four, at a foe.
    const ROD: &str = r#"[(on: "use", targeting: (mode: Bolt(range: 6)), effects: [(kind: "Harm", args: (kind: "kinetic", roll: "4"))])]"#;

    /// An arena with items, their charges and the engine's effects, the two
    /// sides, and a player of thirty at `start`.
    fn stocked() -> (App, Entity, Point, crate::testing::TwoSides) {
        stocked_foreseeing(false)
    }

    /// [`stocked`], and with `foreseeing` abilities too, none of them
    /// known, so what a use would do is foreseen as a game with abilities
    /// foresees it.
    fn stocked_foreseeing(foreseeing: bool) -> (App, Entity, Point, crate::testing::TwoSides) {
        use crate::app::EngineApp;
        let (mut app, start, _) = arena();
        app.add_plugins((crate::items::ItemsPlugin, crate::effects::EffectsPlugin));
        app.add_engine_effects();
        if foreseeing {
            let abilities = {
                let world = app.world();
                let names = world.resource::<crate::registries::Registries>().names();
                crate::ability::Abilities::load("[]", world.resource::<crate::effects::EffectKinds>(), &names).expect("no abilities load")
            };
            app.add_plugins(crate::ability::AbilitiesPlugin).insert_resource(abilities);
        }
        let sides = crate::testing::two_sides(&mut app);
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), Health::full(30), Faction(sides.ours))).id();
        (app, player, start, sides)
    }

    /// A thing doing `triggers`, with three charges kept when spent.
    fn thing(app: &mut App, triggers: &str) -> Entity {
        use crate::effects::{EffectKinds, TriggerKinds, Triggers};
        let specs: Vec<atglyph_rules::TriggerSpec> = atglyph_rules::Names::new().load_list(triggers).expect("the triggers parse");
        let built = {
            let world = app.world();
            let names = world.resource::<crate::registries::Registries>().names();
            Triggers::build(&specs, &[], world.resource::<TriggerKinds>(), world.resource::<EffectKinds>(), &names).expect("the triggers build")
        };
        app.world_mut().spawn((Item, built, Consumable::new(3, WhenEmpty::Kept))).id()
    }

    /// Plays `frames` frames of the player waiting, and returns every item
    /// event they wrote.
    fn wait_out(app: &mut App, player: Entity, frames: usize) -> Vec<ItemEvent> {
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        let mut events = Vec::new();
        for _ in 0..frames {
            if app.world().get::<MyTurn>(player).is_some() {
                app.world_mut().write_message(Intent::new(player, Wait));
            }
            app.update();
            events.extend(app.world_mut().resource_mut::<Messages<ItemEvent>>().drain());
        }
        events
    }

    /// A mind at `at` on `side`, at `hp` of twenty with `wits`, carrying
    /// `things`, whose brain is nothing but `tactic`.
    fn carrier(
        app: &mut App,
        at: Point,
        side: atglyph_rules::FactionId,
        hp: i32,
        wits: Wits,
        things: Vec<Entity>,
        tactic: impl atglyph_rules::ai::Tactic<Entity> + 'static,
    ) -> Entity {
        app.world_mut()
            .spawn((
                (Actor, Blocks, Position(at), Health { current: hp, max: 20 }, Faction(side), Perception(10)),
                (Inventory { items: things }, Mind(Arc::new(Brain::new().then(tactic))), Intelligence(wits)),
            ))
            .id()
    }

    /// A mind hurt past its share mends with what it carries, through the
    /// resolver the player's use goes through: reported as a use, for a
    /// charge, and once whole enough it keeps the rest. Above its share, or
    /// without the wits to use things, it keeps all of it.
    #[test]
    fn a_hurt_mind_mends_with_what_it_carries_once_hurt_past_its_share() {
        let mended = |hp: i32, wits: Wits| {
            let (mut app, player, start, sides) = stocked();
            let draught = thing(&mut app, MENDS);
            let mind = carrier(&mut app, start.offset(4, 0), sides.theirs, hp, wits, vec![draught], UseCarried::default());
            let used = wait_out(&mut app, player, 6).into_iter().filter(|e| *e == ItemEvent::Used { actor: mind, item: draught }).count();
            (used, app.world().get::<Health>(mind).unwrap().current, app.world().get::<Consumable>(draught).unwrap().left)
        };
        assert_eq!(mended(10, Wits::SAPIENT), (1, 16, 2), "at half it mends, once, and at sixteen of twenty it keeps the rest");
        assert_eq!(mended(11, Wits::SAPIENT), (0, 11, 3), "above half it keeps all of it");
        assert_eq!(mended(10, Wits::SAPIENT.without(Wits::USES)), (0, 10, 3), "as it does without the wits to use things, however hurt");
    }

    /// A trader's stock is for sale, not for its own use: hurt past its
    /// share, it keeps a draught it carries to sell, and mends with one it
    /// wears, which is its own.
    #[test]
    fn a_trader_never_uses_its_stock_but_uses_what_it_wears() {
        let mended = |worn: bool| {
            let (mut app, player, start, sides) = stocked();
            let draught = thing(&mut app, MENDS);
            let mind = carrier(&mut app, start.offset(4, 0), sides.theirs, 10, Wits::SAPIENT, vec![draught], UseCarried::default());
            app.world_mut().entity_mut(mind).insert(crate::trade::Trader::default());
            if worn {
                let neck = atglyph_rules::EquipShape::in_slot(atglyph_rules::SlotId::from_raw(0));
                let mut on = atglyph_rules::Equipment::with_slot_count(1);
                on.equip(draught, &neck).unwrap();
                app.world_mut().entity_mut(draught).insert(Wearable(neck));
                app.world_mut().entity_mut(mind).insert(Equipped(on));
            }
            let used = wait_out(&mut app, player, 6).into_iter().filter(|e| *e == ItemEvent::Used { actor: mind, item: draught }).count();
            (used, app.world().get::<Health>(mind).unwrap().current)
        };
        assert_eq!(mended(false), (0, 10), "it keeps the draught it sells");
        assert_eq!(mended(true), (1, 16), "and mends with the one it wears");
    }

    /// A mind points what it carries at a foe in its reach, through the
    /// resolver the player's use goes through: each bolt lands on the
    /// player for a charge, until the rod is empty and it stops, as the
    /// player's own empty rod would be refused. Past its reach it is never
    /// pointed, nor by a mind without the wits to use things.
    #[test]
    fn a_mind_points_what_it_carries_at_a_foe_in_its_reach_until_it_is_empty() {
        let zapped_with = |triggers: &str, dx: i32, wits: Wits| {
            let (mut app, player, start, sides) = stocked();
            let rod = thing(&mut app, triggers);
            let mind = carrier(&mut app, start.offset(dx, 0), sides.theirs, 20, wits, vec![rod], UseCarried::default());
            let used = wait_out(&mut app, player, 8).into_iter().filter(|e| *e == ItemEvent::Used { actor: mind, item: rod }).count();
            (used, app.world().get::<Health>(player).unwrap().current, app.world().get::<Consumable>(rod).unwrap().left)
        };
        let zapped = |dx: i32, wits: Wits| zapped_with(ROD, dx, wits);
        assert_eq!(zapped(3, Wits::SAPIENT), (3, 18, 0), "three bolts of four, and none from the empty rod");
        assert_eq!(zapped(8, Wits::SAPIENT), (0, 30, 3), "eight off, past a reach of six");
        assert_eq!(zapped(3, Wits::SAPIENT.without(Wits::USES)), (0, 30, 3), "without the wits to use things");
        // A beam runs on past where it was pointed but for whoever stands
        // there, which the mind's reckoning stops it at as the resolver's does.
        let beam = r#"[(on: "use", targeting: (mode: Beam(range: 6)), effects: [(kind: "Harm", args: (kind: "kinetic", roll: "4"))])]"#;
        assert_eq!(zapped_with(beam, 3, Wits::SAPIENT), (3, 18, 0), "a beam is pointed at a foe nearer than its reach");
    }

    /// A tactic that only listens, keeping what its mind was told it
    /// carries.
    struct Listens(Arc<std::sync::Mutex<Vec<atglyph_rules::UseView<Entity>>>>);

    impl atglyph_rules::ai::Tactic<Entity> for Listens {
        fn name(&self) -> &'static str {
            "listens"
        }
        fn evaluate(&self, ctx: &mut atglyph_rules::ai::TacticCtx<'_, Entity>) -> Option<Decision<Entity>> {
            *self.0.lock().expect("one listener") = ctx.snapshot.uses.clone();
            None
        }
    }

    /// A mind is told of what it carries that the resolver would let it
    /// use, as one that knows what it carries: what mends and what is
    /// pointed, each as what it is, and not a thing empty though the player
    /// has not learnt so, one worn to be used and not worn, one used on
    /// another thing, or one with no use at all. A mind without the wits to
    /// use things is told of none. It is hurt, so the draught would mend it:
    /// a use on itself that would act on nothing is taken out before it is told.
    #[test]
    fn a_mind_is_told_of_what_it_may_use_as_one_that_knows_what_it_carries() {
        let told = |wits: Wits| {
            let (mut app, player, start, sides) = stocked();
            let (draught, rod, empty, ring) = (thing(&mut app, MENDS), thing(&mut app, ROD), thing(&mut app, ROD), thing(&mut app, MENDS));
            app.world_mut().entity_mut(empty).insert((Consumable { left: 0, ..Consumable::new(3, WhenEmpty::Kept) }, crate::items::Unknown));
            app.world_mut().entity_mut(ring).insert(Wearable(atglyph_rules::EquipShape::in_slot(atglyph_rules::SlotId::from_raw(0))));
            let polish = thing(&mut app, r#"[(on: "use", asks: (prompt: "On which?"), effects: [(kind: "Mend", args: (roll: "1"))])]"#);
            let crust = app.world_mut().spawn(Item).id();
            let heard = Arc::new(std::sync::Mutex::new(Vec::new()));
            carrier(&mut app, start.offset(4, 0), sides.theirs, 15, wits, vec![draught, rod, empty, ring, polish, crust], Listens(heard.clone()));
            wait_out(&mut app, player, 3);
            let told = heard.lock().expect("one listener").clone();
            (told, draught, rod)
        };
        let (carried, draught, rod) = told(Wits::SAPIENT);
        let bolt = atglyph_rules::Targeting { mode: atglyph_grid::TargetMode::Bolt { range: 6 }, aim: atglyph_rules::Aim::Foe, sight: true };
        let expected = vec![atglyph_rules::UseView::thing(draught, None, true), atglyph_rules::UseView::thing(rod, Some(bolt), false)];
        assert_eq!(carried, expected, "the draught and the rod, and nothing else");
        assert!(told(Wits::SAPIENT.without(Wits::USES)).0.is_empty(), "and nothing without the wits to use things");
    }

    /// A tactic that only listens, keeping what its mind wanted of the
    /// distance from its foes.
    struct Wishes(Arc<std::sync::Mutex<Option<atglyph_rules::ai::Wanted>>>);

    impl atglyph_rules::ai::Tactic<Entity> for Wishes {
        fn name(&self) -> &'static str {
            "wishes"
        }
        fn evaluate(&self, ctx: &mut atglyph_rules::ai::TacticCtx<'_, Entity>) -> Option<Decision<Entity>> {
            *self.0.lock().expect("one listener") = Some(ctx.snapshot.wanted);
            None
        }
    }

    /// A mind is told what distance it wants from its foes: its brain's
    /// band while it is whole, and away once its health is at or under its
    /// flight.
    #[test]
    fn a_mind_is_told_the_distance_it_wanted_from_its_brain_and_health() {
        use atglyph_rules::ai::tactics::FleeWhenHurt;
        use atglyph_rules::ai::{Band, Wanted};
        let wanted = |hp: i32| {
            let (mut app, player, start, sides) = stocked();
            let heard = Arc::new(std::sync::Mutex::new(None));
            let brain = Brain::new().then(Wishes(heard.clone())).then(FleeWhenHurt { at_pct: 50, within: 20 }).then(MeleeAdjacent);
            app.world_mut().spawn((
                (Actor, Blocks, Position(start.offset(4, 0)), Health { current: hp, max: 20 }, Faction(sides.theirs), Perception(10)),
                (Mind(Arc::new(brain)), Intelligence(Wits::SAPIENT)),
            ));
            wait_out(&mut app, player, 3);
            *heard.lock().expect("one listener")
        };
        assert_eq!(wanted(20), Some(Wanted::Within(Band { near: 1, far: 1 })));
        assert_eq!(wanted(8), Some(Wanted::Away));
    }

    /// A tactic that points what it is handed where it is told, one use a
    /// turn, whatever its footprint would land on: a mind that aims badly,
    /// to see what the resolver makes of it.
    struct PointsAsTold(std::sync::Mutex<std::collections::VecDeque<(Entity, Point)>>);

    impl atglyph_rules::ai::Tactic<Entity> for PointsAsTold {
        fn name(&self) -> &'static str {
            "points_as_told"
        }
        fn evaluate(&self, _: &mut atglyph_rules::ai::TacticCtx<'_, Entity>) -> Option<Decision<Entity>> {
            let (item, at) = self.0.lock().expect("one pointer").pop_front()?;
            Some(Decision::UseItemAt { item, at })
        }
    }

    /// `Unknown` is the player's ignorance and not the carrier's: a mind is
    /// refused a thing not yet known for all its true targeting and its
    /// charges say, as for a thing known, where the player's own use of it
    /// would be made. Pointed past its reach, or empty, the mind's rod is
    /// refused for nothing spent; pointed in reach, it lands on the player
    /// as the player's own would land.
    #[test]
    fn a_mind_is_refused_a_thing_not_yet_known_for_what_it_truly_is() {
        let (mut app, player, start, sides) = stocked();
        let (rod, empty) = (thing(&mut app, ROD), thing(&mut app, ROD));
        app.world_mut().entity_mut(empty).insert(Consumable { left: 0, ..Consumable::new(3, WhenEmpty::Kept) });
        for rod in [rod, empty] {
            app.world_mut().entity_mut(rod).insert(crate::items::Unknown);
        }
        let told = [(rod, start.offset(3, 9)), (empty, start), (rod, start)];
        let mind = carrier(&mut app, start.offset(3, 0), sides.theirs, 20, Wits::SAPIENT, vec![rod, empty], PointsAsTold(std::sync::Mutex::new(told.into())));
        let used: Vec<ItemEvent> = wait_out(&mut app, player, 6).into_iter().filter(|e| matches!(e, ItemEvent::Used { .. })).collect();
        assert_eq!(used, vec![ItemEvent::Used { actor: mind, item: rod }], "nine off, past a reach of six, and empty, both refused; in reach, used");
        assert_eq!(app.world().get::<Health>(player).unwrap().current, 26, "the one bolt landed on the player");
        assert_eq!(app.world().get::<Consumable>(rod).unwrap().left, 2, "for the one charge");
    }

    /// A mind weighing what it carries decides on a snapshot, and what it
    /// chose may be gone before the resolver reads the choice: the rod is
    /// despawned between the decision and its resolution. The resolver
    /// refuses the stale use as it refuses any use of a thing not carried,
    /// with no panic, no charge, and no harm done to the player.
    #[test]
    fn a_carried_use_spent_before_it_lands_is_refused_for_free() {
        use crate::plugin::{Turn, TurnSet};
        use atglyph_rules::ai::tactics::UseAbility;

        /// Takes the rod away once the mind has chosen to point it.
        fn take_the_rod(mut commands: Commands, things: Query<Entity, With<crate::items::Item>>) {
            for item in &things {
                commands.entity(item).despawn();
            }
        }
        let (mut app, player, start, sides) = stocked();
        app.add_systems(
            Turn,
            take_the_rod.after(TurnSet::Decide).before(TurnSet::Resolve).run_if(|chosen: Res<Messages<Intent<UseItemAt>>>| !chosen.is_empty()),
        );
        let rod = thing(&mut app, ROD);
        let mind = carrier(&mut app, start.offset(3, 0), sides.theirs, 20, Wits::SAPIENT, vec![rod], UseAbility::new(100).with_carried());
        let used = wait_out(&mut app, player, 6).into_iter().filter(|e| matches!(e, ItemEvent::Used { .. })).count();
        assert_eq!(used, 0, "the stale use is refused");
        assert!(app.world().get_entity(rod).is_err(), "the rod was taken, so the mind did choose it");
        assert_eq!(app.world().get::<Health>(player).unwrap().current, 30, "and nothing landed");
        assert!(app.world().get::<Health>(mind).is_some());
    }

    /// A mind that uses and picks things up walks to a rod lying in reach
    /// and takes it, when its scavenging uses things; one that does not,
    /// one that is told to leave the rod alone, and a trader, whose take is
    /// stock and never its own to use, leave it lying. Nor does any walk to
    /// a thing whose use asks for another thing, which it could not choose.
    #[test]
    fn a_mind_that_uses_and_picks_up_walks_to_a_usable_thing_and_takes_it() {
        use atglyph_rules::ai::tactics::Scavenge;
        let fetch_of = |triggers: &str, uses: bool, left_alone: bool, trades: bool| {
            let (mut app, player, start, sides) = stocked();
            let rod = thing(&mut app, triggers);
            app.world_mut().entity_mut(rod).insert(Position(start.offset(5, 0)));
            if left_alone {
                app.world_mut().entity_mut(rod).insert(crate::items::LeftAlone);
            }
            let mind = carrier(&mut app, start.offset(3, 0), sides.theirs, 20, Wits::SAPIENT, vec![], Scavenge { reach: 5, uses });
            if trades {
                app.world_mut().entity_mut(mind).insert(crate::trade::Trader::default());
            }
            wait_out(&mut app, player, 8);
            app.world().get::<Inventory>(mind).unwrap().items.contains(&rod)
        };
        let fetch = |uses: bool, left_alone: bool, trades: bool| fetch_of(ROD, uses, left_alone, trades);
        assert!(fetch(true, false, false), "it walked to the rod and took it");
        assert!(!fetch(false, false, false), "a scavenger that does not use things leaves it");
        assert!(!fetch(true, true, false), "and so does one told to leave it alone");
        assert!(!fetch(true, false, true), "and a trader");
        let polish = r#"[(on: "use", asks: (prompt: "On which?"), effects: [(kind: "Mend", args: (roll: "1"))])]"#;
        assert!(!fetch_of(polish, true, false, false), "and a thing whose use asks for another is left lying");
    }

    /// A thing that carries its user six cells, at most, to a cell on the
    /// ground.
    const BLINK: &str = r#"[(on: "use", targeting: (mode: Bolt(range: 6), aim: Ground), effects: [(kind: "Teleport")])]"#;

    /// A mind `off` cells east of the player at `hp` of twenty, carrying a
    /// blink and weighing it before `then`, and where it stood after its
    /// first turn, with whether that turn was the blink.
    fn blinks(off: i32, hp: i32, then: impl FnOnce(Brain<Entity>) -> Brain<Entity>) -> (Point, Point, bool) {
        blinks_in(false, off, hp, then)
    }

    /// [`blinks`], in a game with abilities when `abilities`, none of them
    /// known.
    fn blinks_in(abilities: bool, off: i32, hp: i32, then: impl FnOnce(Brain<Entity>) -> Brain<Entity>) -> (Point, Point, bool) {
        let blinked = blinks_seeing(abilities, 10, 0, off, hp, then);
        assert!(blinked.pointed.iter().all(|(_, seen)| *seen), "every cell it pointed at was in its sight");
        let (start, at, used) = (blinked.start, blinked.at, blinked.used);
        assert!(used || at != start.offset(off, 0), "the mind never moved");
        (start, at, used)
    }

    /// How a blinking mind's turns went: where the player stood, where the
    /// mind stood after its first turn that moved it or blinked, whether
    /// that turn was the blink, and every cell it pointed the blink at,
    /// with whether it saw that cell as it chose.
    struct Blinked {
        start: Point,
        at: Point,
        used: bool,
        pointed: Vec<(Point, bool)>,
    }

    /// Every cell a mind pointed a carried use at, with whether its own
    /// sight held that cell as it chose.
    #[derive(Resource, Default)]
    struct Pointed(Vec<(Point, bool)>);

    /// Notes each pointed use a mind chose, between its choice and the
    /// resolver's answer.
    fn note_pointed(mut pointed: ResMut<Pointed>, mut chosen: bevy::ecs::message::MessageReader<Intent<UseItemAt>>, sight: Query<&Viewshed>) {
        for intent in chosen.read() {
            let seen = sight.get(intent.actor).is_ok_and(|v| v.can_see(intent.action.at));
            pointed.0.push((intent.action.at, seen));
        }
    }

    /// [`blinks_in`] for a mind seeing `perception` cells, in a run of
    /// `seed`, played for up to eight turns.
    fn blinks_seeing(abilities: bool, perception: i32, seed: u64, off: i32, hp: i32, then: impl FnOnce(Brain<Entity>) -> Brain<Entity>) -> Blinked {
        use crate::plugin::{Turn, TurnSet};
        use atglyph_rules::ai::tactics::UseAbility;
        let (mut app, player, start, sides) = stocked_foreseeing(abilities);
        app.insert_resource(crate::seed::Seed(atglyph_core::RunSeed(seed)));
        app.init_resource::<Pointed>().add_systems(Turn, note_pointed.after(TurnSet::Decide).before(TurnSet::Resolve));
        let blink = thing(&mut app, BLINK);
        let brain = then(Brain::new().then(UseAbility::new(100).with_carried()));
        let mind = app
            .world_mut()
            .spawn((
                (Actor, Blocks, Position(start.offset(off, 0)), Health { current: hp, max: 20 }, Faction(sides.theirs), Perception(perception)),
                (Inventory { items: vec![blink] }, Mind(Arc::new(brain)), Intelligence(Wits::SAPIENT)),
            ))
            .id();
        let from = start.offset(off, 0);
        let (mut at, mut used) = (from, false);
        for _ in 0..8 {
            used = wait_out(&mut app, player, 1).contains(&ItemEvent::Used { actor: mind, item: blink });
            at = app.world().get::<Position>(mind).unwrap().0;
            if used || at != from {
                break;
            }
        }
        let pointed = std::mem::take(&mut app.world_mut().resource_mut::<Pointed>().0);
        Blinked { start, at, used, pointed }
    }

    /// A brawler with a foe five off, past a step, blinks to its side,
    /// stopping short of the body, in a game with no abilities, where only
    /// what it carries is foreseen, as in one with them.
    #[test]
    fn a_melee_mind_blinks_toward_a_foe_it_cannot_reach_this_turn() {
        for abilities in [false, true] {
            let (start, at, used) = blinks_in(abilities, 5, 20, |b| b.then(MeleeAdjacent).then(Hunt));
            assert!(used, "it blinked, abilities {abilities}");
            assert_eq!(at, start.offset(1, 0), "to the foe's side, abilities {abilities}");
        }
    }

    /// Two off, a step reaches the foe, and a blink never stands in for one.
    #[test]
    fn a_melee_mind_steps_rather_than_blinks_when_a_step_reaches() {
        let (start, at, used) = blinks(2, 20, |b| b.then(MeleeAdjacent).then(Hunt));
        assert!(!used, "it did not blink");
        assert_eq!(at, start.offset(1, 0), "it stepped");
    }

    /// A keeper caught beside its foe blinks back out into its band, four
    /// to eight off, which no step would reach.
    #[test]
    fn a_keeping_mind_blinks_back_into_its_band() {
        use atglyph_rules::ai::tactics::{Gap, Keep, Station};
        let keep = Keep { on: Station::Enemies, keep_within: 8, no_closer_than: 4, gap: Gap::Crow, watch: false, gains_only: false };
        let (start, at, used) = blinks(1, 20, |b| b.then(keep));
        assert!(used, "it blinked");
        assert_eq!(at, start.offset(7, 0), "six cells straight away");
    }

    /// A brawler hurt past its flight blinks away as far as it reaches.
    #[test]
    fn a_fleeing_mind_blinks_away() {
        use atglyph_rules::ai::tactics::FleeWhenHurt;
        let (start, at, used) = blinks(2, 4, |b| b.then(FleeWhenHurt { at_pct: 50, within: 20 }).then(MeleeAdjacent));
        assert!(used, "it blinked");
        assert_eq!(at, start.offset(8, 0), "six cells straight away");
    }

    /// A runner that sees three cells blinks away only as far as it sees,
    /// since the resolver refuses a blink pointed at a cell out of its
    /// sight, and a refused one costs the turn it would choose again.
    #[test]
    fn a_fleeing_mind_that_sees_little_blinks_no_farther_than_it_sees() {
        use atglyph_rules::ai::tactics::FleeWhenHurt;
        let blinked = blinks_seeing(false, 3, 0, 2, 4, |b| b.then(FleeWhenHurt { at_pct: 50, within: 20 }).then(MeleeAdjacent));
        assert_eq!(blinked.pointed.iter().filter(|(_, seen)| !seen).count(), 0, "never pointed out of its sight: {:?}", blinked.pointed);
        assert!(blinked.used, "it blinked");
        assert_eq!(blinked.at, blinked.start.offset(5, 0), "three cells straight away, as far as it sees");
    }

    /// Whatever a blinking mind wants, however far it sees and whatever
    /// its run, it never points the blink at a cell out of its sight, which
    /// the resolver would refuse, and with its foe in sight its first turn
    /// moves it or blinks.
    #[test]
    fn a_blinking_mind_never_points_out_of_its_sight() {
        use atglyph_rules::ai::tactics::{FleeWhenHurt, Gap, Keep, Station};
        let keep = Keep { on: Station::Enemies, keep_within: 8, no_closer_than: 4, gap: Gap::Crow, watch: false, gains_only: false };
        for seed in 0..2 {
            for perception in [2, 3, 5] {
                let flees = blinks_seeing(false, perception, seed, 2, 4, |b| b.then(FleeWhenHurt { at_pct: 50, within: 20 }).then(MeleeAdjacent));
                let keeps = blinks_seeing(false, perception, seed, 1, 20, |b| b.then(keep));
                let closes = blinks_seeing(false, perception, seed, 5, 20, |b| b.then(MeleeAdjacent).then(Hunt));
                for (what, blinked, off) in [("runner", flees, 2), ("keeper", keeps, 1), ("brawler", closes, 5)] {
                    let case = format!("{what}, seeing {perception}, seed {seed}");
                    assert!(blinked.pointed.iter().all(|(_, seen)| *seen), "{case}: pointed out of its sight: {:?}", blinked.pointed);
                    // A foe out of its sight it neither saw nor heard of, and
                    // so it has no cause to move.
                    let sees_foe = off <= perception;
                    assert!(!sees_foe || blinked.used || blinked.at != blinked.start.offset(off, 0), "{case}: never moved");
                }
            }
        }
    }

    #[test]
    fn a_mind_spawned_without_the_plugin_is_reported_once() {
        let mut without = headless_app();
        without.add_plugins((crate::fov::FovPlugin, CombatPlugin));
        without.world_mut().spawn(Mind(Arc::new(Brain::new())));
        without.world_mut().spawn(Mind(Arc::new(Brain::new())));
        without.update();
        assert!(without.world().contains_resource::<ToldMindsAreOff>(), "a mind nothing will run is reported");

        let mut with = headless_app();
        with.add_plugins((crate::fov::FovPlugin, CombatPlugin, MindsPlugin));
        with.world_mut().spawn(Mind(Arc::new(Brain::new())));
        with.update();
        assert!(!with.world().contains_resource::<ToldMindsAreOff>(), "and one the plugin runs is not");
    }

    /// What a game knows and the engine does not reaches the game's own
    /// tactic through the snapshot, by type: a scent laid in
    /// `PerceiveSet::Annotate`, followed by a tactic that reads it, with
    /// no id anywhere and nothing in the minds module edited.
    #[test]
    fn a_games_own_sense_pushed_in_perceive_reaches_its_own_tactic() {
        use crate::plugin::{PerceiveSet, Turn};

        /// Where the game says the thing worth walking to is.
        #[derive(Debug, Clone, Copy)]
        struct Scent(Point);

        /// The game's contributor: every mind smells the same spot.
        fn lay_scent(mut thinking: ResMut<Thinking>, marker: Res<Marker>) {
            let at = marker.0;
            if let Some(snapshot) = thinking.snapshot_mut() {
                snapshot.add_sense(Scent(at));
            }
        }

        #[derive(Resource)]
        struct Marker(Point);

        /// The game's tactic: walk toward the scent.
        struct FollowScent;
        impl atglyph_rules::ai::Tactic<Entity> for FollowScent {
            fn name(&self) -> &'static str {
                "follow_scent"
            }
            fn evaluate(&self, ctx: &mut atglyph_rules::ai::TacticCtx<'_, Entity>) -> Option<Decision<Entity>> {
                let target = ctx.snapshot.sense::<Scent>()?.0;
                let me = ctx.snapshot.me.pos;
                let d = Direction::between(me, target)?;
                let step = me + d.offset();
                (ctx.can_step)(step).then_some(Decision::Step(step))
            }
        }

        let (mut app, start, _) = arena();
        app.insert_resource(Marker(start.offset(-5, 0))).add_systems(Turn, lay_scent.in_set(PerceiveSet::Annotate));
        let player = app
            .world_mut()
            .spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), Health::full(30), Faction(atglyph_rules::FactionId::from_raw(0))))
            .id();
        let sniffer = app
            .world_mut()
            .spawn((
                Actor,
                Blocks,
                Position(start.offset(4, 0)),
                Health::full(5),
                Faction(atglyph_rules::FactionId::from_raw(1)),
                Perception(2),
                Mind(Arc::new(Brain::new().then(FollowScent))),
            ))
            .id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        for _ in 0..4 {
            if app.world().get::<MyTurn>(player).is_some() {
                app.world_mut().write_message(Intent::new(player, Wait));
            }
            app.update();
        }
        let at = app.world().get::<Position>(sniffer).unwrap().0;
        assert!(at.x < start.x + 4, "it walked toward the scent, which only the game knew: {at:?}");
        assert!(app.world().get::<CameFrom>(sniffer).unwrap().0.is_some(), "and remembers where it stepped from");
    }

    /// A mind told to hold a cell walks back to it with nothing better to
    /// do, told where it is by the sense the engine pushes from its
    /// [`Moves`], and then stays on it turn after turn.
    #[test]
    fn a_holding_mind_walks_home_and_stays_there() {
        use atglyph_rules::ai::tactics::Idle;
        let (mut app, start, _) = arena();
        let us = atglyph_rules::FactionId::from_raw(0);
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), Health::full(30), Faction(us))).id();
        let post = start.offset(3, 3);
        let guard = app
            .world_mut()
            .spawn((
                Actor,
                Blocks,
                Position(start.offset(9, 3)),
                Health::full(10),
                Faction(us),
                Mind(Arc::new(Brain::new().then(Idle { chance_pct: 0 }))),
                Moves(Movement::Hold(post)),
            ))
            .id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        // Into play first, so each pass below is one turn of the guard's.
        app.update();
        let mut trail = Vec::new();
        for _ in 0..12 {
            if app.world().get::<MyTurn>(player).is_some() {
                app.world_mut().write_message(Intent::new(player, Wait));
            }
            app.update();
            trail.push(app.world().get::<Position>(guard).unwrap().0);
        }
        assert!(trail[5..].iter().all(|at| *at == post), "home by the sixth turn and on its post since: {trail:?}");
    }

    /// A guard that lost the player searches where it last knew of them
    /// before it goes home: with a trail five cells off its post, offered
    /// the way stealth and hearing offer one, it walks to the trail first,
    /// and once the memory runs out it walks back to its post and stands
    /// there turn after turn.
    #[test]
    fn a_holding_mind_that_lost_the_player_searches_then_returns_to_its_cell_and_stands_there() {
        use crate::plugin::{PerceiveSet, Turn};
        use atglyph_rules::ai::tactics::{Idle, SearchLastKnown};

        /// Where the guard last knew of someone, for how many more of its
        /// turns it remembers.
        #[derive(Resource)]
        struct Memory {
            at: Point,
            turns: u32,
        }

        /// Offers the trail to whichever mind is deciding, the way
        /// stealth offers a lost enemy's last known cell, until it fades.
        fn remember(mut thinking: ResMut<Thinking>, mut memory: ResMut<Memory>) {
            if thinking.actor().is_none() || memory.turns == 0 {
                return;
            }
            memory.turns -= 1;
            let at = memory.at;
            thinking.offer_trail(at, 0);
        }

        let (mut app, start, _) = arena();
        let us = atglyph_rules::FactionId::from_raw(0);
        let post = start.offset(3, 3);
        let trail_at = post.offset(5, 0);
        app.insert_resource(Memory { at: trail_at, turns: 8 }).add_systems(Turn, remember.in_set(PerceiveSet::Annotate));
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), Health::full(30), Faction(us))).id();
        let brain = Brain::new().then(SearchLastKnown).then(Idle { chance_pct: 0 });
        let guard =
            app.world_mut().spawn((Actor, Blocks, Position(post), Health::full(10), Faction(us), Mind(Arc::new(brain)), Moves(Movement::Hold(post)))).id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        // Into play first, so each pass below is one turn of the guard's.
        app.update();
        let mut trail = Vec::new();
        for _ in 0..24 {
            if app.world().get::<MyTurn>(player).is_some() {
                app.world_mut().write_message(Intent::new(player, Wait));
            }
            app.update();
            trail.push(app.world().get::<Position>(guard).unwrap().0);
        }
        let searched = trail.iter().position(|at| *at == trail_at).unwrap_or_else(|| panic!("it never reached the trail: {trail:?}"));
        assert!(trail[..searched].iter().all(|at| *at != post), "it searched before it went home: {trail:?}");
        assert!(trail[16..].iter().all(|at| *at == post), "home once the memory ran out, and on its post since: {trail:?}");
    }

    /// Plays `turns` of the world, the player waiting whenever it is theirs.
    fn play(app: &mut App, player: Entity, turns: usize) {
        for _ in 0..turns {
            if app.world().get::<MyTurn>(player).is_some() {
                app.world_mut().write_message(Intent::new(player, Wait));
            }
            app.update();
        }
    }

    /// A roamer fights, hunts and searches as any mind does, and that takes
    /// it out of its area and off its ground; once it has lost the player it
    /// walks back to both.
    #[test]
    fn a_roamer_hunts_a_foe_out_of_its_area_loses_it_and_walks_back() {
        use atglyph_rules::ai::tactics::SearchLastKnown;
        let (mut app, start, kind) = arena();
        let (us, them) = (atglyph_rules::FactionId::from_raw(0), atglyph_rules::FactionId::from_raw(1));
        // Its ground ends a cell past its area's edge, so a chase leaves both.
        let edge = start.x + 4;
        app.insert_resource(GroundRule(Arc::new(move |id, _, at| id == 1 && at.x <= edge)));
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start.offset(2, 0)), Viewshed::new(8), Health::full(400), Faction(us))).id();
        // A wall between where the player ends up and where the roamer stands.
        let wall: Vec<Point> = (-8..=8).map(|dy| start.offset(12, dy)).collect();
        crate::testing::wall_off(&mut app, &wall);
        let brain = Brain::new().then(MeleeAdjacent).then(Hunt).then(SearchLastKnown).then(Idle { chance_pct: 30 });
        let roamer = app
            .world_mut()
            .spawn((
                (Actor, Blocks, Position(start), Health::full(20), Faction(them), Perception(8), MeleeAttack::new(kind, DiceRoll::flat(1))),
                (Mind(Arc::new(brain)), Moves(Movement::Roam { at: start, reach: 3 }), Ground(1)),
            ))
            .id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        play(&mut app, player, 4);
        app.world_mut().get_mut::<Position>(player).unwrap().0 = start.offset(8, 0);
        let (mut furthest, mut off_ground) = (0, false);
        for _ in 0..60 {
            play(&mut app, player, 1);
            let at = app.world().get::<Position>(roamer).unwrap().0;
            furthest = furthest.max(geometry::chebyshev(at, start));
            off_ground |= at.x > edge;
        }
        assert!(furthest > 3, "it hunted the player out of its area: {furthest} off at most");
        assert!(off_ground, "and off its ground");
        app.world_mut().get_mut::<Position>(player).unwrap().0 = start.offset(16, 0);
        play(&mut app, player, 120);
        let at = app.world().get::<Position>(roamer).unwrap().0;
        assert!(geometry::chebyshev(at, start) <= 3 && at.x <= edge, "it lost the player behind the wall and walked back, onto its ground: {at:?}");
    }

    /// A roamer's steps stay on the cells its game's rule names for its
    /// ground, even where its area reaches past them.
    #[test]
    fn a_roamer_keeps_to_the_ground_its_games_rule_names() {
        let (mut app, start, _) = arena();
        let us = atglyph_rules::FactionId::from_raw(0);
        app.insert_resource(GroundRule(Arc::new(|id, _, at| id == 1 && at.x <= 12)));
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), Health::full(30), Faction(us))).id();
        let home = Point::new(10, 10);
        let roamer = app
            .world_mut()
            .spawn((
                (Actor, Blocks, Position(home), Health::full(10), Faction(us)),
                (Mind(Arc::new(Brain::new().then(Idle { chance_pct: 100 }))), Moves(Movement::Roam { at: home, reach: 6 }), Ground(1)),
            ))
            .id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..300 {
            play(&mut app, player, 1);
            let at = app.world().get::<Position>(roamer).unwrap().0;
            assert!(at.x <= 12, "it stood off its ground at {at:?}");
            seen.insert(at);
        }
        assert!(seen.len() > 10, "it roamed rather than stood: {} cells", seen.len());
    }

    /// The points of `route` that `trail` stood on, in the order it came to
    /// them, each arrival once however long it stayed.
    fn arrivals(trail: &[Point], route: &[Point]) -> Vec<usize> {
        let mut came = Vec::new();
        let mut last = None;
        for at in trail {
            let on = route.iter().position(|p| p == at);
            if on.is_some() && on != last {
                came.extend(on);
            }
            last = on;
        }
        came
    }

    /// A walker on rounds: on our side, so nothing it sees is a foe, with a
    /// brain that only walks them.
    fn walker(app: &mut App, at: Point, route: Vec<Point>) -> Entity {
        use atglyph_rules::ai::tactics::WalkRounds;
        let us = atglyph_rules::FactionId::from_raw(0);
        let brain = Brain::new().then(WalkRounds);
        app.world_mut().spawn((Actor, Blocks, Position(at), Health::full(10), Faction(us), Mind(Arc::new(brain)), Rounds { route, next: 0 })).id()
    }

    /// A mind on rounds walks to each point of its route in turn, and from
    /// the last back to the first, round and round.
    #[test]
    fn a_mind_on_rounds_walks_its_route_in_turn_and_back_to_the_first() {
        let (mut app, start, _) = arena();
        let us = atglyph_rules::FactionId::from_raw(0);
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start.offset(0, -6)), Viewshed::new(8), Health::full(30), Faction(us))).id();
        let route = vec![start.offset(5, 0), start.offset(5, 5), start.offset(0, 5)];
        let guard = walker(&mut app, start, route.clone());
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        let mut trail = Vec::new();
        for _ in 0..50 {
            play(&mut app, player, 1);
            trail.push(app.world().get::<Position>(guard).unwrap().0);
        }
        let came = arrivals(&trail, &route);
        assert!(came.len() >= 5, "it walked the route more than once round: {came:?}, {trail:?}");
        assert!(came.iter().enumerate().all(|(i, p)| *p == i % 3), "each point in turn, the first again after the last: {came:?}");
        assert_eq!(app.world().get::<LastTactic>(guard).unwrap().0, Some("walk_rounds"));
    }

    /// A mind on rounds hunts a foe it sees when its brain puts hunting
    /// first, off its route, and once it has lost the foe it goes back to
    /// the point it was walking to and on round its route.
    #[test]
    fn a_mind_on_rounds_breaks_off_to_hunt_and_comes_back_to_its_route() {
        use atglyph_rules::ai::tactics::WalkRounds;
        let (mut app, start, kind) = arena();
        let (us, them) = (atglyph_rules::FactionId::from_raw(0), atglyph_rules::FactionId::from_raw(1));
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start.offset(4, 0)), Viewshed::new(8), Health::full(400), Faction(us))).id();
        // A wall between where the player ends up and the route.
        let wall: Vec<Point> = (-8..=12).map(|dy| start.offset(12, dy)).collect();
        crate::testing::wall_off(&mut app, &wall);
        let route = vec![start.offset(-6, 0), start.offset(-6, 6)];
        let brain = Brain::new().then(MeleeAdjacent).then(Hunt).then(WalkRounds);
        let guard = app
            .world_mut()
            .spawn((
                (Actor, Blocks, Position(route[0]), Health::full(20), Faction(them), Perception(10), MeleeAttack::new(kind, DiceRoll::flat(1))),
                (Mind(Arc::new(brain)), Rounds { route: route.clone(), next: 0 }),
            ))
            .id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        let mut furthest = 0;
        for _ in 0..12 {
            play(&mut app, player, 1);
            furthest = furthest.max(app.world().get::<Position>(guard).unwrap().0.x - route[0].x);
        }
        assert!(furthest >= 8, "it broke off its rounds to hunt the player: {furthest} cells east of its route at most");
        app.world_mut().get_mut::<Position>(player).unwrap().0 = start.offset(18, 0);
        let mut trail = Vec::new();
        for _ in 0..80 {
            play(&mut app, player, 1);
            trail.push(app.world().get::<Position>(guard).unwrap().0);
        }
        let came = arrivals(&trail, &route);
        assert!(came.len() >= 3, "it lost the player behind the wall and walked its rounds again: {came:?}, {trail:?}");
        assert!(came.windows(2).all(|w| w[0] != w[1]), "each point in turn: {came:?}");
        assert_eq!(app.world().get::<LastTactic>(guard).unwrap().0, Some("walk_rounds"));
    }

    /// A route of one point is a post: the mind walks to it and stands
    /// there turn after turn.
    #[test]
    fn a_route_of_one_point_is_a_post() {
        let (mut app, start, _) = arena();
        let us = atglyph_rules::FactionId::from_raw(0);
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), Health::full(30), Faction(us))).id();
        let post = start.offset(3, 3);
        let guard = walker(&mut app, start.offset(9, 3), vec![post]);
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        let mut trail = Vec::new();
        for _ in 0..12 {
            play(&mut app, player, 1);
            trail.push(app.world().get::<Position>(guard).unwrap().0);
        }
        assert!(trail[5..].iter().all(|at| *at == post), "on its post by the sixth turn and on it since: {trail:?}");
        assert_eq!(app.world().get::<Rounds>(guard).unwrap().next, 0);
    }

    /// A point of the route somebody else stands on is passed by once the
    /// mind is beside it, so a villager loitering on a point never stops a
    /// round.
    #[test]
    fn a_mind_on_rounds_passes_a_point_somebody_stands_on() {
        let (mut app, start, _) = arena();
        let us = atglyph_rules::FactionId::from_raw(0);
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start.offset(0, -6)), Viewshed::new(8), Health::full(30), Faction(us))).id();
        let route = vec![start.offset(5, 0), start.offset(5, 5)];
        app.world_mut().spawn((Actor, Blocks, Position(route[0]), Health::full(10), Faction(us)));
        let guard = walker(&mut app, start, route.clone());
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        let mut trail = Vec::new();
        for _ in 0..20 {
            play(&mut app, player, 1);
            trail.push(app.world().get::<Position>(guard).unwrap().0);
        }
        assert!(trail.contains(&route[1]), "it went on to the next point: {trail:?}");
    }

    /// The ground a mind on rounds keeps to is the sense's to carry, as the
    /// one a mind that moves keeps to is.
    #[test]
    fn a_mind_on_rounds_is_told_its_ground() {
        let (mut app, start, _) = arena();
        let us = atglyph_rules::FactionId::from_raw(0);
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start.offset(0, -6)), Viewshed::new(8), Health::full(30), Faction(us))).id();
        // Its ground a row of the floor, and its second point off it, so
        // every way there leaves the row.
        let row = start.y;
        app.insert_resource(GroundRule(Arc::new(move |id, _, at| id == 1 && at.y == row)));
        let route = vec![start.offset(6, 0), start.offset(6, 6)];
        let guard = walker(&mut app, start, route.clone());
        app.world_mut().entity_mut(guard).insert(Ground(1));
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        let mut trail = Vec::new();
        for _ in 0..20 {
            play(&mut app, player, 1);
            let at = app.world().get::<Position>(guard).unwrap().0;
            assert_eq!(at.y, row, "it stepped off its ground to {at:?}");
            trail.push(at);
        }
        assert!(trail.contains(&route[0]), "it walked the part of its round on its ground: {trail:?}");
    }

    /// Three of a herd, far apart with no leader, draw together on the
    /// middle of their mates.
    #[test]
    fn a_herd_spread_apart_draws_together() {
        use atglyph_rules::ai::tactics::Keep;
        let (mut app, start, _) = arena();
        let us = atglyph_rules::FactionId::from_raw(0);
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start.offset(0, 18)), Viewshed::new(8), Health::full(30), Faction(us))).id();
        let brain = Arc::new(Brain::new().then(Keep::herd(3, 1)).then(Idle { chance_pct: 30 }));
        let cows: Vec<Entity> = [-15, 0, 15]
            .into_iter()
            .map(|dx| {
                app.world_mut()
                    .spawn((
                        (Actor, Blocks, Position(start.offset(dx, 0)), Health::full(10), Faction(us), Perception(8)),
                        (Mind(brain.clone()), Moves(Movement::Wander), Herd(7)),
                    ))
                    .id()
            })
            .collect();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        play(&mut app, player, 60);
        let at: Vec<Point> = cows.iter().map(|e| app.world().get::<Position>(*e).unwrap().0).collect();
        for (i, here) in at.iter().enumerate() {
            let others: Vec<&Point> = at.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, p)| p).collect();
            let middle = Point::new((others[0].x + others[1].x) / 2, (others[0].y + others[1].y) / 2);
            assert!(geometry::chebyshev(*here, middle) <= 4, "{here:?} is far from its mates' middle {middle:?}: {at:?}");
        }
    }

    /// The ground an actor keeps to is the sense's to carry only when the
    /// actor has a `Ground` and the game gave a rule to read it by.
    #[test]
    fn an_actor_with_no_ground_keeps_to_none() {
        use atglyph_rules::ai::{Tactic, TacticCtx};
        use std::sync::Mutex;

        /// Remembers the last `Moving` sense any mind was dealt.
        struct Spy(Arc<Mutex<Vec<Option<Moving>>>>);
        impl Tactic<Entity> for Spy {
            fn name(&self) -> &'static str {
                "spy"
            }
            fn evaluate(&self, ctx: &mut TacticCtx<'_, Entity>) -> Option<Decision<Entity>> {
                self.0.lock().unwrap().push(ctx.snapshot.sense::<Moving>().copied());
                None
            }
        }

        let (mut app, start, _) = arena();
        let us = atglyph_rules::FactionId::from_raw(0);
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), Health::full(30), Faction(us))).id();
        let roam = Movement::Roam { at: start.offset(5, 5), reach: 4 };
        let heard = Arc::new(Mutex::new(Vec::new()));
        app.world_mut().spawn((
            (Actor, Blocks, Position(start.offset(5, 5)), Health::full(10), Faction(us), Perception(8)),
            (Mind(Arc::new(Brain::new().then(Spy(heard.clone())))), Moves(roam)),
        ));
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        play(&mut app, player, 2);
        let seen = heard.lock().unwrap().clone();
        assert!(!seen.is_empty(), "the mind took its turn");
        assert!(seen.iter().all(|m| *m == Some(Moving { movement: roam, ground: None })), "moving, and on no ground in particular: {seen:?}");

        // With a ground and a rule, the nine cells are filled in from it.
        heard.lock().unwrap().clear();
        app.insert_resource(GroundRule(Arc::new(|_, _, at| at.x >= 5)));
        app.world_mut().spawn((
            (Actor, Blocks, Position(Point::new(5, 20)), Health::full(10), Faction(us), Perception(8)),
            (Mind(Arc::new(Brain::new().then(Spy(heard.clone())))), Moves(roam), Ground(2)),
        ));
        play(&mut app, player, 2);
        let seen = heard.lock().unwrap().clone();
        let on = seen.iter().rev().find_map(|m| m.and_then(|m| m.ground)).expect("the grounded mind was told its ground");
        assert!(on.here && on.at(Point::new(1, 0)) && !on.at(Point::new(-1, 0)), "ground from x = 5: {on:?}");
    }

    /// Sixty hunters after one player are one flood: every mind that
    /// wants the way toward the same cells in the same movement class reads
    /// the same field, and it is kept while the map and the goals stand.
    #[test]
    fn hunters_after_one_player_share_one_field_that_lives_across_passes() {
        let (mut app, start, blunt) = arena();
        let us = atglyph_rules::FactionId::from_raw(0);
        let them = atglyph_rules::FactionId::from_raw(1);
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), Health::full(30), Faction(us))).id();
        let brain = Arc::new(Brain::new().then(Hunt));
        for (dx, dy) in [(5, 0), (0, 5), (-5, 0), (0, -5), (4, 4)] {
            app.world_mut().spawn((
                Actor,
                Blocks,
                Position(start.offset(dx, dy)),
                Health::full(5),
                Faction(them),
                Perception(8),
                MeleeAttack::new(blunt, DiceRoll::flat(1)),
                Mind(brain.clone()),
            ));
        }
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
        app.world_mut().write_message(Intent::new(player, Wait));
        app.update();
        let held = |app: &App| {
            let fields = app.world().resource::<FlowFields>();
            // Whatever the hunters' wits, the one field is toward the player's cell.
            [(false, false), (false, true), (true, false), (true, true)]
                .into_iter()
                .filter(|(doors, wary)| fields.fields.get(&(vec![start], MovementProfile::default(), *doors, *wary, false, Passes::default())).is_some())
                .count()
        };
        assert_eq!(held(&app), 1, "five hunters, one goal, one field they all read");
        app.world_mut().write_message(Intent::new(player, Wait));
        app.update();
        assert_eq!(held(&app), 1, "and the same one the next turn, since nothing moved the goal");
    }

    /// A mind sees by the light as it is when its turn comes, not as it was
    /// when the frame began: a lamp lit in the same frame the mind acts in
    /// shows it the player at once, and one put out hides the player at
    /// once. The light used to be recast once a frame, after every pass, so
    /// each took a turn to reach the minds.
    #[test]
    fn a_mind_sees_by_the_light_as_it_is_on_its_own_turn() {
        use crate::lighting::{LightSource, LightingPlugin};
        let (mut app, start, blunt) = arena();
        app.add_plugins(LightingPlugin);
        let us = atglyph_rules::FactionId::from_raw(0);
        let them = atglyph_rules::FactionId::from_raw(1);
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), Health::full(30), Faction(us))).id();
        let hunter = app
            .world_mut()
            .spawn((
                Actor,
                Blocks,
                Position(start.offset(5, 0)),
                Health::full(5),
                Faction(them),
                Perception(8),
                MeleeAttack::new(blunt, DiceRoll::flat(1)),
                Mind(Arc::new(Brain::new().then(Hunt))),
            ))
            .id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
        let turn = |app: &mut App| {
            app.world_mut().write_message(Intent::new(player, Wait));
            app.update();
            app.world().get::<Position>(hunter).unwrap().0
        };
        assert_eq!(turn(&mut app), start.offset(5, 0), "in the dark it sees nobody and stands");

        let lamp = app.world_mut().spawn((Position(start.offset(0, 1)), LightSource::new(200, 2, atglyph_grid::Rgb::new(255, 255, 255)))).id();
        assert_eq!(turn(&mut app), start.offset(4, 0), "lit this frame, seen this frame");

        app.world_mut().entity_mut(lamp).remove::<LightSource>();
        assert_eq!(turn(&mut app), start.offset(4, 0), "put out this frame, lost this frame");
    }

    /// Two hunters that see different enemies share the flood from the
    /// enemy both see: a field toward a few goals is composed from one
    /// flood per goal, so the second roster costs only the goal it adds.
    #[test]
    fn rosters_that_overlap_share_the_flood_from_each_goal_they_have_in_common() {
        let (mut app, start, _) = arena();
        app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), Health::full(30)));
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
        let map = app.world().resource::<WorldMap>();
        let walker = MovementProfile::default();
        let (a, b, c) = (start.offset(2, 0), start.offset(0, 2), start.offset(-2, 0));
        let mut fields = FlowFields::default();
        assert!(fields.ensure((vec![a, b], walker, false, false, false, Passes::default()), start, map).is_some());
        assert!(fields.ensure((vec![a], walker, false, false, false, Passes::default()), start, map).is_some());
        let flood = |g: Point| fields.floods.get(&(g, walker, false, false, Passes::default())).is_some();
        assert!(flood(a) && flood(b) && !flood(c), "a flood for each goal either field has, and none for the goal not yet asked");
        assert!(fields.fields.get(&(vec![a], walker, false, false, false, Passes::default())).is_some(), "and both fields");
        assert!(fields.ensure((vec![a, c], walker, false, false, false, Passes::default()), start, map).is_some());
        let flood = |g: Point| fields.floods.get(&(g, walker, false, false, Passes::default())).is_some();
        assert!(flood(a) && flood(b) && flood(c), "one flood more, for the one goal that is new");
        // A composed field is the flood from all of its goals together.
        let view = map.view();
        let mut whole = DijkstraMap::covering(&view);
        whole.build(&view, [a, b].iter().filter_map(|g| map.to_local(*g)), PathRules::default());
        let (composed, _) = fields.ensure((vec![a, b], walker, false, false, false, Passes::default()), start, map).unwrap();
        assert!(whole.iter().eq(composed.iter()), "cell for cell what one flood from both gives");
    }

    /// The flow fields are kept in the bounded cache: the bound is the
    /// cache's and tested in `atglyph-rules`; what is proved here is that the
    /// fields and the one asked for every time are the ones held.
    #[test]
    fn the_flow_fields_are_held_in_the_bounded_cache_and_keep_the_one_in_use() {
        let (mut app, start, _) = arena();
        app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), Health::full(30)));
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
        let map = app.world().resource::<WorldMap>();
        let walker = MovementProfile::default();
        let key = |i: i32| (vec![start.offset(i % 8, i / 8)], walker, false, false, false, Passes::default());
        let mut fields = FlowFields::default();
        fields.ensure(key(0), start, map);
        for i in 1..=40 {
            fields.ensure(key(i), start, map);
            fields.ensure(key(0), start, map);
        }
        assert!(fields.fields.get(&key(1)).is_none(), "the one asked for once, longest ago, went first");
        assert!(fields.fields.get(&key(40)).is_some(), "and the newest is held");
        assert!(fields.fields.get(&key(0)).is_some(), "the one asked for every time is still held");
    }

    /// A near field is flooded over the box round the mind and its goals,
    /// the margin wider, and nowhere else; it leads the way the whole field
    /// does over open ground, and it is never kept among the fields minds
    /// share, so it pushes none of them out.
    #[test]
    fn a_near_field_floods_only_round_the_mind_and_its_goals_and_is_never_kept() {
        use atglyph_rules::Fields;
        let (mut app, start, _) = arena();
        app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), Health::full(30)));
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
        let map = app.world().resource::<WorldMap>();
        let goal = start.offset(4, 1);
        let mut fields = FlowFields::default();
        let mut walking = Walking { fields: &mut fields, map, profile: MovementProfile::default(), opens_doors: false, wary: false, passes: Passes::default() };
        let near = walking.descents_toward_near(&[goal], start, 3);
        let whole = walking.descents_toward(&[goal], start);
        assert_eq!(near, whole, "over open ground a near field leads as the whole one does");
        let away = walking.descents_away_near(&[goal], start, 3);
        let gap = |p: &Point| geometry::chebyshev(*p, goal);
        assert!(away.first().is_some_and(|p| gap(p) > gap(&start)) && away.iter().all(|p| gap(p) >= gap(&start)), "and away, away: {away:?}");

        let local = |p: Point| map.to_local(p).unwrap();
        for (p, reached) in [(start.offset(-3, -3), true), (goal.offset(3, 3), true), (start.offset(-4, 0), false), (goal.offset(0, 4), false)] {
            assert_eq!(fields.near.value(local(p)).is_some(), reached, "{p:?} is {}in the box", if reached { "" } else { "not " });
        }
        let walker = MovementProfile::default();
        assert!(fields.fields.get(&(vec![goal], walker, false, false, true, Passes::default())).is_none(), "no field away was kept");
        assert!(fields.fields.get(&(vec![goal], walker, false, false, false, Passes::default())).is_some(), "only the whole one asked for");
    }

    /// A companion keeps up with the player and gives way when it is
    /// underfoot: a companion asks for the way toward its allies and the
    /// engine builds it, so a game with a companion writes no pathing.
    #[test]
    fn a_companion_follows_the_player_and_keeps_out_from_underfoot() {
        use atglyph_rules::ai::tactics::Keep;
        let (mut app, start, _) = arena();
        let us = atglyph_rules::FactionId::from_raw(0);
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), Health::full(30), Faction(us))).id();
        let dog = app
            .world_mut()
            .spawn((
                Actor,
                Blocks,
                Position(start.offset(-2, 0)),
                Health::full(10),
                Faction(us),
                Perception(10),
                Mind(Arc::new(Brain::new().then(Keep::allies(2, 1)))),
            ))
            .id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
        // The player walks east six cells; the dog is never left more than
        // two behind once it has had its turns.
        for _ in 0..6 {
            app.world_mut().write_message(Intent::new(player, Step(Direction::East)));
            app.update();
        }
        for _ in 0..3 {
            app.world_mut().write_message(Intent::new(player, Wait));
            app.update();
        }
        let (me, it) = (app.world().get::<Position>(player).unwrap().0, app.world().get::<Position>(dog).unwrap().0);
        assert!(geometry::chebyshev(me, it) <= 2, "the dog kept up: player {me:?}, dog {it:?}");
        assert!(geometry::chebyshev(me, it) >= 1, "and is not on the player's cell");
    }

    /// A follower walks to the leader it was given, past the fellow it
    /// stood beside and out of its sight, and keeps within its distances of
    /// it; once the leader is gone it keeps by its fellow instead of
    /// freezing where it stood.
    #[test]
    fn a_follower_keeps_by_its_leader_seen_or_not_and_by_its_allies_once_the_leader_is_gone() {
        use atglyph_rules::ai::tactics::Keep;
        let (mut app, start, _) = arena();
        let us = atglyph_rules::FactionId::from_raw(0);
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), Health::full(30), Faction(us))).id();
        let waits = || Mind(Arc::new(Brain::new()));
        let chief = app.world_mut().spawn((Actor, Blocks, Position(start.offset(12, 0)), Health::full(10), Faction(us), waits())).id();
        let fellow = app.world_mut().spawn((Actor, Blocks, Position(start.offset(0, 3)), Health::full(10), Faction(us), waits())).id();
        let follower = app
            .world_mut()
            .spawn((
                Actor,
                Blocks,
                Position(start.offset(1, 3)),
                Health::full(10),
                Faction(us),
                Perception(4),
                Mind(Arc::new(Brain::new().then(Keep::leader(2, 1)))),
                Leader(chief),
            ))
            .id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
        let at = |app: &App, e: Entity| app.world().get::<Position>(e).unwrap().0;
        let wait = |app: &mut App, turns: usize| {
            for _ in 0..turns {
                app.world_mut().write_message(Intent::new(player, Wait));
                app.update();
            }
        };
        wait(&mut app, 14);
        let gap = geometry::chebyshev(at(&app, follower), at(&app, chief));
        assert!((1..=2).contains(&gap), "it walked to its chief, eleven off and out of its sight: {gap} off");

        app.world_mut().despawn(chief);
        let mine = at(&app, follower);
        app.world_mut().get_mut::<Position>(fellow).unwrap().0 = mine.offset(4, 0);
        wait(&mut app, 4);
        let gap = geometry::chebyshev(at(&app, follower), at(&app, fellow));
        assert!(gap <= 2, "with its chief gone it closed on its fellow, four off: {gap} off");
    }

    /// A game with no combat can field a mind: without `CombatPlugin`,
    /// `CombatRules`, `Health` or `Faction`, a wanderer drifts, a
    /// bystander is one of the others, and a mind told to give way steps
    /// off the bystander rather than through or at it.
    #[test]
    fn a_mind_in_a_game_without_combat_drifts_and_gives_way_to_a_bystander() {
        use atglyph_rules::ai::tactics::{GiveWay, Idle};
        let mut app = headless_app();
        app.add_plugins((crate::fov::FovPlugin, MindsPlugin));
        let start = crate::testing::ground(&mut app);
        // No sides, so no `two_sides` to insert the seed the minds roll from.
        app.insert_resource(crate::seed::Seed(atglyph_core::RunSeed(3)));
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8))).id();
        let bystander = app.world_mut().spawn((Actor, Blocks, Position(start.offset(3, 0)))).id();
        let polite = app
            .world_mut()
            .spawn((
                Actor,
                Blocks,
                Position(start.offset(4, 0)),
                Perception(6),
                Mind(Arc::new(Brain::new().then(GiveWay { space: 1 }).then(Idle { chance_pct: 0 }))),
            ))
            .id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
        for _ in 0..3 {
            app.world_mut().write_message(Intent::new(player, Wait));
            app.update();
        }
        let at = app.world().get::<Position>(polite).unwrap().0;
        assert!(geometry::chebyshev(at, start.offset(3, 0)) > 1, "it stepped off the bystander: {at:?}");
        assert!(app.world().get::<Position>(bystander).is_some(), "who was never struck, there being no combat to strike with");
        assert!(app.world().get::<Health>(polite).is_none(), "and none of them has health");
    }

    /// Two monsters at war fight where the player cannot see: each sees
    /// with its own sight, and neither needs the player's line to find the
    /// other.
    #[test]
    fn two_monsters_at_war_fight_out_of_the_players_sight() {
        let mut app = headless_app();
        app.add_plugins((crate::fov::FovPlugin, CombatPlugin, MindsPlugin));
        let start = crate::testing::ground(&mut app);
        let sides = crate::testing::two_sides(&mut app);
        // The player looks at nothing: a viewshed of one cell.
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(1), Health::full(30), Faction(sides.ours))).id();
        let brain = Arc::new(Brain::new().then(MeleeAdjacent).then(Hunt));
        let far = start.offset(6, 0);
        let ours = app
            .world_mut()
            .spawn((
                Actor,
                Blocks,
                Position(far),
                Health::full(20),
                Faction(sides.ours),
                Perception(8),
                MeleeAttack::new(sides.kind, DiceRoll::flat(2)),
                Mind(brain.clone()),
            ))
            .id();
        let theirs = app
            .world_mut()
            .spawn((
                Actor,
                Blocks,
                Position(far.offset(3, 0)),
                Health::full(20),
                Faction(sides.theirs),
                Perception(8),
                MeleeAttack::new(sides.kind, DiceRoll::flat(2)),
                Mind(brain),
            ))
            .id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        for _ in 0..12 {
            if app.world().get::<MyTurn>(player).is_some() {
                app.world_mut().write_message(Intent::new(player, Wait));
            }
            app.update();
        }
        assert!(!app.world().get::<Viewshed>(player).unwrap().can_see(far), "the player never saw either");
        let hurt = |e: Entity| app.world().get::<Health>(e).is_some_and(|h| h.current < h.max);
        assert!(hurt(ours) || hurt(theirs), "and they closed and fought anyway");
    }

    /// The order followers joined in is read off [`JoinStamp`], whoever
    /// inserted the `Leader`: in the order they took it, a band spawned in
    /// one batch included, a new leader over an old one keeping the place,
    /// and one that left and came back going to the end.
    #[test]
    fn followers_are_stamped_in_the_order_they_took_a_leader_and_one_that_rejoins_goes_last() {
        let mut world = World::new();
        let chief = world.spawn_empty().id();
        let first = world.spawn(Leader(chief)).id();
        let band: Vec<Entity> = world.spawn_batch([Leader(chief), Leader(chief)]).collect();
        let joined = |world: &World, e: Entity| world.get::<JoinStamp>(e).map(|j| j.0);
        assert_eq!(joined(&world, first), Some(1));
        assert_eq!(band.iter().map(|e| joined(&world, *e)).collect::<Vec<_>>(), vec![Some(2), Some(3)], "a band spawned whole still has an order");

        let other = world.spawn_empty().id();
        world.entity_mut(first).insert(Leader(other));
        assert_eq!(joined(&world, first), Some(1), "a new leader keeps the place");

        world.entity_mut(first).remove::<Leader>();
        assert_eq!(joined(&world, first), None, "leaving takes the stamp off");
        world.entity_mut(first).insert(Leader(chief));
        assert_eq!(joined(&world, first), Some(4), "and coming back joins at the end");

        let restored = world.spawn((JoinStamp(9), Leader(chief))).id();
        assert_eq!(joined(&world, restored), Some(9), "a stamp put back with the leader, as a load does, is kept");
    }

    /// The test ground streamed and loaded round its entry, with a wall
    /// broken by one gap east of the middle, and how to stream it.
    fn walled_surface() -> (WorldMap, crate::testing::StreamedGround) {
        use crate::places::PlaceRules;
        let rules = crate::testing::StreamedGround(atglyph_grid::TileRegistry::standard());
        let layout = crate::testing::StreamedGround::layout();
        let mut map = WorldMap::new(rules.0.tables());
        map.install_streamed(crate::places::MapId::ZERO, layout);
        map.switch_to(crate::places::MapId::ZERO);
        let seed = atglyph_core::PlaceSeed::of(crate::testing::TEST_SEED, 0);
        map.stream(crate::places::MapId::ZERO, layout.entry, |c| rules.build_chunk(crate::places::MapId::ZERO, c, seed)).unwrap();
        let wall = rules.0.expect("wall");
        for y in 50..94 {
            if y != 70 {
                map.set_tile(Point::new(layout.entry.x + 22, y), wall);
            }
        }
        (map, rules)
    }

    /// Nothing a mind decides changes because the window moved under it:
    /// down a field toward a goal kept through a move a chunk east, every
    /// cell of the new window is led the same way as down a field flooded
    /// afresh over it, the cells the move could not have changed by the
    /// field kept and the rest by one flooded again. A field leading away
    /// is flooded again at once.
    #[test]
    fn a_mind_is_led_the_same_down_a_field_kept_through_a_window_move_as_down_one_flooded_afresh() {
        use crate::places::PlaceRules;
        let (mut map, rules) = walled_surface();
        let layout = crate::testing::StreamedGround::layout();
        let goal = layout.entry.offset(16, 0);
        let profile = MovementProfile(0);
        let walk = |fields: &mut FlowFields, map: &WorldMap, from: Point, away: bool| {
            let mut walking = Walking { fields, map, profile, opens_doors: false, wary: false, passes: Passes::default() };
            walking.descents(&[goal], from, away)
        };
        let mut kept = FlowFields::default();
        walk(&mut kept, &map, goal.offset(3, 3), false);
        walk(&mut kept, &map, goal.offset(3, 3), true);
        let before = map.window_tiles();
        let seed = atglyph_core::PlaceSeed::of(crate::testing::TEST_SEED, 0);
        let east = layout.entry.offset(crate::testing::STREAMED_CHUNK + layout.slack + 1, 0);
        map.stream(crate::places::MapId::ZERO, east, |c| rules.build_chunk(crate::places::MapId::ZERO, c, seed)).unwrap();
        let window = map.window_tiles();
        assert_eq!(window.x, before.x + crate::testing::STREAMED_CHUNK, "the window moved a chunk east");

        let key = (vec![goal], profile, false, false, false, Passes::default());
        let mut fresh = FlowFields::default();
        let mut cells: Vec<Point> = window.cells().collect();
        cells.sort_by_key(|p| (atglyph_core::geometry::chebyshev(*p, goal), p.y, p.x));
        let mut by_kept = 0;
        for from in cells {
            assert_eq!(walk(&mut kept, &map, from, false), walk(&mut fresh, &map, from, false), "led the same from {from:?}");
            by_kept += usize::from(kept.fields.get(&key).is_some_and(|f| f.over == before));
        }
        assert!(by_kept > 100, "the field kept through the move led the cells round its goal, {by_kept} of them");
        assert!(kept.fields.get(&key).is_some_and(|f| f.over == window), "and the far cells by one flooded again");
        let from = goal.offset(3, 3);
        assert_eq!(walk(&mut kept, &map, from, true), walk(&mut fresh, &map, from, true), "away from the goal");
        assert!(
            kept.fields.get(&(vec![goal], profile, false, false, true, Passes::default())).is_some_and(|f| f.over == window),
            "the field away is flooded again"
        );
    }

    /// A field the move made wrong is not kept: the goal stands in a
    /// corridor whose far mouth was just past the window's edge, so before
    /// the move the way in from below it went round by the near mouth, and
    /// after it the far mouth is the shorter. A mind below the corridor is
    /// led to the far mouth, as down a field flooded afresh.
    #[test]
    fn a_field_the_move_made_wrong_is_flooded_again() {
        use crate::places::{MapId, PlaceRules};
        let rules = crate::testing::StreamedGround(atglyph_grid::TileRegistry::standard());
        let layout = crate::testing::StreamedGround::layout();
        let mut map = WorldMap::new(rules.0.tables());
        map.install_streamed(MapId::ZERO, layout);
        map.switch_to(MapId::ZERO);
        let seed = atglyph_core::PlaceSeed::of(crate::testing::TEST_SEED, 0);
        map.stream(MapId::ZERO, layout.entry, |c| rules.build_chunk(MapId::ZERO, c, seed)).unwrap();
        let window = map.window_tiles();
        let (wall, at) = (rules.0.expect("wall"), |dx: i32, dy: i32| layout.entry.offset(dx, dy));
        // The corridor's sides, to the window's east edge, and its west end
        // with a mouth in it.
        for x in 6..window.right() - layout.entry.x {
            map.set_tile(at(x, -4), wall);
            map.set_tile(at(x, 4), wall);
        }
        for y in [-3, -2, -1, 1, 2, 3] {
            map.set_tile(at(6, y), wall);
        }
        let goal = at(28, 0);
        let below = at(21, 8);
        let profile = MovementProfile(0);
        let walk = |fields: &mut FlowFields, map: &WorldMap, from: Point| {
            let mut walking = Walking { fields, map, profile, opens_doors: false, wary: false, passes: Passes::default() };
            walking.descents(&[goal], from, false)
        };
        let mut kept = FlowFields::default();
        let west = walk(&mut kept, &map, below);
        assert!(west.first().is_some_and(|step| step.x < below.x), "before the move, round by the near mouth: {west:?}");
        let east = layout.entry.offset(crate::testing::STREAMED_CHUNK + layout.slack + 1, 0);
        map.stream(MapId::ZERO, east, |c| rules.build_chunk(MapId::ZERO, c, seed)).unwrap();
        let led = walk(&mut kept, &map, below);
        assert_eq!(led, walk(&mut FlowFields::default(), &map, below));
        assert!(led.first().is_some_and(|step| step.x > below.x), "after it, to the far mouth: {led:?}");
    }

    /// A hurt mind runs from its foe and gets clear of it, and every field
    /// it runs down is flooded over ground within its flight's reach of it,
    /// never the whole window: no away field is kept, and the one flooded
    /// for its last step reaches no cell further than that from it.
    #[test]
    fn a_hurt_mind_gets_clear_of_its_foe_down_fields_no_wider_than_its_reach() {
        use atglyph_rules::ai::tactics::FleeWhenHurt;
        let (mut app, start, _) = arena();
        let (us, them) = (atglyph_rules::FactionId::from_raw(0), atglyph_rules::FactionId::from_raw(1));
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(30), Health::full(30), Faction(us))).id();
        let brain = Arc::new(Brain::new().then(FleeWhenHurt::at(50)));
        let mut hurt = Health::full(10);
        hurt.current = 2;
        let runner = app
            .world_mut()
            .spawn((Actor, Blocks, Position(start.offset(2, 0)), hurt, Faction(them), Perception(30), Intelligence(Wits::ANIMAL), Mind(brain)))
            .id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        let reach = FleeWhenHurt::WITHIN;
        for _ in 0..30 {
            if app.world().get::<MyTurn>(player).is_some() {
                app.world_mut().write_message(Intent::new(player, Wait));
            }
            let from = app.world().get::<Position>(runner).unwrap().0;
            app.update();
            let fields = app.world().resource::<FlowFields>();
            let whole_away = (vec![start], MovementProfile::default(), false, false, true, Passes::default());
            assert!(fields.fields.get(&whole_away).is_none(), "no away field over the window is kept");
            let reached: Vec<Point> = fields.near.iter().map(|(p, _)| p).collect();
            let (xs, ys) = (reached.iter().map(|p| p.x), reached.iter().map(|p| p.y));
            let span = |lo: Option<i32>, hi: Option<i32>| hi.zip(lo).map_or(0, |(h, l)| h - l + 1);
            let (wide, tall) = (span(xs.clone().min(), xs.max()), span(ys.clone().min(), ys.max()));
            assert!(wide <= 2 * reach + 1 && tall <= 2 * reach + 1, "the field run down is {wide} by {tall}, no wider than its reach each way of {from:?}");
        }
        let gap = atglyph_core::geometry::chebyshev(start, app.world().get::<Position>(runner).unwrap().0);
        assert!(gap >= 10, "it got clear: {gap} cells off");
    }

    #[derive(Resource, Default)]
    struct StepsAsked(Vec<Entity>);

    fn hear_steps(
        mut steps: MessageReader<Intent<Step>>,
        mut swaps: MessageReader<Intent<crate::bump::Swap>>,
        mut ways: MessageReader<Intent<GoThrough>>,
        mut asked: ResMut<StepsAsked>,
    ) {
        asked.0.extend(steps.read().map(|i| i.actor).chain(swaps.read().map(|i| i.actor)).chain(ways.read().map(|i| i.actor)));
    }

    /// A hurt mind that flees, and goes through a way, beside the player,
    /// grappled by it or not, and standing on a way to elsewhere when
    /// `on_a_way`, played six player turns: whether it asked for any step,
    /// swap or going through, where it ended, and the health the player has
    /// left.
    fn fleeing_beside(grappled: bool, on_a_way: bool) -> (bool, Point, Point, i32) {
        use atglyph_rules::ai::tactics::FleeWhenHurt;
        let (mut app, start, kind) = arena();
        let statuses = atglyph_rules::Registry::from_defs(vec![atglyph_rules::StatusDef::new("grabbed").grapples()]).unwrap();
        let grabbed = statuses.expect("grabbed");
        app.world_mut().resource_mut::<crate::registries::Registries>().statuses = statuses;
        app.init_resource::<StepsAsked>().add_systems(crate::plugin::Turn, hear_steps.in_set(crate::plugin::TurnSet::Record));
        let (us, them) = (atglyph_rules::FactionId::from_raw(0), atglyph_rules::FactionId::from_raw(1));
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(30), Health::full(300), Faction(us))).id();
        let brain = Arc::new(Brain::new().then(FleeWhenHurt::at(50)).then(MeleeAdjacent));
        let mut hurt = Health::full(10);
        hurt.current = 2;
        let runner = app
            .world_mut()
            .spawn((
                Actor,
                Blocks,
                Position(start.offset(1, 0)),
                hurt,
                Faction(them),
                Perception(30),
                Intelligence(Wits::ANIMAL.with(Wits::FLEES_THROUGH)),
                MeleeAttack::new(kind, DiceRoll::flat(1)),
                Mind(brain),
            ))
            .id();
        if on_a_way {
            let beyond = crate::places::Destination::Place { map: MapId::ZERO, arrive: crate::places::Arrive::At(start.offset(10, 10)) };
            app.world_mut().spawn((Position(start.offset(1, 0)), crate::places::Transition { to: beyond }));
        }
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        if grappled {
            app.world_mut().write_message(crate::status::ApplyStatus { target: runner, status: grabbed, turns: 50, by: Some(player), held_by: None });
        }
        for _ in 0..6 {
            if app.world().get::<MyTurn>(player).is_some() {
                app.world_mut().write_message(Intent::new(player, Wait));
            }
            app.update();
        }
        let asked = app.world().resource::<StepsAsked>().0.contains(&runner);
        (asked, start.offset(1, 0), app.world().get::<Position>(runner).unwrap().0, app.world().get::<Health>(player).unwrap().current)
    }

    /// A grappled mind is offered no step: one that would flee asks for
    /// none, stays where it is held, and falls through to striking whoever
    /// holds it. Free, the same mind runs.
    #[test]
    fn a_grappled_mind_chooses_no_step() {
        let (asked, from, at, health) = fleeing_beside(false, false);
        assert!(asked && at != from && health == 300, "free, it runs and strikes nobody: asked {asked}, at {at:?}, the player at {health}");
        let (asked, from, at, health) = fleeing_beside(true, false);
        assert!(!asked, "grappled, it asks for no step or swap");
        assert_eq!(at, from, "and stays where it is held");
        assert!(health < 300, "striking whoever holds it instead");
    }

    /// A grappled mind standing on a way out does not go through it, as a
    /// free one does, and strikes whoever holds it instead.
    #[test]
    fn a_grappled_mind_on_a_way_out_does_not_go_through() {
        let (asked, from, at, health) = fleeing_beside(false, true);
        assert!(asked && at != from && health == 300, "free, it goes through: asked {asked}, at {at:?}, the player at {health}");
        let (asked, from, at, health) = fleeing_beside(true, true);
        assert!(!asked && at == from, "grappled, it asks to go nowhere and stays: asked {asked}, at {at:?}");
        assert!(health < 300, "striking whoever holds it instead");
    }

    /// A mind that opens doors reads a field kept through a window move
    /// as one that does not: the costs of opening are read again for the
    /// new window before the kept field is judged by them, and it is led
    /// as down a field flooded afresh, through the door in the wall.
    #[test]
    fn a_mind_that_opens_doors_is_led_the_same_down_a_field_kept_through_a_window_move() {
        use crate::places::PlaceRules;
        let (mut map, rules) = walled_surface();
        let layout = crate::testing::StreamedGround::layout();
        assert!(map.set_tile(Point::new(layout.entry.x + 22, 70), rules.0.expect("door_closed")), "a door shut in the gap");
        let goal = layout.entry.offset(16, 0);
        let profile = MovementProfile(0);
        let walk = |fields: &mut FlowFields, map: &WorldMap, from: Point| {
            let mut walking = Walking { fields, map, profile, opens_doors: true, wary: false, passes: Passes::default() };
            walking.descents(&[goal], from, false)
        };
        let mut kept = FlowFields::default();
        walk(&mut kept, &map, goal.offset(3, 3));
        let seed = atglyph_core::PlaceSeed::of(crate::testing::TEST_SEED, 0);
        let east = layout.entry.offset(crate::testing::STREAMED_CHUNK + layout.slack + 1, 0);
        map.stream(crate::places::MapId::ZERO, east, |c| rules.build_chunk(crate::places::MapId::ZERO, c, seed)).unwrap();
        let mut fresh = FlowFields::default();
        for from in [goal.offset(3, 3), goal.offset(-2, 1), Point::new(layout.entry.x + 26, 70)] {
            assert_eq!(walk(&mut kept, &map, from), walk(&mut fresh, &map, from), "led the same from {from:?}");
        }
    }

    /// A foe beyond a fleer's reach stands for it on the nearest open cell
    /// of the reach's edge on its side: where the cell straight toward it
    /// is a wall, or something stands there, the fleer still runs from it
    /// down the field, rather than finding no field at all.
    #[test]
    fn a_foe_beyond_the_reach_is_fled_from_where_its_side_of_the_reach_is_walled() {
        let (mut map, rules) = walled_surface();
        let me = crate::testing::StreamedGround::layout().entry;
        let foe = me.offset(12, 0);
        assert!(map.set_tile(me.offset(5, 0), rules.0.expect("wall")), "the cell straight toward the foe on the reach's edge is wall");
        let mut fields = FlowFields::default();
        fields.see_standing(vec![me.offset(5, 1)]);
        let mut walking = Walking { fields: &mut fields, map: &map, profile: MovementProfile(0), opens_doors: false, wary: false, passes: Passes::default() };
        let away = walking.descents_within(&[foe], me, 5);
        assert!(away.first().is_some_and(|p| p.x < me.x), "away from the foe: {away:?}");
    }
}
