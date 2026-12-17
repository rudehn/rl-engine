//! The effects the engine ships: what an effect list can ask of the
//! subsystems the engine owns.
//!
//! `Harm`, `Mend` and `Inflict` grow with their carrier's `EffectBonus`;
//! the others ignore it.
//!
//! [`Harm`] asks combat's damage pipeline and [`Mend`] its healing, [`Inflict`] and
//! [`Cleanse`] ask statuses, and [`Shove`], [`Pull`] and [`Teleport`] move
//! an actor through [`EffectWorld`]; [`EngineApp::add_engine_effects`](crate::app::EngineApp::add_engine_effects) registers those
//! seven. [`Ignite`] asks fire, [`Emit`] asks gas and [`Noise`] asks
//! hearing, and each is registered by the plugin that answers it, so a
//! content file naming one works exactly when the game has that subsystem.
//! Here, rather than each in the module that owns its mechanic, so the
//! dependency runs one way: effects are built on combat, statuses, fire,
//! gas and noise, and none of those has to know an effect list exists.

use atglyph_core::{DiceRoll, Point};
use atglyph_rules::ability::{RawValue, read_args};
use atglyph_rules::damage::DamageKindId;
use atglyph_rules::gas::GasId;
use atglyph_rules::{Hit, Names, StatusId};
use bevy::prelude::*;

use atglyph_rules::ai::{ActorView, Impact, Prospect};

use super::{Effect, EffectBonus, EffectWorld, FromArgs, Landing, PredictCtx};
use crate::app::EngineApp;
use crate::combat::{DamageEvent, Heal};
use crate::registries::Registries;
use crate::status::{ApplyStatus, RemoveStatus};

/// Damage everyone the ability's aim wanted under its footprint.
///
/// Through [`DamageEvent`] rather than onto health directly, so a
/// fireball is mitigated by the same armor, resistances and stages a
/// sword is, and a game that inserts a stage gets it on both at once.
#[derive(Debug, Clone, Copy)]
pub struct Harm {
    /// What kind of damage.
    pub kind: DamageKindId,
    /// How much, rolled per target, before any bonus.
    pub roll: DiceRoll,
}

impl Harm {
    /// The roll with `bonus`'s amount added.
    pub(crate) fn roll_with(&self, bonus: EffectBonus) -> DiceRoll {
        DiceRoll { bonus: self.roll.bonus + bonus.amount, ..self.roll }
    }
}

impl Effect for Harm {
    fn apply(&self, landing: &Landing, world: &mut EffectWorld<'_, '_>) {
        let roll = self.roll_with(landing.bonus);
        // Arriving by what landed it, so a bolt from a rod is not told as
        // a blow struck by its user.
        let reach = landing.reach();
        for target in &landing.targets {
            let amount = roll.roll_at_least(&mut **world.rng, 0);
            world.damage.write(DamageEvent::arriving(*target, Hit::by(landing.user, self.kind, amount), reach));
        }
    }

    fn describe(&self, registries: &Registries, bonus: EffectBonus) -> String {
        format!("{} {}", self.roll_with(bonus), registries.damage_kinds.name(self.kind))
    }

    /// The average of what each roll comes to through the game's own
    /// [`DamageStages`](crate::combat::DamageStages), against the target's
    /// armor and resistances: damage, a heal where it absorbs the kind, or
    /// nothing where it is immune.
    fn predict(&self, on: &ActorView<Entity>, user: &ActorView<Entity>, ctx: &PredictCtx<'_>) -> Prospect {
        let fallback = crate::combat::DamageStages::default();
        let stages = ctx.world.get_resource::<crate::combat::DamageStages>().unwrap_or(&fallback);
        let stages: Vec<&dyn atglyph_rules::DamageStage<Entity>> = stages.0.iter().map(|s| s.as_ref() as &dyn atglyph_rules::DamageStage<Entity>).collect();
        let defender = atglyph_rules::damage::Defender::new(on.armor);
        let lands = |amount: i32| {
            let hit = Hit::by(user.id, self.kind, amount.max(0));
            atglyph_rules::resolve(&hit, &defender, &on.resists, &ctx.registries.damage_kinds, &stages)
        };
        match expected_hundredths(self.roll_with(ctx.bonus), lands) {
            n if n > 0 => Prospect::on(Impact::Damage(n)),
            n if n < 0 => Prospect::on(Impact::Heal(-n)),
            _ => Prospect::on(Impact::Nothing),
        }
    }
}

/// The most dice of the most sides a roll is weighed face by face for; a
/// larger one is weighed at its average alone.
const WEIGHED_FACES: u32 = 2048;

/// What `roll` comes to through `lands` on average, in hundredths: every
/// sum it can roll weighed by how many ways it rolls, so a floor or a
/// threshold in `lands` is weighed as it bites; or, for a roll of more
/// faces than [`WEIGHED_FACES`], `lands` of its average.
///
/// Integers throughout, so two runs weigh alike.
fn expected_hundredths(roll: atglyph_core::DiceRoll, lands: impl Fn(i32) -> i32) -> i32 {
    let faces = roll.num.saturating_mul(roll.sides);
    let ways_total = u128::from(roll.sides).checked_pow(roll.num);
    // Weighed only while every weight times the most a roll comes to stays
    // well inside an i128; past that, at its average.
    let (Some(total), true) = (ways_total.filter(|t| *t <= u128::from(u64::MAX)), faces <= WEIGHED_FACES && roll.sides > 0) else {
        let average = (i64::from(roll.num) * i64::from(roll.sides + 1) / 2 + i64::from(roll.bonus)) as i32;
        return lands(average).saturating_mul(100);
    };
    // Ways to roll each sum of the dice, from `num` up.
    let mut ways: Vec<u128> = vec![1];
    for _ in 0..roll.num {
        let mut next = vec![0u128; ways.len() + roll.sides as usize];
        for (sum, w) in ways.iter().enumerate() {
            for face in 1..=roll.sides as usize {
                next[sum + face] += w;
            }
        }
        ways = next;
    }
    let weighed: i128 = ways.iter().enumerate().filter(|(_, w)| **w > 0).map(|(sum, w)| *w as i128 * i128::from(lands(sum as i32 + roll.bonus))).sum();
    (weighed * 100 / total as i128).clamp(i128::from(i32::MIN), i128::from(i32::MAX)) as i32
}

impl FromArgs for Harm {
    const KIND: &'static str = "Harm";

    fn from_args(args: &RawValue, names: &Names<'_>) -> Result<Self, String> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Args {
            kind: String,
            roll: String,
        }
        let a: Args = read_args(args)?;
        Ok(Self { kind: names.damage_kind(&a.kind)?, roll: a.roll.parse().map_err(|e| format!("{e}"))? })
    }
}

/// Heal everyone under the footprint.
///
/// A [`Heal`], not a hit: no kind, so no armor, resistance or stage is
/// asked about it. What scales it is each target's own mending,
/// [`CombatRules::mending_stat`](crate::combat::CombatRules::mending_stat),
/// which is where a game says a thing cannot be patched up.
#[derive(Debug, Clone, Copy)]
pub struct Mend {
    /// How much, rolled per target, before any bonus.
    pub roll: DiceRoll,
}

impl Mend {
    /// The roll with `bonus`'s amount added.
    pub(crate) fn roll_with(&self, bonus: EffectBonus) -> DiceRoll {
        DiceRoll { bonus: self.roll.bonus + bonus.amount, ..self.roll }
    }
}

impl Effect for Mend {
    fn apply(&self, landing: &Landing, world: &mut EffectWorld<'_, '_>) {
        let roll = self.roll_with(landing.bonus);
        for target in &landing.targets {
            let amount = roll.roll_at_least(&mut **world.rng, 0);
            world.heal.write(Heal::new(*target, amount).by(landing.user));
        }
    }

    fn describe(&self, _: &Registries, bonus: EffectBonus) -> String {
        format!("mends {}", self.roll_with(bonus))
    }

    fn mends(&self) -> bool {
        true
    }

    /// Only with someone hurt to mend: a mend on the whole restores nothing
    /// and spends the turn.
    fn would_act(&self, landing: &Landing, world: &World) -> bool {
        landing.targets.iter().any(|t| world.get::<crate::combat::Health>(*t).is_some_and(|h| h.current < h.max))
    }

    /// What it would give back on average, no more than the target is
    /// missing: nothing to the unhurt, or to what has no health to mend.
    fn predict(&self, on: &ActorView<Entity>, _: &ActorView<Entity>, ctx: &PredictCtx<'_>) -> Prospect {
        let missing = on.health.map_or(0, |h| (h.max - h.current).max(0));
        match expected_hundredths(self.roll_with(ctx.bonus), |amount| amount.clamp(0, missing)) {
            0 => Prospect::on(Impact::Nothing),
            n => Prospect::on(Impact::Heal(n)),
        }
    }
}

impl FromArgs for Mend {
    const KIND: &'static str = "Mend";

    fn from_args(args: &RawValue, _names: &Names<'_>) -> Result<Self, String> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Args {
            roll: String,
        }
        // Said by name rather than left to "unknown field": every content
        // file written before mending left the damage table has one.
        let a: Args = read_args(args)
            .map_err(|e| if e.contains("kind") { format!("{e}; a mend has no kind, since healing is not damage: write `(roll: ..)`") } else { e })?;
        Ok(Self { roll: a.roll.parse().map_err(|e| format!("{e}"))? })
    }
}

/// Put a status on everyone under the footprint.
///
/// Named for what it does rather than for the message it writes, because
/// [`ApplyStatus`] is already the request and an effect is not a request.
#[derive(Debug, Clone, Copy)]
pub struct Inflict {
    /// Which status.
    pub status: StatusId,
    /// For how many whole turns, before any bonus: dice rolled for each
    /// target as it lands, or a fixed number, which draws nothing.
    pub turns: DiceRoll,
    /// Whether the status lasts only while the thing that landed it is
    /// worn. Read only when a trigger landed it, since only a thing can be
    /// worn: the [`ApplyStatus`] is then held by the thing, held for every
    /// target under the footprint alike, and an ability or an offer lands
    /// the status as if this were false.
    ///
    /// Meant for a trigger that only ever lands on its own wearer, a `use`
    /// on oneself: a held refresh reaching a bystander who already carries
    /// the same status unheld takes their instance over, and since the
    /// bystander does not wear the thing, the very next pass cures it, so
    /// writing this true on an area or a `hit` ends the status early on
    /// anyone it was not meant to hold for.
    pub while_worn: bool,
}

impl Inflict {
    /// The turns with `bonus`'s turns added to the dice.
    pub(crate) fn turns_with(&self, bonus: EffectBonus) -> DiceRoll {
        DiceRoll { bonus: self.turns.bonus.saturating_add(bonus.turns as i32), ..self.turns }
    }
}

impl Effect for Inflict {
    fn apply(&self, landing: &Landing, world: &mut EffectWorld<'_, '_>) {
        let held_by = match landing.source {
            super::Source::Trigger { on, .. } if self.while_worn => Some(on),
            _ => None,
        };
        let dice = self.turns_with(landing.bonus);
        for target in &landing.targets {
            // Dice that load can never come to less than a turn; one built
            // in code that does puts nothing on.
            let Ok(turns) = u32::try_from(dice.roll(&mut **world.rng)) else { continue };
            if turns == 0 {
                continue;
            }
            world.afflict.write(ApplyStatus { target: *target, status: self.status, turns, by: Some(landing.user), held_by });
        }
    }

    fn describe(&self, registries: &Registries, bonus: EffectBonus) -> String {
        let held = if self.while_worn { " while worn" } else { "" };
        format!("{} for {} turns{held}", registries.statuses.name(self.status), self.turns_with(bonus))
    }

    /// The status, a boon or a bane by its definition; nothing on one that
    /// holds it already or can never be given it.
    fn predict(&self, on: &ActorView<Entity>, _: &ActorView<Entity>, ctx: &PredictCtx<'_>) -> Prospect {
        if on.statuses.contains(&self.status) || on.immune_to.contains(&self.status) {
            return Prospect::on(Impact::Nothing);
        }
        Prospect::on(Impact::Status { id: self.status, boon: ctx.registries.statuses.get(self.status).boon })
    }
}

impl FromArgs for Inflict {
    const KIND: &'static str = "Inflict";

    fn from_args(args: &RawValue, names: &Names<'_>) -> Result<Self, String> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Args {
            status: String,
            turns: DiceRoll,
            #[serde(default)]
            while_worn: bool,
        }
        let a: Args = read_args(args).map_err(|e| format!("Inflict: {e}"))?;
        // The least the dice come to: a one on every die, and the bonus.
        if (a.turns.num as i64) + (a.turns.bonus as i64) < 1 {
            return Err(format!("Inflict: turns {} could come to less than one turn", a.turns));
        }
        Ok(Self { status: names.status(&a.status)?, turns: a.turns, while_worn: a.while_worn })
    }
}

/// Take a status off everyone under the footprint.
#[derive(Debug, Clone, Copy)]
pub struct Cleanse {
    /// Which status.
    pub status: StatusId,
}

impl Effect for Cleanse {
    fn describe(&self, registries: &Registries, _: EffectBonus) -> String {
        format!("cures {}", registries.statuses.name(self.status))
    }

    fn apply(&self, landing: &Landing, world: &mut EffectWorld<'_, '_>) {
        for target in &landing.targets {
            world.cure.write(RemoveStatus { target: *target, status: self.status });
        }
    }

    /// The status taken off, on one that holds it; nothing on one that
    /// does not.
    fn predict(&self, on: &ActorView<Entity>, _: &ActorView<Entity>, ctx: &PredictCtx<'_>) -> Prospect {
        match on.statuses.contains(&self.status) {
            true => Prospect::on(Impact::Cleanse { id: self.status, boon: ctx.registries.statuses.get(self.status).boon }),
            false => Prospect::on(Impact::Nothing),
        }
    }
}

impl FromArgs for Cleanse {
    const KIND: &'static str = "Cleanse";

    fn from_args(args: &RawValue, names: &Names<'_>) -> Result<Self, String> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Args {
            status: String,
        }
        let a: Args = read_args(args)?;
        Ok(Self { status: names.status(&a.status)? })
    }
}

/// Holds its bearer where it stands: a [`Shove`] or a [`Pull`] that lands on
/// it moves it nowhere and shows no slide.
///
/// A marker the game puts on and takes off, a rage or a stance that cannot
/// be moved, as it likes.
#[derive(Component, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Steadfast;

/// Push everyone under the footprint away from the user.
///
/// Here rather than in the turn loop because the move goes through
/// [`EffectWorld::slide`], which is what keeps a shove out of a wall and
/// the occupancy index straight.
#[derive(Debug, Clone, Copy)]
pub struct Shove {
    /// How many cells: dice rolled for each target, or a fixed number.
    pub cells: DiceRoll,
}

impl Effect for Shove {
    fn describe(&self, _: &Registries, _: EffectBonus) -> String {
        format!("shoves {} back", cells(self.cells))
    }

    fn apply(&self, landing: &Landing, world: &mut EffectWorld<'_, '_>) {
        for target in landing.targets.clone() {
            if world.is_steadfast(target) {
                continue;
            }
            let Some(at) = world.position(target) else { continue };
            let from = reference(landing, world, at);
            let away = Point::new(at.x + (at.x - from.x).signum(), at.y + (at.y - from.y).signum());
            let cells = self.cells.roll(&mut **world.rng);
            let landed = world.slide(target, at, away, cells);
            moved(world, landing.user, target, at, landed);
        }
    }

    /// Where it would carry `on`, away from its user, at the average of its
    /// cells; nothing on one that holds its ground or has nowhere to go.
    fn predict(&self, on: &ActorView<Entity>, user: &ActorView<Entity>, ctx: &PredictCtx<'_>) -> Prospect {
        let away = Point::new(on.pos.x + (on.pos.x - user.pos.x).signum(), on.pos.y + (on.pos.y - user.pos.y).signum());
        foresee_carry(on, away, self.cells, ctx)
    }
}

/// What carrying `on` up to `cells` toward `toward` would do, as a shove's
/// or a pull's slide would carry it over the world as it stands, at the
/// average of the cells, rounded half up, so nothing is rolled: `Moves` to
/// where it ends, or nothing for one that is [`Steadfast`] or would end
/// where it stands. Unknown in a world with no map to carry it over.
fn foresee_carry(on: &ActorView<Entity>, toward: Point, cells: DiceRoll, ctx: &PredictCtx<'_>) -> Prospect {
    if ctx.world.get::<Steadfast>(on.id).is_some() {
        return Prospect::on(Impact::Nothing);
    }
    let world = ctx.world;
    let (Some(map), Some(occupancy)) = (world.get_resource::<crate::world::WorldMap>(), world.get_resource::<crate::turn::Occupancy>()) else {
        return Prospect::UNKNOWN;
    };
    // In halves, so a mean of 3.5 is exact and rounds up once.
    let halves = i64::from(cells.num) * (i64::from(cells.sides) + 1) + 2 * i64::from(cells.bonus);
    let average = i32::try_from((halves + 1).div_euclid(2)).unwrap_or(i32::MAX);
    let to = atglyph_grid::slide::carry(on.pos, toward, average, |p| super::carried_onto(map, occupancy, p));
    if to == on.pos { Prospect::on(Impact::Nothing) } else { Prospect::on(Impact::Moves { to: Some(to) }) }
}

/// The cell a shove pushes away from and a pull draws towards for a target
/// at `at`: where the landing came from, or, for one standing on that very
/// cell, as whoever a creature's `hit` struck stands where the moment
/// lands, its user.
fn reference(landing: &Landing, world: &EffectWorld<'_, '_>, at: Point) -> Point {
    if landing.origin == at { world.position(landing.user).unwrap_or(landing.origin) } else { landing.origin }
}

/// Shows `who`, moved from `from` to `to` by `by`'s effect, sliding over
/// every cell between, when it moved at all.
fn moved(world: &mut EffectWorld<'_, '_>, by: Entity, who: Entity, from: Point, to: Point) {
    if from == to {
        return;
    }
    // A slide walks one straight way, so the cells it passed are the steps
    // from where it stood.
    let step = Point::new((to.x - from.x).signum(), (to.y - from.y).signum());
    let n = (to.x - from.x).abs().max((to.y - from.y).abs());
    let path = (0..=n).map(|k| Point::new(from.x + step.x * k, from.y + step.y * k)).collect();
    world.cues.write(crate::cue::Cued { actor: by, cue: crate::cue::Cue::Slide { who, path } });
}

/// Reads a shove's or a pull's cells, refusing dice that could move nobody.
fn read_cells(args: &RawValue, kind: &str) -> Result<DiceRoll, String> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Args {
        cells: DiceRoll,
    }
    let a: Args = read_args(args).map_err(|e| format!("{kind}: {e}"))?;
    if i64::from(a.cells.num) + i64::from(a.cells.bonus) < 1 {
        return Err(format!("{kind}: cells {} could move nobody", a.cells));
    }
    Ok(a.cells)
}

impl FromArgs for Shove {
    const KIND: &'static str = "Shove";

    fn from_args(args: &RawValue, _names: &Names<'_>) -> Result<Self, String> {
        Ok(Self { cells: read_cells(args, Self::KIND)? })
    }
}

/// Drag everyone under the footprint towards the user.
#[derive(Debug, Clone, Copy)]
pub struct Pull {
    /// How many cells: dice rolled for each target, or a fixed number.
    pub cells: DiceRoll,
}

impl Effect for Pull {
    fn describe(&self, _: &Registries, _: EffectBonus) -> String {
        format!("pulls {} closer", cells(self.cells))
    }

    fn apply(&self, landing: &Landing, world: &mut EffectWorld<'_, '_>) {
        for target in landing.targets.clone() {
            if world.is_steadfast(target) {
                continue;
            }
            let Some(at) = world.position(target) else { continue };
            let towards = reference(landing, world, at);
            let cells = self.cells.roll(&mut **world.rng);
            let landed = world.slide(target, at, towards, cells);
            moved(world, landing.user, target, at, landed);
        }
    }

    /// Where it would draw `on`, toward its user, at the average of its
    /// cells; nothing on one that holds its ground or has nowhere to go.
    fn predict(&self, on: &ActorView<Entity>, user: &ActorView<Entity>, ctx: &PredictCtx<'_>) -> Prospect {
        foresee_carry(on, user.pos, self.cells, ctx)
    }
}

impl FromArgs for Pull {
    const KIND: &'static str = "Pull";

    fn from_args(args: &RawValue, _names: &Names<'_>) -> Result<Self, String> {
        Ok(Self { cells: read_cells(args, Self::KIND)? })
    }
}

/// Move the user to where the ability landed: the cell the flight came to
/// rest at, or the aimed cell when it flew nowhere.
///
/// Refused rather than approximated when the cell will not take it: a
/// blink that lands you inside a wall is worse than a blink that fizzles,
/// and the turn is spent either way.
///
/// Written `(kind: "Teleport")` with no arguments. Public so a game can
/// register it alone with `add_effect::<Teleport>()`, without the rest of
/// [`add_engine_effects`](crate::app::EngineApp::add_engine_effects). A mind
/// foresees its user carried to the landing cell when that cell is free.
#[derive(Debug, Clone, Copy, Default)]
pub struct Teleport;

impl Effect for Teleport {
    fn describe(&self, _: &Registries, _: EffectBonus) -> String {
        "moves you there".to_string()
    }

    fn apply(&self, landing: &Landing, world: &mut EffectWorld<'_, '_>) {
        let Some(to) = landing.landed_at.or(Some(landing.aim)) else { return };
        world.place(landing.user, to);
    }

    /// Nothing to whoever it lands on: where it carries its user hangs on
    /// the aim, and is [`predict_at`](Effect::predict_at)'s.
    fn predict(&self, _: &ActorView<Entity>, _: &ActorView<Entity>, _: &PredictCtx<'_>) -> Prospect {
        Prospect::NOTHING
    }

    /// Its user carried to where the flight came to rest, by the rule
    /// [`apply`](Effect::apply) places it by, and nowhere when that cell
    /// would not take it or is where it stands.
    fn predict_at(&self, user: &ActorView<Entity>, shape: &atglyph_grid::Footprint, ctx: &PredictCtx<'_>) -> Prospect {
        let (Some(map), Some(occupancy)) = (ctx.world.get_resource::<crate::world::WorldMap>(), ctx.world.get_resource::<crate::turn::Occupancy>()) else {
            return Prospect::UNKNOWN;
        };
        match shape.landing.filter(|to| *to != user.pos && map.is_walkable(*to) && !occupancy.is_occupied(*to)) {
            Some(to) => Prospect { on_target: Impact::Nothing, on_user: Impact::Moves { to: Some(to) } },
            None => Prospect::NOTHING,
        }
    }
}

impl FromArgs for Teleport {
    const KIND: &'static str = "Teleport";

    fn from_args(_args: &RawValue, _names: &Names<'_>) -> Result<Self, String> {
        Ok(Self)
    }
}

/// Set fire to every cell under the footprint, for at least `turns`.
///
/// A cell with nothing to burn burns that long and goes out, which is a
/// fireball scorching bare stone; one with something to burn catches and
/// burns as that does. Registered by [`FirePlugin`](crate::fire::FirePlugin),
/// which is what answers it.
#[derive(Debug, Clone, Copy)]
pub struct Ignite {
    /// For at least how many turns.
    pub turns: u8,
}

impl Effect for Ignite {
    fn apply(&self, landing: &Landing, world: &mut EffectWorld<'_, '_>) {
        for cell in &landing.cells {
            world.commands.write_message(crate::fire::Kindle { at: *cell, turns: self.turns });
        }
    }

    fn describe(&self, _: &Registries, _: EffectBonus) -> String {
        format!("sets the ground alight for {} turns", self.turns)
    }
}

impl FromArgs for Ignite {
    const KIND: &'static str = "Ignite";

    fn from_args(args: &RawValue, _names: &Names<'_>) -> Result<Self, String> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Args {
            turns: u8,
        }
        let a: Args = read_args(args)?;
        Ok(Self { turns: a.turns })
    }
}

/// Give off `amount` of a gas on every cell under the footprint.
///
/// A full cell is 255, and what a cell has no room for spills to the nearest
/// cells, so a footprint of one cell and an amount of thousands is a cloud
/// that fills a room: a grenade's burst of smoke.
///
/// Registered by [`GasPlugin`](crate::gas::GasPlugin), which is what answers
/// it.
#[derive(Debug, Clone, Copy)]
pub struct Emit {
    /// Which gas.
    pub gas: GasId,
    /// How much on each cell, a full cell being 255.
    pub amount: u16,
}

impl Effect for Emit {
    fn apply(&self, landing: &Landing, world: &mut EffectWorld<'_, '_>) {
        for cell in &landing.cells {
            world.commands.write_message(crate::gas::Release { gas: self.gas, at: *cell, amount: self.amount });
        }
    }

    fn describe(&self, registries: &Registries, _: EffectBonus) -> String {
        format!("gives off {}", registries.gases.name(self.gas))
    }
}

/// `n` cells, as a phrase.
fn cells(n: DiceRoll) -> String {
    if n == DiceRoll::flat(1) { "a cell".to_string() } else { format!("{n} cells") }
}

impl FromArgs for Emit {
    const KIND: &'static str = "Emit";

    fn from_args(args: &RawValue, names: &Names<'_>) -> Result<Self, String> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Args {
            gas: String,
            amount: u16,
        }
        let a: Args = read_args(args)?;
        Ok(Self { gas: names.gas(&a.gas)?, amount: a.amount })
    }
}

/// Make a noise where it landed, as its user making it: a grenade going
/// off, a trap's alarm, a dropped thing clattering.
///
/// One noise, at the cell a projectile stopped in or else the cell aimed
/// at, however many cells the footprint covers, because a burst is one
/// sound and not one per cell. Heard as any other
/// [`MakeNoise`](crate::noise::MakeNoise) is: its user does not hear it,
/// and a listener goes to see.
///
/// Registered by [`NoisePlugin`](crate::noise::NoisePlugin), which is what
/// answers it, so content naming it builds exactly when the game has
/// hearing. Written `(kind: "Noise", args: (sound: "name", loudness: N))`,
/// the sound one the engine or the game declared; the names it is built
/// against carry them through [`SoundNames`](crate::noise::SoundNames).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Noise {
    /// What it sounds like.
    pub sound: crate::noise::SoundId,
    /// How far it carries over open ground, in whole steps; at least one,
    /// since a content file asking for less is refused at load.
    pub loudness: i32,
}

impl Effect for Noise {
    fn apply(&self, landing: &Landing, world: &mut EffectWorld<'_, '_>) {
        let at = landing.landed_at.unwrap_or(landing.aim);
        world.commands.write_message(crate::noise::MakeNoise { at, loudness: self.loudness, sound: self.sound, maker: Some(landing.user) });
    }

    // `describe` is left to say nothing: a noise is not something a thing
    // does to anyone, and a bag line reading "makes a noise" under every
    // grenade would crowd out what it does.
}

impl FromArgs for Noise {
    const KIND: &'static str = "Noise";

    fn from_args(args: &RawValue, names: &Names<'_>) -> Result<Self, String> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Args {
            sound: String,
            loudness: i32,
        }
        use crate::noise::{Sound, Sounds};
        let a: Args = read_args(args)?;
        // Refused rather than loaded, as a pulse's `every` of 0 is: a noise
        // that carries no step is heard by nobody, and a grenade written
        // that way would land in a silence nothing explains.
        if a.loudness < 1 {
            return Err(format!("a noise's `loudness` of {} carries no step; it is at least 1", a.loudness));
        }
        // The engine's first sound is in every `Sounds`, so names that
        // cannot find it were built without any, which is the loader's
        // mistake rather than the file's, and the message says where to fix it.
        let sound = names.id::<Sound>(&a.sound).map_err(|e| match names.id::<Sound>(Sounds::BUILT_IN[0]) {
            Ok(_) => e,
            Err(_) => format!("{e}; the names effects are built against carry the sounds through `SoundNames::sounds`"),
        })?;
        Ok(Self { sound, loudness: a.loudness })
    }
}

/// The body of [`EngineApp::add_engine_effects`](crate::app::EngineApp::add_engine_effects).
pub(crate) fn add_engine_effects(app: &mut App) -> &mut App {
    app.add_effect::<Harm>()
        .add_effect::<Mend>()
        .add_effect::<Inflict>()
        .add_effect::<Cleanse>()
        .add_effect::<Shove>()
        .add_effect::<Pull>()
        .add_effect::<Teleport>()
}

#[cfg(test)]
mod tests {
    use super::*;

    use atglyph_rules::ai::{ActorView, Impact, Prospect, Vitals};

    /// A world holding registries of `fire`, which armor does not stop,
    /// and `blow`, which it does, and of `slowed`, a bane, and `hasted`, a
    /// boon; with the engine's own damage stages, armor and then resistance.
    fn predicting() -> World {
        let mut world = World::new();
        let mut blow = atglyph_rules::DamageKind::new("blow");
        blow.armored = true;
        let mut fire = atglyph_rules::DamageKind::new("fire");
        fire.armored = false;
        let statuses = vec![atglyph_rules::StatusDef::new("slowed"), atglyph_rules::StatusDef::new("hasted").boon()];
        world.insert_resource(Registries {
            damage_kinds: atglyph_rules::Registry::from_defs(vec![fire, blow]).unwrap(),
            statuses: atglyph_rules::Registry::from_defs(statuses).unwrap(),
            ..Default::default()
        });
        let stages: Vec<Box<dyn atglyph_rules::DamageStage<Entity> + Send + Sync>> =
            vec![Box::new(atglyph_rules::damage::SubtractArmor), Box::new(atglyph_rules::damage::ApplyResistance)];
        world.insert_resource(crate::combat::DamageStages(stages));
        world
    }

    fn predict(effect: &dyn Effect, world: &World, on: &ActorView<Entity>) -> Prospect {
        let user = ActorView::at(Entity::from_bits(1), Point::ZERO);
        effect.predict(on, &user, &super::super::PredictCtx::new(world, EffectBonus::default()))
    }

    fn someone(hp: i32) -> ActorView<Entity> {
        ActorView::of(Entity::from_bits(2), Point::new(3, 0), Some(Vitals { current: hp, max: 20 }), None)
    }

    /// Open ground with the user standing at its middle and someone `gap`
    /// cells east of it, both indexed as standing there, and walls at
    /// `walls` off the middle. The user, the other, and the world.
    fn shoving(gap: i32, walls: &[Point]) -> (ActorView<Entity>, ActorView<Entity>, App) {
        let mut app = crate::testing::headless_app();
        let mid = crate::testing::ground(&mut app);
        crate::testing::wall_off(&mut app, &walls.iter().map(|w| mid + *w).collect::<Vec<_>>());
        app.insert_resource(Registries::default());
        let (user, target) = (app.world_mut().spawn_empty().id(), app.world_mut().spawn_empty().id());
        let mut occupancy = app.world_mut().resource_mut::<crate::turn::Occupancy>();
        occupancy.insert(mid, user);
        occupancy.insert(mid + Point::new(gap, 0), target);
        (ActorView::at(user, mid), ActorView::at(target, mid + Point::new(gap, 0)), app)
    }

    fn predict_by(effect: &dyn Effect, user: &ActorView<Entity>, on: &ActorView<Entity>, world: &World) -> Prospect {
        effect.predict(on, user, &super::super::PredictCtx::new(world, EffectBonus::default()))
    }

    #[test]
    fn a_shove_predicts_where_its_target_ends() {
        let (user, on, app) = shoving(1, &[]);
        let shove = Shove { cells: DiceRoll::flat(2) };
        assert_eq!(predict_by(&shove, &user, &on, app.world()), Prospect::on(Impact::Moves { to: Some(on.pos + Point::new(2, 0)) }));
        let rolled = Shove { cells: DiceRoll::new(1, 6) };
        assert_eq!(
            predict_by(&rolled, &user, &on, app.world()),
            Prospect::on(Impact::Moves { to: Some(on.pos + Point::new(4, 0)) }),
            "at 1d6's average, rounded half up"
        );
        let (user, far, app) = shoving(3, &[]);
        let pull = Pull { cells: DiceRoll::flat(5) };
        assert_eq!(
            predict_by(&pull, &user, &far, app.world()),
            Prospect::on(Impact::Moves { to: Some(user.pos + Point::new(1, 0)) }),
            "a pull stops beside its user"
        );
    }

    #[test]
    fn a_shove_into_a_wall_predicts_the_cell_before_it() {
        let (user, on, app) = shoving(1, &[Point::new(3, 0)]);
        let shove = Shove { cells: DiceRoll::flat(5) };
        assert_eq!(predict_by(&shove, &user, &on, app.world()), Prospect::on(Impact::Moves { to: Some(on.pos + Point::new(1, 0)) }));
        let (user, on, app) = shoving(1, &[Point::new(2, 0)]);
        assert_eq!(predict_by(&shove, &user, &on, app.world()), Prospect::on(Impact::Nothing), "pinned against it, it goes nowhere");
    }

    /// A teleport foresees its user carried to where its flight came to
    /// rest, and nowhere when that cell would not take it: someone stands
    /// there, it is where the user already stands, or the flight went
    /// nowhere. Whoever it lands on it does nothing to.
    #[test]
    fn the_engines_teleport_predicts_its_user_lands_where_it_stopped() {
        let (user, other, app) = shoving(3, &[]);
        let at = |landing: Option<Point>| {
            let shape = atglyph_grid::Footprint { landing, ..Default::default() };
            Teleport.predict_at(&user, &shape, &super::super::PredictCtx::new(app.world(), EffectBonus::default()))
        };
        let there = user.pos + Point::new(0, 2);
        assert_eq!(at(Some(there)), Prospect { on_target: Impact::Nothing, on_user: Impact::Moves { to: Some(there) } });
        assert_eq!(at(Some(other.pos)), Prospect::NOTHING, "someone stands there");
        assert_eq!(at(Some(user.pos)), Prospect::NOTHING, "where it stands");
        assert_eq!(at(None), Prospect::NOTHING, "a flight that went nowhere");
        assert_eq!(predict_by(&Teleport, &user, &other, app.world()), Prospect::NOTHING, "nothing to whoever it lands on");
    }

    /// A game that wants a blink and nothing else registers `Teleport` by
    /// itself: its ability builds, and one naming the engine's `Shove`,
    /// which the game did not ask for, is refused.
    #[test]
    fn a_game_registers_teleport_alone() {
        use crate::app::EngineApp;
        let mut app = App::new();
        app.add_plugins(crate::effects::EffectsPlugin).add_effect::<crate::Teleport>();
        let kinds = app.world().resource::<crate::effects::EffectKinds>();
        let specs = |kind: &str| {
            let args = atglyph_rules::ability::parse_args("()").unwrap();
            vec![atglyph_rules::EffectSpec { kind: kind.to_string(), chance: 100, args }]
        };
        let names = Names::new();
        assert!(crate::effects::Effects::build(&specs("Teleport"), kinds, &names).is_ok());
        let refused = crate::effects::Effects::build(&specs("Shove"), kinds, &names).err().expect("Shove was not registered");
        assert!(refused[0].contains("Shove"), "{refused:?}");
    }

    #[test]
    fn a_steadfast_target_is_predicted_not_to_move() {
        let (user, on, mut app) = shoving(1, &[]);
        app.world_mut().entity_mut(on.id).insert(Steadfast);
        for effect in [&Shove { cells: DiceRoll::flat(2) } as &dyn Effect, &Pull { cells: DiceRoll::flat(2) }] {
            let foreseen = predict_by(effect, &user, &on, app.world());
            assert_eq!(foreseen, Prospect::on(Impact::Nothing));
        }
    }

    /// A harm predicts its average through the game's own stages, roll by
    /// roll as the stages would take each: about half on one that resists
    /// half, a heal on one that absorbs, nothing on one immune, and armor
    /// taking its share of every roll, never below nothing, on a kind armor
    /// stops.
    #[test]
    fn harm_predicts_through_resistance_and_absorbing_is_a_heal() {
        let world = predicting();
        let (fire, blow) = (DamageKindId::from_raw(0), DamageKindId::from_raw(1));
        let fireball = Harm { kind: fire, roll: DiceRoll::new(2, 6) };
        let resisting = |pct: i32| {
            let mut on = someone(20);
            on.resists.set(fire, pct);
            on
        };
        assert_eq!(predict(&fireball, &world, &someone(20)), Prospect::on(Impact::Damage(700)), "seven on average");
        // Each roll keeps the half the stage leaves it, rounded up.
        assert_eq!(predict(&fireball, &world, &resisting(50)), Prospect::on(Impact::Damage(375)));
        assert_eq!(predict(&fireball, &world, &resisting(150)), Prospect::on(Impact::Heal(325)), "absorbing half again: a heal");
        assert_eq!(predict(&fireball, &world, &resisting(100)), Prospect::on(Impact::Nothing), "immune");
        let mut armored = someone(20);
        armored.armor = 2;
        assert_eq!(predict(&fireball, &world, &armored), Prospect::on(Impact::Damage(700)), "armor does not stop fire");
        // 1d4 against two armor: 0, 0, 1 and 2, three quarters on average.
        assert_eq!(predict(&Harm { kind: blow, roll: DiceRoll::new(1, 4) }, &world, &armored), Prospect::on(Impact::Damage(75)));
    }

    /// A roll with more ways to fall than can be weighed, 24d32, is
    /// predicted at its average rather than overflowing.
    #[test]
    fn a_roll_too_big_to_weigh_is_predicted_at_its_average() {
        let world = predicting();
        let huge = Harm { kind: DamageKindId::from_raw(0), roll: DiceRoll::new(24, 32) };
        assert_eq!(predict(&huge, &world, &someone(1000)), Prospect::on(Impact::Damage(39600)), "24 times 16.5");
    }

    /// A mend predicts what it would give back, no more than is missing,
    /// and nothing to the unhurt or to what has no health.
    #[test]
    fn mend_predicts_what_it_gives_back_and_nothing_at_full_health() {
        let world = predicting();
        let mend = Mend { roll: DiceRoll::new(2, 6) };
        assert_eq!(predict(&mend, &world, &someone(20)), Prospect::on(Impact::Nothing));
        // Three missing: all three but on the one roll in thirty-six of two.
        assert_eq!(predict(&mend, &world, &someone(17)), Prospect::on(Impact::Heal(297)), "no more than the three missing");
        assert_eq!(predict(&mend, &world, &someone(5)), Prospect::on(Impact::Heal(700)));
        assert_eq!(predict(&mend, &world, &ActorView::at(Entity::from_bits(2), Point::ZERO)), Prospect::on(Impact::Nothing));
    }

    /// A status predicts itself, a boon or a bane by its definition, and
    /// nothing on one that holds it already or can never be given it; a
    /// cleanse predicts itself only on a holder.
    #[test]
    fn inflict_on_a_holder_or_an_immune_target_predicts_nothing() {
        let world = predicting();
        let (slowed, hasted) = (StatusId::from_raw(0), StatusId::from_raw(1));
        let slow = Inflict { status: slowed, turns: DiceRoll::flat(3), while_worn: false };
        let haste = Inflict { status: hasted, ..slow };
        assert_eq!(predict(&slow, &world, &someone(20)), Prospect::on(Impact::Status { id: slowed, boon: false }));
        assert_eq!(predict(&haste, &world, &someone(20)), Prospect::on(Impact::Status { id: hasted, boon: true }));
        let holder = ActorView { statuses: vec![slowed], ..someone(20) };
        let immune = ActorView { immune_to: vec![slowed], ..someone(20) };
        assert_eq!(predict(&slow, &world, &holder), Prospect::on(Impact::Nothing), "already slowed");
        assert_eq!(predict(&slow, &world, &immune), Prospect::on(Impact::Nothing), "never to be slowed");
        let cure = Cleanse { status: slowed };
        assert_eq!(predict(&cure, &world, &holder), Prospect::on(Impact::Cleanse { id: slowed, boon: false }));
        assert_eq!(predict(&cure, &world, &someone(20)), Prospect::on(Impact::Nothing), "nothing to take off");
        assert_eq!(predict(&Ignite { turns: 3 }, &world, &someone(20)), Prospect::UNKNOWN, "and what says nothing of itself is unknown");
    }

    /// A bonus adds its amount to a harm and a mend roll and its turns to
    /// an inflicted status, and a default bonus, what a plain carrier
    /// reads, adds nothing at all.
    #[test]
    fn a_bonus_adds_its_amount_to_harm_and_mend_and_its_turns_to_a_status_and_a_default_adds_nothing() {
        let kind = DamageKindId::from_raw(0);
        let bonus = EffectBonus { turns: 2, amount: 3 };
        let mend = Mend { roll: DiceRoll::flat(1) };
        assert_eq!((mend.roll_with(EffectBonus::default()), mend.roll_with(bonus)), (DiceRoll::flat(1), DiceRoll::flat(4)));
        let harm = Harm { kind, roll: DiceRoll::new(2, 6) };
        assert_eq!(harm.roll_with(bonus), DiceRoll { num: 2, sides: 6, bonus: 3 });
        let hiding = Inflict { status: StatusId::from_raw(0), turns: DiceRoll::flat(5), while_worn: false };
        assert_eq!((hiding.turns_with(EffectBonus::default()), hiding.turns_with(bonus)), (DiceRoll::flat(5), DiceRoll::flat(7)));
        let rolled = Inflict { turns: DiceRoll::new(1, 3), ..hiding };
        assert_eq!(rolled.turns_with(bonus), DiceRoll { num: 1, sides: 3, bonus: 2 }, "dice turns take the bonus as their own");
    }

    /// A `per_level` left in a `Harm`, a `Mend` or an `Inflict`'s
    /// arguments, which the engine no longer reads, is refused at load,
    /// naming the field, rather than silently ignored.
    #[test]
    fn per_level_in_harm_mend_or_inflict_args_is_refused_naming_it() {
        let kinds = atglyph_rules::Registry::from_defs(vec![atglyph_rules::DamageKind::new("kinetic")]).unwrap();
        let statuses = atglyph_rules::Registry::from_defs(vec![atglyph_rules::StatusDef::new("hidden")]).unwrap();
        let names = Names::new().damage_kinds(&kinds).statuses(&statuses);
        let args = |text: &str| atglyph_rules::ability::parse_args(text).unwrap();
        let harm = Harm::from_args(&args(r#"(kind: "kinetic", roll: "4", per_level: 1)"#), &names).expect_err("per_level is gone from Harm");
        assert!(harm.contains("per_level"), "{harm}");
        let mend = Mend::from_args(&args(r#"(roll: "4", per_level: 1)"#), &names).expect_err("per_level is gone from Mend");
        assert!(mend.contains("per_level"), "{mend}");
        let inflict = Inflict::from_args(&args(r#"(status: "hidden", turns: 5, per_level: 1)"#), &names).expect_err("per_level is gone from Inflict");
        assert!(inflict.contains("per_level"), "{inflict}");
    }

    /// A mend is written with a roll and nothing else, and one still
    /// written with the kind healing used to be dealt as is refused with
    /// the reason, since every content file older than this has one.
    #[test]
    fn a_mend_has_no_kind_and_one_written_with_a_kind_is_told_why() {
        let names = Names::new();
        let args = |text: &str| atglyph_rules::ability::parse_args(text).unwrap();
        let mend = Mend::from_args(&args(r#"(roll: "2d4")"#), &names).expect("a roll is all it takes");
        assert_eq!(mend.roll, DiceRoll::new(2, 4));
        assert_eq!(mend.describe(&Registries::default(), EffectBonus { turns: 0, amount: 1 }), "mends 2d4+1");
        let old = Mend::from_args(&args(r#"(kind: "care", roll: "2d4")"#), &names).expect_err("a kind is refused");
        assert!(old.contains("kind") && old.contains("healing is not damage"), "{old}");
    }

    /// A typo'd argument on another engine effect is refused the same way,
    /// naming it, rather than parsed away as a field nobody asked for.
    #[test]
    fn a_typod_argument_on_another_engine_effect_is_refused_naming_it() {
        let names = Names::new();
        let args = atglyph_rules::ability::parse_args(r#"(cells: 2, cellz: 1)"#).unwrap();
        let err = Shove::from_args(&args, &names).expect_err("an unknown field is a typo");
        assert!(err.contains("cellz"), "{err}");
    }

    /// A status's turns are dice or a number, `turns: "1d3+2"` or `turns:
    /// 2`; a range is no longer either and is refused naming the effect, as
    /// are dice that could come to less than a turn; and the dice are said
    /// as written where the effect is described, a bonus added to them.
    #[test]
    fn turns_are_dice_or_a_number() {
        let statuses = atglyph_rules::Registry::from_defs(vec![atglyph_rules::StatusDef::new("paralysed")]).unwrap();
        let names = Names::new().statuses(&statuses);
        let args = |text: &str| atglyph_rules::ability::parse_args(text).unwrap();
        let one = Inflict::from_args(&args(r#"(status: "paralysed", turns: 2)"#), &names).unwrap();
        assert_eq!(one.turns, DiceRoll::flat(2));
        let dice = Inflict::from_args(&args(r#"(status: "paralysed", turns: "1d3+2")"#), &names).unwrap();
        assert_eq!(dice.turns, DiceRoll { num: 1, sides: 3, bonus: 2 });
        let range = Inflict::from_args(&args(r#"(status: "paralysed", turns: (1, 2))"#), &names).expect_err("a range is no roll");
        assert!(range.contains("Inflict"), "{range}");
        let short = Inflict::from_args(&args(r#"(status: "paralysed", turns: "1d2-2")"#), &names).expect_err("it could come to no turns");
        assert!(short.contains("Inflict") && short.contains("1d2-2"), "{short}");
        let registries = Registries { statuses, ..Default::default() };
        assert_eq!(one.describe(&registries, EffectBonus::default()), "paralysed for 2 turns");
        assert_eq!(dice.describe(&registries, EffectBonus::default()), "paralysed for 1d3+2 turns");
        assert_eq!(dice.describe(&registries, EffectBonus { turns: 1, amount: 0 }), "paralysed for 1d3+3 turns", "a bonus adds to the dice");
    }

    /// A shove's and a pull's cells are dice or a number, said as written;
    /// dice that could move nobody are refused naming the effect.
    #[test]
    fn shove_and_pull_cells_are_dice_or_a_number() {
        let names = Names::new();
        let args = |text: &str| atglyph_rules::ability::parse_args(text).unwrap();
        let registries = Registries::default();
        let shove = Shove::from_args(&args(r#"(cells: "1d3")"#), &names).unwrap();
        assert_eq!(shove.cells, DiceRoll::new(1, 3));
        assert_eq!(shove.describe(&registries, EffectBonus::default()), "shoves 1d3 cells back");
        let one = Shove::from_args(&args("(cells: 1)"), &names).unwrap();
        assert_eq!(one.describe(&registries, EffectBonus::default()), "shoves a cell back");
        let pull = Pull::from_args(&args(r#"(cells: "1d2+1")"#), &names).unwrap();
        assert_eq!(pull.describe(&registries, EffectBonus::default()), "pulls 1d2+1 cells closer");
        let none = Shove::from_args(&args(r#"(cells: "1d2-2")"#), &names).expect_err("it could move nobody");
        assert!(none.contains("Shove") && none.contains("1d2-2"), "{none}");
        assert!(Pull::from_args(&args("(cells: 0)"), &names).unwrap_err().contains("Pull"));
    }

    /// Dice turns roll within their span, and both ends turn up.
    #[test]
    fn dice_turns_roll_within_their_span_and_both_ends_turn_up() {
        use rand::SeedableRng;
        let mut rng = rand::rngs::StdRng::seed_from_u64(3);
        let rolled: Vec<i32> = (0..200).map(|_| DiceRoll { num: 1, sides: 3, bonus: 2 }.roll(&mut rng)).collect();
        assert!(rolled.iter().all(|t| (3..=5).contains(t)), "{rolled:?}");
        assert!(rolled.contains(&3) && rolled.contains(&5), "both ends");
    }

    /// `while_worn` is read when written and false when not, and a held
    /// status says so where it is described, which is the line the bag
    /// shows under the thing; the bonus reaches the turns it names there
    /// too.
    #[test]
    fn while_worn_is_read_when_written_and_said_where_the_effect_is_described() {
        let statuses = atglyph_rules::Registry::from_defs(vec![atglyph_rules::StatusDef::new("hidden")]).unwrap();
        let names = Names::new().statuses(&statuses);
        let args = |text: &str| atglyph_rules::ability::parse_args(text).unwrap();
        let plain = Inflict::from_args(&args(r#"(status: "hidden", turns: 5)"#), &names).unwrap();
        assert!(!plain.while_worn);
        let held = Inflict::from_args(&args(r#"(status: "hidden", turns: 10, while_worn: true)"#), &names).unwrap();
        assert!(held.while_worn);
        let registries = Registries { statuses, ..Default::default() };
        assert_eq!(plain.describe(&registries, EffectBonus::default()), "hidden for 5 turns");
        assert_eq!(held.describe(&registries, EffectBonus { turns: 4, amount: 0 }), "hidden for 14 turns while worn");
    }
}
