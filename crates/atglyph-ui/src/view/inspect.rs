//! The look cursor, and the truthful picture of whatever it is over.
//!
//! Two pieces that only look like one. The cursor is behaviour the engine
//! owns: it opens onto the nearest thing worth looking at, steps with the
//! direction keys, cycles through what is in sight, and stays inside the
//! loaded window. The picture is a view: the subject's name, glyph and
//! health, and a forecast of the fight, run through
//! [`atglyph_rules::forecast`] so the numbers on the panel are the numbers the
//! damage pipeline will produce, for anyone the player could fight: not an
//! ally, and nobody in a peaceful place.
//!
//! The cursor is a modal, declared under the name `inspect`, so a game
//! gates its own movement keys on [`no_modal`](crate::no_modal) and gets
//! the exclusion for free.

use crate::app::UiApp;
use atglyph_bevy::prelude::*;
use atglyph_core::{DiceRoll, Point, geometry};
use atglyph_render::Glyph;
use atglyph_rules::Odds;
use atglyph_rules::Relation;
use atglyph_rules::arms::Scale;
use atglyph_rules::forecast::{Combatant, Duel, duel};
use bevy::prelude::*;

use crate::cursor::{CursorInput, CursorKeys, Steer};
use crate::facet::Facet;
use crate::focus::{Focus, InSight};
use crate::modal::{ModalId, Modals};
use crate::view::{Row, Seems, Strike};

/// The name the inspect cursor's modal is declared under.
pub(crate) const INSPECT_MODAL: &str = "inspect";

/// Where the cursor is and what is under it.
#[derive(Resource, Debug, Default)]
pub struct InspectView {
    /// The world tile the cursor is on.
    pub cursor: Point,
    /// Where the player stands while the cursor is up, `None` while it is
    /// down: where the line to the cell looked at starts.
    pub from: Option<Point>,
    /// What the ground there is called, by the name the game registered
    /// the tile under, or empty for a cell the map does not hold.
    pub ground: String,
    /// Whether the cell is on fire.
    pub burning: bool,
    /// The gas hanging there, by its registered name, when there is one.
    pub gas: Option<String>,
    /// The topmost entity under the cursor, if any.
    pub subject: Option<Row>,
    /// Whether the subject is there only because the player senses it
    /// beyond sight, [`Sensed`]: then `subject` holds its name, glyph and
    /// distance alone, and every other field about it stays empty, since
    /// sensing says that it is there and nothing more. A subject seen is
    /// never sensed.
    pub sensed: bool,
    /// How a fight with the subject is likely to go, when both sides can
    /// be read as combatants and a fight could happen: never with an ally,
    /// and never with anyone standing in a peaceful place.
    ///
    /// Reckoned from what each side truly wears, as the fight would be,
    /// less every figure its [`Seems`] takes off: its armor, its blow and
    /// its shot, the accuracy and the unknown levels of what it attacks
    /// with, and the evasion the other side's chance to hit is reckoned
    /// against. A game whose things are written from a level, so that the
    /// forecast would tell it, keeps a `Seems` on each wearer of a thing
    /// not yet known, and both sides are counted as they seem.
    pub duel: Option<Duel>,
    /// The chance the player's own attack on the subject lands, from where
    /// it stands: a blow when adjacent, a shot while it reaches, with the
    /// accuracy the player's [`Seems`] takes off, against the evasion the
    /// subject's takes off. `None` when nothing reaches or the game's hit
    /// model does not roll.
    pub odds: Option<Odds>,
    /// Whether the forecast and the chance count either side as its
    /// [`Seems`] says it seems rather than as it is, for a game that says
    /// why in its own words.
    pub seeming: bool,
    /// The blow an item under the cursor is swung with, when wielding it
    /// strikes: its [`MeleeAttack`], as the bag lists it.
    pub blow: Option<Strike>,
    /// The shot an item under the cursor fires, when wielding it shoots:
    /// its [`RangedAttack`], with its reach.
    pub shot: Option<Strike>,
    /// The shield the subject holds raised, by its name and what it blocks:
    /// the one [`Loadout::shield`] says a blow is rolled against, which is
    /// also the one the forecast counts. `None` for a subject with none.
    pub shield: Option<(String, atglyph_rules::parts::ShieldDef)>,
    /// What an item under the cursor blocks while worn: its [`Shield`],
    /// which the bag says as `blocks 1 a turn at 50%`. Distinct from
    /// [`shield`](Self::shield), the one a creature holds raised.
    pub blocks: Option<atglyph_rules::parts::ShieldDef>,
    /// The percent an item under the cursor leaves of its wearer's attack
    /// speed while worn, its [`AttackSpeed`], as the bag says it.
    pub attack_speed: Option<u32>,
    /// The [`Armor`] an item under the cursor rolls while worn, or a flat
    /// nought.
    ///
    /// These are read for an [`Item`] alone, from the components
    /// [`Loadout`] reads when a blow is struck, so a look at a thing on the
    /// floor says what the bag would say of it once carried. A monster's
    /// own are in the forecast instead, and a thing not yet known keeps
    /// them to itself, as it does in the bag.
    pub armor: DiceRoll,
    /// What the subject wields, each as a sentence names one, `an axe`:
    /// every worn thing it strikes or shoots with, a launcher with nothing
    /// to launch among them, in slot order and a thing in both hands once.
    /// Empty for anyone who wears nothing and for a thing lying about.
    pub wields: Vec<String>,
    /// What else the subject wears, named the same way: `a cap`, `iron
    /// greaves`.
    pub wears: Vec<String>,
    /// What the game added about the subject.
    pub facets: Vec<Facet>,
    /// Whether the subject is a thing not yet known, [`Unknown`]: a panel
    /// says so where it would say what the thing is, so a look at a thing
    /// tells no more than the bag does.
    pub unknown: bool,
    /// What the game says the subject seems, while it is not yet known,
    /// printed in place of the bare `unknown`, as
    /// [`ItemRow::seems`](crate::view::inventory::ItemRow::seems) is in the
    /// bag. Empty for anything else, and read only while `unknown`.
    pub seems: Vec<Facet>,
}

impl InspectView {
    /// Whether the cursor is over something that can be described.
    pub fn has_subject(&self) -> bool {
        self.subject.is_some()
    }
}

/// Adds the look cursor and keeps [`InspectView`] current.
///
/// Needs [`WorldMap`] for the window the cursor moves in, and
/// [`Registries`] for the damage kinds the forecast resolves through. Its
/// keys are [`CursorKeys`], the ones the targeting cursor answers to.
pub struct InspectViewPlugin;

impl Plugin for InspectViewPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<InspectView>().init_resource::<CursorKeys>().init_resource::<Focus>();
        // `Modals` is plain data, so this plugin makes sure it exists rather
        // than panicking when added before `UiPlugin`.
        app.add_modal(INSPECT_MODAL);
        app.needs::<Registries>("InspectViewPlugin", "`Registries`, with the damage kinds the forecast resolves through")
            .needs::<CombatRules>("InspectViewPlugin", "`CombatRules::new()`, for how the subject stands to the player")
            .add_systems(Update, move_cursor.in_set(EngineSet::Input))
            .add_systems(Update, collect_inspect.in_set(crate::ViewSet::Collect));
    }

    fn finish(&self, app: &mut App) {
        app.depends_on::<crate::UiPlugin>("InspectViewPlugin");
        // Declared once the game has declared its own, so the controls
        // screen lists the game's groups first whatever order the plugins
        // were added in.
        app.add_control(crate::focus::CURSOR_GROUP, "look around", crate::controls::EngineKey::Look);
        crate::focus::declare_cursor_controls(app);
    }
}

/// The id of the inspect modal, for a game gating its own systems.
///
/// # Panics
/// Panics if [`InspectViewPlugin`] was not added.
pub fn inspect_modal(modals: &Modals) -> ModalId {
    modals.get(INSPECT_MODAL).expect("InspectViewPlugin declares the inspect modal")
}

/// Everything the panel names the thing under the cursor by, and whether
/// it is [`Concealed`] or [`Sensed`].
type Subject = (Entity, &'static Position, &'static Name, &'static Glyph, Option<&'static OnMap>, Has<Concealed>, Has<Sensed>);
/// Anything but the player: the cursor describes what you are looking
/// at, and looking at yourself would forecast a duel with yourself.
/// What the player is is the vitals panel's question. Never a prop nobody
/// has spotted, which the map does not draw either.
type NotYou = (Without<Dead>, Without<Player>, Without<Hidden>);

/// Everything the cursor steers by.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Look<'w, 's> {
    input: CursorInput<'w>,
    map: Res<'w, WorldMap>,
    sight: InSight<'w, 's>,
    sighted: Res<'w, crate::focus::Sighted>,
    focus: ResMut<'w, Focus>,
}

/// Opens, closes, steps and cycles the cursor.
///
/// It opens on what is picked out, while that is still in sight, and on the
/// top of the nearby list otherwise: the nearest actor, or the nearest thing
/// when nobody is about. Cycling walks that same list in the same order,
/// things as well as actors, and the [`Focus`] moves with the cursor.
pub(crate) fn move_cursor(mut view: ResMut<InspectView>, mut modals: ResMut<Modals>, mut look: Look) {
    let modal = inspect_modal(&modals);
    let Some((_, origin)) = look.sight.viewer() else { return };

    let toggled = look.input.just_pressed(look.input.keys().look);
    if toggled && !modals.any_open() {
        modals.open(modal);
        let list = look.sighted.list();
        let opens_on = look.focus.within(list).or(list.first()).copied();
        view.cursor = opens_on.map_or(origin, |s| s.at);
        look.focus.set(opens_on.map(|s| s.entity));
        return;
    }
    if !modals.is_top(modal) {
        return;
    }
    if toggled {
        close(&mut modals, modal, &mut look.focus);
        return;
    }
    // Steered on a copy, so the list can be borrowed while the focus moves,
    // and written back only when it did.
    let mut focus = *look.focus;
    let steer = look.input.steer(&mut view.cursor, &mut focus, look.map.window_tiles(), || look.sighted.list().to_vec());
    if focus != *look.focus {
        *look.focus = focus;
    }
    match steer {
        Steer::Close => close(&mut modals, modal, &mut look.focus),
        // Looking spends nothing, so there is nothing to confirm.
        Steer::Confirm | Steer::Moved | Steer::Stay => {}
    }
}

/// Puts the cursor away and lets go of what it was on, by either key.
///
/// Letting go rather than leaving it picked out, as putting an aim away
/// does: a row still lit in the rail and ticks still round a cell read as a
/// cursor that did not close, and cost a second Escape to clear.
fn close(modals: &mut Modals, modal: ModalId, focus: &mut Focus) {
    modals.close_one(modal);
    focus.clear();
}

/// Everything the forecast reads.
#[derive(bevy::ecs::system::SystemParam)]
pub struct Duelists<'w, 's> {
    rules: Res<'w, CombatRules>,
    registries: Res<'w, Registries>,
    stages: Res<'w, DamageStages>,
    modals: Res<'w, Modals>,
    map: Res<'w, WorldMap>,
    focus: Res<'w, Focus>,
    /// What the player sees, the question the map draws by, so the cursor
    /// names nothing the map left out: a thing out of sight, or one
    /// [`Concealed`] in the dark. And what it senses, which the map draws
    /// too, so the cursor names a [`Sensed`] actor there and reads no more.
    sight: PlayerSight<'w, 's>,
    fire: Option<Res<'w, Fire>>,
    gases: Option<Res<'w, Gases>>,
    player: Query<'w, 's, (Entity, &'static Position, Fighter, Option<&'static Faction>), With<Player>>,
    subjects: Query<'w, 's, Subject, NotYou>,
    fighters: Query<'w, 's, (Fighter, Option<&'static Faction>)>,
    /// How many a stack under the cursor holds, for its name.
    stacks: Query<'w, 's, &'static Stack>,
    /// What each side strikes with and meets a blow in, gear included:
    /// the same answer the resolver acts on.
    loadout: Loadout<'w, 's>,
    /// What is a prop rather than a fighter, so a crate gets no forecast.
    props: Query<'w, 's, (), With<atglyph_bevy::Prop>>,
    /// The odds either side lands, by the call the resolver rolls with.
    marks: Marksmanship<'w, 's>,
    /// How fast either side is, by the speed the turns are dealt by.
    speeds: Speeds<'w, 's>,
    /// What the subject is working at.
    work: crate::view::Workings<'w, 's>,
    /// What a shield is called.
    names: Query<'w, 's, &'static Name>,
    /// What is not yet known.
    unknown: Query<'w, 's, (), With<Unknown>>,
    /// What an item is worth, for the lines that say so.
    items: Query<'w, 's, Worth, With<Item>>,
    /// What either side's numbers seem to be, where a game says.
    seems: Query<'w, 's, &'static Seems>,
    /// What the subject has on.
    gear: Gear<'w, 's>,
    /// What either side carries, for the shot a launcher it wears has ready.
    bags: Query<'w, 's, &'static Inventory>,
    /// How that shot flies, by the rule the throw resolver loosens it by.
    throws: atglyph_bevy::Throws<'w, 's>,
}

/// What a worn thing is, as the look names it: what it is called, whether
/// it is a stuff, and whether it strikes, shoots, launches or is put by
/// for want of what it shoots.
type Worn = (&'static Name, Has<crate::narrate::MassNoun>, Has<MeleeAttack>, Has<RangedAttack>, Has<Launcher>, Has<BenchedAttack>);

/// What someone has on, as the look names it.
#[derive(bevy::ecs::system::SystemParam)]
pub struct Gear<'w, 's> {
    equipped: Query<'w, 's, &'static Equipped>,
    worn: Query<'w, 's, Worn, With<Item>>,
}

impl Gear<'_, '_> {
    /// What `who` wields and what else it wears, in slot order, each named
    /// as a sentence names one: a thing it strikes or shoots with is
    /// wielded, a weapon dry or put by among them, and anything else worn.
    fn of(&self, who: Entity) -> (Vec<String>, Vec<String>) {
        let (mut wields, mut wears) = (Vec::new(), Vec::new());
        let Ok(equipped) = self.equipped.get(who) else { return (wields, wears) };
        for (_, item) in equipped.0.worn() {
            let Ok((name, mass, blow, shot, launches, benched)) = self.worn.get(item) else { continue };
            let countability = if mass { atglyph_core::noun::Countability::Mass } else { atglyph_core::noun::Countability::Count };
            let said = atglyph_core::noun::counted_as(name.as_str(), 1, countability);
            if blow || shot || launches || benched { wields.push(said) } else { wears.push(said) }
        }
        (wields, wears)
    }
}

impl Duelists<'_, '_> {
    /// The fight between `me` and `them`, `apart` cells from each other
    /// with `mine` and `theirs` health left, each side counted as its
    /// [`Seems`] says it seems, and `me`'s chance of landing what it would
    /// strike with from here; and whether anything was taken off either
    /// side.
    ///
    /// Both of what each side can do, and the gap between them; the
    /// forecast picks the melee rolls or the shot from that, by the rule
    /// `resolve_attacks` uses, so a droid that only shoots is forecast as
    /// dangerous across the room and harmless once you are on top of it.
    /// The cost goes with whichever it picked, the same charge the resolver
    /// would spend the turn on. A side's shot is its gun's, or else what a
    /// launcher it wears has ready, the launcher's strike to its range, so
    /// an archer is forecast shooting rather than closing to brawl.
    fn forecast(&self, me: Entity, them: Entity, apart: i32, mine: i32, theirs: i32) -> (Duel, Option<Odds>, bool) {
        let (my_seems, their_seems) = (self.seems.get(me).copied().unwrap_or_default(), self.seems.get(them).copied().unwrap_or_default());
        let (my_resists, their_resists) = (self.loadout.resistances(me), self.loadout.resistances(them));
        let (my_launch, their_launch) = (self.launched(me), self.launched(them));
        let (my_blows, my_shots) = (seeming(self.loadout.blows(me), my_seems.blow), seeming(self.shots(me, my_launch.as_ref()), my_seems.shot));
        let (their_blows, their_shots) =
            (seeming(self.loadout.blows(them), their_seems.blow), seeming(self.shots(them, their_launch.as_ref()), their_seems.shot));
        let my_arms = self.arms(me, &my_blows, &my_shots, my_launch.as_ref());
        let their_arms = self.arms(them, &their_blows, &their_shots, their_launch.as_ref());
        // Each side's chance of landing what it would attack with from here,
        // so the forecast counts the misses the roll will make.
        let my_odds = self.marks.at_distance(&self.loadout, me, them, my_launch.as_ref(), Seems::aim(&self.seems, me, them));
        let their_odds = self.marks.at_distance(&self.loadout, them, me, their_launch.as_ref(), Seems::aim(&self.seems, them, me));
        // Each side as it would fight once in reach, so a monster across the
        // room still says what it would take rather than "never"; only a side
        // with no attack at all reads never. The chance to hit stays what it
        // is from here, which is why it is shown only while something
        // reaches.
        let (my_guard, their_guard) = (self.loadout.shield(me).map(|(_, s)| s), self.loadout.shield(them).map(|(_, s)| s));
        // Each side's blows are timed at its attack pace, which is its one
        // speed unless the paces are split.
        let (my_pace, their_pace) = (self.speeds.pace(me, Pace::Attack), self.speeds.pace(them, Pace::Attack));
        // Each side's roll scaled by the level of the thing it would fight
        // with once in reach, at the level its side seems to have.
        let (my_scale, their_scale) =
            (self.scale(me, &my_arms, apart, my_launch.as_ref(), &my_seems), self.scale(them, &their_arms, apart, their_launch.as_ref(), &their_seems));
        let mut asker = Combatant::closing(mine, self.loadout.armor(me).average() - my_seems.armor, my_pace, &my_resists, &my_arms, apart)
            .hitting(my_odds.as_ref().map_or(100, Odds::percent))
            .guarding(my_guard)
            .scaled(my_scale);
        let mut other = Combatant::closing(theirs, self.loadout.armor(them).average() - their_seems.armor, their_pace, &their_resists, &their_arms, apart)
            .hitting(their_odds.as_ref().map_or(100, Odds::percent))
            .guarding(their_guard)
            .scaled(their_scale);
        // A worn attack speed slows the blow the forecast counts, as it
        // slows the one that lands.
        asker.blow_cost = Some(self.loadout.attack_cost(me, asker.blow_cost));
        other.blow_cost = Some(self.loadout.attack_cost(them, other.blow_cost));
        let stages: Vec<&dyn atglyph_rules::DamageStage<Entity>> =
            self.stages.0.iter().map(|s| s.as_ref() as &dyn atglyph_rules::DamageStage<Entity>).collect();
        let forecast = duel(&asker, &other, &self.registries.damage_kinds, &stages);
        (forecast, my_odds, !(my_seems.is_true() && their_seems.is_true()))
    }

    /// What `who`'s attack is scaled by once in reach of a foe `apart`
    /// cells off, as the arm `arms` would fight with is made: the thing it
    /// strikes with for a blow, its gun or the launcher of `launched` for a
    /// shot, each at the level `seems` says it seems to have.
    fn scale(&self, who: Entity, arms: &atglyph_rules::forecast::Arms, apart: i32, launched: Option<&ThrowAs>, seems: &Seems) -> Scale {
        let (with, unknown) = match arms.closing(apart) {
            Some(atglyph_rules::arms::Reach::Melee) => (self.loadout.melee_with(who).and_then(|(from, _)| from), seems.blow_level),
            Some(atglyph_rules::arms::Reach::Ranged) => match launched {
                Some(shot) => (shot.launched, seems.shot_level),
                None => (self.loadout.ranged_with(who).and_then(|(from, _)| from), seems.shot_level),
            },
            None => (None, 0),
        };
        with.map_or(Scale::WHOLE, |item| self.loadout.attack_scale(who, item, unknown))
    }

    /// The shot a launcher `who` wears has ready, when it has no gun of
    /// its own to fire first, as the resolver fires one: the first thing it
    /// carries that the launcher launches, as it flies.
    fn launched(&self, who: Entity) -> Option<ThrowAs> {
        if self.loadout.ranged(who).is_some() {
            return None;
        }
        self.throws.launched(who, &self.bags.get(who).ok()?.items).map(|(_, t)| t)
    }

    /// Every roll one shot by `who` lands: `launched`'s strike alone, as a
    /// thing loosed lands, or the gun's and its extra strikes.
    fn shots(&self, who: Entity, launched: Option<&ThrowAs>) -> Vec<(atglyph_rules::damage::DamageKindId, atglyph_core::DiceRoll)> {
        match launched {
            Some(shot) => shot.strike.into_iter().collect(),
            None => self.loadout.shots(who),
        }
    }

    /// What `who` can do at any distance, its shot `launched`'s, at its
    /// range and the ordinary turn a throw costs, when it has one.
    fn arms<'a>(
        &self,
        who: Entity,
        blows: &'a [(atglyph_rules::damage::DamageKindId, atglyph_core::DiceRoll)],
        shots: &'a [(atglyph_rules::damage::DamageKindId, atglyph_core::DiceRoll)],
        launched: Option<&ThrowAs>,
    ) -> atglyph_rules::forecast::Arms<'a> {
        let arms = self.loadout.arms(who, blows, shots);
        match launched {
            Some(shot) => atglyph_rules::forecast::Arms {
                ranged_cost: None,
                ranged_penetration: shot.penetration,
                ranged_scale_pct: self.loadout.scale_pct(who, shot.scales_with),
                range: shot.range,
                ..arms
            },
            None => arms,
        }
    }
}

/// The rolls one blow or shot lands as they seem: `unseen` off the first,
/// the blow or the shot itself, and any extra strikes as they are.
fn seeming(
    mut rolls: Vec<(atglyph_rules::damage::DamageKindId, atglyph_core::DiceRoll)>,
    unseen: i32,
) -> Vec<(atglyph_rules::damage::DamageKindId, atglyph_core::DiceRoll)> {
    if let Some((_, dice)) = rolls.first_mut() {
        dice.bonus -= unseen;
    }
    rolls
}

/// What an item is worth: the armor it lends, what wielding it strikes and
/// shoots with, what it blocks and the attack speed it leaves.
type Worth = (
    Option<&'static Armor>,
    Option<&'static MeleeAttack>,
    Option<&'static RangedAttack>,
    Option<&'static atglyph_bevy::Shield>,
    Option<&'static atglyph_bevy::AttackSpeed>,
);

/// What a side of a duel is made of, apart from what its [`Loadout`] says
/// and how fast [`Speeds`] says it is.
type Fighter = Option<&'static Health>;

/// Fills [`InspectView`] from whatever the cursor is over.
///
/// The forecast's armor, resistances and blows come from each side's
/// [`Loadout`], so a jerkin the subject wears and a blade the player wields
/// count in the panel exactly as they will in the fight, and its speed from
/// [`Speeds`], so haste counts as the turns count it.
///
/// No fight is forecast with an ally, nor with one of a side the player's
/// [`spares`](CombatRules::spares), nor with anyone standing in a
/// [`peaceful`](atglyph_bevy::PlaceBuild::peaceful) place, where no blow lands:
/// the odds of a fight that cannot happen are nothing a player is asking.
/// A neutral subject is forecast as a hostile one is, since a rat that
/// ignores the player can still be fought.
pub(crate) fn collect_inspect(mut view: ResMut<InspectView>, duelists: Duelists) {
    view.from = None;
    view.subject = None;
    view.sensed = false;
    view.duel = None;
    view.odds = None;
    view.seeming = false;
    view.facets.clear();
    view.seems.clear();
    view.ground.clear();
    view.burning = false;
    view.gas = None;
    view.unknown = false;
    view.blow = None;
    view.shot = None;
    view.armor = DiceRoll::flat(0);
    view.wields.clear();
    view.wears.clear();
    view.shield = None;
    view.blocks = None;
    view.attack_speed = None;
    if !duelists.modals.is_open(inspect_modal(&duelists.modals)) {
        return;
    }
    let Ok((me, origin, mine, my_faction)) = duelists.player.single() else { return };
    view.from = Some(origin.0);
    // The ground first, since it is there whether or not anything stands
    // on it: what a burnt cell is now, and what hangs in the air over it.
    let cursor = view.cursor;
    if let Some(stack) = duelists.map.stack(cursor) {
        // What the map draws there, so the panel and the map agree.
        view.ground = duelists.map.tables().names.get(stack.drawn(duelists.map.tables()).top().index()).cloned().unwrap_or_default();
    }
    view.burning = duelists.fire.as_deref().is_some_and(|f| f.is_burning(cursor));
    view.gas = duelists.gases.as_deref().and_then(|g| g.densest(cursor)).map(|(gas, _)| duelists.registries.gases.name(gas).to_string());
    // What the cursor picked out, when that is here, so Tab onto the second
    // of two things on one tile describes the second. Otherwise the topmost
    // glyph, the one the map drew, so the panel and the map never disagree
    // about what is being pointed at. Something sensed only when nothing
    // there is seen, since the map draws what is seen over it.
    let focused = duelists.focus.get();
    let under = duelists
        .subjects
        .iter()
        .filter(|(_, pos, ..)| pos.0 == cursor)
        .filter_map(|subject| {
            let (_, pos, _, _, on, concealed, sensed) = subject;
            let seen = duelists.sight.shows(pos.0, on, concealed);
            (seen || duelists.sight.senses(pos.0, on, concealed, sensed)).then_some((seen, subject))
        })
        .max_by_key(|(seen, (entity, _, _, glyph, ..))| (*seen, Some(*entity) == focused, glyph.layer));
    let Some((seen, (entity, pos, name, glyph, on, _, _))) = under else { return };
    let count = duelists.stacks.get(entity).map_or(1, |s| s.count);
    let mut row = Row::new(entity, atglyph_core::noun::listed(name.as_str(), count), *glyph).at(geometry::chebyshev(origin.0, pos.0));
    // Sensed, it is named and placed, and nothing is read that only seeing
    // it would tell: not its health, its side, its work or its gear.
    if !seen {
        view.subject = Some(row);
        view.sensed = true;
        return;
    }
    let theirs = duelists.fighters.get(entity).ok();
    if let Some((health, _)) = theirs {
        row.health = health.map(|h| (h.current, h.max));
    }
    if let (Some(mine_f), Some((_, Some(theirs_f)))) = (my_faction, theirs) {
        row.relation = Some(duelists.rules.factions.relation(mine_f.0, theirs_f.0));
    }
    row.work = duelists.work.row(entity);
    let relation = row.relation;
    view.subject = Some(row);
    (view.wields, view.wears) = duelists.gear.of(entity);
    view.unknown = duelists.unknown.contains(entity);
    view.shield = duelists.loadout.shield(entity).and_then(|(item, def)| Some((duelists.names.get(item).ok()?.as_str().to_string(), def)));
    if let Ok((armor, melee, ranged, shield, speed)) = duelists.items.get(entity)
        && !view.unknown
    {
        // The thing's own numbers, as the bag lists them: what a wearer adds
        // to its blow is the wearer's, and the forecast counts it.
        let strike = |kind, dice, range| Strike { kind: duelists.registries.damage_kinds.name(kind).to_string(), dice, range, also: None };
        view.blow = melee.map(|m| strike(m.kind, m.dice, None));
        view.shot = ranged.map(|r| strike(r.kind, r.dice, Some(r.range)));
        view.armor = armor.map(|a| a.0).unwrap_or_default();
        view.blocks = shield.map(|s| s.0);
        view.attack_speed = speed.map(|s| s.0);
    }

    // A prop is never duelled, whatever health it carries. A crate has
    // health so it can be broken, not so a panel can work out how many
    // blows it needs and how long it will take to kill you back; the
    // forecast is about a fight, and a crate does not fight.
    if duelists.props.contains(entity) {
        return;
    }
    if relation == Some(Relation::Allied) || duelists.map.is_peaceful(on.map_or(MapId::ZERO, |m| m.0)) {
        return;
    }
    // Nor with one of a side the player's spares, whose blows never land
    // on them, by the combat rules' own answer.
    if duelists.rules.spares_side(my_faction.map(|f| f.0), theirs.and_then(|(_, f)| f).map(|f| f.0)) {
        return;
    }
    let Some((subject, _)) = theirs else { return };
    let (Some(my_health), Some(their_health)) = (mine, subject) else { return };
    let apart = geometry::chebyshev(origin.0, pos.0);
    let (forecast, odds, seeming) = duelists.forecast(me, entity, apart, my_health.current, their_health.current);
    view.odds = odds;
    view.duel = Some(forecast);
    view.seeming = seeming;
}

/// Whether the subject is something the player is at odds with, for a
/// panel deciding whether the forecast is worth printing.
pub fn is_a_threat(view: &InspectView) -> bool {
    view.subject.as_ref().is_some_and(|s| s.relation == Some(Relation::Hostile))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::Stage;
    use atglyph_rules::forecast::Outlook;
    use bevy::ecs::system::RunSystemOnce;

    fn stage() -> Stage {
        let mut stage = Stage::new(InspectViewPlugin);
        stage.tick();
        stage
    }

    #[test]
    fn inspect_gives_the_chance_of_the_players_own_attack_from_where_it_stands() {
        let mut stage = Stage::new_with(InspectViewPlugin, |app| {
            app.insert_resource(atglyph_bevy::HitRules(Box::new(atglyph_rules::Percent::new(5, 16, 30))));
        });
        let (player, kind) = (stage.player, stage.kind);
        stage.app.world_mut().entity_mut(player).insert(RangedAttack::new(kind, atglyph_core::DiceRoll::flat(2), 12).effective_to(3));
        stage.actor("droid", 'd', 5, 0);
        stage.actor("rat", 'r', 1, 0);
        stage.tick();
        stage.press(CursorKeys::default().look);
        let odds = stage.app.world().resource::<InspectView>().odds.clone().expect("a blow");
        assert_eq!((odds.percent(), odds.lines.len()), (100, 0), "a blow reads no range and no light");
        stage.press(CursorKeys::default().next);
        let odds = stage.app.world().resource::<InspectView>().odds.clone().expect("a shot reaches");
        assert_eq!(odds.percent(), 90, "two tiles past effective, in a world with no lighting");
    }

    /// The look panel reads the odds from the same call the roll uses, so
    /// a sleeping target with an evasion of fifty reads as the resolver
    /// rolls it: none, with the rule on.
    #[test]
    fn the_odds_shown_for_an_unaware_target_are_the_odds_rolled() {
        let mut stage = Stage::new_with(InspectViewPlugin, |app| {
            app.insert_resource(atglyph_bevy::HitRules(Box::new(atglyph_rules::Percent::new(5, 16, 30))));
        });
        let stats = atglyph_rules::Registry::from_defs(vec![atglyph_rules::StatDef::new("evasion", 0)]).unwrap();
        let evasion = stats.expect("evasion");
        let statuses = atglyph_rules::Registry::from_defs(vec![atglyph_rules::StatusDef::new("asleep").sleeps()]).unwrap();
        let asleep = statuses.expect("asleep");
        {
            let mut registries = stage.app.world_mut().resource_mut::<Registries>();
            registries.stats = stats;
            registries.statuses = statuses.clone();
        }
        let mut rules = stage.app.world_mut().resource_mut::<CombatRules>();
        rules.evasion = Some(evasion);
        rules.unaware_cannot_dodge = true;
        let rat = stage.actor("rat", 'r', 1, 0);
        let mut block = atglyph_rules::Stats::new();
        block.set_base(evasion, 50);
        let mut sleeping = atglyph_rules::Statuses::default();
        sleeping.apply(asleep, atglyph_rules::UNTIL_CURED, None, &statuses, &mut atglyph_rules::Stats::new());
        stage.app.world_mut().entity_mut(rat).insert((StatBlock(block), ActiveStatuses(sleeping)));
        stage.tick();
        stage.press(CursorKeys::default().look);
        let shown = stage.app.world().resource::<InspectView>().odds.clone().expect("a blow").percent();
        let player = stage.player;
        let rolled = stage
            .app
            .world_mut()
            .run_system_once(move |marks: Marksmanship| marks.odds(player, rat, atglyph_bevy::Attempt::Blow, 0, Scale::WHOLE, 0).map(|o| o.percent()))
            .unwrap();
        assert_eq!((shown, rolled), (100, Some(100)), "the panel shows what the roll uses: a sleeper cannot dodge");
    }

    /// A look from the player at a rat beside it, each with an evasion
    /// and, given a second figure, a `Seems` saying that much of it is not
    /// known, under a percent model: the player's chance, the forecast, and
    /// whether the view says it is seeming.
    fn look_with_evasion(mine: (i32, Option<i32>), theirs: (i32, Option<i32>)) -> (Option<u32>, Duel, bool) {
        let mut stage = Stage::new_with(InspectViewPlugin, |app| {
            app.insert_resource(atglyph_bevy::HitRules(Box::new(atglyph_rules::Percent::new(5, 16, 30))));
        });
        let stats = atglyph_rules::Registry::from_defs(vec![atglyph_rules::StatDef::new("evasion", 0)]).unwrap();
        let evasion = stats.expect("evasion");
        stage.app.world_mut().resource_mut::<Registries>().stats = stats;
        stage.app.world_mut().resource_mut::<CombatRules>().evasion = Some(evasion);
        let rat = stage.actor("rat", 'r', 1, 0);
        for (who, (its, unseen)) in [(stage.player, mine), (rat, theirs)] {
            let mut block = atglyph_rules::Stats::new();
            block.set_base(evasion, its);
            stage.app.world_mut().entity_mut(who).insert(StatBlock(block));
            if let Some(unseen) = unseen {
                stage.app.world_mut().entity_mut(who).insert(Seems { evasion: unseen, ..Default::default() });
            }
        }
        stage.tick();
        stage.press(CursorKeys::default().look);
        let view = stage.app.world().resource::<InspectView>();
        (view.odds.as_ref().map(Odds::percent), view.duel.expect("a duel"), view.seeming)
    }

    /// The look's chance and forecast count each side's evasion as its
    /// `Seems` leaves it, both ways: a rat of forty evasion, thirty of it
    /// unseen, is looked at as a rat of ten, and a player of forty, thirty
    /// of it unseen, is forecast struck as a player of ten.
    #[test]
    fn the_look_reckons_both_sides_odds_against_the_evasion_their_seems_leaves() {
        let (odds, duel, said) = look_with_evasion((0, None), (40, Some(30)));
        let (plain_odds, plain_duel, plain_said) = look_with_evasion((0, None), (10, None));
        assert_eq!((odds, duel, said), (plain_odds, plain_duel, true), "my odds against them, as they seem");
        assert_eq!((plain_odds, plain_said), (Some(90), false));
        assert_ne!(look_with_evasion((0, None), (40, None)).0, odds, "their true evasion is another chance");
        let (_, duel, said) = look_with_evasion((40, Some(30)), (0, None));
        let (_, plain_duel, _) = look_with_evasion((10, None), (0, None));
        assert_eq!((duel, said), (plain_duel, true), "their odds against me, as I seem");
        assert_ne!(look_with_evasion((40, None), (0, None)).1, duel, "my true evasion is another fight");
    }

    /// The `Seems` is the look's alone: a blow struck at a rat whose whole
    /// hundred evasion is unseen misses as the truth says, though the look
    /// shows it certain, and one at a rat of none whose `Seems` says a
    /// hundred more is there lands, though the look shows no chance.
    #[test]
    fn a_blow_struck_rolls_against_the_true_evasion_whatever_the_targets_seems() {
        let struck = |its: i32, unseen: i32| {
            let mut stage = Stage::new_with(InspectViewPlugin, |app| {
                app.insert_resource(atglyph_bevy::HitRules(Box::new(atglyph_rules::Percent::new(5, 16, 30))));
            });
            let stats = atglyph_rules::Registry::from_defs(vec![atglyph_rules::StatDef::new("evasion", 0)]).unwrap();
            let evasion = stats.expect("evasion");
            stage.app.world_mut().resource_mut::<Registries>().stats = stats;
            stage.app.world_mut().resource_mut::<CombatRules>().evasion = Some(evasion);
            let rat = stage.actor("rat", 'r', 1, 0);
            let mut block = atglyph_rules::Stats::new();
            block.set_base(evasion, its);
            stage.app.world_mut().entity_mut(rat).insert((StatBlock(block), Seems { evasion: unseen, ..Default::default() }));
            stage.tick();
            stage.press(CursorKeys::default().look);
            let shown = stage.app.world().resource::<InspectView>().odds.as_ref().map(Odds::percent);
            let player = stage.player;
            stage.app.world_mut().write_message(Intent::new(player, Attack(rat)));
            stage.tick();
            (shown, stage.app.world().get::<Health>(rat).expect("a rat").current < 10)
        };
        assert_eq!(struck(100, 100), (Some(100), false), "shown certain, and missed");
        assert_eq!(struck(0, -100), (Some(0), true), "shown hopeless, and landed");
    }

    #[test]
    fn with_no_model_inspect_gives_no_chance() {
        let mut stage = stage();
        stage.actor("rat", 'r', 1, 0);
        stage.tick();
        stage.press(CursorKeys::default().look);
        assert!(stage.app.world().resource::<InspectView>().subject.is_some());
        assert_eq!(stage.app.world().resource::<InspectView>().odds, None);
    }

    #[test]
    fn the_cursor_opens_on_the_nearest_actor_and_closes_back_to_the_world() {
        let mut stage = stage();
        stage.actor("far one", 'f', 6, 0);
        stage.actor("near one", 'n', 2, 0);
        stage.tick();
        assert!(!stage.app.world().resource::<Modals>().any_open(), "nothing is open until the key");

        stage.press(CursorKeys::default().look);
        let view = stage.app.world().resource::<InspectView>();
        assert_eq!(view.cursor, stage.at.offset(2, 0), "it opens on the nearest thing worth looking at");
        assert_eq!(view.subject.as_ref().map(|s| s.label.as_str()), Some("near one"));
        assert!(stage.app.world().resource::<Modals>().any_open(), "and the world does not have the keys");

        stage.press(CursorKeys::default().close);
        assert!(!stage.app.world().resource::<Modals>().any_open());
        assert!(stage.app.world().resource::<InspectView>().subject.is_none(), "a closed cursor describes nothing");
    }

    /// Closing the cursor lets go of what it was on, the way putting an aim
    /// away does: one Escape, and nothing is left picked out in the rail or
    /// marked on the map.
    #[test]
    fn closing_the_cursor_leaves_nothing_picked_out() {
        let mut stage = stage();
        stage.actor("near one", 'n', 2, 0);
        stage.tick();
        stage.press(CursorKeys::default().look);
        assert!(stage.app.world().resource::<Focus>().get().is_some(), "the cursor picks out what it is on");
        stage.press(CursorKeys::default().close);
        assert!(!stage.app.world().resource::<Modals>().any_open());
        assert_eq!(stage.app.world().resource::<Focus>().get(), None, "and one Escape lets go of it");
    }

    #[test]
    fn cycling_walks_the_actors_in_sight_by_distance_and_comes_back_round() {
        let mut stage = stage();
        stage.actor("far one", 'f', 6, 0);
        stage.actor("near one", 'n', 2, 0);
        stage.tick();
        stage.press(CursorKeys::default().look);
        let seen = |stage: &Stage| stage.app.world().resource::<InspectView>().subject.as_ref().map(|s| s.label.clone());
        assert_eq!(seen(&stage).as_deref(), Some("near one"));
        stage.press(CursorKeys::default().next);
        assert_eq!(seen(&stage).as_deref(), Some("far one"));
        stage.press(CursorKeys::default().next);
        assert_eq!(seen(&stage).as_deref(), Some("near one"), "and round again");
    }

    #[test]
    fn tab_stops_on_things_as_well_as_actors_in_the_order_the_nearby_list_prints() {
        let mut stage = stage();
        stage.actor("near one", 'n', 2, 0);
        stage.thing("a coin", '$', 1, 0);
        stage.tick();
        stage.press(CursorKeys::default().look);
        let seen = |stage: &Stage| stage.app.world().resource::<InspectView>().subject.as_ref().map(|s| s.label.clone());
        assert_eq!(seen(&stage).as_deref(), Some("near one"), "actors first, though the coin is nearer");
        stage.press(CursorKeys::default().next);
        assert_eq!(seen(&stage).as_deref(), Some("a coin"));
        stage.press(CursorKeys::default().next);
        assert_eq!(seen(&stage).as_deref(), Some("near one"), "and round again");
    }

    #[test]
    fn tab_onto_the_second_of_two_things_on_one_tile_describes_that_one() {
        let mut stage = stage();
        stage.actor("crab", 'c', 1, 0);
        stage.thing("a coin", '$', 1, 0);
        stage.tick();
        stage.press(CursorKeys::default().look);
        let seen = |stage: &Stage| stage.app.world().resource::<InspectView>().subject.as_ref().map(|s| s.label.clone());
        assert_eq!(seen(&stage).as_deref(), Some("crab"), "the one drawn on top");
        stage.press(CursorKeys::default().next);
        assert_eq!(stage.app.world().resource::<InspectView>().cursor, stage.at.offset(1, 0), "the same tile");
        assert_eq!(seen(&stage).as_deref(), Some("a coin"), "but the coin beneath it");
    }

    #[test]
    fn the_cursor_opens_on_the_row_picked_out_and_lets_go_of_it_when_closed() {
        let mut stage = Stage::new((InspectViewPlugin, crate::NearbyViewPlugin));
        stage.actor("near one", 'n', 2, 0);
        let far = stage.actor("far one", 'f', 6, 0);
        stage.tick();
        let keys = CursorKeys::default();
        stage.press(keys.next);
        stage.press(keys.next);
        assert_eq!(stage.app.world().resource::<Focus>().get(), Some(far), "Tab with nothing open walks the list");

        stage.press(keys.look);
        assert_eq!(stage.app.world().resource::<InspectView>().subject.as_ref().map(|s| s.label.as_str()), Some("far one"), "opened on the row picked out");
        stage.press(keys.close);
        assert_eq!(stage.app.world().resource::<Focus>().get(), None, "closing lets go of it");

        stage.press(keys.look);
        stage.press(KeyCode::ArrowRight);
        stage.press(keys.close);
        assert_eq!(stage.app.world().resource::<Focus>().get(), None, "the cursor was left on bare ground");
    }

    #[test]
    fn a_step_moves_one_tile_and_the_subject_changes_with_it() {
        let mut stage = stage();
        stage.actor("east of you", 'e', 1, 0);
        stage.tick();
        stage.press(CursorKeys::default().look);
        assert_eq!(stage.app.world().resource::<InspectView>().subject.as_ref().map(|s| s.label.clone()).as_deref(), Some("east of you"));
        stage.press(KeyCode::ArrowRight);
        let view = stage.app.world().resource::<InspectView>();
        assert_eq!(view.cursor, stage.at.offset(2, 0));
        assert!(view.subject.is_none(), "one tile further there is nothing");
    }

    /// A thing not yet known under the cursor is described as unknown,
    /// and a known one beside it is not.
    #[test]
    fn a_thing_not_yet_known_under_the_cursor_is_described_as_unknown() {
        let mut stage = stage();
        let vial = stage.thing("murky vial", '!', 1, 0);
        stage.thing("coin", '$', 2, 0);
        stage.app.world_mut().entity_mut(vial).insert(atglyph_bevy::Unknown);
        stage.tick();
        stage.press(CursorKeys::default().look);
        let view = stage.app.world().resource::<InspectView>();
        assert_eq!((view.subject.as_ref().map(|s| s.label.as_str()), view.unknown), (Some("murky vial"), true));
        stage.press(CursorKeys::default().next);
        let view = stage.app.world().resource::<InspectView>();
        assert_eq!((view.subject.as_ref().map(|s| s.label.as_str()), view.unknown), (Some("coin"), false));
    }

    #[test]
    fn the_cursor_over_nothing_describes_nothing_and_never_yourself() {
        let mut stage = stage();
        stage.press(CursorKeys::default().look);
        // Nothing in sight, so the cursor opens on the player's own tile.
        let view = stage.app.world().resource::<InspectView>();
        assert_eq!(view.cursor, stage.at);
        assert!(view.subject.is_none(), "you are not something you look at");
        assert!(view.duel.is_none(), "and never a duel with yourself");
    }

    /// A crate has health so it can be broken, not so the panel can work
    /// out a fight with it: a prop is named and its health shown, and no
    /// forecast is run.
    #[test]
    fn a_prop_under_the_cursor_is_named_but_never_duelled() {
        let mut stage = stage();
        let at = stage.at.offset(2, 0);
        stage.app.world_mut().spawn((
            atglyph_bevy::Prop,
            Name::new("supply crate"),
            Position(at),
            Health::full(6),
            atglyph_render::Glyph::new('&', Color::WHITE).on_layer(2),
        ));
        stage.tick();
        stage.press(CursorKeys::default().look);
        stage.tick();
        let view = stage.app.world().resource::<InspectView>();
        assert_eq!(view.subject.as_ref().map(|r| r.label.as_str()), Some("supply crate"), "named, and pointed at");
        assert_eq!(view.subject.as_ref().and_then(|r| r.health), Some((6, 6)), "with what it takes to break it");
        assert!(view.duel.is_none(), "and no forecast of a fight a crate cannot have");
    }

    /// An item under the cursor says what it is worth, as the bag says
    /// it: the blow it is swung with, the shot it fires and the armor it
    /// lends, each from its own component; a thing with none says none,
    /// and a thing not yet known says nothing of its numbers.
    #[test]
    fn an_item_under_the_cursor_says_its_blow_its_shot_and_its_armor() {
        let mut stage = stage();
        let kind = stage.kind;
        let glyph = atglyph_render::Glyph::new(')', Color::WHITE).on_layer(2);
        let lay = |stage: &mut Stage, dx: i32, thing: (Name, Option<Armor>, Option<MeleeAttack>, Option<RangedAttack>)| {
            let at = stage.at.offset(dx, 0);
            let (name, armor, melee, ranged) = thing;
            let mut item = stage.app.world_mut().spawn((Item, name, Position(at), glyph));
            if let Some(armor) = armor {
                item.insert(armor);
            }
            if let Some(melee) = melee {
                item.insert(melee);
            }
            if let Some(ranged) = ranged {
                item.insert(ranged);
            }
            item.id()
        };
        lay(&mut stage, 1, (Name::new("dagger"), None, Some(MeleeAttack::new(kind, atglyph_core::DiceRoll::new(2, 4))), None));
        lay(&mut stage, -2, (Name::new("coat"), Some(Armor(DiceRoll::new(1, 8))), None, None));
        lay(&mut stage, 3, (Name::new("sling"), None, None, Some(RangedAttack::new(kind, atglyph_core::DiceRoll::new(1, 6), 5))));
        let ring = lay(&mut stage, -4, (Name::new("ring"), Some(Armor::flat(1)), None, None));
        stage.app.world_mut().entity_mut(ring).insert(Unknown);
        lay(&mut stage, 5, (Name::new("pebble"), None, None, None));
        stage.tick();
        let numbers = |stage: &Stage| {
            let view = stage.app.world().resource::<InspectView>();
            let label = view.subject.as_ref().map(|r| r.label.clone()).unwrap_or_default();
            (label, view.blow.as_ref().map(|s| s.dice), view.shot.as_ref().map(|s| (s.dice, s.range)), view.armor.to_string())
        };
        let kind_name = stage.app.world().resource::<Registries>().damage_kinds.name(kind).to_string();
        stage.press(CursorKeys::default().look);
        assert_eq!(numbers(&stage), ("dagger".into(), Some(atglyph_core::DiceRoll::new(2, 4)), None, "0".into()), "a blade's blow");
        assert_eq!(stage.app.world().resource::<InspectView>().blow.as_ref().map(|s| s.kind.clone()), Some(kind_name), "in its kind's name");
        stage.press(CursorKeys::default().next);
        assert_eq!(numbers(&stage), ("coat".into(), None, None, "1d8".into()), "a coat's armor, as its dice");
        stage.press(CursorKeys::default().next);
        assert_eq!(numbers(&stage), ("sling".into(), None, Some((atglyph_core::DiceRoll::new(1, 6), Some(5))), "0".into()), "a sling's shot and its reach");
        stage.press(CursorKeys::default().next);
        assert_eq!(numbers(&stage), ("ring".into(), None, None, "0".into()), "a thing not yet known keeps its numbers to itself");
        stage.press(CursorKeys::default().next);
        assert_eq!(numbers(&stage), ("pebble".into(), None, None, "0".into()), "and a thing with none has none");
    }

    /// What the cursor names on its cell when the cell's ground is
    /// `ground`, the plain floor if `None`, with `lying` on it.
    fn named_on(ground: Option<atglyph_grid::TileProps>, lying: atglyph_grid::TileProps) -> String {
        let mut stage = stage();
        let mut tiles = atglyph_grid::TileRegistry::standard();
        let ground = match ground {
            Some(g) => tiles.register(g).unwrap(),
            None => tiles.expect("floor"),
        };
        let lying = tiles.register(lying).unwrap();
        let at = stage.at;
        let here = stage.app.world().resource::<WorldMap>().current();
        let mut surface = atglyph_grid::SurfaceLayer::default();
        surface.set(at, Some(lying));
        let mut map = WorldMap::new(tiles.tables());
        map.install_place(
            here,
            atglyph_bevy::PlaceBuild {
                surface,
                terrain: atglyph_grid::Terrain::filled(at.x + 4, at.y + 4, ground),
                entry: at,
                exit: None,
                landings: Vec::new(),
                spots: Vec::new(),
                locks: Vec::new(),
                secrets: Vec::new(),
                ambient: atglyph_grid::Light::DARK,
                peaceful: false,
            },
        );
        map.switch_to(here);
        stage.app.insert_resource(map);
        stage.tick();
        stage.press(CursorKeys::default().look);
        stage.app.world().resource::<InspectView>().ground.clone()
    }

    /// What lies on the ground is what is seen there, so it is what the
    /// cursor names.
    #[test]
    fn the_cursor_names_what_lies_on_the_ground_over_the_ground_itself() {
        assert_eq!(named_on(None, atglyph_grid::TileProps::floor("growth").on_surface()), "growth");
    }

    /// A ground that outranks what lies on it is what the map draws there,
    /// so the cursor names it, and the panel and the map never disagree.
    #[test]
    fn the_cursor_names_the_ground_when_it_outranks_what_lies_on_it() {
        use atglyph_grid::TileProps;
        let plate = || Some(TileProps::floor("plate").rank(50));
        assert_eq!(named_on(plate(), TileProps::floor("growth").on_surface()), "plate", "a weaker rank lies hidden");
        assert_eq!(named_on(plate(), TileProps::floor("growth").on_surface().rank(50)), "growth", "an equal one is named");
    }

    /// The ground is always something: the cursor names the tile it is
    /// over, and says when it burns.
    #[test]
    fn the_cursor_names_the_ground_and_whether_it_burns() {
        let mut stage = Stage::new_with((InspectViewPlugin, atglyph_bevy::FirePlugin), |app| {
            app.insert_resource(atglyph_bevy::FireRules::new());
        });
        stage.press(CursorKeys::default().look);
        let view = stage.app.world().resource::<InspectView>();
        assert_eq!(view.ground, "floor", "the floor, by the name it was registered under");
        assert!(!view.burning);
        let at = stage.at;
        stage.app.world_mut().write_message(atglyph_bevy::Kindle { at, turns: 3 });
        stage.app.world_mut().write_message(atglyph_bevy::Intent::new(stage.player, atglyph_bevy::Wait));
        stage.tick();
        stage.tick();
        assert!(stage.app.world().resource::<InspectView>().burning, "and it burns now");
    }

    /// Nobody forecasts a fight with a friend: an ally under the cursor is
    /// named, its health shown and its side said, and no duel is run.
    #[test]
    fn an_ally_under_the_cursor_is_never_forecast_as_a_fight() {
        let mut stage = stage();
        let friend = stage.actor("a friend", 'f', 1, 0);
        let ours = stage.app.world().get::<Faction>(stage.player).expect("the player's side").0;
        stage.app.world_mut().entity_mut(friend).insert(Faction(ours));
        stage.tick();
        stage.press(CursorKeys::default().look);
        let view = stage.app.world().resource::<InspectView>();
        let row = view.subject.as_ref().expect("the friend, pointed at");
        assert_eq!((row.label.as_str(), row.relation), ("a friend", Some(Relation::Allied)));
        assert_eq!((view.duel, view.odds.is_some()), (None, false), "and no fight forecast with them");
    }

    /// Nobody forecasts a fight that cannot happen: a foe of a side the
    /// player's spares is named, its side said, and no duel is run, since
    /// no blow of the player's lands on one.
    #[test]
    fn a_foe_the_player_spares_is_never_forecast_as_a_fight() {
        let mut stage = stage();
        let ours = stage.app.world().get::<Faction>(stage.player).expect("the player's side").0;
        let side = atglyph_rules::FactionId::from_raw(2);
        let rules = std::mem::take(&mut *stage.app.world_mut().resource_mut::<CombatRules>());
        stage.app.insert_resource(rules.hostile(ours, side).spares(ours, side));
        let spared = stage.actor("a townsman", 't', 1, 0);
        stage.app.world_mut().entity_mut(spared).insert(Faction(side));
        stage.tick();
        stage.press(CursorKeys::default().look);
        let view = stage.app.world().resource::<InspectView>();
        let row = view.subject.as_ref().expect("the townsman, pointed at");
        assert_eq!((row.label.as_str(), row.relation), ("a townsman", Some(Relation::Hostile)));
        assert_eq!((view.duel, view.odds.is_some()), (None, false), "and no fight forecast with them");
    }

    /// A subject neither side is hostile to is still forecast: a rat that
    /// ignores the player is still a fight the player can pick.
    #[test]
    fn a_neutral_subject_is_forecast_as_a_fight_where_the_place_is_not_peaceful() {
        let mut stage = Stage::new_with(InspectViewPlugin, |app| {
            app.insert_resource(CombatRules::new());
        });
        stage.actor("a rat", 'r', 1, 0);
        stage.tick();
        stage.press(CursorKeys::default().look);
        let view = stage.app.world().resource::<InspectView>();
        assert_eq!(view.subject.as_ref().and_then(|r| r.relation), Some(Relation::Neutral));
        assert!(view.duel.is_some(), "a neutral rat can still be fought");
    }

    /// In a peaceful place nothing is harmed, so nothing is forecast: a
    /// hostile subject standing there is named and no duel is run.
    #[test]
    fn nobody_in_a_peaceful_place_is_forecast_as_a_fight() {
        let mut stage = stage();
        let floor = stage.app.world().resource::<WorldMap>().tile(stage.at).expect("the player stands on floor");
        let town = MapId(1);
        stage.app.world_mut().resource_mut::<WorldMap>().install_place(
            town,
            atglyph_bevy::PlaceBuild {
                surface: Default::default(),
                terrain: atglyph_grid::Terrain::filled(12, 9, floor),
                entry: Point::new(4, 4),
                exit: None,
                landings: Vec::new(),
                spots: Vec::new(),
                locks: Vec::new(),
                secrets: Vec::new(),
                ambient: atglyph_grid::Light::DARK,
                peaceful: true,
            },
        );
        let player = stage.player;
        stage.app.world_mut().write_message(atglyph_bevy::WarpRequest::into_place(player, town));
        stage.tick();
        let (kind, theirs) = (stage.kind, stage.theirs);
        stage.app.world_mut().spawn((
            Actor,
            Blocks,
            Position(Point::new(5, 4)),
            OnMap(town),
            Health::full(10),
            Faction(theirs),
            MeleeAttack::new(kind, atglyph_core::DiceRoll::new(1, 4)),
            Name::new("a brawler"),
            atglyph_render::Glyph::new('b', Color::WHITE).on_layer(5),
        ));
        stage.tick();
        stage.tick();
        assert_eq!(stage.app.world().resource::<WorldMap>().current(), town, "the player is in the peaceful place");
        stage.press(CursorKeys::default().look);
        let view = stage.app.world().resource::<InspectView>();
        let row = view.subject.as_ref().expect("the brawler, pointed at");
        assert_eq!((row.label.as_str(), row.relation), ("a brawler", Some(Relation::Hostile)));
        assert_eq!((view.duel, view.odds.is_some()), (None, false), "and no fight forecast where no blow lands");
    }

    #[test]
    fn the_forecast_runs_both_ways_through_the_games_own_mitigation() {
        let mut stage = stage();
        stage.actor("a weakling", 'w', 1, 0);
        stage.tick();
        stage.press(CursorKeys::default().look);
        let view = stage.app.world().resource::<InspectView>();
        let duel = view.duel.expect("two combatants make a duel");
        // The player rolls 1d6 into no armor and has 30 health; the
        // weakling rolls 1d4 into no armor and has 10.
        assert_eq!(duel.turns_to_fell, Some(3), "10 health at 3.5 a blow is three blows");
        assert_eq!(duel.turns_to_fall, Some(12), "30 health at 2.5 a blow is twelve");
        assert_eq!(duel.outlook, Outlook::Easy);
    }

    /// The fight forecast with each side as its `Seems` says it seems: a
    /// player whose blow seems two less, against a weakling whose three
    /// armor does not seem to be there, is forecast exactly as a player
    /// whose blow is two less against a weakling with none, and the view
    /// says it is seeming; with no seems it is the true fight.
    #[test]
    fn the_forecast_counts_each_side_as_its_seems_says_and_says_so() {
        let forecast = |blow: i32, armor: i32, seems: bool| {
            let mut stage = stage();
            let weakling = stage.actor("a weakling", 'w', 1, 0);
            stage.app.world_mut().get_mut::<MeleeAttack>(stage.player).unwrap().dice.bonus = blow;
            stage.app.world_mut().entity_mut(weakling).insert(Armor::flat(armor));
            if seems {
                stage.app.world_mut().entity_mut(stage.player).insert(Seems { blow, ..Default::default() });
                stage.app.world_mut().entity_mut(weakling).insert(Seems { armor, ..Default::default() });
            }
            stage.tick();
            stage.press(CursorKeys::default().look);
            let view = stage.app.world().resource::<InspectView>();
            (view.duel.expect("a duel"), view.seeming)
        };
        let (seemed, said) = forecast(2, 3, true);
        assert_eq!((seemed, said), (forecast(0, 0, false).0, true), "as it seems, and saying so");
        let (truly, said) = forecast(2, 3, false);
        assert!(!said, "nothing taken off, nothing said");
        assert_ne!(truly, seemed, "the true fight is another one");
    }

    /// The look panel's forecast counts the player's weapon penetration:
    /// the same blow into the same armor fells a foe in fewer blows when
    /// it pierces, as the fight itself plays it.
    #[test]
    fn the_forecast_counts_the_penetration_of_the_players_blow() {
        let blows_to_fell = |pierce: u32| {
            let mut stage = stage();
            let weakling = stage.actor("a weakling", 'w', 1, 0);
            stage.app.world_mut().entity_mut(weakling).insert(Armor::flat(4));
            {
                let mut blow = stage.app.world_mut().get_mut::<MeleeAttack>(stage.player).unwrap();
                blow.dice = atglyph_core::DiceRoll::flat(5);
                blow.penetration = pierce;
            }
            stage.tick();
            stage.press(CursorKeys::default().look);
            stage.app.world().resource::<InspectView>().duel.expect("a duel").turns_to_fell
        };
        assert_eq!(blows_to_fell(0), Some(10), "10 health, a blow of 5 less 4 armor is 1");
        assert_eq!(blows_to_fell(100), Some(2), "10 health, a blow of 5 with all the armor ignored is 5");
    }

    /// The look panel's forecast scales the player's blow by the stat it
    /// is scaled with, as the fight does: a blow of five at plus fifty
    /// percent is seven and fells ten health in two, against five at none.
    #[test]
    fn the_forecast_scales_the_players_blow_by_its_stat() {
        let blows_to_fell = |scaled: bool| {
            let mut stage = stage();
            let might = atglyph_rules::Registry::from_defs(vec![atglyph_rules::StatDef::new("might", 50)]).unwrap();
            let id = might.expect("might");
            stage.app.world_mut().resource_mut::<atglyph_bevy::registries::Registries>().stats = might;
            let weakling = stage.actor("a weakling", 'w', 1, 0);
            stage.app.world_mut().entity_mut(weakling).insert(Armor::flat(0));
            {
                let mut blow = stage.app.world_mut().get_mut::<MeleeAttack>(stage.player).unwrap();
                blow.dice = atglyph_core::DiceRoll::flat(4);
                if scaled {
                    blow.scales_with = Some(id);
                }
            }
            stage.tick();
            stage.press(CursorKeys::default().look);
            stage.app.world().resource::<InspectView>().duel.expect("a duel").turns_to_fell
        };
        assert_eq!(blows_to_fell(false), Some(3), "10 health, a blow of 4");
        assert_eq!(blows_to_fell(true), Some(2), "10 health, a blow of 4 grown by 50 percent is 6");
    }

    /// The look panel's forecast scales the player's blow by its blade's
    /// compounding level as the player knows it: a flat four at plus ten is
    /// 7.5 a blow and fells ten health in two, and with all ten levels not
    /// known it is four and takes three, and the view says it is seeming.
    #[test]
    fn the_forecast_scales_the_players_blow_by_its_blades_level_as_the_player_knows_it() {
        let forecast = |unknown: i32| {
            let mut stage = stage();
            let kind = stage.kind;
            stage.actor("a weakling", 'w', 1, 0);
            let shape = atglyph_rules::EquipShape::in_slot(atglyph_rules::SlotId::from_raw(0));
            let blade = stage
                .app
                .world_mut()
                .spawn((Item, Wearable(shape.clone()), MeleeAttack::new(kind, atglyph_core::DiceRoll::flat(4)), ItemLevel(10), Compounds(65)))
                .id();
            let mut worn = atglyph_rules::Equipment::with_slot_count(1);
            worn.equip(blade, &shape).unwrap();
            stage.app.world_mut().entity_mut(stage.player).insert(Equipped(worn));
            stage.app.world_mut().entity_mut(stage.player).insert(Seems { blow_level: unknown, ..Default::default() });
            stage.tick();
            stage.press(CursorKeys::default().look);
            let view = stage.app.world().resource::<InspectView>();
            (view.duel.expect("a duel").turns_to_fell, view.seeming)
        };
        assert_eq!(forecast(0), (Some(2), false), "at its level");
        assert_eq!(forecast(10), (Some(3), true), "as it seems");
    }

    /// A subject that adds its own blow to the blade it wears is forecast
    /// to strike for both, as the fight strikes: a flat six and its own
    /// 1d4 is 8.5 a blow, four into the player's thirty, where the blade
    /// alone would take five.
    #[test]
    fn a_subject_that_adds_its_own_blow_is_forecast_striking_for_its_blade_and_its_own() {
        let turns_to_fall = |adds: bool| {
            let mut stage = stage();
            let kind = stage.kind;
            let orc = stage.actor("an orc", 'o', 1, 0);
            let shape = atglyph_rules::EquipShape::in_slot(atglyph_rules::SlotId::from_raw(0));
            let blade = stage.app.world_mut().spawn((Item, Wearable(shape.clone()), MeleeAttack::new(kind, atglyph_core::DiceRoll::flat(6)))).id();
            let mut worn = atglyph_rules::Equipment::with_slot_count(1);
            worn.equip(blade, &shape).unwrap();
            stage.app.world_mut().entity_mut(orc).insert(Equipped(worn));
            if adds {
                stage.app.world_mut().entity_mut(orc).insert(AddsOwnBlow);
            }
            stage.tick();
            stage.press(CursorKeys::default().look);
            stage.app.world().resource::<InspectView>().duel.expect("a duel").turns_to_fall
        };
        assert_eq!(turns_to_fall(true), Some(4), "8.5 a blow");
        assert_eq!(turns_to_fall(false), Some(5), "the blade's six alone");
    }

    /// A look at someone says what it wields and what else it wears, each
    /// as a sentence names it: a blade, a launcher that has nothing to
    /// launch and a pair of greaves, worn in slot order, each once.
    #[test]
    fn the_look_names_what_its_subject_wields_and_what_else_it_wears() {
        let mut stage = stage();
        let kind = stage.kind;
        let orc = stage.actor("orc", 'o', 1, 0);
        let slot = |i| atglyph_rules::EquipShape::in_slot(atglyph_rules::SlotId::from_raw(i));
        let w = stage.app.world_mut();
        let axe = w.spawn((Item, Name::new("axe"), Wearable(slot(0)), MeleeAttack::new(kind, atglyph_core::DiceRoll::new(1, 6)))).id();
        let bow = w
            .spawn((Item, Name::new("bow"), Wearable(slot(1)), Dry, BenchedAttack::Ranged(RangedAttack::new(kind, atglyph_core::DiceRoll::new(1, 6), 8))))
            .id();
        let greaves = w.spawn((Item, Name::new("iron greaves"), crate::narrate::MassNoun, Wearable(slot(2)), Armor::flat(1))).id();
        let cap = w.spawn((Item, Name::new("cap"), Wearable(slot(3)), Armor::flat(1))).id();
        let mut worn = atglyph_rules::Equipment::with_slot_count(4);
        for (thing, i) in [(axe, 0), (bow, 1), (greaves, 2), (cap, 3)] {
            worn.equip(thing, &slot(i)).unwrap();
        }
        w.entity_mut(orc).insert(Equipped(worn));
        stage.tick();
        stage.press(CursorKeys::default().look);
        let view = stage.app.world().resource::<InspectView>();
        assert_eq!(view.wields, ["an axe", "a bow"]);
        assert_eq!(view.wears, ["iron greaves", "a cap"]);
    }

    /// Someone who wears nothing, and a thing lying about, wield nothing.
    #[test]
    fn a_look_at_someone_who_wears_nothing_or_at_a_thing_names_nothing_wielded() {
        let mut stage = stage();
        stage.actor("rat", 'r', 1, 0);
        stage.thing("axe", ')', 2, 0);
        stage.tick();
        stage.press(CursorKeys::default().look);
        let view = stage.app.world().resource::<InspectView>();
        assert!(view.subject.is_some() && view.wields.is_empty() && view.wears.is_empty());
        stage.press(CursorKeys::default().next);
        let view = stage.app.world().resource::<InspectView>();
        assert!(view.subject.is_some() && view.wields.is_empty() && view.wears.is_empty());
    }

    /// The forecast's blow count comes from armor and dice alone, but a
    /// weapon's own cost changes how many turns those blows take: the same
    /// `MeleeAttack::cost` the resolver charges, read off the same
    /// `Loadout` the resolver strikes with.
    #[test]
    fn a_faster_weapon_forecasts_fewer_turns_without_changing_the_blow_count() {
        let mut stage = stage();
        stage.actor("a weakling", 'w', 1, 0);
        stage.tick();
        stage.press(CursorKeys::default().look);
        let ordinary = stage.app.world().resource::<InspectView>().duel.expect("a duel");

        stage.app.world_mut().get_mut::<MeleeAttack>(stage.player).unwrap().cost = Some(30);
        stage.tick();
        let quicker = stage.app.world().resource::<InspectView>().duel.expect("a duel");

        // Same setup as `the_forecast_runs_both_ways_through_the_games_own_mitigation`:
        // 10 health at 3.5 a blow is three blows, which at the ordinary cost
        // is three turns; at a 30 cost each, the same three blows fit in one.
        assert_eq!(ordinary.turns_to_fell, Some(3), "three blows at the ordinary cost is three turns");
        assert_eq!(quicker.turns_to_fell, Some(1), "the same three blows at a 30 cost each fit in one turn");
        // The weakling's own blow is untouched by the player's weapon, so
        // its side of the duel does not move.
        assert_eq!(quicker.turns_to_fall, ordinary.turns_to_fall, "the weakling's own cost never changed");
    }

    /// Haste counts in the forecast as it counts in the turns: the player
    /// made twice as fast by the stat the turn rules name swings the same
    /// three blows in a turn and a half, and the weakling's side is as it
    /// was.
    #[test]
    fn a_hasted_player_is_forecast_to_fell_in_the_turns_its_speed_gives_it() {
        let mut stage = Stage::new_with(InspectViewPlugin, |app| {
            let stats = atglyph_rules::Registry::from_defs(vec![atglyph_rules::StatDef::new("quickness", 0)]).unwrap();
            app.insert_resource(TurnRules::new().speed_stat(stats.expect("quickness")));
            app.world_mut().resource_mut::<Registries>().stats = stats;
        });
        stage.actor("a weakling", 'w', 1, 0);
        stage.tick();
        stage.press(CursorKeys::default().look);
        let ordinary = stage.app.world().resource::<InspectView>().duel.expect("a duel");

        let quickness = stage.app.world().resource::<Registries>().stats.expect("quickness");
        let haste = atglyph_rules::Modifier::new(quickness, atglyph_rules::Op::Add(100), atglyph_rules::ModifierSource::Game(1));
        stage.app.world_mut().get_mut::<StatBlock>(stage.player).expect("every actor has stats").add(haste);
        stage.tick();
        let hasted = stage.app.world().resource::<InspectView>().duel.expect("a duel");

        assert_eq!(ordinary.turns_to_fell, Some(3), "three blows at the ordinary speed");
        assert_eq!(hasted.turns_to_fell, Some(2), "the same three at twice the speed, a turn and a half rounded up");
        assert_eq!(hasted.turns_to_fall, ordinary.turns_to_fall, "the weakling is as fast as it was");
    }

    /// With paces split, the forecast times each side's blows at its attack
    /// pace, as the fight does: a player of twice the movement speed fells
    /// the weakling in the same three turns, and one whose worn rings add
    /// up to twice the attack speed in half of them.
    #[test]
    fn with_split_paces_the_forecast_times_blows_at_the_attack_pace() {
        let mut stage = Stage::new_with(InspectViewPlugin, |app| {
            app.insert_resource(TurnRules::new().split_paces(20..=300, 25..=400));
        });
        stage.actor("a weakling", 'w', 1, 0);
        let player = stage.player;
        stage.app.world_mut().entity_mut(player).insert(atglyph_bevy::Speed(200));
        stage.tick();
        stage.press(CursorKeys::default().look);
        let fell = |stage: &Stage| stage.app.world().resource::<InspectView>().duel.expect("a duel").turns_to_fell;
        assert_eq!(fell(&stage), Some(3), "three blows at the attack pace of a hundred, whatever the feet");

        let mut worn = atglyph_bevy::Equipped(atglyph_rules::Equipment::with_slot_count(2));
        for slot in 0..2 {
            let ring = stage.app.world_mut().spawn((Item, Name::new("quick ring"), atglyph_bevy::AttackSpeed(150))).id();
            worn.equip(ring, &atglyph_rules::EquipShape::in_slot(atglyph_rules::SlotId::from_raw(slot))).expect("the slot exists");
        }
        stage.app.world_mut().entity_mut(player).insert(worn);
        stage.tick();
        assert_eq!(fell(&stage), Some(2), "two rings of 150 add to 200: three blows in a turn and a half, rounded up");
    }

    /// The forecast the view hands `duel` counts the guard's shield and the
    /// player's attack speed, each read off what is worn: the same weakling
    /// is felled in more turns behind a kite shield, and in more again by a
    /// player wearing a slow ring.
    #[test]
    fn the_forecast_counts_a_guards_worn_shield_and_the_players_worn_attack_speed() {
        let mut stage = stage();
        let guard = stage.actor("a guard", 'g', 1, 0);
        stage.tick();
        stage.press(CursorKeys::default().look);
        let fell = |stage: &Stage| stage.app.world().resource::<InspectView>().duel.expect("a duel").turns_to_fell;
        assert_eq!(fell(&stage), Some(3), "three blows into a bare guard");

        let wear = |stage: &mut Stage, who: Entity, item: Entity| {
            let mut worn = atglyph_bevy::Equipped(atglyph_rules::Equipment::with_slot_count(1));
            worn.equip(item, &atglyph_rules::EquipShape::in_slot(atglyph_rules::SlotId::from_raw(0))).expect("the slot exists");
            stage.app.world_mut().entity_mut(who).insert(worn);
        };
        let kite =
            stage.app.world_mut().spawn((Item, Name::new("kite shield"), atglyph_bevy::Shield(atglyph_rules::parts::ShieldDef { chance: 50, blocks: 3 }))).id();
        wear(&mut stage, guard, kite);
        stage.tick();
        assert_eq!(fell(&stage), Some(6), "half the blows turned aside takes twice the turns");

        let slow = stage.app.world_mut().spawn((Item, Name::new("heavy ring"), atglyph_bevy::AttackSpeed(50))).id();
        let player = stage.player;
        wear(&mut stage, player, slow);
        stage.tick();
        assert_eq!(fell(&stage), Some(12), "and each blow costing twice as much takes twice again");
    }

    /// A droid that only shoots, inspected from across the room and then
    /// from beside it.
    ///
    /// Before this, the forecast read only melee rolls, so a gunner with no
    /// blade was forecast as unable to hurt anything at any distance, and
    /// the panel said "easy" about the thing that was about to kill you.
    #[test]
    fn a_subject_that_only_shoots_is_forecast_as_dangerous_at_range_and_harmless_beside_you() {
        let read = |away: i32| {
            let mut stage = Stage::new(InspectViewPlugin);
            stage.tick();
            let gunner = stage.actor("gunner", 'g', away, 0);
            // Nothing but a gun: no melee at all, the case the bug hid.
            let (kind, world) = (stage.kind, stage.app.world_mut());
            world.entity_mut(gunner).remove::<MeleeAttack>().insert(RangedAttack::new(kind, atglyph_core::DiceRoll::flat(5), 8));
            stage.tick();
            stage.press(CursorKeys::default().look);
            stage.app.world().resource::<InspectView>().duel.expect("a duel against something that fights")
        };

        let far = read(5);
        assert!(far.turns_to_fall.is_some(), "across the room its shot reaches, and the forecast must say so");
        assert!(far.turns_to_fell.is_some(), "and the player's blade is forecast as it would fight once beside it, not as never");

        let near = read(1);
        assert_eq!(near.turns_to_fall, None, "beside it the gun is no use, which is the rule `resolve_attacks` plays by");
        assert!(near.turns_to_fell.is_some(), "and the player's own blade reaches");
        assert_eq!(near.outlook, Outlook::Easy);
    }

    /// Puts on `who` a bow, out to twenty with nothing off to eight and a
    /// flat `roll` a shot, with `arrows` of what it launches in the bag.
    fn bow_and_arrows(stage: &mut Stage, who: Entity, roll: i32, arrows: usize) {
        let kind = stage.kind;
        let ammo = atglyph_rules::TagId::from_raw(0);
        let shape = atglyph_rules::EquipShape::in_slot(atglyph_rules::SlotId::from_raw(0));
        let launcher =
            atglyph_bevy::Launcher { ammo, effective: 8, range: 20, strike: (kind, atglyph_core::DiceRoll::flat(roll)), penetration: 0, scales_with: None };
        let w = stage.app.world_mut();
        let bow = w.spawn((Item, Name::new("bow"), launcher, Wearable(shape.clone()))).id();
        let mut bag = vec![bow];
        bag.extend((0..arrows).map(|_| {
            w.spawn((
                Item,
                Name::new("arrow"),
                atglyph_bevy::Tagged(vec![ammo]),
                atglyph_bevy::Throwable::new(Some(2), Some((kind, atglyph_core::DiceRoll::flat(1)))),
            ))
            .id()
        }));
        let mut worn = atglyph_rules::Equipment::with_slot_count(1);
        worn.equip(bow, &shape).unwrap();
        w.entity_mut(who).insert((Inventory { items: bag }, Equipped(worn)));
    }

    /// A player wearing a bow, with arrows for it, looks at a foe nine off:
    /// the chance is the shot's, eight cells with nothing off and five off
    /// the one past, the chance the throw resolver rolls, and the forecast
    /// counts the bow's flat ten at range, nine and a half a shot counting
    /// the misses, two shots to fell ten, rather than its own 1d6 once it
    /// had closed, three blows. With no arrows the bow shoots nothing, and
    /// the look is the blow's.
    #[test]
    fn a_look_from_behind_a_bow_gives_the_shots_chance_and_forecasts_the_shot() {
        let look = |arrows: usize| {
            let mut stage = Stage::new_with(InspectViewPlugin, |app| {
                app.insert_resource(atglyph_bevy::HitRules(Box::new(atglyph_rules::Percent::new(5, 0, 0))));
            });
            let player = stage.player;
            bow_and_arrows(&mut stage, player, 10, arrows);
            stage.actor("orc", 'o', 9, 0);
            stage.tick();
            stage.press(CursorKeys::default().look);
            let view = stage.app.world().resource::<InspectView>();
            (view.odds.as_ref().map(Odds::percent), view.duel.expect("a duel").turns_to_fell)
        };
        assert_eq!(look(3), (Some(95), Some(2)), "ten a shot, at ninety-five in the hundred");
        assert_eq!(look(0), (None, Some(3)), "with nothing to shoot, its own 1d6 once beside the orc, and no chance from here");
    }

    /// A subject wearing a bow with arrows for it is forecast shooting
    /// them at the player across the room, its flat ten three shots into
    /// thirty, and not closing to strike with its own blow.
    #[test]
    fn a_subject_wearing_a_bow_is_forecast_shooting_it() {
        let mut stage = stage();
        let archer = stage.actor("centaur", 'C', 6, 0);
        bow_and_arrows(&mut stage, archer, 10, 3);
        stage.tick();
        stage.press(CursorKeys::default().look);
        assert_eq!(stage.app.world().resource::<InspectView>().duel.expect("a duel").turns_to_fall, Some(3), "its shot, not its 1d4");
    }

    /// Across the room neither blade reaches, and the panel still says what
    /// each would take once they closed, rather than "never" both ways.
    #[test]
    fn a_subject_out_of_reach_is_still_forecast_both_ways() {
        let mut stage = Stage::new(InspectViewPlugin);
        stage.tick();
        stage.actor("brawler", 'b', 5, 0);
        stage.tick();
        stage.press(CursorKeys::default().look);
        let duel = stage.app.world().resource::<InspectView>().duel.expect("a duel against something that fights");
        assert!(duel.turns_to_fell.is_some(), "the player's blow, once beside it: {duel:?}");
        assert!(duel.turns_to_fall.is_some(), "and its blow, once beside the player: {duel:?}");
    }

    /// Opens the cursor and puts it on `at`, the way stepping it there
    /// would, and lets the panel read it.
    fn look_at(stage: &mut Stage, at: Point) {
        stage.press(CursorKeys::default().look);
        stage.app.world_mut().resource_mut::<InspectView>().cursor = at;
        stage.tick();
    }

    /// The cursor on an actor sensed beyond sight names it, by its name and
    /// glyph, and reads nothing the player could only learn by seeing it:
    /// no health, no forecast, no chance, nothing it wields or wears.
    #[test]
    fn the_look_cursor_on_a_sensed_actor_names_it_and_reads_nothing_more() {
        let mut stage = stage();
        let far = stage.actor("far one", 'f', 15, 0);
        stage.app.world_mut().entity_mut(far).insert(Sensed);
        let kind = stage.kind;
        let shape = atglyph_rules::EquipShape::in_slot(atglyph_rules::SlotId::from_raw(0));
        let sword = stage.app.world_mut().spawn((Item, Name::new("sword"), Wearable(shape.clone()), MeleeAttack::new(kind, DiceRoll::new(1, 8)))).id();
        let mut worn = atglyph_rules::Equipment::with_slot_count(1);
        worn.equip(sword, &shape).unwrap();
        stage.app.world_mut().entity_mut(far).insert(Equipped(worn));
        stage.tick();
        let at = stage.at.offset(15, 0);
        look_at(&mut stage, at);
        let view = stage.app.world().resource::<InspectView>();
        let subject = view.subject.as_ref().expect("the sensed one is named");
        assert_eq!((subject.entity, subject.label.as_str(), subject.glyph.ch), (far, "far one", 'f'), "by its name and glyph");
        assert!(view.sensed, "and said to be sensed");
        assert_eq!((subject.health, subject.relation), (None, None), "nothing of how it is or stands");
        assert!(view.duel.is_none() && view.odds.is_none(), "no forecast and no chance");
        assert!(view.wields.is_empty() && view.wears.is_empty() && view.shield.is_none(), "nothing it has on");
    }

    /// On a cell where one actor is seen and another, [`Concealed`] in the
    /// dark, only sensed, the cursor reads the one seen, whatever is drawn
    /// higher, and the sensed one once it is alone there.
    #[test]
    fn of_two_on_a_cell_the_one_seen_is_read_before_the_one_sensed() {
        let mut stage = Stage::new_with(InspectViewPlugin, |app| {
            app.add_plugins(LightingPlugin);
            let player = app.world_mut().query_filtered::<Entity, With<Player>>().single(app.world()).expect("the player");
            app.world_mut().entity_mut(player).insert(DarkSight(6));
        });
        let seen = stage.actor("seen one", 's', 4, 0);
        let sensed = stage.actor("sensed one", 'z', 4, 0);
        stage.app.world_mut().entity_mut(sensed).insert((Sensed, Concealed, Glyph::new('z', Color::WHITE).on_layer(9)));
        stage.tick();
        let at = stage.at.offset(4, 0);
        look_at(&mut stage, at);
        let read = |stage: &Stage| {
            let view = stage.app.world().resource::<InspectView>();
            (view.subject.as_ref().map(|s| s.entity), view.sensed)
        };
        assert_eq!(read(&stage), (Some(seen), false), "the one seen, though the sensed one is drawn higher");
        stage.app.world_mut().despawn(seen);
        stage.tick();
        assert_eq!(read(&stage), (Some(sensed), true), "and the sensed one, alone");
    }

    /// Sensed and in sight, an actor is examined as anyone seen is.
    #[test]
    fn a_sensed_actor_in_sight_is_examined_as_seen() {
        let mut stage = stage();
        let near = stage.actor("near one", 'n', 2, 0);
        stage.app.world_mut().entity_mut(near).insert(Sensed);
        stage.tick();
        stage.press(CursorKeys::default().look);
        let view = stage.app.world().resource::<InspectView>();
        assert_eq!(view.subject.as_ref().map(|s| s.entity), Some(near), "the cursor opens on it, as it is in sight");
        assert!(!view.sensed, "seen, not sensed");
        assert!(view.duel.is_some() && view.subject.as_ref().is_some_and(|s| s.health.is_some()), "and read in full");
    }
}
