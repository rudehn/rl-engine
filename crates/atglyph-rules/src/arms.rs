//! What an actor strikes with, what a blow is worth and the armor it meets,
//! as plain values.
//!
//! The Bevy layer gathers the weapons, the armor and the distance from the
//! world; the choices live here so they are tested without an `App`, and so
//! the three places that need the melee-or-ranged choice (the resolver, the
//! hit odds and the forecast) cannot drift apart.

use std::collections::BTreeMap;
use std::fmt;

use atglyph_core::DiceRoll;
use rand::Rng;

use crate::equip::SlotId;

/// How an attack is delivered: with the blow or with the shot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// Struck with the melee weapon, at a target beside the attacker.
    Melee,
    /// Fired with the ranged weapon, at a target further off.
    Ranged,
}

/// Which weapon an attack on a target is made with, or `None` when it
/// cannot be made at all.
///
/// Beside the target only the blow is offered: an actor with no blow of its
/// own cannot hurt what stands next to it, and falling back to its gun would
/// be a fight the resolver never fights. Further off only the shot is, and
/// only down a clear `line_of_fire`, which the caller works out against the
/// shot's range because that needs the map.
pub fn choose_reach(adjacent: bool, line_of_fire: bool, has_melee: bool, has_ranged: bool) -> Option<Reach> {
    if adjacent { has_melee.then_some(Reach::Melee) } else { (has_ranged && line_of_fire).then_some(Reach::Ranged) }
}

/// The weapon an actor strikes with: the first worn item that has a charge
/// and carries one, in slot order, else the actor's `own`.
///
/// `worn` is each worn item in slot order with the weapon it carries, if
/// any, and whether it has a charge to attack with. An empty one is
/// skipped rather than ending the search, so the item after it is still
/// offered. The first of the pair is the item the weapon comes from, `None`
/// when it is the actor's own.
pub fn first_charged<I: Copy, W: Copy>(worn: impl IntoIterator<Item = (I, Option<W>, bool)>, own: Option<W>) -> Option<(Option<I>, W)> {
    worn.into_iter().find_map(|(item, weapon, charged)| weapon.filter(|_| charged).map(|w| (Some(item), w))).or_else(|| own.map(|w| (None, w)))
}

/// A blow struck harder in both hands: the bigger `roll` it is swung with
/// while the slot `while_free` names is empty, a longsword's 1d10 while
/// the off hand holds nothing.
///
/// It claims nothing: the slot stays free, so anything put in it moves the
/// blow to one hand rather than coming off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Versatile {
    /// The roll struck while the slot is free, as `"NdS+B"`.
    pub roll: DiceRoll,
    /// The slot that must be empty for it.
    pub while_free: SlotId,
}

/// The roll a blow of `dice` strikes for: `versatile`'s while the slot it
/// names is free, as `is_free` answers for the wearer, else `dice`.
///
/// The one place the choice is made, so the fight, the forecast and a
/// screen weighing gear on a wearer as it would be dressed strike the same
/// roll; each passes its own equipment's
/// [`is_free`](crate::Equipment::is_free), real or tried on a copy.
pub fn versatile_roll(dice: DiceRoll, versatile: Option<&Versatile>, is_free: impl Fn(SlotId) -> bool) -> DiceRoll {
    match versatile {
        Some(v) if is_free(v.while_free) => v.roll,
        _ => dice,
    }
}

/// The roll an actor's `own` blow adds to the blow it strikes: its own
/// roll, for an actor that `adds` it striking with a worn thing's blow
/// (`worn`), and `None` otherwise, since a blow that is the actor's own is
/// struck once and an actor that does not add its own swings the worn
/// blow in its place.
///
/// After DCSS, where a monster's blow is its weapon's roll and a separate
/// roll of its own attack. The one place the choice is made, so the fight,
/// the forecast and a screen weighing gear strike the same rolls.
pub fn own_blow_added(adds: bool, worn: bool, own: Option<DiceRoll>) -> Option<DiceRoll> {
    own.filter(|_| adds && worn)
}

/// The armor a blow meets, as the pieces it is rolled from: the actor's
/// own hide, every worn piece at its level, and the armor stat as a flat
/// piece, each rolled for every hit and the rolls added.
///
/// Pieces rather than one total, so a coat's share leaves with the coat
/// and nothing was copied onto the wearer to make it so, and rolled per
/// hit after Sil, so armor is a spread a blow may get through rather than a
/// floor a light weapon never passes. Flat armor is a piece with no dice,
/// [`DiceRoll::flat`], which rolls its own value and draws nothing, so a
/// game whose armor is all flat plays and draws exactly as it did before
/// armor was rolled.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArmorRoll {
    /// Every piece, in the order they are rolled: the hide, the worn pieces
    /// in slot order, then the stat.
    pub pieces: Vec<DiceRoll>,
}

impl ArmorRoll {
    /// The armor of an actor with `own` hide, `worn` pieces and an armor
    /// `stat`: the hide when it has one, every worn piece, and the stat as
    /// a flat piece unless it is nought.
    pub fn of(own: Option<DiceRoll>, worn: impl IntoIterator<Item = DiceRoll>, stat: i32) -> Self {
        let stat = (stat != 0).then_some(DiceRoll::flat(stat));
        Self { pieces: own.into_iter().chain(worn).chain(stat).collect() }
    }

    /// Every piece rolled on `rng` and added. A piece with no dice draws
    /// nothing, as [`DiceRoll::roll`] promises.
    pub fn roll(&self, rng: &mut impl Rng) -> i32 {
        self.pieces.iter().map(|piece| piece.roll(rng)).sum()
    }

    /// What it rolls on average, every piece's mean added and rounded half
    /// up, for a figure a panel shows and a forecast reckons with.
    ///
    /// Counted in halves, so a mean of 2.5 is exact and the rounding is the
    /// one step.
    pub fn average(&self) -> i32 {
        let halves: i64 = self
            .pieces
            .iter()
            .map(|&p| {
                let (num, sides) = dice(p);
                i64::from(num) * (i64::from(sides) + 1) + 2 * i64::from(p.bonus)
            })
            .sum();
        (halves + 1).div_euclid(2).try_into().unwrap_or(if halves < 0 { i32::MIN } else { i32::MAX })
    }

    /// Whether it can never stop anything: no dice, and a flat total of
    /// nought.
    pub fn is_none(&self) -> bool {
        self.is_flat() && self.flat() == 0
    }

    /// Whether it rolls no dice, so it always comes to the same number and
    /// a panel may say that number without calling it an average.
    pub fn is_flat(&self) -> bool {
        self.pieces.iter().all(|&p| dice(p).0 == 0)
    }

    /// Every piece's flat part added.
    fn flat(&self) -> i32 {
        self.pieces.iter().map(|p| p.bonus).sum()
    }
}

/// The pieces joined by `+` as dice notation, dice of one size merged and
/// the biggest first, then the flat total: `1d4`, `1d4` and `1d8` with a
/// flat one is `1d8+2d4+1`. Flat armor reads as its number, `7`, as it did
/// before armor was rolled, and armor of no pieces as `0`.
impl fmt::Display for ArmorRoll {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Faces to the dice of that size, a `BTreeMap` so the order is the
        // faces' and not a hash's.
        let mut sizes: BTreeMap<u32, u32> = BTreeMap::new();
        for &piece in &self.pieces {
            let (num, sides) = dice(piece);
            if num > 0 {
                *sizes.entry(sides).or_default() += num;
            }
        }
        let flat = self.flat();
        if sizes.is_empty() {
            return write!(f, "{flat}");
        }
        let said = sizes.iter().rev().map(|(sides, num)| format!("{num}d{sides}")).collect::<Vec<_>>().join("+");
        match flat.cmp(&0) {
            std::cmp::Ordering::Greater => write!(f, "{said}+{flat}"),
            std::cmp::Ordering::Less => write!(f, "{said}{flat}"),
            std::cmp::Ordering::Equal => f.write_str(&said),
        }
    }
}

/// The dice of `piece`, its count and its faces, `(0, 0)` for one with no
/// dice, as [`DiceRoll`] reads a count or faces of nought as flat.
fn dice(piece: DiceRoll) -> (u32, u32) {
    if piece.num == 0 || piece.sides == 0 { (0, 0) } else { (piece.num, piece.sides) }
}

/// How much of a heal reaches its target, in percent: a hundred and the
/// mending `stat`, never below nothing.
///
/// Floored because a stat that drove it negative would turn a heal into a
/// wound, and a wound has its own path through mitigation.
pub fn mending_pct(stat: i32) -> i32 {
    (100 + stat).max(0)
}

/// A rolled `amount` scaled to `pct` percent, for a blow on a target that
/// has not noticed its attacker.
///
/// Computed wide so a large roll times a large percent does not overflow,
/// and saturating at the top for the same reason. Truncates toward zero, as
/// the integer arithmetic it replaces did.
pub fn scale_unaware(amount: i32, pct: u32) -> i32 {
    (i64::from(amount) * i64::from(pct) / 100).try_into().unwrap_or(i32::MAX)
}

/// `amount` grown by `pct` percent, or shrunk by a negative one, never
/// below nought: a hit scaled by the stat its attack names.
///
/// Computed wide and saturating, as [`scale_unaware`] is, and truncating
/// toward zero.
pub fn scale_pct(amount: i32, pct: i32) -> i32 {
    (i64::from(amount) * (100 + i64::from(pct)) / 100).clamp(0, i64::from(i32::MAX)) as i32
}

/// A multiplier in ten-thousandths: `Scale(10_000)` is whole, `Scale(10_650)`
/// a rise of 6.5%.
///
/// Deterministic and float-free, so a replay and a saved run agree on every
/// machine; the one place a rate a level is compounded is [`Scale::compounding`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Scale(pub u32);

/// The fixed point [`Scale::compounding`] works in: a trillionth.
const FIXED: u128 = 1_000_000_000_000;

/// The most a fixed-point value may be, a little over the largest [`Scale`],
/// so the product of two never overflows `u128` and the answer saturates.
const FIXED_CAP: u128 = 1_000_000_000_000_000_000;

impl Scale {
    /// One whole, the scale that changes nothing.
    pub const WHOLE: Scale = Scale(10_000);

    /// A rate of `per_level` tenths of a percent a level (`65` is 6.5%),
    /// compounded over `quarters` quarter levels, which may be negative.
    ///
    /// Worked in integers on a trillionth fixed point: the quarter-level root
    /// of the rate is found by binary search, raised to the number of
    /// quarters by squaring, and inverted for a negative count; the result is
    /// rounded to ten-thousandths and saturates at `u32::MAX`. Deterministic
    /// and float-free, so no machine rounds it differently.
    pub fn compounding(per_level: u32, quarters: i32) -> Scale {
        let base = (FIXED + u128::from(per_level) * (FIXED / 1000)).min(FIXED_CAP);
        // The largest `r` with `r^4 <= base`, each power rescaled.
        let (mut low, mut high) = (FIXED, base.min(100 * FIXED) + 1);
        while high - low > 1 {
            let mid = (low + high) / 2;
            let square = mid * mid / FIXED;
            if square * square / FIXED <= base {
                low = mid;
            } else {
                high = mid;
            }
        }
        let mut power = FIXED;
        let mut square = low;
        let mut left = quarters.unsigned_abs();
        while left > 0 {
            if left & 1 == 1 {
                power = (power * square / FIXED).min(FIXED_CAP);
            }
            left >>= 1;
            if left > 0 {
                square = (square * square / FIXED).min(FIXED_CAP);
            }
        }
        if quarters < 0 {
            power = FIXED * FIXED / power;
        }
        let rounded = (power + FIXED / 20_000) / (FIXED / 10_000);
        Scale(u32::try_from(rounded).unwrap_or(u32::MAX))
    }

    /// `amount` times this scale, rounded to the nearest and a half away from
    /// nought, so a sign never flips; saturating at the ends of `i32`.
    pub fn of(self, amount: i32) -> i32 {
        let product = i64::from(amount) * i64::from(self.0);
        let half = if product < 0 { -5_000 } else { 5_000 };
        ((product + half) / 10_000).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
    }

    /// The scale as a whole percent, rounded to the nearest and a half up:
    /// `Scale(10_650)` is 107.
    pub fn percent(self) -> u32 {
        ((u64::from(self.0) + 50) / 100) as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_own_blow_is_added_only_by_an_actor_that_adds_it_to_a_worn_blow() {
        let own = Some(DiceRoll::new(1, 2));
        assert_eq!(own_blow_added(true, true, own), own, "beside a worn blow");
        assert_eq!(own_blow_added(true, false, own), None, "its own blow is struck once");
        assert_eq!(own_blow_added(false, true, own), None, "a worn blow replaces the own of one that does not add it");
        assert_eq!(own_blow_added(true, true, None), None, "and there is nothing to add without a blow of its own");
    }

    #[test]
    fn beside_the_target_only_the_blow_is_offered_and_never_the_gun() {
        assert_eq!(choose_reach(true, true, true, true), Some(Reach::Melee));
        assert_eq!(choose_reach(true, true, false, true), None, "no blow of its own means it cannot hurt what stands next to it");
        assert_eq!(choose_reach(true, false, true, false), Some(Reach::Melee), "a line of fire is no part of a blow");
    }

    #[test]
    fn further_off_only_the_shot_is_offered_and_only_down_a_clear_line() {
        assert_eq!(choose_reach(false, true, true, true), Some(Reach::Ranged));
        assert_eq!(choose_reach(false, false, true, true), None, "a wall in the way is no shot");
        assert_eq!(choose_reach(false, true, true, false), None, "and no gun is no shot");
    }

    #[test]
    fn the_first_worn_weapon_with_a_charge_replaces_the_actors_own() {
        let worn = [('a', None, true), ('b', Some(7), true), ('c', Some(9), true)];
        assert_eq!(first_charged(worn, Some(1)), Some((Some('b'), 7)), "slot order, and the one carrying nothing is passed over");
        assert_eq!(
            first_charged([('a', Some(7), false), ('b', Some(9), true)], Some(1)),
            Some((Some('b'), 9)),
            "an empty one is skipped, not the end of the search"
        );
        assert_eq!(first_charged([('a', Some(7), false)], Some(1)), Some((None, 1)), "and with nothing charged the actor's own is struck with");
        assert_eq!(first_charged([('a', None::<i32>, true)], None), None, "something with nothing to strike with cannot");
    }

    #[test]
    fn a_versatile_blow_rolls_its_bigger_die_only_while_its_slot_is_free() {
        let left = crate::SlotId::from_raw(1);
        let v = Versatile { roll: DiceRoll::new(1, 10), while_free: left };
        assert_eq!(versatile_roll(DiceRoll::new(1, 8), Some(&v), |_| true), DiceRoll::new(1, 10));
        assert_eq!(versatile_roll(DiceRoll::new(1, 8), Some(&v), |_| false), DiceRoll::new(1, 8));
        assert_eq!(versatile_roll(DiceRoll::new(1, 8), None, |_| true), DiceRoll::new(1, 8));
        assert_eq!(versatile_roll(DiceRoll::new(1, 8), Some(&v), |slot| slot != left), DiceRoll::new(1, 8), "the slot it names is the one asked after");
    }

    /// Every piece is rolled and the rolls added, a flat stat among them;
    /// the average is each piece's mean added, rounded half up; and the
    /// roll is said as its dice, those of one size merged and the biggest
    /// first, with the flat total last.
    #[test]
    fn an_armor_roll_adds_every_piece_and_a_flat_stat() {
        use rand::SeedableRng;
        let mut rng = rand::rngs::StdRng::seed_from_u64(1);
        let rolled = ArmorRoll { pieces: vec![DiceRoll::new(1, 1), DiceRoll::new(2, 1), DiceRoll::flat(3)] };
        assert_eq!(rolled.roll(&mut rng), 6, "one, two and the flat three");
        assert_eq!(ArmorRoll { pieces: vec![DiceRoll::new(1, 8), DiceRoll::new(1, 4)] }.average(), 7, "four and a half and two and a half");
        let said = ArmorRoll { pieces: vec![DiceRoll::new(1, 4), DiceRoll::new(1, 4), DiceRoll::new(1, 8), DiceRoll::flat(1)] };
        assert_eq!(said.to_string(), "1d8+2d4+1");
    }

    /// The pieces are the hide, each worn piece and the stat, so a coat
    /// taken off takes its share and nothing was copied onto the wearer.
    #[test]
    fn an_armor_roll_is_the_hide_the_coats_and_the_stat_and_a_coat_taken_off_takes_its_share() {
        let coat = DiceRoll::new(1, 4);
        let worn = ArmorRoll::of(Some(DiceRoll::flat(1)), [coat], 3);
        assert_eq!(worn.pieces, vec![DiceRoll::flat(1), coat, DiceRoll::flat(3)]);
        let bare = ArmorRoll::of(Some(DiceRoll::flat(1)), [], 3);
        assert_eq!(bare.pieces, vec![DiceRoll::flat(1), DiceRoll::flat(3)], "the coat's share left with the coat");
        assert_eq!(ArmorRoll::of(None, [], 0).pieces, vec![], "no hide and no stat is no piece");
    }

    /// Flat armor rolls its own value and draws nothing, so a game whose
    /// armor is all flat keeps the stream it had before armor was rolled.
    #[test]
    fn a_flat_armor_roll_draws_no_randomness() {
        use rand::{Rng, SeedableRng};
        let (mut a, mut b) = (rand::rngs::StdRng::seed_from_u64(7), rand::rngs::StdRng::seed_from_u64(7));
        let flat = ArmorRoll::of(Some(DiceRoll::flat(2)), [DiceRoll::flat(3)], 1);
        assert_eq!(flat.roll(&mut a), 6);
        assert_eq!(a.random::<u64>(), b.random::<u64>(), "the stream is where it was");
        assert!(flat.is_flat() && !ArmorRoll::of(None, [DiceRoll::new(1, 4)], 0).is_flat(), "flat only while it has no dice");
    }

    /// Armor of no pieces, or of flat pieces that come to nought, is none;
    /// a die is armor even with a bonus that takes its mean to nought.
    #[test]
    fn armor_with_no_dice_and_a_flat_total_of_nought_is_none() {
        assert!(ArmorRoll::default().is_none());
        assert!(ArmorRoll { pieces: vec![DiceRoll::flat(2), DiceRoll::flat(-2)] }.is_none());
        assert!(!ArmorRoll { pieces: vec![DiceRoll::flat(1)] }.is_none());
        assert!(!ArmorRoll { pieces: vec![DiceRoll { num: 1, sides: 1, bonus: -1 }] }.is_none());
    }

    /// Flat armor is said as its number, as it always was, a negative total
    /// with its sign, and armor of no pieces as nought; a piece's own
    /// bonus joins the flat total.
    #[test]
    fn an_armor_roll_is_said_as_dice_then_its_flat_total() {
        let said = |pieces: Vec<DiceRoll>| ArmorRoll { pieces }.to_string();
        assert_eq!(said(vec![DiceRoll::flat(7)]), "7");
        assert_eq!(said(vec![]), "0");
        assert_eq!(said(vec![DiceRoll { num: 1, sides: 6, bonus: 2 }, DiceRoll::flat(-3)]), "1d6-1");
        assert_eq!(said(vec![DiceRoll { num: 1, sides: 6, bonus: 2 }, DiceRoll::flat(-2)]), "1d6");
        assert_eq!(said(vec![DiceRoll::new(1, 3), DiceRoll::new(2, 10), DiceRoll::new(1, 3)]), "2d10+2d3");
    }

    /// The average rounds a half up, so `1d4` is three, and a half below
    /// nought up too, so `1d4-6` is minus three.
    #[test]
    fn an_armor_average_rounds_a_half_up() {
        assert_eq!(ArmorRoll { pieces: vec![DiceRoll::new(1, 4)] }.average(), 3);
        assert_eq!(ArmorRoll { pieces: vec![DiceRoll { num: 1, sides: 4, bonus: -6 }] }.average(), -3);
        assert_eq!(ArmorRoll { pieces: vec![DiceRoll::flat(5)] }.average(), 5);
        assert_eq!(ArmorRoll::default().average(), 0);
    }

    #[test]
    fn mending_is_a_hundred_and_the_stat_and_never_below_nothing() {
        assert_eq!(mending_pct(0), 100);
        assert_eq!(mending_pct(50), 150);
        assert_eq!(mending_pct(-30), 70);
        assert_eq!(mending_pct(-500), 0);
    }

    #[test]
    fn an_unaware_blow_is_scaled_by_its_percent_and_a_hundred_changes_nothing() {
        assert_eq!(scale_unaware(2, 300), 6);
        assert_eq!(scale_unaware(2, 500), 10);
        assert_eq!(scale_unaware(2, 100), 2);
        assert_eq!(scale_unaware(7, 150), 10, "truncated, not rounded");
        assert_eq!(scale_unaware(0, 300), 0);
        assert_eq!(scale_unaware(i32::MAX, 300), i32::MAX, "saturates rather than wrapping");
    }

    /// A scaled amount grows by its percent, shrinks by a negative one and
    /// is never taken below nought.
    #[test]
    fn scale_pct_grows_and_shrinks_and_never_goes_below_nought() {
        assert_eq!(scale_pct(10, 50), 15);
        assert_eq!(scale_pct(10, -20), 8);
        assert_eq!(scale_pct(10, -150), 0);
        assert_eq!(scale_pct(10, 0), 10, "nought percent changes nothing");
        assert_eq!(scale_pct(i32::MAX, 100), i32::MAX, "saturates rather than wrapping");
    }

    #[test]
    fn a_compounding_scale_is_one_point_oh_six_five_to_the_level_in_quarters() {
        let at = |q| Scale::compounding(65, q).0;
        assert_eq!([at(0), at(1), at(2), at(4), at(12), at(40), at(60)], [10_000, 10_159, 10_320, 10_650, 12_079, 18_771, 25_718]);
        assert_eq!([at(-10), at(-40)], [8_543, 5_327]);
    }

    #[test]
    fn a_scale_of_nought_per_level_is_whole_at_any_level() {
        assert!((-200..=200).all(|q| Scale::compounding(0, q) == Scale::WHOLE));
    }

    #[test]
    fn a_scale_rounds_an_amount_to_the_nearest_and_never_flips_its_sign() {
        assert_eq!(Scale(12_079).of(4), 5);
        assert_eq!(Scale(5_327).of(1), 1);
        assert_eq!(Scale(5_327).of(-3), -2);
        assert_eq!(Scale(10_000).of(7), 7);
        assert_eq!(Scale(12_079).percent(), 121);
        assert_eq!(Scale(10_650).percent(), 107);
    }

    #[test]
    fn a_compounding_scale_never_overflows_at_any_level_a_game_could_reach() {
        for q in -2_000..=2_000 {
            let _ = Scale::compounding(65, q);
        }
    }
}
