//! One thing at a time: the stack of open screens, and the run conditions
//! that read it.
//!
//! Every game with an inventory discovers the same bug: the player walks
//! while the bag is open, or two screens both think they own the arrow
//! keys. The fix is that exactly one screen holds input, that opening a
//! second remembers the first, and that closing returns to it. That is a
//! stack, and it belongs to the engine because every game gets it wrong on
//! its own.
//!
//! A stack rather than a "return to" slot: a slot can be pushed twice and
//! lose the first target, which is a bug a stack cannot have.
//!
//! ```
//! # use bevy::prelude::*;
//! # use atglyph_ui::{Modals, UiPlugin, modal_is, no_modal};
//! # fn bag_keys() {}
//! # fn walk() {}
//! let mut app = App::new();
//! app.add_plugins(UiPlugin);
//! // Declare while building, keep the id, gate systems on it.
//! let bag = app.world_mut().resource_mut::<Modals>().declare("bag");
//! app.add_systems(Update, bag_keys.run_if(modal_is(bag)));
//! app.add_systems(Update, walk.run_if(no_modal));
//! ```
//!
//! A modal declared held, [`Modals::declare_held`] or
//! [`UiApp::add_held_modal`](crate::app::UiApp::add_held_modal), is one the
//! close key does not put away: a choice that must be made once it is up,
//! which the game closes itself when it is made.

use atglyph_core::{Id, Interner};
use bevy::prelude::*;

/// The type [`ModalId`] indexes. Never constructed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Modal;

/// A registered modal.
pub type ModalId = Id<Modal>;

/// Which screens are open, innermost last.
///
/// Empty means the world has input. The engine never opens or closes
/// anything here; a game's key handler does, and the run conditions below
/// read it.
#[derive(Resource, Debug, Clone, Default)]
pub struct Modals {
    names: Interner<Modal>,
    stack: Vec<ModalId>,
    /// The modals the close key leaves open. A `Vec`, not a set: a game
    /// declares a handful, and the order they were declared in is kept.
    held: Vec<ModalId>,
    /// Whether a screen closed this frame. The key that closed it is still
    /// down, and the world must not read it as its own.
    closing: bool,
    /// Whether a screen opened this frame, so the key that opened it is not
    /// read again as the key that closes whatever is on top.
    opened: bool,
}

impl Modals {
    /// The id for `name`, assigning a new one if it is unseen.
    ///
    /// Declare while the app is being built: a run condition needs the id
    /// before there is a world to look it up in.
    pub fn declare(&mut self, name: &str) -> ModalId {
        self.names.intern(name)
    }

    /// The id for `name`, as [`declare`](Self::declare) gives it, and the
    /// modal held: the close key does not close it, so the game closes it
    /// itself, once what it is up for is done.
    ///
    /// Declaring a name held that was declared plainly holds it, and
    /// declaring it plainly after leaves it held: held is never undone.
    pub fn declare_held(&mut self, name: &str) -> ModalId {
        let modal = self.declare(name);
        if !self.held.contains(&modal) {
            self.held.push(modal);
        }
        modal
    }

    /// Whether `modal` was declared held, so the close key leaves it open.
    pub fn is_held(&self, modal: ModalId) -> bool {
        self.held.contains(&modal)
    }

    /// The id for `name`, if it has been declared.
    pub fn get(&self, name: &str) -> Option<ModalId> {
        self.names.get(name)
    }

    /// The name behind `modal`.
    ///
    /// # Panics
    /// Panics if `modal` did not come from this registry.
    pub fn name(&self, modal: ModalId) -> &str {
        self.names.name(modal)
    }

    /// Opens `modal` over whatever is open now.
    ///
    /// Opening one that is already on the stack raises it to the top rather
    /// than listing it twice, so a key pressed during a frame that already
    /// opened the screen cannot stack it on itself.
    pub fn open(&mut self, modal: ModalId) {
        self.stack.retain(|m| *m != modal);
        self.stack.push(modal);
        self.opened = true;
    }

    /// Closes the top screen and returns to the one under it, if any.
    pub fn close(&mut self) -> Option<ModalId> {
        self.closing = true;
        self.stack.pop()
    }

    /// Closes everything and gives input back to the world. What an action
    /// that ends a turn does, since the turn loop assumes no screen is up.
    pub(crate) fn close_all(&mut self) {
        self.closing = true;
        self.stack.clear();
    }

    /// Closes `modal` wherever it is in the stack, leaving the rest.
    pub fn close_one(&mut self, modal: ModalId) {
        self.closing = true;
        self.stack.retain(|m| *m != modal);
    }

    /// Forgets that a screen opened or closed. The first thing in every frame.
    pub(crate) fn begin_frame(&mut self) {
        self.closing = false;
        self.opened = false;
    }

    /// Whether a screen closed this frame.
    pub(crate) fn closing(&self) -> bool {
        self.closing
    }

    /// Whether a screen opened this frame.
    pub(crate) fn just_opened(&self) -> bool {
        self.opened
    }

    /// Opens `modal` if it is closed, closes it if it is open. What a
    /// toggle key does.
    pub(crate) fn toggle(&mut self, modal: ModalId) {
        if self.is_open(modal) {
            self.close_one(modal);
        } else {
            self.open(modal);
        }
    }

    /// The screen on top, the one that owns input and draws last.
    pub fn top(&self) -> Option<ModalId> {
        self.stack.last().copied()
    }

    /// Whether `modal` is anywhere on the stack.
    pub fn is_open(&self, modal: ModalId) -> bool {
        self.stack.contains(&modal)
    }

    /// Whether `modal` is the one on top.
    pub fn is_top(&self, modal: ModalId) -> bool {
        self.top() == Some(modal)
    }

    /// Whether anything is open, or was until this frame: the world does
    /// not have the keys either way.
    ///
    /// A screen closed by a key is closed while that key is still down,
    /// and whichever system reads keys next would read it again as the
    /// world's: the Enter that confirmed an aim would also be the Enter
    /// that takes the stairs, and the stairs, refused, would spend the
    /// turn the aim was for. So a frame that closed a screen counts as one
    /// with a screen up, for everyone gated on this.
    pub fn any_open(&self) -> bool {
        !self.stack.is_empty() || self.closing
    }

    /// The stack, outermost first. Panels draw in this order.
    #[cfg(test)]
    pub(crate) fn stack(&self) -> &[ModalId] {
        &self.stack
    }
}

/// The body of [`UiApp::add_modal`](crate::app::UiApp::add_modal).
pub(crate) fn add_modal<'a>(app: &'a mut App, name: &str) -> &'a mut App {
    app.init_resource::<Modals>().world_mut().resource_mut::<Modals>().declare(name);
    app
}

/// The body of [`UiApp::add_held_modal`](crate::app::UiApp::add_held_modal).
pub(crate) fn add_held_modal<'a>(app: &'a mut App, name: &str) -> &'a mut App {
    app.init_resource::<Modals>().world_mut().resource_mut::<Modals>().declare_held(name);
    app
}

/// A run condition: true while `modal` is the screen on top.
///
/// On top rather than merely open, so a screen that opened a child stops
/// reading keys until the child closes.
pub fn modal_is(modal: ModalId) -> impl Fn(Res<Modals>) -> bool + Clone {
    move |modals: Res<Modals>| modals.is_top(modal)
}

/// A run condition: true while `modal` is open, under a child or not.
/// What a panel that should keep drawing behind a child screen uses.
pub fn modal_open(modal: ModalId) -> impl Fn(Res<Modals>) -> bool + Clone {
    move |modals: Res<Modals>| modals.is_open(modal)
}

/// Closes whatever screen is on top when the cursors' close key is
/// pressed and no screen has answered it this frame.
///
/// Every screen the engine ships closes on that key itself; this is the
/// promise for the ones a game writes and forgets to: the key always
/// puts a screen away. A screen that closed this frame has answered, so
/// the same press never closes the one under it as well. A held screen on
/// top is passed over and stays, and so does whatever is under it.
pub(crate) fn close_on_escape(input: Res<ButtonInput<KeyCode>>, keys: Res<crate::cursor::CursorKeys>, mut modals: ResMut<Modals>) {
    let closable = modals.top().is_some_and(|top| !modals.is_held(top));
    if input.just_pressed(keys.close) && !modals.closing() && !modals.just_opened() && closable {
        modals.close();
    }
}

/// A run condition: true while nothing is open. Gate the game's own
/// movement keys on this and the player cannot walk with the bag up.
pub fn no_modal(modals: Res<Modals>) -> bool {
    !modals.any_open()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::UiApp;

    #[test]
    fn a_modal_added_while_building_is_found_by_name() {
        let mut app = App::new();
        app.add_modal("chest").add_modal("ledger").add_modal("chest");
        let modals = app.world().resource::<Modals>();
        assert!(modals.get("chest").is_some() && modals.get("ledger").is_some());
        assert_ne!(modals.get("chest"), modals.get("ledger"));
        app.init_resource::<Modals>();
        assert!(app.world().resource::<Modals>().get("chest").is_some(), "the base plugin, added after, does not forget it");
    }

    /// A plugin that declares a modal may be listed before the plugin that
    /// owns the stack: the order a game adds its plugins in is not something
    /// it should have to know.
    #[test]
    fn a_plugin_that_declares_a_modal_may_come_before_the_ui_plugin() {
        let mut app = atglyph_bevy::testing::headless_app();
        app.add_plugins((crate::view::inspect::InspectViewPlugin, crate::UiPlugin));
        app.finish();
        assert!(app.world().resource::<Modals>().get(crate::view::inspect::INSPECT_MODAL).is_some(), "the modal survived the stack's own plugin");
    }

    #[test]
    fn a_child_takes_input_and_closing_it_returns_to_the_parent() {
        let mut modals = Modals::default();
        let bag = modals.declare("bag");
        let detail = modals.declare("detail");
        modals.open(bag);
        assert!(modals.is_top(bag));
        modals.open(detail);
        assert!(modals.is_top(detail));
        assert!(modals.is_open(bag), "the parent is still open, just not on top");
        assert!(!modals.is_top(bag), "and does not read keys while the child is up");
        modals.close();
        assert!(modals.is_top(bag), "closing the child returns to the parent");
        modals.close();
        modals.begin_frame();
        assert!(!modals.any_open(), "and closing that gives input back to the world, from the next frame");
    }

    #[test]
    fn opening_the_same_screen_twice_raises_it_instead_of_stacking_it() {
        let mut modals = Modals::default();
        let bag = modals.declare("bag");
        let map = modals.declare("map");
        modals.open(bag);
        modals.open(map);
        modals.open(bag);
        assert_eq!(modals.stack(), &[map, bag]);
        modals.close();
        assert!(modals.is_top(map), "one close, not two");
    }

    #[test]
    fn an_action_that_ends_a_turn_clears_the_whole_stack() {
        let mut modals = Modals::default();
        let bag = modals.declare("bag");
        let detail = modals.declare("detail");
        modals.open(bag);
        modals.open(detail);
        modals.close_all();
        assert_eq!(modals.top(), None);
        modals.begin_frame();
        assert!(!modals.any_open());
    }

    /// A screen a game declared and never taught to close still closes on
    /// the close key, and the press that closes it closes nothing else.
    #[test]
    fn the_close_key_puts_away_a_screen_that_never_learned_to_close() {
        use crate::harness::Stage;
        let mut stage = Stage::new(());
        let (bag, detail) = {
            let mut modals = stage.app.world_mut().resource_mut::<Modals>();
            (modals.declare("bag"), modals.declare("detail"))
        };
        {
            let mut modals = stage.app.world_mut().resource_mut::<Modals>();
            modals.open(bag);
            modals.open(detail);
        }
        stage.press(KeyCode::Escape);
        let modals = stage.app.world().resource::<Modals>();
        assert!(!modals.is_open(detail) && modals.is_open(bag), "the top one, and only it");
        stage.press(KeyCode::Escape);
        assert!(!stage.app.world().resource::<Modals>().any_open());
    }

    /// A held screen stays up through the close key, frame after frame,
    /// and the screen under it with it, until the game closes it.
    #[test]
    fn escape_does_not_close_a_held_modal() {
        use crate::harness::Stage;
        let mut stage = Stage::new(());
        let (bag, choice) = {
            let mut modals = stage.app.world_mut().resource_mut::<Modals>();
            (modals.declare("bag"), modals.declare_held("choice"))
        };
        {
            let mut modals = stage.app.world_mut().resource_mut::<Modals>();
            modals.open(bag);
            modals.open(choice);
        }
        for _ in 0..3 {
            stage.press(KeyCode::Escape);
            let modals = stage.app.world().resource::<Modals>();
            assert!(modals.is_top(choice) && modals.is_open(bag), "the held screen, and the one under it, stay");
        }
        stage.app.world_mut().resource_mut::<Modals>().close_one(choice);
        stage.app.update();
        stage.press(KeyCode::Escape);
        assert!(!stage.app.world().resource::<Modals>().any_open(), "once the game closes it, the close key reaches the one under it");
    }

    /// Holding one screen holds no other: an ordinary screen still closes
    /// on the close key, beside a held one declared.
    #[test]
    fn escape_still_closes_an_ordinary_modal() {
        use crate::harness::Stage;
        let mut stage = Stage::new(());
        let (bag, choice) = {
            let mut modals = stage.app.world_mut().resource_mut::<Modals>();
            (modals.declare("bag"), modals.declare_held("choice"))
        };
        assert!(stage.app.world().resource::<Modals>().is_held(choice) && !stage.app.world().resource::<Modals>().is_held(bag));
        stage.app.world_mut().resource_mut::<Modals>().open(bag);
        stage.app.update();
        stage.press(KeyCode::Escape);
        assert!(!stage.app.world().resource::<Modals>().any_open(), "the ordinary screen closed");
    }

    /// A name declared plainly and then held is held, and stays held if
    /// it is declared plainly again, as a plugin listed twice declares it.
    #[test]
    fn a_modal_declared_held_stays_held_whatever_declares_it_after() {
        let mut app = App::new();
        app.add_modal("choice").add_held_modal("choice").add_modal("choice");
        let modals = app.world().resource::<Modals>();
        let choice = modals.get("choice").expect("declared");
        assert!(modals.is_held(choice));
    }

    /// The key that closes a screen is still down when the world's input
    /// runs, so the frame it closed on still counts as a screen being up.
    #[test]
    fn the_world_does_not_get_the_keys_back_until_the_frame_after_a_screen_closes() {
        let mut modals = Modals::default();
        let aim = modals.declare("aim");
        modals.open(aim);
        modals.close_one(aim);
        assert!(!modals.is_open(aim), "closed");
        assert!(modals.any_open(), "but the world does not have the keys yet");
        modals.begin_frame();
        assert!(!modals.any_open(), "it does from the next frame");
        modals.open(aim);
        modals.close();
        assert!(modals.any_open(), "however it was closed");
    }
}
