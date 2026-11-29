//! Counting steps over open cells, for the passes that ask how far one
//! place is from another on foot.
//!
//! Orthogonal steps and no costs: the strictest reading of "can be walked
//! to", and a generator comparing two routes wants their lengths, not how
//! long a particular mover takes over them. A pass that measures a walk as
//! Brogue does counts moves instead, eight ways, a diagonal costing what a
//! step does.

use std::collections::VecDeque;

use atglyph_core::{Direction, Grid, Point, Steps};

/// The count at a cell no source reaches.
pub(crate) const UNREACHED: u32 = u32::MAX;

/// Orthogonal steps to every open cell from the nearest of `from`, and
/// [`UNREACHED`] everywhere else. A source that is not open is skipped.
pub(crate) fn steps_from(width: i32, height: i32, open: impl Fn(Point) -> bool, from: impl IntoIterator<Item = Point>) -> Grid<u32> {
    let mut steps = Grid::filled(width, height, UNREACHED);
    let mut queue = VecDeque::new();
    for p in from {
        if open(p) && steps.get(p).copied() == Some(UNREACHED) {
            steps.set(p, 0);
            queue.push_back(p);
        }
    }
    while let Some(p) = queue.pop_front() {
        let next = steps.get(p).copied().expect("queued cells are on the grid") + 1;
        for d in Direction::CARDINALS {
            let n = p + d.offset();
            if steps.get(n).copied() == Some(UNREACHED) && open(n) {
                steps.set(n, next);
                queue.push_back(n);
            }
        }
    }
    steps
}

/// Orthogonal steps from `from` to `to` over open cells, or [`UNREACHED`].
/// The flood stops where it arrives, so asking about two cells close
/// together costs what lies between them and not the whole map.
pub(crate) fn steps_between(width: i32, height: i32, open: impl Fn(Point) -> bool, from: Point, to: Point) -> u32 {
    steps_up_to(width, height, open, from, to, UNREACHED, Steps::Four)
}

/// Whether `to` can be walked to from `from` in fewer than `under` steps.
/// The flood stops at `under`, so a pass ruling out short walks among
/// many spends only the cells near each and never the whole map.
pub(crate) fn walks_under(width: i32, height: i32, open: impl Fn(Point) -> bool, from: Point, to: Point, under: u32) -> bool {
    under > 0 && steps_up_to(width, height, open, from, to, under - 1, Steps::Four) != UNREACHED
}

/// [`walks_under`] counting moves eight ways, a diagonal one move, and
/// never a diagonal past a corner that is not open, as the engine's movers
/// never squeeze between two corners.
pub(crate) fn moves_under(width: i32, height: i32, open: impl Fn(Point) -> bool, from: Point, to: Point, under: u32) -> bool {
    under > 0 && steps_up_to(width, height, open, from, to, under - 1, Steps::Eight) != UNREACHED
}

/// [`steps_between`], counting no further than `limit` steps of `steps`.
fn steps_up_to(width: i32, height: i32, open: impl Fn(Point) -> bool, from: Point, to: Point, limit: u32, steps_by: Steps) -> u32 {
    let mut steps = Grid::filled(width, height, UNREACHED);
    if !open(from) || !steps.set(from, 0) {
        return UNREACHED;
    }
    let mut queue = VecDeque::from([from]);
    while let Some(p) = queue.pop_front() {
        let here = steps.get(p).copied().expect("queued cells are on the grid");
        if p == to {
            return here;
        }
        if here >= limit {
            continue;
        }
        for d in steps_by.directions() {
            let n = p + d.offset();
            let (dx, dy) = d.delta();
            let squeezes = d.is_diagonal() && !(open(p.offset(dx, 0)) && open(p.offset(0, dy)));
            if !squeezes && steps.get(n).copied() == Some(UNREACHED) && open(n) {
                steps.set(n, here + 1);
                queue.push_back(n);
            }
        }
    }
    UNREACHED
}

#[cfg(test)]
mod tests {
    use super::*;
    use atglyph_core::Point;

    #[test]
    fn steps_are_counted_orthogonally_round_a_wall_and_a_walled_cell_is_unreached() {
        // 5x3, a wall down the middle column except its bottom cell.
        let open = |p: Point| !(p.x == 2 && p.y < 2);
        let d = steps_from(5, 3, open, [Point::new(0, 0)]);
        assert_eq!(*d.get(Point::new(1, 0)).unwrap(), 1);
        assert_eq!(*d.get(Point::new(3, 0)).unwrap(), 7, "down two, across three, up two");
        assert_eq!(*d.get(Point::new(2, 0)).unwrap(), UNREACHED);
    }

    #[test]
    fn steps_from_several_sources_are_from_the_nearest() {
        let d = steps_from(7, 1, |_| true, [Point::new(0, 0), Point::new(6, 0)]);
        assert_eq!(*d.get(Point::new(3, 0)).unwrap(), 3);
        assert_eq!(*d.get(Point::new(5, 0)).unwrap(), 1);
    }

    #[test]
    fn steps_between_two_cells_are_the_flood_s_count_and_unreached_across_a_wall() {
        let open = |p: Point| !(p.x == 2 && p.y < 2);
        assert_eq!(steps_between(5, 3, open, Point::new(0, 0), Point::new(3, 0)), 7);
        assert_eq!(steps_between(5, 3, open, Point::new(0, 0), Point::new(0, 0)), 0);
        assert_eq!(steps_between(5, 3, |p| p.x != 2, Point::new(0, 0), Point::new(4, 0)), UNREACHED);
        assert_eq!(steps_between(5, 3, open, Point::new(2, 0), Point::new(0, 0)), UNREACHED, "from a cell that is not open");
    }

    #[test]
    fn a_walk_is_under_a_count_only_when_it_is_shorter_than_it() {
        let open = |p: Point| !(p.x == 2 && p.y < 2);
        let (from, to) = (Point::new(0, 0), Point::new(3, 0));
        assert!(walks_under(5, 3, open, from, to, 8), "seven steps is under eight");
        assert!(!walks_under(5, 3, open, from, to, 7), "seven steps is not under seven");
        assert!(!walks_under(5, 3, open, from, from, 0), "nothing is under nought");
        assert!(!walks_under(5, 3, |p| p.x != 2, Point::new(0, 0), Point::new(4, 0), 100), "no walk at all");
    }

    #[test]
    fn moves_go_eight_ways_but_never_past_a_corner_that_is_not_open() {
        let (from, to) = (Point::new(0, 0), Point::new(3, 0));
        // Open all round, three moves across and two along the diagonal.
        assert!(moves_under(5, 3, |_| true, from, Point::new(2, 2), 3), "two diagonal moves");
        assert!(!moves_under(5, 3, |_| true, from, Point::new(2, 2), 2));
        // Round the wall's foot at (2, 1), which no diagonal squeezes past
        // on either side: to (1, 2), (2, 2) and (3, 2), then up to (3, 0),
        // six moves against seven steps, and not four.
        let open = |p: Point| !(p.x == 2 && p.y < 2);
        assert!(moves_under(5, 3, open, from, to, 7), "six moves");
        assert!(!moves_under(5, 3, open, from, to, 6), "not five, past the wall's foot");
        assert!(!moves_under(5, 3, |p| p.x != 2, from, Point::new(4, 0), 100), "no walk at all");
    }
}
