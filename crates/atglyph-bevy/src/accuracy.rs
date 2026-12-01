//! Whether an attack lands, as the world answers it.
//!
//! [`HitRules`] holds the game's [`HitModel`], [`Certain`] unless the game
//! inserts another, and [`Marksmanship`] is the one place the facts a model
//! reads are gathered: where the two stand, the weapon's reach as an
//! [`Attempt`] names it, the light at the target, and the stats
//! [`CombatRules`] names. The attack resolver, the throw resolver, the
//! targeting cursor and the inspect panel all ask it, so the chance a panel
//! prints is the chance the roll uses.
//!
//! A miss is written as [`Missed`], at the moment the attack would have
//! landed, for a narrator to say.

use atglyph_core::{Point, geometry};
use atglyph_rules::StatId;
use atglyph_rules::accuracy::{Certain, Delivery, HitModel, Odds, Shot};
use atglyph_rules::arms::Scale;
use bevy::prelude::*;

use crate::combat::{CombatRules, DamageRoute, Loadout, RangedAttack};
use crate::components::Position;
use crate::lighting::{Lighting, band_at};
use crate::registries::Registries;
use crate::status::StatBlock;
use crate::stealth::Watchers;
use crate::throwing::ThrowAs;

/// The game's hit model. [`Certain`] by default, which rolls nothing and
/// draws nothing, so a game that never chose accuracy plays and replays
/// exactly as it did.
#[derive(Resource)]
pub struct HitRules(pub Box<dyn HitModel>);

impl Default for HitRules {
    fn default() -> Self {
        Self(Box::new(Certain))
    }
}

/// An attack that was rolled and missed.
///
/// Written where a hit would have landed: at once for a blow or an unseen
/// shot, when the flight is seen for a watched one, when the item comes
/// down for a throw. The weapon still fired, so
/// [`Struck`](crate::combat::Struck) and its `fire` moment were written;
/// nothing else was.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Missed {
    /// Who attacked.
    pub attacker: Entity,
    /// Who it was at.
    pub target: Entity,
    /// The worn or thrown item it was made with, if any.
    pub with: Option<Entity>,
    /// How it travelled.
    pub reach: DamageRoute,
}

/// What an attack is made with, which decides how it travels and how far.
#[derive(Debug, Clone, Copy)]
pub enum Attempt<'a> {
    /// A blow, with whatever the attacker strikes with.
    Blow,
    /// A shot with this weapon.
    Shot(&'a RangedAttack),
    /// A throw, as it flies from the attacker.
    Throw(&'a ThrowAs),
}

/// What a panel takes off the chance it shows an attack at: by the kind
/// of attack, `blow` off a blow's accuracy, `shot` off a shot's and a
/// launched throw's, for a game whose worn things are not yet known and
/// lend less than they seem, and the levels its viewer does not know of the
/// thing a blow is struck with and of the gun or the launcher a shot is
/// made with, taken off the level its accuracy is scaled by; and on the
/// other side `evasion`, what the target has that its viewer does not know
/// of; see [`Marksmanship::at_distance`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AimShift {
    /// Taken off a blow's accuracy.
    pub blow: i32,
    /// Taken off a shot's and a launched throw's.
    pub shot: i32,
    /// Levels of the thing a blow is struck with that are not known.
    pub blow_levels: i32,
    /// Levels of the gun or the launcher a shot is made with that are not
    /// known.
    pub shot_levels: i32,
    /// The target's evasion its viewer does not know of, taken off among
    /// its adds; see [`Marksmanship::odds`].
    pub evasion: i32,
}

/// The facts a hit model reads, and the one call that asks it.
///
/// Holds no [`Loadout`], which reads `Equipped`, so it can sit beside a
/// system that changes what is worn, as the throw resolver does; a caller
/// that already has one passes it to [`Marksmanship::at_distance`].
#[derive(bevy::ecs::system::SystemParam)]
pub struct Marksmanship<'w, 's> {
    rules: Res<'w, HitRules>,
    lighting: Option<Res<'w, Lighting>>,
    combat: Option<Res<'w, CombatRules>>,
    registries: Option<Res<'w, Registries>>,
    positions: Query<'w, 's, &'static Position>,
    stats: Query<'w, 's, &'static StatBlock>,
    watchers: Watchers<'w, 's>,
}

impl Marksmanship<'_, '_> {
    /// The odds of `attacker` landing `attempt` on `target` where the two
    /// stand now, or `None` when the model does not roll it or either is
    /// nowhere. A throw that is not [`aimed`](ThrowAs::aimed) is never
    /// rolled, since nothing it does depends on striking.
    ///
    /// `shift` is added to the attacker's accuracy, and is `0` for the
    /// attack as it truly is, which is what every resolver asks. A panel
    /// asks with another to show the chance as the player understands it,
    /// as a game whose worn things are not yet known has its look and
    /// targeting panels count them at what they seem to lend. Added only
    /// when the game names an accuracy stat: with none there is no accuracy
    /// to move, and a model told "no accuracy" is not told a number.
    ///
    /// `scale` is what the attack is scaled by for the level of the thing it
    /// is made with, [`Loadout::attack_scale`], and multiplies the accuracy
    /// as it multiplies the attack's roll: the stat, the shift and what the
    /// thing lends, all together. [`Scale::WHOLE`] for an attack made with
    /// nothing that compounds.
    ///
    /// `unseen` is the target's evasion its viewer does not know of, `0`
    /// for the target as it truly is, which is what every resolver asks. It
    /// comes off among the stat's adds ([`Stats::value_adding`](atglyph_rules::Stats::value_adding)),
    /// so a status holding the stat at a cap, a game's helpless among them,
    /// holds it still, and before the rule that an unaware target cannot
    /// dodge, which reads what is left as it would read the stat.
    pub fn odds(&self, attacker: Entity, target: Entity, attempt: Attempt, shift: i32, scale: Scale, unseen: i32) -> Option<Odds> {
        let (from, to) = (self.positions.get(attacker).ok()?.0, self.positions.get(target).ok()?.0);
        // A throw carries what its thing, or its launcher, adds; a blow's and
        // a shot's thing is the caller's, which adds it to `shift`.
        let own = match attempt {
            Attempt::Throw(thrown) => thrown.accuracy,
            Attempt::Blow | Attempt::Shot(_) => 0,
        };
        let (delivery, effective, range) = match attempt {
            Attempt::Blow => (Delivery::Melee, 0, 1),
            Attempt::Shot(gun) => (Delivery::Shot, gun.effective_range(), gun.range),
            Attempt::Throw(thrown) => {
                if !thrown.aimed {
                    return None;
                }
                (Delivery::Thrown, thrown.effective, thrown.range)
            }
        };
        let shot = Shot {
            delivery,
            distance: geometry::chebyshev(from, to),
            effective,
            range,
            light: band_at(self.lighting.as_deref(), to),
            accuracy: self.stat(attacker, |r| r.accuracy_for(delivery)).map(|a| scale.of(a + shift + own)),
            // A target that has not noticed its attacker cannot dodge it,
            // when the game says so: its evasion does it no good, and what
            // has taken its evasion below nothing still counts against it.
            evasion: self.stat_adding(target, |r| r.evasion, -unseen).filter(|evasion| *evasion < 0 || !self.unaware_cannot_dodge(attacker, target)),
        };
        self.rules.0.odds(&shot)
    }

    /// The odds of what `attacker` would attack `target` with from where it
    /// stands: a blow when adjacent, a shot while its shot reaches, and
    /// nothing further, which is the rule `resolve_attacks` picks by and
    /// `forecast::Arms::at` states. Its shot is its gun's when it has one,
    /// as the resolver fires, and otherwise `launched`, what a launcher it
    /// wears has ready, as [`Throws::launched`](crate::throwing::Throws::launched)
    /// answers. `shift` is as [`Marksmanship::odds`] takes it, a blow's
    /// for a blow and a shot's for a shot or a launched throw, and the
    /// scale is the attack's [`Loadout::attack_scale`] with the levels
    /// `shift` names a blow's or a shot's taken off, and `shift.evasion`
    /// is the target's unseen evasion, as [`Marksmanship::odds`] takes it.
    pub fn at_distance(&self, loadout: &Loadout, attacker: Entity, target: Entity, launched: Option<&ThrowAs>, shift: AimShift) -> Option<Odds> {
        let (from, to) = (self.positions.get(attacker).ok()?.0, self.positions.get(target).ok()?.0);
        let distance = geometry::chebyshev(from, to);
        let (melee, gun) = (loadout.melee_with(attacker), loadout.ranged_with(attacker));
        let range = gun.map(|(_, g)| g.range).or(launched.map(|t| t.range));
        let in_range = range.is_some_and(|r| distance <= r);
        let own = |from: Option<Entity>| from.map_or(0, |item| loadout.accuracy(item));
        let scale = |from: Option<Entity>, unknown: i32| from.map_or(Scale::WHOLE, |item| loadout.attack_scale(attacker, item, unknown));
        match atglyph_rules::arms::choose_reach(distance <= 1, in_range, melee.is_some(), range.is_some())? {
            atglyph_rules::arms::Reach::Melee => {
                let from = melee.and_then(|(from, _)| from);
                self.odds(attacker, target, Attempt::Blow, shift.blow + own(from), scale(from, shift.blow_levels), shift.evasion)
            }
            atglyph_rules::arms::Reach::Ranged => match gun {
                Some((from, gun)) => self.odds(attacker, target, Attempt::Shot(&gun), shift.shot + own(from), scale(from, shift.shot_levels), shift.evasion),
                None => {
                    let launched = launched?;
                    self.odds(attacker, target, Attempt::Throw(launched), shift.shot, scale(launched.launched, shift.shot_levels), shift.evasion)
                }
            },
        }
    }

    /// The odds of `user` firing `gun` at `target` with the aim on `cursor`,
    /// as the targeting cursor previews a shot: struck as a blow when the
    /// aim is on a cell beside the user, point blank, and as the shot
    /// further off, each with what the thing it is made with adds, as
    /// `loadout` reads `user`'s blow and shot. `shift` is as
    /// [`Marksmanship::at_distance`] takes it: its blow's part for the
    /// blow and its shot's for the shot.
    ///
    /// One call for the preview, so a game that shows the chance another
    /// way asks the rule the box asks.
    pub fn fire_odds(&self, loadout: &Loadout, user: Entity, target: Entity, cursor: Point, gun: &RangedAttack, shift: AimShift) -> Option<Odds> {
        let own = |from: Option<Entity>| from.map_or(0, |item| loadout.accuracy(item));
        let scale = |from: Option<Entity>, unknown: i32| from.map_or(Scale::WHOLE, |item| loadout.attack_scale(user, item, unknown));
        if geometry::is_adjacent(self.positions.get(user).ok()?.0, cursor) {
            let from = loadout.melee_with(user).and_then(|(from, _)| from);
            return self.odds(user, target, Attempt::Blow, shift.blow + own(from), scale(from, shift.blow_levels), shift.evasion);
        }
        let from = loadout.ranged_with(user).and_then(|(from, _)| from);
        self.odds(user, target, Attempt::Shot(gun), shift.shot + own(from), scale(from, shift.shot_levels), shift.evasion)
    }

    /// Whether the game rules a target that has not noticed `attacker` unable to dodge it.
    fn unaware_cannot_dodge(&self, attacker: Entity, target: Entity) -> bool {
        self.combat.as_deref().is_some_and(|c| c.unaware_cannot_dodge) && self.watchers.unaware(target, attacker)
    }

    /// The value of the stat `pick` names on `who`, `None` when the game
    /// names none, so a model can tell "no stat" from "a stat of zero".
    fn stat(&self, who: Entity, pick: impl Fn(&CombatRules) -> Option<StatId>) -> Option<i32> {
        self.stat_adding(who, pick, 0)
    }

    /// [`stat`](Self::stat) with `extra` among its adds, as
    /// [`Stats::value_adding`](atglyph_rules::Stats::value_adding) reads it.
    /// One with no stats at all reads nought, whatever `extra` is: it wears
    /// nothing that could lend it any.
    fn stat_adding(&self, who: Entity, pick: impl Fn(&CombatRules) -> Option<StatId>, extra: i32) -> Option<i32> {
        let stat = pick(self.combat.as_deref()?)?;
        let registries = self.registries.as_deref()?;
        Some(self.stats.get(who).map_or(0, |s| s.0.value_adding(stat, &registries.stats, extra)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::combat::{CombatPlugin, Health, MeleeAttack, RangedAttack};
    use crate::components::{Actor, Blocks, Position};
    use crate::state::EngineState;
    use crate::testing::headless_app;
    use atglyph_core::DiceRoll;
    use atglyph_rules::accuracy::{HitModel, Odds, Percent, Shot};
    use bevy::ecs::system::RunSystemOnce;

    /// What a system asked of `Marksmanship` for a shot from the shooter at
    /// the target, read back out of the world.
    #[derive(Resource, Default)]
    struct Asked(Option<Odds>);

    #[derive(Resource, Clone, Copy)]
    struct Pair(Entity, Entity, i32);

    fn ask_shot(marks: Marksmanship, pair: Res<Pair>, guns: Query<&RangedAttack>, mut out: ResMut<Asked>) {
        let gun = guns.get(pair.0).expect("the shooter has a gun");
        out.0 = marks.odds(pair.0, pair.1, Attempt::Shot(gun), pair.2, Scale::WHOLE, 0);
    }

    /// A shooter with a gun reaching twelve, three of them without penalty,
    /// and a target `gap` cells east, under `rules` and, with `lighting`,
    /// an ambient of that intensity and nothing else.
    fn range(gap: i32, rules: Option<HitRules>, lighting: Option<u8>) -> App {
        asked(gap, rules, lighting, None, 0)
    }

    /// [`range`], with the shooter's accuracy a stat at `accuracy` when the
    /// game names one, and asked with `shift` on it.
    fn asked(gap: i32, rules: Option<HitRules>, lighting: Option<u8>, accuracy: Option<i32>, shift: i32) -> App {
        let mut app = headless_app();
        app.add_plugins((crate::fov::FovPlugin, CombatPlugin));
        if lighting.is_some() {
            app.add_plugins(crate::lighting::LightingPlugin);
        }
        let start = crate::testing::ground(&mut app);
        let sides = crate::testing::two_sides(&mut app);
        if let Some(rules) = rules {
            app.insert_resource(rules);
        }
        if let Some(base) = accuracy {
            let stats = atglyph_rules::Registry::from_defs(vec![atglyph_rules::StatDef::new("accuracy", base)]).expect("one stat");
            let stat = stats.expect("accuracy");
            app.world_mut().resource_mut::<Registries>().stats = stats;
            app.world_mut().resource_mut::<CombatRules>().accuracy = Some(stat);
        }
        let gun = RangedAttack::new(sides.kind, DiceRoll::flat(1), 12).effective_to(3);
        // The player, since the loaded window, and the light cast over it,
        // follows the player: with none, every tile reads as dark.
        let shooter = app
            .world_mut()
            .spawn((Actor, crate::components::Player, Blocks, Position(start), Health::full(10), gun, MeleeAttack::new(sides.kind, DiceRoll::flat(1))))
            .id();
        app.world_mut().entity_mut(shooter).insert(StatBlock(atglyph_rules::Stats::new()));
        let target = app.world_mut().spawn((Actor, Blocks, Position(start.offset(gap, 0)), Health::full(10))).id();
        app.insert_resource(Pair(shooter, target, shift)).init_resource::<Asked>().add_systems(PostUpdate, ask_shot);
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        // After play begins, since a new run resets lighting to dark.
        if let Some(intensity) = lighting {
            app.world_mut().resource_mut::<crate::lighting::Lighting>().ambient = atglyph_grid::Light::white(intensity);
        }
        app.update();
        app.update();
        app
    }

    /// A shift moves the accuracy a game names, and there is nothing to
    /// move in a game that names none: its chance stays the model's own
    /// "no accuracy", whatever a panel asks with.
    #[test]
    fn a_shift_moves_the_accuracy_only_where_the_game_names_an_accuracy_stat() {
        let hits = |accuracy: Option<i32>, shift: i32| {
            let app = asked(2, Some(HitRules(Box::new(Percent::new(5, 16, 30)))), None, accuracy, shift);
            app.world().resource::<Asked>().0.clone().expect("percent rolls").hits
        };
        assert_eq!((hits(Some(80), 0), hits(Some(80), -15), hits(Some(80), 10)), (80, 65, 90), "the named stat, shifted");
        assert_eq!((hits(None, 0), hits(None, -15)), (100, 100), "no stat named, nothing to shift");
    }

    /// The odds a panel reads of what an attacker would strike with count
    /// the striking thing's own [`Accuracy`]: a sword of twenty worn by one
    /// of sixty beside its target, at reach and at point blank alike.
    #[test]
    fn the_reach_odds_count_the_striking_things_accuracy() {
        use crate::combat::{Accuracy, Loadout};
        let mut app = asked(1, Some(HitRules(Box::new(Percent::new(5, 16, 30)))), None, Some(60), 0);
        let Pair(shooter, target, _) = *app.world().resource::<Pair>();
        let kind = app.world().get::<MeleeAttack>(shooter).expect("a blow").kind;
        let sword = app.world_mut().spawn((crate::items::Item, MeleeAttack::new(kind, DiceRoll::flat(2)), Accuracy(20))).id();
        let hand = atglyph_rules::EquipShape::in_slot(atglyph_rules::SlotId::from_raw(0));
        let mut worn = atglyph_rules::Equipment::with_slot_count(1);
        worn.equip(sword, &hand).expect("an empty hand");
        app.world_mut().entity_mut(shooter).insert(crate::items::Equipped(worn));
        let to = app.world().get::<Position>(target).expect("placed").0;
        let (reach, point_blank) = app
            .world_mut()
            .run_system_once(move |marks: Marksmanship, loadout: Loadout, guns: Query<&RangedAttack>| {
                let gun = *guns.get(shooter).expect("the shooter's own gun");
                (
                    marks.at_distance(&loadout, shooter, target, None, AimShift::default()).map(|o| o.hits),
                    marks.fire_odds(&loadout, shooter, target, to, &gun, AimShift::default()).map(|o| o.hits),
                )
            })
            .unwrap();
        assert_eq!((reach, point_blank), (Some(80), Some(80)));
    }

    /// A model whose chance, out of a thousand, is the accuracy it is
    /// told, so a test reads back what reached it.
    struct ReadsAccuracy;

    impl HitModel for ReadsAccuracy {
        fn odds(&self, shot: &Shot) -> Option<Odds> {
            Some(Odds::new(shot.accuracy.unwrap_or(0) as u32, 1000, Vec::new()))
        }
    }

    /// The aim a panel shows takes the levels its viewer does not know off
    /// the scale: one of a hundred accuracy with a sword at plus four, all
    /// four unknown, is shown at a hundred, at reach and at point blank,
    /// and known, at 1.065 to the fourth of it.
    #[test]
    fn the_aim_takes_the_levels_a_viewer_does_not_know_off_the_scale() {
        use crate::combat::{Compounds, Loadout};
        let mut app = asked(1, Some(HitRules(Box::new(ReadsAccuracy))), None, Some(100), 0);
        let Pair(shooter, target, _) = *app.world().resource::<Pair>();
        let kind = app.world().get::<MeleeAttack>(shooter).expect("a blow").kind;
        let sword = app.world_mut().spawn((crate::items::Item, MeleeAttack::new(kind, DiceRoll::flat(2)), crate::parts::ItemLevel(4), Compounds(65))).id();
        let hand = atglyph_rules::EquipShape::in_slot(atglyph_rules::SlotId::from_raw(0));
        let mut worn = atglyph_rules::Equipment::with_slot_count(1);
        worn.equip(sword, &hand).expect("an empty hand");
        app.world_mut().entity_mut(shooter).insert(crate::items::Equipped(worn));
        let to = app.world().get::<Position>(target).expect("placed").0;
        let seen = |app: &mut App, shift: AimShift| {
            app.world_mut()
                .run_system_once(move |marks: Marksmanship, loadout: Loadout, guns: Query<&RangedAttack>| {
                    let gun = *guns.get(shooter).expect("the shooter's own gun");
                    (
                        marks.at_distance(&loadout, shooter, target, None, shift).map(|o| o.hits),
                        marks.fire_odds(&loadout, shooter, target, to, &gun, shift).map(|o| o.hits),
                    )
                })
                .unwrap()
        };
        assert_eq!(seen(&mut app, AimShift { blow_levels: 4, ..AimShift::default() }), (Some(100), Some(100)), "all four unknown");
        assert_eq!(seen(&mut app, AimShift::default()), (Some(129), Some(129)), "all four known");
    }

    #[test]
    fn with_no_model_chosen_nothing_is_rolled() {
        let app = range(5, None, None);
        assert_eq!(app.world().resource::<Asked>().0, None);
    }

    #[test]
    fn the_facts_reach_the_model_distance_past_effective_and_the_light_at_the_target() {
        let app = range(5, Some(HitRules(Box::new(Percent::new(5, 16, 30)))), Some(40));
        let odds = app.world().resource::<Asked>().0.clone().expect("percent rolls");
        assert_eq!(odds.hits, 100 - 10 - 16, "two tiles past an effective range of three, in dim light");
    }

    #[test]
    fn without_lighting_every_target_is_lit_and_no_light_line_is_given() {
        let app = range(5, Some(HitRules(Box::new(Percent::new(5, 16, 30)))), None);
        let odds = app.world().resource::<Asked>().0.clone().unwrap();
        assert_eq!(odds.hits, 90);
        assert!(odds.lines.iter().all(|l| l.label != "for dim light" && l.label != "for darkness"));
    }

    #[test]
    fn effective_defaults_to_a_third_of_range() {
        let kind = atglyph_rules::damage::DamageKindId::from_raw(0);
        assert_eq!(RangedAttack::new(kind, DiceRoll::flat(1), 12).effective_range(), 4);
        assert_eq!(RangedAttack::new(kind, DiceRoll::flat(1), 5).effective_range(), 1);
        assert_eq!(RangedAttack::new(kind, DiceRoll::flat(1), 12).effective_to(9).effective_range(), 9);
        assert_eq!(crate::throwing::resolve(&crate::throwing::Throwable::new(Some(6), None), None, None).map(|t| t.effective), Some(2));
    }

    /// A target asleep, with an evasion of fifty, asked about as a blow: its
    /// percent to be hit, with `unaware_cannot_dodge` set as given.
    fn odds_on_a_sleeper(rule: bool) -> u32 {
        odds_on_a_sleeper_under(rule, 50, Box::new(Percent::new(5, 16, 30)))
    }

    /// A model whose percent is a hundred and the evasion it is told, so a
    /// test reads back what reached it, and a hundred when told of none.
    struct ReadsEvasion;

    impl HitModel for ReadsEvasion {
        fn odds(&self, shot: &Shot) -> Option<Odds> {
            Some(Odds::new((100 + shot.evasion.unwrap_or(0)) as u32, 100, Vec::new()))
        }
    }

    /// [`odds_on_a_sleeper`], of a sleeper with `its_evasion`, under `model`.
    fn odds_on_a_sleeper_under(rule: bool, its_evasion: i32, model: Box<dyn HitModel>) -> u32 {
        let base = move |evasion| {
            let mut block = atglyph_rules::Stats::new();
            block.set_base(evasion, its_evasion);
            block
        };
        odds_of_a_blow(rule, true, base, model, 0).expect("the model rolls").percent()
    }

    /// The odds of a blow on a target beside the attacker whose stats
    /// `block` makes of the evasion stat, asleep when `asleep`, under
    /// `model` and `unaware_cannot_dodge` set to `rule`, asked with
    /// `unseen` of its evasion not known.
    fn odds_of_a_blow(rule: bool, asleep: bool, block: impl FnOnce(StatId) -> atglyph_rules::Stats, model: Box<dyn HitModel>, unseen: i32) -> Option<Odds> {
        let mut app = asked(1, Some(HitRules(model)), None, None, 0);
        let stats = atglyph_rules::Registry::from_defs(vec![atglyph_rules::StatDef::new("evasion", 0)]).expect("one stat");
        let evasion = stats.expect("evasion");
        let statuses = atglyph_rules::Registry::from_defs(vec![atglyph_rules::StatusDef::new("asleep").sleeps()]).expect("one status");
        let mut sleeping = atglyph_rules::Statuses::default();
        if asleep {
            sleeping.apply(statuses.expect("asleep"), atglyph_rules::UNTIL_CURED, None, &statuses, &mut atglyph_rules::Stats::new());
        }
        {
            let mut registries = app.world_mut().resource_mut::<Registries>();
            registries.stats = stats;
            registries.statuses = statuses;
        }
        let mut combat = app.world_mut().resource_mut::<CombatRules>();
        combat.evasion = Some(evasion);
        combat.unaware_cannot_dodge = rule;
        let target = app.world().resource::<Pair>().1;
        app.world_mut().entity_mut(target).insert((StatBlock(block(evasion)), crate::status::ActiveStatuses(sleeping)));
        app.update();
        let shooter = app.world().resource::<Pair>().0;
        app.world_mut().run_system_once(move |marks: Marksmanship| marks.odds(shooter, target, Attempt::Blow, 0, Scale::WHOLE, unseen)).unwrap()
    }

    /// An evasion held where nothing it does can lift it, as a game holds
    /// one that cannot move at all, with [`HeldOrHalf`] reading it as a
    /// sure hit.
    const HELPLESS: i32 = -1_000_000;

    /// A model that does not roll against an evasion at or under
    /// [`HELPLESS`], a sure hit, and gives one in two otherwise.
    struct HeldOrHalf;

    impl HitModel for HeldOrHalf {
        fn odds(&self, shot: &Shot) -> Option<Odds> {
            (shot.evasion.unwrap_or(0) > HELPLESS).then(|| Odds::new(1, 2, Vec::new()))
        }
    }

    /// Asleep is unaware with or without stealth, and an unaware target has
    /// no evasion when the game says so; the rule off leaves it its own.
    #[test]
    fn an_unaware_target_has_no_evasion_when_the_rule_is_on() {
        assert_eq!(odds_on_a_sleeper(true), 100, "a sleeper cannot dodge");
        assert_eq!(odds_on_a_sleeper(false), 50, "with the rule off it keeps its evasion");
    }

    /// One that cannot dodge has no good of its evasion, and what has taken
    /// its evasion below nothing still counts against it.
    #[test]
    fn an_unaware_target_still_suffers_what_has_lowered_its_evasion() {
        assert_eq!(odds_on_a_sleeper_under(true, 30, Box::new(ReadsEvasion)), 100, "an evasion above nothing does it no good");
        assert_eq!(odds_on_a_sleeper_under(true, -30, Box::new(ReadsEvasion)), 70, "and one below nothing reaches the model");
    }

    /// The evasion a viewer does not know of comes off the target's before
    /// the unaware rule reads it, as the stat would if it were that much
    /// less: thirty with sixty unseen is thirty below nothing, which a
    /// sleeper still suffers, and thirty below nothing with sixty unseen
    /// below that is thirty, which a sleeper has no good of.
    #[test]
    fn the_evasion_a_viewer_does_not_know_of_comes_off_before_the_unaware_rule() {
        let read = |its: i32, unseen: i32| {
            let base = move |evasion| {
                let mut block = atglyph_rules::Stats::new();
                block.set_base(evasion, its);
                block
            };
            odds_of_a_blow(true, true, base, Box::new(ReadsEvasion), unseen).expect("the model rolls").percent()
        };
        assert_eq!(read(30, 60), read(-30, 0), "as one of thirty below nothing");
        assert_eq!(read(30, 60), 70, "which counts against it");
        assert_eq!(read(-30, -60), read(30, 0), "as one of thirty");
        assert_eq!(read(-30, -60), 100, "which does it no good");
    }

    /// A target whose evasion is held at the helpless stays a sure hit
    /// whatever evasion its viewer does not know of, more or less, awake or
    /// asleep: the unseen evasion comes off among the stat's adds, under
    /// the hold.
    #[test]
    fn a_helpless_target_stays_a_sure_hit_whatever_evasion_is_unseen() {
        let held = |evasion| {
            let mut block = atglyph_rules::Stats::new();
            block.add(atglyph_rules::Modifier::new(evasion, atglyph_rules::Op::Add(40), atglyph_rules::ModifierSource::Item(1)));
            block.add(atglyph_rules::Modifier::new(evasion, atglyph_rules::Op::AtMost(HELPLESS), atglyph_rules::ModifierSource::Game(1)));
            block
        };
        for unseen in [-1_000, -40, 0, 40, 1_000] {
            for asleep in [false, true] {
                assert_eq!(odds_of_a_blow(true, asleep, held, Box::new(HeldOrHalf), unseen), None, "{unseen} unseen, asleep {asleep}");
            }
        }
        let free = |evasion| {
            let mut block = atglyph_rules::Stats::new();
            block.set_base(evasion, 40);
            block
        };
        assert!(odds_of_a_blow(true, false, free, Box::new(HeldOrHalf), 0).is_some(), "one free to move is rolled");
    }
}
