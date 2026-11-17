//! The hotbar: nine slots an actor's abilities sit in, so the one it
//! reaches for most is a key away and not a menu.
//!
//! [`Known`] says what an actor can do; a [`Hotbar`] says where each thing
//! is kept. Nothing here is a rule: a slot only names an ability, and using
//! it is the same [`Use`](crate::ability::Use) path a menu row takes, so a
//! cooldown or a cost refuses it in the same words.
//!
//! The bar is kept filled. What an actor comes to know takes the first empty
//! slot and what it no longer knows leaves its slot, so a game never moves an
//! ability onto the bar by hand, and a player only ever re-arranges it.
//! An ability slotted out of the way by another leaves its slot like any
//! other, and takes the first empty one the next time the bar is kept; on a
//! bar with no room it is simply off it, and one `slot` away from being back.

use bevy::prelude::*;

use crate::ability::Known;
use atglyph_rules::ability::AbilityId;

/// How many slots a hotbar has.
pub const SLOTS: usize = 9;

/// Where an actor keeps the abilities it reaches for.
///
/// On the actor, beside [`Known`]; [`Player`](crate::components::Player)
/// is given one, and a companion that should arrange its own is given one
/// by the game.
#[derive(Component, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Hotbar(pub [Option<AbilityId>; SLOTS]);

impl Hotbar {
    /// Puts `ability` in slot `at`.
    ///
    /// An ability already in another slot swaps with whatever `at` held, so
    /// moving one never loses another. Otherwise it replaces what was at
    /// `at`, which is returned: it has left the bar.
    ///
    /// # Panics
    /// Panics when `at` is not below [`SLOTS`].
    pub fn slot(&mut self, ability: AbilityId, at: usize) -> Option<AbilityId> {
        assert!(at < SLOTS, "a hotbar has {SLOTS} slots, not a slot {at}");
        let from = self.0.iter().position(|slot| *slot == Some(ability));
        match from {
            Some(from) if from == at => None,
            Some(from) => {
                self.0.swap(from, at);
                None
            }
            None => self.0[at].replace(ability),
        }
    }

    /// Keeps the bar to what is `known`: a slotted ability no longer known
    /// leaves its slot, and a known one in no slot takes the first empty
    /// one, in the order given. One that finds no room stays off the bar.
    pub fn fill(&mut self, known: &[AbilityId]) {
        for slot in &mut self.0 {
            if slot.is_some_and(|ability| !known.contains(&ability)) {
                *slot = None;
            }
        }
        for ability in known {
            if self.0.contains(&Some(*ability)) {
                continue;
            }
            match self.0.iter_mut().find(|slot| slot.is_none()) {
                Some(empty) => *empty = Some(*ability),
                None => break,
            }
        }
    }

    /// What is in slot `i`. Nothing past the last slot.
    pub fn at(&self, i: usize) -> Option<AbilityId> {
        self.0.get(i).copied().flatten()
    }
}

/// A bar whose abilities or whose slots changed.
type Stale = Or<(Changed<Known>, Changed<Hotbar>)>;

/// Keeps every [`Hotbar`] to what its actor [`Known`].
///
/// Only when one of the two changed, and only writing when the bar would
/// differ, so it does not wake itself, and not at all while nothing is yet
/// known.
pub(crate) fn keep_hotbars_filled(mut actors: Query<(&Known, &mut Hotbar), Stale>) {
    for (known, mut hotbar) in &mut actors {
        // Nothing known is not an actor that forgot everything but one whose
        // `Known` has not been built yet, as when a save was just loaded: its
        // bar is left as it is until there is something to keep it to.
        if known.is_empty() {
            continue;
        }
        let known: Vec<AbilityId> = known.iter().collect();
        let mut kept = *hotbar;
        kept.fill(&known);
        if kept != *hotbar {
            *hotbar = kept;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u32) -> AbilityId {
        AbilityId::from_raw(n)
    }

    #[test]
    fn a_bar_is_left_alone_until_something_is_known() {
        let mut app = App::new();
        app.add_systems(Update, keep_hotbars_filled);
        let mut bar = Hotbar::default();
        bar.slot(id(4), 6);
        let actor = app.world_mut().spawn((Known::new(), bar)).id();
        app.update();
        assert_eq!(app.world().get::<Hotbar>(actor), Some(&bar), "a bar loaded before its actor's abilities are built keeps its slots");
    }

    #[test]
    fn slotting_an_ability_already_on_the_bar_swaps_the_two() {
        let mut bar = Hotbar::default();
        bar.fill(&[id(1), id(2), id(3)]);
        assert_eq!(bar.slot(id(1), 2), None, "nothing leaves a swap");
        assert_eq!((bar.at(0), bar.at(1), bar.at(2)), (Some(id(3)), Some(id(2)), Some(id(1))));
        assert_eq!(bar.slot(id(1), 5), None);
        assert_eq!((bar.at(2), bar.at(5)), (None, Some(id(1))), "into an empty slot, it moves and leaves its own empty");
        assert_eq!(bar.slot(id(1), 5), None, "onto its own slot, nothing changes");
        assert_eq!(bar.at(5), Some(id(1)));
    }

    #[test]
    fn slotting_over_another_puts_that_one_out() {
        let mut bar = Hotbar::default();
        bar.fill(&[id(1), id(2)]);
        assert_eq!(bar.slot(id(9), 0), Some(id(1)), "the one it replaced is put out");
        assert_eq!((bar.at(0), bar.at(1)), (Some(id(9)), Some(id(2))));
        assert!(!bar.0.contains(&Some(id(1))), "and is nowhere on the bar");
        assert_eq!(bar.slot(id(8), 4), None, "an empty slot puts nothing out");
    }

    #[test]
    fn a_newly_known_ability_takes_the_first_empty_slot() {
        let mut bar = Hotbar::default();
        bar.fill(&[id(1), id(2)]);
        bar.slot(id(1), 3);
        bar.fill(&[id(1), id(2), id(7)]);
        assert_eq!((bar.at(0), bar.at(1), bar.at(2), bar.at(3)), (Some(id(7)), Some(id(2)), None, Some(id(1))), "the first empty slot, not the last");
        bar.fill(&[id(2), id(7)]);
        assert_eq!((bar.at(3), bar.at(0)), (None, Some(id(7))), "one forgotten leaves its slot");
        let many: Vec<AbilityId> = (0..12).map(id).collect();
        bar.fill(&many);
        assert_eq!(bar.0.iter().flatten().count(), 9, "a full bar leaves the rest off it");
    }
}
