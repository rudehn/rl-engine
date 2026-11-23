//! A tunnel that wanders.
//!
//! [`Passage`](crate::accrete::Passage) is a straight run with at most one
//! bend, which reads as something built. [`Winding`] is a drunkard's walk
//! held to a heading: it always makes its way forward, turning aside as it
//! goes and now and then opening into a small bulge, so it reads as something
//! water or time wore through the rock. Like a passage it is no room.

use atglyph_core::Point;
use rand::{Rng, RngCore};

use crate::accrete::{Join, Piece, Shape};

/// A tunnel drawn as a walk along a heading.
#[derive(Debug, Clone)]
pub struct Winding {
    /// The shape's name.
    pub name: String,
    /// The width, smallest and largest.
    pub width: (i32, i32),
    /// How many cells it runs along its heading, smallest and largest.
    pub length: (i32, i32),
    /// The chance in a hundred, at each step forward, that it turns aside.
    pub wander_pct: u32,
    /// The chance in a hundred, at each step forward, that it opens a
    /// small bulge.
    pub bulge_pct: u32,
    /// How it is joined.
    pub join: Join,
}

impl Shape for Winding {
    fn name(&self) -> &str {
        &self.name
    }

    fn join(&self) -> Join {
        self.join
    }

    fn is_room(&self) -> bool {
        false
    }

    fn draw(&self, rng: &mut dyn RngCore) -> Piece {
        let width = rng.random_range(self.width.0..=self.width.1).max(1);
        let length = rng.random_range(self.length.0..=self.length.1).max(width);
        let mut side = if rng.random_bool(0.5) { 1 } else { -1 };
        let mut at = Point::new(0, 0);
        let mut cells = Vec::new();
        let brush = |cells: &mut Vec<Point>, at: Point| {
            for dy in 0..width {
                for dx in 0..width {
                    cells.push(at.offset(dx, dy));
                }
            }
        };
        brush(&mut cells, at);
        for _ in 1..=length - width {
            if rng.random_range(0..100) < self.wander_pct {
                // Mostly the same way as last time, so it swings rather than
                // jitters.
                if rng.random_range(0..4) == 0 {
                    side = -side;
                }
                at = at.offset(0, side);
                brush(&mut cells, at);
            }
            at = at.offset(1, 0);
            brush(&mut cells, at);
            if rng.random_range(0..100) < self.bulge_pct {
                for (dx, dy) in [(0, -1), (0, width)] {
                    cells.push(at.offset(dx, dy));
                }
            }
        }
        let (x0, y0) = (cells.iter().map(|p| p.x).min().unwrap_or(0), cells.iter().map(|p| p.y).min().unwrap_or(0));
        let stands = rng.random_bool(0.5);
        Piece::from_cells(
            cells
                .into_iter()
                .map(|p| {
                    let c = p.offset(-x0, -y0);
                    if stands { Point::new(c.y, c.x) } else { c }
                })
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use atglyph_core::Steps;
    use atglyph_grid::BitGrid;
    use atglyph_grid::region::label_regions;
    use rand::SeedableRng;
    use rand::rngs::StdRng;

    fn tunnel(width: (i32, i32), length: (i32, i32), wander_pct: u32, bulge_pct: u32) -> Winding {
        Winding { name: "tunnel".into(), width, length, wander_pct, bulge_pct, join: Join::Arch }
    }

    fn extent(piece: &Piece) -> (i32, i32) {
        (piece.cells.iter().map(|p| p.x).max().unwrap() + 1, piece.cells.iter().map(|p| p.y).max().unwrap() + 1)
    }

    #[test]
    fn a_winding_tunnel_is_one_piece_joined_orthogonally() {
        let shape = tunnel((1, 2), (8, 24), 35, 15);
        let mut rng = StdRng::seed_from_u64(1);
        for _ in 0..300 {
            let piece = shape.draw(&mut rng);
            assert!(piece.cells.iter().all(|p| p.x >= 0 && p.y >= 0), "no cell is negative");
            let (w, h) = extent(&piece);
            let mut body = BitGrid::new(w, h);
            for c in &piece.cells {
                body.insert(*c);
            }
            assert_eq!(label_regions(&body, |i| body.get_idx(i), Steps::Four).count(), 1, "one piece");
            assert!(!piece.sites.is_empty(), "with somewhere to join it");
        }
    }

    #[test]
    fn a_winding_tunnel_holds_to_its_heading_and_runs_its_length() {
        let shape = tunnel((1, 1), (12, 12), 35, 0);
        let mut rng = StdRng::seed_from_u64(2);
        for _ in 0..300 {
            let (w, h) = extent(&shape.draw(&mut rng));
            assert_eq!(w.max(h), 12, "it runs its length, whichever way it lies: {w} by {h}");
        }
    }

    #[test]
    fn a_winding_tunnel_turns_more_as_its_wander_rises() {
        let cells = |wander| {
            let shape = tunnel((1, 1), (16, 16), wander, 0);
            let mut rng = StdRng::seed_from_u64(3);
            (0..200).map(|_| shape.draw(&mut rng).cells.len()).sum::<usize>()
        };
        assert_eq!(cells(0), 16 * 200, "straight with no wander");
        assert!(cells(60) > cells(15), "and longer the more it turns");
    }
}
