//! Benchmarks on the frame, as `atglyph-bevy`'s are on the turn.
//!
//! A turn is what the loop costs; a frame is what the window costs, and
//! they are different questions. A frame recasts the light, recasts every
//! stale viewshed, refills every view and repaints every cell, and none of
//! that had a number before this file. The three claims it exists to
//! settle, all of them read off the code in `docs/TODO.md` rather than off
//! a profile:
//!
//! - a moving light marks every viewshed in the world stale, so one actor
//!   carrying a torch costs every other actor a shadowcast;
//! - the collectors of screens nobody has open run anyway;
//! - the terminal's cost is the cells that changed.
//!
//! Headless, with a real `Terminal` that nothing flushes to a window:
//! `flush_terminal` is Bevy's own sprite and text work and is not what
//! these measure. What they measure is everything up to it.

use atglyph_bevy::prelude::*;
use atglyph_core::GridRect;
use atglyph_grid::{Light, Rgb};
use atglyph_render::{Glyph, MapViewPlugin, Terminal};
use atglyph_ui::{LogPanel, NearbyPanel, UiPlugin, VitalsPanel};
use bevy::prelude::*;
use criterion::{BenchmarkId, Criterion, black_box, criterion_group, criterion_main};

/// How the screen is cut up, the way a game cuts it.
const SCREEN: GridRect = GridRect { x: 0, y: 0, width: 100, height: 40 };

/// What goes in the app besides the engine: none, the panels a game always
/// shows, or those plus the screens a game opens now and then.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Panels {
    /// The map alone, so a frame is the loops and the drawing and no views.
    None,
    /// The rail a game always has up: vitals, nearby, log.
    Always,
    /// Those, plus the four screen-backed views whose collectors run
    /// whether or not their screen is open.
    WithScreens,
}

/// An app drawing a frame, with `crowd` actors standing in the player's
/// sight, lit or not.
fn drawing(crowd: usize, lit: bool, panels: Panels) -> (App, Entity) {
    drawing_spread(crowd, lit, panels, false)
}

/// The same, with `spread` scattering the crowd across the window instead
/// of huddling it around the player.
///
/// Both are worth measuring and they answer different questions. A huddle
/// is a fight, where every actor is inside the player's lamp anyway; a
/// spread is a level, where most actors are nowhere near it. What a bound
/// on the light's invalidation can save is exactly the difference.
fn drawing_spread(crowd: usize, lit: bool, panels: Panels, spread: bool) -> (App, Entity) {
    let mut app = atglyph_bevy::testing::headless_app();
    app.add_plugins((atglyph_bevy::fov::FovPlugin, atglyph_bevy::combat::CombatPlugin, atglyph_bevy::minds::MindsPlugin, atglyph_bevy::items::ItemsPlugin));
    if lit {
        app.add_plugins(atglyph_bevy::lighting::LightingPlugin);
    }
    app.add_plugins((UiPlugin, MapViewPlugin::new(SCREEN)));
    match panels {
        Panels::None => {}
        Panels::Always => {
            app.add_plugins((
                VitalsPanel::new(GridRect::new(0, 0, 100, 1)),
                NearbyPanel::new(GridRect::new(76, 1, 24, 30)),
                LogPanel::new(GridRect::new(0, 35, 76, 5)),
            ));
        }
        Panels::WithScreens => {
            app.add_plugins((
                VitalsPanel::new(GridRect::new(0, 0, 100, 1)),
                NearbyPanel::new(GridRect::new(76, 1, 24, 30)),
                LogPanel::new(GridRect::new(0, 35, 76, 5)),
            ));
            app.add_plugins((
                atglyph_ui::panel::InventoryPanel::new(GridRect::new(50, 5, 30, 30), GridRect::new(20, 5, 30, 30)),
                atglyph_ui::panel::SheetPanel::new(GridRect::new(20, 5, 60, 30)),
                atglyph_ui::panel::AbilityPanel::new(GridRect::new(20, 5, 60, 30)),
                atglyph_ui::panel::InspectPanel::new(GridRect::new(20, 5, 60, 30)),
            ));
        }
    }
    app.insert_resource(Terminal::new(SCREEN.width, SCREEN.height, Vec2::ONE));

    let start = atglyph_bevy::testing::ground(&mut app);
    let sides = atglyph_bevy::testing::two_sides(&mut app);

    let mut player = app.world_mut().spawn((
        (Actor, Player, Blocks, Position(start), Viewshed::new(12), RevealsMap),
        (
            Health::full(1_000_000),
            Faction(sides.ours),
            MeleeAttack::new(sides.kind, atglyph_core::DiceRoll::flat(1)),
            Name::new("you"),
            Inventory::default(),
            Glyph::new('@', Color::WHITE).on_layer(10),
        ),
    ));
    if lit {
        // The torch the player carries: one dynamic source, moving with
        // whoever holds it, which is the case the claim is about.
        player.insert(atglyph_bevy::lighting::LightSource::new(200, 10, Rgb::new(255, 220, 160)));
    }
    let player = player.id();

    let brain = std::sync::Arc::new(atglyph_rules::Brain::new().then(atglyph_rules::ai::tactics::Hunt));
    let mut placed = 0;
    // Spread: a lattice over the window, so most of the crowd is well
    // outside the player's lamp. Huddled: rings from three cells out.
    let mut radius: i32 = if spread { 14 } else { 3 };
    let step = if spread { 3 } else { 1 };
    while placed < crowd {
        for dx in (-radius..=radius).step_by(step) {
            for dy in (-radius..=radius).step_by(step) {
                if placed >= crowd || (dx.abs() != radius && dy.abs() != radius) {
                    continue;
                }
                app.world_mut().spawn((
                    (Actor, Blocks, Position(start.offset(dx, dy)), Viewshed::new(10)),
                    (
                        Health::full(1_000),
                        Faction(sides.theirs),
                        Perception(10),
                        MeleeAttack::new(sides.kind, atglyph_core::DiceRoll::flat(1)),
                        Mind(brain.clone()),
                        Name::new("a droid"),
                        Glyph::new('d', Color::WHITE),
                    ),
                ));
                placed += 1;
            }
        }
        radius += step as i32;
    }

    if lit {
        app.world_mut().resource_mut::<atglyph_bevy::lighting::Lighting>().ambient = Light::DARK;
    }
    app.finish();
    app.cleanup();
    app.world_mut().resource_mut::<NextState<EngineState>>().set(EngineState::Playing);
    for _ in 0..8 {
        if app.world().get::<MyTurn>(player).is_some() {
            app.world_mut().write_message(Intent::new(player, Wait));
        }
        app.update();
    }
    (app, player)
}

/// A frame in which nothing moved: the player holds its turn and presses
/// nothing, so the loops do nothing and the frame is the drawing.
fn still_frame(app: &mut App) {
    app.update();
}

/// What a still frame costs, lit and unlit, as the crowd grows.
///
/// Lighting is opt-in, so the pair is the honest comparison: the
/// difference is what a game pays for turning it on at all, and how that
/// difference grows with the crowd is whether the invalidation is global.
fn still(c: &mut Criterion) {
    let mut group = c.benchmark_group("still_frame");
    for crowd in [8usize, 32, 64] {
        for lit in [false, true] {
            let name = if lit { "lit" } else { "unlit" };
            group.bench_with_input(BenchmarkId::new(name, crowd), &crowd, |b, &crowd| {
                let (mut app, _) = drawing(crowd, lit, Panels::Always);
                b.iter(|| still_frame(black_box(&mut app)));
            });
        }
    }
    group.finish();
}

/// A frame in which the light moved and nothing else did.
///
/// The claim `docs/TODO.md` made when this was written: `update_lighting` marks every
/// `Viewshed` in the world stale whenever the composed light changed, so
/// one actor carrying a torch one cell costs every other actor a
/// shadowcast on the next frame.
///
/// The player is moved by writing its `Position`, not by taking a turn, so
/// the turn loop does nothing and the frame is the light, the sight and
/// the drawing. Walking it through a real turn measured nothing at the
/// larger crowds: a player hemmed in by thirty-two hunters does not get to
/// step, and the frames were still frames.
fn relight(c: &mut Criterion) {
    let mut group = c.benchmark_group("light_moved_frame");
    for crowd in [8usize, 32, 64] {
        for lit in [false, true] {
            let name = if lit { "lit" } else { "unlit" };
            group.bench_with_input(BenchmarkId::new(name, crowd), &crowd, |b, &crowd| {
                let (mut app, player) = drawing(crowd, lit, Panels::Always);
                let home = app.world().get::<Position>(player).expect("the player stands somewhere").0;
                let mut east = true;
                b.iter(|| {
                    east = !east;
                    let to = if east { home.offset(1, 0) } else { home };
                    app.world_mut().get_mut::<Position>(player).expect("the player stands somewhere").0 = to;
                    app.update();
                });
            });
        }
    }
    group.finish();
}

/// What the collectors of unopened screens cost a frame.
///
/// Three apps drawing the same world: no views at all, the rail a game
/// always shows, and the rail plus four screens nobody has opened. The
/// last gap is the whole of what gating them on their screen could save.
fn collectors(c: &mut Criterion) {
    let mut group = c.benchmark_group("still_frame_by_panel");
    for panels in [Panels::None, Panels::Always, Panels::WithScreens] {
        let name = match panels {
            Panels::None => "map_only",
            Panels::Always => "rail",
            Panels::WithScreens => "rail_and_closed_screens",
        };
        group.bench_function(BenchmarkId::from_parameter(name), |b| {
            let (mut app, _) = drawing(32, false, panels);
            b.iter(|| still_frame(black_box(&mut app)));
        });
    }
    group.finish();
}

/// The same, with the crowd spread across the window rather than huddled
/// round the player: a level rather than a fight.
fn relight_spread(c: &mut Criterion) {
    let mut group = c.benchmark_group("light_moved_frame_spread");
    for crowd in [32usize, 64] {
        for lit in [false, true] {
            let name = if lit { "lit" } else { "unlit" };
            group.bench_with_input(BenchmarkId::new(name, crowd), &crowd, |b, &crowd| {
                let (mut app, player) = drawing_spread(crowd, lit, Panels::Always, true);
                let home = app.world().get::<Position>(player).expect("the player stands somewhere").0;
                let mut east = true;
                b.iter(|| {
                    east = !east;
                    let to = if east { home.offset(1, 0) } else { home };
                    app.world_mut().get_mut::<Position>(player).expect("the player stands somewhere").0 = to;
                    app.update();
                });
            });
        }
    }
    group.finish();
}

/// How many terminal cells actually change from one frame to the next.
///
/// Printed rather than timed, because the cost this decides lives in
/// Bevy's text pipeline and needs a window: `flush_terminal` writes one
/// `Text2d` per changed glyph, and each write is a text re-layout. The
/// instanced-renderer argument rests on this number and nobody had it.
///
/// Four readings: a still frame and a walking frame, each unlit and lit,
/// because the lit map gives every cell its own shade of its tile and is
/// the case the argument is really about.
fn cell_churn(c: &mut Criterion) {
    /// Cells that differ at all, and cells whose *glyph* differs.
    ///
    /// The split matters because `flush_terminal` only rewrites the
    /// `Text2d` string when the character changed, which is the expensive
    /// half; a colour-only change writes `TextColor` and lays out nothing.
    fn changed(a: &Terminal, b: &Terminal) -> (usize, usize) {
        let (mut any, mut glyphs) = (0, 0);
        for y in 0..a.height() {
            for x in 0..a.width() {
                let (before, after) = (a.get(x, y), b.get(x, y));
                if before != after {
                    any += 1;
                    if before.map(|c| c.glyph) != after.map(|c| c.glyph) {
                        glyphs += 1;
                    }
                }
            }
        }
        (any, glyphs)
    }

    for (lit, flicker, name) in [(false, false, "unlit"), (true, false, "lit_steady"), (true, true, "lit_flickering")] {
        let (mut app, player) = drawing(16, lit, Panels::Always);
        if flicker {
            // A torch, not a lamp: `flicker` becomes a `waver` channel the
            // renderer dips on a noise over the frame clock, so every lit
            // cell can change colour from one animation step to the next.
            app.world_mut().entity_mut(player).insert(atglyph_bevy::lighting::LightSource::new(200, 10, Rgb::new(255, 200, 120)).flickering(200));
        }
        // The animation clock is quantised to twelve steps a second and is
        // driven by the real clock, so a frame has to actually wait or
        // nothing ever wavers. Sleeping is the only honest way to make the
        // waver move; `Time::advance_by` is overwritten by `TimePlugin`.
        let step = std::time::Duration::from_millis(100);
        let cells = (SCREEN.width * SCREEN.height) as usize;
        let home = app.world().get::<Position>(player).expect("somewhere").0;

        // Still: two frames with nothing moved but the clock.
        std::thread::sleep(step);
        app.update();
        let before = app.world().resource::<Terminal>().clone();
        std::thread::sleep(step);
        app.update();
        let (still, still_glyphs) = changed(&before, app.world().resource::<Terminal>());

        // Walking: the player moved a cell, by hand, so the map scrolls or
        // the lamp moves without the loop's own noise.
        let mut walked = 0;
        let mut walked_glyphs = 0;
        let mut samples = 0;
        for i in 0..8 {
            let to = if i % 2 == 0 { home.offset(1, 0) } else { home };
            let before = app.world().resource::<Terminal>().clone();
            app.world_mut().get_mut::<Position>(player).expect("somewhere").0 = to;
            std::thread::sleep(step);
            app.update();
            let (any, glyphs) = changed(&before, app.world().resource::<Terminal>());
            walked += any;
            walked_glyphs += glyphs;
            samples += 1;
        }
        let (walking, walking_glyphs) = (walked / samples, walked_glyphs / samples);
        println!(
            "CELL CHURN {name}: {cells} cells | still: {still} changed ({:.1}%), {still_glyphs} of them a new glyph | stepping: {walking} changed ({:.1}%), {walking_glyphs} a new glyph",
            100.0 * still as f64 / cells as f64,
            100.0 * walking as f64 / cells as f64
        );
    }
    let _ = c;
}

criterion_group!(benches, cell_churn, still, relight, relight_spread, collectors);
criterion_main!(benches);
