//! How likely a search is to find what is hidden, as plain arithmetic.
//!
//! A search has a strength: it reaches a tenth of it in cells, and its
//! chance at a cell is the strength less ten a cell of distance, so a
//! strength past a hundred is certain close by and fades to nothing at its
//! edge. A hidden cell that blocks movement, such as a door walled over,
//! is found at two thirds of that. This is Brogue's search, where a turn of
//! looking is strength 60, the fifth turn of a long search 160 and the
//! glance from every newly stood-on cell 30. The Bevy layer gathers what
//! is in sight and lit and rolls; the chance lives here, so it is tested
//! without an `App`.

/// How many cells, by Chebyshev distance, a search of `strength` reaches:
/// a tenth of it. Past this its chance is nought however it is weighed.
pub fn search_radius(strength: u32) -> u32 {
    strength / 10
}

/// Percent chance a search of `strength` finds a hidden cell `distance`
/// cells away, by Chebyshev distance: `strength` less ten a cell, nought
/// at least; two thirds of that, rounded down, when the cell `blocks`
/// movement; and a hundred at most.
///
/// The two thirds is taken before the hundred, so a strong enough search
/// is certain of a blocking cell beside it too: 160 beside comes to 150,
/// whose two thirds is a hundred.
pub fn search_chance(strength: u32, distance: u32, blocks: bool) -> u32 {
    // Wide enough that the multiply comes first for any strength.
    let chance = u64::from(strength.saturating_sub(distance.saturating_mul(10)));
    let chance = if blocks { chance * 2 / 3 } else { chance };
    chance.min(100) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_s_chance_falls_ten_a_cell_and_a_blocking_secret_takes_two_thirds() {
        assert_eq!(search_chance(60, 1, true), 33);
        assert_eq!(search_chance(60, 5, true), 6);
        assert_eq!(search_chance(160, 1, true), 100);
        assert_eq!(search_chance(160, 2, true), 93);
        assert_eq!(search_chance(30, 4, true), 0);
        assert_eq!(search_chance(60, 1, false), 50, "a cell that lets a mover through is found at the whole of it");
        assert_eq!(search_chance(160, 1, false), 100, "and never past a hundred");
    }

    #[test]
    fn a_search_reaches_a_tenth_of_its_strength_and_nothing_past_it_has_a_chance() {
        assert_eq!((search_radius(30), search_radius(60), search_radius(160), search_radius(165)), (3, 6, 16, 16));
        for strength in [0, 30, 60, 99, 160, 165, 1000] {
            assert_eq!(search_chance(strength, search_radius(strength) + 1, false), 0, "strength {strength}, one past its reach");
        }
    }
}
