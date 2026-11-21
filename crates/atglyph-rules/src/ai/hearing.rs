//! How far a sound carries, and whether a listener hears what is left.
//!
//! Hearing is a second sense beside sight, and deliberately not a knob on
//! [`NoticeStats`](super::NoticeStats): sight answers who is seen, hearing
//! answers where something happened. A listener that hears a sound knows a
//! place, never a who, and goes to look; whether it then sees anyone is the
//! ordinary notice roll.
//!
//! Loudness and threshold are whole steps, the way a designer thinks of
//! "heard eight tiles off", and a listener's reach is a percent of the
//! loudness, so keen ears at 200 hear a sound of eight sixteen tiles off.
//! What a sound spends travelling is hundredths of a step, the engine's one
//! unit for costs, so a diagonal spends 141 of it and not 100.
//!
//! A sound floods once from where it was made, a [`SoundFlood`], and every
//! listener reads the cost of the cheapest way to where it stands. A closed
//! door on the way takes steps off what is left or halves it, as the game's
//! [`Muffle`] says, the same for every listener, so how far each hears is
//! its own reach measured against one flood.
//!
//! What a listener remembers is an [`Awareness`](super::Awareness): `Alert`
//! is "heard something there, this many turns ago", and it is forgotten
//! the way a lost trail is.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use atglyph_core::turn::BASE_ACTION_COST;
use atglyph_core::{Direction, GridRect, Point};
use serde::{Deserialize, Serialize};

/// How keenly a listener hears.
///
/// Serde-ready, so a game writes it straight into a bestiary file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HearingStats {
    /// Loudness must arrive with at least this many steps of it left to be
    /// heard. Zero hears a sound to the last step it carries.
    pub threshold: i32,
    /// Turns it goes on looking for a sound before it forgets.
    #[serde(default = "default_memory")]
    pub memory: u32,
    /// How far it hears, in percent of a sound's loudness: 100 hears a
    /// sound as far as it carries over open ground, 200 twice as far.
    /// Read as 100 when a content file leaves it out.
    #[serde(default = "default_reach_pct")]
    pub reach_pct: u32,
}

fn default_memory() -> u32 {
    6
}

fn default_reach_pct() -> u32 {
    100
}

impl Default for HearingStats {
    /// Hears to the edge of a sound, as far as it carries, and looks for
    /// six turns.
    fn default() -> Self {
        Self { threshold: 0, memory: default_memory(), reach_pct: default_reach_pct() }
    }
}

/// What a cell a sound can enter does to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SoundCell {
    /// Passed at a step, as open ground.
    Open,
    /// A closed door, passed as the game's [`Muffle`] says.
    ClosedDoor,
}

/// What a tile does to a sound, or `None` when it stops it.
///
/// Read from the flags a tile already has rather than a field of its own:
/// what a thrown thing passes, sound passes as open ground; what stops a
/// thrown thing and opens is a closed door; anything else that stops a
/// thrown thing is a wall.
pub fn carries(blocks_projectiles: bool, opens: bool) -> Option<SoundCell> {
    match (blocks_projectiles, opens) {
        (false, _) => Some(SoundCell::Open),
        (true, true) => Some(SoundCell::ClosedDoor),
        (true, false) => None,
    }
}

/// What a closed door does to a sound passing it, the same for every
/// listener.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Muffle {
    /// The door is a step and this many more to pass, so what is left
    /// beyond it is this many steps less. A muffle below zero is none.
    Steps(i32),
    /// The door halves what is left of the sound: a sound of 20 with 18
    /// left at a door has 9 left in it and carries 9 steps beyond it, for
    /// every listener in the proportion it hears.
    ///
    /// A way is priced as though every step after the k-th closed door on
    /// it cost 2^k, which is what makes the cheapest way the one that
    /// carries furthest; what a listener has left by a way is its reach
    /// less that cost, halved once for each door the way passed
    /// ([`SoundFlood::left_at`]), and a threshold comes off what is left
    /// after the halvings.
    Halves,
}

impl Muffle {
    /// What entering a cell costs a sound that has passed `doors` closed
    /// doors, in hundredths of a step, a diagonal 1.414 of a straight step.
    fn step(self, cell: SoundCell, diagonal: bool, doors: usize) -> i64 {
        let base = match (cell, self) {
            (SoundCell::ClosedDoor, Muffle::Steps(muffle)) => BASE_ACTION_COST + muffle.max(0) as u32 * BASE_ACTION_COST,
            _ => BASE_ACTION_COST,
        };
        let base = if diagonal { base * 1414 / 1000 } else { base };
        i64::from(base) << doors
    }
}

/// The value of a state the flood did not reach.
const UNREACHED: i32 = i32::MAX;

/// One sound's flood: for every cell it reaches, what the cheapest way
/// there costs, in hundredths of a step.
///
/// Eight-way, a diagonal only where both cells beside it carry sound, as
/// a mover's corner rule is, and bounded by a limit, the most any listener
/// could still hear it at, so a whisper floods a handful of cells. Under
/// [`Muffle::Halves`] a way is priced by
/// the doors it has passed as well as the steps it has taken, so the flood
/// runs over a cell and the doors passed on the way to it, as many doors as
/// can still leave a step within the limit; the cheapest of those is the
/// cell's cost.
///
/// Its buffers are kept from one build to the next, so a flood allocates
/// nothing once it has grown to the loudest sound in play.
#[derive(Debug, Clone)]
pub struct SoundFlood {
    region: GridRect,
    /// How many counts of doors passed are told apart, one under
    /// [`Muffle::Steps`].
    layers: usize,
    /// The cost of each cell with each count of doors passed, layer by
    /// layer, each layer the region in row-major order.
    costs: Vec<i32>,
    heap: BinaryHeap<Reverse<(i32, u32)>>,
}

impl Default for SoundFlood {
    fn default() -> Self {
        Self { region: GridRect::new(0, 0, 0, 0), layers: 1, costs: Vec::new(), heap: BinaryHeap::new() }
    }
}

impl SoundFlood {
    /// Floods from `from` to every cell a way costing at most `limit`
    /// hundredths of a step reaches, through the cells `cells` says carry
    /// sound, a closed door as `muffle` says. A sound made in a cell that
    /// stops it, or with a limit below nought, reaches nothing.
    ///
    /// `cells` is asked of any cell, so it answers `None` for one outside
    /// the map.
    pub fn build(&mut self, from: Point, limit: i32, muffle: Muffle, cells: impl Fn(Point) -> Option<SoundCell>) {
        let radius = limit.max(0) / BASE_ACTION_COST as i32;
        self.region = GridRect::new(from.x - radius, from.y - radius, 2 * radius + 1, 2 * radius + 1);
        self.layers = match muffle {
            Muffle::Steps(_) => 1,
            // A way that has passed `k` doors steps at 2^k, so past the
            // first `k` whose step alone is beyond the limit no way goes on.
            Muffle::Halves => (0..).find(|k| i64::from(BASE_ACTION_COST) << k > i64::from(limit)).unwrap_or(0) + 1,
        };
        let area = self.area();
        self.costs.clear();
        self.costs.resize(area * self.layers, UNREACHED);
        self.heap.clear();
        if limit < 0 || cells(from).is_none() {
            return;
        }
        let start = self.local(from).expect("the region is centred on where the sound is made");
        self.costs[start] = 0;
        self.heap.push(Reverse((0, start as u32)));
        while let Some(Reverse((cost, state))) = self.heap.pop() {
            let state = state as usize;
            if cost > self.costs[state] {
                continue;
            }
            let (doors, here) = (state / area, self.point(state % area));
            for dir in Direction::ALL {
                let to = here + dir.offset();
                let Some(n) = self.local(to) else { continue };
                let Some(cell) = cells(to) else { continue };
                if dir.is_diagonal() {
                    let (dx, dy) = dir.delta();
                    if cells(here.offset(dx, 0)).is_none() || cells(here.offset(0, dy)).is_none() {
                        continue;
                    }
                }
                let next = i64::from(cost) + muffle.step(cell, dir.is_diagonal(), doors);
                if next > i64::from(limit) {
                    continue;
                }
                let passed = match (cell, muffle) {
                    (SoundCell::ClosedDoor, Muffle::Halves) => (doors + 1).min(self.layers - 1),
                    _ => doors,
                };
                let to_state = passed * area + n;
                let next = next as i32;
                if next < self.costs[to_state] {
                    self.costs[to_state] = next;
                    self.heap.push(Reverse((next, to_state as u32)));
                }
            }
        }
    }

    /// What the cheapest way to `p` costs, in hundredths of a step, or
    /// `None` when no way within the limit reaches it.
    pub fn cost(&self, p: Point) -> Option<i32> {
        self.local(p).and_then(|i| self.cheapest(i))
    }

    /// How much a listener hearing at `pct` percent of a sound of
    /// `loudness` has left of it at `p`, in hundredths of a step, by the way
    /// to `p` that leaves the most: its reach less the way's cost, halved
    /// once for each closed door the way passed under [`Muffle::Halves`],
    /// rounding down. Under [`Muffle::Steps`] it is
    /// [`left_after`] the cheapest way's cost. `None` where no way reached.
    ///
    /// The flood keeps the cheapest way for each count of doors passed, and
    /// of the ways with one count the cheapest leaves the most, so the most
    /// of those is the most any way leaves.
    pub fn left_at(&self, p: Point, loudness: i32, pct: u32) -> Option<i32> {
        let local = self.local(p)?;
        let area = self.area();
        (0..self.layers)
            .filter_map(|doors| {
                let cost = self.costs[doors * area + local];
                (cost != UNREACHED).then(|| left_after(loudness, pct, cost) >> doors)
            })
            .max()
    }

    /// Every cell reached and what the cheapest way to it costs, in
    /// row-major order.
    pub fn reached(&self) -> impl Iterator<Item = (Point, i32)> + '_ {
        (0..self.area()).filter_map(|i| self.cheapest(i).map(|cost| (self.point(i), cost)))
    }

    fn cheapest(&self, local: usize) -> Option<i32> {
        let area = self.area();
        (0..self.layers).map(|k| self.costs[k * area + local]).min().filter(|c| *c != UNREACHED)
    }

    fn area(&self) -> usize {
        self.region.area().max(0) as usize
    }

    fn local(&self, p: Point) -> Option<usize> {
        self.region.contains(p).then(|| ((p.y - self.region.y) * self.region.width + (p.x - self.region.x)) as usize)
    }

    fn point(&self, local: usize) -> Point {
        let w = self.region.width as usize;
        Point::new(self.region.x + (local % w) as i32, self.region.y + (local / w) as i32)
    }
}

/// How much of a sound of `loudness` steps a listener hearing at `pct`
/// percent of it has left after it travelled `travelled` hundredths of a
/// step, in hundredths.
pub fn left_after(loudness: i32, pct: u32, travelled: i32) -> i32 {
    let reach = i64::from(loudness) * i64::from(BASE_ACTION_COST) * i64::from(pct) / 100;
    (reach - i64::from(travelled)).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// Whether `left` hundredths of loudness reach a listener of `threshold`,
/// `left` being what is left after any door halved it.
pub fn heard(left: i32, threshold: i32) -> bool {
    left >= threshold.saturating_mul(BASE_ACTION_COST as i32)
}

/// Of the sounds that reached one listener in a pass, as how much of each
/// was left and where it was made, the place it goes to look: the one with
/// the most left.
///
/// Equally loud arrivals go to the cell earliest in row-major order (the
/// order [`Point`] sorts in), so which place a listener follows never
/// depends on the order the sounds were written in.
pub fn loudest(arrivals: impl IntoIterator<Item = (i32, Point)>) -> Option<Point> {
    arrivals.into_iter().max_by_key(|&(left, at)| (left, Reverse(at))).map(|(_, at)| at)
}

/// Whether a sleeper that heard something this turn wakes to it, at
/// `wake_pct` percent a turn; `roll` is uniform in `0..100`.
///
/// Never at nought and always at a hundred or more, with no roll asked for
/// at either, so a game that wakes its sleepers at once draws nothing; any
/// other percent asks for one roll. A closure, so the caller's stream is
/// untouched where nothing is rolled.
pub fn wakes_to_sound(wake_pct: u32, roll: impl FnOnce() -> u32) -> bool {
    match wake_pct {
        0 => false,
        100.. => true,
        pct => roll() < pct,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use atglyph_core::{Grid2D, Point};
    use atglyph_grid::{CostSource, DijkstraMap, PathRules};

    const STEP: i32 = BASE_ACTION_COST as i32;

    /// A made-up map read from rows of text, `#` a wall, `+` a closed door
    /// and anything else open ground, with the origin at the first row's
    /// first character; outside it is wall.
    struct Plan(Vec<Vec<u8>>);

    impl Plan {
        fn new(rows: &[&str]) -> Plan {
            Plan(rows.iter().map(|r| r.as_bytes().to_vec()).collect())
        }

        fn cell(&self, p: Point) -> Option<SoundCell> {
            let row = self.0.get(usize::try_from(p.y).ok()?)?;
            match *row.get(usize::try_from(p.x).ok()?)? {
                b'#' => carries(true, false),
                b'+' => carries(true, true),
                _ => carries(false, false),
            }
        }

        fn flood(&self, from: Point, limit: i32, muffle: Muffle) -> SoundFlood {
            let mut flood = SoundFlood::default();
            flood.build(from, limit, muffle, |p| self.cell(p));
            flood
        }
    }

    #[test]
    fn a_wall_carries_nothing_a_closed_door_is_a_door_and_an_open_doorway_is_open_ground() {
        assert_eq!(carries(true, false), None, "a wall");
        assert_eq!(carries(true, true), Some(SoundCell::ClosedDoor));
        assert_eq!(carries(false, true), Some(SoundCell::Open), "an open doorway");
        assert_eq!(carries(false, false), Some(SoundCell::Open));
    }

    #[test]
    fn what_is_left_never_grows_with_distance() {
        for pct in [50, 100, 200] {
            for loudness in 0..20 {
                let mut last = i32::MAX;
                for travelled in (0..3000).step_by(47) {
                    let left = left_after(loudness, pct, travelled);
                    assert!(left <= last, "loudness {loudness} at {pct}%: {left} after {travelled}, {last} before");
                    last = left;
                }
            }
        }
    }

    #[test]
    fn at_a_hundred_percent_what_is_left_is_the_loudness_in_hundredths_less_the_way_it_came() {
        for loudness in 0..30 {
            for travelled in (0..4000).step_by(37) {
                assert_eq!(left_after(loudness, 100, travelled), loudness * STEP - travelled);
            }
        }
    }

    #[test]
    fn a_sound_of_loudness_n_reaches_a_threshold_of_zero_at_n_steps_and_not_one_more() {
        for n in 0..16 {
            assert!(heard(left_after(n, 100, n * STEP), 0), "loudness {n} at {n} steps");
            assert!(!heard(left_after(n, 100, (n + 1) * STEP), 0), "loudness {n} at {} steps", n + 1);
        }
    }

    #[test]
    fn a_listener_of_twice_the_reach_hears_a_sound_of_six_at_twelve_steps_and_not_thirteen() {
        assert!(heard(left_after(6, 200, 12 * STEP), 0));
        assert!(!heard(left_after(6, 200, 13 * STEP), 0));
    }

    #[test]
    fn a_listener_of_half_the_reach_hears_a_sound_of_six_at_three_steps_and_not_four() {
        assert!(heard(left_after(6, 50, 3 * STEP), 0));
        assert!(!heard(left_after(6, 50, 4 * STEP), 0));
    }

    #[test]
    fn a_threshold_takes_its_steps_off_the_reach() {
        let threshold = 3;
        assert!(heard(left_after(8, 100, 5 * STEP), threshold), "eight carries five steps to a threshold of three");
        assert!(!heard(left_after(8, 100, 5 * STEP + 1), threshold), "and not a hundredth further");
        assert!(heard(left_after(8, 200, 13 * STEP), threshold), "and twice as far, sixteen, less three");
        assert!(!heard(left_after(8, 200, 13 * STEP + 1), threshold));
    }

    /// Whether a listener of a hundred percent at `x` along the lane hears
    /// a sound of `loudness` made at its west end.
    fn heard_along(lane: &str, loudness: i32, muffle: Muffle, x: i32) -> bool {
        left_along(lane, loudness, muffle, x).is_some_and(|left| heard(left, 0))
    }

    #[test]
    fn behind_a_halving_door_two_steps_off_a_sound_of_twenty_carries_nine_steps_more_and_not_ten() {
        let lane = "..+..............";
        assert!(heard_along(lane, 20, Muffle::Halves, 2), "at the door, eighteen are left");
        assert!(heard_along(lane, 20, Muffle::Halves, 11), "halved to nine, which carry to 2 + 9");
        assert!(!heard_along(lane, 20, Muffle::Halves, 12), "and not a step further");
        assert!(heard_along("........................", 20, Muffle::Halves, 20), "with no door it carries all twenty");
    }

    #[test]
    fn a_second_halving_door_halves_what_the_first_left() {
        // Eighteen left at the first door, halved to nine; five left at the
        // second, four steps on, halved to two and a half.
        let lane = "..+...+..........";
        assert!(heard_along(lane, 20, Muffle::Halves, 8), "two steps past the second");
        assert!(!heard_along(lane, 20, Muffle::Halves, 9), "and not three");
    }

    /// What a listener of a hundred percent at `x` along the lane has left
    /// of a sound of `loudness` made at its west end.
    fn left_along(lane: &str, loudness: i32, muffle: Muffle, x: i32) -> Option<i32> {
        let flood = Plan::new(&[lane]).flood(Point::new(0, 0), loudness * STEP, muffle);
        flood.left_at(Point::new(x, 0), loudness, 100)
    }

    #[test]
    fn behind_a_halving_door_what_is_left_is_halved_so_a_threshold_of_two_hears_a_twenty_to_nine_steps_and_not_ten() {
        let lane = "..+..............";
        // Eighteen left at the door, two steps off, is nine past it, and
        // every step on takes one of them.
        assert_eq!(left_along(lane, 20, Muffle::Halves, 2), Some(9 * STEP), "in the door, eighteen halved");
        assert_eq!(left_along(lane, 20, Muffle::Halves, 3), Some(8 * STEP), "nine past it, less the step");
        assert_eq!(left_along(lane, 20, Muffle::Halves, 11), Some(0));
        let heard_at = |x| left_along(lane, 20, Muffle::Halves, x).is_some_and(|left| heard(left, 2));
        assert!(heard_at(9), "two steps of it are still left at nine");
        assert!(!heard_at(10), "and only one at ten");
    }

    #[test]
    fn under_a_muffle_of_steps_what_is_left_is_the_reach_less_the_cost() {
        let lane = "..+......................";
        for x in 0..18 {
            let flood = Plan::new(&[lane]).flood(Point::new(0, 0), 20 * STEP, Muffle::Steps(3));
            let cost = flood.cost(Point::new(x, 0)).unwrap();
            assert_eq!(flood.left_at(Point::new(x, 0), 20, 200), Some(left_after(20, 200, cost)), "at {x}");
        }
    }

    #[test]
    fn what_is_left_through_a_halving_door_is_the_most_any_way_leaves() {
        // Through the door is six steps of cost, its last two past the door
        // at two each, so 20 leaves (2000 - 600) / 2 = 700; round the wall is
        // eight steps at one, leaving 1200, which is more.
        let plan = Plan::new(&["..+..", ".###.", "....."]);
        let flood = plan.flood(Point::new(0, 0), 20 * STEP, Muffle::Halves);
        assert_eq!(flood.cost(Point::new(4, 0)), Some(6 * STEP), "the cheapest way is through the door");
        assert_eq!(flood.left_at(Point::new(4, 0), 20, 100), Some(12 * STEP), "but the way round leaves the most");
        assert_eq!(flood.left_at(Point::new(1, 1), 20, 100), None, "a wall is never reached");
    }

    #[test]
    fn a_muffling_door_takes_its_steps_off_the_way_through_it() {
        let lane = "..+......................";
        assert!(heard_along(lane, 20, Muffle::Steps(3), 17), "twenty less a muffle of three carries seventeen");
        assert!(!heard_along(lane, 20, Muffle::Steps(3), 18), "and not eighteen");
    }

    #[test]
    fn of_the_way_through_a_door_and_the_way_round_the_cheaper_decides() {
        // Through the door is six steps under the halving rule, seven with a
        // muffle of three and nine with one of five; round the wall is eight.
        let plan = Plan::new(&["..+..", ".###.", "....."]);
        let cost = |muffle| plan.flood(Point::new(0, 0), 20 * STEP, muffle).cost(Point::new(4, 0));
        assert_eq!(cost(Muffle::Halves), Some(6 * STEP));
        assert_eq!(cost(Muffle::Steps(3)), Some(7 * STEP));
        assert_eq!(cost(Muffle::Steps(5)), Some(8 * STEP));
    }

    #[test]
    fn a_flood_reaches_no_cell_past_its_limit_and_nothing_from_a_wall() {
        let plan = Plan::new(&["..........", ".....#....", ".........."]);
        let flood = plan.flood(Point::new(0, 1), 4 * STEP, Muffle::Halves);
        assert!(flood.reached().all(|(_, cost)| cost <= 4 * STEP));
        assert!(flood.reached().any(|(p, _)| p == Point::new(4, 1)));
        assert_eq!(flood.cost(Point::new(5, 1)), None, "a wall is never reached");
        assert_eq!(plan.flood(Point::new(5, 1), 4 * STEP, Muffle::Halves).reached().count(), 0, "nor anything from one");
        assert_eq!(plan.flood(Point::new(0, 1), -1, Muffle::Halves).reached().count(), 0, "nor anything below no reach at all");
    }

    /// The map the old flood ran over: a step for open ground, a step and
    /// the muffle for a closed door, a wall not at all.
    struct OldSound<'a>(&'a Plan, usize, usize, i32);

    impl Grid2D for OldSound<'_> {
        fn width(&self) -> i32 {
            self.1 as i32
        }

        fn height(&self) -> i32 {
            self.2 as i32
        }
    }

    impl CostSource for OldSound<'_> {
        fn cost_idx(&self, idx: usize) -> Option<u32> {
            self.0.cell(self.idx_point(idx)).map(|cell| match cell {
                SoundCell::Open => BASE_ACTION_COST,
                SoundCell::ClosedDoor => BASE_ACTION_COST + self.3.max(0) as u32 * BASE_ACTION_COST,
            })
        }
    }

    #[test]
    fn under_a_muffle_of_steps_the_flood_costs_exactly_what_the_dijkstra_flood_did() {
        let (w, h) = (31, 23);
        let rows: Vec<String> = (0..h)
            .map(|y: u32| {
                (0..w)
                    .map(|x: u32| match (x.wrapping_mul(73_856_093) ^ y.wrapping_mul(19_349_663)) % 10 {
                        0 | 1 => '#',
                        2 => '+',
                        _ => '.',
                    })
                    .collect()
            })
            .collect();
        let plan = Plan::new(&rows.iter().map(String::as_str).collect::<Vec<_>>());
        for muffle in [0, 1, 2, 5] {
            let old = OldSound(&plan, w as usize, h as usize, muffle);
            for from in [Point::new(15, 11), Point::new(3, 4), Point::new(28, 20), Point::new(0, 0)] {
                let limit = 12 * STEP;
                let mut dijkstra = DijkstraMap::covering(&old);
                dijkstra.build(&old, [from], PathRules::EIGHT_WAY);
                let flood = plan.flood(from, limit, Muffle::Steps(muffle));
                for y in -2..h as i32 + 2 {
                    for x in -2..w as i32 + 2 {
                        let p = Point::new(x, y);
                        let then = dijkstra.value(p).filter(|v| *v <= limit);
                        assert_eq!(flood.cost(p), then, "muffle {muffle}, from {from:?}, at {p:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn of_several_arrivals_the_one_with_the_most_left_wins_whatever_the_order() {
        let (near, far) = ((500, Point::new(0, 2)), (400, Point::new(6, 6)));
        assert_eq!(loudest([near, far]), Some(near.1));
        assert_eq!(loudest([far, near]), Some(near.1));
    }

    #[test]
    fn of_two_arrivals_equally_loud_the_earlier_cell_in_row_major_order_wins_whatever_the_order() {
        let (above, beside, below) = (Point::new(9, 1), Point::new(2, 1), Point::new(0, 3));
        assert_eq!(loudest([(300, below), (300, above), (300, beside)]), Some(beside));
        assert_eq!(loudest([(300, beside), (300, above), (300, below)]), Some(beside));
        assert_eq!(loudest([(300, above), (300, below)]), Some(above), "a lower row beats a lower column");
    }

    #[test]
    fn no_arrivals_leave_nothing_to_follow() {
        assert_eq!(loudest([]), None);
    }

    #[test]
    fn hearing_stats_read_from_ron_with_memory_and_reach_left_out() {
        let h: HearingStats = ron::from_str("(threshold: 2)").unwrap();
        assert_eq!(h, HearingStats { threshold: 2, memory: 6, reach_pct: 100 });
        let keen: HearingStats = ron::from_str("(threshold: 0, reach_pct: 200)").unwrap();
        assert_eq!(keen.reach_pct, 200);
        assert_eq!(HearingStats::default().reach_pct, 100);
    }

    #[test]
    fn a_sleeper_wakes_to_sound_under_its_percent_and_rolls_for_it_only_between_nought_and_a_hundred() {
        assert!(wakes_to_sound(25, || 24), "a roll under the percent wakes it");
        assert!(!wakes_to_sound(25, || 25), "the percent itself does not");
        assert!(wakes_to_sound(100, || unreachable!("a hundred rolls nothing")));
        assert!(wakes_to_sound(150, || unreachable!("nor does more")));
        assert!(!wakes_to_sound(0, || unreachable!("nor does nought")));
    }
}
