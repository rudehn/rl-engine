//! Stealth: who has noticed whom, kept on the observers.
//!
//! Opt-in. Without [`StealthPlugin`] no actor carries an [`Aware`], and a
//! mind acts on everything its own sight reaches exactly as it always
//! has. With it, a subject that [`Hides`] enters an observer's list of
//! enemies only once that observer has noticed it, and an observer that
//! loses the trail searches where it last saw something before it forgets.
//!
//! A game picks one of two rules for noticing when it adds the plugin, and
//! authors only that rule's parts; everything else, the memory, the roll on
//! stealth's stream, the trail, waking on a blow, the unseen and
//! [`Watchers`], is one pipeline both rules run through.
//!
//! [`StealthPlugin::per_observer`] judges by the observer: a [`Notice`] on
//! it and a [`Stealth`] on the subject, and only between actors at odds.
//! Both sides have to be authored before anything changes. A `Notice`
//! absent means the observer sees on sight, which is the old behaviour; a
//! `Stealth` absent means the subject never hides. That is the right way
//! round, and the likely first report is "I added the plugin and nothing
//! happened".
//!
//! [`StealthPlugin::by_range`] judges by the subject: its [`StealthRange`],
//! the distance within which anything not allied with it may notice it,
//! the same for every observer. The plugin gives every actor a range and
//! every mind an [`Aware`] as they appear, so nothing is authored per spawn,
//! and a neutral is hidden from a mind's others until noticed as an enemy
//! is from its enemies.
//!
//! A status registered as `unseen` hides its holder from everything, adjacency
//! included, until it runs out or its holder attacks: see [`Unseen`]. Noise
//! is still heard, since hearing is not sight.
//!
//! Awareness ticks in [`DecideSet::Notice`](crate::plugin::DecideSet::Notice),
//! for the actor holding the turn and only that one, so it costs a roll per
//! subject per monster-turn and nothing per frame.

use crate::app::EngineApp;
use std::collections::BTreeMap;

use atglyph_core::Point;
use atglyph_rules::ai::awareness::by_range::{self, RangeRules};
use atglyph_rules::ai::awareness::per_observer::{self, NoticeStats, StealthStats};
use atglyph_rules::ai::awareness::{self, Awareness, Glimpse};
use atglyph_rules::faction::{self, Relation};
use bevy::prelude::*;
use rand::Rng;

use crate::combat::{CombatRules, DamageDealt, Dead, Faction, Struck};
use crate::components::{Actor, MyTurn, Player, Position, Viewshed};
use crate::items::ItemEvent;
use crate::minds::{DEFAULT_PERCEPTION, Mind, Perception, Thinking};
use crate::places::{MapId, OnMap};
use crate::registries::Registries;
use crate::status::{ActiveStatuses, RemoveStatus};
use crate::turn::{ActionDone, Intent, Wait};
use crate::world::WorldMap;

/// How this actor notices what is trying not to be seen, under the
/// per-observer rule.
///
/// Brings an [`Aware`] with it, so an observer is ready to remember the
/// moment it is spawned.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Default, Deref, DerefMut)]
#[require(Aware)]
pub struct Notice(pub NoticeStats);

/// How hard this actor is to notice, under the per-observer rule.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Default, Deref, DerefMut)]
#[require(Hides)]
#[component(on_remove = stop_hiding)]
pub struct Stealth(pub StealthStats);

/// This actor's stealth range, under the by-range rule: the distance, in
/// tiles, within which anything not allied with it may notice it.
///
/// Given at the rules' base to every [`Actor`] that appears without one
/// while [`StealthPlugin::by_range`] runs, so a game authors none and a
/// continued run gets them back; worked out afresh each turn by the engine
/// from then on, from what the actor did and where it stands, so a range
/// authored at spawn lasts only until the first turn.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[require(Hides, LastDeed)]
#[component(on_remove = stop_hiding)]
pub struct StealthRange(pub i32);

/// What an actor did with its last action, as far as its [`StealthRange`]
/// goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Deed {
    /// Anything but the other two: a step, a door, a thing used.
    #[default]
    Acted,
    /// It waited, and stood still.
    Waited,
    /// It struck at someone, or shot or threw at them, hit or miss.
    Attacked,
}

/// The last [`Deed`] of an actor that has a [`StealthRange`], which brings
/// it, so the two always travel together.
///
/// Kept by `record_deeds` from what the actor's action turned out to be,
/// and read by `refresh_ranges` to work its range out for the turns that
/// follow.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct LastDeed(pub Deed);

/// This actor can hide: the one marker every subject of either rule
/// carries, brought by a [`Stealth`] or a [`StealthRange`] and taken away
/// with the last of them, so a game that takes a player's `Stealth` off to
/// stop it hiding has stopped it.
///
/// Whatever asks whether something can hide asks this, so the answer does
/// not depend on which rule a game picked.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct Hides;

/// Takes [`Hides`] off an actor that has just lost what brought it, once
/// the removal has landed, so one losing its `Stealth` and its range
/// together is seen to have neither.
fn stop_hiding(mut world: bevy::ecs::world::DeferredWorld, ctx: bevy::ecs::lifecycle::HookContext) {
    let actor = ctx.entity;
    world.commands().queue(move |world: &mut World| {
        if let Ok(mut e) = world.get_entity_mut(actor)
            && !e.contains::<Stealth>()
            && !e.contains::<StealthRange>()
        {
            e.remove::<Hides>();
        }
    });
}

/// Nothing sees this actor: it holds a status registered as `unseen`.
///
/// Kept by `mark_unseen` from the statuses, never inserted by hand in a
/// game, so it lasts exactly as long as the status and a continued run
/// gets it back from the statuses it saved. While it is on, no mind
/// perceives its holder at any distance and no observer notices it. That
/// departs on purpose from the rule that no stack of [`Stealth`] makes
/// somebody standing next to you invisible: quiet is for good, and this
/// lasts turns and ends the moment its holder strikes.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct Unseen;

/// What this observer knows about each subject it has an opinion of.
///
/// Keyed only by entities that [`Hides`], which under the per-observer rule
/// is the player alone in most games, so this is a map for correctness and
/// one entry in practice; under the by-range rule every actor hides, and it
/// holds what this observer has noticed nearby. A `BTreeMap` because it is
/// read on the decision path and iterated in a fixed order.
#[derive(Component, Debug, Clone, Default, PartialEq)]
pub struct Aware(pub BTreeMap<Entity, Awareness>);

impl Aware {
    /// What it knows of `subject`.
    pub fn of(&self, subject: Entity) -> Awareness {
        self.0.get(&subject).copied().unwrap_or_default()
    }

    /// Whether it has noticed `subject` and not yet forgotten.
    pub fn knows(&self, subject: Entity) -> bool {
        self.of(subject).is_alert()
    }
}

/// An observer has just noticed a subject it was unaware of.
///
/// Written once, on the flip, not on every turn the awareness holds. A game
/// reads it to shout, log a line, change the music, or wake a squad; how
/// far a shout carries and who it reaches are content, so the engine
/// propagates nothing.
///
/// Written in two places in a pass: by the roll, in
/// [`DecideSet::Notice`](crate::plugin::DecideSet::Notice), and by a blow,
/// in [`ReactSet::Settle`](crate::plugin::ReactSet::Settle). A game that
/// reads it in [`TurnSet::React`](crate::plugin::TurnSet::React), or writes
/// an [`Aware`] there, orders itself after `ReactSet::Settle`, so it reads
/// a blow's notice in the pass the blow lands and never writes an `Aware`
/// in an order the scheduler picks.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Noticed {
    /// Who noticed.
    pub observer: Entity,
    /// Whom.
    pub subject: Entity,
    /// Where.
    pub at: Point,
}

/// Whether [`StealthPlugin`] was added, for the systems outside this module
/// that read awareness.
///
/// Asked of the plugin rather than of the components, because [`Notice`]
/// brings an [`Aware`] with it: a game that authors observers and never adds
/// the plugin would otherwise get monsters that notice nothing, forever,
/// instead of the old see-on-sight behaviour the opt-in promises. Nor of
/// [`Noticed`]: a view that reads it registers it too, so a game with the
/// view and not the plugin would read as running, and its sleepers would
/// wait on a notice nothing rolls.
///
/// The proof it reads is the [`NoticeRule`], which the plugin inserts and
/// nothing else does.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct StealthRunning<'w> {
    rule: Option<Res<'w, NoticeRule>>,
}

impl StealthRunning<'_> {
    /// Whether stealth is running.
    pub fn get(&self) -> bool {
        self.rule.is_some()
    }

    /// The rule noticing runs by; the per-observer rule's answers when
    /// stealth is not running, since those are the answers a game without
    /// it has always had.
    pub fn rule(&self) -> NoticeRule {
        self.rule.as_deref().copied().unwrap_or(NoticeRule::PerObserver)
    }
}

/// Which rule decides noticing: the one place the two rules differ.
///
/// Inserted by [`StealthPlugin`] and by nothing else. Each question the
/// pipeline asks of a rule is a method here, delegating to that rule's pure
/// functions in `atglyph-rules`, so [`update_awareness`],
/// [`filter_unnoticed`] and the waking of a sleeper are each one function
/// for both rules rather than a copy per rule.
#[derive(Resource, Debug, Clone, Copy)]
pub(crate) enum NoticeRule {
    /// By the observer's [`Notice`] against the subject's [`Stealth`].
    PerObserver,
    /// By the subject's own [`StealthRange`], at these numbers.
    ByRange(RangeRules),
}

impl NoticeRule {
    /// Whether the actor holding the turn notices anything: per observer,
    /// one authored with a [`Notice`]; by range, every mind.
    fn observes(&self, notice: Option<&Notice>, mind: bool) -> bool {
        match self {
            NoticeRule::PerObserver => notice.is_some(),
            NoticeRule::ByRange(_) => mind,
        }
    }

    /// Whether an observer judges a subject it stands in `stance` to at all.
    ///
    /// Per observer, only one it is at odds with, as [`faction::at_odds`]
    /// answers, so a neutral rolls nothing on stealth's stream. By range,
    /// anything it is not allied with, so a deer must notice the player
    /// before it steps away. An ally is never judged by either.
    pub(crate) fn judges(&self, stance: Option<Relation>) -> bool {
        match self {
            NoticeRule::PerObserver => stance.is_none_or(|r| r == Relation::Hostile),
            NoticeRule::ByRange(_) => stance != Some(Relation::Allied),
        }
    }

    /// Whether an unaware observer spots a subject it has a line to this
    /// turn; `roll` is uniform in `0..100`.
    ///
    /// A subject with no [`Stealth`] is spotted per observer as one with
    /// nothing to hide behind; one with no [`StealthRange`] is never
    /// spotted by range, as a body left where an actor fell.
    fn spots(&self, notice: Option<&Notice>, stealth: Option<&Stealth>, range: Option<&StealthRange>, glimpse: Glimpse, roll: u32) -> bool {
        match self {
            NoticeRule::PerObserver => notice.is_some_and(|n| per_observer::spots(&n.0, &stealth.map(|s| s.0).unwrap_or_default(), glimpse, roll)),
            NoticeRule::ByRange(rules) => range.is_some_and(|r| by_range::spots(rules, r.0, glimpse, roll)),
        }
    }

    /// Whether an alert observer keeps hold of a subject it has a line to.
    fn holds(&self, range: Option<&StealthRange>, glimpse: Glimpse) -> bool {
        match self {
            NoticeRule::PerObserver => per_observer::holds(glimpse),
            NoticeRule::ByRange(rules) => range.is_some_and(|r| by_range::holds(rules, r.0, glimpse)),
        }
    }

    /// The turns an observer keeps looking after it loses hold, before it
    /// forgets: its own per observer, the game's by range.
    fn memory(&self, notice: Option<&Notice>) -> u32 {
        match self {
            NoticeRule::PerObserver => notice.map(|n| n.memory).unwrap_or_else(|| NoticeStats::default().memory),
            NoticeRule::ByRange(rules) => rules.memory,
        }
    }

    /// Whether a glimpse's [`lit`](Glimpse::lit) is read at all: per
    /// observer, by the certain radius's light bonus; by range never, since
    /// the dark is in the subject's range already. Unread, it is not worked
    /// out, which saves a light lookup per subject in view.
    fn reads_light(&self) -> bool {
        matches!(self, NoticeRule::PerObserver)
    }

    /// Whether an unnoticed hider is taken out of a mind's others as well
    /// as its enemies, which only the by-range rule judges.
    fn filters_others(&self) -> bool {
        matches!(self, NoticeRule::ByRange(_))
    }

    /// How far a sleeper notices anything: per observer
    /// [`SLEEPER_REACH`](atglyph_rules::SLEEPER_REACH), and by range no
    /// nearer than awake, since the subject's range is the limit already.
    pub(crate) fn sleeper_reach(&self) -> Option<i32> {
        match self {
            NoticeRule::PerObserver => Some(atglyph_rules::SLEEPER_REACH),
            NoticeRule::ByRange(_) => None,
        }
    }
}

/// Anything that can notice a subject: a mind, or an authored observer.
type WatcherData = (
    Entity,
    &'static Position,
    Option<&'static Faction>,
    Option<&'static Perception>,
    Option<&'static Viewshed>,
    Option<&'static Aware>,
    Option<&'static OnMap>,
);

/// What counts as a watcher: something that decides, or something authored
/// to notice, that is neither the player nor dead.
type CanWatch = (Or<(With<Mind>, With<Notice>)>, Without<Player>, Without<Dead>);
/// One watcher, as the query hands it back.
type Watcher<'a> = (Entity, &'a Position, Option<&'a Faction>, Option<&'a Perception>, Option<&'a Viewshed>, Option<&'a Aware>, Option<&'a OnMap>);

/// Who is watching whom right now, by the rule the minds act on.
///
/// Stealth only hides a subject from observers that keep an [`Aware`]. One
/// that does not - a monster with no [`Notice`] - sees on sight, exactly as
/// it did before stealth existed, and it will attack a hider it can see.
/// Asking only the `Aware` keepers whether a player has been seen therefore
/// answers "hidden" while such a monster cuts the player down, which is how
/// this came to exist. The rule here is the one the minds perceive by: an
/// observer that keeps an `Aware` watches what it knows about, alert or
/// searching; one that does not watches whatever its own sight reaches,
/// read off the same [`Viewshed`] its turns are decided from. Nobody
/// watches the [`Unseen`], since no mind perceives them, and a sleeper
/// watches nobody.
#[derive(bevy::ecs::system::SystemParam)]
pub struct Watchers<'w, 's> {
    running: StealthRunning<'w>,
    sleepers: crate::status::Sleepers<'w, 's>,
    watchers: Query<'w, 's, WatcherData, CanWatch>,
    subjects: Query<'w, 's, (&'static Position, Option<&'static Faction>, Option<&'static OnMap>)>,
    map: Option<Res<'w, WorldMap>>,
    rules: Option<Res<'w, CombatRules>>,
    unseen: Query<'w, 's, (), With<Unseen>>,
    hiders: Query<'w, 's, (), With<Hides>>,
}

impl Watchers<'_, '_> {
    /// Whether stealth is running at all. Without it nothing is hidden and
    /// "seen" is not a question worth asking.
    pub fn running(&self) -> bool {
        self.running.get()
    }

    /// Whether `entity` is something that notices.
    pub fn is_watcher(&self, entity: Entity) -> bool {
        self.watchers.contains(entity)
    }

    /// Whether `watcher` is watching `subject` right now.
    pub fn sees(&self, watcher: Entity, subject: Entity) -> bool {
        self.watchers.get(watcher).is_ok_and(|w| self.judge(w, subject))
    }

    /// Whether anything at odds with `subject` is watching it.
    pub fn watched(&self, subject: Entity) -> bool {
        self.watchers.iter().any(|w| self.judge(w, subject))
    }

    /// Whether `watcher` still has `subject` in mind, watching it or not:
    /// alert to it and not yet forgotten. The two part only for the
    /// [`Unseen`], whom nobody watches while a watcher that had them walks
    /// to where it last knew of them; a panel reads that as looking for
    /// someone rather than as knowing of nothing. Never true of a watcher
    /// with no [`Aware`], which has no memory to go by.
    pub fn remembers(&self, watcher: Entity, subject: Entity) -> bool {
        let Ok((_, _, faction, _, _, aware, _)) = self.watchers.get(watcher) else { return false };
        let theirs = self.subjects.get(subject).ok().and_then(|(_, f, _)| f);
        watcher != subject && at_odds(self.rules.as_deref(), faction, theirs) && aware.is_some_and(|a| a.knows(subject))
    }

    /// Whether `watcher` has not noticed `subject` at all, which a blow by
    /// `subject` asks before it lands harder for it, by
    /// [`CombatRules::unaware`](crate::combat::CombatRules::unaware).
    ///
    /// True only where stealth could have hidden the one from the other:
    /// stealth is running, `watcher` keeps an [`Aware`] and is at odds with
    /// `subject`, `subject` [`Hides`], and nothing of it is
    /// remembered. Everywhere else the answer is no, since that is where
    /// stealth hides nothing: a watcher with no `Aware` sees on sight, a
    /// subject that does not hide is always seen, the player is no watcher
    /// and is never caught unaware, and without the plugin nobody's memory
    /// is kept, so an empty one would otherwise read as everyone unaware.
    /// One that lost the trail and is searching still remembers, and is not
    /// caught unaware.
    ///
    /// Except a sleeper, which is unaware of everyone, the player asleep
    /// included, with or without stealth and whether or not `subject` hides:
    /// it noticed nothing, and the blow that wakes it is still a blow on a
    /// sleeper.
    pub fn unaware(&self, watcher: Entity, subject: Entity) -> bool {
        let asleep = watcher != subject && self.sleepers.asleep(watcher);
        let aware = self.watchers.get(watcher).ok().and_then(|(_, _, _, _, _, aware, _)| aware);
        let faction = self.watchers.get(watcher).ok().and_then(|(_, _, f, _, _, _, _)| f);
        let theirs = self.subjects.get(subject).ok().and_then(|(_, f, _)| f);
        // A watcher with no `Aware` sees on sight, so stealth hides nothing from it.
        let running = self.running() && watcher != subject && aware.is_some();
        awareness::unaware(
            asleep,
            running,
            self.hiders.contains(subject),
            at_odds(self.rules.as_deref(), faction, theirs),
            aware.is_some_and(|a| a.knows(subject)),
        )
    }

    fn judge(&self, (watcher, pos, faction, perception, sight, aware, on): Watcher<'_>, subject: Entity) -> bool {
        if watcher == subject || self.unseen.contains(subject) || self.sleepers.asleep(watcher) {
            return false;
        }
        let (Some(map), Ok((at, theirs, subject_on))) = (self.map.as_deref(), self.subjects.get(subject)) else {
            return false;
        };
        // Only what is at odds with the subject: an ally looking on is not
        // being seen by an enemy. With no sides, everyone is at odds.
        if !at_odds(self.rules.as_deref(), faction, theirs) {
            return false;
        }
        if aware.is_some() {
            // `at_odds` was already asked above; asking again here through
            // `remembers` is the price of the two answering by construction
            // from the same rule, which the Unseen check above is the only
            // difference left between them.
            return !self.unseen.contains(subject) && self.remembers(watcher, subject);
        }
        let here = map.current();
        if on.map(|m| m.0).unwrap_or(MapId::ZERO) != here || subject_on.map(|m| m.0).unwrap_or(MapId::ZERO) != here {
            return false;
        }
        awareness::within_reach(pos.0, at.0, perception.map(|p| p.0).unwrap_or(DEFAULT_PERCEPTION)) && sight.is_some_and(|s| s.can_see(at.0))
    }
}

/// Whether `mine` has anything against `theirs`, by
/// [`faction::at_odds`]: a game with no sides has nobody to be friends
/// with.
fn at_odds(rules: Option<&CombatRules>, mine: Option<&Faction>, theirs: Option<&Faction>) -> bool {
    faction::at_odds(rules.map(|r| &r.factions), mine.map(|f| f.0), theirs.map(|f| f.0))
}

/// Stealth's own stream for the notice roll, so a tactic added to the
/// minds or a blow struck elsewhere cannot change who gets noticed.
pub(crate) type StealthRng = crate::seed::RunRng<StealthDomain>;

/// The domain [`StealthRng`] draws under.
pub(crate) struct StealthDomain;

impl crate::seed::StreamDomain for StealthDomain {
    const DOMAIN: atglyph_core::SeedDomain = crate::seed::STEALTH;
}

/// Adds noticing, forgetting, being woken by a blow, and the unseen, by
/// the one rule for noticing a game picks with its constructor.
pub struct StealthPlugin {
    rule: NoticeRule,
}

impl StealthPlugin {
    /// Noticing by the observer: a [`Notice`] on whoever notices against a
    /// [`Stealth`] on whoever hides, and only between actors at odds.
    pub fn per_observer() -> Self {
        StealthPlugin { rule: NoticeRule::PerObserver }
    }

    /// Noticing by the subject: within its [`StealthRange`], by anything
    /// not allied with it, at the game's `rules`. Every actor is given a
    /// range at `rules.base` and every mind an [`Aware`] as they appear.
    ///
    /// # Panics
    /// Panics on rules [`RangeRules::check`] finds wrong, a divisor under
    /// one or a multiplier under nought, naming each: here, where the
    /// game's numbers come in, rather than at the first range worked out
    /// mid-run.
    pub fn by_range(rules: RangeRules) -> Self {
        let wrong = rules.check();
        assert!(wrong.is_empty(), "StealthPlugin::by_range: {}", wrong.join("; "));
        StealthPlugin { rule: NoticeRule::ByRange(rules) }
    }
}

impl Plugin for StealthPlugin {
    fn build(&self, app: &mut App) {
        use crate::app::EngineApp;
        use crate::plugin::{DecideSet, PerceiveSet, ReactSet, ResolveSet, Turn, TurnSet};
        if let NoticeRule::ByRange(_) = self.rule {
            app.add_observer(give_range).add_observer(give_memory);
            // Only while the by-range rule runs, since no other has a range
            // to keep. Before the roll, so it rolls against this turn's.
            app.add_systems(Turn, refresh_ranges.in_set(DecideSet::Notice).before(update_awareness)).add_systems(Turn, record_deeds.in_set(TurnSet::React));
        }
        // The blows it wakes on, registered here as well so a game with
        // stealth and no combat has nothing to wake on rather than a panic.
        app.insert_resource(self.rule)
            .add_message::<Noticed>()
            .add_message::<DamageDealt>()
            .add_message::<crate::accuracy::Missed>()
            .add_message::<crate::shields::AttackBlocked>()
            // What ending the unseen reads and writes, registered here so a
            // game with stealth and no items, abilities or statuses has
            // nothing to reveal on rather than a panic.
            .add_message::<RemoveStatus>()
            .reads::<crate::combat::Struck>()
            .reads::<crate::items::ItemEvent>()
            .reads::<crate::ability::LandedOn>()
            .add_stream::<StealthRng>("StealthPlugin")
            .add_systems(Turn, update_awareness.in_set(DecideSet::Notice))
            .add_systems(Turn, (filter_unseen, filter_unnoticed).chain().in_set(PerceiveSet::Filter))
            // In the engine's settling of the pass, so a game's reaction to
            // a notice orders itself after `ReactSet::Settle` and reads the
            // blows noticed this pass as surely as the sightings.
            .add_systems(Turn, wake_on_damage.in_set(ReactSet::Settle))
            .add_systems(Turn, reveal_attackers.in_set(ResolveSet::Effects).before(crate::status::resolve_afflictions))
            .add_systems(Turn, mark_unseen.in_set(ResolveSet::Effects).after(crate::status::tick_statuses));
    }

    fn finish(&self, app: &mut App) {
        app.depends_on::<crate::minds::MindsPlugin>("StealthPlugin");
    }
}

/// Gives an actor that appears without a [`StealthRange`] one at the
/// by-range rule's base, the moment it is an actor: spawned by a game, a
/// prefab or a save, or stood up again from its remains. One rule at the
/// one place every actor passes through, so no way of making one forgets it.
pub(crate) fn give_range(add: On<Add, Actor>, rule: Res<NoticeRule>, mut commands: Commands) {
    let NoticeRule::ByRange(rules) = *rule else { return };
    commands.entity(add.entity).try_insert_if_new(StealthRange(rules.base));
}

/// Notes what each actor did with the action it just took, for its range.
///
/// In [`TurnSet::React`](crate::plugin::TurnSet::React), once the action's
/// blows have landed. An actor that waited has stood still; one that struck
/// or missed someone, had its attack turned aside by a shield, or threw
/// something at an actor, has attacked,
/// whatever else its action was; any other that finished an action has
/// acted.
pub(crate) fn record_deeds(
    mut done: MessageReader<ActionDone>,
    mut waits: MessageReader<Intent<Wait>>,
    mut struck: MessageReader<Struck>,
    mut missed: MessageReader<crate::accuracy::Missed>,
    mut blocked: MessageReader<crate::shields::AttackBlocked>,
    mut items: MessageReader<ItemEvent>,
    mut deeds: Query<&mut LastDeed>,
) {
    let waited: Vec<Entity> = waits.read().map(|w| w.actor).collect();
    let mut note = |actor: Entity, deed: Deed| {
        if let Ok(mut last) = deeds.get_mut(actor) {
            last.0 = deed;
        }
    };
    for ActionDone { actor, .. } in done.read() {
        note(*actor, if waited.contains(actor) { Deed::Waited } else { Deed::Acted });
    }
    let attackers = struck.read().map(|s| s.attacker).chain(missed.read().map(|m| m.attacker)).chain(blocked.read().map(|b| b.attacker));
    let throwers = items.read().filter_map(|e| match e {
        ItemEvent::Thrown { actor, struck: Some(_), .. } => Some(*actor),
        _ => None,
    });
    for attacker in attackers.chain(throwers) {
        note(attacker, Deed::Attacked);
    }
}

/// An actor whose range is kept, with whether it moved or acted since the
/// range was last worked out.
type Ranged = (Ref<'static, Position>, Option<&'static OnMap>, Ref<'static, LastDeed>, &'static mut StealthRange);

/// Works out each actor's [`StealthRange`] from what it did last and where
/// it stands, at the game's numbers.
///
/// In [`DecideSet::Notice`](crate::plugin::DecideSet::Notice) before the
/// roll, for every actor on the current map whose range may have changed
/// since the last pass: one that moved or finished an action, and every
/// one when the light or the map changed under them, which is once a frame
/// and on a pass a light moved, so a shadow lifted or fallen, which is
/// always a light recast, reaches an actor standing still. The rest stand
/// as they stood, so a pass costs a look per actor that did something, not
/// per actor loaded. Dark is the dark band alone, so a lit tile or a lamp's
/// dim ring is not; shadow is [`Lighting::in_shadow`](crate::lighting::Lighting::in_shadow);
/// with no lighting neither is anywhere.
pub(crate) fn refresh_ranges(rule: Res<NoticeRule>, map: Res<WorldMap>, lighting: Option<Res<crate::lighting::Lighting>>, mut actors: Query<Ranged>) {
    let NoticeRule::ByRange(rules) = *rule else { return };
    let here = map.current();
    let everyone = map.is_changed() || lighting.as_ref().is_some_and(|l| l.is_changed());
    for (at, on, last, mut range) in &mut actors {
        if !(everyone || at.is_changed() || last.is_changed()) || on.map(|m| m.0).unwrap_or(MapId::ZERO) != here {
            continue;
        }
        let standing = by_range::Standing {
            shadow: lighting.as_deref().is_some_and(|l| l.in_shadow(at.0)),
            dark: crate::lighting::band_at(lighting.as_deref(), at.0) == atglyph_grid::LightBand::Dark,
            cover: map.stack(at.0).is_some_and(|s| s.cover(map.tables())),
            still: last.0 == Deed::Waited,
            attacked: last.0 == Deed::Attacked,
        };
        let now = by_range::range_of(&rules, standing);
        if range.0 != now {
            range.0 = now;
        }
    }
}

/// Gives a mind that appears without an [`Aware`] one, since by range every
/// mind notices and nothing authors a [`Notice`] to bring it.
pub(crate) fn give_memory(add: On<Add, crate::minds::Mind>, mut commands: Commands) {
    commands.entity(add.entity).try_insert_if_new(Aware::default());
}

/// Puts [`Unseen`] on whoever holds an unseen status and takes it off
/// whoever no longer does.
///
/// In [`ResolveSet::Effects`](crate::plugin::ResolveSet::Effects) after the
/// statuses are applied, ticked and cured, so the pass the status goes on
/// is the pass its holder vanishes, and the pass a blow ends it is the pass
/// it is seen again.
pub(crate) fn mark_unseen(
    mut commands: Commands,
    registries: Option<Res<Registries>>,
    actors: Query<(Entity, &ActiveStatuses, Has<Unseen>), Changed<ActiveStatuses>>,
) {
    let Some(registries) = registries else { return };
    for (actor, afflicted, marked) in &actors {
        let unseen = afflicted.0.iter().any(|s| registries.statuses.get(s.id).unseen);
        match (unseen, marked) {
            (true, false) => {
                commands.entity(actor).insert(Unseen);
            }
            (false, true) => {
                commands.entity(actor).remove::<Unseen>();
            }
            _ => {}
        }
    }
}

/// Ends every unseen status on whoever made an attack this pass: a blow or
/// a shot, landed or not, a throw, or anything aimed, an ability or a
/// thing's aimed use, that came down on anyone but themselves or was
/// turned back by another.
///
/// One rule for every attack, so a staff pointed from the unseen gives its
/// user away exactly as a blow does, cure and wake alike: the aimed use is
/// read off [`LandedOn`](crate::ability::LandedOn), the report an ability
/// lands with too, rather than given a cure of its own. A use reports
/// whom it landed on only once its trigger lands, in
/// [`ResolveSet::Triggers`](crate::plugin::ResolveSet::Triggers), so it is
/// read here and not off [`ItemEvent::Used`](crate::items::ItemEvent::Used),
/// which is written before anyone knows. One that caught nobody but its
/// user, a blink or a mend pointed at the user's own feet, is no attack.
///
/// Before the statuses resolve in the same pass, so the cure lands before
/// the damage does and the one struck wakes to an attacker it can see.
/// Being hurt is not here: a grenade in the dark does not light you up.
pub(crate) fn reveal_attackers(
    mut struck: MessageReader<crate::combat::Struck>,
    mut items: MessageReader<crate::items::ItemEvent>,
    mut aimed: MessageReader<crate::ability::LandedOn>,
    registries: Option<Res<Registries>>,
    unseen: Query<&ActiveStatuses, With<Unseen>>,
    mut cure: MessageWriter<RemoveStatus>,
) {
    let mut attackers: Vec<Entity> = struck.read().map(|s| s.attacker).collect();
    attackers.extend(items.read().filter_map(|e| match e {
        crate::items::ItemEvent::Thrown { actor, .. } => Some(*actor),
        _ => None,
    }));
    attackers.extend(aimed.read().filter(|landed| landed.reached_another()).map(|landed| landed.user));
    let Some(registries) = registries else { return };
    attackers.sort();
    attackers.dedup();
    for who in attackers {
        let Ok(afflicted) = unseen.get(who) else { continue };
        for status in afflicted.0.iter().filter(|s| registries.statuses.get(s.id).unseen) {
            cure.write(RemoveStatus { target: who, status: status.id });
        }
    }
}

/// Takes the unseen out of what the mind holding the turn perceives,
/// enemies, allies and others alike.
///
/// In [`PerceiveSet::Filter`](crate::plugin::PerceiveSet::Filter) before
/// `filter_unnoticed`, so a mind that was alert to a subject that has
/// just vanished is offered the trail to where it last saw it, as for
/// anything else out of sight. Every mind, noticing or not: a monster that
/// sees on sight sees nothing here either.
pub(crate) fn filter_unseen(mut thinking: ResMut<Thinking>, unseen: Query<(), With<Unseen>>) {
    let Some(snapshot) = thinking.snapshot_mut() else { return };
    snapshot.enemies.retain(|e| !unseen.contains(e.id));
    snapshot.allies.retain(|e| !unseen.contains(e.id));
    snapshot.others.retain(|e| !unseen.contains(e.id));
}

/// Takes the hiders the mind holding the turn has not noticed out of its
/// enemies, and by range out of its others too, and offers every trail it
/// is on, after a subject it is at odds with, for its search to follow.
///
/// Stealth's contribution to a mind's knowledge, in
/// [`PerceiveSet::Filter`](crate::plugin::PerceiveSet::Filter), after
/// combat put everyone it could see in. A mind that keeps no [`Aware`] sees
/// on sight and is left alone. Its allies are never judged, so never taken
/// out. A subject it knows of and is not at odds with, as a deer the
/// player, it keeps in mind and forgets the same way, but never walks back
/// to look for.
pub(crate) fn filter_unnoticed(
    mut thinking: ResMut<Thinking>,
    rule: Res<NoticeRule>,
    aware: Query<&Aware>,
    hidden: Query<(), With<Hides>>,
    sides: Query<&Faction>,
    rules: Option<Res<CombatRules>>,
) {
    let Some(thinker) = thinking.actor() else { return };
    let Ok(aware) = aware.get(thinker) else { return };
    let mine = sides.get(thinker).ok();
    let Some(snapshot) = thinking.snapshot_mut() else { return };
    let noticed = |id: Entity| !hidden.contains(id) || aware.knows(id);
    snapshot.enemies.retain(|e| noticed(e.id));
    if rule.filters_others() {
        snapshot.others.retain(|e| noticed(e.id));
    }
    let lost: Vec<(u32, Point)> = aware
        .0
        .iter()
        .filter(|(subject, _)| !snapshot.enemies.iter().any(|e| e.id == **subject))
        .filter(|(subject, _)| at_odds(rules.as_deref(), mine, sides.get(**subject).ok()))
        .filter_map(|(_, state)| Some((state.stale_turns()?, state.last_known()?)))
        .collect();
    for (stale, at) in lost {
        thinking.offer_trail(at, stale);
    }
}

/// The observer holding the turn.
type Observer = (
    Entity,
    &'static Position,
    Option<&'static Notice>,
    &'static mut Aware,
    Option<&'static Perception>,
    Option<&'static Viewshed>,
    Option<&'static Faction>,
    Has<Mind>,
);
/// Anything that might be hiding from it.
type Subject =
    (Entity, &'static Position, Option<&'static Stealth>, Option<&'static StealthRange>, Option<&'static Faction>, Option<&'static OnMap>, Has<Unseen>);
/// One subject, as the query hands it back.
type Hiding<'a> = (Entity, &'a Position, Option<&'a Stealth>, Option<&'a StealthRange>, Option<&'a Faction>, Option<&'a OnMap>, bool);

/// Everything noticing reads.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Watch<'w, 's> {
    observers: Query<'w, 's, Observer, (With<MyTurn>, Without<Player>)>,
    subjects: Query<'w, 's, Subject, With<Hides>>,
    rule: Res<'w, NoticeRule>,
    lighting: Option<Res<'w, crate::lighting::Lighting>>,
    map: Res<'w, WorldMap>,
    /// Who stands how to whom; absent, nobody has a side.
    rules: Option<Res<'w, CombatRules>>,
    rng: ResMut<'w, StealthRng>,
    sleepers: crate::status::Sleepers<'w, 's>,
    eyes: Res<'w, crate::status::SleeperSight>,
}

/// Rolls to notice, for the observer holding the turn, and ages what it
/// failed to see, by the [`NoticeRule`] the game picked.
///
/// A roll only decides whether an unaware observer becomes aware. One that
/// is already alert keeps its subject for as long as the rule says it
/// holds, so a monster in plain view of you does not lose you to a bad
/// roll; losing takes `memory` turns without holding and noticing takes
/// one, and that asymmetry is the whole of the hysteresis.
///
/// Per observer, a sleeper notices only within
/// [`SLEEPER_REACH`](atglyph_rules::SLEEPER_REACH), and there by its chance
/// alone: its certain radius is what it picks out with its eyes open, and
/// were it to apply, nobody could stand over a sleeper to strike it. By
/// range a sleeper notices by the same rule as when awake, within the
/// subject's range by the chance alone. What it notices wakes it, in
/// [`wake_on_sight`](crate::status::wake_on_sight). Under either rule, a
/// sleeper whose eyes the game shut ([`SleeperSight::Shut`](crate::status::SleeperSight::Shut))
/// has nobody in view: it rolls nothing, and what it knew ages as it
/// would out of sight.
pub(crate) fn update_awareness(mut watch: Watch, mut noticed: MessageWriter<Noticed>) {
    let here = watch.map.current();
    let rule = *watch.rule;
    let lighting = watch.lighting.as_deref();
    let factions = watch.rules.as_deref().map(|r| &r.factions);
    let Ok((observer, pos, notice, mut aware, perception, sight, faction, mind)) = watch.observers.single_mut() else { return };
    if !rule.observes(notice, mind) {
        return;
    }
    let asleep = watch.sleepers.asleep(observer);
    let eyes_open = !asleep || *watch.eyes == crate::status::SleeperSight::Stirs;
    let reach = perception.map(|p| p.0).unwrap_or(DEFAULT_PERCEPTION);
    let reach = match rule.sleeper_reach() {
        Some(sleeping) if asleep => reach.min(sleeping),
        _ => reach,
    };
    let mut seen = Vec::new();
    // Only those it could see this turn, on this map and within its reach,
    // and those it already knows of wherever they are, which age out of
    // its memory: the rest would neither roll nor change what it knows, so
    // a turn costs a look per subject nearby, not per subject loaded.
    // Then in the order of where they stand, by map, row and column,
    // rather than the order the query walks the archetypes in or the
    // entities' numbers, which Bevy reuses as it likes: each subject in
    // view costs a roll, and which subject gets which roll must not depend
    // on how the world happens to be laid out or numbered. The number
    // settles only two that stand on one cell, which two that block never do.
    let near = |at: Point, on: Option<&OnMap>| on.map(|m| m.0).unwrap_or(MapId::ZERO) == here && awareness::within_reach(pos.0, at, reach);
    let mut subjects: Vec<Hiding<'_>> =
        watch.subjects.iter().filter(|(e, at, _, _, _, on, _)| aware.0.contains_key(e) || (eyes_open && near(at.0, *on))).collect();
    subjects.sort_by_key(|(e, at, _, _, _, on, _)| (on.map(|m| m.0), at.0.y, at.0.x, *e));
    for (subject, at, stealth, range, theirs, on, hidden) in subjects {
        if subject == observer {
            continue;
        }
        // Only what the rule judges, and never an ally, so an ally
        // slipping past it does not make the vitals strip say the player
        // has been seen.
        if !rule.judges(faction::stance(factions, faction.map(|f| f.0), theirs.map(|f| f.0))) {
            continue;
        }
        let in_view = eyes_open && !hidden && near(at.0, on) && sight.is_some_and(|s| s.can_see(at.0));
        // Lit means the lit band, not merely seen: a subject in a lamp's
        // dim ring is seen, and is harder to pick out there. Asked only of
        // one in view, the only one a rule judges, and only by a rule that
        // reads it.
        let lit = rule.reads_light() && in_view && crate::lighting::band_at(lighting, at.0) == atglyph_grid::LightBand::Lit;
        let distance = atglyph_core::geometry::chebyshev(pos.0, at.0);
        let glimpse = Glimpse { distance, in_view, lit, asleep };
        let rng = &mut watch.rng.0;
        let spots = || rule.spots(notice, stealth, range, glimpse, rng.random_range(0..100));
        let (state, news) = awareness::observe(aware.of(subject), glimpse, rule.holds(range, glimpse), spots, at.0, rule.memory(notice));
        if news {
            noticed.write(Noticed { observer, subject, at: at.0 });
        }
        seen.push(subject);
        if state.is_alert() {
            aware.0.insert(subject, state);
        } else {
            aware.0.remove(&subject);
        }
    }
    // A subject that is gone - dead, or no longer hiding - is not a
    // subject, and a stale entry would keep a monster searching for it.
    aware.0.retain(|subject, _| seen.contains(subject));
}

/// Wakes whoever takes a blow from something hiding, or is missed by one, and
/// points them at it.
///
/// Being hit is noticing, however quiet the attacker was. In
/// [`ReactSet::Settle`](crate::plugin::ReactSet::Settle), inside
/// [`TurnSet::React`](crate::plugin::TurnSet::React), because that is where
/// a turn's consequences land, and inside the pass, so the monster that was
/// struck already knows where from when it next decides; in the engine's
/// named set, so a game that reads [`Noticed`] or writes an [`Aware`] in
/// its reactions orders itself after it.
///
/// Not by an attacker still [`Unseen`]: every attack `reveal_attackers`
/// reads has ended that before the damage lands, so harm credited to one
/// still unseen came from something that is not on its list, a thing it
/// used where it stood whose `use` trigger hurt those around it, a worn
/// thing pulsing, or a trap it set off, and that gives nothing away.
/// Whether a use made where its user stands that harms others should end
/// the unseen is open; one aimed somewhere does. A status ticking carries
/// no attacker and wakes nobody whoever is unseen.
///
/// Not by a blow that killed its target: [`Dead`] lands only in cleanup,
/// so the [`DeathEvent`](crate::combat::DeathEvent) is what says the target is
/// past noticing, and the log would otherwise read that the kill was
/// noticed.
pub(crate) fn wake_on_damage(
    mut dealt: MessageReader<DamageDealt>,
    mut deaths: MessageReader<crate::combat::DeathEvent>,
    mut missed: MessageReader<crate::accuracy::Missed>,
    mut blocked: MessageReader<crate::shields::AttackBlocked>,
    mut observers: Query<&mut Aware>,
    attackers: Query<&Position, (With<Hides>, Without<Unseen>)>,
    mut noticed: MessageWriter<Noticed>,
) {
    let mut wake = |target: Entity, attacker: Entity| {
        let (Ok(mut aware), Ok(at)) = (observers.get_mut(target), attackers.get(attacker)) else { return };
        let mut state = aware.of(attacker);
        if state.alerted_to(at.0) {
            noticed.write(Noticed { observer: target, subject: attacker, at: at.0 });
        }
        aware.0.insert(attacker, state);
    };
    let killed: Vec<Entity> = deaths.read().map(|d| d.entity).collect();
    for ev in dealt.read() {
        if killed.contains(&ev.target) {
            continue;
        }
        // A blow that armor stopped at zero still woke it. A mend never
        // comes here: it is not damage dealt, so a hider who patches a
        // sleeper up has not struck it.
        let Some(attacker) = ev.hit.attacker else { continue };
        wake(ev.target, attacker);
    }
    // A blow or a shot that went wide was still aimed at it, and is at
    // least as plain as one armor stopped: otherwise a hider could fire at
    // a sleeper until one landed. One a shield turned aside the same.
    for m in missed.read() {
        wake(m.target, m.attacker);
    }
    for b in blocked.read() {
        wake(b.target, b.attacker);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::combat::{Armor, CombatPlugin, Health, MeleeAttack};
    use crate::components::{Actor, Blocks, RevealsMap};
    use crate::fov::FovPlugin;
    use crate::minds::MindsPlugin;
    use crate::state::EngineState;
    use crate::testing::headless_app;
    use crate::turn::{Intent, Wait};
    use atglyph_core::DiceRoll;
    use atglyph_rules::ai::tactics::{Hunt, Idle, MeleeAdjacent, SearchLastKnown};
    use atglyph_rules::{Brain, Hit};

    /// An open field, a quiet player, and a watcher `gap` tiles east of it
    /// that hunts what it notices and waits otherwise.
    struct Field {
        app: App,
        player: Entity,
        watcher: Entity,
    }

    impl Field {
        /// With `light`, lighting is on and the whole field stands under an
        /// ambient of that intensity and nothing else.
        fn new(notice: NoticeStats, gap: i32, reach: i32, plugin: bool, light: Option<u8>) -> Field {
            Field::build(notice, gap, reach, plugin, light, |_| {})
        }

        /// The field, with `extra` run on the app after the field's own
        /// plugins are added and before anything is spawned or updated.
        fn build(notice: NoticeStats, gap: i32, reach: i32, plugin: bool, light: Option<u8>, extra: impl FnOnce(&mut App)) -> Field {
            Field::make(plugin.then(StealthPlugin::per_observer), Some(notice), gap, reach, light, atglyph_grid::TileRegistry::standard(), extra)
        }

        /// The field under the by-range rule at [`GREYWOLDS`], with nothing
        /// of stealth authored on either side, since by range the plugin
        /// gives every actor its range and every mind its memory: the
        /// watcher [`FAR`] tiles east, seeing [`SIGHT`] tiles.
        fn by_range(extra: impl FnOnce(&mut App)) -> Field {
            Field::make(Some(StealthPlugin::by_range(GREYWOLDS)), None, FAR, SIGHT, None, atglyph_grid::TileRegistry::standard(), extra)
        }

        /// [`by_range`](Field::by_range) over `tiles`, and with lighting on
        /// under an ambient of `light`, if any.
        fn by_range_over(tiles: atglyph_grid::TileRegistry, light: Option<u8>) -> Field {
            Field::make(Some(StealthPlugin::by_range(GREYWOLDS)), None, FAR, SIGHT, light, tiles, |_| {})
        }

        /// The field under `plugin`, if any; with `notice`, the per-observer
        /// parts are authored, a `Notice` on the watcher and a `Stealth` on
        /// the player.
        fn make(
            plugin: Option<StealthPlugin>,
            notice: Option<NoticeStats>,
            gap: i32,
            reach: i32,
            light: Option<u8>,
            tiles: atglyph_grid::TileRegistry,
            extra: impl FnOnce(&mut App),
        ) -> Field {
            let mut app = headless_app();
            app.add_plugins((FovPlugin, CombatPlugin, MindsPlugin));
            if let Some(plugin) = plugin {
                app.add_plugins(plugin);
            }
            if light.is_some() {
                app.add_plugins(crate::lighting::LightingPlugin);
            }
            extra(&mut app);
            let start = crate::testing::ground_with(&mut app, tiles);
            let crate::testing::TwoSides { ours: you, theirs: them, kind } = crate::testing::two_sides(&mut app);
            let player = app
                .world_mut()
                .spawn(((Actor, Player, Blocks, Position(start), Viewshed::new(16), RevealsMap), (Health::full(100), Armor::flat(0), Faction(you))))
                .id();
            let brain = Brain::new().then(MeleeAdjacent).then(Hunt).then(SearchLastKnown).then(Idle { chance_pct: 0 });
            let watcher = app
                .world_mut()
                .spawn((
                    (Actor, Blocks, Position(start.offset(gap, 0)), Health::full(100), Armor::flat(0), Faction(them)),
                    (MeleeAttack::new(kind, DiceRoll::flat(0)), Perception(reach), Mind(Arc::new(brain))),
                ))
                .id();
            if let Some(notice) = notice {
                app.world_mut().entity_mut(player).insert(Stealth(StealthStats::default()));
                app.world_mut().entity_mut(watcher).insert(Notice(notice));
            }
            app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
            app.update();
            // After play begins, since a new run resets lighting to dark.
            if let Some(intensity) = light {
                app.world_mut().resource_mut::<crate::lighting::Lighting>().ambient = atglyph_grid::Light::white(intensity);
            }
            app.update();
            Field { app, player, watcher }
        }

        /// The player waits a whole turn and everyone else takes theirs.
        fn wait(&mut self) {
            self.app.world_mut().write_message(Intent::new(self.player, Wait));
            self.app.update();
        }

        fn at(&self, e: Entity) -> Point {
            self.app.world().get::<Position>(e).unwrap().0
        }

        fn distance(&self) -> i32 {
            atglyph_core::geometry::chebyshev(self.at(self.player), self.at(self.watcher))
        }

        fn aware(&self) -> Aware {
            self.app.world().get::<Aware>(self.watcher).cloned().unwrap_or_default()
        }

        /// Whether the watcher knows of the player.
        fn knows(&self) -> bool {
            self.aware().knows(self.player)
        }

        /// The player's stealth range, as the plugin keeps it.
        fn range(&self) -> i32 {
            self.app.world().get::<StealthRange>(self.player).expect("the plugin gave the player a range").0
        }

        /// Stands the player `gap` tiles west of the watcher, in its plain view.
        fn stand_off(&mut self, gap: i32) {
            let to = self.at(self.watcher).offset(-gap, 0);
            crate::testing::stand_on(&mut self.app, self.player, to);
            assert_eq!(self.distance(), gap, "the player stands where it was put");
        }

        /// Puts the watcher on a side of its own, neutral to everyone, as a
        /// side no faction file names is.
        fn make_neutral(&mut self) {
            let watcher = self.watcher;
            self.app.world_mut().entity_mut(watcher).insert(Faction(atglyph_rules::FactionId::from_raw(2)));
        }

        /// Puts the watcher on the player's side.
        fn make_ally(&mut self) {
            let (watcher, player) = (self.watcher, self.player);
            let side = *self.app.world().get::<Faction>(player).unwrap();
            self.app.world_mut().entity_mut(watcher).insert(side);
        }

        /// Gives the watcher `brain` in place of the field's.
        fn think(&mut self, brain: Brain<Entity>) {
            let watcher = self.watcher;
            self.app.world_mut().entity_mut(watcher).insert(Mind(Arc::new(brain)));
        }

        /// Makes the watcher alert to the player where it stands.
        fn alert(&mut self) {
            let (watcher, player, at) = (self.watcher, self.player, self.at(self.player));
            self.app.world_mut().get_mut::<Aware>(watcher).unwrap().0.insert(player, Awareness::Alert { at, stale_turns: 0 });
        }

        /// Waits up to `turns` turns for the watcher to know of the player,
        /// stopping at the first, and says whether it came.
        fn wait_for_notice(&mut self, turns: u32) -> bool {
            for _ in 0..turns {
                self.wait();
                if self.knows() {
                    return true;
                }
            }
            false
        }
    }

    /// Greywold's numbers for the by-range rule, which the engine has none of.
    const GREYWOLDS: RangeRules = RangeRules {
        base: 7,
        shadow_divisor: 1,
        dark_divisor: 2,
        cover_divisor: 2,
        still_divisor: 2,
        attack_multiplier: 2,
        floor: 2,
        chance_pct: 25,
        hold: 3,
        memory: 6,
    };

    /// How far apart the by-range field starts: beyond the range of a
    /// subject in the open, and of one that attacked.
    const FAR: i32 = GREYWOLDS.base * GREYWOLDS.attack_multiplier + 6;

    /// How far a by-range watcher sees: past `hold` times the range, so
    /// losing hold of the player is the rule's doing and not its sight's.
    const SIGHT: i32 = 30;

    /// What the mind holding the turn was told of each roster, after
    /// stealth's filters ran.
    #[derive(Resource, Default)]
    struct Rosters {
        enemies: Vec<Entity>,
        allies: Vec<Entity>,
        others: Vec<Entity>,
    }

    fn record_rosters(thinking: Res<Thinking>, mut told: ResMut<Rosters>) {
        if let Some(snapshot) = thinking.snapshot() {
            told.enemies = snapshot.enemies.iter().map(|e| e.id).collect();
            told.allies = snapshot.allies.iter().map(|e| e.id).collect();
            told.others = snapshot.others.iter().map(|e| e.id).collect();
        }
    }

    /// Records [`Rosters`] each turn a mind decides.
    fn with_rosters(app: &mut App) {
        use crate::plugin::{PerceiveSet, Turn};
        app.init_resource::<Rosters>().add_systems(Turn, record_rosters.in_set(PerceiveSet::Filter).after(filter_unnoticed));
    }

    /// `Hides` comes with either of what brings it and goes with the last.
    #[test]
    fn hiding_ends_with_the_last_of_what_brought_it() {
        let mut world = World::new();
        let hides = |world: &World, e: Entity| world.get::<Hides>(e).is_some();
        let both = world.spawn((Stealth::default(), StealthRange(GREYWOLDS.base))).id();
        world.entity_mut(both).remove::<Stealth>();
        assert!(hides(&world, both), "its range still hides it");
        world.entity_mut(both).remove::<StealthRange>();
        assert!(!hides(&world, both), "and with neither it does not");
        let together = world.spawn((Stealth::default(), StealthRange(GREYWOLDS.base))).id();
        world.entity_mut(together).remove::<(Stealth, StealthRange)>();
        assert!(!hides(&world, together), "nor with both taken off at once");
    }

    #[test]
    fn by_range_a_watcher_beyond_the_range_never_notices() {
        let mut field = Field::by_range(|_| {});
        field.wait();
        let beyond = field.range() + 1;
        field.stand_off(beyond);
        assert!(!field.wait_for_notice(200), "a line to the player one tile past its range, and never a notice");
    }

    #[test]
    fn by_range_a_watcher_within_the_range_notices() {
        let mut field = Field::by_range(|_| {});
        field.wait();
        let within = field.range() - 2;
        field.stand_off(within);
        assert!(field.wait_for_notice(60), "inside the range, a chance a turn comes up");
    }

    #[test]
    fn by_range_a_hunter_holds_to_three_times_and_then_forgets() {
        let mut field = Field::by_range(|_| {});
        field.think(Brain::new().then(Idle { chance_pct: 0 }));
        field.wait();
        let held = field.range() * GREYWOLDS.hold;
        field.stand_off(held);
        field.alert();
        field.wait();
        assert!(field.knows(), "in view at {held}, hold times the range, and kept");

        field.stand_off(held + 1);
        for turn in 1..=GREYWOLDS.memory {
            field.wait();
            assert!(field.knows(), "one past the hold, still in mind after {turn} turns");
        }
        field.wait();
        assert!(!field.knows(), "and forgotten once {} turns have passed", GREYWOLDS.memory);
    }

    /// The roll is asked only of subjects within the observer's reach,
    /// but one it already knows of is aged wherever it went, so walking
    /// out of sight's reach loses a hunter by its memory, not at once.
    #[test]
    fn by_range_one_known_that_goes_beyond_reach_is_kept_in_mind_until_memory_runs_out() {
        let mut field = Field::by_range(|_| {});
        field.think(Brain::new().then(Idle { chance_pct: 0 }));
        field.wait();
        field.alert();
        field.stand_off(SIGHT + 1);
        for turn in 1..=GREYWOLDS.memory {
            field.wait();
            assert!(field.knows(), "beyond its reach, still in mind after {turn} turns");
        }
        field.wait();
        assert!(!field.knows(), "and forgotten once {} turns have passed", GREYWOLDS.memory);
    }

    #[test]
    fn by_range_a_neutral_is_hidden_from_the_others_until_noticed() {
        let mut field = Field::by_range(with_rosters);
        field.make_neutral();
        field.wait();
        let beyond = field.range() + 1;
        field.stand_off(beyond);
        field.wait();
        let player = field.player;
        let told = field.app.world().resource::<Rosters>();
        assert!(!told.others.contains(&player), "in plain view, unnoticed, and not told of: {:?}", told.others);

        field.alert();
        field.wait();
        assert!(field.knows(), "noticed, and kept while in view within the hold");
        let told = field.app.world().resource::<Rosters>();
        assert!(told.others.contains(&player), "and told of among the others: {:?}", told.others);
    }

    #[test]
    fn by_range_an_ally_is_never_judged() {
        let mut field = Field::by_range(with_rosters);
        field.make_ally();
        field.wait();
        let within = field.range() - 2;
        field.stand_off(within);
        for _ in 0..20 {
            field.wait();
        }
        assert!(field.aware().0.is_empty(), "an ally holds no opinion of the player: {:?}", field.aware());
        let player = field.player;
        assert!(field.app.world().resource::<Rosters>().allies.contains(&player), "and is told of it among the allies");
    }

    #[test]
    fn by_range_no_trail_for_a_neutral() {
        let walked = |neutral: bool| {
            let mut field = Field::by_range(|_| {});
            if neutral {
                field.make_neutral();
            }
            field.think(Brain::new().then(SearchLastKnown).then(Idle { chance_pct: 0 }));
            let (watcher, player) = (field.watcher, field.player);
            let start = field.at(watcher);
            let rumour = start.offset(-3, 0);
            make_unseen(&mut field.app, player);
            field.app.world_mut().get_mut::<Aware>(watcher).unwrap().0.insert(player, Awareness::Alert { at: rumour, stale_turns: 0 });
            field.wait();
            field.at(watcher) != start
        };
        assert!(walked(false), "a hostile watcher that lost the player walks to where it last knew of it: the test can fail");
        assert!(!walked(true), "a neutral one is offered no trail and stays where it is");
    }

    /// A sleeper that notices by no rule, as the player, which is no mind
    /// and keeps no `Aware`, wakes by sight alone under the by-range rule as
    /// under the other: to a foe within the reach, and not to a neutral
    /// further off, however plainly it stands in view.
    #[test]
    fn by_range_a_sleeper_that_does_not_notice_wakes_only_to_a_foe_within_the_reach() {
        let mut field = Field::by_range(|_| {});
        let statuses = atglyph_rules::Registry::from_defs(vec![atglyph_rules::StatusDef::new("asleep").sleeps()]).unwrap();
        let asleep = statuses.expect("asleep");
        field.app.world_mut().resource_mut::<crate::registries::Registries>().statuses = statuses;
        let foes = *field.app.world().get::<Faction>(field.watcher).unwrap();
        field.make_neutral();
        field.stand_off(atglyph_rules::SLEEPER_REACH + 3);
        let player = field.player;
        assert!(field.app.world().get::<Aware>(player).is_none(), "the player notices by no rule");
        field.app.world_mut().write_message(crate::status::ApplyStatus {
            target: player,
            status: asleep,
            turns: atglyph_rules::UNTIL_CURED,
            by: None,
            held_by: None,
        });
        let sleeping = |field: &Field| field.app.world().get::<crate::status::ActiveStatuses>(player).unwrap().has(asleep);
        for _ in 0..10 {
            field.app.update();
        }
        assert!(sleeping(&field), "a neutral in plain view past the reach does not wake it");

        let near = field.at(player).offset(0, atglyph_rules::SLEEPER_REACH);
        field.app.world_mut().spawn((Actor, Blocks, Position(near), Health::full(10), foes));
        for _ in 0..4 {
            field.app.update();
        }
        assert!(!sleeping(&field), "a foe within the reach does");
    }

    #[test]
    #[should_panic(expected = "StealthPlugin::by_range: still_divisor is 0, and a range is divided by at least 1")]
    fn by_range_refuses_rules_it_cannot_use_naming_what_is_wrong() {
        let _ = StealthPlugin::by_range(RangeRules { still_divisor: 0, ..GREYWOLDS });
    }

    #[test]
    fn by_range_every_actor_and_mind_is_given_its_parts() {
        let mut field = Field::by_range(|_| {});
        let (player, watcher) = (field.player, field.watcher);
        assert_eq!(field.app.world().get::<StealthRange>(player), Some(&StealthRange(GREYWOLDS.base)), "the player, spawned with none, has the base range");
        assert_eq!(field.app.world().get::<StealthRange>(watcher), Some(&StealthRange(GREYWOLDS.base)), "and so does the watcher");
        assert!(field.app.world().get::<Aware>(watcher).is_some(), "a mind, spawned with no memory, keeps one");
        assert!(field.app.world().get::<Aware>(player).is_none(), "and the player, no mind, does not");

        let near = field.at(player).offset(0, 3);
        let authored = field.app.world_mut().spawn((Actor, Position(near), StealthRange(GREYWOLDS.floor))).id();
        let late = field.app.world_mut().spawn((Actor, Position(near.offset(1, 0)), Mind(Arc::new(Brain::new())))).id();
        field.app.world_mut().flush();
        assert_eq!(
            field.app.world().get::<StealthRange>(authored),
            Some(&StealthRange(GREYWOLDS.floor)),
            "one spawned with a range is not given the base over it"
        );
        assert_eq!(
            field.app.world().get::<StealthRange>(late),
            Some(&StealthRange(GREYWOLDS.base)),
            "one spawned mid-run is given the base the moment it appears"
        );
        field.wait();
        assert_eq!(
            field.app.world().get::<StealthRange>(authored),
            Some(&StealthRange(GREYWOLDS.base)),
            "and the refresh then works its range out like anyone's"
        );
        assert!(field.app.world().get::<Aware>(late).is_some(), "and its memory");
    }

    #[test]
    fn by_range_a_sleeper_notices_by_the_range_and_wakes() {
        let mut field = Field::by_range(|_| {});
        let statuses = atglyph_rules::Registry::from_defs(vec![atglyph_rules::StatusDef::new("asleep").sleeps()]).unwrap();
        let asleep = statuses.expect("asleep");
        field.app.world_mut().resource_mut::<crate::registries::Registries>().statuses = statuses;
        let within = atglyph_rules::SLEEPER_REACH + 1;
        assert!(within > atglyph_rules::SLEEPER_REACH, "beyond the reach a sleeper notices within by the other rule: the test can fail");
        let waiting = by_range::range_of(&GREYWOLDS, by_range::Standing { still: true, ..Default::default() });
        assert!(within <= waiting, "and within the range of a player that waits each turn, {waiting}");
        field.stand_off(within);
        let watcher = field.watcher;
        field.app.world_mut().write_message(crate::status::ApplyStatus {
            target: watcher,
            status: asleep,
            turns: atglyph_rules::UNTIL_CURED,
            by: None,
            held_by: None,
        });
        field.wait();
        let sleeping = |field: &Field| field.app.world().get::<crate::status::ActiveStatuses>(watcher).unwrap().has(asleep);
        assert!(sleeping(&field) || field.knows(), "asleep, unless it noticed on its first turn");
        assert!(field.knows() || field.wait_for_notice(60), "a sleeper notices inside the range by its chance");
        assert!(!sleeping(&field), "and what it noticed woke it");
    }

    /// The player's range after `turns` of the same deed, which the
    /// refresh works out at the start of the turn after.
    fn settled(field: &mut Field) -> i32 {
        field.app.update();
        field.range()
    }

    #[test]
    fn a_waiting_actor_has_a_halved_range_on_its_next_turn() {
        let mut field = Field::by_range(|_| {});
        assert_eq!(field.range(), GREYWOLDS.base, "it starts at the base");
        field.wait();
        assert_eq!(settled(&mut field), 4, "seven, divided by two and rounded up");
    }

    #[test]
    fn an_attacker_has_a_doubled_range() {
        let mut field = Field::by_range(|_| {});
        let (player, watcher) = (field.player, field.watcher);
        let kind = field.app.world().get::<MeleeAttack>(watcher).unwrap().kind;
        field.app.world_mut().entity_mut(player).insert(MeleeAttack::new(kind, DiceRoll::flat(0)));
        field.stand_off(1);
        field.app.world_mut().write_message(Intent::new(player, crate::bump::Bump(atglyph_core::Direction::East)));
        field.app.update();
        assert_eq!(settled(&mut field), 14, "seven, doubled");
    }

    #[test]
    fn cover_halves_the_range() {
        let mut tiles = atglyph_grid::TileRegistry::standard();
        let bush = tiles.register(atglyph_grid::TileProps::floor("bush").cover(true)).unwrap();
        let mut field = Field::by_range_over(tiles, None);
        let at = field.at(field.player);
        assert!(field.app.world_mut().resource_mut::<WorldMap>().set_tile(at, bush));
        field.app.update();
        assert_eq!(field.range(), 3, "seven, divided by two and rounded down");
    }

    #[test]
    fn the_dark_halves_the_range_and_a_lit_tile_does_not() {
        let mut field = Field::by_range_over(atglyph_grid::TileRegistry::standard(), Some(0));
        field.app.update();
        assert_eq!(field.range(), 3, "in the dark band");
        let mut field = Field::by_range_over(atglyph_grid::TileRegistry::standard(), Some(100));
        field.app.update();
        assert_eq!(field.range(), GREYWOLDS.base, "in the lit band");
    }

    /// A range is worked out afresh for an actor that did nothing when the
    /// light changes under it, not only for one that moved or acted.
    #[test]
    fn an_actor_standing_still_takes_the_dark_when_the_light_goes_out() {
        let mut field = Field::by_range_over(atglyph_grid::TileRegistry::standard(), Some(100));
        field.app.update();
        assert_eq!(field.range(), GREYWOLDS.base, "in the lit band");
        field.app.world_mut().resource_mut::<crate::lighting::Lighting>().ambient = atglyph_grid::Light::white(0);
        field.app.update();
        field.app.update();
        assert_eq!(field.range(), 3, "in the dark band, without a step or a turn of its own");
    }

    /// Under the by-range rule an actor's range halves in shadow: an actor lit
    /// only by its own kept light has half the range of one in a fixture's
    /// light, and the range follows the shadow under an actor that stands
    /// still as it follows the light.
    #[test]
    fn an_actor_lit_only_by_its_own_kept_light_has_its_range_halved() {
        let rules = RangeRules { base: 14, shadow_divisor: 2, dark_divisor: 2, attack_multiplier: 1, ..GREYWOLDS };
        let mut field = Field::make(Some(StealthPlugin::by_range(rules)), None, FAR, SIGHT, Some(0), atglyph_grid::TileRegistry::standard(), |_| {});
        let player = field.player;
        field.app.world_mut().entity_mut(player).insert((crate::lighting::LightSource::new(200, 4, atglyph_grid::Rgb::WHITE), crate::lighting::KeepsShadow));
        field.app.update();
        field.app.update();
        let here = field.at(player);
        assert_eq!(field.app.world().resource::<crate::lighting::Lighting>().band(here), atglyph_grid::LightBand::Lit, "its lantern lights it");
        assert_eq!(field.range(), 7, "and leaves it in shadow: fourteen halved");
        let brazier = field.app.world_mut().spawn((Position(here.offset(0, 1)), crate::lighting::LightSource::new(200, 4, atglyph_grid::Rgb::WHITE))).id();
        field.app.update();
        field.app.update();
        assert_eq!(field.range(), 14, "in a fixture's light it is out of shadow, without a step or a turn of its own");
        field.app.world_mut().despawn(brazier);
        field.app.update();
        field.app.update();
        assert_eq!(field.range(), 7, "and back in shadow when the fixture goes");
        field.app.world_mut().entity_mut(player).remove::<crate::lighting::LightSource>();
        field.app.update();
        field.app.update();
        assert_eq!(field.range(), 3, "with no light at all it is in shadow and the dark: fourteen halved and halved again");
    }

    #[test]
    fn a_throw_at_an_actor_counts_as_an_attack_and_one_at_the_ground_does_not() {
        let mut field = Field::by_range(|_| {});
        let (player, watcher) = (field.player, field.watcher);
        let item = field.app.world_mut().spawn_empty().id();
        let at = Position(field.at(watcher));
        let throw = |field: &mut Field, struck| {
            field.app.world_mut().write_message(ItemEvent::Thrown { actor: player, item, at, struck });
            field.app.world_mut().write_message(ActionDone { actor: player, cost: 100, pace: crate::turn::Pace::Other });
            field.app.update();
            field.app.world().get::<LastDeed>(player).unwrap().0
        };
        assert_eq!(throw(&mut field, Some(watcher)), Deed::Attacked);
        assert_eq!(throw(&mut field, None), Deed::Acted);
    }

    fn blind() -> NoticeStats {
        NoticeStats { certain: 1, chance_pct: 0, lit_bonus: 0, memory: 3 }
    }

    fn keen() -> NoticeStats {
        NoticeStats { certain: 1, chance_pct: 100, lit_bonus: 0, memory: 3 }
    }

    /// A watcher whose certain radius only reaches the player in light.
    fn light_hunter() -> NoticeStats {
        NoticeStats { certain: 1, chance_pct: 0, lit_bonus: 10, memory: 3 }
    }

    #[test]
    fn a_watcher_gets_its_light_bonus_in_the_lit_band_and_not_in_the_dim_one() {
        // 40 is above the seen threshold of 16 and below bright at 64: the
        // player is seen but dim, so the bonus of ten does not reach five
        // tiles and a watcher that never rolls a chance never notices.
        let mut dim = Field::new(light_hunter(), 5, 10, true, Some(40));
        for _ in 0..3 {
            dim.wait();
        }
        assert!(!dim.aware().knows(dim.player), "dim light hides the player from a watcher that sees by light");

        let mut lit = Field::new(light_hunter(), 5, 10, true, Some(100));
        lit.wait();
        assert!(lit.aware().knows(lit.player), "in the lit band the bonus of ten covers five tiles");
    }

    #[test]
    fn a_hider_nobody_noticed_is_left_alone_and_one_they_did_is_hunted() {
        let mut quiet = Field::new(blind(), 5, 10, true, None);
        for _ in 0..4 {
            quiet.wait();
        }
        assert_eq!(quiet.distance(), 5, "an unnoticed player is not approached");
        assert!(!quiet.aware().knows(quiet.player));

        let mut loud = Field::new(keen(), 5, 10, true, None);
        for _ in 0..3 {
            loud.wait();
        }
        assert!(loud.distance() < 5, "a noticed player is hunted: {}", loud.distance());
        assert!(loud.aware().knows(loud.player));
    }

    #[test]
    fn without_the_plugin_an_authored_observer_still_sees_on_sight() {
        let mut field = Field::new(blind(), 5, 10, false, None);
        for _ in 0..3 {
            field.wait();
        }
        assert!(field.distance() < 5, "no StealthPlugin means the old behaviour, Notice or not: {}", field.distance());
    }

    #[test]
    fn a_blow_wakes_an_observer_that_never_saw_it_coming() {
        let mut field = Field::new(blind(), 5, 10, true, None);
        field.wait();
        assert!(!field.aware().knows(field.player));
        let (watcher, player) = (field.watcher, field.player);
        let kind = field.app.world().resource::<crate::registries::Registries>().damage_kinds.expect("kinetic");
        field.app.world_mut().write_message(DamageDealt {
            target: watcher,
            hit: Hit::by(player, kind, 1),
            dealt: 1,
            lost: 1,
            reach: crate::combat::DamageRoute::Melee,
        });
        field.wait();
        assert!(field.aware().knows(player), "struck, so it knows where from");
        field.wait();
        assert!(field.distance() < 5, "and goes for it: {}", field.distance());
    }

    /// A kill is not a notice: the log read "You kill the kobold; the kobold
    /// notices you!" because the killing blow woke its target. The one-blow
    /// kill goes through the real combat pass, and a blow that leaves the
    /// target standing still wakes it.
    #[test]
    fn a_blow_that_kills_an_unaware_target_does_not_make_it_notice() {
        let mut field = Field::new(blind(), 5, 10, true, None);
        field.app.init_resource::<Heard>().add_systems(Update, listen);
        field.wait();
        let (watcher, player) = (field.watcher, field.player);
        let kind = field.app.world().resource::<crate::registries::Registries>().damage_kinds.expect("kinetic");
        field.app.world_mut().write_message(crate::combat::DamageEvent::new(watcher, Hit::by(player, kind, 500)));
        field.wait();
        field.app.update();
        assert!(field.app.world().get::<crate::combat::Dead>(watcher).is_some() || field.app.world().get_entity(watcher).is_err(), "the blow killed it");
        assert_eq!(field.app.world().resource::<Heard>().0, 0, "and a dead target noticed nothing");

        let mut hurt = Field::new(blind(), 5, 10, true, None);
        hurt.wait();
        let (watcher, player) = (hurt.watcher, hurt.player);
        hurt.app.world_mut().write_message(crate::combat::DamageEvent::new(watcher, Hit::by(player, kind, 5)));
        hurt.wait();
        assert!(hurt.aware().knows(player), "one that survives the blow notices it");
    }

    /// A heal is not damage dealt, so one by a hider wakes nobody, whether
    /// it restored anything or found its target whole.
    #[test]
    fn a_heal_on_a_sleeper_does_not_wake_it() {
        let mut field = Field::new(blind(), 5, 10, true, None);
        field.wait();
        let (watcher, player) = (field.watcher, field.player);
        field.app.world_mut().write_message(crate::combat::Heal::new(watcher, 3).by(player));
        field.wait();
        field.app.world_mut().get_mut::<crate::combat::Health>(watcher).unwrap().current -= 2;
        field.app.world_mut().write_message(crate::combat::Heal::new(watcher, 3).by(player));
        field.wait();
        assert!(!field.aware().knows(player), "patched up, whole or not, and none the wiser");
    }

    #[test]
    fn a_blow_that_misses_wakes_an_observer_as_surely_as_one_that_lands() {
        let mut field = Field::new(blind(), 5, 10, true, None);
        field.wait();
        assert!(!field.aware().knows(field.player));
        let (watcher, player) = (field.watcher, field.player);
        field.app.world_mut().write_message(crate::accuracy::Missed { attacker: player, target: watcher, with: None, reach: crate::combat::DamageRoute::Shot });
        field.wait();
        assert!(field.aware().knows(player), "shot at and missed, so it knows where from");
    }

    /// A blow turned aside by a shield was aimed at it as surely as one
    /// that went wide, so it wakes the one it was aimed at the same way.
    #[test]
    fn a_blocked_attack_alerts_its_target_as_a_miss_does() {
        let mut field = Field::new(blind(), 5, 10, true, None);
        field.wait();
        assert!(!field.aware().knows(field.player));
        let (watcher, player) = (field.watcher, field.player);
        let shield = field.app.world_mut().spawn(crate::items::Item).id();
        let blocked = crate::shields::AttackBlocked { attacker: player, target: watcher, shield, with: None, reach: crate::combat::DamageRoute::Melee };
        field.app.world_mut().write_message(blocked);
        field.wait();
        assert!(field.aware().knows(player), "struck at and turned aside, so it knows where from");
    }

    #[test]
    fn a_lost_trail_is_walked_to_and_then_forgotten() {
        // Reach three and a gap of eight: the player is out of range, so
        // every turn is a turn without a sighting.
        let mut field = Field::new(blind(), 8, 3, true, None);
        let (watcher, player) = (field.watcher, field.player);
        let start = field.at(watcher);
        let rumour = start.offset(-3, 0);
        field.app.world_mut().get_mut::<Aware>(watcher).unwrap().0.insert(player, Awareness::Alert { at: rumour, stale_turns: 0 });
        field.wait();
        assert_eq!(field.at(watcher), start.offset(-1, 0), "it heads for where the player was last seen");
        for _ in 0..3 {
            field.wait();
        }
        assert!(!field.aware().knows(player), "and forgets once its memory of three turns runs out");
        let resting = field.at(watcher);
        field.wait();
        field.wait();
        assert_eq!(field.at(watcher), resting, "then waits, having nothing left to look for");
    }

    /// Whether the player was watched, as the vitals strip would ask.
    #[derive(Resource, Default)]
    struct Watched(Option<bool>);

    fn read_watched(watchers: Watchers, player: Query<Entity, With<Player>>, mut out: ResMut<Watched>) {
        out.0 = player.single().ok().map(|p| watchers.watched(p));
    }

    #[test]
    fn a_watcher_that_sees_on_sight_counts_and_an_observer_that_has_not_noticed_does_not() {
        let mut field = Field::new(blind(), 2, 10, true, None);
        field.app.init_resource::<Watched>().add_systems(PostUpdate, read_watched);
        field.wait();
        assert_eq!(field.app.world().resource::<Watched>().0, Some(false), "two tiles off and never noticed: not watching");

        // The same monster with no Notice sees on sight, the way every
        // monster in a game without stealth does, and it is watching.
        let watcher = field.watcher;
        field.app.world_mut().entity_mut(watcher).remove::<(Notice, Aware)>();
        field.wait();
        assert_eq!(field.app.world().resource::<Watched>().0, Some(true));
    }

    /// How many `Noticed` messages have been read, by a reader that sees
    /// each exactly once however long the buffer keeps it.
    #[derive(Resource, Default)]
    struct Heard(usize);

    fn listen(mut noticed: MessageReader<Noticed>, mut heard: ResMut<Heard>) {
        heard.0 += noticed.read().count();
    }

    /// How many blows have been swung at the player, counted as they are
    /// written, since the watcher's blow is `flat(0)` and health cannot
    /// show one.
    #[derive(Resource, Default)]
    struct Swings(usize);

    fn count_swings(mut struck: MessageReader<crate::combat::Struck>, player: Query<(), With<Player>>, mut swings: ResMut<Swings>) {
        swings.0 += struck.read().filter(|s| player.contains(s.target)).count();
    }

    /// An unseen player is not noticed, however keen the watcher and
    /// however close: a watcher that notices anything in reach every turn
    /// stands one step away and never learns it is there.
    #[test]
    fn an_unseen_subject_is_not_noticed_even_adjacent() {
        let mut field = Field::new(keen(), 1, 10, true, None);
        field.app.init_resource::<Swings>().add_systems(PostUpdate, count_swings);
        let player = field.player;
        make_unseen(&mut field.app, player);
        for _ in 0..4 {
            field.wait();
        }
        assert!(!field.aware().knows(player), "adjacent, keen, and none the wiser");
        assert_eq!(field.app.world().resource::<Swings>().0, 0, "and never swung at");
    }

    /// A watcher alert to the player loses it the moment it is unseen and
    /// searches where it last saw it, then forgets.
    #[test]
    fn a_watcher_that_knew_loses_the_unseen_and_forgets_after_its_memory() {
        let mut field = Field::build(keen(), 4, 10, true, None, |app| {
            app.init_resource::<Heard>().add_systems(Update, listen);
        });
        field.wait();
        assert!(field.aware().knows(field.player), "noticed first");
        let player = field.player;
        make_unseen(&mut field.app, player);
        for _ in 0..4 {
            field.wait();
        }
        assert!(!field.aware().knows(player), "a memory of three turns, and it forgot");
        assert_eq!(field.app.world().resource::<Heard>().0, 1, "and noticing was said once, on the flip, not again while it held");
    }

    /// A watcher alert to the player that loses it to the unseen does not
    /// stand still or wander: `filter_unseen` clears the player from its
    /// enemies the same as it would anything else out of sight, so
    /// `SearchLastKnown` reads the trail and it closes on where it last
    /// knew of them.
    ///
    /// The brain here drops `Hunt`, which would otherwise chase the same
    /// cell for the same reason `SearchLastKnown` does, the player never
    /// having moved: without `filter_unseen` clearing the enemy from the
    /// snapshot, `SearchLastKnown`'s own guard, that the enemies list is
    /// empty, would refuse to run at all, and this is the test that would
    /// fail if it did.
    #[test]
    fn a_watcher_that_lost_the_unseen_walks_toward_where_it_last_knew_of_them() {
        let mut field = Field::new(keen(), 5, 10, true, None);
        let brain = Brain::new().then(SearchLastKnown).then(Idle { chance_pct: 0 });
        field.app.world_mut().entity_mut(field.watcher).insert(Mind(Arc::new(brain)));
        field.wait();
        assert!(field.aware().knows(field.player), "noticed first");
        let last_known = field.aware().0.get(&field.player).and_then(|a| a.last_known()).expect("alert to somewhere");
        let player = field.player;
        make_unseen(&mut field.app, player);
        let before = atglyph_core::geometry::chebyshev(field.at(field.watcher), last_known);
        field.wait();
        field.wait();
        let after = atglyph_core::geometry::chebyshev(field.at(field.watcher), last_known);
        assert!(after < before, "closed on the cell it last knew of them: {before} to {after}");
    }

    /// Without awareness, a mind that sees on sight still does not see the
    /// unseen.
    #[test]
    fn a_mind_that_sees_on_sight_does_not_see_the_unseen() {
        let mut field = Field::new(blind(), 1, 10, true, None);
        field.app.init_resource::<Swings>().add_systems(PostUpdate, count_swings);
        let (watcher, player) = (field.watcher, field.player);
        field.app.world_mut().entity_mut(watcher).remove::<(Notice, Aware)>();
        field.wait();
        assert!(field.app.world().resource::<Swings>().0 > 0, "seen, adjacent, it swings: the test can fail");
        field.app.world_mut().resource_mut::<Swings>().0 = 0;
        make_unseen(&mut field.app, player);
        for _ in 0..3 {
            field.wait();
        }
        assert_eq!(field.app.world().resource::<Swings>().0, 0, "unseen, adjacent, and never swung at");
    }

    /// The vitals strip's question: nobody watches the unseen.
    #[test]
    fn nobody_is_watching_the_unseen() {
        let mut field = Field::new(keen(), 2, 10, true, None);
        field.app.init_resource::<Watched>().add_systems(PostUpdate, read_watched);
        field.wait();
        assert_eq!(field.app.world().resource::<Watched>().0, Some(true));
        let player = field.player;
        make_unseen(&mut field.app, player);
        field.wait();
        assert_eq!(field.app.world().resource::<Watched>().0, Some(false));
    }

    /// Makes `who` unseen at once, the way a game does: by a status
    /// registered as unseen, held for longer than any test here runs, and
    /// the marker [`mark_unseen`] keeps on for it. By hand rather than by
    /// an `ApplyStatus`, so it is on before the next pass rather than during it.
    fn make_unseen(app: &mut App, who: Entity) {
        let statuses = atglyph_rules::Registry::from_defs(vec![atglyph_rules::StatusDef::new("hidden").unseen()]).unwrap();
        let hidden = statuses.expect("hidden");
        let world = app.world_mut();
        world.resource_mut::<crate::registries::Registries>().statuses = statuses;
        world.resource_scope(|world, registries: Mut<crate::registries::Registries>| {
            let (mut afflicted, mut stats) =
                world.query::<(&mut crate::status::ActiveStatuses, &mut crate::status::StatBlock)>().get_mut(world, who).expect("an actor");
            afflicted.0.apply(hidden, 1000, None, &registries.statuses, &mut stats.0);
        });
        world.entity_mut(who).insert(Unseen);
    }

    /// The field, with a `hidden` status registered as
    /// unseen, returned with its id.
    fn hiding_field(notice: NoticeStats, gap: i32) -> (Field, atglyph_rules::StatusId) {
        let mut field = Field::build(notice, gap, 10, true, None, |_| {});
        let statuses = atglyph_rules::Registry::from_defs(vec![atglyph_rules::StatusDef::new("hidden").unseen()]).unwrap();
        let hidden = statuses.expect("hidden");
        field.app.world_mut().resource_mut::<crate::registries::Registries>().statuses = statuses;
        (field, hidden)
    }

    fn hide(field: &mut Field, status: atglyph_rules::StatusId) {
        let player = field.player;
        field.app.world_mut().write_message(crate::status::ApplyStatus { target: player, status, turns: 5, by: None, held_by: None });
        field.wait();
    }

    /// Holding an unseen status is being unseen, and losing it is being
    /// seen again.
    #[test]
    fn an_unseen_status_marks_its_holder_while_it_lasts() {
        let (mut field, hidden) = hiding_field(blind(), 6);
        hide(&mut field, hidden);
        assert!(field.app.world().get::<Unseen>(field.player).is_some());
        for _ in 0..6 {
            field.wait();
        }
        assert!(field.app.world().get::<Unseen>(field.player).is_none(), "five turns, and it wore off");
    }

    /// A blow ends it in the pass it is struck, before the damage lands, and
    /// the one struck knows where from and answers on its very next turn.
    ///
    /// The answer is what shows the order: one update runs every pass up to
    /// the player's next turn, so a cure that landed a pass late would still
    /// be gone by the end of it, but the watcher would have decided its turn
    /// with the player still unseen and swung at nothing.
    #[test]
    fn striking_from_the_unseen_ends_it_and_wakes_the_one_struck() {
        let (mut field, hidden) = hiding_field(blind(), 1);
        field.app.init_resource::<Swings>().add_systems(PostUpdate, count_swings);
        hide(&mut field, hidden);
        let (player, watcher) = (field.player, field.watcher);
        let kind = field.app.world().resource::<crate::registries::Registries>().damage_kinds.expect("kinetic");
        field.app.world_mut().entity_mut(player).insert(MeleeAttack::new(kind, DiceRoll::flat(1)));
        field.app.world_mut().write_message(Intent::new(player, crate::combat::Attack(watcher)));
        field.app.update();
        assert!(field.app.world().get::<Unseen>(player).is_none(), "the blow ended it");
        assert!(field.aware().knows(player), "and the one struck knows where from");
        assert_eq!(field.app.world().resource::<Swings>().0, 1, "and swings back at an attacker it can see");
    }

    /// An unseen status hides its holder in the pass it goes on, so the next
    /// mind to decide, even one that sees on sight standing next to it,
    /// already cannot see it.
    #[test]
    fn a_status_hides_its_holder_from_the_very_next_mind_to_decide() {
        let (mut field, hidden) = hiding_field(blind(), 1);
        field.app.init_resource::<Swings>().add_systems(PostUpdate, count_swings);
        let watcher = field.watcher;
        field.app.world_mut().entity_mut(watcher).remove::<(Notice, Aware)>();
        field.wait();
        assert!(field.app.world().resource::<Swings>().0 > 0, "seen, adjacent, it swings: the test can fail");
        field.app.world_mut().resource_mut::<Swings>().0 = 0;
        hide(&mut field, hidden);
        assert_eq!(field.app.world().resource::<Swings>().0, 0, "hidden on the player's turn, and not swung at on the watcher's");
    }

    /// Harm credited to the unseen that was no attack, such as a thing it
    /// used hurting those around it, does not give it away: only an attack
    /// does.
    #[test]
    fn harm_that_is_no_attack_does_not_give_the_unseen_away() {
        let mut field = Field::new(blind(), 5, 10, true, None);
        let (watcher, player) = (field.watcher, field.player);
        make_unseen(&mut field.app, player);
        let kind = field.app.world().resource::<crate::registries::Registries>().damage_kinds.expect("kinetic");
        field.app.world_mut().write_message(DamageDealt {
            target: watcher,
            hit: Hit::by(player, kind, 1),
            dealt: 1,
            lost: 1,
            reach: crate::combat::DamageRoute::Melee,
        });
        field.wait();
        assert!(!field.aware().knows(player), "hurt by something it never saw, and none the wiser");
    }

    /// A hiding field that can also throw and use abilities: `jab`, a bolt
    /// that harms whoever it reaches, and `steady`, which mends its user
    /// and touches nobody else, both granted to the player.
    fn armed_field(gap: i32) -> (Field, atglyph_rules::StatusId) {
        let mut field = Field::build(blind(), gap, 10, true, None, |app| {
            use crate::app::EngineApp;
            app.add_plugins((crate::items::ItemsPlugin, crate::throwing::ThrowingPlugin, crate::ability::AbilitiesPlugin));
            app.add_engine_effects();
            // `two_sides` registers `kinetic` as the only damage kind, so the
            // same one-kind registry here resolves to the same id; the
            // abilities have to be in before play begins, which checks them.
            let kinds = atglyph_rules::Registry::from_defs(vec![atglyph_rules::DamageKind::new("kinetic")]).unwrap();
            let names = atglyph_rules::Names::new().damage_kinds(&kinds);
            let abilities = crate::ability::Abilities::load(
                r#"[
                    (name: "jab", mode: Bolt(range: 8), effects: [(kind: "Harm", args: (kind: "kinetic", roll: "1"))]),
                    (name: "steady", aim: SelfOnly, mode: Own, effects: [(kind: "Mend", args: (roll: "1"))]),
                ]"#,
                app.world().resource::<crate::effects::EffectKinds>(),
                &names,
            )
            .expect("the abilities load");
            app.insert_resource(abilities);
        });
        let statuses = atglyph_rules::Registry::from_defs(vec![atglyph_rules::StatusDef::new("hidden").unseen()]).unwrap();
        let hidden = statuses.expect("hidden");
        field.app.world_mut().resource_mut::<crate::registries::Registries>().statuses = statuses;
        let known = {
            let abilities = field.app.world().resource::<crate::ability::Abilities>();
            vec![abilities.expect("jab"), abilities.expect("steady")]
        };
        let player = field.player;
        field.app.world_mut().entity_mut(player).insert((crate::ability::Grants(known), crate::items::Inventory::default()));
        field.wait();
        (field, hidden)
    }

    fn unseen(field: &Field) -> bool {
        field.app.world().get::<Unseen>(field.player).is_some()
    }

    /// An ability used on oneself is no attack and leaves its user unseen;
    /// one used on another ends it, in the pass it lands, before the harm
    /// does, so the one hit wakes to where it came from.
    #[test]
    fn an_ability_used_on_another_ends_it_and_one_used_on_yourself_does_not() {
        let (mut field, hidden) = armed_field(6);
        let (player, watcher) = (field.player, field.watcher);
        let (jab, steady) = {
            let abilities = field.app.world().resource::<crate::ability::Abilities>();
            (abilities.expect("jab"), abilities.expect("steady"))
        };
        hide(&mut field, hidden);
        let here = field.at(player);
        field.app.world_mut().write_message(Intent::new(player, crate::ability::Use { ability: steady, aim: here }));
        field.app.update();
        assert!(unseen(&field), "a stim in the arm is not an attack");

        let there = field.at(watcher);
        field.app.world_mut().write_message(Intent::new(player, crate::ability::Use { ability: jab, aim: there }));
        field.app.update();
        assert!(!unseen(&field), "one aimed at another is");
        assert!(field.aware().knows(player), "and the one it hit knows where from");
    }

    /// A thing in the player's bag whose `use` is `triggers`, an aimed one.
    fn carry(field: &mut Field, triggers: &str) -> Entity {
        use crate::effects::{EffectKinds, TriggerKinds, Triggers};
        let specs: Vec<atglyph_rules::TriggerSpec> = atglyph_rules::Names::new().load_list(triggers).expect("the triggers parse");
        let built = {
            let world = field.app.world();
            let names = world.resource::<crate::registries::Registries>().names();
            Triggers::build(&specs, &[], world.resource::<TriggerKinds>(), world.resource::<EffectKinds>(), &names).expect("the triggers build")
        };
        let thing = field.app.world_mut().spawn((crate::items::Item, built)).id();
        let player = field.player;
        field.app.world_mut().get_mut::<crate::items::Inventory>(player).unwrap().items.push(thing);
        thing
    }

    /// A staff pointed from the unseen gives its user away as a blow does:
    /// aimed at bare ground and catching nobody it is no attack, and aimed
    /// at another it ends the unseen in the pass it lands, before the harm
    /// does, so the one it hit wakes to where it came from.
    #[test]
    fn an_unseen_user_that_zaps_another_is_seen_after_and_the_one_zapped_knows_where_from() {
        let (mut field, hidden) = armed_field(6);
        let (player, watcher) = (field.player, field.watcher);
        let staff = carry(
            &mut field,
            r#"[(on: "use", targeting: (mode: Ball(range: 8, radius: 1), aim: Ground), effects: [(kind: "Harm", args: (kind: "kinetic", roll: "1"))])]"#,
        );
        hide(&mut field, hidden);

        let bare = field.at(player).offset(0, -4);
        field.app.world_mut().write_message(Intent::new(player, crate::items::UseItemAt { item: staff, at: bare }));
        field.app.update();
        assert!(unseen(&field), "a blast on bare ground catches nobody and gives nobody away");
        assert!(!field.aware().knows(player));

        let there = field.at(watcher);
        field.app.world_mut().write_message(Intent::new(player, crate::items::UseItemAt { item: staff, at: there }));
        field.app.update();
        assert!(field.app.world().get::<crate::combat::Health>(watcher).unwrap().current < 100, "the zap landed: the test can fail");
        assert!(!unseen(&field), "a staff pointed at another is an attack");
        assert!(field.aware().knows(player), "and the one it hit knows where from");
    }

    /// A throw ends it when it lands, not when it leaves the hand: watched,
    /// the flight holds the turn, and the user stays unseen until the pass
    /// the thing comes down, which is the pass the one it hit wakes to it.
    #[test]
    fn a_throw_ends_it_in_the_pass_it_lands_even_after_a_watched_flight() {
        let (mut field, hidden) = armed_field(4);
        let (player, watcher) = (field.player, field.watcher);
        let kind = field.app.world().resource::<crate::registries::Registries>().damage_kinds.expect("kinetic");
        let knife = field.app.world_mut().spawn((crate::items::Item, crate::throwing::Throwable::new(Some(6), Some((kind, DiceRoll::flat(1)))))).id();
        field.app.world_mut().get_mut::<crate::items::Inventory>(player).unwrap().items.push(knife);
        hide(&mut field, hidden);
        field.app.world_mut().resource_mut::<crate::cue::CueWait>().watch();

        let there = field.at(watcher);
        field.app.world_mut().write_message(Intent::new(player, crate::throwing::Throw { item: knife, at: there }));
        field.app.update();
        assert!(field.app.world().resource::<crate::cue::CueWait>().in_flight(), "the knife is in the air");
        assert!(unseen(&field), "and its thrower is still unseen while it flies");

        field.app.world_mut().resource_mut::<crate::cue::CueWait>().release();
        field.app.update();
        assert!(!unseen(&field), "it landed, and the throw ended it");
        assert!(field.aware().knows(player), "and the one it hit knows where from");
    }

    /// A hiding field whose player wears, in its one slot, a thing whose use
    /// puts `hidden` on them for twenty turns held by the thing, with the
    /// watcher stripped of its noticing so it sees on sight, and returned
    /// with the thing.
    fn worn_hiding_field() -> (Field, Entity) {
        let mut field = Field::build(blind(), 1, 10, true, None, |app| {
            use crate::app::EngineApp;
            app.add_plugins((crate::items::ItemsPlugin, crate::effects::EffectsPlugin));
            app.add_engine_effects();
        });
        let statuses = atglyph_rules::Registry::from_defs(vec![atglyph_rules::StatusDef::new("hidden").unseen()]).unwrap();
        field.app.world_mut().resource_mut::<crate::registries::Registries>().statuses = statuses;
        let triggers = {
            let uses = r#"[(on: "use", effects: [(kind: "Inflict", args: (status: "hidden", turns: 20, while_worn: true))])]"#;
            let specs: Vec<atglyph_rules::TriggerSpec> =
                ron::Options::default().with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME).from_str(uses).expect("the triggers parse");
            let world = field.app.world();
            let names = world.resource::<crate::registries::Registries>().names();
            crate::effects::Triggers::build(
                &specs,
                &[],
                world.resource::<crate::effects::TriggerKinds>(),
                world.resource::<crate::effects::EffectKinds>(),
                &names,
            )
            .expect("the triggers build")
        };
        let slot = atglyph_rules::SlotId::from_raw(0);
        let plate = field.app.world_mut().spawn((crate::items::Item, triggers, crate::items::Wearable(atglyph_rules::EquipShape::in_slot(slot)))).id();
        let (player, watcher) = (field.player, field.watcher);
        field
            .app
            .world_mut()
            .entity_mut(player)
            .insert((crate::items::Inventory { items: vec![plate] }, crate::items::Equipped(atglyph_rules::Equipment::with_slot_count(1))));
        field.app.world_mut().entity_mut(watcher).remove::<(Notice, Aware)>();
        field.app.world_mut().write_message(Intent::new(player, crate::items::Equip(plate)));
        field.app.update();
        (field, plate)
    }

    /// Taking off the thing that holds an unseen status shows its wearer in
    /// the pass it comes off: a watcher standing next to them, which sees
    /// on sight, swings on its very next turn.
    ///
    /// As for a blow, the swing is what shows the order: a cure a pass
    /// late would leave the watcher deciding with its neighbour unseen.
    #[test]
    fn a_held_unseen_status_ends_the_pass_its_thing_comes_off_and_the_next_mind_sees_its_wearer() {
        let (mut field, plate) = worn_hiding_field();
        field.app.init_resource::<Swings>().add_systems(PostUpdate, count_swings);
        let player = field.player;
        field.wait();
        assert!(field.app.world().resource::<Swings>().0 > 0, "seen, adjacent, it swings: the test can fail");
        field.app.world_mut().write_message(Intent::new(player, crate::items::UseItem(plate)));
        field.app.update();
        assert!(unseen(&field), "used while worn, and hidden");
        field.app.world_mut().resource_mut::<Swings>().0 = 0;
        field.wait();
        assert_eq!(field.app.world().resource::<Swings>().0, 0, "hidden, and not swung at");
        field.app.world_mut().write_message(Intent::new(player, crate::items::Unequip(plate)));
        field.app.update();
        assert!(!unseen(&field), "taken off, and seen again");
        assert_eq!(field.app.world().resource::<Swings>().0, 1, "and swung at on the watcher's very next turn");
    }

    /// `filter_unseen` clears the unseen out of a mind's allies and others
    /// just as it does its enemies: the roster sorts by relation alone, so
    /// without this an unseen ally or bystander would still be told about,
    /// which the vitals strip's own question already shows is wrong for an
    /// enemy.
    ///
    /// Read through the snapshot the minds build, the way
    /// `a_mind_is_told_the_bodies_it_can_see_and_whose_they_were` in
    /// `remains.rs` reaches it: a system recording it right after the
    /// filter chain runs, in the same set.
    #[test]
    fn filter_unseen_clears_an_unseen_actor_from_allies_and_others_as_well_as_enemies() {
        use crate::plugin::{PerceiveSet, Turn};
        use crate::turn::{Intent, Wait};

        /// What the watcher's snapshot held of each roster, after the
        /// filter chain ran.
        #[derive(Resource, Default)]
        struct Told {
            enemies: Vec<Entity>,
            allies: Vec<Entity>,
            others: Vec<Entity>,
        }

        fn record(thinking: Res<Thinking>, mut told: ResMut<Told>) {
            if let Some(snapshot) = thinking.snapshot() {
                told.enemies = snapshot.enemies.iter().map(|e| e.id).collect();
                told.allies = snapshot.allies.iter().map(|e| e.id).collect();
                told.others = snapshot.others.iter().map(|e| e.id).collect();
            }
        }

        let mut app = headless_app();
        app.add_plugins((FovPlugin, CombatPlugin, MindsPlugin, StealthPlugin::per_observer()))
            .init_resource::<Told>()
            .add_systems(Turn, record.in_set(PerceiveSet::Filter).after(filter_unnoticed));
        let start = crate::testing::ground(&mut app);
        let sides = crate::testing::two_sides(&mut app);

        // The player only needs to wait so the watcher, standing close
        // enough to be admitted to play, gets a turn of its own; it is the
        // player's own side, so it counts as one more enemy of the watcher
        // besides `enemy_seen`, which the assertions below allow for.
        let player =
            app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(10), Health::full(30), Armor::flat(0), Faction(sides.ours))).id();
        let watcher = app
            .world_mut()
            .spawn((
                Actor,
                Blocks,
                Position(start.offset(3, 0)),
                Health::full(30),
                Faction(sides.theirs),
                Perception(10),
                Viewshed::new(10),
                Mind(Arc::new(Brain::new())),
            ))
            .id();
        // An enemy of the watcher (the player's own side), an ally (the
        // watcher's own side) and an other (no side at all), each seen and
        // each unseen, all standing close enough for the roster to sort.
        let enemy_seen = app.world_mut().spawn((Actor, Blocks, Position(start.offset(4, 0)), Health::full(10), Faction(sides.ours))).id();
        let enemy_unseen = app.world_mut().spawn((Actor, Blocks, Position(start.offset(4, 1)), Health::full(10), Faction(sides.ours))).id();
        let ally_seen = app.world_mut().spawn((Actor, Blocks, Position(start.offset(2, 0)), Health::full(10), Faction(sides.theirs))).id();
        let ally_unseen = app.world_mut().spawn((Actor, Blocks, Position(start.offset(2, 1)), Health::full(10), Faction(sides.theirs))).id();
        let other_seen = app.world_mut().spawn((Actor, Blocks, Position(start.offset(3, 1)), Health::full(10))).id();
        let other_unseen = app.world_mut().spawn((Actor, Blocks, Position(start.offset(3, -1)), Health::full(10))).id();
        for unseen in [enemy_unseen, ally_unseen, other_unseen] {
            make_unseen(&mut app, unseen);
        }

        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.world_mut().write_message(Intent::new(player, Wait));
        app.update();

        let told = app.world().resource::<Told>();
        assert!(told.enemies.contains(&enemy_seen), "the seen enemy stays: {:?}", told.enemies);
        assert!(!told.enemies.contains(&enemy_unseen), "and the unseen one is gone: {:?}", told.enemies);
        assert!(told.allies.contains(&ally_seen), "the seen ally stays: {:?}", told.allies);
        assert!(!told.allies.contains(&ally_unseen), "and the unseen one is gone: {:?}", told.allies);
        assert_eq!(told.others, vec![other_seen], "the seen other stays and the unseen one is gone");
        let _ = (other_unseen, watcher);
    }

    #[test]
    fn cover_lying_on_the_ground_halves_the_range_until_it_is_gone() {
        let mut tiles = atglyph_grid::TileRegistry::standard();
        let bush = tiles.register(atglyph_grid::TileProps::floor("bush").on_surface().cover(true)).unwrap();
        let mut field = Field::by_range_over(tiles, None);
        let at = field.at(field.player);
        assert!(field.app.world_mut().resource_mut::<WorldMap>().set_surface(at, Some(bush)));
        field.app.update();
        assert_eq!(field.range(), 3, "seven, divided by two and rounded down");
        assert!(field.app.world_mut().resource_mut::<WorldMap>().set_surface(at, None));
        field.app.update();
        assert_eq!(field.range(), GREYWOLDS.base, "and the whole range again in the open");
    }
}
