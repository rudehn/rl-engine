//! What the look cursor is over, and how a fight with it would go.
//!
//! Drawn in [`PresentSet::Overlay`], over the map, because the cursor is a
//! modal and a modal covers what it is about. The cursor is drawn as
//! four ticks on the cells around the one it sits on, a dash either side
//! and a bar above and below, pulsing, so the cell itself shows what is
//! there, and the panel and the cursor never disagree about what is being
//! described. The ticks are ASCII because a browser build draws with
//! Bevy's built-in font alone, which has no arrows worth the name.
//!
//! A line runs from the player out to the cell looked at, its cells
//! pulsing outward as the aim's flight does, in a tone of the game's that
//! is none of the aim's, so looking never reads as aiming.
//!
//! The panel sits over the map, so it moves out of the way of what it
//! describes: when the cursor or a tick round it would fall under the
//! panel, the panel is drawn in its other place, the game's
//! [`InspectPanel::else_at`] or its rectangle mirrored top for bottom in
//! the map. It stays there until the cursor goes under it again rather
//! than going back as soon as it can, because a panel that swapped sides
//! on every step across the middle of the map would be read in two
//! places. A fresh look starts where the game put it.

use atglyph_bevy::PresentSet;
use atglyph_core::{GridRect, Point};
use atglyph_render::{MapView, Terminal};
use atglyph_rules::forecast::Outlook;
use bevy::prelude::*;

use crate::cursor::{CursorMap, CursorStyle};
use crate::modal::Modals;
use crate::panel::inventory::strike;
use crate::panel::nearby::relation_tone;
use crate::panel::target::pulsed;
use crate::panel::{bar, clear, clip, frame, hides, other_place, wrap};
use crate::tone::{Palette, ToneId, Tones};
use crate::view::inspect::inspect_modal;
use crate::view::{InspectView, InspectViewPlugin, WorkRow};

/// Where the inspect panel is drawn.
#[derive(Resource, Debug, Clone)]
pub(crate) struct InspectLayout {
    /// The terminal cells it occupies, border included.
    pub rect: GridRect,
    /// Where it goes while the cursor is under `rect`. `None` mirrors
    /// `rect` top for bottom within the map, which suits a panel along
    /// either edge; a game names a place when its panel is not there.
    pub elsewhere: Option<GridRect>,
    /// The title in the top border.
    pub title: String,
    /// The key hints in the bottom border.
    pub hints: String,
    /// What is shown when the cursor is over nothing.
    pub empty: String,
    /// How the cell the cursor sits on is marked. Four ASCII ticks round
    /// it by default, breathing, so the cell keeps its own glyph.
    pub cursor: CursorStyle,
    /// What someone at work on something is said to be doing: `{doing}`
    /// is the kind's word, `{target}` what it is working on, `{left}` the
    /// turns left counted ("4 turns", "1 turn") and `{n}` the bare number.
    /// The first letter is capitalised.
    pub working: String,
    /// The same, for work done to nothing in particular.
    pub working_alone: String,
    /// The line under the facets that counts those the rectangle has no
    /// room for, `{n}` standing for how many.
    pub more: String,
    /// What someone is said to wield, beside its name when the two fit on
    /// a row and wrapped onto the rows under it otherwise: `{what}` is each
    /// thing it wields, as a sentence names it, listed as a sentence lists
    /// them, `a club and a shield`, `a, b and c`.
    pub wielding: String,
    /// What else someone is said to wear, under where it stands, wrapped
    /// onto as many rows as it takes, `{what}` as for `wielding`.
    pub wearing: String,
    /// Whether the frame is drawn round what it holds rather than the
    /// whole rectangle, keeping the rectangle's edge nearer the screen's.
    pub fit: bool,
    /// The tone of the line from the player to the cell looked at, or
    /// `None` for no line.
    pub line: Option<ToneId>,
}

/// Draws [`InspectView`] and the cursor on the map.
///
/// Adds [`InspectViewPlugin`] if the game has not.
pub struct InspectPanel(InspectLayout);

impl InspectPanel {
    /// An inspect panel in `rect`.
    pub fn new(rect: GridRect) -> Self {
        Self(InspectLayout {
            rect,
            elsewhere: None,
            title: "Looking at".into(),
            hints: "move \u{2022} tab next \u{2022} esc close".into(),
            empty: "Nothing here.".into(),
            cursor: CursorStyle::ticks(),
            working: "{doing} the {target}, {left} left".into(),
            working_alone: "{doing}, {left} left".into(),
            more: "and {n} more".into(),
            wielding: "wielding {what}".into(),
            wearing: "wearing {what}".into(),
            fit: false,
            line: Some(Tones::MUTED),
        })
    }

    /// Sets how what someone wields and what else it wears are said, each
    /// with `{what}` for the things.
    pub fn gear(mut self, wielding: impl Into<String>, wearing: impl Into<String>) -> Self {
        self.0.wielding = wielding.into();
        self.0.wearing = wearing.into();
        self
    }

    /// Sets where the panel goes while the cursor is under its rectangle,
    /// in place of the mirror of it.
    pub fn else_at(mut self, rect: GridRect) -> Self {
        self.0.elsewhere = Some(rect);
        self
    }

    /// Sets how work is described: with a target, and without one.
    pub fn working(mut self, with_target: impl Into<String>, alone: impl Into<String>) -> Self {
        self.0.working = with_target.into();
        self.0.working_alone = alone.into();
        self
    }

    /// Sets the title in the top border.
    pub fn titled(mut self, title: impl Into<String>) -> Self {
        self.0.title = title.into();
        self
    }

    /// Sets how the cell being looked at is marked.
    pub fn cursor(mut self, style: CursorStyle) -> Self {
        self.0.cursor = style;
        self
    }

    /// Draws the frame round what it holds, no taller than its rectangle,
    /// keeping whichever of the rectangle's top and bottom edges is nearer
    /// the screen's: a panel for a monster with two lines says no more room
    /// than one with ten.
    pub fn fitted(mut self) -> Self {
        self.0.fit = true;
        self
    }

    /// Sets the tone of the line drawn from the player to the cell looked
    /// at, [`Tones::MUTED`] by default, or `None` for no line. Any tone but
    /// the aim's, so looking at something never reads as aiming at it.
    pub fn line(mut self, tone: Option<ToneId>) -> Self {
        self.0.line = tone;
        self
    }

    /// Sets the key hints in the bottom border.
    pub fn hints(mut self, hints: impl Into<String>) -> Self {
        self.0.hints = hints.into();
        self
    }

    /// Sets the line counting the facets left out for want of room, with
    /// `{n}` for how many.
    pub fn more(mut self, more: impl Into<String>) -> Self {
        self.0.more = more.into();
        self
    }

    /// Sets what is shown when the cursor is over nothing.
    pub fn empty(mut self, empty: impl Into<String>) -> Self {
        self.0.empty = empty.into();
        self
    }
}

impl Plugin for InspectPanel {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<InspectViewPlugin>() {
            app.add_plugins(InspectViewPlugin);
        }
        app.insert_resource(self.0.clone())
            .init_resource::<InspectPlacement>()
            .add_systems(Update, (place_inspect, draw_inspect).chain().in_set(PresentSet::Overlay));
    }
}

/// The tone an outlook reads in.
///
/// A game that wants a fifth colour for its worst tier declares a tone and
/// writes its own panel; this is the honest four-way reading of two blow
/// counts.
pub(crate) fn outlook_tone(outlook: Outlook) -> ToneId {
    match outlook {
        Outlook::Easy => Tones::GOOD,
        Outlook::Favorable => Tones::GOOD,
        Outlook::Even => Tones::NOTICE,
        Outlook::Grim => Tones::BAD,
        Outlook::Deadly => Tones::BAD,
    }
}

/// Where the inspect panel is drawn this frame: `None` while the look
/// cursor is down, and otherwise its rectangle or the place it moved to.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct InspectPlacement(pub Option<GridRect>);

/// Picks where the panel goes this frame, moving it off the cursor.
///
/// Without a [`MapView`] there is no cursor on screen to keep clear, so
/// the panel stays where the game put it.
pub(crate) fn place_inspect(
    layout: Res<InspectLayout>,
    view: Res<InspectView>,
    modals: Res<Modals>,
    map_view: Option<Res<MapView>>,
    mut placed: ResMut<InspectPlacement>,
) {
    if !modals.is_open(inspect_modal(&modals)) {
        placed.0 = None;
        return;
    }
    let Some(map_view) = map_view else {
        placed.0 = Some(layout.rect);
        return;
    };
    // Recomputed every frame rather than kept, so a map resized while the
    // panel is moved takes it to the new mirror.
    let elsewhere = other_place(layout.rect, layout.elsewhere, map_view.viewport);
    let moved = placed.0.is_some_and(|rect| rect != layout.rect);
    let (here, there) = if moved { (elsewhere, layout.rect) } else { (layout.rect, elsewhere) };
    let marked = marked(&map_view, view.cursor);
    let moved = moved != (hides(here, &marked) && !hides(there, &marked));
    placed.0 = Some(if moved { elsewhere } else { layout.rect });
}

/// One line saying what someone is working at, from a template.
pub(crate) fn working_line(template: &str, work: &WorkRow) -> String {
    let left = if work.left == 1 { "1 turn".to_string() } else { format!("{} {}", work.left, atglyph_core::noun::plural("turn")) };
    let line = template
        .replace("{doing}", &work.doing)
        .replace("{target}", work.target.as_deref().unwrap_or(""))
        .replace("{left}", &left)
        .replace("{n}", &work.left.to_string());
    let mut chars = line.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => line,
    }
}

/// Paints the line from the player, the cursor and the panel, while the
/// cursor is open.
pub(crate) fn draw_inspect(
    mut terminal: ResMut<Terminal>,
    layout: Res<InspectLayout>,
    placed: Res<InspectPlacement>,
    view: Res<InspectView>,
    palette: Res<Palette>,
    map: CursorMap,
    time: Res<Time>,
) {
    let Some(rect) = placed.0 else { return };
    let t = time.elapsed_secs();
    // The line from the player out to the cell looked at, on the aim's
    // pulse, under the mark so the ticks stay on top. Both ends are left
    // alone: the player keeps its own look and the cell its mark.
    if let (Some(tone), Some(from), Some(on_map)) = (layout.line, view.from, map.view()) {
        let cells: Vec<Point> = atglyph_core::geometry::line(from, view.cursor).collect();
        for (i, cell) in cells.iter().skip(1).take(cells.len().saturating_sub(2)).enumerate() {
            on_map.wash(&mut terminal, *cell, pulsed(tone, i, t, &palette));
        }
    }
    // However the game marks a cell it is pointing at, drawn where the
    // cursor is: one style, shared with the nearby rail's highlight and
    // the targeting cursor, so a player learns one mark.
    map.mark(&mut terminal, view.cursor, layout.cursor, &palette, t);

    if rect.width < 12 || rect.height < 4 {
        return;
    }
    let rect = if layout.fit { fitted(rect, &layout, &view, &palette, terminal.height()) } else { rect };
    clear(&mut terminal, rect, &palette);
    frame(&mut terminal, rect, &layout.title, &layout.hints, &palette);
    let inner = GridRect::new(rect.x + 2, rect.y + 1, rect.width - 4, rect.height - 2);
    paint(&mut *terminal, inner, &layout, &view, &palette);
}

/// `rect` cut to the rows its frame and what it holds take, keeping the
/// edge of it nearer the screen's: its bottom on the lower half of a screen
/// `screen` rows tall, its top on the upper.
fn fitted(rect: GridRect, layout: &InspectLayout, view: &InspectView, palette: &Palette, screen: i32) -> GridRect {
    let inner = GridRect::new(rect.x + 2, rect.y + 1, rect.width - 4, rect.height - 2);
    let used = paint(&mut Measure, inner, layout, view, palette) - inner.y;
    let height = (used + 2).clamp(4, rect.height);
    if rect.y + rect.height / 2 >= screen / 2 {
        GridRect::new(rect.x, rect.bottom() - height, rect.width, height)
    } else {
        GridRect::new(rect.x, rect.y, rect.width, height)
    }
}

/// Where the panel's lines go: the terminal, or nowhere, for a pass that
/// only counts the rows they take.
trait Paint {
    /// Writes `text` at `x`, `y`.
    fn print_on(&mut self, x: i32, y: i32, text: &str, fg: Color, bg: Color);
    /// A bar `width` cells long at `x`, `y`, filled to `fraction`.
    fn bar(&mut self, x: i32, y: i32, width: i32, fraction: f32, tone: ToneId, palette: &Palette);
}

impl Paint for Terminal {
    fn print_on(&mut self, x: i32, y: i32, text: &str, fg: Color, bg: Color) {
        Terminal::print_on(self, x, y, text, fg, bg);
    }

    fn bar(&mut self, x: i32, y: i32, width: i32, fraction: f32, tone: ToneId, palette: &Palette) {
        bar(self, x, y, width, fraction, tone, palette);
    }
}

/// A pass that draws nothing: what [`paint`] returns from it is the row
/// after the last it would have written.
struct Measure;

impl Paint for Measure {
    fn print_on(&mut self, _: i32, _: i32, _: &str, _: Color, _: Color) {}
    fn bar(&mut self, _: i32, _: i32, _: i32, _: f32, _: ToneId, _: &Palette) {}
}

/// Paints what the panel holds inside `inner`, and returns the row after
/// the last it wrote.
fn paint(out: &mut impl Paint, inner: GridRect, layout: &InspectLayout, view: &InspectView, palette: &Palette) -> i32 {
    let bg = palette.get(Tones::SURFACE);
    let width = inner.width.max(0) as usize;
    // The ground, always, so a burnt cell says what it burnt to.
    let mut ground = view.ground.clone();
    if view.burning {
        ground.push_str(", burning");
    }
    if let Some(gas) = &view.gas {
        ground.push_str(&format!(", in {gas}"));
    }
    let bottom = inner.bottom();
    let Some(subject) = &view.subject else {
        out.print_on(inner.x, inner.y, &clip(&layout.empty, width), palette.get(Tones::MUTED), bg);
        if !ground.is_empty() && inner.y + 1 < bottom {
            out.print_on(inner.x, inner.y + 1, &clip(&ground, width), palette.get(Tones::TEXT), bg);
            return inner.y + 2;
        }
        return inner.y + 1;
    };
    let mut y = inner.y;
    out.print_on(inner.x, y, &subject.glyph.ch.to_string(), subject.glyph.fg, bg);
    out.print_on(inner.x + 2, y, &clip(&subject.label, width.saturating_sub(2)), palette.get(relation_tone(subject.relation)), bg);
    // What it wields, beside its name when the two fit, and on the rows
    // under it otherwise, so neither is cut for the other.
    let said = |template: &str, things: &[String]| template.replace("{what}", &joined(things));
    let wields = (!view.wields.is_empty()).then(|| said(&layout.wielding, &view.wields));
    let beside = 2 + subject.label.chars().count();
    y += 1;
    match wields {
        Some(wields) if beside + 2 + wields.chars().count() <= width => {
            out.print_on(inner.x + beside as i32, y - 1, &format!(", {wields}"), palette.get(Tones::MUTED), bg);
        }
        Some(wields) => y = lines(out, inner, y, &wields, palette.get(Tones::MUTED), bg),
        None => {}
    }
    if let Some((hp, max)) = subject.health
        && y < inner.bottom()
    {
        let reading = format!("health {hp}/{max}");
        out.print_on(inner.x, y, &clip(&reading, width), palette.get(Tones::TEXT), bg);
        let x = inner.x + reading.chars().count() as i32 + 1;
        if x + 10 < inner.right() {
            out.bar(x, y, 10, subject.health_fraction(), crate::view::health_tone(hp, max), palette);
        }
        y += 1;
    }
    if y < inner.bottom() {
        out.print_on(inner.x, y, &clip(&whereabouts(subject.distance, &ground), width), palette.get(Tones::MUTED), bg);
        y += 1;
    }
    if !view.wears.is_empty() {
        y = lines(out, inner, y, &said(&layout.wearing, &view.wears), palette.get(Tones::MUTED), bg);
    }
    // What an item is worth, in the bag's own words.
    let numbers = view
        .blow
        .iter()
        .map(|blow| format!("blow {}", strike(blow)))
        .chain(view.shot.iter().map(|shot| format!("shoots {}", strike(shot))))
        .chain((view.armor != atglyph_core::DiceRoll::flat(0)).then(|| crate::panel::inventory::armor_said(view.armor)))
        .chain(view.blocks.map(|shield| format!("blocks {} a turn at {}%", shield.blocks, shield.chance.min(100))))
        .chain(view.attack_speed.map(|speed| format!("attack speed {speed}")));
    for line in numbers {
        if y >= inner.bottom() {
            break;
        }
        out.print_on(inner.x, y, &clip(&line, width), palette.get(Tones::TEXT), bg);
        y += 1;
    }
    // A thing not yet known is no more than its name here, as in the bag,
    // and what the game says it seems in place of the bare word.
    if view.unknown {
        let said: Vec<(&str, ToneId)> = match view.seems.as_slice() {
            [] => vec![("unknown", Tones::MUTED)],
            seems => seems.iter().map(|f| (f.text.as_str(), f.tone)).collect(),
        };
        for (text, tone) in said.into_iter().take((inner.bottom() - y).max(0) as usize) {
            out.print_on(inner.x, y, &clip(text, width), palette.get(tone), bg);
            y += 1;
        }
    }
    if let Some(work) = &subject.work
        && y < inner.bottom()
    {
        let template = if work.target.is_some() { &layout.working } else { &layout.working_alone };
        out.print_on(inner.x, y, &clip(&working_line(template, work), width), palette.get(Tones::NOTICE), bg);
        y += 1;
    }
    if let Some(duel) = view.duel
        && y + 1 < inner.bottom()
    {
        y += 1;
        out.print_on(inner.x, y, "outlook ", palette.get(Tones::TEXT), bg);
        out.print_on(inner.x + 8, y, duel.outlook.label(), palette.get(outlook_tone(duel.outlook)), bg);
        y += 1;
        if y < inner.bottom() {
            let turns = |t: Option<u32>| t.map(|t| t.to_string()).unwrap_or_else(|| "never".into());
            let reading = format!("you fell it in {}, it fells you in {}", turns(duel.turns_to_fell), turns(duel.turns_to_fall));
            out.print_on(inner.x, y, &clip(&reading, width), palette.get(Tones::MUTED), bg);
            y += 1;
        }
    }
    // The shield it holds raised, in the forecast's own plain words.
    if let Some((name, shield)) = &view.shield
        && y < inner.bottom()
    {
        let reading = format!("{name}: blocks {} a turn at {}%", shield.blocks, shield.chance.min(100));
        out.print_on(inner.x, y, &clip(&reading, width), palette.get(Tones::MUTED), bg);
        y += 1;
    }
    // The chance the player's own attack lands, and every line the model
    // gave for it, the same the targeting box prints.
    if let Some(odds) = &view.odds
        && y < inner.bottom()
    {
        let percent = odds.percent();
        out.print_on(inner.x, y, &clip(&format!("Chance to hit: {percent}%"), width), palette.get(crate::panel::odds_tone(percent)), bg);
        y += 1;
        for line in &odds.lines {
            if y >= inner.bottom() {
                break;
            }
            out.print_on(inner.x, y, &clip(&format!("  {:+} {}", line.value, line.label), width), palette.get(Tones::MUTED), bg);
            y += 1;
        }
    }
    // What a game says about it, each facet wrapped onto as many lines as
    // it takes: a monster's traits are sentences, and a clipped one reads
    // as a different trait. A facet is drawn whole or not at all, and what
    // is left out is counted on the last row rather than cut mid-word.
    let rows = (inner.bottom() - y).max(0) as usize;
    let shown = fitting(view.facets.iter().map(|f| wrap(&f.text, width).len()), rows);
    for facet in &view.facets[..shown] {
        for line in wrap(&facet.text, width) {
            out.print_on(inner.x, y, &line, palette.get(facet.tone), bg);
            y += 1;
        }
    }
    let left = view.facets.len() - shown;
    if left > 0 && y < inner.bottom() {
        out.print_on(inner.x, y, &clip(&layout.more.replace("{n}", &left.to_string()), width), palette.get(Tones::MUTED), bg);
        y += 1;
    }
    y
}

/// Things as a sentence lists them: `a cap`, `a cap and a jerkin`, and
/// `a cap, a jerkin and leggings` for three or more.
fn joined(things: &[String]) -> String {
    match things {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// Writes `text` wrapped onto as many rows from `y` as it takes, as far as
/// the bottom of `inner`, and returns the row after the last it wrote: what
/// someone wields and wears is a list that grows with what it gathers, and
/// a list cut short reads as the whole of it.
fn lines(out: &mut impl Paint, inner: GridRect, mut y: i32, text: &str, fg: Color, bg: Color) -> i32 {
    for line in wrap(text, inner.width.max(0) as usize) {
        if y >= inner.bottom() {
            break;
        }
        out.print_on(inner.x, y, &line, fg, bg);
        y += 1;
    }
    y
}

/// How many of a run of facets, each so many lines tall, are drawn whole
/// in `rows`: as many as fit, leaving a row for the line that counts the
/// rest whenever any are left out.
fn fitting(heights: impl ExactSizeIterator<Item = usize>, rows: usize) -> usize {
    let count = heights.len();
    let (mut shown, mut used) = (0, 0);
    for (i, h) in heights.enumerate() {
        let room = if i + 1 == count { rows } else { rows.saturating_sub(1) };
        if used + h > room {
            break;
        }
        shown += 1;
        used += h;
    }
    shown
}

/// The terminal cells the cursor must keep in sight: every cell of its own
/// tile and of the four beside it, where ticks go, which on a map of wide
/// tiles is more than each tile's first. A glowing cursor marks only its
/// own, but the tiles round it are what a player reads it against, so it
/// keeps them too.
fn marked(map: &MapView, cursor: Point) -> Vec<Point> {
    [(0, 0), (-1, 0), (1, 0), (0, -1), (0, 1)].into_iter().flat_map(|(dx, dy)| map.cells(cursor.offset(dx, dy))).collect()
}

/// How far off the thing under the cursor is, and what it stands on when
/// the ground has a name: `1 tile away`, `3 tiles away, on floor`, and
/// `here, on floor` for what lies where the player stands.
fn whereabouts(distance: i32, ground: &str) -> String {
    let away = match distance {
        0 => "here".to_string(),
        1 => "1 tile away".to_string(),
        _ => format!("{distance} tiles away"),
    };
    if ground.is_empty() { away } else { format!("{away}, on {ground}") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::CursorKeys;
    use crate::harness::Stage;

    /// A stage with the map drawn under the panel, so the pointers land on
    /// real cells.
    fn staged() -> Stage {
        Stage::new_with(InspectPanel::new(GridRect::new(0, 21, 40, 8)), |app| {
            app.add_plugins(atglyph_render::MapViewPlugin::new(GridRect::new(0, 0, 40, 20)));
        })
        .screen(40, 30)
    }

    fn glyph_at(stage: &Stage, world: Point) -> Option<char> {
        let map = stage.app.world().resource::<MapView>();
        let screen = map.to_screen(world)?;
        stage.app.world().resource::<Terminal>().get(screen.x, screen.y).map(|c| c.glyph)
    }

    /// The cell looked at keeps its own glyph; the four around it frame
    /// it in plain ASCII, on the pulse the clock says.
    #[test]
    fn the_cursor_is_four_ascii_ticks_around_the_cell_and_the_cell_keeps_its_glyph() {
        let mut stage = staged();
        stage.actor("crab", 'c', 2, 0);
        stage.tick();
        stage.press(CursorKeys::default().look);
        let at = stage.at.offset(2, 0);
        assert_eq!(glyph_at(&stage, at), Some('c'), "still the crab");
        assert_eq!(glyph_at(&stage, at.offset(-1, 0)), Some('-'), "a dash to the left");
        assert_eq!(glyph_at(&stage, at.offset(1, 0)), Some('-'), "and to the right");
        assert_eq!(glyph_at(&stage, at.offset(0, -1)), Some('|'), "a bar above");
        assert_eq!(glyph_at(&stage, at.offset(0, 1)), Some('|'), "and below");
        let t = stage.app.world().resource::<Time>().elapsed_secs();
        let palette = stage.app.world().resource::<Palette>();
        let expected = palette.get(Tones::SELECT).mix(&palette.get(Tones::TITLE), crate::cursor::pulse(t));
        let map = stage.app.world().resource::<MapView>();
        let screen = map.to_screen(at.offset(-1, 0)).unwrap();
        assert_eq!(stage.app.world().resource::<Terminal>().get(screen.x, screen.y).map(|c| c.fg), Some(expected), "on the pulse");
        assert!((0.0..=1.0).contains(&crate::cursor::pulse(0.37)));
    }

    /// On a map of tiles two cells wide the ticks stand on the four tiles
    /// round the cursor, each drawn across its tile as a tile's own glyph
    /// is, so they stand as far from the cell looked at on either side.
    #[test]
    fn on_a_map_of_wide_tiles_the_ticks_stand_centred_on_the_four_tiles_round_the_cursor() {
        let mut stage = Stage::new_with(InspectPanel::new(GridRect::new(0, 21, 40, 8)), |app| {
            app.add_plugins(atglyph_render::MapViewPlugin::new(GridRect::new(0, 0, 40, 20)).across(2));
        })
        .screen(40, 30);
        stage.actor("crab", 'c', 2, 0);
        stage.tick();
        stage.press(CursorKeys::default().look);
        let at = stage.at.offset(2, 0);
        let (view, terminal) = (stage.app.world().resource::<MapView>(), stage.app.world().resource::<Terminal>());
        for (dx, dy, glyph) in [(0, 0, 'c'), (-1, 0, '-'), (1, 0, '-'), (0, -1, '|'), (0, 1, '|')] {
            let first = view.to_screen(at.offset(dx, dy)).expect("on the map");
            let drawn = (terminal.get(first.x, first.y).map(|c| c.glyph), terminal.span(first.x, first.y));
            assert_eq!(drawn, (Some(glyph), Some(2)), "the tile ({dx}, {dy}) from the crab: {glyph:?} across both its cells");
        }
    }

    /// On a map of tiles two cells wide every cell of the tiles round the
    /// cursor is kept in sight: a panel covering only the second cell of
    /// the tile beside it moves off it, as one over the first would.
    #[test]
    fn on_a_map_of_wide_tiles_a_panel_over_half_of_a_tile_round_the_cursor_moves_off_it() {
        let mut stage = Stage::new_with(InspectPanel::new(GridRect::new(23, 5, 14, 10)).else_at(GridRect::new(23, 12, 14, 8)), |app| {
            app.add_plugins(atglyph_render::MapViewPlugin::new(GridRect::new(0, 0, 40, 20)).across(2));
        })
        .screen(40, 20);
        let east = stage.app.world().resource::<MapView>().cells(stage.at.offset(1, 0)).collect::<Vec<_>>();
        assert_eq!(east, [Point::new(22, 10), Point::new(23, 10)], "the tile east of the player, the second of its cells under the panel");
        stage.press(CursorKeys::default().look);
        assert_eq!(title_row(&stage), Some(12), "the panel is drawn in its other place");
    }

    /// The panel over the bottom of the map, where every game puts it.
    fn overlaid() -> Stage {
        Stage::new_with(InspectPanel::new(GridRect::new(1, 12, 30, 7)), |app| {
            app.add_plugins(atglyph_render::MapViewPlugin::new(GridRect::new(0, 0, 40, 20)));
        })
        .screen(40, 20)
    }

    fn title_row(stage: &Stage) -> Option<i32> {
        stage.rows().iter().position(|r| r.contains("Looking at")).map(|y| y as i32)
    }

    /// Something under the panel is looked at with the panel moved off it,
    /// so the cell and all four ticks show.
    #[test]
    fn looking_at_something_under_the_panel_moves_the_panel_to_the_other_side_of_the_map() {
        let mut stage = overlaid();
        stage.press(CursorKeys::default().look);
        assert_eq!(title_row(&stage), Some(12), "where the game put it, while the cursor is clear of it");
        stage.actor("crab", 'c', 0, 5);
        stage.tick();
        stage.press(CursorKeys::default().next);
        let at = stage.at.offset(0, 5);
        assert_eq!(glyph_at(&stage, at), Some('c'), "the crab shows");
        assert_eq!(glyph_at(&stage, at.offset(0, 1)), Some('|'), "and so does the tick below it");
        assert_eq!(title_row(&stage), Some(1), "mirrored top for bottom in the map");
    }

    /// The panel stays on the side it moved to until the cursor goes under
    /// it there, so it does not jump with every step across the middle.
    #[test]
    fn the_panel_stays_where_it_moved_to_until_the_cursor_goes_under_it_again() {
        let mut stage = overlaid();
        let crab = stage.actor("crab", 'c', 0, 5);
        stage.tick();
        stage.press(CursorKeys::default().look);
        stage.press(CursorKeys::default().next);
        assert_eq!(title_row(&stage), Some(1), "moved off the crab");
        stage.press(KeyCode::ArrowUp);
        stage.press(KeyCode::ArrowUp);
        stage.press(KeyCode::ArrowUp);
        assert_eq!(title_row(&stage), Some(1), "clear of the panel where it is now, so it stays");
        for _ in 0..6 {
            stage.press(KeyCode::ArrowUp);
        }
        assert_eq!(title_row(&stage), Some(12), "under it at the top, so back to the bottom");
        stage.press(CursorKeys::default().next);
        assert_eq!(title_row(&stage), Some(1), "back on the crab, so at the top");
        stage.press(CursorKeys::default().close);
        stage.app.world_mut().despawn(crab);
        stage.press(CursorKeys::default().look);
        assert_eq!(title_row(&stage), Some(12), "a fresh look on the player's own tile starts where the game put it");
    }

    /// A game that wants the panel somewhere other than the mirror says so.
    #[test]
    fn a_game_can_name_where_the_panel_goes_instead() {
        let mut stage = Stage::new_with(InspectPanel::new(GridRect::new(1, 12, 30, 7)).else_at(GridRect::new(8, 3, 30, 7)), |app| {
            app.add_plugins(atglyph_render::MapViewPlugin::new(GridRect::new(0, 0, 40, 20)));
        })
        .screen(40, 20);
        stage.actor("crab", 'c', 0, 5);
        stage.tick();
        stage.press(CursorKeys::default().look);
        stage.press(CursorKeys::default().next);
        assert_eq!(title_row(&stage), Some(3));
    }

    /// The ground is named whether or not something stands on it.
    #[test]
    fn the_chance_to_hit_and_what_shaped_it_are_printed_under_the_forecast() {
        let mut stage = Stage::new_with(InspectPanel::new(GridRect::new(0, 21, 40, 12)), |app| {
            app.add_plugins(atglyph_render::MapViewPlugin::new(GridRect::new(0, 0, 40, 20)));
            app.insert_resource(atglyph_bevy::HitRules(Box::new(atglyph_rules::Percent::new(5, 16, 30))));
        })
        .screen(40, 34);
        let (player, kind) = (stage.player, stage.kind);
        stage.app.world_mut().entity_mut(player).insert(atglyph_bevy::RangedAttack::new(kind, atglyph_core::DiceRoll::flat(2), 12).effective_to(3));
        stage.actor("droid", 'd', 5, 0);
        stage.tick();
        stage.press(CursorKeys::default().look);
        let rows: Vec<String> = stage.rows().iter().map(|r| r.trim_start_matches("\u{2502} ").trim_end_matches('\u{2502}').trim_end().to_string()).collect();
        assert!(rows.iter().any(|r| r == "Chance to hit: 90%"), "{rows:#?}");
        assert!(rows.iter().any(|r| r == "  -10 for range"), "{rows:#?}");
    }

    /// A creature holding a shield says which, and how it guards, in the
    /// forecast's plain voice.
    #[test]
    fn the_panel_names_a_creatures_shield() {
        let mut stage = Stage::new_with(InspectPanel::new(GridRect::new(0, 21, 40, 12)), |app| {
            app.add_plugins(atglyph_render::MapViewPlugin::new(GridRect::new(0, 0, 40, 20)));
        })
        .screen(40, 34);
        let guard = stage.actor("guard", 'g', 2, 0);
        let kite = stage
            .app
            .world_mut()
            .spawn((atglyph_bevy::Item, Name::new("kite shield"), atglyph_bevy::Shield(atglyph_rules::parts::ShieldDef { chance: 50, blocks: 2 })))
            .id();
        let mut worn = atglyph_bevy::Equipped(atglyph_rules::Equipment::with_slot_count(1));
        worn.equip(kite, &atglyph_rules::EquipShape::in_slot(atglyph_rules::SlotId::from_raw(0))).expect("the slot exists");
        stage.app.world_mut().entity_mut(guard).insert(worn);
        stage.tick();
        stage.press(CursorKeys::default().look);
        let rows: Vec<String> = stage.rows().iter().map(|r| r.trim_start_matches("\u{2502} ").trim_end_matches('\u{2502}').trim_end().to_string()).collect();
        assert!(rows.iter().any(|r| r == "kite shield: blocks 2 a turn at 50%"), "{rows:#?}");
    }

    #[test]
    fn the_panel_names_the_ground_under_the_cursor() {
        let mut stage = staged();
        stage.press(CursorKeys::default().look);
        assert_eq!(stage.row(22).trim_start_matches("\u{2502} ").trim_end_matches('\u{2502}').trim_end(), "Nothing here.");
        assert_eq!(stage.row(23).trim_start_matches("\u{2502} ").trim_end_matches('\u{2502}').trim_end(), "floor", "what the ground is called");
        stage.actor("crab", 'c', 2, 0);
        stage.tick();
        stage.press(CursorKeys::default().next);
        let rows = stage.rows();
        assert!(rows.iter().any(|r| r.contains("2 tiles away, on floor")), "{rows:#?}");
    }

    /// A thing not yet known under the cursor is named, placed and said
    /// to be unknown, and nothing more.
    #[test]
    fn a_thing_not_yet_known_is_said_to_be_unknown_under_where_it_lies() {
        let mut stage = staged();
        let vial = stage.thing("murky vial", '!', 2, 0);
        stage.app.world_mut().entity_mut(vial).insert(atglyph_bevy::Unknown);
        stage.tick();
        stage.press(CursorKeys::default().look);
        let inner = |y: i32| stage.row(y).trim_start_matches("\u{2502} ").trim_end_matches('\u{2502}').trim_end().to_string();
        assert_eq!([inner(22), inner(23), inner(24), inner(25)], ["! murky vial", "2 tiles away, on floor", "unknown", ""]);
    }

    /// An item says what it is worth under where it lies, in the bag's
    /// words.
    #[test]
    fn an_item_says_its_blow_and_its_armor_under_where_it_lies() {
        let mut stage = staged();
        let kind = stage.kind;
        let axe = stage.thing("axe", ')', 2, 0);
        stage.app.world_mut().entity_mut(axe).insert((atglyph_bevy::MeleeAttack::new(kind, atglyph_core::DiceRoll::new(2, 4)), atglyph_bevy::Armor::flat(1)));
        stage.tick();
        stage.press(CursorKeys::default().look);
        let inner = |y: i32| stage.row(y).trim_start_matches("\u{2502} ").trim_end_matches('\u{2502}').trim_end().to_string();
        let kind = stage.app.world().resource::<atglyph_bevy::Registries>().damage_kinds.name(kind).to_string();
        assert_eq!(
            [inner(22), inner(23), inner(24), inner(25)],
            [") axe".to_string(), "2 tiles away, on floor".into(), format!("blow 2d4 {kind}"), "armor +1".into()]
        );
        stage.app.world_mut().entity_mut(axe).insert(atglyph_bevy::Armor(atglyph_core::DiceRoll::new(1, 8)));
        stage.tick();
        let inner = |y: i32| stage.row(y).trim_start_matches("\u{2502} ").trim_end_matches('\u{2502}').trim_end().to_string();
        assert_eq!(inner(25), "armor 1d8", "armor with dice is said as its dice");
    }

    /// A stage looking at someone called `name` wielding an axe and wearing
    /// a cap, in a panel thirty wide, and the panel's first inner rows.
    fn looked_at_armed(name: &str) -> Vec<String> {
        looked_at_dressed(name, &["axe"], &["cap"])[..4].to_vec()
    }

    /// A stage looking at someone called `name` wielding each of `weapons`
    /// and wearing each of `worn`, a slot to each, in a panel thirty wide
    /// and ten tall, and the panel's eight inner rows.
    fn looked_at_dressed(name: &str, weapons: &[&str], worn: &[&str]) -> Vec<String> {
        let mut stage = Stage::new_with(InspectPanel::new(GridRect::new(0, 19, 30, 10)), |app| {
            app.add_plugins(atglyph_render::MapViewPlugin::new(GridRect::new(0, 0, 40, 18)));
        })
        .screen(40, 30);
        let kind = stage.kind;
        let orc = stage.actor(name, 'o', 2, 0);
        let slot = |i: usize| atglyph_rules::EquipShape::in_slot(atglyph_rules::SlotId::from_raw(i as u32));
        let w = stage.app.world_mut();
        let mut equipment = atglyph_rules::Equipment::with_slot_count(weapons.len() + worn.len());
        for (i, weapon) in weapons.iter().enumerate() {
            let melee = atglyph_bevy::MeleeAttack::new(kind, atglyph_core::DiceRoll::new(1, 6));
            let item = w.spawn((atglyph_bevy::Item, Name::new(weapon.to_string()), atglyph_bevy::Wearable(slot(i)), melee)).id();
            equipment.equip(item, &slot(i)).unwrap();
        }
        for (i, piece) in worn.iter().enumerate() {
            let at = slot(weapons.len() + i);
            let item = w.spawn((atglyph_bevy::Item, Name::new(piece.to_string()), atglyph_bevy::Wearable(at.clone()), atglyph_bevy::Armor::flat(1))).id();
            equipment.equip(item, &at).unwrap();
        }
        w.entity_mut(orc).insert(atglyph_bevy::Equipped(equipment));
        stage.tick();
        stage.press(CursorKeys::default().look);
        (20..28).map(|y| stage.row(y).trim_start_matches("\u{2502} ").trim_end_matches('\u{2502}').trim_end().to_string()).collect()
    }

    /// What someone wields is said beside its name, as a sentence would
    /// say it, and what else it wears on a line of its own under where it
    /// stands.
    #[test]
    fn the_panel_says_what_someone_wields_beside_its_name_and_what_it_wears_under_where_it_stands() {
        let rows = looked_at_armed("orc");
        assert_eq!(rows[0], "o orc, wielding an axe");
        assert!(rows[1].starts_with("health 10/10"), "{rows:#?}");
        assert_eq!(rows[2..4], ["2 tiles away, on floor".to_string(), "wearing a cap".into()]);
    }

    /// A name too long to share its row is never cut for what it wields:
    /// the weapon goes on the row under it, whole.
    #[test]
    fn what_someone_with_a_long_name_wields_goes_whole_on_the_row_under_its_name() {
        let rows = looked_at_armed("Grimsby the Unwashed");
        assert_eq!(rows[0..2], ["o Grimsby the Unwashed".to_string(), "wielding an axe".into()]);
        assert!(rows[2].starts_with("health 10/10"), "{rows:#?}");
    }

    /// Three things worn are listed as a sentence lists them and, too long
    /// for one row, go on as many rows as they take, never cut short: a
    /// gatherer's list grows with what it picks up.
    #[test]
    fn what_someone_wears_past_one_row_wraps_onto_the_rows_under_it_whole() {
        let rows = looked_at_dressed("orc", &["axe"], &["leather cap", "leather jerkin", "iron helm"]);
        assert_eq!(rows[2..5], ["2 tiles away, on floor".to_string(), "wearing a leather cap, a".into(), "leather jerkin and an iron".into()], "{rows:#?}");
        assert_eq!(rows[5], "helm", "{rows:#?}");
        assert!(rows.iter().all(|row| !row.contains('\u{2026}')), "nothing is clipped: {rows:#?}");
    }

    /// What someone wields too long to go beside its name wraps onto the
    /// rows under it in the same way, and what follows starts below it.
    #[test]
    fn what_someone_wields_past_one_row_wraps_onto_the_rows_under_its_name() {
        let rows = looked_at_dressed("Grimsby the Unwashed", &["notched axe", "rusty dagger"], &[]);
        assert_eq!(rows[0..3], ["o Grimsby the Unwashed".to_string(), "wielding a notched axe and".into(), "a rusty dagger".into()], "{rows:#?}");
        assert!(rows[3].starts_with("health 10/10"), "{rows:#?}");
    }

    /// Two things are joined by `and` alone, one is said by itself.
    #[test]
    fn two_things_are_listed_with_and_and_one_alone() {
        assert_eq!(joined(&["a cap".into(), "a jerkin".into()]), "a cap and a jerkin");
        assert_eq!(joined(&["a cap".into()]), "a cap");
        assert_eq!(joined(&["a".into(), "b".into(), "c".into(), "d".into()]), "a, b, c and d");
    }

    /// A shield lying on the floor says what it blocks and an attack speed
    /// what it leaves, as the bag would say of it once carried.
    #[test]
    fn a_shield_on_the_floor_says_what_it_blocks_and_its_attack_speed() {
        let mut stage = staged();
        let round = stage.thing("round shield", ')', 2, 0);
        stage
            .app
            .world_mut()
            .entity_mut(round)
            .insert((atglyph_bevy::Shield(atglyph_rules::parts::ShieldDef { chance: 50, blocks: 1 }), atglyph_bevy::AttackSpeed(95)));
        stage.tick();
        stage.press(CursorKeys::default().look);
        let inner = |y: i32| stage.row(y).trim_start_matches("\u{2502} ").trim_end_matches('\u{2502}').trim_end().to_string();
        assert_eq!(
            [inner(22), inner(23), inner(24), inner(25)],
            [") round shield".to_string(), "2 tiles away, on floor".into(), "blocks 1 a turn at 50%".into(), "attack speed 95".into()]
        );
    }

    /// A fitted panel draws its frame round what it holds, two facets
    /// under the crab's name and whereabouts, and no further, keeping the
    /// edge nearer the screen's: along the foot of the screen, its bottom.
    #[test]
    fn a_fitted_panel_draws_its_frame_round_what_it_holds() {
        const TWO: &[&str] = &["hunts in packs", "sees in the dark"];
        let mut stage = Stage::new_with(InspectPanel::new(GridRect::new(0, 21, 30, 12)).fitted(), |app| {
            app.add_plugins(atglyph_render::MapViewPlugin::new(GridRect::new(0, 0, 40, 20)));
        })
        .screen(40, 33);
        let annotate = move |mut view: ResMut<InspectView>| {
            if view.subject.is_some() {
                view.facets.extend(TWO.iter().map(|text| crate::Facet::new("trait", *text)));
            }
        };
        stage.app.add_systems(Update, annotate.in_set(crate::ViewSet::Annotate));
        stage.actor("crab", 'c', 2, 0);
        stage.tick();
        stage.press(CursorKeys::default().look);
        stage.press(CursorKeys::default().next);
        let rows: Vec<String> = (21..33).map(|y| stage.row(y)).collect();
        let top = rows.iter().position(|r| r.starts_with('\u{250c}')).expect("a top border");
        assert!(rows[11].starts_with('\u{2514}'), "the bottom edge kept: {rows:#?}");
        let inner: Vec<String> =
            rows[top + 1..11].iter().map(|r| r.trim_start_matches("\u{2502} ").trim_end_matches('\u{2502}').trim_end().to_string()).collect();
        assert_eq!(inner.last().map(String::as_str), Some("sees in the dark"), "the last facet on the last row inside: {inner:#?}");
        assert!(rows[..top].iter().all(|r| r.trim().is_empty() || !r.starts_with('\u{2502}')), "nothing of it above its frame: {rows:#?}");
    }

    /// On the upper half of a screen a fitted panel keeps its top edge, and
    /// the rows its rectangle held below what it says are left alone.
    #[test]
    fn a_fitted_panel_on_the_upper_half_keeps_its_top_edge() {
        const ONE: &[&str] = &["hunts in packs"];
        let mut stage = Stage::new_with(InspectPanel::new(GridRect::new(0, 21, 30, 12)).fitted(), |app| {
            app.add_plugins(atglyph_render::MapViewPlugin::new(GridRect::new(0, 0, 40, 20)));
        })
        .screen(40, 80);
        let annotate = move |mut view: ResMut<InspectView>| {
            if view.subject.is_some() {
                view.facets.extend(ONE.iter().map(|text| crate::Facet::new("trait", *text)));
            }
        };
        stage.app.add_systems(Update, annotate.in_set(crate::ViewSet::Annotate));
        stage.actor("crab", 'c', 2, 0);
        stage.tick();
        stage.press(CursorKeys::default().look);
        stage.press(CursorKeys::default().next);
        assert!(stage.row(21).starts_with('\u{250c}'), "the top edge kept: {:?}", stage.row(21));
        let bottom = (22..33).find(|y| stage.row(*y).starts_with('\u{2514}')).expect("a bottom border inside the rectangle");
        assert!(bottom < 32, "drawn round what it holds, not the whole rectangle");
        assert!((bottom + 1..33).all(|y| !stage.row(y).starts_with('\u{2502}')), "nothing of it under its frame");
    }

    /// A stage looking at a crab the game says `facets` about, in a panel
    /// `height` rows tall and thirty wide, and the panel's inner rows.
    fn looked_at_with(facets: &'static [&'static str], height: i32) -> (Stage, Vec<String>) {
        let mut stage = Stage::new_with(InspectPanel::new(GridRect::new(0, 21, 30, height)), |app| {
            app.add_plugins(atglyph_render::MapViewPlugin::new(GridRect::new(0, 0, 40, 20)));
        })
        .screen(40, 21 + height);
        let annotate = move |mut view: ResMut<InspectView>| {
            if view.subject.is_some() {
                view.facets.extend(facets.iter().map(|text| crate::Facet::new("trait", *text)));
            }
        };
        stage.app.add_systems(Update, annotate.in_set(crate::ViewSet::Annotate));
        stage.actor("crab", 'c', 2, 0);
        stage.tick();
        stage.press(CursorKeys::default().look);
        stage.press(CursorKeys::default().next);
        let inner = (22..20 + height).map(|y| stage.row(y).trim_start_matches("\u{2502} ").trim_end_matches('\u{2502}').trim_end().to_string()).collect();
        (stage, inner)
    }

    /// Six traits, each too long for one line: thirty wide holds a line of
    /// twenty-six inside the frame and its margins.
    const TRAITS: &[&str] = &[
        "hunts in packs and keeps near its kind",
        "sees in the dark as well as by day",
        "spits venom that lingers in the blood",
        "spins webs that hold whoever walks in",
        "flees when hurt and comes back healed",
        "never sleeps, and hears a pin drop",
    ];

    /// A monster with five traits needs them all: each wraps onto as many
    /// lines as it takes, on spaces, and what the rectangle has no room for
    /// is counted on a muted line of its own rather than cut off mid-word.
    #[test]
    fn five_long_facets_wrap_within_the_rectangle_and_a_sixth_says_more() {
        let (_, tall) = looked_at_with(TRAITS, 30);
        let first = tall.iter().position(|r| r.starts_with("hunts")).expect("the first trait is drawn");
        // Exactly the rows the header, five traits of two lines each and
        // the line saying more take.
        let height = first as i32 + 10 + 1 + 2;
        let (stage, rows) = looked_at_with(TRAITS, height);
        let traits = &rows[first..first + 10];
        for (i, text) in TRAITS[..5].iter().enumerate() {
            let lines = &traits[2 * i..2 * i + 2];
            assert!(lines.iter().all(|l| !l.is_empty() && l.chars().count() <= 26), "two lines inside the frame: {lines:?}");
            assert_eq!(lines.join(" "), *text, "the whole trait, broken on a space");
        }
        assert_eq!(rows[first + 10], "and 1 more", "the sixth, counted: {rows:#?}");
        assert_eq!(rows.len(), first + 11, "on the last row inside the frame");
        let palette = stage.app.world().resource::<Palette>().clone();
        let more_y = 22 + first as i32 + 10;
        assert_eq!(stage.app.world().resource::<Terminal>().get(2, more_y).map(|c| c.fg), Some(palette.get(Tones::MUTED)), "in the panel's muted tone");
        assert!(stage.row(more_y + 1).starts_with('\u{2514}'), "and the bottom border under it");

        let (_, roomy) = looked_at_with(TRAITS, height + 1);
        assert_eq!(roomy[first + 10..].join(" "), TRAITS[5], "with room for the sixth, it is drawn and nothing says more");
    }

    /// What the game says a thing not yet known seems is printed in place
    /// of the bare `unknown`, a line apiece in its own tone, with what else
    /// it added under it.
    #[test]
    fn what_a_game_says_a_thing_not_yet_known_seems_is_said_in_place_of_unknown() {
        let mut stage = staged();
        let vial = stage.thing("vial", '!', 2, 0);
        stage.app.world_mut().entity_mut(vial).insert(atglyph_bevy::Unknown);
        stage.app.add_systems(
            Update,
            (|mut view: ResMut<InspectView>| {
                view.seems.push(crate::Facet::new("seems", "strength not yet known").toned(Tones::BAD));
                view.facets.push(crate::Facet::new("holds", "holds a draught"));
            })
            .in_set(crate::ViewSet::Annotate),
        );
        stage.tick();
        stage.press(CursorKeys::default().look);
        let inner = |y: i32| stage.row(y).trim_start_matches("\u{2502} ").trim_end_matches('\u{2502}').trim_end().to_string();
        assert_eq!([inner(22), inner(23), inner(24), inner(25)], ["! vial", "2 tiles away, on floor", "strength not yet known", "holds a draught"]);
        let palette = stage.app.world().resource::<Palette>();
        assert_eq!(stage.app.world().resource::<Terminal>().get(2, 24).map(|c| c.fg), Some(palette.get(Tones::BAD)), "in its own tone");
    }

    /// The bar beside a looked-at monster's health reads in the tone the
    /// vitals, the nearby rail and the party rail give the same health, so
    /// a crab at a fifth is bad here as it is everywhere else.
    #[test]
    fn a_looked_at_monsters_health_bar_reads_in_the_tone_every_other_rail_gives_the_same_health() {
        let mut stage = staged();
        let palette = stage.app.world().resource::<Palette>().clone();
        let crab = stage.actor("crab", 'c', 2, 0);
        stage.tick();
        stage.press(CursorKeys::default().look);
        for (hp, tone) in [(10, Tones::GOOD), (5, Tones::NOTICE), (2, Tones::BAD)] {
            stage.app.world_mut().get_mut::<atglyph_bevy::Health>(crab).unwrap().current = hp;
            stage.tick();
            let reading = format!("health {hp}/10");
            let y = stage.rows().iter().position(|r| r.contains(&reading)).unwrap_or_else(|| panic!("{reading} drawn: {:#?}", stage.rows())) as i32;
            let terminal = stage.app.world().resource::<Terminal>();
            let filled = (0..40).find_map(|x| terminal.get(x, y).filter(|c| c.glyph == '\u{2588}')).expect("a filled bar cell");
            assert_eq!(filled.fg, palette.get(tone), "at {hp} of 10");
        }
    }

    #[test]
    fn one_tile_off_is_one_tile_and_any_other_distance_is_tiles() {
        assert_eq!(whereabouts(1, "deck"), "1 tile away, on deck");
        assert_eq!(whereabouts(2, ""), "2 tiles away");
    }

    /// What lies where the player stands, the stairs they arrived by or
    /// what they dropped, is here, not nought tiles away.
    #[test]
    fn something_underfoot_is_here() {
        assert_eq!(whereabouts(0, "ash"), "here, on ash");
        assert_eq!(whereabouts(0, ""), "here");
    }

    #[test]
    fn the_working_line_reads_as_a_sentence_and_counts_turns_right() {
        let work = |target: Option<&str>, left| crate::view::WorkRow { doing: "mending".into(), target: target.map(String::from), left };
        let layout = InspectPanel::new(GridRect::new(0, 0, 30, 12)).0;
        assert_eq!(working_line(&layout.working, &work(Some("rag doll"), 4)), "Mending the rag doll, 4 turns left");
        assert_eq!(working_line(&layout.working, &work(Some("rag doll"), 1)), "Mending the rag doll, 1 turn left");
        assert_eq!(working_line(&layout.working_alone, &work(None, 2)), "Mending, 2 turns left");
        assert_eq!(working_line("{doing}: {n} cycles", &work(None, 2)), "Mending: 2 cycles", "a game's own template, with the bare number");
    }

    fn bg_at(stage: &Stage, world: Point) -> Option<Color> {
        let map = stage.app.world().resource::<MapView>();
        let screen = map.to_screen(world)?;
        stage.app.world().resource::<Terminal>().get(screen.x, screen.y).map(|c| c.bg)
    }

    /// The colour the `index`th cell of the look line was painted on the
    /// last frame, from the clock the panel read.
    fn lined(stage: &Stage, index: usize) -> Color {
        let t = stage.app.world().resource::<Time>().elapsed_secs();
        crate::panel::target::pulsed(Tones::MUTED, index, t, stage.app.world().resource::<Palette>())
    }

    /// The line runs from the player out to what is looked at, each cell on
    /// the aim's pulse in the line's tone, and neither end is tinted.
    #[test]
    fn the_look_line_pulses_from_the_player_to_the_cursor_and_leaves_both_ends() {
        let mut stage = staged();
        stage.actor("crab", 'c', 3, 0);
        stage.tick();
        let at = stage.at;
        let before: Vec<Option<Color>> = (0..=3).map(|dx| bg_at(&stage, at.offset(dx, 0))).collect();
        stage.press(CursorKeys::default().look);
        assert_eq!(stage.app.world().resource::<InspectView>().cursor, at.offset(3, 0), "the cursor is on the crab");
        assert_eq!(bg_at(&stage, at.offset(1, 0)), Some(lined(&stage, 0)), "the first cell out, on the pulse");
        assert_eq!(bg_at(&stage, at.offset(2, 0)), Some(lined(&stage, 1)), "the second, a step along it");
        assert_eq!(bg_at(&stage, at), before[0], "the player's own cell keeps its look");
        assert_eq!(bg_at(&stage, at.offset(3, 0)), before[3], "and so does the cell looked at");
    }

    /// With the cursor on the player's own cell there is no line.
    #[test]
    fn the_look_line_is_not_drawn_with_the_cursor_on_the_player() {
        let mut stage = staged();
        let at = stage.at;
        let round: Vec<Point> = (-1..=1).flat_map(|dy| (-1..=1).map(move |dx| at.offset(dx, dy))).collect();
        let before: Vec<Option<Color>> = round.iter().map(|p| bg_at(&stage, *p)).collect();
        stage.press(CursorKeys::default().look);
        assert_eq!(stage.app.world().resource::<InspectView>().cursor, at, "with nothing in sight the cursor starts on the player");
        let after: Vec<Option<Color>> = round.iter().map(|p| bg_at(&stage, *p)).collect();
        assert_eq!(after, before, "nothing round the player is tinted");
    }

    /// A game may turn the line off.
    #[test]
    fn a_game_may_turn_the_look_line_off() {
        let mut stage = Stage::new_with(InspectPanel::new(GridRect::new(0, 21, 40, 8)).line(None), |app| {
            app.add_plugins(atglyph_render::MapViewPlugin::new(GridRect::new(0, 0, 40, 20)));
        })
        .screen(40, 30);
        stage.actor("crab", 'c', 3, 0);
        stage.tick();
        let plain = bg_at(&stage, stage.at.offset(1, 0));
        stage.press(CursorKeys::default().look);
        assert_eq!(bg_at(&stage, stage.at.offset(1, 0)), plain, "no line");
    }

    /// The line is cut where the map's viewport ends, and the panel drawn
    /// over the map covers it.
    #[test]
    fn the_look_line_stops_at_the_viewport_and_under_the_panel() {
        let mut stage = overlaid();
        stage.press(CursorKeys::default().look);
        // Down past the panel's top, so the line runs under the panel, and
        // on past the map's foot.
        for _ in 0..30 {
            stage.press(KeyCode::ArrowDown);
        }
        let cursor = stage.app.world().resource::<InspectView>().cursor;
        assert!(cursor.y > stage.at.y + 3, "the cursor went down: {cursor:?}");
        let palette = stage.app.world().resource::<Palette>().clone();
        let rows = stage.rows();
        let panel = (0..rows.len() as i32).find(|y| rows[*y as usize].contains("Looking at")).expect("the panel is up");
        let under =
            stage.app.world().resource::<Terminal>().get(stage.app.world().resource::<MapView>().to_screen(stage.at).unwrap().x, panel + 1).map(|c| c.bg);
        assert_eq!(under, Some(palette.get(Tones::SURFACE)), "the panel covers the line where it crosses it");
    }
}
