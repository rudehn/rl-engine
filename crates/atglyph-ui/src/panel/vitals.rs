//! The vitals strip: bars, badges, armor, turn and position.
//!
//! One row when the rectangle is one row tall, which is the status line
//! every game was building by hand; more rows when it is taller, which is
//! the top of a rail.

use atglyph_bevy::{LightBand, PresentSet};
use atglyph_core::GridRect;
use atglyph_render::Terminal;
use bevy::prelude::*;

use crate::panel::{bar, clear, clip};
use crate::tone::{Palette, ToneId, Tones};
use crate::view::{VitalsView, VitalsViewPlugin};

/// Where the vitals are drawn.
#[derive(Resource, Debug, Clone)]
pub(crate) struct VitalsLayout {
    /// The terminal cells it occupies.
    pub rect: GridRect,
    /// Key hints printed at the right of the last row. The game's, since
    /// the engine does not know what a game bound.
    pub hints: String,
    /// Cells given to each bar.
    pub bar_width: i32,
    /// What the noise gauge is called. Empty says nothing at all, which
    /// is how a game leaves the reading out.
    pub noise: String,
    /// The loudness a full noise gauge stands for, in hundredths of a
    /// step over open ground, the unit `NoiseHeard::left` reads in. A
    /// thousand is a blow or a shot heard from the next tile, which is
    /// the loudest thing most games make.
    pub loudest: i32,
    /// Whether to print the turn and the position.
    pub show_whereabouts: bool,
    /// A heading with a rule under it, over everything else. Empty draws
    /// none, which is what a one-row strip wants.
    pub heading: String,
    /// Whether the badges come under the game's facets rather than over
    /// them, on a panel of more than one row. Over them is the default,
    /// next to the gauges they qualify; under them keeps a facet the game
    /// pushes every turn on one row while a badge comes and goes.
    pub badges_last: bool,
}

/// Draws [`VitalsView`].
///
/// Adds [`VitalsViewPlugin`] if the game has not.
pub struct VitalsPanel(VitalsLayout);

impl VitalsPanel {
    /// Vitals in `rect`.
    pub fn new(rect: GridRect) -> Self {
        Self(VitalsLayout {
            rect,
            hints: String::new(),
            bar_width: 10,
            show_whereabouts: true,
            heading: String::new(),
            noise: "noise".into(),
            loudest: 1000,
            badges_last: false,
        })
    }

    /// Sets the key hints at the right of the last row.
    pub fn hints(mut self, hints: impl Into<String>) -> Self {
        self.0.hints = hints.into();
        self
    }

    /// Sets what the noise gauge is called and how loud a full one is,
    /// in hundredths of a step of loudness. An empty name leaves the
    /// reading out, which is what a game with no noise wants.
    pub fn noise(mut self, name: impl Into<String>, loudest: i32) -> Self {
        self.0.noise = name.into();
        self.0.loudest = loudest;
        self
    }

    /// Sets how many cells a bar gets.
    pub fn bars(mut self, width: i32) -> Self {
        self.0.bar_width = width;
        self
    }

    /// Sets a heading with a rule under it. A panel two rows or taller
    /// reads as part of a rail with one and as floating text without.
    pub fn heading(mut self, heading: impl Into<String>) -> Self {
        self.0.heading = heading.into();
        self
    }

    /// Draws the badges under the game's facets rather than over them, so
    /// a facet pushed every turn, a depth or a purse, never moves when a
    /// status comes or goes. A one-row strip is unchanged.
    pub fn badges_last(mut self) -> Self {
        self.0.badges_last = true;
        self
    }

    /// Leaves the turn and position off, for a game that shows them
    /// somewhere else or not at all.
    pub fn without_whereabouts(mut self) -> Self {
        self.0.show_whereabouts = false;
        self
    }
}

impl Plugin for VitalsPanel {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<VitalsViewPlugin>() {
            app.add_plugins(VitalsViewPlugin);
        }
        app.insert_resource(self.0.clone()).add_systems(Update, draw_vitals.in_set(PresentSet::Chrome));
    }
}

/// Paints the vitals.
pub(crate) fn draw_vitals(mut terminal: ResMut<Terminal>, layout: Res<VitalsLayout>, view: Res<VitalsView>, palette: Res<Palette>) {
    let rect = layout.rect;
    if rect.width < 8 || rect.height < 1 {
        return;
    }
    clear(&mut terminal, rect, &palette);
    if view.entity.is_none() {
        return;
    }
    let bg = palette.get(Tones::SURFACE);
    let text = palette.get(Tones::TEXT);
    let muted = palette.get(Tones::MUTED);
    let mut y = rect.y;
    let bottom = rect.bottom();

    if !layout.heading.is_empty() && rect.height > 2 {
        crate::panel::section(&mut terminal, rect, y, &layout.heading, None, &palette);
        y += 2;
    }
    if !view.label.is_empty() && rect.height > 1 {
        terminal.print_on(rect.x, y, &clip(&view.label, rect.width as usize), palette.get(Tones::TITLE), bg);
        y += 1;
    }
    // A one-row strip keeps everything on the same line.
    if rect.height == 1 {
        draw_line(&mut terminal, rect, &view, &layout, &palette);
        return;
    }
    for gauge in &view.bars {
        if y >= bottom {
            break;
        }
        let reading = format!("{} {}/{}", gauge.label, gauge.value, gauge.max);
        terminal.print_on(rect.x, y, &clip(&reading, rect.width as usize), text, bg);
        let bar_x = rect.x + 1 + reading.chars().count() as i32;
        if bar_x + layout.bar_width < rect.right() {
            bar(&mut terminal, bar_x, y, layout.bar_width, gauge.fraction(), gauge.tone, &palette);
        }
        y += 1;
    }
    if let Some(armor) = view.armor
        && y < bottom
    {
        terminal.print_on(rect.x, y, &armor_reading(armor, view.armor_rolled, view.armor_uncertain), text, bg);
        y += 1;
    }
    // Seen or hidden, then the band of light, on one line: two answers to
    // how exposed the player is, read together.
    let seen_word = view.seen.map(seen_word);
    let band_word = view.exposure.map(exposure_word);
    if (seen_word.is_some() || band_word.is_some()) && y < bottom {
        let mut x = rect.x;
        for (i, (word, tone)) in seen_word.into_iter().chain(band_word).enumerate() {
            if i > 0 {
                x += 2;
            }
            terminal.print_on(x, y, word, palette.get(tone), bg);
            x += word.chars().count() as i32;
        }
        y += 1;
    }
    // How loud it is here, a line of its own on a panel with room, beside
    // being seen: the same question asked of the other sense.
    if let Some(noise) = view.noise.filter(|_| !layout.noise.is_empty())
        && y < bottom
    {
        let (fraction, tone) = noise_gauge(noise, layout.loudest);
        terminal.print_on(rect.x, y, &clip(&layout.noise, rect.width as usize), text, bg);
        let bar_x = rect.x + 1 + layout.noise.chars().count() as i32;
        if bar_x + layout.bar_width < rect.right() {
            bar(&mut terminal, bar_x, y, layout.bar_width, fraction, tone, &palette);
        }
        y += 1;
    }
    let badges = |terminal: &mut Terminal, y: &mut i32| {
        if !view.badges.is_empty() && *y < bottom {
            let badges: String = view.badges.iter().map(|b| b.text.as_str()).collect();
            terminal.print_on(rect.x, *y, &clip(&badges, rect.width as usize), palette.get(Tones::NOTICE), bg);
            *y += 1;
        }
    };
    if !layout.badges_last {
        badges(&mut terminal, &mut y);
    }
    for facet in &view.facets {
        if y >= bottom {
            break;
        }
        terminal.print_on(rect.x, y, &clip(&facet.text, rect.width as usize), palette.get(facet.tone), bg);
        y += 1;
    }
    if layout.badges_last {
        badges(&mut terminal, &mut y);
    }
    if layout.show_whereabouts && y < bottom {
        let where_ = format!("turn {}  ({}, {})", view.turn, view.position.x, view.position.y);
        terminal.print_on(rect.x, y, &clip(&where_, rect.width as usize), muted, bg);
    }
    if !layout.hints.is_empty() {
        let x = rect.right() - 1 - layout.hints.chars().count() as i32;
        terminal.print_on(x.max(rect.x), bottom - 1, &layout.hints, muted, bg);
    }
}

/// How full the noise gauge is and in what tone: quiet is muted, a noise
/// at half the loudest a game makes or more is bad, and anything else is
/// worth noticing.
fn noise_gauge(noise: i32, loudest: i32) -> (f32, crate::tone::ToneId) {
    let loudest = loudest.max(1);
    let tone = match noise {
        0 => Tones::MUTED,
        n if n * 2 >= loudest => Tones::BAD,
        _ => Tones::NOTICE,
    };
    ((noise as f32 / loudest as f32).clamp(0.0, 1.0), tone)
}

/// One thing on a one-row strip.
enum Part {
    /// A reading and its gauge.
    Gauge(String, f32, crate::tone::ToneId),
    /// Plain text in a colour.
    Text(String, bevy::prelude::Color),
}

impl Part {
    fn width(&self, bar_width: i32) -> i32 {
        match self {
            Part::Gauge(reading, _, _) => reading.chars().count() as i32 + 1 + bar_width,
            Part::Text(text, _) => text.chars().count() as i32,
        }
    }
}

/// The word and tone for whether the player has been seen.
fn seen_word(seen: bool) -> (&'static str, ToneId) {
    if seen { ("seen", Tones::BAD) } else { ("hidden", Tones::GOOD) }
}

/// The word and tone for the band the player stands in: dark is good news
/// for a sneak and lit is bad, the same reading as seen and hidden.
fn exposure_word(band: LightBand) -> (&'static str, ToneId) {
    match band {
        LightBand::Dark => ("dark", Tones::GOOD),
        LightBand::Dim => ("dim", Tones::NOTICE),
        LightBand::Lit => ("lit", Tones::BAD),
    }
}

/// A one-row strip: every bar, then armor, badges, facets and the
/// whereabouts, in that order, with the hints at the right.
///
/// Bars and everything else follow one rule: each is drawn whole, in
/// order, until the next would not fit before the hints, and then nothing
/// more. So a bar a game pushed is never silently dropped while there is
/// room for it, and nothing later jumps ahead of something that did not
/// fit. The first bar is the exception, clipped rather than dropped, so a
/// strip too narrow for health still says something.
fn draw_line(terminal: &mut Terminal, rect: GridRect, view: &VitalsView, layout: &VitalsLayout, palette: &Palette) {
    let bg = palette.get(Tones::SURFACE);
    let mut parts: Vec<Part> = Vec::new();
    for gauge in &view.bars {
        parts.push(Part::Gauge(format!("{} {}/{}", gauge.label, gauge.value, gauge.max), gauge.fraction(), gauge.tone));
    }
    if let Some(armor) = view.armor {
        parts.push(Part::Text(armor_reading(armor, view.armor_rolled, view.armor_uncertain), palette.get(Tones::TEXT)));
    }
    if let Some(seen) = view.seen {
        let (word, tone) = seen_word(seen);
        parts.push(Part::Text(word.into(), palette.get(tone)));
    }
    if let Some(band) = view.exposure {
        let (word, tone) = exposure_word(band);
        parts.push(Part::Text(word.into(), palette.get(tone)));
    }
    // How loud it is where the player stands, as a gauge beside being
    // seen, since the two are the same question asked of two senses.
    if let Some(noise) = view.noise.filter(|_| !layout.noise.is_empty()) {
        let (fraction, tone) = noise_gauge(noise, layout.loudest);
        parts.push(Part::Gauge(layout.noise.clone(), fraction, tone));
    }
    if !view.badges.is_empty() {
        parts.push(Part::Text(view.badges.iter().map(|b| b.text.as_str()).collect(), palette.get(Tones::NOTICE)));
    }
    for facet in &view.facets {
        parts.push(Part::Text(facet.text.clone(), palette.get(facet.tone)));
    }
    if layout.show_whereabouts {
        parts.push(Part::Text(format!("turn {}  ({}, {})", view.turn, view.position.x, view.position.y), palette.get(Tones::MUTED)));
    }

    let hints = layout.hints.chars().count() as i32;
    let limit = rect.right() - if hints > 0 { hints + 2 } else { 0 };
    let y = rect.y;
    let mut x = rect.x;
    for (i, part) in parts.iter().enumerate() {
        let width = part.width(layout.bar_width);
        if x + width > limit {
            if i == 0
                && let Part::Gauge(reading, _, _) = part
            {
                terminal.print_on(x, y, &clip(reading, (limit - x).max(0) as usize), palette.get(Tones::TEXT), bg);
            }
            break;
        }
        match part {
            Part::Gauge(reading, fraction, tone) => {
                terminal.print_on(x, y, reading, palette.get(Tones::TEXT), bg);
                bar(terminal, x + 1 + reading.chars().count() as i32, y, layout.bar_width, *fraction, *tone, palette);
            }
            Part::Text(text, color) => terminal.print_on(x, y, text, *color, bg),
        }
        x += width + 2;
    }
    if hints > 0 {
        terminal.print_on(rect.right() - 1 - hints, y, &layout.hints, palette.get(Tones::MUTED), bg);
    }
}

/// The armor reading, with a tilde before it while it is the average of a
/// roll, `armor ~7`, and a question mark after it while it counts a worn
/// thing not yet known, a figure the wearer cannot settle yet.
fn armor_reading(armor: i32, rolled: bool, uncertain: bool) -> String {
    format!("armor {}{armor}{}", if rolled { "~" } else { "" }, if uncertain { "?" } else { "" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::Stage;
    use atglyph_core::DiceRoll;

    #[test]
    fn a_one_row_strip_keeps_everything_on_the_line_and_ends_with_the_hints() {
        let stage = Stage::new(VitalsPanel::new(GridRect::new(0, 0, 60, 1)).bars(6).hints("[q]uit")).screen(60, 3);
        let row = stage.row(0);
        assert!(row.starts_with("health 30/30"), "the reading first: {row:?}");
        assert!(row.contains('\u{2588}'), "then the bar: {row:?}");
        assert!(row.contains("armor 0"), "then armor: {row:?}");
        assert!(row.contains("turn 0"), "then the whereabouts: {row:?}");
        assert!(row.ends_with("[q]uit"), "hints last: {row:?}");
    }

    #[test]
    fn a_taller_panel_puts_the_name_first_and_a_line_per_reading() {
        let stage = Stage::new(VitalsPanel::new(GridRect::new(0, 0, 24, 6)).bars(6)).screen(24, 6);
        let rows = stage.rows();
        assert_eq!(rows[0], "you", "the name has the top line");
        assert!(rows[1].starts_with("health 30/30"), "{:?}", rows[1]);
        assert_eq!(rows[2], "armor 0");
        assert!(rows[3].starts_with("turn 0"), "{:?}", rows[3]);
    }

    /// A worn thing not yet known counts in the armor, which is written
    /// with a question mark after it, on a strip and a taller panel alike.
    #[test]
    fn armor_that_counts_an_unknown_worn_thing_is_written_with_a_question_mark() {
        for rect in [GridRect::new(0, 0, 60, 1), GridRect::new(0, 0, 24, 6)] {
            let mut stage = Stage::new(VitalsPanel::new(rect).bars(6)).screen(60, 6);
            let body = atglyph_rules::Registry::from_defs(vec![atglyph_rules::SlotDef::new("body")]).unwrap().expect("body");
            let mail =
                stage.app.world_mut().spawn((atglyph_bevy::Item, Name::new("chain mail"), atglyph_bevy::Armor(DiceRoll::flat(5)), atglyph_bevy::Unknown)).id();
            let mut worn = atglyph_bevy::Equipped(atglyph_rules::Equipment::with_slot_count(1));
            worn.equip(mail, &atglyph_rules::EquipShape::in_slot(body)).expect("the slot exists");
            let player = stage.player;
            stage.app.world_mut().entity_mut(player).insert(worn);
            stage.tick();
            let rows = stage.rows().join("\n");
            assert!(rows.contains("armor 5?"), "{rect:?}: {rows}");
        }
    }

    /// Armor with dice in it is read as its average, marked as one with a
    /// tilde, `armor ~7` for a hide of 1d4 under mail of 1d8; armor that is
    /// all flat reads as the number it is, as it always has.
    #[test]
    fn rolled_armor_reads_as_its_average_with_a_tilde_and_flat_armor_as_its_number() {
        for rect in [GridRect::new(0, 0, 60, 1), GridRect::new(0, 0, 24, 6)] {
            let mut stage = Stage::new(VitalsPanel::new(rect).bars(6)).screen(60, 6);
            let body = atglyph_rules::Registry::from_defs(vec![atglyph_rules::SlotDef::new("body")]).unwrap().expect("body");
            let mail = stage.app.world_mut().spawn((atglyph_bevy::Item, Name::new("mail"), atglyph_bevy::Armor(DiceRoll::new(1, 8)))).id();
            let mut worn = atglyph_bevy::Equipped(atglyph_rules::Equipment::with_slot_count(1));
            worn.equip(mail, &atglyph_rules::EquipShape::in_slot(body)).expect("the slot exists");
            let player = stage.player;
            stage.app.world_mut().entity_mut(player).insert((worn, atglyph_bevy::Armor(DiceRoll::new(1, 4))));
            stage.tick();
            let rows = stage.rows().join("\n");
            assert!(rows.contains("armor ~7"), "{rect:?}: {rows}");

            stage.app.world_mut().entity_mut(mail).insert(atglyph_bevy::Armor(DiceRoll::flat(5)));
            stage.app.world_mut().entity_mut(player).insert(atglyph_bevy::Armor(DiceRoll::flat(2)));
            stage.tick();
            let rows = stage.rows().join("\n");
            assert!(rows.contains("armor 7") && !rows.contains('~'), "{rect:?}: {rows}");
        }
    }

    /// The reading is on a tall panel as well as a one-row strip: a game
    /// with a seven-row rail lost the gauge there while the strip had it
    /// all along.
    #[test]
    fn a_tall_panel_shows_the_noise_reading_on_a_line_of_its_own() {
        let rules = atglyph_bevy::NoiseRules {
            step: 0,
            strike: 0,
            door: 0,
            landing: 0,
            door_muffle: atglyph_rules::ai::Muffle::Steps(0),
            asleep_pct: 100,
            wake_pct: 100,
        };
        let panel = VitalsPanel::new(GridRect::new(0, 0, 40, 7)).heading("Vitals").noise("noise", 1000);
        let mut stage = Stage::new((panel, atglyph_bevy::NoisePlugin::new(rules))).screen(40, 10);
        let player = stage.player;
        stage.app.world_mut().entity_mut(player).insert(atglyph_bevy::Hearing(atglyph_rules::HearingStats { threshold: 0, memory: 6, reach_pct: 100 }));
        stage.tick();
        assert!(stage.rows().iter().any(|r| r.starts_with("noise")), "a line of its own: {:?}", stage.rows());

        let sound = stage.app.world_mut().resource_mut::<atglyph_bevy::Sounds>().declare("clatter");
        stage.app.world_mut().write_message(atglyph_bevy::MakeNoise { at: stage.at.offset(2, 0), loudness: 10, sound, maker: None });
        stage.tick();
        let row = stage.rows().into_iter().find(|r| r.starts_with("noise")).expect("the reading");
        assert!(row.contains('\u{2588}'), "and it fills as something is heard: {row:?}");
    }

    /// How loud it is where the commando stands, beside being seen: the
    /// two are the same question asked of two senses.
    #[test]
    fn a_player_with_ears_is_told_how_loud_it_is_where_they_stand() {
        let rules = atglyph_bevy::NoiseRules {
            step: 0,
            strike: 0,
            door: 0,
            landing: 0,
            door_muffle: atglyph_rules::ai::Muffle::Steps(0),
            asleep_pct: 100,
            wake_pct: 100,
        };
        let panel = VitalsPanel::new(GridRect::new(0, 0, 64, 1)).noise("noise", 1000);
        let mut stage = Stage::new((panel, atglyph_bevy::NoisePlugin::new(rules))).screen(64, 3);
        let player = stage.player;
        stage.app.world_mut().entity_mut(player).insert(atglyph_bevy::Hearing(atglyph_rules::HearingStats { threshold: 0, memory: 6, reach_pct: 100 }));
        stage.tick();
        assert!(stage.rows()[0].contains("noise"), "the gauge is there on a quiet turn: {:?}", stage.rows()[0]);

        let sound = stage.app.world_mut().resource_mut::<atglyph_bevy::Sounds>().declare("clatter");
        stage.app.world_mut().write_message(atglyph_bevy::MakeNoise { at: stage.at.offset(2, 0), loudness: 10, sound, maker: None });
        stage.tick();
        let row = stage.rows()[0].clone();
        assert!(row.contains('\u{2588}'), "and fills as something is heard: {row:?}");

        // A game that wants no reading at all says so by naming it nothing.
        let quiet = VitalsPanel::new(GridRect::new(0, 0, 64, 1)).noise("", 1000);
        let mut without = Stage::new((quiet, atglyph_bevy::NoisePlugin::new(rules))).screen(64, 3);
        let deaf = without.player;
        without.app.world_mut().entity_mut(deaf).insert(atglyph_bevy::Hearing(atglyph_rules::HearingStats { threshold: 0, memory: 6, reach_pct: 100 }));
        without.tick();
        assert!(!without.rows()[0].contains("noise"), "{:?}", without.rows()[0]);
    }

    #[test]
    fn a_player_that_can_hide_is_told_whether_it_has_been_seen() {
        // Stealth is decided in the minds' pass, so it needs the minds.
        let mut stage =
            Stage::new((VitalsPanel::new(GridRect::new(0, 0, 24, 8)), atglyph_bevy::MindsPlugin, atglyph_bevy::StealthPlugin::per_observer())).screen(24, 8);
        let player = stage.player;
        stage.app.world_mut().entity_mut(player).insert(atglyph_bevy::Stealth::default());
        stage.tick();
        assert!(stage.rows().contains(&"hidden".to_string()), "nothing has noticed it: {:?}", stage.rows());

        let guard = stage.actor("guard", 'g', 2, 0);
        stage.app.world_mut().entity_mut(guard).insert(atglyph_bevy::Notice::default());
        let at = stage.at;
        stage.app.world_mut().get_mut::<atglyph_bevy::Aware>(guard).unwrap().0.insert(player, atglyph_rules::Awareness::Alert { at, stale_turns: 0 });
        stage.tick();
        assert!(stage.rows().contains(&"seen".to_string()), "a guard has: {:?}", stage.rows());
    }

    #[test]
    fn the_band_the_player_stands_in_is_named_beside_whether_it_has_been_seen() {
        let mut stage = Stage::new((
            VitalsPanel::new(GridRect::new(0, 0, 24, 8)),
            atglyph_bevy::MindsPlugin,
            atglyph_bevy::StealthPlugin::per_observer(),
            atglyph_bevy::LightingPlugin,
        ))
        .screen(24, 8);
        let player = stage.player;
        stage.app.world_mut().entity_mut(player).insert(atglyph_bevy::Stealth::default());
        stage.app.world_mut().resource_mut::<atglyph_bevy::Lighting>().ambient = atglyph_grid::Light::white(40);
        stage.tick();
        stage.tick();
        assert!(stage.rows().contains(&"hidden  dim".to_string()), "{:?}", stage.rows());
    }

    #[test]
    fn a_player_that_cannot_hide_is_still_told_its_exposure() {
        let mut stage = Stage::new((VitalsPanel::new(GridRect::new(0, 0, 24, 8)), atglyph_bevy::LightingPlugin)).screen(24, 8);
        stage.app.world_mut().resource_mut::<atglyph_bevy::Lighting>().ambient = atglyph_grid::Light::white(200);
        stage.tick();
        stage.tick();
        assert!(stage.rows().contains(&"lit".to_string()), "{:?}", stage.rows());
    }

    #[test]
    fn a_facet_a_game_pushed_is_drawn_in_the_tone_it_asked_for() {
        let mut stage = Stage::new(VitalsPanel::new(GridRect::new(0, 0, 24, 6))).screen(24, 6);
        stage.app.add_systems(
            Update,
            (|mut view: ResMut<VitalsView>| {
                view.facets.push(crate::Facet::new("here", "here: rum [g]").toned(crate::Tones::NOTICE));
            })
            .in_set(crate::ViewSet::Annotate),
        );
        stage.tick();
        let rows = stage.rows();
        assert_eq!(rows[3], "here: rum [g]", "after the engine's own readings: {rows:?}");
        let cell = stage.app.world().resource::<atglyph_render::Terminal>().get(0, 3).unwrap();
        let palette = stage.app.world().resource::<Palette>();
        assert_eq!(cell.fg, palette.get(crate::Tones::NOTICE), "in the tone the game asked for");
    }

    /// With the badges last, a facet a game pushes every turn keeps its
    /// row whether or not a badge is showing, and the badges come under
    /// it; by default they come over it, pushing it down a row.
    #[test]
    fn badges_last_keep_a_games_facets_on_their_rows_as_a_badge_comes_and_goes() {
        let rows_of = |panel: VitalsPanel, badged: bool| {
            let mut stage = Stage::new(panel).screen(24, 6);
            stage.app.add_systems(
                Update,
                (move |mut view: ResMut<VitalsView>| {
                    if badged {
                        view.badges.push(crate::Facet::new("badge", "v").toned(crate::Tones::NOTICE));
                    }
                    view.facets.push(crate::Facet::new("here", "gold 50"));
                })
                .in_set(crate::ViewSet::Annotate),
            );
            stage.tick();
            stage.rows()
        };
        let rect = GridRect::new(0, 0, 24, 6);
        let (bare, badged) = (rows_of(VitalsPanel::new(rect).badges_last(), false), rows_of(VitalsPanel::new(rect).badges_last(), true));
        let row = |rows: &[String], text: &str| rows.iter().position(|r| r == text);
        assert_eq!(row(&bare, "gold 50"), row(&badged, "gold 50"), "the facet's row is its own: {bare:?} {badged:?}");
        assert_eq!(row(&badged, "v"), row(&badged, "gold 50").map(|r| r + 1), "and the badges under it: {badged:?}");
        let first = rows_of(VitalsPanel::new(rect), true);
        assert_eq!(row(&first, "gold 50"), row(&first, "v").map(|r| r + 1), "by default the badges come first: {first:?}");
    }

    /// A game's annotate system pushing a second bar, the way the view's
    /// docs invite it to.
    fn with_bar(stage: &mut Stage, label: &'static str, value: i32, max: i32) {
        stage.app.add_systems(
            Update,
            (move |mut view: ResMut<VitalsView>| {
                view.bars.push(crate::view::Bar::new(label, value, max, crate::Tones::NOTICE));
            })
            .in_set(crate::ViewSet::Annotate),
        );
        stage.tick();
    }

    /// A bar a game pushed is drawn on a one-row strip, after health and
    /// before everything else, rather than silently dropped.
    #[test]
    fn a_second_bar_on_a_one_row_strip_is_drawn_after_health() {
        let mut stage = Stage::new(VitalsPanel::new(GridRect::new(0, 0, 80, 1)).bars(6).hints("[q]uit")).screen(80, 3);
        with_bar(&mut stage, "mana", 12, 40);
        let row = stage.row(0);
        let health = row.find("health 30/30").expect("health first");
        let mana = row.find("mana 12/40").unwrap_or_else(|| panic!("the second bar is drawn: {row:?}"));
        let armor = row.find("armor 0").unwrap_or_else(|| panic!("armor still fits: {row:?}"));
        assert!(health < mana && mana < armor, "bars in order, then the rest: {row:?}");
        assert!(row.matches('\u{2588}').count() >= 2, "both bars have their gauge: {row:?}");
        assert!(row.ends_with("[q]uit"), "hints still last: {row:?}");
    }

    /// Bars follow the rule facets already follow on one row: drawn in
    /// order until the next would not fit, then nothing more, and never a
    /// half-drawn one or one printed over the hints.
    #[test]
    fn a_bar_that_does_not_fit_stops_the_line_rather_than_overlapping_it() {
        let mut stage = Stage::new(VitalsPanel::new(GridRect::new(0, 0, 40, 1)).bars(6).hints("[q]uit")).screen(40, 3);
        with_bar(&mut stage, "stamina", 9, 30);
        let row = stage.row(0);
        assert!(row.starts_with("health 30/30"), "{row:?}");
        assert!(!row.contains("stamina"), "no room, so not drawn at all: {row:?}");
        assert!(!row.contains("armor"), "and nothing after it jumps the queue: {row:?}");
        assert!(row.ends_with("[q]uit"), "{row:?}");
    }
}
