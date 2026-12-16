//! The ability menu: what you can do with this turn, what each thing does,
//! and what you cannot.
//!
//! A modal the engine runs end to end: [`AbilityKeys::toggle`] opens and
//! closes it, the direction keys walk the rows, and confirming a row
//! writes [`AimAt`] for it, so the targeting cursor opens on it the same
//! way a game's hotkey would have opened it. A game binds nothing but its
//! hotkeys, and needs none of those.
//!
//! The rows are the list; under them, the row picked out is described from
//! its data: what the game wrote about it, what it is aimed at and how it
//! reaches, what it costs and needs, how long it takes and how long until
//! it is ready again, what each effect does, and, when it cannot be used,
//! why not in words the player can act on.

use crate::app::UiApp;
use atglyph_bevy::EngineApp;
use atglyph_bevy::{EngineSet, Hotbar, MyTurn, Player, PresentSet, Slotted};
use atglyph_core::{Direction, GridRect};
use atglyph_grid::TargetMode;
use atglyph_render::{Cell, Terminal};
use atglyph_rules::ability::Aim;
use bevy::prelude::*;

use crate::controls::{Chord, ControlInput, EngineKey, key_name};
use crate::log::Log;
use crate::modal::{ModalId, Modals};
use crate::panel::{clear, clip, frame, wrap};
use crate::tone::{Palette, Tones};
use crate::view::HotbarViewPlugin;
use crate::view::ability::{AbilityRow, AbilityView, AbilityViewPlugin, turns};
use crate::view::target::{AimAt, AimUse};

/// The name the ability menu's modal is declared under.
pub(crate) const ABILITY_MODAL: &str = "abilities";

/// The keys the menu answers to. Walking the rows, confirming one and
/// closing use the direction and cursor keys every other screen uses.
#[derive(Resource, Debug, Clone)]
pub struct AbilityKeys {
    /// Opens and closes the menu.
    pub toggle: Chord,
}

impl Default for AbilityKeys {
    fn default() -> Self {
        Self { toggle: Chord::key(KeyCode::KeyA) }
    }
}

/// The keys that use what is on the hotbar, one to a slot.
///
/// Each uses what is in its slot while no screen is up: an ability through
/// [`AimAt`], a carried thing through [`AimUse`], so a thing is used as the
/// pack uses it. In the ability menu a key slots the row picked out there
/// instead, and in the pack the thing picked out. The digits, since
/// nothing else in play takes them.
#[derive(Resource, Debug, Clone, PartialEq, Eq)]
pub struct HotbarKeys(pub [Chord; 9]);

impl Default for HotbarKeys {
    fn default() -> Self {
        use KeyCode::*;
        Self([Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9].map(Chord::key))
    }
}

impl HotbarKeys {
    /// Which slot went down this frame.
    pub(crate) fn pressed(&self, input: &ButtonInput<KeyCode>) -> Option<usize> {
        self.0.iter().position(|chord| chord.just_pressed(input))
    }

    /// The key of `slot` as the controls screen names it.
    pub(crate) fn label(&self, slot: usize) -> String {
        self.0[slot].label()
    }

    /// The one character a rail draws for `slot`: its key when that is one
    /// character, else the slot's number.
    pub(crate) fn glyph(&self, slot: usize) -> char {
        let label = self.label(slot);
        let mut label = label.chars();
        match (label.next(), label.next()) {
            (Some(only), None) => only,
            _ => char::from_digit(slot as u32 + 1, 10).unwrap_or('?'),
        }
    }
}

/// Where the menu is drawn, and what it is called.
#[derive(Resource, Debug, Clone)]
pub(crate) struct AbilityLayout {
    /// The terminal cells it occupies.
    pub rect: GridRect,
    /// Drawn in the top border. The engine has no word for a spellbook.
    pub title: String,
    /// The heading over what is being described, on the controls screen
    /// and in the menu.
    pub what: String,
}

/// Which row the cursor is on. The menu's own state, since a view holds
/// no cursor.
#[derive(Resource, Debug, Default)]
pub(crate) struct AbilityMenu {
    /// The row picked out, clamped to the rows there are when drawn.
    pub selected: usize,
}

impl AbilityMenu {
    /// Moves the cursor `by` rows over `rows` of them, wrapping at either
    /// end.
    pub(crate) fn move_by(&mut self, by: i32, rows: usize) {
        if rows == 0 {
            self.selected = 0;
            return;
        }
        self.selected = (self.selected as i64 + by as i64).rem_euclid(rows as i64) as usize;
    }
}

/// Draws [`AbilityView`] as a list with the row picked out described under
/// it, and runs the menu.
///
/// Adds [`AbilityViewPlugin`] if the game has not, and declares the
/// `abilities` modal.
pub struct AbilityPanel(AbilityLayout);

impl AbilityPanel {
    /// The menu in `rect`.
    pub fn new(rect: GridRect) -> Self {
        Self(AbilityLayout { rect, title: "Abilities".into(), what: "abilities".into() })
    }

    /// Sets what the top border says.
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.0.title = title.into();
        self
    }

    /// Sets what the abilities are called where the engine names them: on
    /// the controls screen, "list what you can call on" becomes "list
    /// your `what`".
    pub fn called(mut self, what: impl Into<String>) -> Self {
        self.0.what = what.into();
        self
    }
}

impl Plugin for AbilityPanel {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<AbilityViewPlugin>() {
            app.add_plugins(AbilityViewPlugin);
        }
        if !app.is_plugin_added::<HotbarViewPlugin>() {
            app.add_plugins(HotbarViewPlugin);
        }
        app.add_modal(ABILITY_MODAL);
        app.add_message::<AimAt>().add_message::<AimUse>();
        app.insert_resource(self.0.clone()).init_resource::<AbilityMenu>().init_resource::<AbilityKeys>().init_resource::<HotbarKeys>();
        app.add_systems(Update, (ability_keys, menu_slot_keys, hotbar_keys).chain().in_set(EngineSet::Input).in_set(crate::view::target::AimAsk))
            .add_systems(Update, draw_abilities.in_set(PresentSet::Overlay));
    }

    fn finish(&self, app: &mut App) {
        app.depends_on::<crate::UiPlugin>("AbilityPanel");
        // After the game's own, so its groups are listed first.
        app.add_control(crate::focus::SCREENS_GROUP, &format!("list your {}", self.0.what), EngineKey::ListAbilities);
        app.add_control("Abilities", &format!("use the {} on a slot", self.0.what), EngineKey::UseSlot);
    }
}

/// The id of the ability menu's modal, for a game gating its own systems.
///
/// # Panics
/// Panics if [`AbilityPanel`] was not added.
pub fn ability_modal(modals: &Modals) -> ModalId {
    modals.get(ABILITY_MODAL).expect("AbilityPanel declares the abilities modal")
}

/// Opens, closes and walks the menu, and aims the row confirmed.
pub(crate) fn ability_keys(
    keys: ControlInput,
    binds: Res<AbilityKeys>,
    view: Res<AbilityView>,
    mut menu: ResMut<AbilityMenu>,
    mut modals: ResMut<Modals>,
    mut aims: MessageWriter<AimAt>,
) {
    let modal = ability_modal(&modals);
    if binds.toggle.just_pressed(keys.input()) && (modals.is_top(modal) || !modals.any_open()) {
        modals.toggle(modal);
        return;
    }
    if !modals.is_top(modal) {
        return;
    }
    let bindings = keys.bindings();
    if keys.input().just_pressed(bindings.cursor.close) {
        modals.close_one(modal);
        return;
    }
    match bindings.directions.just_pressed(keys.input()) {
        Some(Direction::North) => menu.move_by(-1, view.rows.len()),
        Some(Direction::South) => menu.move_by(1, view.rows.len()),
        _ => {}
    }
    if keys.input().just_pressed(bindings.cursor.confirm) || keys.input().just_pressed(bindings.cursor.also_confirm) {
        // Aimed whether or not the gate allows it: the cursor says why not
        // in its banner, and a player who insists gets the refusal in the
        // log, which beats a key that does nothing.
        if let (Some(user), Some(row)) = (view.entity, view.row(menu.selected)) {
            aims.write(AimAt { user, ability: row.ability });
            modals.close_one(modal);
        }
    }
}

/// The player while it holds the turn.
type PlayerTurn = (With<Player>, With<MyTurn>);

/// Puts the row picked out in the slot whose key went down, while the menu
/// is the screen up. The menu stays open so the next can go in its own.
pub(crate) fn menu_slot_keys(
    keys: ControlInput,
    binds: Res<HotbarKeys>,
    view: Res<AbilityView>,
    menu: Res<AbilityMenu>,
    modals: Res<Modals>,
    mut bars: Query<&mut Hotbar>,
) {
    if !modals.is_top(ability_modal(&modals)) {
        return;
    }
    let (Some(slot), Some(user), Some(row)) = (binds.pressed(keys.input()), view.entity, view.row(menu.selected)) else { return };
    if let Ok(mut bar) = bars.get_mut(user) {
        bar.slot(Slotted::Ability(row.ability), slot);
    }
}

/// Uses what is in the slot whose key went down, while no screen is up.
///
/// An ability is aimed whether or not it can be used, like a confirmed menu
/// row: the ability path refuses it in its own words. A thing is asked of
/// the cursor as the pack asks it, [`AimUse`]: one used on its user is used
/// at once, one used at somewhere opens the cursor, and one that cannot be
/// used now is refused. A slot with nothing in it says so and spends no
/// turn.
pub(crate) fn hotbar_keys(
    keys: ControlInput,
    binds: Res<HotbarKeys>,
    modals: Res<Modals>,
    player: Query<(Entity, &Hotbar), PlayerTurn>,
    mut aims: MessageWriter<AimAt>,
    mut uses: MessageWriter<AimUse>,
    mut log: Log,
) {
    if modals.any_open() {
        return;
    }
    let (Some(slot), Ok((user, bar))) = (binds.pressed(keys.input()), player.single()) else { return };
    match bar.at(slot) {
        Some(Slotted::Ability(ability)) => {
            aims.write(AimAt { user, ability });
        }
        Some(Slotted::Thing(item)) => {
            uses.write(AimUse { user, item });
        }
        None => log.muted(format!("Nothing on {}.", binds.label(slot))),
    }
}

/// What an aim and a shape come to, in one phrase: `at a foe, a burst of
/// 2 around a point up to 8 away`.
pub(crate) fn reach(aim: Aim, mode: TargetMode) -> String {
    let at = match aim {
        Aim::SelfOnly => "on yourself",
        Aim::Foe => "at a foe",
        Aim::Ally => "at an ally",
        Aim::AllyOrSelf => "at an ally or yourself",
        Aim::Ground => "at the ground",
        Aim::Anyone => "at anyone",
    };
    let shape = match mode {
        TargetMode::Own => String::new(),
        TargetMode::Adjacent => "beside you".to_string(),
        TargetMode::Bolt { range } => format!("a bolt up to {range} away"),
        TargetMode::Ball { range, radius } => format!("a burst of {radius} around a point up to {range} away"),
        TargetMode::Beam { range } => format!("a line out to {range}"),
        TargetMode::Ray { range } => format!("a line through all in its way out to {range}"),
        TargetMode::Cone { length } => format!("a cone {length} long"),
    };
    if shape.is_empty() { at.to_string() } else { format!("{at}, {shape}") }
}

/// The lines describing `row`, the game's words first.
fn describe(row: &AbilityRow, width: usize) -> Vec<(String, crate::tone::ToneId)> {
    let mut lines = Vec::new();
    for line in wrap(&row.description, width) {
        lines.push((line, Tones::TEXT));
    }
    if !row.description.is_empty() {
        lines.push((String::new(), Tones::TEXT));
    }
    // Every line wrapped rather than clipped: a reach cut short reads as a
    // shorter reach.
    let mut muted = |text: String| lines.extend(wrap(&text, width).into_iter().map(|l| (l, Tones::MUTED)));
    muted(reach(row.aim, row.mode));
    let mut spends = Vec::new();
    if !row.costs.is_empty() {
        spends.push(format!("costs {}", row.costs.join(", ")));
    }
    if row.time != 100 {
        spends.push(format!("takes {}", turns(row.time)));
    }
    if row.cooldown > 0 {
        spends.push(format!("again after {}", turns(row.cooldown)));
    }
    if !spends.is_empty() {
        muted(spends.join("; "));
    }
    if !row.requires.is_empty() {
        muted(format!("needs {}", row.requires.join(", ")));
    }
    for effect in &row.effects {
        lines.extend(wrap(effect, width).into_iter().map(|l| (l, Tones::TEXT)));
    }
    for facet in &row.facets {
        lines.extend(wrap(&facet.text, width).into_iter().map(|l| (l, facet.tone)));
    }
    for why in &row.why {
        lines.extend(wrap(why, width).into_iter().map(|l| (l, Tones::BAD)));
    }
    lines
}

/// Paints the menu while its modal is open: the rows, a rule, and the row
/// picked out described under it.
pub(crate) fn draw_abilities(
    mut terminal: ResMut<Terminal>,
    mut menu: ResMut<AbilityMenu>,
    layout: Res<AbilityLayout>,
    view: Res<AbilityView>,
    keys: ControlInput,
    modals: Res<Modals>,
    palette: Res<Palette>,
) {
    if !modals.is_open(ability_modal(&modals)) {
        return;
    }
    let rect = layout.rect;
    if rect.width < 12 || rect.height < 6 {
        return;
    }
    let bindings = keys.bindings();
    // "use" for an ability that opens no cursor, "aim" for one that does.
    let verb = if view.row(menu.selected).is_some_and(|row| !row.aim.needs_cursor()) { "use" } else { "aim" };
    let hints = format!("\u{2191}\u{2193} pick \u{2022} {} {verb} \u{2022} {} close", key_name(bindings.cursor.confirm), key_name(bindings.cursor.close));
    clear(&mut terminal, rect, &palette);
    frame(&mut terminal, rect, &layout.title, &hints, &palette);
    let inner = GridRect::new(rect.x + 2, rect.y + 1, rect.width - 4, rect.height - 2);
    let surface = palette.get(Tones::SURFACE);
    let width = inner.width.max(0) as usize;

    // The cursor survives the rebuild, clamped to the rows there are now.
    menu.selected = menu.selected.min(view.rows.len().saturating_sub(1));
    if view.rows.is_empty() {
        terminal.print_on(inner.x, inner.y, &clip("Nothing to call on.", width), palette.get(Tones::MUTED), surface);
        return;
    }
    // Half the height to the rows, the rest to the words about the one
    // picked out, and never fewer than three rows.
    let list_rows = ((inner.height / 2) as usize).max(3).min(view.rows.len());
    let first = menu.selected.saturating_sub(list_rows - 1).min(view.rows.len().saturating_sub(list_rows));
    for (i, row) in view.rows.iter().enumerate().skip(first).take(list_rows) {
        let y = inner.y + (i - first) as i32;
        let selected = i == menu.selected;
        let bg = if selected { palette.get(Tones::SELECT) } else { surface };
        let fg = palette.get(if row.ready() { Tones::TEXT } else { Tones::MUTED });
        terminal.fill(GridRect::new(inner.x, y, inner.width, 1), Cell::new(' ', fg).on(bg));
        // The slot's key at the right edge, the reason beside it.
        let slot = row.slot;
        let edge: usize = if slot.is_some() { 2 } else { 0 };
        if let Some(key) = slot {
            terminal.print_on(inner.right() - 1, y, &key.to_string(), palette.get(Tones::MUTED), bg);
        }
        let tag = row.why.first().cloned().unwrap_or_default();
        terminal.print_on(inner.x, y, &clip(&row.label, width.saturating_sub(tag.chars().count() + 1 + edge)), fg, bg);
        if !tag.is_empty() {
            terminal.print_on(inner.right() - (edge + tag.chars().count()) as i32, y, &tag, palette.get(Tones::BAD), bg);
        }
    }
    let rule_y = inner.y + list_rows as i32;
    for x in inner.x..inner.right() {
        terminal.put(x, rule_y, '\u{2500}', palette.get(Tones::FRAME));
    }
    let Some(row) = view.row(menu.selected) else { return };
    for (y, (line, tone)) in (rule_y + 1..inner.bottom()).zip(describe(row, width)) {
        terminal.print_on(inner.x, y, &clip(&line, width), palette.get(tone), surface);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::Stage;
    use crate::view::target::harness::{abilities, arm};
    use atglyph_bevy::EngineApp;
    use atglyph_bevy::{AbilitiesPlugin, Hotbar, Intent, Use};

    fn staged() -> Stage {
        let mut stage = Stage::new_with((AbilitiesPlugin, crate::TargetViewPlugin, AbilityPanel::new(GridRect::new(0, 0, 44, 16)).title("Knacks")), |app| {
            app.add_engine_effects();
            abilities(app);
        })
        .screen(44, 16);
        stage.tick();
        arm(&mut stage);
        stage.tick();
        stage
    }

    /// The text inside the frame on row `y`, border and padding cut off.
    fn inside(stage: &Stage, y: i32) -> String {
        stage.row(y).trim_start_matches("\u{2502} ").trim_end_matches('\u{2502}').trim_end().to_string()
    }

    #[test]
    fn the_menu_opens_walks_and_describes_the_row_picked_out() {
        let mut stage = staged();
        assert!(stage.rows().iter().all(|r| r.is_empty()), "nothing until the key");
        stage.press(KeyCode::KeyA);
        assert!(stage.row(0).contains(" Knacks "), "{:?}", stage.row(0));
        assert!(inside(&stage, 1).starts_with("bolt") && inside(&stage, 1).ends_with('1'), "the first row, picked out, in slot 1: {:?}", inside(&stage, 1));
        assert!(stage.row(15).contains("pick \u{2022} enter aim \u{2022} esc close"), "{:?}", stage.row(15));
        let body: Vec<String> = (6..15).map(|y| inside(&stage, y)).collect();
        assert_eq!(body[0], "a bolt of force", "the game's words first");
        assert_eq!(body[2], "at a foe, a bolt up to 6 away");
        assert_eq!(body[3], "costs 5 focus");
        assert_eq!(body[4], "3 kinetic");

        stage.press(KeyCode::ArrowDown);
        stage.press(KeyCode::ArrowDown);
        stage.press(KeyCode::ArrowDown);
        let body: Vec<String> = (6..15).map(|y| inside(&stage, y)).collect();
        assert!(inside(&stage, 4).starts_with("dear"), "walked to the fourth row: {:?}", inside(&stage, 4));
        assert!(inside(&stage, 4).ends_with("needs 99 focus 4"), "with why beside its slot: {:?}", inside(&stage, 4));
        assert!(body.contains(&"needs 99 focus".to_string()), "and under it: {body:?}");

        stage.press(KeyCode::Escape);
        assert!(!stage.app.world().resource::<Modals>().any_open());
    }

    #[test]
    fn the_footer_says_use_for_an_ability_that_aims_at_nothing_and_aim_otherwise() {
        let mut stage = staged();
        stage.press(KeyCode::KeyA);
        assert!(stage.row(15).contains("enter aim \u{2022} esc close"), "the bolt aims: {:?}", stage.row(15));
        stage.press(KeyCode::ArrowDown);
        stage.press(KeyCode::ArrowDown);
        assert!(inside(&stage, 3).starts_with("steel"), "walked to the self-aimed row: {:?}", inside(&stage, 3));
        assert!(stage.row(15).contains("pick \u{2022} enter use \u{2022} esc close"), "{:?}", stage.row(15));
        stage.press(KeyCode::ArrowDown);
        assert!(stage.row(15).contains("enter aim"), "an aimed row again: {:?}", stage.row(15));
    }

    #[test]
    fn confirming_a_row_aims_it_and_the_cursor_opens_on_the_nearest_foe() {
        let mut stage = staged();
        stage.actor("them", 't', 2, 0);
        stage.tick();
        let at = stage.at;
        stage.press(KeyCode::KeyA);
        stage.press(KeyCode::Enter);
        let modals = stage.app.world().resource::<Modals>();
        assert!(!modals.is_open(ability_modal(modals)), "the menu closed");
        assert!(modals.is_open(crate::target_modal(modals)), "and the cursor opened in its place");
        assert_eq!(stage.app.world().resource::<crate::TargetView>().cursor, at.offset(2, 0));

        let _ = stage.app.world_mut().resource_mut::<Messages<Intent<Use>>>().drain().count();
        stage.press(KeyCode::Enter);
        let uses: Vec<Use> = stage.app.world_mut().resource_mut::<Messages<Intent<Use>>>().drain().map(|i| i.action).collect();
        assert_eq!(uses.len(), 1, "one use, from the cursor: {uses:?}");
    }

    fn said(stage: &Stage) -> Vec<String> {
        stage.app.world().resource::<crate::log::MessageLog>().iter().map(|line| line.text.clone()).collect()
    }

    #[test]
    fn a_digit_uses_the_ability_in_its_slot() {
        let mut stage = staged();
        stage.actor("them", 't', 2, 0);
        stage.tick();
        let at = stage.at;
        stage.press(KeyCode::Digit1);
        let modals = stage.app.world().resource::<Modals>();
        assert!(!modals.is_open(ability_modal(modals)), "the menu was never opened");
        assert!(modals.is_open(crate::target_modal(modals)), "the cursor opened on slot 1's ability, bolt");
        assert_eq!(stage.app.world().resource::<crate::TargetView>().cursor, at.offset(2, 0));
        stage.press(KeyCode::Escape);

        stage.press(KeyCode::Digit9);
        let modals = stage.app.world().resource::<Modals>();
        assert!(!modals.any_open(), "an empty slot opens nothing");
        assert_eq!(said(&stage), vec!["Nothing on 9."], "and says so, with no turn spent");
        let controls = stage.app.world().resource::<crate::controls::Controls>();
        assert!(controls.find("Abilities", "use the abilities on a slot").is_some(), "listed on the controls screen");
    }

    /// A boon in a hotbar slot, pressed as a player would, opens the cursor
    /// on an ally that is not hurt but lacks it: the foresight is made after
    /// the key's request and before the cursor reads it.
    #[test]
    fn a_hotbar_key_for_a_boon_opens_the_cursor_on_an_ally_it_would_help() {
        let mut stage = staged();
        let bless = stage.app.world().resource::<atglyph_bevy::Abilities>().expect("bless");
        let hearty = stage.app.world().resource::<atglyph_bevy::prelude::Registries>().statuses.expect("hearty");
        let player = stage.player;
        stage.app.world_mut().get_mut::<atglyph_bevy::Grants>(player).unwrap().0.push(bless);
        stage.tick();
        stage.tick();
        stage.app.world_mut().get_mut::<Hotbar>(player).unwrap().slot(Slotted::Ability(bless), 2);
        let ours = stage.app.world().get::<atglyph_bevy::Faction>(player).unwrap().0;
        let friend = stage.actor("friend", 'a', 3, 0);
        stage.app.world_mut().entity_mut(friend).insert(atglyph_bevy::Faction(ours));
        stage.app.world_mut().write_message(atglyph_bevy::status::ApplyStatus {
            target: player,
            status: hearty,
            turns: atglyph_rules::UNTIL_CURED,
            by: None,
            held_by: None,
        });
        stage.tick();
        stage.tick();
        let at = stage.at;
        stage.press(KeyCode::Digit3);
        let modals = stage.app.world().resource::<Modals>();
        assert!(modals.is_open(crate::target_modal(modals)), "the cursor opened");
        assert_eq!(stage.app.world().resource::<crate::TargetView>().cursor, at.offset(3, 0), "on the whole ally the boon would help");
    }

    #[test]
    fn a_digit_pressed_in_the_menu_slots_the_row_there() {
        let mut stage = staged();
        let (bolt, burst) = {
            let bar = stage.app.world().get::<Hotbar>(stage.player).expect("the player has a bar");
            (bar.at(0).unwrap(), bar.at(1).unwrap())
        };
        stage.press(KeyCode::KeyA);
        stage.press(KeyCode::ArrowDown);
        stage.press(KeyCode::Digit5);
        let bar = *stage.app.world().get::<Hotbar>(stage.player).unwrap();
        assert_eq!((bar.at(4), bar.at(1), bar.at(0)), (Some(burst), None, Some(bolt)), "the row picked out moved to 5, leaving its old slot empty");
        let modals = stage.app.world().resource::<Modals>();
        assert!(modals.is_open(ability_modal(modals)), "the menu stays open for the next one");
        assert!(
            inside(&stage, 1).ends_with('1') && inside(&stage, 2).ends_with('5'),
            "each row shows its slot: {:?} {:?}",
            inside(&stage, 1),
            inside(&stage, 2)
        );
    }

    #[test]
    fn an_aim_and_a_shape_read_as_one_phrase() {
        assert_eq!(reach(Aim::Foe, TargetMode::Ball { range: 8, radius: 2 }), "at a foe, a burst of 2 around a point up to 8 away");
        assert_eq!(reach(Aim::Anyone, TargetMode::Ray { range: 6 }), "at anyone, a line through all in its way out to 6");
        assert_eq!(reach(Aim::SelfOnly, TargetMode::Own), "on yourself");
        assert_eq!(reach(Aim::Ally, TargetMode::Bolt { range: 6 }), "at an ally, a bolt up to 6 away");
        assert_eq!(reach(Aim::AllyOrSelf, TargetMode::Adjacent), "at an ally or yourself, beside you");
        assert_eq!(reach(Aim::Ground, TargetMode::Bolt { range: 7 }), "at the ground, a bolt up to 7 away");
        assert_eq!(reach(Aim::Foe, TargetMode::Adjacent), "at a foe, beside you");
    }

    /// A thing in the player's bag with a kept use, built the way a game's
    /// loader builds it; the bar fills a slot with it by itself.
    fn wand(stage: &mut Stage, triggers: &str, left: u16) -> Entity {
        let specs: Vec<atglyph_rules::TriggerSpec> = atglyph_rules::Names::new().load_list(triggers).expect("the triggers parse");
        let built = {
            let world = stage.app.world();
            let names = world.resource::<atglyph_bevy::prelude::Registries>().names();
            atglyph_bevy::Triggers::build(&specs, &[], world.resource::<atglyph_bevy::TriggerKinds>(), world.resource::<atglyph_bevy::EffectKinds>(), &names)
                .expect("the triggers build")
        };
        let consumable = atglyph_bevy::Consumable { left, ..atglyph_bevy::Consumable::new(3, atglyph_bevy::WhenEmpty::Kept) };
        let thing = stage.app.world_mut().spawn((atglyph_bevy::Item, Name::new("wand"), built, consumable)).id();
        let player = stage.player;
        stage.app.world_mut().get_mut::<atglyph_bevy::Inventory>(player).expect("a bag").items.push(thing);
        stage.tick();
        stage.tick();
        assert_eq!(stage.app.world().get::<Hotbar>(player).unwrap().at(4), Some(Slotted::Thing(thing)), "the wand took the first empty slot");
        thing
    }

    const AIMED: &str = r#"[(on: "use", targeting: (mode: Ball(range: 6, radius: 1), aim: Ground), effects: [(kind: "Mend", args: (roll: "1"))])]"#;
    const SELF: &str = r#"[(on: "use", effects: [(kind: "Mend", args: (roll: "1"))])]"#;

    fn charges(stage: &Stage, thing: Entity) -> u16 {
        stage.app.world().get::<atglyph_bevy::Consumable>(thing).unwrap().left
    }

    #[test]
    fn a_slot_key_on_an_aimed_thing_opens_the_cursor() {
        let mut stage = staged();
        let rod = wand(&mut stage, AIMED, 3);
        stage.actor("them", 't', 2, 0);
        stage.tick();
        stage.press(KeyCode::Digit5);
        let modals = stage.app.world().resource::<Modals>();
        assert!(modals.is_open(crate::target_modal(modals)), "the cursor opened");
        assert_eq!(stage.app.world().resource::<crate::TargetView>().using, Some(rod), "on the wand's use");
        assert_eq!(charges(&stage, rod), 3, "nothing spent until it is confirmed");
    }

    #[test]
    fn a_slot_key_on_a_self_use_thing_uses_it_at_once() {
        let mut stage = staged();
        let rod = wand(&mut stage, SELF, 3);
        stage.press(KeyCode::Digit5);
        assert_eq!(charges(&stage, rod), 2, "a charge spent");
        assert!(!stage.app.world().resource::<Modals>().any_open(), "and no screen opened");
    }

    #[test]
    fn a_slot_key_on_a_spent_thing_is_refused_and_spends_no_turn() {
        for triggers in [SELF, AIMED] {
            let mut stage = staged();
            let rod = wand(&mut stage, triggers, 0);
            let now = stage.app.world().resource::<atglyph_bevy::Turns>().now();
            stage.press(KeyCode::Digit5);
            assert_eq!(charges(&stage, rod), 0);
            assert!(!stage.app.world().resource::<Modals>().any_open(), "no screen for {triggers}");
            assert_eq!(stage.app.world().resource::<atglyph_bevy::Turns>().now(), now, "no time passed");
            assert!(stage.app.world().get::<atglyph_bevy::MyTurn>(stage.player).is_some(), "and it is still the player's turn");
            assert_eq!(said(&stage), vec!["The wand is empty."], "and the log says why, for {triggers}");
        }
    }

    /// A thing not yet known is used empty as any other, spends the turn, and
    /// says nothing that would tell the player it was empty.
    #[test]
    fn a_slot_key_on_an_unknown_empty_thing_uses_it_and_spends_the_turn_telling_nothing() {
        let mut stage = staged();
        let rod = wand(&mut stage, SELF, 0);
        stage.app.world_mut().entity_mut(rod).insert(atglyph_bevy::Unknown);
        let now = stage.app.world().resource::<atglyph_bevy::Turns>().now();
        stage.press(KeyCode::Digit5);
        assert!(stage.app.world().resource::<atglyph_bevy::Turns>().now() > now, "the turn was spent");
        assert_eq!(charges(&stage, rod), 0, "and nothing was left to spend");
        assert!(said(&stage).iter().all(|line| !line.contains("empty") && !line.contains("cannot")), "nothing says it was empty: {:?}", said(&stage));
    }

    /// A thing worn to be used and not worn is refused, as the pack refuses it.
    #[test]
    fn a_slot_key_on_a_thing_that_is_worn_to_be_used_and_is_not_says_it_cannot_be_used() {
        let mut stage = staged();
        let rod = wand(&mut stage, SELF, 3);
        stage.app.world_mut().entity_mut(rod).insert(atglyph_bevy::Wearable(atglyph_rules::EquipShape::in_slot(atglyph_rules::SlotId::from_raw(0))));
        let now = stage.app.world().resource::<atglyph_bevy::Turns>().now();
        stage.press(KeyCode::Digit5);
        assert_eq!(charges(&stage, rod), 3, "no charge spent");
        assert_eq!(stage.app.world().resource::<atglyph_bevy::Turns>().now(), now, "no time passed");
        assert_eq!(said(&stage), vec!["You cannot use the wand now."]);
    }

    #[test]
    fn the_abilities_screen_never_lists_a_slotted_thing() {
        let mut stage = staged();
        wand(&mut stage, SELF, 3);
        stage.press(KeyCode::KeyA);
        let rows = stage.app.world().resource::<AbilityView>().rows.iter().map(|r| r.label.clone()).collect::<Vec<_>>();
        assert_eq!(rows, vec!["bolt", "burst", "steel", "dear"], "only abilities");
        assert!(!(0..16).any(|y| stage.row(y).contains("wand")), "and nothing on screen");
    }
}
