//! Growing a place piece by piece.
//!
//! A [`Shape`] draws a [`Piece`]: the floor of one area and the [sites
//! ](Piece::sites) where it may be joined to another. [`Accrete`] lays a
//! first piece and attaches every later one to a wall of what already
//! stands, so the place is walkable from end to end before anything checks
//! that it is. A [`Barrier`] is rock growth goes round, so a place bends
//! round it rather than running straight across. What it laid it
//! publishes: an [`Area`] per piece, an [`Opening`] per join and a
//! [`LaidBarrier`] per barrier present. A piece may come with a straight
//! [`Hallway`] it is reached through, an area of its own.
//!
//! The first piece may instead be a [`FirstPiece`], a drawn piece laid at
//! a [`Placement`] before anything grows, for the place to grow out from
//! the entries its drawing opens: a landmark, published as a [`Landmark`]
//! with the [`Sides`] it divides the place into, which the way in and the
//! way down may keep to opposite sides of.

use atglyph_core::geometry::{euclidean_sq, line};
use atglyph_core::{Direction, Grid, Grid2D, GridRect, Point};
use atglyph_grid::{BitGrid, Terrain, TileId};
use rand::seq::SliceRandom;
use rand::{Rng, RngCore};

use crate::blob::{BlobRule, grow_blob};
use crate::cave::facing_out;
use crate::chain::{BuildError, Pass, Phase};
use crate::context::BaseContext;
use crate::dungeon::Room;
use crate::prefab::{Facing, Orient, Placement, Prefab, Stamped, grown_facings, on_map, pick_weighted};

/// How a piece is joined to the one it is attached to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Join {
    /// One cell of the door tile.
    Door,
    /// One cell of floor: a way through with nothing to open.
    Arch,
    /// Floor as wide as both pieces allow, up to this many cells, so a
    /// large piece opens onto its neighbour rather than hiding behind a
    /// doorway.
    Mouth(u8),
    /// One cell of [`Accrete::locked`]: a door only an opener carrying the
    /// tag opens. The tag is an opaque number the game gives a meaning to,
    /// the raw id of a tag in its registry as a prefab's key is, so two
    /// pieces locked by two tags each open to their own. Meant for a piece
    /// painted from a prefab, whose spare entries then stay wall so the
    /// lock keeps the piece alone; on a shape drawn cell by cell it locks
    /// that piece's one way in, and what grows on from it lies behind the
    /// lock too.
    Locked(u32),
    /// One cell of [`Accrete::sealed`]: a gate nothing opens until the game
    /// lifts it.
    Sealed,
}

/// The floor of one area, relative to its own corner, and where it may be
/// joined.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    /// The body: every cell of floor, none negative, sorted by row then
    /// column.
    pub cells: Vec<Point>,
    /// Each cell outside the body that touches exactly one body cell
    /// orthogonally, with the direction that leads out of the body through
    /// it. A cell touching two is in a concave corner, and a door there
    /// would open onto the piece's own wall. A shape may offer fewer: a
    /// [`Cave`](crate::cave::Cave) offers none on rock it encloses.
    pub sites: Vec<(Point, Direction)>,
    /// The hand-drawn piece it was cut from, turned as it is to be laid,
    /// whose tiles are painted over the body and its wall in place of
    /// carving the body as floor; `None` for a piece drawn cell by cell.
    /// Its corner is the piece's own nought, so it lies where the body
    /// does. A piece with one is entered only at its sites, by its own
    /// join; see [`PrefabShape`](crate::prefab::PrefabShape).
    pub drawn: Option<crate::prefab::Prefab>,
}

impl Piece {
    /// The piece whose body is `cells`, with every site worked out.
    ///
    /// The body is looked up on a grid over its bounds, a cell outside
    /// them being no body, rather than searched for in the list: a cave is
    /// drawn hundreds of times as a floor accretes, and asking the list of
    /// every cell beside every cell was a tenth of what growing a floor of
    /// caves cost.
    ///
    /// This is what a game's own [`Shape`] builds its [`draw`](Shape::draw)
    /// result with, so its sites are the engine's own. `cells` is the body,
    /// and a piece lies relative to its own corner, so none may be
    /// negative. `from_cells` does not move them: it sorts the cells by row
    /// then column, drops duplicates, and works out every site as it stands.
    /// A shape that draws about a centre, a cross arm reaching to negative
    /// coordinates for one, moves its cells so its smallest `x` and `y` are
    /// 0 before calling. A site is a cell outside the body with exactly one
    /// body cell orthogonally beside it, paired with the direction that
    /// leads out of the body through it.
    ///
    /// ```
    /// use atglyph_core::{Direction, Point};
    /// use atglyph_mapgen::accrete::Piece;
    ///
    /// // An L, given out of order and with a cell twice.
    /// let l = Piece::from_cells(vec![Point::new(1, 1), Point::new(0, 0), Point::new(0, 1), Point::new(0, 0)]);
    /// assert_eq!(l.cells, vec![Point::new(0, 0), Point::new(0, 1), Point::new(1, 1)]);
    /// // (1, 0) touches two body cells, so it is no site.
    /// assert_eq!(l.sites.len(), 6);
    /// assert!(l.sites.contains(&(Point::new(0, -1), Direction::North)));
    /// assert!(l.sites.contains(&(Point::new(2, 1), Direction::East)));
    /// assert!(!l.sites.iter().any(|(p, _)| *p == Point::new(1, 0)));
    /// ```
    pub fn from_cells(mut cells: Vec<Point>) -> Self {
        cells.sort_by_key(|p| (p.y, p.x));
        cells.dedup();
        let bounds = bounds_of(&cells);
        let mut body = BitGrid::new(bounds.width, bounds.height);
        for c in &cells {
            body.insert(*c - bounds.origin());
        }
        let has = |p: Point| body.contains(p - bounds.origin());
        let mut sites = Vec::new();
        for &c in &cells {
            for d in Direction::CARDINALS {
                let p = c + d.offset();
                if !has(p) && Direction::CARDINALS.iter().filter(|n| has(p + n.offset())).count() == 1 {
                    sites.push((p, d));
                }
            }
        }
        Self { cells, sites, drawn: None }
    }
}

/// The smallest rectangle holding every one of `cells`; empty for none.
pub(crate) fn bounds_of(cells: &[Point]) -> GridRect {
    let Some(first) = cells.first() else {
        return GridRect::new(0, 0, 0, 0);
    };
    let (mut x0, mut y0, mut x1, mut y1) = (first.x, first.y, first.x, first.y);
    for c in cells {
        x0 = x0.min(c.x);
        y0 = y0.min(c.y);
        x1 = x1.max(c.x);
        y1 = y1.max(c.y);
    }
    GridRect::new(x0, y0, x1 - x0 + 1, y1 - y0 + 1)
}

/// The largest rectangle made only of `cells`, which all lie in `bounds`.
/// It is where a stamp is centred, so an area that is not a rectangle
/// still has one to offer.
pub(crate) fn largest_rect(cells: &[Point], bounds: GridRect) -> GridRect {
    let (w, h) = (bounds.width as usize, bounds.height as usize);
    let mut filled = vec![false; w * h];
    for c in cells {
        filled[(c.y - bounds.y) as usize * w + (c.x - bounds.x) as usize] = true;
    }
    let mut best = GridRect::new(bounds.x, bounds.y, 0, 0);
    for top in 0..h {
        // Whether each column is floor on every row from `top` to `y`.
        let mut column = vec![true; w];
        for y in top..h {
            for (x, all) in column.iter_mut().enumerate() {
                *all &= filled[y * w + x];
            }
            let mut x = 0;
            while x < w {
                if !column[x] {
                    x += 1;
                    continue;
                }
                let start = x;
                while x < w && column[x] {
                    x += 1;
                }
                let r = GridRect::new(bounds.x + start as i32, bounds.y + top as i32, (x - start) as i32, (y - top + 1) as i32);
                if r.area() > best.area() {
                    best = r;
                }
            }
        }
    }
    best
}

/// Draws one piece. A trait and not a list, so a game draws a piece the
/// engine never thought of.
pub trait Shape: Send + Sync {
    /// The shape's name, which an area it drew carries. The engine reads
    /// no meaning into it.
    fn name(&self) -> &str;

    /// How a piece of this shape is joined to what it is attached to.
    fn join(&self) -> Join;

    /// Whether a piece of this shape is somewhere a prefab may be stamped.
    /// A passage is not: it emits no `Room`, so nothing furnishes it, and
    /// since nothing can be put in it, one left with a single way in is
    /// taken back out of the place. A shape meant to be a blind corridor
    /// says it is a room.
    fn is_room(&self) -> bool {
        true
    }

    /// One piece, from the pass's own stream.
    fn draw(&self, rng: &mut dyn RngCore) -> Piece;
}

/// A rectangle, each side drawn between a smallest and a largest.
#[derive(Debug, Clone)]
pub struct Rectangle {
    /// The shape's name.
    pub name: String,
    /// The width, smallest and largest, in cells of floor.
    pub w: (i32, i32),
    /// The height, smallest and largest.
    pub h: (i32, i32),
    /// How it is joined.
    pub join: Join,
}

impl Shape for Rectangle {
    fn name(&self) -> &str {
        &self.name
    }
    fn join(&self) -> Join {
        self.join
    }
    fn draw(&self, rng: &mut dyn RngCore) -> Piece {
        let w = rng.random_range(self.w.0..=self.w.1);
        let h = rng.random_range(self.h.0..=self.h.1);
        Piece::from_cells(GridRect::new(0, 0, w, h).cells().collect())
    }
}

/// Two bars overlapped on their centers, each `long` by `short`, one lying
/// and one standing.
#[derive(Debug, Clone)]
pub struct Cross {
    /// The shape's name.
    pub name: String,
    /// A bar's length, smallest and largest.
    pub long: (i32, i32),
    /// A bar's thickness, smallest and largest; less than the length, or
    /// the cross is a rectangle.
    pub short: (i32, i32),
    /// How it is joined.
    pub join: Join,
}

impl Shape for Cross {
    fn name(&self) -> &str {
        &self.name
    }
    fn join(&self) -> Join {
        self.join
    }
    fn draw(&self, rng: &mut dyn RngCore) -> Piece {
        let (lying, standing) = (rng.random_range(self.long.0..=self.long.1), rng.random_range(self.long.0..=self.long.1));
        let (thick_l, thick_s) = (rng.random_range(self.short.0..=self.short.1), rng.random_range(self.short.0..=self.short.1));
        let mut cells: Vec<Point> = GridRect::new(0, (standing - thick_l) / 2, lying, thick_l).cells().collect();
        cells.extend(GridRect::new((lying - thick_s) / 2, 0, thick_s, standing).cells());
        Piece::from_cells(cells)
    }
}

/// A run of floor a few cells wide, straight or with one bend.
#[derive(Debug, Clone)]
pub struct Passage {
    /// The shape's name.
    pub name: String,
    /// The width, smallest and largest.
    pub width: (i32, i32),
    /// The length of each leg, smallest and largest.
    pub length: (i32, i32),
    /// The chance in a hundred of a second leg at a right angle.
    pub bend_pct: u32,
    /// How it is joined.
    pub join: Join,
}

impl Shape for Passage {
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
        let width = rng.random_range(self.width.0..=self.width.1);
        let first = rng.random_range(self.length.0..=self.length.1).max(width);
        let mut cells: Vec<Point> = GridRect::new(0, 0, first, width).cells().collect();
        if rng.random_range(0..100) < self.bend_pct {
            let second = rng.random_range(self.length.0..=self.length.1).max(width);
            cells.extend(GridRect::new(first - width, 0, width, second).cells());
        }
        // Lying or standing, so a passage runs either way off a wall.
        if rng.random_bool(0.5) {
            for c in &mut cells {
                *c = Point::new(c.y, c.x);
            }
        }
        Piece::from_cells(cells)
    }
}

/// Every cell of the circle of `radius` round `centre`: those whose squared
/// distance from it is under `radius * radius + radius`, which rounds the
/// circle out to its whole cells, so radius 2 is a 5x5 square less its
/// corners, rather than leaving a lone cell at each pole.
fn disc(centre: Point, radius: i32) -> impl Iterator<Item = Point> {
    let side = 2 * radius + 1;
    GridRect::new(centre.x - radius, centre.y - radius, side, side).cells().filter(move |p| euclidean_sq(*p, centre) < radius * radius + radius)
}

/// A round room, which may be a ring round a pillar of rock.
///
/// Its radius is drawn from [`radius`](Self::radius), or at
/// [`large_pct`](Self::large_pct) from [`large`](Self::large), so the
/// rare circle is far larger than the usual. One past
/// [`pillar_over`](Self::pillar_over) is, at
/// [`pillar_pct`](Self::pillar_pct), cut back to rock in its middle, a
/// circle of radius three to three less than its own, leaving a ring at
/// least three cells wide; a radius under six has no room for one. The
/// pillar offers no site, as a [`Cave`](crate::cave::Cave)'s enclosed rock
/// does not, since a piece joined there would stand inside the ring.
///
/// From Brogue's circular room: radius (2, 4), large (4, 10) at 5,
/// a pillar past 6 at 50.
#[derive(Debug, Clone)]
pub struct Circle {
    /// The shape's name.
    pub name: String,
    /// The radius, smallest and largest, of the usual circle; at least one.
    pub radius: (i32, i32),
    /// The chance in a hundred that the radius is drawn from
    /// [`large`](Self::large) instead.
    pub large_pct: u32,
    /// The radius, smallest and largest, of the rare large circle.
    pub large: (i32, i32),
    /// The radius a circle must be past to be cut to a ring.
    pub pillar_over: i32,
    /// The chance in a hundred that a circle past
    /// [`pillar_over`](Self::pillar_over) is cut to a ring.
    pub pillar_pct: u32,
    /// How it is joined.
    pub join: Join,
}

impl Shape for Circle {
    fn name(&self) -> &str {
        &self.name
    }
    fn join(&self) -> Join {
        self.join
    }
    fn draw(&self, rng: &mut dyn RngCore) -> Piece {
        let range = if rng.random_range(0..100) < self.large_pct { self.large } else { self.radius };
        let r = rng.random_range(range.0..=range.1);
        let centre = Point::new(r, r);
        let mut cells: Vec<Point> = disc(centre, r).collect();
        if r > self.pillar_over && r >= 6 && rng.random_range(0..100) < self.pillar_pct {
            let pillar = rng.random_range(3..=r - 3);
            cells.retain(|p| euclidean_sq(*p, centre) >= pillar * pillar + pillar);
        }
        facing_out(cells, 2 * r + 1, 2 * r + 1)
    }
}

/// How many cells, in all, a [`Chunky`] draw tries for a chunk's centre
/// before it settles for the chunks it has. Brogue tries until it has them
/// all; a centre lands on the shape one try in a few, so sensible numbers
/// never reach this, and it is there for numbers that are not.
pub const CHUNK_TRIES: u32 = 1000;

/// A room of overlapping small circles, a lumpy round blot.
///
/// One circle of [`radius`](Self::radius) at the middle, then
/// [`chunks`](Self::chunks) more, each centred on a cell already in the
/// shape, so the room is always one piece. Each centre is drawn from
/// bounds that start [`spread`](Self::spread) round the middle and grow
/// to take in `spread` round each new centre, so the room wanders out a
/// chunk at a time rather than filling a box; the bounds stop a cell
/// inside [`within`](Self::within), the first circle at its middle, and a
/// circle is cut off at its edge.
///
/// Rock it encloses offers no site, as a [`Cave`](crate::cave::Cave)'s
/// does not.
///
/// From Brogue's chunky room: chunks (2, 8), radius 2, spread 3, within
/// its map, 79 by 29.
#[derive(Debug, Clone)]
pub struct Chunky {
    /// The shape's name.
    pub name: String,
    /// How many circles follow the first, fewest and most.
    pub chunks: (u32, u32),
    /// Every circle's radius; at least one.
    pub radius: i32,
    /// How far round each centre the bounds for the next one reach.
    pub spread: i32,
    /// The box, in cells, that the chunks' centres stay a cell inside and
    /// the circles are cut off at: the place's size, so a chunky piece is
    /// never larger than the map it is laid on. At least three each way.
    pub within: (i32, i32),
    /// How it is joined.
    pub join: Join,
}

impl Shape for Chunky {
    fn name(&self) -> &str {
        &self.name
    }
    fn join(&self) -> Join {
        self.join
    }
    fn draw(&self, rng: &mut dyn RngCore) -> Piece {
        let (w, h) = self.within;
        let mut body = BitGrid::new(w, h);
        let chunks = rng.random_range(self.chunks.0..=self.chunks.1);
        let centre = Point::new(w / 2, h / 2);
        let lay = |body: &mut BitGrid, c: Point| {
            for p in disc(c, self.radius) {
                body.insert(p);
            }
        };
        lay(&mut body, centre);
        let grow = |(x0, x1, y0, y1): (i32, i32, i32, i32), c: Point| {
            (
                (c.x - self.spread).min(x0).max(1),
                (c.x + self.spread).max(x1).min(w - 2),
                (c.y - self.spread).min(y0).max(1),
                (c.y + self.spread).max(y1).min(h - 2),
            )
        };
        let mut bounds = grow((centre.x, centre.x, centre.y, centre.y), centre);
        let mut laid = 0;
        for _ in 0..CHUNK_TRIES {
            if laid == chunks {
                break;
            }
            let (x0, x1, y0, y1) = bounds;
            let c = Point::new(rng.random_range(x0..=x1), rng.random_range(y0..=y1));
            if body.contains(c) {
                lay(&mut body, c);
                laid += 1;
                bounds = grow(bounds, c);
            }
        }
        let cells: Vec<Point> = body.iter().collect();
        let b = bounds_of(&cells);
        facing_out(cells.into_iter().map(|p| p - b.origin()).collect(), b.width, b.height)
    }
}

/// A room grown as a blob: [`grow_blob`] in a box
/// [`w`](Self::w)`.1` by [`h`](Self::h)`.1`, kept once it is at least
/// `w.0` by `h.0`.
///
/// When the rule never grows one that large it gives up, and the piece is
/// a `w.0` by `h.0` rectangle instead, so a draw always hands back a body
/// and numbers that can never make a blob show as rectangles rather than
/// as a stall. Rock it encloses offers no site, as a
/// [`Cave`](crate::cave::Cave)'s does not.
///
/// Brogue's caves are blobs at 55 seeded, five rounds, born at six and
/// surviving at four: its compact cave w (3, 12) and h (4, 8), its long
/// ones (3, 12) by (15, 27) and (20, 27) by (4, 8), and its great cavern
/// (50, 77) by (20, 27).
#[derive(Debug, Clone)]
pub struct Blob {
    /// The shape's name.
    pub name: String,
    /// The width, smallest and largest: the box is the largest, and a blob
    /// narrower than the smallest is grown again.
    pub w: (i32, i32),
    /// The height, smallest and largest, as the width.
    pub h: (i32, i32),
    /// How the automaton runs.
    pub rule: BlobRule,
    /// How it is joined.
    pub join: Join,
}

impl Shape for Blob {
    fn name(&self) -> &str {
        &self.name
    }
    fn join(&self) -> Join {
        self.join
    }
    fn draw(&self, rng: &mut dyn RngCore) -> Piece {
        match grow_blob(rng, (self.w.1, self.h.1), (self.w.0, self.h.0), self.rule) {
            Some(cells) => {
                let b = bounds_of(&cells);
                facing_out(cells, b.width, b.height)
            }
            None => Piece::from_cells(GridRect::new(0, 0, self.w.0.max(1), self.h.0.max(1)).cells().collect()),
        }
    }
}

/// A region's taste in shapes: a name and the shapes drawn there, by
/// weight. It biases a draw and builds nothing, so no wall follows a
/// district's edge and a pass with one district is a pass with none.
#[derive(Debug, Clone)]
pub struct District {
    /// The district's name, which an [`Area`] grown in it carries.
    pub name: String,
    /// Each an index into [`Accrete::shapes`] and the weight it is drawn at.
    pub shapes: Vec<(usize, u32)>,
}

/// One piece as it was laid: what a later pass needs to decide what
/// belongs in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Area {
    /// Its place in the order the pieces were laid; an [`Opening`] names
    /// its two areas by this.
    pub index: usize,
    /// The name of the shape that drew it.
    pub shape: String,
    /// The name of the district it was grown in.
    pub district: String,
    /// Every cell of its floor, in map coordinates. A liquid laid after
    /// growth takes out what it makes impassable, and
    /// [`Liquids`](crate::Liquids) over
    /// [`Anything`](crate::LiquidsOver::Anything) may take every cell, so
    /// a pass after it reads an area with none as one drowned whole.
    pub cells: Vec<Point>,
    /// The smallest rectangle holding them; `GridRect(0, 0, 0, 0)` for an
    /// area with none.
    pub bounds: GridRect,
    /// The largest rectangle made only of them: where a stamp is centred;
    /// `GridRect(0, 0, 0, 0)` for an area with none.
    pub inner: GridRect,
    /// For a piece painted from a prefab, the cells of its wall drawn as
    /// entries, in map coordinates: the only cells growth ever opens into
    /// it, each by its own join, and a loop never does. `None` for a piece
    /// drawn cell by cell, whose wall may be opened anywhere.
    pub entries: Option<Vec<Point>>,
}

/// A way between two areas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opening {
    /// The cells opened in the wall between them; the first is where the
    /// two were joined, and a mouth has more.
    pub cells: Vec<Point>,
    /// The direction that leads from the first area to the second.
    pub facing: Direction,
    /// The two areas, by [`Area::index`]: one area twice for a loop
    /// [`OpenLoops`](crate::OpenLoops) cut through its own wall.
    pub areas: (usize, usize),
    /// How they were joined.
    pub join: Join,
}

/// The cell a share of a side of `side` cells falls on, rounded: nought is
/// the first cell and a hundred the last, so a share names the same part
/// of a map at any size.
pub(crate) fn cell_at_share(pct: u32, side: i32) -> i32 {
    ((i64::from(pct) * i64::from(side - 1) + 50) / 100) as i32
}

/// A straight segment of rock growth may not cross, present at a chance
/// and shifted by a jitter, so one recipe bends its place round a
/// different wall each time it is built.
///
/// It is given in shares of the map, each 0 to 100, so a recipe lays it
/// at any size. No piece's body or the ring round it may take a cell of
/// it, so a barrier is never a shared wall a join could open: what lies
/// either side is reached only round its ends. One that may reach from
/// an edge to the opposite one is refused, since growth could never cross
/// to the far side; one that cuts off a corner is allowed, and the corner
/// stays rock.
///
/// The refusal asks of one barrier at a time, and of the narrowest piece
/// growth could lay. Two barriers that together reach edge to edge are
/// not refused, and neither is a gap at an end that only a narrower shape
/// than any the recipe draws could take: growth then stops at the
/// barrier, and a [`Require`](crate::Require) on the open share or the
/// route is what fails the place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Barrier {
    /// One end, as shares of the map's width and height.
    pub from: (u32, u32),
    /// The other end.
    pub to: (u32, u32),
    /// The chance in a hundred it is laid at all.
    pub chance_pct: u32,
    /// The furthest it is shifted, as a share of the width along a row and
    /// of the height along a column. Both ends move together, so the
    /// barrier keeps its length and slope and only its place changes.
    pub jitter_pct: u32,
}

/// A block of rock held out of growth at the middle of the map, so a place
/// grows in a ring round it, for a later pass such as
/// [`Basin`](crate::Basin) to fill. Its size is drawn afresh for each build.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reserve {
    /// The fewest and most cells wide.
    pub w: (i32, i32),
    /// The fewest and most cells tall.
    pub h: (i32, i32),
}

impl Reserve {
    /// The least room a reserve leaves between itself and each edge, so a
    /// piece can still pass round it.
    pub const MARGIN: i32 = 4;

    /// Whether it is a size that runs forward and leaves a way round on a
    /// `w` by `h` map.
    pub fn fits(&self, w: i32, h: i32) -> bool {
        self.w.0 > 0 && self.h.0 > 0 && self.w.0 <= self.w.1 && self.h.0 <= self.h.1 && self.w.1 + 2 * Self::MARGIN <= w && self.h.1 + 2 * Self::MARGIN <= h
    }
}

/// The rock a [`Reserve`] held out of growth on this build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reserved {
    /// Where it lies.
    pub bounds: GridRect,
}

/// How close to an edge a barrier's end may come before nothing can pass
/// it there: a piece needs a cell inside the border, and its body and
/// ring stand a cell clear of the barrier, so an end within this many
/// cells of the edge leaves no way round. It is the margin growth keeps,
/// the border and the ring.
const REACH: i32 = 2;

impl Barrier {
    /// Its two ends in cells on a `w` by `h` map, unshifted.
    fn ends(&self, w: i32, h: i32) -> (Point, Point) {
        let at = |(x, y): (u32, u32)| Point::new(cell_at_share(x, w), cell_at_share(y, h));
        (at(self.from), at(self.to))
    }

    /// Whether some shift its jitter allows lays it from one edge of a `w`
    /// by `h` map to the opposite one, so that growth on one side could
    /// never cross to the other. `atglyph-rules` refuses such a barrier when it
    /// loads a layout, by asking this.
    pub fn may_cut(&self, w: i32, h: i32) -> bool {
        let (a, b) = self.ends(w, h);
        // A shift `s` along a side of `n` cells lays the ends at `lo + s`
        // and `hi + s`; it cuts when the first is within reach of the near
        // edge and the second of the far one.
        let across = |lo: i32, hi: i32, n: i32, jitter: i32| (-jitter).max(n - 1 - REACH - hi) <= jitter.min(REACH - lo);
        across(a.x.min(b.x), a.x.max(b.x), w, cell_at_share(self.jitter_pct, w)) || across(a.y.min(b.y), a.y.max(b.y), h, cell_at_share(self.jitter_pct, h))
    }
}

/// A barrier that was laid: what a later pass needs to know which rock
/// growth was kept off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaidBarrier {
    /// Which barrier, by its place in [`Accrete::barriers`].
    pub index: usize,
    /// Its cells on the map, after the shift; a shift may carry some or
    /// all of it off.
    pub cells: Vec<Point>,
}

/// A drawn piece laid before anything grows, at a placement, for a place
/// to grow round: a landmark.
///
/// It is not a new kind of piece, only a new place for the first one.
/// [`Accrete`] lays it in the step that otherwise lays a district's shape
/// at a random point, and grows on exactly as it would have, every later
/// piece attached to a wall of what already stands, so the place is
/// joined to it by construction, through the cells its drawing marks as
/// entries, and the side it is reached from is the side its drawing opens
/// on. Walling a landmark off, growing the place apart and tunnelling in
/// was refused: it needs a tunnelling pass and a repair of what it cut
/// off, which accretion never needs.
///
/// A drawing and not any [`Shape`], since where it goes depends on which
/// way it faces: a piece for an edge backs onto the edge, and a long one
/// lies across the map along its length. Whatever grows against it opens
/// each way in by its own join, so a landmark meets the place in the
/// place's own grammar, a hall's mouth or a cell's door.
pub struct FirstPiece {
    /// The name its area carries and a failure names.
    name: String,
    /// Where it may go, one drawn for each attempt.
    at: Vec<Placement>,
    /// Each facing it may land in, the size it lays and the piece it draws.
    facings: Vec<(Facing, (i32, i32), Piece)>,
}

impl FirstPiece {
    /// `prefab` as the first piece, called `name`, laid at one of `at`,
    /// drawn afresh for each attempt so a place grown again is grown round
    /// it somewhere new, in a facing its drawing and `orient` both allow.
    ///
    /// An error naming it when `at` is empty, when it names a room, since
    /// no room stands before growth, when it names a point, or when the
    /// drawing could not be grown as an area of its own: no entry, an
    /// entry with nothing inside straight across, or nothing inside its
    /// wall.
    ///
    /// A point is refused because a landmark's place is drawn afresh for
    /// each attempt, so a place that failed is grown again round it
    /// somewhere new, and a corner fixed by the chain would grow every
    /// attempt round the same spot; nor can a corner fixed before the
    /// facing is drawn say where a piece that turns should lie.
    pub fn new(name: impl Into<String>, prefab: &Prefab, at: Vec<Placement>, orient: Orient) -> Result<Self, BuildError> {
        let name = name.into();
        let err = |reason: String| BuildError::new("accrete", format!("first piece {name}: {reason}"));
        if at.is_empty() {
            return Err(err("has no placement to be laid at".into()));
        }
        if let Some(room) = at.iter().find(|p| matches!(p, Placement::InRoom(_) | Placement::AnyRoom)) {
            return Err(err(format!("cannot be laid {room:?}, since no room stands before growth")));
        }
        if let Some(point) = at.iter().find(|p| matches!(p, Placement::At(_))) {
            return Err(err(format!("cannot be laid {point:?}, since its place is drawn afresh for each attempt and a fixed corner is not")));
        }
        let facings = grown_facings(&name, prefab, orient)?
            .into_iter()
            .map(|(f, piece)| {
                let size = piece.drawn.as_ref().map_or((0, 0), |d| (d.width(), d.height()));
                (f, size, piece)
            })
            .collect();
        Ok(Self { name, at, facings })
    }

    /// The name its area carries.
    pub fn name(&self) -> &str {
        &self.name
    }
}

/// Which way a [`Landmark`] divides the place grown round it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sides {
    /// What lies wholly west of its columns, and what lies wholly east.
    WestEast,
    /// What lies wholly north of its rows, and what lies wholly south.
    NorthSouth,
}

/// One side of a [`Landmark`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// West or north of it.
    Before,
    /// East or south of it.
    After,
}

impl Side {
    /// The side across from this one.
    pub fn other(self) -> Side {
        match self {
            Side::Before => Side::After,
            Side::After => Side::Before,
        }
    }
}

/// Where a [`FirstPiece`] landed, emitted once by [`Accrete`] when it lays
/// one, and the way it divides the place.
///
/// A cell is on a side only when it lies wholly beyond the piece's bounds
/// across the divide, not merely past its centre, so a way in on one side
/// and a way down on the other are a route that crosses the piece's whole
/// band. It divides across its length for a [`Placement::Span`], along
/// the edge for one against an edge, and across the map's longer side
/// otherwise; see [`RandomStart::beyond`](crate::dungeon::RandomStart::beyond).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Landmark {
    /// The name its [`FirstPiece`] was given, which its area carries and
    /// a failure round it names.
    pub name: String,
    /// The cells its drawing covers.
    pub bounds: GridRect,
    /// Which way it divides the place.
    pub sides: Sides,
}

impl Landmark {
    /// The side `p` lies on, or `None` for a cell level with the piece.
    pub fn side(&self, p: Point) -> Option<Side> {
        let (at, from, to) = match self.sides {
            Sides::WestEast => (p.x, self.bounds.x, self.bounds.right()),
            Sides::NorthSouth => (p.y, self.bounds.y, self.bounds.bottom()),
        };
        if at < from {
            Some(Side::Before)
        } else if at >= to {
            Some(Side::After)
        } else {
            None
        }
    }
}

/// Grows a place by accretion over a map of solid tile: a first piece,
/// then each later one attached to a wall of what already stands.
///
/// Every area is joined to one that was already joined, so every open cell
/// can be walked to from every other by construction. A piece fits only
/// where its body and the ring one cell round it are solid, which leaves
/// exactly one wall between two areas and never none.
///
/// How much is grown and how many districts there are is a share and a
/// density, never a count of cells of map, so one pass grows a small place
/// and a large one. How long it grows is its [`GrowthBudget`]: until a share
/// of the map is open, or for a number of attempts. Grown to a share, a
/// passage left with one way in is turned back to what it was carved
/// from, since nothing is ever put in a passage and a dead end should be
/// somewhere, and the place fails if the share is not reached before its
/// patience is spent.
///
/// The [`pieces`](Self::pieces) a place must hold are laid once the open
/// share passes [`late_pct`](Self::late_pct), each attached to a site of
/// what stands then rather than to the first piece, so a piece meant to
/// be found lies out along the frontier; growth goes on past the open
/// share until each is down, or within its attempts, and a place that
/// ends growth with one not laid fails, for
/// [`Chain::run_retrying`](crate::Chain::run_retrying) to grow it again.
/// A piece painted from a prefab, as a [`PrefabShape`
/// ](crate::prefab::PrefabShape) draws, is entered only at its entries and
/// by its own join, whichever piece is attached to which, is never taken
/// back for having one way in, and is published as a
/// [`Stamped`] besides its area, so its marks are
/// filled as a stamp's are.
///
/// With a [`first`](Self::first) piece, that is the first piece, laid at
/// its placement and published as a [`Landmark`] besides its area and its
/// [`Stamped`]; a place grown again from a failed attempt draws its
/// placement afresh, and one where it fits nowhere in as many tries as its
/// budget allows a first piece fails by its name. Without one, nothing
/// draws from the stream for it,
/// so every place grown without one is the place it always was.
///
/// Which of a drawn piece's own sites may meet a frontier site is its
/// [`DoorSites`]: any, or one a side chosen by a ray, as Brogue chooses a
/// room's doors; every site of a laid piece goes on the frontier either way.
/// Under [`GrowthBudget::Attempts`] a piece may come with a [`Hallway`] it
/// is reached through, laid as an area of its own that is not a room.
///
/// A [`Barrier`] present on this build is drawn before anything else and
/// kept clear as the border is, and further: a ring may stand on the
/// border, but no body or ring may take a barrier's cells, so no join or
/// later loop opens through one and what grows on one side reaches the
/// other only round its ends.
pub struct Accrete {
    /// The tile a piece's body is carved from.
    pub floor: TileId,
    /// The tile a [`Join::Door`] opens as.
    pub door: TileId,
    /// Every shape a district may draw.
    pub shapes: Vec<Box<dyn Shape>>,
    /// Every district the mix may scatter.
    pub districts: Vec<District>,
    /// Each an index into `districts` and the weight a seed draws it at.
    pub mix: Vec<(usize, u32)>,
    /// District seeds per ten thousand cells of map, rounded, at least one.
    pub districts_per_10k: u32,
    /// How long growth goes on, and how many times a first piece is drawn
    /// before the place fails for want of one.
    pub budget: GrowthBudget,
    /// Rock growth goes round, each laid at its own chance; none for a
    /// place grown wherever it can.
    pub barriers: Vec<Barrier>,
    /// The tile a [`Join::Locked`] is laid as: a door, for whoever reads
    /// the [`Opening`] to keep locked.
    pub locked: TileId,
    /// The tile a [`Join::Sealed`] is laid as.
    pub sealed: TileId,
    /// The pieces the place must hold, each laid once and joined by its
    /// own [`Shape::join`]; none for a place of the districts alone.
    pub pieces: Vec<Box<dyn Shape>>,
    /// The share of the map, in a hundred, open before the pieces are laid;
    /// no more than the share [`GrowthBudget::Open`] grows to.
    pub late_pct: u32,
    /// The piece laid first, at a placement, for the place to grow round;
    /// `None` for a first piece drawn by a district at a random point.
    pub first: Option<FirstPiece>,
    /// The shapes, each by its place in [`shapes`](Self::shapes) and the
    /// weight it is drawn at, the first piece is drawn from when no
    /// [`first`](Self::first) piece is given: a shape too large to be found
    /// room for once growth is under way, which no district need draw.
    /// Empty for a first piece drawn by a district at a random point. One
    /// shape alone is taken without a draw.
    pub opening: Vec<(usize, u32)>,
    /// Where on the map the opening piece is laid.
    pub opening_at: OpeningAt,
    /// Which of a drawn piece's sites may join it; whichever, every site of
    /// a laid piece goes on the frontier.
    pub doors: DoorSites,
    /// Rock held out of growth at the middle of the map, published as
    /// [`Reserved`]; `None` for a place grown wherever it can.
    pub reserve: Option<Reserve>,
    /// The straight hallway a drawn piece may come with, rolled only under
    /// [`GrowthBudget::Attempts`]; `None` for pieces joined where they
    /// stand.
    pub hallway: Option<Hallway>,
}

/// A straight hallway a drawn piece is reached through, as Brogue bolts one
/// onto a room it designs, so rooms stand apart down short corridors
/// rather than wall to wall.
///
/// Each attempt of [`GrowthBudget::Attempts`] rolls one at `chance_pct`,
/// once its piece's joining sites are chosen. It leaves the piece from one
/// of those sites: the four directions are shuffled and the first is taken
/// that has a site whose `reach` straight out stays on the map, with the
/// piece's bounds centred on it as Brogue designs a room at the middle of
/// its map, and whose longest hallway keeps a wall from the piece all the
/// way, so it never runs into or along the piece it leaves; with none
/// there is no hallway. Its length is drawn from `across` east or west and
/// `down` north or south, and that many cells of floor run straight out
/// from the site: the site itself, opened as a [`Join::Arch`] between the
/// piece and the hallway, and the rest an [`Area`] named `name` that is
/// not a room. The pair is then joined to the place only at the hallway's
/// far end, the cell straight past its last, and also either side of that
/// last cell when the `oblique_pct` roll succeeds, by the piece's own
/// join, while every site of both still goes on the frontier for what
/// grows on later. A hallway always has those two ways, so it is never
/// taken back for leading nowhere.
///
/// A piece painted from a prefab is entered only by its own join at its
/// entries, so it never takes a hallway.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hallway {
    /// The shape name a hallway's [`Area`] carries.
    pub name: String,
    /// The chance, in a hundred, that an attempt rolls one.
    pub chance_pct: u32,
    /// The least and most cells long, the arch included, running east or
    /// west; Brogue's are 5 and 15.
    pub across: (i32, i32),
    /// The least and most cells long, the arch included, running north or
    /// south; Brogue's are 2 and 9.
    pub down: (i32, i32),
    /// How many cells out from its site, east or west and north or south,
    /// must still be on the map for a hallway to leave that way; Brogue's
    /// are 15 and 9.
    pub reach: (i32, i32),
    /// The chance, in a hundred, that the far end may also be joined from
    /// either side; Brogue's is 15.
    pub oblique_pct: u32,
    /// How many attempts at the end roll none: an attempt rolls one only
    /// while its number, counted from nought as Brogue counts, is at most
    /// the attempts less this. Brogue's is 5, which of 35 attempts leaves
    /// the last four without, so a place's last pieces are laid where they
    /// stand.
    pub none_in_last: u32,
}

/// How long [`Accrete`] grows.
///
/// A share is the engine's own rule, so a small map and a large one are
/// grown as full. Attempts are Brogue's: a fixed number of rooms tried,
/// each laid wherever it first fits or thrown away, so how full a place
/// grows is left to how the pieces happen to pack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrowthBudget {
    /// Until `open_pct` of the map, in a hundred, is open and every owed
    /// piece is laid, each attempt drawing a frontier site and a piece for
    /// it; growth gives up once `patience` attempts in a row lay nothing,
    /// and the place fails if it fell short of the share. A first piece
    /// is drawn up to `patience` times.
    Open {
        /// The share of the map, in a hundred, to open before stopping.
        open_pct: u32,
        /// How many attempts in a row may fail before growth gives up.
        patience: u32,
    },
    /// `attempts` attempts, or until `most` pieces stand, the first piece
    /// among them. Each attempt draws one piece and tries it against every
    /// frontier site, in an order shuffled afresh for each attempt, with
    /// every one of its own sites that faces back and may join it, as
    /// [`Accrete::doors`] says, and lays it at the first
    /// fit; an attempt where nothing fits is spent and the piece thrown
    /// away. Nothing is taken back for leading nowhere and no share is
    /// asked for, so a place fails only for an owed piece not laid. A first
    /// piece is drawn up to `attempts` times. Brogue's recipe is 35 attempts
    /// and at most 36 pieces, the first included.
    Attempts {
        /// How many pieces are drawn, whether or not each is laid.
        attempts: u32,
        /// The most pieces the place holds, the first one included.
        most: u32,
    },
}

impl GrowthBudget {
    /// How many times a first piece is drawn before the place fails.
    fn tries(self) -> u32 {
        match self {
            GrowthBudget::Open { patience, .. } => patience,
            GrowthBudget::Attempts { attempts, .. } => attempts,
        }
    }
}

/// Where [`Accrete::opening`]'s piece is laid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OpeningAt {
    /// Wherever on the map it fits, drawn where its own size allows.
    #[default]
    Anywhere,
    /// With its bounds centred on the map, as Brogue draws its first room;
    /// a piece that does not fit there is drawn again.
    Centred,
}

/// Which of a drawn piece's sites may join it to what already stands.
///
/// It says only where the piece itself is met: once laid, every one of its
/// sites goes on the frontier whichever this is, so what grows on later may
/// meet it anywhere along its wall.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DoorSites {
    /// Every site, the engine's own rule, so a piece is tried at each one
    /// that faces back.
    #[default]
    Any,
    /// At most one site facing each way, chosen once for the piece before
    /// it is tried anywhere. Of its sites, in the piece's own order, each is
    /// kept whose ray of `ray` cells straight out crosses neither the piece
    /// nor a site already kept; then one kept site facing each way is drawn
    /// uniformly. A ray is never cut short by an edge, since the piece has
    /// no place on the map yet, so leaving the map is no failure. So no way
    /// in opens where the piece wraps round to face its own wall, as across
    /// a notch, and the piece is met at four places at most. A painted
    /// piece's entries are its sites, and are chosen among the same way.
    ///
    /// From Brogue, which chooses a room's door sites as it designs the
    /// room, with a ray of ten.
    OnePerSide {
        /// How many cells out the ray runs; nought keeps every site.
        ray: i32,
    },
}

impl DoorSites {
    /// The sites of `piece` that may join it, each with the direction that
    /// leads out of the piece through it: every one under
    /// [`Any`](Self::Any), drawing nothing, and under
    /// [`OnePerSide`](Self::OnePerSide) at most one a direction, in the
    /// order of [`Direction::CARDINALS`]. Each call under `OnePerSide`
    /// draws afresh, so a piece's sites are chosen once, by
    /// [`Candidate::draw`], and read from there.
    pub(crate) fn joining(self, piece: &Piece, rng: &mut dyn RngCore) -> Vec<(Point, Direction)> {
        let DoorSites::OnePerSide { ray } = self else { return piece.sites.clone() };
        // The piece and every site kept so far, on a grid a cell larger
        // than its body each way, which holds every site; a ray past it
        // meets neither.
        let room = bounds_of(&piece.cells).inflate(1);
        let mut taken = BitGrid::new(room.width, room.height);
        for c in &piece.cells {
            taken.insert(*c - room.origin());
        }
        let mut kept = Vec::new();
        for &(site, facing) in &piece.sites {
            let step = facing.offset();
            if (1..=ray).all(|k| !taken.contains(site.offset(step.x * k, step.y * k) - room.origin())) {
                taken.insert(site - room.origin());
                kept.push((site, facing));
            }
        }
        let mut joining = Vec::new();
        for d in Direction::CARDINALS {
            let facing: Vec<Point> = kept.iter().filter(|(_, f)| *f == d).map(|(q, _)| *q).collect();
            if !facing.is_empty() {
                joining.push((facing[rng.random_range(0..facing.len())], d));
            }
        }
        joining
    }
}

/// A piece drawn for one attempt and the sites it may be joined at, chosen
/// once, as Brogue chooses a room's doors as it designs the room.
///
/// Both growth loops make one with [`draw`](Self::draw) and then try only
/// this value against the frontier, so the sites it is met at are the ones
/// chosen, never a second draw. Between the two steps is the place for
/// anything that reshapes a drawn piece before it is tried: it takes a
/// candidate and gives back one whose joining sites are its own.
pub(crate) struct Candidate {
    /// The piece as it will be laid.
    pub(crate) piece: Piece,
    /// The sites, piece-local, that may meet a frontier site, each with
    /// the direction that leads out of the piece through it.
    pub(crate) joining: Vec<(Point, Direction)>,
    /// The hallway it is reached through, in the same frame as the piece;
    /// `None` for a piece joined where it stands.
    pub(crate) hallway: Option<DrawnHallway>,
}

/// A hallway drawn for a [`Candidate`], in the candidate's frame.
pub(crate) struct DrawnHallway {
    /// Its floor past the arch, laid as an area of its own.
    pub(crate) piece: Piece,
    /// The piece's site it leaves by, opened as an arch between the two.
    pub(crate) arch: Point,
    /// The direction it runs, out of the piece.
    pub(crate) out: Direction,
}

impl Candidate {
    /// One piece from `shape`, its joining sites chosen as `doors` says.
    fn draw(shape: &dyn Shape, doors: DoorSites, rng: &mut dyn RngCore) -> Self {
        let piece = shape.draw(rng);
        let joining = doors.joining(&piece, rng);
        Candidate { piece, joining, hallway: None }
    }

    /// Whether the piece and its hallway, moved by `by`, both fit.
    fn fits(&self, terrain: &Terrain, walkable: &[bool], ground: &Ground, by: Point) -> bool {
        fits(terrain, walkable, ground, &self.piece, by) && self.hallway.as_ref().is_none_or(|h| fits(terrain, walkable, ground, &h.piece, by))
    }
}

/// `p` moved `k` cells toward `d`.
fn along(p: Point, d: Direction, k: i32) -> Point {
    let step = d.offset();
    p.offset(step.x * k, step.y * k)
}

impl Hallway {
    /// The lengths a hallway running toward `d` is drawn from, and how far
    /// out from its site must stay on the map.
    fn axis(&self, d: Direction) -> ((i32, i32), i32) {
        match d {
            Direction::East | Direction::West => (self.across, self.reach.0),
            _ => (self.down, self.reach.1),
        }
    }

    /// Whether attempt `attempt`, counted from nought, of `attempts` rolls
    /// a hallway. One past the window draws nothing.
    fn rolls(&self, attempt: u32, attempts: u32, rng: &mut dyn RngCore) -> bool {
        attempts.checked_sub(self.none_in_last).is_some_and(|last| attempt <= last) && rng.random_range(0..100) < self.chance_pct
    }

    /// `drawn` with a hallway out of one of its joining sites, then joined
    /// only at the hallway's far end; `drawn` as it was when it is painted
    /// or no site may take one. `map` is the place's bounds. The pair is
    /// moved together so no cell of either is negative.
    fn lead(&self, mut drawn: Candidate, map: GridRect, rng: &mut dyn RngCore) -> Candidate {
        if drawn.piece.drawn.is_some() {
            return drawn;
        }
        let room = &drawn.piece;
        let body = |q: Point| room.cells.binary_search_by_key(&(q.y, q.x), |c| (c.y, c.x)).is_ok();
        let extent = bounds_of(&room.cells);
        let centred = Point::new(map.x + (map.width - extent.width) / 2 - extent.x, map.y + (map.height - extent.height) / 2 - extent.y);
        // Its reach on the map, and its longest hallway a wall from the
        // piece all the way, so a site in a notch never runs one along the
        // piece's own side.
        let leads = |q: Point, d: Direction| {
            let ((_, longest), reach) = self.axis(d);
            map.contains(along(q, d, reach) + centred) && (1..longest).all(|k| (-1..=1).all(|dy| (-1..=1).all(|dx| !body(along(q, d, k).offset(dx, dy)))))
        };
        let mut dirs = Direction::CARDINALS;
        dirs.shuffle(rng);
        let Some((site, out)) = dirs.iter().find_map(|d| {
            let sites: Vec<Point> = drawn.joining.iter().filter(|(q, f)| f == d && leads(*q, *d)).map(|(q, _)| *q).collect();
            match sites.len() {
                0 => None,
                1 => Some((sites[0], *d)),
                n => Some((sites[rng.random_range(0..n)], *d)),
            }
        }) else {
            return drawn;
        };
        let ((lo, hi), _) = self.axis(out);
        let length = rng.random_range(lo..=hi);
        let oblique = rng.random_range(0..100) < self.oblique_pct;
        // The site is the hallway's first cell of floor, opened as the arch.
        let cells: Vec<Point> = (1..length).map(|k| along(site, out, k)).collect();
        let last = along(site, out, length - 1);
        let mut ends = vec![(along(last, out, 1), out)];
        if oblique {
            ends.extend(out.perpendicular().map(|p| (along(last, p, 1), p)));
        }
        ends.retain(|(q, _)| !body(*q) && !cells.contains(q));
        let (x0, y0) = cells.iter().fold((0, 0), |(x, y), c| (c.x.min(x), c.y.min(y)));
        let shift = Point::new(-x0, -y0);
        for c in &mut drawn.piece.cells {
            *c += shift;
        }
        for (q, _) in &mut drawn.piece.sites {
            *q += shift;
        }
        drawn.joining = ends.into_iter().map(|(q, d)| (q + shift, d)).collect();
        drawn.hallway = Some(DrawnHallway { piece: Piece::from_cells(cells.iter().map(|c| *c + shift).collect()), arch: site + shift, out });
        drawn
    }
}

/// What one piece is laid as.
struct Laying<'a> {
    /// The name its area carries.
    name: &'a str,
    /// Whether it emits a room.
    room: bool,
    /// For a painted piece, the join every way into it takes; `None` for
    /// one whose ways in are each joined by what grew against them.
    join: Option<Join>,
    /// The district it was grown in, by its place in the list.
    district: usize,
    /// Whether it stays however many ways in it has.
    stays: bool,
}

impl<'a> Laying<'a> {
    /// `piece` drawn by `shape` in `district`: kept whatever ways it has
    /// when `required` or painted, and entered by its shape's join when
    /// painted.
    fn of(shape: &'a dyn Shape, piece: &Piece, district: usize, required: bool) -> Self {
        let painted = piece.drawn.is_some();
        Laying { name: shape.name(), room: shape.is_room(), join: painted.then(|| shape.join()), district, stays: required || painted }
    }
}

/// Whether growth reads `p` as uncarved, what a piece may be laid over:
/// on the map and not walkable now. Wider than the crate's solid, opaque
/// and not passable, so a shut door or a liquid nobody walks counts too.
fn uncarved(terrain: &Terrain, walkable: &[bool], p: Point) -> bool {
    terrain.get(p).is_some_and(|t| !walkable[t.index()])
}

/// Whether the frontier site at `site`, facing out, still leads anywhere:
/// one another piece has since grown over or against does not.
fn leads_on(terrain: &Terrain, walkable: &[bool], ground: &Ground, site: Point, facing: Direction) -> bool {
    let beyond = site + facing.offset();
    uncarved(terrain, walkable, site) && ground.holds(beyond) && uncarved(terrain, walkable, beyond)
}

/// Where growth may stand: the map inside its border, less every cell a
/// body may not take: one its ring would put beside a barrier, and every
/// cell a painted piece laid, so nothing grows into its wall.
struct Ground {
    inner: GridRect,
    kept: BitGrid,
}

impl Ground {
    fn holds(&self, p: Point) -> bool {
        self.inner.contains(p) && !self.kept.contains(p)
    }
}

/// Every cell `prefab` paints or draws as an entry, prefab-local.
fn painted(prefab: &Prefab) -> impl Iterator<Item = Point> + '_ {
    GridRect::new(0, 0, prefab.width(), prefab.height()).cells().filter(|q| prefab.tile(*q).is_some() || prefab.entries().contains(q))
}

/// Whether `piece` moved by `by` lies where growth may stand with its body
/// and the ring round it all solid. A painted piece's wall may run past
/// the ring, and every cell of it there must be solid ground as well, so
/// it never paints over what stands.
fn fits(terrain: &Terrain, walkable: &[bool], ground: &Ground, piece: &Piece, by: Point) -> bool {
    let clear = |p: Point| (-1..=1).all(|dy| (-1..=1).all(|dx| uncarved(terrain, walkable, p.offset(dx, dy))));
    if !piece.cells.iter().all(|c| ground.holds(*c + by) && clear(*c + by)) {
        return false;
    }
    let Some(drawn) = &piece.drawn else { return true };
    let body = |q: Point| piece.cells.binary_search_by_key(&(q.y, q.x), |c| (c.y, c.x)).is_ok();
    let ringed = |q: Point| (-1..=1).any(|dy| (-1..=1).any(|dx| body(q.offset(dx, dy))));
    painted(drawn).filter(|q| !ringed(*q)).all(|q| ground.holds(q + by) && uncarved(terrain, walkable, q + by))
}

/// One of `rows` by weight; `None` when nothing carries weight.
fn draw_weighted(rows: &[(usize, u32)], rng: &mut dyn RngCore) -> Option<usize> {
    let weights: Vec<u32> = rows.iter().map(|(_, w)| *w).collect();
    let total = weights.iter().try_fold(0u32, |sum, w| sum.checked_add(*w)).filter(|t| *t > 0)?;
    Some(rows[pick_weighted(&weights, rng.random_range(0..total))].0)
}

/// What growth has laid so far.
struct Grown {
    owner: Grid<u32>,
    ground: Ground,
    /// Which tiles can be walked on, by tile.
    walkable: Vec<bool>,
    areas: Vec<Area>,
    /// Whether each area's shape draws rooms.
    rooms: Vec<bool>,
    /// Whether each area stays however many ways it has: a piece the place
    /// must hold, or one painted from a prefab.
    stays: Vec<bool>,
    /// For a painted piece, its own join, which every way into it is.
    joins: Vec<Option<Join>>,
    /// The tiles each area's cells were carved from, cell for cell.
    under: Vec<Vec<TileId>>,
    /// Each opening, and the tiles its cells were opened from.
    openings: Vec<(Opening, Vec<TileId>)>,
    frontier: Vec<(Point, Direction, usize)>,
    open: u32,
    /// Each painted piece as it was laid.
    stamps: Vec<Stamped>,
}

impl Accrete {
    fn err(reason: impl Into<String>) -> BuildError {
        BuildError::new("accrete", reason)
    }

    /// What can be told is wrong before a cell is drawn, so a mistake in
    /// how the pass was built is one error and not a panic mid-growth.
    fn check(&self, w: i32, h: i32) -> Result<(), BuildError> {
        if self.shapes.is_empty() || self.districts.is_empty() {
            return Err(Self::err("it has no shapes or no districts to draw from"));
        }
        // In range, and adding up to more than nought without overflowing:
        // exactly what `draw_weighted` needs to hand back a row.
        let weighs = |rows: &[(usize, u32)], len: usize| {
            rows.iter().all(|(i, _)| *i < len) && rows.iter().try_fold(0u32, |sum, (_, w)| sum.checked_add(*w)).is_some_and(|total| total > 0)
        };
        if !self.opening.is_empty() && !weighs(&self.opening, self.shapes.len()) {
            return Err(Self::err("its opening names a shape it does not have or none with a weight, or the weights overflow a u32"));
        }
        if !weighs(&self.mix, self.districts.len()) {
            return Err(Self::err("its mix names no district with a weight, or the weights overflow a u32"));
        }
        for d in &self.districts {
            if !weighs(&d.shapes, self.shapes.len()) {
                return Err(Self::err(format!("district {:?} names no shape with a weight, or the weights overflow a u32", d.name)));
            }
        }
        for (i, b) in self.barriers.iter().enumerate() {
            if [b.from.0, b.from.1, b.to.0, b.to.1, b.chance_pct, b.jitter_pct].iter().any(|pct| *pct > 100) {
                return Err(Self::err(format!("barrier {i} has a share past a hundred")));
            }
            if b.may_cut(w, h) {
                return Err(Self::err(format!("barrier {i} may reach from one edge of a {w}x{h} map to the opposite, and growth could never cross it")));
            }
        }
        if self.reserve.is_some_and(|r| !r.fits(w, h)) {
            return Err(Self::err(format!("its reserve leaves no way round on a {w}x{h} map")));
        }
        let stops_at = match self.budget {
            GrowthBudget::Open { open_pct, .. } => open_pct,
            GrowthBudget::Attempts { .. } => 100,
        };
        if self.late_pct > stops_at {
            return Err(Self::err(format!("its pieces wait for {}% open, past the {stops_at}% growth stops at", self.late_pct)));
        }
        if let Some(hallway) = &self.hallway {
            if matches!(self.budget, GrowthBudget::Open { .. }) {
                return Err(Self::err("its hallway is rolled only by an attempt of GrowthBudget::Attempts, and it grows to an open share"));
            }
            if [hallway.across, hallway.down].iter().any(|(lo, hi)| *lo < 2 || lo > hi) {
                return Err(Self::err("its hallway's lengths must be at least 2, the arch and a cell past it, the least no more than the most"));
            }
        }
        Ok(())
    }

    /// The tile a join opens its cell as.
    fn tile_of(&self, join: Join) -> TileId {
        match join {
            Join::Door => self.door,
            Join::Arch | Join::Mouth(_) => self.floor,
            Join::Locked(_) => self.locked,
            Join::Sealed => self.sealed,
        }
    }

    /// Carves `piece` moved by `by`, or paints it when it was drawn, and
    /// records it as `laying` says, with every site but those it was
    /// `joined` at added to the frontier. Returns its index.
    fn lay(&self, ctx: &mut BaseContext, grown: &mut Grown, piece: &Piece, by: Point, laying: Laying<'_>, joined: &[Point]) -> usize {
        let index = grown.areas.len();
        let body: Vec<Point> = piece.cells.iter().map(|c| *c + by).collect();
        let before: Vec<TileId> = body.iter().map(|c| ctx.terrain().get(*c).expect("a piece that fits is on the map")).collect();
        let (cells, under, entries) = match &piece.drawn {
            None => {
                for c in &body {
                    ctx.terrain_mut().set(*c, self.floor);
                }
                (body, before, None)
            }
            Some(drawn) => {
                drawn.stamp(ctx.terrain_mut(), by);
                for q in painted(drawn) {
                    grown.ground.kept.insert(q + by);
                }
                for c in &body {
                    grown.ground.kept.insert(*c);
                }
                // Its floor is what it painted to be walked on; a pillar
                // inside its wall is no more floor than the wall is.
                let walkable = |c: &Point| ctx.terrain().get(*c).is_some_and(|t| grown.walkable[t.index()]);
                let (cells, under): (Vec<Point>, Vec<TileId>) = body.iter().zip(before).filter(|(c, _)| walkable(c)).map(|(c, t)| (*c, t)).unzip();
                let marks = drawn.marks().iter().map(|(ch, q)| (*ch, *q + by)).collect();
                grown.stamps.push(Stamped { bounds: GridRect::new(by.x, by.y, drawn.width(), drawn.height()), marks, prefab: drawn.key() });
                (cells, under, Some(drawn.entries().iter().map(|q| *q + by).collect()))
            }
        };
        for c in &cells {
            grown.owner.set(*c, index as u32 + 1);
        }
        grown.under.push(under);
        grown.rooms.push(laying.room);
        grown.stays.push(laying.stays);
        grown.joins.push(laying.join);
        grown.open += cells.len() as u32;
        // A painted piece behind a lock or a seal grows nothing past it:
        // its spare entries stay wall, so all a lock keeps is the piece,
        // never a part of the place the way on runs through. The first
        // piece is joined to nothing and keeps its sites, or nothing grows.
        let shut = !joined.is_empty() && matches!(laying.join, Some(Join::Locked(_) | Join::Sealed));
        if !shut {
            grown.frontier.extend(piece.sites.iter().map(|(q, d)| (*q + by, *d, index)).filter(|(q, _, _)| !joined.contains(q)));
        }
        let bounds = bounds_of(&cells);
        grown.areas.push(Area {
            index,
            shape: laying.name.to_string(),
            district: self.districts[laying.district].name.clone(),
            inner: largest_rect(&cells, bounds),
            bounds,
            cells,
            entries,
        });
        index
    }

    /// Grows until `want`, a hundred times the open cells asked for, is
    /// open and nothing is owed, or until `patience` attempts in a row lay
    /// nothing, taking back what leads nowhere and growing again from what
    /// is left, for up to [`ROUNDS`] rounds.
    fn grow_to_share(
        &self,
        ctx: &mut BaseContext,
        grown: &mut Grown,
        pending: &mut Vec<usize>,
        district_at: &impl Fn(Point) -> usize,
        want: u32,
        patience: u32,
    ) {
        let total = (ctx.terrain().bounds().width * ctx.terrain().bounds().height) as u32;
        for round in 1..=ROUNDS {
            let mut spent = 0;
            while (grown.open * 100 < want || !pending.is_empty()) && spent < patience && !grown.frontier.is_empty() {
                let i = ctx.rng().random_range(0..grown.frontier.len());
                let (site, facing, _) = grown.frontier[i];
                if !leads_on(ctx.terrain(), &grown.walkable, &grown.ground, site, facing) {
                    grown.frontier.swap_remove(i);
                    continue;
                }
                let district = district_at(site);
                // Past the late share every attempt is one of the pieces
                // still owed, so none waits on the districts' luck.
                let owed = (!pending.is_empty() && grown.open * 100 >= self.late_pct * total).then(|| ctx.rng().random_range(0..pending.len()));
                let shape = self.shape_for(owed.map(|k| pending[k]), district, ctx.rng());
                // Its joining sites are chosen here, once; anything that
                // reshapes the piece before it is tried does so next.
                let drawn = Candidate::draw(shape, self.doors, ctx.rng());
                let mut meets: Vec<Point> = drawn.joining.iter().filter(|(_, d)| *d == facing.opposite()).map(|(q, _)| *q).collect();
                meets.shuffle(ctx.rng());
                let Some(by) = meets.iter().map(|q| site - *q).find(|by| drawn.fits(ctx.terrain(), &grown.walkable, &grown.ground, *by)) else {
                    spent += 1;
                    continue;
                };
                spent = 0;
                if let Some(k) = owed {
                    pending.remove(k);
                }
                self.attach(ctx, grown, (i, by), shape, &drawn, Laying::of(shape, &drawn.piece, district, owed.is_some()));
            }
            // What was grown to fill the share may itself lead nowhere, so
            // the last round's trim always stands.
            if self.trim(ctx, grown) == 0 || round == ROUNDS {
                break;
            }
        }
    }

    /// Grows for `attempts` attempts or until `most` pieces stand, each
    /// attempt one piece tried against every frontier site in a fresh
    /// order and laid at the first that takes it, or thrown away.
    fn grow_by_attempts(
        &self,
        ctx: &mut BaseContext,
        grown: &mut Grown,
        pending: &mut Vec<usize>,
        district_at: &impl Fn(Point) -> usize,
        attempts: u32,
        most: u32,
    ) {
        let map = ctx.terrain().bounds();
        let total = (map.width * map.height) as u32;
        for attempt in 0..attempts {
            if grown.areas.len() >= most as usize {
                break;
            }
            // Skipping what leads nowhere costs the attempt nothing.
            let (terrain, walkable, ground) = (ctx.terrain(), &grown.walkable, &grown.ground);
            grown.frontier.retain(|(site, facing, _)| leads_on(terrain, walkable, ground, *site, *facing));
            if grown.frontier.is_empty() {
                break;
            }
            grown.frontier.shuffle(ctx.rng());
            // The piece is drawn before any site is chosen, so it is drawn
            // in the district of the first site the attempt will try.
            let district = district_at(grown.frontier[0].0);
            let owed = (!pending.is_empty() && grown.open * 100 >= self.late_pct * total).then(|| ctx.rng().random_range(0..pending.len()));
            let shape = self.shape_for(owed.map(|k| pending[k]), district, ctx.rng());
            // Its joining sites are chosen here, once, and a hallway it
            // comes with leaves by one of them and takes their place.
            let mut drawn = Candidate::draw(shape, self.doors, ctx.rng());
            if let Some(hallway) = &self.hallway
                && hallway.rolls(attempt, attempts, ctx.rng())
            {
                drawn = hallway.lead(drawn, map, ctx.rng());
            }
            drawn.joining.shuffle(ctx.rng());
            let found = grown.frontier.iter().enumerate().find_map(|(i, (site, facing, _))| {
                let back = drawn.joining.iter().filter(|(_, d)| *d == facing.opposite());
                back.map(|(q, _)| *site - *q).find(|by| drawn.fits(ctx.terrain(), &grown.walkable, &grown.ground, *by)).map(|by| (i, by))
            });
            // Nowhere took it: the attempt is spent and the piece thrown away.
            let Some((i, by)) = found else { continue };
            if let Some(k) = owed {
                pending.remove(k);
            }
            self.attach(ctx, grown, (i, by), shape, &drawn, Laying::of(shape, &drawn.piece, district, owed.is_some()));
        }
    }

    /// The shape an attempt draws from: the owed piece `owed` names, or
    /// one of `district`'s shapes by weight.
    fn shape_for(&self, owed: Option<usize>, district: usize, rng: &mut dyn RngCore) -> &dyn Shape {
        match owed {
            Some(k) => self.pieces[k].as_ref(),
            None => self.shapes[draw_weighted(&self.districts[district].shapes, rng).expect("checked")].as_ref(),
        }
    }

    /// Lays `drawn`, its piece drawn by `shape`, where `at` says: moved by
    /// its offset to meet the frontier site at its index. Opens the wall
    /// between what meets the site and the area the site belongs to by the
    /// join one of the two calls for. With a hallway, that is the hallway,
    /// laid first, and the piece is laid after it, joined to it by an arch
    /// at the site it leaves by.
    fn attach(&self, ctx: &mut BaseContext, grown: &mut Grown, at: (usize, Point), shape: &dyn Shape, drawn: &Candidate, laying: Laying<'_>) {
        let (i, by) = at;
        let (site, facing, from) = grown.frontier.swap_remove(i);
        let Some(hall) = &drawn.hallway else {
            let to = self.lay(ctx, grown, &drawn.piece, by, laying, &[site]);
            self.open(ctx, grown, (from, to), site, facing, shape.join());
            return;
        };
        let arch = hall.arch + by;
        let name = &self.hallway.as_ref().expect("only a pass with a hallway draws one").name;
        let corridor = Laying { name, room: false, join: None, district: laying.district, stays: laying.stays };
        let led = self.lay(ctx, grown, &hall.piece, by, corridor, &[site, arch]);
        self.open(ctx, grown, (from, led), site, facing, shape.join());
        let to = self.lay(ctx, grown, &drawn.piece, by, laying, &[arch]);
        self.open(ctx, grown, (led, to), arch, hall.out.opposite(), Join::Arch);
    }

    /// Opens the wall cell `site` between `areas`, `facing` leading from
    /// the first to the second, by `join`, unless a painted one of the two
    /// is entered by its own, and records the opening.
    fn open(&self, ctx: &mut BaseContext, grown: &mut Grown, areas: (usize, usize), site: Point, facing: Direction, join: Join) {
        let (from, to) = areas;
        // A painted piece is entered by its own join, whichever of
        // the two was attached to the other.
        let join = grown.joins[to].or(grown.joins[from]).unwrap_or(join);
        // Only an entry of a painted piece is ever opened into it.
        let entry = |q: Point| [from, to].iter().all(|a| grown.areas[*a].entries.as_ref().is_none_or(|e| e.contains(&q)));
        let mut cells = vec![site];
        let mut under = vec![ctx.terrain().get(site).expect("a site is on the map")];
        ctx.terrain_mut().set(site, self.tile_of(join));
        if let Join::Mouth(width) = join {
            // Widen along the wall while the same two areas face each
            // other across it, a cell to one side and then the other,
            // so the mouth is centred on the join where both allow.
            let sides = facing.perpendicular();
            let mut next = [site + sides[0].offset(), site + sides[1].offset()];
            let mut shut = [false, false];
            let mut turn = 0;
            while cells.len() < width as usize && !(shut[0] && shut[1]) {
                let k = turn % 2;
                turn += 1;
                if shut[k] {
                    continue;
                }
                let q = next[k];
                let across = uncarved(ctx.terrain(), &grown.walkable, q)
                    && entry(q)
                    && grown.owner.get(q - facing.offset()).copied() == Some(from as u32 + 1)
                    && grown.owner.get(q + facing.offset()).copied() == Some(to as u32 + 1);
                if !across {
                    shut[k] = true;
                    continue;
                }
                under.push(ctx.terrain().get(q).expect("solid, so on the map"));
                ctx.terrain_mut().set(q, self.floor);
                cells.push(q);
                next[k] = q + sides[k].offset();
            }
        }
        grown.open += cells.len() as u32;
        grown.openings.push((Opening { cells, facing, areas: (from, to), join }, under));
    }

    /// Turns every passage that leads nowhere back into what it was carved
    /// from, with the opening into it, until none is left, and renumbers
    /// what remains. Returns how many went.
    ///
    /// A passage holds nothing, so one with a single way in is a walk to a
    /// wall. Taking one away may leave the passage it hung from leading
    /// nowhere in its turn, so it repeats.
    fn trim(&self, ctx: &mut BaseContext, grown: &mut Grown) -> usize {
        let mut gone = vec![false; grown.areas.len()];
        let mut left = gone.len();
        loop {
            let ways = |i: usize| grown.openings.iter().filter(|(o, _)| o.areas.0 == i || o.areas.1 == i).count();
            let Some(i) = (0..gone.len()).find(|i| !gone[*i] && !grown.rooms[*i] && !grown.stays[*i] && ways(*i) <= 1) else { break };
            if left == 1 {
                break;
            }
            gone[i] = true;
            left -= 1;
            for (c, tile) in grown.areas[i].cells.iter().zip(&grown.under[i]) {
                ctx.terrain_mut().set(*c, *tile);
                grown.owner.set(*c, 0);
            }
            grown.open -= grown.areas[i].cells.len() as u32;
            if let Some(at) = grown.openings.iter().position(|(o, _)| o.areas.0 == i || o.areas.1 == i) {
                let (opening, under) = grown.openings.remove(at);
                for (c, tile) in opening.cells.iter().zip(&under) {
                    ctx.terrain_mut().set(*c, *tile);
                }
                grown.open -= opening.cells.len() as u32;
                // The wall is whole again, so what is left may be joined there once more.
                let (kept, out) = if opening.areas.0 == i { (opening.areas.1, opening.facing.opposite()) } else { (opening.areas.0, opening.facing) };
                grown.frontier.push((opening.cells[0], out, kept));
            }
        }
        let removed = gone.len() - left;
        if removed == 0 {
            return 0;
        }
        let mut renumbered = vec![usize::MAX; gone.len()];
        for (next, i) in (0..gone.len()).filter(|i| !gone[*i]).enumerate() {
            renumbered[i] = next;
        }
        grown.frontier.retain(|(_, _, area)| !gone[*area]);
        for site in &mut grown.frontier {
            site.2 = renumbered[site.2];
        }
        for (opening, _) in &mut grown.openings {
            opening.areas = (renumbered[opening.areas.0], renumbered[opening.areas.1]);
        }
        drop_gone(&mut grown.areas, &gone);
        drop_gone(&mut grown.rooms, &gone);
        drop_gone(&mut grown.under, &gone);
        drop_gone(&mut grown.stays, &gone);
        drop_gone(&mut grown.joins, &gone);
        for (i, area) in grown.areas.iter_mut().enumerate() {
            area.index = i;
            for c in &area.cells {
                grown.owner.set(*c, i as u32 + 1);
            }
        }
        removed
    }
}

/// Drops each entry of a per-area list whose area is `gone`.
fn drop_gone<T>(list: &mut Vec<T>, gone: &[bool]) {
    let mut kept = gone.iter().map(|g| !g);
    list.retain(|_| kept.next().expect("one flag per area"));
}

/// How many times growth is taken up again after passages that led
/// nowhere were taken back. Each round only grows from what the
/// last left standing, so a few are enough to refill what was lost.
const ROUNDS: u32 = 8;

impl Pass for Accrete {
    fn name(&self) -> &'static str {
        "accrete"
    }
    fn phase(&self) -> Phase {
        Phase::Structures
    }
    fn apply(&self, ctx: &mut BaseContext) -> Result<(), BuildError> {
        let walkable = ctx.tiles().tables().walkable;
        let bounds = ctx.terrain().bounds();
        // The map first: on one with no inside, every barrier reaches
        // edge to edge, and naming one would send its author the wrong way.
        if bounds.width < 3 || bounds.height < 3 {
            return Err(Self::err("the map has no room inside its border"));
        }
        self.check(bounds.width, bounds.height)?;
        let inner = bounds.inflate(-1);

        // The barriers first, so where they lie decides where everything
        // after may grow. A recipe with none draws nothing here.
        let mut laid = Vec::new();
        let mut kept = BitGrid::new(bounds.width, bounds.height);
        for (index, b) in self.barriers.iter().enumerate() {
            if ctx.rng().random_range(0..100) >= b.chance_pct {
                continue;
            }
            let (jx, jy) = (cell_at_share(b.jitter_pct, bounds.width), cell_at_share(b.jitter_pct, bounds.height));
            let shift = Point::new(ctx.rng().random_range(-jx..=jx), ctx.rng().random_range(-jy..=jy));
            let (from, to) = b.ends(bounds.width, bounds.height);
            let cells: Vec<Point> = line(from + shift, to + shift).filter(|c| bounds.contains(*c)).collect();
            for c in &cells {
                for (dx, dy) in (-1..=1).flat_map(|dy| (-1..=1).map(move |dx| (dx, dy))) {
                    kept.insert(c.offset(dx, dy));
                }
            }
            laid.push(LaidBarrier { index, cells });
        }
        let reserved = self.reserve.map(|r| {
            let (rw, rh) = (ctx.rng().random_range(r.w.0..=r.w.1), ctx.rng().random_range(r.h.0..=r.h.1));
            Reserved { bounds: GridRect::new((bounds.width - rw) / 2, (bounds.height - rh) / 2, rw, rh) }
        });
        if let Some(r) = reserved {
            for c in r.bounds.cells() {
                kept.insert(c);
            }
        }
        let total = (bounds.width * bounds.height) as u32;
        let point_inside = |rng: &mut dyn RngCore| Point::new(rng.random_range(inner.x..inner.right()), rng.random_range(inner.y..inner.bottom()));

        let seed_count = ((u64::from(total) * u64::from(self.districts_per_10k) + 5_000) / 10_000).max(1);
        if seed_count > u64::from(total) {
            return Err(Self::err(format!("{} district seeds per ten thousand cells is more seeds than the map has cells", self.districts_per_10k)));
        }
        let mut seeds = Vec::new();
        for _ in 0..seed_count {
            let at = point_inside(ctx.rng());
            seeds.push((at, draw_weighted(&self.mix, ctx.rng()).expect("checked")));
        }
        // `min_by_key` keeps the first of equals, so a tie goes to the earlier seed.
        let district_at = |p: Point| seeds.iter().min_by_key(|(s, _)| euclidean_sq(*s, p)).expect("at least one seed").1;

        let mut grown = Grown {
            owner: Grid::filled(bounds.width, bounds.height, 0),
            ground: Ground { inner, kept },
            walkable,
            areas: Vec::new(),
            rooms: Vec::new(),
            stays: Vec::new(),
            joins: Vec::new(),
            under: Vec::new(),
            openings: Vec::new(),
            frontier: Vec::new(),
            open: 0,
            stamps: Vec::new(),
        };

        let tries = self.budget.tries();
        let mut landmark = None;
        if let Some(first) = &self.first {
            // The landmark, at one of its placements, drawn afresh each try.
            let sizes: Vec<(Facing, (i32, i32))> = first.facings.iter().map(|(f, size, _)| (*f, *size)).collect();
            for _ in 0..tries {
                let at = first.at[ctx.rng().random_range(0..first.at.len())];
                let Some((i, origin, sides)) = on_map(at, &sizes, bounds, ctx.rng()) else { continue };
                let (_, (w, h), piece) = &first.facings[i];
                if fits(ctx.terrain(), &grown.walkable, &grown.ground, piece, origin) {
                    let placed = GridRect::new(origin.x, origin.y, *w, *h);
                    let laying = Laying { name: &first.name, room: false, join: None, district: district_at(placed.center()), stays: true };
                    self.lay(ctx, &mut grown, piece, origin, laying, &[]);
                    landmark = Some(Landmark { name: first.name.clone(), bounds: placed, sides });
                    break;
                }
            }
            if landmark.is_none() {
                let (name, at) = (&first.name, &first.at);
                return Err(Self::err(format!("the first piece {name} fit none of {at:?} on a {}x{} map in {tries} attempts", bounds.width, bounds.height)));
            }
        } else if !self.opening.is_empty() {
            for _ in 0..tries {
                // One shape alone is taken without a draw, so a place that
                // opens with one grows as it did before it could name more.
                let shape = match self.opening.as_slice() {
                    [(only, _)] => *only,
                    rows => draw_weighted(rows, ctx.rng()).expect("checked"),
                };
                let piece = self.shapes[shape].draw(ctx.rng());
                let extent = bounds_of(&piece.cells);
                let at = match self.opening_at {
                    // Put where its own size allows, since a corner drawn
                    // blind leaves a large one mostly off the map.
                    OpeningAt::Anywhere => {
                        let (spare_w, spare_h) = (inner.width - extent.width, inner.height - extent.height);
                        if spare_w < 0 || spare_h < 0 {
                            continue;
                        }
                        Point::new(inner.x - extent.x + ctx.rng().random_range(0..=spare_w), inner.y - extent.y + ctx.rng().random_range(0..=spare_h))
                    }
                    OpeningAt::Centred => {
                        Point::new(bounds.x + (bounds.width - extent.width) / 2 - extent.x, bounds.y + (bounds.height - extent.height) / 2 - extent.y)
                    }
                };
                if fits(ctx.terrain(), &grown.walkable, &grown.ground, &piece, at) {
                    let district = district_at(at + extent.center() - extent.origin());
                    self.lay(ctx, &mut grown, &piece, at, Laying::of(self.shapes[shape].as_ref(), &piece, district, false), &[]);
                    break;
                }
            }
        } else {
            // The first piece, anywhere it fits.
            for _ in 0..tries {
                let at = point_inside(ctx.rng());
                let district = district_at(at);
                let shape = draw_weighted(&self.districts[district].shapes, ctx.rng()).expect("checked");
                let piece = self.shapes[shape].draw(ctx.rng());
                if fits(ctx.terrain(), &grown.walkable, &grown.ground, &piece, at) {
                    self.lay(ctx, &mut grown, &piece, at, Laying::of(self.shapes[shape].as_ref(), &piece, district, false), &[]);
                    break;
                }
            }
        }
        if grown.areas.is_empty() {
            return Err(Self::err(format!("no first piece fit a {}x{} map in {tries} attempts", bounds.width, bounds.height)));
        }

        // The pieces not laid yet, by their place in `pieces`.
        let mut pending: Vec<usize> = (0..self.pieces.len()).collect();
        match self.budget {
            GrowthBudget::Open { open_pct, patience } => {
                self.grow_to_share(ctx, &mut grown, &mut pending, &district_at, open_pct * total, patience);
                if !pending.is_empty() {
                    let owed: Vec<&str> = pending.iter().map(|k| self.pieces[*k].name()).collect();
                    return Err(Self::err(format!("grew without laying {}: no site took it in {patience} attempts in a row", owed.join(", "))));
                }
                if grown.open * 100 < open_pct * total {
                    return Err(Self::err(format!(
                        "grew to {}% open of the {open_pct}% asked for, once every passage with one way in was taken back",
                        grown.open * 100 / total,
                    )));
                }
            }
            GrowthBudget::Attempts { attempts, most } => {
                self.grow_by_attempts(ctx, &mut grown, &mut pending, &district_at, attempts, most);
                if !pending.is_empty() {
                    let owed: Vec<&str> = pending.iter().map(|k| self.pieces[*k].name()).collect();
                    return Err(Self::err(format!("grew without laying {}: no site took it in {attempts} attempts", owed.join(", "))));
                }
            }
        }
        for (area, room) in grown.areas.into_iter().zip(grown.rooms) {
            if room {
                ctx.emit(Room(area.inner));
            }
            ctx.emit(area);
        }
        for (opening, _) in grown.openings {
            ctx.emit(opening);
        }
        for barrier in laid {
            ctx.emit(barrier);
        }
        if let Some(r) = reserved {
            ctx.emit(r);
        }
        for stamp in grown.stamps {
            ctx.emit(stamp);
        }
        if let Some(landmark) = landmark {
            ctx.emit(landmark);
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::testing::{par_seeds, seeds};
    use rand::rngs::StdRng;

    fn stream(s: u64) -> StdRng {
        atglyph_core::RunSeed(s).rng(atglyph_core::SeedDomain::new(b"test"), 0)
    }

    #[test]
    fn a_rectangle_has_a_site_outside_every_edge_cell_and_none_at_a_corner() {
        let piece = Piece::from_cells(GridRect::new(0, 0, 3, 2).cells().collect());
        assert_eq!(piece.cells.len(), 6);
        assert_eq!(piece.sites.len(), 10, "three above, three below, two each side");
        assert!(piece.sites.contains(&(Point::new(1, -1), Direction::North)));
        assert!(piece.sites.contains(&(Point::new(3, 0), Direction::East)));
        assert!(!piece.sites.iter().any(|(p, _)| *p == Point::new(-1, -1)), "a corner touches no body cell orthogonally");
    }

    #[test]
    fn from_cells_sorts_and_dedups_the_body_and_does_not_move_it() {
        let piece = Piece::from_cells(vec![Point::new(2, 1), Point::new(2, 0), Point::new(2, 1)]);
        assert_eq!(piece.cells, vec![Point::new(2, 0), Point::new(2, 1)]);
        assert!(piece.sites.contains(&(Point::new(2, -1), Direction::North)), "sites lie where the cells do, not at the corner");
    }

    #[test]
    fn a_cell_in_a_concave_corner_is_not_a_site() {
        // An L: the cell at (1, 0) touches the body on two sides.
        let piece = Piece::from_cells(vec![Point::new(0, 0), Point::new(0, 1), Point::new(1, 1)]);
        assert!(!piece.sites.iter().any(|(p, _)| *p == Point::new(1, 0)));
    }

    #[test]
    fn every_shape_draws_within_its_ranges_over_a_span_of_seeds() {
        for s in 0..200 {
            let mut rng = stream(s);
            let r = Rectangle { name: "r".into(), w: (4, 9), h: (3, 6), join: Join::Door }.draw(&mut rng);
            let b = bounds_of(&r.cells);
            assert!((4..=9).contains(&b.width) && (3..=6).contains(&b.height), "seed {s}: {b:?}");
            assert_eq!(r.cells.len() as i32, b.area(), "a rectangle fills its bounds");

            let c = Cross { name: "c".into(), long: (9, 13), short: (3, 5), join: Join::Door }.draw(&mut rng);
            let b = bounds_of(&c.cells);
            assert!((9..=13).contains(&b.width) && (9..=13).contains(&b.height), "seed {s}: {b:?}");
            assert!((c.cells.len() as i32) < b.area(), "a cross leaves its corners solid");

            let p = Passage { name: "p".into(), width: (1, 2), length: (5, 12), bend_pct: 50, join: Join::Arch }.draw(&mut rng);
            assert!(!p.cells.is_empty(), "seed {s}");
            assert!(p.cells.iter().all(|c| c.x >= 0 && c.y >= 0), "seed {s}: a piece's cells are never negative");
        }
    }

    #[test]
    fn a_passage_is_not_a_room_and_the_others_are() {
        assert!(Rectangle { name: "r".into(), w: (4, 4), h: (4, 4), join: Join::Door }.is_room());
        assert!(Cross { name: "c".into(), long: (9, 9), short: (3, 3), join: Join::Door }.is_room());
        assert!(!Passage { name: "p".into(), width: (1, 1), length: (5, 5), bend_pct: 0, join: Join::Arch }.is_room());
    }

    #[test]
    fn the_largest_rectangle_inside_a_cross_is_one_of_its_bars() {
        // A 7x3 bar across a 3x7 bar.
        let mut cells: Vec<Point> = GridRect::new(0, 2, 7, 3).cells().collect();
        cells.extend(GridRect::new(2, 0, 3, 7).cells());
        let piece = Piece::from_cells(cells);
        let inner = largest_rect(&piece.cells, bounds_of(&piece.cells));
        assert_eq!(inner.area(), 21);
    }

    /// A circle of exactly `r`, never a ring.
    fn circle_of(r: i32) -> Circle {
        Circle { name: "o".into(), radius: (r, r), large_pct: 0, large: (r, r), pillar_over: r, pillar_pct: 0, join: Join::Door }
    }

    /// Brogue's rows for the three new shapes, its compact cave the blob.
    fn round_room() -> Circle {
        Circle { name: "circle".into(), radius: (2, 4), large_pct: 5, large: (4, 10), pillar_over: 6, pillar_pct: 50, join: Join::Door }
    }
    fn chunky_room() -> Chunky {
        Chunky { name: "chunky".into(), chunks: (2, 8), radius: 2, spread: 3, within: (79, 29), join: Join::Door }
    }
    fn compact_cave() -> Blob {
        let rule = BlobRule { seeded_pct: 55, rounds: 5, born: 6, survives: 4 };
        Blob { name: "cave".into(), w: (3, 12), h: (4, 8), rule, join: Join::Door }
    }

    /// Whether `cells` are one region joined orthogonally.
    fn one_region(cells: &[Point]) -> bool {
        let b = bounds_of(cells);
        let mut body = Grid::filled(b.width, b.height, false);
        for c in cells {
            body.set(*c - b.origin(), true);
        }
        let mut seen = BitGrid::new(b.width, b.height);
        flood(&body, cells[0] - b.origin(), |i| body.cells()[i], Steps::Four, &mut seen) == cells.len()
    }

    #[test]
    fn a_circle_s_cells_are_those_with_dx2_plus_dy2_under_r2_plus_r() {
        let two = circle_of(2).draw(&mut stream(0));
        let mut square: Vec<Point> = GridRect::new(0, 0, 5, 5).cells().collect();
        square.retain(|p| ![(0, 0), (4, 0), (0, 4), (4, 4)].contains(&(p.x, p.y)));
        assert_eq!(two.cells, square, "radius 2 is a 5x5 less its corners");
        assert_eq!(two.cells.len(), 21);
        for r in 1..=10 {
            let piece = circle_of(r).draw(&mut stream(0));
            let within: Vec<Point> = GridRect::new(0, 0, 2 * r + 1, 2 * r + 1).cells().filter(|p| (p.x - r).pow(2) + (p.y - r).pow(2) < r * r + r).collect();
            assert_eq!(piece.cells, within, "radius {r}");
        }
    }

    #[test]
    fn a_circle_cut_to_a_ring_offers_no_site_on_its_pillar() {
        let ring = Circle { name: "ring".into(), radius: (7, 10), large_pct: 0, large: (7, 10), pillar_over: 6, pillar_pct: 100, join: Join::Door };
        for s in 0..50 {
            let piece = ring.draw(&mut stream(s));
            let b = bounds_of(&piece.cells);
            let r = b.width / 2;
            let centre = Point::new(r, r);
            assert!(!piece.cells.contains(&centre), "seed {s}: the middle is rock");
            let full = GridRect::new(0, 0, 2 * r + 1, 2 * r + 1).cells().filter(|p| (p.x - r).pow(2) + (p.y - r).pow(2) < r * r + r).count();
            let pillar = |p: Point| (p.x - r).pow(2) + (p.y - r).pow(2) < r * r + r && !piece.cells.contains(&p);
            assert!(piece.cells.len() < full, "seed {s}: the pillar is cut out of the circle");
            assert!(!piece.sites.is_empty(), "seed {s}: the ring still offers sites outside");
            assert!(piece.sites.iter().all(|(p, _)| !pillar(*p)), "seed {s}: a site on the pillar");
            assert!(one_region(&piece.cells), "seed {s}: the ring is whole");
        }
    }

    #[test]
    fn a_chunky_room_is_one_four_connected_piece_of_at_least_its_first_circle() {
        par_seeds(seeds(0..200), |s| {
            let piece = chunky_room().draw(&mut stream(s));
            assert!(piece.cells.len() >= 21, "seed {s}: {} cells, fewer than its first circle", piece.cells.len());
            assert!(one_region(&piece.cells), "seed {s}: the chunks are not one piece");
            assert!(!piece.sites.is_empty(), "seed {s}: it offers somewhere to join");
        });
    }

    #[test]
    fn every_new_shape_draws_within_its_ranges_over_a_span_of_seeds() {
        let (circle, chunky, cave) = (round_room(), chunky_room(), compact_cave());
        for s in 0..200 {
            let mut rng = stream(s);
            let c = circle.draw(&mut rng);
            let b = bounds_of(&c.cells);
            assert!(b.width == b.height && (5..=21).contains(&b.width), "seed {s}: a circle of {b:?}");

            let k = chunky.draw(&mut rng);
            let b = bounds_of(&k.cells);
            assert!(b.width >= 5 && b.height >= 5, "seed {s}: a chunky room of {b:?}, under its first circle");
            assert!(b.width <= 79 && b.height <= 29, "seed {s}: a chunky room of {b:?}, past its box");
            let small = Chunky { within: (15, 11), chunks: (8, 8), ..chunky.clone() }.draw(&mut rng);
            let b = bounds_of(&small.cells);
            assert!(b.width <= 15 && b.height <= 11, "seed {s}: a chunky room of {b:?}, past a 15x11 place");

            let v = cave.draw(&mut rng);
            let b = bounds_of(&v.cells);
            assert!((3..=12).contains(&b.width) && (4..=8).contains(&b.height), "seed {s}: a cave of {b:?}");

            for piece in [&c, &k, &v] {
                assert!(piece.cells.iter().all(|c| c.x >= 0 && c.y >= 0), "seed {s}: a piece's cells are never negative");
                assert!(!piece.sites.is_empty(), "seed {s}: every piece offers a site");
            }
        }
    }

    #[test]
    fn a_blob_that_never_reaches_its_smallest_draws_its_smallest_rectangle() {
        let barren = Blob { name: "b".into(), w: (4, 9), h: (3, 6), rule: BlobRule { seeded_pct: 0, rounds: 1, born: 9, survives: 9 }, join: Join::Door };
        let piece = barren.draw(&mut stream(3));
        assert_eq!(piece.cells, GridRect::new(0, 0, 4, 3).cells().collect::<Vec<_>>());
    }

    use crate::chain::Chain;
    use crate::context::BaseContext;
    use atglyph_core::{Grid2D, RunSeed, Steps};
    use atglyph_grid::region::flood;
    use atglyph_grid::{BitGrid, TileProps, TileRegistry};

    pub(crate) struct Rig {
        pub tiles: TileRegistry,
        pub wall: TileId,
        pub floor: TileId,
        pub door: TileId,
    }

    pub(crate) fn rig() -> Rig {
        let mut tiles = TileRegistry::standard();
        let (wall, floor) = (tiles.expect("wall"), tiles.expect("floor"));
        let door = tiles.register(TileProps::floor("way through")).unwrap();
        // Both passable, as a game's shut door is, so nothing but the
        // lock itself keeps a walker out.
        tiles.register(TileProps::wall("locked").passable(true).opens_to("way through")).unwrap();
        tiles.register(TileProps::wall("sealed").passable(true)).unwrap();
        Rig { tiles, wall, floor, door }
    }

    /// Up to three districts over four shapes, at a share both test sizes reach.
    pub(crate) fn accrete(rig: &Rig, districts: usize) -> Accrete {
        let shapes: Vec<Box<dyn Shape>> = vec![
            Box::new(Rectangle { name: "cell".into(), w: (5, 9), h: (5, 8), join: Join::Door }),
            Box::new(Rectangle { name: "big".into(), w: (11, 18), h: (8, 12), join: Join::Mouth(3) }),
            Box::new(Cross { name: "cross".into(), long: (9, 13), short: (3, 5), join: Join::Door }),
            Box::new(Passage { name: "run".into(), width: (1, 2), length: (4, 12), bend_pct: 30, join: Join::Arch }),
        ];
        let all = vec![
            District { name: "wide".into(), shapes: vec![(1, 5), (0, 2), (3, 1)] },
            District { name: "tight".into(), shapes: vec![(0, 5), (2, 2), (3, 2)] },
            District { name: "runs".into(), shapes: vec![(3, 5), (0, 2)] },
        ];
        let districts: Vec<District> = all.into_iter().take(districts).collect();
        let mix = (0..districts.len()).map(|i| (i, 1)).collect();
        Accrete {
            floor: rig.floor,
            door: rig.door,
            shapes,
            districts,
            mix,
            districts_per_10k: 7,
            budget: GrowthBudget::Open { open_pct: 38, patience: 300 },
            barriers: Vec::new(),
            locked: rig.door,
            sealed: rig.door,
            pieces: Vec::new(),
            late_pct: 0,
            first: None,
            opening: Vec::new(),
            opening_at: OpeningAt::Anywhere,
            doors: DoorSites::Any,
            reserve: None,
            hallway: None,
        }
    }

    pub(crate) fn build(pass: Accrete, rig: &Rig, w: i32, h: i32, seed: u64) -> Result<BaseContext, BuildError> {
        Chain::new().then(pass).run_retrying(|| BaseContext::blank(w, h, rig.tiles.clone(), rig.wall), RunSeed(seed), 20)
    }

    pub(crate) fn walkable(ctx: &BaseContext, p: Point) -> bool {
        let tables = ctx.tiles().tables();
        ctx.terrain().get(p).is_some_and(|t| tables.walkable[t.index()])
    }

    fn sizes() -> [(i32, i32, std::ops::Range<u64>); 2] {
        [(84, 48, 0..60), (160, 90, 0..12)]
    }

    #[test]
    fn every_open_cell_of_an_accreted_place_can_be_walked_to_from_every_other() {
        let rig = rig();
        for (w, h, seeds) in sizes() {
            for s in seeds {
                let ctx = build(accrete(&rig, 3), &rig, w, h, s).unwrap_or_else(|e| panic!("{w}x{h} seed {s}: {e}"));
                let tables = ctx.tiles().tables();
                let open = |i: usize| tables.walkable[ctx.terrain().get_idx(i).index()];
                let start = ctx.outputs().first::<Area>().unwrap().cells[0];
                let mut seen = BitGrid::new(w, h);
                let reached = flood(ctx.terrain().grid(), start, open, Steps::Four, &mut seen);
                let total = (0..(w * h) as usize).filter(|i| open(*i)).count();
                assert_eq!(reached, total, "{w}x{h} seed {s}");
            }
        }
    }

    /// No two of `ctx`'s areas share a cell or touch, a diagonal included,
    /// but through an opening's cell, which is no area's.
    fn assert_apart(ctx: &BaseContext, what: &str) {
        let b = ctx.terrain().bounds();
        let mut owner = Grid::<u32>::filled(b.width, b.height, 0);
        for a in ctx.outputs().iter::<Area>() {
            for c in &a.cells {
                assert_eq!(*owner.get(*c).unwrap(), 0, "{what}: {c:?} is in two areas");
                owner.set(*c, a.index as u32 + 1);
            }
        }
        for a in ctx.outputs().iter::<Area>() {
            for c in &a.cells {
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let o = owner.get(c.offset(dx, dy)).copied().unwrap_or(0);
                        assert!(o == 0 || o == a.index as u32 + 1, "{what}: area {} touches area {} at {c:?}", a.index, o - 1);
                    }
                }
            }
        }
    }

    #[test]
    fn no_two_areas_share_a_cell_and_no_two_touch_except_through_an_opening() {
        let rig = rig();
        for (w, h, seeds) in sizes() {
            for s in seeds {
                assert_apart(&build(accrete(&rig, 3), &rig, w, h, s).unwrap(), &format!("{w}x{h} seed {s}"));
            }
        }
        for doors in [DoorSites::Any, DoorSites::OnePerSide { ray: 10 }] {
            par_seeds(seeds(0..40), |s| {
                let ctx = build(hallways(&rig, 100, 5, doors), &rig, 79, 29, s).unwrap_or_else(|e| panic!("{doors:?} seed {s}: {e}"));
                assert_apart(&ctx, &format!("hallways by {doors:?}, seed {s}"));
            });
        }
    }

    /// Every opening of `ctx` is floor with its first area's floor behind
    /// it and its second's ahead, no wider than its join, and growth alone
    /// opened one fewer than it laid areas.
    fn assert_opened_between(ctx: &BaseContext, what: &str) {
        let areas: Vec<&Area> = ctx.outputs().iter::<Area>().collect();
        for o in ctx.outputs().iter::<Opening>() {
            for c in &o.cells {
                assert!(walkable(ctx, *c), "{what}: opening cell {c:?} is solid");
                let (back, on) = (*c - o.facing.offset(), *c + o.facing.offset());
                assert!(areas[o.areas.0].cells.contains(&back), "{what}: {back:?} is not in area {}", o.areas.0);
                assert!(areas[o.areas.1].cells.contains(&on), "{what}: {on:?} is not in area {}", o.areas.1);
            }
            let limit = match o.join {
                Join::Mouth(n) => n as usize,
                _ => 1,
            };
            assert!(!o.cells.is_empty() && o.cells.len() <= limit, "{what}: {:?} is {} wide", o.join, o.cells.len());
        }
        assert_eq!(ctx.outputs().iter::<Opening>().count(), areas.len() - 1, "{what}: growth alone is a tree");
    }

    #[test]
    fn every_opening_has_floor_of_its_two_areas_on_either_side_of_the_way_through() {
        let rig = rig();
        for s in 0..60 {
            assert_opened_between(&build(accrete(&rig, 3), &rig, 84, 48, s).unwrap(), &format!("seed {s}"));
        }
        par_seeds(seeds(0..40), |s| {
            let ctx = build(hallways(&rig, 100, 5, DoorSites::OnePerSide { ray: 10 }), &rig, 79, 29, s).unwrap_or_else(|e| panic!("seed {s}: {e}"));
            assert_opened_between(&ctx, &format!("hallways, seed {s}"));
        });
    }

    #[test]
    fn a_place_that_built_reached_its_open_share_and_one_that_did_not_failed() {
        let rig = rig();
        par_seeds(seeds(0..40), |s| {
            for target in [38, 95] {
                let mut pass = accrete(&rig, 3);
                pass.budget = GrowthBudget::Open { open_pct: target, patience: 300 };
                // One attempt: a share out of reach fails every one of them the same way.
                match Chain::new().then(pass).run_retrying(|| BaseContext::blank(84, 48, rig.tiles.clone(), rig.wall), RunSeed(s), 1) {
                    Ok(ctx) => {
                        let open = ctx.terrain().bounds().cells().filter(|p| walkable(&ctx, *p)).count();
                        assert!(open * 100 >= target as usize * 84 * 48, "seed {s}: built at {open} open cells short of {target}%");
                    }
                    Err(e) => assert_eq!(e.pass, "accrete", "seed {s}"),
                }
            }
        });
        // A share no place can reach fails, and does not hang.
        let mut pass = accrete(&rig, 3);
        pass.budget = GrowthBudget::Open { open_pct: 95, patience: 300 };
        assert!(Chain::new().then(pass).run_retrying(|| BaseContext::blank(84, 48, rig.tiles.clone(), rig.wall), RunSeed(1), 1).is_err());
    }

    #[test]
    fn one_district_and_three_both_build_and_three_put_more_than_one_name_on_the_map() {
        let rig = rig();
        let mut several = 0;
        for s in 0..40 {
            let one = build(accrete(&rig, 1), &rig, 84, 48, s).unwrap();
            assert!(one.outputs().iter::<Area>().all(|a| a.district == "wide"), "seed {s}");
            let three = build(accrete(&rig, 3), &rig, 84, 48, s).unwrap();
            let names: std::collections::BTreeSet<&str> = three.outputs().iter::<Area>().map(|a| a.district.as_str()).collect();
            several += usize::from(names.len() > 1);
        }
        assert!(several > 30, "three districts showed on {several} of 40 maps");
    }

    #[test]
    fn a_room_is_emitted_for_every_area_but_a_passage_and_lies_inside_its_area() {
        let rig = rig();
        for s in 0..40 {
            let ctx = build(accrete(&rig, 3), &rig, 84, 48, s).unwrap();
            let rooms: Vec<GridRect> = ctx.outputs().iter::<Room>().map(|r| r.0).collect();
            let areas: Vec<&Area> = ctx.outputs().iter::<Area>().collect();
            assert_eq!(rooms.len(), areas.iter().filter(|a| a.shape != "run").count(), "seed {s}");
            for a in &areas {
                assert!(a.inner.cells().all(|c| a.cells.contains(&c)), "seed {s}: area {}'s inner rectangle leaves it", a.index);
            }
        }
    }

    #[test]
    fn the_same_seed_grows_the_same_place_twice() {
        let rig = rig();
        for s in 0..20 {
            let (a, b) = (build(accrete(&rig, 3), &rig, 84, 48, s).unwrap(), build(accrete(&rig, 3), &rig, 84, 48, s).unwrap());
            assert_eq!(a.terrain(), b.terrain(), "seed {s}");
        }
    }

    /// What cannot be built is an error, never a panic and never a loop
    /// that does not end.
    #[test]
    fn a_map_too_small_and_a_pass_with_nothing_to_draw_are_errors_by_name() {
        let rig = rig();
        assert_eq!(build(accrete(&rig, 3), &rig, 6, 6, 1).unwrap_err().pass, "accrete");
        let mut none = accrete(&rig, 3);
        none.shapes.clear();
        assert_eq!(build(none, &rig, 84, 48, 1).unwrap_err().pass, "accrete");
        let mut no_districts = accrete(&rig, 3);
        no_districts.districts.clear();
        no_districts.mix.clear();
        assert_eq!(build(no_districts, &rig, 84, 48, 1).unwrap_err().pass, "accrete");
        let mut weightless = accrete(&rig, 3);
        weightless.mix = vec![(0, 0)];
        assert_eq!(build(weightless, &rig, 84, 48, 1).unwrap_err().pass, "accrete");
        let mut empty_district = accrete(&rig, 1);
        empty_district.districts[0].shapes.clear();
        assert_eq!(build(empty_district, &rig, 84, 48, 1).unwrap_err().pass, "accrete");
        let mut weightless_opening = accrete(&rig, 3);
        weightless_opening.opening = vec![(1, 0)];
        assert!(build(weightless_opening, &rig, 84, 48, 1).unwrap_err().reason.contains("opening"));
        let mut missing_opening = accrete(&rig, 3);
        missing_opening.opening = vec![(9, 1)];
        assert!(build(missing_opening, &rig, 84, 48, 1).unwrap_err().reason.contains("opening"));
    }

    /// A passage holds nothing, so one that leads nowhere is taken back
    /// before the place is handed on: a dead end is always a room.
    #[test]
    fn no_passage_is_left_leading_nowhere() {
        let rig = rig();
        for (w, h, seeds) in sizes() {
            for s in seeds {
                let ctx = build(accrete(&rig, 3), &rig, w, h, s).unwrap();
                let areas: Vec<&Area> = ctx.outputs().iter::<Area>().collect();
                for (i, a) in areas.iter().enumerate() {
                    assert_eq!(a.index, i, "{w}x{h} seed {s}: areas are numbered in the order they are emitted");
                    let ways = ctx.outputs().iter::<Opening>().filter(|o| o.areas.0 == i || o.areas.1 == i).count();
                    assert!(a.shape != "run" || ways >= 2, "{w}x{h} seed {s}: passage {i} has {ways} ways out");
                }
            }
        }
    }

    /// Weights too large to add up are an error like any other list that
    /// cannot be drawn from, never a panic part-way through growth.
    #[test]
    fn weights_that_overflow_are_an_error_by_name() {
        let rig = rig();
        let mut heavy = accrete(&rig, 3);
        heavy.districts[0].shapes = vec![(0, 3_000_000_000), (1, 3_000_000_000)];
        assert_eq!(build(heavy, &rig, 84, 48, 1).expect_err("refused").pass, "accrete");
        let mut heavy_mix = accrete(&rig, 3);
        heavy_mix.mix = vec![(0, 3_000_000_000), (1, 3_000_000_000)];
        assert_eq!(build(heavy_mix, &rig, 84, 48, 1).expect_err("refused").pass, "accrete");
        let mut dense = accrete(&rig, 3);
        dense.districts_per_10k = u32::MAX;
        assert_eq!(build(dense, &rig, 84, 48, 1).expect_err("refused").pass, "accrete");
    }

    /// A mouth widens to both sides of where the pieces met before it goes
    /// two cells to one: where a three-wide mouth sits all to one side,
    /// the cell on the other side could not have been opened.
    #[test]
    fn a_mouth_is_centred_on_the_join_wherever_both_sides_allow() {
        let rig = rig();
        let mut wide = 0;
        for s in 0..120 {
            let ctx = build(accrete(&rig, 3), &rig, 84, 48, s).unwrap();
            let areas: Vec<&Area> = ctx.outputs().iter::<Area>().collect();
            for o in ctx.outputs().iter::<Opening>().filter(|o| o.cells.len() == 3) {
                wide += 1;
                let site = o.cells[0];
                for side in o.facing.perpendicular() {
                    let beside = site + side.offset();
                    if !o.cells.contains(&beside) {
                        let could =
                            areas[o.areas.0].cells.contains(&(beside - o.facing.offset())) && areas[o.areas.1].cells.contains(&(beside + o.facing.offset()));
                        assert!(!could, "seed {s}: the mouth at {site:?} left {beside:?} shut and went two the other way");
                    }
                }
            }
        }
        assert!(wide > 0, "some mouth was three wide");
    }

    fn barrier(from: (u32, u32), to: (u32, u32), chance_pct: u32, jitter_pct: u32) -> Barrier {
        Barrier { from, to, chance_pct, jitter_pct }
    }

    /// A wall down from the top edge two thirds of the way, always there
    /// and shifted a little, and a slanting one up from the bottom that is
    /// there half the time.
    fn barred(rig: &Rig) -> Accrete {
        let mut pass = accrete(rig, 3);
        pass.barriers = vec![barrier((50, 0), (50, 65), 100, 6), barrier((15, 100), (35, 50), 50, 10)];
        pass
    }

    #[test]
    fn no_piece_s_body_or_ring_takes_a_cell_of_a_barrier_that_was_laid() {
        let rig = rig();
        let mut checked = 0;
        for (w, h, seeds) in sizes() {
            for s in seeds {
                let ctx = build(barred(&rig), &rig, w, h, s).unwrap_or_else(|e| panic!("{w}x{h} seed {s}: {e}"));
                let mut rock = BitGrid::new(w, h);
                for b in ctx.outputs().iter::<LaidBarrier>() {
                    assert!(!b.cells.is_empty(), "{w}x{h} seed {s}: barrier {} was laid on the map", b.index);
                    for c in &b.cells {
                        rock.insert(*c);
                        assert!(!walkable(&ctx, *c), "{w}x{h} seed {s}: barrier cell {c:?} was opened");
                    }
                }
                for a in ctx.outputs().iter::<Area>() {
                    for c in &a.cells {
                        for (dx, dy) in (-1..=1).flat_map(|dy| (-1..=1).map(move |dx| (dx, dy))) {
                            assert!(!rock.contains(c.offset(dx, dy)), "{w}x{h} seed {s}: area {} at {c:?} touches a barrier", a.index);
                        }
                    }
                }
                checked += ctx.outputs().iter::<LaidBarrier>().count();
            }
        }
        assert!(checked > 72, "every build laid the first barrier and some the second: {checked}");
    }

    #[test]
    fn a_barrier_at_chance_nought_is_never_laid_at_a_hundred_always_and_at_fifty_sometimes() {
        let rig = rig();
        let mut laid = [0; 3];
        for s in 0..40 {
            let mut pass = accrete(&rig, 3);
            pass.barriers = vec![barrier((30, 0), (30, 50), 0, 5), barrier((60, 100), (60, 50), 100, 5), barrier((10, 50), (40, 50), 50, 5)];
            let ctx = build(pass, &rig, 84, 48, s).unwrap_or_else(|e| panic!("seed {s}: {e}"));
            for b in ctx.outputs().iter::<LaidBarrier>() {
                laid[b.index] += 1;
            }
        }
        assert_eq!(laid[0], 0, "chance nought");
        assert_eq!(laid[1], 40, "chance a hundred");
        assert!((5..=35).contains(&laid[2]), "chance fifty was laid on {} of 40", laid[2]);
    }

    #[test]
    fn every_open_cell_of_a_place_with_barriers_can_be_walked_to_from_every_other() {
        let rig = rig();
        for (w, h, seeds) in sizes() {
            for s in seeds {
                let ctx = build(barred(&rig), &rig, w, h, s).unwrap_or_else(|e| panic!("{w}x{h} seed {s}: {e}"));
                let tables = ctx.tiles().tables();
                let open = |i: usize| tables.walkable[ctx.terrain().get_idx(i).index()];
                let start = ctx.outputs().first::<Area>().unwrap().cells[0];
                let mut seen = BitGrid::new(w, h);
                let reached = flood(ctx.terrain().grid(), start, open, Steps::Four, &mut seen);
                let total = (0..(w * h) as usize).filter(|i| open(*i)).count();
                assert_eq!(reached, total, "{w}x{h} seed {s}");
            }
        }
    }

    /// The point of a barrier: what lies just across it is reached only
    /// round its end.
    #[test]
    fn the_walk_to_the_far_side_of_a_barrier_is_on_average_longer_than_without_it() {
        let rig = rig();
        let (w, h) = (84, 48);
        // The open cell nearest a share of the map.
        let nearest = |ctx: &BaseContext, (x, y): (u32, u32)| {
            let at = Point::new(cell_at_share(x, w), cell_at_share(y, h));
            ctx.terrain().bounds().cells().filter(|p| walkable(ctx, *p)).min_by_key(|p| euclidean_sq(*p, at)).expect("a place has open cells")
        };
        let walk = |barriers: Vec<Barrier>, s: u64| {
            let mut pass = accrete(&rig, 3);
            pass.barriers = barriers;
            let ctx = build(pass, &rig, w, h, s).unwrap_or_else(|e| panic!("seed {s}: {e}"));
            let steps = crate::walk::steps_between(w, h, |p| walkable(&ctx, p), nearest(&ctx, (30, 15)), nearest(&ctx, (70, 15)));
            assert_ne!(steps, crate::walk::UNREACHED, "seed {s}");
            u64::from(steps)
        };
        let (mut with, mut without) = (0, 0);
        for s in 0..40 {
            with += walk(vec![barrier((50, 0), (50, 75), 100, 0)], s);
            without += walk(Vec::new(), s);
        }
        assert!(with > without, "with the barrier the walks came to {with} steps, without it {without}");
    }

    #[test]
    fn a_barrier_that_may_reach_edge_to_edge_or_names_a_share_past_a_hundred_is_an_error_by_name() {
        let rig = rig();
        for b in [
            barrier((50, 0), (50, 100), 100, 0),
            barrier((0, 40), (100, 60), 100, 0),
            // Two cells short of each edge, which leaves no way round.
            barrier((3, 50), (97, 50), 100, 0),
            // Stopping short of the bottom where it is drawn, but a shift may carry it there.
            barrier((50, 0), (50, 92), 100, 10),
            barrier((50, 0), (50, 50), 101, 0),
            barrier((50, 0), (50, 150), 100, 0),
        ] {
            let mut pass = accrete(&rig, 3);
            pass.barriers = vec![b];
            let e = build(pass, &rig, 84, 48, 1).expect_err("refused");
            assert!(e.pass == "accrete" && e.reason.contains("barrier 0"), "{b:?}: {e}");
        }
        // The same short of the bottom with no shift, or only cutting off a corner: allowed.
        for b in [barrier((50, 0), (50, 92), 100, 0), barrier((0, 30), (30, 0), 100, 0)] {
            assert!(!b.may_cut(84, 48), "{b:?}");
        }
    }

    #[test]
    fn a_share_falls_on_the_first_cell_at_nought_and_the_last_at_a_hundred() {
        for side in [3, 48, 84, 4096] {
            assert_eq!(cell_at_share(0, side), 0);
            assert_eq!(cell_at_share(100, side), side - 1);
            assert_eq!(cell_at_share(50, side), (side - 1 + 1) / 2);
        }
    }

    use crate::prefab::PrefabShape;
    use crate::prefab::tests::hall;

    /// The usual growth, owing one hall painted from a prefab, joined by
    /// `join`, laid once a quarter of the map is open.
    pub(crate) fn owing(rig: &Rig, join: Join) -> Accrete {
        let mut pass = accrete(rig, 3);
        pass.pieces = vec![Box::new(PrefabShape::new("hall", &hall(rig.wall, rig.floor), join).unwrap())];
        pass.late_pct = 25;
        pass.locked = rig.locked();
        pass.sealed = rig.sealed();
        pass
    }

    impl Rig {
        fn locked(&self) -> TileId {
            self.tiles.id("locked").expect("registered by rig")
        }
        fn sealed(&self) -> TileId {
            self.tiles.id("sealed").expect("registered by rig")
        }
    }

    #[test]
    fn a_grown_piece_is_entered_only_through_its_entries_in_all_eight_orientations() {
        let rig = rig();
        let facings = Orient::TurnedOrMirrored.facings(&hall(rig.wall, rig.floor));
        let mut seen = [false; 8];
        for s in 0..80 {
            let chain = Chain::new().then(owing(&rig, Join::Mouth(3))).then(crate::OpenLoops {
                door: rig.door,
                min_detour: 10,
                max: 8,
                order: crate::LoopOrder::LongestFirst,
                pairs: crate::LoopPairs::OnePerPair,
            });
            let ctx =
                chain.run_retrying(|| BaseContext::blank(84, 48, rig.tiles.clone(), rig.wall), RunSeed(s), 20).unwrap_or_else(|e| panic!("seed {s}: {e}"));
            let halls: Vec<&Area> = ctx.outputs().iter::<Area>().filter(|a| a.shape == "hall").collect();
            assert_eq!(halls.len(), 1, "seed {s}: the piece owed is laid once");
            let hall = halls[0];
            let entries = hall.entries.as_ref().expect("a painted piece names its entries");
            assert_eq!(hall.cells.len(), 11, "seed {s}: its floor is the floor inside its wall");
            for c in &hall.cells {
                for d in Direction::CARDINALS {
                    let n = *c + d.offset();
                    if !hall.cells.contains(&n) && walkable(&ctx, n) {
                        assert!(entries.contains(&n), "seed {s}: {n:?} opens into the hall and is no entry");
                    }
                }
            }
            for o in ctx.outputs().iter::<Opening>().filter(|o| o.areas.0 == hall.index || o.areas.1 == hall.index) {
                assert_eq!((o.join, o.cells.len()), (Join::Mouth(3), 1), "seed {s}: by its own join, and no wider than an entry");
            }
            let stamp = ctx.outputs().first::<Stamped>().expect("a painted piece is stamped");
            assert_eq!(stamp.prefab, Some(7), "seed {s}: its key reaches the stamp");
            assert!(stamp.marks.iter().all(|(_, m)| hall.cells.contains(m)), "seed {s}: its mark stands on its floor");
            // Which facing it was laid in: the one whose every painted cell
            // is on the map as painted, entries aside.
            let origin = Point::new(stamp.bounds.x, stamp.bounds.y);
            let matching: Vec<usize> = (0..8)
                .filter(|f| {
                    let p = &facings[*f];
                    (p.width(), p.height()) == (stamp.bounds.width, stamp.bounds.height)
                        && GridRect::new(0, 0, p.width(), p.height()).cells().all(|q| p.tile(q).is_none_or(|t| ctx.terrain().get(q + origin) == Some(t)))
                })
                .collect();
            assert!(!matching.is_empty(), "seed {s}: nothing grew over its wall");
            seen[matching[0]] = true;
        }
        assert!(seen.iter().all(|f| *f), "every facing was laid: {seen:?}");
    }

    /// A walled room `w` by `h` overall with one entry, mid-way along its
    /// top wall.
    fn walled(rig: &Rig, name: &str, w: usize, h: usize, join: Join) -> Box<dyn Shape> {
        let mut rows = vec!["#".repeat(w); h];
        for row in rows.iter_mut().take(h - 1).skip(1) {
            *row = format!("#{}#", ".".repeat(w - 2));
        }
        rows[0].replace_range(w / 2..w / 2 + 1, "E");
        let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
        let (wall, floor) = (rig.wall, rig.floor);
        let prefab = crate::prefab::Prefab::parse_cells(&rows, |c| match c {
            '#' => crate::prefab::PrefabCell::Tile(wall),
            '.' => crate::prefab::PrefabCell::Tile(floor),
            _ => crate::prefab::PrefabCell::Entry,
        })
        .unwrap();
        Box::new(PrefabShape::new(name, &prefab, join).unwrap())
    }

    #[test]
    fn a_piece_that_cannot_fit_fails_the_place_by_name_and_retrying_returns_the_first_attempt_that_laid_it() {
        let rig = rig();
        let mut wide = accrete(&rig, 3);
        wide.pieces = vec![walled(&rig, "too wide", 90, 6, Join::Door)];
        let e = build(wide, &rig, 84, 48, 1).expect_err("no attempt lays it");
        assert!(e.pass == "accrete" && e.reason.contains("too wide"), "{e}");

        // A large room asked of a crowded map with little patience: some
        // attempts find no site for it and some do.
        let pass = || {
            let mut pass = accrete(&rig, 3);
            pass.pieces = vec![walled(&rig, "great hall", 24, 16, Join::Door)];
            pass.late_pct = 34;
            pass.budget = GrowthBudget::Open { open_pct: 38, patience: 40 };
            pass
        };
        let run =
            |s: u64, attempts: u32| Chain::new().then(pass()).run_retrying(|| BaseContext::blank(84, 48, rig.tiles.clone(), rig.wall), RunSeed(s), attempts);
        let retried = std::sync::atomic::AtomicUsize::new(0);
        par_seeds(seeds(0..40), |s| {
            let Some(first) = (1..=30).find(|n| run(s, *n).is_ok()) else { panic!("seed {s}: no attempt laid it") };
            if first == 1 {
                return;
            }
            retried.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let failed = run(s, first - 1).expect_err("the attempts before it failed");
            assert!(failed.reason.contains("great hall"), "seed {s}: it failed for the piece: {failed}");
            let (laid, again) = (run(s, first).unwrap(), run(s, 30).unwrap());
            assert_eq!(laid.terrain(), again.terrain(), "seed {s}: the first attempt that laid it is the place");
            assert_eq!(again.outputs().iter::<Area>().filter(|a| a.shape == "great hall").count(), 1, "seed {s}");
        });
        assert!(retried.into_inner() > 0, "some seed needed a second attempt");
    }

    #[test]
    fn a_locked_join_is_laid_as_the_locked_tile_and_a_sealed_one_as_the_sealed_tile_on_every_way_in() {
        let rig = rig();
        for (join, tile) in [(Join::Locked(5), rig.locked()), (Join::Sealed, rig.sealed())] {
            for s in 0..20 {
                let ctx = build(owing(&rig, join), &rig, 84, 48, s).unwrap_or_else(|e| panic!("{join:?} seed {s}: {e}"));
                let hall = ctx.outputs().iter::<Area>().find(|a| a.shape == "hall").expect("laid").index;
                let ways: Vec<&Opening> = ctx.outputs().iter::<Opening>().filter(|o| o.areas.0 == hall || o.areas.1 == hall).collect();
                assert!(!ways.is_empty(), "seed {s}");
                for o in ways {
                    assert_eq!(o.join, join, "seed {s}");
                    assert_eq!(ctx.terrain().get(o.cells[0]), Some(tile), "{join:?} seed {s}");
                }
            }
        }
    }

    /// A hall locked or sealed has two entries, and growth joins it at one:
    /// the other stays wall, so everything else in the place is walked to
    /// without crossing the lock, and the way down, measured through every
    /// door, is never behind it either.
    #[test]
    fn a_locked_or_sealed_piece_keeps_only_itself_behind_its_lock_and_the_way_down_is_never_there() {
        let rig = rig();
        let (w, h) = (84, 48);
        for join in [Join::Locked(5), Join::Sealed] {
            for s in 0..40 {
                let chain = Chain::new()
                    .then(owing(&rig, join))
                    .then(crate::OpenLoops {
                        door: rig.door,
                        min_detour: 10,
                        max: 8,
                        order: crate::LoopOrder::LongestFirst,
                        pairs: crate::LoopPairs::OnePerPair,
                    })
                    .then(crate::dungeon::RandomStart)
                    .then(crate::dungeon::FarthestExit);
                let ctx = chain
                    .run_retrying(|| BaseContext::blank(w, h, rig.tiles.clone(), rig.wall), RunSeed(s), 20)
                    .unwrap_or_else(|e| panic!("{join:?} seed {s}: {e}"));
                let hall = ctx.outputs().iter::<Area>().find(|a| a.shape == "hall").expect("laid");
                let ways = ctx.outputs().iter::<Opening>().filter(|o| o.areas.0 == hall.index || o.areas.1 == hall.index).count();
                assert_eq!(ways, 1, "{join:?} seed {s}: one way in, the spare entry left wall");
                let start = ctx.outputs().first::<crate::passes::StartPoint>().unwrap().0;
                let mut seen = BitGrid::new(w, h);
                let tables = ctx.tiles().tables();
                flood(ctx.terrain().grid(), start, |i| tables.walkable[ctx.terrain().get_idx(i).index()], Steps::Four, &mut seen);
                for a in ctx.outputs().iter::<Area>().filter(|a| a.index != hall.index) {
                    assert!(a.cells.iter().all(|c| seen.contains(*c)), "{join:?} seed {s}: area {} lies behind the lock", a.index);
                }
                let exit = ctx.outputs().first::<crate::dungeon::ExitPoint>().unwrap().0;
                assert!(seen.contains(exit) && !hall.cells.contains(&exit), "{join:?} seed {s}: the way down at {exit:?} is behind the lock");
            }
        }
    }

    /// A walled hall with an entry on its north, west and east walls and
    /// none on its back, the south, and the mark 'X' at its heart: drawn
    /// for an edge, as a landmark is.
    pub(crate) fn landmark(rig: &Rig) -> Prefab {
        let (wall, floor) = (rig.wall, rig.floor);
        Prefab::parse_cells(
            &[
                "####E####", //
                "#.......#", //
                "E...X...E", //
                "#.......#", //
                "#########", //
            ],
            |c| match c {
                '#' => crate::prefab::PrefabCell::Tile(wall),
                '.' => crate::prefab::PrefabCell::Tile(floor),
                'X' => crate::prefab::PrefabCell::Mark(Some(floor)),
                'E' => crate::prefab::PrefabCell::Entry,
                _ => crate::prefab::PrefabCell::Clear,
            },
        )
        .unwrap()
        .keyed(9)
    }

    /// A long bar, a run of floor with an entry at each end and two on its
    /// north wall, for a span.
    pub(crate) fn bar(rig: &Rig) -> Prefab {
        let (wall, floor) = (rig.wall, rig.floor);
        Prefab::parse_cells(
            &[
                "#####E#####E#####", //
                "E...............E", //
                "#################", //
            ],
            |c| match c {
                '#' => crate::prefab::PrefabCell::Tile(wall),
                '.' => crate::prefab::PrefabCell::Tile(floor),
                'E' => crate::prefab::PrefabCell::Entry,
                _ => crate::prefab::PrefabCell::Clear,
            },
        )
        .unwrap()
        .keyed(10)
    }

    /// The usual growth round `prefab` laid first, at one of `at`.
    pub(crate) fn seeded(rig: &Rig, prefab: &Prefab, at: Vec<Placement>) -> Accrete {
        let mut pass = accrete(rig, 3);
        pass.first = Some(FirstPiece::new("landmark", prefab, at, Orient::TurnedOrMirrored).unwrap());
        pass
    }

    /// Every open cell of `ctx` can be walked to from every other.
    fn connected(ctx: &BaseContext) -> bool {
        let tables = ctx.tiles().tables();
        let (w, h) = (ctx.terrain().width(), ctx.terrain().height());
        let open = |i: usize| tables.walkable[ctx.terrain().get_idx(i).index()];
        let start = ctx.outputs().first::<Area>().unwrap().cells[0];
        let mut seen = BitGrid::new(w, h);
        flood(ctx.terrain().grid(), start, open, Steps::Four, &mut seen) == (0..(w * h) as usize).filter(|i| open(*i)).count()
    }

    /// What every place grown round a landmark holds: the landmark as its
    /// first area and its one stamp keyed as drawn, published where that
    /// stamp landed, and every open cell walked to from every other.
    fn grown_round(pass: Accrete, rig: &Rig, w: i32, h: i32, s: u64) -> (BaseContext, Landmark) {
        let ctx = build(pass, rig, w, h, s).unwrap_or_else(|e| panic!("{w}x{h} seed {s}: {e}"));
        let landmark = ctx.outputs().first::<Landmark>().expect("a landmark is published").clone();
        assert_eq!(ctx.outputs().first::<Area>().unwrap().shape, "landmark", "{w}x{h} seed {s}: the landmark is the first area");
        let stamp = ctx.outputs().iter::<Stamped>().find(|st| st.bounds == landmark.bounds).expect("its stamp is where it landed");
        assert!(stamp.prefab.is_some(), "{w}x{h} seed {s}");
        assert!(connected(&ctx), "{w}x{h} seed {s}: the place is not all walked to");
        (ctx, landmark)
    }

    #[test]
    fn a_centred_landmark_lies_at_the_middle_of_the_map_and_the_place_grown_round_it_is_connected() {
        let rig = rig();
        for (w, h, seeds) in sizes() {
            for s in seeds {
                let (_, l) = grown_round(seeded(&rig, &landmark(&rig), vec![Placement::Center]), &rig, w, h, s);
                assert_eq!((l.bounds.x, l.bounds.y), ((w - l.bounds.width) / 2, (h - l.bounds.height) / 2), "{w}x{h} seed {s}");
                assert_eq!(l.sides, Sides::WestEast, "a wide map is divided across its width");
            }
        }
    }

    /// The side of `l` that stands against an edge of a `w` by `h` map, its
    /// back on the first row or column inside the border.
    fn edge_of(l: &Landmark, w: i32, h: i32) -> Option<Direction> {
        let b = l.bounds;
        [(b.bottom() == h - 1, Direction::South), (b.y == 1, Direction::North), (b.x == 1, Direction::West), (b.right() == w - 1, Direction::East)]
            .into_iter()
            .find(|(against, _)| *against)
            .map(|(_, d)| d)
    }

    #[test]
    fn an_edge_landmark_stands_against_its_edge_with_its_back_and_any_edge_its_facings_allow_is_drawn() {
        let rig = rig();
        let (w, h) = (84, 48);
        let mut edges = std::collections::BTreeSet::new();
        for s in 0..40 {
            let (ctx, l) = grown_round(seeded(&rig, &landmark(&rig), vec![Placement::Edge]), &rig, w, h, s);
            let edge = edge_of(&l, w, h).unwrap_or_else(|| panic!("seed {s}: {:?} stands against no edge", l.bounds));
            let b = l.bounds;
            let back: Vec<Point> = match edge {
                Direction::South => (b.x..b.right()).map(|x| Point::new(x, b.bottom() - 1)).collect(),
                Direction::North => (b.x..b.right()).map(|x| Point::new(x, b.y)).collect(),
                Direction::West => (b.y..b.bottom()).map(|y| Point::new(b.x, y)).collect(),
                _ => (b.y..b.bottom()).map(|y| Point::new(b.right() - 1, y)).collect(),
            };
            assert!(back.iter().all(|p| ctx.terrain().get(*p) == Some(rig.wall)), "seed {s}: the side against the {edge:?} edge is not its back");
            let along = if matches!(edge, Direction::South | Direction::North) { Sides::WestEast } else { Sides::NorthSouth };
            assert_eq!(l.sides, along, "seed {s}: an edge piece divides the place along its edge");
            edges.insert(format!("{edge:?}"));
        }
        assert_eq!(edges.len(), 4, "a piece free to turn backs onto every edge: {edges:?}");
        // A piece that may not turn stands only as drawn, its back south.
        let upright = landmark(&rig).declaring(crate::prefab::Rotation::None, crate::prefab::Mirror::LeftRight);
        for s in 0..20 {
            let (_, l) = grown_round(seeded(&rig, &upright, vec![Placement::Edge]), &rig, w, h, s);
            assert_eq!(edge_of(&l, w, h), Some(Direction::South), "seed {s}");
        }
    }

    #[test]
    fn a_span_crosses_the_middle_of_the_map_along_its_length_and_divides_the_two_halves_it_lies_between() {
        let rig = rig();
        let (w, h) = (84, 48);
        let mut ways = std::collections::BTreeSet::new();
        for s in 0..40 {
            let (_, l) = grown_round(seeded(&rig, &bar(&rig), vec![Placement::Span]), &rig, w, h, s);
            let b = l.bounds;
            if b.width > b.height {
                assert!(b.y <= h / 2 && h / 2 < b.bottom() && b.x == (w - b.width) / 2, "seed {s}: {b:?} lies across the middle row");
                assert_eq!(l.sides, Sides::NorthSouth, "seed {s}");
            } else {
                assert!(b.x <= w / 2 && w / 2 < b.right() && b.y == (h - b.height) / 2, "seed {s}: {b:?} lies across the middle column");
                assert_eq!(l.sides, Sides::WestEast, "seed {s}");
            }
            ways.insert(b.width > b.height);
        }
        assert_eq!(ways.len(), 2, "a bar free to turn lies both ways");
    }

    #[test]
    fn a_landmark_laid_anywhere_keeps_a_margin_from_every_edge_and_lands_in_more_than_one_place() {
        let rig = rig();
        let (w, h) = (84, 48);
        let mut spots = std::collections::BTreeSet::new();
        for s in 0..30 {
            let (_, l) = grown_round(seeded(&rig, &landmark(&rig), vec![Placement::Anywhere]), &rig, w, h, s);
            let (mx, my) = (w * 15 / 100, h * 15 / 100);
            let b = l.bounds;
            assert!(b.x >= mx && b.right() <= w - mx && b.y >= my && b.bottom() <= h - my, "seed {s}: {b:?} is inside the margin");
            spots.insert((b.x, b.y));
        }
        assert!(spots.len() > 10, "thirty places put it in {} spots", spots.len());
    }

    /// Placements drawn per attempt: a place offered two is grown round
    /// each of them over a span of seeds.
    #[test]
    fn a_landmark_offered_several_placements_is_laid_at_each_over_a_span_of_seeds() {
        let rig = rig();
        let (w, h) = (84, 48);
        let (mut centred, mut edged) = (0, 0);
        for s in 0..30 {
            let (_, l) = grown_round(seeded(&rig, &landmark(&rig), vec![Placement::Center, Placement::Edge]), &rig, w, h, s);
            match edge_of(&l, w, h) {
                Some(_) => edged += 1,
                None => centred += 1,
            }
        }
        assert!(centred > 0 && edged > 0, "{centred} centred and {edged} against an edge");
    }

    #[test]
    fn a_first_piece_asked_into_a_room_at_a_point_or_nowhere_is_refused_naming_why() {
        let rig = rig();
        let refused = |at: Vec<Placement>| FirstPiece::new("landmark", &landmark(&rig), at, Orient::TurnedOrMirrored).err().expect("refused").reason;
        let any = refused(vec![Placement::Center, Placement::AnyRoom]);
        assert!(any.contains("landmark") && any.contains("AnyRoom") && any.contains("no room"), "{any}");
        assert!(refused(vec![Placement::InRoom(2)]).contains("InRoom(2)"));
        let at = refused(vec![Placement::Edge, Placement::At(Point::new(3, 4))]);
        assert!(at.contains("landmark") && at.contains("At(") && at.contains("drawn afresh"), "{at}");
        assert!(refused(Vec::new()).contains("no placement"));
        let shut = Prefab::parse(&["###", "#.#", "###"], |c| (c == '#').then_some(rig.wall)).unwrap();
        let e = FirstPiece::new("shut", &shut, vec![Placement::Center], Orient::Fixed).err().expect("refused").reason;
        assert!(e.contains("no entry"), "{e}");
    }

    /// A landmark too large for the map fails the place by its name, never
    /// a panic and never a place grown without it.
    #[test]
    fn a_landmark_that_fits_nowhere_fails_the_place_by_name() {
        let rig = rig();
        let e = build(seeded(&rig, &bar(&rig), vec![Placement::Anywhere, Placement::Center]), &rig, 14, 14, 1).expect_err("no map that small holds it");
        assert!(e.pass == "accrete" && e.reason.contains("landmark"), "{e}");
    }

    /// Folds one value into a running FNV-1a hash.
    pub(crate) fn fold(hash: &mut u64, value: i64) {
        for byte in value.to_le_bytes() {
            *hash ^= u64::from(byte);
            *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    /// A fingerprint tripwire, not a property: the number is what growth
    /// by an open share came to before growth could be held to a number of
    /// attempts, over the plain districts, a place owing a piece and one
    /// opening with a shape, and the test fails when any change moves it,
    /// so the budget the engine has always grown by is proven unchanged.
    /// A change that means to move it re-baselines the number and says so.
    #[test]
    fn growth_by_open_share_grows_the_same_places_as_before() {
        let rig = rig();
        let opening = || {
            let mut pass = accrete(&rig, 3);
            pass.opening = vec![(1, 1)];
            pass
        };
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        for s in 0..4 {
            for pass in [accrete(&rig, 3), owing(&rig, Join::Door), opening()] {
                let ctx = build(pass, &rig, 84, 48, s).unwrap_or_else(|e| panic!("seed {s}: {e}"));
                for p in ctx.terrain().bounds().cells() {
                    fold(&mut hash, i64::from(ctx.terrain().get(p).expect("on the map").index() as u32));
                }
                for a in ctx.outputs().iter::<Area>() {
                    for v in [a.bounds.x, a.bounds.y, a.bounds.width, a.bounds.height, a.cells.len() as i32] {
                        fold(&mut hash, i64::from(v));
                    }
                }
                fold(&mut hash, ctx.outputs().iter::<Opening>().count() as i64);
            }
        }
        assert_eq!(hash, 10_799_882_027_674_166_343, "growth by an open share moved");
    }

    /// Brogue's map, grown from one district of small rooms joined by
    /// doors, held to `budget`.
    fn small_rooms(rig: &Rig, budget: GrowthBudget) -> Accrete {
        let mut pass = accrete(rig, 1);
        pass.shapes = vec![Box::new(Rectangle { name: "room".into(), w: (3, 6), h: (2, 4), join: Join::Door })];
        pass.districts = vec![District { name: "rooms".into(), shapes: vec![(0, 1)] }];
        pass.budget = budget;
        pass
    }

    #[test]
    fn growth_by_attempts_lays_no_more_pieces_than_its_most() {
        let rig = rig();
        par_seeds(seeds(0..40), |s| {
            let ctx = build(small_rooms(&rig, GrowthBudget::Attempts { attempts: 200, most: 5 }), &rig, 79, 29, s).unwrap_or_else(|e| panic!("seed {s}: {e}"));
            assert_eq!(ctx.outputs().iter::<Area>().count(), 5, "seed {s}");
        });
    }

    #[test]
    fn growth_by_attempts_stops_after_its_attempts_however_little_is_open() {
        let rig = rig();
        par_seeds(seeds(0..40), |s| {
            let ctx = build(small_rooms(&rig, GrowthBudget::Attempts { attempts: 3, most: 99 }), &rig, 79, 29, s).unwrap_or_else(|e| panic!("seed {s}: {e}"));
            let areas = ctx.outputs().iter::<Area>().count();
            assert!((1..=4).contains(&areas), "seed {s}: {areas} areas from the opening and three attempts");
        });
    }

    #[test]
    fn a_centred_opening_piece_is_centred_on_the_map() {
        let rig = rig();
        for budget in [GrowthBudget::Open { open_pct: 20, patience: 300 }, GrowthBudget::Attempts { attempts: 35, most: 35 }] {
            par_seeds(seeds(0..40), |s| {
                let mut pass = small_rooms(&rig, budget);
                pass.shapes.push(Box::new(Rectangle { name: "hall".into(), w: (8, 15), h: (5, 9), join: Join::Door }));
                pass.opening = vec![(1, 1)];
                pass.opening_at = OpeningAt::Centred;
                let ctx = build(pass, &rig, 79, 29, s).unwrap_or_else(|e| panic!("{budget:?} seed {s}: {e}"));
                let first = ctx.outputs().iter::<Area>().find(|a| a.shape == "hall").expect("the opening piece is laid");
                let b = first.bounds;
                // Twice the centre, so an even width is measured exactly.
                let (cx, cy) = (2 * b.x + b.width - 1, 2 * b.y + b.height - 1);
                assert!((cx - 78).abs() <= 2 && (cy - 28).abs() <= 2, "{budget:?} seed {s}: {b:?} is off the middle of 79x29");
            });
        }
    }

    #[test]
    fn the_opening_piece_is_drawn_from_its_weighted_shapes() {
        let rig = rig();
        par_seeds(seeds(0..40), |s| {
            let mut pass = small_rooms(&rig, GrowthBudget::Attempts { attempts: 35, most: 35 });
            pass.shapes.push(Box::new(Rectangle { name: "never".into(), w: (8, 8), h: (5, 5), join: Join::Door }));
            pass.shapes.push(Box::new(Rectangle { name: "always".into(), w: (8, 8), h: (5, 5), join: Join::Door }));
            pass.opening = vec![(1, 0), (2, 1)];
            let ctx = build(pass, &rig, 79, 29, s).unwrap_or_else(|e| panic!("seed {s}: {e}"));
            let areas: Vec<&Area> = ctx.outputs().iter::<Area>().collect();
            assert_eq!(areas[0].shape, "always", "seed {s}");
            assert!(!areas.iter().any(|a| a.shape == "never"), "seed {s}");
        });
    }

    #[test]
    fn one_per_side_offers_at_most_one_joining_site_in_each_direction() {
        let doors = DoorSites::OnePerSide { ray: 10 };
        let shapes: Vec<Box<dyn Shape>> = vec![
            Box::new(Rectangle { name: "r".into(), w: (3, 9), h: (2, 6), join: Join::Door }),
            Box::new(Cross { name: "c".into(), long: (9, 13), short: (3, 5), join: Join::Door }),
            Box::new(round_room()),
            Box::new(chunky_room()),
            Box::new(compact_cave()),
        ];
        let rect = Piece::from_cells(GridRect::new(0, 0, 6, 4).cells().collect());
        let mut north = Vec::new();
        for s in 0..200 {
            let mut rng = stream(s);
            for shape in &shapes {
                let piece = shape.draw(&mut rng);
                let joining = doors.joining(&piece, &mut rng);
                for d in Direction::CARDINALS {
                    assert!(joining.iter().filter(|(_, f)| *f == d).count() <= 1, "seed {s}: {} offers more than one site facing {d:?}", shape.name());
                }
                assert!(joining.iter().all(|j| piece.sites.contains(j)), "seed {s}: {} offers a site it does not have", shape.name());
            }
            // Straight out of a rectangle is open rock every way, so it
            // offers one site each way, drawn from all of them.
            let joining = doors.joining(&rect, &mut rng);
            assert_eq!(joining.iter().map(|(_, d)| *d).collect::<Vec<_>>(), Direction::CARDINALS, "seed {s}");
            north.push(joining[0].0.x);
        }
        north.sort_unstable();
        north.dedup();
        assert_eq!(north, (0..6).collect::<Vec<_>>(), "every site along the top is drawn");
        assert_eq!(DoorSites::Any.joining(&rect, &mut stream(0)), rect.sites, "under Any every site joins");
    }

    #[test]
    fn a_site_whose_ray_crosses_its_own_piece_is_never_a_joining_site() {
        // A U whose notch is two cells across: each site inside it faces
        // the arm across from it, a cell beyond.
        let mut cells: Vec<Point> = GridRect::new(0, 3, 6, 2).cells().collect();
        cells.extend(GridRect::new(0, 0, 2, 3).cells());
        cells.extend(GridRect::new(4, 0, 2, 3).cells());
        let u = Piece::from_cells(cells);
        let (e, w) = (Direction::East, Direction::West);
        let inside = [(Point::new(2, 0), e), (Point::new(2, 1), e), (Point::new(3, 0), w), (Point::new(3, 1), w)];
        assert!(inside.iter().all(|s| u.sites.contains(s)), "the notch's sites are sites of the piece");
        let mut short = false;
        for s in 0..200 {
            let joining = DoorSites::OnePerSide { ray: 10 }.joining(&u, &mut stream(s));
            assert!(!joining.iter().any(|j| inside.contains(j)), "seed {s}: {joining:?} joins inside the notch");
            assert_eq!(joining.len(), 4, "seed {s}: the outside still offers one each way");
            // A ray of one stops short of the far arm, so the notch may join.
            short |= DoorSites::OnePerSide { ray: 1 }.joining(&u, &mut stream(s)).iter().any(|j| inside.contains(j));
        }
        assert!(short, "a ray too short to reach the far arm keeps the notch's sites");
    }

    #[test]
    fn every_site_of_a_laid_piece_is_still_on_the_frontier() {
        let rig = rig();
        // A piece joins at one site a side, but what grows on later may meet
        // it at any: shown by an area left by two openings facing one way.
        let twice = (0..40).any(|s| {
            let mut pass = small_rooms(&rig, GrowthBudget::Attempts { attempts: 35, most: 36 });
            pass.shapes.push(Box::new(Rectangle { name: "hall".into(), w: (8, 15), h: (5, 9), join: Join::Door }));
            pass.opening = vec![(1, 1)];
            pass.opening_at = OpeningAt::Centred;
            pass.doors = DoorSites::OnePerSide { ray: 10 };
            let ctx = build(pass, &rig, 79, 29, s).unwrap_or_else(|e| panic!("seed {s}: {e}"));
            let out: Vec<(usize, Direction)> = ctx.outputs().iter::<Opening>().map(|o| (o.areas.0, o.facing)).collect();
            out.iter().enumerate().any(|(i, way)| out[i + 1..].contains(way))
        });
        assert!(twice, "no area was left twice the same way in 40 seeds");
    }

    /// Brogue's map of small rooms and crosses grown for Brogue's attempts,
    /// each attempt rolling a hallway of Brogue's lengths and reach at
    /// `chance_pct`, none in the last attempts as `none_in_last` says.
    fn hallways(rig: &Rig, chance_pct: u32, none_in_last: u32, doors: DoorSites) -> Accrete {
        let mut pass = small_rooms(rig, GrowthBudget::Attempts { attempts: 35, most: 36 });
        pass.shapes.push(Box::new(Cross { name: "cross".into(), long: (7, 11), short: (3, 4), join: Join::Door }));
        pass.districts[0].shapes.push((1, 1));
        pass.doors = doors;
        pass.hallway = Some(Hallway { name: "hallway".into(), chance_pct, across: (5, 15), down: (2, 9), reach: (15, 9), oblique_pct: 15, none_in_last });
        pass
    }

    /// Every hallway of `ctx`: its area, the arch it leaves its room by,
    /// the room's index and the direction it runs away from the room.
    fn hallways_of(ctx: &BaseContext) -> Vec<(&Area, &Opening, usize, Direction)> {
        let halls = ctx.outputs().iter::<Area>().filter(|a| a.shape == "hallway");
        halls
            .map(|hall| {
                let mut arches = ctx.outputs().iter::<Opening>().filter(|o| o.join == Join::Arch && (o.areas.0 == hall.index || o.areas.1 == hall.index));
                let arch = arches.next().expect("a hallway leaves its room by an arch");
                assert!(arches.next().is_none(), "a hallway has one arch");
                // An opening's facing leads from its first area to its second.
                let (room, away) = if arch.areas.0 == hall.index { (arch.areas.1, arch.facing.opposite()) } else { (arch.areas.0, arch.facing) };
                (hall, arch, room, away)
            })
            .collect()
    }

    #[test]
    fn a_hallway_is_straight_and_as_long_as_its_axis_allows() {
        let rig = rig();
        let mut ran = [false; 2];
        for s in seeds(0..40) {
            let ctx = build(hallways(&rig, 100, 5, DoorSites::OnePerSide { ray: 10 }), &rig, 79, 29, s).unwrap_or_else(|e| panic!("seed {s}: {e}"));
            for (hall, arch, _, away) in hallways_of(&ctx) {
                // The arch is its first cell of floor.
                let length = hall.cells.len() as i32 + 1;
                let across = matches!(away, Direction::East | Direction::West);
                let (lo, hi) = if across { (5, 15) } else { (2, 9) };
                assert!((lo..=hi).contains(&length), "seed {s}: a hallway running {away:?} is {length} long");
                let mut run: Vec<Point> = (1..length).map(|k| along(arch.cells[0], away, k)).collect();
                run.sort_by_key(|p| (p.y, p.x));
                assert_eq!(hall.cells, run, "seed {s}: the hallway is not one straight run from its arch");
                ran[usize::from(across)] = true;
            }
        }
        assert_eq!(ran, [true, true], "hallways ran both down and across");
    }

    /// Each area's parent toward the first area, and the opening between,
    /// over a place whose openings are a tree.
    fn parents(ctx: &BaseContext) -> Vec<Option<(usize, Opening)>> {
        let n = ctx.outputs().iter::<Area>().count();
        let mut parent = vec![None; n];
        let mut seen = vec![false; n];
        seen[0] = true;
        let mut queue = vec![0];
        while let Some(a) = queue.pop() {
            for o in ctx.outputs().iter::<Opening>() {
                let next = match o.areas {
                    (x, y) if x == a => y,
                    (x, y) if y == a => x,
                    _ => continue,
                };
                if !seen[next] {
                    seen[next] = true;
                    parent[next] = Some((a, o.clone()));
                    queue.push(next);
                }
            }
        }
        parent
    }

    #[test]
    fn a_room_with_a_hallway_is_reached_only_through_it() {
        let rig = rig();
        let mut oblique = false;
        for s in seeds(0..40) {
            let ctx = build(hallways(&rig, 100, 5, DoorSites::OnePerSide { ray: 10 }), &rig, 79, 29, s).unwrap_or_else(|e| panic!("seed {s}: {e}"));
            let parent = parents(&ctx);
            for (hall, arch, room, away) in hallways_of(&ctx) {
                // Every way from the first area to the room ends at the arch.
                assert_eq!(parent[room].as_ref().map(|(p, o)| (*p, o)), Some((hall.index, arch)), "seed {s}: room {room} is reached past its hallway");
                // And the hallway is reached at its far end alone.
                let (_, way_in) = parent[hall.index].as_ref().expect("a hallway is reached");
                let last = along(arch.cells[0], away, hall.cells.len() as i32);
                let ahead = along(last, away, 1);
                let sides = away.perpendicular().map(|p| along(last, p, 1));
                let at = way_in.cells[0];
                assert!(at == ahead || sides.contains(&at), "seed {s}: hallway {} is entered at {at:?}, not past its end {last:?}", hall.index);
                oblique |= sides.contains(&at);
            }
        }
        assert!(oblique, "an oblique hallway was entered from the side");
    }

    #[test]
    fn no_hallway_is_rolled_in_the_last_attempts() {
        let rig = rig();
        let doors = DoorSites::OnePerSide { ray: 10 };
        let count = |none_in_last: u32, s: u64| {
            let ctx = build(hallways(&rig, 100, none_in_last, doors), &rig, 79, 29, s).unwrap_or_else(|e| panic!("seed {s}: {e}"));
            ctx.outputs().iter::<Area>().filter(|a| a.shape == "hallway").count()
        };
        par_seeds(seeds(0..40), |s| {
            // Past all 35 attempts none rolls; 33 leaves attempts 0 to 2.
            assert_eq!(count(36, s), 0, "seed {s}");
            assert!(count(33, s) <= 3, "seed {s}: a hallway was rolled past attempt 2");
        });
        assert!((0..40).any(|s| count(33, s) == 3), "attempt 2 never laid a hallway");
    }

    #[test]
    fn a_hallway_is_published_as_an_area_that_is_not_a_room() {
        let rig = rig();
        par_seeds(seeds(0..40), |s| {
            let ctx = build(hallways(&rig, 100, 5, DoorSites::OnePerSide { ray: 10 }), &rig, 79, 29, s).unwrap_or_else(|e| panic!("seed {s}: {e}"));
            let areas: Vec<&Area> = ctx.outputs().iter::<Area>().collect();
            let halls = hallways_of(&ctx);
            assert!(!halls.is_empty(), "seed {s}: no hallway was laid");
            assert_eq!(ctx.outputs().iter::<Room>().count(), areas.len() - halls.len(), "seed {s}: a room for every area but a hallway");
            for (hall, _, room, _) in halls {
                let ways = ctx.outputs().iter::<Opening>().filter(|o| o.areas.0 == hall.index || o.areas.1 == hall.index).count();
                // Its far end and its arch, and whatever grew on along it.
                assert!(ways >= 2, "seed {s}: hallway {} has {ways} way, so trimming could take it", hall.index);
                assert!(!ctx.outputs().iter::<Room>().any(|r| hall.cells.contains(&r.0.origin())), "seed {s}: a room lies in hallway {}", hall.index);
                assert_eq!(hall.district, areas[room].district, "seed {s}");
            }
        });
    }

    #[test]
    fn a_hallway_under_an_open_share_or_shorter_than_its_arch_and_a_cell_is_an_error_by_name() {
        let rig = rig();
        let mut open = hallways(&rig, 100, 5, DoorSites::Any);
        open.budget = GrowthBudget::Open { open_pct: 20, patience: 300 };
        assert!(build(open, &rig, 79, 29, 1).unwrap_err().reason.contains("hallway"));
        for (across, down) in [((1, 15), (2, 9)), ((5, 15), (9, 2))] {
            let mut short = hallways(&rig, 100, 5, DoorSites::Any);
            short.hallway.as_mut().expect("it has one").across = across;
            short.hallway.as_mut().expect("it has one").down = down;
            assert!(build(short, &rig, 79, 29, 1).unwrap_err().reason.contains("hallway"), "{across:?} and {down:?}");
        }
    }

    #[test]
    fn a_hallway_leaves_only_by_a_side_whose_reach_stays_on_the_map() {
        let map = GridRect::new(0, 0, 79, 29);
        let hallway = Hallway { name: "hallway".into(), chance_pct: 100, across: (5, 15), down: (2, 9), reach: (15, 9), oblique_pct: 15, none_in_last: 5 };
        // Twenty tall, centred on a map of 29: nine past its top or bottom
        // is off the map, and fifteen past either side is on it.
        let tall = Piece::from_cells(GridRect::new(0, 0, 3, 20).cells().collect());
        let small = Piece::from_cells(GridRect::new(0, 0, 3, 3).cells().collect());
        let mut down = false;
        for s in 0..200 {
            let mut rng = stream(s);
            for (piece, may_run_down) in [(&tall, false), (&small, true)] {
                let joining = DoorSites::OnePerSide { ray: 10 }.joining(piece, &mut rng);
                let drawn = hallway.lead(Candidate { piece: piece.clone(), joining, hallway: None }, map, &mut rng);
                let out = drawn.hallway.expect("a side always has its reach").out;
                let runs_down = matches!(out, Direction::North | Direction::South);
                assert!(may_run_down || !runs_down, "seed {s}: a hallway runs {out:?} out of a piece twenty tall");
                down |= runs_down;
            }
        }
        assert!(down, "a small piece's hallway never ran down");
    }
}
