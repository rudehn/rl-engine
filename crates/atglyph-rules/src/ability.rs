//! Abilities: the second thing an actor can spend a turn on.
//!
//! The first is an attack, which the engine owns end to end. An ability is
//! that same sentence with every part named by data: a shape from
//! [`atglyph_grid::TargetMode`], a list of costs, a list of requirements, a
//! time, a cooldown, and a list of effects. A game writes them in RON and
//! never compiles anything to add one.
//!
//! Nothing here names a spell, mana or a cooldown's flavour. A cost is an
//! amount against a registered stat, so mana, stamina, power cells, nerve,
//! heat and powder are the same mechanism wearing different names, and the
//! engine cannot tell them apart.
//!
//! This module decides and never acts. It answers "may this be used, and
//! why not" over borrowed views of the user, and leaves paying, targeting
//! and landing to the layer that owns the world. What an effect *does*
//! lives in the Bevy layer, because doing it means writing to the world;
//! here an effect is a name, a chance and the RON its constructor will
//! parse.

use ron::extensions::Extensions;
use ron::options::Options;
use serde::Deserialize;

pub use ron::value::RawValue;

use atglyph_core::{Id, Point};
use atglyph_grid::{Footprint, TargetMode};

use crate::content::{ContentError, Named, Registry};
use crate::equip::SlotId;
use crate::faction::Relation;
use crate::names::Names;
use crate::stats::StatId;
use crate::status::{StatusId, Statuses};
use crate::tag::TagId;

/// What an ability wants under its footprint.
///
/// A closed set, deliberately, and not the closed taxonomy the plan
/// forbids: it enumerates the questions the faction matrix can answer
/// about a cell, the way [`TargetMode`] enumerates the shapes the geometry
/// can draw. Two values ask after allies because the matrix cannot say
/// whether the user counts as its own: a haste for the rest of a band must
/// never land on whoever casts it, and a mending spray should. Another
/// value would mean [`Relation`] had grown a fourth.
///
/// It exists so a mind can fire an ability it cannot understand. A tactic
/// scores a footprint by how many of the right things are in it and never
/// asks what the ability does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
pub enum Aim {
    /// The user, and no cursor.
    SelfOnly,
    /// Something the relation matrix calls hostile.
    #[default]
    Foe,
    /// Something it calls allied, never the user. Not chosen and not cast
    /// with no ally in reach, since the user is no fallback.
    Ally,
    /// Something it calls allied, the user included as its own ally.
    AllyOrSelf,
    /// A cell, whoever happens to be on it.
    Ground,
    /// Any actor at all.
    Anyone,
}

impl Aim {
    /// Whether an actor at `relation` to the user is what this ability is
    /// looking for. `None` is a cell with nobody on it.
    pub(crate) fn wants(self, relation: Option<Relation>) -> bool {
        match (self, relation) {
            (Aim::Ground, _) => true,
            (Aim::SelfOnly, _) => false,
            (_, None) => false,
            (Aim::Foe, Some(r)) => r == Relation::Hostile,
            (Aim::Ally | Aim::AllyOrSelf, Some(r)) => r == Relation::Allied,
            (Aim::Anyone, Some(_)) => true,
        }
    }

    /// Whether using this needs somewhere to point. False only for
    /// [`Aim::SelfOnly`], which is the whole reason the value exists: a
    /// cloak or a battle cry should not open a cursor.
    pub fn needs_cursor(self) -> bool {
        self != Aim::SelfOnly
    }

    /// Whether an actor standing under the footprint is hit.
    ///
    /// `relation` is how the actor stands to the user, `None` when either
    /// takes no side. The user is its own ally whatever the matrix says, so
    /// a spray aimed at allies or the user mends whoever sprays it and a
    /// burst on the ground burns whoever stands in it, the thrower
    /// included, while an ability aimed at a foe, or at allies alone, never
    /// catches its user. One rule for the resolver, the preview and the
    /// mind that scores a footprint.
    pub fn hits(self, relation: Option<Relation>, is_user: bool) -> bool {
        match self {
            Aim::SelfOnly => is_user,
            Aim::Ally if is_user => false,
            _ => self.wants(if is_user { Some(Relation::Allied) } else { relation }),
        }
    }

    /// Whether an actor is worth pointing this at: what a mind aims for and
    /// what the player's cursor opens on, so the two make the same choice.
    ///
    /// Narrower than [`hits`](Self::hits). An ability aimed at allies is
    /// worth pointing at an ally it would do good, and one aimed at the
    /// ground or at anyone only at a foe, because nothing else would want
    /// either pointed at it. Anything a footprint hits that is not worth
    /// hitting is harm.
    ///
    /// `helped` is what the ability foresees of doing an ally good, by
    /// [`helps`](crate::ai::helps): a mend on one that is hurt, a boon on
    /// one that lacks it and could hold it. Where nothing can be foreseen
    /// of the ability it is `None`, and an ally is worth it when `hurt`.
    pub fn worth_aiming_at(self, relation: Option<Relation>, is_user: bool, hurt: bool, helped: Option<bool>) -> bool {
        match self {
            Aim::SelfOnly => is_user,
            Aim::Ally | Aim::AllyOrSelf => helped.unwrap_or(hurt) && self.hits(relation, is_user),
            Aim::Foe | Aim::Ground | Aim::Anyone => !is_user && relation == Some(Relation::Hostile),
        }
    }

    /// Whether a cursor aiming this stops on something in sight when the
    /// player cycles through targets. `actor` is whether it is an actor
    /// rather than a thing lying about.
    ///
    /// Wider than [`worth_aiming_at`](Self::worth_aiming_at), which picks
    /// where the cursor opens: cycling offers everything the aim could be
    /// pointed at, so a player can mend an ally who is not yet hurt. An aim
    /// at the ground stops on anything in sight, things included, and never
    /// on bare cells, which are what the direction keys are for. Every other
    /// aim stops only on an actor it would hit.
    pub fn cycles_to(self, relation: Option<Relation>, is_user: bool, actor: bool) -> bool {
        match self {
            Aim::SelfOnly => false,
            Aim::Ground => !is_user,
            Aim::Foe | Aim::Ally | Aim::AllyOrSelf | Aim::Anyone => actor && self.hits(relation, is_user),
        }
    }
}

/// What a use spends. All or nothing: a use that cannot pay every cost
/// pays none of them.
///
/// Closed for the same reason [`Aim`] is. It enumerates what the engine
/// can decrement, and each arm is a subsystem it already owns. A game that
/// wants a sixth kind of fuel registers a stat and uses [`Cost::Pool`],
/// which is what every genre's fuel turns out to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cost {
    /// An amount off a registered stat held as a pool.
    Pool {
        /// Which pool.
        stat: StatId,
        /// How much.
        amount: i32,
    },
    /// Health, for the abilities that ought to hurt to use.
    Health {
        /// How much.
        amount: i32,
    },
    /// Items in the bag carrying a tag: a powder charge, a reagent, cash.
    Item {
        /// Which tag.
        tag: TagId,
        /// How many.
        count: u16,
    },
}

/// What must be true of the user before an ability may be used.
///
/// Each arm reads a table the engine already owns, so a shield bash can
/// learn it needs a shield and a shiv can learn it needs to be unseen
/// without either idea entering the engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Requirement {
    /// The user carries this status.
    Has(StatusId),
    /// The user does not.
    Lacks(StatusId),
    /// Something with this tag is equipped, in any slot.
    Wielding(TagId),
    /// Something with this tag is equipped in this slot.
    InSlot(SlotId, TagId),
    /// A stat is above a threshold.
    Above(StatId, i32),
}

/// One effect an ability lands, as the definition holds it.
///
/// The arguments stay unparsed here because tier 1 does not know what
/// effects exist; the layer that registered the effect parses them once,
/// at load, and a typo fails at startup naming the ability rather than at
/// the moment a player presses the key.
#[derive(Debug)]
pub struct EffectSpec {
    /// The registered name of the effect.
    pub kind: String,
    /// Percentage chance it lands, rolled per use.
    pub chance: u8,
    /// The RON its constructor will read.
    pub args: Box<RawValue>,
}

impl Clone for EffectSpec {
    fn clone(&self) -> Self {
        // RawValue has no Clone, and re-parsing text that parsed once
        // cannot fail.
        Self { kind: self.kind.clone(), chance: self.chance, args: parse_args(self.args.get_ron()).expect("it parsed once") }
    }
}

/// How an effect is written in any content file: `(kind: "Harm", chance:
/// 50, args: (..))`, with the chance certain and the arguments empty unless
/// given.
///
/// Deserialized here rather than by each file's own mirror of it, because
/// abilities are not the only thing that lands effects: a prop's trigger, an
/// offer it answers and a game's own item that is used all read the same
/// three fields, and a game whose item file grew an `on_use` list should not
/// have to write this struct again to read one.
///
/// The arguments stay unparsed text: which effect they belong to is known
/// here, what it wants of them is not, and the layer that registered the
/// effect reads them at load. What this does check is the chance, since 120
/// per cent is a typo wherever it appears.
impl<'de> Deserialize<'de> for EffectSpec {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let a = EffectRon::deserialize(deserializer)?;
        if a.chance > 100 {
            return Err(serde::de::Error::custom(format!("effect {:?} has a chance of {}, above 100", a.kind, a.chance)));
        }
        let args = parse_args(a.args.get_ron()).map_err(serde::de::Error::custom)?;
        Ok(Self { kind: a.kind, chance: a.chance, args })
    }
}

/// Where a trigger's effects land, around the cell its moment happened on.
///
/// `Here` is the one cell, which is a stim in the arm or a plate underfoot.
/// `Burst` is the disc an ability's `Ball` covers once it lands, so a
/// grenade and a fireball of one radius reach the same cells. Shapes
/// that need a direction, a cone or a line, have none to take here, since
/// a moment happens at a cell rather than along an aim.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
pub enum EffectArea {
    /// The cell it happened on.
    #[default]
    Here,
    /// Every cell within `radius` of it.
    Burst {
        /// How far it reaches, in cells.
        radius: i32,
    },
}

/// How a use is pointed: the shape it covers with its range inside it, what
/// it wants under that shape, and whether the cell it is pointed at must be
/// in sight.
///
/// The three answers an ability's own `mode`, `aim` and `sight` give,
/// gathered under the same three words so a thing's `use` trigger can give
/// them too: a thing used at somewhere is pointed, previewed and landed by
/// the rules a bolt an actor knows is, and not by a second set that could
/// drift from them. Written `(mode: Bolt(range: 7), aim: Ground, sight:
/// false)`, a foe and in sight unless it says otherwise, as an ability is.
/// A word nobody reads is an error rather than a default, since a misspelt
/// `aim` would otherwise aim at foes without a word said.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Targeting {
    /// The shape, its range inside it.
    pub mode: TargetMode,
    /// What it wants under the shape.
    #[serde(default)]
    pub aim: Aim,
    /// Whether the cell it is pointed at must be one its user can see.
    #[serde(default = "yes")]
    pub sight: bool,
}

/// What a use asks its user for, for a thing used on another of the
/// user's own things rather than where they stand or at somewhere: a polish
/// worked into a coat, a key cut to fit a lock.
///
/// The sibling of [`Targeting`], since a use is made at one thing, a cell
/// or one of its user's things, and never both. Written `(prompt: "Hone
/// which?", tag: "edge")`: the prompt is what the choice is asked under, in
/// the game's words, and the tag, when there is one, is what the thing
/// chosen must count as, resolved at load as every name in a content file
/// is. Absent, any thing its user carries but the one used will do. A word
/// nobody reads is an error, as it is in an aim.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Asks {
    /// What the choice is asked under.
    pub prompt: String,
    /// What the thing chosen must count as; absent, anything.
    #[serde(default)]
    pub tag: Option<crate::names::NameRef<crate::tag::TagDef>>,
}

/// A trigger as a content file writes it: `(on: "land", area: Burst(radius: 1))`,
/// with `look: (glyph: '*', color: (r: 255, g: 128, b: 0))` to be seen.
///
/// Read by any game's file and by the engine's prop loader alike, so a
/// grenade and a trap are written the same way. `on` stays a word until
/// the Bevy layer resolves it against the moments registered for the run,
/// the way an offer's verb does. `effects` is optional because a thing may
/// say what it contains once and let each trigger deliver it: a trigger
/// with no list of its own lands its carrier's shared list. A word nobody
/// reads is an error, as it is in a targeting, since every field here is
/// optional and a misspelt one would otherwise leave a staff landing on
/// whoever zapped it.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TriggerSpec {
    /// The moment that sets it off: `use`, `land`, `fire`, `hit`,
    /// `entered`, `destroyed`, or one a game registered.
    pub on: String,
    /// Where its effects land, around where the moment happened.
    #[serde(default)]
    pub area: EffectArea,
    /// How many times it may go off; absent, every time.
    #[serde(default)]
    pub fires: Option<u32>,
    /// What it lands; absent, its carrier's shared list.
    #[serde(default)]
    pub effects: Option<Vec<EffectSpec>>,
    /// What shows over the cells it lands on, and what flies there for a
    /// use that is aimed: a look's name, or an inline glyph and colour.
    /// Absent, nothing does, which is right for a trap nobody should see
    /// go off and wrong for a grenade, where the burst is the point.
    #[serde(default)]
    pub look: Option<crate::look::LookRef>,
    /// Hundredths of a step between pulses, for a `pulse` trigger only: a
    /// worn thing's own clock, not the turn a use spends. Required there
    /// and refused on any other moment, since nothing else comes round on
    /// its own.
    #[serde(default)]
    pub every: Option<u32>,
    /// How a `use` is pointed, for a thing used at somewhere rather than
    /// on its user where they stand: a bolt sent from the pack. Absent, a
    /// use lands on its user. Refused on any other moment, since only a
    /// use is pointed by whoever makes it: a landing is where the throw
    /// came down and a hit is whoever the shot struck. Still the thing's
    /// own trigger and not an ability it lends, so what it lands and what
    /// it spends stay the thing's.
    #[serde(default)]
    pub targeting: Option<Targeting>,
    /// What a `use` asks its user for, for a thing used on another of the
    /// user's own things: it still lands where its user stands, and what it
    /// was used on goes with it to its effects. Absent, a use asks for
    /// nothing. Refused on any other moment, as a targeting is, and beside
    /// one, since a use is made at a cell or at a thing and not both.
    #[serde(default)]
    pub asks: Option<Asks>,
    /// For a `land` trigger, that it lands only on whoever the throw
    /// struck, and on nobody when it struck nobody, whatever stands where
    /// it came to rest: a flask that acts on the one it broke over, and on
    /// nobody it missed or a shield turned aside from, though it lies at
    /// their feet. Its cells are where it came to rest as ever, so what it
    /// gives off still goes there. Refused on any other moment, as a
    /// targeting is, since only a throw strikes someone as it comes down.
    #[serde(default)]
    pub struck: bool,
}

/// An ability, as the engine reads it.
#[derive(Debug, Clone)]
pub struct AbilityDef {
    /// The name content refers to it by.
    pub name: String,
    /// What it is, in the game's words, for a menu. Empty when the game
    /// wrote none.
    pub description: String,
    /// How a use looks in flight and where it lands, for whatever draws
    /// it: a named look, or an inline glyph and colour. `None` leaves the
    /// look to the renderer's default.
    pub look: Option<crate::look::LookRef>,
    /// What it wants under its footprint.
    pub aim: Aim,
    /// The shape. Range lives inside the shape.
    pub mode: TargetMode,
    /// Whether the aim must be a cell the user can see. Off for a grenade
    /// over a wall.
    pub sight: bool,
    /// Whether a use is shown by the resolver: seen to fly to where it
    /// stopped, waiting in the air until it has been, and to burst over
    /// what it covered. Off for one whose effects show what they do
    /// themselves, a drain's beam or a body standing up, which lands at once
    /// and is seen only as its effects draw it.
    pub shown: bool,
    /// Everything that must be true of the user.
    pub requires: Vec<Requirement>,
    /// Everything a use spends.
    pub costs: Vec<Cost>,
    /// What the turn costs, in hundredths of a step, like every other
    /// clock in the engine.
    pub time: u32,
    /// Hundredths before it may be used again, counted from the moment
    /// of use rather than from the end of it, so a cooldown at or below
    /// `time` is no cooldown at all. Zero is none.
    pub cooldown: u32,
    /// What lands, in order.
    pub effects: Vec<EffectSpec>,
}

impl AbilityDef {
    /// How it is pointed: its shape, what it wants under it and whether
    /// its cell must be seen, in the form a thing's aimed use is written
    /// in, so the two are landed and refused by the one rule.
    pub fn targeting(&self) -> Targeting {
        Targeting { mode: self.mode, aim: self.aim, sight: self.sight }
    }
}

impl Named for AbilityDef {
    fn name(&self) -> &str {
        &self.name
    }
}

/// How an ability, a shot or a trigger looks when drawn: the glyph that
/// flies or bursts, and its colour. Content, like a monster's glyph, so it
/// lives with the definition rather than in a renderer's table of names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct ParticleLook {
    /// The glyph.
    pub glyph: char,
    /// Its colour.
    pub color: atglyph_grid::Rgb,
}

/// A registered ability id.
pub type AbilityId = Id<AbilityDef>;

/// Why an ability may not be used, one entry per reason.
///
/// Every reason, not the first: a panel that greys a row wants to say all
/// of what is wrong with it, and a player who is both out of mana and
/// missing a shield should be told both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blocked {
    /// An unmet requirement.
    Needs(Requirement),
    /// An unaffordable cost.
    Cannot(Cost),
    /// Used too recently; ready at this time on the turn clock.
    Cooling {
        /// Hundredths on the same clock the turn queue runs on.
        until: u32,
    },
    /// Nothing the ability aims at is in reach. Only the layer that can
    /// resolve a footprint produces this; the gate here never does.
    NoTarget,
    /// The aim is past where the shape reaches, or something in between
    /// stopped it short: the footprint landed somewhere other than where
    /// it was pointed. Refused rather than landed short, so a fireball
    /// never bursts on a spot the player did not choose. As with
    /// `NoTarget`, only the resolving layer produces this.
    OutOfReach,
}

/// What the gate reads about a user.
///
/// Borrowed rather than owned, and filled per call from whatever the
/// caller's components are, the way [`Combatant`](crate::forecast::Combatant)
/// is.
pub struct Gates<'a> {
    /// The statuses the user carries.
    pub statuses: &'a Statuses,
    /// Every slot and tag pair the user has equipped.
    pub worn: &'a [(SlotId, TagId)],
    /// The user's final stat values.
    pub stat: &'a dyn Fn(StatId) -> i32,
}

/// What the gate reads about what a user can spend.
pub struct Purse<'a> {
    /// Current value of a pool. Not the stat's maximum: the stat says how
    /// large the pool may be, this says what is in it.
    pub pool: &'a dyn Fn(StatId) -> i32,
    /// Health remaining. A cost may not reduce it below one.
    pub health: i32,
    /// How many items carrying a tag the user has.
    pub items: &'a dyn Fn(TagId) -> u16,
}

/// Every reason `def` may not be used right now, empty when it may.
///
/// `ready_at` is when the cooldown expires on the turn queue's clock and
/// `now` is that clock, so a cooldown is an absolute time rather than a
/// countdown: restoring the clock from a save restores every cooldown with
/// it, and nothing has to be ticked.
pub fn blocked(def: &AbilityDef, gates: &Gates<'_>, purse: &Purse<'_>, now: u32, ready_at: u32) -> Vec<Blocked> {
    let mut out = Vec::new();
    if ready_at > now {
        out.push(Blocked::Cooling { until: ready_at });
    }
    for r in &def.requires {
        let met = match *r {
            Requirement::Has(s) => gates.statuses.has(s),
            Requirement::Lacks(s) => !gates.statuses.has(s),
            Requirement::Wielding(tag) => gates.worn.iter().any(|(_, t)| *t == tag),
            Requirement::InSlot(slot, tag) => gates.worn.iter().any(|(s, t)| *s == slot && *t == tag),
            Requirement::Above(stat, n) => (gates.stat)(stat) > n,
        };
        if !met {
            out.push(Blocked::Needs(*r));
        }
    }
    for c in &def.costs {
        let afford = match *c {
            Cost::Pool { stat, amount } => (purse.pool)(stat) >= amount,
            Cost::Health { amount } => purse.health > amount,
            Cost::Item { tag, count } => (purse.items)(tag) >= count,
        };
        if !afford {
            out.push(Blocked::Cannot(*c));
        }
    }
    out
}

/// Every reason this particular aim would be refused, as opposed to the
/// ability: [`blocked`] answers whether it may be used at all, this whether
/// it may be used *here*.
///
/// `targeting` is how the use is pointed, an ability's own or a thing's
/// aimed use, `aim` the cell it is pointed at, `shape` the footprint that
/// aim resolved to and `sees_aim` whether the user can see `aim`, `None`
/// for a user with no sight to ask, which is a mind trusted with its
/// tactic's choice.
///
/// One rule for everyone who asks: the resolvers refuse an aim by it, the
/// targeting cursor previews the refusal by it, and a mind never points a
/// use where it says no. A tactic that kept a copy of any part of it
/// pointed uses the resolver then refused, and a refused use costs a mind
/// the turn it would choose the same aim again on.
///
/// A projectile that stopped short of where it was pointed, at its range or
/// on whatever stood in the way, is out of reach rather than landed where it
/// stopped, since nobody chose that spot; one that reached a wall it was
/// aimed at did get there. Out of reach comes first among the reasons: an
/// aim that stops short has no target under it either, and out of reach is
/// the one to act on. A shape with nowhere to go, such as a bolt pointed at
/// the caster's own feet, is refused rather than paid for, so the player
/// keeps the turn and a preview can say so before it is spent. A use aimed
/// at its user needs no footprint and no sight.
pub fn aim_blocked(targeting: Targeting, aim: Point, shape: &Footprint, sees_aim: Option<bool>) -> Vec<Blocked> {
    let pointed = targeting.aim.needs_cursor();
    let mut refused = Vec::new();
    if pointed && shape.reached.is_some_and(|got| got != aim) {
        refused.push(Blocked::OutOfReach);
    }
    let nowhere = pointed && shape.cells.is_empty();
    let unseen = pointed && targeting.sight && sees_aim == Some(false);
    if nowhere || unseen {
        refused.push(Blocked::NoTarget);
    }
    refused
}

/// Where a use that nothing in its targeting may refuse is made, pointed at
/// `aim` from `origin`: `aim` itself, unless its targeting wants the cell
/// seen and `sees` says it is not, and then the farthest cell along the
/// line there that is seen, `origin` when none is, as far as it may still
/// be pointed that way.
///
/// For a use whose user cannot know its targeting, a thing not yet known:
/// refusing it for a cell out of sight would tell the player it wants its
/// cell seen, as refusing it out of reach would tell its range. How far it
/// reaches needs no stop here, since the footprint already stops a flight
/// at its range along the line it was pointed down, and lands it there.
pub fn made_at(targeting: Targeting, origin: Point, aim: Point, sees: impl Fn(Point) -> bool) -> Point {
    if !targeting.sight || sees(aim) {
        return aim;
    }
    atglyph_core::geometry::line(origin, aim).skip(1).filter(|p| sees(*p)).last().unwrap_or(origin)
}

/// Parses one effect's arguments, with the same RON extensions the rest of
/// a content file is written with.
///
/// A raw value re-parses from its own text, and extensions declared at the
/// top of the file do not reach it, so an argument list would otherwise
/// follow different rules from the entry containing it.
pub fn parse_args(text: &str) -> Result<Box<RawValue>, ContentError> {
    RawValue::from_boxed_ron(text.into()).map_err(|e| ContentError::Parse(e.to_string()))
}

/// Reads one effect's arguments as `T`, under the file's extensions.
///
/// The loader hands this to whoever registered the effect, so a game's
/// effect parses its own arguments into its own type and gets a RON error
/// with a position when they are wrong.
pub fn read_args<T: serde::de::DeserializeOwned>(args: &RawValue) -> Result<T, String> {
    Options::default().with_default_extension(Extensions::IMPLICIT_SOME).from_str(args.get_ron()).map_err(|e| e.to_string())
}

/// An ability as authored, before its names are resolved.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Authored {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    look: Option<crate::look::Written>,
    #[serde(default)]
    aim: Aim,
    mode: TargetMode,
    #[serde(default = "yes")]
    sight: bool,
    #[serde(default = "yes")]
    shown: bool,
    #[serde(default)]
    requires: Vec<RequirementRon>,
    #[serde(default)]
    costs: Vec<CostRon>,
    #[serde(default = "one_step")]
    time: u32,
    #[serde(default)]
    cooldown: u32,
    #[serde(default)]
    effects: Vec<EffectRon>,
}

#[derive(Debug, Deserialize)]
enum CostRon {
    Pool(String, i32),
    Health(i32),
    Item(String, u16),
}

#[derive(Debug, Deserialize)]
enum RequirementRon {
    Has(String),
    Lacks(String),
    Wielding(String),
    InSlot(String, String),
    Above(String, i32),
}

#[derive(Debug, Deserialize)]
struct EffectRon {
    kind: String,
    #[serde(default = "hundred")]
    chance: u8,
    #[serde(default = "nothing")]
    args: Box<RawValue>,
}

fn yes() -> bool {
    true
}

fn one_step() -> u32 {
    atglyph_core::turn::BASE_ACTION_COST
}

fn hundred() -> u8 {
    100
}

fn nothing() -> Box<RawValue> {
    parse_args("()").expect("the unit is valid ron")
}

impl Named for Authored {
    fn name(&self) -> &str {
        &self.name
    }
}

/// Loads abilities from RON, resolving every name through `names`.
///
/// Reports every problem in the file at once rather than the first, so a
/// content file with three typos names three.
pub fn load(text: &str, names: &Names<'_>) -> Result<Registry<AbilityDef>, ContentError> {
    let authored: Registry<Authored> = Registry::from_ron_str(text)?;
    let mut errors = Vec::new();
    let mut defs = Vec::new();
    for (_, a) in authored.iter() {
        let mut costs = Vec::new();
        for c in &a.costs {
            match resolve_cost(c, names) {
                Ok(c) => costs.push(c),
                Err(e) => errors.push(format!("{}: {e}", a.name)),
            }
        }
        let mut requires = Vec::new();
        for r in &a.requires {
            match resolve_requirement(r, names) {
                Ok(r) => requires.push(r),
                Err(e) => errors.push(format!("{}: {e}", a.name)),
            }
        }
        let mut effects = Vec::new();
        for e in &a.effects {
            if e.chance > 100 {
                errors.push(format!("{}: effect {:?} has a chance of {}, above 100", a.name, e.kind, e.chance));
            }
            match parse_args(e.args.get_ron()) {
                Ok(args) => effects.push(EffectSpec { kind: e.kind.clone(), chance: e.chance, args }),
                Err(err) => errors.push(format!("{}: effect {:?} arguments: {err}", a.name, e.kind)),
            }
        }
        let look = match a.look.as_ref().map(|look| look.resolve(names)) {
            Some(Ok(look)) => Some(look),
            Some(Err(e)) => {
                errors.push(format!("{}: {e}", a.name));
                None
            }
            None => None,
        };
        if a.time == 0 {
            errors.push(format!("{}: a use that costs no time is a use that can be repeated forever", a.name));
        }
        defs.push(AbilityDef {
            name: a.name.clone(),
            description: a.description.clone(),
            look,
            aim: a.aim,
            mode: a.mode,
            sight: a.sight,
            shown: a.shown,
            requires,
            costs,
            time: a.time,
            cooldown: a.cooldown,
            effects,
        });
    }
    if !errors.is_empty() {
        return Err(ContentError::Invalid(errors));
    }
    Registry::from_defs(defs)
}

fn resolve_cost(c: &CostRon, names: &Names<'_>) -> Result<Cost, String> {
    Ok(match c {
        CostRon::Pool(name, amount) => Cost::Pool { stat: names.stat(name)?, amount: *amount },
        CostRon::Health(amount) => Cost::Health { amount: *amount },
        CostRon::Item(name, count) => Cost::Item { tag: names.tag(name)?, count: *count },
    })
}

fn resolve_requirement(r: &RequirementRon, names: &Names<'_>) -> Result<Requirement, String> {
    Ok(match r {
        RequirementRon::Has(name) => Requirement::Has(names.status(name)?),
        RequirementRon::Lacks(name) => Requirement::Lacks(names.status(name)?),
        RequirementRon::Wielding(name) => Requirement::Wielding(names.tag(name)?),
        RequirementRon::InSlot(slot, tag) => Requirement::InSlot(names.slot(slot)?, names.tag(tag)?),
        RequirementRon::Above(name, n) => Requirement::Above(names.stat(name)?, *n),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tag::TagDef;

    /// A field written that an ability does not have, `cooldwon` for
    /// `cooldown`, is refused naming it, rather than read as nothing.
    #[test]
    fn a_misspelled_field_in_an_ability_is_refused() {
        let refused = load(r#"[(name: "bolt", mode: Bolt(range: 6), cooldwon: 500)]"#, &Names::new()).unwrap_err().to_string();
        assert!(refused.contains("cooldwon"), "{refused}");
    }

    /// A trigger reads as its moment and nothing else when it takes the
    /// thing's shared list at its own feet, and as much more as it needs.
    #[test]
    fn a_trigger_reads_bare_or_with_an_area_a_fire_count_and_a_list_of_its_own() {
        let bare: TriggerSpec = ron::from_str(r#"(on: "use")"#).unwrap();
        assert_eq!((bare.on.as_str(), bare.area, bare.fires, bare.every), ("use", EffectArea::Here, None, None));
        assert!(bare.effects.is_none(), "no list of its own: it takes the shared one");
        let full: TriggerSpec = Options::default()
            .with_default_extension(Extensions::IMPLICIT_SOME)
            .from_str(r#"(on: "pulse", area: Burst(radius: 2), fires: 3, every: 1000, effects: [(kind: "Harm", args: (kind: "fire", roll: "1d4"))])"#)
            .unwrap();
        assert_eq!((full.area, full.fires, full.every), (EffectArea::Burst { radius: 2 }, Some(3), Some(1000)));
        assert_eq!(full.effects.as_ref().map(|e| e[0].kind.as_str()), Some("Harm"));
        assert!(bare.targeting.is_none() && full.targeting.is_none(), "a trigger with no targeting lands where its moment happened");
        assert!(!bare.struck && !full.struck, "and on everyone there, not only on whoever a throw struck");
    }

    /// A use is pointed in the words an ability is: a shape with its range,
    /// what it wants under it, and whether its cell must be seen, the last
    /// two a foe and yes unless the trigger says otherwise.
    #[test]
    fn a_use_trigger_is_aimed_in_the_abilities_own_words() {
        let parse = |text: &str| -> Result<TriggerSpec, _> { Options::default().with_default_extension(Extensions::IMPLICIT_SOME).from_str(text) };
        let read = |text: &str| -> TriggerSpec { parse(text).unwrap() };
        let bolt = read(r#"(on: "use", targeting: (mode: Bolt(range: 7)))"#);
        assert_eq!(bolt.targeting, Some(Targeting { mode: TargetMode::Bolt { range: 7 }, aim: Aim::Foe, sight: true }));
        let lob = read(r#"(on: "use", targeting: (mode: Ball(range: 5, radius: 1), aim: Ground, sight: false))"#);
        assert_eq!(lob.targeting, Some(Targeting { mode: TargetMode::Ball { range: 5, radius: 1 }, aim: Aim::Ground, sight: false }));
        let mend = |aim: &str| read(&format!(r#"(on: "use", targeting: (mode: Bolt(range: 7), aim: {aim}))"#)).targeting.map(|t| t.aim);
        assert_eq!((mend("Ally"), mend("AllyOrSelf")), (Some(Aim::Ally), Some(Aim::AllyOrSelf)), "an ally, or an ally or the user");
        assert!(parse(r#"(on: "use", targeting: (mode: Bolt(range: 7), aimm: Ally))"#).is_err(), "a misspelt word in a targeting is an error, not a foe");
        assert!(parse(r#"(on: "use", aim: (mode: Bolt(range: 7)))"#).is_err(), "and a misspelt word on the trigger, not a use that lands on its user");
    }

    /// A use asks for one of its user's things under the words the game
    /// writes the choice in, and by a tag the thing must carry, resolved at
    /// load as every name in a content file is: a tag nobody registered and
    /// a misspelt word each fail the load rather than offer anything at all.
    #[test]
    fn a_use_trigger_asks_for_a_thing_under_its_prompt_and_by_a_tag_resolved_at_load() {
        let tags = Registry::from_defs(vec![TagDef::new("kit"), TagDef::new("edge")]).unwrap();
        let names = Names::new().tags(&tags);
        let specs: Vec<TriggerSpec> =
            names.load_list(r#"[(on: "use", asks: (prompt: "Hone which?", tag: "edge")), (on: "use", asks: (prompt: "Patch which?"))]"#).unwrap();
        assert_eq!(specs[0].asks, Some(Asks { prompt: "Hone which?".to_string(), tag: Some(crate::NameRef::from(tags.expect("edge"))) }));
        assert_eq!(specs[1].asks.as_ref().map(|a| a.tag), Some(None), "any thing, when no tag is given");
        assert!(names.load_list::<TriggerSpec>(r#"[(on: "use", asks: (prompt: "Hone which?", tag: "edgy"))]"#).is_err(), "an unknown tag");
        assert!(names.load_list::<TriggerSpec>(r#"[(on: "use", asks: (prompt: "Hone which?", tagg: "edge"))]"#).is_err(), "a misspelt word");
        let bare: TriggerSpec = ron::from_str(r#"(on: "use")"#).unwrap();
        assert!(bare.asks.is_none(), "a use that asks for nothing lands on its user");
    }
    use crate::damage::DamageKind;
    use crate::equip::SlotDef;
    use crate::stats::StatDef;
    use crate::status::StatusDef;

    /// The five registries an ability names, and the lookup over them.
    struct World {
        stats: Registry<StatDef>,
        statuses: Registry<StatusDef>,
        tags: Registry<TagDef>,
        slots: Registry<SlotDef>,
        kinds: Registry<DamageKind>,
    }

    impl World {
        fn new() -> Self {
            Self {
                stats: Registry::from_defs(vec![StatDef::new("mana", 20), StatDef::new("grit", 3)]).unwrap(),
                statuses: Registry::from_defs(vec![StatusDef::new("spotted"), StatusDef::new("braced")]).unwrap(),
                tags: Registry::from_defs(vec![TagDef::new("shield"), TagDef::new("powder")]).unwrap(),
                slots: Registry::from_defs(vec![SlotDef::new("off hand")]).unwrap(),
                kinds: Registry::from_defs(vec![DamageKind::new("fire")]).unwrap(),
            }
        }
    }

    impl World {
        fn names(&self) -> Names<'_> {
            Names::new().stats(&self.stats).statuses(&self.statuses).tags(&self.tags).slots(&self.slots).damage_kinds(&self.kinds)
        }
    }

    const RON: &str = r#"#![enable(implicit_some)]
[
    (
        name: "fireball",
        mode: Ball(range: 8, radius: 2),
        costs: [Pool("mana", 12)],
        cooldown: 300,
        effects: [(kind: "Harm", args: (kind: "fire", roll: "6d6"))],
    ),
    (
        name: "shield bash",
        mode: Adjacent,
        requires: [InSlot("off hand", "shield")],
        costs: [Pool("grit", 1)],
        effects: [(kind: "Shove", chance: 60, args: (cells: 1))],
    ),
    (
        name: "brace",
        aim: SelfOnly,
        mode: Own,
        effects: [(kind: "Afflict", args: (status: "braced", turns: 5))],
    ),
]"#;

    fn defs() -> (World, Registry<AbilityDef>) {
        let w = World::new();
        let r = load(RON, &w.names()).expect("the file loads");
        (w, r)
    }

    /// Nothing an author writes is an id: every name in the file is
    /// resolved through the game's own registries at load.
    #[test]
    fn a_file_of_names_becomes_a_registry_of_ids() {
        let (w, r) = defs();
        let fireball = r.get(r.expect("fireball"));
        assert_eq!(fireball.mode, TargetMode::Ball { range: 8, radius: 2 });
        assert_eq!(fireball.costs, vec![Cost::Pool { stat: w.stats.expect("mana"), amount: 12 }]);
        assert_eq!(fireball.aim, Aim::Foe, "the default");
        assert!(fireball.sight, "the default");
        assert_eq!(fireball.time, atglyph_core::turn::BASE_ACTION_COST, "the default");
        assert_eq!(fireball.effects[0].chance, 100, "the default");
        assert_eq!(
            fireball.targeting(),
            Targeting { mode: TargetMode::Ball { range: 8, radius: 2 }, aim: Aim::Foe, sight: true },
            "how it is pointed, gathered as a thing's aimed use writes it"
        );
        let bash = r.get(r.expect("shield bash"));
        assert_eq!(bash.requires, vec![Requirement::InSlot(w.slots.expect("off hand"), w.tags.expect("shield"))]);
        assert_eq!(bash.effects[0].chance, 60);
        assert_eq!(r.get(r.expect("brace")).aim, Aim::SelfOnly);
    }

    /// An effect's arguments are the game's to parse, under the same RON
    /// rules as the file they sit in.
    #[test]
    fn effect_arguments_are_read_by_whoever_registered_the_effect() {
        #[derive(Debug, Deserialize, PartialEq)]
        struct Harm {
            kind: String,
            roll: String,
            #[serde(default)]
            crit: Option<bool>,
        }
        let (_, r) = defs();
        let fireball = r.get(r.expect("fireball"));
        let harm: Harm = read_args(&fireball.effects[0].args).expect("the arguments read");
        assert_eq!(harm, Harm { kind: "fire".into(), roll: "6d6".into(), crit: None });
        let wrong: Result<Harm, String> = read_args(&r.get(r.expect("brace")).effects[0].args);
        assert!(wrong.is_err(), "an Afflict's arguments are not a Harm's");
    }

    /// A content file with several mistakes reports all of them, because
    /// fixing one at a time is how a morning goes.
    #[test]
    fn every_unknown_name_in_a_file_is_reported_at_once() {
        let w = World::new();
        let bad = r#"[
            (name: "a", mode: Own, costs: [Pool("wisdom", 1)]),
            (name: "b", mode: Own, requires: [Has("burning")], costs: [Item("gunpowder", 1)]),
            (name: "c", mode: Own, time: 0),
            (name: "d", mode: Own, effects: [(kind: "Harm", chance: 140, args: ())]),
        ]"#;
        let err = load(bad, &w.names()).expect_err("it does not load");
        let ContentError::Invalid(errs) = err else { panic!("expected a validation failure, got {err:?}") };
        assert_eq!(errs.len(), 5, "{errs:#?}");
        assert!(errs.iter().any(|e| e.contains("unknown stat \"wisdom\"")), "{errs:#?}");
        assert!(errs.iter().any(|e| e.contains("unknown status \"burning\"")), "{errs:#?}");
        assert!(errs.iter().any(|e| e.contains("unknown tag \"gunpowder\"")), "{errs:#?}");
        assert!(errs.iter().any(|e| e.contains("costs no time")), "{errs:#?}");
        assert!(errs.iter().any(|e| e.contains("above 100")), "{errs:#?}");
    }

    fn purse<'a>(pool: &'a dyn Fn(StatId) -> i32, items: &'a dyn Fn(TagId) -> u16) -> Purse<'a> {
        Purse { pool, health: 10, items }
    }

    /// The gate answers with every reason at once, so a panel can print
    /// all of what is wrong with a row rather than the first thing.
    #[test]
    fn the_gate_reports_every_reason_a_use_is_refused() {
        let (w, r) = defs();
        let bash = r.get(r.expect("shield bash"));
        let mana = w.stats.expect("mana");
        let grit = w.stats.expect("grit");
        let empty = Statuses::default();
        let none: &dyn Fn(StatId) -> i32 = &|_| 0;
        let no_items: &dyn Fn(TagId) -> u16 = &|_| 0;

        // Nothing worn, no grit, and used a moment ago.
        let gates = Gates { statuses: &empty, worn: &[], stat: &|_| 0 };
        let reasons = blocked(bash, &gates, &purse(none, no_items), 100, 400);
        assert_eq!(reasons.len(), 3, "{reasons:?}");
        assert!(reasons.contains(&Blocked::Cooling { until: 400 }));
        assert!(reasons.contains(&Blocked::Needs(Requirement::InSlot(w.slots.expect("off hand"), w.tags.expect("shield")))));
        assert!(reasons.contains(&Blocked::Cannot(Cost::Pool { stat: grit, amount: 1 })));

        // A shield on the arm, grit in the tank, and the cooldown expired.
        let worn = [(w.slots.expect("off hand"), w.tags.expect("shield"))];
        let gates = Gates { statuses: &empty, worn: &worn, stat: &|_| 0 };
        let full: &dyn Fn(StatId) -> i32 = &|s| if s == grit { 3 } else { 20 };
        assert!(blocked(bash, &gates, &purse(full, no_items), 400, 400).is_empty(), "ready at exactly now is ready");
        assert_ne!(mana, grit, "the two pools are told apart by id, not by name");
    }

    /// Health is the one cost that may not be paid in full: an ability
    /// that would kill its user is refused rather than lethal.
    #[test]
    fn a_cost_in_health_may_never_be_the_last_of_it() {
        let w = World::new();
        let r = load(r#"[(name: "blood pact", mode: Own, costs: [Health(10)])]"#, &w.names()).unwrap();
        let def = r.get(r.expect("blood pact"));
        let empty = Statuses::default();
        let gates = Gates { statuses: &empty, worn: &[], stat: &|_| 0 };
        let pool: &dyn Fn(StatId) -> i32 = &|_| 0;
        let items: &dyn Fn(TagId) -> u16 = &|_| 0;
        let at = |health| blocked(def, &gates, &Purse { pool, health, items }, 0, 0);
        assert!(at(11).is_empty(), "eleven pays ten and lives");
        assert_eq!(at(10).len(), 1, "ten would leave nothing");
        assert_eq!(at(3).len(), 1);
    }

    /// What a mind needs from an ability it cannot understand.
    #[test]
    fn aim_says_what_belongs_under_a_footprint() {
        assert!(Aim::Foe.wants(Some(Relation::Hostile)));
        assert!(!Aim::Foe.wants(Some(Relation::Allied)));
        assert!(!Aim::Foe.wants(None), "an empty cell is not a foe");
        assert!(Aim::AllyOrSelf.wants(Some(Relation::Allied)));
        assert!(Aim::Anyone.wants(Some(Relation::Neutral)));
        assert!(Aim::Ground.wants(None), "a cell is a target in itself");
        assert!(!Aim::SelfOnly.wants(Some(Relation::Hostile)));
        assert!(!Aim::SelfOnly.needs_cursor());
        assert!(Aim::Ground.needs_cursor());
    }

    #[test]
    fn an_ally_aim_never_counts_its_user() {
        assert!(!Aim::Ally.hits(None, true), "an ally, never the one aiming");
        assert!(Aim::AllyOrSelf.hits(None, true), "where the user is its own ally");
        assert!(Aim::Ally.hits(Some(Relation::Allied), false));
        assert!(!Aim::Ally.cycles_to(Some(Relation::Allied), true, true), "nor does the cursor stop on the user");
    }

    #[test]
    fn an_ally_aim_is_not_worth_its_hurt_user() {
        assert!(!Aim::Ally.worth_aiming_at(None, true, true, None));
        assert!(Aim::AllyOrSelf.worth_aiming_at(None, true, true, None));
    }

    #[test]
    fn the_user_stands_in_its_own_footprint_as_its_own_ally() {
        assert!(Aim::AllyOrSelf.hits(Some(Relation::Hostile), true), "an ally to itself whatever the matrix says");
        assert!(Aim::Ground.hits(None, true), "the ground does not step aside for the thrower");
        assert!(Aim::Anyone.hits(None, true));
        assert!(!Aim::Foe.hits(None, true), "a foe-aimed shape never catches its user");
        assert!(!Aim::Foe.hits(Some(Relation::Allied), false), "nor an ally");
        assert!(Aim::SelfOnly.hits(None, true));
        assert!(!Aim::SelfOnly.hits(Some(Relation::Allied), false), "and a self ability nobody else");
    }

    #[test]
    fn what_is_worth_aiming_at_is_always_something_the_footprint_hits() {
        assert!(Aim::AllyOrSelf.worth_aiming_at(None, true, true, None), "a hurt user mends itself");
        assert!(!Aim::AllyOrSelf.worth_aiming_at(Some(Relation::Allied), false, false, None), "a whole ally is not worth a heal");
        assert!(Aim::AllyOrSelf.worth_aiming_at(Some(Relation::Allied), false, false, Some(true)), "but is worth a boon it lacks");
        assert!(!Aim::AllyOrSelf.worth_aiming_at(Some(Relation::Allied), false, true, Some(false)), "and a hurt one nothing would help is not worth either");
        assert!(Aim::Ground.worth_aiming_at(Some(Relation::Hostile), false, false, None));
        assert!(!Aim::Ground.worth_aiming_at(Some(Relation::Allied), false, true, None), "an ally is hit only by mistake");
        assert!(!Aim::Anyone.worth_aiming_at(None, true, true, None), "and so is the thrower");
        for aim in [Aim::SelfOnly, Aim::Foe, Aim::Ally, Aim::AllyOrSelf, Aim::Ground, Aim::Anyone] {
            for relation in [None, Some(Relation::Hostile), Some(Relation::Neutral), Some(Relation::Allied)] {
                for (is_user, hurt) in [(false, false), (false, true), (true, false), (true, true)] {
                    if aim.worth_aiming_at(relation, is_user, hurt, None) {
                        assert!(aim.hits(relation, is_user), "{aim:?} aims at {relation:?} (user: {is_user}) and would pass it by");
                    }
                }
            }
        }
    }

    #[test]
    fn cycling_stops_on_whatever_an_aim_opens_on_and_an_aim_at_the_ground_on_anything() {
        for aim in [Aim::Foe, Aim::Ally, Aim::AllyOrSelf, Aim::Ground, Aim::Anyone] {
            for relation in [None, Some(Relation::Hostile), Some(Relation::Neutral), Some(Relation::Allied)] {
                for (is_user, hurt) in [(false, false), (false, true), (true, false), (true, true)] {
                    if aim.worth_aiming_at(relation, is_user, hurt, None) {
                        assert!(aim.cycles_to(relation, is_user, true), "{aim:?} opens on {relation:?} (user: {is_user}) and would cycle past it");
                    }
                }
            }
        }
        assert!(Aim::Ground.cycles_to(None, false, false), "a thing lying about, for an aim at the ground");
        assert!(!Aim::Ground.cycles_to(Some(Relation::Hostile), true, true), "but never the user");
        assert!(!Aim::Foe.cycles_to(None, false, false), "an aim at foes has no use for things");
        assert!(Aim::AllyOrSelf.cycles_to(Some(Relation::Allied), false, true), "a whole ally, which it does not open on");
        assert!(Aim::AllyOrSelf.cycles_to(Some(Relation::Hostile), true, true), "and the user, its own ally");
        assert!(!Aim::SelfOnly.cycles_to(None, true, true), "no cursor, nothing to cycle");
    }

    #[test]
    fn an_aim_with_nowhere_to_go_or_out_of_sight_is_refused_once() {
        let world = World::new();
        let defs = load(
            r#"[
                (name: "bolt", mode: Bolt(range: 6), effects: []),
                (name: "lob", mode: Bolt(range: 6), sight: false, effects: []),
                (name: "steel", aim: SelfOnly, mode: Bolt(range: 6), effects: []),
            ]"#,
            &world.names(),
        )
        .unwrap();
        let get = |name: &str| defs.get(defs.expect(name)).targeting();
        let (bolt, lob, steel) = (get("bolt"), get("lob"), get("steel"));
        let at = Point::new(3, 0);
        let shape = |cells: Vec<Point>| Footprint { cells, path: Vec::new(), reached: Some(at), landing: Some(at) };
        let (some, none) = (shape(vec![at]), shape(Vec::new()));
        assert_eq!(aim_blocked(bolt, at, &none, Some(true)), vec![Blocked::NoTarget], "nowhere to fly");
        assert_eq!(aim_blocked(bolt, at, &some, Some(false)), vec![Blocked::NoTarget], "out of sight");
        assert_eq!(aim_blocked(bolt, at, &none, Some(false)), vec![Blocked::NoTarget], "both, and still said once");
        assert!(aim_blocked(bolt, at, &some, None).is_empty(), "a user with no sight to ask is trusted");
        assert!(aim_blocked(lob, at, &some, Some(false)).is_empty(), "an ability that needs no sight");
        assert!(aim_blocked(steel, at, &none, Some(false)).is_empty(), "and one aimed at its user needs neither");
    }

    /// A flight that stops short of the cell it was pointed at is out of
    /// reach, first among the reasons; one that got there is not, and a use
    /// aimed at its user is never out of reach.
    #[test]
    fn an_aim_its_flight_stops_short_of_is_out_of_reach_first() {
        let world = World::new();
        let defs = load(
            r#"[
                (name: "bolt", mode: Bolt(range: 6), effects: []),
                (name: "steel", aim: SelfOnly, mode: Bolt(range: 6), effects: []),
            ]"#,
            &world.names(),
        )
        .unwrap();
        let get = |name: &str| defs.get(defs.expect(name)).targeting();
        let (bolt, steel) = (get("bolt"), get("steel"));
        let (aim, short) = (Point::new(9, 0), Point::new(6, 0));
        let stopped = Footprint { cells: vec![short], path: vec![short], reached: Some(short), landing: Some(short) };
        assert_eq!(aim_blocked(bolt, aim, &stopped, Some(true)), vec![Blocked::OutOfReach], "stopped short");
        let stopped_unseen = Footprint { cells: Vec::new(), ..stopped.clone() };
        assert_eq!(aim_blocked(bolt, aim, &stopped_unseen, Some(false)), vec![Blocked::OutOfReach, Blocked::NoTarget], "out of reach first");
        assert!(aim_blocked(bolt, short, &stopped, Some(true)).is_empty(), "got there");
        assert!(aim_blocked(steel, aim, &stopped, Some(true)).is_empty(), "aimed at its user");
    }

    /// A use nothing in its targeting may refuse is made where it was
    /// pointed whenever it could have been pointed there, and pointed at a
    /// cell it wants seen and is not, at the farthest seen cell on the line
    /// there, over every aim and every patch of dark round its user.
    #[test]
    fn a_use_made_blind_stops_at_the_farthest_cell_it_may_still_be_pointed_at() {
        let bolt = Targeting { mode: TargetMode::Bolt { range: 6 }, aim: Aim::Foe, sight: true };
        let lob = Targeting { sight: false, ..bolt };
        let origin = Point::new(0, 0);
        for dark in 0..64u64 {
            // Cells past the user are seen or not by a pattern of the span.
            let sees = |p: Point| p == origin || !((p.x * 7 + p.y * 3).rem_euclid(64) as u64).is_multiple_of(dark % 7 + 2);
            for (x, y) in [(5, 0), (9, 2), (-3, 4), (0, -8), (1, 1)] {
                let aim = Point::new(x, y);
                assert_eq!(made_at(lob, origin, aim, sees), aim, "a use that needs no sight is made where it was pointed");
                let made = made_at(bolt, origin, aim, sees);
                if sees(aim) {
                    assert_eq!(made, aim, "a cell it may be pointed at is where it is made");
                    continue;
                }
                let line: Vec<Point> = atglyph_core::geometry::line(origin, aim).collect();
                assert!(sees(made) && line.contains(&made), "made at a seen cell on the line, {made:?} for {aim:?}");
                let past = line.iter().position(|p| *p == made).expect("on the line");
                assert!(line[past + 1..].iter().all(|p| !sees(*p)), "and at the farthest of them, {made:?} for {aim:?}");
            }
        }
    }
}
