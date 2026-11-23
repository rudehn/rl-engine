//! Where an arrival that takes up its cell stands.

use std::collections::VecDeque;

use atglyph_core::{Direction, GridRect, Point};

use crate::BitGrid;

/// Where an arrival wanting `want` stands: `want` itself when it is free,
/// and otherwise the nearest free cell that can be walked to from it.
///
/// `want` is taken on trust, as it always was: it is where the builder or
/// the game said arrivals stand, so only the cells searched round it are
/// asked whether they are floor (`walkable`). That way the second arrival
/// lands beside the first rather than on it or in a wall. The search is
/// breadth first over [`Direction::ALL`] and tries at most `reach` cells
/// before it gives up, so a crowded arrival is refused rather than
/// searched for across the whole map; a taken but walkable cell is
/// searched through, a wall is not.
pub fn landing(want: Point, free: impl Fn(Point) -> bool, walkable: impl Fn(Point) -> bool, reach: usize) -> Option<Point> {
    if free(want) {
        return Some(want);
    }
    let mut seen = vec![want];
    let mut next = 0;
    while next < seen.len() && seen.len() < reach {
        let from = seen[next];
        next += 1;
        for dir in Direction::ALL {
            let p = from + dir.offset();
            if seen.contains(&p) || !walkable(p) {
                continue;
            }
            if free(p) {
                return Some(p);
            }
            seen.push(p);
        }
    }
    None
}

/// The cell of `bounds` nearest `want` that `open` accepts, `want` itself
/// first, for an arrival with no say over where it comes down: one falling
/// from above, over whatever lies beneath. Breadth first over
/// [`Direction::ALL`], through rock and anything else, so a cell in the
/// middle of solid ground still finds the floor round it.
pub fn nearest(want: Point, bounds: GridRect, open: impl Fn(Point) -> bool) -> Option<Point> {
    if !bounds.contains(want) {
        return None;
    }
    let local = |p: Point| p - bounds.origin();
    let mut seen = BitGrid::new(bounds.width, bounds.height);
    seen.insert(local(want));
    let mut queue = VecDeque::from([want]);
    while let Some(p) = queue.pop_front() {
        if open(p) {
            return Some(p);
        }
        for dir in Direction::ALL {
            let n = p + dir.offset();
            if bounds.contains(n) && !seen.contains(local(n)) {
                seen.insert(local(n));
                queue.push_back(n);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const WANT: Point = Point::new(5, 5);

    #[test]
    fn the_nearest_open_cell_is_found_through_solid_ground() {
        let bounds = GridRect::new(0, 0, 11, 11);
        assert_eq!(nearest(WANT, bounds, |p| p == WANT), Some(WANT), "the wanted cell first");
        let open = |p: Point| atglyph_core::geometry::chebyshev(p, WANT) == 3;
        let got = nearest(WANT, bounds, open).unwrap();
        assert!(open(got), "through what is not open: {got:?}");
        assert_eq!(nearest(WANT, bounds, |_| false), None, "and none where there is none");
        assert_eq!(nearest(Point::new(40, 40), bounds, |_| true), None, "nor from off the map");
    }

    #[test]
    fn a_free_wanted_cell_is_taken_on_trust_even_in_a_wall() {
        assert_eq!(landing(WANT, |_| true, |_| false, 25), Some(WANT));
    }

    #[test]
    fn a_taken_cell_lands_on_the_first_free_neighbour_in_direction_order() {
        let first = WANT + Direction::ALL[0].offset();
        assert_eq!(landing(WANT, |p| p != WANT, |_| true, 25), Some(first));
    }

    #[test]
    fn a_wall_is_never_landed_on_or_searched_through() {
        let open = |p: Point| p.x >= 5;
        let got = landing(WANT, |p| p != WANT, open, 25).unwrap();
        assert!(open(got) && got != WANT);
        assert_eq!(landing(WANT, |p| p != WANT, |_| false, 25), None);
    }

    #[test]
    fn a_taken_ring_is_searched_through_to_the_next() {
        let taken = |p: Point| atglyph_core::geometry::chebyshev(p, WANT) <= 1;
        let got = landing(WANT, |p| !taken(p), |_| true, 25).unwrap();
        assert_eq!(atglyph_core::geometry::chebyshev(got, WANT), 2);
    }

    #[test]
    fn the_search_gives_up_once_reach_cells_are_seen() {
        // Expanding the wanted cell sees it and its eight neighbours, nine
        // in all, and the first of those is expanded next; the free cell
        // lies just past it.
        let far = WANT + Direction::ALL[0].offset() + Direction::ALL[0].offset();
        let free = |p: Point| p == far;
        assert_eq!(landing(WANT, free, |_| true, 10), Some(far));
        assert_eq!(landing(WANT, free, |_| true, 9), None);
    }
}
