//! The by-range rule: a subject is noticed within a range that its own conduct sets, the same for every observer.

use super::Glimpse;
use serde::{Deserialize, Serialize};

/// The numbers of the by-range rule, one set for the whole game.
///
/// Authored by the game and serde-ready; the engine has no defaults for
/// them, because what is a quiet distance is the game's to say.
///
/// Each divisor is at least one, since a range is never divided by nothing
/// nor turned negative, and each multiplier, `attack_multiplier` and
/// `hold`, at least nought; [`check`](Self::check) says which are not, and
/// the engine refuses rules that fail it where they come in. A multiplier
/// too large for the range saturates rather than overflowing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RangeRules {
    /// The range of a subject in the open, in tiles.
    pub base: i32,
    /// The range is divided by this, rounding down, while the subject is in
    /// shadow: no light reaches it but one its carrier keeps as its own.
    /// One leaves shadow out of the rule.
    pub shadow_divisor: i32,
    /// The range is divided by this, rounding down, while the subject is in the dark.
    pub dark_divisor: i32,
    /// The range is divided by this, rounding down, while the subject is in cover.
    pub cover_divisor: i32,
    /// The range is divided by this, rounding up, while the subject stands still.
    pub still_divisor: i32,
    /// The range is multiplied by this on the turn the subject attacks.
    pub attack_multiplier: i32,
    /// The range never falls below this, however the rest stack.
    pub floor: i32,
    /// Chance per turn, in percent, of an unaware observer spotting a subject within range.
    pub chance_pct: u32,
    /// An alert observer holds a subject in view within this many times the range.
    pub hold: i32,
    /// Turns an observer keeps looking after losing sight, before it forgets.
    pub memory: u32,
}

impl RangeRules {
    /// Every number here the rule cannot use, each a sentence naming its
    /// field: a divisor under one or a multiplier under nought.
    pub fn check(&self) -> Vec<String> {
        let mut wrong = Vec::new();
        let divisors = [
            ("shadow_divisor", self.shadow_divisor),
            ("dark_divisor", self.dark_divisor),
            ("cover_divisor", self.cover_divisor),
            ("still_divisor", self.still_divisor),
        ];
        for (field, divisor) in divisors {
            if divisor < 1 {
                wrong.push(format!("{field} is {divisor}, and a range is divided by at least 1"));
            }
        }
        for (field, multiplier) in [("attack_multiplier", self.attack_multiplier), ("hold", self.hold)] {
            if multiplier < 0 {
                wrong.push(format!("{field} is {multiplier}, and a range is multiplied by at least 0"));
            }
        }
        wrong
    }
}

/// What a subject is doing and standing in, as far as its range goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Standing {
    /// In shadow: what lights it, if anything does, is only light its
    /// carrier keeps as its own. Apart from the dark, since a subject can be
    /// lit by its own lantern and still in shadow, and the two stack.
    pub shadow: bool,
    /// In the dark.
    pub dark: bool,
    /// In cover.
    pub cover: bool,
    /// Did not move this turn.
    pub still: bool,
    /// Attacked this turn.
    pub attacked: bool,
}

/// The distance within which a subject in `standing` can be spotted.
///
/// Starts at the base; shadow, the dark and cover each divide it down,
/// standing still divides it up, an attack multiplies it, in that order; it
/// never falls below the floor.
pub fn range_of(rules: &RangeRules, standing: Standing) -> i32 {
    let mut range = rules.base;
    if standing.shadow {
        range /= rules.shadow_divisor;
    }
    if standing.dark {
        range /= rules.dark_divisor;
    }
    if standing.cover {
        range /= rules.cover_divisor;
    }
    if standing.still {
        range = (range + rules.still_divisor - 1) / rules.still_divisor;
    }
    if standing.attacked {
        range = range.saturating_mul(rules.attack_multiplier);
    }
    range.max(rules.floor)
}

/// Whether an unaware observer spots the subject it has a line to this turn.
///
/// Only within `range`, and then by the chance alone: nearer is no surer,
/// and a sleeper reads the same rule. `roll` is uniform in `0..100`.
pub fn spots(rules: &RangeRules, range: i32, glimpse: Glimpse, roll: u32) -> bool {
    glimpse.distance <= range && roll < rules.chance_pct
}

/// Whether an alert observer keeps hold of a subject it has a line to: in
/// view and within `hold` times the range.
pub fn holds(rules: &RangeRules, range: i32, glimpse: Glimpse) -> bool {
    glimpse.in_view && glimpse.distance <= range.saturating_mul(rules.hold)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules() -> RangeRules {
        RangeRules {
            base: 7,
            shadow_divisor: 1,
            dark_divisor: 2,
            cover_divisor: 2,
            still_divisor: 2,
            attack_multiplier: 2,
            floor: 2,
            chance_pct: 25,
            hold: 3,
            memory: 6,
        }
    }

    fn standing(dark: bool, cover: bool, still: bool, attacked: bool) -> Standing {
        Standing { shadow: false, dark, cover, still, attacked }
    }

    fn glimpse(distance: i32, in_view: bool, asleep: bool) -> Glimpse {
        Glimpse { distance, in_view, lit: false, asleep }
    }

    #[test]
    fn the_rules_refuse_a_divisor_under_one_and_a_negative_multiplier_naming_each() {
        assert_eq!(rules().check(), Vec::<String>::new());
        assert_eq!(RangeRules { attack_multiplier: 0, hold: 0, ..rules() }.check(), Vec::<String>::new(), "nought multiplies to nought, which is allowed");
        let wrong = RangeRules { shadow_divisor: 0, dark_divisor: 0, cover_divisor: -1, still_divisor: 0, attack_multiplier: -2, hold: -1, ..rules() }.check();
        assert_eq!(wrong.len(), 6, "{wrong:?}");
        for field in ["shadow_divisor", "dark_divisor", "cover_divisor", "still_divisor", "attack_multiplier", "hold"] {
            assert!(wrong.iter().any(|w| w.starts_with(field)), "{field} is not named in {wrong:?}");
        }
    }

    #[test]
    fn a_huge_multiplier_saturates_rather_than_overflowing() {
        let r = RangeRules { attack_multiplier: i32::MAX, hold: i32::MAX, ..rules() };
        assert_eq!(range_of(&r, standing(false, false, false, true)), i32::MAX);
        assert!(holds(&r, 7, glimpse(1_000_000, true, false)));
    }

    #[test]
    fn the_range_is_the_base_in_the_open() {
        assert_eq!(range_of(&rules(), Standing::default()), 7);
    }

    #[test]
    fn each_step_in_its_order_and_rounding() {
        let r = rules();
        assert_eq!(range_of(&r, standing(false, true, false, false)), 3, "cover rounds down");
        assert_eq!(range_of(&r, standing(false, false, true, false)), 4, "still rounds up");
        assert_eq!(range_of(&r, standing(false, true, true, false)), 2, "cover then still");
        assert_eq!(range_of(&r, standing(true, true, false, false)), 2, "dark and cover make 1, floored");
        assert_eq!(range_of(&r, standing(false, false, false, true)), 14, "attacking doubles");
        assert_eq!(range_of(&r, standing(false, true, false, true)), 6, "cover, then attacked");
        assert_eq!(range_of(&r, standing(false, false, true, true)), 8, "still, then attacked: seven halved up to four, then doubled");
    }

    /// Shadow halves before the dark, rounding down, and a divisor of one
    /// leaves every range as it was.
    #[test]
    fn shadow_halves_before_the_dark_and_a_divisor_of_one_changes_nothing() {
        let halving = RangeRules { base: 14, shadow_divisor: 2, dark_divisor: 2, still_divisor: 2, attack_multiplier: 1, ..rules() };
        let shadow = |dark: bool, still: bool| Standing { shadow: true, dark, still, ..Standing::default() };
        assert_eq!(range_of(&halving, Standing::default()), 14, "in the open");
        assert_eq!(range_of(&halving, shadow(false, false)), 7, "in shadow");
        assert_eq!(range_of(&halving, shadow(true, false)), 3, "in shadow and the dark: seven halved, rounded down");
        assert_eq!(range_of(&halving, shadow(true, true)), 2, "and still: three halved up to two, and the floor");
        assert_eq!(
            range_of(&halving, shadow(false, true)),
            4,
            "in shadow and still: halved down to seven before it is halved up to four, where the other way round is three"
        );
        let blind = RangeRules { shadow_divisor: 1, ..halving };
        for dark in [false, true] {
            for cover in [false, true] {
                for still in [false, true] {
                    for attacked in [false, true] {
                        let open = Standing { shadow: false, dark, cover, still, attacked };
                        assert_eq!(range_of(&blind, Standing { shadow: true, ..open }), range_of(&blind, open), "{open:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_floor_holds_whatever_stacks() {
        assert_eq!(range_of(&rules(), standing(true, true, true, true)), 2);
        assert_eq!(range_of(&RangeRules { base: 1, ..rules() }, Standing::default()), 2);
    }

    #[test]
    fn beyond_the_range_no_roll_spots() {
        assert!(!spots(&rules(), 7, glimpse(8, true, false), 0));
    }

    #[test]
    fn within_the_range_only_a_roll_under_the_chance_spots() {
        let r = rules();
        assert!(spots(&r, 7, glimpse(7, true, false), 24));
        assert!(!spots(&r, 7, glimpse(7, true, false), 25));
        assert!(!spots(&r, 7, glimpse(1, true, false), 25), "adjacent is no surer");
    }

    #[test]
    fn a_sleeper_spots_by_the_same_rule() {
        let r = rules();
        assert!(spots(&r, 7, glimpse(7, true, true), 24));
        assert!(!spots(&r, 7, glimpse(7, true, true), 25));
        assert!(!spots(&r, 7, glimpse(1, true, true), 25));
    }

    #[test]
    fn it_holds_in_view_within_three_times_the_range() {
        let r = rules();
        assert!(holds(&r, 7, glimpse(21, true, false)));
        assert!(!holds(&r, 7, glimpse(22, true, false)));
        assert!(!holds(&r, 7, glimpse(1, false, false)), "out of view is not held");
    }
}
