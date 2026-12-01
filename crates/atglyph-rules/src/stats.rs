//! Stats and the modifiers that stack on them.
//!
//! A stat is a registered id. A modifier is one of four operations on one
//! stat. An actor's [`Stats`] holds base values and every modifier from
//! gear, statuses and traits, and computes the final value on demand:
//! adds, then multipliers compounded, then floors and caps. Adding a stat
//! is a registry entry, not a code change.

use crate::content::{Named, Registry};
use atglyph_core::Id;
use serde::{Deserialize, Serialize};

/// A registered stat.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StatDef {
    /// The name content refers to it by.
    pub name: String,
    /// The value an actor has with nothing set.
    #[serde(default)]
    pub base: i32,
    /// The lowest final value, if any.
    #[serde(default)]
    pub min: Option<i32>,
    /// The highest final value, if any.
    #[serde(default)]
    pub max: Option<i32>,
    /// Whether less of it is better for whoever has it, a load or a noise
    /// made, so a screen weighing gear tells a fall as a gain. Off by
    /// default, more being better for most stats.
    #[serde(default)]
    pub lower_is_better: bool,
}

impl StatDef {
    /// A stat with a base and no bounds.
    pub fn new(name: impl Into<String>, base: i32) -> Self {
        Self { name: name.into(), base, min: None, max: None, lower_is_better: false }
    }

    /// Makes less of it the better.
    pub fn lower_is_better(mut self) -> Self {
        self.lower_is_better = true;
        self
    }

    /// Bounds the final value.
    pub fn clamp(mut self, min: i32, max: i32) -> Self {
        self.min = Some(min);
        self.max = Some(max);
        self
    }
}

impl Named for StatDef {
    fn name(&self) -> &str {
        &self.name
    }
}

/// A registered stat id.
pub type StatId = Id<StatDef>;

/// What a modifier does to a stat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Op {
    /// Adds to the base. Every add is summed.
    Add(i32),
    /// Multiplies by a percentage, 100 being no change. Multipliers
    /// compound after the adds.
    MulPct(i32),
    /// The final value is at least this.
    AtLeast(i32),
    /// The final value is at most this.
    AtMost(i32),
}

/// What put a modifier on a stat, so it can be taken off when that goes.
///
/// A tagged value rather than an opaque number, because two systems fold
/// modifiers into one [`Stats`] without knowing about each other: statuses
/// tag theirs and remove them one instance at a time, the gear fold
/// strips every item's and puts the worn ones back, and neither may touch
/// the other's. A game's own sources sit under [`ModifierSource::Game`] with a
/// number of the game's choosing, and nothing in the engine removes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModifierSource {
    /// A status, by id and which instance of it when it stacks.
    Status {
        /// Which status.
        status: crate::status::StatusId,
        /// Which application, for a status that stacks.
        instance: u16,
    },
    /// A worn item, by whatever handle the layer folding gear uses: the
    /// Bevy layer writes the entity's bits.
    Item(u64),
    /// Something of the game's own: a trait, a blessing, a curse.
    Game(u64),
    /// What the actor's own kind changes about it while it holds a status,
    /// by which status: a body that stops mending while it burns. Apart
    /// from [`Status`](Self::Status), which is what the status does to
    /// anyone, because this is what it does to one kind.
    Holding(crate::status::StatusId),
}

impl ModifierSource {
    /// Whether a worn item put this on.
    pub const fn is_item(self) -> bool {
        matches!(self, ModifierSource::Item(_))
    }
}

/// One change to one stat, tagged with where it came from so it can be
/// removed when the source goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Modifier {
    /// Which stat.
    pub stat: StatId,
    /// What it does.
    pub op: Op,
    /// What applied it.
    pub source: ModifierSource,
}

impl Modifier {
    /// A modifier from `source`.
    pub const fn new(stat: StatId, op: Op, source: ModifierSource) -> Self {
        Self { stat, op, source }
    }
}

/// An actor's base values and active modifiers.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Stats {
    base: Vec<Option<i32>>,
    modifiers: Vec<Modifier>,
}

impl Stats {
    /// Stats with nothing set: every stat reads its definition's base.
    pub fn new() -> Self {
        Self::default()
    }

    /// Overrides the base of `stat` for this actor.
    pub fn set_base(&mut self, stat: StatId, value: i32) {
        let i = stat.index();
        if self.base.len() <= i {
            self.base.resize(i + 1, None);
        }
        self.base[i] = Some(value);
    }

    /// This actor's base for `stat`, or the definition's.
    pub fn base(&self, stat: StatId, defs: &Registry<StatDef>) -> i32 {
        self.base.get(stat.index()).copied().flatten().unwrap_or_else(|| defs.get(stat).base)
    }

    /// Adds a modifier.
    pub fn add(&mut self, m: Modifier) {
        self.modifiers.push(m);
    }

    /// Removes every modifier from `source`. Returns how many went.
    pub fn remove_source(&mut self, source: ModifierSource) -> usize {
        let before = self.modifiers.len();
        self.modifiers.retain(|m| m.source != source);
        before - self.modifiers.len()
    }

    /// Removes every modifier whose source fails `keep`. Returns how many went.
    pub fn retain_sources(&mut self, keep: impl Fn(ModifierSource) -> bool) -> usize {
        let before = self.modifiers.len();
        self.modifiers.retain(|m| keep(m.source));
        before - self.modifiers.len()
    }

    /// Every active modifier.
    pub fn modifiers(&self) -> &[Modifier] {
        &self.modifiers
    }

    /// The final value of `stat`: base plus adds, times each multiplier
    /// in turn, then floors and caps, then the definition's bounds.
    pub fn value(&self, stat: StatId, defs: &Registry<StatDef>) -> i32 {
        self.value_adding(stat, defs, 0)
    }

    /// The final value of `stat` were `extra` one more of its adds: through
    /// its multipliers, floors, caps and bounds as [`value`](Self::value)
    /// takes an add.
    ///
    /// For a reader that knows of more or less of a stat than is there, as a
    /// panel shows a viewer what it believes. Taking the unknown part off
    /// the final value instead would lift a stat out of a cap a status holds
    /// it to, and a stat held at a floor would read below it.
    pub fn value_adding(&self, stat: StatId, defs: &Registry<StatDef>, extra: i32) -> i32 {
        let mut total = self.base(stat, defs) as i64 + extra as i64;
        let mine = || self.modifiers.iter().filter(move |m| m.stat == stat);
        for m in mine() {
            if let Op::Add(n) = m.op {
                total += n as i64;
            }
        }
        for m in mine() {
            if let Op::MulPct(pct) = m.op {
                total = total * pct as i64 / 100;
            }
        }
        for m in mine() {
            match m.op {
                Op::AtLeast(n) => total = total.max(n as i64),
                Op::AtMost(n) => total = total.min(n as i64),
                _ => {}
            }
        }
        let def = defs.get(stat);
        if let Some(min) = def.min {
            total = total.max(min as i64);
        }
        if let Some(max) = def.max {
            total = total.min(max as i64);
        }
        total.clamp(i32::MIN as i64, i32::MAX as i64) as i32
    }

    /// `stat` read as a change to something else rather than a value of
    /// its own: what it adds, its base and adds held to its floors, caps
    /// and bounds as [`value`](Self::value) holds them, and the percent its
    /// multipliers compound to, a hundred for none.
    ///
    /// For a stat that modifies a number kept elsewhere, an actor's pace
    /// among them: its multipliers scale that number, so a `MulPct(50)`
    /// halves whatever it meets, where folded into a stat whose base is
    /// nought it would halve nothing. A stat with no multiplier changes
    /// what it always did, by its value.
    pub fn change(&self, stat: StatId, defs: &Registry<StatDef>) -> StatChange {
        let mine = || self.modifiers.iter().filter(move |m| m.stat == stat);
        let mut add = self.base(stat, defs) as i64;
        let mut pct: i64 = 100;
        for m in mine() {
            match m.op {
                Op::Add(n) => add += n as i64,
                Op::MulPct(p) => pct = pct * p as i64 / 100,
                _ => {}
            }
        }
        for m in mine() {
            match m.op {
                Op::AtLeast(n) => add = add.max(n as i64),
                Op::AtMost(n) => add = add.min(n as i64),
                _ => {}
            }
        }
        let def = defs.get(stat);
        if let Some(min) = def.min {
            add = add.max(min as i64);
        }
        if let Some(max) = def.max {
            add = add.min(max as i64);
        }
        let narrow = |n: i64| n.clamp(i32::MIN as i64, i32::MAX as i64) as i32;
        StatChange { add: narrow(add), pct: narrow(pct) }
    }
}

/// What a stat does to a number kept elsewhere, as [`Stats::change`] reads
/// it: `add` added, then the sum scaled by `pct` percent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatChange {
    /// Added before the multiplier.
    pub add: i32,
    /// The percent the sum is scaled by, a hundred for no change.
    pub pct: i32,
}

impl StatChange {
    /// No change: nothing added, scaled by a hundred.
    pub const NONE: StatChange = StatChange { add: 0, pct: 100 };

    /// This change and `other` together: their adds summed and their
    /// multipliers compounded, rounded down, as two stats on one number.
    pub fn and(self, other: StatChange) -> StatChange {
        let pct = (i64::from(self.pct) * i64::from(other.pct) / 100).clamp(i32::MIN as i64, i32::MAX as i64) as i32;
        StatChange { add: self.add.saturating_add(other.add), pct }
    }
}

impl Default for StatChange {
    fn default() -> Self {
        Self::NONE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defs() -> Registry<StatDef> {
        Registry::from_defs(vec![StatDef::new("hp", 10), StatDef::new("armor", 0).clamp(0, 90), StatDef::new("speed", 100)]).unwrap()
    }

    #[test]
    fn adds_then_multipliers_then_bounds() {
        let d = defs();
        let hp = d.expect("hp");
        let mut s = Stats::new();
        assert_eq!(s.value(hp, &d), 10);
        s.add(Modifier::new(hp, Op::Add(5), ModifierSource::Game(1)));
        s.add(Modifier::new(hp, Op::MulPct(200), ModifierSource::Game(2)));
        s.add(Modifier::new(hp, Op::Add(-3), ModifierSource::Game(3)));
        assert_eq!(s.value(hp, &d), 24, "(10 + 5 - 3) * 2");
        s.add(Modifier::new(hp, Op::AtMost(20), ModifierSource::Game(4)));
        assert_eq!(s.value(hp, &d), 20);
        assert_eq!(s.remove_source(ModifierSource::Game(2)), 1);
        assert_eq!(s.value(hp, &d), 12);
    }

    /// A value read with something more among its adds goes through the
    /// multipliers, the caps and the bounds as an add would: a stat held at
    /// most at a hundred below nothing stays held whatever is added, one
    /// doubled doubles the extra, and nothing added is the value itself.
    #[test]
    fn a_value_read_with_more_added_is_held_by_its_multipliers_caps_and_bounds() {
        let d = defs();
        let (hp, armor) = (d.expect("hp"), d.expect("armor"));
        let mut held = Stats::new();
        held.add(Modifier::new(hp, Op::Add(30), ModifierSource::Item(1)));
        held.add(Modifier::new(hp, Op::AtMost(-100), ModifierSource::Game(1)));
        assert_eq!((held.value_adding(hp, &d, 50), held.value_adding(hp, &d, -50)), (-100, -100), "held at the cap from either side");
        assert_eq!(held.value_adding(hp, &d, -200), -160, "and taken under it by what is added, 10 + 30 - 200");
        let mut doubled = Stats::new();
        doubled.add(Modifier::new(hp, Op::MulPct(200), ModifierSource::Game(2)));
        assert_eq!(doubled.value_adding(hp, &d, 5), 30, "(10 + 5) * 2");
        assert_eq!(doubled.value_adding(armor, &d, -5), 0, "held to the stat's floor");
        assert_eq!(doubled.value_adding(hp, &d, 0), doubled.value(hp, &d), "nothing added is the value");
    }

    /// A stat read as a change to something else keeps what it adds apart
    /// from what it multiplies by: the adds held to the stat's floors, caps
    /// and bounds as its value is, and the multipliers compounded into one
    /// percent, a hundred for none.
    #[test]
    fn a_stat_read_as_a_change_keeps_its_adds_apart_from_its_multipliers() {
        let d = defs();
        let (hp, armor) = (d.expect("hp"), d.expect("armor"));
        let mut s = Stats::new();
        assert_eq!(s.change(hp, &d), StatChange { add: 10, pct: 100 }, "the base, and no multiplier");
        s.add(Modifier::new(hp, Op::Add(-3), ModifierSource::Game(1)));
        s.add(Modifier::new(hp, Op::MulPct(50), ModifierSource::Game(2)));
        s.add(Modifier::new(hp, Op::MulPct(50), ModifierSource::Game(3)));
        assert_eq!(s.change(hp, &d), StatChange { add: 7, pct: 25 }, "two halvings compound to a quarter");
        s.add(Modifier::new(armor, Op::Add(200), ModifierSource::Game(4)));
        assert_eq!(s.change(armor, &d).add, 90, "the adds held to the stat's bounds");
        let haste = StatChange { add: 50, pct: 200 };
        assert_eq!(StatChange { add: -10, pct: 50 }.and(haste), StatChange { add: 40, pct: 100 }, "adds sum and multipliers compound");
        assert_eq!(StatChange::NONE.and(haste), haste, "nothing changes nothing");
    }

    /// The gear fold strips every item's modifier and leaves the rest, so
    /// the sources have to be told apart by kind and not by number.
    #[test]
    fn sources_are_kept_or_dropped_by_kind() {
        let d = defs();
        let hp = d.expect("hp");
        let mut s = Stats::new();
        s.add(Modifier::new(hp, Op::Add(1), ModifierSource::Item(7)));
        s.add(Modifier::new(hp, Op::Add(2), ModifierSource::Status { status: crate::status::StatusId::from_raw(0), instance: 0 }));
        s.add(Modifier::new(hp, Op::Add(4), ModifierSource::Game(7)));
        assert_eq!(s.retain_sources(|source| !source.is_item()), 1, "one item's modifier went");
        assert_eq!(s.value(hp, &d), 16, "the status's and the game's stayed, though one shares the item's number");
    }

    #[test]
    fn per_actor_base_and_definition_bounds() {
        let d = defs();
        let armor = d.expect("armor");
        let mut s = Stats::new();
        s.set_base(armor, 50);
        s.add(Modifier::new(armor, Op::Add(70), ModifierSource::Game(9)));
        assert_eq!(s.value(armor, &d), 90, "capped by the definition");
        s.add(Modifier::new(armor, Op::Add(-500), ModifierSource::Game(10)));
        assert_eq!(s.value(armor, &d), 0);
        assert_eq!(s.base(d.expect("speed"), &d), 100);
    }

    #[test]
    fn stats_load_from_ron() {
        let r: Registry<StatDef> = Registry::from_ron_str(r#"[(name: "hp", base: 20), (name: "dodge", min: Some(0), max: Some(75))]"#).unwrap();
        assert_eq!(r.get(r.expect("dodge")).max, Some(75));
        assert_eq!(r.get(r.expect("hp")).base, 20);
    }
}
