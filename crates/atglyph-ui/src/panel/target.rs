//! The targeting overlay: the footprint, painted over the map the frame
//! already drew, and a box saying what the aim is worth.
//!
//! The footprint is not framed like the other panels. An aim is about the
//! map, so this reads back the cells
//! `draw_map` wrote and repaints their
//! backgrounds, keeping every glyph where it is: the monster under the
//! cursor stays the monster, lit differently.
//!
//! The box is where the words go: what is aimed, the range against how far
//! it reaches, the target, whether a throw falls short and of whom, and the
//! chance to hit with every line the game's
//! hit model gave for it, or the reason the aim is refused in its place,
//! then whatever the game added about the aim in its own tone. It
//! is drawn only while the cursor is up, so a game sets it over the bottom
//! of its rail, where the eye already is when choosing what to aim at, and
//! the rows above it stay readable.
//!
//! Three colours and no more, because a fourth stops reading at a glance:
//! the flight the projectile takes, the cells it will hit, and the tone
//! for bad news on whatever is out of reach. The flight and the part of
//! it that is out of reach carry a pulse that runs from the user towards
//! the cursor, so the line reads as a direction and not as a wall; the
//! cells hit and the cursor hold still, since a burst that flickered
//! would be hard to count.

use atglyph_bevy::PresentSet;
use atglyph_core::noun::with_the;
use atglyph_core::{GridRect, Point};
use atglyph_render::{MapView, Terminal};
use bevy::color::Mix;
use bevy::prelude::*;

use crate::cursor::{CursorMap, CursorStyle};
use crate::panel::nearby::relation_tone;
use crate::panel::{clear, clip, frame, odds_tone};
use crate::tone::{Palette, ToneId, Tones};
use crate::view::target::{TargetView, TargetViewPlugin};

/// Where the aim is described in words.
#[derive(Resource, Debug, Clone)]
pub(crate) struct TargetLayout {
    /// The box the aim is described in. Under three rows tall draws none,
    /// leaving only the footprint.
    pub rect: GridRect,
    /// Key hints, in the box's bottom border.
    pub hints: String,
    /// How the cell being aimed at is marked, over the footprint. A glow
    /// in the title tone by default, which is what a cell about to be
    /// struck wants; ticks leave it showing what stands there.
    pub cursor: CursorStyle,
}

/// Draws [`TargetView`]: the footprint on the map, and a box saying what
/// is being aimed at what and the chance it lands.
///
/// Adds [`TargetViewPlugin`] if the game has not.
pub struct TargetPanel(TargetLayout);

impl TargetPanel {
    /// The box in `rect`, eight rows or more to hold a shot's lines. Pass a
    /// zero-height rectangle for the footprint alone.
    pub fn new(rect: GridRect) -> Self {
        Self(TargetLayout { rect, hints: String::new(), cursor: CursorStyle::glow(Tones::TITLE) })
    }

    /// Sets the key hints in the bottom border, clipped to it.
    pub fn hints(mut self, hints: impl Into<String>) -> Self {
        self.0.hints = hints.into();
        self
    }

    /// Sets how the cell being aimed at is marked.
    pub fn cursor(mut self, style: CursorStyle) -> Self {
        self.0.cursor = style;
        self
    }
}

impl Plugin for TargetPanel {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<TargetViewPlugin>() {
            app.add_plugins(TargetViewPlugin);
        }
        app.insert_resource(self.0.clone()).add_systems(Update, draw_target.in_set(PresentSet::Overlay));
    }
}

/// Cells per second the pulse travels along the line.
const PULSE_SPEED: f32 = 7.0;
/// Cells between one crest of the pulse and the next.
const PULSE_LENGTH: f32 = 7.0;
/// How far a trough dims a cell towards the surface: slight, so the line
/// is always a line.
const PULSE_DEPTH: f32 = 0.45;

/// How bright the `index`th cell of a line is at time `t`, from 0 at a
/// trough to 1 at a crest, the crests moving up the line as `t` grows.
pub(crate) fn pulse(index: usize, t: f32) -> f32 {
    let phase = (t * PULSE_SPEED - index as f32) * std::f32::consts::TAU / PULSE_LENGTH;
    phase.sin() * 0.5 + 0.5
}

/// The colour a cell of a line takes: `tone`, dimmed towards the surface
/// by how far from a crest it is.
pub(crate) fn pulsed(tone: ToneId, index: usize, t: f32, palette: &Palette) -> Color {
    palette.get(tone).mix(&palette.get(Tones::SURFACE), PULSE_DEPTH * (1.0 - pulse(index, t)))
}

/// Paints the line from `from` out to `to` on the map, each cell's
/// background on the aim's pulse in `tone`, leaving both ends alone: the
/// one at `from` keeps its own look and the one at `to` its mark. The
/// look cursor and the rail's pick draw the one line, so a player learns
/// one way of reading where a thing is.
pub(crate) fn draw_line(terminal: &mut Terminal, map: &MapView, (from, to): (Point, Point), tone: ToneId, t: f32, palette: &Palette) {
    let cells: Vec<Point> = atglyph_core::geometry::line(from, to).collect();
    for (i, cell) in cells.iter().skip(1).take(cells.len().saturating_sub(2)).enumerate() {
        map.wash(terminal, *cell, pulsed(tone, i, t, palette));
    }
}

/// Paints the footprint and the box.
pub(crate) fn draw_target(
    mut terminal: ResMut<Terminal>,
    layout: Res<TargetLayout>,
    view: Res<TargetView>,
    map: CursorMap,
    time: Res<Time>,
    palette: Res<Palette>,
) {
    if !view.aiming() {
        return;
    }
    let Some(view_of_map) = map.view() else { return };
    let t = time.elapsed_secs();
    // The flight first, then what is out of reach continuing its count so
    // the pulse runs on through the colour change, then the cells hit, so
    // a cell that is both lands as a hit rather than as the path it
    // arrived by.
    let flight: Vec<Point> = view.path.iter().filter(|p| !view.cells.contains(p)).copied().collect();
    for (i, cell) in flight.iter().enumerate() {
        tint(&mut terminal, view_of_map, *cell, pulsed(Tones::NOTICE, i, t, &palette));
    }
    for (i, cell) in view.beyond.iter().enumerate() {
        tint(&mut terminal, view_of_map, *cell, pulsed(Tones::BAD, flight.len() + i, t, &palette));
    }
    let ground = palette.get(if view.legal { Tones::SELECT } else { Tones::BAD });
    for cell in &view.cells {
        tint(&mut terminal, view_of_map, *cell, ground);
    }
    // The cursor itself last and brightest, since a ball's burst can
    // cover it and a player needs to know where the keys are moving. The
    // same mark the look cursor uses, so aiming and looking point the
    // same way.
    map.mark(&mut terminal, view.cursor, layout.cursor, &palette, t);

    let rect = layout.rect;
    if rect.height < 3 || rect.width < 8 {
        return;
    }
    clear(&mut terminal, rect, &palette);
    frame(&mut terminal, rect, "Targeting", &layout.hints, &palette);
    let bg = palette.get(Tones::SURFACE);
    // A cell in from either side of the frame, as every framed panel's
    // lines stand, so the box reads as one of them.
    let inner = GridRect::new(rect.x + 2, rect.y + 1, rect.width - 4, rect.height - 2);
    let width = inner.width as usize;
    let mut y = inner.y;
    let mut line = |terminal: &mut Terminal, text: &str, tone: ToneId| {
        if y < inner.bottom() {
            terminal.print_on(inner.x, y, &clip(text, width), palette.get(tone), bg);
            y += 1;
        }
    };
    let name = match (view.throwing, view.firing, view.what.is_empty()) {
        (Some(_), _, _) if !view.launcher.is_empty() => format!("shoot {} from {}", view.what, view.launcher),
        (Some(_), _, _) => format!("throw {}", view.what),
        (None, true, true) => "fire".to_string(),
        (None, true, false) => format!("fire {}", view.what),
        (None, false, _) => view.what.clone(),
    };
    line(&mut terminal, &name, Tones::TITLE);
    // A thing not yet known is said to be, where its reach would be.
    if view.unknown {
        line(&mut terminal, "unknown", Tones::MUTED);
    }
    if let Some(span) = view.span {
        line(&mut terminal, &format!("Range: {} / {}", span.distance, span.max), Tones::TEXT);
    }
    // The target's name in the tone of what it is to the aimer, the way the
    // nearby list colours it, so a friend under the cursor reads as one.
    let (at, at_tone) = match view.targets.as_slice() {
        [] => ("nothing".to_string(), Tones::MUTED),
        [one] if !one.label.is_empty() => (one.label.clone(), relation_tone(one.relation)),
        [_] => ("one of them".to_string(), Tones::TEXT),
        many => (format!("{} of them", many.len()), Tones::TEXT),
    };
    // A thing not yet known used at somewhere names no target, not even
    // nothing, since who it catches is its own to tell.
    let names_target = !(view.unknown && view.using.is_some());
    if names_target && y < inner.bottom() {
        paired(&mut terminal, inner, y, ("Target: ", Tones::TEXT), (&at, at_tone), &palette);
        y += 1;
    }
    // A throw is not refused for falling short, so where it would be the
    // box says so on a line of its own, in the tone the rest of the way is
    // painted in, and names who it falls short of in the tone of what they
    // are to the thrower, as the target line does: otherwise the box names
    // only who it strikes, often nobody, and gives no reason.
    if let Some(short) = &view.falls_short
        && y < inner.bottom()
    {
        match short.of.as_ref().filter(|row| !row.label.is_empty()) {
            Some(row) => paired(&mut terminal, inner, y, ("falls short of ", Tones::BAD), (&with_the(&row.label), relation_tone(row.relation)), &palette),
            None => paired(&mut terminal, inner, y, ("falls short", Tones::BAD), ("", Tones::BAD), &palette),
        }
        y += 1;
    }
    // Red says no, and says why, where the chance would be: a cursor that
    // refuses without saying what is wrong is a cursor the player argues
    // with, and a refused aim has no chance worth printing.
    let mut line = |terminal: &mut Terminal, text: &str, tone: ToneId| {
        if y < inner.bottom() {
            terminal.print_on(inner.x, y, &clip(text, width), palette.get(tone), bg);
            y += 1;
        }
    };
    match (view.why.first(), &view.odds) {
        (Some(reason), _) => line(&mut terminal, crate::view::ability::plain(reason), Tones::BAD),
        (None, Some(odds)) => {
            let percent = odds.percent();
            line(&mut terminal, &format!("Chance to hit: {percent}%"), odds_tone(percent));
            for reason in &odds.lines {
                line(&mut terminal, &format!("  {:+} {}", reason.value, reason.label), Tones::MUTED);
            }
        }
        (None, None) => {}
    }
    // What the game added about the aim, under all of it, in its own tone.
    for facet in &view.facets {
        line(&mut terminal, &facet.text, facet.tone);
    }
}

/// Prints `head` then `tail` on row `y` of `inner`, each in its own tone
/// and both clipped to the box, so a narrow one keeps its border.
fn paired(terminal: &mut Terminal, inner: GridRect, y: i32, head: (&str, ToneId), tail: (&str, ToneId), palette: &Palette) {
    let (width, bg) = (inner.width as usize, palette.get(Tones::SURFACE));
    let prefix = clip(head.0, width);
    terminal.print_on(inner.x, y, &prefix, palette.get(head.1), bg);
    let used = prefix.chars().count();
    if used < width && !tail.0.is_empty() {
        terminal.print_on(inner.x + used as i32, y, &clip(tail.0, width - used), palette.get(tail.1), bg);
    }
}

/// Repaints one cell's background, leaving whatever glyph is on it.
fn tint(terminal: &mut Terminal, map: &MapView, cell: Point, bg: Color) {
    map.wash(terminal, cell, bg);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::Stage;
    use crate::view::target::harness::{abilities, arm};
    use crate::view::target::{AimAt, AimFire};
    use atglyph_bevy::EngineApp;
    use atglyph_bevy::{Abilities, AbilitiesPlugin};

    /// A stage with the map drawn under the overlay, so the test sees the
    /// same cells a player would.
    fn staged() -> Stage {
        let mut stage =
            Stage::new_with((AbilitiesPlugin, atglyph_bevy::ThrowingPlugin, TargetPanel::new(GridRect::new(0, 0, 26, 10)).hints("[tab] next")), |app| {
                app.add_engine_effects();
                abilities(app);
                app.add_plugins(atglyph_render::MapViewPlugin::new(GridRect::new(0, 10, 40, 20)));
            });
        stage.tick();
        stage
    }

    /// The box's inner rows, the frame stripped and trailing spaces trimmed.
    fn boxed(stage: &Stage, height: i32) -> Vec<String> {
        (1..height - 1).map(|y| stage.row(y).chars().skip(2).take(22).collect::<String>().trim_end().to_string()).collect()
    }

    /// A stage with the box, a shooter whose gun reaches twelve and three of
    /// them without penalty, and the game's odds a percent roll.
    fn shooter(height: i32) -> Stage {
        let mut stage = Stage::new_with(TargetPanel::new(GridRect::new(0, 0, 26, height)), |app| {
            app.insert_resource(atglyph_bevy::HitRules(Box::new(atglyph_rules::Percent::new(5, 16, 30))));
            app.add_plugins(atglyph_render::MapViewPlugin::new(GridRect::new(0, 12, 40, 20)));
        });
        let (user, kind) = (stage.player, stage.kind);
        stage.app.world_mut().entity_mut(user).insert(atglyph_bevy::RangedAttack::new(kind, atglyph_core::DiceRoll::flat(2), 12).effective_to(3));
        stage.actor("droid", 'd', 5, 0);
        stage.tick();
        stage
    }

    fn bg_at(stage: &Stage, world: Point) -> Option<Color> {
        let map = stage.app.world().resource::<MapView>();
        let screen = map.to_screen(world)?;
        stage.app.world().resource::<Terminal>().get(screen.x, screen.y).map(|c| c.bg)
    }

    /// The colour the `index`th cell of a line was painted on the last
    /// frame, from the same clock the panel read.
    fn lined(stage: &Stage, tone: ToneId, index: usize) -> Color {
        let t = stage.app.world().resource::<Time>().elapsed_secs();
        pulsed(tone, index, t, stage.app.world().resource::<Palette>())
    }

    /// The footprint is painted over the map the frame already drew, and
    /// the box says what is being aimed at what.
    #[test]
    fn the_footprint_is_tinted_over_the_map_and_the_box_names_it() {
        let mut stage = staged();
        let (bolt, _, _) = arm(&mut stage);
        stage.actor("them", 't', 2, 0);
        stage.tick();
        let at = stage.at;
        let plain = bg_at(&stage, at.offset(0, 3)).expect("a cell off the footprint");

        let user = stage.player;
        stage.app.world_mut().write_message(AimAt { user, ability: bolt });
        stage.tick();

        let palette = stage.app.world().resource::<Palette>().clone();
        assert_eq!(bg_at(&stage, at.offset(2, 0)), Some(palette.get(Tones::TITLE)), "the cursor is brightest");
        assert_eq!(bg_at(&stage, at.offset(1, 0)), Some(lined(&stage, Tones::NOTICE, 0)), "the flight to it, on its pulse");
        assert_eq!(bg_at(&stage, at.offset(0, 3)), Some(plain), "and nothing else moved");
        assert_eq!(boxed(&stage, 10)[..4], ["bolt", "Range: 2 / 6", "Target: them", ""], "an ability is never rolled, so no chance");
        assert!(stage.row(9).contains("[tab] next"), "the hints are in the bottom border: {:?}", stage.row(9));
    }

    /// A thing used at somewhere is boxed as an ability is: by its own name,
    /// how far the cursor is against how far its aim reaches, and who it
    /// would land on, with no chance, since a use is never rolled; one not
    /// yet known by its name and that it is unknown, and nothing more.
    #[test]
    fn the_box_names_a_thing_used_at_somewhere_how_far_it_reaches_and_who_it_lands_on() {
        let mut stage = staged();
        let specs: Vec<atglyph_rules::TriggerSpec> = atglyph_rules::Names::new()
            .load_list(r#"[(on: "use", targeting: (mode: Bolt(range: 6)), effects: [(kind: "Harm", args: (kind: "kinetic", roll: "3"))])]"#)
            .expect("the trigger parses");
        let triggers = {
            let world = stage.app.world();
            let names = world.resource::<atglyph_bevy::Registries>().names();
            atglyph_bevy::Triggers::build(&specs, &[], world.resource::<atglyph_bevy::TriggerKinds>(), world.resource::<atglyph_bevy::EffectKinds>(), &names)
                .expect("it builds")
        };
        let user = stage.player;
        let rod = stage.app.world_mut().spawn((atglyph_bevy::Item, Name::new("rod"), triggers)).id();
        stage.app.world_mut().get_mut::<atglyph_bevy::Inventory>(user).expect("a bag").items.push(rod);
        stage.actor("them", 't', 2, 0);
        stage.tick();

        stage.app.world_mut().write_message(crate::view::target::AimUse { user, item: rod });
        stage.tick();
        assert_eq!(boxed(&stage, 10)[..4], ["rod", "Range: 2 / 6", "Target: them", ""]);

        // The same rod not yet known: named, said to be unknown where its
        // reach was, and naming nobody it would land on, since who it
        // catches tells what it is.
        stage.press(KeyCode::Escape);
        stage.app.world_mut().entity_mut(rod).insert(atglyph_bevy::Unknown);
        stage.app.world_mut().write_message(crate::view::target::AimUse { user, item: rod });
        stage.tick();
        assert_eq!(boxed(&stage, 10)[..3], ["rod", "unknown", ""]);
    }

    /// An aim past where the bolt reaches is refused, and the part of the
    /// line the bolt does not reach is painted as out of reach.
    #[test]
    fn an_aim_out_of_reach_is_refused_and_the_rest_of_the_line_is_red() {
        let mut stage = staged();
        let (bolt, _, _) = arm(&mut stage);
        stage.actor("them", 't', 2, 0);
        stage.tick();
        let at = stage.at;
        let user = stage.player;
        stage.app.world_mut().write_message(AimAt { user, ability: bolt });
        stage.tick();
        // Nine cells away, with nothing in between: a bolt of six stops at
        // six.
        stage.app.world_mut().resource_mut::<TargetView>().cursor = at.offset(-9, 0);
        stage.tick();
        let view = stage.app.world().resource::<TargetView>();
        assert!(!view.legal);
        assert_eq!(view.landing, Some(at.offset(-6, 0)));
        assert_eq!(view.beyond, (7..=9).map(|x| at.offset(-x, 0)).collect::<Vec<_>>(), "from past the stop to the cursor");
        assert_eq!(bg_at(&stage, at.offset(-3, 0)), Some(lined(&stage, Tones::NOTICE, 2)), "within reach is the flight");
        // Six cells of flight, the stop among them since nothing lands
        // there, so the first cell past it is the seventh of the line.
        assert_eq!(bg_at(&stage, at.offset(-6, 0)), Some(lined(&stage, Tones::NOTICE, 5)), "the stop is flight, not a hit");
        assert_eq!(bg_at(&stage, at.offset(-7, 0)), Some(lined(&stage, Tones::BAD, 6)), "past it is red, the pulse counting on");
        assert_eq!(bg_at(&stage, at.offset(-9, 0)), Some(stage.app.world().resource::<Palette>().get(Tones::TITLE)), "the cursor, over the refused shape");
        assert_eq!(boxed(&stage, 10)[..4], ["bolt", "Range: 9 / 6", "Target: nothing", "out of reach"]);
    }

    /// A throw past its reach is not refused, so the box says it falls
    /// short on a line of its own, in the tone for bad news the rest of
    /// the line is painted in, naming who the thrower sees at the cursor in
    /// the tone of what they are to it; at a cell with nobody there, only
    /// that it falls short.
    #[test]
    fn a_throw_that_falls_short_says_so_and_of_whom() {
        let mut stage = Stage::new_with((atglyph_bevy::ThrowingPlugin, TargetPanel::new(GridRect::new(0, 0, 26, 10))), |app| {
            app.add_plugins(atglyph_render::MapViewPlugin::new(GridRect::new(0, 12, 40, 20)));
        });
        let (user, kind, at) = (stage.player, stage.kind, stage.at);
        let knife = stage
            .app
            .world_mut()
            .spawn((atglyph_bevy::Item, Name::new("knife"), atglyph_bevy::Throwable::new(Some(6), Some((kind, atglyph_core::DiceRoll::flat(2))))))
            .id();
        stage.app.world_mut().get_mut::<atglyph_bevy::Inventory>(user).expect("a bag").items.push(knife);
        let rat = stage.actor("rat", 'r', 9, 0);
        stage.tick();
        let aim = |stage: &mut Stage, cell: Point| {
            stage.app.world_mut().write_message(crate::view::target::AimThrow { user, item: knife });
            stage.tick();
            stage.app.world_mut().resource_mut::<TargetView>().cursor = cell;
            stage.tick();
            let rows = boxed(stage, 10)[..4].to_vec();
            stage.press(KeyCode::Escape);
            rows
        };
        let fg = |stage: &Stage, x: i32| stage.app.world().resource::<Terminal>().get(x, 4).map(|c| c.fg);
        let palette = stage.app.world().resource::<Palette>().clone();

        assert_eq!(aim(&mut stage, at.offset(9, 0)), ["throw knife", "Range: 9 / 6", "Target: nothing", "falls short of the rat"]);
        assert_eq!(fg(&stage, 2), Some(palette.get(Tones::BAD)), "said in the tone for bad news");
        assert_eq!(fg(&stage, 17), Some(palette.get(Tones::BAD)), "a foe's name in the hostile tone");

        let ours = stage.app.world().get::<atglyph_bevy::Faction>(user).expect("the player takes a side").0;
        stage.app.world_mut().entity_mut(rat).insert(atglyph_bevy::Faction(ours));
        stage.tick();
        assert_eq!(aim(&mut stage, at.offset(9, 0))[3], "falls short of the rat");
        assert_eq!(fg(&stage, 17), Some(palette.get(Tones::GOOD)), "a friend's in the friendly one");

        assert_eq!(aim(&mut stage, at.offset(0, 9))[2..], ["Target: nothing", "falls short"], "and of nobody, at an empty cell");
    }

    #[test]
    fn a_shot_shows_its_chance_and_every_line_behind_it() {
        let mut stage = shooter(10);
        let user = stage.player;
        stage.app.world_mut().write_message(AimFire { user });
        stage.tick();
        assert_eq!(boxed(&stage, 10)[..5], ["fire", "Range: 5 / 12", "Target: droid", "Chance to hit: 90%", "  -10 for range"]);
        let palette = stage.app.world().resource::<Palette>().clone();
        assert_eq!(stage.app.world().resource::<Terminal>().get(2, 4).map(|c| c.fg), Some(palette.get(Tones::GOOD)), "ninety is a good bet");
        assert_eq!(stage.app.world().resource::<Terminal>().get(10, 3).map(|c| c.fg), Some(palette.get(Tones::BAD)), "a foe's name in the hostile tone");
    }

    /// What a game adds about an aim in `Annotate` is printed under the
    /// chance and its lines, in its own tone, and is gone with the aim.
    #[test]
    fn what_a_game_adds_about_an_aim_is_printed_under_the_chance() {
        let mut stage = shooter(10);
        let annotate = |mut view: ResMut<TargetView>| {
            if view.aiming() {
                view.facets.push(crate::Facet::new("aim", "a word of the game's").toned(Tones::NOTICE));
            }
        };
        stage.app.add_systems(Update, annotate.in_set(crate::ViewSet::Annotate));
        let user = stage.player;
        stage.app.world_mut().write_message(AimFire { user });
        stage.tick();
        assert_eq!(boxed(&stage, 10)[..6], ["fire", "Range: 5 / 12", "Target: droid", "Chance to hit: 90%", "  -10 for range", "a word of the game's"]);
        let palette = stage.app.world().resource::<Palette>().clone();
        assert_eq!(stage.app.world().resource::<Terminal>().get(2, 6).map(|c| c.fg), Some(palette.get(Tones::NOTICE)), "in its own tone");
    }

    #[test]
    fn more_lines_than_rows_are_clipped_inside_the_frame() {
        // Six rows: the frame and four inside, which the name, the range,
        // the target and the chance fill, so the range line is cut.
        let mut stage = shooter(6);
        let user = stage.player;
        stage.app.world_mut().write_message(AimFire { user });
        stage.tick();
        assert_eq!(boxed(&stage, 6), ["fire", "Range: 5 / 12", "Target: droid", "Chance to hit: 90%"]);
        assert!(stage.row(5).starts_with('\u{2514}'), "the bottom border is where it belongs: {:?}", stage.row(5));
        let below: String = stage.row(6).chars().take(26).collect();
        assert!(!below.contains("range") && !below.contains('\u{2502}'), "and nothing spilled below it: {below:?}");
    }

    /// Its lines stand a cell in from the frame on either side, as the
    /// look's and the pack's do, never against the border.
    #[test]
    fn the_box_keeps_a_cell_between_its_lines_and_its_frame() {
        let mut stage = shooter(10);
        let user = stage.player;
        stage.app.world_mut().write_message(AimFire { user });
        stage.tick();
        let row = stage.row(2);
        assert!(row.starts_with("\u{2502} Range:"), "a cell in from the left: {row:?}");
        assert_eq!(row.chars().nth(24), Some(' '), "and one before the right border: {row:?}");
    }

    #[test]
    fn a_box_too_narrow_for_the_target_line_clips_it_inside_the_frame() {
        let mut stage = Stage::new_with(TargetPanel::new(GridRect::new(0, 0, 9, 8)), |app| {
            app.add_plugins(atglyph_render::MapViewPlugin::new(GridRect::new(0, 12, 40, 20)));
        });
        let (user, kind) = (stage.player, stage.kind);
        stage.app.world_mut().entity_mut(user).insert(atglyph_bevy::RangedAttack::new(kind, atglyph_core::DiceRoll::flat(2), 12));
        stage.actor("droid", 'd', 5, 0);
        stage.tick();
        stage.app.world_mut().write_message(AimFire { user });
        stage.tick();
        let line = |y: i32| stage.row(y).chars().take(10).collect::<String>();
        let target = (1..7).find(|y| line(*y).contains("Targ")).expect("a target line");
        assert_eq!(line(target).chars().nth(8), Some('\u{2502}'), "the right border is left standing: {:?}", line(target));
        assert!(line(target).chars().nth(9).is_none_or(|c| c == ' '), "and nothing is drawn past it: {:?}", line(target));
    }

    #[test]
    fn with_the_cursor_down_the_box_draws_nothing() {
        let stage = shooter(10);
        assert!(stage.rows()[..10].iter().all(|r| !r.contains("Targeting")), "{:?}", &stage.rows()[..10]);
    }

    /// The pulse runs up the line: a crest at one cell is at the next a
    /// moment later, and it never dims a cell to the surface.
    #[test]
    fn the_pulse_travels_towards_the_cursor_and_never_goes_out() {
        let crest_at = |t: f32| (0..14).max_by(|a, b| pulse(*a, t).total_cmp(&pulse(*b, t))).unwrap();
        let first = crest_at(0.0);
        let later = crest_at(1.0 / PULSE_SPEED);
        assert_eq!(later, first + 1, "one cell further along, one cell-time later");
        for i in 0..14 {
            assert!(pulse(i, 0.37) >= 0.0 && pulse(i, 0.37) <= 1.0);
        }
        let palette = Palette::default();
        assert_ne!(pulsed(Tones::NOTICE, 3, 0.0, &palette), palette.get(Tones::SURFACE), "a trough is still a line");
    }

    /// An aim the resolver would refuse is painted in the tone for bad
    /// news, so it reads as wrong before the turn is spent.
    #[test]
    fn an_illegal_aim_is_painted_as_one() {
        let mut stage = staged();
        arm(&mut stage);
        let dear = stage.app.world().resource::<Abilities>().expect("dear");
        stage.actor("them", 't', 2, 0);
        stage.tick();

        let user = stage.player;
        stage.app.world_mut().write_message(AimAt { user, ability: dear });
        stage.tick();

        let at = stage.at;
        let palette = stage.app.world().resource::<Palette>().clone();
        assert_eq!(bg_at(&stage, at.offset(2, 0)), Some(palette.get(Tones::TITLE)), "the cursor is still the cursor");
        assert_eq!(boxed(&stage, 10)[..4], ["dear", "Range: 2 / 6", "Target: them", "cannot pay"]);
        // The landing cell is the one the footprint covers, and an
        // illegal aim paints it in the bad tone rather than the select.
        let view = stage.app.world().resource::<TargetView>();
        assert!(!view.legal);
        assert!(view.beyond.is_empty(), "it reaches; it only cannot be paid for");
    }
}
