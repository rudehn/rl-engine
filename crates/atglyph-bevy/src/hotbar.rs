//! The hotbar: nine slots an actor's abilities sit in, so the one it
//! reaches for most is a key away and not a menu.
//!
//! [`Known`] says what an actor can do; a [`Hotbar`] says where each thing
//! is kept. Nothing here is a rule: a slot only names an ability, or a thing
//! the actor carries, and using an ability is the same
//! [`Use`](crate::ability::Use) path a menu row takes, so a cooldown or a
//! cost refuses it in the same words. A slotted thing stays the thing's own:
//! it is never in [`Known`], and its use is its own `use` trigger.
//!
//! The bar is kept filled. What an actor comes to know takes the first empty
//! slot and what it no longer knows leaves its slot, so a game never moves an
//! ability onto the bar by hand, and a player only ever re-arranges it.
//! An ability slotted out of the way by another leaves its slot like any
//! other, and takes the first empty one the next time the bar is kept; on a
//! bar with no room it is simply off it, and one `slot` away from being back.
//!
//! A carried thing whose use keeps it (a `use` trigger and a [`Consumable`]
//! that is [`WhenEmpty::Kept`], a staff or a wand) takes the first empty slot
//! when it comes into the bag, unless [`HotbarRules`] turns that off, and any
//! thing leaves its slot when it leaves the bag. A thing slotted by hand
//! stays where it was put while it is carried.

use bevy::prelude::*;

use crate::ability::Known;
use crate::consumable::Consumable;
use crate::effects::{TriggerKinds, Triggers};
use crate::items::Inventory;
use atglyph_rules::ability::AbilityId;
use atglyph_rules::parts::WhenEmpty;

/// Marks a [`Hotbar`] a load has just put back, before its actor's [`Known`] has
/// been rebuilt from what it is.
///
/// A save keeps the arrangement but not `Known`, which is rebuilt every pass,
/// so until the first rebuild `Known` says nothing about what the actor can
/// do and a bar kept to it would be emptied. The load inserts this beside the
/// bar, the bar is left as it is while it stands, and the rebuild takes it off
/// and lets the bar be kept to what is then known.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct HotbarLoaded;

/// How many slots a hotbar has.
pub const SLOTS: usize = 9;

/// What a hotbar slot holds: an ability the actor knows, or a thing it carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slotted {
    /// An ability, used as a menu row uses it.
    Ability(AbilityId),
    /// A carried thing, used by its own `use` trigger. It is never in
    /// [`Known`].
    Thing(Entity),
}

/// Whether a bar fills itself with the things whose use keeps them.
///
/// A resource a game sets; on, which is the default, a carried thing with a
/// `use` trigger and a [`Consumable`] that is [`WhenEmpty::Kept`] takes the
/// first empty slot when it comes into the bag.
///
/// A thing not yet known ([`Unknown`](crate::items::Unknown)) with a kept use
/// fills the bar like any other, so a game whose reusable things and
/// single-use things share one look leaks the difference through which of
/// them took a slot.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct HotbarRules {
    /// Whether a carried thing whose use keeps it takes the first empty slot.
    pub fill_with_kept_uses: bool,
}

impl Default for HotbarRules {
    fn default() -> Self {
        Self { fill_with_kept_uses: true }
    }
}

/// Where an actor keeps the abilities and things it reaches for.
///
/// On the actor, beside [`Known`]; [`Player`](crate::components::Player)
/// is given one, and a companion that should arrange its own is given one
/// by the game.
#[derive(Component, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Hotbar(pub [Option<Slotted>; SLOTS]);

impl Hotbar {
    /// Puts `what` in slot `at`.
    ///
    /// Something already in another slot swaps with whatever `at` held, so
    /// moving one never loses another. Otherwise it replaces what was at
    /// `at`, which is returned: it has left the bar.
    ///
    /// # Panics
    /// Panics when `at` is not below [`SLOTS`].
    pub fn slot(&mut self, what: Slotted, at: usize) -> Option<Slotted> {
        assert!(at < SLOTS, "a hotbar has {SLOTS} slots, not a slot {at}");
        let from = self.0.iter().position(|slot| *slot == Some(what));
        match from {
            Some(from) if from == at => None,
            Some(from) => {
                self.0.swap(from, at);
                None
            }
            None => self.0[at].replace(what),
        }
    }

    /// Keeps the bar to what is `known`: a slotted ability no longer known
    /// leaves its slot, and a known one in no slot takes the first empty
    /// one, in the order given. One that finds no room stays off the bar.
    /// A slotted thing is left as it is.
    pub fn fill(&mut self, known: &[AbilityId]) {
        for slot in &mut self.0 {
            if matches!(slot, Some(Slotted::Ability(ability)) if !known.contains(ability)) {
                *slot = None;
            }
        }
        for ability in known {
            if self.0.contains(&Some(Slotted::Ability(*ability))) {
                continue;
            }
            match self.0.iter_mut().find(|slot| slot.is_none()) {
                Some(empty) => *empty = Some(Slotted::Ability(*ability)),
                None => break,
            }
        }
    }

    /// Keeps the bar's things to what is `carried`: a slotted thing not
    /// carried leaves its slot, and each carried thing that is `kept` and in
    /// no slot takes the first empty one, in the order carried. One that
    /// finds no room stays off the bar. Abilities are left as they are.
    pub fn fill_things(&mut self, carried: &[Entity], kept: impl Fn(Entity) -> bool) {
        for slot in &mut self.0 {
            if matches!(slot, Some(Slotted::Thing(thing)) if !carried.contains(thing)) {
                *slot = None;
            }
        }
        for thing in carried {
            if !kept(*thing) || self.0.contains(&Some(Slotted::Thing(*thing))) {
                continue;
            }
            match self.0.iter_mut().find(|slot| slot.is_none()) {
                Some(empty) => *empty = Some(Slotted::Thing(*thing)),
                None => break,
            }
        }
    }

    /// What is in slot `i`. Nothing past the last slot.
    pub fn at(&self, i: usize) -> Option<Slotted> {
        self.0.get(i).copied().flatten()
    }
}

/// Marks that the bar-keeping system is already registered.
#[derive(Resource)]
struct HotbarKept;

/// Registers [`HotbarRules`] and the system that keeps every [`Hotbar`] to
/// what its actor knows and carries, once however many plugins ask.
///
/// [`AbilitiesPlugin`](crate::ability::AbilitiesPlugin) calls it, and so does
/// anything else that draws or reads a bar, so a game with things on a bar
/// and no abilities still has a dropped thing leave its slot.
pub fn keep_hotbars(app: &mut App) {
    app.init_resource::<HotbarRules>();
    if app.world().contains_resource::<HotbarKept>() {
        return;
    }
    app.insert_resource(HotbarKept);
    app.add_systems(Update, keep_hotbars_filled.before(crate::plugin::EngineSet::Input).after(crate::props::PropSet::Fill));
}

/// A bar whose abilities, whose bag or whose slots changed, and which a load
/// is not still waiting to have `Known` rebuilt under.
type Stale = (Or<(Changed<Known>, Changed<Hotbar>, Changed<Inventory>)>, Without<HotbarLoaded>);

/// Keeps every [`Hotbar`] to what its actor [`Known`] and carries.
///
/// Only when one of the three changed, and only writing when the bar would
/// differ, so it does not wake itself, and not for a bar marked
/// [`HotbarLoaded`]. An actor with no [`Known`] knows no ability, so its
/// ability slots are emptied, and one with no [`Inventory`] carries nothing,
/// so its thing slots are emptied.
pub(crate) fn keep_hotbars_filled(
    rules: Res<HotbarRules>,
    things: Query<(Option<&Triggers>, Option<&Consumable>)>,
    mut actors: Query<(Option<&Known>, Option<&Inventory>, &mut Hotbar), Stale>,
) {
    let keeps_use = |thing: Entity| {
        let Ok((triggers, consumable)) = things.get(thing) else { return false };
        triggers.is_some_and(|t| t.on(TriggerKinds::USE).next().is_some()) && consumable.is_some_and(|c| c.when_empty == WhenEmpty::Kept)
    };
    for (known, bag, mut hotbar) in &mut actors {
        let known: Vec<AbilityId> = known.map_or_else(Vec::new, |known| known.iter().collect());
        let carried: &[Entity] = bag.map_or(&[], |bag| &bag.items);
        let mut kept = *hotbar;
        kept.fill(&known);
        kept.fill_things(carried, |thing| rules.fill_with_kept_uses && keeps_use(thing));
        if kept != *hotbar {
            *hotbar = kept;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::effects::Trigger;
    use atglyph_rules::EffectArea;
    use std::sync::Arc;

    fn id(n: u32) -> AbilityId {
        AbilityId::from_raw(n)
    }

    fn ab(n: u32) -> Option<Slotted> {
        Some(Slotted::Ability(id(n)))
    }

    fn rig() -> App {
        let mut app = App::new();
        app.init_resource::<HotbarRules>();
        app.add_systems(Update, keep_hotbars_filled);
        app
    }

    fn use_trigger() -> Triggers {
        Triggers(vec![Trigger {
            on: TriggerKinds::USE,
            area: EffectArea::Here,
            fires: None,
            effects: Arc::new(Default::default()),
            look: None,
            every: None,
            targeting: None,
            asks: None,
            struck: false,
        }])
    }

    fn staff(app: &mut App) -> Entity {
        app.world_mut().spawn((use_trigger(), Consumable::new(3, WhenEmpty::Kept))).id()
    }

    fn potion(app: &mut App) -> Entity {
        app.world_mut().spawn((use_trigger(), Consumable::new(1, WhenEmpty::Destroyed))).id()
    }

    fn carry(app: &mut App, actor: Entity, thing: Entity) {
        app.world_mut().get_mut::<Inventory>(actor).unwrap().items.push(thing);
    }

    fn bar(app: &App, actor: Entity) -> Hotbar {
        *app.world().get::<Hotbar>(actor).unwrap()
    }

    fn actor(app: &mut App) -> Entity {
        app.world_mut().spawn((Known::new(), Inventory::default(), Hotbar::default())).id()
    }

    #[test]
    fn a_loaded_bar_is_left_alone_until_known_is_rebuilt() {
        let mut app = rig();
        let mut known = Known::new();
        known.learn(id(1));
        let mut bar = Hotbar::default();
        bar.slot(Slotted::Ability(id(4)), 6);
        let actor = app.world_mut().spawn((known, bar, HotbarLoaded)).id();
        app.update();
        assert_eq!(app.world().get::<Hotbar>(actor), Some(&bar), "marked, the bar keeps its slots whatever Known says yet");
        app.world_mut().entity_mut(actor).remove::<HotbarLoaded>();
        app.world_mut().get_mut::<Known>(actor).unwrap().learn(id(1));
        app.update();
        let bar = app.world().get::<Hotbar>(actor).unwrap();
        assert_eq!((bar.at(6), bar.at(0)), (None, ab(1)), "once rebuilt it is kept to what is known");
    }

    #[test]
    fn forgetting_the_last_ability_empties_its_slot() {
        let mut app = rig();
        let mut known = Known::new();
        known.learn(id(3));
        let actor = app.world_mut().spawn((known, Hotbar::default())).id();
        app.update();
        assert_eq!(app.world().get::<Hotbar>(actor).unwrap().at(0), ab(3));
        app.world_mut().get_mut::<Known>(actor).unwrap().clear();
        app.update();
        assert_eq!(app.world().get::<Hotbar>(actor).unwrap().at(0), None, "what is forgotten leaves its slot, the last one too");
    }

    #[test]
    fn slotting_an_ability_already_on_the_bar_swaps_the_two() {
        let mut bar = Hotbar::default();
        bar.fill(&[id(1), id(2), id(3)]);
        assert_eq!(bar.slot(Slotted::Ability(id(1)), 2), None, "nothing leaves a swap");
        assert_eq!((bar.at(0), bar.at(1), bar.at(2)), (ab(3), ab(2), ab(1)));
        assert_eq!(bar.slot(Slotted::Ability(id(1)), 5), None);
        assert_eq!((bar.at(2), bar.at(5)), (None, ab(1)), "into an empty slot, it moves and leaves its own empty");
        assert_eq!(bar.slot(Slotted::Ability(id(1)), 5), None, "onto its own slot, nothing changes");
        assert_eq!(bar.at(5), ab(1));
    }

    #[test]
    fn slotting_over_another_puts_that_one_out() {
        let mut bar = Hotbar::default();
        bar.fill(&[id(1), id(2)]);
        assert_eq!(bar.slot(Slotted::Ability(id(9)), 0), ab(1), "the one it replaced is put out");
        assert_eq!((bar.at(0), bar.at(1)), (ab(9), ab(2)));
        assert!(!bar.0.contains(&ab(1)), "and is nowhere on the bar");
        assert_eq!(bar.slot(Slotted::Ability(id(8)), 4), None, "an empty slot puts nothing out");
    }

    #[test]
    fn a_newly_known_ability_takes_the_first_empty_slot() {
        let mut bar = Hotbar::default();
        bar.fill(&[id(1), id(2)]);
        bar.slot(Slotted::Ability(id(1)), 3);
        bar.fill(&[id(1), id(2), id(7)]);
        assert_eq!((bar.at(0), bar.at(1), bar.at(2), bar.at(3)), (ab(7), ab(2), None, ab(1)), "the first empty slot, not the last");
        bar.fill(&[id(2), id(7)]);
        assert_eq!((bar.at(3), bar.at(0)), (None, ab(7)), "one forgotten leaves its slot");
        let many: Vec<AbilityId> = (0..12).map(id).collect();
        bar.fill(&many);
        assert_eq!(bar.0.iter().flatten().count(), 9, "a full bar leaves the rest off it");
    }

    #[test]
    fn a_staff_picked_up_takes_the_first_empty_slot_and_leaves_it_when_dropped() {
        let mut app = rig();
        let hero = actor(&mut app);
        let staff = staff(&mut app);
        carry(&mut app, hero, staff);
        app.update();
        assert_eq!(bar(&app, hero).at(0), Some(Slotted::Thing(staff)), "a kept use takes the first empty slot");
        app.world_mut().get_mut::<Inventory>(hero).unwrap().remove(staff);
        app.update();
        assert_eq!(bar(&app, hero).at(0), None, "dropped, it leaves its slot");
    }

    #[test]
    fn a_potion_picked_up_takes_no_slot() {
        let mut app = rig();
        let hero = actor(&mut app);
        let potion = potion(&mut app);
        carry(&mut app, hero, potion);
        app.update();
        assert_eq!(bar(&app, hero), Hotbar::default(), "a use that spends the thing is not kept");
    }

    #[test]
    fn with_filling_off_a_picked_up_staff_takes_no_slot() {
        let mut app = rig();
        app.insert_resource(HotbarRules { fill_with_kept_uses: false });
        let hero = actor(&mut app);
        let staff = staff(&mut app);
        carry(&mut app, hero, staff);
        app.update();
        assert_eq!(bar(&app, hero), Hotbar::default());
    }

    #[test]
    fn a_slotted_thing_used_up_leaves_its_slot_empty() {
        let mut app = rig();
        let hero = actor(&mut app);
        let potion = potion(&mut app);
        carry(&mut app, hero, potion);
        app.world_mut().get_mut::<Hotbar>(hero).unwrap().slot(Slotted::Thing(potion), 4);
        app.update();
        assert_eq!(bar(&app, hero).at(4), Some(Slotted::Thing(potion)), "slotted by hand, it stays while carried");
        app.world_mut().get_mut::<Inventory>(hero).unwrap().remove(potion);
        app.update();
        assert_eq!(bar(&app, hero).at(4), None, "drunk to nothing, its slot is empty");
    }

    #[test]
    fn a_full_bar_leaves_a_picked_up_staff_unslotted() {
        let mut app = rig();
        let hero = actor(&mut app);
        let mut known = Known::new();
        for n in 0..9 {
            known.learn(id(n));
        }
        app.world_mut().entity_mut(hero).insert(known);
        let staff = staff(&mut app);
        carry(&mut app, hero, staff);
        app.update();
        let bar = bar(&app, hero);
        assert!(!bar.0.contains(&Some(Slotted::Thing(staff))), "no room, it stays off the bar");
        assert_eq!(bar.0.iter().flatten().count(), 9);
    }

    #[test]
    fn a_thing_moved_by_hand_keeps_its_slot_as_the_bag_changes() {
        let mut app = rig();
        let hero = actor(&mut app);
        let staff = staff(&mut app);
        carry(&mut app, hero, staff);
        app.update();
        app.world_mut().get_mut::<Hotbar>(hero).unwrap().slot(Slotted::Thing(staff), 6);
        let other = self::staff(&mut app);
        carry(&mut app, hero, other);
        app.update();
        let bar = bar(&app, hero);
        assert_eq!(
            (bar.at(6), bar.at(0)),
            (Some(Slotted::Thing(staff)), Some(Slotted::Thing(other))),
            "moved, it stays put and the new one takes the first empty"
        );
        app.update();
        assert_eq!(self::bar(&app, hero), bar, "and a quiet pass changes nothing");
    }

    #[test]
    fn abilities_still_fill_and_leave_as_known_changes() {
        let mut app = rig();
        let hero = actor(&mut app);
        app.world_mut().get_mut::<Known>(hero).unwrap().learn(id(2));
        app.update();
        assert_eq!(bar(&app, hero).at(0), ab(2));
        app.world_mut().get_mut::<Known>(hero).unwrap().clear();
        app.update();
        assert_eq!(bar(&app, hero).at(0), None);
    }
}
