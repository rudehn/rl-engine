//! The tactics every roguelike needs.

use std::collections::VecDeque;
use std::sync::Arc;

use atglyph_core::{Direction, Point, geometry};
use atglyph_grid::{TargetMode, clear_shot};
use rand::Rng;
use serde::{Deserialize, Serialize};

use crate::StatusId;
use crate::ability::{Aim, Targeting};
use crate::ai::band::{Band, Wanted, Wants, band_gain, foes, opens_way};
use crate::ai::brain::{Decision, Fields, Tactic, TacticCtx};
use crate::ai::snapshot::{ActorView, ItemView, Snapshot, UseView};
use crate::ai::valuation::{Expected, Impact, Party, Recipient, StandardValuation, UseKey, Valuation, Weighted, helps};
use crate::ai::wits::Wits;
use crate::faction::Relation;

/// How far past a mind and the cells it moves by a near field is flooded,
/// for a step it takes among those a few cells off: a herd member closing
/// on its herd's middle, or a bystander giving way. Room enough to go round
/// a tree, a boulder or a cottage, and a few hundred cells to flood rather
/// than every one loaded.
const NEAR: i32 = 8;

/// Attack an adjacent enemy, the nearest by position on a tie.
#[derive(Debug, Clone, Copy, Default)]
pub struct MeleeAdjacent;

impl<A: Copy> Tactic<A> for MeleeAdjacent {
    fn name(&self) -> &'static str {
        "melee_adjacent"
    }
    fn keeps_with(&self) -> Option<Station> {
        Some(Station::Enemies)
    }
    fn wants(&self) -> Wants {
        Wants { band: Some(Band { near: 1, far: 1 }), flees_at: None }
    }
    fn evaluate(&self, ctx: &mut TacticCtx<'_, A>) -> Option<Decision<A>> {
        ctx.snapshot.adjacent_enemies().next().map(|e| Decision::Attack(e.id))
    }
}

/// The ways to another map a mind can see from where it stands, as a
/// [`Sense`](crate::ai::Sense): stairs, a hatch, a cave mouth, each by its
/// cell.
///
/// The engine's `sense_ways` pushes it for a mind with
/// [`Wits::FLEES_THROUGH`] and nobody else, so a tactic that reads it never
/// has to ask whether the mind may take one; a game running minds without
/// `atglyph-bevy` pushes it itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ways(pub Vec<Point>);

/// Run when health falls below a share, down a field away from every
/// enemy in sight, or straight away from the nearest if there is none.
///
/// A mind that sees a way to another map, which is one with
/// [`Wits::FLEES_THROUGH`], runs for it when it would get there before any
/// enemy does, and goes through once it stands on it: out of the fight
/// for good rather than round the next corner.
///
/// Only for a mind with [`Wits::FLEES`]: a mindless thing fights on, and
/// one with no health has nothing to run from.
#[derive(Debug, Clone, Copy)]
pub struct FleeWhenHurt {
    /// Flee at or below this percentage of health.
    pub at_pct: i32,
    /// How far round itself, in cells, a mind looks for its way away: the
    /// field it runs down is flooded over that square alone, so a flight
    /// costs the same however much ground is loaded, and leads the same
    /// way wherever the loaded ground ends beyond it.
    pub within: i32,
}

impl FleeWhenHurt {
    /// How far round itself a mind looks for its way away unless told
    /// otherwise: about as far as a creature sees well, and far past where
    /// one step's choice is settled.
    pub const WITHIN: i32 = 20;

    /// Flee at or below `at_pct` percent of health, within [`WITHIN`](Self::WITHIN).
    pub const fn at(at_pct: i32) -> Self {
        Self { at_pct, within: Self::WITHIN }
    }
}

impl<A: Copy> Tactic<A> for FleeWhenHurt {
    fn name(&self) -> &'static str {
        "flee_when_hurt"
    }
    fn wants(&self) -> Wants {
        Wants { band: None, flees_at: Some(self.at_pct) }
    }
    fn evaluate(&self, ctx: &mut TacticCtx<'_, A>) -> Option<Decision<A>> {
        let hurt = ctx.snapshot.me.hp_pct().is_some_and(|p| p <= self.at_pct);
        if !ctx.snapshot.wits.has(Wits::FLEES) || !hurt || ctx.snapshot.enemies.is_empty() {
            return None;
        }
        let me = ctx.snapshot.me.pos;
        let foes: Vec<Point> = ctx.snapshot.enemies.iter().map(|e| e.pos).collect();
        if let Some(way) = way_out(ctx.snapshot, &foes) {
            if way == me {
                return Some(Decision::GoThrough);
            }
            if let Some(step) = ctx.step_toward(&[way]) {
                return Some(Decision::Step(step));
            }
        }
        if let Some(step) = ctx.step_away_within(&foes, self.within) {
            return Some(Decision::Step(step));
        }
        let enemy = ctx.snapshot.nearest_enemy()?.pos;
        let away = Direction::between(enemy, me)?;
        for d in [away, away.rotate_cw(), away.rotate_ccw()] {
            let step = me + d.offset();
            if steps_to(ctx, me, step) {
                return Some(Decision::Step(step));
            }
        }
        None
    }
}

/// The nearest way out the mind would reach before any of `foes` does,
/// the one it stands on first of all.
///
/// By steps on an open floor, which is the only distance a tactic has
/// without flooding from every enemy: a way an enemy is nearer to in a
/// straight line is one it will be standing on when the mind arrives.
fn way_out<A: Copy>(snapshot: &Snapshot<A>, foes: &[Point]) -> Option<Point> {
    let me = snapshot.me.pos;
    let ways = &snapshot.sense::<Ways>()?.0;
    ways.iter()
        .copied()
        .filter(|way| foes.iter().all(|foe| geometry::chebyshev(me, *way) < geometry::chebyshev(*foe, *way)))
        .min_by_key(|way| (geometry::chebyshev(me, *way), way.y, way.x))
}

/// Close on the enemies in sight, down a field toward all of them, which
/// leads to the nearest by the way round whatever is between; or straight
/// toward the nearest when there is no field.
#[derive(Debug, Clone, Copy, Default)]
pub struct Hunt;

impl<A: Copy> Tactic<A> for Hunt {
    fn name(&self) -> &'static str {
        "hunt"
    }
    fn keeps_with(&self) -> Option<Station> {
        Some(Station::Enemies)
    }
    fn evaluate(&self, ctx: &mut TacticCtx<'_, A>) -> Option<Decision<A>> {
        let target = ctx.snapshot.nearest_enemy()?.pos;
        let me = ctx.snapshot.me.pos;
        let foes: Vec<Point> = ctx.snapshot.enemies.iter().map(|e| e.pos).collect();
        if let Some(step) = ctx.step_toward(&foes) {
            return Some(Decision::Step(step));
        }
        let toward = Direction::between(me, target)?;
        for d in [toward, toward.rotate_cw(), toward.rotate_ccw()] {
            let step = me + d.offset();
            if steps_to(ctx, me, step) && geometry::chebyshev(step, target) < geometry::chebyshev(me, target) {
                return Some(Decision::Step(step));
            }
        }
        None
    }
}

/// Walk to where an enemy was last seen, and stop mattering on arrival.
///
/// Fires only when nothing is in sight, so it belongs below [`Hunt`] and
/// above [`Idle`]: hunt what you see, search what you lost, drift when you
/// have nothing. Walks down a field toward the remembered cell, which is
/// where the enemy was and not where it is, so the search does not cheat.
/// On the remembered tile it returns `None`, so the next tactic mills about
/// there until the memory runs out.
///
/// Only for a mind with `Wits::SEARCHES`: a mindless thing forgets what it
/// cannot perceive.
#[derive(Debug, Clone, Copy, Default)]
pub struct SearchLastKnown;

impl<A: Copy> Tactic<A> for SearchLastKnown {
    fn name(&self) -> &'static str {
        "search_last_known"
    }
    fn evaluate(&self, ctx: &mut TacticCtx<'_, A>) -> Option<Decision<A>> {
        if !ctx.snapshot.wits.has(Wits::SEARCHES) || !ctx.snapshot.enemies.is_empty() {
            return None;
        }
        let target = ctx.snapshot.last_known?;
        let me = ctx.snapshot.me.pos;
        if me == target {
            return None;
        }
        if let Some(step) = ctx.step_toward(&[target]) {
            return Some(Decision::Step(step));
        }
        let toward = Direction::between(me, target)?;
        for d in [toward, toward.rotate_cw(), toward.rotate_ccw()] {
            let step = me + d.offset();
            if steps_to(ctx, me, step) && geometry::chebyshev(step, target) < geometry::chebyshev(me, target) {
                return Some(Decision::Step(step));
            }
        }
        None
    }
}

/// Whose company a mind keeps station on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Station {
    /// Its allies: a companion, an escort, a pack that stays together.
    Allies,
    /// Its enemies: a spotter that calls out where you are, a skirmisher
    /// that stays out of reach, a hound that bays and never bites.
    Enemies,
    /// The one actor it follows, wherever the [`Led`] sense says it is: a
    /// band that keeps by its chief rather than by whichever of its fellows
    /// is nearest, a hireling that follows its employer. Its allies while
    /// that one is gone, so a band whose chief falls keeps together rather
    /// than freezing.
    ///
    /// Who it follows is not here. A kind's brain is shared, and the leader
    /// is one particular actor, so it is the actor's own to carry and the
    /// sense's to report; one brain then serves the kind led or not.
    Leader,
    /// The middle of a herd it belongs to, wherever the [`Herded`] sense
    /// says its living mates stand: a flock that grazes together, with no
    /// leader to follow.
    Herd,
    /// The others: actors neither allied nor hostile, nearest first, all of
    /// them in sight. What a wary animal keeps away from, and what a
    /// coward keeps its distance from without being at odds with it.
    Others,
}

/// Where the living mates of a herd member stand, as a
/// [`Sense`](crate::ai::Sense): what [`Station::Herd`] keeps station on.
///
/// The engine's `sense_herds` pushes it from an actor's `Herd` component:
/// every other living actor with the same id on the same map, seen or not.
/// With no mates left, or never pushed, a herd member has no station to
/// keep. A game running minds without `atglyph-bevy` pushes it itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Herded {
    /// Where each mate stands.
    pub mates: Vec<Point>,
}

/// Where the one an actor follows stands, as a [`Sense`](crate::ai::Sense):
/// what [`Station::Leader`] keeps station on.
///
/// The engine's `sense_leaders` pushes it from an actor's `Leader`
/// component, for a leader alive and on the same map, seen or not: a band
/// knows where its chief is without having it in sight, and a follower
/// that lost its leader at the first corner would follow nobody. A
/// leader dead, on another map or nowhere is not pushed at all, which is
/// what sends the follower back to its allies. A game running minds
/// without `atglyph-bevy` pushes it itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Led {
    /// Where the leader stands.
    pub at: Point,
    /// Whether the follower can see it, so backing off prefers a step that
    /// keeps it in sight only when it is.
    pub in_sight: bool,
}

/// Keep station on somebody: close the gap when it is wider than
/// `keep_within`, back off when it is narrower than `no_closer_than`, and
/// leave the band between to the next tactic.
///
/// One tactic for both sides of the same behaviour. It was two, `Follow`
/// toward the allies and `Shadow` toward the enemies, with the same
/// close-the-gap block written twice; the only thing that ever differed was
/// the roster it read, so that is the only thing it takes.
///
/// Where it goes in a brain depends on which station it keeps. Toward
/// allies: above [`Idle`] and usually below [`MeleeAdjacent`], so a
/// companion fights what reaches it and otherwise stays with you. Toward
/// enemies: above anything that closes in, such as [`Hunt`], which would
/// spend the turn undoing the distance this keeps, with a shot or a
/// [`Hover`] under it for the band it leaves alone.
///
/// With nobody in sight it keeps station on where an enemy was last seen,
/// for a mind with `Wits::SEARCHES`: backing round a corner loses sight of
/// the enemy, and without this a [`SearchLastKnown`] below it would walk
/// straight back to the spot it just backed away from. It closes only to
/// `keep_within` of the spot, so it looks round the corner rather than
/// stepping up to it. An ally is never lost this way, since a roster of
/// allies is what is in sight and nothing remembers an ally that left.
///
/// Kept on a [`Station::Leader`], the distances are to the leader alone,
/// wherever [`Led`] says it stands, and a nearer fellow is stepped round
/// like anyone else; with no `Led` it keeps station on its allies exactly
/// as [`Keep::allies`] would, until the leader is back.
///
/// A step never lengthens the gap while closing it, nor shortens it while
/// backing out: a field that leads round a pillar by way of the one it is
/// keeping station on is the way *to* it, not the way to keep a distance, so
/// a step the field offers that does either is passed over. Backing out of
/// sight is a last resort: a step away that keeps a clear line comes first,
/// which is what a spotter wants and what keeps a companion where you can
/// see it.
///
/// Cornered, with every step away taken or walled, it has nowhere to back
/// off to and returns `None`; the next tactic decides, and a [`Hover`]
/// beneath it stands its ground at whatever gap it has until the other
/// moves. That is the tactic's limit: getting past somebody who stands in
/// the only way out is a fight, and keeping station does not start one.
///
/// The gap is measured by its [`Gap`]: on foot for a station on allies or
/// a leader, as the crow flies for one on enemies, and either for any
/// station by [`measured`](Self::measured).
///
/// A mind given ground of its own, by the [`Moving`] sense, backs off only
/// across that ground while it stands on it, as its idle steps keep to it,
/// so an animal kept to a yard and backing off a passer-by stays in it.
///
/// A keep that is [`watching`](Self::watching) waits in the band it would
/// otherwise leave alone, while the nearest of its station is in sight and
/// it stands on its ground:
/// a wary animal that has backed off far enough stands and watches rather
/// than letting an idle tactic below it wander back in. Opt-in, because
/// most keeps leave that band to the tactic below on purpose: an archer
/// standing off shoots from it.
#[derive(Debug, Clone, Copy)]
pub struct Keep {
    /// Whose company it keeps.
    pub on: Station,
    /// How far it lets the nearest of them get before it closes.
    pub keep_within: i32,
    /// How near it lets the nearest of them come before it backs off.
    pub no_closer_than: i32,
    /// How the gap is measured.
    pub gap: Gap,
    /// Whether it waits in its band, watching, while the one it keeps
    /// station on is in sight, rather than leaving the turn to the next
    /// tactic.
    pub watch: bool,
    /// Whether it backs off only by a step that widens the gap, passing
    /// the turn on where one could only hold it; see
    /// [`gaining`](Self::gaining).
    pub gains_only: bool,
}

/// How [`Keep`] measures the gap it keeps.
///
/// On foot for company kept, because a follower's gap is the time it would
/// take to catch up: measured as the crow flies, a follower three cells off
/// across a wall with a gap in it stood still while the walk to its leader
/// was five, and one three off on a diagonal set off only at four and,
/// walking at its leader's own pace, never made up the steps it lost, so
/// the leader reached a stair with it five behind. As the crow flies for a
/// station on enemies, because a spotter's or a skirmisher's distance is
/// reach, which a shot or a sighting covers in a straight line whatever
/// the walk, and a station kept on foot would back a skirmisher out of
/// range round a corner it could still shoot past.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Gap {
    /// Cells as the crow flies, the larger of the two offsets.
    #[default]
    Crow,
    /// Steps on foot, by [`Fields::on_foot`], a diagonal stride counting
    /// for its cost and a partial step for a whole one, but one beside the
    /// mark one step off however it stands, so a follower kept within one
    /// rests diagonally beside it; as the crow flies
    /// where no field answers, so a station with no way to it is still
    /// kept as near as the ground allows.
    OnFoot,
}

impl Keep {
    /// Station on the allies, measured on foot: what a companion is.
    pub fn allies(keep_within: i32, no_closer_than: i32) -> Self {
        Self { on: Station::Allies, keep_within, no_closer_than, gap: Gap::OnFoot, watch: false, gains_only: false }
    }

    /// Station on the enemies, measured as the crow flies: what a spotter
    /// or a skirmisher is.
    pub fn enemies(keep_within: i32, no_closer_than: i32) -> Self {
        Self { on: Station::Enemies, keep_within, no_closer_than, gap: Gap::Crow, watch: false, gains_only: false }
    }

    /// Station on one leader, and on the allies while it is gone, measured
    /// on foot: what a band's follower is.
    pub fn leader(keep_within: i32, no_closer_than: i32) -> Self {
        Self { on: Station::Leader, keep_within, no_closer_than, gap: Gap::OnFoot, watch: false, gains_only: false }
    }

    /// Station on the middle of its [`Herded`] mates, as the crow flies,
    /// since the middle is a cell and not somebody the walk can be
    /// measured to: what a herd's member is.
    pub fn herd(keep_within: i32, no_closer_than: i32) -> Self {
        Self { on: Station::Herd, keep_within, no_closer_than, gap: Gap::Crow, watch: false, gains_only: false }
    }

    /// Keep away from `on` and nothing else: back off inside `distance`,
    /// hold outside it, and never close in, as the crow flies. What a wary
    /// animal is, and an archer that stands off but does not chase.
    pub fn away(on: Station, distance: i32) -> Self {
        Self { on, keep_within: i32::MAX, no_closer_than: distance, gap: Gap::Crow, watch: false, gains_only: false }
    }

    /// The same station with its gap measured by `gap`.
    pub fn measured(mut self, gap: Gap) -> Self {
        self.gap = gap;
        self
    }

    /// The same station, waiting in its band while it can see the one it
    /// keeps station on: what a wary animal does once it has backed off far
    /// enough, standing where it is and watching.
    pub fn watching(mut self) -> Self {
        self.watch = true;
        self
    }

    /// The same station, backing off only where that gains ground: a step
    /// that would hold the gap and no more, along a wall at its back, is
    /// left to whatever comes after it.
    ///
    /// For a keep with something better than sliding beneath it, a blow or a
    /// shot, and a whole keep beneath that, as
    /// [`Standard::keep_after_abilities`](crate::ai::Standard::keep_after_abilities)
    /// has it. Ground gained is gained on all of them: the gap is to
    /// whichever is nearest once the step is made, where the whole keep
    /// measures to the one nearest now, so a mind between two foes does not
    /// pace from one to the other.
    ///
    /// It looks at every step the move resolver would take, a diagonal past a
    /// body included, where the whole keep declines that one. [`UseAbility`]
    /// holds back a way out of a corner by the same rule, so a mind too near
    /// a foe it sees either has a step from this or is free to use its way
    /// out. That is said of backing off alone. Closing in and the band
    /// between are the whole keep's, so a mind too far may have a use that
    /// [leaves walking](UseAbility::leaving_walking) held back where this
    /// finds no step, and so may one too near a foe it only remembers,
    /// without the [`Wits::SEARCHES`] to keep from where it was.
    pub fn gaining(mut self) -> Self {
        self.gains_only = true;
        self
    }

    /// The gap from `p` to the station: to `nearest` as the crow flies, or
    /// to the nearest of `marks` on foot.
    fn gap_from<A: Copy>(&self, ctx: &mut TacticCtx<'_, A>, marks: &[Point], nearest: Point, p: Point) -> i32 {
        let crow = geometry::chebyshev(p, nearest);
        match self.gap {
            Gap::Crow => crow,
            Gap::OnFoot => {
                // Beside the mark is one step off however it is stood, a
                // diagonal stride as much as a straight one; further off,
                // a partial step counts whole, so a follower sets off as
                // soon as the walk is longer than its distance rather than
                // a step after.
                if crow <= 1 {
                    return crow;
                }
                let steps = |cost: u32| i32::try_from(cost.div_ceil(atglyph_core::turn::BASE_ACTION_COST)).unwrap_or(i32::MAX);
                ctx.fields.on_foot(marks, p).map_or(crow, steps)
            }
        }
    }

    /// The field's way toward or away from `marks`. Near, for a herd and
    /// for the others: a herd's middle is a cell no other mind walks
    /// toward, and the others are passers-by nobody hunts, so a field over
    /// all that is loaded would be flooded for one mind's one step, as
    /// [`GiveWay`] found; anyone else's marks are somebody others close on
    /// too, whose field is shared.
    fn descents<A: Copy>(&self, ctx: &mut TacticCtx<'_, A>, marks: &[Point], me: Point, away: bool) -> Vec<Point> {
        match (self.on, away) {
            (Station::Herd | Station::Others, false) => ctx.fields.descents_toward_near(marks, me, NEAR),
            (Station::Herd | Station::Others, true) => ctx.fields.descents_away_near(marks, me, NEAR),
            (_, false) => ctx.fields.descents_toward(marks, me),
            (_, true) => ctx.fields.descents_away(marks, me),
        }
    }

    /// Who it is keeping station on: the nearest of them, every one of them
    /// for the field to flood from, and whether the nearest is somebody it
    /// can see rather than somewhere it remembers.
    fn kept_on<A: Copy>(&self, ctx: &TacticCtx<'_, A>) -> Option<(Point, Vec<Point>, bool)> {
        let allies = || {
            let nearest = ctx.snapshot.allies.first()?;
            Some((nearest.pos, ctx.snapshot.allies.iter().map(|a| a.pos).collect(), true))
        };
        match self.on {
            Station::Allies => allies(),
            Station::Leader => match ctx.snapshot.sense::<Led>() {
                Some(led) => Some((led.at, vec![led.at], led.in_sight)),
                None => allies(),
            },
            Station::Herd => {
                let mates = &ctx.snapshot.sense::<Herded>()?.mates;
                let count = i32::try_from(mates.len()).ok().filter(|n| *n > 0)?;
                // Their mean, rounded to the nearest cell.
                let mean = |axis: fn(&Point) -> i32| (mates.iter().map(axis).sum::<i32>() * 2 + count).div_euclid(2 * count);
                let middle = Point::new(mean(|p| p.x), mean(|p| p.y));
                Some((middle, vec![middle], false))
            }
            Station::Others => {
                let nearest = ctx.snapshot.others.first()?;
                Some((nearest.pos, ctx.snapshot.others.iter().map(|o| o.pos).collect(), true))
            }
            Station::Enemies => match ctx.snapshot.nearest_enemy() {
                Some(enemy) => Some((enemy.pos, ctx.snapshot.enemies.iter().map(|e| e.pos).collect(), true)),
                None if ctx.snapshot.wits.has(Wits::SEARCHES) => {
                    let spot = ctx.snapshot.last_known?;
                    Some((spot, vec![spot], false))
                }
                None => None,
            },
        }
    }
}

impl<A: Copy> Tactic<A> for Keep {
    /// The names this behaviour has always had, because a log that says
    /// `shadow` says more about what happened than one that says `keep`,
    /// and `keep_away` for a keep that never closes in, whoever it keeps
    /// away from.
    fn name(&self) -> &'static str {
        if self.keep_within == i32::MAX {
            return "keep_away";
        }
        match self.on {
            Station::Allies | Station::Leader => "follow",
            Station::Enemies => "shadow",
            Station::Herd => "herd",
            Station::Others => "keep",
        }
    }
    fn keeps_with(&self) -> Option<Station> {
        Some(self.on)
    }
    fn wants(&self) -> Wants {
        match self.on {
            Station::Enemies => Wants { band: Some(Band { near: self.no_closer_than, far: self.keep_within }), flees_at: None },
            _ => Wants::default(),
        }
    }

    fn evaluate(&self, ctx: &mut TacticCtx<'_, A>) -> Option<Decision<A>> {
        let me = ctx.snapshot.me.pos;
        let (nearest, marks, in_sight) = self.kept_on(ctx)?;
        let gap = self.gap_from(ctx, &marks, nearest, me);
        if gap > self.keep_within {
            // Closing: the field's way first, and as the crow flies never a
            // step that widens the gap to the one being closed on. On foot
            // every step down the field is taken unmeasured: it is the way
            // out of a cup and round, and a wary mind's way round a trap,
            // which the field prices and the walk does not, may lengthen
            // the walk for a step or two.
            let on_foot = self.gap == Gap::OnFoot;
            let descents = self.descents(ctx, &marks, me, false);
            for step in descents {
                if (ctx.can_step)(step) && (on_foot || self.gap_from(ctx, &marks, nearest, step) <= gap) {
                    return Some(Decision::Step(step));
                }
            }
            let toward = Direction::between(me, nearest)?;
            for d in [toward, toward.rotate_cw(), toward.rotate_ccw()] {
                let step = me + d.offset();
                if steps_to(ctx, me, step) && self.gap_from(ctx, &marks, nearest, step) < gap {
                    return Some(Decision::Step(step));
                }
            }
            return None;
        }
        let on_ground = ctx.snapshot.sense::<Moving>().and_then(|m| m.ground).is_none_or(|g| g.here);
        if gap >= self.no_closer_than {
            // In the band: watched from where it stands while in sight and
            // on its ground, or left to the next tactic, which walks one
            // off its ground back onto it.
            return (self.watch && in_sight && on_ground).then_some(Decision::Wait);
        }
        // Backing off. Steps that widen the gap before steps that only hold
        // it, the field's way first within each, then every direction
        // straightest first; and within each, one that keeps a clear line to
        // the other before one that does not. Standing on the mark, which
        // only a herd's middle can be, every way is straight away from it.
        let field = self.descents(ctx, &marks, me, true);
        let turns = match Direction::between(nearest, me) {
            Some(straight) => {
                let (cw, ccw) = (straight.rotate_cw(), straight.rotate_ccw());
                vec![straight, cw, ccw, cw.rotate_cw(), ccw.rotate_ccw(), cw.rotate_cw().rotate_cw(), ccw.rotate_ccw().rotate_ccw()]
            }
            None => Direction::ALL.to_vec(),
        };
        let direct = turns.iter().map(|d| me + d.offset());
        let open: Vec<Point> = if self.gains_only {
            field.into_iter().chain(direct).filter(|p| may_step(ctx, *p, true)).collect()
        } else {
            let direct = direct.filter(|p| steps_to(ctx, me, *p));
            field.into_iter().chain(direct).filter(|p| (ctx.can_step)(*p) && keeps_to_ground(ctx.snapshot, *p)).collect()
        };
        // A gaining keep measures to whichever of them is nearest once it has
        // stepped, so it never leaves one for another; the whole keep to the
        // one it backs off from.
        let from: &[Point] = if self.gains_only { &marks } else { std::slice::from_ref(&nearest) };
        let mut gap_at = |p: Point| from.iter().map(|mark| self.gap_from(ctx, &marks, *mark, p)).min().unwrap_or(gap);
        let gap = gap_at(me);
        let gaps: Vec<i32> = open.iter().map(|p| gap_at(*p)).collect();
        let widening = open.iter().zip(&gaps).filter(|(_, g)| **g > gap).map(|(p, _)| *p);
        let holding = open.iter().zip(&gaps).filter(|(_, g)| !self.gains_only && **g == gap).map(|(p, _)| *p);
        let clear = |p: Point| in_sight && clear_shot(p, nearest, geometry::chebyshev(p, nearest), ctx.bounds, |c| c != p && c != me && (ctx.blocks_shot)(c));
        for tier in [widening.collect::<Vec<_>>(), holding.collect::<Vec<_>>()] {
            if let Some(step) = tier.iter().copied().find(|p| clear(*p)).or(tier.first().copied()) {
                return Some(Decision::Step(step));
            }
        }
        None
    }
}

/// Whether `p` may be a corner a diagonal cuts past: a cell the actor can
/// step on, and one the move resolver lets a diagonal past. Both, because
/// each refuses what the other allows: `can_step` a cell an ally stands
/// in, the corner rule a closed door a mind that opens doors may step into.
fn corner_ok(can_step: &dyn Fn(Point) -> bool, fields: &dyn Fields, p: Point) -> bool {
    can_step(p) && fields.lets_diagonal_past(p)
}

/// Whether stepping from `from` to the cell `to` beside it cuts a corner
/// the move resolver refuses, or one the actor cannot step on.
fn squeezes(can_step: &dyn Fn(Point) -> bool, fields: &dyn Fields, from: Point, to: Point) -> bool {
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    dx != 0 && dy != 0 && !(corner_ok(can_step, fields, from.offset(dx, 0)) && corner_ok(can_step, fields, from.offset(0, dy)))
}

/// Whether a step from `from` to the cell `to` beside it is one the move
/// resolver will actually take: somewhere the actor may stand, reached by a
/// way it may go.
///
/// Every tactic that picks a neighbour itself asks this rather than
/// `can_step` alone. Asking `can_step` alone is how a mind came to spend
/// turn after turn deciding on a diagonal the resolver refused: nothing
/// told it the step had not happened, so it decided the same way again on
/// its next turn, and a droid could shuffle at a doorway for as long as its
/// target stayed where it was.
///
/// The corner is the resolver's own rule, [`Fields::lets_diagonal_past`],
/// and `can_step` besides, which makes it stricter than the resolver by a
/// hair, and deliberately so: `can_step` also refuses a cell that is
/// occupied or on fire, so a mind declines a diagonal whose crook holds an
/// ally where the resolver would have let it through. Declining a legal
/// step costs one turn; deciding on an illegal one costs every turn until
/// the world moves. `can_step` alone was once the whole of it, and was not
/// stricter at a closed door, which a mind that opens doors may step into
/// and no diagonal goes past.
fn steps_to<A: Copy>(ctx: &TacticCtx<'_, A>, from: Point, to: Point) -> bool {
    (ctx.can_step)(to) && !squeezes(ctx.can_step, &*ctx.fields, from, to)
}

/// Whether a mind backing off may step to the cell `to` beside it, by its
/// ground when the game gave it one, in its [`Moving`] sense: standing on
/// it, it backs off only across it, as its idle steps keep to it, and off it
/// it is free to step anywhere, back onto it included.
fn keeps_to_ground<A: Copy>(snapshot: &Snapshot<A>, to: Point) -> bool {
    let ground = snapshot.sense::<Moving>().and_then(|m| m.ground);
    ground.is_none_or(|g| !g.here || g.at(to - snapshot.me.pos))
}

/// Whether the mind may step to the cell `to` beside it by the move
/// resolver's own rule, a cell it may step on and past corners
/// [`Fields::lets_diagonal_past`], and across the ground it keeps to when it
/// is `backing_off`, since [`Keep`] closes over any.
///
/// Looser than [`steps_to`], which declines a diagonal past a body: a mind
/// with one ally straight behind it would otherwise be cornered beside a
/// step it may take. One rule for [`step_gains`], which says whether there
/// is ground to gain, and for the keep that is [`gaining`](Keep::gaining),
/// which gains it, so the two agree of a mind too near a foe it sees.
/// Closing in, that keep picks its step as the whole one does, and may pass
/// where [`step_gains`] finds one.
fn may_step<A: Copy>(ctx: &TacticCtx<'_, A>, to: Point, backing_off: bool) -> bool {
    let me = ctx.snapshot.me.pos;
    let (dx, dy) = (to.x - me.x, to.y - me.y);
    let corners_let = dx == 0 || dy == 0 || (ctx.fields.lets_diagonal_past(me.offset(dx, 0)) && ctx.fields.lets_diagonal_past(me.offset(0, dy)));
    (ctx.can_step)(to) && corners_let && (!backing_off || keeps_to_ground(ctx.snapshot, to))
}

/// The tactic it wraps, except a step that would leave the mind more than
/// `reach` from the one it follows: then it leaves the turn to the tactics
/// after it.
///
/// What keeps a follower's hunt, or its fetching, at its leader's side.
/// [`Keep::leader`] above it only closes a gap already open, so without
/// this a hunt would step out past the leash, be called back, and step out
/// again for as long as the foe stood there; with it, a foe beyond the
/// leash is left alone. With no [`Led`] sense, its leader gone from the
/// map or never had, it lets every step through, since there is nobody to
/// keep within reach of. How far is the game's: the engine has no leash
/// of its own.
#[derive(Debug, Clone, Copy)]
pub struct Leashed<T> {
    /// The tactic held in.
    pub inner: T,
    /// The furthest from the leader, as the crow flies, a step may take
    /// the mind.
    pub reach: i32,
}

impl<A: Copy, T: Tactic<A>> Tactic<A> for Leashed<T> {
    fn name(&self) -> &'static str {
        self.inner.name()
    }

    fn evaluate(&self, ctx: &mut TacticCtx<'_, A>) -> Option<Decision<A>> {
        let decision = self.inner.evaluate(ctx)?;
        if let (Decision::Step(to), Some(led)) = (&decision, ctx.snapshot.sense::<Led>())
            && geometry::chebyshev(*to, led.at) > self.reach
        {
            return None;
        }
        Some(decision)
    }

    fn keeps_with(&self) -> Option<Station> {
        self.inner.keeps_with()
    }

    fn wants(&self) -> Wants {
        self.inner.wants()
    }
}

/// The tactic it wraps, held to the mind's ground: a step it would take
/// from the ground off it becomes a wait, and anything else goes through.
///
/// What keeps a watchman's hunt, or its search, inside what it watches.
/// [`Idle`] and [`WalkRounds`] already keep to a mind's ground, but a hunt
/// above them chases a foe wherever it runs, and they only walk the mind
/// back after. Leaving the turn to them instead, as [`Leashed`] does, would
/// have a mind facing a foe past the edge step back toward its post, step
/// out again next turn, and pace for as long as the foe stood there; so it
/// holds the line, and goes back once it has lost the foe. A blow or a
/// shot over the line is no step and goes through. It judges a step of one
/// cell, since [`OnGround`] knows only the eight beside the mind, and holds
/// a longer one as a step off it.
///
/// The ground is the one [`OnRounds`] carries, or [`Moving`]'s for a mind on
/// no rounds, both read from the mind's `Ground`. With neither, or a sense
/// with no ground, every step goes through. A mind already off its ground,
/// shoved or fled there, is let back onto it, and a step that keeps it off
/// is left to the tactics after, which walk it home, rather than kept
/// waiting out there.
#[derive(Debug, Clone, Copy)]
pub struct Grounded<T>(pub T);

impl<A: Copy, T: Tactic<A>> Tactic<A> for Grounded<T> {
    fn name(&self) -> &'static str {
        self.0.name()
    }

    fn evaluate(&self, ctx: &mut TacticCtx<'_, A>) -> Option<Decision<A>> {
        let decision = self.0.evaluate(ctx)?;
        let ground = ctx.snapshot.sense::<OnRounds>().map(|r| r.ground).or_else(|| ctx.snapshot.sense::<Moving>().map(|m| m.ground)).flatten();
        let (Decision::Step(to), Some(ground)) = (&decision, ground) else { return Some(decision) };
        match (ground.here, ground.at(*to - ctx.snapshot.me.pos)) {
            (_, true) => Some(decision),
            (true, false) => Some(Decision::Wait),
            (false, false) => None,
        }
    }

    fn keeps_with(&self) -> Option<Station> {
        self.0.keeps_with()
    }

    fn wants(&self) -> Wants {
        self.0.wants()
    }
}

/// The tactic it wraps, only while the one the mind follows is out of its
/// sight; and nothing for a mind that follows nobody.
///
/// What keeps a follower from losing its leader round a corner: a
/// [`Keep::leader`] that rests a few cells off is wrapped close, a step,
/// and set after it, so in the open the follower keeps its distance and
/// round a corner, where the leader's next move is one it cannot see
/// coming, it closes up.
#[derive(Debug, Clone, Copy)]
pub struct OutOfSight<T>(pub T);

impl<A: Copy, T: Tactic<A>> Tactic<A> for OutOfSight<T> {
    fn name(&self) -> &'static str {
        self.0.name()
    }

    fn evaluate(&self, ctx: &mut TacticCtx<'_, A>) -> Option<Decision<A>> {
        if ctx.snapshot.sense::<Led>()?.in_sight {
            return None;
        }
        self.0.evaluate(ctx)
    }

    fn keeps_with(&self) -> Option<Station> {
        self.0.keeps_with()
    }

    fn wants(&self) -> Wants {
        self.0.wants()
    }
}

/// Hold still while there is something to keep an eye on: an enemy in
/// sight, or where one was last seen for a mind with `Wits::SEARCHES`.
///
/// What a spotter does in the band [`Keep`] leaves to the next tactic:
/// below it and above anything that closes in or drifts, so the turns at
/// the distance it keeps are spent watching, not hunting the gap shut or
/// wandering out of it. With nothing to watch it passes, and whatever is
/// below it, a search or a wander, has the turn.
#[derive(Debug, Clone, Copy, Default)]
pub struct Hover;

impl<A: Copy> Tactic<A> for Hover {
    fn name(&self) -> &'static str {
        "hover"
    }
    fn keeps_with(&self) -> Option<Station> {
        Some(Station::Enemies)
    }
    fn evaluate(&self, ctx: &mut TacticCtx<'_, A>) -> Option<Decision<A>> {
        let remembers = ctx.snapshot.wits.has(Wits::SEARCHES) && ctx.snapshot.last_known.is_some();
        (!ctx.snapshot.enemies.is_empty() || remembers).then_some(Decision::Wait)
    }
}

/// The ground a mind's chart does not hold yet and could walk onto: every
/// unseen cell that can be stood on beside a seen one that can, as a
/// [`Sense`](crate::ai::Sense).
///
/// The engine never pushes it: a game that keeps a record of what a mind
/// has seen pushes it from that record, in the perceive phase, for the
/// minds it wants to explore. Empty, or never pushed, when there is
/// nothing left to find.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Uncharted(pub Vec<Point>);

/// Explore: with nothing better to do, walk to the nearest ground the
/// mind's chart does not hold.
///
/// Low in a brain, beneath fighting and fleeing and above its idle tactic,
/// so a mind fights what it meets on the way and goes back to looking when
/// the fight is done. Nearest by the way there, not by the crow: the goals
/// are one field, so a door two steps off beats a gap in a wall it would
/// have to walk round a room to reach. Leaves the turn to the next tactic
/// for a mind with no [`Uncharted`] sense, and for one whose chart is
/// whole or whose every unseen cell is cut off, so one brain serves a kind
/// whether or not this one explores, and an explorer with nothing left to
/// find goes on to whatever its brain does next.
#[derive(Debug, Clone, Copy, Default)]
pub struct Explore;

impl<A: Copy> Tactic<A> for Explore {
    fn name(&self) -> &'static str {
        "explore"
    }
    fn evaluate(&self, ctx: &mut TacticCtx<'_, A>) -> Option<Decision<A>> {
        let unseen = &ctx.snapshot.sense::<Uncharted>()?.0;
        if unseen.is_empty() {
            return None;
        }
        ctx.step_toward(unseen).map(Decision::Step)
    }
}

/// How a mind moves when it has nothing better to do, as a
/// [`Moving`] sense carries it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Movement {
    /// Drifts anywhere: a beast with no home.
    Wander,
    /// Stands on one cell: a guard at its post.
    Hold(Point),
    /// Drifts, but never further than `reach` cells from `at`, as the
    /// crow flies: a creature that keeps to its den.
    Roam {
        /// The middle of the area it keeps to.
        at: Point,
        /// How far from `at` it may go.
        reach: i32,
    },
}

impl Movement {
    /// Whether `p` is somewhere this movement lets a mind be.
    pub fn holds(&self, p: Point) -> bool {
        match *self {
            Movement::Wander => true,
            Movement::Hold(at) => p == at,
            Movement::Roam { at, reach } => geometry::chebyshev(p, at) <= reach,
        }
    }

    /// Whether a mind moving this way steps about of its own accord: every
    /// movement but holding.
    pub fn drifts(&self) -> bool {
        !matches!(self, Movement::Hold(_))
    }

    /// The name the trace gives [`Idle`] while it moves a mind this way.
    pub fn name(&self) -> &'static str {
        match self {
            Movement::Wander => "wander",
            Movement::Hold(_) => "hold",
            Movement::Roam { .. } => "roam",
        }
    }
}

/// Which of a mind's own cell and the eight beside it are its ground, the
/// only places [`Idle`] lets it stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OnGround {
    /// Whether the cell it stands on is.
    pub here: bool,
    /// Whether each neighbour is, indexed by [`Direction::index`].
    pub beside: [bool; 8],
}

impl OnGround {
    /// Whether the cell `offset` from the mind is its ground. `Point::ZERO`
    /// is its own cell, and anything beyond the nine is not.
    pub fn at(&self, offset: Point) -> bool {
        if offset == Point::ZERO {
            return self.here;
        }
        Direction::ALL.into_iter().find(|d| d.offset() == offset).is_some_and(|d| self.beside[d.index()])
    }
}

/// How a mind moves when it idles, and the ground it keeps to, as a
/// [`Sense`](crate::ai::Sense).
///
/// The engine's `sense_moves` pushes it from an actor's `Moves` component,
/// with the ground read from its `Ground` through the game's `GroundRule`;
/// an actor with no `Moves` is not pushed one. A game running minds without
/// `atglyph-bevy` pushes it itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Moving {
    /// How it moves.
    pub movement: Movement,
    /// Where it may stand, round the cell it is on; `None` keeps it to no
    /// ground in particular.
    pub ground: Option<OnGround>,
}

/// Idle: with nothing better to do, move by the mind's [`Moving`] sense.
///
/// Last in a brain, so a mind fights, flees and searches as it otherwise
/// would and only then goes back to what it does when left alone, and a
/// guard that loses the player searches where it last saw them before it
/// goes home. A mind that holds walks back to its cell and waits there,
/// beside it when something else is standing on it, since the cell will be
/// free again. One that roams, out of its area, walks back toward the
/// middle of it. Within it, and for a wanderer anywhere, it drifts: some
/// chance per turn of a random step, otherwise a wait. A drift never goes
/// straight back where it came from while any other cell is open, so a
/// wanderer wanders rather than dithers between two cells, and never to a
/// cell its movement does not hold or its ground does not allow.
///
/// A mind off its ground steps back onto it, toward its cell if it has
/// one and onto whichever neighbour is ground if it has not. Leaves the
/// turn to the next tactic for a mind with no [`Moving`] sense, so one
/// brain serves a kind whether or not this one has been told how to move.
#[derive(Debug, Clone, Copy)]
pub struct Idle {
    /// Chance per turn of a drift moving, in percent. A mind that holds
    /// never reads it.
    pub chance_pct: u32,
}

impl<A: Copy> Tactic<A> for Idle {
    fn name(&self) -> &'static str {
        "idle"
    }
    fn named(&self, snapshot: &Snapshot<A>) -> &'static str {
        snapshot.sense::<Moving>().map_or("idle", |moving| moving.movement.name())
    }
    fn evaluate(&self, ctx: &mut TacticCtx<'_, A>) -> Option<Decision<A>> {
        let Moving { movement, ground } = *ctx.snapshot.sense::<Moving>()?;
        let me = ctx.snapshot.me.pos;
        let on_ground = |p: Point| ground.is_none_or(|g| g.at(p - me));
        if !movement.holds(me) || !on_ground(me) {
            let cell = match movement {
                Movement::Wander => None,
                Movement::Hold(at) | Movement::Roam { at, .. } => Some(at),
            };
            let Some(cell) = cell else {
                let start = ctx.rng.random_range(0..8);
                let onto = (0..8).map(|i| me + Direction::from_index((start + i) % 8).offset()).find(|step| steps_to(ctx, me, *step) && on_ground(*step));
                return Some(onto.map_or(Decision::Wait, Decision::Step));
            };
            // Beside a taken cell every other downhill cell is only a
            // sidestep: a field offers each lower neighbour, and from a
            // diagonal the two orthogonal ones are lower and still beside it.
            if matches!(movement, Movement::Hold(_)) && geometry::chebyshev(me, cell) <= 1 && !(ctx.can_step)(cell) {
                return Some(Decision::Wait);
            }
            return Some(ctx.step_toward(&[cell]).map_or(Decision::Wait, Decision::Step));
        }
        if !movement.drifts() {
            return Some(Decision::Wait);
        }
        if ctx.rng.random_range(0..100) >= self.chance_pct {
            return Some(Decision::Wait);
        }
        let back = ctx.snapshot.came_from;
        let start = ctx.rng.random_range(0..8);
        let mut only_back = None;
        for i in 0..8 {
            let step: Point = me + Direction::from_index((start + i) % 8).offset();
            if !steps_to(ctx, me, step) || !movement.holds(step) || !on_ground(step) {
                continue;
            }
            if Some(step) == back {
                only_back = Some(step);
                continue;
            }
            return Some(Decision::Step(step));
        }
        Some(only_back.map_or(Decision::Wait, Decision::Step))
    }
}

/// The point of its rounds a mind is walking to, and the ground it keeps
/// to, as a [`Sense`](crate::ai::Sense).
///
/// The engine's `sense_rounds` pushes it from an actor's `Rounds`
/// component, having moved the round on past a point the mind stands on,
/// with the ground read from its `Ground` through the game's `GroundRule`
/// as [`Moving`]'s is; an actor on no rounds is not pushed one. A game
/// running minds without `atglyph-bevy` pushes it itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OnRounds {
    /// The point it is walking to.
    pub to: Point,
    /// Where it may stand, round the cell it is on; `None` keeps it to no
    /// ground in particular.
    pub ground: Option<OnGround>,
}

/// Walk rounds: with nothing better to do, step toward the point of the
/// mind's rounds its [`OnRounds`] sense names, and wait on it.
///
/// Low in a brain, below hunting and searching, so a watchman fights what
/// it meets and goes back to its round once the fight is done, to the
/// point it was walking to rather than the start. The waiting is a post's:
/// a round of one point is a post the mind stands on, and beside it while
/// something else stands there, since the cell will be free again. A round
/// of more never waits on a point, since the sense has already moved it on
/// to the next by the time the mind stands there.
///
/// Its steps keep to its ground: down the field toward the point, the best
/// step that is ground, and a wait when none is rather than a step off it
/// or a turn left to a tactic that might take one. A mind a hunt took off
/// its ground walks back toward the point by whatever way leads there.
/// Leaves the turn to the next tactic for a mind with no [`OnRounds`]
/// sense, so one brain serves a kind whether or not this one walks rounds.
#[derive(Debug, Clone, Copy, Default)]
pub struct WalkRounds;

impl<A: Copy> Tactic<A> for WalkRounds {
    fn name(&self) -> &'static str {
        "walk_rounds"
    }
    fn evaluate(&self, ctx: &mut TacticCtx<'_, A>) -> Option<Decision<A>> {
        let OnRounds { to, ground } = *ctx.snapshot.sense::<OnRounds>()?;
        let me = ctx.snapshot.me.pos;
        if me == to || (geometry::chebyshev(me, to) <= 1 && !(ctx.can_step)(to)) {
            return Some(Decision::Wait);
        }
        let keeps = |step: Point| ground.is_none_or(|g| !g.here || g.at(step - me));
        let step = ctx.fields.descents_toward(&[to], me).into_iter().find(|step| steps_to(ctx, me, *step) && keeps(*step));
        Some(step.map_or(Decision::Wait, Decision::Step))
    }
}

/// Step out of the way of anyone who is neither friend nor foe standing
/// too close: a civilian in a crowd, a guard treading round a shopkeeper.
///
/// The first tactic over [`Snapshot::others`], and what a game with no
/// combat wants of a bystander: it fires when one of the others is within
/// `space`, steps down a field away from all of them, and otherwise lets
/// the next tactic have the turn.
#[derive(Debug, Clone, Copy)]
pub struct GiveWay {
    /// How close another may come before this one moves off.
    pub space: i32,
}

impl Default for GiveWay {
    /// Moves off anyone adjacent.
    fn default() -> Self {
        Self { space: 1 }
    }
}

impl<A: Copy> Tactic<A> for GiveWay {
    fn name(&self) -> &'static str {
        "give_way"
    }
    fn evaluate(&self, ctx: &mut TacticCtx<'_, A>) -> Option<Decision<A>> {
        let me = ctx.snapshot.me.pos;
        // Those far enough off to lie past the field make no difference
        // to a step, and would only widen it.
        let crowd: Vec<Point> = ctx.snapshot.others.iter().map(|o| o.pos).filter(|p| geometry::chebyshev(me, *p) <= self.space + NEAR).collect();
        if !crowd.iter().any(|p| geometry::chebyshev(me, *p) <= self.space) {
            return None;
        }
        if let Some(step) = ctx.fields.descents_away_near(&crowd, me, NEAR).into_iter().find(|p| (ctx.can_step)(*p)) {
            return Some(Decision::Step(step));
        }
        let nearest = ctx.snapshot.others.first()?.pos;
        let away = Direction::between(nearest, me)?;
        for d in [away, away.rotate_cw(), away.rotate_ccw()] {
            let step = me + d.offset();
            if steps_to(ctx, me, step) {
                return Some(Decision::Step(step));
            }
        }
        None
    }
}

/// Use the best ability in reach, when one covers something worth
/// covering.
///
/// Where the ability's effects foresee what they would do, in the
/// snapshot's [`predicted`](Snapshot::predicted), an aim is scored by what
/// it would do: each effect's chance times what its outcome is worth by
/// the mind's [`Valuation`], to everyone the footprint strikes and to the
/// user for each of them. A bolt that would mend the foe it is aimed at
/// is never loosed, and one aimed at anyone goes to whoever it does most
/// good on, foe or friend.
///
/// Where they cannot tell, the engine cannot know what an ability does,
/// so this scores what its footprint would land on: the things its [`Aim`]
/// wants, less the things it does not. A monster will not drop a burst on
/// its own allies to catch one enemy, and never learns what the burst is.
///
/// It sits wherever a game puts it in the priority list. Above
/// [`MeleeAdjacent`] a caster leads with its ability and falls back to
/// teeth; below it, teeth first and the ability when nothing is in reach.
/// Nor is an ability pointed where its flight would stop short, which the
/// resolver refuses and would leave the caster with a turn spent on
/// nothing.
///
/// One use is taken before any is scored. A mind nearer its nearest foe
/// than its band allows, with no step that gains ground, makes a use aimed
/// at the ground that is certain to carry it into its band, pointed at
/// whichever cell in reach lands it best. A rule and not a price, so
/// neither the [`Valuation`] nor the mind's
/// [`CastWeights`](crate::ai::CastWeights) are asked: a cell gained is
/// worth one point of health, and any price is beaten by a big enough use,
/// so a cornered caster weighing its blink against a bolt would stand and
/// be hit. Its chance of reaching for an ability at all still comes first.
#[derive(Debug, Clone)]
pub struct UseAbility {
    /// Percentage chance of reaching for an ability on a turn one is
    /// available. Below a hundred so a caster does not fire every single
    /// turn, which reads as a machine rather than a monster.
    pub chance_pct: u32,
    /// What a foreseen outcome is worth to this mind; `None` is
    /// [`StandardValuation`].
    pub values: Option<Arc<dyn Valuation>>,
    /// Whether what the mind carries is weighed beside what it knows; see
    /// [`with_carried`](UseAbility::with_carried).
    pub carried: bool,
    /// Whether the abilities the mind knows are weighed at all; off for
    /// one that weighs only what it carries, see
    /// [`carried_only`](UseAbility::carried_only).
    pub abilities: bool,
    /// Whether carrying itself is worth nothing while a step would gain the
    /// same way; see [`leaving_walking`](UseAbility::leaving_walking).
    pub leaves_walking: bool,
}

impl Default for UseAbility {
    fn default() -> Self {
        Self::new(100)
    }
}

impl UseAbility {
    /// Reaching for an ability at `chance_pct` on a turn one is ready,
    /// weighing what it foresees by [`StandardValuation`].
    pub fn new(chance_pct: u32) -> Self {
        Self { chance_pct, values: None, carried: false, abilities: true, leaves_walking: false }
    }

    /// Weighing what it foresees by `values` instead.
    pub fn valuing(mut self, values: Arc<dyn Valuation>) -> Self {
        self.values = Some(values);
        self
    }

    /// Weighing what the mind carries beside what it knows.
    ///
    /// Each thing it carries whose use it may make, for a mind with
    /// [`Wits::USES`], is a candidate beside each ability, aimed by its
    /// own [`Targeting`], scored through the
    /// same foreseen outcomes and the same [`Valuation`].
    /// A use with no targeting is chosen as [`Decision::UseItem`].
    /// A use with any targeting, a self-aimed one included, is chosen as [`Decision::UseItemAt`], at its own cell for a self-aimed one.
    /// The chance covers the whole pool. Without it a mind plays as
    /// it always did and leaves what it carries to [`UseCarried`], which
    /// still leaves a use aimed at anyone or at the ground alone.
    pub fn with_carried(mut self) -> Self {
        self.carried = true;
        self
    }

    /// Weighing what the mind carries and leaving what it knows alone:
    /// for a mind whose abilities a game gave no chance to cast, so that
    /// weighing what it carries never starts it casting them.
    pub fn carried_only(mut self) -> Self {
        self.carried = true;
        self.abilities = false;
        self
    }

    /// Leaving to a [`Keep`] beneath it the ground a mind could walk: a move
    /// of its own is worth nothing while some step would gain the same way,
    /// farther from the nearest foe for one nearer than its band, nearer for
    /// one beyond it.
    ///
    /// For a mind that weighs its uses before it steps. A move is priced by
    /// the band it reaches, and a step is not weighed against it, so without
    /// this a caster spends its blink on a foe it could back away from or
    /// walk up to, and has none when it is cornered. Not for a mind with no
    /// keep, whose blink in to reach a foe nothing beneath would stand in
    /// for. Whatever else the same use does keeps its worth, as does moving
    /// somebody else, and an escape is a rule ahead of any price.
    pub fn leaving_walking(mut self) -> Self {
        self.leaves_walking = true;
        self
    }
}

/// What a use wanting `aim` is worth landing on `cells`, by who stands
/// on them; above nothing is worth making.
///
/// Two points for something worth hitting, three off for something hit
/// by mistake, so one ally caught in a ground burst outweighs one enemy
/// in it. Who is hit is [`Aim::hits`], the rule the resolver lands the
/// use with, and what is worth it is [`Aim::worth_aiming_at`].
fn footprint_worth<A: Copy>(aim: Aim, cells: &[Point], snapshot: &Snapshot<A>) -> i32 {
    if aim == Aim::SelfOnly {
        // Nothing to weigh: a self ability is worth using when there
        // is anything to use it against at all.
        return if snapshot.enemies.is_empty() { 0 } else { 1 };
    }
    // Who the footprint hits and whether each was worth hitting, by the
    // rule the resolver lands it with: the user stands in its own blast,
    // and a foe-aimed shape passes an ally by rather than harming it.
    // Healing an ally that was not hurt wastes nothing, so only the
    // other aims count what they catch by mistake.
    let (mut worth, mut harm) = (0, 0);
    for (actor, relation, is_user) in everyone(snapshot) {
        if !cells.contains(&actor.pos) || !aim.hits(Some(relation), is_user) {
            continue;
        }
        if aim.worth_aiming_at(Some(relation), is_user, actor.is_hurt(), None) {
            worth += 1;
        } else if !matches!(aim, Aim::Ally | Aim::AllyOrSelf) {
            harm += 1;
        }
    }
    worth * 2 - harm * 3
}

/// The user, then what it sees, each with how it stands to the user.
fn everyone<A: Copy>(snapshot: &Snapshot<A>) -> impl Iterator<Item = (&ActorView<A>, Relation, bool)> {
    std::iter::once((&snapshot.me, Relation::Allied, true))
        .chain(snapshot.enemies.iter().map(|e| (e, Relation::Hostile, false)))
        .chain(snapshot.allies.iter().map(|a| (a, Relation::Allied, false)))
}

/// [`everyone`], and then the bystanders: whoever a foreseen use could be
/// pointed at or land on, in the order the aims are tried.
fn everyone_seen<A: Copy>(snapshot: &Snapshot<A>) -> impl Iterator<Item = (&ActorView<A>, Relation, bool)> {
    everyone(snapshot).chain(snapshot.others.iter().map(|o| (o, Relation::Neutral, false)))
}

/// What one point of a footprint's worth counts for beside a foreseen
/// outcome, in the hundredths of health a [`Valuation`] scores in: two and
/// a half points of health, so an ability nobody can foresee competes with
/// one that is foreseen, and among abilities none of which is foreseen the
/// choice is the footprint's alone, as it always was.
const FOOTPRINT_POINT: i32 = 250;

/// How the user stands to an actor, as a valuation is told it.
fn party(relation: Relation, is_user: bool) -> Party {
    match (is_user, relation) {
        (true, _) => Party::Myself,
        (false, Relation::Hostile) => Party::Foe,
        (false, Relation::Allied) => Party::Ally,
        (false, Relation::Neutral) => Party::Neutral,
    }
}

/// What `change` landing on `on`, `to` the user, is worth by `values`, or
/// `None` when it cannot be foreseen: a move or cells opened scored
/// against the mind's band, by [`band_gain`] and [`opens_way`], and any
/// other change by [`Valuation::worth`].
fn change_worth<A: Copy + PartialEq>(change: Impact, on: A, to: Party, who: &Recipient<'_>, ctx: &mut TacticCtx<'_, A>, values: &dyn Valuation) -> Option<i32> {
    let snapshot = ctx.snapshot;
    Some(match change {
        Impact::Moves { to: Some(cell) } => values.moved(band_gain(snapshot, on, cell, ctx.can_step), to),
        // Only a foe sent off is worth anything: its threat goes with it.
        Impact::Moves { to: None } if to == Party::Foe => values.sent_away(who, snapshot.wanted),
        Impact::Moves { to: None } => 0,
        Impact::Opens { to: far, .. } => values.opened(opens_way(snapshot, ctx.fields, far)),
        change => values.worth(change, to, who)?,
    })
}

/// What the use `key` landing on everyone under `cells` is worth by `values`,
/// or `None` when any of them, or what it would do to the user, cannot be
/// foreseen.
fn foreseen_worth<A: Copy + PartialEq>(key: UseKey<A>, aim: Aim, cells: &[Point], ctx: &mut TacticCtx<'_, A>, values: &dyn Valuation) -> Option<i32> {
    let snapshot = ctx.snapshot;
    let me = snapshot.me.recipient();
    let mut total: i64 = 0;
    for (actor, relation, is_user) in everyone_seen(snapshot) {
        if !cells.contains(&actor.pos) || !aim.hits(Some(relation), is_user) {
            continue;
        }
        let predicted = snapshot.predicted.iter().find(|p| p.key == key && p.on == actor.id)?;
        let (to, who) = (party(relation, is_user), actor.recipient());
        for expected in &predicted.effects {
            let target = change_worth(expected.outcome.on_target, actor.id, to, &who, ctx, values)?;
            let user = change_worth(expected.outcome.on_user, snapshot.me.id, Party::Myself, &me, ctx, values)?;
            total += i64::from(expected.chance) * (i64::from(target) + i64::from(user)) / 100;
        }
    }
    Some(total.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32)
}

/// The best cell to point a use pointed as `targeting` at, and what it is
/// worth there; `None` when nowhere is worth it.
///
/// Only the cells [`Aim::worth_aiming_at`] picks are tried, the user's own
/// first and then the nearest, and a tie goes to the first tried, so two
/// runs agree. A cell [`TacticCtx::lands`] says the resolver would refuse
/// is never picked, even when the burst where the flight stopped would be
/// worth something.
fn best_aim<A: Copy>(targeting: Targeting, ctx: &TacticCtx<'_, A>) -> Option<(i32, Point)> {
    let aim = targeting.aim;
    let worth_pointing_at = everyone(ctx.snapshot).filter(|(actor, relation, is_user)| aim.worth_aiming_at(Some(*relation), *is_user, actor.is_hurt(), None));
    let mut best: Option<(i32, Point)> = None;
    for at in worth_pointing_at.map(|(actor, _, _)| actor.pos) {
        let Some(shape) = ctx.lands(targeting, at) else { continue };
        let score = footprint_worth(aim, &shape.cells, ctx.snapshot);
        if score > 0 && best.is_none_or(|(b, _)| score > b) {
            best = Some((score, at));
        }
    }
    best
}

/// Whether the use `key` is foreseen to do `on` good, by [`helps`]: what an aim
/// at allies is worth pointing at an ally by, beside whether it is hurt.
fn helped<A: Copy + PartialEq>(snapshot: &Snapshot<A>, key: UseKey<A>, on: A) -> Option<bool> {
    snapshot.predicted.iter().find(|p| p.key == key && p.on == on).and_then(|p| helps(&p.effects))
}

/// How far a use in the shape `mode` reaches from its user, in cells.
fn reach(mode: TargetMode) -> i32 {
    match mode {
        TargetMode::Own => 0,
        TargetMode::Adjacent => 1,
        TargetMode::Bolt { range } | TargetMode::Ball { range, .. } | TargetMode::Beam { range } | TargetMode::Ray { range } => range,
        TargetMode::Cone { length } => length,
    }
}

/// The cells a use aimed at the ground in the shape `mode` is tried at,
/// after the cells its actors stand on: for each foe in sight, nearest
/// first, or the last known foe cell when none is, the cell toward it and
/// then the cell straight away from it, each at the use's reach.
///
/// The two directions a band can want, and at most two cells a foe, never
/// every cell in reach. Each line is walked from the user, no farther than
/// the use reaches, and ends at the edge of the map, at a wall, which is
/// aimed at, since a use pointed at a wall gets there and comes to rest
/// before it, or short of whoever stands in the way, since one pointed
/// past a body stops on it and is refused: so a blink toward a foe stops at
/// its side, and a tunnel toward one behind a wall is pointed at the wall.
/// Nor does it end on a cell anyone it sees stands on, an ally a shot
/// flies past included, so a blink lands short of a friend rather than on
/// it. For a use that wants its cell seen, `sight`, the line ends at the
/// last cell the mind sees, since the resolver refuses one pointed past
/// it, and a refused use costs the turn it would be chosen again on. A
/// line that leaves the user nowhere is no cell.
fn ground_aims<A: Copy>(mode: TargetMode, sight: bool, ctx: &TacticCtx<'_, A>) -> Vec<Point> {
    let snapshot = ctx.snapshot;
    let me = snapshot.me.pos;
    let range = reach(mode);
    let mut foes: Vec<Point> = snapshot.enemies.iter().map(|e| e.pos).collect();
    // Stable, so foes as near as each other keep the snapshot's order.
    foes.sort_by_key(|p| geometry::chebyshev(me, *p));
    if foes.is_empty() {
        foes.extend(snapshot.last_known);
    }
    let stood = |p: Point| everyone_seen(snapshot).any(|(actor, _, _)| actor.pos == p);
    let walk = |far: Point| {
        let mut last = None;
        for p in geometry::line(me, far).skip(1).take(range.max(0) as usize) {
            if !ctx.bounds.contains(p) || (sight && !(ctx.sees)(p)) {
                break;
            }
            if (ctx.blocks_burst)(p) {
                return Some(p);
            }
            if (ctx.blocks_shot)(p) {
                break;
            }
            if !stood(p) {
                last = Some(p);
            }
        }
        last
    };
    let mut aims = Vec::new();
    for foe in foes {
        let d = geometry::chebyshev(me, foe);
        if d == 0 || range <= 0 {
            continue;
        }
        let away = Point::new(me.x + (me.x - foe.x) * range / d, me.y + (me.y - foe.y) * range / d);
        aims.extend([foe, away].into_iter().filter_map(walk));
    }
    aims
}

/// How far `from` is from the nearest foe, every one in sight or else the
/// last known cell, as [`band_gain`] measures it; `None` with neither.
fn foe_distance<A: Copy>(snapshot: &Snapshot<A>, from: Point) -> Option<i32> {
    foes(snapshot).map(|(_, at)| geometry::chebyshev(from, at)).min()
}

/// Whether some step would change the distance to the nearest foe the way
/// the mind's band asks: farther for one too near, nearer for one too far.
///
/// A step by [`may_step`], measured to whichever foe is nearest once it is
/// made, the rule a [`gaining`](Keep::gaining) keep backs off by too. Any
/// gain counts, not only one that reaches the band: a mind on open floor
/// with a deep near edge is walking out of reach already.
/// False within the band, and for a mind that is running or wants no
/// distance.
fn step_gains<A: Copy>(ctx: &TacticCtx<'_, A>) -> bool {
    let snapshot = ctx.snapshot;
    let me = snapshot.me.pos;
    let Wanted::Within(band) = snapshot.wanted else { return false };
    let Some(here) = foe_distance(snapshot, me).filter(|d| !band.holds(*d)) else { return false };
    let near = here < band.near;
    let gains = |p: Point| foe_distance(snapshot, p).is_some_and(|d| if near { d > here } else { d < here });
    Direction::ALL.into_iter().map(|d| me + d.offset()).any(|p| gains(p) && may_step(ctx, p, near))
}

/// A [`Valuation`] with the user's own moves worth nothing above nought, and
/// everything else what it was: what a mind
/// [leaving walking](UseAbility::leaving_walking) to its keep weighs by while
/// a step would gain. A move that loses ground is still that loss.
///
/// Laid over the mind's weights rather than under them, so no weight and no
/// valuation of a game's own prizes the move back.
#[derive(Debug)]
struct LeavesWalking<'a>(&'a dyn Valuation);

impl Valuation for LeavesWalking<'_> {
    fn damage(&self, hundredths: i32, to: Party, who: &Recipient<'_>) -> i32 {
        self.0.damage(hundredths, to, who)
    }
    fn heal(&self, hundredths: i32, to: Party, who: &Recipient<'_>) -> i32 {
        self.0.heal(hundredths, to, who)
    }
    fn status(&self, id: StatusId, boon: bool, to: Party, who: &Recipient<'_>) -> i32 {
        self.0.status(id, boon, to, who)
    }
    fn cleanse(&self, id: StatusId, boon: bool, to: Party, who: &Recipient<'_>) -> i32 {
        self.0.cleanse(id, boon, to, who)
    }
    fn moved(&self, nearer: i32, to: Party) -> i32 {
        let worth = self.0.moved(nearer, to);
        if to == Party::Myself { worth.min(0) } else { worth }
    }
    fn sent_away(&self, who: &Recipient<'_>, wanted: Wanted) -> i32 {
        self.0.sent_away(who, wanted)
    }
    fn opened(&self, reaches: bool) -> i32 {
        self.0.opened(reaches)
    }
    fn worth(&self, change: Impact, to: Party, who: &Recipient<'_>) -> Option<i32> {
        self.0.worth(change, to, who)
    }
}

/// The band a pressed mind wants, `None` for one that is not: nearer its
/// nearest foe than its band allows, with no step that gains ground.
fn pressed<A: Copy>(ctx: &TacticCtx<'_, A>) -> Option<Band> {
    let Wanted::Within(band) = ctx.snapshot.wanted else { return None };
    let near = foe_distance(ctx.snapshot, ctx.snapshot.me.pos).is_some_and(|d| d < band.near);
    (near && !step_gains(ctx)).then_some(band)
}

/// How good a cell is for a pressed mind to land on, the least the best: how
/// far outside the band it lies, whether it lacks a clear line to the
/// nearest foe, how far it is from that foe, turned round, and then its row
/// and column, so no two cells tie and two runs agree.
///
/// The clear line comes before the distance so a mind lands where it can
/// fight on, and is [`Keep`]'s: a foe only remembered is in no clear line.
/// Of foes equally near, a line to any of them will do.
type LandingRank = (i32, bool, i32, i32, i32);

/// The [`LandingRank`] of `p` for a mind wanting `band`; `None` with no foe
/// to measure from.
fn landing_rank<A: Copy>(p: Point, band: Band, ctx: &TacticCtx<'_, A>) -> Option<LandingRank> {
    let me = ctx.snapshot.me.pos;
    let d = foe_distance(ctx.snapshot, p)?;
    let clear = |foe: Point| clear_shot(p, foe, d, ctx.bounds, |c| c != p && c != me && (ctx.blocks_shot)(c));
    let seen = ctx.snapshot.enemies.iter().any(|e| geometry::chebyshev(p, e.pos) == d && clear(e.pos));
    Some((band.gap(d), !seen, -d, p.y, p.x))
}

/// The best cell the use `key`, pointed as `pointing`, is foreseen to carry
/// a pressed mind wanting `band` to, with its [`LandingRank`], and whether
/// landing there is an escape: certain, and inside the band.
///
/// Every cell in reach rather than the two a foe of [`ground_aims`], because
/// straight away from a foe is a wall in just the place a mind is pressed;
/// only a pressed mind pays for the wider search. Only a cell it may step on
/// is tried, so never a wall or a hazard. That alone would let through a
/// body that would swap places with it and a door it would open: those it is
/// kept off by [`TacticCtx::lands`], which refuses a flight stopped short,
/// and by the prediction, which foresees no move to a cell the effect would
/// fail at. Either way the next cell is tried. `None` for a use not aimed at
/// the ground, which is pointed at somebody.
fn best_landing<A: Copy + PartialEq>(key: UseKey<A>, pointing: Targeting, band: Band, ctx: &TacticCtx<'_, A>) -> Option<(LandingRank, Point, bool)> {
    if pointing.aim != Aim::Ground {
        return None;
    }
    let (me, range, bounds) = (ctx.snapshot.me.pos, reach(pointing.mode), ctx.bounds);
    // Clipped to the map first, so a use that reaches anywhere looks at no
    // more cells than there are.
    let span = |at: i32, from: i32, to: i32| at.saturating_sub(range).max(from)..at.saturating_add(range).saturating_add(1).min(to);
    let cells = span(me.y, bounds.y, bounds.bottom()).flat_map(|y| span(me.x, bounds.x, bounds.right()).map(move |x| Point::new(x, y)));
    let mut ranked: Vec<(LandingRank, Point)> =
        cells.filter(|p| *p != me && (ctx.can_step)(*p)).filter_map(|p| landing_rank(p, band, ctx).map(|rank| (rank, p))).collect();
    ranked.sort_unstable_by_key(|(rank, _)| *rank);
    ranked.into_iter().find_map(|(rank, p)| {
        let shape = ctx.lands(pointing, p)?;
        let foreseen = ctx.predict_at.at(key, &shape);
        let chance = foreseen.iter().filter(|e| e.outcome.on_user == Impact::Moves { to: Some(p) }).map(|e| e.chance).max()?;
        Some((rank, p, rank.0 == 0 && chance >= 100))
    })
}

/// What `expected`, what a use landing as some footprint would do to its
/// user by the cell it was aimed at as [`TacticCtx::predict_at`] foresees
/// it, is worth by `values`: a move of its own or cells opened, scored
/// against its band. Once an aim, beside what it does to whoever stands
/// under it; an effect that cannot tell by the aim adds nothing.
fn aimed_worth<A: Copy + PartialEq>(expected: &[Expected], ctx: &mut TacticCtx<'_, A>, values: &dyn Valuation) -> i32 {
    let snapshot = ctx.snapshot;
    let me = snapshot.me.recipient();
    let mut total: i64 = 0;
    for expected in expected.iter().filter(|e| e.outcome.on_user != Impact::Unknown) {
        if let Some(worth) = change_worth(expected.outcome.on_user, snapshot.me.id, Party::Myself, &me, ctx, values) {
            total += i64::from(expected.chance) * i64::from(worth) / 100;
        }
    }
    total.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// The best cell to point the use `key`, pointed as `pointing`, at and
/// what it is worth there, scored by what it foresees wherever it can, and
/// by its footprint wherever it cannot.
///
/// The aims a footprint is weighed at are the ones [`best_aim`] tries, in
/// its order; the foreseen aims are everyone the ability could strike,
/// tried after them, so an ability aimed at anyone can go to a friend; and
/// a use aimed at the ground is tried last at the [`ground_aims`], kept
/// only where what it would do to its user by the aim is foreseen, so a
/// burst nobody foresees by its aim is pointed where it always was; and
/// after those, for a mind pressed out of the band `pressed`, at its
/// [`best_landing`], so a move that only brings it nearer its band is
/// weighed there as at any other aim. At each, what it would do to its user
/// by the aim, [`aimed_worth`], is added to what it does to whoever it lands
/// on, so a blink at an empty cell is weighed by where it carries its user.
/// A cell [`TacticCtx::lands`] says the resolver would refuse is never
/// picked. A tie goes to the first tried.
fn best_foreseen_aim<A: Copy + PartialEq>(
    key: UseKey<A>,
    pointing: Targeting,
    pressed: Option<Band>,
    ctx: &mut TacticCtx<'_, A>,
    values: &dyn Valuation,
) -> Option<(i32, Point)> {
    let Targeting { aim, mode, sight } = pointing;
    let snapshot = ctx.snapshot;
    let me = snapshot.me.pos;
    if aim == Aim::SelfOnly {
        // Used only with a foe in sight, foreseen or not, as it always was:
        // a boon on itself with nobody about is spent before its fight.
        if snapshot.enemies.is_empty() {
            return None;
        }
        let cells = [me];
        return foreseen_worth(key, aim, &cells, ctx, values)
            .or_else(|| Some(footprint_worth(aim, &cells, snapshot) * FOOTPRINT_POINT))
            .filter(|score| *score > 0)
            .map(|score| (score, me));
    }
    let mut best: Option<(i32, Point)> = None;
    let mut tried: Vec<Point> = Vec::new();
    let worth_pointing_at = everyone(snapshot)
        .filter(|(actor, relation, is_user)| aim.worth_aiming_at(Some(*relation), *is_user, actor.is_hurt(), helped(snapshot, key, actor.id)));
    let struck = everyone_seen(snapshot).filter(|(_, relation, is_user)| aim.hits(Some(*relation), *is_user));
    let mut ground = if aim == Aim::Ground { ground_aims(mode, sight, ctx) } else { Vec::new() };
    ground.extend(pressed.and_then(|band| best_landing(key, pointing, band, ctx)).map(|(_, at, _)| at));
    let aims = worth_pointing_at.map(|(a, _, _)| (a.pos, Tried::Weighed)).chain(struck.map(|(a, _, _)| (a.pos, Tried::Foreseen)));
    for (at, tried_as) in aims.chain(ground.into_iter().map(|at| (at, Tried::Ground))) {
        if tried.contains(&at) {
            continue;
        }
        tried.push(at);
        let Some(shape) = ctx.lands(pointing, at) else { continue };
        let by_aim = ctx.predict_at.at(key, &shape);
        if tried_as == Tried::Ground && by_aim.iter().all(|e| e.outcome.on_user == Impact::Unknown) {
            continue;
        }
        // Foreseen, or else weighed by its footprint, which only an aim the
        // footprint rule would have tried is.
        let score = match foreseen_worth(key, aim, &shape.cells, ctx, values) {
            Some(score) => score,
            None if tried_as == Tried::Weighed => footprint_worth(aim, &shape.cells, snapshot) * FOOTPRINT_POINT,
            None => continue,
        };
        let score = score.saturating_add(aimed_worth(&by_aim, ctx, values));
        if score > 0 && best.is_none_or(|(b, _)| score > b) {
            best = Some((score, at));
        }
    }
    best
}

/// Why [`best_foreseen_aim`] tries a cell: one the footprint rule would
/// point at, weighed by its footprint where nothing is foreseen; one
/// whoever stands there could be struck at, weighed only by what is
/// foreseen; or a cell of the ground, weighed by what the use does to its
/// user by the aim.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tried {
    Weighed,
    Foreseen,
    Ground,
}

impl<A: Copy + PartialEq> Tactic<A> for UseAbility {
    fn name(&self) -> &'static str {
        "use_ability"
    }
    fn keeps_with(&self) -> Option<Station> {
        Some(Station::Enemies)
    }

    fn evaluate(&self, ctx: &mut TacticCtx<'_, A>) -> Option<Decision<A>> {
        let things = self.carried && ctx.snapshot.wits.has(Wits::USES);
        let weighed = |u: &&UseView<A>| if u.item().is_some() { things } else { self.abilities };
        if !ctx.snapshot.uses.iter().any(|u| weighed(&u)) {
            return None;
        }
        if self.chance_pct < 100 && !ctx.rng.random_ratio(self.chance_pct.min(100), 100) {
            return None;
        }
        // Ties go to the ability declared first, then to the thing picked
        // up first, the order the snapshot holds them in, and to the
        // nearest aim, so two runs of one seed agree.
        let snapshot = ctx.snapshot;
        let pressed = pressed(ctx);
        if let Some(band) = pressed {
            let escapes = snapshot.uses.iter().filter(weighed).filter_map(|one| {
                let (rank, at, escapes) = best_landing(one.key, one.pointing(), band, ctx)?;
                escapes.then_some((rank, one, at))
            });
            // The first of the least, so the first known on a tie.
            if let Some((_, one, at)) = escapes.min_by_key(|(rank, _, _)| *rank) {
                return Some(one.decision(at));
            }
        }
        let own: &dyn Valuation = self.values.as_deref().unwrap_or(&StandardValuation);
        let weighted = Weighted::new(own, snapshot.me.cast_weights);
        let values: &dyn Valuation = if snapshot.me.cast_weights.is_even() { own } else { &weighted };
        let walking = LeavesWalking(values);
        let values: &dyn Valuation = if self.leaves_walking && step_gains(ctx) { &walking } else { values };
        let mut best: Option<(i32, &UseView<A>, Point)> = None;
        for one in snapshot.uses.iter().filter(weighed) {
            if let Some((score, at)) = best_foreseen_aim(one.key, one.pointing(), pressed, ctx, values)
                && best.is_none_or(|(b, _, _)| score > b)
            {
                best = Some((score, one, at));
            }
        }
        best.map(|(_, one, at)| one.decision(at))
    }
}

/// Use something it carries: on itself what mends, once hurt past a share,
/// and otherwise what is aimed at foes at a foe, or what mends and is aimed
/// at allies at a hurt ally.
///
/// [`UseAbility`] for what a mind carries rather than what it knows. The
/// engine cannot know what a thing does, so a pointed use is scored by who
/// its footprint would land on, and the one thing a mind is told of a use
/// is whether it mends. Only two aims say enough to point by:
/// [`Aim::Foe`], meant for foes, and [`Aim::Ally`] or [`Aim::AllyOrSelf`]
/// on a thing that mends, meant for allies. One aimed at anyone says
/// nothing of whether it helps or harms whoever it lands on, and a wand
/// that copies what it strikes is aimed at anyone like one that sends it
/// away; one aimed at the ground may carry its user to the cell, as a
/// blink does, which no tactic has weighed. An ability's author chose to
/// give it to the mind; a thing a mind picked up nobody chose for it. What
/// it chooses is answered by the resolver that answers the player's use of
/// the same thing, so it is refused whatever the player's would be; and it
/// chooses nothing that resolver would refuse, since it is told only of
/// what it may use and never points a thing where its flight would stop
/// short.
///
/// Only for a mind with [`Wits::USES`]. Mending comes first, since a mind
/// hurt past its share has better to do than point things at its enemies;
/// where it sits in a brain says what comes before either, so below
/// [`FleeWhenHurt`] a hurt mind runs before it mends.
#[derive(Debug, Clone, Copy)]
pub struct UseCarried {
    /// Mend at or below this percentage of health.
    pub mend_at_pct: i32,
    /// Percentage chance of pointing something on a turn there is somewhere
    /// worth pointing it. Set below a hundred, a mind does not empty what
    /// it carries in as many turns as it holds charges; mending is never left
    /// to chance, since a mind hurt past its share that waits may not get
    /// another turn to mend in.
    pub chance_pct: u32,
}

/// Mends at half its health, and points what it carries whenever there is
/// somewhere worth pointing it.
impl Default for UseCarried {
    fn default() -> Self {
        Self { mend_at_pct: 50, chance_pct: 100 }
    }
}

impl<A: Copy> Tactic<A> for UseCarried {
    fn name(&self) -> &'static str {
        "use_carried"
    }
    fn keeps_with(&self) -> Option<Station> {
        Some(Station::Enemies)
    }

    fn evaluate(&self, ctx: &mut TacticCtx<'_, A>) -> Option<Decision<A>> {
        let s = ctx.snapshot;
        let carried = || s.uses.iter().filter_map(|u| u.item().map(|item| (item, u)));
        if !s.wits.has(Wits::USES) || carried().next().is_none() {
            return None;
        }
        let hurt = s.me.is_hurt() && s.me.hp_pct().is_some_and(|p| p <= self.mend_at_pct);
        if hurt && let Some((item, _)) = carried().find(|(_, u)| u.mends && u.targeting.is_none()) {
            return Some(Decision::UseItem(item));
        }
        // Ties go to the thing picked up first, and to the nearest aim, so
        // two runs of one seed agree.
        let mut best: Option<(i32, A, Point)> = None;
        for (item, thing) in carried() {
            let pointable = |t: &Targeting| t.aim == Aim::Foe || (matches!(t.aim, Aim::Ally | Aim::AllyOrSelf) && thing.mends);
            let Some(targeting) = thing.targeting.filter(pointable) else { continue };
            if let Some((score, at)) = best_aim(targeting, ctx)
                && best.is_none_or(|(b, _, _)| score > b)
            {
                best = Some((score, item, at));
            }
        }
        let (_, item, at) = best?;
        // Rolled only once there is somewhere worth pointing it, so a mind
        // with nothing to point draws nothing from its stream.
        if self.chance_pct < 100 && !ctx.rng.random_ratio(self.chance_pct.min(100), 100) {
            return None;
        }
        Some(Decision::UseItemAt { item, at })
    }
}

/// Throw something carried at the nearest enemy it reaches down a clear
/// line, when that enemy is not already at its elbow.
///
/// A missile a worn launcher looses, a
/// [`Missile::launched`](crate::ai::snapshot::Missile::launched) one, is
/// reached for before one thrown by hand, for that is what the launcher is
/// worn for.
///
/// Only for a mind with `Wits::THROWS` carrying something to throw. It
/// leaves an adjacent enemy to [`MeleeAdjacent`], which belongs above it: a
/// blow in reach beats a knife that has to be fetched back. The line is
/// judged by `blocks_shot`, the predicate a throw flies by, so a mind never
/// throws into a wall it thought was clear.
#[derive(Debug, Clone, Copy)]
pub struct ThrowAtRange {
    /// Percentage chance of throwing on a turn a throw is there to be made.
    /// Below a hundred so a thrower sometimes closes in instead.
    pub chance_pct: u32,
}

impl Default for ThrowAtRange {
    fn default() -> Self {
        Self { chance_pct: 100 }
    }
}

impl<A: Copy> Tactic<A> for ThrowAtRange {
    fn name(&self) -> &'static str {
        "throw_at_range"
    }
    fn keeps_with(&self) -> Option<Station> {
        Some(Station::Enemies)
    }

    fn evaluate(&self, ctx: &mut TacticCtx<'_, A>) -> Option<Decision<A>> {
        let s = ctx.snapshot;
        if !s.wits.has(Wits::THROWS) || s.missiles.is_empty() || s.enemies.is_empty() {
            return None;
        }
        let me = s.me.pos;
        let launched_first = || s.missiles.iter().filter(|m| m.launched).chain(s.missiles.iter().filter(|m| !m.launched));
        let (missile, at) = s.enemies.iter().find_map(|enemy| {
            let distance = geometry::chebyshev(me, enemy.pos);
            if distance < 2 {
                return None;
            }
            let clear = |range| clear_shot(me, enemy.pos, range, ctx.bounds, |p| p != me && (ctx.blocks_shot)(p));
            launched_first().find(|m| m.range >= distance && clear(m.range)).map(|m| (m, enemy.pos))
        })?;
        // Rolled only once there is a throw to make, so a mind with nothing
        // to throw draws nothing.
        if self.chance_pct < 100 && !ctx.rng.random_ratio(self.chance_pct.min(100), 100) {
            return None;
        }
        Some(Decision::Throw { item: missile.item, at })
    }
}

/// Shoot the nearest enemy in reach down a clear line, when that enemy is
/// not already at its elbow.
///
/// For any mind whose snapshot has a [`Snapshot::reach`]: firing what it
/// holds takes no wits, so a mindless sentry shoots as readily as a
/// sapient one. It leaves an adjacent enemy to [`MeleeAdjacent`], which
/// belongs above it. It shoots when there is a shot and does not back off
/// to keep one; holding a distance is a separate tactic. The line is judged
/// by `blocks_shot`, the predicate a shot flies by, so a mind never fires
/// into a wall it thought was clear.
///
/// `enemies` is nearest-first the way [`ThrowAtRange`] relies on
/// ([`Snapshot::sort`]), so the first in reach down a clear line is the
/// nearest one, not merely the first found.
#[derive(Debug, Clone, Copy)]
pub struct ShootAtRange {
    /// Percentage chance of shooting on a turn there is a shot to take.
    /// Below a hundred so a shooter sometimes closes in instead.
    pub chance_pct: u32,
}

impl Default for ShootAtRange {
    fn default() -> Self {
        Self { chance_pct: 100 }
    }
}

impl<A: Copy> Tactic<A> for ShootAtRange {
    fn name(&self) -> &'static str {
        "shoot_at_range"
    }
    fn keeps_with(&self) -> Option<Station> {
        Some(Station::Enemies)
    }

    fn evaluate(&self, ctx: &mut TacticCtx<'_, A>) -> Option<Decision<A>> {
        let s = ctx.snapshot;
        let reach = s.reach?;
        if s.enemies.is_empty() {
            return None;
        }
        if self.chance_pct < 100 && !ctx.rng.random_ratio(self.chance_pct.min(100), 100) {
            return None;
        }
        let me = s.me.pos;
        s.enemies
            .iter()
            .filter(|e| (2..=reach).contains(&geometry::chebyshev(me, e.pos)))
            .find(|e| clear_shot(me, e.pos, reach, ctx.bounds, |p| p != me && (ctx.blocks_shot)(p)))
            .map(|e| Decision::Attack(e.id))
    }
}

/// Fetch what is worth having from where it lies: gear better than what it
/// wears, something to throw while it carries nothing to throw, or, when
/// `uses` is set, something it could use.
///
/// Standing on it, it takes it: [`Decision::EquipFromGround`] for gear,
/// which is quicker than picking up and putting on, and
/// [`Decision::PickUp`] for something to throw. Otherwise it walks toward
/// the nearest such thing no more than `reach` away, by the shortest walk
/// round whatever is in the way. Gear takes [`Wits::EQUIPS`]; something to
/// throw takes [`Wits::PICKS_UP`] and `Wits::THROWS`, since a knife it
/// will never throw is not worth the walk. A thing to use takes
/// [`Wits::PICKS_UP`] and `Wits::USES`, and is taken up as a missile is,
/// by [`Decision::PickUp`].
///
/// Where it sits in a brain says when it is worth the detour: above
/// [`Hunt`], a thrower fetches a knife on its way into a fight; below it,
/// only once nothing is in sight.
#[derive(Debug, Clone, Copy)]
pub struct Scavenge {
    /// The furthest it will go for something, in steps.
    pub reach: i32,
    /// Whether it also wants a thing it could use: an [`ItemView`] that is
    /// `usable`. Off, such a thing is left lying, so a game that sets it
    /// only for a mind that weighs what it carries (`UseAbility::with_carried`)
    /// does not fill a bag with what it will never use.
    pub uses: bool,
}

impl Scavenge {
    /// Whether `item` is worth having to a mind that knows `snapshot`, and
    /// whether that is as gear.
    fn wanted<A: Copy>(&self, snapshot: &Snapshot<A>, item: &ItemView<A>) -> Option<Worth> {
        if snapshot.wits.has(Wits::EQUIPS) && item.gain.is_some_and(|g| g > 0) {
            return Some(Worth::Gear);
        }
        let throws = snapshot.wits.has(Wits::PICKS_UP.with(Wits::THROWS));
        if throws && item.throw_range.is_some() && snapshot.missiles.is_empty() {
            return Some(Worth::Missile);
        }
        (self.uses && item.usable && snapshot.wits.has(Wits::PICKS_UP.with(Wits::USES))).then_some(Worth::Use)
    }
}

/// Why something is worth fetching.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Worth {
    Gear,
    Missile,
    Use,
}

impl<A: Copy> Tactic<A> for Scavenge {
    fn name(&self) -> &'static str {
        "scavenge"
    }

    fn evaluate(&self, ctx: &mut TacticCtx<'_, A>) -> Option<Decision<A>> {
        let s = ctx.snapshot;
        let me = s.me.pos;
        if let Some((item, worth)) = s.items.iter().filter(|i| i.pos == me).find_map(|i| self.wanted(s, i).map(|w| (i, w))) {
            return Some(match worth {
                Worth::Gear => Decision::EquipFromGround(item.id),
                Worth::Missile | Worth::Use => Decision::PickUp,
            });
        }
        let target = s.items.iter().filter(|i| geometry::chebyshev(me, i.pos) <= self.reach).find(|i| self.wanted(s, i).is_some())?;
        first_step(me, target.pos, self.reach + 2, ctx.can_step, &*ctx.fields).map(Decision::Step)
    }
}

/// The first step of a shortest walk from `from` to `to` through cells
/// `can_step` allows, never straying more than `limit` from `from`.
///
/// A diagonal step may not cut past a corner [`steps_to`] would refuse, the
/// rule a move is resolved by, so the walk is one the mover can take. Ties
/// go to the first direction in [`Direction::ALL`], so two runs agree.
fn first_step(from: Point, to: Point, limit: i32, can_step: &dyn Fn(Point) -> bool, fields: &dyn Fields) -> Option<Point> {
    if from == to {
        return None;
    }
    let side = 2 * limit + 1;
    let corner = Point::new(from.x - limit, from.y - limit);
    let index = |p: Point| {
        let (x, y) = (p.x - corner.x, p.y - corner.y);
        (x >= 0 && y >= 0 && x < side && y < side).then_some((y * side + x) as usize)
    };
    // Where each reached cell was reached from, in a square around `from`
    // rather than a map, so the search allocates once and in order.
    let mut came_from: Vec<Option<Point>> = vec![None; (side * side) as usize];
    came_from[index(from)?] = Some(from);
    let mut frontier = VecDeque::from([from]);
    while let Some(at) = frontier.pop_front() {
        for d in Direction::ALL {
            let next = at + d.offset();
            let Some(i) = index(next) else { continue };
            let (dx, dy) = d.delta();
            let squeezes = d.is_diagonal() && !(corner_ok(can_step, fields, at.offset(dx, 0)) && corner_ok(can_step, fields, at.offset(0, dy)));
            if came_from[i].is_some() || squeezes || !can_step(next) {
                continue;
            }
            came_from[i] = Some(at);
            if next == to {
                let mut step = next;
                loop {
                    let prev = came_from[index(step)?]?;
                    if prev == from {
                        return Some(step);
                    }
                    step = prev;
                }
            }
            frontier.push_back(next);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::brain::{Brain, Fields, NoFields, NoPredictAt, PredictAt};
    use crate::ai::snapshot::{ActorView, Missile, Snapshot, UseView, Vitals};
    use crate::ai::valuation::{CastWeights, Expected, Impact, Party, Prediction, Prospect, Recipient, STATUS_WORTH, STEP_WORTH, Valuation};
    use atglyph_core::Id;
    use atglyph_grid::{DijkstraMap, PathRules, Terrain, TileRegistry};
    use rand::{SeedableRng, rngs::StdRng};

    fn view(id: u32, x: i32, y: i32, hp: i32) -> ActorView<u32> {
        ActorView::of(id, Point::new(x, y), Some(Vitals { current: hp, max: 10 }), Some(Id::from_raw(0)))
    }

    /// Room enough that no shape is clipped by the edge.
    fn arena() -> atglyph_core::GridRect {
        atglyph_core::GridRect::new(0, 0, 40, 40)
    }

    fn nothing_blocks(_: Point) -> bool {
        false
    }

    fn brain() -> Brain<u32> {
        Brain::new().then(MeleeAdjacent).then(FleeWhenHurt::at(30)).then(Hunt).then(Idle { chance_pct: 100 })
    }

    fn open() -> (Terrain, TileRegistry) {
        let r = TileRegistry::standard();
        (Terrain::filled(12, 12, r.expect("floor")), r)
    }

    /// Fields built on demand over one terrain, the way the engine builds
    /// them, so a test of a tactic is a test of the tactic and not of a
    /// hand-made map.
    struct Given<'a> {
        view: atglyph_grid::TerrainView<'a>,
    }

    impl<'a> Given<'a> {
        fn over(view: &atglyph_grid::TerrainView<'a>) -> Self {
            Self { view: view.clone() }
        }

        fn field(&self, goals: &[Point], away: bool) -> DijkstraMap {
            let mut map = DijkstraMap::covering(&self.view);
            map.build(&self.view, goals.iter().copied(), PathRules::default());
            if away {
                map.scale(-12, 10);
                map.rescan(&self.view, PathRules::default());
            }
            map
        }
    }

    impl Fields for Given<'_> {
        fn descents_toward(&mut self, goals: &[Point], from: Point) -> Vec<Point> {
            self.field(goals, false).descents(from)
        }

        fn descents_away(&mut self, goals: &[Point], from: Point) -> Vec<Point> {
            self.field(goals, true).descents(from)
        }
    }

    /// A floor with the crook of a corner walled off: the cells east and
    /// south of (5, 5) are wall, so the step southeast from it is a
    /// diagonal squeezing between two walls, which the move resolver
    /// refuses. Everything else is open.
    fn cornered() -> (Terrain, TileRegistry) {
        let r = TileRegistry::standard();
        let mut t = Terrain::filled(12, 12, r.expect("floor"));
        let wall = r.expect("wall");
        t.set(Point::new(6, 5), wall);
        t.set(Point::new(5, 6), wall);
        (t, r)
    }

    /// An explorer walks toward the nearest unseen ground by the way there,
    /// and gives the turn up when there is none or none it can reach.
    #[test]
    fn an_explorer_steps_toward_the_nearest_uncharted_ground_and_passes_when_there_is_none() {
        let r = TileRegistry::standard();
        let mut t = Terrain::filled(12, 12, r.expect("floor"));
        // A wall down column 6 with one gap at the bottom, so the cell just
        // across it is a long walk and a cell four steps west is nearer.
        for y in 0..11 {
            t.set(Point::new(6, y), r.expect("wall"));
        }
        let view_t = t.view(&r);
        let can_step = |p: Point| view_t.is_walkable(p);
        let decide = |snapshot: &Snapshot<u32>| {
            let mut rng = StdRng::seed_from_u64(1);
            Brain::new()
                .then(Explore)
                .decide(&mut TacticCtx {
                    snapshot,
                    fields: &mut Given::over(&view_t),
                    can_step: &can_step,
                    blocks_shot: &nothing_blocks,
                    blocks_burst: &nothing_blocks,
                    bounds: arena(),
                    predict_at: &NoPredictAt,
                    sees: &|_| true,
                    rng: &mut rng,
                })
                .0
        };
        let at = |unseen: Option<Vec<Point>>| {
            let mut s = Snapshot::alone(view(1, 5, 5, 10));
            if let Some(unseen) = unseen {
                s.add_sense(Uncharted(unseen));
            }
            s
        };
        assert_eq!(
            decide(&at(Some(vec![Point::new(7, 5), Point::new(1, 5)]))),
            Decision::Step(Point::new(4, 5)),
            "west, though the other is two cells off through the wall"
        );
        assert_eq!(decide(&at(Some(vec![Point::new(7, 5)]))), Decision::Step(Point::new(5, 6)), "and round by the gap when that is all there is");
        assert_eq!(decide(&at(Some(Vec::new()))), Decision::Wait, "a whole chart leaves the turn to the next tactic, here none");
        assert_eq!(decide(&at(None)), Decision::Wait, "as does a mind that keeps no chart");
    }

    /// A hurt mind that sees a way to another map makes for it when it
    /// would get there before its enemy and goes through once it stands on
    /// it, runs the ordinary way from one its enemy is nearer to, and is
    /// never offered one unless it travels, since nobody tells it of any.
    #[test]
    fn a_hurt_mind_that_travels_runs_for_a_way_out_it_would_reach_first() {
        let (t, r) = open();
        let view_t = t.view(&r);
        let can_step = |p: Point| view_t.is_walkable(p);
        let decide = |snapshot: &Snapshot<u32>| {
            let mut rng = StdRng::seed_from_u64(1);
            Brain::new()
                .then(FleeWhenHurt::at(50))
                .decide(&mut TacticCtx {
                    snapshot,
                    fields: &mut Given::over(&view_t),
                    can_step: &can_step,
                    blocks_shot: &nothing_blocks,
                    blocks_burst: &nothing_blocks,
                    bounds: arena(),
                    predict_at: &NoPredictAt,
                    sees: &|_| true,
                    rng: &mut rng,
                })
                .0
        };
        let hurt = |ways: Vec<Point>| {
            let mut s = Snapshot::alone(view(1, 5, 5, 1));
            s.wits = Wits::ANIMAL.with(Wits::TRAVELS);
            s.enemies.push(view(2, 2, 5, 10));
            s.add_sense(Ways(ways));
            s
        };
        assert_eq!(decide(&hurt(vec![Point::new(8, 5)])), Decision::Step(Point::new(6, 5)), "toward the way it is nearer to");
        assert_eq!(decide(&hurt(vec![Point::new(5, 5)])), Decision::GoThrough, "and through it once it stands there");
        let Decision::Step(away) = decide(&hurt(vec![Point::new(3, 5)])) else { panic!("it still runs") };
        assert!(away.x > 5, "from a way its enemy is nearer to, as from the enemy: {away:?}");

        let mut unseen = Snapshot::alone(view(1, 5, 5, 1));
        unseen.wits = Wits::ANIMAL;
        unseen.enemies.push(view(2, 2, 5, 10));
        assert!(matches!(decide(&unseen), Decision::Step(p) if p.x > 5), "one told of no way runs as it always did");
    }

    /// Which tactics keep a mind with someone is what decides who follows
    /// whom through a way: the ones that close on or watch an enemy, and
    /// a station kept on either side, and never the one that runs.
    #[test]
    fn the_tactics_that_close_on_or_stay_beside_someone_say_whose_company_they_keep() {
        let with = |t: &dyn Tactic<u32>| t.keeps_with();
        assert_eq!(with(&Hunt), Some(Station::Enemies));
        assert_eq!(with(&MeleeAdjacent), Some(Station::Enemies));
        assert_eq!(with(&Keep::enemies(5, 3)), Some(Station::Enemies));
        assert_eq!(with(&Keep::allies(3, 1)), Some(Station::Allies));
        assert_eq!(with(&Keep::leader(3, 1)), Some(Station::Leader));
        assert!(Brain::<u32>::new().then(Keep::leader(3, 1)).keeps_with_allies(), "a follower keeps beside its allies too");
        assert_eq!(with(&FleeWhenHurt::at(50)), None);
        assert_eq!(with(&Idle { chance_pct: 50 }), None);
        assert!(Brain::<u32>::new().then(Keep::allies(3, 1)).then(Idle { chance_pct: 50 }).keeps_with_allies());
        assert!(!brain().keeps_with_allies());
    }

    /// Each tactic that picks a neighbour itself, and a mind standing at
    /// `me` it fires for whose straight-line fallback points at the cell
    /// southeast of it: something to chase southeast, something to run
    /// from northwest, or a friend to catch up with.
    fn toward_the_corner(me: Point) -> Vec<(&'static str, Brain<u32>, Snapshot<u32>)> {
        let mut cases: Vec<(&str, Brain<u32>, Snapshot<u32>)> = Vec::new();

        let mut hunting = Snapshot::alone(view(1, me.x, me.y, 10));
        hunting.enemies.push(view(2, 9, 9, 10));
        cases.push(("hunt", Brain::new().then(Hunt), hunting));

        let mut searching = Snapshot::alone(view(1, me.x, me.y, 10));
        searching.last_known = Some(Point::new(9, 9));
        cases.push(("search_last_known", Brain::new().then(SearchLastKnown), searching));

        let mut fleeing = Snapshot::alone(view(1, me.x, me.y, 1));
        fleeing.enemies.push(view(2, 4, 4, 10));
        cases.push(("flee_when_hurt", Brain::new().then(FleeWhenHurt::at(50)), fleeing));

        let mut following = Snapshot::alone(view(1, me.x, me.y, 10));
        following.allies.push(view(3, 9, 9, 10));
        cases.push(("follow", Brain::new().then(Keep::allies(3, 1)), following));

        let mut spotting = Snapshot::alone(view(1, me.x, me.y, 10));
        spotting.enemies.push(view(2, 9, 9, 10));
        cases.push(("shadow", Brain::new().then(Keep::enemies(5, 3)), spotting));

        let mut crowded = Snapshot::alone(view(1, me.x, me.y, 10));
        crowded.others.push(view(4, 4, 4, 10));
        cases.push(("give_way", Brain::new().then(GiveWay::default()), crowded));
        cases
    }

    /// No tactic decides on a diagonal that squeezes between two walls.
    ///
    /// The move resolver refuses that step, and refuses it silently: a mind
    /// that decided on it spent the turn, moved nowhere, and decided the
    /// same way on its next turn, so a droid could shuffle at a doorway for
    /// as long as its target stood still. Every tactic that picks a
    /// neighbour itself is here, because every one of them had the bug and
    /// they all now ask `steps_to`.
    #[test]
    fn no_tactic_decides_on_a_diagonal_that_squeezes_between_two_walls() {
        let (t, r) = cornered();
        let view_t = t.view(&r);
        let can_step = |p: Point| view_t.is_walkable(p);
        let mut rng = StdRng::seed_from_u64(1);
        let me = Point::new(5, 5);
        let corner = Point::new(6, 6);
        assert!(can_step(corner), "the cell itself is open; it is the way in that is not");

        for (name, brain, snapshot) in &toward_the_corner(me) {
            let (decision, which) = brain.decide(&mut TacticCtx {
                snapshot,
                fields: &mut NoFields,
                can_step: &can_step,
                blocks_shot: &nothing_blocks,
                blocks_burst: &|_| false,
                bounds: arena(),
                predict_at: &NoPredictAt,
                sees: &|_| true,
                rng: &mut rng,
            });
            assert_ne!(decision, Decision::Step(corner), "{name} decided on the squeeze: {which:?}");
        }
        assert_ne!(first_step(me, Point::new(9, 9), 6, &can_step, &NoFields), Some(corner), "nor does the scavenger's walk");
    }

    /// No fields, and closed doors in the crook of a corner: cells a mind
    /// that opens doors may step into, and that no diagonal goes past.
    struct ClosedDoors(Vec<Point>);

    impl Fields for ClosedDoors {
        fn descents_toward(&mut self, _: &[Point], _: Point) -> Vec<Point> {
            Vec::new()
        }

        fn descents_away(&mut self, _: &[Point], _: Point) -> Vec<Point> {
            Vec::new()
        }

        fn lets_diagonal_past(&self, p: Point) -> bool {
            !self.0.contains(&p)
        }
    }

    /// A mind that opens doors, beside a closed door's corner, never picks
    /// the diagonal past it.
    ///
    /// It may step into the door, so `can_step` says yes to the corner, and
    /// asked that alone every tactic chose the diagonal, which the move
    /// resolver refuses, and chose it again every turn. The corner is the
    /// resolver's own rule, asked of the fields.
    #[test]
    fn a_mind_that_opens_doors_never_picks_the_diagonal_past_a_closed_doors_corner() {
        let (t, r) = open();
        let view_t = t.view(&r);
        let can_step = |p: Point| view_t.is_walkable(p);
        let mut rng = StdRng::seed_from_u64(1);
        let me = Point::new(5, 5);
        let corner = Point::new(6, 6);
        let doors = || ClosedDoors(vec![Point::new(6, 5), Point::new(5, 6)]);

        for (name, brain, snapshot) in &toward_the_corner(me) {
            let (decision, which) = brain.decide(&mut TacticCtx {
                snapshot,
                fields: &mut doors(),
                can_step: &can_step,
                blocks_shot: &nothing_blocks,
                blocks_burst: &|_| false,
                bounds: arena(),
                predict_at: &NoPredictAt,
                sees: &|_| true,
                rng: &mut rng,
            });
            assert_ne!(decision, Decision::Step(corner), "{name} decided on the diagonal past the door: {which:?}");
        }
        assert_ne!(first_step(me, Point::new(9, 9), 6, &can_step, &doors()), Some(corner), "nor does the scavenger's walk");
        assert_eq!(first_step(me, Point::new(9, 9), 6, &can_step, &NoFields), Some(corner), "which with no doors takes the diagonal");
    }

    #[test]
    fn a_lost_enemy_is_searched_for_where_it_was_seen_and_hunting_outranks_it() {
        let (t, r) = open();
        let view_t = t.view(&r);
        let can_step = |p: Point| view_t.is_walkable(p);
        let mut rng = StdRng::seed_from_u64(1);
        let b: Brain<u32> = Brain::new().then(MeleeAdjacent).then(Hunt).then(SearchLastKnown).then(Idle { chance_pct: 0 });
        let mut decide = |snapshot: &Snapshot<u32>| {
            b.decide(&mut TacticCtx {
                snapshot,
                fields: &mut NoFields,
                can_step: &can_step,
                blocks_shot: &nothing_blocks,
                blocks_burst: &|_| false,
                bounds: arena(),
                predict_at: &NoPredictAt,
                sees: &|_| true,
                rng: &mut rng,
            })
        };

        let mut lost = Snapshot::alone(view(1, 5, 5, 10));
        lost.last_known = Some(Point::new(9, 5));
        assert_eq!(decide(&lost), (Decision::Step(Point::new(6, 5)), Some("search_last_known")));

        let mut seen = Snapshot::alone(view(1, 5, 5, 10));
        seen.last_known = Some(Point::new(9, 5));
        seen.enemies.push(view(2, 5, 8, 10));
        assert_eq!(decide(&seen).1, Some("hunt"), "something in sight is hunted, not searched for");

        let mut arrived = Snapshot::alone(view(1, 9, 5, 10));
        arrived.add_sense(wandering());
        arrived.last_known = Some(Point::new(9, 5));
        assert_eq!(decide(&arrived), (Decision::Wait, Some("wander")), "on the tile the search has nothing left to do");

        let mut idle = Snapshot::alone(view(1, 5, 5, 10));
        idle.add_sense(wandering());
        assert_eq!(decide(&idle).1, Some("wander"), "tracking nothing, it drifts");
    }

    /// The brain is what a mind would like; its wits are what it manages. A
    /// mindless one hurt beside its enemy fights on through a flee it was
    /// given, and forgets a trail it was told to search.
    #[test]
    fn a_mind_without_the_wits_to_run_or_search_does_neither() {
        let (t, r) = open();
        let view_t = t.view(&r);
        let can_step = |p: Point| view_t.is_walkable(p);
        let mut rng = StdRng::seed_from_u64(1);
        let b: Brain<u32> = Brain::new().then(FleeWhenHurt::at(50)).then(SearchLastKnown).then(Hunt);
        let mut decide = |snapshot: &Snapshot<u32>| {
            b.decide(&mut TacticCtx {
                snapshot,
                fields: &mut NoFields,
                can_step: &can_step,
                blocks_shot: &nothing_blocks,
                blocks_burst: &|_| false,
                bounds: arena(),
                predict_at: &NoPredictAt,
                sees: &|_| true,
                rng: &mut rng,
            })
            .1
        };

        let mut hurt = Snapshot::alone(view(1, 5, 5, 2));
        hurt.enemies.push(view(2, 8, 5, 10));
        assert_eq!(decide(&hurt), Some("flee_when_hurt"));
        hurt.wits = Wits::MINDLESS;
        assert_eq!(decide(&hurt), Some("hunt"), "a mindless thing hunts on at two health in ten");

        let mut lost = Snapshot::alone(view(1, 5, 5, 10));
        lost.last_known = Some(Point::new(9, 5));
        lost.wits = Wits::ANIMAL;
        assert_eq!(decide(&lost), Some("search_last_known"), "an animal follows the trail");
        lost.wits = Wits::MINDLESS;
        assert_eq!(decide(&lost), None, "a mindless thing has nothing to follow");
    }

    /// A wanderer's sense, for a test that expects the drift.
    fn wandering() -> Moving {
        Moving { movement: Movement::Wander, ground: None }
    }

    /// What a mind standing at `me` has for ground when `ground` says which
    /// cells are.
    fn ground_where(me: Point, ground: impl Fn(Point) -> bool) -> Option<OnGround> {
        let mut beside = [false; 8];
        for d in Direction::ALL {
            beside[d.index()] = ground(me + d.offset());
        }
        Some(OnGround { here: ground(me), beside })
    }

    /// What [`Idle`] decides for `snapshot` on open floor, with fields built
    /// over it, every open cell free but those `taken`, and the rng seeded
    /// with `seed`.
    fn idle_seeded(snapshot: &Snapshot<u32>, taken: &[Point], chance_pct: u32, seed: u64) -> Option<Decision<u32>> {
        let r = TileRegistry::standard();
        let t = Terrain::filled(40, 40, r.expect("floor"));
        let view_t = t.view(&r);
        let can_step = |p: Point| view_t.is_walkable(p) && !taken.contains(&p);
        let mut fields = Given::over(&view_t);
        let mut rng = StdRng::seed_from_u64(seed);
        Idle { chance_pct }.evaluate(&mut TacticCtx {
            snapshot,
            fields: &mut fields,
            can_step: &can_step,
            blocks_shot: &nothing_blocks,
            blocks_burst: &|_| false,
            bounds: arena(),
            predict_at: &NoPredictAt,
            sees: &|_| true,
            rng: &mut rng,
        })
    }

    fn idle(snapshot: &Snapshot<u32>, taken: &[Point], chance_pct: u32) -> Option<Decision<u32>> {
        idle_seeded(snapshot, taken, chance_pct, 1)
    }

    /// What [`Keep`] decides for `snapshot` on open floor, with fields built
    /// over it.
    fn keep(keep: Keep, snapshot: &Snapshot<u32>) -> Option<Decision<u32>> {
        let r = TileRegistry::standard();
        let t = Terrain::filled(40, 40, r.expect("floor"));
        let view_t = t.view(&r);
        let can_step = |p: Point| view_t.is_walkable(p);
        let mut fields = Given::over(&view_t);
        let mut rng = StdRng::seed_from_u64(1);
        keep.evaluate(&mut TacticCtx {
            snapshot,
            fields: &mut fields,
            can_step: &can_step,
            blocks_shot: &nothing_blocks,
            blocks_burst: &|_| false,
            bounds: arena(),
            predict_at: &NoPredictAt,
            sees: &|_| true,
            rng: &mut rng,
        })
    }

    fn holding(at: Point, from: Point) -> Snapshot<u32> {
        let mut snapshot = Snapshot::alone(view(0, from.x, from.y, 10));
        snapshot.add_sense(Moving { movement: Movement::Hold(at), ground: None });
        snapshot
    }

    #[test]
    fn a_holder_with_nothing_to_do_walks_back_to_its_cell() {
        let snapshot = holding(Point::new(5, 5), Point::new(2, 5));
        assert_eq!(idle(&snapshot, &[], 100), Some(Decision::Step(Point::new(3, 5))), "one step down the field toward the cell");
    }

    #[test]
    fn a_holder_at_its_cell_waits_there() {
        let snapshot = holding(Point::new(5, 5), Point::new(5, 5));
        assert_eq!(idle(&snapshot, &[], 100), Some(Decision::Wait));
        assert_eq!(Tactic::<u32>::named(&Idle { chance_pct: 100 }, &snapshot), "hold");
    }

    #[test]
    fn a_holder_whose_cell_is_taken_waits_beside_it_rather_than_drifting() {
        let snapshot = holding(Point::new(5, 5), Point::new(4, 5));
        assert_eq!(idle(&snapshot, &[Point::new(5, 5)], 100), Some(Decision::Wait), "beside a cell something else stands on, it waits for it");
    }

    #[test]
    fn a_wanderer_drifts_and_never_straight_back_while_another_cell_is_open() {
        let mut snapshot = Snapshot::alone(view(0, 20, 20, 10));
        snapshot.came_from = Some(Point::new(21, 20));
        snapshot.add_sense(wandering());
        for seed in 0..50 {
            let decision = idle_seeded(&snapshot, &[], 100, seed);
            assert!(matches!(decision, Some(Decision::Step(_))), "chance 100 always moves: {decision:?}");
            assert_ne!(decision, Some(Decision::Step(Point::new(21, 20))), "seed {seed} stepped straight back");
        }
        assert_eq!(Tactic::<u32>::named(&Idle { chance_pct: 100 }, &snapshot), "wander");
    }

    /// A drift with nowhere to drift but through a corner waits.
    ///
    /// Its own terrain, because it is the one tactic that tries all eight
    /// ways: everything round it is walled but the one diagonal it may not
    /// take.
    #[test]
    fn a_wanderer_with_only_a_squeeze_open_waits_instead() {
        let r = TileRegistry::standard();
        let mut t = Terrain::filled(12, 12, r.expect("wall"));
        let (me, corner) = (Point::new(5, 5), Point::new(6, 6));
        t.set(me, r.expect("floor"));
        t.set(corner, r.expect("floor"));
        let view_t = t.view(&r);
        let can_step = |p: Point| view_t.is_walkable(p);
        let mut rng = StdRng::seed_from_u64(7);

        let b: Brain<u32> = Brain::new().then(Idle { chance_pct: 100 });
        let mut snapshot = Snapshot::alone(view(1, me.x, me.y, 10));
        snapshot.add_sense(wandering());
        let (decision, _) = b.decide(&mut TacticCtx {
            snapshot: &snapshot,
            fields: &mut NoFields,
            can_step: &can_step,
            blocks_shot: &nothing_blocks,
            blocks_burst: &|_| false,
            bounds: arena(),
            predict_at: &NoPredictAt,
            sees: &|_| true,
            rng: &mut rng,
        });
        assert_eq!(decision, Decision::Wait, "the only open cell is through a corner, so there is nowhere to drift");
    }

    #[test]
    fn a_roamer_drifts_only_within_its_reach() {
        let at = Point::new(10, 10);
        let mut snapshot = Snapshot::alone(view(0, 12, 10, 10));
        snapshot.add_sense(Moving { movement: Movement::Roam { at, reach: 2 }, ground: None });
        let mut stepped = 0;
        for seed in 0..200 {
            if let Some(Decision::Step(to)) = idle_seeded(&snapshot, &[], 100, seed) {
                assert!(geometry::chebyshev(to, at) <= 2, "seed {seed} stepped out to {to:?}");
                stepped += 1;
            }
        }
        assert_eq!(stepped, 200, "and at chance 100 it always has somewhere to go");
        assert_eq!(Tactic::<u32>::named(&Idle { chance_pct: 100 }, &snapshot), "roam");
    }

    #[test]
    fn a_roamer_outside_its_area_walks_back_toward_it() {
        let mut snapshot = Snapshot::alone(view(0, 16, 10, 10));
        snapshot.add_sense(Moving { movement: Movement::Roam { at: Point::new(10, 10), reach: 2 }, ground: None });
        assert_eq!(idle(&snapshot, &[], 100), Some(Decision::Step(Point::new(15, 10))));
    }

    #[test]
    fn a_mind_with_no_movement_is_left_to_the_next_tactic() {
        let snapshot = Snapshot::alone(view(0, 6, 6, 10));
        assert_eq!(idle(&snapshot, &[], 100), None);
        assert_eq!(Tactic::<u32>::named(&Idle { chance_pct: 100 }, &snapshot), "idle");
    }

    #[test]
    fn a_drifter_that_does_not_roll_its_chance_waits() {
        let mut snapshot = Snapshot::alone(view(0, 6, 6, 10));
        snapshot.add_sense(wandering());
        assert_eq!(idle(&snapshot, &[], 0), Some(Decision::Wait));
    }

    #[test]
    fn a_roamer_drifts_only_onto_its_ground() {
        let me = Point::new(10, 10);
        let mut snapshot = Snapshot::alone(view(0, me.x, me.y, 10));
        let ground = ground_where(me, |p| p.x <= 10);
        snapshot.add_sense(Moving { movement: Movement::Roam { at: me, reach: 5 }, ground });
        for seed in 0..200 {
            let decision = idle_seeded(&snapshot, &[], 100, seed);
            let Some(Decision::Step(to)) = decision else { panic!("seed {seed} did not step: {decision:?}") };
            assert!(to.x <= 10, "seed {seed} stepped off its ground to {to:?}");
        }
    }

    #[test]
    fn a_roamer_off_its_ground_walks_back_toward_its_cell() {
        let me = Point::new(12, 10);
        let mut snapshot = Snapshot::alone(view(0, me.x, me.y, 10));
        let ground = ground_where(me, |p| p.x <= 11);
        snapshot.add_sense(Moving { movement: Movement::Roam { at: Point::new(10, 10), reach: 5 }, ground });
        assert_eq!(idle(&snapshot, &[], 100), Some(Decision::Step(Point::new(11, 10))));
    }

    #[test]
    fn a_wanderer_off_its_ground_steps_onto_ground_beside_it() {
        let me = Point::new(12, 10);
        let mut snapshot = Snapshot::alone(view(0, me.x, me.y, 10));
        let ground = ground_where(me, |p| p == Point::new(11, 10));
        snapshot.add_sense(Moving { movement: Movement::Wander, ground });
        for seed in 0..20 {
            assert_eq!(idle_seeded(&snapshot, &[], 100, seed), Some(Decision::Step(Point::new(11, 10))), "seed {seed}");
        }
    }

    #[test]
    fn movements_hold_where_they_say() {
        let at = Point::new(5, 5);
        assert!(Movement::Wander.holds(Point::new(-9, 99)));
        assert!(Movement::Hold(at).holds(at) && !Movement::Hold(at).holds(Point::new(5, 6)));
        let roam = Movement::Roam { at, reach: 2 };
        assert!(roam.holds(Point::new(7, 3)) && !roam.holds(Point::new(8, 5)));
        assert!(Movement::Wander.drifts() && roam.drifts() && !Movement::Hold(at).drifts());
    }

    #[test]
    fn ground_answers_for_the_nine_cells_and_nothing_beyond() {
        let ground = OnGround { here: true, beside: [false; 8] };
        assert!(ground.at(Point::ZERO));
        assert!(!ground.at(Point::new(1, 0)));
        let mut beside = [false; 8];
        beside[Direction::ALL[3].index()] = true;
        let ground = OnGround { here: false, beside };
        assert!(ground.at(Direction::ALL[3].offset()) && !ground.at(Point::ZERO));
        assert!(!ground.at(Point::new(2, 0)));
    }

    /// What [`WalkRounds`] decides for `snapshot` on open floor, with fields
    /// built over it and every open cell free but those `taken`.
    fn walk_rounds(snapshot: &Snapshot<u32>, taken: &[Point]) -> Option<Decision<u32>> {
        let r = TileRegistry::standard();
        let t = Terrain::filled(40, 40, r.expect("floor"));
        let view_t = t.view(&r);
        let can_step = |p: Point| view_t.is_walkable(p) && !taken.contains(&p);
        let mut fields = Given::over(&view_t);
        let mut rng = StdRng::seed_from_u64(1);
        WalkRounds.evaluate(&mut TacticCtx {
            snapshot,
            fields: &mut fields,
            can_step: &can_step,
            blocks_shot: &nothing_blocks,
            blocks_burst: &|_| false,
            bounds: arena(),
            predict_at: &NoPredictAt,
            sees: &|_| true,
            rng: &mut rng,
        })
    }

    fn on_rounds(me: Point, to: Point, ground: Option<OnGround>) -> Snapshot<u32> {
        let mut snapshot = Snapshot::alone(view(0, me.x, me.y, 10));
        snapshot.add_sense(OnRounds { to, ground });
        snapshot
    }

    #[test]
    fn walk_rounds_steps_toward_the_next_point_and_waits_on_it() {
        let (me, to) = (Point::new(5, 5), Point::new(9, 5));
        assert_eq!(walk_rounds(&on_rounds(me, to, None), &[]), Some(Decision::Step(Point::new(6, 5))));
        assert_eq!(walk_rounds(&on_rounds(to, to, None), &[]), Some(Decision::Wait), "standing on it");
        assert_eq!(Tactic::<u32>::name(&WalkRounds), "walk_rounds");
    }

    #[test]
    fn walk_rounds_leaves_the_turn_to_the_next_tactic_for_a_mind_on_no_rounds() {
        assert_eq!(walk_rounds(&Snapshot::alone(view(0, 5, 5, 10)), &[]), None);
    }

    /// The best step toward the point, the diagonal, is off its ground, so
    /// it takes the next best that is not.
    #[test]
    fn walk_rounds_steps_toward_the_next_point_only_onto_its_ground() {
        let me = Point::new(5, 5);
        let ground = ground_where(me, |p| p.y <= 5);
        assert_eq!(walk_rounds(&on_rounds(me, Point::new(9, 9), ground), &[]), Some(Decision::Step(Point::new(6, 5))));
    }

    /// With no step toward the point on its ground, it waits rather than
    /// leave it, or leave the turn to a tactic that might.
    #[test]
    fn walk_rounds_with_no_step_on_its_ground_waits() {
        let me = Point::new(5, 5);
        let ground = ground_where(me, |p| p == me);
        assert_eq!(walk_rounds(&on_rounds(me, Point::new(9, 9), ground), &[]), Some(Decision::Wait));
    }

    /// Hunting can take a mind off its ground; it walks back toward its
    /// point by whatever way leads there.
    #[test]
    fn walk_rounds_off_its_ground_walks_back_toward_the_next_point() {
        let me = Point::new(12, 10);
        let ground = ground_where(me, |p| p.x <= 10);
        assert_eq!(walk_rounds(&on_rounds(me, Point::new(8, 10), ground), &[]), Some(Decision::Step(Point::new(11, 10))));
    }

    /// Beside a point something else stands on it waits for it, as a
    /// holder does beside its cell, rather than sidestep round it.
    #[test]
    fn walk_rounds_beside_a_taken_point_waits_for_it() {
        let to = Point::new(6, 5);
        assert_eq!(walk_rounds(&on_rounds(Point::new(5, 5), to, None), &[to]), Some(Decision::Wait));
    }

    fn herding(from: Point) -> Snapshot<u32> {
        let mut snapshot = Snapshot::alone(view(0, from.x, from.y, 10));
        snapshot.add_sense(Herded { mates: vec![Point::new(20, 10), Point::new(20, 12)] });
        snapshot
    }

    #[test]
    fn a_herd_member_far_from_its_mates_closes_on_their_middle() {
        let snapshot = herding(Point::new(10, 11));
        assert_eq!(keep(Keep::herd(3, 1), &snapshot), Some(Decision::Step(Point::new(11, 11))));
        assert_eq!(Tactic::<u32>::name(&Keep::herd(3, 1)), "herd");
        assert_eq!(Tactic::<u32>::keeps_with(&Keep::herd(3, 1)), Some(Station::Herd));
        assert!(!Brain::<u32>::new().then(Keep::herd(3, 1)).keeps_with_allies());
    }

    /// [`Given`], noting which fields a tactic asks for: the whole one, or
    /// a near one and toward or away from whom.
    struct Asked<'a> {
        given: Given<'a>,
        whole: u32,
        near: Vec<Vec<Point>>,
        within: Vec<Within>,
    }

    /// The goals of a field asked within a reach, and the reach.
    type Within = (Vec<Point>, i32);

    /// What a tactic decided, and the fields it asked for.
    struct Asks {
        decision: Option<Decision<u32>>,
        whole: u32,
        near: Vec<Vec<Point>>,
        within: Vec<Within>,
    }

    impl Fields for Asked<'_> {
        fn descents_toward(&mut self, goals: &[Point], from: Point) -> Vec<Point> {
            self.whole += 1;
            self.given.descents_toward(goals, from)
        }

        fn descents_away(&mut self, goals: &[Point], from: Point) -> Vec<Point> {
            self.whole += 1;
            self.given.descents_away(goals, from)
        }

        fn descents_toward_near(&mut self, goals: &[Point], from: Point, margin: i32) -> Vec<Point> {
            assert_eq!(margin, NEAR);
            self.near.push(goals.to_vec());
            self.given.descents_toward(goals, from)
        }

        fn descents_away_near(&mut self, goals: &[Point], from: Point, margin: i32) -> Vec<Point> {
            assert_eq!(margin, NEAR);
            self.near.push(goals.to_vec());
            self.given.descents_away(goals, from)
        }

        fn descents_away_within(&mut self, goals: &[Point], from: Point, radius: i32) -> Vec<Point> {
            self.within.push((goals.to_vec(), radius));
            self.given.descents_away(goals, from)
        }
    }

    /// What `tactic` decides for `snapshot` on open ground, with the fields
    /// it asked for: how many whole ones, and the goals of each near one.
    fn asking(tactic: &dyn Tactic<u32>, snapshot: &Snapshot<u32>) -> (Option<Decision<u32>>, u32, Vec<Vec<Point>>) {
        let asks = asking_within(tactic, snapshot);
        (asks.decision, asks.whole, asks.near)
    }

    /// As [`asking`], with the fields asked within a reach, and how far.
    fn asking_within(tactic: &dyn Tactic<u32>, snapshot: &Snapshot<u32>) -> Asks {
        let r = TileRegistry::standard();
        let t = Terrain::filled(40, 40, r.expect("floor"));
        let view_t = t.view(&r);
        let can_step = |p: Point| view_t.is_walkable(p);
        let mut fields = Asked { given: Given::over(&view_t), whole: 0, near: Vec::new(), within: Vec::new() };
        let mut rng = StdRng::seed_from_u64(1);
        let decision = tactic.evaluate(&mut TacticCtx {
            snapshot,
            fields: &mut fields,
            can_step: &can_step,
            blocks_shot: &nothing_blocks,
            blocks_burst: &|_| false,
            bounds: arena(),
            predict_at: &NoPredictAt,
            sees: &|_| true,
            rng: &mut rng,
        });
        Asks { decision, whole: fields.whole, near: fields.near, within: fields.within }
    }

    /// A hurt mind runs from its foe down a field flooded only over the
    /// ground within its flight's reach of it, never the whole one: the
    /// cells of a flight are chosen a step at a time, and a flood of every
    /// loaded cell each time the foe moved was most of a turn.
    #[test]
    fn a_fleer_runs_down_a_field_within_its_reach_and_never_the_whole_one() {
        let mut fleeing = Snapshot::alone(view(1, 10, 10, 1));
        fleeing.wits = Wits::ANIMAL;
        fleeing.enemies.push(view(2, 8, 10, 10));
        let flee = FleeWhenHurt::at(50);
        assert_eq!(flee.within, FleeWhenHurt::WITHIN);
        let Asks { decision: step, whole, near, within } = asking_within(&flee, &fleeing);
        assert!(matches!(step, Some(Decision::Step(p)) if p.x > 10), "away from the foe: {step:?}");
        assert_eq!((whole, near), (0, Vec::<Vec<Point>>::new()), "no whole field and no step-aside one");
        assert_eq!(within, vec![(vec![Point::new(8, 10)], FleeWhenHurt::WITHIN)], "one within its reach of it");
    }

    /// A herd's middle is a cell nobody else walks toward, so a member
    /// closes on it and backs off it by a field flooded round it alone; a
    /// follower's leader is somebody others walk toward too, whose field
    /// is the whole one they share.
    #[test]
    fn a_herd_member_keeps_its_herd_by_near_fields_and_a_follower_by_the_whole_one() {
        let middle = Point::new(20, 11);
        let (closing, whole, near) = asking(&Keep::herd(3, 1), &herding(Point::new(10, 11)));
        assert_eq!((closing, whole, near), (Some(Decision::Step(Point::new(11, 11))), 0, vec![vec![middle]]), "closing");
        let (backing, whole, near) = asking(&Keep::herd(3, 1), &herding(middle));
        assert!(matches!(backing, Some(Decision::Step(_))), "backing off the middle it stands on: {backing:?}");
        assert_eq!((whole, near), (0, vec![vec![middle]]), "backing off");

        let mut following = Snapshot::alone(view(1, 10, 10, 10));
        following.allies.push(view(3, 20, 10, 10));
        let (step, whole, near) = asking(&Keep::allies(3, 1), &following);
        assert_eq!((step, whole, near), (Some(Decision::Step(Point::new(11, 10))), 1, Vec::new()), "following");
    }

    /// A wary mind keeps away from the others by a near field, as a mind
    /// giving way does: the field away from a passer-by is one nobody else
    /// walks down, and a whole one flooded for each step backing off cost
    /// a turn among the herds several times what the herds cost without.
    #[test]
    fn keeping_away_from_the_others_backs_off_by_a_near_field() {
        let other = Point::new(13, 10);
        let mut wary = Snapshot::alone(view(1, 10, 10, 10));
        wary.others.push(view(2, other.x, other.y, 10));
        let (backing, whole, near) = asking(&Keep::away(Station::Others, 10).watching(), &wary);
        assert!(matches!(backing, Some(Decision::Step(p)) if geometry::chebyshev(p, other) > 3), "backing off: {backing:?}");
        assert_eq!((whole, near), (0, vec![vec![other]]));
    }

    /// A mind giving way steps by a near field away from those in its
    /// space and those near enough to lie in the field with them, and
    /// leaves out anyone further off, who would only widen it.
    #[test]
    fn giving_way_floods_near_and_from_only_those_close_enough_to_lie_in_the_field() {
        let mut crowded = Snapshot::alone(view(1, 20, 20, 10));
        for (id, x) in [(2, 21), (3, 21 + NEAR), (4, 22 + NEAR)] {
            crowded.others.push(view(id, x, 20, 10));
        }
        let (step, whole, near) = asking(&GiveWay { space: 1 }, &crowded);
        assert_eq!((whole, near), (0, vec![vec![Point::new(21, 20), Point::new(21 + NEAR, 20)]]));
        let Some(Decision::Step(step)) = step else { panic!("it gives way: {step:?}") };
        assert!(geometry::chebyshev(step, Point::new(21, 20)) > 1, "out of the space of the one beside it, to {step:?}");
    }

    #[test]
    fn a_herd_member_among_its_mates_leaves_the_turn_to_its_drift() {
        assert_eq!(keep(Keep::herd(3, 1), &herding(Point::new(19, 11))), None);
    }

    #[test]
    fn a_herd_member_with_no_mates_is_left_to_the_next_tactic() {
        let snapshot = Snapshot::alone(view(0, 10, 11, 10));
        assert_eq!(keep(Keep::herd(3, 1), &snapshot), None);
        let mut alone = Snapshot::alone(view(0, 10, 11, 10));
        alone.add_sense(Herded { mates: vec![] });
        assert_eq!(keep(Keep::herd(3, 1), &alone), None);
    }

    #[test]
    fn tactics_fire_in_priority_order() {
        let (t, r) = open();
        let view_t = t.view(&r);
        let can_step = |p: Point| view_t.is_walkable(p);
        let mut rng = StdRng::seed_from_u64(1);
        let b = brain();

        let mut adjacent = Snapshot::alone(view(1, 5, 5, 10));
        adjacent.enemies.push(view(2, 6, 5, 10));
        let (d, who) = b.decide(&mut TacticCtx {
            snapshot: &adjacent,
            fields: &mut NoFields,
            can_step: &can_step,
            blocks_shot: &nothing_blocks,
            blocks_burst: &|_| false,
            bounds: arena(),
            predict_at: &NoPredictAt,
            sees: &|_| true,
            rng: &mut rng,
        });
        assert_eq!((d, who), (Decision::Attack(2), Some("melee_adjacent")));

        let mut hurt = Snapshot::alone(view(1, 5, 5, 2));
        hurt.enemies.push(view(2, 8, 5, 10));
        let (d, who) = b.decide(&mut TacticCtx {
            snapshot: &hurt,
            fields: &mut NoFields,
            can_step: &can_step,
            blocks_shot: &nothing_blocks,
            blocks_burst: &|_| false,
            bounds: arena(),
            predict_at: &NoPredictAt,
            sees: &|_| true,
            rng: &mut rng,
        });
        assert_eq!((d, who), (Decision::Step(Point::new(4, 5)), Some("flee_when_hurt")));

        let mut far = Snapshot::alone(view(1, 5, 5, 10));
        far.enemies.push(view(2, 8, 5, 10));
        let mut fields = Given::over(&view_t);
        let (d, who) = b.decide(&mut TacticCtx {
            snapshot: &far,
            fields: &mut fields,
            can_step: &can_step,
            blocks_shot: &nothing_blocks,
            blocks_burst: &|_| false,
            bounds: arena(),
            predict_at: &NoPredictAt,
            sees: &|_| true,
            rng: &mut rng,
        });
        assert_eq!((d, who), (Decision::Step(Point::new(6, 5)), Some("hunt")));

        let mut alone = Snapshot::alone(view(1, 5, 5, 10));
        alone.add_sense(wandering());
        let (d, who) = b.decide(&mut TacticCtx {
            snapshot: &alone,
            fields: &mut NoFields,
            can_step: &can_step,
            blocks_shot: &nothing_blocks,
            blocks_burst: &|_| false,
            bounds: arena(),
            predict_at: &NoPredictAt,
            sees: &|_| true,
            rng: &mut rng,
        });
        assert!(matches!(d, Decision::Step(_)));
        assert_eq!(who, Some("wander"));
        assert_eq!(
            Brain::<u32>::new().decide(&mut TacticCtx {
                snapshot: &alone,
                fields: &mut NoFields,
                can_step: &can_step,
                blocks_shot: &nothing_blocks,
                blocks_burst: &|_| false,
                bounds: arena(),
                predict_at: &NoPredictAt,
                sees: &|_| true,
                rng: &mut rng
            }),
            (Decision::Wait, None)
        );
    }

    #[test]
    fn an_escape_map_beats_the_straight_line_away_and_blocked_steps_are_skipped() {
        let (t, r) = open();
        let view_t = t.view(&r);
        let mut hurt = Snapshot::alone(view(1, 5, 5, 1));
        hurt.enemies.push(view(2, 8, 5, 10));
        let blocked = |p: Point| p != Point::new(4, 5) && view_t.is_walkable(p);
        let mut rng = StdRng::seed_from_u64(1);
        let mut fields = Given::over(&view_t);
        let (d, _) = brain().decide(&mut TacticCtx {
            snapshot: &hurt,
            fields: &mut fields,
            can_step: &blocked,
            blocks_shot: &nothing_blocks,
            blocks_burst: &|_| false,
            bounds: arena(),
            predict_at: &NoPredictAt,
            sees: &|_| true,
            rng: &mut rng,
        });
        match d {
            Decision::Step(p) => {
                assert_ne!(p, Point::new(4, 5), "the blocked cell was skipped");
                assert!(geometry::chebyshev(p, Point::new(8, 5)) >= 3, "moved away: {p:?}");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn snapshots_sort_nearest_first_deterministically() {
        let mut s = Snapshot::alone(view(1, 5, 5, 10));
        s.enemies = vec![view(3, 9, 9, 10), view(2, 6, 4, 10), view(4, 4, 6, 10)];
        s.sort();
        assert_eq!(s.enemies.iter().map(|e| e.id).collect::<Vec<_>>(), vec![2, 4, 3]);
        assert_eq!(s.adjacent_enemies().count(), 2);
        assert_eq!(view(1, 0, 0, 3).hp_pct(), Some(30));
        assert_eq!(ActorView::at(9u32, Point::ZERO).hp_pct(), None, "no health, no percentage");
        assert!(!ActorView::at(9u32, Point::ZERO).is_hurt(), "and never hurt, so nothing mends it");
    }

    fn usable(raw: u32, aim: Aim, mode: atglyph_grid::TargetMode) -> UseView<u32> {
        UseView::ability(Id::from_raw(raw), Targeting { mode, aim, sight: true }, false)
    }

    /// A mind picks the aim that covers the most of what the ability
    /// wants, and refuses one that would catch its own side.
    #[test]
    fn a_mind_aims_an_ability_it_cannot_understand_by_what_it_would_cover() {
        let mut rng = StdRng::seed_from_u64(4);
        let can_step = |_: Point| true;
        let burst = usable(0, Aim::Foe, atglyph_grid::TargetMode::Ball { range: 8, radius: 1 });

        // Two enemies in a huddle at (6,5) and one loner at (3,8): the
        // huddle is worth more, and the tactic has no idea what a ball is.
        let mut many = Snapshot::alone(view(1, 0, 5, 10));
        many.enemies = vec![view(2, 3, 8, 10), view(3, 6, 5, 10), view(4, 6, 6, 10)];
        many.uses = vec![burst];
        many.sort();
        let mut ctx = TacticCtx {
            snapshot: &many,
            fields: &mut NoFields,
            can_step: &can_step,
            blocks_shot: &nothing_blocks,
            blocks_burst: &|_| false,
            bounds: arena(),
            predict_at: &NoPredictAt,
            sees: &|_| true,
            rng: &mut rng,
        };
        let decision = UseAbility::default().evaluate(&mut ctx);
        let Some(Decision::Ability { ability, aim }) = decision else { panic!("expected an ability, got {decision:?}") };
        assert_eq!(ability, Id::from_raw(0));
        assert!(aim == Point::new(6, 5) || aim == Point::new(6, 6), "it aimed at the huddle: {aim:?}");

        // A burst on the ground takes no sides: put an ally in the huddle
        // and the loner becomes the better shot. A foe-aimed burst passes
        // the ally by, which the next test pins.
        let mut mixed = Snapshot::alone(view(1, 0, 5, 10));
        mixed.uses = vec![usable(0, Aim::Ground, atglyph_grid::TargetMode::Ball { range: 8, radius: 1 })];
        mixed.allies = vec![view(9, 6, 6, 10)];
        mixed.enemies = vec![view(2, 3, 8, 10), view(3, 6, 5, 10)];
        let mut ctx = TacticCtx {
            snapshot: &mixed,
            fields: &mut NoFields,
            can_step: &can_step,
            blocks_shot: &nothing_blocks,
            blocks_burst: &|_| false,
            bounds: arena(),
            predict_at: &NoPredictAt,
            sees: &|_| true,
            rng: &mut rng,
        };
        let Some(Decision::Ability { aim, .. }) = UseAbility::default().evaluate(&mut ctx) else { panic!("expected an ability") };
        assert_eq!(aim, Point::new(3, 8), "one ally caught outweighs one enemy hit");
    }

    /// A ray runs through everyone on its line, so a mind that casts one
    /// counts a friend standing on it as harm, as it does one in a ground
    /// burst: with a friend in the line the lone foe off it is the better
    /// aim, and with none the pair on the line is.
    #[test]
    fn a_mind_casting_a_ray_weighs_the_friend_on_its_line_as_harm() {
        let mut rng = StdRng::seed_from_u64(4);
        let can_step = |_: Point| true;
        let aimed = |friend: bool, rng: &mut StdRng| {
            let mut s = Snapshot::alone(view(1, 0, 5, 10));
            s.enemies = vec![view(2, 4, 5, 10), view(3, 6, 5, 10), view(4, 3, 8, 10)];
            if friend {
                s.allies = vec![view(9, 2, 5, 10)];
            }
            s.uses = vec![usable(0, Aim::Anyone, atglyph_grid::TargetMode::Ray { range: 8 })];
            s.sort();
            let mut ctx = TacticCtx {
                snapshot: &s,
                fields: &mut NoFields,
                can_step: &can_step,
                blocks_shot: &|p: Point| [Point::new(2, 5), Point::new(4, 5), Point::new(6, 5)].contains(&p),
                blocks_burst: &|_| false,
                bounds: arena(),
                predict_at: &NoPredictAt,
                sees: &|_| true,
                rng,
            };
            UseAbility::default().evaluate(&mut ctx)
        };
        let Some(Decision::Ability { aim, .. }) = aimed(false, &mut rng) else { panic!("expected an ability") };
        assert!(aim == Point::new(4, 5) || aim == Point::new(6, 5), "the two foes on one line, though one stands in front of the other: {aim:?}");
        let Some(Decision::Ability { aim, .. }) = aimed(true, &mut rng) else { panic!("expected an ability") };
        assert_eq!(aim, Point::new(3, 8), "the friend on the line costs more than the second foe is worth");
    }

    /// A mind weighs a footprint by who the resolver would hit: a foe-aimed
    /// burst passes an ally by and costs nothing for it, and a spray aimed
    /// at allies is pointed at the hurt user itself.
    #[test]
    fn a_mind_scores_a_footprint_by_who_the_resolver_would_hit() {
        let mut rng = StdRng::seed_from_u64(4);
        let can_step = |_: Point| true;

        // Two enemies side by side with an ally tucked under each, and a
        // loner. A foe-aimed burst on the pair hits both and passes the
        // allies by, so the pair is worth twice the loner.
        let mut s = Snapshot::alone(view(1, 0, 5, 10));
        s.enemies = vec![view(2, 3, 8, 10), view(3, 6, 5, 10), view(4, 7, 5, 10)];
        s.allies = vec![view(8, 6, 6, 10), view(9, 7, 6, 10)];
        s.uses = vec![usable(0, Aim::Foe, atglyph_grid::TargetMode::Ball { range: 8, radius: 1 })];
        s.sort();
        let mut ctx = TacticCtx {
            snapshot: &s,
            fields: &mut NoFields,
            can_step: &can_step,
            blocks_shot: &nothing_blocks,
            blocks_burst: &|_| false,
            bounds: arena(),
            predict_at: &NoPredictAt,
            sees: &|_| true,
            rng: &mut rng,
        };
        let Some(Decision::Ability { aim, .. }) = UseAbility::default().evaluate(&mut ctx) else { panic!("expected an ability") };
        assert_ne!(aim, Point::new(3, 8), "the ally under the pair costs a foe-aimed burst nothing");

        // The same room with the burst on the ground: now the ally burns,
        // and the loner is the better shot.
        s.uses = vec![usable(0, Aim::Ground, atglyph_grid::TargetMode::Ball { range: 8, radius: 1 })];
        let mut ctx = TacticCtx {
            snapshot: &s,
            fields: &mut NoFields,
            can_step: &can_step,
            blocks_shot: &nothing_blocks,
            blocks_burst: &|_| false,
            bounds: arena(),
            predict_at: &NoPredictAt,
            sees: &|_| true,
            rng: &mut rng,
        };
        let Some(Decision::Ability { aim, .. }) = UseAbility::default().evaluate(&mut ctx) else { panic!("expected an ability") };
        assert_eq!(aim, Point::new(3, 8));

        // Hurt and alone, with a spray aimed at allies or the user: the one
        // ally in reach is itself.
        let mut hurt = Snapshot::alone(view(1, 0, 5, 4));
        hurt.uses = vec![usable(0, Aim::AllyOrSelf, atglyph_grid::TargetMode::Adjacent)];
        let mut ctx = TacticCtx {
            snapshot: &hurt,
            fields: &mut NoFields,
            can_step: &can_step,
            blocks_shot: &nothing_blocks,
            blocks_burst: &|_| false,
            bounds: arena(),
            predict_at: &NoPredictAt,
            sees: &|_| true,
            rng: &mut rng,
        };
        assert_eq!(UseAbility::default().evaluate(&mut ctx), Some(Decision::Ability { ability: Id::from_raw(0), aim: Point::new(0, 5) }));

        // Aimed at allies alone, the user is no fallback.
        hurt.uses = vec![usable(0, Aim::Ally, atglyph_grid::TargetMode::Adjacent)];
        let mut ctx = TacticCtx {
            snapshot: &hurt,
            fields: &mut NoFields,
            can_step: &can_step,
            blocks_shot: &nothing_blocks,
            blocks_burst: &|_| false,
            bounds: arena(),
            predict_at: &NoPredictAt,
            sees: &|_| true,
            rng: &mut rng,
        };
        assert_eq!(UseAbility::default().evaluate(&mut ctx), None, "a spray for allies alone does not mend its user");

        // Whole again, there is nothing to mend.
        let mut whole = Snapshot::alone(view(1, 0, 5, 10));
        whole.uses = vec![usable(0, Aim::AllyOrSelf, atglyph_grid::TargetMode::Adjacent)];
        let mut ctx = TacticCtx {
            snapshot: &whole,
            fields: &mut NoFields,
            can_step: &can_step,
            blocks_shot: &nothing_blocks,
            blocks_burst: &|_| false,
            bounds: arena(),
            predict_at: &NoPredictAt,
            sees: &|_| true,
            rng: &mut rng,
        };
        assert_eq!(UseAbility::default().evaluate(&mut ctx), None);
    }

    /// Nothing worth hitting, nothing to use: the next tactic gets its
    /// turn rather than the actor burning one on an empty patch of floor.
    #[test]
    fn an_ability_with_nothing_under_it_lets_the_next_tactic_decide() {
        let mut rng = StdRng::seed_from_u64(4);
        let can_step = |_: Point| true;
        let mut alone = Snapshot::alone(view(1, 0, 5, 10));
        alone.uses = vec![usable(0, Aim::Foe, atglyph_grid::TargetMode::Bolt { range: 6 })];
        let mut ctx = TacticCtx {
            snapshot: &alone,
            fields: &mut NoFields,
            can_step: &can_step,
            blocks_shot: &nothing_blocks,
            blocks_burst: &|_| false,
            bounds: arena(),
            predict_at: &NoPredictAt,
            sees: &|_| true,
            rng: &mut rng,
        };
        assert_eq!(UseAbility::default().evaluate(&mut ctx), None, "no enemies, no aim");

        // A wall between: the bolt stops short, so it covers nothing.
        let mut walled = Snapshot::alone(view(1, 0, 5, 10));
        walled.enemies = vec![view(2, 5, 5, 10)];
        walled.uses = vec![usable(0, Aim::Foe, atglyph_grid::TargetMode::Bolt { range: 6 })];
        let wall = |p: Point| p == Point::new(2, 5);
        let mut ctx = TacticCtx {
            snapshot: &walled,
            fields: &mut NoFields,
            can_step: &can_step,
            blocks_shot: &wall,
            blocks_burst: &|_| false,
            bounds: arena(),
            predict_at: &NoPredictAt,
            sees: &|_| true,
            rng: &mut rng,
        };
        assert_eq!(UseAbility::default().evaluate(&mut ctx), None, "the wall is in the way");
    }

    /// What ability `raw` would do to `on`: one certain effect, `target`
    /// to it and `user` to the caster.
    fn foresee(raw: u32, on: u32, target: Impact, user: Impact) -> Prediction<u32> {
        Prediction {
            key: UseKey::Ability(Id::from_raw(raw)),
            on,
            effects: vec![Expected { chance: 100, outcome: Prospect { on_target: target, on_user: user } }],
        }
    }

    /// What `tactic` chooses over `snapshot`, nothing in the way.
    fn choose(tactic: &UseAbility, snapshot: &Snapshot<u32>) -> Option<Decision<u32>> {
        let mut rng = StdRng::seed_from_u64(7);
        tactic.evaluate(&mut TacticCtx {
            snapshot,
            fields: &mut NoFields,
            can_step: &|_| true,
            blocks_shot: &nothing_blocks,
            blocks_burst: &|_| false,
            bounds: arena(),
            predict_at: &NoPredictAt,
            sees: &|_| true,
            rng: &mut rng,
        })
    }

    fn bolt(raw: u32, aim: Aim) -> UseView<u32> {
        usable(raw, aim, atglyph_grid::TargetMode::Bolt { range: 8 })
    }

    /// A bolt that would mend the foe it strikes is never loosed at it,
    /// however much the foe is what a foe-aimed bolt is for; one that would
    /// hurt it is.
    #[test]
    fn a_use_that_would_heal_a_foe_is_never_made_at_it() {
        let mut s = Snapshot::alone(view(1, 0, 5, 10));
        s.enemies = vec![view(2, 4, 5, 6)];
        s.uses = vec![bolt(0, Aim::Foe)];
        s.predicted = vec![foresee(0, 2, Impact::Heal(500), Impact::Nothing)];
        assert_eq!(choose(&UseAbility::default(), &s), None, "it would mend the foe");
        s.predicted = vec![foresee(0, 2, Impact::Damage(500), Impact::Nothing)];
        assert_eq!(choose(&UseAbility::default(), &s), Some(Decision::Ability { ability: Id::from_raw(0), aim: Point::new(4, 5) }));
    }

    /// A use aimed at anyone goes where its outcome is worth most: at a
    /// foe it would hurt, else at a friend it would help, and nowhere when
    /// every aim would cost more than it gains.
    #[test]
    fn a_use_aimed_at_anyone_goes_where_it_scores_best() {
        let mut s = Snapshot::alone(view(1, 0, 5, 10));
        s.enemies = vec![view(2, 4, 5, 10)];
        s.allies = vec![view(3, 0, 8, 3)];
        s.uses = vec![bolt(0, Aim::Anyone)];
        // A drain: what it takes from a target that is hurt by it the user
        // gains, and what it gives a target that absorbs it the user pays.
        let (hurt, absorbing) = ((Impact::Damage(700), Impact::Heal(700)), (Impact::Heal(700), Impact::Damage(700)));
        s.predicted = vec![foresee(0, 2, hurt.0, hurt.1), foresee(0, 3, absorbing.0, absorbing.1)];
        let at = |s: &Snapshot<u32>| match choose(&UseAbility::default(), s) {
            Some(Decision::Ability { aim, .. }) => Some(aim),
            _ => None,
        };
        assert_eq!(at(&s), Some(Point::new(4, 5)), "the foe it hurts");
        s.predicted = vec![foresee(0, 2, absorbing.0, absorbing.1), foresee(0, 3, absorbing.0, absorbing.1)];
        assert_eq!(at(&s), Some(Point::new(0, 8)), "the foe would be healed: the hurt friend that absorbs it is better");
        s.allies = vec![view(3, 0, 8, 10)];
        assert_eq!(at(&s), None, "and a friend at full health gains nothing for what the caster pays");
    }

    /// The caster's own share of a drain is worth more the more it is
    /// hurt: unhurt, the harder bolt; badly hurt, the drain.
    #[test]
    fn a_hurt_caster_values_healing_itself_more() {
        let mut s = Snapshot::alone(view(1, 0, 5, 10));
        s.enemies = vec![view(2, 4, 5, 10)];
        s.uses = vec![bolt(0, Aim::Foe), bolt(1, Aim::Foe)];
        s.predicted = vec![foresee(0, 2, Impact::Damage(500), Impact::Nothing), foresee(1, 2, Impact::Damage(400), Impact::Heal(400))];
        let which = |s: &Snapshot<u32>| match choose(&UseAbility::default(), s) {
            Some(Decision::Ability { ability, .. }) => Some(ability.index()),
            _ => None,
        };
        assert_eq!(which(&s), Some(0), "unhurt, the bolt");
        s.me = view(1, 0, 5, 2);
        assert_eq!(which(&s), Some(1), "hurt, the drain");
    }

    /// Outcomes nobody could foresee are weighed by the footprint, as
    /// they always were: a burst still goes at the huddle.
    #[test]
    fn unknown_outcomes_choose_as_before() {
        let burst = usable(0, Aim::Foe, atglyph_grid::TargetMode::Ball { range: 8, radius: 1 });
        let mut s = Snapshot::alone(view(1, 0, 5, 10));
        s.enemies = vec![view(2, 3, 8, 10), view(3, 6, 5, 10), view(4, 6, 6, 10)];
        s.uses = vec![burst];
        s.sort();
        let before = choose(&UseAbility::default(), &s);
        assert!(matches!(before, Some(Decision::Ability { aim, .. }) if aim == Point::new(6, 5) || aim == Point::new(6, 6)), "{before:?}");
        s.predicted = [2, 3, 4].map(|on| foresee(0, on, Impact::Unknown, Impact::Unknown)).to_vec();
        assert_eq!(choose(&UseAbility::default(), &s), before, "said to be unknown, the same as said nothing");
    }

    /// Two abilities worth the same, at two foes worth the same: the first
    /// ability, at the nearest foe, however the foes were listed.
    #[test]
    fn equal_scores_break_by_ability_then_aim() {
        let mut s = Snapshot::alone(view(1, 0, 5, 10));
        s.enemies = vec![view(3, 0, 9, 10), view(2, 3, 5, 10)];
        s.uses = vec![bolt(0, Aim::Foe), bolt(1, Aim::Foe)];
        s.predicted = [(0, 2), (0, 3), (1, 2), (1, 3)].map(|(a, on)| foresee(a, on, Impact::Damage(500), Impact::Nothing)).to_vec();
        s.sort();
        let first = choose(&UseAbility::default(), &s);
        assert_eq!(first, Some(Decision::Ability { ability: Id::from_raw(0), aim: Point::new(3, 5) }));
        s.enemies.reverse();
        s.sort();
        assert_eq!(choose(&UseAbility::default(), &s), first, "the same, listed the other way round");
    }

    /// An ability aimed at allies that would give one a boon it lacks is
    /// worth pointing at that ally though it is not hurt, and never at one
    /// that holds the boon or is immune to it.
    #[test]
    fn a_mind_casts_a_boon_on_an_ally_who_is_not_hurt() {
        let mut s = Snapshot::alone(view(1, 0, 5, 10));
        s.enemies = vec![view(2, 9, 5, 10)];
        s.allies = vec![view(3, 4, 5, 10)];
        s.uses = vec![bolt(0, Aim::Ally)];
        s.predicted = vec![foresee(0, 3, Impact::Status { id: StatusId::from_raw(0), boon: true }, Impact::Nothing)];
        assert_eq!(choose(&UseAbility::default(), &s), Some(Decision::Ability { ability: Id::from_raw(0), aim: Point::new(4, 5) }));
    }

    /// What it would do nothing to is not worth a cast, and a heal is
    /// worth one only at the hurt.
    #[test]
    fn a_mind_never_casts_a_boon_on_an_ally_who_already_holds_it_or_is_immune() {
        let mut s = Snapshot::alone(view(1, 0, 5, 10));
        s.enemies = vec![view(2, 9, 5, 10)];
        s.allies = vec![view(3, 4, 5, 10)];
        s.uses = vec![bolt(0, Aim::Ally)];
        s.predicted = vec![foresee(0, 3, Impact::Nothing, Impact::Nothing)];
        assert_eq!(choose(&UseAbility::default(), &s), None, "holds it, or is immune");
    }

    /// A heal foresees nothing on a whole ally, so it goes to the hurt one.
    #[test]
    fn a_heal_is_still_worth_aiming_only_at_the_hurt() {
        let mut s = Snapshot::alone(view(1, 0, 5, 10));
        s.enemies = vec![view(2, 9, 5, 10)];
        s.allies = vec![view(3, 4, 5, 10), view(4, 0, 8, 3)];
        s.uses = vec![bolt(0, Aim::Ally)];
        s.predicted = vec![foresee(0, 3, Impact::Nothing, Impact::Nothing), foresee(0, 4, Impact::Heal(500), Impact::Nothing)];
        assert_eq!(choose(&UseAbility::default(), &s), Some(Decision::Ability { ability: Id::from_raw(0), aim: Point::new(0, 8) }));
        s.allies.pop();
        s.predicted.pop();
        assert_eq!(choose(&UseAbility::default(), &s), None, "everyone whole");
    }

    /// An ability aimed at its user alone is used only with a foe in sight,
    /// foreseen or not, as it always was: a boon on itself with nobody about
    /// would be spent before the fight it was for.
    #[test]
    fn a_self_aimed_ability_waits_for_a_foe_in_sight_even_when_foreseen() {
        let mut s = Snapshot::alone(view(1, 0, 5, 10));
        s.uses = vec![usable(0, Aim::SelfOnly, atglyph_grid::TargetMode::Own)];
        s.predicted = vec![foresee(0, 1, Impact::Status { id: StatusId::from_raw(0), boon: true }, Impact::Nothing)];
        assert_eq!(choose(&UseAbility::default(), &s), None, "nobody about");
        s.enemies = vec![view(2, 4, 5, 10)];
        assert_eq!(choose(&UseAbility::default(), &s), Some(Decision::Ability { ability: Id::from_raw(0), aim: Point::new(0, 5) }), "a foe in sight");
    }

    /// A valuation of a game's own, given to the tactic, is what it scores
    /// by: one that prizes a status above any damage puts the status on.
    #[test]
    fn a_valuation_given_to_the_tactic_is_the_one_it_scores_by() {
        #[derive(Debug)]
        struct Statuses;
        impl Valuation for Statuses {
            fn damage(&self, h: i32, _: Party, _: &Recipient<'_>) -> i32 {
                h / 10
            }
            fn heal(&self, _: i32, _: Party, _: &Recipient<'_>) -> i32 {
                0
            }
            fn status(&self, _: StatusId, _: bool, _: Party, _: &Recipient<'_>) -> i32 {
                10_000
            }
            fn cleanse(&self, _: StatusId, _: bool, _: Party, _: &Recipient<'_>) -> i32 {
                0
            }
        }
        let mut s = Snapshot::alone(view(1, 0, 5, 10));
        s.enemies = vec![view(2, 4, 5, 10)];
        s.uses = vec![bolt(0, Aim::Foe), bolt(1, Aim::Foe)];
        let bane = Impact::Status { id: StatusId::from_raw(0), boon: false };
        s.predicted = vec![foresee(0, 2, Impact::Damage(900), Impact::Nothing), foresee(1, 2, bane, Impact::Nothing)];
        let which = |t: &UseAbility| match choose(t, &s) {
            Some(Decision::Ability { ability, .. }) => Some(ability.index()),
            _ => None,
        };
        assert_eq!(which(&UseAbility::default()), Some(0), "the engine's own: the heavy blow");
        assert_eq!(which(&UseAbility::default().valuing(std::sync::Arc::new(Statuses))), Some(1), "the game's: the status");
    }

    /// The ability a caster with `weights` would use over `s`.
    fn cast_with(weights: Option<CastWeights>, mut s: Snapshot<u32>) -> Option<usize> {
        if let Some(weights) = weights {
            s.me.cast_weights = weights;
        }
        match choose(&UseAbility::default(), &s) {
            Some(Decision::Ability { ability, .. }) => Some(ability.index()),
            _ => None,
        }
    }

    /// A caster that knows a boon for an ally and a bolt for a foe, with
    /// the bolt worth more than the boon, an unhurt ally and a foe in sight.
    fn boon_or_bolt() -> Snapshot<u32> {
        let mut s = Snapshot::alone(view(1, 0, 5, 10));
        s.enemies = vec![view(2, 4, 5, 10)];
        s.allies = vec![view(3, 0, 8, 10)];
        s.uses = vec![bolt(0, Aim::Ally), bolt(1, Aim::Foe)];
        let boon = Impact::Status { id: StatusId::from_raw(0), boon: true };
        s.predicted = vec![foresee(0, 3, boon, Impact::Nothing), foresee(1, 2, Impact::Damage(400), Impact::Nothing)];
        s
    }

    #[test]
    fn a_creature_weighted_toward_boons_buffs_an_ally_before_it_strikes() {
        assert_eq!(cast_with(None, boon_or_bolt()), Some(1), "unweighted, the bolt is worth more");
        assert_eq!(cast_with(Some(CastWeights { boon: 300, ..CastWeights::default() }), boon_or_bolt()), Some(0), "weighted, the boon");
        assert_eq!(cast_with(Some(CastWeights { boon: 120, ..CastWeights::default() }), boon_or_bolt()), Some(1), "a weight that does not tip it");
    }

    /// What the use of ability 0 landing on `cells` is foreseen to be
    /// worth over `s`, every cell steppable and no field to walk.
    fn foreseen_over(s: &Snapshot<u32>, aim: Aim, cells: &[Point], values: &dyn Valuation) -> Option<i32> {
        foreseen_walking(s, aim, cells, values, &mut NoFields)
    }

    /// Fields that walk and find no way anywhere: every cell walled off
    /// from every other.
    struct NoWay;

    impl Fields for NoWay {
        fn descents_toward(&mut self, _: &[Point], _: Point) -> Vec<Point> {
            Vec::new()
        }

        fn descents_away(&mut self, _: &[Point], _: Point) -> Vec<Point> {
            Vec::new()
        }

        fn walks(&self) -> bool {
            true
        }
    }

    /// [`foreseen_over`], walking by `fields`.
    fn foreseen_walking(s: &Snapshot<u32>, aim: Aim, cells: &[Point], values: &dyn Valuation, fields: &mut dyn Fields) -> Option<i32> {
        let mut rng = StdRng::seed_from_u64(7);
        let mut ctx = TacticCtx {
            snapshot: s,
            fields,
            can_step: &|_| true,
            blocks_shot: &nothing_blocks,
            blocks_burst: &|_| false,
            bounds: arena(),
            predict_at: &NoPredictAt,
            sees: &|_| true,
            rng: &mut rng,
        };
        foreseen_worth(UseKey::Ability(Id::from_raw(0)), aim, cells, &mut ctx, values)
    }

    /// A foe carried off is scored by the cells it puts between the mind
    /// and its band, sent far off by whether the mind is running, and
    /// cells opened by whether they open its way.
    #[test]
    fn a_foreseen_move_is_scored_against_the_band() {
        let mut s = Snapshot::alone(view(1, 0, 5, 10));
        s.enemies = vec![view(2, 1, 5, 10)];
        let foe = [Point::new(1, 5)];
        s.predicted = vec![foresee(0, 2, Impact::Moves { to: Some(Point::new(4, 5)) }, Impact::Nothing)];
        s.wanted = Wanted::Within(Band { near: 3, far: 6 });
        assert_eq!(foreseen_over(&s, Aim::Foe, &foe, &StandardValuation), Some(2 * STEP_WORTH), "a keeper shoves its foe into its band");
        s.wanted = Wanted::Within(Band { near: 1, far: 1 });
        assert_eq!(foreseen_over(&s, Aim::Foe, &foe, &StandardValuation), Some(-3 * STEP_WORTH), "a brawler loses its reach, three cells of it");
        s.predicted = vec![foresee(0, 2, Impact::Moves { to: None }, Impact::Nothing)];
        assert_eq!(foreseen_over(&s, Aim::Foe, &foe, &StandardValuation), Some(0), "sent off while it wanted the fight");
        s.wanted = Wanted::Away;
        assert_eq!(foreseen_over(&s, Aim::Foe, &foe, &StandardValuation), Some(1000), "sent off while it runs: its health");
        let mut far = Snapshot::alone(view(1, 0, 5, 10));
        far.enemies = vec![view(2, 6, 5, 10)];
        far.wanted = Wanted::Within(Band { near: 1, far: 1 });
        far.predicted = vec![foresee(0, 2, Impact::Nothing, Impact::Opens { from: Point::new(1, 5), to: Point::new(5, 5) })];
        assert_eq!(foreseen_walking(&far, Aim::Foe, &[Point::new(6, 5)], &StandardValuation, &mut NoWay), Some(STATUS_WORTH), "a way opened to its band");
        assert_eq!(
            foreseen_over(&far, Aim::Foe, &[Point::new(6, 5)], &StandardValuation),
            Some(0),
            "and nothing by fields that do not walk, which say no way of every way"
        );
    }

    #[test]
    fn a_weight_never_scales_a_cost() {
        let mut s = Snapshot::alone(view(1, 0, 5, 10));
        s.enemies = vec![view(2, 4, 5, 10)];
        s.allies = vec![view(3, 4, 6, 10)];
        s.predicted = vec![foresee(0, 2, Impact::Damage(500), Impact::Nothing), foresee(0, 3, Impact::Damage(100), Impact::Nothing)];
        let score = |cells: &[Point], weights: CastWeights| {
            let values = Weighted::new(&StandardValuation, weights);
            foreseen_over(&s, Aim::Ground, cells, &values).unwrap()
        };
        let (foe, both) = ([Point::new(4, 5)], [Point::new(4, 5), Point::new(4, 6)]);
        let harsh = CastWeights { harm: 1000, ..CastWeights::default() };
        assert_eq!(score(&foe, harsh), 5000, "harm to a foe, ten times");
        assert_eq!(score(&both, harsh), 5000 - 150, "the friend caught costs its full weight, half again its damage");
        assert!(score(&both, harsh) < score(&foe, harsh));
    }

    #[test]
    fn an_extreme_weight_on_a_target_term_and_a_user_term_scores_without_overflow() {
        let mut s = Snapshot::alone(ActorView { health: Some(Vitals { current: 1, max: 10_000 }), ..view(1, 0, 5, 10) });
        s.enemies = vec![ActorView { health: Some(Vitals { current: 10_000, max: 10_000 }), ..view(2, 4, 5, 10) }];
        let hurt = Prospect { on_target: Impact::Damage(1_000_000), on_user: Impact::Heal(1_000_000) };
        s.predicted = vec![Prediction { key: UseKey::Ability(Id::from_raw(0)), on: 2, effects: vec![Expected { chance: 100, outcome: hurt }] }];
        s.me.cast_weights = CastWeights { harm: u32::MAX, mend_self: u32::MAX, mend_ally: u32::MAX, ..CastWeights::default() };
        let values = Weighted::new(&StandardValuation, s.me.cast_weights);
        let cells = [Point::new(4, 5)];
        let worth = foreseen_over(&s, Aim::Foe, &cells, &values).unwrap();
        assert_eq!(worth, i32::MAX, "two huge gains clamp high, never wrap to a cost");
    }

    #[test]
    fn weights_of_a_hundred_score_as_none() {
        let hundred = Some(CastWeights { harm: 100, mend_self: 100, mend_ally: 100, boon: 100, bane: 100 });
        assert_eq!(cast_with(hundred, boon_or_bolt()), cast_with(None, boon_or_bolt()));
        assert_eq!(CastWeights::default(), CastWeights { harm: 100, mend_self: 100, mend_ally: 100, boon: 100, bane: 100 });
        let who = ActorView { health: Some(Vitals { current: 3, max: 10 }), ..ActorView::at(1u32, Point::ZERO) };
        let weighed = Weighted::new(&StandardValuation, CastWeights::default());
        let id = StatusId::from_raw(0);
        for change in
            [Impact::Damage(500), Impact::Heal(500), Impact::Status { id, boon: true }, Impact::Status { id, boon: false }, Impact::Cleanse { id, boon: false }]
        {
            for to in [Party::Foe, Party::Ally, Party::Myself, Party::Neutral] {
                assert_eq!(weighed.worth(change, to, &who.recipient()), StandardValuation.worth(change, to, &who.recipient()));
            }
        }
    }

    fn missile(item: u32, range: i32) -> Missile<u32> {
        Missile { item, range, launched: false }
    }

    /// A thrower throws at what it reaches down a clear line, and leaves
    /// what is at its elbow to the blow above it in the brain.
    #[test]
    fn a_thrower_throws_down_a_clear_line_at_what_is_out_of_arms_reach() {
        let mut rng = StdRng::seed_from_u64(2);
        let can_step = |_: Point| true;
        let decide = |s: &Snapshot<u32>, blocks: &dyn Fn(Point) -> bool, rng: &mut StdRng| {
            ThrowAtRange::default().evaluate(&mut TacticCtx {
                snapshot: s,
                fields: &mut NoFields,
                can_step: &can_step,
                blocks_shot: blocks,
                blocks_burst: &|_| false,
                bounds: arena(),
                predict_at: &NoPredictAt,
                sees: &|_| true,
                rng,
            })
        };
        let mut s = Snapshot::alone(view(1, 0, 5, 10));
        s.missiles = vec![missile(40, 5)];
        s.enemies = vec![view(2, 4, 5, 10)];
        assert_eq!(decide(&s, &nothing_blocks, &mut rng), Some(Decision::Throw { item: 40, at: Point::new(4, 5) }));
        let wall = |p: Point| p == Point::new(2, 5);
        assert_eq!(decide(&s, &wall, &mut rng), None, "not through a wall");
        s.enemies = vec![view(2, 8, 5, 10)];
        assert_eq!(decide(&s, &nothing_blocks, &mut rng), None, "not past its reach");
        s.enemies = vec![view(2, 1, 5, 10)];
        assert_eq!(decide(&s, &nothing_blocks, &mut rng), None, "not at its elbow, where a blow is better");
        s.enemies = vec![view(2, 4, 5, 10)];
        s.wits = Wits::ANIMAL;
        assert_eq!(decide(&s, &nothing_blocks, &mut rng), None, "and never without the wits to throw");
    }

    /// A missile a worn launcher looses is reached for before a knife
    /// thrown by hand, wherever the two lie in the bag, and the knife is
    /// thrown at what lies past the bow's reach.
    #[test]
    fn a_launched_missile_goes_before_one_thrown_by_hand() {
        let can_step = |_: Point| true;
        let decide = |s: &Snapshot<u32>| {
            ThrowAtRange::default().evaluate(&mut TacticCtx {
                snapshot: s,
                fields: &mut NoFields,
                can_step: &can_step,
                blocks_shot: &nothing_blocks,
                blocks_burst: &|_| false,
                bounds: arena(),
                predict_at: &NoPredictAt,
                sees: &|_| true,
                rng: &mut StdRng::seed_from_u64(0),
            })
        };
        let mut s = Snapshot::alone(view(1, 0, 5, 10));
        s.enemies = vec![view(2, 4, 5, 10)];
        s.missiles = vec![missile(40, 5), Missile { item: 41, range: 10, launched: true }];
        assert_eq!(decide(&s), Some(Decision::Throw { item: 41, at: Point::new(4, 5) }), "the arrow, though the knife is first in the bag");
        s.missiles = vec![missile(40, 5), Missile { item: 41, range: 3, launched: true }];
        assert_eq!(decide(&s), Some(Decision::Throw { item: 40, at: Point::new(4, 5) }), "the knife, past the bow's reach");
    }

    /// A snapshot of a shooter alone at the origin with `reach`, facing one
    /// enemy at `enemy_at`.
    fn shooter_snapshot(reach: Option<i32>, enemy_at: Point) -> Snapshot<u32> {
        let mut s = Snapshot::alone(view(1, 0, 0, 10));
        s.reach = reach;
        s.enemies = vec![view(2, enemy_at.x, enemy_at.y, 10)];
        s
    }

    /// Evaluates `tactic` against `s`, with `blocks_shot` as the line of
    /// fire's predicate and room enough that no shape clips the arena.
    fn decide(tactic: &ShootAtRange, s: &Snapshot<u32>, blocks_shot: impl Fn(Point) -> bool) -> Option<Decision<u32>> {
        let can_step = |_: Point| true;
        let mut rng = StdRng::seed_from_u64(1);
        tactic.evaluate(&mut TacticCtx {
            snapshot: s,
            fields: &mut NoFields,
            can_step: &can_step,
            blocks_shot: &blocks_shot,
            blocks_burst: &|_| false,
            bounds: arena(),
            predict_at: &NoPredictAt,
            sees: &|_| true,
            rng: &mut rng,
        })
    }

    #[test]
    fn a_shooter_fires_down_a_clear_line_at_an_enemy_in_reach() {
        let s = shooter_snapshot(Some(5), Point::new(4, 0));
        let d = decide(&ShootAtRange::default(), &s, |_| false);
        assert!(matches!(d, Some(Decision::Attack(_))), "an enemy four off, reach five, clear: shoot");
    }

    #[test]
    fn a_shooter_holds_fire_when_the_line_is_blocked_the_enemy_is_out_of_reach_or_at_its_elbow() {
        // Each is its own reason to decline, and each must decline on its own.
        let blocked = decide(&ShootAtRange::default(), &shooter_snapshot(Some(5), Point::new(4, 0)), |p| p == Point::new(2, 0));
        let far = decide(&ShootAtRange::default(), &shooter_snapshot(Some(5), Point::new(7, 0)), |_| false);
        let close = decide(&ShootAtRange::default(), &shooter_snapshot(Some(5), Point::new(1, 0)), |_| false);
        let unarmed = decide(&ShootAtRange::default(), &shooter_snapshot(None, Point::new(4, 0)), |_| false);
        assert!(blocked.is_none(), "a wall in the way");
        assert!(far.is_none(), "seven off with a reach of five");
        assert!(close.is_none(), "adjacent is MeleeAdjacent's");
        assert!(unarmed.is_none(), "nothing to shoot with");
    }

    /// A scavenger walks round a wall to gear better than what it wears,
    /// puts it on where it lies, and leaves gear worse than its own alone.
    #[test]
    fn a_scavenger_fetches_better_gear_round_a_wall_and_puts_it_on_where_it_lies() {
        let (mut t, r) = open();
        for y in 3..=7 {
            t.set(Point::new(6, y), r.expect("wall"));
        }
        let view_t = t.view(&r);
        let can_step = |p: Point| view_t.is_walkable(p);
        let mut rng = StdRng::seed_from_u64(3);
        let blade = ItemView { id: 50, pos: Point::new(8, 5), throw_range: None, gain: Some(2), usable: false };
        let rag = ItemView { id: 51, pos: Point::new(4, 5), throw_range: None, gain: Some(-1), usable: false };
        let mut me = Point::new(5, 5);
        for turn in 0..16 {
            let mut s = Snapshot::alone(view(1, me.x, me.y, 10));
            s.items = vec![rag, blade];
            s.sort();
            let mut ctx = TacticCtx {
                snapshot: &s,
                fields: &mut NoFields,
                can_step: &can_step,
                blocks_shot: &nothing_blocks,
                blocks_burst: &|_| false,
                bounds: arena(),
                predict_at: &NoPredictAt,
                sees: &|_| true,
                rng: &mut rng,
            };
            let decision = Scavenge { reach: 5, uses: false }.evaluate(&mut ctx);
            match decision {
                Some(Decision::Step(to)) => {
                    assert!(view_t.is_walkable(to) && geometry::is_adjacent(me, to), "turn {turn}: a step from {me:?} to {to:?}");
                    me = to;
                }
                Some(Decision::EquipFromGround(id)) => {
                    assert_eq!((id, me), (50, blade.pos), "turn {turn}: put on the blade where it lay");
                    return;
                }
                other => panic!("turn {turn}: {other:?}"),
            }
        }
        panic!("never reached the blade, and stopped at {me:?}");
    }

    /// Something to throw is worth picking up while there is nothing in
    /// hand to throw, and only to a mind that would throw it.
    #[test]
    fn a_scavenger_takes_something_to_throw_only_while_it_has_nothing_to_throw() {
        let mut rng = StdRng::seed_from_u64(3);
        let can_step = |_: Point| true;
        let mut decide = |s: &Snapshot<u32>| {
            Scavenge { reach: 4, uses: false }.evaluate(&mut TacticCtx {
                snapshot: s,
                fields: &mut NoFields,
                can_step: &can_step,
                blocks_shot: &nothing_blocks,
                blocks_burst: &|_| false,
                bounds: arena(),
                predict_at: &NoPredictAt,
                sees: &|_| true,
                rng: &mut rng,
            })
        };
        let mut s = Snapshot::alone(view(1, 5, 5, 10));
        s.items = vec![ItemView { id: 60, pos: Point::new(5, 5), throw_range: Some(5), gain: None, usable: false }];
        assert_eq!(decide(&s), Some(Decision::PickUp), "underfoot, it is taken up");
        s.missiles = vec![missile(61, 5)];
        assert_eq!(decide(&s), None, "with one in hand, the next is left");
        s.missiles.clear();
        s.wits = Wits::ANIMAL;
        assert_eq!(decide(&s), None, "an animal has no use for it");
        s.wits = Wits::SAPIENT.without(Wits::THROWS);
        assert_eq!(decide(&s), None, "nor has a mind that will not throw it");
    }

    /// Decides what a scavenger of `reach` four does with `items` at `me`.
    fn scavenges(uses: bool, wits: Wits, me: Point, items: Vec<ItemView<u32>>) -> Option<Decision<u32>> {
        let mut rng = StdRng::seed_from_u64(3);
        let can_step = |_: Point| true;
        let mut s = Snapshot::alone(view(1, me.x, me.y, 10));
        s.wits = wits;
        s.items = items;
        Scavenge { reach: 4, uses }.evaluate(&mut TacticCtx {
            snapshot: &s,
            fields: &mut NoFields,
            can_step: &can_step,
            blocks_shot: &nothing_blocks,
            blocks_burst: &|_| false,
            bounds: arena(),
            predict_at: &NoPredictAt,
            sees: &|_| true,
            rng: &mut rng,
        })
    }

    fn usable_at(x: i32, y: i32) -> ItemView<u32> {
        ItemView { id: 70, pos: Point::new(x, y), throw_range: None, gain: None, usable: true }
    }

    /// A scavenger that uses things walks to a thing it could use, and
    /// takes it up where it lies.
    #[test]
    fn a_scavenger_that_uses_things_walks_to_a_usable_thing_in_reach() {
        let me = Point::new(5, 5);
        let walked = scavenges(true, Wits::SAPIENT, me, vec![usable_at(8, 5)]);
        assert!(matches!(walked, Some(Decision::Step(to)) if geometry::chebyshev(to, Point::new(8, 5)) == 2), "a step toward it, got {walked:?}");
        assert_eq!(scavenges(true, Wits::SAPIENT, me, vec![usable_at(5, 5)]), Some(Decision::PickUp), "underfoot, it is taken up");
        assert_eq!(scavenges(true, Wits::SAPIENT, me, vec![usable_at(12, 5)]), None, "out of reach it is left");
        let wits = Wits::MINDLESS.with(Wits::USES).with(Wits::PICKS_UP);
        assert_eq!(scavenges(true, wits, me, vec![usable_at(5, 5)]), Some(Decision::PickUp), "using and picking up are all it takes");
    }

    /// Without `uses` a scavenger leaves a usable thing lying, and so does
    /// one that cannot both pick up and use.
    #[test]
    fn a_scavenger_that_does_not_use_things_leaves_it_lying() {
        let me = Point::new(5, 5);
        assert_eq!(scavenges(false, Wits::SAPIENT, me, vec![usable_at(5, 5)]), None);
        assert_eq!(scavenges(false, Wits::SAPIENT, me, vec![usable_at(8, 5)]), None);
        assert_eq!(scavenges(true, Wits::SAPIENT.without(Wits::USES), me, vec![usable_at(5, 5)]), None, "no wits to use it");
        assert_eq!(scavenges(true, Wits::SAPIENT.without(Wits::PICKS_UP), me, vec![usable_at(5, 5)]), None, "no wits to take it");
    }

    /// A thing that is not `usable`, one left alone or one asking for
    /// another thing, is never wanted, however a scavenger uses things.
    #[test]
    fn a_thing_left_alone_or_that_asks_for_another_is_never_wanted() {
        let me = Point::new(5, 5);
        let not_usable = ItemView { usable: false, ..usable_at(5, 5) };
        assert_eq!(scavenges(true, Wits::SAPIENT, me, vec![not_usable]), None);
        assert_eq!(scavenges(true, Wits::SAPIENT, me, vec![ItemView { usable: false, ..usable_at(7, 5) }]), None, "nor is it walked to");
    }

    /// An actor with nothing to use never reaches for one.
    #[test]
    fn a_monster_with_no_abilities_never_offers_one() {
        let mut rng = StdRng::seed_from_u64(1);
        let can_step = |_: Point| true;
        let mut sees = Snapshot::alone(view(1, 0, 0, 10));
        sees.enemies = vec![view(2, 1, 0, 10)];
        let mut ctx = TacticCtx {
            snapshot: &sees,
            fields: &mut NoFields,
            can_step: &can_step,
            blocks_shot: &nothing_blocks,
            blocks_burst: &|_| false,
            bounds: arena(),
            predict_at: &NoPredictAt,
            sees: &|_| true,
            rng: &mut rng,
        };
        assert_eq!(UseAbility::default().evaluate(&mut ctx), None);
    }

    /// A station-keeper's answer for one actor at `me` and one enemy at `foe` on open
    /// floor, in sight or only remembered there, with `blocked` cells
    /// nobody can step on or shoot through.
    fn shadow_of(tactic: Keep, me: Point, foe: Point, blocked: &[Point], in_sight: bool) -> Option<Decision<u32>> {
        let (t, r) = open();
        let view_t = t.view(&r);
        let can_step = |p: Point| !blocked.contains(&p) && p != foe && view_t.is_walkable(p);
        let blocks_shot = |p: Point| blocked.contains(&p) || p == foe;
        let mut rng = StdRng::seed_from_u64(1);
        let mut fields = Given::over(&view_t);
        let mut s = Snapshot::alone(view(1, me.x, me.y, 10));
        if in_sight {
            s.enemies.push(view(2, foe.x, foe.y, 10));
        } else {
            s.last_known = Some(foe);
        }
        let mut ctx = TacticCtx {
            snapshot: &s,
            fields: &mut fields,
            can_step: &can_step,
            blocks_shot: &blocks_shot,
            blocks_burst: &|_| false,
            bounds: arena(),
            predict_at: &NoPredictAt,
            sees: &|_| true,
            rng: &mut rng,
        };
        tactic.evaluate(&mut ctx)
    }

    fn shadow(tactic: Keep, me: Point, foe: Point, blocked: &[Point]) -> Option<Decision<u32>> {
        shadow_of(tactic, me, foe, blocked, true)
    }

    /// A keeper's answer for one actor at `me` and one of the others at
    /// `other`, on open floor.
    fn keeping_from_other(tactic: Keep, me: Point, other: Point) -> Option<Decision<u32>> {
        let (t, r) = open();
        let view_t = t.view(&r);
        let can_step = |p: Point| p != other && view_t.is_walkable(p);
        let mut rng = StdRng::seed_from_u64(1);
        let mut fields = Given::over(&view_t);
        let mut s = Snapshot::alone(view(1, me.x, me.y, 10));
        s.others.push(view(2, other.x, other.y, 10));
        let mut ctx = TacticCtx {
            snapshot: &s,
            fields: &mut fields,
            can_step: &can_step,
            blocks_shot: &nothing_blocks,
            blocks_burst: &|_| false,
            bounds: arena(),
            predict_at: &NoPredictAt,
            sees: &|_| true,
            rng: &mut rng,
        };
        tactic.evaluate(&mut ctx)
    }

    #[test]
    fn keeping_away_backs_off_from_another_inside_the_distance() {
        let (me, other) = (Point::new(5, 5), Point::new(8, 5));
        match keeping_from_other(Keep::away(Station::Others, 10), me, other) {
            Some(Decision::Step(p)) => assert!(geometry::chebyshev(p, other) > 3, "stepped to {p:?}, which does not widen the gap"),
            got => panic!("expected a step, got {got:?}"),
        }
    }

    #[test]
    fn keeping_away_holds_outside_the_distance() {
        assert_eq!(keeping_from_other(Keep::away(Station::Others, 10), Point::new(0, 5), Point::new(10, 5)), None);
    }

    #[test]
    fn keeping_away_never_closes_in() {
        assert_eq!(keeping_from_other(Keep::away(Station::Others, 10), Point::new(0, 5), Point::new(40, 5)), None);
    }

    #[test]
    fn a_watching_keep_away_waits_at_or_beyond_its_distance_and_still_backs_off_inside_it() {
        let watching = Keep::away(Station::Others, 10).watching();
        assert_eq!(keeping_from_other(watching, Point::new(0, 5), Point::new(10, 5)), Some(Decision::Wait), "at its distance");
        assert_eq!(keeping_from_other(watching, Point::new(0, 5), Point::new(25, 5)), Some(Decision::Wait), "beyond it, still in sight");
        match keeping_from_other(watching, Point::new(5, 5), Point::new(8, 5)) {
            Some(Decision::Step(p)) => assert!(geometry::chebyshev(p, Point::new(8, 5)) > 3, "stepped to {p:?}, which does not widen the gap"),
            got => panic!("inside its distance it backs off, got {got:?}"),
        }
        assert_eq!(Tactic::<u32>::name(&watching), "keep_away", "watching is still keeping away");
    }

    #[test]
    fn a_watching_keep_waits_only_on_a_station_in_sight() {
        let (me, spot) = (Point::new(0, 5), Point::new(10, 5));
        assert_eq!(shadow_of(Keep::away(Station::Enemies, 6).watching(), me, spot, &[], true), Some(Decision::Wait), "an enemy in sight is watched");
        assert_eq!(shadow_of(Keep::away(Station::Enemies, 6).watching(), me, spot, &[], false), None, "a spot only remembered is not");
        assert_eq!(shadow_of(Keep::away(Station::Enemies, 6), me, spot, &[], true), None, "and a keep that does not watch leaves the turn on");
        let alone = Snapshot::<u32>::alone(view(1, 0, 5, 10));
        assert_eq!(keep(Keep::away(Station::Others, 10).watching(), &alone), None, "with nobody to keep away from, nothing to watch");
    }

    /// A keeper on ground of its own backs off only across that ground,
    /// as its idle steps keep to it, and watches only while it stands on
    /// it: off its ground it leaves the turn to `Idle`, which walks it back.
    #[test]
    fn keeping_away_never_backs_a_mind_off_its_ground_and_watches_only_on_it() {
        let (me, other) = (Point::new(10, 10), Point::new(13, 10));
        let mut wary = Snapshot::alone(view(1, me.x, me.y, 10));
        wary.others.push(view(2, other.x, other.y, 10));
        wary.add_sense(Moving { movement: Movement::Wander, ground: ground_where(me, |p| p.x >= 10) });
        match asking(&Keep::away(Station::Others, 10).watching(), &wary).0 {
            Some(Decision::Step(p)) => assert!(p.x >= 10 && geometry::chebyshev(p, other) >= 3, "stepped to {p:?}, off its ground or nearer"),
            got => panic!("expected a step along its ground, got {got:?}"),
        }
        let (far, beyond) = (Point::new(0, 10), Point::new(20, 10));
        let mut off = Snapshot::alone(view(1, far.x, far.y, 10));
        off.others.push(view(2, beyond.x, beyond.y, 10));
        off.add_sense(Moving { movement: Movement::Wander, ground: ground_where(far, |p| p.x >= 1) });
        assert_eq!(asking(&Keep::away(Station::Others, 10).watching(), &off).0, None, "off its ground it does not stand and watch");
        let mut on = Snapshot::alone(view(1, far.x, far.y, 10));
        on.others.push(view(2, beyond.x, beyond.y, 10));
        on.add_sense(Moving { movement: Movement::Wander, ground: ground_where(far, |_| true) });
        assert_eq!(asking(&Keep::away(Station::Others, 10).watching(), &on).0, Some(Decision::Wait), "on it, it does");
    }

    #[test]
    fn keeping_away_is_named_keep_away() {
        let away = Keep::away(Station::Others, 10);
        assert_eq!(Tactic::<u32>::name(&away), "keep_away");
        assert_eq!(Tactic::<u32>::name(&Keep::enemies(5, 3)), "shadow", "a keep that closes is named as before");
        assert_eq!(Tactic::<u32>::keeps_with(&away), Some(Station::Others));
    }

    /// Whether a shot from `from` reaches `to` past `blocked`.
    fn in_line(from: Point, to: Point, blocked: &[Point]) -> bool {
        clear_shot(from, to, geometry::chebyshev(from, to), arena(), |p| p != from && (blocked.contains(&p) || p == to))
    }

    /// Out of sight, a shadow keeps its distance from where the enemy was
    /// last seen as it would from the enemy, rather than leaving the next
    /// tactic to walk it back in; a mind without the wits to follow a
    /// trail has nothing to keep its distance from.
    #[test]
    fn a_shadow_that_has_lost_sight_keeps_its_distance_from_where_the_enemy_was_last_seen() {
        let keep = Keep::enemies(5, 3);
        let seen = Point::new(2, 5);
        let gap = |d: Option<Decision<u32>>| match d {
            Some(Decision::Step(p)) => geometry::chebyshev(p, seen),
            other => panic!("expected a step, got {other:?}"),
        };
        assert_eq!(gap(shadow_of(keep, Point::new(9, 5), seen, &[], false)), 6, "seven off the place, it closes a step");
        assert_eq!(gap(shadow_of(keep, Point::new(3, 5), seen, &[], false)), 2, "one off the place, it backs away");
        assert_eq!(shadow_of(keep, Point::new(6, 5), seen, &[], false), None, "four off is inside the band");
        let (t, r) = open();
        let view_t = t.view(&r);
        let can_step = |p: Point| view_t.is_walkable(p);
        let mut rng = StdRng::seed_from_u64(1);
        let mut s = Snapshot::alone(view(1, 3, 5, 10));
        s.last_known = Some(seen);
        s.wits = Wits::MINDLESS;
        let mut ctx = TacticCtx {
            snapshot: &s,
            fields: &mut NoFields,
            can_step: &can_step,
            blocks_shot: &nothing_blocks,
            blocks_burst: &|_| false,
            bounds: arena(),
            predict_at: &NoPredictAt,
            sees: &|_| true,
            rng: &mut rng,
        };
        assert_eq!(keep.evaluate(&mut ctx), None, "a mindless thing does not remember where");
    }

    /// The same tactic, the other station: a companion closes on the one it
    /// follows, gives way when crowded, and leaves the band between alone.
    ///
    /// Giving way is what the consolidation changed for allies: the old
    /// `Follow` stepped down a field away and took whatever it offered, and
    /// this never takes a step that brings it nearer, which is the rule the
    /// enemy-facing half always had.
    #[test]
    fn a_companion_closes_gives_way_when_crowded_and_never_gives_way_nearer() {
        let keep = Keep::allies(3, 2);
        let (t, r) = open();
        let view_t = t.view(&r);
        let can_step = |p: Point| view_t.is_walkable(p);
        let mut rng = StdRng::seed_from_u64(4);
        let mate = Point::new(5, 5);
        let decide = |me: Point, rng: &mut StdRng| {
            let mut snapshot = Snapshot::alone(view(1, me.x, me.y, 10));
            snapshot.allies.push(view(3, mate.x, mate.y, 10));
            let mut fields = Given::over(&view_t);
            let mut ctx = TacticCtx {
                snapshot: &snapshot,
                fields: &mut fields,
                can_step: &can_step,
                blocks_shot: &nothing_blocks,
                blocks_burst: &|_| false,
                bounds: arena(),
                predict_at: &NoPredictAt,
                sees: &|_| true,
                rng,
            };
            keep.evaluate(&mut ctx)
        };
        let gap = |d: Option<Decision<u32>>| match d {
            Some(Decision::Step(p)) => geometry::chebyshev(p, mate),
            other => panic!("expected a step, got {other:?}"),
        };

        assert_eq!(gap(decide(Point::new(10, 5), &mut rng)), 4, "five off, it closes a step");
        assert_eq!(gap(decide(Point::new(6, 5), &mut rng)), 2, "beside it, it gives way a step");
        for x in 7..=8 {
            assert_eq!(decide(Point::new(x, 5), &mut rng), None, "{} off is inside the band", x - 5);
        }

        let mut lonely = Snapshot::alone(view(1, 9, 5, 10));
        lonely.enemies.push(view(2, 5, 5, 10));
        let mut fields = Given::over(&view_t);
        let mut ctx = TacticCtx {
            snapshot: &lonely,
            fields: &mut fields,
            can_step: &can_step,
            blocks_shot: &nothing_blocks,
            blocks_burst: &|_| false,
            bounds: arena(),
            predict_at: &NoPredictAt,
            sees: &|_| true,
            rng: &mut rng,
        };
        assert_eq!(keep.evaluate(&mut ctx), None, "an enemy is not company: with no ally in sight there is nobody to follow");
    }

    /// What a follower at `me` decides with its leader where `led` says,
    /// or gone when it is `None`, and `allies` in sight, on open floor.
    fn follow(keep: Keep, me: Point, led: Option<Led>, allies: &[Point]) -> Option<Decision<u32>> {
        let (t, r) = open();
        let view_t = t.view(&r);
        let taken: Vec<Point> = allies.iter().copied().chain(led.map(|l| l.at)).collect();
        let can_step = |p: Point| !taken.contains(&p) && view_t.is_walkable(p);
        let mut s = Snapshot::alone(view(1, me.x, me.y, 10));
        s.allies = allies.iter().enumerate().map(|(i, p)| view(10 + i as u32, p.x, p.y, 10)).collect();
        s.sort();
        if let Some(led) = led {
            s.add_sense(led);
        }
        let mut fields = Given::over(&view_t);
        let mut rng = StdRng::seed_from_u64(1);
        let mut ctx = TacticCtx {
            snapshot: &s,
            fields: &mut fields,
            can_step: &can_step,
            blocks_shot: &nothing_blocks,
            blocks_burst: &|_| false,
            bounds: arena(),
            predict_at: &NoPredictAt,
            sees: &|_| true,
            rng: &mut rng,
        };
        keep.evaluate(&mut ctx)
    }

    /// A tactic that always steps to one cell, and says it keeps with its
    /// enemies, for what a wrapper passes on.
    struct StepTo(Point);

    impl Tactic<u32> for StepTo {
        fn name(&self) -> &'static str {
            "step_to"
        }
        fn evaluate(&self, _: &mut TacticCtx<'_, u32>) -> Option<Decision<u32>> {
            Some(Decision::Step(self.0))
        }
        fn keeps_with(&self) -> Option<Station> {
            Some(Station::Enemies)
        }
    }

    /// What `tactic` decides for a mind at the middle of open ground led,
    /// or not, by `led`.
    fn led_by(tactic: &dyn Tactic<u32>, led: Option<Led>) -> Option<Decision<u32>> {
        let (t, r) = open();
        let view_t = t.view(&r);
        let can_step = |p: Point| view_t.is_walkable(p);
        let mut s = Snapshot::alone(view(1, 6, 6, 10));
        if let Some(led) = led {
            s.add_sense(led);
        }
        let mut fields = Given::over(&view_t);
        let mut rng = StdRng::seed_from_u64(1);
        let mut ctx = TacticCtx {
            snapshot: &s,
            fields: &mut fields,
            can_step: &can_step,
            blocks_shot: &nothing_blocks,
            blocks_burst: &|_| false,
            bounds: arena(),
            predict_at: &NoPredictAt,
            sees: &|_| true,
            rng: &mut rng,
        };
        tactic.evaluate(&mut ctx)
    }

    /// A leash lets through a step that ends within its reach of the leader
    /// and holds back one that ends past it, passing the turn on; with no
    /// leader on the map every step goes through. It answers to its inner
    /// tactic's name and keeps the company it keeps.
    #[test]
    fn a_leashed_tactic_steps_only_within_its_reach_of_the_leader_and_anywhere_with_none() {
        let leashed = Leashed { inner: StepTo(Point::new(7, 6)), reach: 3 };
        let led = |x: i32| Some(Led { at: Point::new(x, 6), in_sight: true });
        assert_eq!(led_by(&leashed, led(4)), Some(Decision::Step(Point::new(7, 6))), "three from the leader is within reach");
        assert_eq!(led_by(&leashed, led(3)), None, "four is past it, and the turn passes on");
        assert_eq!(led_by(&leashed, None), Some(Decision::Step(Point::new(7, 6))), "with nobody to keep near, anywhere");
        assert_eq!((Tactic::<u32>::name(&leashed), Tactic::<u32>::keeps_with(&leashed)), ("step_to", Some(Station::Enemies)));
    }

    /// What `tactic` decides for a mind at `me` on open ground, hunting
    /// `quarry`, its ground told by `sense`.
    fn hunting(tactic: &dyn Tactic<u32>, me: Point, quarry: Point, sense: Option<GroundSense>) -> Option<Decision<u32>> {
        let r = TileRegistry::standard();
        let t = Terrain::filled(40, 40, r.expect("floor"));
        let view_t = t.view(&r);
        let can_step = |p: Point| view_t.is_walkable(p) && p != quarry;
        let mut s = Snapshot::alone(view(1, me.x, me.y, 10));
        s.enemies.push(view(2, quarry.x, quarry.y, 10));
        match sense {
            Some(GroundSense::Rounds(ground)) => s.add_sense(OnRounds { to: me, ground }),
            Some(GroundSense::Moves(ground)) => s.add_sense(Moving { movement: Movement::Hold(me), ground }),
            None => {}
        }
        let mut fields = Given::over(&view_t);
        let mut rng = StdRng::seed_from_u64(1);
        tactic.evaluate(&mut TacticCtx {
            snapshot: &s,
            fields: &mut fields,
            can_step: &can_step,
            blocks_shot: &nothing_blocks,
            blocks_burst: &|_| false,
            bounds: arena(),
            predict_at: &NoPredictAt,
            sees: &|_| true,
            rng: &mut rng,
        })
    }

    /// Which sense tells a mind its ground: walking rounds, or holding.
    #[derive(Clone, Copy)]
    enum GroundSense {
        Rounds(Option<OnGround>),
        Moves(Option<OnGround>),
    }

    /// A grounded hunter at the edge of its ground holds the line while its
    /// quarry stands past it, by either sense its ground comes in, and
    /// closes on it again once it is back on the ground.
    #[test]
    fn a_grounded_hunter_waits_at_its_edge_while_its_quarry_is_outside_and_closes_when_it_comes_back() {
        let me = Point::new(10, 10);
        let ground = ground_where(me, |p| p.x <= 10);
        for sense in [GroundSense::Rounds(ground), GroundSense::Moves(ground)] {
            assert_eq!(hunting(&Grounded(Hunt), me, Point::new(14, 10), Some(sense)), Some(Decision::Wait), "outside, it holds the line");
            assert_eq!(hunting(&Grounded(Hunt), me, Point::new(6, 10), Some(sense)), Some(Decision::Step(Point::new(9, 10))), "inside, it closes");
        }
        let at_edge = Point::new(11, 10);
        assert_eq!(
            hunting(&Grounded(MeleeAdjacent), me, at_edge, Some(GroundSense::Rounds(ground))),
            Some(Decision::Attack(2)),
            "a blow over the line is no step and goes through"
        );
        assert_eq!((Tactic::<u32>::name(&Grounded(Hunt)), Tactic::<u32>::keeps_with(&Grounded(Hunt))), ("hunt", Some(Station::Enemies)));
    }

    /// A hunter with no ground, by no sense or by a sense with none, hunts
    /// as it would unwrapped.
    #[test]
    fn an_ungrounded_hunter_hunts_as_it_would_unwrapped() {
        let (me, quarry) = (Point::new(10, 10), Point::new(14, 10));
        let unwrapped = hunting(&Hunt, me, quarry, None);
        assert_eq!(unwrapped, Some(Decision::Step(Point::new(11, 10))));
        for sense in [None, Some(GroundSense::Rounds(None)), Some(GroundSense::Moves(None))] {
            assert_eq!(hunting(&Grounded(Hunt), me, quarry, sense), unwrapped);
        }
    }

    /// A mind already off its ground, as a shove or a flight leaves one,
    /// may step back onto it, and leaves a step that keeps it off to the
    /// tactics after, which walk it home, rather than standing out there.
    #[test]
    fn a_grounded_hunter_off_its_ground_steps_back_on_and_leaves_any_other_step() {
        let me = Point::new(12, 10);
        let ground = ground_where(me, |p| p.x <= 11);
        let sense = Some(GroundSense::Rounds(ground));
        assert_eq!(hunting(&Grounded(Hunt), me, Point::new(8, 10), sense), Some(Decision::Step(Point::new(11, 10))), "back onto its ground");
        assert_eq!(hunting(&Grounded(Hunt), me, Point::new(16, 10), sense), None, "further off it, the turn passes on");
    }

    /// Out of sight, a wrapped tactic decides only while the leader is out
    /// of the mind's sight, and never for a mind that follows nobody.
    #[test]
    fn an_out_of_sight_tactic_decides_only_while_the_leader_is_unseen() {
        let behind = OutOfSight(StepTo(Point::new(7, 6)));
        let led = |in_sight: bool| Some(Led { at: Point::new(9, 6), in_sight });
        assert_eq!(led_by(&behind, led(true)), None, "in sight, it leaves the turn");
        assert_eq!(led_by(&behind, led(false)), Some(Decision::Step(Point::new(7, 6))), "out of sight, it decides");
        assert_eq!(led_by(&behind, None), None, "following nobody, nothing");
        assert_eq!((Tactic::<u32>::name(&behind), Tactic::<u32>::keeps_with(&behind)), ("step_to", Some(Station::Enemies)));
    }

    /// [`Given`], answering the walk as well, as the engine's fields do.
    struct Walked<'a>(Given<'a>);

    impl Fields for Walked<'_> {
        fn descents_toward(&mut self, goals: &[Point], from: Point) -> Vec<Point> {
            self.0.descents_toward(goals, from)
        }

        fn descents_away(&mut self, goals: &[Point], from: Point) -> Vec<Point> {
            self.0.descents_away(goals, from)
        }

        fn on_foot(&mut self, goals: &[Point], from: Point) -> Option<u32> {
            self.0.field(goals, false).value(from).and_then(|v| u32::try_from(v).ok())
        }
    }

    /// What a follower of `keep` at `me` decides with its leader in sight
    /// at `chief`, across a wall down column five with one gap, at its foot.
    fn across_a_wall(keep: Keep, me: Point, chief: Point) -> Option<Decision<u32>> {
        let r = TileRegistry::standard();
        let mut t = Terrain::filled(12, 12, r.expect("floor"));
        for y in 0..11 {
            t.set(Point::new(5, y), r.expect("wall"));
        }
        let view_t = t.view(&r);
        let can_step = |p: Point| p != chief && view_t.is_walkable(p);
        let mut s = Snapshot::alone(view(1, me.x, me.y, 10));
        s.add_sense(Led { at: chief, in_sight: true });
        let mut fields = Walked(Given::over(&view_t));
        let mut rng = StdRng::seed_from_u64(1);
        let mut ctx = TacticCtx {
            snapshot: &s,
            fields: &mut fields,
            can_step: &can_step,
            blocks_shot: &nothing_blocks,
            blocks_burst: &|_| false,
            bounds: arena(),
            predict_at: &NoPredictAt,
            sees: &|_| true,
            rng: &mut rng,
        };
        keep.evaluate(&mut ctx)
    }

    /// Kept on foot, a follower three cells from its leader across a wall
    /// sets off round it, since the walk is far longer than three; kept as
    /// the crow flies it stands, three being within three. And every step
    /// it takes on foot shortens the walk, out of the way the crow would go.
    #[test]
    fn a_follower_measuring_on_foot_sets_off_round_a_wall_the_crows_gap_would_have_it_wait_behind() {
        let (me, chief) = (Point::new(3, 5), Point::new(6, 5));
        assert_eq!(Keep::leader(3, 1).gap, Gap::OnFoot, "a follower measures on foot unless told otherwise");
        assert_eq!(Keep::enemies(3, 1).gap, Gap::Crow, "and a shadow as the crow flies");
        assert_eq!(across_a_wall(Keep::leader(3, 1).measured(Gap::Crow), me, chief), None, "as the crow flies it is near enough");
        let Some(Decision::Step(to)) = across_a_wall(Keep::leader(3, 1), me, chief) else { panic!("on foot it sets off") };
        assert!(geometry::chebyshev(to, me) == 1 && to.y > me.y, "toward the gap at the wall's foot: {to:?}");
        // And three cells off on open ground both measures agree it is near
        // enough.
        assert_eq!(across_a_wall(Keep::leader(3, 1), Point::new(9, 5), chief), None, "three straight steps is three");
    }

    /// On foot a diagonal stride is a step and two fifths, and a partial
    /// step counts whole, but beside the leader is one step off however it
    /// is stood: a follower kept within one rests diagonally beside it
    /// rather than shuffling to a side, and one three diagonal cells off,
    /// five steps, still sets off.
    #[test]
    fn a_follower_kept_within_one_on_foot_rests_diagonally_beside_its_leader() {
        let chief = Point::new(8, 5);
        assert_eq!(across_a_wall(Keep::leader(1, 1), Point::new(9, 6), chief), None, "a diagonal neighbour is one step off");
        assert_eq!(across_a_wall(Keep::leader(1, 1), Point::new(7, 4), chief), None, "whichever corner it stands at");
        assert!(matches!(across_a_wall(Keep::leader(3, 1), Point::new(11, 8), chief), Some(Decision::Step(_))), "three diagonal cells are five steps");
    }

    /// A follower keeps within its distances of its leader and of nobody
    /// else: from every cell of the floor, with a fellow standing beside
    /// it, it closes on a leader too far off, backs from one too near and
    /// leaves the band between alone, measured to the leader, and never
    /// with a step that undoes what it is doing, seen or not.
    #[test]
    fn a_follower_keeps_within_its_distances_of_its_leader_and_not_its_nearest_ally() {
        let keep = Keep::leader(3, 2);
        let chief = Point::new(6, 6);
        for in_sight in [true, false] {
            let led = Led { at: chief, in_sight };
            for y in 0..12 {
                for x in 0..12 {
                    let me = Point::new(x, y);
                    let fellow = if x < 11 { me.offset(1, 0) } else { me.offset(-1, 0) };
                    if me == chief || fellow == chief {
                        continue;
                    }
                    let gap = geometry::chebyshev(me, chief);
                    let decided = follow(keep, me, Some(led), &[fellow]);
                    match decided {
                        Some(Decision::Step(to)) if gap > 3 => assert!(geometry::chebyshev(to, chief) <= gap, "{me:?} closes on the leader: {to:?}"),
                        Some(Decision::Step(to)) if gap < 2 => assert!(geometry::chebyshev(to, chief) >= gap, "{me:?} gives way: {to:?}"),
                        None if gap < 2 => {}
                        None => assert!((2..=3).contains(&gap), "{me:?} at {gap} from its leader is inside its distances and waits on the next tactic"),
                        other => panic!("{me:?} at {gap} from its leader, the fellow beside it, decided {other:?}"),
                    }
                    if gap > 3 {
                        assert!(decided.is_some(), "{me:?} on open floor always has a way closer");
                    }
                }
            }
        }
        // The fellow beside it is nearest, and a station on allies would
        // be content; the leader is five off, so it goes.
        let (me, fellow) = (Point::new(1, 6), Point::new(2, 6));
        let led = Some(Led { at: chief, in_sight: true });
        assert_eq!(follow(Keep::allies(3, 1), me, led, &[fellow]), None, "kept on its allies, it stays by the fellow");
        let Some(Decision::Step(to)) = follow(Keep::leader(3, 1), me, led, &[fellow]) else { panic!("kept on its leader, it goes") };
        assert_eq!(geometry::chebyshev(to, chief), 4, "a step nearer the leader");
    }

    /// A band whose chief falls does not freeze: with no leader to follow,
    /// a follower keeps station on its allies as a pack does, and with
    /// neither leaves the turn to the next tactic.
    #[test]
    fn a_follower_whose_leader_is_gone_keeps_its_allies() {
        let keep = Keep::leader(3, 1);
        let mate = Point::new(10, 5);
        let gap = |d: Option<Decision<u32>>| match d {
            Some(Decision::Step(p)) => geometry::chebyshev(p, mate),
            other => panic!("expected a step, got {other:?}"),
        };
        assert_eq!(gap(follow(keep, Point::new(5, 5), None, &[mate])), 4, "five off its fellow, it closes a step");
        assert_eq!(
            follow(keep, Point::new(5, 5), None, &[mate]),
            follow(Keep::allies(3, 1), Point::new(5, 5), None, &[mate]),
            "as one kept on its allies would"
        );
        assert_eq!(follow(keep, Point::new(8, 5), None, &[mate]), None, "two off is inside its distances");
        assert_eq!(follow(keep, Point::new(5, 5), None, &[]), None, "alone, it leaves the turn to the next tactic");
    }

    /// A spotter closes on an enemy too far off, backs away from one too
    /// near, and in between leaves the turn to whatever comes after it.
    #[test]
    fn a_shadow_closes_on_a_far_enemy_backs_off_a_near_one_and_leaves_the_band_between_to_the_next_tactic() {
        let keep = Keep::enemies(5, 3);
        let foe = Point::new(2, 5);
        let gap = |d: Option<Decision<u32>>| match d {
            Some(Decision::Step(p)) => geometry::chebyshev(p, foe),
            other => panic!("expected a step, got {other:?}"),
        };
        assert_eq!(gap(shadow(keep, Point::new(9, 5), foe, &[])), 6, "seven off, it closes a step");
        assert_eq!(gap(shadow(keep, Point::new(3, 5), foe, &[])), 2, "one off, it backs a step away");
        for x in 5..=7 {
            assert_eq!(shadow(keep, Point::new(x, 5), foe, &[]), None, "{} off is inside the band", x - 2);
        }
        let mut alone = Snapshot::alone(view(1, 5, 5, 10));
        alone.allies.push(view(3, 9, 5, 10));
        let mut rng = StdRng::seed_from_u64(1);
        let can_step = |_: Point| true;
        let mut ctx = TacticCtx {
            snapshot: &alone,
            fields: &mut NoFields,
            can_step: &can_step,
            blocks_shot: &nothing_blocks,
            blocks_burst: &|_| false,
            bounds: arena(),
            predict_at: &NoPredictAt,
            sees: &|_| true,
            rng: &mut rng,
        };
        assert_eq!(keep.evaluate(&mut ctx), None, "with no enemy in sight there is nobody to shadow");
    }

    /// A wall at its back leaves only the steps along it, which hold the gap:
    /// the gaining keep leaves the turn to what it could use or strike with,
    /// where the plain one slides.
    #[test]
    fn a_gaining_keep_steps_only_where_it_gains_ground() {
        let (plain, gaining) = (Keep::enemies(6, 3), Keep::enemies(6, 3).gaining());
        let (me, foe) = (Point::new(5, 5), Point::new(6, 5));
        assert!(matches!(shadow(gaining, me, foe, &[]), Some(Decision::Step(_))));
        assert_eq!(shadow(gaining, me, foe, &[]), shadow(plain, me, foe, &[]), "in the open they step alike");
        let (me, foe) = (Point::new(0, 5), Point::new(1, 5));
        assert_eq!(shadow(gaining, me, foe, &[]), None, "the edge of the map at its back");
        let Some(Decision::Step(aside)) = shadow(plain, me, foe, &[]) else { panic!("the plain keep slides") };
        assert_eq!(geometry::chebyshev(aside, foe), 1, "along the edge, no farther off");
        let (me, far) = (Point::new(0, 5), Point::new(9, 5));
        assert!(matches!(shadow(gaining, me, far, &[]), Some(Decision::Step(_))), "a gap too wide is closed as ever");
        assert_eq!(shadow(gaining, me, far, &[]), shadow(plain, me, far, &[]));
        let watched = Point::new(4, 5);
        assert_eq!(shadow(gaining.watching(), me, watched, &[]), Some(Decision::Wait), "and the band is watched as ever");
    }

    /// Over a spread of places and cells taken, and with the enemy in
    /// sight or only remembered, a shadow's step never brings it nearer an
    /// enemy already inside `no_closer_than`, never takes it further from
    /// one already past `keep_within`, is always taken when a step that
    /// helps is there to take, and backs off within sight of an enemy it
    /// can see whenever a step away allows it.
    #[test]
    fn a_shadow_step_never_shortens_a_gap_it_is_backing_out_of_nor_lengthens_one_it_is_closing_over_a_range_of_seeds() {
        let tactic = Keep::enemies(5, 3);
        let around = |p: Point| Direction::ALL.into_iter().map(move |d| p + d.offset());
        for seed in 0..400u64 {
            let mut rng = StdRng::seed_from_u64(seed);
            let mut cell = || Point::new(rng.random_range(0..12), rng.random_range(0..12));
            let (me, foe) = (cell(), cell());
            let blocked: Vec<Point> = (0..6).map(|_| cell()).filter(|p| *p != me && *p != foe).collect();
            if me == foe {
                continue;
            }
            let (t, r) = open();
            let view_t = t.view(&r);
            let free = |p: Point| !blocked.contains(&p) && p != foe && view_t.is_walkable(p);
            let gap = geometry::chebyshev(me, foe);
            let in_sight = seed % 2 == 0;
            let decided = shadow_of(tactic, me, foe, &blocked, in_sight);
            let after = match decided {
                Some(Decision::Step(p)) => {
                    assert!(free(p) && geometry::chebyshev(me, p) == 1, "seed {seed}: {me:?} stepped to {p:?}, which is no step");
                    Some(geometry::chebyshev(p, foe))
                }
                None => None,
                other => panic!("seed {seed}: a shadow only steps or passes, not {other:?}"),
            };
            if gap > tactic.keep_within {
                if let Some(after) = after {
                    assert!(after <= gap, "seed {seed}: closing from {gap}, it stepped out to {after}");
                }
                let helps = around(me).any(|p| free(p) && geometry::chebyshev(p, foe) < gap);
                assert!(!helps || after.is_some(), "seed {seed}: {gap} off with a step toward to take at {me:?}, it passed");
            } else if gap < tactic.no_closer_than {
                if let Some(after) = after {
                    assert!(after >= gap, "seed {seed}: backing out from {gap}, it stepped in to {after}");
                }
                let helps = around(me).any(|p| free(p) && geometry::chebyshev(p, foe) > gap);
                assert!(!helps || after.is_some(), "seed {seed}: {gap} off with a step away to take at {me:?}, it passed");
                let watching = around(me).any(|p| free(p) && geometry::chebyshev(p, foe) > gap && in_line(p, foe, &blocked));
                if let (true, true, Some(Decision::Step(p))) = (in_sight, watching, decided) {
                    assert!(in_line(p, foe, &blocked), "seed {seed}: it backed out of sight to {p:?} with a step in sight to take");
                }
            } else {
                assert_eq!(decided, None, "seed {seed}: {gap} off is inside the band");
            }
        }
    }

    /// A hover waits while there is something to keep an eye on, an enemy
    /// in sight or where one was last seen, and otherwise lets the next
    /// tactic have the turn.
    #[test]
    fn a_hover_waits_while_it_has_something_to_watch_and_passes_when_it_has_nothing() {
        let mut rng = StdRng::seed_from_u64(1);
        let can_step = |_: Point| true;
        let mut decide = |s: &Snapshot<u32>| {
            Hover.evaluate(&mut TacticCtx {
                snapshot: s,
                fields: &mut NoFields,
                can_step: &can_step,
                blocks_shot: &nothing_blocks,
                blocks_burst: &|_| false,
                bounds: arena(),
                predict_at: &NoPredictAt,
                sees: &|_| true,
                rng: &mut rng,
            })
        };
        let mut watching = Snapshot::alone(view(1, 5, 5, 10));
        watching.enemies.push(view(2, 9, 5, 10));
        assert_eq!(decide(&watching), Some(Decision::Wait), "an enemy in sight");
        let mut remembering = Snapshot::alone(view(1, 5, 5, 10));
        remembering.last_known = Some(Point::new(9, 5));
        assert_eq!(decide(&remembering), Some(Decision::Wait), "where one was last seen");
        remembering.wits = Wits::MINDLESS;
        assert_eq!(decide(&remembering), None, "a mindless thing does not remember where");
        assert_eq!(decide(&Snapshot::alone(view(1, 5, 5, 10))), None, "nothing to watch");
    }

    fn carried(item: u32, targeting: Option<Targeting>, mends: bool) -> UseView<u32> {
        UseView::thing(item, targeting, mends)
    }

    /// A use pointed as `mode` at what `aim` wants, at a cell in sight.
    fn pointed(mode: atglyph_grid::TargetMode, aim: Aim) -> Option<crate::ability::Targeting> {
        Some(crate::ability::Targeting { mode, aim, sight: true })
    }

    /// What `tactic` decides over `s` in an open arena, where nothing stops
    /// a flight but what `blocks_shot` says.
    fn use_carried(tactic: UseCarried, s: &Snapshot<u32>, blocks_shot: &dyn Fn(Point) -> bool) -> Option<Decision<u32>> {
        use_carried_seeing(tactic, s, blocks_shot, &|_| true)
    }

    /// [`use_carried`], for a mind that sees only what `sees` says.
    fn use_carried_seeing(tactic: UseCarried, s: &Snapshot<u32>, blocks_shot: &dyn Fn(Point) -> bool, sees: &dyn Fn(Point) -> bool) -> Option<Decision<u32>> {
        let can_step = |_: Point| true;
        let mut rng = StdRng::seed_from_u64(3);
        tactic.evaluate(&mut TacticCtx {
            snapshot: s,
            fields: &mut NoFields,
            can_step: &can_step,
            blocks_shot,
            blocks_burst: &|_| false,
            bounds: arena(),
            predict_at: &NoPredictAt,
            sees,
            rng: &mut rng,
        })
    }

    /// A mind never points what it carries at a foe it does not see when
    /// the use wants its cell seen, since the resolver refuses that aim;
    /// one whose use needs no sight it still points there.
    #[test]
    fn a_mind_never_points_what_it_carries_at_a_cell_the_resolver_would_refuse_unseen() {
        let tactic = UseCarried::default();
        let mut s = Snapshot::alone(view(1, 0, 5, 10));
        s.enemies = vec![view(2, 4, 5, 10)];
        let bolt = atglyph_grid::TargetMode::Bolt { range: 6 };
        s.uses = vec![carried(40, pointed(bolt, Aim::Foe), false)];
        let blind = |p: Point| p != Point::new(4, 5);
        assert_eq!(use_carried_seeing(tactic, &s, &nothing_blocks, &blind), None, "not at a foe out of sight");
        s.uses = vec![carried(40, Some(crate::ability::Targeting { mode: bolt, aim: Aim::Foe, sight: false }), false)];
        assert_eq!(
            use_carried_seeing(tactic, &s, &nothing_blocks, &blind),
            Some(Decision::UseItemAt { item: 40, at: Point::new(4, 5) }),
            "unless it needs no sight"
        );
    }

    /// A mind hurt past its share uses what mends on itself, and not a
    /// moment before; what does not mend it keeps, however hurt it is.
    #[test]
    fn a_hurt_mind_uses_what_mends_once_hurt_past_its_share_and_not_before() {
        let tactic = UseCarried { mend_at_pct: 50, chance_pct: 100 };
        let mut s = Snapshot::alone(view(1, 0, 5, 6));
        s.uses = vec![carried(30, None, false), carried(31, None, true)];
        assert_eq!(use_carried(tactic, &s, &nothing_blocks), None, "at six in ten it is not hurt enough");
        s.me = view(1, 0, 5, 5);
        assert_eq!(use_carried(tactic, &s, &nothing_blocks), Some(Decision::UseItem(31)), "at half it mends, with what mends");
        assert_eq!(use_carried(UseCarried { chance_pct: 0, ..tactic }, &s, &nothing_blocks), Some(Decision::UseItem(31)), "whatever its chance of pointing");
        s.uses = vec![carried(30, None, false)];
        assert_eq!(use_carried(tactic, &s, &nothing_blocks), None, "and nothing else will do");
        s.me = ActorView::at(1, Point::new(0, 5));
        s.uses = vec![carried(31, None, true)];
        assert_eq!(use_carried(tactic, &s, &nothing_blocks), None, "nor is anything mended that has no health to see the wounds of");
    }

    /// A mind points a thing it carries as it points an ability: at a foe
    /// its footprint reaches down a clear line, at a hurt ally for what mends
    /// and is aimed at allies, and never at its own side for what is aimed
    /// at foes.
    #[test]
    fn a_mind_points_what_it_carries_where_an_ability_of_the_same_aim_would_be_pointed() {
        let tactic = UseCarried::default();
        let mut s = Snapshot::alone(view(1, 0, 5, 10));
        s.uses = vec![carried(40, pointed(atglyph_grid::TargetMode::Bolt { range: 6 }, Aim::Foe), false)];
        assert_eq!(use_carried(tactic, &s, &nothing_blocks), None, "nobody to point it at");
        s.enemies = vec![view(2, 4, 5, 10)];
        assert_eq!(use_carried(tactic, &s, &nothing_blocks), Some(Decision::UseItemAt { item: 40, at: Point::new(4, 5) }));
        assert_eq!(use_carried(UseCarried { chance_pct: 0, ..tactic }, &s, &nothing_blocks), None, "not on a turn its chance says no");
        let wall = |p: Point| p == Point::new(2, 5);
        assert_eq!(use_carried(tactic, &s, &wall), None, "not through a wall");
        s.enemies = vec![view(2, 8, 5, 10)];
        assert_eq!(use_carried(tactic, &s, &nothing_blocks), None, "not past its reach");
        s.enemies.clear();
        s.allies = vec![view(3, 4, 5, 4)];
        assert_eq!(use_carried(tactic, &s, &nothing_blocks), None, "never at its own side");
        s.uses = vec![carried(41, pointed(atglyph_grid::TargetMode::Bolt { range: 6 }, Aim::Ally), true)];
        assert_eq!(use_carried(tactic, &s, &nothing_blocks), Some(Decision::UseItemAt { item: 41, at: Point::new(4, 5) }), "but at a hurt ally");
        s.allies = vec![view(3, 4, 5, 10)];
        assert_eq!(use_carried(tactic, &s, &nothing_blocks), None, "and not at a whole one");
    }

    /// Only what is aimed at foes, or mends and is aimed at allies, is
    /// pointed: one aimed at anyone may help whoever it lands on, a wand that
    /// copies what it strikes among them, one aimed at the ground may carry
    /// its user there, and one aimed at allies that does not mend says
    /// nothing of what it does for them. A mind holding nothing else keeps
    /// it with a foe in reach and an ally hurt beside it.
    #[test]
    fn a_mind_points_nothing_it_carries_unless_its_aim_is_at_foes_or_it_mends_allies() {
        let bolt = atglyph_grid::TargetMode::Bolt { range: 6 };
        let mut s = Snapshot::alone(view(1, 0, 5, 10));
        s.enemies = vec![view(2, 4, 5, 10)];
        s.allies = vec![view(3, 0, 7, 4)];
        for (aim, mends) in [(Aim::Anyone, false), (Aim::Anyone, true), (Aim::Ground, false), (Aim::Ground, true), (Aim::Ally, false), (Aim::AllyOrSelf, false)]
        {
            s.uses = vec![carried(42, pointed(bolt, aim), mends)];
            assert_eq!(use_carried(UseCarried::default(), &s, &nothing_blocks), None, "{aim:?}, mends {mends}");
        }
        s.uses.push(carried(40, pointed(bolt, Aim::Foe), false));
        assert_eq!(
            use_carried(UseCarried::default(), &s, &nothing_blocks),
            Some(Decision::UseItemAt { item: 40, at: Point::new(4, 5) }),
            "but what is aimed at foes, it points"
        );
    }

    /// The resolver refuses a use whose flight stopped short of where it was
    /// pointed, so neither an ability nor a carried thing is pointed at a
    /// foe it would stop short of, even when the burst where it stopped
    /// would catch that foe.
    #[test]
    fn neither_an_ability_nor_a_carried_thing_is_pointed_where_its_flight_would_stop_short() {
        let ball = atglyph_grid::TargetMode::Ball { range: 3, radius: 2 };
        let mut s = Snapshot::alone(view(1, 0, 5, 10));
        s.uses = vec![usable(0, Aim::Foe, ball), carried(40, pointed(ball, Aim::Foe), false)];
        let ability = |s: &Snapshot<u32>| {
            let can_step = |_: Point| true;
            let mut rng = StdRng::seed_from_u64(4);
            UseAbility::default().evaluate(&mut TacticCtx {
                snapshot: s,
                fields: &mut NoFields,
                can_step: &can_step,
                blocks_shot: &nothing_blocks,
                blocks_burst: &|_| false,
                bounds: arena(),
                predict_at: &NoPredictAt,
                sees: &|_| true,
                rng: &mut rng,
            })
        };
        s.enemies = vec![view(2, 4, 5, 10)];
        assert_eq!(ability(&s), None, "four off, a ball reaching three bursts short of the foe it was pointed at");
        assert_eq!(use_carried(UseCarried::default(), &s, &nothing_blocks), None, "and a thing pointed the same way is refused the same way");
        s.enemies = vec![view(2, 3, 5, 10)];
        assert_eq!(ability(&s), Some(Decision::Ability { ability: Id::from_raw(0), aim: Point::new(3, 5) }));
        assert_eq!(use_carried(UseCarried::default(), &s, &nothing_blocks), Some(Decision::UseItemAt { item: 40, at: Point::new(3, 5) }));
    }

    /// What the use of thing `raw` would do to `on`: one certain effect.
    fn foresee_item(raw: u32, on: u32, target: Impact) -> Prediction<u32> {
        Prediction { key: UseKey::Item(raw), on, effects: vec![Expected { chance: 100, outcome: Prospect { on_target: target, on_user: Impact::Nothing } }] }
    }

    /// A mind that weighs what it carries points a rod at the foe its use
    /// would hurt, as `UseItemAt`.
    #[test]
    fn a_mind_using_what_it_carries_points_its_rod_at_a_foe() {
        let mut s = Snapshot::alone(view(1, 0, 5, 10));
        s.enemies = vec![view(2, 4, 5, 10)];
        s.uses = vec![carried(40, pointed(atglyph_grid::TargetMode::Bolt { range: 6 }, Aim::Foe), false)];
        s.predicted = vec![foresee_item(40, 2, Impact::Damage(500))];
        assert_eq!(choose(&UseAbility::default().with_carried(), &s), Some(Decision::UseItemAt { item: 40, at: Point::new(4, 5) }));
    }

    /// A hurt mind with a foe in sight drinks what mends it, a use on
    /// itself with no cell, as `UseItem`.
    #[test]
    fn a_mind_using_what_it_carries_mends_itself_with_a_self_use() {
        let mut s = Snapshot::alone(view(1, 0, 5, 4));
        s.enemies = vec![view(2, 4, 5, 10)];
        s.uses = vec![carried(31, None, true)];
        s.predicted = vec![foresee_item(31, 1, Impact::Heal(500))];
        assert_eq!(choose(&UseAbility::default().with_carried(), &s), Some(Decision::UseItem(31)));
    }

    /// An ability and a carried use are scored together: whichever is worth
    /// more is made, and the other when the worths are swapped.
    #[test]
    fn a_better_spell_wins_over_a_weaker_carried_use_and_the_reverse() {
        let mut s = Snapshot::alone(view(1, 0, 5, 10));
        s.enemies = vec![view(2, 4, 5, 10)];
        let bolt_mode = atglyph_grid::TargetMode::Bolt { range: 6 };
        s.uses = vec![usable(0, Aim::Foe, bolt_mode), carried(40, pointed(bolt_mode, Aim::Foe), false)];
        let tactic = UseAbility::default().with_carried();
        s.predicted = vec![foresee(0, 2, Impact::Damage(800), Impact::Nothing), foresee_item(40, 2, Impact::Damage(300))];
        assert_eq!(choose(&tactic, &s), Some(Decision::Ability { ability: Id::from_raw(0), aim: Point::new(4, 5) }), "the spell is worth more");
        s.predicted = vec![foresee(0, 2, Impact::Damage(300), Impact::Nothing), foresee_item(40, 2, Impact::Damage(800))];
        assert_eq!(choose(&tactic, &s), Some(Decision::UseItemAt { item: 40, at: Point::new(4, 5) }), "the rod is worth more");
        s.predicted = vec![foresee(0, 2, Impact::Damage(500), Impact::Nothing), foresee_item(40, 2, Impact::Damage(500))];
        assert_eq!(choose(&tactic, &s), Some(Decision::Ability { ability: Id::from_raw(0), aim: Point::new(4, 5) }), "a tie goes to the spell tried first");
    }

    /// The cells a use aimed at the ground reaching `range` tries over `s`
    /// past its actor cells, where whoever is in sight stops a flight and
    /// so do `walls`.
    fn ground_aims_over(s: &Snapshot<u32>, range: i32, walls: &[Point]) -> Vec<Point> {
        ground_aims_seeing(s, range, walls, None)
    }

    /// [`ground_aims_over`] for a use that wants its cell seen, by a mind
    /// seeing what `sees` says, when it is given; allies in sight are
    /// flown past, as a shot flies past whoever the mind spares.
    fn ground_aims_seeing(s: &Snapshot<u32>, range: i32, walls: &[Point], sees: Option<&dyn Fn(Point) -> bool>) -> Vec<Point> {
        let bodies: Vec<Point> = s.enemies.iter().chain(&s.others).map(|a| a.pos).collect();
        let blocks_shot = |p: Point| bodies.contains(&p) || walls.contains(&p);
        let blocks_burst = |p: Point| walls.contains(&p);
        let mut rng = StdRng::seed_from_u64(7);
        let ctx = TacticCtx {
            snapshot: s,
            fields: &mut NoFields,
            can_step: &|_| true,
            blocks_shot: &blocks_shot,
            blocks_burst: &blocks_burst,
            bounds: arena(),
            predict_at: &NoPredictAt,
            sees: sees.unwrap_or(&|_| true),
            rng: &mut rng,
        };
        ground_aims(atglyph_grid::TargetMode::Bolt { range }, sees.is_some(), &ctx)
    }

    /// A use that wants its cell seen is tried no farther along each line
    /// than the last cell its mind sees, which the resolver would refuse;
    /// one that needs no sight is tried as far as it reaches.
    #[test]
    fn a_ground_use_that_wants_its_cell_seen_stops_at_the_last_cell_seen() {
        let p = Point::new;
        let mut s = Snapshot::alone(view(1, 10, 10, 10));
        s.enemies = vec![view(2, 12, 10, 10)];
        let near = |c: Point| geometry::chebyshev(c, p(10, 10)) <= 3;
        assert_eq!(ground_aims_seeing(&s, 6, &[], Some(&near)), vec![p(11, 10), p(7, 10)], "three away, as far as it sees");
        let walled = |c: Point| near(c) && c != p(8, 10);
        assert_eq!(ground_aims_seeing(&s, 6, &[p(7, 10)], Some(&walled)), vec![p(11, 10), p(9, 10)], "a wall past what it sees is not aimed at");
        assert_eq!(ground_aims_over(&s, 6, &[]), vec![p(11, 10), p(4, 10)], "and as far as it reaches with no sight wanted");
    }

    /// A line toward a foe passes an ally a shot flies by, and never ends
    /// on it, so a blink lands short of a friend rather than on it.
    #[test]
    fn a_ground_use_never_ends_on_an_ally_it_flies_past() {
        let p = Point::new;
        let mut s = Snapshot::alone(view(1, 10, 10, 10));
        s.enemies = vec![view(2, 18, 10, 10)];
        s.allies = vec![view(3, 16, 10, 10)];
        assert_eq!(ground_aims_over(&s, 6, &[]), vec![p(15, 10), p(4, 10)]);
    }

    /// Toward each foe and then away from it, the nearest foe first: toward
    /// as far as its reach or short of the body, away as far as its reach,
    /// up to a wall, which is aimed at, or the edge of the map.
    #[test]
    fn a_ground_use_tries_toward_then_away_from_each_foe_nearest_first() {
        let p = Point::new;
        let mut s = Snapshot::alone(view(1, 10, 10, 10));
        s.enemies = vec![view(3, 10, 15, 10), view(2, 13, 10, 10)];
        assert_eq!(ground_aims_over(&s, 6, &[]), vec![p(12, 10), p(4, 10), p(10, 14), p(10, 4)]);
        assert_eq!(ground_aims_over(&s, 6, &[p(7, 10)]), vec![p(12, 10), p(7, 10), p(10, 14), p(10, 4)], "a wall behind is aimed at");
        let mut edge = Snapshot::alone(view(1, 2, 10, 10));
        edge.enemies = vec![view(2, 9, 10, 10)];
        assert_eq!(ground_aims_over(&edge, 6, &[]), vec![p(8, 10), p(0, 10)], "out of the body's reach, and clipped to the map");
        let mut beside = Snapshot::alone(view(1, 10, 10, 10));
        beside.enemies = vec![view(2, 11, 10, 10)];
        assert_eq!(ground_aims_over(&beside, 6, &[]), vec![p(4, 10)], "nothing toward a foe already beside it");
    }

    #[test]
    fn a_ground_use_with_no_foe_tries_toward_the_last_known_cell() {
        let p = Point::new;
        let mut s = Snapshot::alone(view(1, 10, 10, 10));
        s.last_known = Some(p(14, 14));
        assert_eq!(ground_aims_over(&s, 6, &[]), vec![p(14, 14), p(4, 4)]);
        s.last_known = None;
        assert_eq!(ground_aims_over(&s, 6, &[]), Vec::<Point>::new(), "and nothing with no foe to measure from");
    }

    /// A carried use aimed at its user alone but with a targeting of its
    /// own is chosen as `UseItemAt` at the user's own cell, since the
    /// resolver refuses `UseItem` for a pointed thing; one with no
    /// targeting is chosen as `UseItem`.
    #[test]
    fn a_self_aimed_carried_use_with_a_targeting_is_used_at_its_own_cell() {
        let mut s = Snapshot::alone(view(1, 10, 10, 10));
        s.enemies = vec![view(2, 14, 10, 10)];
        s.uses = vec![carried(40, pointed(atglyph_grid::TargetMode::Own, Aim::SelfOnly), false)];
        let tactic = UseAbility::default().with_carried();
        assert_eq!(choose(&tactic, &s), Some(Decision::UseItemAt { item: 40, at: Point::new(10, 10) }));
        s.uses = vec![carried(40, None, false)];
        assert_eq!(choose(&tactic, &s), Some(Decision::UseItem(40)));
    }

    /// A use that foresees nothing by its aim but that it leaves its user
    /// where it is: known, so its ground cells are tried.
    struct StaysPut;

    impl PredictAt<u32> for StaysPut {
        fn at(&self, _: UseKey<u32>, _: &atglyph_grid::Footprint) -> Vec<Expected> {
            vec![Expected { chance: 100, outcome: Prospect { on_target: Impact::Unknown, on_user: Impact::Nothing } }]
        }
    }

    /// A ground burst of harm whose aim foresees nothing of its user is
    /// pointed only where it always was, at the actors it could strike:
    /// with an ally behind the foe, at the foe itself, as before ground
    /// cells were tried, and never at the cell short of the foe that would
    /// spare the ally, which only a use foreseen by its aim is tried at.
    #[test]
    fn a_ground_burst_foreseen_by_nothing_of_its_aim_is_pointed_as_it_always_was() {
        let p = Point::new;
        let mut s = Snapshot::alone(view(1, 10, 10, 10));
        s.enemies = vec![view(2, 14, 10, 10)];
        s.allies = vec![view(3, 15, 10, 10)];
        let ball = atglyph_grid::TargetMode::Ball { range: 6, radius: 1 };
        s.uses = vec![usable(0, Aim::Ground, ball)];
        s.predicted = vec![foresee(0, 2, Impact::Damage(900), Impact::Nothing), foresee(0, 3, Impact::Damage(100), Impact::Nothing)];
        let decide = |predict_at: &dyn PredictAt<u32>| {
            let mut rng = StdRng::seed_from_u64(7);
            UseAbility::default().evaluate(&mut TacticCtx {
                snapshot: &s,
                fields: &mut NoFields,
                can_step: &|_| true,
                blocks_shot: &|q| q == p(14, 10) || q == p(15, 10),
                blocks_burst: &|_| false,
                bounds: arena(),
                predict_at,
                sees: &|_| true,
                rng: &mut rng,
            })
        };
        assert_eq!(decide(&NoPredictAt), Some(Decision::Ability { ability: Id::from_raw(0), aim: p(14, 10) }), "at the foe, as before");
        assert_eq!(decide(&StaysPut), Some(Decision::Ability { ability: Id::from_raw(0), aim: p(13, 10) }), "short of it, once its aim is foreseen");
    }

    /// A use that carries its user to where its flight lands.
    struct Blinks;

    impl PredictAt<u32> for Blinks {
        fn at(&self, _: UseKey<u32>, shape: &atglyph_grid::Footprint) -> Vec<Expected> {
            vec![Expected { chance: 100, outcome: Prospect { on_target: Impact::Unknown, on_user: Impact::Moves { to: shape.landing } } }]
        }
    }

    /// A use aimed at the ground is scored by where its aim carries its
    /// user, as the per-aim prediction says, against the band: a brawler
    /// out of reach blinks toward its foe, and knowing nothing per aim,
    /// it does not.
    #[test]
    fn a_ground_use_is_scored_by_where_its_aim_carries_its_user() {
        let mut s = Snapshot::alone(view(1, 10, 10, 10));
        s.enemies = vec![view(2, 18, 10, 10)];
        s.wanted = Wanted::Within(Band { near: 1, far: 1 });
        s.uses = vec![carried(40, pointed(atglyph_grid::TargetMode::Bolt { range: 6 }, Aim::Ground), false)];
        let decide = |predict_at: &dyn PredictAt<u32>, can_step: &dyn Fn(Point) -> bool| {
            let mut rng = StdRng::seed_from_u64(7);
            UseAbility::default().with_carried().evaluate(&mut TacticCtx {
                snapshot: &s,
                fields: &mut NoFields,
                can_step,
                blocks_shot: &nothing_blocks,
                blocks_burst: &|_| false,
                bounds: arena(),
                predict_at,
                sees: &|_| true,
                rng: &mut rng,
            })
        };
        assert_eq!(decide(&Blinks, &|_| true), Some(Decision::UseItemAt { item: 40, at: Point::new(16, 10) }), "six cells toward it");
        assert_eq!(decide(&NoPredictAt, &|_| true), None);
        assert_eq!(decide(&Blinks, &|p| p != Point::new(16, 10)), None, "never onto a cell it would not step on, a hazard or ground it cannot stand on");
    }

    /// A cornered mind's whole world: its snapshot, the walls round it, the
    /// cells it may not stand on though nothing stands there, and the cells
    /// the way over the ground offers it to back off by.
    struct Corner {
        snapshot: Snapshot<u32>,
        walls: Vec<Point>,
        refused: Vec<Point>,
        descents: Vec<Point>,
    }

    /// The bolt and the blink a cornered mind knows, by their raw ids.
    const BOLT: u32 = 0;
    const BLINK: u32 = 1;

    /// Clear of a foe beside it, and no farther than a bolt flies.
    const CLEAR: Band = Band { near: 2, far: 6 };

    /// Whether `p` is on the top or the left wall, whose corner is the
    /// mind's at (1, 1).
    fn edge(p: Point) -> bool {
        p.x <= 0 || p.y <= 0
    }

    impl Corner {
        /// A mind at `me` wanting [`CLEAR`] of `foes`, knowing a bolt worth
        /// nine points on the first of them and a blink of six cells.
        fn new(me: Point, foes: &[Point]) -> Self {
            let mut snapshot = Snapshot::alone(view(1, me.x, me.y, 10));
            snapshot.enemies = foes.iter().zip(2..).map(|(p, id)| view(id, p.x, p.y, 10)).collect();
            snapshot.sort();
            snapshot.wanted = Wanted::Within(CLEAR);
            let six = atglyph_grid::TargetMode::Bolt { range: 6 };
            snapshot.uses = vec![usable(BOLT, Aim::Foe, six), usable(BLINK, Aim::Ground, six)];
            snapshot.predicted = snapshot.enemies.iter().map(|e| foresee(BOLT, e.id, Impact::Damage(900), Impact::Nothing)).collect();
            let mut corner = Self { snapshot, walls: Vec::new(), refused: Vec::new(), descents: Vec::new() };
            corner.foresee_blinks();
            corner
        }

        /// Says of everyone about that a blink landing on them does them
        /// nothing, as the engine's own does: all it does is by its aim.
        fn foresee_blinks(&mut self) {
            let about: Vec<u32> = everyone_seen(&self.snapshot).map(|(actor, _, _)| actor.id).collect();
            self.snapshot.predicted.retain(|p| p.key != UseKey::Ability(Id::from_raw(BLINK)));
            self.snapshot.predicted.extend(about.into_iter().map(|id| foresee(BLINK, id, Impact::Nothing, Impact::Nothing)));
        }

        fn wall(&self, p: Point) -> bool {
            edge(p) || self.walls.contains(&p)
        }

        fn stood(&self, p: Point) -> bool {
            everyone_seen(&self.snapshot).any(|(actor, _, _)| actor.pos == p)
        }

        fn can_step(&self, p: Point) -> bool {
            !self.wall(p) && !self.stood(p) && !self.refused.contains(&p)
        }

        /// What `ask` answers of this mind's turn, allies flown past as a
        /// shot flies past whoever its mind spares.
        fn asked<T>(&self, predict_at: &dyn PredictAt<u32>, ask: impl FnOnce(&mut TacticCtx<'_, u32>) -> T) -> T {
            let s = &self.snapshot;
            let stops = |p: Point| self.wall(p) || s.enemies.iter().chain(&s.others).any(|a| a.pos == p);
            let mut rng = StdRng::seed_from_u64(7);
            ask(&mut TacticCtx {
                snapshot: s,
                fields: &mut WallCorners(self),
                can_step: &|p| self.can_step(p),
                blocks_shot: &stops,
                blocks_burst: &|p| self.wall(p),
                bounds: arena(),
                predict_at,
                sees: &|_| true,
                rng: &mut rng,
            })
        }

        /// What `tactic` chooses here.
        fn decide_by(&self, tactic: &UseAbility, predict_at: &dyn PredictAt<u32>) -> Option<Decision<u32>> {
            self.asked(predict_at, |ctx| tactic.evaluate(ctx))
        }

        fn decide(&self, predict_at: &dyn PredictAt<u32>) -> Option<Decision<u32>> {
            self.decide_by(&UseAbility::default(), predict_at)
        }

        /// The cell it blinks to, when a blink is what it chooses.
        fn blink(&self) -> Option<Point> {
            match self.decide(&Blinks) {
                Some(Decision::Ability { ability, aim }) if ability == Id::from_raw(BLINK) => Some(aim),
                _ => None,
            }
        }

        /// Whether the bolt is what it chooses.
        fn bolts(&self, predict_at: &dyn PredictAt<u32>) -> bool {
            matches!(self.decide(predict_at), Some(Decision::Ability { ability, .. }) if ability == Id::from_raw(BOLT))
        }
    }

    /// The way away a [`Corner`] was given, none toward anything, and the
    /// move resolver's corners: a diagonal goes past a body and never past a
    /// wall.
    struct WallCorners<'a>(&'a Corner);

    impl Fields for WallCorners<'_> {
        fn descents_toward(&mut self, _: &[Point], _: Point) -> Vec<Point> {
            Vec::new()
        }
        fn descents_away(&mut self, _: &[Point], _: Point) -> Vec<Point> {
            self.0.descents.clone()
        }
        fn lets_diagonal_past(&self, p: Point) -> bool {
            !self.0.wall(p)
        }
    }

    /// A use that carries its user to where its flight lands, at the chance
    /// its function gives for that cell, and does nothing where it gives
    /// none.
    struct BlinksAt<F>(F);

    impl<F: Fn(Point) -> Option<u8>> PredictAt<u32> for BlinksAt<F> {
        fn at(&self, _: UseKey<u32>, shape: &atglyph_grid::Footprint) -> Vec<Expected> {
            let chance = shape.landing.and_then(&self.0);
            let on_user = if chance.is_some() { Impact::Moves { to: shape.landing } } else { Impact::Nothing };
            vec![Expected { chance: chance.unwrap_or(100), outcome: Prospect { on_target: Impact::Unknown, on_user } }]
        }
    }

    /// A cell is priced at a point of health, so any blink is outscored by a
    /// big enough bolt: cornered, the mind takes the way out all the same.
    #[test]
    fn a_cornered_mind_escapes_ahead_of_a_stronger_use() {
        let foe = Point::new(2, 2);
        let mut corner = Corner::new(Point::new(1, 1), &[foe]);
        let aim = corner.blink().expect("it blinks");
        assert!(CLEAR.holds(geometry::chebyshev(aim, foe)), "{aim:?} is in its band");
        assert_eq!(aim, Point::new(7, 1), "the farthest in a clear line, the top row first");
        corner.snapshot.me.cast_weights = CastWeights { harm: 1000, boon: 0, ..Default::default() };
        assert_eq!(corner.blink(), Some(aim), "whatever it prizes");
    }

    #[test]
    fn a_mind_with_a_step_that_gains_ground_does_not_escape() {
        for near in [2, 3] {
            let mut open = Corner::new(Point::new(10, 10), &[Point::new(11, 10)]);
            open.snapshot.wanted = Wanted::Within(Band { near, far: 6 });
            assert!(open.bolts(&Blinks), "near {near}");
        }
    }

    /// Ground a mind keeps to is all the ground it backs off over, so a step
    /// off it is no step away; one already off it may step anywhere.
    #[test]
    fn a_step_off_the_ground_a_mind_keeps_to_is_no_way_to_gain_ground() {
        let on = |here: bool| {
            let mut open = Corner::new(Point::new(10, 10), &[Point::new(11, 10)]);
            let ground = Some(OnGround { here, beside: [false; 8] });
            open.snapshot.senses.push(Box::new(Moving { movement: Movement::Wander, ground }));
            open
        };
        assert!(on(true).blink().is_some(), "every step would leave its ground");
        assert!(on(false).bolts(&Blinks), "off it already, any step will do");
    }

    /// Straight away from the foe is the corner, and one wall beside the
    /// mind shut besides: the open side is still found.
    #[test]
    fn an_escape_looks_past_the_cell_straight_away() {
        let mut corner = Corner::new(Point::new(1, 1), &[Point::new(2, 2)]);
        corner.walls = (1..40).map(|x| Point::new(x, 2)).filter(|p| p.x != 2).collect();
        let aim = corner.blink().expect("it blinks");
        assert!(aim.y == 1 && aim.x >= 4, "along the open side: {aim:?}");
    }

    /// The row runs farther off but behind a wall from the foe, the column
    /// stops nearer and in the open.
    #[test]
    fn an_escape_keeps_its_foe_in_a_clear_line_before_it_goes_farther() {
        let mut corner = Corner::new(Point::new(1, 1), &[Point::new(2, 2)]);
        let floor = |p: Point| (p.y == 1 && p.x <= 7) || (p.x == 1 && p.y <= 5) || p == Point::new(2, 2) || p == Point::new(2, 3);
        corner.walls = (0..100).map(|i| Point::new(i % 10, i / 10)).filter(|p| !floor(*p)).collect();
        assert_eq!(corner.blink(), Some(Point::new(1, 5)), "three off and seen, not five off and hidden");
        corner.walls.push(Point::new(1, 2));
        assert_eq!(corner.blink(), Some(Point::new(7, 1)), "hidden, once that is all there is");
    }

    /// Over a spread of walls, bodies and cells it may not stand on, a blink
    /// is only ever aimed where it would land and the mind may stand.
    #[test]
    fn an_escape_never_lands_on_a_wall_a_body_or_a_cell_it_may_not_stand_on() {
        let mut blinks = 0;
        for seed in atglyph_mapgen::testing::first_seeds(0..400, 100) {
            let mut rng = StdRng::seed_from_u64(seed);
            let me = Point::new(1, 1);
            let mut cells: Vec<Point> = (0..81).map(|i| Point::new(1 + i % 9, 1 + i / 9)).filter(|p| *p != me).collect();
            let mut draw = |cells: &mut Vec<Point>, n: usize| (0..n).map(|_| cells.swap_remove(rng.random_range(0..cells.len()))).collect::<Vec<_>>();
            cells.retain(|p| *p != Point::new(2, 2));
            let mut corner = Corner::new(me, &[vec![Point::new(2, 2)], draw(&mut cells, 2)].concat());
            corner.snapshot.allies = draw(&mut cells, 4).iter().zip(20..).map(|(p, id)| view(id, p.x, p.y, 10)).collect();
            corner.snapshot.others = draw(&mut cells, 2).iter().zip(30..).map(|(p, id)| view(id, p.x, p.y, 10)).collect();
            corner.walls = draw(&mut cells, 12);
            corner.refused = draw(&mut cells, 12);
            corner.snapshot.uses.remove(0);
            corner.foresee_blinks();
            let Some(aim) = corner.blink() else { continue };
            blinks += 1;
            assert!(corner.can_step(aim), "seed {seed}: it may not stand at {aim:?}");
            assert!(!corner.stood(aim) && !corner.wall(aim), "seed {seed}: {aim:?} is taken");
            let stops = |p: Point| p != me && (corner.wall(p) || corner.snapshot.enemies.iter().chain(&corner.snapshot.others).any(|a| a.pos == p));
            let six = atglyph_grid::TargetMode::Bolt { range: 6 };
            let shape = atglyph_grid::footprint(six, me, aim, arena(), stops, |p| corner.wall(p));
            assert_eq!(shape.landing, Some(aim), "seed {seed}: the flight stops short of {aim:?}");
        }
        assert!(blinks > 50, "most corners have a way out: {blinks}");
    }

    /// Allies in every cell beside it leave it no step, and a flight passes
    /// them by.
    #[test]
    fn a_mind_walled_in_by_its_allies_escapes() {
        let (me, foe) = (Point::new(10, 10), Point::new(11, 10));
        let mut crowd = Corner::new(me, &[foe]);
        assert!(crowd.bolts(&Blinks), "with nobody about it would step away");
        let beside = Direction::ALL.into_iter().map(|d| me + d.offset()).filter(|p| *p != foe);
        crowd.snapshot.allies = beside.zip(20..).map(|(p, id)| view(id, p.x, p.y, 10)).collect();
        crowd.foresee_blinks();
        let aim = crowd.blink().expect("it blinks");
        assert!(CLEAR.holds(geometry::chebyshev(aim, foe)), "{aim:?} is in its band");
    }

    /// The move resolver lets a diagonal past a body, so one ally straight
    /// behind leaves the two steps either side of it.
    #[test]
    fn a_mind_with_one_ally_behind_it_steps_round_rather_than_escapes() {
        let mut open = Corner::new(Point::new(10, 10), &[Point::new(11, 10)]);
        open.snapshot.allies = vec![view(20, 9, 10, 10)];
        open.foresee_blinks();
        assert!(open.bolts(&Blinks));
    }

    /// A mind closing in crosses any ground, as [`Keep`] does, and only one
    /// backing off keeps to its own.
    #[test]
    fn a_mind_too_far_at_the_edge_of_its_ground_gains_by_a_step_off_it() {
        let gains = |foe: Point| {
            let mut open = Corner::new(Point::new(10, 10), &[foe]);
            let ground = Some(OnGround { here: true, beside: [false; 8] });
            open.snapshot.senses.push(Box::new(Moving { movement: Movement::Wander, ground }));
            open.asked(&Blinks, |ctx| step_gains(ctx))
        };
        assert!(gains(Point::new(19, 10)), "nine off, it walks in");
        assert!(!gains(Point::new(11, 10)), "beside it, no step keeps to its ground");
    }

    /// Farther from its nearest foe is farther from all of them: between
    /// two, a step that leaves the one for the other gains nothing.
    #[test]
    fn a_gaining_keep_between_two_foes_never_steps_off_one_and_onto_the_other() {
        let keep = Keep::enemies(6, 3).gaining();
        let chosen = [1, 2].map(|off| {
            let mut between = Corner::new(Point::new(10, 10), &[Point::new(10 - off, 10), Point::new(10 + off, 10)]);
            between.snapshot.wanted = Wanted::Within(Band { near: 3, far: 6 });
            assert!(between.asked(&Blinks, |ctx| pressed(ctx).is_some()), "{off} off on each side, it is pressed");
            between.asked(&Blinks, |ctx| keep.evaluate(ctx))
        });
        assert_eq!(chosen, [None, None], "beside both, and two off from both");
    }

    /// What a mind is told it can walk is what its keep walks: over a spread
    /// of walls, allies, cells it may not stand on and ground it keeps to, a
    /// mind too near one foe or several has a step from the gaining keep
    /// exactly when it is not pressed, so it never stands between a blink
    /// withheld and a step not taken. Half the time the way over the ground
    /// offers every cell beside it, those it may not step to among them.
    #[test]
    fn a_gaining_keep_steps_exactly_when_a_mind_too_near_its_foes_is_not_pressed() {
        let band = Band { near: 3, far: 6 };
        let keep = Keep::enemies(band.far, band.near).gaining();
        let (mut steps, mut presses, mut past_bodies, mut several) = (0, 0, 0, 0);
        for seed in 0..900 {
            let mut rng = StdRng::seed_from_u64(seed);
            let me = Point::new(4, 4);
            // Packed close, so the cells beside the mind are the ones taken.
            let mut cells: Vec<Point> = (0..25).map(|i| Point::new(2 + i % 5, 2 + i / 5)).filter(|p| *p != me).collect();
            let mut draw = |least: usize, most: usize| {
                let n = rng.random_range(least..=most);
                (0..n).map(|_| cells.swap_remove(rng.random_range(0..cells.len()))).collect::<Vec<_>>()
            };
            let (foes, walls, allies, refused) = (draw(1, 3), draw(0, 6), draw(0, 6), draw(0, 2));
            let mut corner = Corner::new(me, &foes);
            corner.snapshot.wanted = Wanted::Within(band);
            corner.snapshot.allies = allies.iter().zip(20..).map(|(p, id)| view(id, p.x, p.y, 10)).collect();
            (corner.walls, corner.refused) = (walls, refused);
            if rng.random_ratio(1, 2) {
                let turn = rng.random_range(0..8);
                corner.descents = (0..8).map(|i| me + Direction::ALL[(i + turn) % 8].offset()).collect();
            }
            let ground = rng.random_ratio(1, 3).then(|| OnGround { here: rng.random_ratio(3, 4), beside: std::array::from_fn(|_| rng.random_ratio(1, 2)) });
            if ground.is_some() {
                corner.snapshot.senses.push(Box::new(Moving { movement: Movement::Wander, ground }));
            }
            let off = |p: Point| foes.iter().map(|f| geometry::chebyshev(p, *f)).min();
            let pressed = corner.asked(&Blinks, |ctx| pressed(ctx).is_some());
            match corner.asked(&Blinks, |ctx| keep.evaluate(ctx)) {
                Some(Decision::Step(p)) => {
                    assert!(!pressed, "seed {seed}: pressed, and yet it stepped to {p:?}");
                    assert!(off(p) > off(me), "seed {seed}: {p:?} gains nothing on {foes:?}");
                    assert!(corner.can_step(p), "seed {seed}: it may not stand at {p:?}");
                    assert!(ground.is_none_or(|g| !g.here || g.at(p - me)), "seed {seed}: {p:?} is off its ground");
                    let corners = [Point::new(p.x, me.y), Point::new(me.x, p.y)];
                    assert!(!corners.iter().any(|c| corner.wall(*c)), "seed {seed}: the way to {p:?} squeezes past a wall");
                    steps += 1;
                    several += usize::from(foes.len() > 1);
                    past_bodies += usize::from(corner.asked(&Blinks, |ctx| !steps_to(ctx, me, p)));
                }
                None => {
                    assert!(pressed, "seed {seed}: not pressed, and the keep gave no step");
                    presses += 1;
                }
                other => panic!("seed {seed}: a keep only steps or passes, not {other:?}"),
            }
        }
        let all = [steps, presses, past_bodies, several];
        assert!(all.iter().all(|n| *n > 20), "every case came up, steps, pressed, past a body, from several foes: {all:?}");
    }

    /// A blink is priced by the band it carries its user to, so one that
    /// reaches it outright would be spent on ground a mind could walk.
    #[test]
    fn a_use_that_leaves_walking_does_not_blink_where_a_step_gains() {
        let blink_alone = |near: i32, foe: Point| {
            let mut open = Corner::new(Point::new(10, 10), &[foe]);
            open.snapshot.wanted = Wanted::Within(Band { near, far: 6 });
            open.snapshot.uses.remove(0);
            open
        };
        let walks = UseAbility::default().leaving_walking();
        let beside = blink_alone(3, Point::new(11, 10));
        assert!(beside.blink().is_some(), "left to itself it blinks out");
        assert_eq!(beside.decide_by(&walks, &Blinks), None, "where it could step back");
        let mut far = blink_alone(2, Point::new(19, 10));
        assert!(far.blink().is_some(), "left to itself it blinks in");
        assert_eq!(far.decide_by(&walks, &Blinks), None, "where it could walk in");
        far.refused = (9..=11).map(|y| Point::new(11, y)).collect();
        assert!(matches!(far.decide_by(&walks, &Blinks), Some(Decision::Ability { .. })), "with no step toward its foe it blinks");
    }

    /// Only its own move is left to its feet: what else a use does, and a
    /// way out of a corner, are as they were.
    #[test]
    fn a_use_that_leaves_walking_still_strikes_and_still_escapes() {
        let walks = UseAbility::default().leaving_walking();
        let foe = Point::new(11, 10);
        let open = Corner::new(Point::new(10, 10), &[foe]);
        assert_eq!(open.decide_by(&walks, &Blinks), Some(Decision::Ability { ability: Id::from_raw(BOLT), aim: foe }));
        // Two cells shoved, since these uses all say they carry their user to
        // where they land, and beside the foe that is a cell lost.
        let mut shoves = Corner::new(Point::new(10, 10), &[foe]);
        shoves.snapshot.wanted = Wanted::Within(Band { near: 3, far: 6 });
        shoves.snapshot.predicted = vec![foresee(BOLT, 2, Impact::Moves { to: Some(Point::new(13, 10)) }, Impact::Nothing)];
        shoves.foresee_blinks();
        assert_eq!(
            shoves.decide_by(&walks, &Blinks),
            Some(Decision::Ability { ability: Id::from_raw(BOLT), aim: foe }),
            "a foe shoved off is worth what it was"
        );
        let corner = Corner::new(Point::new(1, 1), &[Point::new(2, 2)]);
        assert_eq!(corner.decide_by(&walks, &Blinks), corner.decide(&Blinks), "cornered it escapes all the same");
        assert!(corner.blink().is_some());
    }

    /// A carried blink is a way out like a known one, for a mind that weighs
    /// what it carries.
    #[test]
    fn a_carried_blink_is_an_escape_only_for_a_mind_that_weighs_what_it_carries() {
        let mut corner = Corner::new(Point::new(1, 1), &[Point::new(2, 2)]);
        corner.snapshot.uses[1] = carried(40, pointed(atglyph_grid::TargetMode::Bolt { range: 6 }, Aim::Ground), false);
        let with = corner.decide_by(&UseAbility::default().with_carried(), &Blinks);
        assert_eq!(with, Some(Decision::UseItemAt { item: 40, at: Point::new(7, 1) }));
        assert!(corner.bolts(&Blinks), "and left alone by one that does not");
    }

    /// The move resolver refuses a diagonal between two walls, so it is no
    /// way out on foot, though a flight goes through.
    #[test]
    fn a_lone_diagonal_between_walls_is_no_step_away() {
        let (me, foe) = (Point::new(5, 5), Point::new(6, 6));
        let mut nook = Corner::new(me, &[foe]);
        let gap = Point::new(4, 4);
        nook.walls = Direction::ALL.into_iter().map(|d| me + d.offset()).filter(|p| *p != foe && *p != gap).collect();
        assert_eq!(nook.blink(), Some(Point::new(1, 1)), "as far along the diagonal as the corner");
        nook.walls.retain(|p| !geometry::is_adjacent(*p, gap));
        assert!(nook.bolts(&Blinks), "with the corners open it steps away");
    }

    /// Measured to the nearest foe alone, (7, 1) would be the farthest cell
    /// in reach, and it is beside the other one.
    #[test]
    fn a_landing_beside_a_second_foe_is_not_clear() {
        let foes = [Point::new(2, 2), Point::new(8, 2)];
        let corner = Corner::new(Point::new(1, 1), &foes);
        let aim = corner.blink().expect("it blinks");
        assert!(foes.iter().all(|f| geometry::chebyshev(aim, *f) >= 2), "{aim:?} is clear of both");
        assert_eq!(aim, Point::new(1, 7), "the far end of the other side");
    }

    /// What stands unseen in a cell is in the prediction and not in the
    /// snapshot, so the best cell is left for the next.
    #[test]
    fn a_landing_foreseen_to_fail_is_passed_over_for_the_next() {
        let corner = Corner::new(Point::new(1, 1), &[Point::new(2, 2)]);
        let unseen = BlinksAt(|p: Point| (p != Point::new(7, 1)).then_some(100));
        assert_eq!(corner.decide(&unseen), Some(Decision::Ability { ability: Id::from_raw(BLINK), aim: Point::new(7, 2) }));
    }

    #[test]
    fn a_held_mind_with_an_escape_ready_uses_something_else() {
        let mut corner = Corner::new(Point::new(1, 1), &[Point::new(2, 2)]);
        corner.refused = (0..1600).map(|i| Point::new(i % 40, i / 40)).collect();
        assert!(corner.bolts(&Blinks));
    }

    #[test]
    fn an_uncertain_blink_is_weighed_and_not_taken_first() {
        let mut corner = Corner::new(Point::new(1, 1), &[Point::new(2, 2)]);
        let uncertain = BlinksAt(|_: Point| Some(50));
        assert!(corner.bolts(&uncertain));
        corner.snapshot.uses.remove(0);
        let alone = corner.decide(&uncertain);
        assert_eq!(alone, Some(Decision::Ability { ability: Id::from_raw(BLINK), aim: Point::new(7, 1) }), "and made when nothing is worth more");
    }

    #[test]
    fn a_running_mind_and_one_with_no_band_choose_as_before() {
        let mut corner = Corner::new(Point::new(1, 1), &[Point::new(2, 2)]);
        for wanted in [Wanted::Away, Wanted::Anywhere] {
            corner.snapshot.wanted = wanted;
            assert!(corner.bolts(&Blinks), "{wanted:?}");
        }
    }

    /// A blink too short to reach the band only comes nearer it, so it is
    /// scored at the cell that does it best, against whatever else is ready.
    #[test]
    fn a_blink_that_only_comes_nearer_the_band_is_scored_as_any_other_aim() {
        let mut corner = Corner::new(Point::new(1, 1), &[Point::new(2, 2)]);
        corner.snapshot.wanted = Wanted::Within(Band { near: 4, far: 6 });
        corner.snapshot.uses[1] = usable(BLINK, Aim::Ground, atglyph_grid::TargetMode::Bolt { range: 3 });
        assert!(corner.bolts(&Blinks), "one cell gained is worth less than the bolt");
        corner.snapshot.uses.remove(0);
        assert_eq!(corner.blink(), Some(Point::new(4, 1)), "and more than nothing");
    }

    /// Of two ways out the one that lands better is taken, and the first
    /// known when they land alike.
    #[test]
    fn the_best_landing_of_several_escapes_is_taken_and_the_first_known_on_a_tie() {
        let mut corner = Corner::new(Point::new(1, 1), &[Point::new(2, 2)]);
        let blink = |raw: u32, range: i32| usable(raw, Aim::Ground, atglyph_grid::TargetMode::Bolt { range });
        let chosen = |c: &Corner| match c.decide(&Blinks) {
            Some(Decision::Ability { ability, aim }) => (ability, aim),
            other => panic!("expected an ability, got {other:?}"),
        };
        corner.snapshot.uses = vec![blink(3, 4), blink(4, 6)];
        assert_eq!(chosen(&corner), (Id::from_raw(4), Point::new(7, 1)));
        corner.snapshot.uses = vec![blink(5, 6), blink(4, 6)];
        assert_eq!(chosen(&corner), (Id::from_raw(5), Point::new(7, 1)));
    }

    /// An escape is a rule of what is reached for, not of how often: a kind
    /// that never reaches for an ability never escapes by one.
    #[test]
    fn an_escape_is_still_left_to_the_chance_of_reaching_for_an_ability() {
        let corner = Corner::new(Point::new(1, 1), &[Point::new(2, 2)]);
        assert_eq!(corner.decide_by(&UseAbility::new(0), &Blinks), None);
    }

    /// A foe out of sight is measured from where it was last known.
    #[test]
    fn a_cornered_mind_escapes_a_foe_it_only_remembers() {
        let mut corner = Corner::new(Point::new(1, 1), &[]);
        corner.snapshot.last_known = Some(Point::new(2, 2));
        assert_eq!(corner.blink(), Some(Point::new(7, 1)));
        corner.snapshot.last_known = None;
        assert_eq!(corner.blink(), None, "with none to measure from it is never pressed");
    }

    /// Without `with_carried`, or without the wits to use things, what a
    /// mind carries is left alone.
    #[test]
    fn without_with_carried_a_mind_ignores_what_it_carries() {
        let mut s = Snapshot::alone(view(1, 0, 5, 10));
        s.enemies = vec![view(2, 4, 5, 10)];
        s.uses = vec![carried(40, pointed(atglyph_grid::TargetMode::Bolt { range: 6 }, Aim::Foe), false)];
        s.predicted = vec![foresee_item(40, 2, Impact::Damage(500))];
        assert_eq!(choose(&UseAbility::default(), &s), None, "as it always played");
        assert!(choose(&UseAbility::default().with_carried(), &s).is_some());
        s.wits = Wits::SAPIENT.without(Wits::USES);
        assert_eq!(choose(&UseAbility::default().with_carried(), &s), None, "nor without the wits to use things");
    }

    /// Using what it carries takes the wits to: without them a mind
    /// neither mends nor points anything, however hurt it is and whatever
    /// is in reach, and with them it mends before it points.
    #[test]
    fn a_mind_without_the_wits_to_use_things_uses_nothing_it_carries() {
        let tactic = UseCarried { mend_at_pct: 50, chance_pct: 100 };
        let mut s = Snapshot::alone(view(1, 0, 5, 2));
        s.enemies = vec![view(2, 4, 5, 10)];
        s.uses = vec![carried(40, pointed(atglyph_grid::TargetMode::Bolt { range: 6 }, Aim::Foe), false), carried(31, None, true)];
        assert_eq!(use_carried(tactic, &s, &nothing_blocks), Some(Decision::UseItem(31)), "with them it mends first");
        s.wits = Wits::SAPIENT.without(Wits::USES);
        assert_eq!(use_carried(tactic, &s, &nothing_blocks), None, "without them, nothing");
        s.wits = Wits::ANIMAL;
        assert_eq!(use_carried(tactic, &s, &nothing_blocks), None, "and an animal has none");
    }

    const SIX_TO_THREE: Band = Band { near: 3, far: 6 };

    #[test]
    fn a_keep_on_enemies_wants_its_own_band() {
        assert_eq!(Tactic::<u32>::wants(&Keep::enemies(6, 3)).band, Some(SIX_TO_THREE));
    }

    #[test]
    fn a_keep_on_allies_wants_no_band() {
        assert_eq!(Tactic::<u32>::wants(&Keep::allies(4, 1)).band, None);
    }

    #[test]
    fn a_keep_away_wants_as_far_as_it_can_get() {
        let band = Tactic::<u32>::wants(&Keep::away(Station::Enemies, 5)).band;
        assert_eq!(band, Some(Band { near: 5, far: i32::MAX }));
    }

    #[test]
    fn melee_wants_to_stand_beside() {
        assert_eq!(Tactic::<u32>::wants(&MeleeAdjacent).band, Some(Band { near: 1, far: 1 }));
    }

    #[test]
    fn a_flight_wants_away_once_hurt() {
        let wants = Tactic::<u32>::wants(&FleeWhenHurt { at_pct: 30, within: 20 });
        assert_eq!((wants.flees_at, wants.band), (Some(30), None));
    }

    #[test]
    fn the_first_band_in_brain_order_is_the_brains() {
        let skirmisher = Brain::<u32>::new().then(Keep::enemies(6, 3)).then(MeleeAdjacent);
        assert_eq!(skirmisher.wants().band, Some(SIX_TO_THREE));
        let brawler = Brain::<u32>::new().then(MeleeAdjacent).then(Keep::enemies(6, 3));
        assert_eq!(brawler.wants().band, Some(Band { near: 1, far: 1 }));
        let hurt = Brain::<u32>::new().then(FleeWhenHurt::at(30)).then(MeleeAdjacent);
        assert_eq!(hurt.wants(), Wants { band: Some(Band { near: 1, far: 1 }), flees_at: Some(30) });
    }

    #[test]
    fn every_wrapper_keeps_the_band_it_wraps() {
        let keep = Keep::enemies(6, 3);
        assert_eq!(Tactic::<u32>::wants(&Leashed { inner: keep, reach: 3 }).band, Some(SIX_TO_THREE));
        assert_eq!(Tactic::<u32>::wants(&Grounded(keep)).band, Some(SIX_TO_THREE));
        assert_eq!(Tactic::<u32>::wants(&OutOfSight(keep)).band, Some(SIX_TO_THREE));
    }
}
