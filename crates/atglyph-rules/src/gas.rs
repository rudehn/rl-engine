//! Gas: which gases there are is a game's content; how any gas spreads,
//! fades and hides what is behind it is the engine's.
//!
//! A [`GasDef`] holds only what the engine acts on: how fast it spreads and
//! fades, the concentration that hides what is behind it, how much of the
//! light it takes, whether fire catches in it, a status it inflicts on
//! whoever breathes enough of it, and a tile that gives it off, always or on
//! a [`Cycle`]. Anything else a gas does is the game's.
//!
//! A gas is a [`TileField<u8>`] of concentrations. [`release`] puts some down
//! at a point, and what the cell has no room for spills outward at once, so a
//! grenade's worth fills a room and pours down a corridor rather than piling
//! up in one cell. [`diffuse`] steps it a turn: an exchange with each
//! neighbour smooths it, and swirls push a share of each cell one way, the
//! same way over a small patch, so no two clouds spread alike. No cell ever
//! ends a turn denser than the densest cell around it began, and every cell
//! holding gas then loses a share and never less than one unit, so every
//! cloud clears, however it was shaped and whatever it was put down on.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use atglyph_core::{Direction, Grid2D, Id, Point};
use atglyph_grid::TileField;
use serde::Deserialize;

use crate::content::{ContentError, Named, Registry};
use crate::cycle::Cycle;
use crate::names::Names;
use crate::status::StatusId;

/// A kind of gas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GasDef {
    /// The name content refers to it by.
    pub name: String,
    /// How freely it moves a turn, 0 to 100: most of it evens a cell out with
    /// its neighbours and the rest swirls, so a gas that spreads fast also
    /// churns, and one that does not spread stays where it was let go.
    pub spread: u8,
    /// Percent of what is in a cell lost each turn, and never less than one
    /// unit.
    pub fade: u8,
    /// The concentration at or above which it hides what is behind it.
    pub veils_at: Option<u8>,
    /// How much of the light in its cell it takes: a darkness that spreads
    /// and fades as a gas does.
    pub darkens: Option<Darkens>,
    /// Whether fire catches in it, burning it away.
    pub burns: bool,
    /// What breathing enough of it does.
    pub inflicts: Option<Breath>,
    /// The tile that gives it off, if one does.
    pub vent: Option<GasVent>,
}

/// A tile that gives a gas off at every cell of it on the map being played,
/// as a content file writes it: `(tile: "vent", amount: 400, cycle: (on:
/// "2d4", off: "2d10+9", warns: 2))`.
///
/// The tile is kept by its name, since which tiles there are is the map's
/// and not this file's: the layer above finds it when play begins, and
/// refuses play when there is none by that name.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GasVent {
    /// The tile's name.
    pub tile: String,
    /// How much each cell of it gives off a turn, a full cell being
    /// [`FULL`]: what the cell has no room for spills, as a release does.
    pub amount: u16,
    /// When it gives it off: only on the on turns of this cycle, each cell
    /// out of step with the others, or every turn when there is none.
    #[serde(default)]
    pub cycle: Option<Cycle>,
}

/// How a gas takes the light from the cells it fills.
///
/// Whole from `full_at` up and in proportion below it, rather than in
/// proportion all the way to a full cell, since a cloud that spreads is thin
/// for most of its life: a share that needed a full cell would be gone from
/// all but the heart of a cloud a turn after it was let go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Darkens {
    /// The percent of the light it takes at `full_at` and above, 0 to 100.
    pub pct: u8,
    /// The concentration from which it takes all of `pct`, at least 1.
    pub full_at: u8,
}

/// A status for whoever breathes a gas at or above a concentration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Breath {
    /// The concentration it takes.
    pub at: u8,
    /// The status.
    pub status: StatusId,
    /// For how many whole turns: dice rolled for each breath, or a fixed
    /// number.
    pub turns: atglyph_core::DiceRoll,
}

/// A registered gas id.
pub type GasId = Id<GasDef>;

impl Named for GasDef {
    fn name(&self) -> &str {
        &self.name
    }
}

impl GasDef {
    /// A gas called `name` that spreads at half speed, fades a tenth a turn,
    /// hides nothing, takes no light, does not burn, does nothing to
    /// whoever breathes it and no tile gives off.
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into(), spread: 50, fade: 10, veils_at: None, darkens: None, burns: false, inflicts: None, vent: None }
    }

    /// Builder: sets `spread`.
    pub fn spread(mut self, pct: u8) -> Self {
        self.spread = pct;
        self
    }

    /// Builder: sets `fade`.
    pub fn fade(mut self, pct: u8) -> Self {
        self.fade = pct;
        self
    }

    /// Builder: it hides what is behind it at or above `concentration`.
    pub fn veils_at(mut self, concentration: u8) -> Self {
        self.veils_at = Some(concentration);
        self
    }

    /// Builder: it takes `pct` percent of the light in its cell at a
    /// concentration of `full_at` or more, and in proportion below that.
    pub fn darkens(mut self, pct: u8, full_at: u8) -> Self {
        self.darkens = Some(Darkens { pct, full_at });
        self
    }

    /// Builder: fire catches in it.
    pub fn burns(mut self) -> Self {
        self.burns = true;
        self
    }

    /// Builder: breathing it at or above `at` inflicts `status` for `turns`,
    /// a number or dice.
    pub fn inflicts(mut self, at: u8, status: StatusId, turns: impl Into<atglyph_core::DiceRoll>) -> Self {
        self.inflicts = Some(Breath { at, status, turns: turns.into() });
        self
    }

    /// Whether `concentration` of it hides what is behind it.
    pub fn veils(&self, concentration: u8) -> bool {
        self.veils_at.is_some_and(|at| concentration >= at)
    }

    /// The share of the light in its cell `concentration` of it takes, out of
    /// 255, the unit a darkness is measured in, so a gas and a
    /// [`Glow::darkness`](atglyph_grid::Glow::darkness) blend as two darknesses
    /// do: all of its percent from [`Darkens::full_at`] up, in proportion
    /// below it, rounded down, so the thinnest gas may take nothing. Nothing
    /// for a gas that does not darken, and never more than all of the light,
    /// whatever percent was written. A `full_at` of 0, which a file is refused
    /// for, reads as 1.
    pub fn shade(&self, concentration: u8) -> u8 {
        self.darkens.map_or(0, |d| {
            let whole = 255 * u32::from(d.pct.min(100)) / 100;
            let full_at = u32::from(d.full_at.max(1));
            (whole * u32::from(concentration).min(full_at) / full_at) as u8
        })
    }

    /// What breathing `concentration` of it inflicts, if that is enough to.
    pub fn breathed(&self, concentration: u8) -> Option<Breath> {
        self.inflicts.filter(|b| concentration > 0 && concentration >= b.at)
    }
}

/// A gas as a content file writes it, before its status is resolved.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Authored {
    name: String,
    #[serde(default = "half")]
    spread: u8,
    #[serde(default = "tenth")]
    fade: u8,
    #[serde(default)]
    veils_at: Option<u8>,
    #[serde(default)]
    darkens: Option<(u8, u8)>,
    #[serde(default)]
    burns: bool,
    #[serde(default)]
    inflicts: Option<(u8, String, atglyph_core::DiceRoll)>,
    #[serde(default)]
    vent: Option<GasVent>,
}

fn half() -> u8 {
    50
}

fn tenth() -> u8 {
    10
}

impl Named for Authored {
    fn name(&self) -> &str {
        &self.name
    }
}

/// Loads gases from RON, every status named resolved through `names`.
///
/// Every field but `name` may be left out:
///
/// - `spread`: how freely it moves a turn, 0 to 100, evening out with its
///   neighbours and swirling; 50 when left out.
/// - `fade`: percent lost from each cell a turn, and at least one unit; 10.
/// - `veils_at`: the concentration, 1 to 255, at or above which it hides what
///   is behind it; hides nothing when left out.
/// - `darkens`: `(pct, full_at)`, the percent, 0 to 100, of the light in its
///   cell it takes at a concentration of `full_at` or more, and in proportion
///   below that, `full_at` being 1 to 255; `darkens: (90, 40)` in a file with
///   `#![enable(implicit_some)]` and `darkens: Some((90, 40))` in one without;
///   takes none when left out, and a `full_at` of 0 is refused by the gas's
///   name.
/// - `burns`: whether fire catches in it; false.
/// - `inflicts`: `(at, status, turns)`, a status for whoever breathes `at` or
///   more, a turn at a time, for `turns`, a number or dice, `"1d3+1"`;
///   nothing.
/// - `vent`: `(tile, amount, cycle)`, a tile, by name, each cell of which
///   gives off `amount` a turn, a full cell being 255, on the on turns of
///   `cycle`, `(on, off, warns)`: each on phase lasting `on` turns and each
///   off phase `off`, a number or dice rolled for each cycle, the last
///   `warns` turns of an off phase warning of the next on phase, 0 when
///   left out; every turn when `cycle` is left out; no tile gives it off
///   when `vent` is. With `implicit_some`, `vent: (tile: "vent", amount:
///   400, cycle: (on: "2d4", off: "2d10+9", warns: 2))`. Refused by the
///   gas's name: an `amount` of 0, an `on` or `off` that could come to less
///   than one turn, and a cycle with no `warns` on a gas that `inflicts`,
///   since a rhythm that can hurt must be readable.
///
/// A field a gas does not have is refused naming it.
///
/// Reports every unknown status, and every problem above, in the file at
/// once.
///
/// ```
/// use atglyph_rules::{Names, Registry, StatusDef, gas};
///
/// let statuses = Registry::from_defs(vec![StatusDef::new("choking")]).unwrap();
/// let gases = gas::load(r#"[(name: "smoke", veils_at: Some(90)), (name: "fumes", burns: true, inflicts: Some((60, "choking", 2)))]"#, &Names::new().statuses(&statuses)).unwrap();
/// assert!(gases.get(gases.expect("smoke")).veils(120));
/// assert_eq!(gases.get(gases.expect("fumes")).breathed(80).map(|b| b.turns), Some(2.into()));
/// ```
pub fn load(text: &str, names: &Names<'_>) -> Result<Registry<GasDef>, ContentError> {
    let authored: Registry<Authored> = Registry::from_ron_str(text)?;
    let mut errors = Vec::new();
    let mut defs = Vec::new();
    for (_, a) in authored.iter() {
        let inflicts = a.inflicts.as_ref().and_then(|(at, status, turns)| match names.status(status) {
            Ok(_) if i64::from(turns.num) + i64::from(turns.bonus) < 1 => {
                errors.push(format!("{}: `inflicts` for {turns} turns could come to less than one", a.name));
                None
            }
            Ok(status) => Some(Breath { at: *at, status, turns: *turns }),
            Err(e) => {
                errors.push(format!("{}: {e}", a.name));
                None
            }
        });
        if a.darkens.is_some_and(|(_, full_at)| full_at == 0) {
            errors.push(format!("{}: `darkens` has a `full_at` of 0, and it must be full at a concentration of 1 or more", a.name));
        }
        if let Some(vent) = &a.vent {
            if vent.amount == 0 {
                errors.push(format!("{}: `vent` gives off an `amount` of 0, and it must give off 1 or more", a.name));
            }
            if let Some(cycle) = &vent.cycle {
                errors.extend(cycle.problems().into_iter().map(|problem| format!("{}: `vent`'s cycle {problem}", a.name)));
                if cycle.warns == 0 && a.inflicts.is_some() {
                    errors.push(format!("{}: `vent`'s cycle has no `warns`, and a gas that `inflicts` must warn before each on phase", a.name));
                }
            }
        }
        defs.push(GasDef {
            name: a.name.clone(),
            spread: a.spread.min(100),
            fade: a.fade.min(100),
            veils_at: a.veils_at,
            darkens: a.darkens.map(|(pct, full_at)| Darkens { pct: pct.min(100), full_at }),
            burns: a.burns,
            inflicts,
            vent: a.vent.clone(),
        });
    }
    if !errors.is_empty() {
        return Err(ContentError::Invalid(errors));
    }
    Registry::from_defs(defs)
}

/// The most gas a cell holds.
pub const FULL: u8 = u8::MAX;

/// Puts `amount` of gas at `p`, in a cell `holds` says gas can be in.
///
/// What the cell has room for stays there. The rest spills outward at once,
/// nearest cell first, filling each to `FULL` and passing through the ones
/// already full, so a second release over a cloud makes it wider rather than
/// denser, and walls shape it: the same amount is a round cloud in the open
/// and a long one down a corridor. `roll`, a number per cell, nudges which of
/// two nearly as near cells fills first, so the edge is ragged rather than a
/// ring; a caller that hashes it from the cell spills alike every time. What
/// no reachable cell has room for is lost, as it would be in a sealed room
/// already full.
pub fn release(field: &mut TileField<u8>, p: Point, amount: u16, holds: impl Fn(Point) -> bool, roll: impl Fn(Point) -> u32) {
    let (width, height) = (field.width(), field.height());
    let inside = |q: Point| q.x >= 0 && q.y >= 0 && q.x < width && q.y < height;
    if !inside(p) || !holds(p) {
        return;
    }
    let mut left = u32::from(amount);
    // Which cells the spill has reached: a flag per cell of the field, since
    // a spill can reach anywhere gas can go.
    let mut reached = vec![false; (width * height) as usize];
    let at = |q: Point| (q.y * width + q.x) as usize;
    reached[at(p)] = true;
    // Nearest first, a step straight costing ten and one on the diagonal
    // fourteen, with up to eight more from the roll; a tie goes to the upper
    // left, so the order is the same however the heap was filled.
    let mut frontier = BinaryHeap::from([Reverse((0u32, p.y, p.x))]);
    while let Some(Reverse((cost, y, x))) = frontier.pop() {
        let q = Point::new(x, y);
        let room = u32::from(FULL - field.get(q));
        let take = room.min(left);
        field.update(q, |c| c + take as u8);
        left -= take;
        if left == 0 {
            return;
        }
        for d in Direction::ALL {
            let next = q + d.offset();
            if !inside(next) || reached[at(next)] || !holds(next) {
                continue;
            }
            reached[at(next)] = true;
            let step = if d.offset().x != 0 && d.offset().y != 0 { 14 } else { 10 };
            frontier.push(Reverse((cost + step + roll(next) % 9, next.y, next.x)));
        }
    }
}

/// How a cell's share of a turn's movement divides: most of `spread` goes to
/// the even exchange with every neighbour, the rest to a swirl in one
/// direction. The two never move more than a cell holds, so no cell goes
/// below nothing whatever the spread.
const EXCHANGE_PCT: i32 = 60;

/// How wide a patch swirls the same way: wide enough that a swirl moves a
/// lobe of the cloud rather than speckling it, narrow enough that a cloud a
/// grenade makes holds several.
const SWIRL_PATCH: i32 = 3;

/// One turn of `def` spreading and fading over `field`, never into a cell
/// that `holds` says gas cannot be in.
///
/// Three things happen to every cell at once:
///
/// - Each neighbour that can hold gas exchanges a share of the difference
///   with it, so gas flows downhill.
/// - It pushes a share of what it holds to one neighbour: the direction is
///   `roll` of the corner of the patch it is in, so a patch pushes one way
///   together, and how much is its own `roll`. A caller that hashes `roll`
///   from the turn and the cell swirls alike whichever order the cells are
///   visited in, and differently every turn.
/// - What that leaves is held to no more than the densest of it and its
///   neighbours before the turn, so two swirls meeting cannot pile gas up
///   denser than it was, and then fades by `fade` percent and never by less
///   than one, which is what ends every cloud rather than leaving a thin one
///   forever.
///
/// The densest cell therefore loses at least one unit every turn, and a
/// cloud is gone within `FULL` turns at the very longest.
pub fn diffuse(field: &mut TileField<u8>, def: &GasDef, holds: impl Fn(Point) -> bool, roll: impl Fn(Point) -> u32) {
    if field.is_clear() {
        return;
    }
    let spread = i32::from(def.spread.min(100));
    let (exchange, swirl) = (spread * EXCHANGE_PCT / 100, spread - spread * EXCHANGE_PCT / 100);
    let fade = i32::from(def.fade.min(100));
    // Every cell asks each of its eight neighbours which way it pushes and
    // how much, so both are worked out once before the step, a direction a
    // patch and a share a cell that holds anything, and laid out a cell each
    // so the step reads them by index. These and a copy of the field are a
    // few bytes a cell, allocated each step: the field's own step allocates
    // nothing, and this rule spends that on reading a neighbour cheaply.
    let (width, height) = (field.width(), field.height());
    let mut pushes: Vec<(u8, u8)> = Vec::with_capacity(field.cells().len());
    // Whether each cell holds gas, asked once rather than by each of its
    // neighbours in turn: for a caller that asks the map, the dearest part
    // of a step.
    let mut open: Vec<bool> = Vec::with_capacity(field.cells().len());
    for y in 0..height {
        let mut toward = 0;
        for x in 0..width {
            open.push(holds(Point::new(x, y)));
            if x % SWIRL_PATCH == 0 {
                toward = (roll(Point::new(x, y / SWIRL_PATCH * SWIRL_PATCH)) % 8) as u8;
            }
            let c = field.cells()[(y * width + x) as usize];
            // Scaled rather than taken modulo, since a divisor known only at
            // run time costs a real division for every cell of the map.
            let share = if c == 0 || swirl == 0 { 0 } else { ((u64::from(roll(Point::new(x, y)) >> 8) * (swirl as u64 + 1)) >> 24) as u8 };
            pushes.push((toward, share));
        }
    }
    let at = |p: Point| (p.y * width + p.x) as usize;
    let offsets = Direction::ALL.map(Direction::offset);
    let before: Vec<u8> = field.cells().to_vec();
    let inside = |n: Point| n.x >= 0 && n.y >= 0 && n.x < width && n.y < height;
    field.step(|p, around| {
        let here = i32::from(around.here());
        // Most of a map is clear air nowhere near a cloud, with nothing to
        // work out.
        if here == 0 && offsets.iter().all(|d| !inside(p + *d) || before[at(p + *d)] == 0) {
            return 0;
        }
        if !open[at(p)] {
            return 0;
        }
        let (mine, my_share) = pushes[at(p)];
        let (mut flow, mut densest, mut pushed) = (0, here, false);
        for (k, d) in offsets.iter().enumerate() {
            let n = p + *d;
            if !inside(n) || !open[at(n)] {
                continue;
            }
            pushed |= mine as usize == k;
            // Truncated toward zero, so what this cell takes across an edge
            // is exactly what the neighbour gives across it.
            let c = i32::from(before[at(n)]);
            flow += (c - here) * exchange / 800;
            if c == 0 {
                continue;
            }
            densest = densest.max(c);
            // The neighbour pushes this way if its direction is the opposite
            // of the one it lies in, which `Direction::ALL` puts four along.
            let (theirs, their_share) = pushes[at(n)];
            if theirs as usize == (k + 4) % 8 {
                flow += c * i32::from(their_share) / 100;
            }
        }
        if pushed {
            flow -= here * i32::from(my_share) / 100;
        }
        let kept = (here + flow).min(densest);
        let left = if kept <= 0 { 0 } else { kept - (kept * fade / 100).max(1) };
        left.clamp(0, i32::from(FULL)) as u8
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use atglyph_core::seed::position_hash;

    fn open(_: Point) -> bool {
        true
    }

    /// A breath may last dice of turns, read from a file as written, and a
    /// field a gas does not have is refused naming it rather than read as
    /// nothing.
    #[test]
    fn a_breath_may_last_dice_of_turns_and_an_unknown_field_is_refused() {
        let statuses = Registry::from_defs(vec![crate::StatusDef::new("infected")]).unwrap();
        let names = Names::new().statuses(&statuses);
        let gases = load(r#"[(name: "spores", inflicts: Some((40, "infected", "1d3+1")))]"#, &names).unwrap();
        let breath = gases.get(gases.expect("spores")).breathed(80).expect("thick enough");
        assert_eq!(breath.turns, atglyph_core::DiceRoll { num: 1, sides: 3, bonus: 1 });
        assert_eq!(
            load(r#"[(name: "fumes", inflicts: Some((40, "infected", 2)))]"#, &names).unwrap().get(atglyph_core::Id::from_raw(0)).inflicts.unwrap().turns,
            atglyph_core::DiceRoll::flat(2)
        );
        let refused = load(r#"[(name: "smoke", spreads: 50)]"#, &names).expect_err("no such field").to_string();
        assert!(refused.contains("spreads"), "{refused}");
    }

    /// Whole from `full_at` up and in proportion below it, whatever the two
    /// numbers: nothing from no gas, never less for more of it, and never
    /// past the percent written.
    #[test]
    fn a_darkening_gas_takes_its_whole_share_from_full_at_up_and_in_proportion_below_it() {
        let shroud = GasDef::new("shroud").darkens(90, 40);
        assert_eq!([0, 1, 20, 39, 40, 41, FULL].map(|c| shroud.shade(c)), [0, 5, 114, 223, 229, 229, 229], "ninety percent of 255 from forty up");
        for pct in [1, 50, 90, 100] {
            for full_at in [1, 2, 40, 128, FULL] {
                let def = GasDef::new("cloud").darkens(pct, full_at);
                let whole = (255 * u32::from(pct) / 100) as u8;
                assert_eq!(def.shade(0), 0, "({pct}, {full_at}): no gas takes nothing");
                for c in 0..FULL {
                    assert!(def.shade(c) <= def.shade(c + 1), "({pct}, {full_at}): thicker never takes less, at {c}");
                }
                for c in full_at..=FULL {
                    assert_eq!(def.shade(c), whole, "({pct}, {full_at}): the whole share at {c}");
                }
            }
        }
        assert_eq!(GasDef::new("reek").shade(FULL), 0, "a gas with no `darkens` takes nothing");
        assert_eq!(GasDef::new("pitch").darkens(200, 40).shade(FULL), 255, "and none takes more than all of it");
    }

    /// The thinnest gas takes something only where the proportion comes to
    /// something.
    #[test]
    fn a_gas_at_a_concentration_of_one_takes_something_only_if_the_proportion_rounds_to_it() {
        assert_eq!(GasDef::new("shroud").darkens(90, 40).shade(1), 5, "229 over forty");
        assert_eq!(GasDef::new("trace").darkens(1, FULL).shade(1), 0, "2 over 255 rounds to nothing");
        assert_eq!(GasDef::new("pitch").darkens(100, 1).shade(1), 255, "whole from the first unit");
    }

    #[test]
    fn a_file_writes_darkens_as_a_percent_and_where_it_is_full() {
        let names = Names::new();
        let darkens = |text: &str| {
            let gases = load(text, &names).unwrap();
            gases.get(atglyph_core::Id::from_raw(0)).darkens
        };
        let written = Some(Darkens { pct: 90, full_at: 40 });
        assert_eq!(darkens("#![enable(implicit_some)]\n[(name: \"shroud\", darkens: (90, 40))]"), written, "bare, with `implicit_some`");
        assert_eq!(darkens(r#"[(name: "shroud", darkens: Some((90, 40)))]"#), written, "in `Some` without it");
        assert_eq!(darkens(r#"[(name: "pitch", darkens: Some((150, 40)))]"#), Some(Darkens { pct: 100, full_at: 40 }), "held to a hundred");
        assert_eq!(darkens(r#"[(name: "reek")]"#), None, "none when left out");
    }

    /// A gas full at nothing would darken cells that hold none of it, so a
    /// file saying so is refused, every such gas named at once.
    #[test]
    fn a_gas_that_darkens_in_full_at_a_concentration_of_nought_is_refused_by_name() {
        let refused = load(
            r#"[(name: "shroud", darkens: Some((90, 0))), (name: "pall", darkens: Some((50, 0))), (name: "fine", darkens: Some((50, 1)))]"#,
            &Names::new(),
        )
        .expect_err("full at nothing")
        .to_string();
        assert!(refused.contains("shroud") && refused.contains("pall") && refused.contains("full_at"), "{refused}");
        assert!(!refused.contains("fine"), "{refused}");
    }

    /// A turn's rolls, hashed from `salt` and the cell as a caller hashes
    /// them from the run's seed and the turn.
    fn rolls(salt: u64) -> impl Fn(Point) -> u32 {
        move |p| position_hash(salt, p.x, p.y) as u32
    }

    fn total(field: &TileField<u8>) -> u32 {
        field.cells().iter().map(|c| u32::from(*c)).sum()
    }

    #[test]
    fn a_puff_spreads_to_its_neighbours_its_densest_cell_never_gains_and_it_clears() {
        let def = GasDef::new("reek").spread(80).fade(10);
        let mut field = TileField::new(15, 15);
        let middle = Point::new(7, 7);
        field.set(middle, 200);
        diffuse(&mut field, &def, open, rolls(0));
        assert!(field.get(middle) < 200, "the middle gave some away");
        assert!(field.get(Point::new(8, 7)) > 0 && field.get(Point::new(8, 8)) > 0, "to every neighbour, the corners too");
        let mut densest = *field.cells().iter().max().unwrap();
        for turn in 1..200 {
            if field.is_clear() {
                return;
            }
            diffuse(&mut field, &def, open, rolls(turn));
            let now = *field.cells().iter().max().unwrap();
            assert!(now < densest, "turn {turn}: the densest cell went from {densest} to {now}");
            densest = now;
        }
        panic!("the puff never cleared");
    }

    #[test]
    fn a_wall_holds_gas_back() {
        let def = GasDef::new("reek").spread(100).fade(1);
        let wall = |p: Point| p.x == 5;
        let mut field = TileField::new(10, 5);
        release(&mut field, Point::new(2, 2), 2000, |p| !wall(p), rolls(0));
        for turn in 0..30 {
            diffuse(&mut field, &def, |p| !wall(p), rolls(turn));
            assert!(field.set_cells().all(|(p, _)| p.x < 5), "nothing crossed the wall: {:?}", field.set_cells().collect::<Vec<_>>());
        }
    }

    /// The property the fade exists for, over clouds of every shape and
    /// every spread: every one clears, the densest cell loses something
    /// every turn however the swirls meet, and moving gas about never makes
    /// more of it.
    #[test]
    fn every_cloud_clears_whatever_its_shape() {
        for seed in 0..32u64 {
            let def = GasDef::new("reek").spread((position_hash(seed, 0, 0) % 101) as u8).fade((position_hash(seed, 1, 0) % 30) as u8);
            let mut field = TileField::new(20, 12);
            let holds = |p: Point| !position_hash(seed, p.x, p.y).is_multiple_of(7);
            for i in 0..6 {
                let h = position_hash(seed, i, 7);
                release(&mut field, Point::new((h % 20) as i32, ((h >> 8) % 12) as i32), (h >> 16) as u16 % 1500, holds, rolls(seed));
            }
            let mut turns = 0;
            while !field.is_clear() {
                let (densest, before) = (*field.cells().iter().max().unwrap(), total(&field));
                diffuse(&mut field, &def, holds, rolls(seed ^ turns));
                assert!(*field.cells().iter().max().unwrap() < densest, "seed {seed}, turn {turns}: the densest cell gained");
                assert!(total(&field) < before, "seed {seed}, turn {turns}: the cloud grew from {before} to {}", total(&field));
                turns += 1;
                assert!(turns <= u64::from(FULL), "seed {seed}: still hanging after {turns} turns");
            }
        }
    }

    /// Two turns' rolls are two different clouds from the same puff, where
    /// an even exchange alone would spread every puff the same.
    #[test]
    fn swirls_spread_the_same_puff_differently_under_different_rolls() {
        let def = GasDef::new("reek").spread(60).fade(5);
        let spread = |salt: u64| {
            let mut field = TileField::new(21, 21);
            release(&mut field, Point::new(10, 10), 6000, open, rolls(0));
            for turn in 0..6 {
                diffuse(&mut field, &def, open, rolls(salt * 100 + turn));
            }
            field
        };
        assert_eq!(spread(1), spread(1), "the same rolls, the same cloud");
        assert_ne!(spread(1), spread(2), "other rolls, another cloud");
    }

    #[test]
    fn a_release_fills_its_cell_and_spills_the_rest_to_the_nearest_cells() {
        let mut field = TileField::new(15, 15);
        let at = Point::new(7, 7);
        release(&mut field, at, 100, open, rolls(0));
        assert_eq!((field.get(at), total(&field)), (100, 100), "what fits stays put");
        release(&mut field, at, 9 * u16::from(FULL) - 100, open, rolls(0));
        let full: Vec<Point> = field.set_cells().filter(|(_, c)| *c == FULL).map(|(p, _)| p).collect();
        assert_eq!(full.len(), 9, "nine cells' worth fills nine cells: {full:?}");
        assert!(full.iter().all(|p| atglyph_core::geometry::chebyshev(*p, at) <= 2), "all of them near where it was let go: {full:?}");
        assert_eq!(total(&field), 9 * u32::from(FULL), "and none of it lost");
    }

    #[test]
    fn a_release_runs_down_a_corridor_and_what_a_sealed_room_cannot_hold_is_lost() {
        // A room three wide with a corridor running east from it.
        let room = |p: Point| (1..=3).contains(&p.x) && (1..=3).contains(&p.y);
        let corridor = |p: Point| p.y == 2 && p.x >= 4;
        let mut field = TileField::new(30, 5);
        release(&mut field, Point::new(2, 2), 20 * u16::from(FULL), |p| room(p) || corridor(p), rolls(0));
        assert!(field.get(Point::new(14, 2)) == FULL, "eleven cells' worth ran down the corridor");
        assert_eq!(total(&field), 20 * u32::from(FULL));

        let mut sealed = TileField::new(5, 5);
        release(&mut sealed, Point::new(2, 2), 20 * u16::from(FULL), room, rolls(0));
        assert!(sealed.set_cells().all(|(p, c)| room(p) && c == FULL), "the room is full and nothing is outside it");
        assert_eq!(total(&sealed), 9 * u32::from(FULL), "and what it had no room for is gone");
    }

    #[test]
    fn a_release_into_a_wall_or_off_the_field_puts_nothing_down() {
        let mut field = TileField::new(5, 5);
        release(&mut field, Point::new(2, 2), 500, |p| p != Point::new(2, 2), rolls(0));
        release(&mut field, Point::new(9, 2), 500, open, rolls(0));
        assert!(field.is_clear());
    }

    fn harms() -> Registry<crate::StatusDef> {
        Registry::from_defs(vec![crate::StatusDef::new("scalded")]).unwrap()
    }

    #[test]
    fn a_gas_vented_by_a_tile_on_a_cycle_reads_from_its_file() {
        use atglyph_core::DiceRoll;
        let statuses = harms();
        let gases = load(
            r#"#![enable(implicit_some)]
            [
                (name: "steam", inflicts: (30, "scalded", 1), vent: (tile: "vent", amount: 400, cycle: (on: "2d4", off: "2d10+9", warns: 2))),
                (name: "mist", vent: (tile: "pool", amount: 30)),
                (name: "reek", vent: (tile: "crack", amount: 5, cycle: (on: 1, off: "1d6"))),
                (name: "smoke"),
            ]"#,
            &Names::new().statuses(&statuses),
        )
        .unwrap();
        let vent = |name: &str| gases.get(gases.expect(name)).vent.clone();
        let design = Cycle { on: DiceRoll::new(2, 4), off: DiceRoll { num: 2, sides: 10, bonus: 9 }, warns: 2 };
        assert_eq!(vent("steam"), Some(GasVent { tile: "vent".into(), amount: 400, cycle: Some(design) }));
        assert_eq!(vent("mist"), Some(GasVent { tile: "pool".into(), amount: 30, cycle: None }), "with no cycle, always on");
        assert_eq!(vent("reek").and_then(|v| v.cycle).map(|c| c.warns), Some(0), "no warning when `warns` is left out");
        assert_eq!(vent("smoke"), None, "and a gas no tile vents");
    }

    /// The machines design's rule that a rhythm that can hurt must be
    /// readable: a cycle with no warning is refused on a gas that
    /// inflicts, and left to one that does not.
    #[test]
    fn a_vent_of_a_harmful_gas_whose_cycle_gives_no_warning_is_refused_by_name() {
        let statuses = harms();
        let names = Names::new().statuses(&statuses);
        let refused = load(
            r#"#![enable(implicit_some)]
            [
                (name: "steam", inflicts: (30, "scalded", 1), vent: (tile: "vent", amount: 400, cycle: (on: "2d4", off: "2d10+9", warns: 0))),
                (name: "brine", inflicts: (30, "scalded", 1), vent: (tile: "vent", amount: 400, cycle: (on: "2d4", off: "2d10+9"))),
                (name: "fog", vent: (tile: "vent", amount: 400, cycle: (on: "2d4", off: "2d10+9"))),
                (name: "haze", inflicts: (30, "scalded", 1), vent: (tile: "vent", amount: 400, cycle: (on: "2d4", off: "2d10+9", warns: 1))),
                (name: "fume", inflicts: (30, "scalded", 1), vent: (tile: "vent", amount: 400)),
            ]"#,
            &names,
        )
        .expect_err("a harmful rhythm with no warning")
        .to_string();
        assert!(refused.contains("steam") && refused.contains("brine") && refused.contains("warns"), "{refused}");
        for fine in ["fog", "haze", "fume"] {
            assert!(!refused.contains(fine), "{fine} is fine: {refused}");
        }
    }

    #[test]
    fn a_vent_whose_dice_could_come_to_less_than_one_turn_is_refused_by_name() {
        let refused = load(
            r#"#![enable(implicit_some)]
            [
                (name: "steam", vent: (tile: "vent", amount: 400, cycle: (on: "1d4-1", off: "2d10+9"))),
                (name: "brine", vent: (tile: "vent", amount: 400, cycle: (on: "2d4", off: 0))),
                (name: "fog", vent: (tile: "vent", amount: 400, cycle: (on: 1, off: "1d2"))),
            ]"#,
            &Names::new(),
        )
        .expect_err("a phase that could last no turn")
        .to_string();
        assert!(refused.contains("steam") && refused.contains("1d4-1") && refused.contains("`on`"), "{refused}");
        assert!(refused.contains("brine") && refused.contains("`off`"), "{refused}");
        assert!(!refused.contains("fog"), "{refused}");
    }

    #[test]
    fn a_vent_that_gives_off_nothing_is_refused_by_name() {
        let refused = load(r#"#![enable(implicit_some)] [(name: "steam", vent: (tile: "vent", amount: 0))]"#, &Names::new())
            .expect_err("an amount of nothing")
            .to_string();
        assert!(refused.contains("steam") && refused.contains("amount"), "{refused}");
    }

    #[test]
    fn gases_load_by_name_and_an_unknown_status_is_named() {
        use crate::status::StatusDef;
        let statuses = Registry::from_defs(vec![StatusDef::new("choking")]).unwrap();
        let names = Names::new().statuses(&statuses);
        let gases =
            load(r#"[(name: "smoke", spread: 70, veils_at: Some(90)), (name: "fumes", burns: true, inflicts: Some((60, "choking", 2)))]"#, &names).unwrap();
        let smoke = gases.get(gases.expect("smoke"));
        assert_eq!((smoke.spread, smoke.fade, smoke.veils(89), smoke.veils(90)), (70, 10, false, true));
        let fumes = gases.get(gases.expect("fumes"));
        assert!(fumes.burns);
        assert_eq!(fumes.breathed(59), None, "too thin to bite");
        assert_eq!(fumes.breathed(60), Some(Breath { at: 60, status: statuses.expect("choking"), turns: atglyph_core::DiceRoll::flat(2) }));

        let err = load(r#"[(name: "fumes", inflicts: Some((60, "chokign", 2)))]"#, &names).unwrap_err().to_string();
        assert!(err.contains("fumes") && err.contains("chokign"), "{err}");
    }
}
