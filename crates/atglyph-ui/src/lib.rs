//! Panels for a roguelike, that a game may take, restyle, or leave.
//!
//! Part of `atglyph`: a game depends on `atglyph` and reaches this crate as `atglyph::ui`.
//!
//! # How a panel is built here
//!
//! Every panel splits three ways, and the split is the whole point:
//!
//! | Layer | What it is | Where |
//! |---|---|---|
//! | **View** | a resource of plain data: rows, bars, numbers | [`view`] |
//! | **Collector** | the system that rebuilds the view each frame | [`view`], in [`ViewSet::Collect`] |
//! | **Presenter** | one way of drawing it | [`panel`], in [`PresentSet`](atglyph_bevy::PresentSet) |
//!
//! The query is the half worth sharing. "Every actor in the viewshed,
//! nearest first, with a health fraction and a relation" is the same
//! sentence in every roguelike; a gold-ruled rail with small-caps headings
//! is one game's taste. So the engine owns the first and offers the second.
//!
//! One view may have more than one presenter: [`LogPanel`] draws the last
//! few lines along the bottom of the map and [`ScrollbackPanel`] draws all
//! of them on a screen, over the same [`MessageLog`], and neither knows the
//! other exists.
//!
//! A game picks its level of involvement, cheapest first:
//!
//! 1. Add the panel. `app.add_plugins(NearbyPanel::new(rect))` and it draws
//!    itself, pulling its view plugin in behind it.
//! 2. Change the [`Palette`]. Every panel restyles at once, including tones
//!    the engine never heard of.
//! 3. Add facts the engine cannot know, by pushing a [`Facet`] onto a row
//!    in [`ViewSet::Annotate`].
//! 4. Add the view plugin alone and draw it yourself, from the same data.
//! 5. Add neither. Nothing here runs unless it is asked for.
//!
//! # Adding a panel to a game
//!
//! ```
//! # use bevy::prelude::*;
//! # use atglyph_core::GridRect;
//! # use atglyph_ui::{LogPanel, NearbyPanel, UiPlugin, VitalsPanel, panel};
//! # let mut app = App::new();
//! let screen = GridRect::new(0, 0, 100, 40);
//! let (left, rail) = panel::split_right(screen, 24);
//! let (map, log) = panel::split_bottom(left, 5);
//! let (status, _map) = panel::split_top(map, 1);
//!
//! app.add_plugins(UiPlugin)
//!     .add_plugins(VitalsPanel::new(status).hints("[i]nventory [q]uit"))
//!     .add_plugins(LogPanel::new(log))
//!     .add_plugins(NearbyPanel::new(rail));
//! ```
//!
//! The screen most roguelikes draw, a map with the log under it and a rail
//! down the right, is cut from a few numbers by [`RailLayout`], whose
//! [`RailScreen`] hands back every rectangle and the rail's panels as a
//! group a game edits; [`layout`] says how.
//!
//! # A title screen
//!
//! One screen comes before there is a world. [`TitlePanel`] holds the
//! first run back and offers Continue, New Game, Records, Settings and
//! Exit, each taken only when there is something there; the game paints
//! its own picture behind the rows in [`TitleSet::Backdrop`], and once the
//! panel is added the menu offers the way back to it from a run.
//!
//! ```
//! # use bevy::prelude::*;
//! # use atglyph_core::GridRect;
//! # use atglyph_ui::{TitlePanel, TitleSet, UiPlugin};
//! # fn paint_the_picture() {}
//! # let mut app = App::new();
//! app.add_plugins(UiPlugin)
//!     .add_plugins(TitlePanel::new(GridRect::new(30, 30, 40, 6)))
//!     .add_systems(Update, paint_the_picture.in_set(TitleSet::Backdrop));
//! ```
//!
//! # The player's keys
//!
//! Walking, taking the way underfoot, waiting, picking up, firing and
//! throwing are the same keys in every roguelike, so [`PlayerKeysPlugin`]
//! reads them, for the verbs a game names and in the words it lists them
//! by. The game's own verbs stay in its own input system, ordered against
//! [`PlayerKeysSet`]; a game that writes its input by hand leaves the
//! plugin out.
//!
//! # Adding a panel to the engine
//!
//! Write it in this order and the seams come out right:
//!
//! 1. A view struct in [`view`], holding [`Row`]s, [`Bar`]s and numbers.
//!    No `Color`, no [`GridRect`](atglyph_core::GridRect), no string the game did not
//!    supply. Anything a game might phrase differently is a [`Facet`].
//!    What an actor is working at is a [`WorkRow`] on its row, read by any
//!    collector through `Workings`, and how far a body that will stand up
//!    again has come is a [`RiseRow`].
//! 2. A collector system in [`ViewSet::Collect`], and a plugin that adds
//!    it and declares what it needs with [`EngineApp::needs`],
//!    saying how a game makes each piece.
//! 3. Arithmetic that is really about the rules, in `atglyph-rules` where it can
//!    be tested without an `App`. [`atglyph_rules::forecast`] is the example: the
//!    inspect panel's numbers come from the same mitigation pipeline a real
//!    blow goes through.
//! 4. A presenter in [`panel`], as a plugin holding its rectangle. Colours
//!    come from the [`Palette`] by [`ToneId`], never as literals.
//! 5. A test per layer: rows for a hand-built world, exact terminal text
//!    for the drawing. `atglyph::testing::row`, `written` and `said` read
//!    the screen and the log back from an `App`, for the engine's tests and
//!    a game's alike.
//!
//! # Rules
//!
//! - **No theme words.** No engine type, doc or constant says weapon, spell
//!   or monster. A game's vocabulary reaches a panel as a [`Name`] on an
//!   entity or a [`Facet`] on a row.
//! - **No colour in a view, and no literal in a panel.** A widget that took
//!   a `Color` would be a widget every game forked.
//! - **Never order a system after another crate's function.** Use
//!   [`ViewSet`] and [`PresentSet`](atglyph_bevy::PresentSet).
//! - **A panel owns no state.** If it needs to remember something, that is
//!   a view or a [`ListMenu`] the game holds.
//!
//! [`Name`]: bevy::prelude::Name

#![deny(missing_docs)]
#![forbid(unsafe_code)]

#[cfg(test)]
pub(crate) mod harness;

pub mod app;
pub mod controls;
pub mod cursor;
pub mod facet;
pub mod focus;
pub mod game_menu;
pub mod interact;
pub mod keys;
pub mod layout;
pub mod log;
pub mod menu;
pub mod modal;
pub mod narrate;
pub mod panel;
pub mod player_keys;
pub mod replay;
#[doc(hidden)]
pub mod testing;
pub mod tone;
pub mod view;

pub use app::UiApp;
pub use controls::{Bindings, Chord, Control, ControlId, ControlInput, Controls, ControlsKeys, EngineKey, Keys, RepeatPace, Repeats};
pub use cursor::{CursorKeys, CursorMap, CursorStyle, mark};
pub use facet::Facet;
pub use focus::{Focus, Sighted, Sighting};
pub use game_menu::{GameMenuPanel, MenuKeys, game_menu_modal};
pub use interact::InteractKeys;
pub use keys::DirectionKeys;
pub use layout::{RailLayout, RailPanels, RailScreen};
pub use log::{Log, LogEntry, MessageLog, Span};
pub use menu::{ListMenu, MenuRow, draw_menu};
pub use modal::{Modal, ModalId, Modals, modal_is, modal_open, no_modal};
pub use narrate::{Called, MassNoun, NarrationView, NarrationViewPlugin, NarratorPlugin, Phrase, Phrasebook, Said, Tell, Words};
pub use panel::{
    AbilityKeys, AbilityPanel, ActivityWords, AlertWords, Choosing, ChoosingFor, Confirming, ContainerPanel, ControlsPanel, CountFor, CountKeys, Counting,
    GearPanel, GroundMenu, GroundPanel, HotbarKeys, InspectPanel, InventoryKeys, InventoryMenu, InventoryPanel, LogPanel, NearbyPanel, OfferChoice,
    OffersPanel, PartyPanel, RecordsPanel, ScrollbackKeys, ScrollbackPanel, SettingsPanel, SheetKeys, SheetPanel, TargetPanel, TitleMenu, TitlePanel, TitleRow,
    TitleSet, TitleWords, TradeKeys, TradePanel, TradeSide, TradeWords, VitalsPanel, ability_modal, container_modal, controls_modal, ground_modal,
    inventory_modal, offers_modal, records_modal, settings_modal, sheet_modal, title_is_up, trade_modal,
};
pub use player_keys::{Declined, Otherwise, PlayerKeysPlugin, PlayerKeysSet, PlayerVerb};
pub use replay::ReplayPlugin;
pub use tone::{Palette, Tone, ToneId, Tones, readable};
pub use view::{
    AbilityRow, AbilityView, AbilityViewPlugin, AimAsk, AimAt, AimFire, AimRange, AimThrow, AimUse, Asking, Bar, ContainerView, ContainerViewPlugin,
    EndingSection, EndingView, EndingViewPlugin, FallsShort, GearLine, GearSlot, GearView, GearViewPlugin, GroundRow, GroundView, GroundViewPlugin, HotbarRow,
    HotbarView, HotbarViewPlugin, InspectView, InspectViewPlugin, InventoryView, InventoryViewPlugin, ItemRow, NearbyFollowers, NearbyStatuses, NearbyView,
    NearbyViewPlugin, OfferRow, OffersView, OffersViewPlugin, OpenContainer, PartyView, PartyViewPlugin, RiseRow, Row, Seems, SheetView, SheetViewPlugin,
    TargetView, TargetViewPlugin, TradeRow, TradeView, TradeViewPlugin, VitalsView, VitalsViewPlugin, WorkRow, target_modal,
};

use atglyph_bevy::EngineApp;
use bevy::prelude::*;

/// When a view is filled, and when a game may add to it.
///
/// Both run inside [`PresentSet::Narrate`](atglyph_bevy::PresentSet::Narrate),
/// which is the frame's "work out what to say" phase, before anything
/// draws. A game's annotate system names this set rather than ordering
/// itself after a collector function, so the engine may split a collector
/// in two without breaking it.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ViewSet {
    /// What every view reads before any view is built: [`Sighted`], the
    /// list of what the player can see. Its own phase because four
    /// collectors and both cursors read it, and a full scan and a sort
    /// once a frame is not six.
    Sight,
    /// The engine rebuilds every view from the world.
    Collect,
    /// The game pushes what the engine cannot know.
    Annotate,
    /// The engine finishes a view from what the game pushed: the trade
    /// screen counts things alike as one row only once the game has noted
    /// what tells one apart.
    Settle,
    /// The narrator writes the log from what the turns did, after the game
    /// has had its say about the rows.
    Speak,
}

/// The base every other plugin in this crate needs: tones, the palette,
/// the modal stack, the direction bindings and the pace a held
/// one repeats at, the keys the cursors answer to, the [`Focus`] the
/// nearby list and both cursors share, the [`Controls`] registry every key
/// is declared in, and the message log every game writes to.
///
/// The log is here rather than with the panels that draw it because a game
/// writes to it from its own systems whether or not it draws it: a headless
/// test adds this plugin and has a log, with no panel in sight.
///
/// Adds no systems that draw and no views. A game adds this once and then
/// the panels it wants.
pub struct UiPlugin;

impl Plugin for UiPlugin {
    fn build(&self, app: &mut App) {
        use atglyph_bevy::EngineApp;
        // The keys, so a headless game with no input plugin still has the
        // resource every reader here takes, and reads nothing pressed.
        app.init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<Tones>()
            .init_resource::<Palette>()
            .init_resource::<Modals>()
            .init_resource::<DirectionKeys>()
            .init_resource::<CursorKeys>()
            .init_resource::<Focus>()
            .init_resource::<Sighted>()
            .init_resource::<Controls>()
            .init_resource::<ControlsKeys>()
            .init_resource::<RepeatPace>()
            .init_resource::<Repeats>()
            .init_resource::<MessageLog>()
            .configure_sets(
                Update,
                (ViewSet::Sight, ViewSet::Collect, ViewSet::Annotate, ViewSet::Settle, ViewSet::Speak).chain().in_set(atglyph_bevy::PresentSet::Narrate),
            )
            .add_systems(First, |mut modals: ResMut<Modals>| modals.begin_frame())
            .add_systems(Update, tone::tone_status_tiers.in_set(atglyph_bevy::PresentSet::Narrate).before(ViewSet::Sight))
            // Before anything reads a key, and before key repeat advances:
            // a window that lost focus never saw what was released while
            // it was away. The message is Bevy's own, and a headless game
            // has no window to lose focus, so it is read as optional.
            .reads::<bevy::window::WindowFocused>()
            .add_systems(Update, controls::forget_keys_on_focus_change.before(controls::advance_repeats))
            // Before the skipper, which is the one system that reads what
            // a repeat asks for. Named directly because `atglyph-render` is
            // below this crate and has no set for it; the ask is taken
            // rather than read, so the worst an inversion would cost is a
            // repeat honoured a frame late, and a frame is not worth a set.
            .add_systems(Update, controls::advance_repeats.before(atglyph_bevy::EngineSet::Input).before(atglyph_render::particles::skip_on_key))
            // Once a phase, ahead of everything that reads it: the keys
            // are read against where things stand now, and the views are
            // filled against where the turns left them.
            // Between the streaming and the keys rather than inside the
            // input phase: everything that reads it reads it there, and a
            // game's own exclusive input system would otherwise be one
            // more unordered pair for no gain, since nothing in the phase
            // moves what is in sight.
            // Gated on play the way the phases either side of it are:
            // outside the set, it does not inherit their run condition,
            // and it reads the `WorldMap` that a torn-down run has not
            // got.
            .add_systems(
                Update,
                focus::collect_sighted
                    .after(atglyph_bevy::EngineSet::Stream)
                    .before(atglyph_bevy::EngineSet::Input)
                    .run_if(in_state(atglyph_bevy::EngineState::Playing)),
            )
            .add_systems(Update, focus::collect_sighted.in_set(ViewSet::Sight))
            // After every screen has had the key, so the one on top answers
            // it itself when it can and this is only the fallback.
            .add_systems(
                Update,
                modal::close_on_escape
                    .after(atglyph_bevy::EngineSet::Input)
                    .before(atglyph_bevy::EngineSet::Turns)
                    .run_if(in_state(atglyph_bevy::EngineState::Playing)),
            )
            .add_systems(OnEnter(atglyph_bevy::EngineState::Playing), tone::report_unset_tones)
            // A new run starts with an empty log and no screen up.
            .add_systems(atglyph_bevy::EndRun, forget_run);
    }

    fn finish(&self, app: &mut App) {
        app.depends_on::<atglyph_bevy::CorePlugin>("UiPlugin");
        // The key that does what is here, in a game with props.
        interact::finish(app);
        // The key that stops the player's long action, listed only in a
        // game that has a kind of work, since work is the only long action
        // there is and every one is of a kind declared with `add_work`: a
        // game that declares none has nothing for the key to stop, and a
        // row saying it would describe nothing the player can do. A kind
        // does not say who does it, so a game whose work is all its
        // monsters' lists it too. `finish` runs when the app starts, so a
        // kind declared while the app is put together, in a plugin's
        // `build` or in `main` before `run`, is known here; only one
        // declared once the app is running, by a `Startup` system or later,
        // is missed. In `finish` rather than `build` so the row is listed
        // last under the game's own acts. The stopping itself runs either
        // way, and finds no work to stop.
        if app.world().get_resource::<atglyph_bevy::WorkKinds>().is_some_and(|kinds| !kinds.is_empty()) {
            app.add_control(controls::STOP_GROUP, controls::STOP_ACTION, Keys::Any);
        }
        app.add_systems(
            Update,
            controls::stop_work_on_key
                .after(controls::advance_repeats)
                .before(atglyph_bevy::EngineSet::Input)
                .before(atglyph_render::particles::skip_on_key)
                .run_if(in_state(atglyph_bevy::EngineState::Playing)),
        );
    }
}

/// Forgets the run's words and screens, for the one that begins next.
fn forget_run(mut log: ResMut<MessageLog>, mut modals: ResMut<Modals>) {
    log.clear();
    modals.close_all();
}

/// The names most callers want in scope.
pub mod prelude {
    pub use crate::app::UiApp;
    pub use crate::controls::{Chord, ControlId, ControlInput, Controls, ControlsKeys, EngineKey, Keys, RepeatPace, Repeats};

    pub use crate::cursor::{CursorKeys, CursorStyle};
    pub use crate::facet::Facet;

    pub use crate::focus::{Focus, Sighted, Sighting};

    pub use crate::game_menu::{GameMenuPanel, MenuKeys, game_menu_modal};
    pub use crate::interact::InteractKeys;
    pub use crate::keys::DirectionKeys;
    pub use crate::layout::{RailLayout, RailPanels, RailScreen};
    pub use crate::log::{Log, LogEntry, MessageLog, Span};
    pub use crate::menu::{ListMenu, MenuRow, draw_menu};
    pub use crate::modal::{ModalId, Modals, modal_is, modal_open, no_modal};

    pub use crate::narrate::{MassNoun, NarrationView, NarratorPlugin, Phrase, Phrasebook, Said, Tell, Words};
    pub use crate::player_keys::{Declined, Otherwise, PlayerKeysPlugin, PlayerKeysSet, PlayerVerb};

    pub use crate::replay::ReplayPlugin;
    // The module itself, for `panel::split_right` and the drawing
    // helpers a game writing its own presenter reaches for.
    pub use crate::panel;
    pub use crate::panel::{
        AbilityKeys, AbilityPanel, ActivityWords, AlertWords, Choosing, ChoosingFor, Confirming, ContainerPanel, ControlsPanel, CountFor, CountKeys, Counting,
        GearPanel, GroundMenu, GroundPanel, HotbarKeys, InspectPanel, InventoryKeys, InventoryMenu, InventoryPanel, LogPanel, NearbyPanel, OfferChoice,
        OffersPanel, PartyPanel, RecordsPanel, ScrollbackKeys, ScrollbackPanel, SettingsPanel, SheetKeys, SheetPanel, TargetPanel, TitleMenu, TitlePanel,
        TitleRow, TitleSet, TitleWords, TradeKeys, TradePanel, TradeWords, VitalsPanel, ability_modal, container_modal, controls_modal, ground_modal,
        inventory_modal, offers_modal, records_modal, settings_modal, sheet_modal, title_is_up, trade_modal,
    };

    pub use crate::tone::{Palette, ToneId, Tones, readable};
    pub use crate::view::{
        AbilityRow, AbilityView, AbilityViewPlugin, AimAsk, AimAt, AimFire, AimRange, AimThrow, AimUse, Asking, Bar, ContainerView, ContainerViewPlugin,
        EndingSection, EndingView, FallsShort, GearView, GearViewPlugin, HotbarRow, HotbarView, HotbarViewPlugin, InspectView, InspectViewPlugin,
        InventoryView, InventoryViewPlugin, ItemRow, NearbyFollowers, NearbyStatuses, NearbyView, NearbyViewPlugin, OfferRow, OffersView, OffersViewPlugin,
        OpenContainer, PartyView, PartyViewPlugin, RiseRow, Row, Seems, SheetView, SheetViewPlugin, TargetView, TargetViewPlugin, TradeRow, TradeView,
        TradeViewPlugin, VitalsView, VitalsViewPlugin, WorkRow, target_modal,
    };

    pub use crate::{UiPlugin, ViewSet};
}
