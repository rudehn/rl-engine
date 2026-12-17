//! The standard chain: a brain assembled from what one kind can do, in
//! one order, with only the engine's own tactics and only those a game
//! asks for.
//!
//! Every game with monsters wrote the same chain by hand: run when hurt,
//! strike what is beside it, shoot what is not, hunt what it sees, search
//! where it lost it, go back to what it does when left alone, each guarded by
//! whether the kind can. [`Standard`] is that chain as a game's choices:
//! which steps its chain holds, and every number a step needs, the chance
//! of reaching for an ability, of throwing, of an idler's step, and how
//! far a scavenger goes. [`Repertoire`] is what one kind can do, read from
//! its parts. [`Standard::brain`] puts the two together in this order:
//!
//! 1. whatever a game puts [`first`](StandardBrain::first);
//! 2. [`FleeWhenHurt`], for a kind that runs, unless the chain flees
//!    after its attacks;
//! 3. [`Keep::enemies`], for a kind that keeps a span from its enemies;
//! 4. whatever a game puts
//!    [`before_attacks`](StandardBrain::before_attacks);
//! 5. [`UseAbility`], for a kind that knows one;
//! 6. [`MeleeAdjacent`], for a kind with a blow;
//! 7. [`ShootAtRange`], for a kind with a shot;
//! 8. [`ThrowAtRange`], for a kind whose wits throw;
//! 9. [`FleeWhenHurt`] here instead, when the chain flees after its
//!    attacks;
//! 10. [`Scavenge`], for a kind whose wits take things up;
//! 11. whatever a game puts [`before_hunt`](StandardBrain::before_hunt);
//! 12. [`Hunt`], or whatever a game puts
//!     [`instead_of_hunt`](StandardBrain::instead_of_hunt);
//! 13. [`SearchLastKnown`];
//! 14. whatever a game puts [`before_idle`](StandardBrain::before_idle);
//! 15. [`Idle`].
//!
//! A chain that keeps its span after its abilities,
//! [`Standard::keep_after_abilities`], has 3 in two places instead, for a
//! kind that uses what is ready and gives ground when nothing is:
//!
//! 1. whatever a game puts [`first`](StandardBrain::first);
//! 2. [`FleeWhenHurt`], unless the chain flees after its attacks;
//! 3. whatever a game puts
//!    [`before_attacks`](StandardBrain::before_attacks);
//! 4. [`UseAbility`], [`leaving_walking`](UseAbility::leaving_walking) to
//!    the keep beneath it;
//! 5. [`Keep::enemies`], [`gaining`](Keep::gaining): a step back only where
//!    it gains ground;
//! 6. [`MeleeAdjacent`], [`ShootAtRange`] and [`ThrowAtRange`];
//! 7. [`FleeWhenHurt`] here instead, when the chain flees after its
//!    attacks;
//! 8. [`Keep::enemies`] whole, so a kind with nothing to strike at may still
//!    step sideways;
//! 9. [`Scavenge`] and everything after it, as above.
//!
//! A kind that keeps no span has the same brain in either.
//!
//! A step is in the brain only when the chain holds it and the kind can
//! take it, so a kind that never runs has no `FleeWhenHurt` in its brain
//! rather than one that checks a threshold of nothing every turn. Nothing
//! is held unless the game says: [`Standard::NONE`] is an empty chain, and
//! the engine holds no number of its own for any step, so a step whose
//! number a game never gave is not in its chain whatever its kinds can
//! do. Running first is the order a kind said to run when hurt keeps its
//! word by; a game whose kinds trade a blow before they run says so with
//! [`Standard::flee_after_attacks`].
//!
//! Using it is optional: a game that wants another order builds its
//! [`Brain`] by hand, as it always could.

use std::sync::Arc;

use crate::ai::brain::{Brain, Tactic};
use crate::ai::tactics::{FleeWhenHurt, Hunt, Idle, Keep, MeleeAdjacent, Scavenge, SearchLastKnown, ShootAtRange, ThrowAtRange, UseAbility};
use crate::ai::valuation::Valuation;
use crate::ai::wits::Wits;
use crate::parts::KeepAway;

/// What one kind of actor can do, as a chain reads it: what switches each
/// step of [`Standard`] on for that kind.
///
/// Read from a kind's parts by the layer that holds them, or written by
/// hand by a game that keeps none. Nothing by default: a kind that never
/// runs, keeps no span, knows no ability, strikes nothing, shoots nothing
/// and is mindless, so no step is on for it until a field says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Repertoire {
    /// Percent health at or below which it runs; nought never runs.
    pub flee_at: i32,
    /// The span it keeps from its enemies.
    pub keep_away: Option<KeepAway>,
    /// Whether it knows any ability.
    pub abilities: bool,
    /// Whether it has a blow.
    pub melee: bool,
    /// Whether it has a shot.
    pub ranged: bool,
    /// What its mind is able to do, which says whether it throws and
    /// whether it takes things up.
    pub wits: Wits,
}

impl Default for Repertoire {
    fn default() -> Self {
        Self { flee_at: 0, keep_away: None, abilities: false, melee: false, ranged: false, wits: Wits::MINDLESS }
    }
}

/// Which steps of the standard chain a game's brains hold, and every
/// number a step needs: a game's choices, written once as a constant and
/// read for every kind.
///
/// Every field is off unless written, and [`NONE`](Self::NONE) is the
/// chain with nothing in it. A number is the game's rule, never the
/// engine's: how often a caster reaches for its ability, a thrower throws
/// and a wanderer steps, and how far a scavenger goes, so a step that needs
/// one is in the chain only once the game gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Standard {
    /// [`FleeWhenHurt`] at the kind's own threshold.
    pub flee: bool,
    /// Whether it flees after its attacks rather than before them: a kind
    /// that trades a blow with what stands beside it before it runs.
    pub flee_after_attacks: bool,
    /// [`Keep::enemies`] at the kind's own span.
    pub keep_away: bool,
    /// Whether that keep comes after its abilities rather than before them:
    /// a kind that uses what is ready and steps back when nothing is, and
    /// then only where that gains ground, with the whole keep after its
    /// attacks for one with nothing to strike at. Its
    /// [`UseAbility`] is then built
    /// [`leaving_walking`](UseAbility::leaving_walking), so it never spends
    /// a blink on ground it could walk. Nothing to a kind that keeps no
    /// span, or in a chain without [`keep_away`](Self::keep_away).
    pub keep_after_abilities: bool,
    /// [`UseAbility`], at this chance in percent on a turn one is ready.
    pub ability_chance: Option<u32>,
    /// Whether that one [`UseAbility`] is built
    /// [`with_carried`](UseAbility::with_carried) for a kind with
    /// [`Wits::USES`], weighing what it carries beside what it knows. A kind
    /// with no abilities still gets the one, in the same place, at
    /// `ability_chance` or, when that is unset, on every turn its scoring
    /// finds a use worth something; a caster never gets two.
    pub uses_carried: bool,
    /// [`MeleeAdjacent`].
    pub melee: bool,
    /// [`ShootAtRange`], on every turn there is a shot to take.
    pub shoot: bool,
    /// [`ThrowAtRange`], at this chance in percent on a turn a throw is
    /// there to be made.
    pub throw_chance: Option<u32>,
    /// [`Scavenge`], no further than this many steps.
    pub scavenge_reach: Option<i32>,
    /// [`Hunt`], unless a game puts something in its place.
    pub hunt: bool,
    /// [`SearchLastKnown`].
    pub search: bool,
    /// [`Idle`]: `Some(chance)` puts it in the brain, and is how often a
    /// drifting mode steps on a turn it has nothing better to do. `Hold`
    /// never reads it. Which mode a mind moves by is the mind's own
    /// [`Moving`](crate::ai::tactics::Moving) sense, not the brain's.
    pub idle_chance: Option<u32>,
}

impl Standard {
    /// The chain with nothing in it, which a game's own writes over:
    /// `Standard { melee: true, hunt: true, ..Standard::NONE }`.
    pub const NONE: Standard = Standard {
        flee: false,
        flee_after_attacks: false,
        keep_away: false,
        keep_after_abilities: false,
        ability_chance: None,
        uses_carried: false,
        melee: false,
        shoot: false,
        throw_chance: None,
        scavenge_reach: None,
        hunt: false,
        search: false,
        idle_chance: None,
    };

    /// The brain this chain makes for a kind that can do what `can` says,
    /// ready for a game's own tactics at the points the
    /// [module docs](self) name, and then [`build`](StandardBrain::build).
    pub fn brain<A: Copy + 'static>(&self, can: Repertoire) -> StandardBrain<A> {
        StandardBrain {
            chain: *self,
            can,
            first: Vec::new(),
            before_attacks: Vec::new(),
            before_hunt: Vec::new(),
            instead_of_hunt: Vec::new(),
            before_idle: Vec::new(),
            values: None,
        }
    }
}

impl Default for Standard {
    fn default() -> Self {
        Self::NONE
    }
}

/// A standard chain for one kind, with a game's own tactics at the points
/// it names, before it is built into a [`Brain`].
///
/// Each point keeps the order its tactics were given in.
pub struct StandardBrain<A: Copy> {
    chain: Standard,
    can: Repertoire,
    first: Vec<Box<dyn Tactic<A>>>,
    before_attacks: Vec<Box<dyn Tactic<A>>>,
    before_hunt: Vec<Box<dyn Tactic<A>>>,
    instead_of_hunt: Vec<Box<dyn Tactic<A>>>,
    before_idle: Vec<Box<dyn Tactic<A>>>,
    values: Option<Arc<dyn Valuation>>,
}

impl<A: Copy + PartialEq + 'static> StandardBrain<A> {
    /// Weighs what its abilities foresee by `values` rather than the
    /// engine's [`StandardValuation`](crate::ai::StandardValuation): a
    /// brain of a game's own judgement, which two brains of one kind may
    /// hold differently, one prizing its buffs and the other its damage.
    pub fn valuing(mut self, values: Arc<dyn Valuation>) -> Self {
        self.values = Some(values);
        self
    }

    /// `tactic` ahead of everything, running included: what nothing else a
    /// kind would do outranks, raising an alarm not yet raised or making
    /// off with what it stole.
    pub fn first(mut self, tactic: impl Tactic<A> + 'static) -> Self {
        self.first.push(Box::new(tactic));
        self
    }

    /// `tactic` after running and the span kept, and before every attack:
    /// what a kind that is staying to fight does before it strikes, mending
    /// or pointing what it carries. Where a chain flees after its attacks,
    /// running comes after this too, and where it keeps its span after its
    /// abilities, so does the span.
    pub fn before_attacks(mut self, tactic: impl Tactic<A> + 'static) -> Self {
        self.before_attacks.push(Box::new(tactic));
        self
    }

    /// `tactic` after every attack and before the hunt: what a kind does
    /// once nothing is in reach, keeping beside its pack or its leader.
    pub fn before_hunt(mut self, tactic: impl Tactic<A> + 'static) -> Self {
        self.before_hunt.push(Box::new(tactic));
        self
    }

    /// `tactic` where [`Hunt`] would be, which is then left out: what a
    /// kind does with what it sees instead of closing on it, rebuilding a
    /// wreck or hanging at the span it keeps. Several go in the order
    /// given.
    pub fn instead_of_hunt(mut self, tactic: impl Tactic<A> + 'static) -> Self {
        self.instead_of_hunt.push(Box::new(tactic));
        self
    }

    /// `tactic` after the search and before the idling: a route of the
    /// kind's own to walk when it has nothing else to do.
    pub fn before_idle(mut self, tactic: impl Tactic<A> + 'static) -> Self {
        self.before_idle.push(Box::new(tactic));
        self
    }

    /// The brain, in the order the [module docs](self) give.
    pub fn build(self) -> Brain<A> {
        let StandardBrain { chain, can, first, before_attacks, before_hunt, instead_of_hunt, before_idle, values } = self;
        let mut brain = Brain::new().with_all(first);
        let flee = (chain.flee && can.flee_at > 0).then_some(FleeWhenHurt::at(can.flee_at));
        if let Some(flee) = flee.filter(|_| !chain.flee_after_attacks) {
            brain = brain.then(flee);
        }
        let keep = can.keep_away.filter(|_| chain.keep_away).map(|keep| Keep::enemies(keep.within, keep.no_closer));
        // The keep goes in one place or the other, and a kind with none has
        // the same brain either way.
        let (keep_first, keep_later) = if chain.keep_after_abilities { (None, keep) } else { (keep, None) };
        if let Some(keep) = keep_first {
            brain = brain.then(keep);
        }
        brain = brain.with_all(before_attacks);
        let carried = chain.uses_carried && can.wits.has(Wits::USES);
        // A chance the game set covers what the mind knows and what it
        // carries alike; with none set, what it knows is never cast, as
        // before, and only what it carries is weighed, every turn.
        let casting = chain.ability_chance.filter(|_| can.abilities || carried);
        let tactic = match casting {
            Some(chance_pct) if carried => Some(UseAbility::new(chance_pct).with_carried()),
            Some(chance_pct) => Some(UseAbility::new(chance_pct)),
            None if carried => Some(UseAbility::new(100).carried_only()),
            None => None,
        };
        if let Some(tactic) = tactic {
            let tactic = if keep_later.is_some() { tactic.leaving_walking() } else { tactic };
            brain = brain.then(match values {
                Some(values) => tactic.valuing(values),
                None => tactic,
            });
        }
        if let Some(keep) = keep_later {
            brain = brain.then(keep.gaining());
        }
        if chain.melee && can.melee {
            brain = brain.then(MeleeAdjacent);
        }
        if chain.shoot && can.ranged {
            brain = brain.then(ShootAtRange::default());
        }
        if let Some(chance_pct) = chain.throw_chance.filter(|_| can.wits.has(Wits::THROWS)) {
            brain = brain.then(ThrowAtRange { chance_pct });
        }
        if let Some(flee) = flee.filter(|_| chain.flee_after_attacks) {
            brain = brain.then(flee);
        }
        if let Some(keep) = keep_later {
            brain = brain.then(keep);
        }
        // Fetching what it could use is for a kind that opted in, so a kind
        // that uses and picks up and takes nothing else fetches nothing in
        // a game that weighs nothing it carries.
        let fetches =
            can.wits.has(Wits::EQUIPS) || can.wits.has(Wits::PICKS_UP.with(Wits::THROWS)) || (carried && can.wits.has(Wits::PICKS_UP.with(Wits::USES)));
        if let Some(reach) = chain.scavenge_reach.filter(|_| fetches) {
            brain = brain.then(Scavenge { reach, uses: carried });
        }
        brain = brain.with_all(before_hunt);
        if !instead_of_hunt.is_empty() {
            brain = brain.with_all(instead_of_hunt);
        } else if chain.hunt {
            brain = brain.then(Hunt);
        }
        if chain.search {
            brain = brain.then(SearchLastKnown);
        }
        brain = brain.with_all(before_idle);
        if let Some(chance_pct) = chain.idle_chance {
            brain = brain.then(Idle { chance_pct });
        }
        brain
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::brain::{Decision, TacticCtx};
    use crate::ai::tactics::Hover;

    /// A tactic of a game's own, for the point before the idling.
    struct StandIn;

    impl<A: Copy> Tactic<A> for StandIn {
        fn name(&self) -> &'static str {
            "stand_in"
        }
        fn evaluate(&self, _: &mut TacticCtx<'_, A>) -> Option<Decision<A>> {
            None
        }
    }

    /// A chain holding every step, at numbers of a test's own.
    const EVERY: Standard = Standard {
        flee: true,
        flee_after_attacks: false,
        keep_away: true,
        keep_after_abilities: false,
        ability_chance: Some(40),
        uses_carried: false,
        melee: true,
        shoot: true,
        throw_chance: Some(50),
        scavenge_reach: Some(4),
        hunt: true,
        search: true,
        idle_chance: Some(30),
    };

    /// A kind that can do everything a step asks of one.
    fn capable() -> Repertoire {
        Repertoire { flee_at: 50, keep_away: Some(KeepAway { within: 5, no_closer: 3 }), abilities: true, melee: true, ranged: true, wits: Wits::SAPIENT }
    }

    fn names(brain: &Brain<u32>) -> Vec<&'static str> {
        brain.names().collect()
    }

    /// A caster that uses what it carries has one `use_ability`, and a kind
    /// with no abilities has that one in the same place, never two.
    #[test]
    fn a_standard_brain_that_uses_carried_things_has_one_use_ability_with_carried() {
        let chain = Standard { uses_carried: true, ..EVERY };
        let caster: Brain<u32> = chain.brain(capable()).build();
        assert_eq!(names(&caster).iter().filter(|n| **n == "use_ability").count(), 1);
        let bare = Repertoire { abilities: false, ..capable() };
        let kind: Brain<u32> = chain.brain(bare).build();
        assert_eq!(
            names(&kind),
            ["flee_when_hurt", "shadow", "use_ability", "melee_adjacent", "shoot_at_range", "throw_at_range", "scavenge", "hunt", "search_last_known", "idle"]
        );
        let unset: Brain<u32> = Standard { ability_chance: None, ..chain }.brain(bare).build();
        assert!(names(&unset).contains(&"use_ability"), "at a hundred when no chance is set");
        let witless: Brain<u32> = chain.brain(Repertoire { wits: Wits::SAPIENT.without(Wits::USES), abilities: false, ..capable() }).build();
        assert!(!names(&witless).contains(&"use_ability"), "without the wits to use things, none");
        let off: Brain<u32> = EVERY.brain(bare).build();
        assert!(!names(&off).contains(&"use_ability"), "and a game that does not opt in is as before");
    }

    /// A kind that uses and picks things up, and nothing else a scavenger
    /// fetches for, gets a `scavenge` in the standard place.
    #[test]
    fn a_standard_brain_that_uses_carried_things_scavenges_for_them() {
        let chain = Standard { uses_carried: true, ..EVERY };
        let user = Repertoire { wits: Wits::MINDLESS.with(Wits::USES).with(Wits::PICKS_UP), abilities: false, ..capable() };
        let brain: Brain<u32> = chain.brain(user).build();
        assert!(names(&brain).contains(&"scavenge"), "{:?}", names(&brain));
        let only_uses = Repertoire { wits: Wits::MINDLESS.with(Wits::USES), abilities: false, ..capable() };
        let brain: Brain<u32> = chain.brain(only_uses).build();
        assert!(!names(&brain).contains(&"scavenge"), "using alone fetches nothing");
        let brain: Brain<u32> = Standard { uses_carried: false, ..chain }.brain(user).build();
        assert!(!names(&brain).contains(&"scavenge"), "nor does a kind that uses and picks up without uses_carried");
    }

    /// A game's own tactics, put in through `first` and `before_attacks`,
    /// state their band in brain order beside the chain's: the first band
    /// stated is the band and the first flight the flight, so one put
    /// first outranks the chain's running and one before the attacks
    /// outranks the brawler's one cell.
    #[test]
    fn a_standard_brain_wants_the_first_band_its_tactics_state_in_brain_order() {
        use crate::ai::band::{Band, Wants};
        use crate::ai::tactics::{FleeWhenHurt, Keep};
        let chain = Standard { flee: true, melee: true, ..Standard::NONE };
        let can = Repertoire { flee_at: 50, melee: true, wits: Wits::SAPIENT, ..Repertoire::default() };
        let plain: Brain<u32> = chain.brain(can).build();
        assert_eq!(plain.wants(), Wants { band: Some(Band { near: 1, far: 1 }), flees_at: Some(50) }, "the brawler's cell and the chain's flight");
        let before: Brain<u32> = chain.brain(can).before_attacks(Keep::enemies(3, 2)).build();
        assert_eq!(before.wants().band, Some(Band { near: 2, far: 3 }), "a keep before the attacks outranks the blow");
        let first: Brain<u32> = chain.brain(can).first(FleeWhenHurt::at(20)).first(Keep::enemies(8, 4)).before_attacks(Keep::enemies(3, 2)).build();
        assert_eq!(first.wants(), Wants { band: Some(Band { near: 4, far: 8 }), flees_at: Some(20) }, "and what is put first outranks both");
    }

    /// A caster with no ability chance set, that weighs what it carries,
    /// weighs only that: the hundred it is weighed at never starts it
    /// casting what it knows, which with no chance it never cast.
    #[test]
    fn a_caster_with_no_chance_set_weighs_only_what_it_carries() {
        use crate::ai::brain::{NoFields, NoPredictAt};
        use crate::ai::snapshot::{ActorView, Snapshot, Vitals};
        use atglyph_core::{Id, Point};
        use rand::SeedableRng;
        let view = |id: u32, x: i32| ActorView::of(id, Point::new(x, 0), Some(Vitals { current: 10, max: 10 }), Some(Id::from_raw(0)));
        let mut s = Snapshot::alone(view(1, 0));
        s.enemies = vec![view(2, 4)];
        s.uses = vec![crate::ai::UseView::ability(
            Id::from_raw(0),
            crate::ability::Targeting { aim: crate::Aim::Foe, mode: atglyph_grid::TargetMode::Bolt { range: 8 }, sight: true },
            false,
        )];
        let chain = Standard { ability_chance: None, uses_carried: true, ..Standard::NONE };
        let can = Repertoire { abilities: true, wits: Wits::SAPIENT, ..Repertoire::default() };
        let brain: Brain<u32> = chain.brain(can).build();
        let mut rng = rand::rngs::StdRng::seed_from_u64(1);
        let mut ctx = crate::ai::TacticCtx {
            snapshot: &s,
            fields: &mut NoFields,
            can_step: &|_| true,
            blocks_shot: &|_| false,
            blocks_burst: &|_| false,
            bounds: atglyph_core::GridRect::new(0, 0, 20, 20),
            predict_at: &NoPredictAt,
            sees: &|_| true,
            rng: &mut rng,
        };
        assert_eq!(brain.deciding(&mut ctx).map(|(d, _)| d), None, "it carries nothing, and the bolt it knows is not cast");
        let set: Brain<u32> = Standard { ability_chance: Some(100), ..chain }.brain(can).build();
        assert!(matches!(set.deciding(&mut ctx).map(|(d, _)| d), Some(crate::ai::Decision::Ability { .. })), "with a chance set, it casts");
    }

    #[test]
    fn every_step_a_capable_kind_can_take_comes_in_the_standard_order() {
        let brain: Brain<u32> = EVERY.brain(capable()).build();
        assert_eq!(
            names(&brain),
            ["flee_when_hurt", "shadow", "use_ability", "melee_adjacent", "shoot_at_range", "throw_at_range", "scavenge", "hunt", "search_last_known", "idle"]
        );
    }

    #[test]
    fn a_step_is_in_only_when_the_chain_holds_it_and_the_kind_can_take_it() {
        let empty: Brain<u32> = Standard::NONE.brain(capable()).build();
        assert!(names(&empty).is_empty(), "nothing the game did not ask for: {:?}", names(&empty));
        let plain: Brain<u32> = EVERY.brain(Repertoire { melee: true, ..Repertoire::default() }).build();
        assert_eq!(names(&plain), ["melee_adjacent", "hunt", "search_last_known", "idle"], "a mindless biter that never runs");
    }

    #[test]
    fn a_chain_with_no_idle_chance_has_no_idle_step() {
        let chain = Standard { melee: true, hunt: true, ..Standard::NONE };
        assert_eq!(names(&chain.brain(capable()).build()), ["melee_adjacent", "hunt"]);
    }

    #[test]
    fn a_chain_that_flees_after_its_attacks_trades_its_blows_first() {
        let chain = Standard { flee_after_attacks: true, ..EVERY };
        let brain: Brain<u32> = chain.brain(Repertoire { flee_at: 30, melee: true, ranged: true, ..Repertoire::default() }).build();
        assert_eq!(names(&brain), ["melee_adjacent", "shoot_at_range", "flee_when_hurt", "hunt", "search_last_known", "idle"]);
    }

    #[test]
    fn a_games_own_tactic_before_the_attacks_comes_after_running_and_the_span_and_before_running_kept_for_after() {
        let ahead: Brain<u32> = EVERY.brain(capable()).before_attacks(Hover).build();
        assert_eq!(
            names(&ahead)[..5],
            ["flee_when_hurt", "shadow", "hover", "use_ability", "melee_adjacent"],
            "after running and the span, before the ability"
        );
        let after: Brain<u32> = Standard { flee_after_attacks: true, ..EVERY }.brain(capable()).before_attacks(Hover).build();
        assert_eq!(
            names(&after)[..7],
            ["shadow", "hover", "use_ability", "melee_adjacent", "shoot_at_range", "throw_at_range", "flee_when_hurt"],
            "running kept for after the attacks comes after it too"
        );
    }

    #[test]
    fn a_chain_that_keeps_after_its_abilities_casts_then_steps_back_then_strikes_then_sidesteps() {
        let chain = Standard { keep_after_abilities: true, ..EVERY };
        let brain: Brain<u32> = chain.brain(capable()).before_attacks(Hover).build();
        assert_eq!(
            names(&brain),
            [
                "flee_when_hurt",
                "hover",
                "use_ability",
                "shadow",
                "melee_adjacent",
                "shoot_at_range",
                "throw_at_range",
                "shadow",
                "scavenge",
                "hunt",
                "search_last_known",
                "idle"
            ]
        );
    }

    #[test]
    fn fleeing_after_the_attacks_comes_before_the_last_keep() {
        let chain = Standard { keep_after_abilities: true, flee_after_attacks: true, ..EVERY };
        let brain: Brain<u32> = chain.brain(capable()).build();
        assert_eq!(
            names(&brain)[..7],
            ["use_ability", "shadow", "melee_adjacent", "shoot_at_range", "throw_at_range", "flee_when_hurt", "shadow"],
            "a hurt mind runs before it slides along a wall"
        );
    }

    /// What `brain` chooses for a mind at `me` with `foes`, able to step
    /// where `can_step` says, and knowing one blink of six cells.
    fn blinker(
        brain: &Brain<u32>,
        me: atglyph_core::Point,
        foes: &[atglyph_core::Point],
        can_step: &dyn Fn(atglyph_core::Point) -> bool,
    ) -> Option<Decision<u32>> {
        use crate::ai::brain::{NoFields, PredictAt};
        use crate::ai::snapshot::{ActorView, Snapshot, Vitals};
        use crate::ai::valuation::{Expected, Impact, Prediction, Prospect, UseKey};
        use atglyph_core::Id;
        use rand::SeedableRng;
        /// Carries its user to where its flight lands, certain to.
        struct Blinks;
        impl PredictAt<u32> for Blinks {
            fn at(&self, _: UseKey<u32>, shape: &atglyph_grid::Footprint) -> Vec<Expected> {
                vec![Expected { chance: 100, outcome: Prospect { on_target: Impact::Unknown, on_user: Impact::Moves { to: shape.landing } } }]
            }
        }
        let view = |id: u32, at| ActorView::of(id, at, Some(Vitals { current: 10, max: 10 }), Some(Id::from_raw(0)));
        let mut s = Snapshot::alone(view(1, me));
        s.enemies = foes.iter().zip(2..).map(|(at, id)| view(id, *at)).collect();
        s.sort();
        s.wanted = brain.wants().now(s.wits, Some(100));
        let targeting = crate::ability::Targeting { aim: crate::Aim::Ground, mode: atglyph_grid::TargetMode::Bolt { range: 6 }, sight: false };
        s.uses = vec![crate::ai::UseView::ability(Id::from_raw(0), targeting, false)];
        let nothing = |on| Prediction { key: UseKey::Ability(Id::from_raw(0)), on, effects: vec![Expected { chance: 100, outcome: Prospect::NOTHING }] };
        s.predicted = (1..2 + foes.len() as u32).map(nothing).collect();
        let mut rng = rand::rngs::StdRng::seed_from_u64(1);
        let mut ctx = TacticCtx {
            snapshot: &s,
            fields: &mut NoFields,
            can_step: &|p| !foes.contains(&p) && can_step(p),
            blocks_shot: &|p| foes.contains(&p),
            blocks_burst: &|_| false,
            bounds: atglyph_core::GridRect::new(0, 0, 20, 20),
            predict_at: &Blinks,
            sees: &|_| true,
            rng: &mut rng,
        };
        brain.deciding(&mut ctx).map(|(d, _)| d)
    }

    /// Every turn reaching for its ability, whichever way the keep goes.
    fn casting(keep_after_abilities: bool) -> Standard {
        Standard { keep_after_abilities, ability_chance: Some(100), ..EVERY }
    }

    /// The switch is a keeper's alone: a brawler has no keep to leave the
    /// walking to, so it still blinks in to what it would strike.
    #[test]
    fn a_kind_that_keeps_no_span_is_the_same_whichever_way_the_keep_goes() {
        use atglyph_core::Point;
        let brawler = Repertoire { keep_away: None, ..capable() };
        let brains = [false, true].map(|after| casting(after).brain(brawler).build());
        assert_eq!(names(&brains[0]), names(&brains[1]));
        for brain in &brains {
            let chosen = blinker(brain, Point::new(2, 10), &[Point::new(10, 10)], &|_| true);
            assert!(matches!(chosen, Some(Decision::Ability { .. })), "eight off, it blinks in: {chosen:?}");
        }
        let unkept = Standard { keep_away: false, ..casting(true) };
        let chosen = blinker(&unkept.brain(Repertoire { ranged: false, ..capable() }).build(), Point::new(2, 10), &[Point::new(10, 10)], &|_| true);
        assert!(matches!(chosen, Some(Decision::Ability { .. })), "nor has a keeping kind in a chain with no keep: {chosen:?}");
    }

    /// The keeper's first keep gains ground or passes, its ability leaves
    /// the walking to it, and its last keep is the whole one.
    #[test]
    fn a_keeper_that_casts_first_steps_back_before_it_blinks_and_strikes_before_it_sidesteps() {
        use atglyph_core::{Point, geometry};
        let (me, foe) = (Point::new(10, 10), Point::new(11, 10));
        // A span the six-cell blink lands inside, so the blink is worth making.
        let keeper = Repertoire { keep_away: Some(KeepAway { within: 8, no_closer: 3 }), ..capable() };
        let brain = casting(true).brain(keeper).build();
        let Some(Decision::Step(back)) = blinker(&brain, me, &[foe], &|_| true) else { panic!("on open floor it steps back") };
        assert_eq!(geometry::chebyshev(back, foe), 2);
        // Walled in but for the cells either side, too narrow to blink from.
        let wall = |p: Point| p.x == 10 && (9..=11).contains(&p.y);
        assert_eq!(blinker(&brain, me, &[foe], &wall), Some(Decision::Attack(2)), "with no ground to gain it strikes");
        let unarmed = casting(true).brain(Repertoire { melee: false, ranged: false, ..keeper }).build();
        let slid = blinker(&unarmed, me, &[foe], &wall);
        assert!(matches!(slid, Some(Decision::Step(p)) if p.x == 10), "and with nothing to strike with it slides: {slid:?}");
        let first = blinker(&casting(false).brain(keeper).build(), me, &[foe], &wall);
        assert!(matches!(first, Some(Decision::Step(_))), "where a keep before the abilities slides first: {first:?}");
    }

    /// Between two foes no step gains ground on both, so the turn is the
    /// blow's, never a pace from one to the other.
    #[test]
    fn a_keeper_that_casts_first_strikes_when_a_foe_stands_on_each_side() {
        use atglyph_core::{Point, geometry};
        let me = Point::new(10, 10);
        let keeper = Repertoire { keep_away: Some(KeepAway { within: 8, no_closer: 3 }), ..capable() };
        let brain = casting(true).brain(keeper).build();
        // Open floor beside it and none past that, so no blink gets it clear.
        let chosen = blinker(&brain, me, &[Point::new(9, 10), Point::new(11, 10)], &|p| geometry::is_adjacent(me, p));
        assert!(matches!(chosen, Some(Decision::Attack(_))), "{chosen:?}");
    }

    #[test]
    fn a_games_own_tactics_land_at_the_points_it_names_and_one_in_place_of_the_hunt_leaves_the_hunt_out() {
        let brain: Brain<u32> = EVERY
            .brain(Repertoire { melee: true, ..Repertoire::default() })
            .first(Idle { chance_pct: 1 })
            .before_attacks(Hover)
            .before_hunt(Keep::allies(3, 1))
            .instead_of_hunt(Keep::enemies(6, 4))
            .instead_of_hunt(Hover)
            .before_idle(StandIn)
            .build();
        assert_eq!(names(&brain), ["idle", "hover", "melee_adjacent", "follow", "shadow", "hover", "search_last_known", "stand_in", "idle"]);
    }

    /// A valuation given to the chain is the one its ability tactic scores
    /// by: one that values nothing casts nothing, where the engine's own
    /// casts the bolt that would hurt the foe.
    #[test]
    fn a_valuation_given_to_the_chain_is_the_one_its_ability_tactic_scores_by() {
        use crate::ai::brain::{NoFields, NoPredictAt};
        use crate::ai::snapshot::{ActorView, Snapshot, Vitals};
        use crate::ai::valuation::{Expected, Impact, Party, Prediction, Prospect, Recipient};
        use atglyph_core::{Id, Point};
        use rand::SeedableRng;
        #[derive(Debug)]
        struct Indifferent;
        impl Valuation for Indifferent {
            fn damage(&self, _: i32, _: Party, _: &Recipient<'_>) -> i32 {
                0
            }
            fn heal(&self, _: i32, _: Party, _: &Recipient<'_>) -> i32 {
                0
            }
            fn status(&self, _: crate::StatusId, _: bool, _: Party, _: &Recipient<'_>) -> i32 {
                0
            }
            fn cleanse(&self, _: crate::StatusId, _: bool, _: Party, _: &Recipient<'_>) -> i32 {
                0
            }
        }
        let view = |id: u32, x: i32| ActorView::of(id, Point::new(x, 5), Some(Vitals { current: 10, max: 10 }), Some(Id::from_raw(0)));
        let mut s = Snapshot::alone(view(1, 0));
        s.enemies = vec![view(2, 4)];
        s.uses = vec![crate::ai::UseView::ability(
            Id::from_raw(0),
            crate::ability::Targeting { aim: crate::Aim::Foe, mode: atglyph_grid::TargetMode::Bolt { range: 8 }, sight: true },
            false,
        )];
        let outcome = Prospect::on(Impact::Damage(500));
        s.predicted = vec![Prediction { key: crate::ai::UseKey::Ability(Id::from_raw(0)), on: 2, effects: vec![Expected { chance: 100, outcome }] }];
        let caster = Standard { ability_chance: Some(100), ..Standard::NONE };
        let can = Repertoire { abilities: true, ..Repertoire::default() };
        let chosen = |brain: Brain<u32>| {
            let mut rng = rand::rngs::StdRng::seed_from_u64(1);
            let mut ctx = TacticCtx {
                snapshot: &s,
                fields: &mut NoFields,
                can_step: &|_| true,
                blocks_shot: &|_| false,
                blocks_burst: &|_| false,
                bounds: atglyph_core::GridRect::new(0, 0, 20, 20),
                predict_at: &NoPredictAt,
                sees: &|_| true,
                rng: &mut rng,
            };
            brain.deciding(&mut ctx).map(|(d, _)| d)
        };
        assert!(matches!(chosen(caster.brain(can).build()), Some(Decision::Ability { .. })), "the engine's own casts it");
        assert_eq!(chosen(caster.brain(can).valuing(Arc::new(Indifferent)).build()), None, "one that values nothing does not");
    }
}
