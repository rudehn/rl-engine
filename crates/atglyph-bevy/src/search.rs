//! Searching: a turn spent looking for what a place hides, and the light
//! search made once from every cell the player stands on.
//!
//! Opt-in by adding [`SearchPlugin`]. A [`Search`] is an action of a
//! strength, written as an [`Intent`] by the player's key or by a game for
//! anyone: it rolls once for every group of the place's
//! [`Secret`](crate::secrets::Secret)s with a cell within its reach that
//! the searcher sees and that is lit, at the chance
//! [`atglyph_rules::search::search_chance`] gives for the nearest such
//! cell, finds each group that rolls under it, and costs a turn. The
//! strength is the game's, so a long search is a game writing a run of
//! them, stronger as it goes, and stopping on a [`Searched`] that found
//! something.
//!
//! [`SearchPlugin::light`] adds the light search: at the end of each of
//! the player's turns, a search of its strength from where the player then
//! stands, unless one was made from that cell of that place before. The
//! cells are kept by the place and saved with it, so walking back over
//! ground already looked over finds nothing new, as in Brogue, whose
//! searching this is.
//!
//! The spotting roll in [`props`](crate::props) still runs beside it; a
//! found group is the one [`Spotted`] either way, so whatever a game does
//! on one it does on both.

use atglyph_core::turn::BASE_ACTION_COST;
use atglyph_core::{Point, geometry};
use atglyph_rules::search::{search_chance, search_radius};
use bevy::prelude::*;

use crate::app::EngineApp;
use crate::components::{MyTurn, Player, Position, Viewshed};
use crate::lighting::{DarkSight, Lighting};
use crate::minds::Perception;
use crate::places::{MapId, OnMap};
use crate::props::{Finding, Spotted};
use crate::turn::{Action, ActionDone, Intent, Resolution};
use crate::world::WorldMap;

/// Spend a turn searching at this strength.
///
/// The strength is a percent before distance: a search of 60 is certain
/// of nothing, finds a walled door beside it one time in three and reaches
/// six cells; one of 160 finds that door every time and reaches sixteen.
/// A turn spent looking at nothing is still spent; only an actor with no
/// sight to search by is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Search {
    /// How hard the searcher looks, as [`search_chance`] weighs it.
    pub strength: u32,
}
impl Action for Search {}

/// A search was made, a [`Search`] or the light search: who made it and
/// how many groups of secrets it found.
///
/// Written after every search, finding or not, so a game running a long
/// search stops it on one with `found` above nought, and a game showing
/// that a turn was spent looking has the turn to show. Each group found
/// is also its own [`Spotted`].
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Searched {
    /// Who searched.
    pub by: Entity,
    /// How many groups of secrets it found.
    pub found: u32,
}

/// Searching's own stream: every roll a search makes.
///
/// Its own, so a search, which a player may make as often as they like,
/// never nudges a blow or what the spotting roll would have found.
pub type SearchRng = crate::seed::RunRng<SearchDomain>;

/// The domain [`SearchRng`] draws under.
pub struct SearchDomain;

impl crate::seed::StreamDomain for SearchDomain {
    const DOMAIN: atglyph_core::SeedDomain = crate::seed::SEARCH;
}

/// The light search's strength, set by [`SearchPlugin::light`].
#[derive(Resource, Debug, Clone, Copy)]
struct LightSearch(u32);

/// A searcher, as a search reads it: where, on which map, what it sees,
/// and what its sight is cast with when it must be cast again.
type Searcher = (&'static Position, Option<&'static OnMap>, &'static Viewshed, Option<&'static DarkSight>, Option<&'static Perception>);

/// What a search reads and writes, for the action and the light search
/// alike.
///
/// A group found is laid through `Commands`, which lands it at the pass's
/// next sync point, so a search only reads the map, as the spotting roll
/// does, and orders against nothing that writes it.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Searching<'w, 's> {
    commands: Commands<'w, 's>,
    map: Res<'w, WorldMap>,
    lighting: Option<Res<'w, Lighting>>,
    rng: ResMut<'w, SearchRng>,
    spotted: MessageWriter<'w, Spotted>,
    searched: MessageWriter<'w, Searched>,
}

impl Searching<'_, '_> {
    /// Searches at `strength` for `who`, finding what it rolls for and
    /// saying so.
    ///
    /// Only the current map's secrets, and only by a searcher on it, since
    /// a viewshed is cast over the current map's window. A searcher whose
    /// sight is stale, the player just stepped, has it cast afresh for
    /// the search, as a mind's is before it perceives, so the search is
    /// made from where it stands now; the cast is the search's own and the
    /// viewshed itself is left for the frame's pass. A cell is lit as
    /// [`Lighting::is_lit`] says, and everywhere in a game with no
    /// lighting, so a secret beside a searcher in the dark, which its sight
    /// reaches by touch, is not found by looking.
    fn search(
        &mut self,
        who: Entity,
        (stands, on, sight, dark, perception): (&Position, Option<&OnMap>, &Viewshed, Option<&DarkSight>, Option<&Perception>),
        strength: u32,
    ) {
        use rand::Rng;
        let here = self.map.current();
        let from = stands.0;
        let mut found = 0;
        if on.map_or(MapId::ZERO, |m| m.0) == here {
            let fresh;
            let sight = if crate::fov::is_stale(sight, &self.map, from) {
                let mut cast = sight.clone();
                crate::fov::cast(&self.map, self.lighting.as_deref(), from, dark.map_or(0, |d| d.0), perception.map(|p| p.0), &mut cast);
                fresh = cast;
                &fresh
            } else {
                sight
            };
            let reach = i32::try_from(search_radius(strength)).unwrap_or(i32::MAX);
            let lit = |p: Point| self.lighting.as_deref().is_none_or(|l| l.is_lit(p));
            let seen = self.map.secrets(here).iter().filter(|s| geometry::chebyshev(from, s.at) <= reach && sight.can_see(s.at) && lit(s.at));
            for nearest in crate::secrets::nearest_of_each_group(seen, from) {
                let blocks = self.map.tile(nearest.at).is_none_or(|t| !self.map.tables().passable[t.index()]);
                let distance = u32::try_from(geometry::chebyshev(from, nearest.at)).unwrap_or(u32::MAX);
                let chance = search_chance(strength, distance, blocks);
                // No draw where there is no chance, so a search over
                // nothing in reach moves the stream no more than none.
                if chance == 0 || !self.rng.0.random_ratio(chance, 100) {
                    continue;
                }
                self.commands.queue(move |world: &mut World| {
                    world.resource_mut::<WorldMap>().find_secret(here, nearest.at);
                });
                self.spotted.write(Spotted { what: Finding::Secret { group: nearest.group, is: nearest.is }, by: who, at: nearest.at });
                found += 1;
            }
        }
        self.searched.write(Searched { by: who, found });
    }
}

/// Resolves [`Search`] for the actor holding the turn: a search at its
/// strength, for a turn.
///
/// In [`ResolveSet::Act`](crate::plugin::ResolveSet::Act) with every other
/// action. An actor with no sight to search by is refused, as any action
/// with nothing to act on is: free for the player, charged to anyone else.
pub(crate) fn resolve_searches(
    mut intents: MessageReader<Intent<Search>>,
    mut resolution: Resolution,
    searchers: Query<Searcher, With<MyTurn>>,
    mut searching: Searching,
) {
    for intent in intents.read() {
        let actor = intent.actor;
        if !resolution.claim(actor) {
            continue;
        }
        let Ok(searcher) = searchers.get(actor) else {
            resolution.failed(actor, BASE_ACTION_COST);
            continue;
        };
        searching.search(actor, searcher, intent.action.strength);
        resolution.done(actor, BASE_ACTION_COST);
    }
}

/// The light search: once the player's turn is spent, a search at the
/// light search's strength from where the player stands, unless one was
/// made from that cell of that place before.
///
/// In [`TurnSet::React`](crate::plugin::TurnSet::React), so the step or
/// whatever else ended the turn has landed and the player is searched
/// from where it ended, and after its
/// [`ReactSet::Lend`](crate::plugin::ReactSet::Lend) and
/// [`ReactSet::Statuses`](crate::plugin::ReactSet::Statuses), so the
/// pass's changed tiles and the sight the player holds now are what it
/// reads. Whatever the turn was spent on, a search among
/// them, since it is the turn and not the walking that looks round. The
/// cell is noted searched from whether or not anything is found, so
/// standing still searches once and walking back over ground looked over
/// searches none. Only for the player: a secret is wall to every mind.
fn light_search(mut done: MessageReader<ActionDone>, light: Res<LightSearch>, player: Query<(Entity, Searcher), With<Player>>, mut searching: Searching) {
    let finished: Vec<Entity> = done.read().map(|d| d.actor).collect();
    let Ok((who, searcher)) = player.single() else { return };
    if !finished.contains(&who) {
        return;
    }
    let (here, at) = (searcher.1.map_or(MapId::ZERO, |m| m.0), searcher.0.0);
    // Only where a search can be made, the map being read, so a cell is
    // never noted searched from without a search made from it.
    if here != searching.map.current() || searching.map.place(here).is_none_or(|place| place.searched_from(at)) {
        return;
    }
    searching.commands.queue(move |world: &mut World| {
        world.resource_mut::<WorldMap>().note_searched_from(here, at);
    });
    searching.search(who, searcher, light.0);
}

/// Searching: the [`Search`] action and its [`Searched`] answer, with
/// what it finds said as [`Spotted`].
///
/// Opt-in, and without the light search unless it is added with
/// [`light`](Self::light): a game that wants only a key to search adds
/// this, and one that wants every new cell glanced round as well adds
/// that instead.
pub struct SearchPlugin;

impl SearchPlugin {
    /// Searching with the light search: at the end of each of the player's
    /// turns, a search of `strength` from a cell not searched from before.
    /// Brogue's is 30, a walled door found one time in eight beside the
    /// player and never three cells off.
    pub fn light(strength: u32) -> impl Plugin {
        move |app: &mut App| {
            use crate::plugin::{ReactSet, Turn, TurnSet};
            if !app.is_plugin_added::<SearchPlugin>() {
                app.add_plugins(SearchPlugin);
            }
            // After what the pass changed has settled and what is worn
            // and held has lent its sight, so a tile trampled or a status
            // taken this pass is the world the player looks round.
            let looks_round = light_search.in_set(TurnSet::React).after(ReactSet::Lend).after(ReactSet::Statuses);
            app.insert_resource(LightSearch(strength)).add_systems(Turn, looks_round);
        }
    }
}

impl Plugin for SearchPlugin {
    fn build(&self, app: &mut App) {
        app.add_action::<Search>()
            .add_message::<Searched>()
            .add_message::<Spotted>()
            .add_stream::<SearchRng>("SearchPlugin")
            .add_systems(crate::plugin::Turn, resolve_searches.in_set(crate::plugin::ResolveSet::Act));
    }

    fn finish(&self, app: &mut App) {
        app.depends_on::<crate::plugin::CorePlugin>("SearchPlugin");
    }
}

#[cfg(test)]
mod tests {
    use atglyph_core::{Direction, RunSeed};
    use atglyph_grid::{Terrain, TileId, TileRegistry};

    use super::*;
    use crate::components::{Actor, Blocks};
    use crate::places::PlaceBuild;
    use crate::state::EngineState;
    use crate::testing::headless_app;
    use crate::turn::{Step, Turns, Wait};

    const PLACE: MapId = MapId(1);
    /// Where the searcher stands: the west end of the hall.
    const START: Point = Point::new(1, 4);
    /// Beside the searcher, in the hall.
    const BESIDE: Point = Point::new(2, 4);
    /// Three cells off, in the wall above the hall's own wall, so out of
    /// sight though well within a strong search's reach.
    const BEHIND: Point = Point::new(2, 0);
    /// Seventeen cells off down the hall, in plain sight and one past a
    /// search of 160's reach.
    const PAST: Point = Point::new(18, 4);

    /// Every search and every find, recorded by a reader: when a headless
    /// app swaps its message buffers depends on wall time, so a peek can
    /// miss one.
    #[derive(Resource, Default)]
    struct Heard {
        searched: Vec<Searched>,
        spotted: Vec<Spotted>,
    }

    fn hear(mut heard: ResMut<Heard>, mut searched: MessageReader<Searched>, mut spotted: MessageReader<Spotted>) {
        heard.searched.extend(searched.read().copied());
        heard.spotted.extend(spotted.read().copied());
    }

    struct Rig {
        app: App,
        player: Entity,
        floor: TileId,
    }

    /// A hall forty long and five wide, walled two thick above and one
    /// thick round the rest, the player at its west end, each of `hide`
    /// walled over and hidden as floor in a group of its own, and
    /// searching added by `plugin`.
    fn hall(plugin: impl Plugin, hide: &[Point]) -> Rig {
        let tiles = TileRegistry::standard();
        let (wall, floor) = (tiles.expect("wall"), tiles.expect("floor"));
        let mut terrain = Terrain::filled(40, 8, wall);
        for x in 1..39 {
            for y in 2..7 {
                terrain.set(Point::new(x, y), floor);
            }
        }
        let secrets = hide
            .iter()
            .zip(0..)
            .map(|(&at, group)| {
                terrain.set(at, wall);
                atglyph_mapgen::SecretCell { at, is: floor, spot: 0, group, joins: (0, 1) }
            })
            .collect();
        let mut map = WorldMap::new(tiles.tables());
        map.install_place(
            PLACE,
            PlaceBuild {
                surface: Default::default(),
                terrain,
                entry: START,
                exit: None,
                landings: Vec::new(),
                spots: Vec::new(),
                locks: Vec::new(),
                secrets,
                ambient: atglyph_grid::Light::DARK,
                peaceful: false,
            },
        );
        map.switch_to(PLACE);
        let mut app = headless_app();
        app.add_plugins((crate::fov::FovPlugin, plugin));
        app.insert_resource(map).insert_resource(crate::seed::Seed(RunSeed(0)));
        app.init_resource::<Heard>().add_systems(PostUpdate, hear);
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(START), OnMap(PLACE), Viewshed::new(30))).id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
        Rig { app, player, floor }
    }

    impl Rig {
        fn act<A: Action>(&mut self, action: A) {
            let player = self.player;
            self.app.world_mut().write_message(Intent::new(player, action));
            self.app.update();
        }

        fn found(&self, at: Point) -> bool {
            self.app.world().resource::<WorldMap>().tile(at) == Some(self.floor)
        }

        fn heard(&self) -> &Heard {
            self.app.world().resource::<Heard>()
        }

        fn searched_from(&self, at: Point) -> bool {
            self.app.world().resource::<WorldMap>().place(PLACE).is_some_and(|p| p.searched_from(at))
        }
    }

    #[test]
    fn a_search_finds_a_secret_beside_the_searcher_at_full_strength() {
        let mut rig = hall(SearchPlugin, &[BESIDE]);
        assert!(!rig.found(BESIDE), "hidden, it is the wall it looks like");
        rig.act(Search { strength: 160 });
        assert!(rig.found(BESIDE), "a walled cell beside a search of 160 is a certainty, two thirds of 150");
        let (floor, player) = (rig.floor, rig.player);
        assert_eq!(
            rig.heard().spotted,
            [Spotted { what: Finding::Secret { group: 0, is: floor }, by: player, at: BESIDE }],
            "found as the spotting roll finds one"
        );
        assert_eq!(rig.heard().searched, [Searched { by: player, found: 1 }]);
        assert!(rig.app.world().resource::<WorldMap>().secrets(PLACE).is_empty());
    }

    #[test]
    fn a_search_never_finds_a_secret_past_its_radius_or_out_of_sight_or_in_the_dark() {
        let mut rig = hall(SearchPlugin, &[PAST, BEHIND]);
        let sight = rig.app.world().get::<Viewshed>(rig.player).unwrap();
        assert!(sight.can_see(PAST) && !sight.can_see(BEHIND), "one in plain sight, the other behind a wall");
        for _ in 0..10 {
            rig.act(Search { strength: 160 });
        }
        assert!(!rig.found(PAST), "a cell past a search's reach is never found, though it is seen");
        assert!(!rig.found(BEHIND), "and one within it but unseen never either");
        assert_eq!(rig.heard().searched.len(), 10, "each search said, finding nothing");
        assert!(rig.heard().searched.iter().all(|s| s.found == 0));

        let mut dark = hall(SearchPlugin, &[BESIDE]);
        dark.app.insert_resource(Lighting::dark());
        dark.app.world_mut().get_mut::<Viewshed>(dark.player).unwrap().dirty = true;
        dark.app.update();
        assert!(dark.app.world().get::<Viewshed>(dark.player).unwrap().can_see(BESIDE), "the searcher sees beside it in the dark, by touch");
        for _ in 0..10 {
            dark.act(Search { strength: 160 });
        }
        assert!(!dark.found(BESIDE), "but nothing unlit is found by looking, though it would be a certainty lit");
    }

    #[test]
    fn the_light_search_runs_once_from_each_cell() {
        let above = START.offset(0, -1);
        let mut rig = hall(SearchPlugin::light(160), &[above]);
        let searches = |rig: &Rig| rig.heard().searched.len();
        rig.app.update();
        assert_eq!(searches(&rig), 0, "frames spent deciding are no turns");

        rig.act(Wait);
        assert!(rig.found(above), "the light search at 160 finds what is beside where the turn ended");
        assert_eq!(rig.heard().searched, [Searched { by: rig.player, found: 1 }]);
        assert!(rig.searched_from(START));
        rig.act(Wait);
        rig.act(Search { strength: 0 });
        assert_eq!(searches(&rig), 2, "the cell is searched from once: only the search asked for was made");

        rig.act(Step(Direction::East));
        assert_eq!(searches(&rig), 3, "a new cell is searched from at the end of the step onto it");
        assert!(rig.searched_from(BESIDE) && rig.heard().searched[2].found == 0, "and noted searched though nothing was found");
        rig.act(Step(Direction::West));
        rig.act(Wait);
        assert_eq!(searches(&rig), 3, "and walking back over a cell searched from searches nothing");

        let mut plain = hall(SearchPlugin, &[]);
        plain.act(Wait);
        assert!(plain.heard().searched.is_empty() && !plain.searched_from(START), "a game that adds searching alone has no light search");
    }

    /// The light search at the end of a step looks from the cell stepped
    /// onto, before the frame's sight has caught up: a secret hidden
    /// behind a pillar from where the player stood, and in sight from
    /// where it steps, is found at the end of that step.
    #[test]
    fn the_light_search_looks_from_the_cell_the_turn_ended_on() {
        let (pillar, behind) = (START.offset(1, 0), START.offset(4, 0));
        let mut rig = hall(SearchPlugin::light(1000), &[behind]);
        let wall = rig.app.world().resource::<WorldMap>().tile(behind).unwrap();
        assert!(rig.app.world_mut().resource_mut::<WorldMap>().set_tile(pillar, wall));
        rig.app.update();
        assert!(!rig.app.world().get::<Viewshed>(rig.player).unwrap().can_see(behind), "from where the player stands the pillar hides it");

        rig.act(Step(Direction::North));
        assert!(rig.found(behind), "at a certainty it is found from the cell stepped onto, round the pillar");
        assert_eq!(rig.heard().searched, [Searched { by: rig.player, found: 1 }]);
    }

    /// A turn spent taking a stair ends on another place: the light search
    /// is made there, from where the player arrived, and the cell it left
    /// is not noted searched from.
    #[test]
    fn the_light_search_after_a_stair_searches_where_the_player_arrives() {
        use crate::places::{Arrive, Destination, GoThrough, Transition};
        const BELOW: MapId = MapId(2);
        let (entry, beside) = (Point::new(2, 2), Point::new(3, 2));
        let mut rig = hall(SearchPlugin::light(160), &[]);
        let tiles = TileRegistry::standard();
        let mut terrain = Terrain::filled(7, 5, tiles.expect("wall"));
        for x in 1..6 {
            for y in 1..4 {
                terrain.set(Point::new(x, y), rig.floor);
            }
        }
        terrain.set(beside, tiles.expect("wall"));
        let below = PlaceBuild {
            surface: Default::default(),
            terrain,
            entry,
            exit: None,
            landings: Vec::new(),
            spots: Vec::new(),
            locks: Vec::new(),
            secrets: vec![atglyph_mapgen::SecretCell { at: beside, is: rig.floor, spot: 0, group: 0, joins: (0, 1) }],
            ambient: atglyph_grid::Light::DARK,
            peaceful: false,
        };
        rig.app.world_mut().resource_mut::<WorldMap>().install_place(BELOW, below);
        rig.app.world_mut().spawn((Position(START), OnMap(PLACE), Transition { to: Destination::Place { map: BELOW, arrive: Arrive::Entry } }));
        rig.app.update();

        rig.act(GoThrough);
        let map = rig.app.world().resource::<WorldMap>();
        assert_eq!(map.current(), BELOW, "the player went down");
        assert_eq!(map.tile(beside), Some(rig.floor), "and the search at the end of the turn found what is beside where it arrived");
        assert!(map.place(BELOW).unwrap().searched_from(entry), "noting the arrival searched from");
        assert!(!map.place(PLACE).unwrap().searched_from(START), "and not the cell it left, which was never searched from");
        assert_eq!(rig.heard().searched, [Searched { by: rig.player, found: 1 }]);
    }

    #[test]
    fn the_cells_searched_from_are_kept_through_a_save() {
        let mut rig = hall(SearchPlugin::light(30), &[]);
        rig.act(Wait);
        rig.act(Step(Direction::East));
        let map = rig.app.world().resource::<WorldMap>();
        let text = ron::to_string(&map.export()).unwrap();
        let tables = map.tables().clone();
        let mut back = WorldMap::new(tables.clone());
        back.import(ron::from_str(&text).unwrap());
        let place = back.place(PLACE).unwrap();
        assert!(place.searched_from(START) && place.searched_from(BESIDE), "both cells searched from are still searched from");
        assert!(!place.searched_from(START.offset(2, 0)), "and the cell past them still is not");
        assert!(back.note_searched_from(PLACE, START.offset(2, 0)) && !back.note_searched_from(PLACE, START), "so the light search goes on where it left off");

        // A save written before cells were searched from has no word on
        // them, which is what a place nobody searched saves too.
        let start = text.find("searched:(").expect("the searched cells are saved");
        let end = start + text[start..].find(')').expect("the grid ends") + 1;
        let old = format!("{}{}", &text[..start], text[end..].trim_start_matches(','));
        assert!(!old.contains("searched"), "{old}");
        let mut older = WorldMap::new(tables);
        older.import(ron::from_str(&old).unwrap());
        assert!(!older.place(PLACE).unwrap().searched_from(START), "it loads, nothing searched from");
    }

    #[test]
    fn a_search_costs_a_turn() {
        let mut rig = hall(SearchPlugin, &[]);
        let now = |rig: &Rig| rig.app.world().resource::<Turns>().now();
        assert_eq!(now(&rig), 0);
        rig.act(Search { strength: 60 });
        assert_eq!(now(&rig), BASE_ACTION_COST, "a turn, though nothing was there to find");
        assert_eq!(rig.app.world().get::<Position>(rig.player).unwrap().0, START, "spent where the searcher stands");
    }
}
