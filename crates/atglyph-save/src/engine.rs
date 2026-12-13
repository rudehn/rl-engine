//! The engine's own state as a save.
//!
//! The scheduler's clock and queue, every built place, what the player knows, and what each saved entity had to spend on
//! abilities. Entities are written as [`SaveId`]s, so capture the game's
//! entities first and restore them first: the queue and the ability state
//! only keep entries whose ids were bound.

use atglyph_bevy::{
    Consumable, Cooldowns, Fire, Gases, Hotbar, HotbarLoaded, Knowledge, KnowledgeSave, Occupancy, Pools, PropKind, PulseTimer, SavedField, Seed, Slotted,
    Triggers, Turns, WorldMap, WorldMapSave, WornTimer,
};
use atglyph_core::RunSeed;
use atglyph_rules::ability::AbilityId;
use atglyph_rules::{GasId, StatId};
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::remap::{EntityRemap, SaveId};

/// Everything the engine owns that a run needs back.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EngineSave {
    /// The run's seed, so the world regenerates the same.
    pub seed: RunSeed,
    /// The clock.
    pub now: u32,
    /// Who is waiting to act, and when.
    pub queue: Vec<(SaveId, u32)>,
    /// The world's edits and places, and which map is current.
    pub map: WorldMapSave,
    /// What the player has seen.
    pub knowledge: KnowledgeSave,
    /// What each saved entity had to spend on abilities. Beside the clock
    /// because a cooldown is an absolute time on it, so restoring the clock
    /// and these together restores every cooldown with nothing to tick.
    /// Empty in a save written before abilities were saved.
    #[serde(default)]
    pub abilities: Vec<(SaveId, AbilityState)>,
    /// What each saved entity has left of its charges, the progress
    /// towards a worn thing's next pulse, and its triggers' firings. Empty
    /// in a save written before triggers were saved.
    #[serde(default)]
    pub effects: Vec<(SaveId, EffectState)>,
    /// Every burning cell and every cell with gas in it, on every map.
    /// Empty in a game with neither, and in a save written before either.
    #[serde(default)]
    pub fields: FieldsSave,
}

/// Fire and gas, as a save holds them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FieldsSave {
    /// Turns of burning left, per map.
    pub fire: Vec<SavedField<u8>>,
    /// Concentration, per gas, per map.
    pub gases: Vec<(GasId, Vec<SavedField<u8>>)>,
}

/// The ability state of one entity, as a save holds it.
///
/// Only what a use spends and sets, and where the player put it. What an entity knows is rebuilt every
/// turn from what it is, and what grants an ability is the game's content,
/// so neither is here.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AbilityState {
    /// What was in each pool.
    pub pools: Vec<(StatId, i32)>,
    /// When each ability is ready again, on the saved clock.
    pub cooldowns: Vec<(AbilityId, u32)>,
    /// What sat in each hotbar slot, in slot order; empty for an entity with
    /// no bar and in a save written before bars were saved. The player's own
    /// arrangement, which nothing else can rebuild.
    #[serde(default)]
    pub hotbar: Vec<Option<SavedSlot>>,
}

/// What one hotbar slot held, as a save has it.
///
/// A thing is named by its [`SaveId`], so it is put back as the thing the bag
/// was rebuilt with; one the save did not hold leaves its slot empty. An
/// ability is written bare, as a slot was when it could hold nothing else, so
/// a save from before things could be slotted still reads. The form is
/// untagged, the one an older list and a thing's id tell apart by shape,
/// since the save's RON cannot read a tagged variant back beside a bare one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SavedSlot {
    /// An ability.
    Ability(AbilityId),
    /// A carried thing.
    Thing {
        /// Its id in the save, the number inside the [`SaveId`]: an untagged
        /// form cannot read the newtype back.
        thing: u32,
    },
}

impl AbilityState {
    /// What `entity` has, or `None` when it has nothing worth saving: an
    /// actor with empty pools and nothing cooling needs no entry, since the
    /// abilities plugin gives every actor those empty.
    fn of(world: &World, entity: Entity, remap: &EntityRemap) -> Option<Self> {
        let pools: Vec<(StatId, i32)> = world.get::<Pools>(entity).map(|p| p.iter().collect()).unwrap_or_default();
        let cooldowns: Vec<(AbilityId, u32)> = world.get::<Cooldowns>(entity).map(|c| c.iter().collect()).unwrap_or_default();
        // A thing the save does not hold has nothing to come back as, so its slot is saved empty.
        let hotbar: Vec<Option<SavedSlot>> = world
            .get::<Hotbar>(entity)
            .map(|bar| {
                bar.0
                    .iter()
                    .map(|slot| match slot {
                        Some(Slotted::Ability(ability)) => Some(SavedSlot::Ability(*ability)),
                        Some(Slotted::Thing(thing)) => remap.saved(*thing).map(|SaveId(thing)| SavedSlot::Thing { thing }),
                        None => None,
                    })
                    .collect::<Vec<_>>()
            })
            .filter(|slots| slots.iter().any(Option::is_some))
            .unwrap_or_default();
        (!pools.is_empty() || !cooldowns.is_empty() || !hotbar.is_empty()).then_some(Self { pools, cooldowns, hotbar })
    }

    /// Puts this back on `entity`.
    fn restore(&self, world: &mut World, entity: Entity, remap: &EntityRemap) {
        let Ok(mut target) = world.get_entity_mut(entity) else { return };
        if !self.pools.is_empty() {
            let mut pools = Pools::new();
            for (stat, amount) in &self.pools {
                pools.set(*stat, *amount);
            }
            target.insert(pools);
        }
        if !self.cooldowns.is_empty() {
            let mut cooldowns = Cooldowns::new();
            for (ability, ready_at) in &self.cooldowns {
                cooldowns.set(*ability, *ready_at);
            }
            target.insert(cooldowns);
        }
        if !self.hotbar.is_empty() {
            let mut bar = Hotbar::default();
            for (slot, saved) in bar.0.iter_mut().zip(&self.hotbar) {
                *slot = match saved {
                    Some(SavedSlot::Ability(ability)) => Some(Slotted::Ability(*ability)),
                    Some(SavedSlot::Thing { thing }) => remap.entity(SaveId(*thing)).map(Slotted::Thing),
                    None => None,
                };
            }
            target.insert((bar, HotbarLoaded));
        }
    }
}

/// What a thing's charges, triggers and pulse have left, as a save holds it.
///
/// Only what play changes: the charges left in the unit in hand and the
/// progress towards the next, each trigger's firings left, and the
/// progress towards a worn thing's next pulse. The most a thing holds, how
/// it refills and what its triggers do are content, and come back from the
/// definition the game respawns the thing from, so a save written before a
/// file changed can never bring back a stale maximum. A prop's firings are
/// saved with the prop itself, by its own kind.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EffectState {
    /// Charges left and progress to the next, for a consumable.
    pub consumable: Option<(u16, u32)>,
    /// Progress towards the next pulse, for a worn thing or an actor with a clock.
    #[serde(default)]
    pub pulse: Option<u32>,
    /// Each trigger's firings left, in list order; `None` for every time.
    pub fires: Vec<Option<u32>>,
}

impl EffectState {
    /// What `entity` has, or `None` when it has nothing worth saving: no
    /// consumable, no pulse, and no trigger that counts its firings.
    fn of(world: &World, entity: Entity) -> Option<Self> {
        let consumable = world.get::<Consumable>(entity).map(|c| (c.left, c.recharge.map_or(0, |r| r.progress)));
        let pulse = world.get::<WornTimer>(entity).map(|p| p.progress).or_else(|| world.get::<PulseTimer>(entity).map(|p| p.progress));
        let fires: Vec<Option<u32>> = match (world.get::<Triggers>(entity), world.get::<PropKind>(entity)) {
            (Some(triggers), None) if triggers.0.iter().any(|t| t.fires.is_some()) => triggers.0.iter().map(|t| t.fires).collect(),
            _ => Vec::new(),
        };
        (consumable.is_some() || pulse.is_some() || !fires.is_empty()).then_some(Self { consumable, pulse, fires })
    }

    /// Puts this back onto the components the game respawned `entity`
    /// with. A thing respawned with none has nothing to put it on, and
    /// charges past a maximum the file has since lowered are cut to it.
    fn restore(&self, world: &mut World, entity: Entity) {
        let Ok(mut target) = world.get_entity_mut(entity) else { return };
        if let (Some((left, progress)), Some(mut c)) = (self.consumable, target.get_mut::<Consumable>()) {
            c.left = left.min(c.max);
            if let Some(r) = c.recharge.as_mut() {
                r.progress = progress;
            }
        }
        if let (Some(progress), Some(mut p)) = (self.pulse, target.get_mut::<WornTimer>()) {
            p.progress = progress.min(p.every.saturating_sub(1));
        }
        if let (Some(progress), Some(mut p)) = (self.pulse, target.get_mut::<PulseTimer>()) {
            p.progress = progress.min(p.every.saturating_sub(1));
        }
        if let Some(mut triggers) = target.get_mut::<Triggers>() {
            for (trigger, fires) in triggers.0.iter_mut().zip(&self.fires) {
                trigger.fires = *fires;
            }
        }
    }
}

impl EngineSave {
    /// Captures the engine's state from `world`, the run's [`Seed`] included.
    /// Every actor in the queue is given a save id through `remap`, so call
    /// this after the game captured its own entities.
    pub(crate) fn capture(world: &mut World, remap: &mut EntityRemap) -> Self {
        let seed = world.resource::<Seed>().0;
        // The game's own entities, read before the queue hands ids to actors
        // the game never saved and so could never restore.
        let abilities: Vec<(SaveId, AbilityState)> = remap.bound().filter_map(|(id, e)| AbilityState::of(world, e, remap).map(|s| (id, s))).collect();
        let effects: Vec<(SaveId, EffectState)> = remap.bound().filter_map(|(id, e)| EffectState::of(world, e).map(|s| (id, s))).collect();
        let (now, entries) = world.resource::<Turns>().export();
        // Whoever holds the turn is out of the queue; it goes back at the
        // front of the present so the restored run deals it first.
        let holders: Vec<Entity> = world.query_filtered::<Entity, With<atglyph_bevy::MyTurn>>().iter(world).collect();
        let queue = holders.into_iter().map(|e| (e, now)).chain(entries).map(|(e, t)| (remap.save_id(e), t)).collect();
        let fields = FieldsSave {
            fire: world.get_resource::<Fire>().map(Fire::export).unwrap_or_default(),
            gases: world.get_resource::<Gases>().map(Gases::export).unwrap_or_default(),
        };
        Self { seed, now, queue, map: world.resource::<WorldMap>().export(), knowledge: world.resource::<Knowledge>().export(), abilities, effects, fields }
    }

    /// Restores the engine's state into `world`. The game's entities must
    /// be spawned and bound in `remap` already; queue entries for ids
    /// not bound are dropped, and the occupancy index is rebuilt from
    /// whatever blocks, on whichever map it stands.
    pub(crate) fn restore(&self, world: &mut World, remap: &EntityRemap) {
        world.resource_mut::<WorldMap>().import(self.map.clone());
        world.resource_mut::<Knowledge>().import(self.knowledge.clone());
        if let Some(mut fire) = world.get_resource_mut::<Fire>() {
            fire.import(self.fields.fire.clone());
        }
        if let Some(mut gases) = world.get_resource_mut::<Gases>() {
            gases.import(self.fields.gases.clone());
        }
        let entries = self.queue.iter().filter_map(|(id, t)| remap.entity(*id).map(|e| (e, *t)));
        world.resource_mut::<Turns>().import(self.now, entries);
        for (id, state) in &self.abilities {
            if let Some(entity) = remap.entity(*id) {
                state.restore(world, entity, remap);
            }
        }
        for (id, state) in &self.effects {
            if let Some(entity) = remap.entity(*id) {
                state.restore(world, entity);
            }
        }
        let current = self.map.current;
        let mut occupancy = Occupancy::default();
        occupancy.switch(current);
        // One with no map yet is on the current one, as the first frame
        // tags it and admission indexes it, so the two agree on where it
        // stands and the second indexing is the same as the first.
        let mut standing = world.query_filtered::<(Entity, &atglyph_bevy::Position, Option<&atglyph_bevy::OnMap>), With<atglyph_bevy::Blocks>>();
        for (e, pos, on) in standing.iter(world) {
            occupancy.insert_on(on.map_or(current, |m| m.0), pos.0, e);
        }
        world.insert_resource(occupancy);
        world.resource_mut::<atglyph_bevy::FlowFields>().invalidate();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use atglyph_bevy::Recharge;
    use atglyph_bevy::prelude::*;
    use atglyph_core::{Direction, Point};
    use atglyph_grid::TileId;

    fn fresh() -> (App, Point) {
        let mut app = atglyph_bevy::testing::headless_app();
        app.add_plugins(atglyph_bevy::FovPlugin);
        let start = atglyph_bevy::testing::ground(&mut app);
        (app, start)
    }

    #[test]
    fn the_engine_state_survives_a_round_trip_into_a_fresh_world() {
        let (mut app, start) = fresh();
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(6), RevealsMap)).id();
        let other = app.world_mut().spawn((Actor, Blocks, Position(start.offset(3, 0)), Speed(200))).id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
        app.world_mut().write_message(Intent::new(player, Step(Direction::East)));
        app.update();
        let edited = start.offset(0, 2);
        assert!(app.world_mut().resource_mut::<WorldMap>().set_tile(edited, TileId(1)));

        // Capture: the game numbers its entities, then the engine.
        let mut remap = EntityRemap::new();
        let (p_id, o_id) = (remap.save_id(player), remap.save_id(other));
        let save = {
            app.insert_resource(Seed(RunSeed(5)));
            EngineSave::capture(app.world_mut(), &mut remap)
        };
        let text = crate::versioned::encode(1, &save).unwrap();
        let back: EngineSave = crate::versioned::decode(1, &text).unwrap();
        assert_eq!(back.now, save.now);
        assert!(back.queue.iter().any(|(id, _)| *id == p_id), "the player is in the saved queue");

        // Restore into a fresh app with fresh entities.
        let (mut app2, _) = fresh();
        let player2 = app2.world_mut().spawn((Actor, Player, Blocks, Position(start.offset(1, 0)), Viewshed::new(6), RevealsMap)).id();
        let other2 = app2.world_mut().spawn((Actor, Blocks, Position(start.offset(3, 0)), Speed(200))).id();
        let mut remap2 = EntityRemap::new();
        remap2.bind(p_id, player2);
        remap2.bind(o_id, other2);
        back.restore(app2.world_mut(), &remap2);
        app2.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app2.update();
        let w = app2.world();
        assert_eq!(w.resource::<Turns>().now(), save.now);
        assert_eq!(w.resource::<WorldMap>().tile(edited), Some(TileId(1)), "the edit came back with its place");
        assert!(w.resource::<Knowledge>().is_explored(start), "explored tiles came back");
        assert!(w.resource::<Occupancy>().is_occupied(start.offset(3, 0)), "the index was rebuilt");
        assert!(w.resource::<Turns>().contains(other2) || w.get::<MyTurn>(other2).is_some(), "the other actor is scheduled");
        assert!(w.get::<MyTurn>(player2).is_some(), "the player, who held the turn when saved, holds it again");
    }

    /// A place's secrets are kept with its terrain, so a continued run
    /// finds what was found still found and what was hidden still hidden,
    /// and still there to find.
    #[test]
    fn a_found_secret_stays_found_and_a_hidden_one_hidden_through_a_save() {
        let place = atglyph_bevy::MapId(1);
        let tiles = atglyph_grid::TileRegistry::standard();
        let (wall, floor, door) = (tiles.expect("wall"), tiles.expect("floor"), tiles.expect("door_closed"));
        let (shut, open) = (Point::new(3, 1), Point::new(5, 1));
        let mut terrain = atglyph_grid::Terrain::filled(8, 3, floor);
        terrain.set(shut, wall);
        terrain.set(open, wall);
        let secrets = vec![
            atglyph_mapgen::SecretCell { at: shut, is: door, spot: 6, group: 0, joins: (0, 1) },
            atglyph_mapgen::SecretCell { at: open, is: floor, spot: 6, group: 1, joins: (1, 2) },
        ];
        let (mut app, _) = fresh();
        {
            let mut map = app.world_mut().resource_mut::<WorldMap>();
            map.install_place(
                place,
                atglyph_bevy::PlaceBuild {
                    surface: Default::default(),
                    terrain,
                    entry: Point::new(1, 1),
                    exit: None,
                    landings: Vec::new(),
                    spots: Vec::new(),
                    locks: Vec::new(),
                    secrets,
                    ambient: atglyph_grid::Light::DARK,
                    peaceful: false,
                },
            );
            map.switch_to(place);
            map.find_secret(place, open);
        }
        app.insert_resource(Seed(RunSeed(5)));
        let save = EngineSave::capture(app.world_mut(), &mut EntityRemap::new());
        let back: EngineSave = crate::versioned::decode(1, &crate::versioned::encode(1, &save).unwrap()).unwrap();

        let (mut app2, _) = fresh();
        back.restore(app2.world_mut(), &EntityRemap::new());
        let mut map = app2.world_mut().resource_mut::<WorldMap>();
        assert_eq!((map.tile(shut), map.tile(open)), (Some(wall), Some(floor)), "the hidden one is wall and the found one open");
        assert_eq!(map.secrets(place), [atglyph_bevy::Secret { at: shut, is: door, shows: wall, spot: 6, group: 0 }]);
        map.find_secret(place, shut);
        assert_eq!(map.tile(shut), Some(door), "and the hidden one is still there to find");
    }

    /// A place keeps the landing in front of each stair set into its walls
    /// through a save, so an arrival in a continued run stands where it
    /// would have.
    #[test]
    fn a_place_keeps_its_stair_landings_through_a_save() {
        let place = atglyph_bevy::MapId(1);
        let floor = atglyph_grid::TileRegistry::standard().expect("floor");
        let landings = vec![(Point::new(1, 0), Point::new(1, 1)), (Point::new(7, 2), Point::new(6, 2))];
        let (mut app, _) = fresh();
        app.world_mut().resource_mut::<WorldMap>().install_place(
            place,
            atglyph_bevy::PlaceBuild {
                surface: Default::default(),
                terrain: atglyph_grid::Terrain::filled(8, 5, floor),
                entry: Point::new(1, 0),
                exit: Some(Point::new(7, 2)),
                landings: landings.clone(),
                spots: Vec::new(),
                locks: Vec::new(),
                secrets: Vec::new(),
                ambient: atglyph_grid::Light::DARK,
                peaceful: false,
            },
        );
        app.insert_resource(Seed(RunSeed(5)));
        let save = EngineSave::capture(app.world_mut(), &mut EntityRemap::new());
        let back: EngineSave = crate::versioned::decode(1, &crate::versioned::encode(1, &save).unwrap()).unwrap();
        let (mut app2, _) = fresh();
        back.restore(app2.world_mut(), &EntityRemap::new());
        let map = app2.world().resource::<WorldMap>();
        let kept = map.place(place).expect("the place came back");
        assert_eq!(kept.landings, landings);
        assert_eq!((kept.landing(Point::new(7, 2)), kept.landing(Point::new(3, 3))), (Point::new(6, 2), Point::new(3, 3)), "a cell with no landing is its own");
    }

    /// A place keeps the ambient its builder gave it through a save, and a
    /// continued run onto it is lit by it from its first frame, with
    /// nothing of the game's writing the light; a save written before
    /// places carried one loads them dark.
    #[test]
    fn a_place_s_ambient_survives_a_save_and_lights_the_continued_run_from_its_first_frame() {
        let (lit, dim) = (atglyph_grid::Light::white(40), atglyph_grid::Light::new(20, atglyph_grid::Rgb::new(90, 110, 200)));
        let floor = atglyph_grid::TileRegistry::standard().expect("floor");
        let build = |ambient| atglyph_bevy::PlaceBuild {
            surface: Default::default(),
            terrain: atglyph_grid::Terrain::filled(8, 5, floor),
            entry: Point::new(1, 1),
            exit: None,
            landings: Vec::new(),
            spots: Vec::new(),
            locks: Vec::new(),
            secrets: Vec::new(),
            ambient,
            peaceful: false,
        };
        let (mut app, _) = fresh();
        {
            let mut map = app.world_mut().resource_mut::<WorldMap>();
            map.install_place(atglyph_bevy::MapId(1), build(lit));
            map.install_place(atglyph_bevy::MapId(2), build(dim));
            map.switch_to(atglyph_bevy::MapId(2));
        }
        app.insert_resource(Seed(RunSeed(5)));
        let save = EngineSave::capture(app.world_mut(), &mut EntityRemap::new());
        let text = crate::versioned::encode(1, &save).unwrap();
        let back: EngineSave = crate::versioned::decode(1, &text).unwrap();

        let (mut app2, _) = fresh();
        app2.add_plugins(atglyph_bevy::LightingPlugin);
        app2.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app2.update();
        assert_eq!(app2.world().resource::<atglyph_bevy::Lighting>().ambient, atglyph_grid::Light::DARK, "dark before the continue");
        back.restore(app2.world_mut(), &EntityRemap::new());
        app2.update();
        assert_eq!(app2.world().resource::<atglyph_bevy::Lighting>().ambient, dim, "the place the run was saved on, in its own light");
        let map = app2.world().resource::<WorldMap>();
        assert_eq!(map.place(atglyph_bevy::MapId(1)).map(|p| p.ambient), Some(lit), "and the other place keeps its own");

        // A save written before places had an ambient has no word on it.
        let text = ron::to_string(&save.map).unwrap();
        let old = text
            .replace(&format!(",ambient:{}", ron::to_string(&dim).unwrap()), "")
            .replace(&format!(",ambient:{}", ron::to_string(&lit).unwrap()), "")
            .replace(&format!(",ambient:{}", ron::to_string(&atglyph_grid::Light::DARK).unwrap()), "");
        assert!(!old.contains("ambient"), "{old}");
        let older: atglyph_bevy::WorldMapSave = ron::from_str(&old).unwrap();
        assert!(older.places.iter().all(|(_, p)| p.ambient == atglyph_grid::Light::DARK), "it loads, with every place dark");
    }

    /// The stairs the player saw are part of what the player knows, so a
    /// continued run still draws them out of sight; and a save written
    /// before things were remembered still reads, remembering none.
    #[test]
    fn what_stood_where_survives_a_round_trip_and_an_older_save_remembers_nothing() {
        let (mut app, start) = fresh();
        let stairs = start.offset(2, 0);
        let look = atglyph_bevy::Recalled { glyph: '>', color: atglyph_grid::Rgb::new(235, 220, 160) };
        app.world_mut().resource_mut::<Knowledge>().see_still(|_| true, [(stairs, look)]);
        app.insert_resource(Seed(RunSeed(5)));
        let save = EngineSave::capture(app.world_mut(), &mut EntityRemap::new());
        let text = crate::versioned::encode(1, &save).unwrap();

        let (mut app2, _) = fresh();
        let back: EngineSave = crate::versioned::decode(1, &text).unwrap();
        back.restore(app2.world_mut(), &EntityRemap::new());
        assert_eq!(app2.world().resource::<Knowledge>().recalled(stairs), Some(look));

        let older = text.replace("recalled:", "ignored:");
        let back: EngineSave = crate::versioned::decode(1, &older).expect("a save with no memory of things still reads");
        assert!(back.knowledge.recalled.is_empty());
    }

    /// The engine once kept a chart of what each side had seen and saved
    /// it beside the knowledge; a run saved then still continues, the
    /// chart it carries passed over.
    #[test]
    fn a_save_that_still_carries_charts_loads() {
        let (mut app, _) = fresh();
        app.insert_resource(Seed(RunSeed(5)));
        let save = EngineSave::capture(app.world_mut(), &mut EntityRemap::new());
        let text = crate::versioned::encode(1, &save).unwrap();
        let without: Vec<&str> = text.lines().filter(|line| !line.trim_start().starts_with("charts:")).collect();
        let older = without.join("\n").replacen("knowledge:", "charts: ([(chart: (1), map: (0), tiles: [])]), knowledge:", 1);
        assert!(older.contains("charts: ([(chart"), "the older save carries a chart");
        let back: EngineSave = crate::versioned::decode(1, &older).expect("a save with a chart in it still reads");
        assert_eq!((back.seed, back.now, back.queue), (save.seed, save.now, save.queue));
    }

    /// A fire and a cloud of gas are the engine's, so a run saved while
    /// something burns is continued with it still burning, on the map it
    /// was burning on.
    #[test]
    fn fire_and_gas_survive_a_round_trip() {
        let burning = |app: &mut App| {
            app.add_plugins((atglyph_bevy::FirePlugin, atglyph_bevy::GasPlugin));
            let gases = atglyph_rules::Registry::from_defs(vec![atglyph_rules::GasDef::new("smoke")]).unwrap();
            app.insert_resource(atglyph_bevy::Registries { gases, ..Default::default() });
            app.insert_resource(atglyph_bevy::FireRules::new().glow(None));
            app.insert_resource(Seed(RunSeed(5)));
        };
        let (mut app, start) = fresh();
        burning(&mut app);
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(6), RevealsMap)).id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
        let smoke = atglyph_core::Id::from_raw(0);
        app.world_mut().write_message(atglyph_bevy::Kindle { at: start.offset(2, 0), turns: 9 });
        app.world_mut().write_message(atglyph_bevy::Release { gas: smoke, at: start.offset(0, 2), amount: 200 });
        app.world_mut().write_message(Intent::new(player, Wait));
        app.update();
        let mut remap = EntityRemap::new();
        let player_id = remap.save_id(player);
        let save = EngineSave::capture(app.world_mut(), &mut remap);
        assert!(!save.fields.fire.is_empty() && !save.fields.gases.is_empty(), "captured: {:?}", save.fields);
        let back: EngineSave = crate::versioned::decode(1, &crate::versioned::encode(1, &save).unwrap()).unwrap();

        let (mut app2, _) = fresh();
        burning(&mut app2);
        let player2 = app2.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(6), RevealsMap)).id();
        let mut remap2 = EntityRemap::new();
        remap2.bind(player_id, player2);
        back.restore(app2.world_mut(), &remap2);
        app2.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app2.update();
        app2.update();
        let w = app2.world();
        assert!(w.resource::<atglyph_bevy::Fire>().is_burning(start.offset(2, 0)), "still burning where it burned");
        assert!(w.resource::<atglyph_bevy::Gases>().at(smoke, start.offset(0, 2)) > 0, "and the smoke still hangs");
    }

    /// What abilities spend is engine state, and the design promised it a
    /// place in the save beside the clock: pools keep what is in them, and a
    /// cooldown set before saving is still live at the same clock after
    /// loading.
    #[test]
    fn ability_pools_and_cooldowns_survive_a_round_trip() {
        let (mut app, start) = fresh();
        let mut pools = Pools::new();
        pools.set(atglyph_core::Id::from_raw(0), 12);
        let mut cooldowns = Cooldowns::new();
        cooldowns.set(atglyph_core::Id::from_raw(1), 700);
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(6), RevealsMap, pools, cooldowns)).id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();

        let mut remap = EntityRemap::new();
        let p_id = remap.save_id(player);
        let save = {
            app.insert_resource(Seed(RunSeed(5)));
            EngineSave::capture(app.world_mut(), &mut remap)
        };
        let back: EngineSave = crate::versioned::decode(1, &crate::versioned::encode(1, &save).unwrap()).unwrap();

        let (mut app2, _) = fresh();
        let player2 = app2.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(6), RevealsMap)).id();
        let mut remap2 = EntityRemap::new();
        remap2.bind(p_id, player2);
        back.restore(app2.world_mut(), &remap2);

        let w = app2.world();
        let now = w.resource::<Turns>().now();
        assert_eq!(w.get::<Pools>(player2).map(|p| p.get(atglyph_core::Id::from_raw(0))), Some(12), "the pool kept what was in it");
        let ready = w.get::<Cooldowns>(player2).map(|c| c.ready_at(atglyph_core::Id::from_raw(1)));
        assert_eq!(ready, Some(700), "the cooldown kept its absolute time");
        assert!(ready.is_some_and(|t| t > now), "and is still live at the restored clock, {now}");
    }

    /// The bar is the player's own arrangement, nothing `Known` can rebuild:
    /// slotted out of id order, it comes back slot for slot, and a state
    /// with no bar in it, as a save from before bars is, puts none back.
    #[test]
    fn a_saved_run_keeps_the_hotbar_as_the_player_arranged_it() {
        let (mut app, start) = fresh();
        let id = |n| atglyph_core::Id::from_raw(n);
        let mut bar = Hotbar::default();
        bar.0[0] = Some(Slotted::Ability(id(7)));
        bar.0[3] = Some(Slotted::Ability(id(2)));
        bar.0[8] = Some(Slotted::Ability(id(5)));
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(6), RevealsMap, bar)).id();
        let mut remap = EntityRemap::new();
        let p_id = remap.save_id(player);
        let save = {
            app.insert_resource(Seed(RunSeed(5)));
            EngineSave::capture(app.world_mut(), &mut remap)
        };
        let back: EngineSave = crate::versioned::decode(1, &crate::versioned::encode(1, &save).unwrap()).unwrap();

        let (mut app2, _) = fresh();
        let player2 = app2.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(6), RevealsMap)).id();
        let mut remap2 = EntityRemap::new();
        remap2.bind(p_id, player2);
        back.restore(app2.world_mut(), &remap2);
        assert_eq!(app2.world().get::<Hotbar>(player2), Some(&bar), "every slot holds what it held");
        assert!(app2.world().get::<HotbarLoaded>(player2).is_some(), "marked as loaded, for the first rebuild of Known to find");

        let old = AbilityState { pools: vec![(atglyph_core::Id::from_raw(0), 3)], ..AbilityState::default() };
        let player3 = app2.world_mut().spawn((Actor, Player)).id();
        old.restore(app2.world_mut(), player3, &remap2);
        assert!(app2.world().get::<Hotbar>(player3).is_none(), "no bar saved, none invented");
    }

    /// A staff on the bar is the player's arrangement too: it comes back in
    /// the slot it was put in, as the staff the bag was rebuilt with.
    #[test]
    fn a_saved_run_keeps_a_thing_on_the_bar_where_the_player_put_it() {
        let (mut app, start) = fresh();
        let id = |n| atglyph_core::Id::from_raw(n);
        let staff = app.world_mut().spawn_empty().id();
        let mut bar = Hotbar::default();
        bar.0[0] = Some(Slotted::Ability(id(7)));
        bar.0[4] = Some(Slotted::Thing(staff));
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(6), RevealsMap, bar)).id();
        let mut remap = EntityRemap::new();
        let (p_id, s_id) = (remap.save_id(player), remap.save_id(staff));
        app.insert_resource(Seed(RunSeed(5)));
        let save = EngineSave::capture(app.world_mut(), &mut remap);
        let back: EngineSave = crate::versioned::decode(1, &crate::versioned::encode(1, &save).unwrap()).unwrap();

        let (mut app2, _) = fresh();
        let player2 = app2.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(6), RevealsMap)).id();
        let staff2 = app2.world_mut().spawn_empty().id();
        let mut remap2 = EntityRemap::new();
        remap2.bind(p_id, player2);
        remap2.bind(s_id, staff2);
        back.restore(app2.world_mut(), &remap2);
        let bar2 = app2.world().get::<Hotbar>(player2).expect("a bar");
        assert_eq!(bar2.at(0), Some(Slotted::Ability(id(7))));
        assert_eq!(bar2.at(4), Some(Slotted::Thing(staff2)), "the slot names the staff the bag came back with");
    }

    /// A thing the save never held, or one that did not come back, leaves
    /// its slot empty and no other slot moves.
    #[test]
    fn a_slot_whose_thing_was_not_saved_comes_back_empty() {
        let (mut app, start) = fresh();
        let id = |n| atglyph_core::Id::from_raw(n);
        let unsaved = app.world_mut().spawn_empty().id();
        let mut bar = Hotbar::default();
        bar.0[1] = Some(Slotted::Thing(unsaved));
        bar.0[2] = Some(Slotted::Ability(id(3)));
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(6), RevealsMap, bar)).id();
        let mut remap = EntityRemap::new();
        let p_id = remap.save_id(player);
        app.insert_resource(Seed(RunSeed(5)));
        let save = EngineSave::capture(app.world_mut(), &mut remap);
        let back: EngineSave = crate::versioned::decode(1, &crate::versioned::encode(1, &save).unwrap()).unwrap();

        let (mut app2, _) = fresh();
        let player2 = app2.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(6), RevealsMap)).id();
        let mut remap2 = EntityRemap::new();
        remap2.bind(p_id, player2);
        back.restore(app2.world_mut(), &remap2);
        let bar2 = app2.world().get::<Hotbar>(player2).expect("a bar");
        assert_eq!(bar2.at(1), None, "an unsaved thing leaves its slot empty");
        assert_eq!(bar2.at(2), Some(Slotted::Ability(id(3))), "and the ability beside it stays");
    }

    /// A bar written when a slot could only name an ability, a plain list of
    /// them, still reads and puts each ability back.
    #[test]
    fn a_save_written_before_things_could_be_slotted_still_loads_its_abilities() {
        /// The ability state as it was written before a slot could hold a thing.
        #[derive(Serialize)]
        struct OldAbilityState {
            pools: Vec<(StatId, i32)>,
            cooldowns: Vec<(AbilityId, u32)>,
            hotbar: Vec<Option<AbilityId>>,
        }
        let id = |n| AbilityId::from_raw(n);
        let old = OldAbilityState {
            pools: vec![(atglyph_core::Id::from_raw(0), 3)],
            cooldowns: vec![(id(1), 250)],
            hotbar: vec![Some(id(7)), None, Some(id(2)), None, None, None, None, None, None],
        };
        let text = crate::versioned::encode(1, &old).unwrap();
        let read: AbilityState = crate::versioned::decode(1, &text).expect("an older bar still reads");
        assert_eq!(
            read.hotbar,
            vec![Some(SavedSlot::Ability(id(7))), None, Some(SavedSlot::Ability(id(2))), None, None, None, None, None, None],
            "each ability is read as the slot it was"
        );
        assert_eq!((&read.pools, &read.cooldowns), (&old.pools, &old.cooldowns), "and the rest is as it was");

        let (mut app, start) = fresh();
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(6), RevealsMap)).id();
        read.restore(app.world_mut(), player, &EntityRemap::new());
        let mut bar = Hotbar::default();
        bar.0[0] = Some(Slotted::Ability(id(7)));
        bar.0[2] = Some(Slotted::Ability(id(2)));
        assert_eq!(app.world().get::<Hotbar>(player), Some(&bar), "each ability is back in its slot");
    }

    /// Two triggers, the first limited to three firings and the second to
    /// none, landing nothing: the shape a save has to carry, whatever they do.
    fn two_triggers() -> Triggers {
        let nothing = std::sync::Arc::new(atglyph_bevy::Effects::default());
        let one = |fires| atglyph_bevy::Trigger {
            on: TriggerKinds::USE,
            area: atglyph_rules::EffectArea::Here,
            fires,
            effects: nothing.clone(),
            look: None,
            every: None,
            targeting: None,
            asks: None,
            struck: false,
        };
        Triggers(vec![one(Some(3)), one(None)])
    }

    /// A half-recharged wand with a trigger that has fired twice comes back
    /// as it was. Its maximum and its period come from what the game
    /// respawned from its definition, never from the save, so a save
    /// written before the definition changed cannot hold a stale maximum.
    #[test]
    fn a_wand_mid_recharge_and_its_spent_firings_come_back_as_they_were() {
        let (mut app, _) = fresh();
        let mut triggers = two_triggers();
        triggers.0[0].fires = Some(1);
        let wand = app
            .world_mut()
            .spawn((Consumable { left: 2, max: 5, when_empty: WhenEmpty::Kept, recharge: Some(Recharge { every: 400, progress: 130 }) }, triggers))
            .id();
        let mut remap = EntityRemap::new();
        let w_id = remap.save_id(wand);
        let save = {
            app.insert_resource(Seed(RunSeed(5)));
            EngineSave::capture(app.world_mut(), &mut remap)
        };
        let back: EngineSave = crate::versioned::decode(1, &crate::versioned::encode(1, &save).unwrap()).unwrap();

        let (mut app2, _) = fresh();
        // What the game respawns from the wand's definition: full, with a
        // maximum of six now, since the file changed between runs.
        let wand2 = app2.world_mut().spawn((Consumable::new(6, WhenEmpty::Kept).recharging(400), two_triggers())).id();
        let mut remap2 = EntityRemap::new();
        remap2.bind(w_id, wand2);
        back.restore(app2.world_mut(), &remap2);

        let w = app2.world();
        let c = w.get::<Consumable>(wand2).copied().expect("still a wand");
        assert_eq!((c.left, c.max, c.recharge.map(|r| r.progress)), (2, 6, Some(130)), "what was spent and counted, over what the definition says");
        let fires: Vec<Option<u32>> = w.get::<Triggers>(wand2).expect("its triggers").0.iter().map(|t| t.fires).collect();
        assert_eq!(fires, vec![Some(1), None], "the limited trigger kept its one firing left");
    }

    /// A worn thing's pulse comes back with the progress it had, since
    /// seven eighths of a mend is seven turns a player already spent. Its
    /// period comes from what the game respawned, as a wand's maximum does.
    #[test]
    fn a_pulse_comes_back_with_its_progress() {
        let (mut app, _) = fresh();
        let plate = app.world_mut().spawn(WornTimer { every: 800, progress: 700 }).id();
        let mut remap = EntityRemap::new();
        let p_id = remap.save_id(plate);
        let save = {
            app.insert_resource(Seed(RunSeed(5)));
            EngineSave::capture(app.world_mut(), &mut remap)
        };
        let back: EngineSave = crate::versioned::decode(1, &crate::versioned::encode(1, &save).unwrap()).unwrap();

        let (mut app2, _) = fresh();
        let plate2 = app2.world_mut().spawn(WornTimer::every(800)).id();
        let mut remap2 = EntityRemap::new();
        remap2.bind(p_id, plate2);
        back.restore(app2.world_mut(), &remap2);
        assert_eq!(app2.world().get::<WornTimer>(plate2).map(|p| p.progress), Some(700));
    }

    /// An actor's own pulse comes back with the progress it had, as a worn
    /// thing's does, its period from what the game respawned.
    #[test]
    fn an_actors_pulse_comes_back_with_its_progress() {
        let (mut app, _) = fresh();
        let walker = app.world_mut().spawn(PulseTimer { every: 300, progress: 200 }).id();
        let mut remap = EntityRemap::new();
        let w_id = remap.save_id(walker);
        let save = {
            app.insert_resource(Seed(RunSeed(5)));
            EngineSave::capture(app.world_mut(), &mut remap)
        };
        let back: EngineSave = crate::versioned::decode(1, &crate::versioned::encode(1, &save).unwrap()).unwrap();

        let (mut app2, _) = fresh();
        let walker2 = app2.world_mut().spawn(PulseTimer::every(300)).id();
        let mut remap2 = EntityRemap::new();
        remap2.bind(w_id, walker2);
        back.restore(app2.world_mut(), &remap2);
        assert_eq!(app2.world().get::<PulseTimer>(walker2).map(|p| p.progress), Some(200));
    }

    /// A vent keeps nothing of its own in a save: whether it is on is the
    /// seed's, the map's, the cell's and the turn's, so a run continued from
    /// a save vents on the turns the saved run would have, though the
    /// restored world walks each cell's cycle afresh.
    #[test]
    fn a_vent_keeps_its_phase_through_a_save_and_a_load() {
        use atglyph_rules::{Cycle, CycleState, GasDef, GasVent, Registry};
        let venting = || {
            let mut tiles = atglyph_grid::TileRegistry::standard();
            let vent = tiles.register(atglyph_grid::TileProps::floor("vent").on_surface()).unwrap();
            let mut app = atglyph_bevy::testing::headless_app();
            app.add_plugins((atglyph_bevy::FovPlugin, atglyph_bevy::GasPlugin));
            let start = atglyph_bevy::testing::ground_with(&mut app, tiles);
            let cycle = Cycle { on: "2d4".parse().unwrap(), off: "2d10+9".parse().unwrap(), warns: 2 };
            let steam = GasDef { vent: Some(GasVent { tile: "vent".into(), amount: 300, cycle: Some(cycle) }), ..GasDef::new("steam").spread(60).fade(25) };
            app.insert_resource(atglyph_bevy::Registries { gases: Registry::from_defs(vec![steam]).unwrap(), ..Default::default() });
            app.insert_resource(Seed(RunSeed(5)));
            (app, start, vent)
        };
        let wait = |app: &mut App, player: Entity| {
            app.world_mut().write_message(Intent::new(player, Wait));
            app.update();
        };
        let play = |app: &mut App| {
            app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
            app.update();
            app.update();
        };
        let (mut app, start, vent) = venting();
        let vents: Vec<Point> = (0..8).map(|i| start.offset(i * 3 - 12, 4)).collect();
        for p in &vents {
            app.world_mut().resource_mut::<WorldMap>().set_surface(*p, Some(vent));
        }
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(6))).id();
        play(&mut app);
        for _ in 0..37 {
            wait(&mut app, player);
        }
        let mut remap = EntityRemap::new();
        let player_id = remap.save_id(player);
        let save = EngineSave::capture(app.world_mut(), &mut remap);
        let back: EngineSave = crate::versioned::decode(1, &crate::versioned::encode(1, &save).unwrap()).unwrap();

        let (mut app2, _, _) = venting();
        let player2 = app2.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(6))).id();
        let mut remap2 = EntityRemap::new();
        remap2.bind(player_id, player2);
        back.restore(app2.world_mut(), &remap2);
        play(&mut app2);
        let steam = atglyph_core::Id::from_raw(0);
        let now = |app: &App| {
            let w = app.world();
            let turn = u64::from(w.resource::<Turns>().turn_number());
            let states: Vec<Option<CycleState>> =
                vents.iter().map(|p| w.resource::<atglyph_bevy::TileCycles>().state_at(w.resource::<Seed>(), MapId::ZERO, *p, vent, turn)).collect();
            (turn, states, w.resource::<Gases>().cells(steam).collect::<Vec<_>>())
        };
        let mut seen: Vec<CycleState> = Vec::new();
        for _ in 0..60 {
            wait(&mut app, player);
            wait(&mut app2, player2);
            let (saved, loaded) = (now(&app), now(&app2));
            assert_eq!(loaded, saved, "turn {}: the continued run vents as the saved one does", saved.0);
            for state in saved.1.iter().flatten() {
                if !seen.contains(state) {
                    seen.push(*state);
                }
            }
        }
        assert_eq!(seen.len(), 3, "the vents were on, off and warning across the span: {seen:?}");
    }

    /// A tile that changes by chance keeps nothing of its own in a save:
    /// each roll is the seed's, the turn's and the cell's, so a run
    /// continued from a save regrows the cells the saved run would have.
    #[test]
    fn a_floor_mid_regrowth_regrows_the_same_after_a_save_and_a_load() {
        let regrowing = || {
            let mut tiles = atglyph_grid::TileRegistry::standard();
            tiles.register(atglyph_grid::TileProps::floor("tall").on_surface().opaque(true).tramples_to("flat")).unwrap();
            let flat = tiles.register(atglyph_grid::TileProps::floor("flat").on_surface().becomes(100, "tall")).unwrap();
            let mut app = atglyph_bevy::testing::headless_app();
            app.add_plugins((atglyph_bevy::FovPlugin, atglyph_bevy::TileChangePlugin));
            let start = atglyph_bevy::testing::ground_with(&mut app, tiles);
            app.insert_resource(Seed(RunSeed(5)));
            (app, start, flat)
        };
        let wait = |app: &mut App, player: Entity, turns: usize| {
            for _ in 0..turns {
                app.world_mut().write_message(Intent::new(player, Wait));
                app.update();
            }
        };
        let lying = |app: &App| app.world().resource::<WorldMap>().place(MapId::ZERO).unwrap().surface_tiles().collect::<Vec<_>>();
        let (mut app, start, flat) = regrowing();
        let field = atglyph_core::GridRect::new(start.x - 10, start.y - 10, 21, 21);
        for p in field.cells() {
            app.world_mut().resource_mut::<WorldMap>().set_surface(p, Some(flat));
        }
        let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(6))).id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
        wait(&mut app, player, 30);
        let flat_left = |app: &App| lying(app).iter().filter(|(_, t)| *t == flat).count();
        let saved_flat = flat_left(&app);
        assert!(saved_flat > 0 && saved_flat < field.area() as usize, "saved mid-regrowth: {saved_flat} flat");
        let mut remap = EntityRemap::new();
        let player_id = remap.save_id(player);
        let save = EngineSave::capture(app.world_mut(), &mut remap);
        let back: EngineSave = crate::versioned::decode(1, &crate::versioned::encode(1, &save).unwrap()).unwrap();

        let (mut app2, _, _) = regrowing();
        let player2 = app2.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(6))).id();
        let mut remap2 = EntityRemap::new();
        remap2.bind(player_id, player2);
        back.restore(app2.world_mut(), &remap2);
        app2.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app2.update();
        app2.update();
        assert_eq!(lying(&app2), lying(&app), "it loads as it was saved");
        wait(&mut app, player, 60);
        wait(&mut app2, player2, 60);
        assert!(flat_left(&app2) < saved_flat, "it went on regrowing after the load");
        assert_eq!(lying(&app2), lying(&app), "and regrew the same cells the saved run did");
    }
}
