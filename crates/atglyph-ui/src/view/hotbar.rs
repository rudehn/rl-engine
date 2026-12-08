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
    /// The ability's registered name.
    pub name: String,
    /// Hundredths of a step until it is ready, zero when it is.
    pub cooling: u32,
}

/// The player's hotbar, slot by slot.
#[derive(Resource, Debug, Default)]
pub struct HotbarView {
    /// The filled slots, in slot order.
    pub rows: Vec<HotbarRow>,
}

/// Keeps [`HotbarView`] current.
///
/// Empty in a game with no [`AbilitiesPlugin`], which has no
/// [`Abilities`] to name anything from.
pub struct HotbarViewPlugin;

impl Plugin for HotbarViewPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<HotbarView>().init_resource::<HotbarKeys>().add_systems(Update, collect_hotbar.in_set(crate::ViewSet::Collect));
    }

    fn finish(&self, app: &mut App) {
        app.depends_on::<crate::UiPlugin>("HotbarViewPlugin");
    }
}

/// Fills [`HotbarView`] from the player's bar.
pub(crate) fn collect_hotbar(
    mut view: ResMut<HotbarView>,
    abilities: Option<Res<Abilities>>,
    keys: Res<HotbarKeys>,
    turns: Res<Turns>,
    player: Query<(&Hotbar, Option<&Cooldowns>), With<Player>>,
) {
    view.rows.clear();
    let (Some(abilities), Ok((bar, cooldowns))) = (abilities.as_deref(), player.single()) else { return };
    let now = turns.now();
    for (slot, ability) in bar.0.iter().enumerate() {
        // A slotted thing is not drawn yet.
        let Some(Slotted::Ability(ability)) = *ability else { continue };
        let ready_at = cooldowns.map(|c| c.ready_at(ability)).unwrap_or(0);
        view.rows.push(HotbarRow { key: keys.glyph(slot), name: abilities.get(ability).name.clone(), cooling: ready_at.saturating_sub(now) });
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
}
