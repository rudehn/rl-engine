//! How far from its foes a mind wants to stand.
//!
//! A mind's tactics are given numbers, a distance a skirmisher keeps, the
//! one cell a brawler stands at, a share of health it runs at. Nothing
//! else about the mind says what distance it wants, so it is read from
//! those: a [`Wants`] is what a brain states, and [`Wanted`] is what that
//! comes to this turn, once its health is known.
//!
//! No tactic changes how it moves for this. The band is read from the
//! numbers the tactics already walk by, so walking and scoring cannot
//! disagree.

use atglyph_core::{Direction, Point, geometry};

use crate::ai::Wits;
use crate::ai::brain::Fields;
use crate::ai::snapshot::Snapshot;

/// A range of distances, in cells, as the crow flies: `near` to `far`
/// inclusive.
///
/// `near <= far`, and `far` may be `i32::MAX` for no farther than the mind
/// can get.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Band {
    /// The nearest it wants a foe to be.
    pub near: i32,
    /// The farthest it wants a foe to be.
    pub far: i32,
}

/// What distance from its foes a mind wants this turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Wanted {
    /// Its foes inside the band.
    Within(Band),
    /// As far from its foes as it can get: it is running.
    Away,
    /// No distance in particular.
    #[default]
    Anywhere,
}

/// What a brain states of the distance it wants, before this turn's health
/// is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Wants {
    /// The band its first tactic with one states.
    pub band: Option<Band>,
    /// The percentage of health at or under which it runs, from its first
    /// tactic that runs.
    pub flees_at: Option<i32>,
}

impl Wants {
    /// These wants, each field the first that is set: this one's, or else
    /// `later`'s.
    pub fn then(self, later: Wants) -> Wants {
        Wants { band: self.band.or(later.band), flees_at: self.flees_at.or(later.flees_at) }
    }

    /// What is wanted now, for a mind of `wits` at `hp_pct` percent of
    /// health, `None` when it has no health.
    ///
    /// `Away` when it has a flight, the wits to flee and health at or under
    /// it; else its band; else anywhere.
    pub fn now(&self, wits: Wits, hp_pct: Option<i32>) -> Wanted {
        let running = self.flees_at.zip(hp_pct).is_some_and(|(at, hp)| hp <= at);
        if running && wits.has(Wits::FLEES) { Wanted::Away } else { self.band.map_or(Wanted::Anywhere, Wanted::Within) }
    }
}

impl Band {
    /// How far `distance` lies outside the band: nought inside it.
    pub fn gap(&self, distance: i32) -> i32 {
        if distance < self.near {
            self.near - distance
        } else if distance > self.far {
            distance - self.far
        } else {
            0
        }
    }

    /// Whether `distance` lies inside the band.
    pub fn holds(&self, distance: i32) -> bool {
        self.gap(distance) == 0
    }
}

/// Where the foes `snapshot`'s mind measures its band against stand: every
/// one in sight, or the last known foe cell when none is, as
/// [`Keep`](crate::ai::tactics::Keep) measures.
pub(crate) fn foes<A: Copy>(snapshot: &Snapshot<A>) -> impl Iterator<Item = (Option<A>, Point)> + '_ {
    let seen = snapshot.enemies.iter().map(|e| (Some(e.id), e.pos));
    let trail = snapshot.enemies.is_empty().then_some(snapshot.last_known).flatten().map(|p| (None, p));
    seen.chain(trail)
}

/// How many cells nearer its wanted band `snapshot`'s mind would be were
/// `mover`, itself or a foe in sight, carried to `to`; a loss is below
/// nought. What [`Valuation::moved`](crate::ai::Valuation::moved) prices.
///
/// Distance is as the crow flies, Chebyshev, to the nearest foe in sight
/// once the move is made, or to the last known foe cell when none is in
/// sight. Within a band, the gain is how far that distance lay outside the
/// band before less how far it lies outside after, whoever moved; running
/// [`Away`](Wanted::Away), it is the distance gained; wanting nothing, or
/// with no foe and no trail, nought. A move of its own gains nothing when
/// some cell beside it that `can_step` allows already lies in the band, so
/// a blink never stands in for a step, nor onto a cell `can_step` refuses,
/// a hazard or ground it cannot stand on; a move that loses ground is still
/// that loss.
pub fn band_gain<A: Copy + PartialEq>(snapshot: &Snapshot<A>, mover: A, to: Point, can_step: &dyn Fn(Point) -> bool) -> i32 {
    let me = snapshot.me.pos;
    let myself = mover == snapshot.me.id;
    let nearest = |from: Point, moved: bool| foes(snapshot).map(|(id, at)| geometry::chebyshev(from, if moved && id == Some(mover) { to } else { at })).min();
    let Some(before) = nearest(me, false) else { return 0 };
    let after = if myself { nearest(to, false) } else { nearest(me, true) }.unwrap_or(before);
    match snapshot.wanted {
        Wanted::Within(band) => {
            let gain = band.gap(before) - band.gap(after);
            if myself && Direction::ALL.into_iter().map(|d| me + d.offset()).any(|p| can_step(p) && nearest(p, false).is_some_and(|d| band.holds(d))) {
                // Only a gain is held back: a move that loses ground is the
                // loss it is, whether or not a step would do better.
                return gain.min(0);
            }
            if myself && !can_step(to) { gain.min(0) } else { gain }
        }
        Wanted::Away if myself && !can_step(to) => (after - before).min(0),
        Wanted::Away => after - before,
        Wanted::Anywhere => 0,
    }
}

/// The cells at exactly `radius` from `centre`, as the crow flies.
fn ring(centre: Point, radius: i32) -> Vec<Point> {
    if radius <= 0 {
        return vec![centre];
    }
    let mut cells = Vec::with_capacity(8 * radius as usize);
    for d in -radius..=radius {
        cells.push(Point::new(centre.x + d, centre.y - radius));
        cells.push(Point::new(centre.x + d, centre.y + radius));
    }
    for d in 1 - radius..radius {
        cells.push(Point::new(centre.x - radius, centre.y + d));
        cells.push(Point::new(centre.x + radius, centre.y + d));
    }
    cells
}

/// The edge of `band` round `foe` a walk from `from` must cross to come
/// into it: its near ring from inside it, its far ring from beyond it, and
/// `None` from within it. A step changes the distance by one at most, so
/// any walk into the band first enters it on that ring.
fn band_edge(band: Band, foe: Point, from: Point) -> Option<Vec<Point>> {
    let distance = geometry::chebyshev(from, foe);
    if distance < band.near {
        Some(ring(foe, band.near))
    } else if distance > band.far {
        Some(ring(foe, band.far))
    } else {
        None
    }
}

/// Whether cells opened as far as `to` would let `snapshot`'s mind reach
/// its band when it cannot walk there now. What
/// [`Valuation::opened`](crate::ai::Valuation::opened) prices.
///
/// The mind can walk to its band when [`Fields::on_foot`] from it to the
/// band round the nearest foe, in sight or else last known, answers; the
/// opened line lets it when that walk is missing and `to`, the far end of
/// the line, is in the band or has such a walk. False for a mind already
/// in its band, one running or wanting nothing, one with no foe to
/// measure from, and one whose fields do not [`walk`](Fields::walks), for
/// which a missing walk says nothing. No walk over the opened cells is
/// searched for: the far end is asked as the ground stands.
///
/// Each answer is a flood toward the cells of the band's edge, which the
/// engine's fields keep in the cache every mind of a movement class
/// shares, so a tunnel weighed at each cell tried floods at most twice an
/// aim and a mind weighing the same edge again finds it flooded.
pub fn opens_way<A: Copy>(snapshot: &Snapshot<A>, fields: &mut dyn Fields, to: Point) -> bool {
    if !fields.walks() {
        return false;
    }
    let Wanted::Within(band) = snapshot.wanted else { return false };
    let Some((_, foe)) = foes(snapshot).next() else { return false };
    let Some(edge) = band_edge(band, foe, snapshot.me.pos) else { return false };
    if fields.on_foot(&edge, snapshot.me.pos).is_some() {
        return false;
    }
    match band_edge(band, foe, to) {
        None => true,
        Some(edge) => fields.on_foot(&edge, to).is_some(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::snapshot::ActorView;
    use crate::ai::valuation::{STATUS_WORTH, StandardValuation, Valuation};

    const ONE: Band = Band { near: 1, far: 1 };

    #[test]
    fn a_mind_wants_away_at_or_under_its_flight() {
        let wants = Wants { band: Some(ONE), flees_at: Some(30) };
        assert_eq!(wants.now(Wits::ANIMAL, Some(30)), Wanted::Away);
        assert_eq!(wants.now(Wits::ANIMAL, Some(31)), Wanted::Within(ONE));
        assert_eq!(wants.now(Wits::MINDLESS, Some(10)), Wanted::Within(ONE), "a mindless thing fights on");
        assert_eq!(wants.now(Wits::ANIMAL, None), Wanted::Within(ONE), "with no health there is nothing to run from");
    }

    #[test]
    fn a_mind_with_no_band_wants_anywhere() {
        assert_eq!(Wants::default().now(Wits::ANIMAL, Some(100)), Wanted::Anywhere);
        assert_eq!(Wants { band: None, flees_at: Some(30) }.now(Wits::ANIMAL, Some(50)), Wanted::Anywhere);
    }

    #[test]
    fn the_first_set_field_wins_when_wants_are_joined() {
        let (a, b) = (Band { near: 3, far: 6 }, ONE);
        let first = Wants { band: Some(a), flees_at: None };
        let later = Wants { band: Some(b), flees_at: Some(20) };
        assert_eq!(first.then(later), Wants { band: Some(a), flees_at: Some(20) });
    }

    /// A mind at the origin wanting `wanted`, with a foe, id 1, at `foe`.
    fn facing(foe: Option<Point>, wanted: Wanted) -> Snapshot<u32> {
        let mut s = Snapshot::alone(ActorView::at(0, Point::ZERO));
        s.enemies = foe.into_iter().map(|p| ActorView::at(1, p)).collect();
        s.wanted = wanted;
        s
    }

    fn anywhere(_: Point) -> bool {
        true
    }

    const KEEP: Band = Band { near: 3, far: 6 };

    #[test]
    fn a_melee_mind_gains_by_closing_on_its_foe() {
        let s = facing(Some(Point::new(6, 0)), Wanted::Within(ONE));
        assert_eq!(band_gain(&s, 0, Point::new(4, 0), &anywhere), 4, "five cells out of reach to one");
        assert_eq!(band_gain(&s, 0, Point::new(5, 0), &anywhere), 5, "into reach");
        assert_eq!(band_gain(&s, 0, Point::new(-2, 0), &anywhere), -2, "and backing off is a loss");
    }

    /// A blink never stands in for a step: a cell already in the band one
    /// step off makes any gain of its own worth nothing.
    #[test]
    fn a_step_already_in_reach_makes_a_move_worth_nothing() {
        let s = facing(Some(Point::new(2, 0)), Wanted::Within(ONE));
        let only_there = |p: Point| p == Point::new(1, 0);
        assert_eq!(band_gain(&s, 0, Point::new(1, 0), &only_there), 0);
        let far = facing(Some(Point::new(5, 0)), Wanted::Within(ONE));
        assert_eq!(band_gain(&far, 0, Point::new(4, 0), &|p| p == Point::new(4, 0)), 4, "with no step into reach, the move gains its cells");
        assert_eq!(band_gain(&s, 1, Point::new(1, 0), &only_there), 1, "a foe moved is not the mind stepping");
    }

    /// Only a gain is held back where a step would do: a move of its own
    /// that loses ground is still the loss it is, so a keeper in its band
    /// never blinks out of it.
    #[test]
    fn a_keeper_in_its_band_blinking_out_of_it_scores_negative() {
        let s = facing(Some(Point::new(4, 0)), Wanted::Within(KEEP));
        assert_eq!(band_gain(&s, 0, Point::new(-6, 0), &anywhere), -4, "ten off, four past its band");
        assert_eq!(band_gain(&s, 0, Point::new(-1, 0), &anywhere), 0, "five off, still in it");
    }

    /// A move of its own onto a cell it would not step on, a hazard or
    /// ground it cannot stand on, gains nothing, though it loses what it
    /// loses; a foe carried there is not the mind standing there.
    #[test]
    fn a_move_of_its_own_onto_a_cell_it_would_not_step_on_gains_nothing() {
        let not_there = |p: Point| p != Point::new(4, 0) && p != Point::new(-5, 0);
        let s = facing(Some(Point::new(6, 0)), Wanted::Within(ONE));
        assert_eq!(band_gain(&s, 0, Point::new(4, 0), &not_there), 0, "four cells nearer, onto a hazard");
        assert_eq!(band_gain(&s, 0, Point::new(-5, 0), &not_there), -5, "and a loss is still a loss");
        assert_eq!(band_gain(&s, 1, Point::new(4, 0), &not_there), 2, "a foe carried there");
        let away = facing(Some(Point::new(2, 0)), Wanted::Away);
        assert_eq!(band_gain(&away, 0, Point::new(-5, 0), &not_there), 0, "nor does a runner gain by it");
    }

    #[test]
    fn a_keeping_mind_gains_by_backing_into_its_band() {
        let s = facing(Some(Point::new(1, 0)), Wanted::Within(KEEP));
        assert_eq!(band_gain(&s, 0, Point::new(-4, 0), &anywhere), 2, "a gap of two to none");
        assert_eq!(band_gain(&s, 0, Point::new(-9, 0), &anywhere), -2, "past the band is a gap again");
    }

    #[test]
    fn a_fleeing_mind_gains_by_distance() {
        let s = facing(Some(Point::new(2, 0)), Wanted::Away);
        assert_eq!(band_gain(&s, 0, Point::new(-5, 0), &anywhere), 5);
        assert_eq!(band_gain(&s, 1, Point::new(6, 0), &anywhere), 4, "a foe carried off is distance gained too");
    }

    #[test]
    fn a_foe_shoved_out_of_a_keeping_minds_band_is_a_gain() {
        let s = facing(Some(Point::new(1, 0)), Wanted::Within(KEEP));
        assert_eq!(band_gain(&s, 1, Point::new(4, 0), &anywhere), 2);
        let melee = facing(Some(Point::new(1, 0)), Wanted::Within(ONE));
        assert_eq!(band_gain(&melee, 1, Point::new(3, 0), &anywhere), -2, "a brawler loses what it shoves away");
    }

    /// Distance is to the nearest foe after the move: a foe shoved away
    /// past another leaves the other as the nearest.
    #[test]
    fn the_band_is_measured_to_the_nearest_foe_after_the_move() {
        let mut s = facing(Some(Point::new(1, 0)), Wanted::Within(KEEP));
        s.enemies.push(ActorView::at(2, Point::new(0, 2)));
        assert_eq!(band_gain(&s, 1, Point::new(4, 0), &anywhere), 1, "the other foe, two off, is the gap now");
    }

    #[test]
    fn with_no_foe_and_no_trail_nothing_is_gained() {
        for wanted in [Wanted::Within(ONE), Wanted::Within(KEEP), Wanted::Away, Wanted::Anywhere] {
            assert_eq!(band_gain(&facing(None, wanted), 0, Point::new(4, 0), &anywhere), 0, "{wanted:?}");
        }
        let mut trail = facing(None, Wanted::Within(ONE));
        trail.last_known = Some(Point::new(6, 0));
        assert_eq!(band_gain(&trail, 0, Point::new(4, 0), &anywhere), 4, "a trail is measured as a foe would be");
        assert_eq!(band_gain(&facing(Some(Point::new(6, 0)), Wanted::Anywhere), 0, Point::new(4, 0), &anywhere), 0);
    }

    /// Walks only on its own side of a wall down column `x`.
    struct WallAt(i32);

    impl Fields for WallAt {
        fn descents_toward(&mut self, _: &[Point], _: Point) -> Vec<Point> {
            Vec::new()
        }

        fn descents_away(&mut self, _: &[Point], _: Point) -> Vec<Point> {
            Vec::new()
        }

        fn on_foot(&mut self, goals: &[Point], from: Point) -> Option<u32> {
            let side = |p: Point| p.x < self.0;
            goals.iter().any(|g| side(*g) == side(from)).then_some(100)
        }

        fn walks(&self) -> bool {
            true
        }
    }

    /// Cells opened are worth a status only when the mind could not walk
    /// to its band and the far end of the opened line can, or is in it.
    #[test]
    fn opened_cells_are_worth_a_status_only_when_they_open_the_way() {
        let s = facing(Some(Point::new(6, 0)), Wanted::Within(ONE));
        assert!(opens_way(&s, &mut WallAt(3), Point::new(4, 0)), "through the wall to a cell that walks to the foe");
        assert!(opens_way(&s, &mut WallAt(3), Point::new(5, 0)), "to a cell in the band");
        assert!(!opens_way(&s, &mut WallAt(3), Point::new(2, 0)), "short of the wall");
        assert!(!opens_way(&s, &mut WallAt(100), Point::new(4, 0)), "a way already there");
        assert!(!opens_way(&facing(Some(Point::new(1, 0)), Wanted::Within(ONE)), &mut WallAt(3), Point::new(1, 1)), "already in the band");
        assert!(!opens_way(&facing(Some(Point::new(6, 0)), Wanted::Away), &mut WallAt(3), Point::new(4, 0)), "no band to reach");
        assert!(!opens_way(&facing(None, Wanted::Within(ONE)), &mut WallAt(3), Point::new(4, 0)), "nobody to reach");
        assert!(!opens_way(&s, &mut crate::ai::NoFields, Point::new(5, 0)), "nor by fields that do not walk");
        assert_eq!(StandardValuation.opened(true), STATUS_WORTH);
        assert_eq!(StandardValuation.opened(false), 0);
    }
}
