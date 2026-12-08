//! What is on the player's hotbar, for a panel to draw.
//!
//! One row for each slot that holds something, in slot order, with the key
//! that uses it: an empty slot has no row, since a rail that draws every row
//! it is given draws the bar as it stands, and the key says which slot a
//! row was. The bar itself is [`Hotbar`]; this is the
//! words it comes to.

use atglyph_bevy::prelude::*;
use bevy::prelude::*;

use crate::panel::HotbarKeys;

/// One filled slot, as a rail reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotbarRow {
    /// The key that uses it, as the controls screen names it.
    pub key: char,
    /// The ability's registered name, or the thing's own, the one it goes
    /// by while it is not yet known.
    pub name: String,
    /// Hundredths of a step until it is ready, zero when it is, and zero
    /// for a thing, which has charges instead.
    pub cooling: u32,
    /// Charges left and the most it holds, for a slotted thing with a
    /// [`Consumable`] that holds more than one, as the pack counts them.
    /// `None` for an ability, for a thing of a single charge, and for a thing
    /// not yet known, whose charges are as hidden as what it does.
    pub charges: Option<(u16, u16)>,
}

/// The player's hotbar, slot by slot.
#[derive(Resource, Debug, Default)]
pub struct HotbarView {
    /// The filled slots, in slot order.
    pub rows: Vec<HotbarRow>,
}

/// Keeps [`HotbarView`] current.
///
/// A game with no [`AbilitiesPlugin`] has no [`Abilities`] to name an
/// ability from, so an ability slot has no row there; a slotted thing is
/// named by its own [`Name`] and needs nothing of the kind.
pub struct HotbarViewPlugin;

impl Plugin for HotbarViewPlugin {
    fn build(&self, app: &mut App) {
        atglyph_bevy::hotbar::keep_hotbars(app);
        app.init_resource::<HotbarView>().init_resource::<HotbarKeys>().add_systems(Update, collect_hotbar.in_set(crate::ViewSet::Collect));
    }

    fn finish(&self, app: &mut App) {
        app.depends_on::<crate::UiPlugin>("HotbarViewPlugin");
    }
}

/// Fills [`HotbarView`] from the player's bar.
///
/// A thing is read each frame, so one learned while it is slotted shows its
/// true name and charges from then on, with no re-slotting.
pub(crate) fn collect_hotbar(
    mut view: ResMut<HotbarView>,
    abilities: Option<Res<Abilities>>,
    keys: Res<HotbarKeys>,
    turns: Res<Turns>,
    player: Query<(&Hotbar, Option<&Cooldowns>), With<Player>>,
    things: Query<(Option<&Name>, Option<&Consumable>, Has<Unknown>)>,
) {
    view.rows.clear();
    let Ok((bar, cooldowns)) = player.single() else { return };
    let now = turns.now();
    for (slot, held) in bar.0.iter().enumerate() {
        let key = keys.glyph(slot);
        match *held {
            Some(Slotted::Ability(ability)) => {
                let Some(abilities) = abilities.as_deref() else { continue };
                let ready_at = cooldowns.map(|c| c.ready_at(ability)).unwrap_or(0);
                view.rows.push(HotbarRow { key, name: abilities.get(ability).name.clone(), cooling: ready_at.saturating_sub(now), charges: None });
            }
            Some(Slotted::Thing(thing)) => {
                // A thing gone from the world has no row; the bar drops it
                // on its own pass.
                let Ok((name, consumable, unknown)) = things.get(thing) else { continue };
                let charges = consumable.filter(|c| !unknown && c.max > 1).map(|c| (c.left, c.max));
                view.rows.push(HotbarRow { key, name: name.map(|n| n.as_str().to_string()).unwrap_or_default(), cooling: 0, charges });
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::Stage;
    use crate::view::target::harness::{abilities, arm};
    use atglyph_bevy::EngineApp;

    #[test]
    fn the_hotbar_view_lists_each_slot_with_its_cooldown() {
        let mut stage = Stage::new_with((AbilitiesPlugin, HotbarViewPlugin), |app| {
            app.add_engine_effects();
            abilities(app);
        });
        let (bolt, burst, steel) = arm(&mut stage);
        let player = stage.player;
        let now = stage.app.world().resource::<Turns>().now();
        stage.app.world_mut().get_mut::<Cooldowns>(player).unwrap().set(burst, now + 250);
        stage.tick();
        let rows = &stage.app.world().resource::<HotbarView>().rows;
        let names: Vec<(char, &str, u32)> = rows.iter().map(|r| (r.key, r.name.as_str(), r.cooling)).collect();
        assert_eq!(
            names,
            vec![('1', "bolt", 0), ('2', "burst", 250), ('3', "steel", 0), ('4', "dear", 0)],
            "each filled slot, its key, and what is left to wait"
        );

        stage.app.world_mut().get_mut::<Hotbar>(player).unwrap().slot(Slotted::Ability(steel), 0);
        stage.app.world_mut().get_mut::<Hotbar>(player).unwrap().slot(Slotted::Ability(bolt), 8);
        stage.tick();
        let rows = &stage.app.world().resource::<HotbarView>().rows;
        let keys: Vec<(char, &str)> = rows.iter().map(|r| (r.key, r.name.as_str())).collect();
        assert_eq!(keys, vec![('1', "steel"), ('2', "burst"), ('4', "dear"), ('9', "bolt")], "slot order, and an empty slot has no row");
    }

    /// A load puts the saved bar back, marked, on an actor whose `Known` is
    /// empty until the next pass rebuilds it; the ability the content no
    /// longer grants leaves its slot then, and the rest keep theirs.
    #[test]
    fn a_loaded_bar_keeps_its_arrangement_once_known_is_rebuilt() {
        let mut stage = Stage::new_with((AbilitiesPlugin, HotbarViewPlugin), |app| {
            app.add_engine_effects();
            abilities(app);
        });
        let (bolt, burst, steel) = arm(&mut stage);
        let player = stage.player;
        let dear = stage.app.world().resource::<Abilities>().expect("dear");
        let mut saved = Hotbar::default();
        saved.0[8] = Some(Slotted::Ability(steel));
        saved.0[4] = Some(Slotted::Ability(bolt));
        saved.0[1] = Some(Slotted::Ability(dear));
        // What a load leaves: the arrangement, marked, over a fresh `Known`,
        // and content that no longer grants `dear`.
        stage.app.world_mut().entity_mut(player).insert((saved, HotbarLoaded, Known::new(), Grants(vec![bolt, burst, steel])));
        stage.tick();
        stage.tick();
        let bar = *stage.app.world().get::<Hotbar>(player).unwrap();
        assert_eq!(
            (bar.at(8), bar.at(4), bar.at(1)),
            (Some(Slotted::Ability(steel)), Some(Slotted::Ability(bolt)), None),
            "the arrangement, less what is no longer known"
        );
        assert_eq!(bar.at(0), Some(Slotted::Ability(burst)), "and what it never had takes the first empty slot");
        assert!(stage.app.world().get::<HotbarLoaded>(player).is_none(), "and the mark is spent");
    }

    /// A thing carried and slotted by hand, in a game with abilities.
    fn slotted_thing(stage: &mut Stage, thing: impl Bundle, at: usize) -> Entity {
        let (player, thing) = (stage.player, stage.app.world_mut().spawn((Item, thing)).id());
        stage.app.world_mut().get_mut::<Inventory>(player).expect("a bag").items.push(thing);
        stage.app.world_mut().get_mut::<Hotbar>(player).unwrap().slot(Slotted::Thing(thing), at);
        stage.tick();
        thing
    }

    fn thing_stage() -> Stage {
        let mut stage = Stage::new_with((AbilitiesPlugin, HotbarViewPlugin), |app| {
            app.add_engine_effects();
            abilities(app);
        });
        arm(&mut stage);
        stage
    }

    fn row_named(stage: &Stage, name: &str) -> Option<HotbarRow> {
        stage.app.world().resource::<HotbarView>().rows.iter().find(|r| r.name == name).cloned()
    }

    #[test]
    fn the_bar_shows_a_things_name_and_charges() {
        let mut stage = thing_stage();
        let wand = Consumable { left: 2, ..Consumable::new(3, WhenEmpty::Kept) };
        slotted_thing(&mut stage, (Name::new("wand"), wand), 5);
        assert_eq!(row_named(&stage, "wand"), Some(HotbarRow { key: '6', name: "wand".into(), cooling: 0, charges: Some((2, 3)) }));
        let abilities = stage.app.world().resource::<HotbarView>().rows.iter().filter(|r| r.charges.is_none()).count();
        assert_eq!(abilities, 4, "an ability has no charges");
    }

    #[test]
    fn an_unknown_thing_on_the_bar_shows_its_disguise_and_no_charges() {
        let mut stage = thing_stage();
        slotted_thing(&mut stage, (Name::new("teak rod"), Consumable::new(3, WhenEmpty::Kept), Unknown), 5);
        assert_eq!(row_named(&stage, "teak rod").map(|r| r.charges), Some(None), "named as it goes by, its charges withheld");
    }

    #[test]
    fn a_thing_learned_while_slotted_shows_its_true_name_and_charges() {
        let mut stage = thing_stage();
        let rod = slotted_thing(&mut stage, (Name::new("teak rod"), Consumable::new(3, WhenEmpty::Kept), Unknown), 5);
        stage.app.world_mut().entity_mut(rod).remove::<Unknown>().insert(Name::new("rod of sparks"));
        stage.tick();
        assert_eq!(row_named(&stage, "teak rod"), None, "the disguise is gone");
        assert_eq!(row_named(&stage, "rod of sparks").map(|r| (r.key, r.charges)), Some(('6', Some((3, 3)))), "with no re-slotting");
    }

    #[test]
    fn a_thing_row_shows_in_a_game_with_no_abilities_resource_when_the_bar_exists() {
        // No `AbilitiesPlugin`, so no `Abilities`, and a bar a game put there.
        let mut stage = Stage::new(HotbarViewPlugin);
        let player = stage.player;
        stage.app.world_mut().entity_mut(player).insert(Hotbar::default());
        slotted_thing(&mut stage, (Name::new("wand"), Consumable::new(3, WhenEmpty::Kept)), 0);
        assert_eq!(row_named(&stage, "wand").map(|r| r.charges), Some(Some((3, 3))));
    }

    #[test]
    fn a_single_charge_thing_on_the_bar_shows_no_charges_as_in_the_pack() {
        let mut stage = thing_stage();
        slotted_thing(&mut stage, (Name::new("potion"), Consumable::new(1, WhenEmpty::Destroyed)), 5);
        assert_eq!(row_named(&stage, "potion").map(|r| r.charges), Some(None), "one charge is the thing itself, and is not counted");
    }

    #[test]
    fn a_dropped_staff_leaves_the_bar_in_a_game_with_no_abilities() {
        let mut stage = Stage::new(HotbarViewPlugin);
        let player = stage.player;
        stage.app.world_mut().entity_mut(player).insert(Hotbar::default());
        let wand = slotted_thing(&mut stage, (Name::new("wand"), keeps_a_use(), Consumable::new(3, WhenEmpty::Kept)), 3);
        stage.tick();
        assert_eq!(row_named(&stage, "wand").map(|r| r.key), Some('4'), "slotted where it was put");
        stage.app.world_mut().get_mut::<Inventory>(player).unwrap().remove(wand);
        stage.tick();
        assert_eq!(row_named(&stage, "wand"), None, "dropped, it leaves its slot with no abilities plugin");
        assert_eq!(*stage.app.world().get::<Hotbar>(player).unwrap(), Hotbar::default());
    }

    /// A `use` trigger doing nothing, for a thing the bar may keep.
    fn keeps_a_use() -> atglyph_bevy::Triggers {
        atglyph_bevy::Triggers(vec![atglyph_bevy::Trigger {
            on: atglyph_bevy::TriggerKinds::USE,
            area: atglyph_rules::EffectArea::Here,
            fires: None,
            effects: std::sync::Arc::new(Default::default()),
            look: None,
            every: None,
            targeting: None,
            asks: None,
            struck: false,
        }])
    }

    #[test]
    fn a_staff_dropped_through_the_real_intent_leaves_its_slot() {
        let mut stage = Stage::new_with((AbilitiesPlugin, HotbarViewPlugin), |app| {
            app.add_engine_effects();
            abilities(app);
        });
        arm(&mut stage);
        let (player, staff) = (stage.player, stage.app.world_mut().spawn((Item, Name::new("staff"), keeps_a_use(), Consumable::new(3, WhenEmpty::Kept))).id());
        stage.app.world_mut().get_mut::<Inventory>(player).expect("a bag").items.push(staff);
        stage.tick();
        stage.tick();
        assert!(stage.app.world().get::<Hotbar>(player).unwrap().0.contains(&Some(Slotted::Thing(staff))), "the staff took a slot by itself");
        stage.app.world_mut().write_message(atglyph_bevy::Intent::new(player, atglyph_bevy::DropItem::all(staff)));
        stage.tick();
        stage.tick();
        assert!(!stage.app.world().get::<Inventory>(player).unwrap().contains(staff), "the staff was dropped");
        assert!(!stage.app.world().get::<Hotbar>(player).unwrap().0.contains(&Some(Slotted::Thing(staff))), "and its slot is empty");
    }
}
