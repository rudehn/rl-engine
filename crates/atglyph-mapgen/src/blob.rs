//! A blob: the largest region a cellular automaton leaves in a box.
//!
//! One routine for every body grown this way, so a piece of floor and a
//! body of liquid read the same numbers the same way:
//! [`Blob`](crate::accrete::Blob) grows a room from it and
//! [`Liquids`](crate::Liquids) a lake. It is Brogue's `createBlobOnGrid`,
//! whose caves and lakes are both blobs, with one departure: Brogue draws
//! again until a blob is large enough however long that takes, and this
//! gives up after [`BLOB_TRIES`], so numbers that can never make one show
//! as a blob that was not grown rather than as a stall.

use atglyph_core::{Point, Steps, geometry};
use atglyph_grid::BitGrid;
use atglyph_grid::region::label_regions;
use rand::{Rng, RngCore};

/// How many boxes [`grow_blob`] fills before it gives up.
pub const BLOB_TRIES: u32 = 64;

/// How a blob's automaton runs: the box seeded at a share, then rounds of
/// a birth and survival rule over each cell's eight neighbours.
///
/// The more seeded and the lower the two counts, the fuller and rounder
/// the blob; a birth count of five or six against a survival of four
/// smooths a seeded box into a few rounded bodies in five rounds. Brogue
/// grows its lakes at 55 seeded, born at 5 and surviving at 4, and its
/// caves the same but born at 6, both over 5 rounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlobRule {
    /// The chance in a hundred that a cell of the box starts alive.
    pub seeded_pct: u32,
    /// How many rounds the rule runs.
    pub rounds: u32,
    /// How many of its eight neighbours alive bring a dead cell to life.
    pub born: u8,
    /// How many of its eight neighbours alive keep a live cell alive.
    pub survives: u8,
}

/// The largest region a `max.0` by `max.1` box grows under `rule`, its
/// cells from the region's own corner, drawn again until it is at least
/// `min.0` wide and `min.1` tall; `None` after [`BLOB_TRIES`] boxes, or at
/// once for a box smaller than `min`, which no draw could fill.
///
/// The region is the largest joined orthogonally, never one joined only
/// corner to corner, so whatever is laid as a blob can be walked or flowed
/// across by orthogonal steps; of two the same size, the first found
/// reading row by row. A cell outside the box counts as dead and is never
/// born, so a blob rounds off against its box rather than running square
/// along it.
pub fn grow_blob(rng: &mut dyn RngCore, max: (i32, i32), min: (i32, i32), rule: BlobRule) -> Option<Vec<Point>> {
    grow_blob_within(rng, max, min, rule, BLOB_TRIES)
}

/// [`grow_blob`], giving up after `tries` boxes rather than
/// [`BLOB_TRIES`]: the liquids keep the count they always drew, so a floor
/// laid from a seed is the floor it was.
pub(crate) fn grow_blob_within(rng: &mut dyn RngCore, max: (i32, i32), min: (i32, i32), rule: BlobRule, tries: u32) -> Option<Vec<Point>> {
    let (w, h) = max;
    if w < min.0.max(1) || h < min.1.max(1) {
        return None;
    }
    (0..tries).find_map(|_| {
        let mut live = BitGrid::new(w, h);
        for i in 0..(w * h) as usize {
            live.set_idx(i, rng.random_range(0..100) < rule.seeded_pct);
        }
        for _ in 0..rule.rounds {
            let was = live.clone();
            for y in 0..h {
                for x in 0..w {
                    let p = Point::new(x, y);
                    let around = geometry::square(p, 1).filter(|q| *q != p && was.contains(*q)).count() as u8;
                    live.set(p, around >= if was.contains(p) { rule.survives } else { rule.born });
                }
            }
        }
        largest(&live).filter(|cells| {
            let (x1, y1) = (cells.iter().map(|p| p.x).max().unwrap_or(0), cells.iter().map(|p| p.y).max().unwrap_or(0));
            x1 + 1 >= min.0 && y1 + 1 >= min.1
        })
    })
}

/// The cells of the largest region of `live`, moved to its own corner.
fn largest(live: &BitGrid) -> Option<Vec<Point>> {
    let regions = label_regions(live, |i| live.get_idx(i), Steps::Four);
    let top = regions.largest()?;
    let cells: Vec<Point> = live.iter().filter(|p| regions.label(*p) == Some(top)).collect();
    let (x0, y0) = (cells.iter().map(|p| p.x).min()?, cells.iter().map(|p| p.y).min()?);
    Some(cells.into_iter().map(|p| p.offset(-x0, -y0)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accrete::bounds_of;
    use crate::testing::{par_seeds, seeds};
    use atglyph_core::{Grid, RunSeed, SeedDomain, Steps};
    use atglyph_grid::BitGrid;
    use atglyph_grid::region::flood;
    use rand::rngs::StdRng;

    fn stream(s: u64) -> StdRng {
        RunSeed(s).rng(SeedDomain::new(b"test"), 0)
    }

    /// A small cave's rule and a lake's.
    const CAVE: BlobRule = BlobRule { seeded_pct: 55, rounds: 5, born: 6, survives: 4 };
    const LAKE: BlobRule = BlobRule { seeded_pct: 55, rounds: 5, born: 5, survives: 4 };

    #[test]
    fn a_blob_is_one_four_connected_region_within_its_box_and_at_least_its_smallest() {
        par_seeds(seeds(0..200), |s| {
            for (max, min, rule) in [((12, 8), (3, 4), CAVE), ((30, 15), (4, 4), LAKE)] {
                let cells = grow_blob(&mut stream(s), max, min, rule).unwrap_or_else(|| panic!("seed {s}: {max:?} grew nothing"));
                let b = bounds_of(&cells);
                assert_eq!((b.x, b.y), (0, 0), "seed {s}: the cells are from the blob's own corner");
                assert!(b.width <= max.0 && b.height <= max.1, "seed {s}: {b:?} is outside the box {max:?}");
                assert!(b.width >= min.0 && b.height >= min.1, "seed {s}: {b:?} is under the smallest {min:?}");
                let mut body = Grid::filled(b.width, b.height, false);
                for c in &cells {
                    body.set(*c, true);
                }
                let mut seen = BitGrid::new(b.width, b.height);
                let reached = flood(&body, cells[0], |i| body.cells()[i], Steps::Four, &mut seen);
                assert_eq!(reached, cells.len(), "seed {s}: the blob is more than one region, or a cell twice");
            }
        });
    }

    #[test]
    fn a_blob_that_can_never_reach_its_smallest_gives_up_and_is_none() {
        assert_eq!(grow_blob(&mut stream(1), (10, 10), (40, 40), LAKE), None, "a box smaller than the smallest");
        let barren = BlobRule { seeded_pct: 0, ..LAKE };
        assert_eq!(grow_blob(&mut stream(1), (10, 10), (1, 1), barren), None, "a box where nothing ever lives");
    }
}
