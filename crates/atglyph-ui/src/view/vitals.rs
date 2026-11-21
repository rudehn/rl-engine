//! The player's own numbers: bars, badges and where it is standing.
//!
//! This is the view that stops a game writing its status line by hand.
//! Health, armor, the turn, the position and the badge for every status
//! are all engine state; a game that wants to add a purse or a hunger
//! clock pushes a [`Bar`] or a facet rather than rebuilding the string.

use atglyph_bevy::prelude::*;
use atglyph_core::Point;
use bevy::prelude::*;

use crate::facet::Facet;
use crate::tone::Tones;
use crate::view::Bar;

/// What the player is, as a panel reads it.
#[derive(Resource, Debug, Default)]
pub struct VitalsView {
    /// The player entity, while there is one.
    pub entity: Option<Entity>,
    /// What the game called the player, empty if it gave it no [`Name`].
    pub label: String,
    /// Health first; a game's annotate system pushes whatever else it
    /// tracks after it.
    pub bars: Vec<Bar>,
    /// Armor, its own and its gear's together, if the player has any at
    /// all: `None` for one with no [`Armor`] and nothing worn that adds
    /// any, so a game without the idea draws no number for it.
    ///
    /// The collector counts the true total, what a blow meets, an unknown
    /// worn thing's armor included, less the armor the player's
    /// [`Seems`](crate::view::Seems) says is there and does not seem to
    /// be, since only a game knows what a thing not yet known seems to be:
    /// a game may count one at its kind's plain numbers, so that the figure
    /// does not tell its level. The mark below stays either way.
    ///
    /// Armor with dice in it is rolled for every hit, so the figure is the
    /// [`average`](atglyph_rules::arms::ArmorRoll::average) of the roll,
    /// and `armor_rolled` says so; flat armor is the number it always is.
    pub armor: Option<i32>,
    /// Whether the armor the player wears has dice in it, so `armor` is an
    /// average and a presenter marks it as one.
    pub armor_rolled: bool,
    /// Whether `armor` is what the game's [`Seems`](crate::view::Seems)
    /// says it seems rather than the true total, for a game that says why
    /// in its own words.
    pub seeming: bool,
    /// Whether anything the player wears is not yet known, [`Unknown`]: the
    /// figure above is not settled, whether it counts the thing's true
    /// armor, as the collector does, or what the game says it seems to
    /// give, and a presenter marks it so.
    ///
    /// Any unknown worn thing counts, not only one with armor, because a
    /// mark set by what the thing truly gives would tell what the thing
    /// is: a ring that lends armor would be marked and one that lends light
    /// would not, the moment either went on, and armor cursed down to none
    /// would read as no armor at all. So the collector marks what it cannot
    /// rule out, and a game that knows which unknown things cannot move the
    /// figure, by what the player already knows of them, clears the mark in
    /// [`ViewSet::Annotate`](crate::ViewSet), as for a ring whose kind
    /// moves no armor at any level.
    pub armor_uncertain: bool,
    /// One per active status that has a badge glyph, in the order they
    /// were applied.
    pub badges: Vec<Facet>,
    /// What the game added.
    pub facets: Vec<Facet>,
    /// Whole turns elapsed.
    pub turn: u32,
    /// Where the player is standing.
    pub position: Point,
    /// Whether anything at odds with the player is watching it, by the rule
    /// the minds act on: an observer that keeps track knows about it, and one
    /// that sees on sight can see it. `None` for a player that cannot hide,
    /// or in a game without stealth.
    pub seen: Option<bool>,
    /// The band of light the player stands in, which is what a watcher's
    /// light bonus and a shot at the player read. `None` in a game without
    /// lighting, where every tile is lit and the word would say nothing.
    pub exposure: Option<LightBand>,
    /// How loud it is where the player stands: the loudest noise that
    /// reached them this turn, in hundredths of a step of loudness still
    /// on it when it arrived, falling away over the turns after by
    /// `NoiseFade`, and zero once it has faded to nothing. `None` in a game without noise,
    /// or for a player with no `Hearing`, since a deaf player is told
    /// nothing rather than told silence.
    ///
    /// Held for the turn rather than the frame: a reading that flashed for
    /// one frame and went out is a reading nobody sees.
    pub noise: Option<i32>,
}

impl VitalsView {
    /// The health bar the collector always fills first.
    pub fn health(&self) -> Option<&Bar> {
        self.bars.first()
    }
}

/// The tone health reads in, by how close to death: bad at a quarter or
/// less, worth noticing at half or less, good above.
///
/// One rule, so a panel needs no thresholds of its own and every panel that
/// draws a health bar, the player's or a follower's, agrees on when it is
/// bad.
pub(crate) fn health_tone(current: i32, max: i32) -> crate::tone::ToneId {
    match current * 4 {
        n if n <= max => Tones::BAD,
        n if n <= max * 2 => Tones::NOTICE,
        _ => Tones::GOOD,
    }
}

/// How much of a noise reading is left one turn later.
///
/// A noise is a moment, but a reading that snapped from full to nothing
/// between two turns is a reading that flickers: the probe shouts, the
/// bar fills, the next turn it is empty, and the turn after that it is
/// full again. What a player wants to see is that it is loud here and
/// getting quieter, so the reading falls away over a few turns instead.
///
/// Six tenths a turn by default, which is loud to silent in about five
/// turns. Whatever arrives in a turn outranks what is left of the last
/// one: a fresh shout fills the bar however faded the old one was.
#[derive(Resource, Debug, Clone, Copy)]
pub(crate) struct NoiseFade(pub f32);

impl Default for NoiseFade {
    fn default() -> Self {
        Self(0.6)
    }
}

/// Below this, in hundredths of a step, a fading reading is silence: a
/// bar showing a hundredth of a noise is a bar showing nothing.
const FADED_TO_NOTHING: i32 = 100;

/// Keeps [`VitalsView`] current.
///
/// Needs nothing. Badges come from the statuses in [`Registries`], read if
/// the game inserted any the way [`Lighting`] is: a game with no statuses
/// gets no badges and pays nothing for the idea, rather than being made to
/// insert an empty registry to have a health bar.
pub struct VitalsViewPlugin;

impl Plugin for VitalsViewPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<VitalsView>()
            .init_resource::<NoiseFade>()
            // The reading is what reached the player, and a game with no
            // noise simply hears nothing.
            .reads::<atglyph_bevy::NoiseHeard>()
            .add_systems(Update, collect_vitals.in_set(crate::ViewSet::Collect));
    }

    fn finish(&self, app: &mut App) {
        app.depends_on::<crate::UiPlugin>("VitalsViewPlugin");
    }
}

/// What the collector reads off the player.
type Vitals = (
    Entity,
    &'static Position,
    Option<&'static Name>,
    Option<&'static Health>,
    Option<&'static Armor>,
    Option<&'static Equipped>,
    Option<&'static ActiveStatuses>,
    Has<atglyph_bevy::Hides>,
    Option<&'static crate::view::Seems>,
);

/// What the player is made of.
#[derive(bevy::ecs::system::SystemParam)]
pub struct Me<'w, 's> {
    turns: Res<'w, Turns>,
    /// What reached the player this frame, and whether noise runs at all.
    noise: atglyph_bevy::NoiseRunning<'w>,
    heard: MessageReader<'w, 's, atglyph_bevy::NoiseHeard>,
    fade: Res<'w, NoiseFade>,
    ears: Query<'w, 's, (), (With<Player>, With<atglyph_bevy::Hearing>)>,
    registries: Option<Res<'w, Registries>>,
    watchers: Watchers<'w, 's>,
    loadout: Loadout<'w, 's>,
    /// Worn things not yet known, whose armor the total counts unseen.
    unknown: Query<'w, 's, (), With<Unknown>>,
    /// The light, when the game has any, for the band the player stands in.
    lighting: Option<Res<'w, Lighting>>,
    player: Query<'w, 's, Vitals, With<Player>>,
    tones: Res<'w, Tones>,
}

/// Fills [`VitalsView`] from the player.
pub(crate) fn collect_vitals(mut view: ResMut<VitalsView>, mut me: Me) {
    view.bars.clear();
    view.badges.clear();
    view.facets.clear();
    let Ok((entity, pos, name, health, armor, worn, afflicted, hides, seems)) = me.player.single() else {
        view.entity = None;
        return;
    };
    view.entity = Some(entity);
    view.label = name.map(|n| n.as_str().to_string()).unwrap_or_default();
    view.position = pos.0;
    // A turn's own loudest arrival, kept until the turn changes: the
    // flood runs inside the pass and this reads it after, so a reading
    // that reset every frame would be blank whenever the player looked.
    let turn = me.turns.turn_number();
    // Read whatever arrived either way, so a game that turns its ears off
    // does not come back to a backlog of old noises.
    let loudest = me.heard.read().filter(|ev| ev.listener == entity).map(|ev| ev.left).max();
    let listening = me.noise.get() && me.ears.contains(entity);
    view.noise = match (listening, view.turn == turn, view.noise) {
        // Nothing to say: no noise in the game, or a player with no ears.
        (false, ..) => None,
        // The same turn, seen again: the loudest of it stands.
        (true, true, held) => Some(held.unwrap_or(0).max(loudest.unwrap_or(0))),
        // A fresh turn: what is left of the last one fades, and whatever
        // arrives in this one outranks it.
        (true, false, held) => {
            let left = (held.unwrap_or(0) as f32 * me.fade.0) as i32;
            let left = if left < FADED_TO_NOTHING { 0 } else { left };
            Some(left.max(loudest.unwrap_or(0)))
        }
    };
    view.turn = turn;
    // What a blow meets, gear included, an unknown thing's true armor too,
    // less what the game says of it does not seem to be there; shown
    // whenever the player has the idea of armor at all, even at zero.
    let total = me.loadout.armor(entity);
    let unseen = seems.map_or(0, |s| s.armor);
    view.armor = (armor.is_some() || !total.is_none() || unseen != 0).then_some(total.average() - unseen);
    view.armor_rolled = !total.is_flat();
    view.seeming = unseen != 0;
    view.armor_uncertain = worn.is_some_and(|w| w.0.worn().any(|(_, item)| me.unknown.contains(item)));
    view.seen = (hides && me.watchers.running()).then(|| me.watchers.watched(entity));
    view.exposure = me.lighting.as_deref().map(|l| l.band(pos.0));
    if let Some(health) = health {
        // A killing blow can carry health below zero; the bar reads empty
        // rather than a negative count on the screen the run ends on.
        view.bars.push(Bar::new("health", health.current.max(0), health.max, health_tone(health.current, health.max)));
    }
    let Some(registries) = &me.registries else { return };
    // Once per status, however many are stacked: one with tiers named by
    // the tier its count reaches, in its tone, one with a badge by its
    // badge.
    for (id, count) in afflicted.map(|a| crate::view::held_counts(a)).unwrap_or_default() {
        let def = registries.statuses.get(id);
        if let (name, Some(tier)) = def.shown(count) {
            view.facets.push(Facet::new("status", name).toned(crate::tone::tier_tone(&me.tones, def, tier)));
        } else if let Some(glyph) = def.badge {
            view.badges.push(Facet::new("badge", glyph.to_string()).toned(Tones::NOTICE));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::Stage;

    /// The edges are inclusive: a quarter exactly is already bad, half
    /// exactly already worth noticing, and one point more is the next tone.
    #[test]
    fn health_is_bad_at_a_quarter_or_less_worth_noticing_at_half_or_less_and_good_above() {
        for (current, tone) in
            [(-3, Tones::BAD), (0, Tones::BAD), (25, Tones::BAD), (26, Tones::NOTICE), (50, Tones::NOTICE), (51, Tones::GOOD), (100, Tones::GOOD)]
        {
            assert_eq!(health_tone(current, 100), tone, "{current} of 100");
        }
    }

    /// The figure is the true total, and a game that hides some of a worn
    /// thing's armor keeps a `Seems` on the player: the figure is then the
    /// total less it, and says it is seeming.
    #[test]
    fn the_armor_is_the_true_total_less_what_the_players_seems_takes_off_and_says_so() {
        let mut stage = Stage::new(VitalsViewPlugin);
        let player = stage.player;
        stage.app.world_mut().entity_mut(player).insert(Armor::flat(5));
        stage.tick();
        let read = |stage: &Stage| {
            let view = stage.app.world().resource::<VitalsView>();
            (view.armor, view.seeming)
        };
        assert_eq!(read(&stage), (Some(5), false), "the true total, with no seems");
        stage.app.world_mut().entity_mut(player).insert(crate::view::Seems { armor: 2, ..Default::default() });
        stage.tick();
        assert_eq!(read(&stage), (Some(3), true), "less what seems not to be there");
    }

    /// A game with these views and neither `NoisePlugin` nor
    /// `StealthPlugin` shows no noise and no seen-or-hidden, though the
    /// views themselves register the messages those plugins write: what
    /// a view reads is no proof the plugin that fills it was added.
    #[test]
    fn a_game_without_noise_or_stealth_shows_neither_though_its_views_read_their_messages() {
        let mut stage = Stage::new((VitalsViewPlugin, crate::narrate::NarrationViewPlugin));
        let player = stage.player;
        stage
            .app
            .world_mut()
            .entity_mut(player)
            .insert((atglyph_bevy::Hearing(atglyph_rules::HearingStats { threshold: 0, memory: 6, reach_pct: 100 }), Stealth::default()));
        stage.tick();
        let view = stage.app.world().resource::<VitalsView>();
        assert_eq!(view.noise, None, "no noise plugin, so nothing is heard and no meter is shown");
        assert_eq!(view.seen, None, "no stealth plugin, so nothing is hidden and nobody is said to see");
    }

    /// A noise is a moment, but the reading of it is not: it falls away
    /// over the turns after rather than snapping to nothing, which is
    /// what made a probe's alarm flicker between full and empty.
    #[test]
    fn a_noise_reading_fades_over_the_turns_after_it_rather_than_going_out_at_once() {
        let rules = atglyph_bevy::NoiseRules {
            step: 0,
            strike: 0,
            door: 0,
            landing: 0,
            door_muffle: atglyph_rules::ai::Muffle::Steps(0),
            asleep_pct: 100,
            wake_pct: 100,
        };
        let mut stage = Stage::new((VitalsViewPlugin, atglyph_bevy::NoisePlugin::new(rules)));
        let player = stage.player;
        stage.app.world_mut().entity_mut(player).insert(atglyph_bevy::Hearing(atglyph_rules::HearingStats { threshold: 0, memory: 6, reach_pct: 100 }));
        stage.tick();
        let sound = stage.app.world_mut().resource_mut::<atglyph_bevy::Sounds>().declare("klaxon");
        stage.app.world_mut().write_message(atglyph_bevy::MakeNoise { at: stage.at.offset(1, 0), loudness: 80, sound, maker: None });
        stage.tick();
        let shout = stage.app.world().resource::<VitalsView>().noise.expect("the klaxon was heard");
        assert!(shout > 1000, "a klaxon next door is loud: {shout}");

        // Quiet turns from here: it falls, and keeps falling, and is not
        // silent the moment the klaxon stops.
        // Ten of them: a klaxon at eighty is the loudest thing a game
        // here makes, and it takes that long to die away, which is the
        // point of a klaxon.
        let mut readings = vec![shout];
        for _ in 0..10 {
            let me = stage.player;
            stage.app.world_mut().write_message(atglyph_bevy::Intent::new(me, atglyph_bevy::Wait));
            stage.tick();
            readings.push(stage.app.world().resource::<VitalsView>().noise.expect("still a reading"));
        }
        assert!(readings[1] > 0 && readings[1] < shout, "the turn after is quieter, not silent: {readings:?}");
        assert!(readings.windows(2).all(|w| w[1] <= w[0]), "and it only ever falls: {readings:?}");
        assert_eq!(readings.last(), Some(&0), "until it is silence: {readings:?}");

        // And a fresh shout fills it again, however faded it had got.
        stage.app.world_mut().write_message(atglyph_bevy::MakeNoise { at: stage.at.offset(1, 0), loudness: 80, sound, maker: None });
        stage.tick();
        assert_eq!(stage.app.world().resource::<VitalsView>().noise, Some(shout), "a fresh klaxon reads as loud as the first");
    }

    /// How loud it is where the player stands, held for the turn: a
    /// reading that went out the frame after the noise is a reading
    /// nobody sees. Louder near, quieter far.
    #[test]
    fn the_noise_reading_is_the_loudest_thing_that_reached_the_player_this_turn() {
        let rules = atglyph_bevy::NoiseRules {
            step: 0,
            strike: 0,
            door: 0,
            landing: 0,
            door_muffle: atglyph_rules::ai::Muffle::Steps(0),
            asleep_pct: 100,
            wake_pct: 100,
        };
        let mut stage = Stage::new_with((VitalsViewPlugin, atglyph_bevy::NoisePlugin::new(rules)), |_| {});
        let player = stage.player;
        stage.app.world_mut().entity_mut(player).insert(atglyph_bevy::Hearing(atglyph_rules::HearingStats { threshold: 0, memory: 6, reach_pct: 100 }));
        stage.tick();
        assert_eq!(stage.app.world().resource::<VitalsView>().noise, Some(0), "a quiet turn reads zero, not nothing");

        let sound = stage.app.world_mut().resource_mut::<atglyph_bevy::Sounds>().declare("clatter");
        let near = stage.at.offset(2, 0);
        stage.app.world_mut().write_message(atglyph_bevy::MakeNoise { at: near, loudness: 10, sound, maker: None });
        stage.tick();
        let close = stage.app.world().resource::<VitalsView>().noise.expect("something was heard");
        assert!(close > 0, "a clatter two tiles off reads loud: {close}");

        // The same clatter further off, in a turn of its own: within one
        // turn the loudest stands, which is the next assertion's business.
        let player_again = stage.player;
        stage.app.world_mut().write_message(atglyph_bevy::Intent::new(player_again, atglyph_bevy::Wait));
        stage.tick();
        let far = stage.at.offset(7, 0);
        stage.app.world_mut().write_message(atglyph_bevy::MakeNoise { at: far, loudness: 10, sound, maker: None });
        stage.tick();
        let distant = stage.app.world().resource::<VitalsView>().noise.expect("and that was heard too");
        assert!(distant < close, "further off is quieter: {close} then {distant}");

        // A player that cannot hear is told nothing rather than silence.
        let mut deaf = Stage::new(VitalsViewPlugin);
        deaf.tick();
        assert_eq!(deaf.app.world().resource::<VitalsView>().noise, None, "no noise running, no reading");
    }

    #[test]
    fn the_health_bar_darkens_as_the_player_does_and_the_whereabouts_follow() {
        let mut stage = Stage::new(VitalsViewPlugin);
        stage.tick();
        {
            let view = stage.app.world().resource::<VitalsView>();
            assert_eq!(view.label, "you");
            let health = view.health().expect("a player with health has a bar");
            assert_eq!((health.value, health.max), (30, 30));
            assert_eq!(health.tone, Tones::GOOD);
            assert_eq!(view.armor, Some(0));
            assert_eq!(view.position, stage.at);
        }
        let player = stage.player;
        stage.app.world_mut().get_mut::<Health>(player).unwrap().current = 15;
        stage.tick();
        assert_eq!(stage.app.world().resource::<VitalsView>().health().unwrap().tone, Tones::NOTICE, "half is worth noticing");
        stage.app.world_mut().get_mut::<Health>(player).unwrap().current = 5;
        stage.tick();
        assert_eq!(stage.app.world().resource::<VitalsView>().health().unwrap().tone, Tones::BAD, "a sixth is bad news");
    }

    #[test]
    fn a_blow_that_carries_health_below_zero_reads_as_an_empty_bar() {
        let mut stage = Stage::new(VitalsViewPlugin);
        let player = stage.player;
        stage.app.world_mut().get_mut::<Health>(player).unwrap().current = -3;
        stage.tick();
        let view = stage.app.world().resource::<VitalsView>();
        assert_eq!(view.health().map(|h| (h.value, h.max)), Some((0, 30)));
    }

    #[test]
    fn seen_is_none_for_a_player_that_cannot_hide_and_tracks_every_watcher_otherwise() {
        // Stealth is decided in the minds' pass, so it needs the minds.
        let mut stage = Stage::new((VitalsViewPlugin, atglyph_bevy::MindsPlugin, atglyph_bevy::StealthPlugin::per_observer()));
        stage.tick();
        assert_eq!(stage.app.world().resource::<VitalsView>().seen, None, "no Stealth on the player");

        let player = stage.player;
        stage.app.world_mut().entity_mut(player).insert(Stealth::default());
        stage.tick();
        assert_eq!(stage.app.world().resource::<VitalsView>().seen, Some(false));

        let guard = stage.actor("guard", 'g', 3, 0);
        stage.app.world_mut().entity_mut(guard).insert(Notice::default());
        let at = stage.at;
        stage.app.world_mut().get_mut::<Aware>(guard).unwrap().0.insert(player, atglyph_rules::Awareness::Alert { at, stale_turns: 0 });
        stage.tick();
        assert_eq!(stage.app.world().resource::<VitalsView>().seen, Some(true));
    }

    #[test]
    fn exposure_is_the_band_the_player_stands_in_and_none_without_lighting() {
        let mut stage = Stage::new(VitalsViewPlugin);
        stage.tick();
        assert_eq!(stage.app.world().resource::<VitalsView>().exposure, None, "no lighting, nothing to say");

        let mut stage = Stage::new((VitalsViewPlugin, atglyph_bevy::LightingPlugin));
        stage.app.world_mut().resource_mut::<Lighting>().ambient = atglyph_grid::Light::white(40);
        stage.tick();
        stage.tick();
        assert_eq!(stage.app.world().resource::<VitalsView>().exposure, Some(LightBand::Dim));
        stage.app.world_mut().resource_mut::<Lighting>().ambient = atglyph_grid::Light::white(200);
        stage.tick();
        stage.tick();
        assert_eq!(stage.app.world().resource::<VitalsView>().exposure, Some(LightBand::Lit));
    }

    /// A status held three times shows once: a badge once, not three, and
    /// a status with tiers by the name of the tier its count reaches, in
    /// that tier's tone.
    #[test]
    fn the_vitals_show_a_stacked_status_once() {
        let mut stage = Stage::new(VitalsViewPlugin);
        let defs = atglyph_rules::Registry::from_defs(vec![
            atglyph_rules::StatusDef { badge: Some('v'), ..atglyph_rules::StatusDef::new("venom").stacking(atglyph_rules::Stacking::Stack) },
            atglyph_rules::StatusDef {
                tiers: vec![
                    atglyph_rules::StatusTier { from: 1, name: "poisoned".into(), color: (156, 211, 90) },
                    atglyph_rules::StatusTier { from: 4, name: "badly poisoned".into(), color: (76, 194, 58) },
                ],
                ..atglyph_rules::StatusDef::new("poisoned").stacking(atglyph_rules::Stacking::Stack)
            },
        ])
        .unwrap();
        let (venom, poisoned) = (defs.expect("venom"), defs.expect("poisoned"));
        stage.app.world_mut().resource_mut::<Registries>().statuses = defs;
        let player = stage.player;
        for _ in 0..3 {
            stage.app.world_mut().write_message(ApplyStatus { target: player, status: venom, turns: 5, by: None, held_by: None });
        }
        for _ in 0..5 {
            stage.app.world_mut().write_message(ApplyStatus { target: player, status: poisoned, turns: 5, by: None, held_by: None });
        }
        stage.tick();
        stage.tick();
        let view = stage.app.world().resource::<VitalsView>();
        let badges: Vec<&str> = view.badges.iter().map(|b| b.text.as_str()).collect();
        assert_eq!(badges, ["v"], "one badge for three instances");
        let named: Vec<&Facet> = view.facets.iter().filter(|f| f.key == "status").collect();
        assert_eq!(named.iter().map(|f| f.text.as_str()).collect::<Vec<_>>(), ["badly poisoned"], "five held: the second tier, once");
        let tones = stage.app.world().resource::<crate::tone::Tones>();
        let tone = named[0].tone;
        assert_eq!(stage.app.world().resource::<crate::tone::Palette>().get(tone), Color::srgb_u8(76, 194, 58), "in the tier's colour ({})", tones.name(tone));
    }

    #[test]
    fn a_status_with_a_badge_shows_one_and_a_status_without_shows_none() {
        let mut stage = Stage::new(VitalsViewPlugin);
        let defs = atglyph_rules::Registry::from_defs(vec![
            atglyph_rules::StatusDef { badge: Some('v'), ..atglyph_rules::StatusDef::new("venom") },
            atglyph_rules::StatusDef::new("quiet"),
        ])
        .unwrap();
        let (venom, quiet) = (defs.expect("venom"), defs.expect("quiet"));
        stage.app.world_mut().resource_mut::<Registries>().statuses = defs;
        let player = stage.player;
        stage.app.world_mut().write_message(ApplyStatus { target: player, status: venom, turns: 5, by: None, held_by: None });
        stage.app.world_mut().write_message(ApplyStatus { target: player, status: quiet, turns: 5, by: None, held_by: None });
        stage.tick();
        stage.tick();

        let badges: Vec<&str> = stage.app.world().resource::<VitalsView>().badges.iter().map(|b| b.text.as_str()).collect();
        assert_eq!(badges, vec!["v"], "one badge glyph, from the status that has one");
    }

    /// Putting on a thing not yet known moves the armor by what its level
    /// lends, so the total is marked uncertain while it is worn unknown,
    /// and the mark goes when the game says it is known. One carried in
    /// the bag lends nothing and marks nothing.
    #[test]
    fn an_unknown_worn_thing_makes_the_armor_uncertain_and_knowing_it_clears_the_mark() {
        let mut stage = Stage::new(VitalsViewPlugin);
        let body = atglyph_rules::Registry::from_defs(vec![atglyph_rules::SlotDef::new("body")]).unwrap().expect("body");
        let player = stage.player;
        let carried = stage.app.world_mut().spawn((Item, Name::new("grey ring"), Unknown)).id();
        stage.app.world_mut().get_mut::<Inventory>(player).unwrap().items.push(carried);
        stage.tick();
        assert!(!stage.app.world().resource::<VitalsView>().armor_uncertain, "an unknown thing carried, not worn, marks nothing");

        let mail = stage.app.world_mut().spawn((Item, Name::new("chain mail"), Armor::flat(5), Unknown)).id();
        let mut worn = Equipped(atglyph_rules::Equipment::with_slot_count(1));
        worn.equip(mail, &atglyph_rules::EquipShape::in_slot(body)).expect("the slot exists");
        stage.app.world_mut().entity_mut(player).insert(worn);
        stage.tick();
        let view = stage.app.world().resource::<VitalsView>();
        assert_eq!((view.armor, view.armor_uncertain), (Some(5), true), "the total a blow meets, marked as counting a thing not yet known");

        stage.app.world_mut().entity_mut(mail).remove::<Unknown>();
        stage.tick();
        let view = stage.app.world().resource::<VitalsView>();
        assert_eq!((view.armor, view.armor_uncertain), (Some(5), false), "known, the same total is settled");
    }
}
