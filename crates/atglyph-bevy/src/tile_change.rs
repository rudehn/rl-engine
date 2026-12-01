//! Tiles that change: under a body, and by chance each turn.
//!
//! A tile on the surface says what it becomes, its
//! [`trample`](atglyph_grid::TileProps::trample) and its
//! [`becomes`](atglyph_grid::TileProps::becomes); this is when. Both are
//! causes of one step, once a pass in [`TurnSet::React`]: every change the
//! pass calls for is decided first, into one list, and then made, so no
//! change feeds another in the same turn, and a new cause is another way
//! of adding to the list rather than a second path that lays tiles.
//!
//! Trampling is judged by where actors are, not by
//! [`Stepped`](crate::turn::Stepped): a step is only one way onto a cell,
//! and `Stepped` leaves out a shove, a warp and a swap, which put a body
//! there all the same. So whatever an actor stands on that tramples is
//! trampled each pass, before anyone's sight is cast again, and the mover
//! sees what its own step did. Things lying about are no bodies and
//! trample nothing.
//!
//! A change by chance rolls once a whole turn for each cell of the tile,
//! hashed from the run's seed, the turn and the cell, as fire's rolls are,
//! so it keeps nothing of its own in a save. The cells are the
//! [`WorldMap`]'s index of the current map's, so a floor holding no tile
//! that changes costs nothing, and only the floor the player is on
//! changes, as nothing else happens on a floor left behind. A change into
//! a tile that tramples waits while a body stands on the cell, since it
//! would only be trampled again.

use std::collections::BTreeMap;

use atglyph_core::Point;
use atglyph_core::seed::position_hash;
use atglyph_grid::{CHANCE_IN, TileId};
use bevy::prelude::*;

use crate::components::{Actor, Position};
use crate::loot::LootSet;
use crate::places::{MapId, OnMap};
use crate::plugin::{ReactSet, Turn, TurnSet};
use crate::prefabs::PrefabSet;
use crate::seed::{Seed, TILE_CHANGE};
use crate::turn::TurnEnd;
use crate::world::WorldMap;

/// The changes a pass has decided on, made together once all are in.
///
/// Every cause claims cells in the one list, reading the map as the pass
/// found it, and a cell takes the first change claimed for it; made in
/// cell order, so the order the causes ran in reaches nothing.
#[derive(Debug, Default)]
struct Changes {
    /// Each cell's change: the surface tile it becomes.
    decided: BTreeMap<Point, TileId>,
    /// The cells trampled this pass, in order, which roll in none of its
    /// turns: what a body flattened is not also changed by chance.
    trampled: Vec<Point>,
}

impl Changes {
    /// Decides that `at` becomes `to`, unless a change for it is decided
    /// already.
    fn claim(&mut self, at: Point, to: TileId) {
        self.decided.entry(at).or_insert(to);
    }

    /// Every cell of `standing`, in order, whose surface tramples.
    fn trample(&mut self, map: &WorldMap, standing: &[Point]) {
        for &at in standing {
            if let Some(to) = map.stack(at).and_then(|s| s.surface).and_then(|lying| map.tables().trample[lying.index()]) {
                self.claim(at, to);
                self.trampled.push(at);
            }
        }
    }

    /// Every cell of every tile that changes by chance, rolled for `turn`,
    /// but one trampled this pass, or one becoming a tile that tramples
    /// while a body of `standing` is on it.
    fn by_chance(&mut self, map: &WorldMap, seed: &Seed, turn: u32, standing: &[Point]) {
        let salt = seed.0.derive(TILE_CHANGE, u64::from(turn));
        let tables = map.tables();
        for (id, becoming) in tables.becomes.iter().enumerate() {
            let Some(becoming) = becoming else { continue };
            let waits = tables.trample[becoming.to.index()].is_some();
            for at in map.cells_of(TileId(id as u16)) {
                let held = self.trampled.binary_search(&at).is_ok() || (waits && standing.binary_search(&at).is_ok());
                if !held && position_hash(salt, at.x, at.y) % u64::from(CHANCE_IN) < u64::from(becoming.chance) {
                    self.claim(at, becoming.to);
                }
            }
        }
    }

    /// Lays every change decided so far, and forgets them. Through the
    /// map's `ResMut`, so a pass that decided nothing leaves the map
    /// unchanged to whatever watches for its changes.
    fn make(&mut self, map: &mut ResMut<WorldMap>) {
        for (at, to) in std::mem::take(&mut self.decided) {
            map.set_surface(at, Some(to));
        }
    }
}

/// Everyone who might be standing on something, and where.
type Bodies<'w, 's> = Query<'w, 's, (&'static Position, Option<&'static OnMap>), With<Actor>>;

/// Each pass: what the actors on the current map stand on is trampled, and
/// for each whole turn the pass ended what changes by chance rolls, each
/// turn's changes decided and then made.
///
/// A pass ending two whole turns rolls twice, the second over what the
/// first made, as two passes would; trampling is the pass's, made with its
/// first turn's changes. A game whose tiles neither trample nor change
/// reads nothing, and one whose tiles only change reads nothing in a pass
/// that ends no turn.
pub(crate) fn change_tiles(mut ends: MessageReader<TurnEnd>, mut map: ResMut<WorldMap>, seed: Res<Seed>, bodies: Bodies) {
    let turns: Vec<u32> = ends.read().map(|end| end.turn).collect();
    let tables = map.tables();
    let tramples = tables.trample.iter().any(Option::is_some);
    if !tramples && (turns.is_empty() || tables.becomes.iter().all(Option::is_none)) {
        return;
    }
    let here = map.current();
    let mut standing: Vec<Point> = bodies.iter().filter(|(_, on)| on.map_or(MapId::ZERO, |m| m.0) == here).map(|(pos, _)| pos.0).collect();
    standing.sort_unstable();
    standing.dedup();
    let mut changes = Changes::default();
    if tramples {
        changes.trample(&map, &standing);
    }
    for turn in turns {
        changes.by_chance(&map, &seed, turn, &standing);
        changes.make(&mut map);
    }
    changes.make(&mut map);
}

/// Tiles that change under a body and by chance: trampling and
/// [`becomes`](atglyph_grid::TileProps::becomes), as the tiles say, decided
/// and made once a pass in [`TurnSet::React`], before
/// [`ReactSet::Settle`] and after [`PrefabSet::Fill`] and
/// [`LootSet::Scatter`]: whoever a floor's prefabs or a game's own
/// population put down this pass is standing there by then, the sync point
/// between them having spawned it, so what it was put on tramples before
/// the frame casts anyone's sight.
///
/// Needs the run's [`Seed`], which the changes by chance roll from.
pub struct TileChangePlugin;

impl Plugin for TileChangePlugin {
    fn build(&self, app: &mut App) {
        use crate::app::EngineApp;
        app.needs::<Seed>("TileChangePlugin", "`Seed(RunSeed(n))`, which tiles that change by chance roll from")
            .add_systems(Turn, change_tiles.in_set(TurnSet::React).after(PrefabSet::Fill).after(LootSet::Scatter).before(ReactSet::Settle));
    }

    fn finish(&self, app: &mut App) {
        use crate::app::EngineApp;
        app.depends_on::<crate::plugin::CorePlugin>("TileChangePlugin");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::{Actor, Blocks, Player, Position, Viewshed};
    use crate::fov::FovPlugin;
    use crate::places::{Arrive, Destination, MapId, PlaceBuild, WarpRequest};
    use crate::seed::Seed;
    use crate::state::EngineState;
    use crate::testing::{TEST_SEED, ground_with, headless_app};
    use crate::turn::{Intent, Step, Wait};
    use crate::world::WorldMap;
    use atglyph_core::{Direction, Point, RunSeed};
    use atglyph_grid::{Terrain, TileProps, TileRegistry};

    /// "tall", hiding what is behind it and trampled to "flat", and
    /// "flat", which always becomes tall again.
    fn grass(tiles: &mut TileRegistry) {
        tiles.register(TileProps::floor("tall").on_surface().opaque(true).tramples_to("flat")).unwrap();
        tiles.register(TileProps::floor("flat").on_surface().becomes(10_000, "tall")).unwrap();
    }

    struct Rig {
        app: App,
        player: Entity,
        start: Point,
        tiles: TileRegistry,
    }

    impl Rig {
        /// [`ground_with`] over the tiles of [`grass`], and a player at its
        /// middle who sees ten cells.
        fn new() -> Self {
            Self::with(grass, |_| {})
        }

        /// [`ground_with`] over the tiles `register` adds, with whatever
        /// `plugins` adds beside sight and tile changes.
        fn with(register: impl FnOnce(&mut TileRegistry), plugins: impl FnOnce(&mut App)) -> Self {
            let mut tiles = TileRegistry::standard();
            register(&mut tiles);
            let mut app = headless_app();
            app.add_plugins((FovPlugin, TileChangePlugin));
            plugins(&mut app);
            let start = ground_with(&mut app, tiles.clone());
            Self::begin(app, start, tiles, Seed(TEST_SEED))
        }

        /// A player at `start` in `app`, the run's seed `seed`, and play
        /// begun.
        fn begin(mut app: App, start: Point, tiles: TileRegistry, seed: Seed) -> Self {
            app.insert_resource(seed);
            let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(10))).id();
            app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
            app.update();
            app.update();
            Self { app, player, start, tiles }
        }

        fn map(&self) -> &WorldMap {
            self.app.world().resource::<WorldMap>()
        }

        /// Lays the surface tile called `tile` on every one of `cells`.
        fn lay(&mut self, cells: &[Point], tile: &str) {
            let id = self.tiles.expect(tile);
            let mut map = self.app.world_mut().resource_mut::<WorldMap>();
            for p in cells {
                assert!(map.set_surface(*p, Some(id)));
            }
        }

        /// What lies at `at`, by name.
        fn lying(&self, at: Point) -> Option<&str> {
            self.map().surface(at).map(|t| self.tiles.get(t).name.as_str())
        }

        /// The player waits `turns` whole turns, a frame each.
        fn wait(&mut self, turns: usize) {
            for _ in 0..turns {
                self.app.world_mut().write_message(Intent::new(self.player, Wait));
                self.app.update();
            }
        }

        fn step(&mut self, dir: Direction) {
            self.app.world_mut().write_message(Intent::new(self.player, Step(dir)));
            self.app.update();
        }

        fn sees(&self, who: Entity, at: Point) -> bool {
            self.app.world().get::<Viewshed>(who).unwrap().can_see(at)
        }
    }

    #[test]
    fn a_body_stepping_onto_a_trampling_tile_flattens_it_before_it_looks_again() {
        let mut rig = Rig::new();
        let (east, beyond) = (rig.start.offset(1, 0), rig.start.offset(3, 0));
        rig.lay(&[east], "tall");
        let watcher = rig.app.world_mut().spawn((Position(rig.start.offset(-1, 0)), Viewshed::new(10))).id();
        rig.app.update();
        assert!(!rig.sees(watcher, beyond), "the tall grass hides what is behind it");

        rig.step(Direction::East);
        assert_eq!(crate::testing::at(&rig.app, rig.player), east);
        assert_eq!(rig.lying(east), Some("flat"), "trampled under the walker");
        let cast = rig.app.world().get::<Viewshed>(rig.player).unwrap().epoch;
        assert_eq!(cast, rig.map().opacity_epoch(), "and the walker's sight was cast after it fell");
        assert!(rig.sees(watcher, beyond), "so what was behind it is seen past it");
    }

    #[test]
    fn a_body_shoved_warped_or_placed_onto_a_trampling_tile_flattens_it() {
        use crate::combat::{Attack, CombatPlugin, Faction, Health, MeleeAttack};
        let mut sides = None;
        let mut rig = Rig::with(grass, |app| {
            app.add_plugins((CombatPlugin, crate::items::ItemsPlugin, crate::effects::EffectsPlugin));
            crate::app::EngineApp::add_engine_effects(app);
            sides = Some(crate::testing::two_sides(app));
        });
        let sides = sides.unwrap();
        let cells = [rig.start.offset(2, 0), rig.start.offset(0, 4), rig.start.offset(-4, 0), rig.start.offset(0, -4)];
        rig.lay(&cells, "tall");
        let spec: Vec<atglyph_rules::TriggerSpec> =
            atglyph_rules::Names::new().load_list(r#"[(on: "hit", effects: [(kind: "Shove", args: (cells: 1))])]"#).unwrap();
        let world = rig.app.world();
        let names = world.resource::<crate::registries::Registries>().names();
        let shoves = crate::effects::Triggers::build(
            &spec,
            &[],
            world.resource::<crate::effects::TriggerKinds>(),
            world.resource::<crate::effects::EffectKinds>(),
            &names,
        )
        .unwrap();
        let blow = MeleeAttack::new(sides.kind, atglyph_core::DiceRoll::flat(1));
        rig.app.world_mut().entity_mut(rig.player).insert((Faction(sides.ours), Health::full(30), blow, shoves));
        let foe = rig.app.world_mut().spawn((Actor, Blocks, Position(rig.start.offset(1, 0)), Health::full(1000), Faction(sides.theirs))).id();
        rig.app.update();

        rig.app.world_mut().write_message(Intent::new(rig.player, Attack(foe)));
        rig.app.update();
        assert_eq!(crate::testing::at(&rig.app, foe), cells[0], "shoved onto the tall grass");
        assert_eq!(rig.lying(cells[0]), Some("flat"), "and it flattened under the one shoved");

        let here = MapId::ZERO;
        rig.app.world_mut().write_message(WarpRequest { actor: foe, to: Destination::Place { map: here, arrive: Arrive::At(cells[1]) }, after: None });
        rig.app.update();
        assert_eq!(rig.lying(cells[1]), Some("flat"), "under one warped onto it");

        let player = rig.player;
        crate::testing::stand_on(&mut rig.app, player, cells[2]);
        assert_eq!(rig.lying(cells[2]), Some("flat"), "under one stood on it");

        rig.app.world_mut().get_mut::<Position>(foe).unwrap().0 = cells[3];
        rig.app.update();
        assert_eq!(rig.lying(cells[3]), Some("flat"), "and under one put there by hand");
    }

    /// Where a game spawns an actor this pass, if it has one to spawn.
    #[derive(Resource, Default)]
    struct Spawning(Option<Point>);

    /// A game's population, spawned through `Commands` in `React` where a
    /// game's own goes: after the prefabs' and before the loot's.
    fn spawn_one(mut commands: Commands, mut spawning: ResMut<Spawning>) {
        if let Some(at) = spawning.0.take() {
            commands.spawn((Actor, Position(at)));
        }
    }

    #[test]
    fn an_actor_spawned_onto_a_trampling_tile_flattens_it_before_the_frame_s_sight_is_cast() {
        use crate::loot::LootSet;
        use crate::plugin::{Turn, TurnSet};
        use crate::prefabs::PrefabSet;
        let mut rig = Rig::with(grass, |app| {
            app.init_resource::<Spawning>().add_systems(Turn, spawn_one.in_set(TurnSet::React).after(PrefabSet::Fill).before(LootSet::Scatter));
        });
        let (at, beyond) = (rig.start.offset(2, 0), rig.start.offset(4, 0));
        rig.lay(&[at], "tall");
        rig.app.update();
        let player = rig.player;
        assert!(!rig.sees(player, beyond), "the tall grass hides what is behind it");

        rig.app.world_mut().resource_mut::<Spawning>().0 = Some(at);
        rig.app.update();
        assert_eq!(rig.lying(at), Some("flat"), "flattened under the one spawned there, in the pass it was spawned");
        assert!(rig.sees(player, beyond), "before the frame cast anyone's sight");
    }

    #[test]
    fn a_thing_lying_on_a_trampling_tile_leaves_it_standing() {
        let mut rig = Rig::new();
        let at = rig.start.offset(2, 0);
        rig.lay(&[at], "tall");
        rig.app.world_mut().spawn(Position(at));
        rig.wait(3);
        assert_eq!(rig.lying(at), Some("tall"));
    }

    #[test]
    fn a_tile_that_always_changes_changes_on_the_next_whole_turn_and_not_before() {
        let mut rig = Rig::new();
        let at = rig.start.offset(2, 0);
        rig.lay(&[at], "flat");
        rig.app.update();
        assert_eq!(rig.lying(at), Some("flat"), "a pass with no whole turn in it changes nothing");
        rig.wait(1);
        assert_eq!(rig.lying(at), Some("tall"), "and the next whole turn does");
    }

    #[test]
    fn a_change_into_a_trampling_tile_waits_while_a_body_stands_there_and_comes_once_it_leaves() {
        let mut rig = Rig::new();
        let under = rig.start;
        rig.lay(&[under], "flat");
        rig.wait(5);
        assert_eq!(rig.lying(under), Some("flat"), "it would only be trampled again");
        rig.step(Direction::East);
        assert_eq!(rig.lying(under), Some("tall"), "and grows back the turn its walker leaves");
    }

    #[test]
    fn no_change_feeds_another_in_the_same_turn() {
        let mut rig = Rig::with(
            |tiles| {
                tiles.register(TileProps::floor("a").on_surface().becomes(10_000, "b")).unwrap();
                tiles.register(TileProps::floor("b").on_surface().becomes(10_000, "c")).unwrap();
                tiles.register(TileProps::floor("c").on_surface()).unwrap();
            },
            |_| {},
        );
        let at = rig.start.offset(2, 0);
        rig.lay(&[at], "a");
        rig.wait(1);
        assert_eq!(rig.lying(at), Some("b"), "one turn, one change");
        rig.wait(1);
        assert_eq!(rig.lying(at), Some("c"));
    }

    /// An open field `width` by `height`, its every cell `lying` a surface
    /// tile changing by `chance` in 10,000 into "grown", with a player at
    /// its corner, on `seed`.
    fn field(width: i32, height: i32, chance: u16, seed: u64) -> Rig {
        let mut tiles = TileRegistry::standard();
        let sprout = tiles.register(TileProps::floor("sprout").on_surface().becomes(chance, "grown")).unwrap();
        tiles.register(TileProps::floor("grown").on_surface()).unwrap();
        let mut surface = atglyph_grid::SurfaceLayer::default();
        let area = atglyph_core::GridRect::new(0, 0, width, height);
        for p in area.cells() {
            surface.set(p, Some(sprout));
        }
        let build = PlaceBuild {
            surface,
            terrain: Terrain::filled(width, height, tiles.expect("floor")),
            entry: Point::ZERO,
            exit: None,
            landings: Vec::new(),
            spots: Vec::new(),
            locks: Vec::new(),
            secrets: Vec::new(),
            ambient: atglyph_grid::Light::DARK,
            peaceful: false,
        };
        let mut app = headless_app();
        app.add_plugins(TileChangePlugin);
        let mut map = WorldMap::new(tiles.tables());
        map.install_place(MapId::ZERO, build);
        map.switch_to(MapId::ZERO);
        app.insert_resource(map);
        Rig::begin(app, Point::ZERO, tiles, Seed(RunSeed(seed)))
    }

    /// Every cell of `rig`'s field that has grown.
    fn grown(rig: &Rig) -> Vec<Point> {
        let grown = rig.tiles.expect("grown");
        rig.map().place(MapId::ZERO).unwrap().surface_tiles().filter(|(_, t)| *t == grown).map(|(p, _)| p).collect()
    }

    /// Each cell rolls once a whole turn, so after `n` turns at `c` in
    /// 10,000 a share of `1 - (1 - c / 10,000)^n` has changed.
    #[test]
    fn a_change_s_chance_is_out_of_ten_thousand_a_turn() {
        let mut rig = field(80, 50, 100, TEST_SEED.0);
        rig.wait(25);
        let share = grown(&rig).len() as f64 / 4_000.0;
        let expected = 1.0 - 0.99f64.powi(25);
        assert!((share - expected).abs() < 0.02, "{share:.3} grown, {expected:.3} expected");
    }

    #[test]
    fn the_same_seed_changes_the_same_cells_and_another_seed_does_not() {
        let after = |seed| {
            let mut rig = field(20, 20, 1_000, seed);
            rig.wait(3);
            grown(&rig)
        };
        let first = after(7);
        assert!(!first.is_empty());
        assert_eq!(first, after(7), "the same seed, the same cells");
        assert_ne!(first, after(8), "another seed, others");
    }

    #[test]
    fn a_floor_left_behind_does_not_change_and_does_not_catch_up_when_entered_again() {
        let mut rig = Rig::new();
        let floor = rig.tiles.expect("floor");
        let elsewhere = PlaceBuild {
            surface: Default::default(),
            terrain: Terrain::filled(8, 8, floor),
            entry: Point::new(3, 3),
            exit: None,
            landings: Vec::new(),
            spots: Vec::new(),
            locks: Vec::new(),
            secrets: Vec::new(),
            ambient: atglyph_grid::Light::DARK,
            peaceful: false,
        };
        rig.app.world_mut().resource_mut::<WorldMap>().install_place(MapId(1), elsewhere);
        let at = rig.start.offset(2, 0);
        rig.lay(&[at], "flat");
        let player = rig.player;
        let go = |rig: &mut Rig, map: MapId, to: Point| {
            rig.app.world_mut().write_message(WarpRequest { actor: player, to: Destination::Place { map, arrive: Arrive::At(to) }, after: None });
            rig.app.update();
            assert_eq!(rig.map().current(), map);
        };
        go(&mut rig, MapId(1), Point::new(3, 3));
        rig.wait(50);
        let left = rig.map().place(MapId::ZERO).unwrap().surface(at).map(|t| rig.tiles.get(t).name.clone());
        assert_eq!(left.as_deref(), Some("flat"), "nothing grows on a floor nobody is on");

        let start = rig.start;
        go(&mut rig, MapId::ZERO, start);
        assert_eq!(rig.lying(at), Some("flat"), "nor catches up on the way back");
        rig.wait(1);
        assert_eq!(rig.lying(at), Some("tall"), "and grows again on its next whole turn");
    }

    #[test]
    fn a_tile_regrown_into_one_that_hides_hides_what_is_behind_it_at_once() {
        let mut rig = Rig::new();
        let (near, behind) = (rig.start.offset(2, 0), rig.start.offset(4, 0));
        rig.lay(&[near], "flat");
        rig.app.update();
        let player = rig.player;
        assert!(rig.sees(player, behind), "seen past the flattened grass");
        rig.wait(1);
        assert_eq!(rig.lying(near), Some("tall"));
        assert!(rig.sees(player, near) && !rig.sees(player, behind), "and hidden behind it as it stands again");
    }

    #[test]
    fn a_floor_with_no_changing_tile_indexes_nothing() {
        let still = Rig::with(|tiles| drop(tiles.register(TileProps::floor("stain").on_surface())), |_| {});
        assert_eq!(still.map().index_size(), (0, 0), "nothing changes, so nothing is watched");
        let mut bare = Rig::new();
        assert_eq!(bare.map().index_size(), (1, 0), "the tile that changes is watched, and none of it lies here");
        let at = bare.start.offset(2, 0);
        bare.lay(&[at], "flat");
        assert_eq!(bare.map().index_size(), (1, 1), "until some is laid");
    }
}
