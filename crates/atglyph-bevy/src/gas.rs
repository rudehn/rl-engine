//! Gas over the map.
//!
//! Which gases there are is [`Registries::gases`]; how each spreads is
//! [`atglyph_rules::gas`]. This keeps one field per gas per map in [`Gases`],
//! gives off what [`Release`] asks for, what a [`Vents`] entity puts out and
//! what each cell of a tile a gas is vented by does, steps every gas a whole
//! turn at a time, writes the gas thick enough to hide what is behind it into
//! the map's veil, tells the [`Lighting`] what a gas that darkens takes from
//! each cell, and reports whoever breathes it.
//!
//! What spills where and which way a cloud swirls are hashed from the run's
//! seed, the turn and the cell, as fire's rolls are, so a cloud spreads the
//! same whichever order it is stepped in and a save holds no generator for it.
//!
//! A tile a gas is [vented](atglyph_rules::gas::GasVent) by is found by its
//! name when play begins, and play is refused when the map has no tile by
//! that name. Each cell of it on the current map gives off the vent's amount
//! every whole turn its [`Cycle`](atglyph_rules::cycle::Cycle) is on, or
//! every turn with no cycle; the cycles are [`TileCycles`]'s, so a cell's
//! rhythm is the seed's, the map's and the cell's, and a vent keeps nothing
//! in a save. The map indexes the tile's cells, so a floor with none of it
//! costs nothing, and only the floor being played vents, as nothing else
//! happens on a floor left behind.
//!
//! What a gas does beyond its [`Breath`](atglyph_rules::gas::Breath) is the game's,
//! answered from [`Breathed`], which is sent every turn an actor stands in some.

use crate::app::EngineApp;
use atglyph_core::Point;
use atglyph_core::seed::position_hash;
use atglyph_grid::TileId;
use atglyph_rules::Registry;
use atglyph_rules::cycle::CycleState;
use atglyph_rules::gas::{self, GasDef, GasId};
use bevy::prelude::*;

use crate::components::{Actor, Position};
use crate::cycles::TileCycles;
use crate::fields::{MapFields, SavedField};
use crate::lighting::Lighting;
use crate::places::{MapId, OnMap};
use crate::registries::Registries;
use crate::seed::Seed;
use crate::state::EngineState;
use crate::status::ApplyStatus;
use crate::turn::{TurnEnd, Turns};
use crate::world::WorldMap;

/// Every gas on every map.
#[derive(Resource, Debug, Default)]
pub struct Gases {
    /// One per registered gas, by id.
    layers: Vec<MapFields<u8>>,
    /// Moved whenever what a darkening gas holds may have, so the light asks
    /// again only then rather than reading every cell on every pass.
    stirred: u64,
}

impl Gases {
    /// How much of `gas` is at world cell `p` on the current map.
    pub fn at(&self, gas: GasId, p: Point) -> u8 {
        self.layers.get(gas.index()).map_or(0, |l| l.get(p))
    }

    /// The densest gas at `p` on the current map, and how dense.
    pub fn densest(&self, p: Point) -> Option<(GasId, u8)> {
        self.layers.iter().enumerate().map(|(i, l)| (GasId::from_raw(i as u32), l.get(p))).filter(|(_, c)| *c > 0).max_by_key(|(_, c)| *c)
    }

    /// Every cell on the current map holding some of `gas`, in world
    /// coordinates.
    pub fn cells(&self, gas: GasId) -> impl Iterator<Item = (Point, u8)> + '_ {
        self.layers.get(gas.index()).into_iter().flat_map(|l| l.cells())
    }

    /// Gives off `amount` of `gas` at `p` on the current map at once: what
    /// the cell has room for stays, and the rest spills to the nearest cells
    /// `map` lets gas into, as [`gas::release`] says. `salt` is what the
    /// ragged edge is hashed from; [`spill_salt`] is the turn's.
    pub(crate) fn release(&mut self, gas: GasId, p: Point, amount: u16, map: &WorldMap, salt: u64) {
        let Some(layer) = self.layers.get_mut(gas.index()) else { return };
        let origin = layer.origin();
        gas::release(layer.field_mut(), p - origin, amount, |q| !map.blocks_projectiles(q + origin), |q| roll(salt, q + origin));
        self.stirred += 1;
    }

    /// Takes every bit of `gas` out of `p`.
    pub(crate) fn clear_at(&mut self, gas: GasId, p: Point) {
        if let Some(layer) = self.layers.get_mut(gas.index()) {
            layer.update(p, |_| 0);
            self.stirred += 1;
        }
    }

    /// Makes a field for each of `kinds` gases and fits them all to the map
    /// readers read.
    pub(crate) fn fit(&mut self, kinds: usize, map: &WorldMap) {
        if self.layers.len() < kinds {
            self.layers.resize_with(kinds, MapFields::default);
        }
        for layer in &mut self.layers {
            self.stirred += u64::from(layer.follow(map));
        }
    }

    /// What every darkening gas on the current map takes from the light, as
    /// world cells and shares out of 255, sorted so two readings of the same
    /// cloud are equal. A cell two gases darken is listed for each, and the
    /// light blends them as it blends any two darknesses.
    fn shades(&self, defs: &Registry<GasDef>) -> Vec<(Point, u8)> {
        let mut cells: Vec<(Point, u8)> = defs
            .iter()
            .filter(|(_, def)| def.darkens.is_some())
            .filter_map(|(id, def)| self.layers.get(id.index()).map(|layer| (layer, def)))
            .flat_map(|(layer, def)| layer.cells().map(move |(p, c)| (p, def.shade(c))))
            .filter(|(_, share)| *share > 0)
            .collect();
        cells.sort_unstable();
        cells
    }

    /// Every gas on every map, for saving.
    pub fn export(&self) -> Vec<(GasId, Vec<SavedField<u8>>)> {
        self.layers.iter().enumerate().map(|(i, l)| (GasId::from_raw(i as u32), l.export())).filter(|(_, maps)| !maps.is_empty()).collect()
    }

    /// Replaces every gas with what a save held.
    pub fn import(&mut self, saved: impl IntoIterator<Item = (GasId, Vec<SavedField<u8>>)>) {
        self.layers.clear();
        self.stirred += 1;
        for (gas, maps) in saved {
            if self.layers.len() <= gas.index() {
                self.layers.resize_with(gas.index() + 1, MapFields::default);
            }
            self.layers[gas.index()].import(maps);
        }
    }
}

/// Asks for `amount` more of `gas` at `at` on the current map.
///
/// Given off as soon as fields are stepped in the pass it is sent in, so a
/// cloud an ability releases hangs there before anyone else acts.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Release {
    /// Which gas.
    pub gas: GasId,
    /// Where.
    pub at: Point,
    /// How much, a full cell being `gas::FULL`: what the cell has no room
    /// for spills to the nearest cells, so a grenade's worth is a cloud.
    pub amount: u16,
}

/// Gives off `amount` of `gas` wherever this entity is, every whole turn: a
/// vent, a pool, a censer.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Vents {
    /// Which gas.
    pub gas: GasId,
    /// How much a turn, a full cell being `gas::FULL`.
    pub amount: u16,
}

/// Each tile a gas is vented by, found by name when play begins.
#[derive(Resource, Debug, Default)]
struct TileVents(Vec<TileVent>);

/// A gas every cell of a tile gives off.
#[derive(Debug, Clone, Copy)]
struct TileVent {
    gas: GasId,
    tile: TileId,
    /// How much a turn.
    amount: u16,
    /// Whether only on the on turns of the tile's cycle, rather than every
    /// turn.
    cycled: bool,
}

/// Finds the tile each vented gas names among the map's tiles, runs it on
/// the vent's cycle and has the map index its cells, when play begins: here
/// rather than when the gases are read, since a gas file names no tiles and
/// the map's tiles are only known once there is a map. After the check
/// of what play needs, so a missing map or registry is reported by name.
///
/// # Panics
/// Panics naming the gas and the tile when the map has no tile by that
/// name, since a vent that never vents is a typo nobody would see, and
/// naming both when two gases vent one tile on two cycles, since a tile
/// runs on one.
fn find_vents(registries: Res<Registries>, mut map: ResMut<WorldMap>, mut cycles: ResMut<TileCycles>, mut vents: ResMut<TileVents>) {
    vents.0.clear();
    let mut cycled: Vec<(TileId, GasId)> = Vec::new();
    for (gas, def) in registries.gases.iter() {
        let Some(vent) = &def.vent else { continue };
        let Some(index) = map.tables().names.iter().position(|name| *name == vent.tile) else {
            panic!("GasPlugin: the gas \"{}\" is vented by \"{}\", which is no tile", def.name, vent.tile);
        };
        let tile = TileId(index as u16);
        if let Some(cycle) = vent.cycle {
            if let Some((_, other)) = cycled.iter().find(|(t, _)| *t == tile)
                && cycles.cycle(tile) != Some(&cycle)
            {
                let other = &registries.gases.get(*other).name;
                panic!("GasPlugin: the gases \"{other}\" and \"{}\" are vented by \"{}\" on two cycles, and a tile runs on one", def.name, vent.tile);
            }
            cycled.push((tile, gas));
            cycles.insert(tile, cycle);
        }
        map.watch(tile);
        vents.0.push(TileVent { gas, tile, amount: vent.amount, cycled: vent.cycle.is_some() });
    }
}

/// An actor spent a whole turn standing in gas.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Breathed {
    /// Who.
    pub actor: Entity,
    /// What.
    pub gas: GasId,
    /// How thick.
    pub amount: u8,
}

/// What a spill on `turn` is hashed from: which of two nearly as near cells
/// it fills first.
pub(crate) fn spill_salt(seed: &Seed, turn: u32) -> u64 {
    seed.0.derive(crate::seed::GAS_SPILL, u64::from(turn))
}

/// What the swirls of `turn` are hashed from.
fn swirl_salt(seed: &Seed, turn: u32) -> u64 {
    seed.0.derive(crate::seed::GAS_SWIRL, u64::from(turn))
}

/// A cell's roll under `salt`, by its coordinates, so a cloud swirls alike
/// however it came to be there.
fn roll(salt: u64, p: Point) -> u32 {
    position_hash(salt, p.x, p.y) as u32
}

/// Gives off what was asked for this pass.
pub(crate) fn release_gas(
    mut requests: MessageReader<Release>,
    mut gases: ResMut<Gases>,
    registries: Res<Registries>,
    map: Res<WorldMap>,
    seed: Res<Seed>,
    clock: Res<Turns>,
) {
    gases.fit(registries.gases.len(), &map);
    let salt = spill_salt(&seed, clock.turn_number());
    for request in requests.read() {
        gases.release(request.gas, request.at, request.amount, &map, salt);
    }
}

/// Tells the light what darkening gas on the current map takes from it,
/// just before each recast, in the pass and in the frame.
///
/// Here rather than at the end of [`step_gases`] because a cloud's light also
/// changes with no turn passing: the frame the player comes back to a floor
/// that holds one, or a save puts one back, the field is fitted to the map
/// and the light read from it before anybody decides or anything is drawn.
///
/// A game with no darkening gas, or no [`Lighting`], stops at the first
/// question, and one with a cloud reads it only when [`Gases`] says it may
/// have moved. A reading that finds the same shroud leaves the lighting
/// unmarked, so nothing is recast for it.
pub(crate) fn darken_by_gas(mut gases: ResMut<Gases>, registries: Res<Registries>, map: Res<WorldMap>, lighting: Option<ResMut<Lighting>>) {
    let Some(mut lighting) = lighting else { return };
    if registries.gases.iter().all(|(_, def)| def.darkens.is_none()) {
        return;
    }
    gases.fit(registries.gases.len(), &map);
    if lighting.shroud_read() == Some(gases.stirred) {
        return;
    }
    lighting.bypass_change_detection().mark_shroud_read(gases.stirred);
    let shades = gases.shades(&registries.gases);
    if lighting.shroud_differs(map.current(), &shades) {
        lighting.set_shroud(map.current(), shades);
    }
}

/// What stepping gas reads and writes besides the gases themselves.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Air<'w, 's> {
    registries: Res<'w, Registries>,
    map: ResMut<'w, WorldMap>,
    seed: Res<'w, Seed>,
    clock: Res<'w, Turns>,
    vents: Query<'w, 's, (&'static Position, &'static Vents, Option<&'static OnMap>)>,
    tile_vents: Res<'w, TileVents>,
    cycles: ResMut<'w, TileCycles>,
    breathers: Query<'w, 's, (Entity, &'static Position, Option<&'static OnMap>), With<Actor>>,
    afflict: MessageWriter<'w, ApplyStatus>,
    breathed: MessageWriter<'w, Breathed>,
}

/// Every whole turn: what vents and the cells of vented tiles give off,
/// every gas spread and faded over what holds gas, the veil redrawn, and
/// whoever stands in gas breathing it.
///
/// A tile that stops a thrown thing stops gas too, so walls and closed doors
/// hold a cloud back and open water does not.
pub(crate) fn step_gases(mut ends: MessageReader<TurnEnd>, mut gases: ResMut<Gases>, air: Air) {
    let passed = ends.read().count() as u32;
    if passed == 0 {
        return;
    }
    let Air { registries, mut map, seed, clock, vents, tile_vents, mut cycles, breathers, mut afflict, mut breathed } = air;
    gases.fit(registries.gases.len(), &map);
    let here = map.current();
    let on_here = |on: Option<&OnMap>| on.map_or(MapId::ZERO, |m| m.0) == here;
    for step in 0..passed {
        let turn = clock.turn_number() + 1 - passed + step;
        let spill = spill_salt(&seed, turn);
        for (pos, vent, on) in &vents {
            if on_here(on) {
                gases.release(vent.gas, pos.0, vent.amount, &map, spill);
            }
        }
        for vent in &tile_vents.0 {
            for p in map.cells_of(vent.tile) {
                if !vent.cycled || cycles.step(&seed, here, p, vent.tile, u64::from(turn)) == Some(CycleState::On) {
                    gases.release(vent.gas, p, vent.amount, &map, spill);
                }
            }
        }
        let swirl = swirl_salt(&seed, turn);
        for (id, def) in registries.gases.iter() {
            let Some(layer) = gases.layers.get_mut(id.index()) else { continue };
            let origin = layer.origin();
            let stirs = def.darkens.is_some() && !layer.field_mut().is_clear();
            gas::diffuse(layer.field_mut(), def, |p| !map.blocks_projectiles(p + origin), |p| roll(swirl, p + origin));
            gases.stirred += u64::from(stirs);
        }
    }
    // Thick enough to hide what is behind it: into the veil the map reads
    // opacity through, so sight and light both stop there.
    let layers = &gases.layers;
    let veiled: Vec<Point> = registries
        .gases
        .iter()
        .filter(|(_, def)| def.veils_at.is_some())
        .filter_map(|(id, def)| layers.get(id.index()).map(|l| (l, def)))
        .flat_map(|(layer, def)| layer.cells().filter(move |(_, c)| def.veils(*c)).map(|(p, _)| p))
        .collect();
    map.set_veil(veiled);
    for (actor, pos, on) in &breathers {
        if !on_here(on) {
            continue;
        }
        for (id, def) in registries.gases.iter() {
            let amount = gases.at(id, pos.0);
            if amount == 0 {
                continue;
            }
            breathed.write(Breathed { actor, gas: id, amount });
            // A breath for every turn spent in it, its turns rolled from the
            // seed, the turn and the cell, so whoever stands in it is dealt
            // the same whatever order they are visited in.
            if let Some(breath) = def.breathed(amount) {
                for step in 0..passed {
                    let turn = u64::from(clock.turn_number() + 1 - passed + step);
                    let turns = crate::seed::hashed_roll(Some(&seed), crate::seed::GAS_BREATH, turn, pos.0, id.index() as u64, breath.turns).max(1) as u32;
                    afflict.write(ApplyStatus { target: actor, status: breath.status, turns, by: None, held_by: None });
                }
            }
        }
    }
}

/// Gas: [`Gases`], given off by [`Release`], [`Vents`] and the tiles gases
/// are vented by, on their [`TileCycles`], spread and faded every whole
/// turn, hiding what is behind it, taking the light where it darkens and
/// breathed by whoever stands in it.
///
/// Needs [`Registries`] with the gases in it and the run's [`Seed`]. A
/// status a gas inflicts is landed by the engine's own
/// [statuses](crate::status).
/// Registers the `Emit` ability effect, so abilities may give gas off.
pub struct GasPlugin;

impl Plugin for GasPlugin {
    fn build(&self, app: &mut App) {
        use crate::app::EngineApp;
        use crate::lighting::{light_places, relight, update_lighting};
        use crate::plugin::{DecideSet, EngineSet, FieldSet, Turn};
        app.init_resource::<Gases>()
            .reset_on_new_run::<Gases>()
            .init_resource::<TileCycles>()
            .reset_on_new_run::<TileCycles>()
            .init_resource::<TileVents>()
            .add_message::<Release>()
            .add_message::<Breathed>()
            .add_message::<ApplyStatus>()
            .needs::<Registries>("GasPlugin", "`Registries`, with the gases in it, loaded with `gas::load`")
            .needs::<Seed>("GasPlugin", "`Seed(RunSeed(n))`, which a cloud's spill and swirls are hashed from")
            .add_effect::<crate::effects::Emit>()
            .add_systems(OnEnter(EngineState::Playing), find_vents.after(crate::plugin::check_requirements))
            .add_systems(Turn, (release_gas, step_gases).chain().in_set(FieldSet::Gas))
            .add_systems(Turn, darken_by_gas.in_set(DecideSet::Light).after(light_places).before(relight))
            .add_systems(Update, darken_by_gas.in_set(EngineSet::Light).after(light_places).before(update_lighting));
    }

    fn finish(&self, app: &mut App) {
        app.depends_on::<crate::plugin::CorePlugin>("GasPlugin");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::combat::{CombatPlugin, Health};
    use crate::components::{Blocks, Player, RevealsMap, Viewshed};
    use crate::status::ActiveStatuses;
    use crate::testing::headless_app;
    use crate::turn::{Intent, Wait};
    use atglyph_rules::cycle::Cycle;
    use atglyph_rules::gas::GasVent;
    use atglyph_rules::{StatusDef, StatusId};

    struct Rig {
        app: App,
        player: Entity,
        start: Point,
        smoke: GasId,
        fumes: GasId,
        choking: StatusId,
    }

    impl Rig {
        /// Open ground, a player, smoke thick enough to hide behind, and fumes
        /// that choke whoever breathes enough of them.
        fn new() -> Self {
            let mut app = headless_app();
            app.add_plugins((crate::fov::FovPlugin, CombatPlugin, GasPlugin));
            let start = crate::testing::ground(&mut app);
            crate::testing::two_sides(&mut app);
            let statuses = Registry::from_defs(vec![StatusDef::new("choking")]).unwrap();
            let choking = statuses.expect("choking");
            let gases = Registry::from_defs(vec![
                GasDef::new("smoke").spread(60).fade(5).veils_at(60),
                GasDef::new("fumes").spread(40).fade(10).inflicts(50, choking, 2),
            ])
            .unwrap();
            let (smoke, fumes) = (gases.expect("smoke"), gases.expect("fumes"));
            {
                let mut registries = app.world_mut().resource_mut::<Registries>();
                registries.statuses = statuses;
                registries.gases = gases;
            }
            let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(10), RevealsMap, Health::full(30))).id();
            app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
            app.update();
            app.update();
            Self { app, player, start, smoke, fumes, choking }
        }

        fn wait(&mut self, turns: usize) {
            for _ in 0..turns {
                self.app.world_mut().write_message(Intent::new(self.player, Wait));
                self.app.update();
            }
        }

        fn gas(&self, gas: GasId, p: Point) -> u8 {
            self.app.world().resource::<Gases>().at(gas, p)
        }

        fn sees(&self, p: Point) -> bool {
            self.app.world().get::<Viewshed>(self.player).unwrap().can_see(p)
        }
    }

    #[test]
    fn a_vent_fills_the_cells_around_it_and_a_wall_keeps_it_out() {
        let mut rig = Rig::new();
        let fumes = rig.fumes;
        for y in -4..=4 {
            let wall = rig.start.offset(5, y);
            rig.app.world_mut().resource_mut::<WorldMap>().set_tile(wall, TileId(1));
        }
        let vent = rig.start.offset(3, 0);
        rig.app.world_mut().spawn((Position(vent), Vents { gas: fumes, amount: 60 }));
        rig.wait(8);
        assert!(rig.gas(fumes, vent) > 0 && rig.gas(fumes, vent.offset(-1, 0)) > 0, "it filled the cells around the vent");
        assert_eq!(rig.gas(fumes, rig.start.offset(5, 0)), 0, "not the wall");
        assert_eq!(rig.gas(fumes, rig.start.offset(6, 0)), 0, "nor past it");
    }

    #[test]
    fn thick_smoke_hides_what_is_behind_it_until_it_thins() {
        let mut rig = Rig::new();
        let (smoke, behind) = (rig.smoke, rig.start.offset(6, 0));
        assert!(rig.sees(behind));
        for y in -2..=2 {
            let at = rig.start.offset(3, y);
            rig.app.world_mut().write_message(Release { gas: smoke, at, amount: 255 });
        }
        rig.wait(1);
        assert!(!rig.sees(behind), "hidden behind the smoke");
        assert!(rig.sees(rig.start.offset(2, 0)), "while this side of it is still in sight");
        rig.wait(80);
        assert!(rig.sees(behind), "and in sight again once it thinned");
    }

    /// A gas inflicts its status once for every whole turn spent in it: a
    /// slow breather whose one wait takes two turns takes two breaths, so a
    /// status that stacks gathers a stack a turn.
    #[test]
    fn a_pass_of_two_whole_turns_in_a_gas_is_two_breaths() {
        let mut rig = Rig::new();
        let (fumes, player, at) = (rig.fumes, rig.player, rig.start);
        let statuses = Registry::from_defs(vec![StatusDef::new("choking").stacking(atglyph_rules::Stacking::Stack)]).unwrap();
        let choking = statuses.expect("choking");
        {
            let mut registries = rig.app.world_mut().resource_mut::<Registries>();
            registries.statuses = statuses;
            registries.gases = Registry::from_defs(vec![GasDef::new("smoke"), GasDef::new("fumes").spread(0).fade(1).inflicts(10, choking, 30)]).unwrap();
        }
        rig.app.world_mut().write_message(Release { gas: fumes, at, amount: 200 });
        rig.wait(1);
        let before = rig.app.world().get::<ActiveStatuses>(player).unwrap().count(choking);
        rig.app.world_mut().entity_mut(player).insert(crate::components::Speed(50));
        rig.wait(1);
        let after = rig.app.world().get::<ActiveStatuses>(player).unwrap().count(choking);
        assert_eq!(after - before, 2, "a wait of two turns, two breaths: {before} then {after}");
    }

    /// A breath's turns may be dice, rolled within them from the seed, the
    /// turn and the cell, so the same run chokes the same.
    #[test]
    fn a_breath_of_dice_turns_rolls_within_them_the_same_for_the_same_seed() {
        let choked_for = || {
            let mut rig = Rig::new();
            let (fumes, choking, player, at) = (rig.fumes, rig.choking, rig.player, rig.start);
            let dice = atglyph_core::DiceRoll { num: 1, sides: 4, bonus: 10 };
            rig.app.world_mut().resource_mut::<Registries>().gases =
                Registry::from_defs(vec![GasDef::new("smoke"), GasDef::new("fumes").spread(40).fade(10).inflicts(50, choking, dice)]).unwrap();
            rig.app.world_mut().write_message(Release { gas: fumes, at, amount: 200 });
            rig.wait(1);
            rig.app.world().get::<ActiveStatuses>(player).unwrap().iter().find(|s| s.id == choking).map(|s| s.turns).expect("choking")
        };
        let turns = choked_for();
        assert!((10..=14).contains(&turns), "{turns}: within 1d4+10, less what has ticked");
        assert_eq!(turns, choked_for(), "the same seed, the same breath");
    }

    /// Open ground with a "vent" surface tile at every cell `cells` names
    /// round the start, a player, and "steam" vented by `vent`: a gas that
    /// neither spreads nor lingers, half a cell of which is a single unit
    /// once a turn has faded it and none a turn later, so a cell holds some
    /// after a turn exactly when it was given off in that turn.
    struct VentRig {
        app: App,
        player: Entity,
        start: Point,
        steam: GasId,
        vent: TileId,
    }

    impl VentRig {
        fn new(vent: GasVent, cells: impl FnOnce(Point) -> Vec<Point>) -> Self {
            Self::with(vec![vent], cells)
        }

        /// The rig with "steam" vented by the first of `vents`, and a gas
        /// like it vented by each of the others.
        fn with(vents: Vec<GasVent>, cells: impl FnOnce(Point) -> Vec<Point>) -> Self {
            let mut app = headless_app();
            app.add_plugins((crate::fov::FovPlugin, GasPlugin));
            let mut tiles = atglyph_grid::TileRegistry::standard();
            let tile = tiles.register(atglyph_grid::TileProps::floor("vent").on_surface()).unwrap();
            let start = crate::testing::ground_with(&mut app, tiles);
            for p in cells(start) {
                app.world_mut().resource_mut::<WorldMap>().set_surface(p, Some(tile));
            }
            let like_steam =
                |(i, vent)| GasDef { vent: Some(vent), ..GasDef::new(if i == 0 { "steam".into() } else { format!("steam {i}") }).spread(0).fade(99) };
            let gases = Registry::from_defs(vents.into_iter().enumerate().map(like_steam).collect()).unwrap();
            let steam = gases.expect("steam");
            app.insert_resource(Registries { gases, ..Default::default() });
            app.insert_resource(Seed(crate::testing::TEST_SEED));
            let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(10), RevealsMap)).id();
            app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
            app.update();
            app.update();
            Self { app, player, start, steam, vent: tile }
        }

        fn wait(&mut self, turns: usize) {
            for _ in 0..turns {
                self.app.world_mut().write_message(Intent::new(self.player, Wait));
                self.app.update();
            }
        }

        fn gas(&self, p: Point) -> u8 {
            self.app.world().resource::<Gases>().at(self.steam, p)
        }

        fn turn(&self) -> u64 {
            u64::from(self.app.world().resource::<Turns>().turn_number())
        }

        /// What [`TileCycles`] says of the vent at `p` on `turn`.
        fn state(&self, p: Point, turn: u64) -> Option<CycleState> {
            let world = self.app.world();
            world.resource::<TileCycles>().state_at(world.resource::<Seed>(), MapId::ZERO, p, self.vent, turn)
        }
    }

    /// The design's vent: 50 a turn, on for `2d4` turns and off for
    /// `2d10+9`, warning for the last two.
    fn design_vent(tile: &str) -> GasVent {
        let cycle = Cycle { on: "2d4".parse().unwrap(), off: "2d10+9".parse().unwrap(), warns: 2 };
        GasVent { tile: tile.into(), amount: 50, cycle: Some(cycle) }
    }

    #[test]
    fn a_vent_tile_gives_off_its_gas_only_on_its_on_turns() {
        let mut rig = VentRig::new(design_vent("vent"), |start| vec![start.offset(3, 0)]);
        let at = rig.start.offset(3, 0);
        let mut on = 0;
        for _ in 0..200 {
            rig.wait(1);
            let state = rig.state(at, rig.turn()).expect("the vent runs on a cycle");
            assert_eq!(rig.gas(at) > 0, state == CycleState::On, "turn {}: {state:?} and {} gas", rig.turn(), rig.gas(at));
            on += usize::from(state == CycleState::On);
        }
        assert!((20..=80).contains(&on), "on for {on} of 200 turns");
    }

    #[test]
    fn a_vent_with_no_cycle_gives_off_its_gas_every_turn() {
        let vent = GasVent { cycle: None, ..design_vent("vent") };
        let mut rig = VentRig::new(vent, |start| vec![start.offset(3, 0)]);
        let at = rig.start.offset(3, 0);
        assert_eq!(rig.state(at, 0), None, "no cycle to be in");
        for _ in 0..30 {
            rig.wait(1);
            assert!(rig.gas(at) > 0, "turn {}", rig.turn());
        }
    }

    #[test]
    fn vents_on_one_floor_do_not_run_in_step() {
        let cells = |start: Point| (0..20).map(|i| start.offset(i - 10, 3)).collect::<Vec<_>>();
        let mut rig = VentRig::new(design_vent("vent"), cells);
        let row = cells(rig.start);
        let mut on: Vec<Vec<u64>> = vec![Vec::new(); row.len()];
        for _ in 0..200 {
            rig.wait(1);
            for (i, p) in row.iter().enumerate() {
                if rig.gas(*p) > 0 {
                    on[i].push(rig.turn());
                }
            }
        }
        assert!(on.iter().all(|turns| !turns.is_empty()), "every vent vented: {on:?}");
        let distinct: std::collections::BTreeSet<&Vec<u64>> = on.iter().collect();
        assert!(distinct.len() > 10, "{} rhythms among 20 vents: {on:?}", distinct.len());
    }

    #[test]
    fn about_one_vent_in_five_is_on_when_the_floor_is_first_entered() {
        let block = |start: Point| atglyph_core::GridRect::new(start.x - 10, start.y - 10, 20, 20).cells().collect::<Vec<_>>();
        let rig = VentRig::new(design_vent("vent"), block);
        let cells = block(rig.start);
        let on = cells.iter().filter(|p| rig.state(**p, 0) == Some(CycleState::On)).count();
        let share = on as f64 / cells.len() as f64;
        assert!((0.12..=0.28).contains(&share), "{on} of {} on at turn 0", cells.len());
    }

    #[test]
    fn a_vent_on_a_floor_left_behind_gives_off_nothing() {
        let vent = GasVent { cycle: None, ..design_vent("vent") };
        let mut rig = VentRig::new(vent, |start| vec![start.offset(3, 0)]);
        let floor = rig.app.world().resource::<WorldMap>().tables().names.iter().position(|n| n == "floor").unwrap();
        let elsewhere = crate::places::PlaceBuild {
            surface: Default::default(),
            terrain: atglyph_grid::Terrain::filled(48, 48, TileId(floor as u16)),
            entry: rig.start,
            exit: None,
            landings: Vec::new(),
            spots: Vec::new(),
            locks: Vec::new(),
            secrets: Vec::new(),
            ambient: atglyph_grid::Light::DARK,
            peaceful: false,
        };
        rig.app.world_mut().resource_mut::<WorldMap>().install_place(MapId(1), elsewhere);
        rig.wait(3);
        let (player, start) = (rig.player, rig.start);
        let to = crate::places::Destination::Place { map: MapId(1), arrive: crate::places::Arrive::At(start) };
        rig.app.world_mut().write_message(crate::places::WarpRequest { actor: player, to, after: None });
        rig.app.update();
        assert_eq!(rig.app.world().resource::<WorldMap>().current(), MapId(1));
        let left = rig.app.world().resource::<Gases>().export();
        assert!(left.len() == 1 && left[0].1.iter().all(|f| f.map == MapId::ZERO), "what the vent gave off before it was left: {left:?}");
        rig.wait(30);
        assert_eq!(rig.gas(start.offset(3, 0)), 0, "nothing given off on this floor where the vent stands on the one left");
        assert_eq!(rig.app.world().resource::<Gases>().export(), left, "nor on the floor left behind, nor anywhere here");
    }

    #[test]
    #[should_panic(expected = "the gases \"steam\" and \"steam 1\" are vented by \"vent\" on two cycles")]
    fn two_gases_vented_by_one_tile_on_two_cycles_refuse_play() {
        let other = Cycle { warns: 3, ..design_vent("vent").cycle.unwrap() };
        VentRig::with(vec![design_vent("vent"), GasVent { cycle: Some(other), ..design_vent("vent") }], |_| Vec::new());
    }

    #[test]
    fn two_gases_vented_by_one_tile_on_one_cycle_vent_together() {
        let mut rig = VentRig::with(vec![design_vent("vent"), design_vent("vent")], |start| vec![start.offset(3, 0)]);
        let (at, second) = (rig.start.offset(3, 0), GasId::from_raw(1));
        for _ in 0..60 {
            rig.wait(1);
            assert_eq!(rig.gas(at) > 0, rig.app.world().resource::<Gases>().at(second, at) > 0, "turn {}", rig.turn());
        }
    }

    #[test]
    #[should_panic(expected = "is vented by \"nowhere\", which is no tile")]
    fn a_vent_naming_no_tile_refuses_play_naming_the_gas_and_the_tile() {
        VentRig::new(design_vent("nowhere"), |_| Vec::new());
    }

    #[test]
    fn breathing_enough_of_a_gas_that_bites_inflicts_its_status() {
        let mut rig = Rig::new();
        let (fumes, choking, player, at) = (rig.fumes, rig.choking, rig.player, rig.start);
        rig.app.world_mut().write_message(Release { gas: fumes, at, amount: 30 });
        rig.wait(1);
        assert!(!rig.app.world().get::<ActiveStatuses>(player).unwrap().has(choking), "too thin to choke on");
        rig.app.world_mut().write_message(Release { gas: fumes, at, amount: 200 });
        rig.wait(1);
        assert!(rig.app.world().get::<ActiveStatuses>(player).unwrap().has(choking), "thick enough to");
    }
}
