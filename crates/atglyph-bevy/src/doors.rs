//! Doors: tiles that open and close.
//!
//! A door is any tile whose [`TileProps`](atglyph_grid::TileProps) names what it
//! opens or closes into; the standard registry's `door_closed` and
//! `door_open` are one such pair and a game registers as many as it likes.
//! [`Open`] and `Close` are actions of their own, spent where the actor
//! stands, because working a door is not stepping: what blocks sight
//! changes, so light and every viewshed are recast, and a step into a shut
//! door is a step into a wall. A walk key that should open the door in its
//! way writes [`Bump`](crate::bump::Bump), which comes to an [`Open`] when
//! there is one to open; a mind that reaches a door writes [`Open`] itself.
//!
//! Both need the wits for it, [`Wits::OPENS_DOORS`]. An actor carrying no
//! [`Intelligence`] at all, the player unless a game says otherwise, has
//! them, so a game that never flags anyone keeps doors working for
//! everyone. A mind that opens doors paths through the map as
//! [`WorldMap::opening_view`] reads it, so its flow fields go through a
//! door when that is shorter; one that cannot treats a closed door as wall.
//!
//! A place may lock a door to a tag, or seal it, with a
//! [`Lock`](crate::places::Lock): it opens only for an opener carrying the
//! tag, and a seal for nobody until the game lifts it.
//!
//! A door whose open tile [`shuts`](atglyph_grid::TileProps::shuts) closes
//! by itself once the last thing standing or lying in it has left, as
//! Brogue's open door does, judged once a pass in
//! [`TurnSet::React`](crate::plugin::TurnSet::React) on the current map
//! only. It shuts when nothing is in it and something was at the end of
//! the pass before, so a door opened and never entered stays open, and
//! the [`Open`] and then the step through that every opener takes still
//! goes through. It is closed as a [`Close`] closes one, so light and
//! sight are cast again, but no [`DoorEvent`] is written: nobody closed
//! it, so it names nobody, makes no noise and is not narrated. What stood
//! in each doorway is not saved; after a load or an arrival it is taken
//! again from who stands there before anyone moves.

use atglyph_core::turn::BASE_ACTION_COST;
use atglyph_core::{Direction, Point};
use atglyph_grid::TileId;
use atglyph_rules::{TagId, Wits};
use bevy::prelude::*;

use crate::components::{MyTurn, Position};
use crate::items::{Inventory, Tagged, carries_tag};
use crate::minds::Intelligence;
use crate::places::{MapId, OnMap};
use crate::turn::{Action, Intent, Occupancy, Resolution};
use crate::world::WorldMap;

/// Open the door in the next cell in this direction.
///
/// Refused when there is nothing there that opens, or the actor lacks the
/// wits to. The actor stays where it stands: going through is the next step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Open(pub Direction);
impl Action for Open {}

/// Close the door in the next cell in this direction.
///
/// Refused when there is nothing there that closes, or when anything at all
/// stands or lies in the doorway: a door does not close on a body, a dropped
/// sword or a lantern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Close(pub Direction);
impl Action for Close {}

/// A door was opened or closed, for narration.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub enum DoorEvent {
    /// `actor` opened the door at `at`.
    Opened {
        /// Who.
        actor: Entity,
        /// Where.
        at: Point,
    },
    /// `actor` closed the door at `at`.
    Closed {
        /// Who.
        actor: Entity,
        /// Where.
        at: Point,
    },
}

/// What working a door costs, where a game wants it other than a turn.
///
/// Optional: with no `DoorRules` in the world an opening costs
/// [`BASE_ACTION_COST`], the same as `DoorRules::default()`. The cost is
/// the opening's own, before speed, and it is charged at the common pace
/// ([`Pace::Other`](crate::turn::Pace::Other)), so a game that splits its
/// paces cannot reach it through a mover's `Speed`: this is the one place to
/// make an opening part of the step through. A refused opening stays free
/// for the player and closing a door keeps its common cost.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct DoorRules {
    /// Hundredths of a step an opened door costs, before speed.
    pub open_cost: u32,
}

impl Default for DoorRules {
    fn default() -> Self {
        Self { open_cost: BASE_ACTION_COST }
    }
}

/// Whether an actor with `intelligence` may open and close doors: when it
/// has the wits, or carries none.
pub(crate) fn works_doors(intelligence: Option<&Intelligence>) -> bool {
    intelligence.is_none_or(|i| i.0.has(Wits::OPENS_DOORS))
}

/// Anything with a position, for asking whether a doorway is clear.
type Lying<'w, 's> = Query<'w, 's, (&'static Position, Option<&'static OnMap>)>;

/// Whether anything at all stands or lies at `at` of the current map
/// `here`: a body, living or not, a dropped sword or a lantern. A door
/// does not close on any of them, by hand or by itself.
fn in_the_doorway(at: Point, here: MapId, occupancy: &Occupancy, lying: &Lying) -> bool {
    occupancy.is_occupied(at) || lying.iter().any(|(p, on)| p.0 == at && on.map_or(MapId::ZERO, |m| m.0) == here)
}

/// Closes the door at `at` into `shut`: the one way a door is closed, by
/// hand or by itself. Setting the tile moves the map's opacity epoch, so
/// light and every viewshed are cast again.
fn close(map: &mut WorldMap, at: Point, shut: TileId) {
    map.set_tile(at, shut);
}

/// The doorways of doors that shut, on the current map, that had something
/// in them at the end of the last pass: a door shuts only once the last
/// thing in it has left.
///
/// Not saved, since who stands where is saved already: whenever it is
/// missing, after a load or an arrival, it is taken again from who stands
/// in the doorways, at the start of the next pass before anyone moves.
#[derive(Resource, Debug, Default)]
pub(crate) struct Doorways {
    /// The map and its arrival the memory was taken on; any other is a
    /// memory missing.
    of: Option<(MapId, u64)>,
    /// The cells with something in them, in order.
    occupied: Vec<Point>,
}

/// Each cell of the current map holding a door that shuts, in order, with
/// what it shuts into and whether anything is in it. Nothing is read for a
/// map with no door that shuts open on it, the cells being the map's index.
fn doorways(map: &WorldMap, occupancy: &Occupancy, lying: &Lying) -> Vec<(Point, TileId, bool)> {
    let (here, tables) = (map.current(), map.tables());
    let mut cells = Vec::new();
    for (id, &shuts) in tables.shuts.iter().enumerate() {
        // The registry refuses a tile that shuts with nothing to close into.
        let Some(shut) = tables.closes[id].filter(|_| shuts) else { continue };
        cells.extend(map.cells_of(TileId(id as u16)).map(|at| (at, shut, in_the_doorway(at, here, occupancy, lying))));
    }
    cells.sort_unstable_by_key(|&(at, _, _)| at);
    cells
}

/// Whether any tile shuts by itself, so a game with none reads nothing.
fn any_shuts(map: &WorldMap) -> bool {
    map.tables().shuts.contains(&true)
}

/// At the start of a pass, takes again what is in each doorway when the
/// memory is missing, after a load or an arrival, so a door stepped out of
/// first thing shuts as it would have.
pub(crate) fn remember_doorways(map: Res<WorldMap>, occupancy: Res<Occupancy>, lying: Lying, mut memory: ResMut<Doorways>) {
    let key = (map.current(), map.arrival());
    if memory.of == Some(key) || !any_shuts(&map) {
        return;
    }
    memory.of = Some(key);
    memory.occupied = doorways(&map, &occupancy, &lying).into_iter().filter(|&(_, _, full)| full).map(|(at, _, _)| at).collect();
}

/// Shuts every door that shuts on the current map whose last thing left it
/// this pass, decided over every doorway first and then made, and keeps
/// what is in each doorway now for the next pass.
///
/// A cell is a doorway while its tile still shuts, so a door burned or
/// changed into another tile is never shut again. On a pass that arrived
/// on the map the memory is another map's, so nothing shuts and it is
/// only taken.
pub(crate) fn shut_doors(mut map: ResMut<WorldMap>, occupancy: Res<Occupancy>, lying: Lying, mut memory: ResMut<Doorways>) {
    if !any_shuts(&map) {
        return;
    }
    let key = (map.current(), map.arrival());
    let cells = doorways(&map, &occupancy, &lying);
    let held = memory.of == Some(key);
    let left: Vec<(Point, TileId)> =
        cells.iter().filter(|&&(at, _, full)| held && !full && memory.occupied.binary_search(&at).is_ok()).map(|&(at, shut, _)| (at, shut)).collect();
    memory.of = Some(key);
    memory.occupied = cells.into_iter().filter(|&(_, _, full)| full).map(|(at, _, _)| at).collect();
    // Through the map's `ResMut` only when a door shuts, so a pass that
    // shut nothing leaves the map unchanged to whatever watches for it.
    for (at, shut) in left {
        close(&mut map, at, shut);
    }
}

/// Who may be opening a door, and what they carry.
type Openers<'w, 's> = Query<'w, 's, (&'static Position, Option<&'static Intelligence>, Option<&'static Tagged>, Option<&'static Inventory>), With<MyTurn>>;

/// Resolves [`Open`] for the actor holding the turn.
///
/// A door under a [`Lock`](crate::places::Lock) opens only for an opener
/// carrying its tag, by the rule an offer's need is asked by too, and
/// spends the lock when it does; a seal opens for nobody. Refused, either
/// is the free refusal any door that will not open is, so the player is
/// not charged for trying a key it lacks.
pub(crate) fn resolve_opens(
    mut intents: MessageReader<Intent<Open>>,
    mut resolution: Resolution,
    mut map: ResMut<WorldMap>,
    openers: Openers,
    tagged: Query<&Tagged>,
    mut doors: MessageWriter<DoorEvent>,
    rules: Option<Res<DoorRules>>,
) {
    let open_cost = rules.map_or(BASE_ACTION_COST, |r| r.open_cost);
    for intent in intents.read() {
        let actor = intent.actor;
        if !resolution.claim(actor) {
            continue;
        }
        let Ok((pos, intelligence, own, bag)) = openers.get(actor) else {
            resolution.failed(actor, BASE_ACTION_COST);
            continue;
        };
        let at = pos.0 + intent.action.0.offset();
        let lock = map.lock(at);
        let unlocked = lock.is_none_or(|l| l.key.is_some_and(|key| carries_tag(TagId::from_raw(key), own, bag, |item| tagged.get(item).ok())));
        match map.opens(at) {
            Some(open) if works_doors(intelligence) && unlocked => {
                if lock.is_some() {
                    let here = map.current();
                    map.unlock(here, at);
                }
                map.set_tile(at, open);
                doors.write(DoorEvent::Opened { actor, at });
                resolution.done(actor, open_cost);
            }
            _ => resolution.failed(actor, BASE_ACTION_COST),
        }
    }
}

/// Resolves [`Close`] for the actor holding the turn.
pub(crate) fn resolve_closes(
    mut intents: MessageReader<Intent<Close>>,
    mut resolution: Resolution,
    mut map: ResMut<WorldMap>,
    occupancy: Res<Occupancy>,
    closers: Query<(&Position, Option<&Intelligence>), With<MyTurn>>,
    lying: Lying,
    mut doors: MessageWriter<DoorEvent>,
) {
    let here = map.current();
    for intent in intents.read() {
        let actor = intent.actor;
        if !resolution.claim(actor) {
            continue;
        }
        let Ok((pos, intelligence)) = closers.get(actor) else {
            resolution.failed(actor, BASE_ACTION_COST);
            continue;
        };
        let at = pos.0 + intent.action.0.offset();
        match map.closes(at) {
            Some(shut) if works_doors(intelligence) && !in_the_doorway(at, here, &occupancy, &lying) => {
                close(&mut map, at, shut);
                doors.write(DoorEvent::Closed { actor, at });
                resolution.done(actor, BASE_ACTION_COST);
            }
            _ => resolution.failed(actor, BASE_ACTION_COST),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::{Actor, Blocks, Player, RevealsMap, Viewshed};
    use crate::state::EngineState;
    use crate::testing::headless_app;
    use crate::turn::{Step, Turns};
    use atglyph_grid::TileRegistry;

    /// Every door event, recorded by a reader: when a headless app swaps its
    /// message buffers depends on wall time, so a peek can miss one.
    #[derive(Resource, Default)]
    struct Heard(Vec<DoorEvent>);

    fn hear(mut events: MessageReader<DoorEvent>, mut heard: ResMut<Heard>) {
        heard.0.extend(events.read().copied());
    }

    struct Rig {
        app: App,
        player: Entity,
        start: Point,
        tiles: TileRegistry,
    }

    impl Rig {
        /// A player on open ground with the door east of it set to `door`.
        fn new(door: &str) -> Self {
            Self::with(door, |_| {})
        }

        /// [`new`](Self::new) over the standard tiles and those `register`
        /// adds.
        fn with(door: &str, register: impl FnOnce(&mut TileRegistry)) -> Self {
            let mut app = headless_app();
            app.add_plugins(crate::fov::FovPlugin);
            app.init_resource::<Heard>().add_systems(PostUpdate, hear);
            let mut tiles = TileRegistry::standard();
            register(&mut tiles);
            let start = crate::testing::ground_with(&mut app, tiles.clone());
            let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(8), RevealsMap)).id();
            app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
            app.update();
            app.update();
            let mut rig = Self { app, player, start, tiles };
            rig.set(rig.door(), door);
            rig.app.update();
            rig
        }

        fn door(&self) -> Point {
            self.start.offset(1, 0)
        }

        fn set(&mut self, at: Point, tile: &str) {
            let id = self.tiles.expect(tile);
            assert!(self.app.world_mut().resource_mut::<WorldMap>().set_tile(at, id));
        }

        fn is(&self, at: Point, tile: &str) -> bool {
            self.app.world().resource::<WorldMap>().tile(at) == Some(self.tiles.expect(tile))
        }

        fn act<A: Action>(&mut self, action: A) {
            self.app.world_mut().write_message(Intent::new(self.player, action));
            self.app.update();
        }

        fn now(&self) -> u32 {
            self.app.world().resource::<Turns>().now()
        }

        fn at(&self) -> Point {
            self.app.world().get::<Position>(self.player).unwrap().0
        }
    }

    /// A door that shuts by itself: "swing", shut and hiding what is past
    /// it, and "swing_open", which shuts once nothing is in it.
    fn swinging(tiles: &mut TileRegistry) {
        let shut = atglyph_grid::TileProps::named("swing").passable(true).opaque(true).blocks_projectiles(true).opens_to("swing_open");
        tiles.register(shut).unwrap();
        tiles.register(atglyph_grid::TileProps::floor("swing_open").closes_to("swing").shuts()).unwrap();
    }

    #[test]
    fn a_door_that_shuts_closes_once_nobody_stands_in_it() {
        let mut rig = Rig::with("swing", swinging);
        let door = rig.door();
        rig.act(Open(Direction::East));
        rig.act(crate::turn::Wait);
        assert!(rig.is(door, "swing_open"), "opened and never entered, it stays open, so the opener can step through");

        rig.act(Step(Direction::East));
        rig.act(crate::turn::Wait);
        assert!(rig.is(door, "swing_open"), "it stays open while somebody stands in it");

        rig.act(Step(Direction::East));
        assert!(rig.is(door, "swing"), "and shuts the turn the last of them leaves it");
        let behind = rig.start.offset(-1, 0);
        assert!(!rig.app.world().get::<Viewshed>(rig.player).unwrap().can_see(behind), "and sight is cast again, so what is past it is hidden");
        assert_eq!(rig.app.world().resource::<Heard>().0, vec![DoorEvent::Opened { actor: rig.player, at: door }], "shutting by itself, it names nobody");
    }

    #[test]
    fn a_door_that_shuts_stays_open_while_an_item_lies_in_it() {
        let mut rig = Rig::with("swing_open", swinging);
        let door = rig.door();
        rig.act(Step(Direction::East));
        let sword = rig.app.world_mut().spawn((crate::items::Item, Position(door))).id();
        rig.act(Step(Direction::East));
        rig.act(crate::turn::Wait);
        assert!(rig.is(door, "swing_open"), "the player has left, but the sword still lies in it");

        rig.app.world_mut().entity_mut(sword).despawn();
        rig.act(crate::turn::Wait);
        assert!(rig.is(door, "swing"), "taken up, the last thing in it is gone and it shuts");
    }

    #[test]
    fn a_door_without_shuts_stays_open_as_before() {
        let mut rig = Rig::with("door_open", swinging);
        let door = rig.door();
        rig.act(Step(Direction::East));
        rig.act(Step(Direction::East));
        rig.act(crate::turn::Wait);
        assert!(rig.is(door, "door_open"), "a door that does not shut stays as it was left");

        // A door that shuts, burned to an open doorway while someone stood
        // in it, is a door no more.
        rig.act(Step(Direction::West));
        rig.set(door, "swing_open");
        rig.act(crate::turn::Wait);
        rig.set(door, "floor");
        rig.act(Step(Direction::East));
        rig.act(crate::turn::Wait);
        assert!(rig.is(door, "floor"), "what it has become is never shut");
    }

    /// The memory of who stood in a doorway is not saved: a load builds it
    /// again from who stands there before anyone moves, so stepping out of a
    /// door the first thing after a load shuts it as it would have.
    #[test]
    fn a_door_that_shuts_shuts_behind_whoever_stood_in_it_when_the_game_was_loaded() {
        let mut rig = Rig::with("swing_open", swinging);
        let door = rig.door();
        rig.act(Step(Direction::East));
        assert_eq!(rig.at(), door);
        let mut map = rig.app.world_mut().resource_mut::<WorldMap>();
        let save = map.export();
        map.import(save);

        rig.act(Step(Direction::East));
        assert!(rig.is(door, "swing"), "it shuts behind them all the same");
    }

    #[test]
    fn opening_a_closed_door_spends_the_turn_where_you_stand_and_a_step_into_one_is_refused() {
        let mut rig = Rig::new("door_closed");
        let beyond = rig.start.offset(3, 0);
        assert!(!rig.app.world().get::<Viewshed>(rig.player).unwrap().can_see(beyond), "the closed door hides what is past it");

        rig.act(Step(Direction::East));
        assert!(rig.is(rig.door(), "door_closed"), "a step is a step: it does not work a latch");
        assert_eq!((rig.at(), rig.now()), (rig.start, 0), "refused, for nothing");

        rig.act(Open(Direction::East));
        assert!(rig.is(rig.door(), "door_open"));
        assert_eq!(rig.at(), rig.start, "opening is not stepping");
        assert_eq!(rig.now(), 100, "and it took the turn");
        assert_eq!(rig.app.world().resource::<Heard>().0, vec![DoorEvent::Opened { actor: rig.player, at: rig.door() }]);
        assert!(rig.app.world().get::<Viewshed>(rig.player).unwrap().can_see(beyond), "and what was past it is in sight");

        rig.act(Step(Direction::East));
        assert_eq!(rig.at(), rig.door(), "the next step goes through");
        rig.act(Open(Direction::East));
        assert_eq!(rig.now(), 200, "open ground has nothing to open, and costs nothing to try");
    }

    #[test]
    fn a_door_closes_from_beside_it_unless_something_lies_in_the_doorway() {
        let mut rig = Rig::new("door_open");
        let door = rig.door();
        let lantern = rig.app.world_mut().spawn(Position(door)).id();
        rig.app.update();

        rig.act(Close(Direction::East));
        assert!(rig.is(door, "door_open"), "it will not close on what lies there");
        assert_eq!(rig.now(), 0, "and trying cost nothing");

        rig.app.world_mut().entity_mut(lantern).despawn();
        rig.act(Close(Direction::East));
        assert!(rig.is(door, "door_closed"));
        assert_eq!(rig.now(), 100);
        assert_eq!(rig.app.world().resource::<Heard>().0, vec![DoorEvent::Closed { actor: rig.player, at: door }]);

        rig.act(Close(Direction::East));
        assert_eq!(rig.now(), 100, "a closed door has nothing left to close, and costs nothing to try");
        rig.act(Close(Direction::West));
        assert_eq!(rig.now(), 100, "nor does open ground");
    }

    /// A mover that opens doors paths over the opening view, where a closed
    /// door can be entered at its opening's cost; the way it is handed past
    /// the door's corner is still one the move resolver takes, since both
    /// ask one corner rule, and never a diagonal it refuses every turn.
    #[test]
    fn a_way_through_the_opening_view_never_squeezes_past_a_closed_doors_corner() {
        let mut rig = Rig::new("door_closed");
        // The door is east; the goal north of it, one diagonal away past
        // the door's corner, or two straight steps round it.
        let goal = rig.door().offset(0, -1);
        let step = {
            let map = rig.app.world().resource::<WorldMap>();
            let view = map.opening_view();
            let mut flood = atglyph_grid::DijkstraMap::covering(&view);
            flood.build(&view, [map.to_local(goal).unwrap()], atglyph_grid::PathRules::default());
            let next = flood.descend(map.to_local(rig.start).unwrap()).expect("a way to the goal");
            Direction::between(map.to_local(rig.start).unwrap(), next).expect("a neighbour")
        };
        rig.act(Step(step));
        assert_ne!(rig.at(), rig.start, "the step the way began with, {step:?}, is taken, not refused");
    }

    #[test]
    fn an_actor_without_the_wits_for_doors_is_stopped_by_one() {
        let mut rig = Rig::new("door_closed");
        rig.app.world_mut().entity_mut(rig.player).insert(Intelligence(Wits::ANIMAL));
        rig.act(Open(Direction::East));
        assert!(rig.is(rig.door(), "door_closed"), "a paw does not work a latch");
        assert_eq!((rig.at(), rig.now()), (rig.start, 0), "refused, where it stood, for nothing");

        rig.set(rig.door(), "door_open");
        rig.act(Close(Direction::East));
        assert!(rig.is(rig.door(), "door_open"), "nor close one");
    }

    #[test]
    fn an_opening_costs_what_the_door_rules_say() {
        use crate::components::Speed;
        use crate::turn::TurnRules;
        // (rules, split paces, speed, what the opening costs)
        let cases = [
            (Some(DoorRules { open_cost: 1 }), false, 50, atglyph_core::turn::scaled_cost(1, 50)),
            (None, false, 100, BASE_ACTION_COST),
            (Some(DoorRules::default()), false, 100, BASE_ACTION_COST),
            (Some(DoorRules { open_cost: 1 }), true, 200, 1),
        ];
        for (rules, split, speed, cost) in cases {
            let mut rig = Rig::new("door_closed");
            if let Some(rules) = rules {
                rig.app.insert_resource(rules);
            }
            if split {
                rig.app.insert_resource(TurnRules::new().split_paces(20..=500, 25..=400));
            }
            rig.app.world_mut().entity_mut(rig.player).insert(Speed(speed));
            rig.act(Open(Direction::East));
            assert!(rig.is(rig.door(), "door_open"));
            assert_eq!(rig.now(), cost, "{rules:?}, split {split}, speed {speed}");
        }
    }

    /// A place with one door, joined `join` as growth joins a piece, and a
    /// player beside it carrying a key tagged `carried`, if anything.
    struct Vault {
        app: App,
        player: Entity,
        door: Point,
        tiles: TileRegistry,
    }

    const KEY: u32 = 3;
    const PLACE: MapId = MapId(1);

    impl Vault {
        fn new(join: atglyph_mapgen::Join, carried: Option<u32>) -> Self {
            use atglyph_mapgen::{BaseContext, Opening};
            let mut app = headless_app();
            let mut tiles = TileRegistry::standard();
            tiles.register(atglyph_grid::TileProps::wall("vault door").opens_to("door_open")).unwrap();
            let (wall, floor) = (tiles.expect("wall"), tiles.expect("floor"));
            let mut ctx = BaseContext::blank(9, 3, tiles.clone(), wall);
            for x in 1..8 {
                ctx.terrain_mut().set(Point::new(x, 1), floor);
            }
            let (start, door) = (Point::new(2, 1), Point::new(3, 1));
            ctx.terrain_mut().set(door, tiles.expect("vault door"));
            ctx.emit(Opening { cells: vec![door], facing: Direction::East, areas: (0, 1), join });
            ctx.emit(atglyph_mapgen::passes::StartPoint(start));
            let build = crate::places::PlaceBuild::from_context(ctx).unwrap();
            let mut world = WorldMap::new(tiles.tables());
            world.install_place(PLACE, build);
            world.switch_to(PLACE);
            app.insert_resource(world);
            let bag = Inventory { items: carried.map(|tag| app.world_mut().spawn(Tagged(vec![TagId::from_raw(tag)])).id()).into_iter().collect() };
            let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), OnMap(PLACE), Viewshed::new(8), bag)).id();
            app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
            app.update();
            app.update();
            Self { app, player, door, tiles }
        }

        fn open(&mut self) {
            self.app.world_mut().write_message(Intent::new(self.player, Open(Direction::East)));
            self.app.update();
        }

        fn is(&self, tile: &str) -> bool {
            self.app.world().resource::<WorldMap>().tile(self.door) == Some(self.tiles.expect(tile))
        }

        fn now(&self) -> u32 {
            self.app.world().resource::<Turns>().now()
        }
    }

    #[test]
    fn a_locked_join_opens_only_for_an_opener_carrying_its_tag_and_opened_stays_open() {
        for carried in [None, Some(KEY + 1)] {
            let mut vault = Vault::new(atglyph_mapgen::Join::Locked(KEY), carried);
            vault.open();
            assert!(vault.is("vault door"), "carrying {carried:?}: it stays shut");
            assert_eq!(vault.now(), 0, "carrying {carried:?}: and trying cost nothing");
        }
        let mut vault = Vault::new(atglyph_mapgen::Join::Locked(KEY), Some(KEY));
        vault.open();
        assert!(vault.is("door_open"), "the key's carrier opens it");
        assert_eq!(vault.now(), 100);
        assert_eq!(vault.app.world().resource::<WorldMap>().lock(vault.door), None, "and the lock is spent");

        // Tagged itself, with no key in its bag: a game's say-so is as good as a key.
        let mut warden = Vault::new(atglyph_mapgen::Join::Locked(KEY), None);
        warden.app.world_mut().entity_mut(warden.player).insert(Tagged(vec![TagId::from_raw(KEY)]));
        warden.open();
        assert!(warden.is("door_open"), "an opener tagged with it opens it");
    }

    #[test]
    fn a_sealed_join_opens_for_nobody_until_the_game_lifts_it() {
        let mut vault = Vault::new(atglyph_mapgen::Join::Sealed, Some(KEY));
        vault.open();
        assert!(vault.is("vault door"), "no key opens a seal");
        let door = vault.door;
        let lifted = vault.app.world_mut().resource_mut::<WorldMap>().unlock(PLACE, door);
        assert_eq!(lifted, Some(crate::places::Lock { at: door, key: None }));
        vault.open();
        assert!(vault.is("door_open"), "lifted, it opens like any door");
    }
}
