//! Counting steps over open cells, for the passes that ask how far one
//! place is from another on foot.
//!
//! Orthogonal steps and no costs: the strictest reading of "can be walked
//! to", and a generator comparing two routes wants their lengths, not how
//! long a particular mover takes over them. A pass that measures a walk as
//! Brogue does counts moves instead, eight ways, a diagonal costing what a
//! step does and slipping past a corner only as the engine's movers do.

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
    steps_up_to(width, height, open, None, from, to, UNREACHED)
}

/// Whether `to` can be walked to from `from` in fewer than `under` steps.
/// The flood stops at `under`, so a pass ruling out short walks among
/// many spends only the cells near each and never the whole map.
pub(crate) fn walks_under(width: i32, height: i32, open: impl Fn(Point) -> bool, from: Point, to: Point, under: u32) -> bool {
    under > 0 && steps_up_to(width, height, open, None, from, to, under - 1) != UNREACHED
}

/// [`walks_under`] counting moves eight ways, a diagonal one move, and a
/// diagonal only where `past` lets it by both corners it passes: the
/// engine's movers slip past a liquid's corner, which has nothing to catch
/// on, and never past a wall's or a shut door's, so a pass gives the same
/// rule as `WorldMap::lets_diagonal_past`, walkable or a liquid.
pub(crate) fn moves_under(width: i32, height: i32, open: impl Fn(Point) -> bool, past: impl Fn(Point) -> bool, from: Point, to: Point, under: u32) -> bool {
    under > 0 && steps_up_to(width, height, open, Some(&past), from, to, under - 1) != UNREACHED
}

/// [`steps_between`], counting no further than `limit` steps: four ways,
/// or with `past` eight ways, a diagonal only past corners `past` lets it
/// by.
fn steps_up_to(width: i32, height: i32, open: impl Fn(Point) -> bool, past: Option<&dyn Fn(Point) -> bool>, from: Point, to: Point, limit: u32) -> u32 {
    let steps_by = if past.is_some() { Steps::Eight } else { Steps::Four };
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
            let squeezes = d.is_diagonal() && past.is_some_and(|past| !(past(p.offset(dx, 0)) && past(p.offset(0, dy))));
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
    fn moves_go_eight_ways_and_slip_past_only_the_corners_they_are_let_past() {
        let (from, to) = (Point::new(0, 0), Point::new(3, 0));
        // Open all round, two moves along the diagonal.
        assert!(moves_under(5, 3, |_| true, |_| true, from, Point::new(2, 2), 3), "two diagonal moves");
        assert!(!moves_under(5, 3, |_| true, |_| true, from, Point::new(2, 2), 2));
        // Round a wall's foot at (2, 1), which no diagonal slips past on
        // either side: to (1, 2), (2, 2) and (3, 2), then up to (3, 0),
        // six moves against seven steps.
        let open = |p: Point| !(p.x == 2 && p.y < 2);
        assert!(moves_under(5, 3, open, open, from, to, 7), "six moves");
        assert!(!moves_under(5, 3, open, open, from, to, 6), "not five, past the wall's foot");
        // Round a liquid's, which a diagonal slips past on both sides:
        // (1, 1), (2, 2), (3, 1), (3, 0), four moves.
        assert!(moves_under(5, 3, open, |_| true, from, to, 5), "four moves past the liquid's corner");
        assert!(!moves_under(5, 3, open, |_| true, from, to, 4), "not three");
        assert!(!moves_under(5, 3, |p| p.x != 2, |_| true, from, Point::new(4, 0), 100), "no walk at all");
    }
}
