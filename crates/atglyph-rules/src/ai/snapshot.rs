//! What an actor knows this turn.

use std::any::Any;
use std::fmt::Debug;

use crate::ability::{AbilityId, Aim, Targeting};
use crate::ai::brain::Decision;
use crate::ai::valuation::{CastWeights, Prediction, UseKey};
use crate::ai::{Wanted, Wits};
use crate::damage::Resistances;
use crate::{FactionId, StatusId};
use atglyph_core::{Point, geometry};
use atglyph_grid::TargetMode;

/// Health as a mind reads it: what is left, and the most there can be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Vitals {
    /// What is left.
    pub current: i32,
    /// The most.
    pub max: i32,
}

impl Vitals {
    /// Health as a percentage.
    pub(crate) fn pct(&self) -> i32 {
        if self.max <= 0 { 0 } else { (self.current as i64 * 100 / self.max as i64) as i32 }
    }
}

/// One actor as another sees it.
///
/// Health and side are optional: a prop with a mind, a civilian in a game
/// with no combat, or anyone in a game with no factions is still someone
/// a mind can see and step round. A tactic that needs either asks.
///
/// What it resists, its armor, the statuses it holds and the ones it can
/// never be given are filled by the plugin that owns each, combat and
/// statuses, and are empty in a game without them: what an effect reads to
/// say what it would do to this actor, and a valuation to say what that is
/// worth.
#[derive(Debug, Clone, PartialEq)]
pub struct ActorView<A: Copy> {
    /// Who.
    pub id: A,
    /// Where.
    pub pos: Point,
    /// Its health, when it has any to lose.
    pub health: Option<Vitals>,
    /// Which side, when it takes one.
    pub faction: Option<FactionId>,
    /// What it resists, kind by kind.
    pub resists: Resistances,
    /// Its armor's average roll, gear included, rounded half up: what a
    /// prediction reckons a hit meets.
    pub armor: i32,
    /// The statuses it holds.
    pub statuses: Vec<StatusId>,
    /// The statuses it can never be given.
    pub immune_to: Vec<StatusId>,
    /// How much it wants each kind of outcome of a use; every weight a
    /// hundred when it has none.
    pub cast_weights: CastWeights,
}

impl<A: Copy> ActorView<A> {
    /// Someone with no health and no side.
    pub fn at(id: A, pos: Point) -> Self {
        Self {
            id,
            pos,
            health: None,
            faction: None,
            resists: Resistances::new(),
            armor: 0,
            statuses: Vec::new(),
            immune_to: Vec::new(),
            cast_weights: CastWeights::default(),
        }
    }

    /// Someone with `health`, if any, of `faction`, if any, and nothing
    /// else known of them yet.
    pub fn of(id: A, pos: Point, health: Option<Vitals>, faction: Option<FactionId>) -> Self {
        Self { health, faction, ..Self::at(id, pos) }
    }

    /// Health as a percentage, when it has health.
    pub fn hp_pct(&self) -> Option<i32> {
        self.health.map(|h| h.pct())
    }

    /// Whether it is below full health. False when its health is unknown,
    /// so a mind mends nothing it cannot see the wounds of.
    pub(crate) fn is_hurt(&self) -> bool {
        self.health.is_some_and(|h| h.current < h.max)
    }
}

/// Something the actor carries that it could throw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Missile<A: Copy> {
    /// The item.
    pub item: A,
    /// How far it reaches.
    pub range: i32,
    /// Whether it is loosed from a launcher the actor wears, a shot rather
    /// than a throw by hand, as an arrow from a worn bow.
    pub launched: bool,
}

/// A use the actor could make this turn, as a mind reads it: an ability it
/// knows or a thing it carries, how it is pointed, and whether it mends.
///
/// One shape for both, so a tactic weighs a rod as it weighs an ability,
/// by one rule, and only the [`Decision`] it ends in says which it was.
/// Like the rest of the snapshot it says nothing of what the use does
/// beyond the one thing a mind must know to use it on itself: a use
/// pointed somewhere is scored by what it foresees, or else by who its
/// footprint would land on, but one that lands on its user is worth making
/// only when its user is hurt and it mends.
///
/// A thing's use stays the thing's: a `UseView` is how a mind sees a use,
/// never a way for a thing to lend an ability, so the key says which it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UseView<A: Copy> {
    /// Which use: an ability, or a carried thing's.
    pub key: UseKey<A>,
    /// How it is pointed: its shape, its reach and what it wants under it.
    /// `None` only for a carried thing's use with no targeting of its own,
    /// which lands on its user where they stand.
    pub targeting: Option<Targeting>,
    /// Whether it mends whoever it lands on.
    pub mends: bool,
}

impl<A: Copy> UseView<A> {
    /// The ability `ability`, pointed as `targeting`, mending as `mends`.
    pub fn ability(ability: AbilityId, targeting: Targeting, mends: bool) -> Self {
        Self { key: UseKey::Ability(ability), targeting: Some(targeting), mends }
    }

    /// The use of `item`, pointed as `targeting`, or on its user where they
    /// stand for `None`, mending as `mends`.
    pub fn thing(item: A, targeting: Option<Targeting>, mends: bool) -> Self {
        Self { key: UseKey::Item(item), targeting, mends }
    }

    /// The thing whose use this is, `None` for an ability.
    pub fn item(&self) -> Option<A> {
        match self.key {
            UseKey::Item(item) => Some(item),
            UseKey::Ability(_) => None,
        }
    }

    /// How it is pointed, a use with no targeting of its own as one aimed
    /// at its user alone where they stand, which is where it lands.
    pub fn pointing(&self) -> Targeting {
        self.targeting.unwrap_or(Targeting { mode: TargetMode::Own, aim: Aim::SelfOnly, sight: false })
    }

    /// What a mind decides in making it at `at`: an ability aimed there, a
    /// thing used where its user stands when it has no targeting, and a
    /// thing used at `at` when it has any, a self-aimed one included, which
    /// the items resolver takes at its user's own cell.
    pub fn decision(&self, at: Point) -> Decision<A> {
        match (self.key, self.targeting) {
            (UseKey::Ability(ability), _) => Decision::Ability { ability, aim: at },
            (UseKey::Item(item), None) => Decision::UseItem(item),
            (UseKey::Item(item), Some(_)) => Decision::UseItemAt { item, at },
        }
    }
}

/// Something lying where the actor can see it, as far as a mind can tell
/// what it is worth.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ItemView<A: Copy> {
    /// The item.
    pub id: A,
    /// Where it lies.
    pub pos: Point,
    /// How far it reaches if thrown, when it can be.
    pub throw_range: Option<i32>,
    /// How much better off the actor would be wearing it than wearing what
    /// it would displace, when it can wear it at all. Above zero is better.
    pub gain: Option<i32>,
    /// Whether the actor could use it once carried, by the rule that
    /// decides what it may use of what it carries: its use asks for no
    /// other thing and nobody has said to leave it alone. Told only to a
    /// mind that uses and picks things up.
    pub usable: bool,
}

/// A thing standing where the actor can see it that is neither an actor
/// nor an item: a crate, a lever, a plate, a body.
///
/// Whose it is, is all the engine knows and all it will ever say. What a
/// prop is called, whether it can be opened, searched, stripped, rebuilt
/// or eaten, and whether it ever goes away are the game's, answered from
/// its own components on the same entity. A mind that wants to tell one
/// kind of prop from another reads a [`Sense`] the game pushed.
///
/// A body is one of these: what dies and stays is a prop, so a mind that
/// walks to wrecks and a mind that walks to crates read one list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PropView<A: Copy> {
    /// The prop.
    pub id: A,
    /// Where it stands.
    pub pos: Point,
    /// Whose it is, when the game has sides: the side of whatever died, for
    /// a body. `None` in a game with no factions, and for a crate, which
    /// takes no side.
    pub side: Option<FactionId>,
}

/// Something a game knows about the world that the engine has no word
/// for, pushed onto a [`Snapshot`] for the game's own tactic to read.
///
/// A scent, a post to return to, an alarm that was raised: any type at
/// all, found again by that type, so two games' senses cannot collide and
/// nothing is numbered. `Debug` so the trace of a decision can print it.
pub trait Sense: Debug + Send + Sync {
    /// Itself, for the downcast.
    fn as_any(&self) -> &dyn Any;
}

impl<T: Any + Debug + Send + Sync> Sense for T {
    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// The world from one actor's point of view, built once per turn.
///
/// Not `Clone` or `PartialEq`: a game's senses are boxed by type, and
/// nothing copies or compares a snapshot once it is built.
#[derive(Debug)]
pub struct Snapshot<A: Copy> {
    /// The actor deciding.
    pub me: ActorView<A>,
    /// Hostile actors it can see, nearest first.
    pub enemies: Vec<ActorView<A>>,
    /// Friendly actors it can see, nearest first.
    pub allies: Vec<ActorView<A>>,
    /// Everyone else it can see, nearest first: neutrals, and everyone in
    /// a game with no sides. Factions are allied with themselves, so a
    /// bystander on the actor's own side is an ally, not one of these.
    pub others: Vec<ActorView<A>>,
    /// The cell it stepped from on its last turn, if it stepped, so a
    /// wanderer does not step straight back.
    pub came_from: Option<Point>,
    /// What it could use this turn: the abilities it knows, in the order it
    /// learnt them, already narrowed to what it can afford, and then what it
    /// carries, in the order it was picked up, already narrowed to what the
    /// items resolver would let it use: carried, worn when it must be, and
    /// with a charge to spend. Never a thing whose use is made on another
    /// of its things, since nothing chooses which for a mind, and no thing
    /// at all for a mind without [`Wits::USES`]. Empty for most actors.
    pub uses: Vec<UseView<A>>,
    /// What each use would do to each actor in sight and to the actor
    /// itself, as its effects foresee it: what
    /// [`UseAbility`](crate::ai::tactics::UseAbility) weighs by a
    /// [`Valuation`](crate::ai::valuation::Valuation). An ability and an
    /// actor with none here is one whose effects say nothing of
    /// themselves, aimed by its footprint alone.
    pub predicted: Vec<Prediction<A>>,
    /// Where the freshest trail it is on leads: an enemy it knows about
    /// but cannot see, where it was last seen, or a sound, where it was
    /// heard. What a search walks toward. `None` for an actor that is
    /// tracking nothing, and always `None` in a game with neither stealth
    /// nor noise.
    pub last_known: Option<Point>,
    /// What the actor is able to do. A tactic that needs a capability asks
    /// here before it decides, whatever the brain it sits in would like.
    pub wits: Wits,
    /// What distance from its foes the mind wants this turn, from its
    /// brain and its health. [`Wanted::Anywhere`] until the engine's
    /// `begin_thinking` fills it.
    pub wanted: Wanted,
    /// What it carries that it could throw, less what it wears, which it
    /// fights with rather than throws. Empty for an actor with no bag,
    /// which is most of them.
    pub missiles: Vec<Missile<A>>,
    /// How far the actor's own shot carries, if it has one. Read from
    /// whatever it wields, or failing that its own, so a mind that picks up
    /// a rifle can shoot without its brain changing.
    pub reach: Option<i32>,
    /// What lies where it can see, nearest first.
    pub items: Vec<ItemView<A>>,
    /// What stands where it can see that is neither an actor nor an item,
    /// nearest first: crates, levers, plates, bodies. Empty in a game
    /// without props, and never holding one nobody has spotted.
    pub props: Vec<PropView<A>>,
    /// What the game knows that the engine does not, by type.
    pub senses: Vec<Box<dyn Sense>>,
}

impl<A: Copy + Ord> Snapshot<A> {
    /// Sorts enemies, allies, others, items and props nearest first, ties by position and
    /// then by identity, so two runs agree on what is "nearest" whatever
    /// order they were seen in: a pile of things on one cell is the normal
    /// case for items, and the first of them is what a scavenger takes.
    pub fn sort(&mut self) {
        let me = self.me.pos;
        let key = |v: &ActorView<A>| (geometry::chebyshev(me, v.pos), v.pos, v.id);
        self.enemies.sort_by_key(key);
        self.allies.sort_by_key(key);
        self.others.sort_by_key(key);
        self.items.sort_by_key(|i| (geometry::chebyshev(me, i.pos), i.pos, i.id));
        self.props.sort_by_key(|p| (geometry::chebyshev(me, p.pos), p.pos, p.id));
    }
}

impl<A: Copy> Snapshot<A> {
    /// A snapshot with nothing in sight, of a mind with the default wits.
    pub fn alone(me: ActorView<A>) -> Self {
        Self {
            me,
            enemies: Vec::new(),
            allies: Vec::new(),
            others: Vec::new(),
            came_from: None,
            uses: Vec::new(),
            predicted: Vec::new(),
            last_known: None,
            wits: Wits::default(),
            wanted: Wanted::Anywhere,
            missiles: Vec::new(),
            reach: None,
            items: Vec::new(),
            props: Vec::new(),
            senses: Vec::new(),
        }
    }

    /// Adds something the game knows. One per type: a second of the same
    /// type replaces the first, so a contributor that runs twice says one
    /// thing.
    pub fn add_sense<S: Sense + 'static>(&mut self, sense: S) {
        // Through the box: a `Box<dyn Sense>` is itself a `Sense`, and asked
        // directly it would answer with its own type.
        self.senses.retain(|s| !(**s).as_any().is::<S>());
        self.senses.push(Box::new(sense));
    }

    /// What the game knows of type `S`, if it said.
    pub fn sense<S: 'static>(&self) -> Option<&S> {
        self.senses.iter().find_map(|s| (**s).as_any().downcast_ref::<S>())
    }

    /// The actor deciding, then everyone it sees: its enemies, its allies
    /// and the rest, for a contributor that fills in what it owns of each.
    pub fn views_mut(&mut self) -> impl Iterator<Item = &mut ActorView<A>> {
        std::iter::once(&mut self.me).chain(&mut self.enemies).chain(&mut self.allies).chain(&mut self.others)
    }

    /// The actor deciding, then everyone it sees, in the order of
    /// [`views_mut`](Self::views_mut).
    pub fn views(&self) -> impl Iterator<Item = &ActorView<A>> {
        std::iter::once(&self.me).chain(&self.enemies).chain(&self.allies).chain(&self.others)
    }

    /// The nearest visible enemy.
    pub(crate) fn nearest_enemy(&self) -> Option<&ActorView<A>> {
        self.enemies.first()
    }

    /// The enemies standing next to the actor.
    pub fn adjacent_enemies(&self) -> impl Iterator<Item = &ActorView<A>> {
        self.enemies.iter().filter(move |e| geometry::is_adjacent(self.me.pos, e.pos))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sort is what lets a tactic take the first of a list and know it
    /// took the nearest, however the contributors happened to fill it.
    #[test]
    fn props_sort_nearest_first_whatever_order_they_were_seen_in() {
        let me = ActorView::at(1u32, Point::new(10, 10));
        let far = PropView { id: 2, pos: Point::new(10, 16), side: None };
        let near = PropView { id: 3, pos: Point::new(12, 10), side: None };
        let mut snapshot = Snapshot::alone(me);
        snapshot.props = vec![far, near];
        snapshot.sort();
        assert_eq!(snapshot.props, vec![near, far], "the nearer one comes first");
    }

    /// Two deaths on one cell leave two bodies, and a tactic that takes
    /// the first of them must take the same one on every run.
    #[test]
    fn props_on_one_cell_are_ordered_by_identity_so_two_runs_agree() {
        let me = ActorView::at(1u32, Point::new(0, 0));
        let cell = Point::new(3, 0);
        let later = PropView { id: 9, pos: cell, side: None };
        let earlier = PropView { id: 4, pos: cell, side: None };
        let mut snapshot = Snapshot::alone(me);
        snapshot.props = vec![later, earlier];
        snapshot.sort();
        assert_eq!(snapshot.props, vec![earlier, later], "the same one is first every run");
    }
}
