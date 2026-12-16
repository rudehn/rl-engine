//! Falling: a body over a chasm goes to the floor below.
//!
//! A cell whose [`Footing`] is [`Drop`](Footing::Drop) holds nobody up.
//! Whoever is on one when the moves of a pass are done, by a step off the
//! edge, a shove, or a bridge burnt from under them, is sent to the floor
//! below on the game's [`Ladder`](crate::places::Ladder), to the open cell
//! nearest the one they fell from that is no stair, and [`Fell`] says so
//! once they are there, for the game to hurt them by its own rule.
//!
//! A walk key never takes the player over an edge by accident. A
//! [`Bump`](crate::bump::Bump) at a chasm is refused with the turn kept and
//! reported as [`Balked`]; the same bump again is a [`Leap`]. A bump at lava
//! is refused every time.
//!
//! Force goes where a walk key will not. A shove or a pull carries a body
//! across deep water and onto a chasm or lava, and a forced move ending on
//! lava is a [`Plunged`] for the game to answer. A body left where it cannot
//! stand, a land creature in deep water, [`Flounder`]s for the nearest cell
//! it can, and does nothing else until it is there.

use std::collections::{BTreeSet, VecDeque};

use atglyph_core::Direction;
use atglyph_core::Point;
use atglyph_core::turn::{BASE_ACTION_COST, step_cost};
use atglyph_grid::Footing;
use bevy::prelude::*;

use crate::combat::Dead;
use crate::components::{Actor, Position};
use crate::items::Item;
use crate::places::{Arrive, Destination, MapId, OnMap, PlaceRulesRes, Transition, WarpRequest};
use crate::turn::{Action, ActionDone, Grasp, Intent, Occupancy, Pace, Passes, Resolution, Stepped, TurnHolder, corner_ok, stands};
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

/// A forced move ended on lava: what the game answers, since whether that
/// is the end of them is the game's to say.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plunged {
    /// Who.
    pub actor: Entity,
    /// The cell of lava.
    pub at: Point,
}

/// A step out of a liquid by one put there who cannot stand in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Flounder(pub Direction);
impl Action for Flounder {}

/// Takes `actor` a step `dir` onto a cell `allowed` accepts and nobody
/// holds, by the corner rule of any step, or spends its turn trying; and
/// never one held in place by a grapple, refused as a step is.
fn step_into(
    actor: Entity,
    dir: Direction,
    allowed: impl Fn(Point) -> bool,
    (map, occupancy, actors): (&WorldMap, &mut Occupancy, &mut TurnHolder),
    (resolution, grasp): (&mut Resolution, &mut Grasp),
    stepped: &mut MessageWriter<Stepped>,
) {
    if !resolution.claim(actor) {
        return;
    }
    let Ok((mut pos, viewshed, blocks, passes)) = actors.get_mut(actor) else {
        resolution.failed_as(actor, BASE_ACTION_COST, Pace::Move);
        return;
    };
    if grasp.refuses(actor, pos.0) {
        resolution.failed_as(actor, BASE_ACTION_COST, Pace::Move);
        return;
    }
    let target = pos.0 + dir.offset();
    if !allowed(target) || occupancy.is_occupied(target) || !corner_ok(map, pos.0, dir, passes.copied().unwrap_or_default()) {
        resolution.failed_as(actor, BASE_ACTION_COST, Pace::Move);
        return;
    }
    if blocks {
        occupancy.relocate(actor, pos.0, target);
    }
    stepped.write(Stepped { actor, from: pos.0, to: target });
    pos.0 = target;
    if let Some(mut v) = viewshed {
        v.dirty = true;
    }
    resolution.done_as(actor, step_cost(BASE_ACTION_COST, dir.is_diagonal()), Pace::Move);
}

/// Resolves a [`Leap`]: a step onto a chasm.
pub(crate) fn resolve_leaps(
    mut intents: MessageReader<Intent<Leap>>,
    mut resolution: Resolution,
    map: Res<WorldMap>,
    mut occupancy: ResMut<Occupancy>,
    mut actors: TurnHolder,
    mut stepped: MessageWriter<Stepped>,
    mut grasp: Grasp,
) {
    for intent in intents.read() {
        let onto_chasm = |p: Point| map.footing(p) == Footing::Drop;
        step_into(intent.actor, intent.action.0, onto_chasm, (&map, &mut occupancy, &mut actors), (&mut resolution, &mut grasp), &mut stepped);
    }
}

/// Resolves a [`Flounder`]: a step over what a body cannot stand in, on its
/// way to what it can.
pub(crate) fn resolve_flounders(
    mut intents: MessageReader<Intent<Flounder>>,
    mut resolution: Resolution,
    map: Res<WorldMap>,
    mut occupancy: ResMut<Occupancy>,
    mut actors: TurnHolder,
    mut stepped: MessageWriter<Stepped>,
    mut grasp: Grasp,
) {
    for intent in intents.read() {
        let way = |p: Point| wadeable(&map, p);
        step_into(intent.actor, intent.action.0, way, (&map, &mut occupancy, &mut actors), (&mut resolution, &mut grasp), &mut stepped);
    }
}

/// Whether a body making for the shore can cross `p`: floor, deep water or
/// lava, and never a chasm or rock.
fn wadeable(map: &WorldMap, p: Point) -> bool {
    map.is_walkable(p) || matches!(map.footing(p), Footing::Deep | Footing::Molten)
}

/// Whether a body with `passes` at `at` has been put where it cannot stand:
/// a land creature in deep water, or one of the water on dry ground. Not
/// over a chasm, which it is about to leave anyway, and not in rock, which
/// only what passes rock is ever in.
pub(crate) fn stranded(map: &WorldMap, at: Point, passes: Passes) -> bool {
    map.footing(at) != Footing::Drop && wadeable(map, at) && !stands(map, at, passes)
}

/// The first step of the shortest way from `from` to a free cell a body
/// with `passes` can stand on, over what it can wade, or `None` when every
/// such way is taken.
pub(crate) fn ashore(map: &WorldMap, occupancy: &Occupancy, from: Point, passes: Passes) -> Option<Direction> {
    let mut seen = BTreeSet::from([from]);
    let mut queue: VecDeque<(Point, Option<Direction>)> = VecDeque::from([(from, None)]);
    while let Some((p, first)) = queue.pop_front() {
        if let Some(way) = first.filter(|_| stands(map, p, passes)) {
            return Some(way);
        }
        for dir in Direction::ALL {
            let n = p + dir.offset();
            if wadeable(map, n) && !occupancy.is_occupied(n) && corner_ok(map, p, dir, passes) && seen.insert(n) {
                queue.push_back((n, first.or(Some(dir))));
            }
        }
    }
    None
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

/// On an item lava does not destroy: it is left on the nearest dry cell.
#[derive(Component, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Unburnable;

/// Everything lying on a map, and whether lava spares it.
type Things<'w, 's> =
    Query<'w, 's, (Entity, &'static mut Position, Option<&'static OnMap>, Has<Unburnable>), (With<Item>, Without<Actor>, Without<Transition>)>;

/// Takes each thing lying on a liquid of the current map where that liquid
/// takes it: deep water washes it to the nearest dry cell, a chasm drops it
/// to the floor below, and lava destroys it unless it is [`Unburnable`],
/// which it leaves on the nearest dry cell.
pub(crate) fn settle_items(
    mut commands: Commands,
    rules: Option<Res<PlaceRulesRes>>,
    map: Res<WorldMap>,
    mut things: Things,
    mut warps: MessageWriter<WarpRequest>,
) {
    let here = map.current();
    let Some(place) = map.place(here) else { return };
    let bounds = place.bounds();
    let below = rules.and_then(|r| r.0.ladder()).and_then(|ladder| ladder.below(here));
    for (thing, mut pos, on, unburnable) in &mut things {
        if on.map_or(MapId::ZERO, |m| m.0) != here {
            continue;
        }
        let footing = map.footing(pos.0);
        match (footing, below) {
            (Footing::Ground, _) => continue,
            (Footing::Drop, Some(below)) => {
                warps.write(WarpRequest::new(thing, Destination::Place { map: below, arrive: Arrive::Near(pos.0) }));
                continue;
            }
            (Footing::Molten, _) if !unburnable => {
                commands.entity(thing).despawn();
                continue;
            }
            _ => {}
        }
        if let Some(dry) = atglyph_grid::landing::nearest(pos.0, bounds, |p| map.is_walkable(p) && !place.is_stair(p)) {
            pos.0 = dry;
        }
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
    use crate::combat::{CombatPlugin, Faction, Health, MeleeAttack};
    use crate::components::{Blocks, MyTurn, Player, Viewshed};
    use crate::minds::{Intelligence, Mind, MindsPlugin, Perception};
    use crate::places::{Ladder, PlaceBuild, PlaceEntered, PlaceRules, StairLook};
    use crate::state::EngineState;
    use crate::testing::{headless_app, lay_tile, stand_on};
    use crate::turn::Wait;
    use atglyph_core::{DiceRoll, GridRect, PlaceSeed, geometry};
    use atglyph_grid::{Light, Rgb, Terrain, TileId, TileProps, TileRegistry, TileTables};
    use atglyph_mapgen::BuildError;
    use atglyph_rules::ai::tactics::{Hunt, MeleeAdjacent};
    use atglyph_rules::{Brain, Wits};
    use bevy::ecs::system::RunSystemOnce;
    use std::sync::Arc;

    const TOP: MapId = MapId(1);
    const LOWER: MapId = MapId(2);
    /// Solid on the lower floor.
    const ROCK: GridRect = GridRect { x: 13, y: 3, width: 5, height: 5 };
    /// Deep water on the lower floor.
    const LAKE: GridRect = GridRect { x: 3, y: 13, width: 5, height: 5 };
    /// Open on both floors.
    const OPEN: Point = Point::new(10, 10);

    /// The lower floor's way in, when [`TwoFloors::niche`] is set: a stair
    /// set into the west face of its rock, the open cell in front of it its
    /// landing.
    const NICHE: Point = Point::new(13, 5);
    const IN_FRONT: Point = Point::new(12, 5);

    /// Two floors of an open room, the lower with a block of rock and a
    /// lake and, with `niche`, its way in set into the rock at [`NICHE`].
    struct TwoFloors {
        tiles: TileRegistry,
        niche: bool,
    }

    impl PlaceRules for TwoFloors {
        fn build(&self, map: MapId, _: PlaceSeed) -> Result<PlaceBuild, BuildError> {
            let (wall, floor, deep) = (self.tiles.expect("wall"), self.tiles.expect("floor"), self.tiles.expect("deep"));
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
            let niche = self.niche && map == LOWER;
            if niche {
                terrain.set(NICHE, floor);
            }
            Ok(PlaceBuild {
                surface: Default::default(),
                terrain,
                entry: if niche { NICHE } else { Point::new(1, 1) },
                exit: Some(Point::new(18, 18)),
                landings: if niche { vec![(NICHE, IN_FRONT)] } else { Vec::new() },
                spots: Vec::new(),
                locks: Vec::new(),
                secrets: Vec::new(),
                ambient: Light::DARK,
                peaceful: false,
            })
        }

        fn tiles(&self) -> TileTables {
            self.tiles.tables()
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

    #[derive(Resource, Default)]
    struct HeardPlunged(Vec<Plunged>);

    fn hear_plunged(mut plunged: MessageReader<Plunged>, mut heard: ResMut<HeardPlunged>) {
        heard.0.extend(plunged.read().copied());
    }

    struct Rig {
        app: App,
        player: Entity,
        chasm: TileId,
        lava: TileId,
        deep: TileId,
    }

    /// The player on the top floor, its own [`Passes`] if any.
    fn rig(passes: Option<Passes>) -> Rig {
        rig_with(passes, false)
    }

    /// [`rig`], the lower floor's way in set into its rock with `niche`.
    fn rig_with(passes: Option<Passes>, niche: bool) -> Rig {
        let mut app = headless_app();
        app.add_plugins(crate::fov::FovPlugin);
        let mut tiles = TileRegistry::standard();
        let chasm = tiles.register(TileProps::named("chasm").footing(Footing::Drop)).unwrap();
        let lava = tiles.register(TileProps::named("lava").footing(Footing::Molten)).unwrap();
        let deep = tiles.register(TileProps::named("deep").footing(Footing::Deep).douses()).unwrap();
        tiles.register(TileProps::floor("rope").burns(100, 1, "chasm")).unwrap();
        let start = crate::testing::ground_with(&mut app, tiles.clone());
        app.insert_resource(PlaceRulesRes(Box::new(TwoFloors { tiles, niche })))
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
        Rig { app, player, chasm, lava, deep }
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

    /// A fall whose nearest open cell below is a stair set into a wall, its
    /// niche, comes down beside it: stepping into a stair takes it, so a
    /// body on one stands where nobody may.
    #[test]
    fn a_fall_whose_nearest_open_cell_below_is_a_stair_in_a_wall_never_lands_on_it() {
        let mut r = rig_with(None, true);
        let over = Point::new(14, 5);
        r.over_a_chasm(over);
        r.pass();
        assert_eq!(r.floor(), LOWER);
        assert_ne!(r.at(), NICHE, "on the stair set into the rock");
        assert!(r.app.world().resource::<WorldMap>().is_walkable(r.at()), "on floor: {:?}", r.at());
        assert_eq!(geometry::chebyshev(r.at(), over), 2, "the nearest open cell that is no stair: {:?}", r.at());
    }

    /// An arrival whose cell is taken stands on the nearest free cell, and
    /// never on a stair set into a wall beside it, though it is free.
    #[test]
    fn an_arrival_whose_cell_is_taken_never_stands_on_a_stair_in_a_wall_beside_it() {
        let mut r = rig_with(None, true);
        r.over_a_chasm(OPEN);
        r.pass();
        assert_eq!(r.floor(), LOWER);
        // The cell in front of the stair and every other cell beside it
        // taken, so the stair is the only free cell next to it.
        for p in [IN_FRONT, Point::new(11, 4), Point::new(12, 4), Point::new(11, 5), Point::new(11, 6), Point::new(12, 6)] {
            r.app.world_mut().spawn((Actor, Blocks, Position(p), OnMap(LOWER)));
        }
        r.app.update();
        r.app.world_mut().write_message(WarpRequest::new(r.player, Destination::Place { map: LOWER, arrive: Arrive::At(IN_FRONT) }));
        r.pass();
        assert_ne!(r.at(), NICHE, "on the stair set into the rock");
        assert_eq!(geometry::chebyshev(r.at(), IN_FRONT), 2, "beyond the ring taken round it: {:?}", r.at());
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

    /// `who`, at `from`, carried `cells` east by force.
    fn shoved(r: &mut Rig, who: Entity, from: Point, cells: i32) -> Point {
        let toward = from.offset(1, 0);
        r.app.world_mut().run_system_once(move |mut world: crate::effects::EffectWorld| world.slide(who, from, toward, cells)).unwrap()
    }

    /// A rig that can be shoved in, and a mind on the top floor at `at`
    /// that strikes what is beside it and hunts what it sees.
    fn with_a_monster(r: &mut Rig, at: Point) -> Entity {
        r.app.add_plugins((CombatPlugin, MindsPlugin, crate::effects::EffectsPlugin));
        let sides = crate::testing::two_sides(&mut r.app);
        r.app.world_mut().entity_mut(r.player).insert((Health::full(30), Faction(sides.ours)));
        r.app
            .world_mut()
            .spawn((
                Actor,
                Blocks,
                Position(at),
                OnMap(TOP),
                Health::full(20),
                Faction(sides.theirs),
                Perception(12),
                Intelligence(Wits::MINDLESS),
                MeleeAttack::new(sides.kind, DiceRoll::flat(5)),
                Mind(Arc::new(Brain::new().then(MeleeAdjacent).then(Hunt))),
            ))
            .id()
    }

    fn tick(r: &mut Rig) {
        if r.app.world().get::<MyTurn>(r.player).is_some() {
            r.app.world_mut().write_message(Intent::new(r.player, Wait));
        }
        r.app.update();
    }

    #[test]
    fn a_shove_carries_a_body_across_deep_water() {
        let mut r = rig(None);
        r.app.add_plugins((CombatPlugin, crate::effects::EffectsPlugin));
        crate::testing::two_sides(&mut r.app);
        let deep = r.deep;
        lay_tile(&mut r.app, &[OPEN.offset(1, 0), OPEN.offset(2, 0)], deep);
        stand_on(&mut r.app, r.player, OPEN);
        let player = r.player;
        assert_eq!(shoved(&mut r, player, OPEN, 3), OPEN.offset(3, 0), "over the water to the floor beyond");
        assert_eq!(shoved(&mut r, player, OPEN.offset(3, 0), 0), OPEN.offset(3, 0));
    }

    #[test]
    fn a_shove_stops_on_the_first_cell_of_a_chasm_and_the_body_falls() {
        let mut r = rig(None);
        r.app.add_plugins((CombatPlugin, crate::effects::EffectsPlugin));
        crate::testing::two_sides(&mut r.app);
        let chasm = r.chasm;
        lay_tile(&mut r.app, &[OPEN.offset(1, 0), OPEN.offset(2, 0), OPEN.offset(3, 0)], chasm);
        stand_on(&mut r.app, r.player, OPEN);
        let player = r.player;
        assert_eq!(shoved(&mut r, player, OPEN, 3), OPEN.offset(1, 0), "onto the first cell of it");
        r.pass();
        assert_eq!((r.floor(), r.at()), (LOWER, OPEN.offset(1, 0)), "and down");
    }

    #[test]
    fn a_shove_onto_lava_stops_there_and_says_so() {
        let mut r = rig(None);
        r.app.add_plugins((CombatPlugin, crate::effects::EffectsPlugin));
        crate::testing::two_sides(&mut r.app);
        r.app.init_resource::<HeardPlunged>().add_systems(PostUpdate, hear_plunged);
        let lava = r.lava;
        lay_tile(&mut r.app, &[OPEN.offset(1, 0), OPEN.offset(2, 0)], lava);
        stand_on(&mut r.app, r.player, OPEN);
        let player = r.player;
        assert_eq!(shoved(&mut r, player, OPEN, 3), OPEN.offset(1, 0));
        r.app.update();
        assert_eq!(r.app.world().resource::<HeardPlunged>().0, vec![Plunged { actor: player, at: OPEN.offset(1, 0) }]);
    }

    #[test]
    fn a_land_monster_in_deep_water_only_makes_for_the_shore() {
        let mut r = rig(Some(Passes { deep: true, ..Default::default() }));
        let deep = r.deep;
        let lake: Vec<Point> = GridRect::new(OPEN.x - 2, OPEN.y - 2, 5, 5).cells().collect();
        lay_tile(&mut r.app, &lake, deep);
        stand_on(&mut r.app, r.player, OPEN.offset(1, 0));
        let monster = with_a_monster(&mut r, OPEN);
        let mut ashore = false;
        for _ in 0..60 {
            let at = r.app.world().get::<Position>(monster).unwrap().0;
            if r.app.world().resource::<WorldMap>().footing(at) == Footing::Ground {
                ashore = true;
                break;
            }
            assert_eq!(r.app.world().get::<Health>(r.player).unwrap().current, 30, "it struck nobody from the water");
            tick(&mut r);
        }
        assert!(ashore, "it got out");
    }

    #[test]
    fn a_monster_stranded_with_every_shore_taken_waits_then_leaves() {
        let mut r = rig(None);
        let deep = r.deep;
        lay_tile(&mut r.app, &[OPEN], deep);
        stand_on(&mut r.app, r.player, Point::new(2, 2));
        let ring: Vec<Entity> =
            geometry::square(OPEN, 1).filter(|p| *p != OPEN).map(|p| r.app.world_mut().spawn((Blocks, Position(p), OnMap(TOP))).id()).collect();
        let monster = with_a_monster(&mut r, OPEN);
        for _ in 0..24 {
            tick(&mut r);
        }
        assert_eq!(r.app.world().get::<Position>(monster).unwrap().0, OPEN, "nowhere to go, and the turns went on");
        let gap = r.app.world().get::<Position>(ring[0]).unwrap().0;
        r.app.world_mut().despawn(ring[0]);
        for _ in 0..24 {
            tick(&mut r);
        }
        let out = r.app.world().get::<Position>(monster).unwrap().0;
        assert_ne!(out, OPEN, "out through the gap at {gap:?}");
        assert_eq!(r.app.world().resource::<WorldMap>().footing(out), Footing::Ground);
    }

    #[test]
    fn a_stranded_monster_is_back_to_its_mind_once_ashore() {
        let mut r = rig(None);
        let deep = r.deep;
        lay_tile(&mut r.app, &[OPEN], deep);
        stand_on(&mut r.app, r.player, OPEN.offset(5, 0));
        let monster = with_a_monster(&mut r, OPEN);
        for _ in 0..60 {
            tick(&mut r);
        }
        let at = r.app.world().get::<Position>(monster).unwrap().0;
        assert!(geometry::is_adjacent(at, r.at()), "it came on to the player: {at:?}");
    }

    /// `thing` lying at `at` of the floor being read, once a turn has passed.
    fn lying(r: &mut Rig, at: Point) -> Entity {
        let thing = r.app.world_mut().spawn((Item, Position(at), OnMap(TOP))).id();
        r.pass();
        thing
    }

    #[test]
    fn a_thing_landing_in_deep_water_washes_to_the_nearest_shore() {
        let mut r = rig(None);
        let deep = r.deep;
        let lake: Vec<Point> = GridRect::new(OPEN.x - 1, OPEN.y - 1, 3, 3).cells().collect();
        lay_tile(&mut r.app, &lake, deep);
        let thing = lying(&mut r, OPEN);
        let at = r.app.world().get::<Position>(thing).unwrap().0;
        assert_eq!(r.app.world().resource::<WorldMap>().footing(at), Footing::Ground, "ashore: {at:?}");
        assert_eq!(geometry::chebyshev(at, OPEN), 2, "the nearest there is: {at:?}");
    }

    #[test]
    fn a_thing_landing_in_a_chasm_is_on_the_floor_below() {
        let mut r = rig(None);
        let chasm = r.chasm;
        lay_tile(&mut r.app, &[OPEN], chasm);
        let thing = lying(&mut r, OPEN);
        assert_eq!(r.app.world().get::<OnMap>(thing).map(|m| m.0), Some(LOWER));
        assert_eq!(r.app.world().get::<Position>(thing).unwrap().0, OPEN);
        assert!(r.app.world().resource::<Heard>().fell.is_empty(), "a thing is nobody to hurt");
    }

    #[test]
    fn a_thing_landing_in_lava_is_gone() {
        let mut r = rig(None);
        let lava = r.lava;
        lay_tile(&mut r.app, &[OPEN], lava);
        let thing = lying(&mut r, OPEN);
        assert!(r.app.world().get_entity(thing).is_err(), "burnt up");
    }

    #[test]
    fn what_lava_cannot_burn_is_left_on_the_nearest_dry_cell() {
        let mut r = rig(None);
        let lava = r.lava;
        lay_tile(&mut r.app, &[OPEN], lava);
        let thing = r.app.world_mut().spawn((Item, Unburnable, Position(OPEN), OnMap(TOP))).id();
        r.pass();
        let at = r.app.world().get::<Position>(thing).unwrap().0;
        assert_eq!(geometry::chebyshev(at, OPEN), 1, "beside it: {at:?}");
    }

    #[test]
    fn a_swimmer_dropping_a_thing_finds_it_on_the_shore() {
        let mut r = rig(Some(Passes { deep: true, ..Default::default() }));
        r.app.add_plugins(crate::items::ItemsPlugin);
        let deep = r.deep;
        let lake: Vec<Point> = GridRect::new(OPEN.x - 1, OPEN.y - 1, 3, 3).cells().collect();
        lay_tile(&mut r.app, &lake, deep);
        stand_on(&mut r.app, r.player, OPEN);
        let thing = r.app.world_mut().spawn(Item).id();
        r.app.world_mut().entity_mut(r.player).insert(crate::items::Inventory { items: vec![thing] });
        r.app.update();
        r.app.world_mut().write_message(Intent::new(r.player, crate::items::DropItem { item: thing, count: None }));
        r.app.update();
        r.pass();
        let at = r.app.world().get::<Position>(thing).expect("it was dropped").0;
        assert_eq!(r.app.world().resource::<WorldMap>().footing(at), Footing::Ground, "and lies ashore: {at:?}");
    }

    #[test]
    fn a_rope_bridge_burnt_from_under_a_creature_and_a_thing_drops_both_a_floor() {
        let mut r = rig(None);
        r.app.add_plugins((CombatPlugin, crate::fire::FirePlugin));
        crate::testing::two_sides(&mut r.app);
        r.app.insert_resource(crate::fire::FireRules::new());
        let rope = r.app.world().resource::<PlaceRulesRes>().0.tiles().names.iter().position(|n| n == "rope").map(|i| TileId(i as u16)).unwrap();
        let (bridge, beyond) = (OPEN, OPEN.offset(1, 0));
        lay_tile(&mut r.app, &[bridge, beyond], rope);
        stand_on(&mut r.app, r.player, bridge);
        let thing = r.app.world_mut().spawn((Item, Position(beyond), OnMap(TOP))).id();
        r.app.world_mut().write_message(crate::fire::Kindle { at: bridge, turns: 1 });
        r.app.world_mut().write_message(crate::fire::Kindle { at: beyond, turns: 1 });
        for _ in 0..6 {
            r.pass();
        }
        assert_eq!(r.floor(), LOWER, "the player dropped");
        assert_eq!(r.app.world().get::<OnMap>(thing).map(|m| m.0), Some(LOWER), "and so did the thing");
    }

    #[derive(Resource, Default)]
    struct HeldFast(Vec<crate::status::Grappled>);

    fn hear_grappled(mut events: MessageReader<crate::status::Grappled>, mut heard: ResMut<HeldFast>) {
        heard.0.extend(events.read().copied());
    }

    /// Puts `grabbed`, a status that grapples, on `who`, by `by`, and lets
    /// it land: registered after anything that replaces the registries.
    fn grapple(r: &mut Rig, who: Entity, by: Entity) {
        let statuses = atglyph_rules::Registry::from_defs(vec![atglyph_rules::StatusDef::new("grabbed").grapples()]).unwrap();
        let grabbed = statuses.expect("grabbed");
        r.app.world_mut().resource_mut::<crate::registries::Registries>().statuses = statuses;
        r.app.init_resource::<HeldFast>().add_systems(PostUpdate, hear_grappled);
        r.app.world_mut().write_message(crate::status::ApplyStatus { target: who, status: grabbed, turns: 50, by: Some(by), held_by: None });
        r.app.update();
        assert!(r.app.world().get::<crate::status::ActiveStatuses>(who).unwrap().has(grabbed), "grabbed");
    }

    /// Grappled at the edge, the player's walk key comes to a step refused
    /// with who holds it told, never to a balk, however often it is
    /// pressed, and a leap asked for outright is refused too.
    #[test]
    fn a_grappled_player_cannot_leap() {
        let mut r = rig(None);
        crate::testing::two_sides(&mut r.app);
        let chasm = r.chasm;
        stand_on(&mut r.app, r.player, OPEN);
        lay_tile(&mut r.app, &[OPEN.offset(1, 0)], chasm);
        let grabber = r.app.world_mut().spawn((Actor, Blocks, Position(OPEN.offset(0, 1)), OnMap(TOP))).id();
        let player = r.player;
        grapple(&mut r, player, grabber);
        r.bump(Direction::East);
        r.bump(Direction::East);
        r.app.world_mut().write_message(Intent::new(r.player, Leap(Direction::East)));
        r.app.update();
        r.pass();
        assert_eq!((r.floor(), r.at()), (TOP, OPEN), "still at the edge");
        assert!(r.app.world().resource::<Heard>().balked.is_empty(), "and never balked");
        let told = &r.app.world().resource::<HeldFast>().0;
        assert_eq!(told.len(), 3, "each press told who holds it: {told:?}");
    }

    /// A monster stranded in deep water and grappled from the shore stays
    /// where it is held rather than floundering out.
    #[test]
    fn a_grappled_stranded_mind_does_not_flounder_away() {
        let mut r = rig(None);
        let deep = r.deep;
        stand_on(&mut r.app, r.player, OPEN.offset(1, 0));
        lay_tile(&mut r.app, &[OPEN], deep);
        let monster = with_a_monster(&mut r, OPEN);
        let player = r.player;
        grapple(&mut r, monster, player);
        for _ in 0..24 {
            tick(&mut r);
        }
        assert_eq!(r.app.world().get::<Position>(monster).unwrap().0, OPEN, "held in the water");
    }
}
