//! Flares: the map brightened round a cell for a moment.
//!
//! A game writes a [`Flare`] for what deserves a glance, a secret found
//! say, and the map view adds its colour over the cells it drew round it:
//! most at its centre, less with each cell out by straight-line distance,
//! nothing past its radius, and all of it fading with the time it has
//! left. Two flares on one cell add up, and a channel never goes past full.
//!
//! Only on cells the map drew as seen or remembered: a flare shows where
//! something happened, and a cell the player has never seen stays blank
//! rather than lighting up the shape of what is round it. It is drawn
//! after the map and over what stands on it, as light would land on both,
//! and before the particles, so a spark keeps its own colour over it.
//!
//! Timed by the clock rather than the turns, as the particles are, so it
//! plays out whether or not a turn passes, and forgotten once its time is
//! up or the map being read changes. It is the screen's alone: nothing
//! here writes [`Lighting`], so no rule sees by a flare.

use std::collections::BTreeMap;
use std::time::Duration;

use atglyph_bevy::prelude::*;
use atglyph_core::Point;
use atglyph_grid::Rgb;
use bevy::prelude::*;

use crate::map_view::MapView;
use crate::terminal::Terminal;

/// A flare being drawn: what was written, on which map, and when it began.
#[derive(Debug, Clone, Copy)]
struct Lit {
    flare: Flare,
    map: MapId,
    began: Duration,
}

impl Lit {
    /// How strongly it lights `p` at `now`, from nought to one: its share
    /// of the cell's distance short of one cell past its radius, so the
    /// last cell it reaches is still lit, times the share of its time left.
    fn strength(&self, p: Point, now: Duration) -> f32 {
        let Flare { at, radius, millis, .. } = self.flare;
        let age = now.saturating_sub(self.began).as_secs_f32() * 1000.0;
        let left = 1.0 - age / millis.max(1) as f32;
        let (dx, dy) = ((p.x - at.x) as f32, (p.y - at.y) as f32);
        let distance = (dx * dx + dy * dy).sqrt();
        if left <= 0.0 || distance > radius as f32 {
            return 0.0;
        }
        (1.0 - distance / (radius + 1) as f32) * left
    }

    /// Whether it has faded to nothing by `now`.
    fn spent(&self, now: Duration) -> bool {
        now.saturating_sub(self.began) >= Duration::from_millis(u64::from(self.flare.millis))
    }

    /// Every cell it can reach.
    fn reach(&self) -> impl Iterator<Item = Point> + use<> {
        let (at, r) = (self.flare.at, self.flare.radius.min(i32::MAX as u32) as i32);
        (-r..=r).flat_map(move |dy| (-r..=r).map(move |dx| at.offset(dx, dy)))
    }
}

/// The flares being drawn, oldest first.
#[derive(Resource, Debug, Default)]
pub(crate) struct Flares(Vec<Lit>);

impl Flares {
    /// What every flare on `map` adds to each cell it reaches at `now`.
    fn glow(&self, map: MapId, now: Duration) -> Glow {
        let mut glow = Glow::default();
        for lit in self.0.iter().filter(|l| l.map == map) {
            for p in lit.reach() {
                glow.add(p, lit.flare.color, lit.strength(p, now));
            }
        }
        glow
    }
}

/// Light added to the screen, cell by cell, in linear channels, summed:
/// lights add. A named look's light is composed otherwise, as the mockups
/// it was made from compose it, in `particles::look::light`.
#[derive(Debug, Default)]
struct Glow(BTreeMap<Point, [f32; 3]>);

impl Glow {
    /// Adds `share` of `color` to `p`; nothing for a share of nought or
    /// less, or no number at all.
    fn add(&mut self, p: Point, color: Rgb, share: f32) {
        if share.is_nan() || share <= 0.0 {
            return;
        }
        let c = Color::srgb_u8(color.r, color.g, color.b).to_linear();
        let g = self.0.entry(p).or_default();
        g[0] += c.red * share;
        g[1] += c.green * share;
        g[2] += c.blue * share;
    }

    /// Adds it to the glyph and background of every cell the map drew that
    /// `shown` lets through.
    fn draw(&self, terminal: &mut Terminal, view: &MapView, shown: impl Fn(Point) -> bool) {
        for (&p, &glow) in &self.0 {
            let Some(cell) = view.get(terminal, p).filter(|_| shown(p)) else { continue };
            // Through the view's own writes, so a tile wider than a cell keeps
            // its glyph centred across it.
            view.wash(terminal, p, lit_by(cell.bg, glow));
            view.put(terminal, p, cell.glyph, lit_by(cell.fg, glow));
        }
    }
}

#[cfg(test)]
impl std::ops::Index<&Point> for Glow {
    type Output = [f32; 3];

    fn index(&self, p: &Point) -> &[f32; 3] {
        &self.0[p]
    }
}

/// `c` with `glow` added to its linear channels, each at most full.
fn lit_by(c: Color, glow: [f32; 3]) -> Color {
    let l = c.to_linear();
    Color::linear_rgba((l.red + glow[0]).min(1.0), (l.green + glow[1]).min(1.0), (l.blue + glow[2]).min(1.0), l.alpha)
}

/// What a flare is drawn over: the view, the map being read, and what the
/// player sees and remembers of it.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Drawn<'w, 's> {
    time: Res<'w, Time>,
    view: Res<'w, MapView>,
    map: Res<'w, WorldMap>,
    knowledge: Res<'w, Knowledge>,
    player: Query<'w, 's, &'static Viewshed, With<Player>>,
}

/// Starts every flare written, forgets those spent or left on another
/// map, and adds what the rest give to the cells the map drew as seen or
/// remembered, glyph and background alike.
pub(crate) fn draw_flares(mut terminal: ResMut<Terminal>, mut flares: ResMut<Flares>, mut written: MessageReader<Flare>, drawn: Drawn) {
    let Drawn { time, view, map, knowledge, player } = &drawn;
    let (now, here) = (time.elapsed(), map.current());
    flares.0.extend(written.read().map(|&flare| Lit { flare, map: here, began: now }));
    flares.0.retain(|l| l.map == here && !l.spent(now));
    if flares.0.is_empty() {
        return;
    }
    let viewshed = player.single().ok();
    let shown = |p: Point| map.stack(p).is_some() && (viewshed.is_some_and(|v| v.can_see(p)) || knowledge.is_explored(p));
    flares.glow(here, now).draw(&mut terminal, view, shown);
}

#[cfg(test)]
mod tests {
    use super::*;
    use atglyph_bevy::components::RevealsMap;
    use atglyph_core::GridRect;
    use atglyph_grid::Rgb;

    use crate::map_view::{MapViewPlugin, TileAppearance};
    use crate::terminal::Cell;

    /// A player with ordinary sight on open ground, drawn on a terminal by
    /// a clock that moves ten milliseconds a frame, so a flare's time is
    /// counted in frames: the app and where the player stands.
    fn open_ground(lighting: bool) -> (App, Point, Entity) {
        let mut app = atglyph_bevy::testing::headless_app();
        app.add_plugins((FovPlugin, MapViewPlugin::new(GridRect::new(0, 0, 60, 30))));
        if lighting {
            app.add_plugins(LightingPlugin);
        }
        app.insert_resource(Terminal::new(60, 30, Vec2::ONE));
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(Duration::from_millis(10)));
        let start = atglyph_bevy::testing::ground(&mut app);
        let tiles = atglyph_grid::TileRegistry::standard();
        let mut look = TileAppearance::new();
        look.set(tiles.expect("wall"), Cell::new('#', Color::WHITE));
        look.set(tiles.expect("floor"), Cell::new('.', Color::srgb(0.3, 0.3, 0.3)).on(Color::srgb(0.1, 0.1, 0.1)));
        app.insert_resource(look);
        let player = app.world_mut().spawn((Actor, Player, Position(start), Viewshed::new(6), RevealsMap)).id();
        app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
        app.update();
        app.update();
        (app, start, player)
    }

    /// What the map draws at the world tile `p`.
    fn drawn_at(app: &App, p: Point) -> Cell {
        let view = *app.world().resource::<MapView>();
        view.get(app.world().resource::<Terminal>(), p).expect("on screen")
    }

    /// How bright a colour is: its linear channels summed.
    fn brightness(c: Color) -> f32 {
        let l = c.to_linear();
        l.red + l.green + l.blue
    }

    /// A grey flare dim enough that nothing it lights reaches full.
    fn grey(at: Point, millis: u32) -> Flare {
        Flare { at, color: Rgb::new(120, 120, 120), radius: 3, millis }
    }

    /// A flare lights its centre most and each cell out less, glyph and
    /// background, the last cell of its radius still a little, and leaves
    /// a cell past its radius as it was drawn.
    #[test]
    fn a_flare_brightens_the_cells_round_it_most_at_its_centre() {
        let (mut app, start, _) = open_ground(false);
        let centre = start.offset(1, 0);
        let cells = [centre, centre.offset(1, 0), centre.offset(0, -3), centre.offset(0, 4)];
        let before = cells.map(|p| drawn_at(&app, p));
        app.world_mut().write_message(grey(centre, 1000));
        app.update();
        let after = cells.map(|p| drawn_at(&app, p));
        let gain = |i: usize| brightness(after[i].bg) - brightness(before[i].bg);
        assert!(gain(0) > gain(1) && gain(1) > gain(2) && gain(2) > 0.0, "most at the centre, less each cell out: {:?}", [gain(0), gain(1), gain(2)]);
        assert!(brightness(after[0].fg) > brightness(before[0].fg), "its glyph lit with it");
        assert_eq!(after[0].glyph, before[0].glyph, "and still drawn");
        assert_eq!(after[3], before[3], "a cell past its radius is drawn as it was");
    }

    /// A cell the player has never seen is drawn blank under a flare as
    /// it is without one, while a seen cell beside the flare is lit.
    #[test]
    fn a_flare_lights_no_cell_the_player_has_never_seen() {
        let (mut app, start, _) = open_ground(false);
        let centre = start.offset(7, 0);
        let (seen, unknown) = (start.offset(5, 0), start.offset(9, 0));
        let before = (drawn_at(&app, seen), drawn_at(&app, unknown));
        app.world_mut().write_message(grey(centre, 1000));
        app.update();
        assert!(brightness(drawn_at(&app, seen).bg) > brightness(before.0.bg), "the seen cell is lit");
        assert_eq!(drawn_at(&app, unknown), before.1, "the unknown one stays blank");
    }

    /// A flare fades with the time it has left, and once its time is up
    /// the map is drawn exactly as it was before it, and it is forgotten.
    #[test]
    fn a_flare_is_gone_after_its_time_and_leaves_the_map_as_it_was() {
        let (mut app, start, _) = open_ground(false);
        let screen = |app: &App| app.world().resource::<Terminal>().cells().to_vec();
        let (before, base) = (screen(&app), brightness(drawn_at(&app, start).bg));
        app.world_mut().write_message(grey(start, 150));
        app.update();
        let fresh = brightness(drawn_at(&app, start).bg);
        for _ in 0..7 {
            app.update();
        }
        let half = brightness(drawn_at(&app, start).bg);
        assert!(half < fresh && half > base, "fading: {half} after {fresh}, over {base}");
        for _ in 0..8 {
            app.update();
        }
        assert!(app.world().resource::<Flares>().0.is_empty(), "forgotten once its time is up");
        assert_eq!(screen(&app), before, "and the map as it was");
    }

    /// A flare is the screen's alone: the light the rules read is the same
    /// on every cell it brightens, even with a turn passing under it.
    #[test]
    fn a_flare_never_lights_a_cell_for_the_rules() {
        let (mut app, start, player) = open_ground(true);
        app.world_mut().resource_mut::<Lighting>().ambient = atglyph_grid::Light::white(60);
        app.update();
        let cells: Vec<Point> = (-3..=3).flat_map(|dy| (-3..=3).map(move |dx| start.offset(dx, dy))).collect();
        let light = |app: &App| cells.iter().map(|&p| app.world().resource::<Lighting>().at(p)).collect::<Vec<_>>();
        let (before, drawn) = (light(&app), drawn_at(&app, start));
        app.world_mut().write_message(Flare { at: start, color: Rgb::new(255, 255, 255), radius: 3, millis: 1000 });
        app.world_mut().write_message(Intent::new(player, Wait));
        app.update();
        app.update();
        assert!(brightness(drawn_at(&app, start).bg) > brightness(drawn.bg), "the flare is drawn");
        assert_eq!(light(&app), before, "and the rules see by the same light as before it");
    }

    /// Two flares on one cell add up, and a channel never goes past full,
    /// however many there are.
    #[test]
    fn flares_on_one_cell_add_up_and_never_past_full_brightness() {
        let at = Point::new(4, 4);
        let flare = |color: Rgb| Lit { flare: Flare { at, color, radius: 3, millis: 100 }, map: MapId::ZERO, began: Duration::ZERO };
        let one = Flares(vec![flare(Rgb::new(60, 60, 60))]).glow(MapId::ZERO, Duration::ZERO)[&at];
        let two = Flares(vec![flare(Rgb::new(60, 60, 60)), flare(Rgb::new(60, 60, 60))]).glow(MapId::ZERO, Duration::ZERO)[&at];
        assert!((two[0] - 2.0 * one[0]).abs() < 1e-6, "two add up: {one:?} and {two:?}");
        let many = Flares(vec![flare(Rgb::new(255, 255, 255)); 3]).glow(MapId::ZERO, Duration::ZERO)[&at];
        assert_eq!(lit_by(Color::srgb(0.5, 0.2, 0.9), many).to_linear(), Color::linear_rgb(1.0, 1.0, 1.0).to_linear(), "full, and no further");
    }
}
