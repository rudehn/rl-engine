//! Noise: a second sense beside sight, and what a listener does with it.
//!
//! Opt-in. Without [`NoisePlugin`] nothing is heard, and every mind acts on
//! what it can see exactly as it always has. With it, every noise made in a
//! pass floods once from where it was made, walls stop it and a closed door
//! muffles it, and every listener it reaches within its own reach goes to
//! look; a sleeper wakes to it on [`NoiseRules::wake_pct`] a turn, and
//! goes to look only if it does (`wake_on_noise`). How far a listener hears
//! is its [`HearingStats::reach_pct`] of the sound's loudness, a share of
//! that while it sleeps ([`NoiseRules::asleep_pct`]), and [`earshot`] is
//! the same rule as cells, for a game drawing how far a sound carries.
//!
//! A listener hears a place, never a who. Who made a sound decides nothing
//! but that its maker does not hear it, because a monster behind a wall
//! cannot tell a friend's footsteps from an enemy's; it hears something, it
//! goes to see, and whether it then sees anyone is the ordinary sight and
//! notice roll. A sound at a cell it can already see is not followed: it
//! has looked.
//!
//! What was heard is a [`Heard`] of its own rather than an entry in
//! stealth's [`Aware`](crate::stealth::Aware), so a game with noise and no
//! stealth still has monsters that come round the corner to see what the
//! clatter was. Both offer their trail to [`Thinking`], which follows the
//! freshest.
//!
//! Heard in [`TurnSet::Listen`](crate::plugin::TurnSet::Listen), after the
//! pass's reactions, so a noise a game writes in `React` is heard in the
//! same pass as the engine's own. Nothing persists between turns except
//! what each listener remembers, which is not saved, as awareness is not.
//!
//! Content makes a noise with the [`Noise`](crate::effects::Noise) effect
//! this plugin registers, a grenade going off where it lands, and names its
//! sound; [`SoundNames`] puts the sounds in scope where effects are built,
//! so a sound nobody declared fails the load rather than a throw.

use crate::app::EngineApp;
use atglyph_core::turn::BASE_ACTION_COST;
use atglyph_core::{Id, Interner, Point, geometry};
use atglyph_rules::Names;
use atglyph_rules::ai::awareness::Awareness;
use atglyph_rules::ai::hearing::{self, HearingStats, Muffle, SoundFlood};
use bevy::prelude::*;

use crate::combat::{DamageEvent, Dead};
use crate::components::{MyTurn, Player, Position};
use crate::doors::DoorEvent;
use crate::items::ItemEvent;
use crate::minds::{Sight, Thinking};
use crate::places::{MapId, OnMap};
use crate::turn::Stepped;
use crate::world::WorldMap;

/// What a sound was, as an interned name. Never constructed; it only
/// types [`SoundId`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Sound {}

/// What a sound was, for a game phrasing a log line or reacting in its
/// own systems. Interned by [`Sounds`], so there is no closed list of what
/// can make a noise.
pub type SoundId = Id<Sound>;

/// Every kind of sound in play, in the order they were first named.
///
/// The engine's own are interned first, so their ids are the constants on
/// this type; a game adds its own with [`EngineApp::add_sound`].
#[derive(Resource, Debug, Clone)]
pub struct Sounds(Interner<Sound>);

impl Sounds {
    /// Someone took a step.
    pub const STEP: SoundId = SoundId::from_raw(0);
    /// Someone struck a blow, with whatever it was struck with.
    pub const STRIKE: SoundId = SoundId::from_raw(1);
    /// A door opened or closed.
    pub(crate) const DOOR: SoundId = SoundId::from_raw(2);
    /// A thrown thing came to rest.
    pub(crate) const LANDING: SoundId = SoundId::from_raw(3);

    /// The engine's sounds, in the order their ids are handed out.
    pub const BUILT_IN: [&'static str; 4] = ["step", "strike", "door", "landing"];

    /// The id for `name`, assigning a new one if it is unseen.
    pub fn declare(&mut self, name: &str) -> SoundId {
        self.0.intern(name)
    }

    /// The id for `name`, if it has been declared.
    pub fn get(&self, name: &str) -> Option<SoundId> {
        self.0.get(name)
    }

    /// The name behind `id`.
    pub fn name(&self, id: SoundId) -> &str {
        self.0.name(id)
    }
}

impl Default for Sounds {
    fn default() -> Self {
        let mut names = Interner::new();
        for name in Self::BUILT_IN {
            names.intern(name);
        }
        Self(names)
    }
}

/// The body of [`EngineApp::add_sound`](crate::app::EngineApp::add_sound).
pub(crate) fn add_sound<'a>(app: &'a mut App, name: &str) -> &'a mut App {
    app.init_resource::<Sounds>();
    app.world_mut().resource_mut::<Sounds>().declare(name);
    app
}

/// Puts the sounds in play in scope for a content load, so an effect that
/// makes one names it and a typo fails at load, naming it.
///
/// A sound is interned while the app is built, by the engine and by
/// [`EngineApp::add_sound`], rather than loaded from a file, so it is not in
/// [`Registries`](crate::Registries) and not in its
/// [`names`](crate::Registries::names): a game with noise chains this onto
/// those wherever it builds effects, `registries.names().sounds(&sounds)`,
/// as the engine does for props.
pub trait SoundNames<'a> {
    /// These names with every sound declared so far beside them.
    fn sounds(self, sounds: &'a Sounds) -> Self;
}

impl<'a> SoundNames<'a> for Names<'a> {
    fn sounds(self, sounds: &'a Sounds) -> Self {
        self.interned("sound", &sounds.0)
    }
}

/// How loud the engine's own actions are, in whole steps of how far they
/// carry over open ground, what a closed door does to a sound, and how far
/// a sleeper hears and how surely what it hears wakes it.
///
/// No defaults: how loud a step is, is balance. Zero makes no noise at all,
/// which is how a game leaves one of the engine's sources out.
/// `door_muffle: Muffle::Steps(n)`, `asleep_pct: 100` and `wake_pct: 100`
/// hear as the engine did before any of them was a rule.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoiseRules {
    /// A step, for an actor with no [`Footfall`] of its own.
    pub step: i32,
    /// A blow, made where the attacker stands.
    pub strike: i32,
    /// A door opening or closing.
    pub door: i32,
    /// A thrown thing coming to rest.
    pub landing: i32,
    /// What a closed door does to a sound passing it: takes steps off
    /// what is left, or halves it.
    pub door_muffle: Muffle,
    /// How far a sleeper hears, in percent of how far it hears awake: 50
    /// hears half as far, 100 as far as awake.
    pub asleep_pct: u32,
    /// The chance, in percent, that a sleeper wakes in a whole turn of the
    /// clock in which it heard anything: one roll that turn however many
    /// sounds and passes it held, so a fight's every blow is not another
    /// chance, and a fast sleeper and a slow one wake alike. 100 wakes it
    /// at the first sound it hears, as before this was a rule, and draws
    /// nothing; nought sleeps through every sound. Under 100 and over
    /// nought it draws from the run's seed, which the plugin then asks for.
    pub wake_pct: u32,
}

impl NoiseRules {
    /// How far `ear` hears, in percent of a sound's loudness: its own
    /// [`reach_pct`](HearingStats::reach_pct), and [`asleep_pct`](Self::asleep_pct)
    /// of that while it sleeps, rounded down.
    pub fn reach_pct(&self, ear: &HearingStats, asleep: bool) -> u32 {
        if asleep { (u64::from(ear.reach_pct) * u64::from(self.asleep_pct) / 100).min(u64::from(u32::MAX)) as u32 } else { ear.reach_pct }
    }
}

/// A sound, made this pass.
///
/// The engine writes one for its own actions; a game writes one for
/// anything else, a shout, a spell, a shelf coming down, and it is heard
/// the same way. Heard in the pass it was written in when written by
/// [`TurnSet::React`](crate::plugin::TurnSet::React) at the latest.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct MakeNoise {
    /// Where it was made.
    pub at: Point,
    /// How far it carries over open ground, in whole steps.
    pub loudness: i32,
    /// What it was.
    pub sound: SoundId,
    /// Who made it, for a game's own reactions. The engine reads it only
    /// so its maker does not hear it: a listener hears a place, not a who,
    /// but it knows its own footsteps.
    pub maker: Option<Entity>,
}

/// A listener heard a noise.
///
/// Written for every listener that heard it, the player included when the
/// player has [`Hearing`], so a game can log "you hear a door open".
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoiseHeard {
    /// Who heard it.
    pub listener: Entity,
    /// Where it was made.
    pub at: Point,
    /// What it was.
    pub sound: SoundId,
    /// Who made it, as the noise said.
    pub maker: Option<Entity>,
    /// How much of the listener's reach of it was still left when it
    /// arrived, in hundredths of a step over open ground, the same unit
    /// every clock here counts in: what a meter reads, what
    /// `Hearing::threshold` is measured against, and what the loudest of a
    /// pass's arrivals is chosen by. A shout next door arrives louder than
    /// the same shout across the deck, and louder to keen ears than to dull
    /// ones.
    ///
    /// Under [`Muffle::Steps`] it is the listener's reach less the way's
    /// steps, a closed door counting a step and its muffle. Under
    /// [`Muffle::Halves`] it is what is left once each door on the way has
    /// halved it, by the way that leaves the most
    /// ([`SoundFlood::left_at`](hearing::SoundFlood::left_at)): 20 with 18
    /// left at a door has 9 left beyond it and 8 a step on.
    pub left: i32,
}

/// How keenly this actor hears. Absent, it is deaf, which is how every
/// actor behaved before noise.
///
/// Brings a [`Heard`] with it, so a listener is ready to remember the
/// moment it is spawned.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Default, Deref, DerefMut)]
#[require(Heard)]
pub struct Hearing(pub HearingStats);

/// What this listener last heard, and how many of its turns ago.
///
/// An [`Awareness`], because "heard something there, this long ago" is
/// exactly an alert that decays, and it is forgotten the way a lost trail
/// is. Not saved, as [`Aware`](crate::stealth::Aware) is not: a monster on
/// its way to look at a sound forgets it on load.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Default, Deref)]
pub struct Heard(pub Awareness);

/// How loud this actor's steps are, in place of [`NoiseRules::step`]:
/// heavier for something that clatters, zero for something that pads.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Deref)]
pub struct Footfall(pub i32);

/// Whether [`NoisePlugin`] was added, for the systems outside this module
/// that read what was heard.
///
/// Asked of the plugin rather than of the components, as
/// `StealthRunning` is, because
/// [`Hearing`] brings a [`Heard`] with it whether or not anything will ever
/// fill it. Nor of [`NoiseHeard`]: a view that reads it registers it too,
/// so a game with the view and not the plugin would read as hearing.
#[derive(bevy::ecs::system::SystemParam)]
pub struct NoiseRunning<'w> {
    added: Option<Res<'w, NoiseAdded>>,
}

impl NoiseRunning<'_> {
    /// Whether noise is running.
    pub fn get(&self) -> bool {
        self.added.is_some()
    }
}

/// Present once [`NoisePlugin`] was added, and inserted by nothing else:
/// the proof [`NoiseRunning`] reads.
#[derive(Resource)]
struct NoiseAdded;

/// The flood every noise reuses, so hearing allocates nothing once it has
/// grown to the loudest sound in play.
#[derive(Resource, Debug, Default)]
pub(crate) struct Earshot(SoundFlood);

/// Floods a sound made at `at` over the current map, as far as a way
/// costing `limit` hundredths of a step, in world coordinates. What lies
/// outside the loaded window stops it, as a wall does.
fn flood(flood: &mut SoundFlood, map: &WorldMap, at: Point, limit: i32, rules: &NoiseRules) {
    flood.build(at, limit, rules.door_muffle, |p| hearing::carries(map.blocks_projectiles(p), map.opens(p).is_some()));
}

/// The most a way to a listener hearing at `pct` percent with `threshold`
/// may cost for it to hear a sound of `loudness`, in hundredths of a step:
/// what a way's cost takes off is at most what is left, a halving door only
/// taking more, so no way costing more leaves the threshold.
fn farthest(loudness: i32, pct: u32, threshold: i32) -> i32 {
    hearing::left_after(loudness, pct, 0).saturating_sub(threshold.saturating_mul(BASE_ACTION_COST as i32))
}

/// What is left at `at` of the sound `cells` flooded, of `loudness`, for a
/// listener hearing at `pct` percent with `threshold`, if it hears it: the
/// one rule [`resolve_noise`] and [`earshot`] both answer by.
fn arrives(cells: &SoundFlood, at: Point, loudness: i32, pct: u32, threshold: i32) -> Option<i32> {
    cells.left_at(at, loudness, pct).filter(|&left| hearing::heard(left, threshold))
}

/// Every cell where a listener hearing by `ear`, asleep or not, hears a
/// sound of `loudness` made at `at`, in row-major order: exactly the cells
/// where [`NoisePlugin`] would tell such a listener of it, by the same flood
/// and the same rule, for a game drawing how far a sound carries.
///
/// Walls are never among them, and a sound made outside the loaded window
/// reaches nowhere. A noise of nought or less reaches nowhere either, as it
/// is heard by nobody.
pub fn earshot(map: &WorldMap, at: Point, loudness: i32, ear: &HearingStats, asleep: bool, rules: &NoiseRules) -> Vec<Point> {
    if loudness <= 0 {
        return Vec::new();
    }
    let pct = rules.reach_pct(ear, asleep);
    let mut cells = SoundFlood::default();
    flood(&mut cells, map, at, farthest(loudness, pct, ear.threshold), rules);
    cells.reached().map(|(p, _)| p).filter(|&p| arrives(&cells, p, loudness, pct, ear.threshold).is_some()).collect()
}

/// Adds hearing: noise from the engine's own actions and a game's, carried
/// through walls and doors, and listeners that go to look.
///
/// ```
/// use bevy::prelude::*;
/// use atglyph_bevy::noise::{NoisePlugin, NoiseRules};
/// use atglyph_rules::ai::Muffle;
///
/// let mut app = App::new();
/// app.add_plugins(NoisePlugin::new(NoiseRules { step: 2, strike: 8, door: 5, landing: 6, door_muffle: Muffle::Halves, asleep_pct: 50, wake_pct: 25 }));
/// ```
pub struct NoisePlugin {
    rules: NoiseRules,
}

impl NoisePlugin {
    /// Hearing, with the engine's own actions as loud as `rules` says.
    pub fn new(rules: NoiseRules) -> Self {
        Self { rules }
    }
}

impl Plugin for NoisePlugin {
    fn build(&self, app: &mut App) {
        use crate::app::EngineApp;
        use crate::plugin::{DecideSet, PerceiveSet, Turn, TurnSet};
        // What the engine's sources read exists whether or not the game
        // added combat or items; registering one twice is what
        // `add_message` is built for.
        app.insert_resource(self.rules)
            .insert_resource(NoiseAdded)
            .init_resource::<Sounds>()
            .init_resource::<Earshot>()
            .add_message::<MakeNoise>()
            .add_message::<NoiseHeard>()
            .add_message::<DamageEvent>()
            .add_message::<ItemEvent>()
            // What waking a sleeper reports, for a game with noise and no
            // statuses, where nobody sleeps and nothing is written.
            .add_message::<crate::status::StatusEvent>()
            .add_effect::<crate::effects::Noise>()
            .add_systems(Turn, age_heard.in_set(DecideSet::Notice))
            .add_systems(Turn, follow_heard.in_set(PerceiveSet::Annotate))
            .add_systems(Turn, (make_engine_noise, resolve_noise, crate::status::wake_on_noise).chain().in_set(TurnSet::Listen));
        // Who has rolled to wake this turn, and the stream they roll on:
        // derived whenever a seed is given, and asked for only where a
        // sleeper wakes on a chance, so a game that wakes them at once or
        // never draws nothing and needs no seed for it.
        app.init_resource::<crate::status::WakeRolls>().reset_on_new_run::<crate::status::WakeRolls>();
        crate::seed::derive_stream::<crate::status::WakeRng>(app);
        crate::plugin::needs_when::<crate::seed::Seed>(
            app,
            "NoisePlugin",
            "`Seed(RunSeed(n))`, which a sleeper waking to a sound on a chance draws from",
            wakes_on_a_chance,
        );
    }

    fn finish(&self, app: &mut App) {
        app.depends_on::<crate::plugin::CorePlugin>("NoisePlugin");
    }
}

/// Whether a sleeper wakes to sound on a chance, which draws from the run's
/// seed: at neither nought nor a hundred percent or more.
fn wakes_on_a_chance(world: &World) -> bool {
    world.get_resource::<NoiseRules>().is_some_and(|r| (1..100).contains(&r.wake_pct))
}

/// What the engine's own actions did this pass, as its noise reads them.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Sources<'w, 's> {
    stepped: MessageReader<'w, 's, Stepped>,
    blows: MessageReader<'w, 's, DamageEvent>,
    doors: MessageReader<'w, 's, DoorEvent>,
    items: MessageReader<'w, 's, ItemEvent>,
    footfalls: Query<'w, 's, &'static Footfall>,
    positions: Query<'w, 's, &'static Position>,
}

/// Writes the noise of the engine's own actions this pass: every step, a
/// blow where its attacker stands, a door, and a thrown thing where it
/// came to rest.
///
/// A blow is one sound per attacker however many strikes it carried, so a
/// flurry is not heard as four. Damage over time has no attacker and so
/// makes no sound, and a mend is not a hit at all. How loud each is comes from
/// [`NoiseRules`], and a stepper's own [`Footfall`] in place of the rule.
pub(crate) fn make_engine_noise(mut sources: Sources, rules: Res<NoiseRules>, mut noise: MessageWriter<MakeNoise>) {
    for step in sources.stepped.read() {
        let loudness = sources.footfalls.get(step.actor).map_or(rules.step, |f| f.0);
        noise.write(MakeNoise { at: step.to, loudness, sound: Sounds::STEP, maker: Some(step.actor) });
    }
    let mut attackers: Vec<Entity> = Vec::new();
    for blow in sources.blows.read() {
        if let Some(attacker) = blow.hit.attacker.filter(|a| !attackers.contains(a)) {
            attackers.push(attacker);
        }
    }
    for attacker in attackers {
        if let Ok(at) = sources.positions.get(attacker) {
            noise.write(MakeNoise { at: at.0, loudness: rules.strike, sound: Sounds::STRIKE, maker: Some(attacker) });
        }
    }
    for door in sources.doors.read() {
        let (DoorEvent::Opened { actor, at } | DoorEvent::Closed { actor, at }) = *door;
        noise.write(MakeNoise { at, loudness: rules.door, sound: Sounds::DOOR, maker: Some(actor) });
    }
    for item in sources.items.read() {
        if let ItemEvent::Thrown { actor, at, .. } = *item {
            noise.write(MakeNoise { at: at.0, loudness: rules.landing, sound: Sounds::LANDING, maker: Some(actor) });
        }
    }
}

/// A listener, as the flood reads it.
type Listener = (Entity, &'static Position, &'static Hearing, &'static mut Heard, Option<&'static OnMap>, Has<Player>);

/// Floods every noise made this pass and tells each listener it reaches
/// within its own reach, a sleeper's being its share of what it would hear
/// awake.
///
/// A listener that heard several keeps the one that arrived loudest, ties
/// to the lower cell, so the order they were written in cannot change where
/// it goes. Each noise floods as far as the farthest of those who could
/// hear it, and one with nobody within their reach of it in a straight line
/// is skipped before any flood, since no flood carries further.
pub(crate) fn resolve_noise(
    mut made: MessageReader<MakeNoise>,
    map: Res<WorldMap>,
    rules: Res<NoiseRules>,
    mut earshot: ResMut<Earshot>,
    sleepers: crate::status::Sleepers,
    mut listeners: Query<Listener, Without<Dead>>,
    mut heard: MessageWriter<NoiseHeard>,
) {
    let noises: Vec<MakeNoise> = made.read().filter(|n| n.loudness > 0).copied().collect();
    if noises.is_empty() {
        return;
    }
    let here = map.current();
    let mut near: Vec<_> = listeners.iter_mut().filter(|(.., on, _)| on.map(|m| m.0).unwrap_or(MapId::ZERO) == here).collect();
    // What each hears is written in the order of where they stand, not
    // in the order of their entities' numbers, which Bevy reuses as it
    // likes; the number settles only two on one cell.
    near.sort_by_key(|(e, pos, ..)| (pos.0.y, pos.0.x, *e));
    // How far each hears, as it is when the pass's noise arrives: a
    // sleeper woken earlier in the pass hears as the awake do.
    let pcts: Vec<u32> = near.iter().map(|(e, _, ear, ..)| rules.reach_pct(ear, sleepers.asleep(*e))).collect();
    let mut arrivals: Vec<Vec<(i32, Point)>> = vec![Vec::new(); near.len()];
    for noise in &noises {
        // Its own noise is the one thing a listener knows the maker of.
        let hears = |i: usize| noise.maker != Some(near[i].0);
        // A way costs at least a step a cell, so none carries further than
        // the farthest of those within their reach of it as the crow flies.
        let limit = (0..near.len())
            .filter(|&i| hears(i))
            .map(|i| (farthest(noise.loudness, pcts[i], near[i].2.threshold), near[i].1.0))
            .filter(|&(far, pos)| i64::from(geometry::chebyshev(pos, noise.at)) * i64::from(BASE_ACTION_COST) <= i64::from(far))
            .map(|(far, _)| far)
            .max();
        let Some(limit) = limit else { continue };
        flood(&mut earshot.0, &map, noise.at, limit, &rules);
        for (i, (listener, pos, ear, ..)) in near.iter().enumerate() {
            if !hears(i) {
                continue;
            }
            let Some(left) = arrives(&earshot.0, pos.0, noise.loudness, pcts[i], ear.threshold) else { continue };
            heard.write(NoiseHeard { listener: *listener, at: noise.at, sound: noise.sound, maker: noise.maker, left });
            arrivals[i].push((left, noise.at));
        }
    }
    for ((.., memory, _, player), arrived) in near.iter_mut().zip(arrivals) {
        // The player is told, and decides for themselves what to do about it.
        if let (Some(at), false) = (hearing::loudest(arrived), *player) {
            memory.0.alerted_to(at);
        }
    }
}

/// A listener holding the turn that is not the player, whose turn is the
/// game's.
type HoldingTheTurn = (With<MyTurn>, Without<Player>);

/// Ages what the listener holding the turn heard, and forgets it once its
/// memory runs out.
///
/// In [`DecideSet::Notice`](crate::plugin::DecideSet::Notice), beside
/// stealth's own aging, so a sound and a sighting grow stale at the same
/// point in a turn.
pub(crate) fn age_heard(mut listeners: Query<(&Hearing, &mut Heard), HoldingTheTurn>) {
    let Ok((ear, mut heard)) = listeners.single_mut() else { return };
    if heard.0.is_alert() {
        heard.0.lost(ear.memory);
    }
}

/// Offers what the mind holding the turn heard as a trail to follow, or
/// forgets it if the mind can see where it came from.
///
/// Seeing the cell is having looked: anyone there is already in its
/// snapshot, or hiding and up to the notice roll. This is what ends a
/// search that arrived.
pub(crate) fn follow_heard(mut thinking: ResMut<Thinking>, sight: Sight, mut listeners: Query<(&mut Heard, Option<&OnMap>)>) {
    let Some(thinker) = thinking.actor() else { return };
    let Ok((mut heard, on)) = listeners.get_mut(thinker) else { return };
    let Awareness::Alert { at, stale_turns } = heard.0 else { return };
    if sight.perceives(&thinking, at, on) {
        heard.0 = Awareness::Unaware;
    } else {
        thinking.offer_trail(at, stale_turns);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::app::EngineApp;
    use crate::components::{Actor, Blocks, RevealsMap, Viewshed};
    use crate::effects::{EffectKinds, Fired, TriggerKinds, Triggers};
    use crate::fov::FovPlugin;
    use crate::minds::{Mind, MindsPlugin, Perception};
    use crate::state::EngineState;
    use crate::testing::headless_app;
    use crate::turn::{Intent, Wait};
    use atglyph_rules::Brain;
    use atglyph_rules::ai::tactics::{Idle, SearchLastKnown};

    const RULES: NoiseRules = NoiseRules { step: 0, strike: 0, door: 0, landing: 0, door_muffle: Muffle::Steps(2), asleep_pct: 100, wake_pct: 100 };

    /// [`RULES`], with a closed door halving what passes it.
    const HALVING: NoiseRules = NoiseRules { door_muffle: Muffle::Halves, ..RULES };

    /// An open field with the player at `start` and whatever listeners a
    /// test spawns, each searching what it heard and otherwise standing.
    struct Field {
        app: App,
        player: Entity,
        start: Point,
    }

    impl Field {
        fn new(rules: NoiseRules) -> Field {
            Field::with(Some(rules), |_| {})
        }

        /// The field with hearing only if `rules` are given, and whatever
        /// else `setup` adds before it first runs.
        fn with(rules: Option<NoiseRules>, setup: impl FnOnce(&mut App)) -> Field {
            let mut app = headless_app();
            app.add_plugins((FovPlugin, MindsPlugin));
            if let Some(rules) = rules {
                app.add_plugins(NoisePlugin::new(rules));
            }
            setup(&mut app);
            let start = crate::testing::ground(&mut app);
            app.insert_resource(crate::seed::Seed(crate::testing::TEST_SEED));
            let player = app.world_mut().spawn((Actor, Player, Blocks, Position(start), Viewshed::new(16), RevealsMap)).id();
            app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
            app.update();
            app.update();
            Field { app, player, start }
        }

        /// A listener `dx, dy` from the start that sees `reach` tiles.
        fn listener(&mut self, dx: i32, dy: i32, threshold: i32, reach: i32) -> Entity {
            self.hearer(dx, dy, HearingStats { threshold, memory: 3, reach_pct: 100 }, reach)
        }

        /// A listener `dx, dy` from the start that hears by `ear` and sees
        /// `reach` tiles.
        fn hearer(&mut self, dx: i32, dy: i32, ear: HearingStats, reach: i32) -> Entity {
            let brain = Brain::new().then(SearchLastKnown).then(Idle { chance_pct: 0 });
            let at = self.start.offset(dx, dy);
            let e = self.app.world_mut().spawn((Actor, Blocks, Position(at), Hearing(ear), Perception(reach), Mind(Arc::new(brain)))).id();
            self.app.update();
            e
        }

        fn tile(&mut self, dx: i32, dy: i32, name: &str) {
            let id = atglyph_grid::TileRegistry::standard().expect(name);
            let at = self.start.offset(dx, dy);
            assert!(self.app.world_mut().resource_mut::<WorldMap>().set_tile(at, id));
        }

        fn noise(&mut self, dx: i32, dy: i32, loudness: i32) {
            let at = self.start.offset(dx, dy);
            self.app.world_mut().write_message(MakeNoise { at, loudness, sound: Sounds::STRIKE, maker: None });
        }

        /// The player waits a whole turn and everyone else takes theirs.
        fn wait(&mut self) {
            self.app.world_mut().write_message(Intent::new(self.player, Wait));
            self.app.update();
        }

        /// The player steps once toward `dir`, and everyone else takes
        /// their turn.
        fn step(&mut self, dir: atglyph_core::Direction) {
            self.app.world_mut().write_message(Intent::new(self.player, crate::turn::Step(dir)));
            self.app.update();
        }

        fn heard(&self, e: Entity) -> Awareness {
            self.app.world().get::<Heard>(e).unwrap().0
        }

        fn at(&self, e: Entity) -> Point {
            self.app.world().get::<Position>(e).unwrap().0
        }
    }

    #[test]
    fn a_sound_carries_through_a_closed_door_but_not_through_a_wall() {
        for (gap, expect) in [("door_closed", true), ("wall", false)] {
            let mut field = Field::new(RULES);
            // A wall three east of the noise, running further than any
            // sound here carries, with one gap in line with the listener.
            for dy in -12..=12 {
                field.tile(3, dy, if dy == 0 { gap } else { "wall" });
            }
            let listener = field.listener(6, 0, 0, 1);
            field.noise(0, 0, 8);
            field.wait();
            let heard = field.heard(listener).is_alert();
            assert_eq!(heard, expect, "through a {gap}: six steps and a muffle of two is eight, which a loudness of eight just reaches");
        }
    }

    #[test]
    fn a_listener_walks_to_a_sound_it_cannot_see_and_forgets_it_when_its_memory_runs_out() {
        let mut field = Field::new(RULES);
        let listener = field.listener(8, 0, 0, 2);
        field.noise(1, 0, 10);
        field.wait();
        assert_eq!(field.heard(listener).last_known(), Some(field.start.offset(1, 0)), "it heard where");
        let before = field.at(listener);
        field.wait();
        field.wait();
        assert!(field.at(listener).x < before.x, "and went toward it: {:?} from {before:?}", field.at(listener));
        for _ in 0..4 {
            field.wait();
        }
        assert!(!field.heard(listener).is_alert(), "and forgot it, having seen the place or run out of memory");
    }

    #[test]
    fn a_sound_the_listener_can_see_is_not_followed() {
        let mut field = Field::new(RULES);
        let listener = field.listener(5, 0, 0, 8);
        let post = field.at(listener);
        field.noise(2, 3, 10);
        field.wait();
        field.wait();
        assert!(!field.heard(listener).is_alert(), "it looked, and there was nothing to follow");
        assert_eq!(field.at(listener), post, "so it stayed where it stood");
    }

    #[test]
    fn of_two_sounds_in_one_pass_the_one_that_arrives_loudest_is_followed_whatever_the_order() {
        for louder_first in [true, false] {
            let mut field = Field::new(RULES);
            let listener = field.listener(0, 6, 0, 1);
            // Four steps from a loudness of nine leaves five; six steps
            // from a loudness of ten leaves four.
            let (near, far) = ((0, 2, 9), (6, 6, 10));
            let order = if louder_first { [near, far] } else { [far, near] };
            for (dx, dy, loud) in order {
                field.noise(dx, dy, loud);
            }
            field.wait();
            assert_eq!(field.heard(listener).last_known(), Some(field.start.offset(0, 2)), "louder written first: {louder_first}");
        }
    }

    #[test]
    fn a_threshold_keeps_a_sound_that_arrives_too_faint_from_being_heard() {
        let mut field = Field::new(RULES);
        let keen = field.listener(5, 0, 0, 1);
        let dull = field.listener(0, 5, 3, 1);
        field.noise(0, 0, 6);
        field.wait();
        assert!(field.heard(keen).is_alert(), "one step to spare");
        assert!(!field.heard(dull).is_alert(), "one arrives, three were needed");
    }

    #[test]
    fn a_listener_of_twice_the_reach_hears_a_sound_of_six_twelve_steps_off_and_not_thirteen() {
        let mut field = Field::new(RULES);
        let keen = HearingStats { threshold: 0, memory: 3, reach_pct: 200 };
        let (near, far) = (field.hearer(12, 0, keen, 1), field.hearer(0, 13, keen, 1));
        field.noise(0, 0, 6);
        field.wait();
        assert!(field.heard(near).is_alert(), "twelve steps off");
        assert!(!field.heard(far).is_alert(), "thirteen is one too many");
    }

    #[test]
    fn a_sleeper_hears_by_its_share_of_what_it_would_awake_and_only_while_asleep() {
        let rules = NoiseRules { asleep_pct: 50, ..RULES };
        let keen = HearingStats { threshold: 0, memory: 3, reach_pct: 200 };
        assert_eq!(rules.reach_pct(&keen, false), 200, "awake, its own reach");
        assert_eq!(rules.reach_pct(&keen, true), 100, "asleep, half of it");
        assert_eq!(RULES.reach_pct(&keen, true), 200, "and at a hundred percent asleep, as awake");
    }

    /// A wall running the whole height of the field two east of the
    /// start, with a closed door in line with it, so whatever is heard
    /// beyond is heard through the door.
    fn walled_off(field: &mut Field) {
        for dy in -23..=22 {
            field.tile(2, dy, if dy == 0 { "door_closed" } else { "wall" });
        }
    }

    #[test]
    fn behind_a_halving_door_two_steps_off_a_sound_of_twenty_is_heard_nine_steps_past_it_and_not_ten() {
        let mut field = Field::new(HALVING);
        walled_off(&mut field);
        let (near, far) = (field.listener(11, 0, 0, 1), field.listener(12, 0, 0, 1));
        field.noise(0, 0, 20);
        field.wait();
        assert!(field.heard(near).is_alert(), "eighteen left at the door, halved to nine, carry to 2 + 9");
        assert!(!field.heard(far).is_alert(), "and not a step further");
    }

    #[test]
    fn behind_a_halving_door_a_threshold_comes_off_what_is_left_after_it_halves() {
        // Eighteen left at the door is nine past it; a threshold of two
        // hears it while two of those nine are left, seven steps on.
        let mut field = Field::new(HALVING);
        walled_off(&mut field);
        let (near, far) = (field.listener(9, 0, 2, 1), field.listener(10, 0, 2, 1));
        field.noise(0, 0, 20);
        field.wait();
        assert!(field.heard(near).is_alert(), "two steps left at nine");
        assert!(!field.heard(far).is_alert(), "one at ten");
    }

    #[test]
    fn of_two_sounds_the_one_with_more_left_is_followed_though_the_other_came_through_a_halving_door() {
        for door_first in [true, false] {
            let mut field = Field::new(HALVING);
            field.app.init_resource::<Told>().add_systems(PostUpdate, tell);
            walled_off(&mut field);
            let listener = field.listener(4, 0, 0, 1);
            // Ten through the door four steps off leaves 400 of the way's
            // cost and 200 once halved; six on open ground three steps off
            // leaves 300.
            let (through, open) = ((0, 0, 10), (4, 3, 6));
            for (dx, dy, loud) in if door_first { [through, open] } else { [open, through] } {
                field.noise(dx, dy, loud);
            }
            field.wait();
            let told = &field.app.world().resource::<Told>().0;
            let left = |at: Point| told.iter().find(|h| h.listener == listener && h.at == at).map(|h| h.left);
            assert_eq!(left(field.start), Some(200), "through the door, halved: {told:?}");
            assert_eq!(left(field.start.offset(4, 3)), Some(300), "over open ground: {told:?}");
            assert_eq!(field.heard(listener).last_known(), Some(field.start.offset(4, 3)), "door first: {door_first}");
        }
    }

    #[test]
    fn earshot_is_every_cell_where_a_listener_would_be_told_of_the_sound() {
        for (rules, ear) in [
            (HALVING, HearingStats { threshold: 0, memory: 3, reach_pct: 200 }),
            // 250 left in the door, halved, and 150 a step past it.
            (HALVING, HearingStats { threshold: 1, memory: 3, reach_pct: 100 }),
            (RULES, HearingStats { threshold: 0, memory: 3, reach_pct: 100 }),
            (RULES, HearingStats { threshold: 1, memory: 3, reach_pct: 150 }),
        ] {
            let mut field = Field::new(rules);
            field.app.init_resource::<Told>().add_systems(PostUpdate, tell);
            walled_off(&mut field);
            for (dx, dy) in [(5, -3), (5, -2), (5, -1), (5, 0), (6, 3), (-2, -2), (-3, -2), (-4, -2)] {
                field.tile(dx, dy, "wall");
            }
            field.tile(-3, 2, "door_closed");
            // An ear on every cell within reach, walls and doors included,
            // that hears and does nothing else.
            let radius = 13;
            let mut ears = Vec::new();
            for dy in -radius..=radius {
                for dx in -radius..=radius {
                    let at = field.start.offset(dx, dy);
                    ears.push((field.app.world_mut().spawn((Position(at), Hearing(ear))).id(), at));
                }
            }
            let at = field.start.offset(1, 0);
            field.noise(1, 0, 6);
            field.wait();
            let told = &field.app.world().resource::<Told>().0;
            let mut heard: Vec<Point> = ears.iter().filter(|(e, _)| told.iter().any(|h| h.listener == *e)).map(|(_, p)| *p).collect();
            heard.sort();
            let mut shot = earshot(field.app.world().resource::<WorldMap>(), at, 6, &ear, false, &rules);
            shot.sort();
            assert!(shot.len() > 20, "{ear:?} under {rules:?} hears a fair way: {shot:?}");
            assert!(shot.iter().any(|p| p.x > field.start.x + 2), "and some of it through the door: {shot:?}");
            assert_eq!(heard, shot, "{ear:?} under {rules:?}");
        }
    }

    /// Every `NoiseHeard` written, by a reader that sees each once.
    #[derive(Resource, Default)]
    struct Told(Vec<NoiseHeard>);

    fn tell(mut heard: MessageReader<NoiseHeard>, mut told: ResMut<Told>) {
        told.0.extend(heard.read().copied());
    }

    #[test]
    fn the_player_is_told_what_it_heard_and_left_to_decide_what_to_do() {
        let mut field = Field::new(RULES);
        field.app.init_resource::<Told>().add_systems(PostUpdate, tell);
        let player = field.player;
        field.app.world_mut().entity_mut(player).insert(Hearing(HearingStats { threshold: 0, memory: 3, reach_pct: 100 }));
        let shout = field.app.world_mut().resource_mut::<Sounds>().declare("shout");
        let at = field.start.offset(4, 0);
        field.app.world_mut().write_message(MakeNoise { at, loudness: 6, sound: shout, maker: None });
        field.wait();
        let told = &field.app.world().resource::<Told>().0;
        assert_eq!(told.len(), 1, "one shout, one telling: {told:?}");
        assert_eq!((told[0].listener, told[0].at, told[0].sound, told[0].maker), (player, at, shout, None));
        assert!(told[0].left > 0, "and it arrived with something still on it: {}", told[0].left);

        // And it arrives quieter the further it has come, which is what a
        // meter of the noise around a listener reads. Further still and it
        // does not arrive at all, which is the threshold's business.
        let close = told[0].left;
        let far = field.start.offset(5, 0);
        field.app.world_mut().resource_mut::<Told>().0.clear();
        field.app.world_mut().write_message(MakeNoise { at: far, loudness: 6, sound: shout, maker: None });
        field.wait();
        let then = &field.app.world().resource::<Told>().0;
        assert_eq!(then.len(), 1, "still within earshot: {then:?}");
        assert!(then[0].left < close, "further off, quieter: {close} then {}", then[0].left);
        assert!(!field.heard(player).is_alert(), "the player's own turn is the game's");
    }

    const LOUD_STEPS: NoiseRules = NoiseRules { step: 4, strike: 6, door: 5, landing: 0, door_muffle: Muffle::Steps(2), asleep_pct: 100, wake_pct: 100 };

    #[test]
    fn a_step_is_heard_where_it_lands_and_a_footfall_of_its_own_replaces_the_rule() {
        let mut field = Field::new(LOUD_STEPS);
        let listener = field.listener(5, 0, 0, 1);
        field.step(atglyph_core::Direction::East);
        assert_eq!(field.heard(listener).last_known(), Some(field.start.offset(1, 0)), "four steps off, a step of four is heard");

        let mut field = Field::new(LOUD_STEPS);
        let player = field.player;
        field.app.world_mut().entity_mut(player).insert(Footfall(3));
        let listener = field.listener(5, 0, 0, 1);
        field.step(atglyph_core::Direction::East);
        assert!(!field.heard(listener).is_alert(), "a lighter foot falls short of it");
    }

    #[test]
    fn a_flurry_is_one_sound_where_the_attacker_stands() {
        let mut field = Field::new(LOUD_STEPS);
        field.app.init_resource::<Told>().add_systems(PostUpdate, tell);
        let (player, start) = (field.player, field.start);
        let listener = field.listener(3, 0, 0, 1);
        let kind = atglyph_rules::damage::DamageKindId::from_raw(0);
        for hit in [atglyph_rules::Hit::by(player, kind, 3), atglyph_rules::Hit::by(player, kind, 0)] {
            field.app.world_mut().write_message(DamageEvent::new(listener, hit));
        }
        field.wait();
        let told = &field.app.world().resource::<Told>().0;
        assert_eq!(told.len(), 1, "{told:?}");
        assert_eq!((told[0].listener, told[0].at, told[0].sound, told[0].maker), (listener, start, Sounds::STRIKE, Some(player)));
    }

    #[test]
    fn a_door_opened_is_heard_at_the_door() {
        let mut field = Field::new(LOUD_STEPS);
        field.app.init_resource::<Told>().add_systems(PostUpdate, tell);
        field.tile(1, 0, "door_closed");
        let listener = field.listener(4, 3, 0, 1);
        let player = field.player;
        field.app.world_mut().write_message(Intent::new(player, crate::doors::Open(atglyph_core::Direction::East)));
        field.app.update();
        let door = field.start.offset(1, 0);
        let told = &field.app.world().resource::<Told>().0;
        assert_eq!(told.len(), 1, "{told:?}");
        assert_eq!((told[0].listener, told[0].at, told[0].sound, told[0].maker), (listener, door, Sounds::DOOR, Some(player)));
    }

    #[test]
    fn without_the_plugin_a_listener_hears_nothing_however_close() {
        let mut field = Field::with(None, |_| {});
        let listener = field.listener(2, 0, 0, 1);
        field.step(atglyph_core::Direction::East);
        field.wait();
        assert!(!field.heard(listener).is_alert(), "no NoisePlugin, no noise");
    }

    /// Every `MakeNoise` written, by a reader that sees each once.
    #[derive(Resource, Default)]
    struct Made(Vec<MakeNoise>);

    fn keep_made(mut made: MessageReader<MakeNoise>, mut kept: ResMut<Made>) {
        kept.0.extend(made.read().copied());
    }

    /// `text`'s triggers, built against the effects `app` registered and
    /// the sounds it declared, as a game's loader builds them.
    fn triggers(app: &App, text: &str) -> Result<Triggers, Vec<String>> {
        let specs: Vec<atglyph_rules::TriggerSpec> = Names::new().load_list(text).expect("the triggers parse");
        let world = app.world();
        let names = match world.get_resource::<Sounds>() {
            Some(sounds) => Names::new().sounds(sounds),
            None => Names::new(),
        };
        Triggers::build(&specs, &[], world.resource::<TriggerKinds>(), world.resource::<EffectKinds>(), &names)
    }

    /// A thing that makes a noise when it comes down, in a sound the game
    /// declared.
    const THUD: &str = r#"[(on: "land", effects: [(kind: "Noise", args: (sound: "thud", loudness: 6))])]"#;

    /// Effects beside hearing, and the one sound the tests below name.
    fn with_effects(app: &mut App) {
        app.add_plugins(crate::effects::EffectsPlugin).add_sound("thud");
    }

    #[test]
    fn a_trigger_making_a_noise_makes_one_where_it_lands_by_its_user_heard_in_range_and_not_out_of_it_nor_by_its_user() {
        let mut field = Field::with(Some(RULES), with_effects);
        field.app.init_resource::<Made>().add_systems(PostUpdate, keep_made);
        field.app.init_resource::<Told>().add_systems(PostUpdate, tell);
        // The thrower can hear, and stands a step from where it lands, so
        // only being its maker keeps it from hearing its own noise.
        field.app.world_mut().entity_mut(field.player).insert(Hearing(HearingStats { threshold: 0, memory: 3, reach_pct: 100 }));
        let near = field.listener(4, 0, 0, 1);
        let far = field.listener(0, 9, 0, 1);
        let thud = field.app.world().resource::<Sounds>().get("thud").expect("declared");
        let built = triggers(&field.app, THUD).expect("a declared sound builds");
        let carrier = field.app.world_mut().spawn(built).id();
        let (player, at) = (field.player, field.start.offset(1, 0));
        field.app.world_mut().write_message(Fired { on: carrier, moment: TriggerKinds::LAND, by: Some(player), at });
        field.wait();

        let made: Vec<MakeNoise> = field.app.world().resource::<Made>().0.iter().filter(|n| n.sound == thud).copied().collect();
        assert_eq!(made, vec![MakeNoise { at, loudness: 6, sound: thud, maker: Some(player) }], "one noise, where it landed, by whoever threw it");
        let told = &field.app.world().resource::<Told>().0;
        assert!(
            told.iter().any(|h| (h.listener, h.at, h.sound, h.maker) == (near, at, thud, Some(player))),
            "three steps off, a loudness of six is heard: {told:?}"
        );
        assert!(told.iter().all(|h| h.listener != far), "nine off, it is not: {told:?}");
        assert!(told.iter().all(|h| (h.listener, h.sound) != (player, thud)), "its thrower, a step off, does not hear its own: {told:?}");
        assert_eq!(field.heard(near).last_known(), Some(at), "and the one that heard it knows where");
        assert!(!field.heard(far).is_alert());
    }

    #[test]
    fn a_noise_naming_a_sound_nobody_declared_fails_the_build_naming_it() {
        let mut app = App::new();
        app.add_plugins(NoisePlugin::new(RULES)).init_resource::<TriggerKinds>();
        let errs = triggers(&app, THUD).expect_err("no game declared a thud");
        assert_eq!(errs, vec!["unknown sound \"thud\"".to_string()]);
        let engines = r#"[(on: "land", effects: [(kind: "Noise", args: (sound: "landing", loudness: 3))])]"#;
        assert!(triggers(&app, engines).is_ok(), "the engine's own sounds are there to name");
    }

    /// Names built without the sounds are the loader's mistake, not the
    /// file's, and the failure says where the loader puts them in.
    #[test]
    fn a_noise_built_against_names_without_the_sounds_says_how_to_give_them() {
        let mut app = App::new();
        app.add_plugins(NoisePlugin::new(RULES)).init_resource::<TriggerKinds>();
        let specs: Vec<atglyph_rules::TriggerSpec> = Names::new().load_list(THUD).expect("the triggers parse");
        let world = app.world();
        let errs = Triggers::build(&specs, &[], world.resource::<TriggerKinds>(), world.resource::<EffectKinds>(), &Names::new()).expect_err("no sounds");
        assert!(errs.iter().any(|e| e.contains("\"thud\"") && e.contains("SoundNames::sounds")), "{errs:?}");
    }

    #[test]
    fn a_noise_with_an_argument_it_does_not_take_is_refused_naming_it() {
        let mut app = App::new();
        app.add_plugins(NoisePlugin::new(RULES)).init_resource::<TriggerKinds>();
        let typo = r#"[(on: "land", effects: [(kind: "Noise", args: (sound: "step", loudness: 3, volume: 3))])]"#;
        let errs = triggers(&app, typo).expect_err("an argument nobody reads is a typo");
        assert!(errs.iter().any(|e| e.contains("volume")), "{errs:?}");
    }

    /// A noise of nought or less carries to nobody, so writing one is a
    /// mistake the load names rather than a grenade that lands in silence.
    #[test]
    fn a_noise_too_quiet_to_carry_a_step_is_refused_naming_its_loudness() {
        let mut app = App::new();
        app.add_plugins(NoisePlugin::new(RULES)).init_resource::<TriggerKinds>();
        for loudness in [0, -2] {
            let silent = format!(r#"[(on: "land", effects: [(kind: "Noise", args: (sound: "step", loudness: {loudness}))])]"#);
            let errs = triggers(&app, &silent).expect_err("a noise nobody can hear refuses");
            assert!(errs.iter().any(|e| e.contains("loudness") && e.contains(&loudness.to_string())), "{errs:?}");
        }
        let quietest = r#"[(on: "land", effects: [(kind: "Noise", args: (sound: "step", loudness: 1))])]"#;
        assert!(triggers(&app, quietest).is_ok(), "a loudness of one carries a step, and builds");
    }

    #[test]
    fn a_game_without_noise_that_names_a_noise_fails_the_build_because_nothing_registered_it() {
        let mut app = App::new();
        app.add_sound("thud").init_resource::<TriggerKinds>().add_engine_effects();
        let errs = triggers(&app, THUD).expect_err("no NoisePlugin, no Noise");
        assert!(errs.iter().any(|e| e.contains("no effect is registered as \"Noise\"")), "{errs:?}");
    }

    #[test]
    fn a_game_declares_sounds_after_the_engines_and_finds_them_by_name() {
        let mut app = App::new();
        app.add_sound("shout");
        let sounds = app.world().resource::<Sounds>();
        let shout = sounds.get("shout").expect("declared");
        assert_eq!(shout, SoundId::from_raw(Sounds::BUILT_IN.len() as u32));
        assert_eq!(sounds.name(Sounds::DOOR), "door");
        assert_eq!(sounds.name(shout), "shout");
    }
}
