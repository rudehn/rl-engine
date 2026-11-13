//! Dice notation as a first-class value.
//!
//! [`DiceRoll`] is the parsed form of `NdS+B` (`"2d6"`, `"1d4+1"`, `"1d3-1"`,
//! or a flat `"3"`). Parsing happens once, at content load, through the
//! `Deserialize` impl, so a typo is a load-time error rather than a silent
//! zero at the point of use. [`flat_or_dice`] reads a field that was a
//! plain number before it became a roll, so a file written with integers
//! still loads.

use std::fmt;
use std::str::FromStr;

use rand::Rng;
use serde::de::{self, Unexpected, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A parsed `NdS+B` dice expression.
///
/// Its order compares the fields, the dice and then the sides and the
/// bonus, not what they roll to, `1d20` before `2d1`: a structural order,
/// for sorting and keys, never for which rolls higher.
///
/// A flat value parses as `num: 0, sides: 0, bonus: value` and rolls as a
/// constant, so "flat or dice" is one type at every call site.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Hash)]
pub struct DiceRoll {
    /// Number of dice. `0` means the expression is a flat bonus.
    pub num: u32,
    /// Faces per die. `0` only ever pairs with `num: 0`.
    pub sides: u32,
    /// Flat modifier added after the dice.
    pub bonus: i32,
}

impl DiceRoll {
    /// A constant with no dice.
    pub const fn flat(value: i32) -> Self {
        Self { num: 0, sides: 0, bonus: value }
    }

    /// `num`d`sides` with no modifier.
    pub const fn new(num: u32, sides: u32) -> Self {
        Self { num, sides, bonus: 0 }
    }

    /// An even roll from `fewest` to `most`, both included: one die, or a
    /// fixed number when they are the same, so a count once written as a
    /// range reads as dice.
    pub const fn between(fewest: u32, most: u32) -> Self {
        if most <= fewest { Self::flat(fewest as i32) } else { Self { num: 1, sides: most - fewest + 1, bonus: fewest as i32 - 1 } }
    }

    /// Lowest possible result.
    pub const fn min(self) -> i32 {
        self.num as i32 + self.bonus
    }

    /// Highest possible result.
    pub const fn max(self) -> i32 {
        (self.num * self.sides) as i32 + self.bonus
    }

    /// Mean result.
    pub fn avg(self) -> f32 {
        self.num as f32 * (self.sides as f32 + 1.0) / 2.0 + self.bonus as f32
    }

    /// Rolls on `rng`. A flat expression consumes no randomness, so a
    /// constant never perturbs the caller's stream.
    pub fn roll(self, rng: &mut impl Rng) -> i32 {
        if self.num == 0 || self.sides == 0 {
            return self.bonus;
        }
        let mut total = 0i32;
        for _ in 0..self.num {
            total += rng.random_range(1..=self.sides) as i32;
        }
        total + self.bonus
    }

    /// Rolls, clamped to at least `floor`.
    pub fn roll_at_least(self, rng: &mut impl Rng, floor: i32) -> i32 {
        self.roll(rng).max(floor)
    }
}

/// Why a dice string failed to parse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiceParseError(pub String);

impl fmt::Display for DiceParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid dice notation {:?} (expected NdS, NdS+B, NdS-B, or a flat number)", self.0)
    }
}

impl std::error::Error for DiceParseError {}

/// A fixed roll of `n`, so a count written in code as a number reads where
/// dice are taken.
impl From<i32> for DiceRoll {
    fn from(n: i32) -> Self {
        DiceRoll::flat(n)
    }
}

impl FromStr for DiceRoll {
    type Err = DiceParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let err = || DiceParseError(s.to_string());
        let t = s.trim();
        if t.is_empty() {
            return Err(err());
        }
        let Some((num_s, rest)) = t.split_once(['d', 'D']) else {
            return t.parse::<i32>().map(DiceRoll::flat).map_err(|_| err());
        };
        let num: u32 = num_s.trim().parse().map_err(|_| err())?;
        let (sides_s, bonus) = match rest.rfind(['+', '-']) {
            Some(i) => {
                let (faces, sign_and_mag) = rest.split_at(i);
                let mag: i32 = sign_and_mag[1..].trim().parse().map_err(|_| err())?;
                (faces, if sign_and_mag.starts_with('-') { -mag } else { mag })
            }
            None => (rest, 0),
        };
        let sides: u32 = sides_s.trim().parse().map_err(|_| err())?;
        if num == 0 || sides == 0 {
            return Err(err());
        }
        Ok(DiceRoll { num, sides, bonus })
    }
}

impl fmt::Display for DiceRoll {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.num == 0 || self.sides == 0 {
            return write!(f, "{}", self.bonus);
        }
        write!(f, "{}d{}", self.num, self.sides)?;
        match self.bonus.cmp(&0) {
            std::cmp::Ordering::Greater => write!(f, "+{}", self.bonus),
            std::cmp::Ordering::Less => write!(f, "-{}", -self.bonus),
            std::cmp::Ordering::Equal => Ok(()),
        }
    }
}

/// Read from notation, `"1d3+2"`, or from a bare number, `3`, which is a
/// fixed roll: so a count content writes may be either, and a fixed one
/// needs no quotes.
impl<'de> Deserialize<'de> for DiceRoll {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Notation;
        impl serde::de::Visitor<'_> for Notation {
            type Value = DiceRoll;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("dice, as \"NdS\", \"NdS+B\", \"NdS-B\" or a number")
            }
            fn visit_str<E: serde::de::Error>(self, s: &str) -> Result<DiceRoll, E> {
                s.parse().map_err(E::custom)
            }
            fn visit_i64<E: serde::de::Error>(self, n: i64) -> Result<DiceRoll, E> {
                i32::try_from(n).map(DiceRoll::flat).map_err(|_| E::custom(format!("{n} is too large for a roll")))
            }
            fn visit_u64<E: serde::de::Error>(self, n: u64) -> Result<DiceRoll, E> {
                i32::try_from(n).map(DiceRoll::flat).map_err(|_| E::custom(format!("{n} is too large for a roll")))
            }
        }
        d.deserialize_any(Notation)
    }
}

/// Reads a [`DiceRoll`] written as dice notation, `"1d8"`, or as a bare
/// integer, `2`, which is flat, for `#[serde(deserialize_with = ...)]` on
/// a field that was a plain number before it became a roll: content
/// written with integers loads as it always did, and dice beside it.
///
/// A field of its own rather than the `Deserialize` of every roll, so a
/// damage roll written as `2` is still the typo it was. It reads into
/// anything a roll converts into, `DiceRoll` and `Option<DiceRoll>` alike,
/// and an optional field takes `#[serde(default)]` beside it for when it
/// is not written; `Some(2)` reads as `2` does.
///
/// ```
/// use atglyph_core::DiceRoll;
/// use atglyph_core::dice::flat_or_dice;
///
/// #[derive(serde::Deserialize)]
/// struct Coat {
///     #[serde(deserialize_with = "flat_or_dice")]
///     armor: DiceRoll,
/// }
/// let flat: Coat = ron::from_str("(armor: 2)").unwrap();
/// let rolled: Coat = ron::from_str(r#"(armor: "1d8")"#).unwrap();
/// assert_eq!((flat.armor, rolled.armor), (DiceRoll::flat(2), DiceRoll::new(1, 8)));
/// ```
pub fn flat_or_dice<'de, D: Deserializer<'de>, T: From<DiceRoll>>(d: D) -> Result<T, D::Error> {
    d.deserialize_any(FlatOrDice).map(T::from)
}

/// What [`flat_or_dice`] accepts: a whole number, a string of notation, or
/// either inside a `Some`.
struct FlatOrDice;

impl<'de> Visitor<'de> for FlatOrDice {
    type Value = DiceRoll;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a whole number or dice notation such as \"1d8\"")
    }

    fn visit_i64<E: de::Error>(self, v: i64) -> Result<DiceRoll, E> {
        i32::try_from(v).map(DiceRoll::flat).map_err(|_| E::invalid_value(Unexpected::Signed(v), &self))
    }

    fn visit_u64<E: de::Error>(self, v: u64) -> Result<DiceRoll, E> {
        i32::try_from(v).map(DiceRoll::flat).map_err(|_| E::invalid_value(Unexpected::Unsigned(v), &self))
    }

    fn visit_str<E: de::Error>(self, v: &str) -> Result<DiceRoll, E> {
        v.parse().map_err(E::custom)
    }

    fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<DiceRoll, D::Error> {
        d.deserialize_any(self)
    }
}

impl Serialize for DiceRoll {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;
    use rand::rngs::StdRng;

    #[test]
    fn parses_every_authored_shape() {
        assert_eq!("2d6".parse::<DiceRoll>().unwrap(), DiceRoll::new(2, 6));
        assert_eq!("1d4+1".parse::<DiceRoll>().unwrap(), DiceRoll { num: 1, sides: 4, bonus: 1 });
        assert_eq!("1d3-1".parse::<DiceRoll>().unwrap(), DiceRoll { num: 1, sides: 3, bonus: -1 });
        assert_eq!("3".parse::<DiceRoll>().unwrap(), DiceRoll::flat(3));
        assert_eq!(" 1 D 4 + 2 ".parse::<DiceRoll>().unwrap(), DiceRoll { num: 1, sides: 4, bonus: 2 });
    }

    /// `between` is an even roll from the fewest to the most, both
    /// included: one die, and a fixed number when they are the same.
    #[test]
    fn between_rolls_evenly_from_the_fewest_to_the_most() {
        assert_eq!(DiceRoll::between(2, 4), DiceRoll { num: 1, sides: 3, bonus: 1 });
        assert_eq!(DiceRoll::between(3, 3), DiceRoll::flat(3));
        assert_eq!((DiceRoll::between(2, 5).min(), DiceRoll::between(2, 5).max()), (2, 5));
    }

    #[test]
    fn a_bare_number_reads_as_a_fixed_roll() {
        assert_eq!(ron::from_str::<DiceRoll>("3").unwrap(), DiceRoll::flat(3));
        assert_eq!(ron::from_str::<DiceRoll>("-1").unwrap(), DiceRoll::flat(-1));
        assert_eq!(ron::from_str::<DiceRoll>("\"1d3+2\"").unwrap(), DiceRoll { num: 1, sides: 3, bonus: 2 });
        assert!(ron::from_str::<DiceRoll>("\"1d\"").is_err(), "a string that is no roll is refused");
        assert_eq!(ron::to_string(&DiceRoll::flat(3)).unwrap(), "\"3\"", "and it is written as notation");
    }

    #[test]
    fn rejects_malformed_notation() {
        for bad in ["", "d6", "2d", "xdy", "2d6+", "0d6", "2d0", "1d4+x"] {
            assert!(bad.parse::<DiceRoll>().is_err(), "{bad:?} must not parse");
        }
    }

    #[test]
    fn round_trips_through_notation() {
        for s in ["2d6", "1d4+1", "1d3-1", "3", "-2"] {
            let d: DiceRoll = s.parse().unwrap();
            assert_eq!(d.to_string(), s);
        }
    }

    #[test]
    fn bounds_bracket_the_average_and_rolls_stay_inside() {
        let mut rng = StdRng::seed_from_u64(1);
        for s in ["1d2", "1d4+1", "2d6", "1d3-1", "4"] {
            let d: DiceRoll = s.parse().unwrap();
            assert!(d.min() as f32 <= d.avg() && d.avg() <= d.max() as f32);
            for _ in 0..200 {
                let r = d.roll(&mut rng);
                assert!(r >= d.min() && r <= d.max(), "{s} rolled {r}");
            }
        }
        assert_eq!("1d4+1".parse::<DiceRoll>().unwrap().avg(), 3.5);
    }

    #[test]
    fn flat_rolls_consume_no_randomness() {
        let mut a = StdRng::seed_from_u64(7);
        let mut b = StdRng::seed_from_u64(7);
        assert_eq!(DiceRoll::flat(3).roll(&mut a), 3);
        assert_eq!(a.random::<u64>(), b.random::<u64>());
    }

    #[test]
    fn roll_at_least_floors_low_rolls() {
        let mut rng = StdRng::seed_from_u64(3);
        let d: DiceRoll = "1d3-5".parse().unwrap();
        for _ in 0..100 {
            assert!(d.roll_at_least(&mut rng, 1) >= 1);
        }
    }

    /// A field read with `flat_or_dice` takes a bare integer as a flat
    /// value and a string as dice notation, so content written before a
    /// number became a roll still loads; a bad string is still refused.
    #[test]
    fn a_flat_or_dice_field_reads_an_integer_as_flat_and_a_string_as_dice() {
        #[derive(Deserialize)]
        struct Piece {
            #[serde(deserialize_with = "flat_or_dice")]
            armor: DiceRoll,
            #[serde(default, deserialize_with = "flat_or_dice")]
            hide: Option<DiceRoll>,
        }
        let read = |text: &str| ron::from_str::<Piece>(text).map(|p| (p.armor, p.hide));
        assert_eq!(read("(armor: 2)").unwrap(), (DiceRoll::flat(2), None));
        assert_eq!(read("(armor: -1)").unwrap(), (DiceRoll::flat(-1), None));
        assert_eq!(read(r#"(armor: "1d8+1")"#).unwrap(), (DiceRoll { num: 1, sides: 8, bonus: 1 }, None));
        assert_eq!(read(r#"(armor: "3")"#).unwrap(), (DiceRoll::flat(3), None), "a flat number written as a string");
        assert_eq!(read(r#"(armor: 0, hide: "2d4")"#).unwrap(), (DiceRoll::flat(0), Some(DiceRoll::new(2, 4))), "an optional field");
        assert_eq!(read("(armor: 0, hide: Some(1))").unwrap(), (DiceRoll::flat(0), Some(DiceRoll::flat(1))), "written as Some");
        assert!(read(r#"(armor: "1d")"#).is_err(), "bad notation is refused");
        assert!(read("(armor: 1.5)").is_err(), "and so is a fraction");
    }

    #[test]
    fn deserializes_from_ron_string() {
        let d: DiceRoll = ron::from_str(r#""1d4+1""#).unwrap();
        assert_eq!(d, DiceRoll { num: 1, sides: 4, bonus: 1 });
        assert!(ron::from_str::<DiceRoll>(r#""nonsense""#).is_err());
        assert_eq!(ron::to_string(&d).unwrap(), r#""1d4+1""#);
    }
}
