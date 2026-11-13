//! The character sheet: every number the player is made of, and where
//! each came from.
//!
//! The vitals strip says what the player has; the sheet says why. Each
//! registered stat with its base, its final value and every modifier
//! between them, tagged by source; what the player resists; the blows it
//! lands; the statuses on it with the turns they have left and what they
//! do; and what it wears, slot by slot. All of it is engine state already,
//! which is what makes it a view rather than a game's screen.
//!
//! What the engine can name of a modifier's source, it does: a status's
//! carries the status, and a worn item's carries the item, which the sheet
//! names by its [`Name`]. A source of the game's own is the game's to name,
//! in [`ViewSet::Annotate`](crate::ViewSet) through
//! `SheetView::name_source`, and one nobody named is shown by its effect
//! alone.

use atglyph_bevy::prelude::*;
use atglyph_core::DiceRoll;
use atglyph_render::Glyph;
use atglyph_rules::damage::DamageKindId;
use atglyph_rules::stats::{ModifierSource, Op};
use atglyph_rules::{SlotId, StatId, StatusId};
use bevy::prelude::*;

use crate::facet::Facet;

/// One modifier on a stat, as the sheet reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModifierRow {
    /// What it does.
    pub op: Op,
    /// What applied it: a status, a worn item, or something of the game's.
    pub source: ModifierSource,
    /// What applied it, in words, when known: the status's name, the worn
    /// item's, or what the game named the source. Empty when nobody did.
    pub from: String,
}

/// One registered stat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatLine {
    /// Which.
    pub stat: StatId,
    /// Its registered name.
    pub name: String,
    /// The value with nothing on it.
    pub base: i32,
    /// The value with everything on it, the number the rules use.
    pub value: i32,
    /// Everything between the two, in the order it was applied.
    pub changes: Vec<ModifierRow>,
}

/// Resistance to one damage kind, as a percentage removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResistLine {
    /// Which kind.
    pub kind: DamageKindId,
    /// Its registered name.
    pub name: String,
    /// Percent removed: 100 immune, negative vulnerable.
    pub pct: i32,
}

/// One roll the player lands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Strike {
    /// The damage kind's registered name.
    pub kind: String,
    /// The roll.
    pub dice: DiceRoll,
    /// How far it reaches, for a shot; `None` for a blow.
    pub range: Option<i32>,
    /// A second roll landing in the same hit: the wielder's own blow
    /// beside its weapon's, for one marked [`AddsOwnBlow`], as
    /// [`MeleeAttack::also`] says. `None` for anything else.
    pub also: Option<DiceRoll>,
}

/// One status on the player, however many of it are held.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusLine {
    /// Which.
    pub status: StatusId,
    /// What it is shown as: its registered name, or the name of the tier
    /// how many are held reaches.
    pub name: String,
    /// How many of it are held: one but for a status that stacks.
    pub held: usize,
    /// Whole turns left on the longest held, or
    /// [`UNTIL_CURED`](atglyph_rules::UNTIL_CURED) for one that never runs
    /// out, which the sheet shows with no count.
    pub turns: u32,
    /// What it does to which stat, by the stat's name.
    pub modifies: Vec<(String, Op)>,
    /// Damage it deals a turn, by the kind's name.
    pub ticks: Option<(String, DiceRoll)>,
    /// Health it restores a turn.
    pub mends: Option<DiceRoll>,
}

/// One equipment slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WornLine {
    /// Which.
    pub slot: SlotId,
    /// Its registered name.
    pub name: String,
    /// What is in it, by name, if anything.
    pub item: Option<String>,
}

/// Everything the player is made of.
#[derive(Resource, Debug, Default)]
pub struct SheetView {
    /// The player, while there is one.
    pub entity: Option<Entity>,
    /// What the game called it.
    pub label: String,
    /// How it is drawn, if it is.
    pub glyph: Option<Glyph>,
    /// Current and maximum health.
    pub health: Option<(i32, i32)>,
    /// The armor a blow meets, as the pieces it is rolled from, if the
    /// player has any at all: `None` for one with no [`Armor`] and nothing
    /// worn that adds any.
    pub armor: Option<atglyph_rules::arms::ArmorRoll>,
    /// Speed as a percentage of normal, the one the turns are dealt by:
    /// the player's own and the stat [`TurnRules`] names, as [`Speeds`]
    /// reads them.
    pub speed: Option<u32>,
    /// Every registered stat, in registration order.
    pub stats: Vec<StatLine>,
    /// Every registered damage kind the player resists or is vulnerable
    /// to, in registration order. Kinds at zero are left out.
    pub resists: Vec<ResistLine>,
    /// The blows and the shot, main blow first.
    pub strikes: Vec<Strike>,
    /// The statuses on it, in the order they were applied.
    pub statuses: Vec<StatusLine>,
    /// Every registered slot, in registration order.
    pub worn: Vec<WornLine>,
    /// What the game added.
    pub facets: Vec<Facet>,
}

impl SheetView {
    /// Names every change tagged `source` as coming `from` something:
    /// what a game's annotate system calls for each source of its own.
    pub fn name_source(&mut self, source: ModifierSource, from: impl Into<String>) {
        let from = from.into();
        for change in self.stats.iter_mut().flat_map(|s| s.changes.iter_mut()).filter(|c| c.source == source) {
            change.from = from.clone();
        }
    }

    /// The stat called `name`, if the game registered one.
    pub fn stat(&self, name: &str) -> Option<&StatLine> {
        self.stats.iter().find(|s| s.name == name)
    }
}

/// Keeps [`SheetView`] current.
///
/// Needs [`Registries`], for the names every line carries. Every part of
/// the player is optional: a player with no [`StatBlock`] lists no stats
/// and one with no [`Equipped`] no slots.
pub struct SheetViewPlugin;

impl Plugin for SheetViewPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SheetView>()
            .needs::<Registries>("SheetViewPlugin", "`Registries`, for the names of the stats, kinds, statuses and slots the sheet lists")
            .add_systems(Update, collect_sheet.in_set(crate::ViewSet::Collect));
    }

    fn finish(&self, app: &mut App) {
        app.depends_on::<crate::UiPlugin>("SheetViewPlugin");
    }
}

/// What the collector reads off the player.
type Made = (
    Entity,
    Option<&'static Name>,
    Option<&'static Glyph>,
    Option<&'static Health>,
    Option<&'static Armor>,
    Option<&'static Speed>,
    Option<&'static StatBlock>,
);
/// What the player carries and suffers.
type Armed = (Option<&'static ActiveStatuses>, Option<&'static Equipped>);

/// Fills [`SheetView`] from the player.
///
/// Armor, resistances and the strikes come from the player's [`Loadout`],
/// so the sheet shows what a worn blade adds without the game copying it
/// anywhere, and the speed from [`Speeds`], so it is the speed the turns
/// are dealt by, haste and all.
pub(crate) fn collect_sheet(
    mut view: ResMut<SheetView>,
    registries: Res<Registries>,
    loadout: Loadout,
    speeds: Speeds,
    player: Query<(Made, Armed), With<Player>>,
    names: Query<&Name>,
) {
    *view = SheetView::default();
    let Ok(((entity, name, glyph, health, armor, speed, stats), (afflicted, worn))) = player.single() else { return };
    view.entity = Some(entity);
    view.label = name.map(|n| n.as_str().to_string()).unwrap_or_default();
    view.glyph = glyph.copied();
    view.health = health.map(|h| (h.current, h.max));
    let total_armor = loadout.armor(entity);
    view.armor = (armor.is_some() || !total_armor.is_none()).then_some(total_armor);
    view.speed = speed.map(|_| speeds.of(entity));

    if let Some(stats) = stats {
        for (stat, def) in registries.stats.iter() {
            let changes = stats
                .modifiers()
                .iter()
                .filter(|m| m.stat == stat)
                .map(|m| ModifierRow { op: m.op, source: m.source, from: source_named(m.source, afflicted, &registries, &names) })
                .collect();
            view.stats.push(StatLine {
                stat,
                name: def.name.clone(),
                base: stats.base(stat, &registries.stats),
                value: stats.value(stat, &registries.stats),
                changes,
            });
        }
    }
    let resists = loadout.resistances(entity);
    for (kind, def) in registries.damage_kinds.iter() {
        let pct = resists.get(kind);
        if pct != 0 {
            view.resists.push(ResistLine { kind, name: def.name.clone(), pct });
        }
    }
    let kind_name = |kind: DamageKindId| registries.damage_kinds.name(kind).to_string();
    // The blow first, with the roll that lands in its hit beside it, then
    // the extra strikes, which carry none.
    let mut also = loadout.melee(entity).and_then(|m| m.also);
    for (kind, dice) in loadout.blows(entity) {
        view.strikes.push(Strike { kind: kind_name(kind), dice, range: None, also: also.take() });
    }
    if let Some(ranged) = loadout.ranged(entity) {
        view.strikes.push(Strike { kind: kind_name(ranged.kind), dice: ranged.dice, range: Some(ranged.range), also: None });
    }
    if let Some(afflicted) = afflicted {
        // Once per status, however many are stacked, named by its tier.
        for (id, held) in crate::view::held_counts(afflicted) {
            let def = registries.statuses.get(id);
            let turns = afflicted.iter().filter(|a| a.id == id).map(|a| a.turns).max().unwrap_or(0);
            view.statuses.push(StatusLine {
                status: id,
                name: def.shown(held).0.to_string(),
                held,
                turns,
                modifies: def.modifiers.iter().map(|m| (registries.stats.name(m.stat).to_string(), m.op)).collect(),
                ticks: def.tick_damage.map(|(kind, amount)| (kind_name(kind), amount)),
                mends: def.tick_mend,
            });
        }
    }
    if let Some(worn) = worn {
        for (slot, def) in registries.slots.iter() {
            let item = worn.in_slot(slot).and_then(|e| names.get(e).ok()).map(|n| n.as_str().to_string());
            view.worn.push(WornLine { slot, name: def.name.clone(), item });
        }
    }
}

/// What the engine can say applied a modifier: the status's registered
/// name while it is still on, whether the status's own or what the kind
/// does while holding it, the worn item's [`Name`], and nothing for a
/// source of the game's own, which the game names.
fn source_named(source: ModifierSource, afflicted: Option<&ActiveStatuses>, registries: &Registries, names: &Query<&Name>) -> String {
    match source {
        ModifierSource::Status { status, .. } | ModifierSource::Holding(status) if afflicted.is_some_and(|a| a.has(status)) => {
            registries.statuses.name(status).to_string()
        }
        ModifierSource::Item(bits) => Entity::try_from_bits(bits).and_then(|item| names.get(item).ok()).map(|n| n.as_str().to_string()).unwrap_or_default(),
        ModifierSource::Status { .. } | ModifierSource::Game(_) | ModifierSource::Holding(_) => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::Stage;
    use atglyph_rules::content::Registry;
    use atglyph_rules::{StatDef, StatusDef, stats::Modifier};

    /// A stage whose player has stats, a resistance, a shot and a slot.
    fn stage() -> (Stage, StatId) {
        let mut stage = Stage::new_with(SheetViewPlugin, |app| {
            let mut registries = app.world_mut().resource_mut::<Registries>();
            registries.stats = Registry::from_defs(vec![StatDef::new("might", 10), StatDef::new("wit", 3)]).unwrap();
            let might = registries.stats.expect("might");
            registries.statuses =
                Registry::from_defs(vec![StatusDef::new("weak").modifies(might, Op::Add(-3)).ticks(atglyph_rules::damage::DamageKindId::from_raw(0), 1)])
                    .unwrap();
            registries.slots = Registry::from_defs(vec![atglyph_rules::SlotDef::new("hand"), atglyph_rules::SlotDef::new("head")]).unwrap();
        });
        let (player, kind) = (stage.player, stage.kind);
        let might = stage.app.world().resource::<Registries>().stats.expect("might");
        let mut stats = atglyph_rules::Stats::new();
        stats.add(Modifier::new(might, Op::Add(2), ModifierSource::Game(77)));
        let mut resists = atglyph_rules::Resistances::new();
        resists.set(kind, 25);
        stage.app.world_mut().entity_mut(player).insert((
            StatBlock(stats),
            Resists(resists),
            ActiveStatuses::default(),
            Speed(120),
            RangedAttack::new(kind, DiceRoll::flat(3), 6),
            BonusDamage(vec![(kind, DiceRoll::new(1, 4))]),
        ));
        stage.tick();
        (stage, might)
    }

    #[test]
    fn the_sheet_reads_every_number_off_the_player_with_its_name() {
        let (stage, _) = stage();
        let view = stage.app.world().resource::<SheetView>();
        assert_eq!(view.label, "you");
        assert_eq!(view.glyph.map(|g| g.ch), Some('@'));
        assert_eq!((view.health, view.armor.as_ref().map(ToString::to_string), view.speed), (Some((30, 30)), Some("0".into()), Some(120)));
        let might = view.stat("might").expect("registered");
        assert_eq!((might.base, might.value), (10, 12), "the base, and the value with the modifier on it");
        assert_eq!(might.changes.len(), 1);
        assert_eq!(might.changes[0].from, "", "the game's tag, which nobody has named yet");
        assert_eq!(view.stat("wit").map(|s| (s.base, s.value, s.changes.len())), Some((3, 3, 0)));
        assert_eq!(view.resists.iter().map(|r| (r.name.as_str(), r.pct)).collect::<Vec<_>>(), vec![("kinetic", 25)]);
        assert_eq!(view.strikes.len(), 3, "the blow, the extra strike and the shot");
        assert_eq!(view.strikes[0].range, None);
        assert_eq!(view.strikes[2].range, Some(6));
        assert_eq!(view.worn.iter().map(|w| w.name.as_str()).collect::<Vec<_>>(), Vec::<&str>::new(), "no Equipped, no slots");
    }

    /// The speed the sheet shows is the one the turns are dealt by: the
    /// player's own, and the stat the turn rules name added as a
    /// percentage of it. `might` stands in for that stat here, at twelve.
    #[test]
    fn the_sheet_shows_the_speed_the_turns_are_dealt_by_with_the_stat_the_rules_name() {
        let (mut stage, might) = stage();
        stage.app.insert_resource(TurnRules::new().speed_stat(might));
        stage.tick();
        assert_eq!(stage.app.world().resource::<SheetView>().speed, Some(134), "a hundred and twenty, and twelve in a hundred of it");
    }

    #[test]
    fn a_status_names_its_own_changes_and_the_game_names_the_rest() {
        let (mut stage, might) = stage();
        let player = stage.player;
        let weak = stage.app.world().resource::<Registries>().statuses.expect("weak");
        stage.app.world_mut().write_message(ApplyStatus { target: player, status: weak, turns: 4, by: None, held_by: None });
        stage.app.add_systems(Update, (|mut view: ResMut<SheetView>| view.name_source(ModifierSource::Game(77), "a ring")).in_set(crate::ViewSet::Annotate));
        stage.tick();
        stage.tick();
        let view = stage.app.world().resource::<SheetView>();
        let line = view.stat("might").expect("registered");
        assert_eq!(line.value, 9, "10 + 2 - 3");
        let from: Vec<&str> = line.changes.iter().map(|c| c.from.as_str()).collect();
        assert_eq!(from, vec!["a ring", "weak"], "{:?}", line.changes);
        assert_eq!(line.stat, might);
        assert_eq!(view.statuses.len(), 1);
        let status = &view.statuses[0];
        assert_eq!((status.name.as_str(), status.turns), ("weak", 4));
        assert_eq!(status.modifies, vec![("might".to_string(), Op::Add(-3))]);
        assert_eq!(status.ticks, Some(("kinetic".to_string(), DiceRoll::flat(1))));
    }

    /// A status held three times is one line, named by the tier its count
    /// reaches, counting how many are held and the longest time left.
    #[test]
    fn a_stacked_status_is_one_line_named_by_its_tier() {
        let (mut stage, _) = stage();
        let player = stage.player;
        let tiers = vec![
            atglyph_rules::StatusTier { from: 1, name: "poisoned".into(), color: (1, 1, 1) },
            atglyph_rules::StatusTier { from: 3, name: "badly poisoned".into(), color: (2, 2, 2) },
        ];
        let mut defs: Vec<StatusDef> = stage.app.world().resource::<Registries>().statuses.iter().map(|(_, d)| d.clone()).collect();
        defs.push(StatusDef { tiers, ..StatusDef::new("poisoned").stacking(atglyph_rules::Stacking::Stack) });
        let defs = atglyph_rules::Registry::from_defs(defs).unwrap();
        let poisoned = defs.expect("poisoned");
        stage.app.world_mut().resource_mut::<Registries>().statuses = defs;
        for turns in [4, 9, 2] {
            stage.app.world_mut().write_message(ApplyStatus { target: player, status: poisoned, turns, by: None, held_by: None });
        }
        stage.tick();
        stage.tick();
        let view = stage.app.world().resource::<SheetView>();
        let lines: Vec<(&str, usize, u32)> = view.statuses.iter().map(|s| (s.name.as_str(), s.held, s.turns)).collect();
        assert_eq!(lines, [("badly poisoned", 3, 9)], "one line: the tier, three held, the longest left");
    }

    /// A worn blade is the blow the sheet lists, its armor is in the total,
    /// and what it bestows is a change the sheet names after the blade,
    /// with nothing copied onto the player and no annotate system naming
    /// anything.
    #[test]
    fn worn_slots_are_listed_in_registration_order_and_worn_gear_counts_by_name() {
        let (mut stage, might) = stage();
        let (player, kind) = (stage.player, stage.kind);
        let hand = stage.app.world().resource::<Registries>().slots.expect("hand");
        let blade = stage
            .app
            .world_mut()
            .spawn((Item, Name::new("a blade"), Armor::flat(2), MeleeAttack::new(kind, DiceRoll::new(2, 6)), Bestows(vec![(might, Op::Add(5))]), {
                let mut warded = atglyph_rules::Resistances::new();
                warded.set(kind, 10);
                Resists(warded)
            }))
            .id();
        let mut worn = Equipped(atglyph_rules::Equipment::with_slot_count(2));
        worn.equip(blade, &atglyph_rules::EquipShape::in_slot(hand)).expect("the slot exists");
        stage.app.world_mut().entity_mut(player).insert(worn);
        // One pass of the turn loop folds the gear; the frame after draws it.
        stage.app.world_mut().write_message(Intent::new(player, Wait));
        stage.tick();
        stage.tick();
        let view = stage.app.world().resource::<SheetView>();
        let lines: Vec<(&str, Option<&str>)> = view.worn.iter().map(|w| (w.name.as_str(), w.item.as_deref())).collect();
        assert_eq!(lines, vec![("hand", Some("a blade")), ("head", None)]);
        assert_eq!(view.armor.as_ref().map(ToString::to_string), Some("2".into()), "the blade's armor, on a player with none of its own");
        assert_eq!(view.resists.iter().map(|r| (r.name.as_str(), r.pct)).collect::<Vec<_>>(), vec![("kinetic", 25 + 10)], "the player's own and the blade's");
        assert_eq!(view.strikes[0].dice, DiceRoll::new(2, 6), "the blade is the blow, not the fist");
        let line = view.stat("might").expect("registered");
        assert_eq!(line.value, 10 + 2 + 5);
        assert_eq!(line.changes.last().map(|c| c.from.as_str()), Some("a blade"), "{:?}", line.changes);
        assert_eq!(view.strikes[0].also, None, "and the fist is not beside it");

        stage.app.world_mut().entity_mut(player).insert(AddsOwnBlow);
        stage.tick();
        let view = stage.app.world().resource::<SheetView>();
        let own = stage.app.world().get::<MeleeAttack>(player).map(|m| m.dice);
        assert_eq!((view.strikes[0].dice, view.strikes[0].also), (DiceRoll::new(2, 6), own), "for one that adds it, its own blow beside the blade");
    }
}
