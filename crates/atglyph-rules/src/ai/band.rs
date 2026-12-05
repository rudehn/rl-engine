//! How far from its foes a mind wants to stand.
//!
//! A mind's tactics are given numbers, a distance a skirmisher keeps, the
//! one cell a brawler stands at, a share of health it runs at. Nothing
//! else about the mind says what distance it wants, so it is read from
//! those: a [`Wants`] is what a brain states, and [`Wanted`] is what that
//! comes to this turn, once its health is known.
//!
//! No tactic changes how it moves for this. The band is read from the
//! numbers the tactics already walk by, so walking and scoring cannot
//! disagree.

use crate::ai::Wits;

/// A range of distances, in cells, as the crow flies: `near` to `far`
/// inclusive.
///
/// `near <= far`, and `far` may be `i32::MAX` for no farther than the mind
/// can get.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Band {
    /// The nearest it wants a foe to be.
    pub near: i32,
    /// The farthest it wants a foe to be.
    pub far: i32,
}

/// What distance from its foes a mind wants this turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Wanted {
    /// Its foes inside the band.
    Within(Band),
    /// As far from its foes as it can get: it is running.
    Away,
    /// No distance in particular.
    #[default]
    Anywhere,
}

/// What a brain states of the distance it wants, before this turn's health
/// is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Wants {
    /// The band its first tactic with one states.
    pub band: Option<Band>,
    /// The percentage of health at or under which it runs, from its first
    /// tactic that runs.
    pub flees_at: Option<i32>,
}

impl Wants {
    /// These wants, each field the first that is set: this one's, or else
    /// `later`'s.
    pub fn then(self, later: Wants) -> Wants {
        Wants { band: self.band.or(later.band), flees_at: self.flees_at.or(later.flees_at) }
    }

    /// What is wanted now, for a mind of `wits` at `hp_pct` percent of
    /// health, `None` when it has no health.
    ///
    /// `Away` when it has a flight, the wits to flee and health at or under
    /// it; else its band; else anywhere.
    pub fn now(&self, wits: Wits, hp_pct: Option<i32>) -> Wanted {
        let running = self.flees_at.zip(hp_pct).is_some_and(|(at, hp)| hp <= at);
        if running && wits.has(Wits::FLEES) { Wanted::Away } else { self.band.map_or(Wanted::Anywhere, Wanted::Within) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: Band = Band { near: 1, far: 1 };

    #[test]
    fn a_mind_wants_away_at_or_under_its_flight() {
        let wants = Wants { band: Some(ONE), flees_at: Some(30) };
        assert_eq!(wants.now(Wits::ANIMAL, Some(30)), Wanted::Away);
        assert_eq!(wants.now(Wits::ANIMAL, Some(31)), Wanted::Within(ONE));
        assert_eq!(wants.now(Wits::MINDLESS, Some(10)), Wanted::Within(ONE), "a mindless thing fights on");
        assert_eq!(wants.now(Wits::ANIMAL, None), Wanted::Within(ONE), "with no health there is nothing to run from");
    }

    #[test]
    fn a_mind_with_no_band_wants_anywhere() {
        assert_eq!(Wants::default().now(Wits::ANIMAL, Some(100)), Wanted::Anywhere);
        assert_eq!(Wants { band: None, flees_at: Some(30) }.now(Wits::ANIMAL, Some(50)), Wanted::Anywhere);
    }

    #[test]
    fn the_first_set_field_wins_when_wants_are_joined() {
        let (a, b) = (Band { near: 3, far: 6 }, ONE);
        let first = Wants { band: Some(a), flees_at: None };
        let later = Wants { band: Some(b), flees_at: Some(20) };
        assert_eq!(first.then(later), Wants { band: Some(a), flees_at: Some(20) });
    }
}
