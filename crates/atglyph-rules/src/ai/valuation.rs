//! What a use would do, and what that is worth to the mind making it.
//!
//! An effect says what it would do to whoever it lands on and to its user,
//! as a [`Impact`] each: damage or a heal in hundredths of a point, a status
//! given or taken off, nothing, or that it cannot tell. The layer that
//! holds the effects asks them before a mind decides and hands the answers
//! over on the [`Snapshot`](crate::ai::Snapshot) as a [`Prediction`] per
//! ability and actor, so the tactic that weighs them stays a plain function
//! of what it was handed.
//!
//! A [`Valuation`] turns a change into a score, by who it lands on as the
//! mind sees them, a [`Party`]: harm to a foe is worth something, harm to
//! oneself costs. The engine's own is [`StandardValuation`]; a game gives
//! a brain its own, so one caster can prize its buffs and another its
//! damage, and two of one kind can judge differently.
//!
//! Scores are in hundredths of a point of health, the unit a change is
//! written in, so a game's own valuation weighs a status against so many
//! points of damage.
//!
//! A change that moves someone or opens cells is worth what it does for
//! the distance the mind wants from its foes, its
//! [`Wanted`], which a change alone does not say: the
//! tactic measures it, by [`band_gain`](crate::ai::band::band_gain) and
//! [`opens_way`](crate::ai::band::opens_way), and a valuation prices what
//! was measured, by [`moved`](Valuation::moved),
//! [`sent_away`](Valuation::sent_away) and [`opened`](Valuation::opened).

use std::fmt::Debug;

use atglyph_core::Point;

use crate::FactionId;
use crate::StatusId;
use crate::ai::band::Wanted;
use crate::ai::snapshot::{ActorView, Vitals};
use crate::damage::Resistances;

/// What a use would do to one actor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Impact {
    /// Takes this much health, on average, in hundredths of a point.
    Damage(i32),
    /// Gives this much back, on average, in hundredths of a point.
    Heal(i32),
    /// Puts this status on, a boon to whoever holds it or a bane.
    Status {
        /// Which.
        id: StatusId,
        /// Whether holding it is good for its holder.
        boon: bool,
    },
    /// Takes this status off, a boon it held or a bane.
    Cleanse {
        /// Which.
        id: StatusId,
        /// Whether holding it was good for its holder.
        boon: bool,
    },
    /// Carries it to `to`, or, when `None`, far off and out of reach: a
    /// shove, a pull, a blink, a sending away.
    Moves {
        /// Where it ends.
        to: Option<Point>,
    },
    /// Makes the cells along the line from `from` to `to` passable: a
    /// tunnel. On the user's half, since the way opened is its own.
    Opens {
        /// The near end of the line.
        from: Point,
        /// The far end.
        to: Point,
    },
    /// Nothing at all: a mend on the unhurt, a status on its holder or on
    /// one immune to it, a blow on one immune to its kind.
    Nothing,
    /// Something this cannot tell: what every effect that says nothing of
    /// itself does, and what a mind weighs by its footprint alone.
    Unknown,
}

/// What one effect would do to the actor it lands on and to its user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Prospect {
    /// To whoever it lands on.
    pub on_target: Impact,
    /// To whoever used it.
    pub on_user: Impact,
}

impl Prospect {
    /// Nothing known of what it does.
    pub const UNKNOWN: Prospect = Prospect { on_target: Impact::Unknown, on_user: Impact::Unknown };

    /// Nothing done to anyone.
    pub const NOTHING: Prospect = Prospect { on_target: Impact::Nothing, on_user: Impact::Nothing };

    /// `change` to whoever it lands on, and nothing to its user.
    pub fn on(change: Impact) -> Self {
        Self { on_target: change, on_user: Impact::Nothing }
    }

    /// Whether either half is unknown.
    pub fn is_unknown(&self) -> bool {
        self.on_target == Impact::Unknown || self.on_user == Impact::Unknown
    }
}

/// One effect of an ability as a mind weighs it: the chance it lands, in
/// percent, and what it would do when it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Expected {
    /// Percent chance it lands.
    pub chance: u8,
    /// What it does when it lands.
    pub outcome: Prospect,
}

/// Whether landing these effects would do their target good, as far as it
/// can be foreseen: `Some(true)` when any known effect would mend it, give
/// it a boon or take a bane off it, `Some(false)` when every effect is known
/// and none would, and `None` when something is unknown and nothing known
/// does, so the use is to be judged by other means.
///
/// What makes an ability aimed at allies worth pointing at an ally: a mend
/// foresees nothing on one that is whole, and a status nothing on one that
/// holds it or is immune to it. One rule for a mind and for a cursor.
pub fn helps(effects: &[Expected]) -> Option<bool> {
    let good = |impact: Impact| match impact {
        Impact::Heal(_) => true,
        Impact::Status { boon, .. } => boon,
        Impact::Cleanse { boon, .. } => !boon,
        Impact::Damage(_) | Impact::Moves { .. } | Impact::Opens { .. } | Impact::Nothing | Impact::Unknown => false,
    };
    if effects.iter().any(|e| good(e.outcome.on_target)) {
        return Some(true);
    }
    if effects.is_empty() || effects.iter().any(|e| e.outcome.on_target == Impact::Unknown) {
        return None;
    }
    Some(false)
}

/// Which use a [`Prediction`] is of: an ability the mind knows, or the use
/// of a thing it carries.
///
/// Kept apart so a carried thing is never mistaken for an ability, and an
/// ability never for a thing: a thing's use stays the thing's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UseKey<A> {
    /// An ability the mind may use.
    Ability(crate::AbilityId),
    /// The use of a thing it carries.
    Item(A),
}

/// What one use would do to one actor the mind can see, itself included,
/// effect by effect in the use's order.
#[derive(Debug, Clone, PartialEq)]
pub struct Prediction<A: Copy> {
    /// Which use: an ability, or a carried thing's.
    pub key: UseKey<A>,
    /// On whom.
    pub on: A,
    /// Each of its effects.
    pub effects: Vec<Expected>,
}

/// Who a change lands on, as the mind making the use sees them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Party {
    /// One hostile to it.
    Foe,
    /// One allied to it.
    Ally,
    /// One neither.
    Neutral,
    /// Itself.
    Myself,
}

/// Whoever a change lands on, as a valuation reads them.
#[derive(Debug, Clone, Copy)]
pub struct Recipient<'a> {
    /// Its health, when it has any.
    pub health: Option<Vitals>,
    /// Its side, when it takes one.
    pub faction: Option<FactionId>,
    /// What it resists.
    pub resists: &'a Resistances,
    /// The statuses it holds.
    pub statuses: &'a [StatusId],
    /// The statuses it can never be given.
    pub immune_to: &'a [StatusId],
}

impl<A: Copy> ActorView<A> {
    /// This actor as a valuation reads it.
    pub fn recipient(&self) -> Recipient<'_> {
        Recipient { health: self.health, faction: self.faction, resists: &self.resists, statuses: &self.statuses, immune_to: &self.immune_to }
    }
}

/// What a change is worth to the mind making it, by who it lands on.
///
/// Positive is worth doing, negative is a cost. Each method answers one
/// kind of change; [`worth`](Self::worth) picks the one a change asks.
/// A move and cells opened are priced from what the tactic measured of
/// them against the band, by [`moved`](Self::moved),
/// [`sent_away`](Self::sent_away) and [`opened`](Self::opened), each the
/// [`StandardValuation`]'s unless a game says otherwise.
pub trait Valuation: Debug + Send + Sync {
    /// `hundredths` of damage to `who`.
    fn damage(&self, hundredths: i32, to: Party, who: &Recipient<'_>) -> i32;
    /// `hundredths` of health given back to `who`.
    fn heal(&self, hundredths: i32, to: Party, who: &Recipient<'_>) -> i32;
    /// Status `id` put on `who`.
    fn status(&self, id: StatusId, boon: bool, to: Party, who: &Recipient<'_>) -> i32;
    /// Status `id` taken off `who`.
    fn cleanse(&self, id: StatusId, boon: bool, to: Party, who: &Recipient<'_>) -> i32;

    /// `nearer` cells gained toward the band, as
    /// [`band_gain`](crate::ai::band::band_gain) counts them, by `to`
    /// moving or being moved: the mind itself or a foe. A cell lost is a
    /// cost.
    ///
    /// [`STEP_WORTH`] a cell, and nothing for an ally or a bystander moved,
    /// whose place is no part of the band.
    fn moved(&self, nearer: i32, to: Party) -> i32 {
        match to {
            Party::Myself | Party::Foe => nearer.saturating_mul(STEP_WORTH),
            Party::Ally | Party::Neutral => 0,
        }
    }

    /// A foe, `who`, carried far off and out of reach, while the mind
    /// wants `wanted`.
    ///
    /// While it is [`Wanted::Away`], what killing the foe would be, its
    /// health as [`damage`](Self::damage) to a foe, since the threat is
    /// gone; otherwise nothing, since the mind wanted the fight.
    fn sent_away(&self, who: &Recipient<'_>, wanted: Wanted) -> i32 {
        match (wanted, who.health) {
            (Wanted::Away, Some(health)) => self.damage(health.current.max(0).saturating_mul(100), Party::Foe, who),
            _ => 0,
        }
    }

    /// Cells opened, on the user's half: whether they let the mind walk to
    /// its band when it could not before, as
    /// [`opens_way`](crate::ai::band::opens_way) says.
    ///
    /// [`STATUS_WORTH`] when they do, nothing otherwise.
    fn opened(&self, reaches: bool) -> i32 {
        if reaches { STATUS_WORTH } else { 0 }
    }

    /// What `change` is worth, or `None` when it is [`Impact::Unknown`], or
    /// a move or cells opened, whose worth hangs on where the mind and its
    /// foes stand, which the change alone does not say: those are priced
    /// by [`moved`](Self::moved), [`sent_away`](Self::sent_away) and
    /// [`opened`](Self::opened) from what the tactic measured.
    fn worth(&self, change: Impact, to: Party, who: &Recipient<'_>) -> Option<i32> {
        Some(match change {
            Impact::Damage(h) => self.damage(h, to, who),
            Impact::Heal(h) => self.heal(h, to, who),
            Impact::Status { id, boon } => self.status(id, boon, to, who),
            Impact::Cleanse { id, boon } => self.cleanse(id, boon, to, who),
            Impact::Nothing => 0,
            Impact::Moves { .. } | Impact::Opens { .. } | Impact::Unknown => return None,
        })
    }
}

/// How much a creature wants each kind of outcome of a use, in percent of
/// what its [`Valuation`] says it is worth; a hundred is the valuation's own.
///
/// Applied by [`Weighted`] to what is worth doing only: a cost, harm to a
/// friend or a bane on one, keeps its full weight whatever the weights say,
/// so a weight makes a creature eager and never careless.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CastWeights {
    /// Damage to a foe, or to a neutral where the valuation prizes it.
    pub harm: u32,
    /// Health given back to the mind itself, apart from an ally's so a kind
    /// can value its own life and its allies' separately.
    pub mend_self: u32,
    /// Health given back to an ally.
    pub mend_ally: u32,
    /// A boon put on a friend, or a bane taken off one.
    pub boon: u32,
    /// A bane put on a foe, or a boon taken off one.
    pub bane: u32,
}

impl Default for CastWeights {
    fn default() -> Self {
        Self { harm: 100, mend_self: 100, mend_ally: 100, boon: 100, bane: 100 }
    }
}

impl CastWeights {
    /// Whether every weight is a hundred, so that [`Weighted`] changes nothing.
    pub fn is_even(&self) -> bool {
        *self == Self::default()
    }
}

/// A [`Valuation`] with a creature's [`CastWeights`] laid over it: what it
/// scores above nothing is scaled by the weight of its kind, and what it
/// scores at nothing or below is left as it is.
///
/// One wrapper rather than a change to each valuation, so a game's own
/// valuation is weighed the same way as the engine's. The kind of a good
/// outcome is read off the change: damage is `harm`, a heal `mend_self` on
/// the mind itself and `mend_ally` on anyone else, a boon
/// given or a bane taken off `boon` and a bane given or a boon taken off
/// `bane`; a move of its own and cells opened are `boon`, and a foe moved
/// or sent away `bane`.
#[derive(Debug, Clone, Copy)]
pub struct Weighted<'a> {
    inner: &'a dyn Valuation,
    weights: CastWeights,
}

impl<'a> Weighted<'a> {
    /// `inner`, weighted by `weights`.
    pub fn new(inner: &'a dyn Valuation, weights: CastWeights) -> Self {
        Self { inner, weights }
    }

    /// `worth` times `pct` percent when it is worth doing.
    fn scaled(worth: i32, pct: u32) -> i32 {
        if worth <= 0 { worth } else { (i64::from(worth) * i64::from(pct) / 100).clamp(0, i64::from(i32::MAX)) as i32 }
    }
}

impl Valuation for Weighted<'_> {
    fn damage(&self, hundredths: i32, to: Party, who: &Recipient<'_>) -> i32 {
        Self::scaled(self.inner.damage(hundredths, to, who), self.weights.harm)
    }

    fn heal(&self, hundredths: i32, to: Party, who: &Recipient<'_>) -> i32 {
        let pct = if to == Party::Myself { self.weights.mend_self } else { self.weights.mend_ally };
        Self::scaled(self.inner.heal(hundredths, to, who), pct)
    }

    fn status(&self, id: StatusId, boon: bool, to: Party, who: &Recipient<'_>) -> i32 {
        Self::scaled(self.inner.status(id, boon, to, who), if boon { self.weights.boon } else { self.weights.bane })
    }

    fn cleanse(&self, id: StatusId, boon: bool, to: Party, who: &Recipient<'_>) -> i32 {
        // A bane off a friend is a boon's kind, a boon off a foe a bane's.
        Self::scaled(self.inner.cleanse(id, boon, to, who), if boon { self.weights.bane } else { self.weights.boon })
    }

    fn moved(&self, nearer: i32, to: Party) -> i32 {
        // Its own place is a boon's kind, a foe's a bane's.
        Self::scaled(self.inner.moved(nearer, to), if to == Party::Foe { self.weights.bane } else { self.weights.boon })
    }

    fn sent_away(&self, who: &Recipient<'_>, wanted: Wanted) -> i32 {
        Self::scaled(self.inner.sent_away(who, wanted), self.weights.bane)
    }

    fn opened(&self, reaches: bool) -> i32 {
        Self::scaled(self.inner.opened(reaches), self.weights.boon)
    }
}

/// What a status given or taken is worth by [`StandardValuation`], in
/// hundredths: three points of health, about one good blow early on.
pub const STATUS_WORTH: i32 = 300;

/// What a cell gained toward the band is worth by [`StandardValuation`],
/// in hundredths of a point of health: one point a cell, under the three
/// and a half of an average blow of a six-sided die, so a hit in reach is
/// worth more than a cell or two closed, and five cells closed by a blink
/// a little more than one blow.
pub const STEP_WORTH: i32 = 100;

/// The engine's valuation: hurt foes and help friends, never the reverse.
///
/// Damage is worth what it takes, up to what the recipient has left, so a
/// killing blow is not worth more for overkill: plus to a foe, half again
/// as much off to an ally or the user, so a burst that catches a friend
/// must catch far more foes, and as much off to a bystander. A heal is
/// worth what it gives back, up to what the recipient is missing, and
/// more the more it is missing, up to twice as much at its last point:
/// plus to an ally or the user, minus to a foe, nothing to a bystander. A
/// status is [`STATUS_WORTH`], plus where a boon lands on a friend or a
/// bane on a foe and minus the other way round; taking one off is the same
/// with the sign turned. A bystander's boon is nothing, its bane a cost.
/// A cell gained toward the band, by the mind or a foe it moved, is
/// [`STEP_WORTH`]; a foe sent far off is its health while the mind runs and
/// nothing while it fights; cells that open its way are [`STATUS_WORTH`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StandardValuation;

impl StandardValuation {
    /// What is left of `who`, in hundredths, when it has health to lose.
    fn left(who: &Recipient<'_>) -> Option<i32> {
        who.health.map(|h| h.current.max(0).saturating_mul(100))
    }

    /// What `who` is missing, in hundredths, and as a share of its most
    /// in percent, when it has health.
    fn missing(who: &Recipient<'_>) -> Option<(i32, i32)> {
        who.health.map(|h| {
            let missing = (h.max - h.current).max(0);
            let pct = if h.max <= 0 { 0 } else { (missing as i64 * 100 / h.max as i64) as i32 };
            (missing.saturating_mul(100), pct)
        })
    }

    /// Whether `to` is on the user's side: an ally or the user.
    fn friend(to: Party) -> bool {
        matches!(to, Party::Ally | Party::Myself)
    }
}

impl Valuation for StandardValuation {
    fn damage(&self, hundredths: i32, to: Party, who: &Recipient<'_>) -> i32 {
        let taken = Self::left(who).map_or(hundredths, |left| hundredths.min(left)).max(0);
        match to {
            Party::Foe => taken,
            Party::Neutral => -taken,
            Party::Ally | Party::Myself => -(taken * 3 / 2),
        }
    }

    fn heal(&self, hundredths: i32, to: Party, who: &Recipient<'_>) -> i32 {
        let Some((missing, pct)) = Self::missing(who) else { return 0 };
        let given = hundredths.min(missing).max(0);
        match to {
            Party::Foe => -given,
            Party::Neutral => 0,
            Party::Ally | Party::Myself => given * (100 + pct) / 100,
        }
    }

    fn status(&self, _: StatusId, boon: bool, to: Party, _: &Recipient<'_>) -> i32 {
        match (to, boon) {
            (Party::Neutral, true) => 0,
            (Party::Neutral, false) => -STATUS_WORTH,
            (to, boon) if Self::friend(to) == boon => STATUS_WORTH,
            _ => -STATUS_WORTH,
        }
    }

    fn cleanse(&self, id: StatusId, boon: bool, to: Party, who: &Recipient<'_>) -> i32 {
        // Taking a status off is worth what putting it on would cost.
        -self.status(id, boon, to, who)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(current: i32, max: i32) -> ActorView<u32> {
        ActorView { health: Some(Vitals { current, max }), ..ActorView::at(1, atglyph_core::Point::ZERO) }
    }

    fn worth(change: Impact, to: Party, who: &ActorView<u32>) -> i32 {
        StandardValuation.worth(change, to, &who.recipient()).unwrap()
    }

    /// A mend, a boon and a bane taken off are good for whoever they land
    /// on; nothing, a harm and a bane are not; and what cannot be told, with
    /// nothing known to do good, is left to other means.
    #[test]
    fn a_use_helps_when_any_known_effect_does_its_target_good() {
        let id = StatusId::from_raw(0);
        let effect = |change| Expected { chance: 100, outcome: Prospect::on(change) };
        assert_eq!(helps(&[effect(Impact::Heal(100))]), Some(true));
        assert_eq!(helps(&[effect(Impact::Status { id, boon: true })]), Some(true));
        assert_eq!(helps(&[effect(Impact::Cleanse { id, boon: false })]), Some(true));
        assert_eq!(helps(&[effect(Impact::Nothing)]), Some(false), "held or immune, or whole");
        assert_eq!(helps(&[effect(Impact::Status { id, boon: false }), effect(Impact::Damage(100))]), Some(false));
        assert_eq!(helps(&[effect(Impact::Unknown), effect(Impact::Nothing)]), None);
        assert_eq!(helps(&[effect(Impact::Unknown), effect(Impact::Heal(100))]), Some(true), "one that does good is enough");
        assert_eq!(helps(&[]), None);
    }

    #[test]
    fn damage_is_worth_what_it_takes_from_a_foe_and_costs_more_on_a_friend() {
        let fresh = at(10, 10);
        assert_eq!(worth(Impact::Damage(500), Party::Foe, &fresh), 500);
        assert_eq!(worth(Impact::Damage(500), Party::Ally, &fresh), -750, "half again as much off a friend");
        assert_eq!(worth(Impact::Damage(500), Party::Myself, &fresh), -750);
        assert_eq!(worth(Impact::Damage(500), Party::Neutral, &fresh), -500);
        assert_eq!(worth(Impact::Damage(500), Party::Foe, &at(2, 10)), 200, "no more than it has left");
    }

    #[test]
    fn a_heal_is_worth_more_the_more_its_recipient_is_missing_and_nothing_at_full() {
        assert_eq!(worth(Impact::Heal(500), Party::Myself, &at(10, 10)), 0, "nothing to give back");
        assert_eq!(worth(Impact::Heal(500), Party::Myself, &at(9, 10)), 110, "a point given back, at a tenth missing");
        assert_eq!(worth(Impact::Heal(500), Party::Myself, &at(2, 10)), 900, "all of it, at four fifths missing");
        assert!(worth(Impact::Heal(500), Party::Ally, &at(2, 10)) > worth(Impact::Heal(500), Party::Ally, &at(5, 10)));
        assert_eq!(worth(Impact::Heal(500), Party::Foe, &at(2, 10)), -500, "healing a foe is a cost");
        assert_eq!(worth(Impact::Heal(500), Party::Neutral, &at(2, 10)), 0);
    }

    #[test]
    fn a_status_is_worth_its_flat_amount_by_whether_it_helps_whoever_it_lands_on() {
        let (id, who) = (StatusId::from_raw(0), at(10, 10));
        let status = |boon, to| worth(Impact::Status { id, boon }, to, &who);
        let cleanse = |boon, to| worth(Impact::Cleanse { id, boon }, to, &who);
        assert_eq!((status(false, Party::Foe), status(true, Party::Foe)), (STATUS_WORTH, -STATUS_WORTH), "a bane on a foe, not a boon");
        assert_eq!((status(true, Party::Myself), status(false, Party::Ally)), (STATUS_WORTH, -STATUS_WORTH), "a boon on a friend, not a bane");
        assert_eq!((status(true, Party::Neutral), status(false, Party::Neutral)), (0, -STATUS_WORTH));
        assert_eq!((cleanse(false, Party::Ally), cleanse(true, Party::Foe)), (STATUS_WORTH, STATUS_WORTH), "a bane off a friend, a boon off a foe");
        assert_eq!(cleanse(false, Party::Foe), -STATUS_WORTH);
    }

    /// A mend is weighed apart on the mind itself and on an ally, so a kind
    /// can prize its minions alone or itself alone.
    #[test]
    fn a_mend_is_weighed_apart_on_the_mind_itself_and_on_an_ally() {
        let hurt = at(5, 10);
        let heal = |weights: CastWeights, to| Weighted::new(&StandardValuation, weights).heal(300, to, &hurt.recipient());
        let even = CastWeights::default();
        let kind = CastWeights { mend_ally: 200, ..even };
        assert_eq!(heal(kind, Party::Ally), 2 * heal(even, Party::Ally));
        assert_eq!(heal(kind, Party::Myself), heal(even, Party::Myself));
        let selfish = CastWeights { mend_self: 200, ..even };
        assert_eq!(heal(selfish, Party::Myself), 2 * heal(even, Party::Myself));
        assert_eq!(heal(selfish, Party::Ally), heal(even, Party::Ally));
    }

    /// Each kind of outcome is scaled by its own weight and only when it is
    /// worth doing: the five weights are told apart, so a swapped mapping
    /// fails, and a boon on a foe or a bane on a friend, costs, keep the
    /// inner value.
    #[test]
    fn a_weight_scales_its_own_kind_of_gain_and_no_cost() {
        let (id, who) = (StatusId::from_raw(0), at(2, 10));
        let weights = CastWeights { harm: 200, mend_self: 300, mend_ally: 600, boon: 400, bane: 500 };
        let weighted = Weighted::new(&StandardValuation, weights);
        let both = |change, to| (weighted.worth(change, to, &who.recipient()).unwrap(), StandardValuation.worth(change, to, &who.recipient()).unwrap());
        let (got, base) = both(Impact::Damage(500), Party::Foe);
        assert_eq!((got, base), (400, 200), "harm: 200 percent, of no more than it has left");
        let (got, base) = both(Impact::Heal(500), Party::Ally);
        assert_eq!(got, base * 6, "a mend of an ally is mend_ally");
        let (got, base) = both(Impact::Heal(500), Party::Myself);
        assert_eq!(got, base * 3, "a mend of itself is mend_self");
        let (got, base) = both(Impact::Status { id, boon: true }, Party::Ally);
        assert_eq!(got, base * 4, "a boon on a friend is boon");
        let (got, base) = both(Impact::Status { id, boon: false }, Party::Foe);
        assert_eq!(got, base * 5, "a bane on a foe is bane");
        let (got, base) = both(Impact::Cleanse { id, boon: false }, Party::Ally);
        assert_eq!(got, base * 4, "a bane off a friend is boon");
        let (got, base) = both(Impact::Cleanse { id, boon: true }, Party::Foe);
        assert_eq!(got, base * 5, "a boon off a foe is bane");
        for (change, to) in [
            (Impact::Status { id, boon: true }, Party::Foe),
            (Impact::Status { id, boon: false }, Party::Ally),
            (Impact::Damage(500), Party::Ally),
            (Impact::Heal(500), Party::Foe),
            (Impact::Cleanse { id, boon: false }, Party::Foe),
        ] {
            let (got, base) = both(change, to);
            assert!(base < 0 && got == base, "a cost is left as it is: {change:?} to {to:?}");
        }
    }

    /// A cell gained toward the band is worth less than an average blow of
    /// a six-sided die, by the mind itself or by a foe it moved; an ally
    /// or a bystander moved is nothing.
    #[test]
    fn a_cell_gained_is_worth_its_step_for_the_mind_and_its_foes_alone() {
        const { assert!(STEP_WORTH > 0 && STEP_WORTH < 350, "below an average 1d6") };
        assert_eq!(StandardValuation.moved(3, Party::Myself), 3 * STEP_WORTH);
        assert_eq!(StandardValuation.moved(-2, Party::Foe), -2 * STEP_WORTH, "a foe moved the wrong way is a cost");
        assert_eq!((StandardValuation.moved(3, Party::Ally), StandardValuation.moved(3, Party::Neutral)), (0, 0));
    }

    #[test]
    fn sending_a_foe_away_is_worth_its_death_only_while_fleeing() {
        let foe = at(4, 10);
        let death = StandardValuation.damage(400, Party::Foe, &foe.recipient());
        assert_eq!(StandardValuation.sent_away(&foe.recipient(), Wanted::Away), death);
        assert_eq!(death, 400);
        let band = Wanted::Within(crate::ai::Band { near: 1, far: 1 });
        assert_eq!(StandardValuation.sent_away(&foe.recipient(), band), 0, "it wanted the fight");
        assert_eq!(StandardValuation.sent_away(&foe.recipient(), Wanted::Anywhere), 0);
    }

    /// A move of its own and cells opened are a boon's kind, a foe moved
    /// or sent away a bane's, and a cost keeps its full weight.
    #[test]
    fn weighted_forwards_moves_as_boon_and_bane() {
        let foe = at(4, 10);
        let weighted = Weighted::new(&StandardValuation, CastWeights { harm: 200, mend_self: 300, mend_ally: 600, boon: 400, bane: 500 });
        assert_eq!(weighted.moved(2, Party::Myself), 2 * STEP_WORTH * 4);
        assert_eq!(weighted.moved(2, Party::Foe), 2 * STEP_WORTH * 5);
        assert_eq!(weighted.moved(-2, Party::Myself), -2 * STEP_WORTH, "a cost is left as it is");
        assert_eq!(weighted.sent_away(&foe.recipient(), Wanted::Away), 400 * 5);
        assert_eq!(weighted.opened(true), STATUS_WORTH * 4);
        assert_eq!(weighted.opened(false), 0);
    }

    /// A move or cells opened are worth what the band says, which a change
    /// alone does not: `worth` leaves them to the tactic that knows it.
    #[test]
    fn a_move_or_cells_opened_are_not_weighed_by_the_change_alone() {
        let who = at(10, 10);
        let p = atglyph_core::Point::new(1, 0);
        for change in [Impact::Moves { to: Some(p) }, Impact::Moves { to: None }, Impact::Opens { from: p, to: p }] {
            assert_eq!(StandardValuation.worth(change, Party::Foe, &who.recipient()), None, "{change:?}");
        }
        assert_eq!(helps(&[Expected { chance: 100, outcome: Prospect::on(Impact::Moves { to: Some(p) }) }]), Some(false), "a move does its target no good");
    }

    #[test]
    fn nothing_is_worth_nothing_and_unknown_is_unweighed() {
        let who = at(10, 10);
        assert_eq!(StandardValuation.worth(Impact::Nothing, Party::Foe, &who.recipient()), Some(0));
        assert_eq!(StandardValuation.worth(Impact::Unknown, Party::Foe, &who.recipient()), None);
        assert!(Prospect::UNKNOWN.is_unknown() && !Prospect::NOTHING.is_unknown());
        assert!(Prospect { on_target: Impact::Damage(1), on_user: Impact::Unknown }.is_unknown());
    }
}
