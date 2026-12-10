//! Cues: what a turn did that is worth seeing, told to whoever draws, and
//! the wait on the turns while it is shown.
//!
//! The turn loop is instant: a bolt is cast, flies, lands and kills in
//! one frame, and a player sees a crab die of nothing. A resolver that did
//! something visible writes a [`Cued`]: a [`Cue::Flight`] from one
//! [`Anchor`] to another, a [`Cue::Beam`] held between two, or a
//! [`Cue::Burst`] on some. An anchor is a cell
//! or an entity standing on one, and one that follows an entity goes where
//! the entity goes: a pulse on someone who steps aside steps aside with
//! them, and a bolt at a player who walks on lands on the player, not on
//! the floor they left.
//!
//! Nothing is drawn here. A plugin that plays cues, `ParticlesPlugin` in
//! `atglyph-render`, says so with [`CueWait::watch`], and from then on the
//! loop stops after any pass that cued something and runs no pass until
//! the plugin lets go. That is what makes a fight legible: the crab's spit
//! is seen to fly before the eel moves, and two monsters casting are two
//! flights, one after the other. A cue at the player is waited on like
//! any other, so the spit is seen to arrive before it hurts; what keeps the
//! player from waiting on it is the plugin, which lets a key pressed
//! while the turns wait skip through to the player's turn. Without a
//! watcher the cues are written and forgotten, and the loop runs as if
//! there were none, which is what a headless game gets.
//!
//! A flight lands when it has been seen. A resolver that cued one, with
//! something watching, puts what the flight does aside and tells the
//! [`CueWait`] it has `launched`; no turn is dealt while anything
//! is in the air, and the first pass after the wait lets go lands it,
//! which is when the fire starts and the blow falls, and cues the burst
//! that is then waited on in turn. Without a watcher nothing is put
//! aside and a use lands the moment it is cast, as it always did.
//!
//! A use in a named look, one from the game's `looks.ron` that its
//! ability or trigger names, is cued as a [`Cue::Look`] instead, in the
//! same two places: its flight phase where a flight would be, which the
//! landing waits on as it waits on a flight, until its path arrives or,
//! with no path, until its parts end, and its impact phase where
//! the burst would be, as it lands and before what it does. Which part of
//! the look plays in which is
//! [`LookDef::phase_of`](atglyph_rules::LookDef::phase_of), decided below
//! Bevy so the cue and the drawer agree. A game's own effect may cue a look
//! whole, with cells of its own, and it holds the turns as any cue does.
//!
//! A [`Flare`] is a cue of another kind: a flash of light round a cell for
//! a moment, which nothing waits on. It holds no turn, since it shows that
//! something happened rather than how, and it never enters
//! [`Lighting`](crate::lighting::Lighting), so no rule sees by it.

use atglyph_core::Point;
use atglyph_grid::Rgb;
use atglyph_rules::ability::{AbilityId, ParticleLook};
use atglyph_rules::{LookId, LookPhase};
use bevy::prelude::*;

/// Where a cue plays: a cell, or an entity's cell as it stands each frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Anchor {
    /// The cell, and where the cue plays if the entity it follows is gone.
    pub at: Point,
    /// The entity it goes with, if one.
    pub follow: Option<Entity>,
}

impl Anchor {
    /// A cell.
    pub fn cell(at: Point) -> Self {
        Self { at, follow: None }
    }

    /// `who`, standing on `at` when the cue was written.
    pub fn on(who: Entity, at: Point) -> Self {
        Self { at, follow: Some(who) }
    }
}

/// What a cue is drawn as: something the drawer looks up, or a look given
/// outright.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LookOf {
    /// The ability's own look, or the drawer's plain one if it has none.
    Ability(AbilityId),
    /// The item's glyph.
    Item(Entity),
    /// This.
    Given(ParticleLook),
    /// A look from the game's `looks.ron`, for a drawer that plays one
    /// where a flight, a burst or a beam is drawn.
    Named(LookId),
    /// Whatever the drawer uses when nothing says.
    Plain,
}

/// One thing worth seeing.
#[derive(Debug, Clone, PartialEq)]
pub enum Cue {
    /// Something flies from one anchor to another.
    Flight {
        /// Where it leaves from.
        from: Anchor,
        /// Where it lands.
        to: Anchor,
        /// What flies.
        look: LookOf,
    },
    /// Something happens on every anchor: at once, or spreading out from
    /// one of them.
    Burst {
        /// Where.
        on: Vec<Anchor>,
        /// What shows.
        look: LookOf,
        /// Where it spreads out from, so a grenade is seen to go off where
        /// it landed and reach each cell a moment after the one nearer it.
        /// `None` lights every anchor at once: a blow on whoever took it.
        from: Option<Anchor>,
    },
    /// A line held between two anchors for a moment, a pulse running along
    /// it from the first to the second if one is given: a drain, seen to
    /// flow from whom it takes to whom it gives. It holds the turns as any
    /// cue does, and lands nothing: what it shows has already happened.
    Beam {
        /// The end the pulse leaves from.
        from: Anchor,
        /// The end the pulse runs to.
        to: Anchor,
        /// What the line is drawn with.
        look: LookOf,
        /// What runs along it, if anything.
        pulse: Option<LookOf>,
    },
    /// An actor moved across cells it did not step, a shove or a pull: seen
    /// to travel them, the cells it was moved from first and the one it
    /// landed on last, rather than to vanish from one and appear on the
    /// other. It holds the turns as any cue does, and lands nothing: the
    /// actor is already where it landed, and the drawer shows it along the
    /// way until it has arrived.
    ///
    /// Played in the moved one's own animation, so two shoves on it in one
    /// pass are seen in turn. An actor that dies in the pass it is shoved
    /// leaves its remains at once where it landed, and one moved again in
    /// that pass by its own step is seen to arrive there when the slide
    /// ends.
    Slide {
        /// Who was moved.
        who: Entity,
        /// The cells it passed, every one, from where it stood to where it
        /// landed.
        path: Vec<Point>,
    },
    /// A named look, or one phase of it, played over what a use did: its
    /// flight phase as it is made, its impact phase as it lands, or the
    /// whole of it, as a game's own effect plays one.
    ///
    /// Which parts are in which phase is
    /// [`LookDef::phase_of`](atglyph_rules::LookDef::phase_of), so the
    /// resolver that cues a phase and the drawer that plays it agree.
    Look {
        /// The look.
        look: LookId,
        /// Which of its parts play.
        phase: LookPhase,
        /// Who used it, followed.
        user: Anchor,
        /// Where the user stood.
        origin: Point,
        /// The cells it flew through, in order, the last where it stopped;
        /// out and home for one turned back on its user.
        path: Vec<Point>,
        /// Where it stopped, if it was a shape that stops.
        stop: Option<Point>,
        /// Whoever it struck, followed.
        struck: Vec<Anchor>,
        /// The cells it covered, or a game's own cells for its own effect.
        cells: Vec<Point>,
    },
}

/// A cue, and whose act it was. Cues from one actor in one pass play one
/// after another, in the order written: a flight, then the burst where it
/// landed, then whatever an effect added, such as what a drain gives back.
#[derive(Message, Debug, Clone, PartialEq)]
pub struct Cued {
    /// Who did it.
    pub actor: Entity,
    /// What is worth seeing.
    pub cue: Cue,
}

/// A flash of light round a cell for a moment, written by a game's rule
/// for whoever draws the map: `color` added to every cell drawn within
/// `radius` of `at`, most at `at` and less each cell out, fading to
/// nothing over `millis` of real time. As Brogue flares a secret door
/// white the moment it is found: radius 3, over-bright white, gone in
/// about 150 ms.
///
/// Presentation alone. It never enters
/// [`Lighting`](crate::lighting::Lighting), so nothing is seen, spotted or
/// hidden by it, and it is timed by the clock rather than the turns, so it
/// plays whether or not a turn passes and holds none. A message rather
/// than a call into the renderer, so a rule in `TurnSet::React` writes it
/// knowing nothing of drawing; `CorePlugin` registers it, so a game with
/// nothing drawing, a headless one, writes it and it is forgotten.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Flare {
    /// The cell it is brightest on.
    pub at: Point,
    /// What it adds to a cell at full strength.
    pub color: Rgb,
    /// How many cells out from `at` it reaches, by straight-line distance.
    pub radius: u32,
    /// How long it takes to fade to nothing, in milliseconds of real time.
    pub millis: u32,
}

/// Whether the turn loop is waiting for something to be seen.
///
/// Waits only while something watches: a plugin that plays cues calls
/// [`watch`](Self::watch) once, and the loop is then stopped by
/// `wait_for_cues` after a pass that cued something and freed by the
/// plugin when the last of it has played. A game with no such plugin never
/// waits.
#[derive(Resource, Debug, Default, Clone, Copy)]
pub struct CueWait {
    watched: bool,
    waiting: bool,
    /// Flights cued and not yet landed.
    in_flight: u32,
    /// Whether something below the skipper asked for a skip this frame.
    skip_asked: bool,
}

impl CueWait {
    /// Lets go of everything for a new run, keeping whether anything
    /// watches: what was in the air belonged to the run that ended.
    pub(crate) fn reset(&mut self) {
        self.waiting = false;
        self.in_flight = 0;
        self.skip_asked = false;
    }

    /// Something will play the cues and let go when they are done.
    pub fn watch(&mut self) {
        self.watched = true;
    }

    /// Whether anything watches.
    pub(crate) fn is_watched(&self) -> bool {
        self.watched
    }

    /// Stops the loop, if anything watches to start it again.
    pub fn wait(&mut self) {
        self.waiting = self.watched;
    }

    /// Lets the loop run on.
    pub fn release(&mut self) {
        self.waiting = false;
    }

    /// Whether the loop is stopped.
    pub fn is_waiting(&self) -> bool {
        self.waiting
    }

    /// Something has been cued to fly whose landing waits on being seen.
    pub(crate) fn launch(&mut self) {
        self.in_flight += 1;
    }

    /// One of them has landed.
    pub(crate) fn land(&mut self) {
        self.in_flight = self.in_flight.saturating_sub(1);
    }

    /// Whether anything is in the air, during which no turn is dealt.
    pub fn in_flight(&self) -> bool {
        self.in_flight > 0
    }

    /// Asks that whatever the turns are waiting on be skipped, as a key press
    /// does.
    ///
    /// For input a plugin below the one that skips cannot see. A key
    /// pressed is read by the skipper itself; a key *held*, which repeats
    /// through `atglyph-ui`'s own pacing rather than through `just_pressed`,
    /// is not, and a player walking with a direction key down would
    /// otherwise wait out every cue in sight. `atglyph-ui` asks here on each
    /// repeat, and the crate that plays the cues answers, without either
    /// having to depend on the other.
    pub fn ask_skip(&mut self) {
        self.skip_asked = true;
    }

    /// Whether a skip was asked for since this was last read, clearing it.
    ///
    /// Taken rather than read, so one repeat skips one wait: a flag left
    /// standing would skip everything until the key came up.
    pub fn take_skip_asked(&mut self) -> bool {
        std::mem::take(&mut self.skip_asked)
    }
}

/// What a resolver put in the air: what its flight will do when it has
/// been seen.
///
/// A marker, as [`Action`](crate::turn::Action) is. What a landing knows
/// and what landing it does are the subsystem's, and stay in the
/// subsystem's own system with its own parameters: a shot needs the
/// damage pipeline, a throw needs `Commands` and the missile's stack, a
/// cast needs the effect world. What every one of them shares is the
/// bookkeeping in [`Airborne`], which is where the three copies of it
/// used to be.
pub trait Lands: Send + Sync + 'static {}

/// What one subsystem has in the air.
///
/// Registered by the subsystem that puts it in the air, which also has it put
/// back when a run ends. Empty in a game with nothing watching the cues,
/// since a resolver with no watcher lands what it did at once and puts
/// nothing here.
#[derive(Resource, Debug)]
pub struct Airborne<L: Lands>(Vec<L>);

impl<L: Lands> Default for Airborne<L> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<L: Lands> Airborne<L> {
    /// Puts `landing` in the air when something watches the cues and will
    /// let go once the flight has played, and returns `None`.
    ///
    /// Hands the landing back when nothing watches, for the caller to
    /// land now, which is what a headless game and every test without a
    /// particle plugin get. The one place the rule lives: a resolver that
    /// wrote the two halves itself had to remember the `launch` as well
    /// as the push.
    #[must_use = "a landing handed back has not flown, and the caller lands it now"]
    pub(crate) fn launched(&mut self, cue_wait: &mut CueWait, landing: L) -> Option<L> {
        if !cue_wait.is_watched() {
            return Some(landing);
        }
        cue_wait.launch();
        self.0.push(landing);
        None
    }

    /// Everything whose flight has now been seen, taken out of the air.
    ///
    /// Frees the wait for each and marks the pass as having done
    /// something, so the loop goes on to deal the next turn rather than
    /// reading a landing pass as an idle one.
    pub(crate) fn landing(&mut self, cue_wait: &mut CueWait, turns: &mut crate::turn::Turns) -> Vec<L> {
        let landing = std::mem::take(&mut self.0);
        for _ in &landing {
            cue_wait.land();
            turns.made_progress();
        }
        landing
    }

    /// Whether anything of this kind is in the air.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// What is in the air, for the subsystem that put it there to add to
    /// before it lands.
    pub(crate) fn in_air_mut(&mut self) -> impl Iterator<Item = &mut L> {
        self.0.iter_mut()
    }
}

/// Registers a kind of landing, and what a run's end does with it.
pub(crate) trait AddAirborne {
    /// Adds [`Airborne<L>`](Airborne) and has it emptied when a run ends,
    /// since what was in the air belonged to the run that ended.
    fn add_airborne<L: Lands>(&mut self) -> &mut Self;
}

impl AddAirborne for App {
    fn add_airborne<L: Lands>(&mut self) -> &mut Self {
        use crate::app::EngineApp;
        self.init_resource::<Airborne<L>>().reset_on_new_run::<Airborne<L>>()
    }
}

/// Stops the turns after a pass that cued something, so the next actor
/// waits until it has been seen. Runs in the pass's cleanup, and does
/// nothing unless something watches.
pub(crate) fn wait_for_cues(mut cues: MessageReader<Cued>, mut cue_wait: ResMut<CueWait>) {
    if cues.read().next().is_some() && cue_wait.is_watched() {
        cue_wait.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::{Actor, Blocks, MyTurn, Player, Position};
    use crate::turn::{Intent, Resolution, Wait};

    #[test]
    fn a_hold_only_takes_while_something_watches() {
        let mut cue_wait = CueWait::default();
        cue_wait.wait();
        assert!(!cue_wait.is_waiting(), "nobody would let go");
        cue_wait.watch();
        cue_wait.wait();
        assert!(cue_wait.is_waiting());
        cue_wait.release();
        assert!(!cue_wait.is_waiting());
    }

    type Holding<'w, 's> = Query<'w, 's, (Entity, &'static Position), (With<MyTurn>, Without<Player>)>;
    type Players<'w, 's> = Query<'w, 's, (Entity, &'static Position), With<Player>>;

    /// Every non-player cues its own turn: a burst on itself, or on the
    /// player when it stands beside them.
    fn cue_own_turn(mut resolution: Resolution, mut cues: MessageWriter<Cued>, holding: Holding, players: Players) {
        for (actor, at) in &holding {
            if !resolution.claim(actor) {
                continue;
            }
            let beside = players.iter().find(|(_, p)| atglyph_core::geometry::chebyshev(p.0, at.0) == 1).map(|(p, at)| Anchor::on(p, at.0));
            cues.write(Cued { actor, cue: Cue::Burst { on: vec![beside.unwrap_or(Anchor::on(actor, at.0))], look: LookOf::Plain, from: None } });
            resolution.done(actor, 100);
        }
    }

    fn cued_by(app: &mut App) -> Vec<Entity> {
        app.world_mut().resource_mut::<Messages<Cued>>().drain().map(|c| c.actor).collect()
    }

    /// With something watching, one cue stops the loop until it is let
    /// go, and the next actor's cue then stops it again: two monsters
    /// casting are seen one after the other, and one at the player is
    /// seen to arrive like any other.
    #[test]
    fn the_turns_wait_on_each_cue_in_turn_the_ones_at_the_player_included() {
        let mut app = crate::testing::headless_app();
        app.add_plugins(crate::fov::FovPlugin);
        let start = crate::testing::ground(&mut app);
        app.add_systems(crate::plugin::Turn, cue_own_turn.in_set(crate::plugin::ResolveSet::Act));
        let me = app.world_mut().spawn((Actor, Player, Blocks, Position(start), crate::components::Viewshed::new(8), crate::components::RevealsMap)).id();
        let near = app.world_mut().spawn((Actor, Blocks, Position(start.offset(1, 0)))).id();
        let far = app.world_mut().spawn((Actor, Blocks, Position(start.offset(3, 0)))).id();
        let farther = app.world_mut().spawn((Actor, Blocks, Position(start.offset(5, 0)))).id();
        app.world_mut().resource_mut::<NextState<crate::state::EngineState>>().set(crate::state::EngineState::Playing);
        app.world_mut().resource_mut::<CueWait>().watch();
        app.update();
        app.update();
        assert!(app.world().get::<MyTurn>(me).is_some(), "the player goes first");

        app.world_mut().write_message(Intent::new(me, Wait));
        app.update();
        assert_eq!(cued_by(&mut app), vec![near], "the one beside the player cued the player, and that held the loop");
        assert!(app.world().resource::<CueWait>().is_waiting());
        app.update();
        assert!(cued_by(&mut app).is_empty(), "nothing acts while it is held");
        app.world_mut().resource_mut::<CueWait>().release();
        app.update();
        assert_eq!(cued_by(&mut app), vec![far], "let go, the next one acts, and is waited on in turn");
        assert!(app.world().resource::<CueWait>().is_waiting());
        app.world_mut().resource_mut::<CueWait>().release();
        app.update();
        assert_eq!(cued_by(&mut app), vec![farther]);
        app.world_mut().resource_mut::<CueWait>().release();
        app.update();
        assert!(app.world().get::<MyTurn>(me).is_some(), "and the turn comes back round");
    }

    /// A rule may write a flare in a game with nothing drawing, a headless
    /// one, and nothing fails: it is written and forgotten as any message
    /// nobody reads is, once the frames have moved on.
    #[test]
    fn a_flare_written_with_nothing_drawing_fails_nothing_and_is_forgotten() {
        let mut app = crate::testing::headless_app();
        // A clock that moves, so the frames' messages are let go of.
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(std::time::Duration::from_millis(100)));
        app.update();
        app.world_mut().write_message(Flare { at: Point::new(3, 4), color: Rgb::new(255, 255, 255), radius: 3, millis: 150 });
        for _ in 0..4 {
            app.update();
        }
        assert!(app.world().resource::<Messages<Flare>>().is_empty(), "and nobody reading it, it is forgotten");
    }
}
