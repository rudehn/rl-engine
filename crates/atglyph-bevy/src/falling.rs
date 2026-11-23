//! Falling: a body over a chasm goes to the floor below.
//!
//! A cell whose [`Footing`] is [`Drop`](Footing::Drop) holds nobody up.
//! Whoever is on one when the moves of a pass are done, by a step off the
//! edge, a shove, or a bridge burnt from under them, is sent to the floor
//! below on the game's [`Ladder`](crate::places::Ladder), to the open cell
//! nearest the one they fell from, and [`Fell`] says so once they are there,
//! for the game to hurt them by its own rule.
//!
//! A walk key never takes the player over an edge by accident. A
//! [`Bump`](crate::bump::Bump) at a chasm is refused with the turn kept and
//! reported as [`Balked`]; the same bump again is a [`Leap`]. A bump at lava
//! is refused every time.

use atglyph_core::Direction;
use atglyph_core::Point;
use atglyph_core::turn::{BASE_ACTION_COST, step_cost};
use atglyph_grid::Footing;
use bevy::prelude::*;

use crate::combat::Dead;
use crate::components::{Actor, Position};
use crate::places::{Arrive, Destination, MapId, OnMap, PlaceRulesRes, Transition, WarpRequest};
use crate::turn::{Action, ActionDone, Intent, Occupancy, Pace, Resolution, Stepped, TurnHolder, corner_ok};
use crate::world::WorldMap;

/// Step off the edge, onto a chasm, on purpose: what a second
/// [`Bump`](crate::bump::Bump) the same way comes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Leap(pub Direction);
impl Action for Leap {}

/// The way the player last balked at a chasm, so the same way again goes
/// over. Gone as soon as they do anything else.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Leaning(pub(crate) Direction);

/// A walk key was refused at the edge of a liquid, the turn kept: what a
/// game tells the player, a chasm being one more press away and lava never.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Balked {
    /// Who.
    pub actor: Entity,
    /// The cell it would have stepped onto.
    pub at: Point,
    /// What is there.
    pub footing: Footing,
}

/// A body fell a floor and has landed: what a game hurts it by.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fell {
    /// Who.
    pub actor: Entity,
    /// The floor it fell from.
    pub from: MapId,
    /// The floor it landed on.
    pub to: MapId,
    /// Where it landed.
    pub at: Point,
    /// What it landed on.
    pub landed: Footing,
    /// Whether what it landed on is water, deep or shallow.
    pub douses: bool,
}

/// Resolves a [`Leap`]: a step onto a chasm, by the corner rule of any step.
pub(crate) fn resolve_leaps(
    mut intents: MessageReader<Intent<Leap>>,
    mut resolution: Resolution,
    map: Res<WorldMap>,
    mut occupancy: ResMut<Occupancy>,
    mut actors: TurnHolder,
    mut stepped: MessageWriter<Stepped>,
) {
    for intent in intents.read() {
        if !resolution.claim(intent.actor) {
            continue;
        }
        let Ok((mut pos, viewshed, blocks, passes)) = actors.get_mut(intent.actor) else {
            resolution.failed_as(intent.actor, BASE_ACTION_COST, Pace::Move);
            continue;
        };
        let dir = intent.action.0;
        let target = pos.0 + dir.offset();
        let passes = passes.copied().unwrap_or_default();
        if map.footing(target) != Footing::Drop || occupancy.is_occupied(target) || !corner_ok(&map, pos.0, dir, passes) {
            resolution.failed_as(intent.actor, BASE_ACTION_COST, Pace::Move);
            continue;
        }
        if blocks {
            occupancy.relocate(intent.actor, pos.0, target);
        }
        stepped.write(Stepped { actor: intent.actor, from: pos.0, to: target });
        pos.0 = target;
        if let Some(mut v) = viewshed {
            v.dirty = true;
        }
        resolution.done_as(intent.actor, step_cost(BASE_ACTION_COST, dir.is_diagonal()), Pace::Move);
    }
}

/// Everyone alive who could be over a chasm, and where.
type Bodies<'w, 's> = Query<'w, 's, (Entity, &'static Position, Option<&'static OnMap>), (With<Actor>, Without<Dead>, Without<Transition>)>;

/// Sends whoever is over a chasm of the current map to the floor below.
/// A floor with none below holds them up: a game's last floor has no chasm.
pub(crate) fn fall_bodies(rules: Option<Res<PlaceRulesRes>>, map: Res<WorldMap>, bodies: Bodies, mut warps: MessageWriter<WarpRequest>) {
    let here = map.current();
    let falling: Vec<(Entity, Point)> = bodies
        .iter()
        .filter(|(_, pos, on)| on.map_or(MapId::ZERO, |m| m.0) == here && map.footing(pos.0) == Footing::Drop)
        .map(|(e, pos, _)| (e, pos.0))
        .collect();
    if falling.is_empty() {
        return;
    }
    let Some(below) = rules.and_then(|r| r.0.ladder()).and_then(|ladder| ladder.below(here)) else { return };
    for (actor, at) in falling {
        warps.write(WarpRequest::new(actor, Destination::Place { map: below, arrive: Arrive::Near(at) }));
    }
}

/// Forgets a balk at a chasm once its maker has done anything else.
pub(crate) fn forget_leaning(mut done: MessageReader<ActionDone>, leaning: Query<(), With<Leaning>>, mut commands: Commands) {
    for d in done.read() {
        if leaning.contains(d.actor) {
            commands.entity(d.actor).remove::<Leaning>();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bump::Bump;
    use crate::combat::{CombatPlugin, Faction, Health};
    use crate::components::{Blocks, MyTurn, Player, Viewshed};
    use crate::minds::{Intelligence, Mind, MindsPlugin, Perception};
    use crate::places::{Ladder, PlaceBuild, PlaceEntered, PlaceRules, StairLook};
    use crate::state::EngineState;
    use crate::testing::{headless_app, lay_tile, stand_on};
    use crate::turn::{Passes, Wait};
    use atglyph_core::{GridRect, PlaceSeed, geometry};
    use atglyph_grid::{Light, Rgb, Terrain, TileId, TileProps, TileRegistry, TileTables};
    use atglyph_mapgen::BuildError;
    use atglyph_rules::ai::tactics::Hunt;
    use atglyph_rules::{Brain, Wits};
    use std::sync::Arc;

    const TOP: MapId = MapId(1);
    const LOWER: MapId = MapId(2);
    /// Solid on the lower floor.
    const ROCK: GridRect = GridRect { x: 13, y: 3, width: 5, height: 5 };
    /// Deep water on the lower floor.
    const LAKE: GridRect = GridRect { x: 3, y: 13, width: 5, height: 5 };
    /// Open on both floors.
    const OPEN: Point = Point::new(10, 10);

    /// Two floors of an open room, the lower with a block of rock and a lake.
    struct TwoFloors(TileRegistry);

    impl PlaceRules for TwoFloors {
        fn build(&self, map: MapId, _: PlaceSeed) -> Result<PlaceBuild, BuildError> {
            let (wall, floor, deep) = (self.0.expect("wall"), self.0.expect("floor"), self.0.expect("deep"));
            let mut terrain = Terrain::filled(20, 20, floor);
            for i in 0..20 {
                for p in [Point::new(i, 0), Point::new(i, 19), Point::new(0, i), Point::new(19, i)] {
                    terrain.set(p, wall);
                }
            }
            if map == LOWER {
                ROCK.cells().for_each(|p| {
                    terrain.set(p, wall);
                });
                LAKE.cells().for_each(|p| {
                    terrain.set(p, deep);
                });
            }
            Ok(PlaceBuild {
                surface: Default::default(),
                terrain,
                entry: Point::new(1, 1),
                exit: Some(Point::new(18, 18)),
                spots: Vec::new(),
                locks: Vec::new(),
                secrets: Vec::new(),
                ambient: Light::DARK,
                peaceful: false,
            })
        }

        fn tiles(&self) -> TileTables {
            self.0.tables()
        }

        fn ladder(&self) -> Option<Ladder> {
            let look = |glyph, name: &str| StairLook::new(glyph, Rgb::new(255, 255, 255), name);
            Some(Ladder::new([TOP, LOWER], look('<', "up"), look('>', "down")))
        }
    }

    #[derive(Resource, Default)]
    struct Heard {
        balked: Vec<Balked>,
        fell: Vec<Fell>,
        entered: Vec<PlaceEntered>,
    }

    fn hear(mut balked: MessageReader<Balked>, mut fell: MessageReader<Fell>, mut entered: MessageReader<PlaceEntered>, mut heard: ResMut<Heard>) {
        heard.balked.extend(balked.read().copied());
        heard.fell.extend(fell.read().copied());
        heard.entered.extend(entered.read().copied());
    }

    struct Rig {
        app: App,
        player: Entity,
        chasm: TileId,
        lava: TileId,
    }

    /// The player on the top floor, its own [`Passes`] if any.
    fn rig(passes: Option<Passes>) -> Rig {
        let mut app = headless_app();
        app.add_plugins(crate::fov::FovPlugin);
        let mut tiles = TileRegistry::standard();
        let chasm = tiles.register(TileProps::named("chasm").footing(Footing::Drop)).unwrap();
        let lava = tiles.register(TileProps::named("lava").footing(Footing::Molten)).unwrap();
        tiles.register(TileProps::named("deep").footing(Footing::Deep).douses()).unwrap();
        let start = crate::testing::ground_with(&mut app, tiles.clone());
        app.insert_resource(PlaceRulesRes(Box::new(TwoFloors(tiles))))
            .insert_resource(crate::seed::Seed(crate::testing::TEST_SEED))
            .init_resource::<Heard>()
            .add_systems(PostUpdate, hear);
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(6))).id();
        if let Some(passes) = passes {
            app.world_mut().entity_mut(player).insert(passes);
        }
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
        app.world_mut().write_message(WarpRequest::into_place(player, TOP));
        app.update();
        app.update();
        Rig { app, player, chasm, lava }
    }

    impl Rig {
        fn at(&self) -> Point {
            self.app.world().get::<Position>(self.player).unwrap().0
        }

        fn floor(&self) -> MapId {
            self.app.world().resource::<WorldMap>().current()
        }

        /// A turn passing with the player waiting.
        fn pass(&mut self) {
            for _ in 0..4 {
                if self.app.world().get::<MyTurn>(self.player).is_some() {
                    self.app.world_mut().write_message(Intent::new(self.player, Wait));
                }
                self.app.update();
            }
        }

        fn bump(&mut self, dir: Direction) {
            self.app.world_mut().write_message(Intent::new(self.player, Bump(dir)));
            self.app.update();
            self.app.update();
        }

        /// The player stood at `at` with a chasm laid under them.
        fn over_a_chasm(&mut self, at: Point) {
            let chasm = self.chasm;
            stand_on(&mut self.app, self.player, at);
            lay_tile(&mut self.app, &[at], chasm);
        }
    }

    #[test]
    fn a_body_on_a_chasm_falls_to_the_floor_below_at_the_same_cell() {
        let mut r = rig(None);
        r.over_a_chasm(OPEN);
        r.pass();
        assert_eq!((r.floor(), r.at()), (LOWER, OPEN));
        let fell = &r.app.world().resource::<Heard>().fell;
        assert_eq!(fell.len(), 1, "it fell once: {fell:?}");
        assert_eq!((fell[0].from, fell[0].to, fell[0].at, fell[0].landed, fell[0].douses), (TOP, LOWER, OPEN, Footing::Ground, false));
    }

    #[test]
    fn a_fall_over_solid_rock_lands_on_the_nearest_open_cell() {
        let mut r = rig(None);
        let over = Point::new(15, 5);
        r.over_a_chasm(over);
        r.pass();
        assert_eq!(r.floor(), LOWER);
        assert!(r.app.world().resource::<WorldMap>().is_walkable(r.at()), "on floor: {:?}", r.at());
        assert_eq!(geometry::chebyshev(r.at(), over), 3, "the nearest there is: {:?}", r.at());
    }

    #[test]
    fn a_fall_onto_a_cell_someone_holds_lands_on_the_nearest_free_cell() {
        let mut r = rig(None);
        let chasm = r.chasm;
        lay_tile(&mut r.app, &[OPEN], chasm);
        let first = r.app.world_mut().spawn((Actor, Blocks, Position(OPEN), OnMap(TOP))).id();
        r.app.update();
        r.pass();
        assert_eq!(r.app.world().get::<OnMap>(first).map(|m| m.0), Some(LOWER), "the first went down");
        stand_on(&mut r.app, r.player, OPEN);
        r.pass();
        assert_eq!(r.floor(), LOWER);
        assert_eq!(r.app.world().get::<Position>(first).unwrap().0, OPEN, "and holds the cell");
        assert_eq!(geometry::chebyshev(r.at(), OPEN), 1, "so the second lands beside it: {:?}", r.at());
    }

    #[test]
    fn a_fall_to_a_floor_nobody_has_built_builds_it_and_lands_on_floor() {
        let mut r = rig(None);
        assert!(r.app.world().resource::<WorldMap>().place(LOWER).is_none(), "nobody has been there");
        r.over_a_chasm(OPEN);
        r.pass();
        let map = r.app.world().resource::<WorldMap>();
        assert!(map.place(LOWER).is_some() && map.is_walkable(r.at()));
    }

    #[test]
    fn a_swimmer_falling_over_a_lake_lands_in_the_water() {
        let mut r = rig(Some(Passes { deep: true, ..Default::default() }));
        let over = Point::new(5, 15);
        r.over_a_chasm(over);
        r.pass();
        assert_eq!((r.floor(), r.at()), (LOWER, over));
        let fell = r.app.world().resource::<Heard>().fell[0];
        assert_eq!((fell.landed, fell.douses), (Footing::Deep, true));
    }

    #[test]
    fn a_walker_falling_over_a_lake_lands_on_its_shore() {
        let mut r = rig(None);
        let over = Point::new(5, 15);
        r.over_a_chasm(over);
        r.pass();
        assert_eq!(r.app.world().resource::<WorldMap>().footing(r.at()), Footing::Ground);
        assert_eq!(geometry::chebyshev(r.at(), over), 3, "on the nearest shore: {:?}", r.at());
    }

    #[test]
    fn the_first_step_at_a_chasm_is_refused_with_the_turn_kept_and_the_second_goes_over() {
        let mut r = rig(None);
        let chasm = r.chasm;
        stand_on(&mut r.app, r.player, OPEN);
        lay_tile(&mut r.app, &[OPEN.offset(1, 0)], chasm);
        r.app.update();
        let turn = r.app.world().resource::<crate::turn::Turns>().now();
        r.bump(Direction::East);
        assert_eq!((r.floor(), r.at()), (TOP, OPEN), "not yet");
        assert_eq!(r.app.world().resource::<crate::turn::Turns>().now(), turn, "and no time passed");
        let balked = r.app.world().resource::<Heard>().balked.clone();
        assert_eq!(balked, vec![Balked { actor: r.player, at: OPEN.offset(1, 0), footing: Footing::Drop }]);
        r.bump(Direction::East);
        r.pass();
        assert_eq!((r.floor(), r.at()), (LOWER, OPEN.offset(1, 0)), "over the edge");
    }

    #[test]
    fn turning_away_from_a_chasm_forgets_the_first_step() {
        let mut r = rig(None);
        let chasm = r.chasm;
        stand_on(&mut r.app, r.player, OPEN);
        lay_tile(&mut r.app, &[OPEN.offset(1, 0)], chasm);
        r.app.update();
        r.bump(Direction::East);
        r.bump(Direction::West);
        assert_eq!(r.at(), OPEN.offset(-1, 0), "it stepped away");
        r.bump(Direction::East);
        assert_eq!(r.at(), OPEN, "and back");
        r.bump(Direction::East);
        assert_eq!((r.floor(), r.at()), (TOP, OPEN), "so the edge asks again");
        assert_eq!(r.app.world().resource::<Heard>().balked.len(), 2);
    }

    #[test]
    fn a_step_into_lava_is_always_refused_with_the_turn_kept() {
        let mut r = rig(None);
        let lava = r.lava;
        stand_on(&mut r.app, r.player, OPEN);
        lay_tile(&mut r.app, &[OPEN.offset(1, 0)], lava);
        r.app.update();
        let turn = r.app.world().resource::<crate::turn::Turns>().now();
        for _ in 0..3 {
            r.bump(Direction::East);
        }
        assert_eq!(r.at(), OPEN, "never");
        assert_eq!(r.app.world().resource::<crate::turn::Turns>().now(), turn, "and no time passed");
        let balked = &r.app.world().resource::<Heard>().balked;
        assert_eq!(balked.len(), 3);
        assert!(balked.iter().all(|b| b.footing == Footing::Molten));
    }

    #[test]
    fn a_mind_never_steps_into_a_chasm() {
        let mut r = rig(None);
        r.app.add_plugins((CombatPlugin, MindsPlugin));
        let sides = crate::testing::two_sides(&mut r.app);
        let chasm = r.chasm;
        let line: Vec<Point> = (1..19).map(|y| Point::new(OPEN.x + 2, y)).collect();
        lay_tile(&mut r.app, &line, chasm);
        stand_on(&mut r.app, r.player, OPEN);
        r.app.world_mut().entity_mut(r.player).insert((Health::full(30), Faction(sides.ours)));
        let hunter = r
            .app
            .world_mut()
            .spawn((
                Actor,
                Blocks,
                Position(OPEN.offset(4, 0)),
                OnMap(TOP),
                Health::full(20),
                Faction(sides.theirs),
                Perception(12),
                Intelligence(Wits::MINDLESS),
                Mind(Arc::new(Brain::new().then(Hunt))),
            ))
            .id();
        for _ in 0..8 {
            r.pass();
        }
        assert_eq!(r.app.world().get::<OnMap>(hunter).map(|m| m.0), Some(TOP), "it stayed on its floor");
        let at = r.app.world().get::<Position>(hunter).unwrap().0;
        assert_eq!(r.app.world().resource::<WorldMap>().footing(at), Footing::Ground, "and on the ground: {at:?}");
    }

    #[test]
    fn the_first_arrival_by_a_fall_says_the_cell_it_landed_on() {
        let mut r = rig(None);
        r.over_a_chasm(OPEN);
        r.pass();
        let entered = r.app.world().resource::<Heard>().entered.iter().find(|e| e.map == LOWER).copied().expect("it arrived");
        assert!(entered.first);
        assert_eq!(entered.arrived, OPEN, "where it landed");
        assert_ne!(entered.arrived, entered.entry, "and not the floor's way in");
    }
}
