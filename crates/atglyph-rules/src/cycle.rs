//! A cycle: a rhythm of on and off phases, each as long as a roll of dice,
//! that anything standing on a map may run on, a tile that vents a gas
//! among them.
//!
//! Each cycle is its on phase and then its off phase, each at least one
//! turn, rolled afresh for every cycle, and for the last [`Cycle::warns`]
//! turns of an off phase, all of it if it is shorter, the cycle is in
//! [`CycleState::Warning`], so a rhythm that can hurt can be read and a
//! crossing timed. Cycle 0 begins some turns before turn 0, a roll of
//! `1d(on + off) - 1` over its own two phases, so at turn 0 a cell may be
//! anywhere in its first cycle, and about the share of turns a cycle spends
//! on is already on when a floor is first entered.
//!
//! Where a cycle stands on a turn is a pure function of the turn and of
//! `roll`, which the caller hashes from the run's seed, the place, the cell,
//! the cycle's number and which roll it is, so nothing of it goes into a
//! save, two cells under one cycle run out of step, and a floor left and
//! come back to is simply further along. Nothing here draws from a stream.
//!
//! It is found by walking: from cycle 0, or from a [`CycleCursor`] an
//! earlier answer gave, cycle after cycle until the one holding the turn.
//! A caller stepping turn by turn keeps the cursor of the turn before, so
//! each answer walks at most a cycle, and one that keeps none walks from
//! the start and answers the same. A cursor past the turn asked about is
//! ignored and the walk starts again, since a walk only goes forward.
//!
//! ```
//! use atglyph_core::DiceRoll;
//! use atglyph_rules::cycle::{Cycle, CycleCursor, CycleState};
//!
//! // On for two turns and off for five, warning for the last two of them.
//! let cycle = Cycle { on: DiceRoll::flat(2), off: DiceRoll::flat(5), warns: 2 };
//! // Every die at its least, so cycle 0's offset, `1d7 - 1`, is nothing and
//! // it begins at turn 0. A real caller hashes each roll from the run's
//! // seed, the place, the cell, the cycle's number and `which`: 0 for the
//! // on phase, 1 for the off phase and 2 for the first cycle's offset.
//! let roll = |dice: DiceRoll, _cycle: u64, _which: u64| dice.min();
//! let states: Vec<CycleState> = (0..9).map(|turn| cycle.state_at(turn, None, roll).0).collect();
//! use CycleState::{Off, On, Warning};
//! assert_eq!(states, [On, On, Off, Off, Off, Warning, Warning, On, On]);
//!
//! // Turn 100 is in the off phase of cycle 14, which began at turn 98, and
//! // a walk on from there answers as one from the start does.
//! let (state, cursor) = cycle.state_at(100, None, roll);
//! assert_eq!((state, cursor), (Off, CycleCursor { cycle: 14, began: 98 }));
//! assert_eq!(cycle.state_at(103, Some(cursor), roll), cycle.state_at(103, None, roll));
//! ```

use atglyph_core::DiceRoll;
use serde::Deserialize;

/// A rhythm of on and off phases, as a content file writes it:
/// `(on: "2d4", off: "2d10+9", warns: 2)`, `warns` 0 when left out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cycle {
    /// How many whole turns each on phase lasts, rolled for each cycle.
    pub on: DiceRoll,
    /// How many whole turns each off phase lasts, rolled for each cycle.
    pub off: DiceRoll,
    /// How many whole turns at the end of each off phase warn of the on
    /// phase coming.
    #[serde(default)]
    pub warns: u32,
}

/// Where a cycle stands on a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CycleState {
    /// In its off phase, with the on phase not yet near.
    Off,
    /// In the last [`Cycle::warns`] turns of its off phase.
    Warning,
    /// In its on phase.
    On,
}

/// How far a walk of a cycle got: which cycle held the turn it was asked
/// about, and the turn that cycle began on, before turn 0 for cycle 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CycleCursor {
    /// The cycle's number, from 0.
    pub cycle: u64,
    /// The turn its on phase began.
    pub began: i64,
}

// Which of a cycle's rolls `roll` is asked for.
const ON: u64 = 0;
const OFF: u64 = 1;
const OFFSET: u64 = 2;

impl Cycle {
    /// Where the cycle stands on `turn`, and the cursor to walk on from
    /// next time: walked from `from` when it is at or before `turn`, from
    /// cycle 0 otherwise.
    ///
    /// `roll(dice, cycle, which)` rolls `dice` for cycle number `cycle`,
    /// `which` being 0 for its on phase, 1 for its off phase and 2 for the
    /// offset cycle 0 begins at; asked again with the same arguments it must
    /// answer the same, or the cycle has no one rhythm to find. A phase
    /// rolled below one turn lasts one.
    pub fn state_at(&self, turn: u64, from: Option<CycleCursor>, roll: impl Fn(DiceRoll, u64, u64) -> i32) -> (CycleState, CycleCursor) {
        let turn = i64::try_from(turn).unwrap_or(i64::MAX);
        let phases = |cycle: u64| (i64::from(roll(self.on, cycle, ON).max(1)), i64::from(roll(self.off, cycle, OFF).max(1)));
        let mut at = match from {
            Some(cursor) if cursor.began <= turn => cursor,
            _ => {
                let (on, off) = phases(0);
                let sides = u32::try_from(on + off).unwrap_or(u32::MAX);
                let offset = i64::from(roll(DiceRoll::new(1, sides), 0, OFFSET) - 1).clamp(0, on + off - 1);
                CycleCursor { cycle: 0, began: -offset }
            }
        };
        loop {
            let (on, off) = phases(at.cycle);
            let into = turn - at.began;
            if into < on + off {
                let state = if into < on {
                    CycleState::On
                } else if on + off - into <= i64::from(self.warns) {
                    CycleState::Warning
                } else {
                    CycleState::Off
                };
                return (state, at);
            }
            at = CycleCursor { cycle: at.cycle + 1, began: at.began + on + off };
        }
    }

    /// What a content file is refused for: a phase whose dice could come
    /// to less than one turn, each named as the file writes it.
    pub(crate) fn problems(&self) -> Vec<String> {
        [("on", self.on), ("off", self.off)]
            .into_iter()
            .filter(|(_, dice)| DiceRoll::min(*dice) < 1)
            .map(|(phase, dice)| format!("`{phase}` lasts {dice} turns, which could come to less than one"))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use atglyph_core::DiceRoll;
    use atglyph_core::seed::position_hash;
    use rand::SeedableRng;
    use rand::rngs::StdRng;

    /// The design's cycle: on for `2d4` turns, off for `2d10+9`, warning
    /// for the last two of them.
    fn design() -> Cycle {
        Cycle { on: "2d4".parse().unwrap(), off: "2d10+9".parse().unwrap(), warns: 2 }
    }

    /// Rolls hashed from `salt`, the cycle's number and which roll it is,
    /// as a caller hashes them from the run's seed and the cell.
    fn hashed(salt: u64) -> impl Fn(DiceRoll, u64, u64) -> i32 {
        move |dice, cycle, which| dice.roll(&mut StdRng::seed_from_u64(position_hash(salt, cycle as i32, which as i32)))
    }

    /// The states of `cycle` over `turns`, walked on from each turn's
    /// cursor as a caller stepping turn by turn walks.
    fn walk(cycle: &Cycle, turns: std::ops::Range<u64>, roll: impl Fn(DiceRoll, u64, u64) -> i32) -> Vec<CycleState> {
        let mut from = None;
        turns
            .map(|t| {
                let (state, cursor) = cycle.state_at(t, from, &roll);
                from = Some(cursor);
                state
            })
            .collect()
    }

    /// Each run of one state and how long it lasted, on or not, the first
    /// cut short by the offset and the last by the end of the walk left
    /// out.
    fn runs(states: &[CycleState]) -> Vec<(bool, u64)> {
        let mut runs: Vec<(bool, u64)> = Vec::new();
        for on in states.iter().map(|s| *s == CycleState::On) {
            match runs.last_mut() {
                Some((was, n)) if *was == on => *n += 1,
                _ => runs.push((on, 1)),
            }
        }
        runs[1..runs.len() - 1].to_vec()
    }

    #[test]
    fn every_on_and_off_phase_falls_inside_its_dice() {
        let states = walk(&design(), 0..60_000, hashed(1));
        let runs = runs(&states);
        let (on, off): (Vec<_>, Vec<_>) = runs.iter().partition(|(on, _)| *on);
        assert!(on.len() >= 2_000, "{} cycles walked", on.len());
        assert!(on.iter().all(|(_, n)| (2..=8).contains(n)), "an on phase of 2d4: {on:?}");
        assert!(off.iter().all(|(_, n)| (11..=29).contains(n)), "an off phase of 2d10+9: {off:?}");
        let ends = |phases: &[(bool, u64)]| (phases.iter().map(|(_, n)| *n).min().unwrap(), phases.iter().map(|(_, n)| *n).max().unwrap());
        assert_eq!((ends(&on), ends(&off)), ((2, 8), (11, 29)), "and both reach each end of their dice");
    }

    #[test]
    fn a_cycle_warns_for_exactly_its_warning_turns_before_every_on_phase() {
        use CycleState::{Off, On, Warning};
        let states = walk(&design(), 0..5_000, hashed(2));
        let starts: Vec<usize> = (1..states.len()).filter(|&i| states[i] == On && states[i - 1] != On).collect();
        assert!(starts.len() > 100, "{} on phases", starts.len());
        for &i in &starts[1..] {
            assert_eq!(states[i - 3..i], [Off, Warning, Warning], "turn {i}: two turns of warning, after the rest of the off phase");
        }
        let (first, last) = (starts[0], *starts.last().unwrap());
        let warned = states[first..last].iter().filter(|s| **s == Warning).count();
        assert_eq!(warned, 2 * (starts.len() - 1), "and no warning anywhere else");

        let short = Cycle { on: DiceRoll::flat(1), off: DiceRoll::flat(2), warns: 3 };
        assert_eq!(
            walk(&short, 0..6, |dice, _, _| dice.min()),
            [On, Warning, Warning, On, Warning, Warning],
            "an off phase shorter than its warning warns all through"
        );
    }

    #[test]
    fn a_cycle_is_on_about_a_fifth_of_its_turns_at_the_design_s_dice() {
        let states = walk(&design(), 0..50_000, hashed(3));
        let share = states.iter().filter(|s| **s == CycleState::On).count() as f64 / states.len() as f64;
        assert!((0.18..=0.22).contains(&share), "on for {share:.3} of its turns, 5 in 25 by the dice");
    }

    #[test]
    fn a_cycle_asked_late_from_a_cursor_answers_as_a_walk_from_the_start_does() {
        let (cycle, roll) = (design(), hashed(4));
        let mut previous = None;
        for turn in (0..2_000).chain([1_000_000]) {
            let (state, cursor) = cycle.state_at(turn, None, &roll);
            assert_eq!(cycle.state_at(turn, Some(cursor), &roll), (state, cursor), "turn {turn}, from its own cursor");
            if let Some(previous) = previous {
                assert_eq!(cycle.state_at(turn, Some(previous), &roll), (state, cursor), "turn {turn}, from the turn before's");
            }
            previous = Some(cursor);
        }
        let late = previous.unwrap();
        for turn in [0, 5, 999] {
            assert_eq!(cycle.state_at(turn, Some(late), &roll), cycle.state_at(turn, None, &roll), "turn {turn}, from a cursor past it");
        }
    }
}
