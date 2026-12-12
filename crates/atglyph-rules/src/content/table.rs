//! Weighted draws banded by a number: depth, distance from town, danger,
//! and the spawn files a game writes what turns up where in:
//! [`load_spawn_rows`] for one kind a row, [`load_spawn_groups`] for rows
//! of several kinds together, and [`load_spawns`], the first keyed
//! `monster`.

use atglyph_core::{DiceRoll, Id};
use rand::Rng;
use ron::value::RawValue;
use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};

use crate::content::{ContentError, Named, Registry};
use crate::names::Names;

/// One row of a banded table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BandedEntry<T> {
    /// What can be drawn.
    pub item: T,
    /// Lowest band this row applies to, inclusive.
    #[serde(default = "band_min")]
    pub min_band: i32,
    /// Highest band this row applies to, inclusive.
    #[serde(default = "band_max")]
    pub max_band: i32,
    /// Relative chance among the rows that apply.
    #[serde(default = "one")]
    pub weight: u32,
    /// How many are drawn together with the item: dice, at least one.
    #[serde(default = "alone")]
    pub group: DiceRoll,
}

fn alone() -> DiceRoll {
    DiceRoll::flat(1)
}

fn band_min() -> i32 {
    i32::MIN
}
fn band_max() -> i32 {
    i32::MAX
}
fn one() -> u32 {
    1
}

impl<T> BandedEntry<T> {
    /// A row that applies everywhere with weight 1 and a group of one.
    pub fn new(item: T) -> Self {
        Self { item, min_band: i32::MIN, max_band: i32::MAX, weight: 1, group: DiceRoll::flat(1) }
    }

    /// Restricts the row to `min..=max`.
    pub fn bands(mut self, min: i32, max: i32) -> Self {
        self.min_band = min;
        self.max_band = max;
        self
    }

    /// Sets the weight.
    pub fn weight(mut self, weight: u32) -> Self {
        self.weight = weight;
        self
    }

    /// Sets how many come together: a number or dice.
    pub fn group(mut self, group: impl Into<DiceRoll>) -> Self {
        self.group = group.into();
        self
    }

    /// Whether the row applies at `band`.
    pub(crate) fn applies(&self, band: i32) -> bool {
        (self.min_band..=self.max_band).contains(&band)
    }
}

/// Rows that apply at a band, drawn by weight.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct BandedTable<T> {
    entries: Vec<BandedEntry<T>>,
}

impl<T> Default for BandedTable<T> {
    fn default() -> Self {
        Self { entries: Vec::new() }
    }
}

impl<T> BandedTable<T> {
    /// A table from rows.
    pub fn new(entries: Vec<BandedEntry<T>>) -> Self {
        Self { entries }
    }

    /// Adds a row.
    pub fn push(&mut self, entry: BandedEntry<T>) {
        self.entries.push(entry);
    }

    /// Every row.
    pub fn entries(&self) -> &[BandedEntry<T>] {
        &self.entries
    }

    /// The rows that apply at `band`.
    pub fn at(&self, band: i32) -> impl Iterator<Item = &BandedEntry<T>> {
        self.entries.iter().filter(move |e| e.applies(band))
    }

    /// Whether any row applies at `band`.
    pub fn covers(&self, band: i32) -> bool {
        self.at(band).any(|e| e.weight > 0)
    }

    /// Draws one row at `band` by weight among those `keep` accepts, or
    /// `None` if none applies there. No fallback: ask
    /// `band_where` first for the band to draw at.
    pub fn pick_where(&self, band: i32, keep: impl Fn(&T) -> bool, rng: &mut impl Rng) -> Option<&BandedEntry<T>> {
        let kept = || self.at(band).filter(|e| keep(&e.item));
        let total: u64 = kept().map(|e| e.weight as u64).sum();
        if total == 0 {
            return None;
        }
        let mut roll = rng.random_range(0..total);
        for e in kept() {
            if (e.weight as u64) > roll {
                return Some(e);
            }
            roll -= e.weight as u64;
        }
        None
    }

    /// The band a draw among the rows `keep` accepts is made at, the way
    /// `LootTable::band_for` answers for a tag: `band` itself when a kept row
    /// with weight applies there, else the deepest band shallower than it
    /// that one covers, so a request past the table's end gets its deepest,
    /// else the shallowest band deeper. `None` when no kept row has weight.
    pub(crate) fn band_where(&self, band: i32, keep: impl Fn(&T) -> bool) -> Option<i32> {
        let kept: Vec<&BandedEntry<T>> = self.entries.iter().filter(|e| e.weight > 0 && keep(&e.item)).collect();
        if kept.is_empty() {
            return None;
        }
        if kept.iter().any(|e| e.applies(band)) {
            return Some(band);
        }
        let shallower = kept.iter().map(|e| e.max_band).filter(|deepest| *deepest < band).max();
        shallower.or_else(|| kept.iter().map(|e| e.min_band).filter(|shallowest| *shallowest > band).min())
    }

    /// Draws one row at `band` by weight, or `None` if nothing applies.
    pub fn pick(&self, band: i32, rng: &mut impl Rng) -> Option<&BandedEntry<T>> {
        self.pick_where(band, |_| true, rng)
    }

    /// Draws one row and a group size rolled from its dice, at least one;
    /// a fixed group draws nothing more.
    pub fn pick_group(&self, band: i32, rng: &mut impl Rng) -> Option<(&T, u32)> {
        let e = self.pick(band, rng)?;
        Some((&e.item, e.group.roll(rng).max(1) as u32))
    }

    /// The bands in `range` that no row covers, for a guard test.
    pub fn gaps(&self, range: std::ops::RangeInclusive<i32>) -> Vec<i32> {
        range.filter(|b| !self.covers(*b)).collect()
    }
}

/// One draw from a spawn table of several kinds: each kind with the dice of
/// how many of it come, in the order a spawn file writes them.
///
/// Never empty. The first member is the group's leader, which says only
/// that it is written first and placed first; whether it leads in any
/// other sense, such as the others following it, is the game's to decide.
///
/// ```
/// use atglyph_rules::{Named, Names, Registry, SpawnFile, load_spawn_groups};
/// use rand::{SeedableRng, rngs::StdRng};
///
/// struct Beast(&'static str);
/// impl Named for Beast {
///     fn name(&self) -> &str {
///         self.0
///     }
/// }
///
/// let beasts = Registry::from_defs(vec![Beast("rat"), Beast("wolf")]).unwrap();
/// let names = Names::new().with("monster", &beasts);
/// let text = r#"[(group: [("wolf", "1"), ("rat", "2")], bands: (1, 5), weight: 1)]"#;
/// let table = load_spawn_groups(text, SpawnFile::default(), &names, &beasts).unwrap();
/// let group = &table.entries()[0].item;
/// let (wolf, rat) = (beasts.expect("wolf"), beasts.expect("rat"));
/// assert_eq!(*group.leader(), wolf);
/// assert_eq!(group.members().len(), 2);
/// assert_eq!(group.roll(&mut StdRng::seed_from_u64(1)), vec![wolf, rat, rat], "the leader first");
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnGroup<T> {
    members: Vec<(T, DiceRoll)>,
}

impl<T> SpawnGroup<T> {
    /// The member written first.
    pub fn leader(&self) -> &T {
        &self.members[0].0
    }

    /// Every member with its dice, the leader first and the rest in the
    /// order written.
    pub fn members(&self) -> &[(T, DiceRoll)] {
        &self.members
    }

    /// Rolls the group: each member in the order written, repeated as many
    /// times as its dice come to and at least once, so the leader is first.
    pub fn roll(&self, rng: &mut impl Rng) -> Vec<T>
    where
        T: Copy,
    {
        let mut rolled = Vec::new();
        for &(kind, dice) in &self.members {
            let n = dice.roll(rng).max(1) as usize;
            rolled.extend(std::iter::repeat_n(kind, n));
        }
        rolled
    }
}

/// How a spawn file is read: the word its rows name a kind by, and the
/// deepest band any row may reach.
///
/// A game names its kinds by its own word, so one game reads several
/// tables with the one loader. The deepest band is the last band a game
/// has, checked once here; with none, any band is read.
///
/// ```
/// use atglyph_rules::{ContentError, Named, Names, Registry, SpawnFile, load_spawn_rows};
///
/// struct Ware(&'static str);
/// impl Named for Ware {
///     fn name(&self) -> &str {
///         self.0
///     }
/// }
///
/// let wares = Registry::from_defs(vec![Ware("lamp")]).unwrap();
/// let names = Names::new().with("item", &wares);
/// let file = SpawnFile::keyed("item").deepest(10);
/// assert!(load_spawn_rows(r#"[(item: "lamp", bands: (1, 10), weight: 1)]"#, file, &names, &wares).is_ok());
/// let Err(ContentError::Invalid(lines)) = load_spawn_rows(r#"[(item: "lamp", bands: (8, 12), weight: 1)]"#, file, &names, &wares) else {
///     panic!("read past the deepest band")
/// };
/// assert_eq!(lines, vec!["entry 1 (lamp): bands reach 12, past the deepest band 10".to_string()]);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpawnFile<'a> {
    key: &'a str,
    deepest: Option<i32>,
}

impl<'a> SpawnFile<'a> {
    /// Rows that name their kind as `key: "name"`, with no deepest band.
    ///
    /// # Panics
    ///
    /// If `key` is one of the row's other fields, `bands`, `weight` or
    /// `group`, since a row could not tell the two apart.
    pub fn keyed(key: &'a str) -> Self {
        assert!(!ROW_FIELDS.contains(&key), "a spawn file's rows cannot name their kind by {key:?}, which is a field of every row");
        Self { key, deepest: None }
    }

    /// Refuses any row whose bands reach past `band`.
    pub fn deepest(mut self, band: i32) -> Self {
        self.deepest = Some(band);
        self
    }
}

/// Keyed `monster`, with no deepest band: what [`load_spawns`] reads.
impl Default for SpawnFile<'_> {
    fn default() -> Self {
        Self::keyed("monster")
    }
}

/// The fields of a row besides the one that names its kind.
const ROW_FIELDS: [&str; 3] = ["bands", "weight", "group"];

/// Loads where a game's actors turn up from a spawn file, a RON list of
/// rows, each naming one of the game's own `defs`, which `names` must
/// resolve through `Names::with`, into the table a population and a
/// prefab's role draw from.
///
/// Every field of a row:
///
/// - `monster`: a name in the game's own registry.
/// - `bands`: `(shallowest, deepest)`, both included: floors, decks,
///   distance from town, whatever a game's band counts.
/// - `weight`: how often against every other row that applies at a band;
///   only the ratio matters.
/// - `group`: optional; how many come together, a number or dice,
///   `"1d3+1"` for two to four; one when left out.
///
/// A kind may have several rows, so its groups grow with depth, and one
/// with none never turns up by itself. Rows keep the order they are
/// written in, which is the order a draw walks them, so moving one changes
/// what a seed builds. Every problem in the file is reported at once,
/// names that resolve to nothing first.
///
/// The same as [`load_spawn_rows`] with [`SpawnFile::default`]; a table
/// keyed by another word, or held to a deepest band, reads through that.
///
/// ```
/// use atglyph_rules::{Named, Names, Registry, load_spawns};
///
/// struct Beast(&'static str);
/// impl Named for Beast {
///     fn name(&self) -> &str {
///         self.0
///     }
/// }
///
/// let beasts = Registry::from_defs(vec![Beast("rat"), Beast("wolf")]).unwrap();
/// let names = Names::new().with("monster", &beasts);
/// let table = load_spawns(
///     r#"[(monster: "rat", bands: (1, 3), weight: 6, group: "1d3+1"), (monster: "wolf", bands: (2, 9), weight: 1)]"#,
///     &names,
///     &beasts,
/// )
/// .unwrap();
/// assert_eq!(table.entries()[0].item, beasts.expect("rat"), "in the order written");
/// assert_eq!(table.entries()[0].group, atglyph_core::DiceRoll::between(2, 4));
/// assert_eq!(table.entries()[1].group, atglyph_core::DiceRoll::flat(1), "a group of one unless written");
/// assert!(!table.covers(10));
/// ```
pub fn load_spawns<D: Named + 'static>(text: &str, names: &Names<'_>, defs: &Registry<D>) -> Result<BandedTable<Id<D>>, ContentError> {
    load_spawn_rows(text, SpawnFile::default(), names, defs)
}

/// Loads a spawn file of one kind a row, keyed by `file`'s word, into a
/// table of ids whose [`BandedEntry::group`] is the row's dice.
///
/// A row is written `(item: "lamp", bands: (1, 4), weight: 3, group:
/// "1d2")` when `file` is keyed `item`, its fields as [`load_spawns`]
/// gives them. A row with a list of kinds is refused, since a table of
/// one id a row has nowhere to keep them; [`load_spawn_groups`] reads
/// those. `names` resolves the names; `defs` is the registry they belong
/// to, which fixes the id type.
///
/// ```
/// use atglyph_rules::{Named, Names, Registry, SpawnFile, load_spawn_rows};
///
/// struct Ware(&'static str);
/// impl Named for Ware {
///     fn name(&self) -> &str {
///         self.0
///     }
/// }
///
/// let wares = Registry::from_defs(vec![Ware("lamp"), Ware("rope")]).unwrap();
/// let names = Names::new().with("item", &wares);
/// let text = r#"[(item: "lamp", bands: (1, 4), weight: 3), (item: "rope", bands: (2, 6), weight: 1, group: "1d2")]"#;
/// let table = load_spawn_rows(text, SpawnFile::keyed("item"), &names, &wares).unwrap();
/// assert_eq!(table.entries()[1].item, wares.expect("rope"));
/// assert_eq!(table.entries()[1].group, atglyph_core::DiceRoll::new(1, 2));
/// ```
pub fn load_spawn_rows<D: Named + 'static>(text: &str, file: SpawnFile<'_>, names: &Names<'_>, defs: &Registry<D>) -> Result<BandedTable<Id<D>>, ContentError> {
    // `defs` only fixes the id type; `names` resolves the names.
    let _ = defs;
    let rows = read_spawn_file::<D>(text, file, Kinds::One, names)?;
    Ok(BandedTable::new(
        rows.into_iter()
            .map(|row| {
                let (id, dice) = row.members[0];
                BandedEntry::new(id).bands(row.bands.0, row.bands.1).weight(row.weight).group(dice)
            })
            .collect(),
    ))
}

/// Loads a spawn file whose rows may each bring several kinds together,
/// keyed by `file`'s word, into a table of [`SpawnGroup`]s.
///
/// A row is one kind, written as [`load_spawn_rows`] reads it and read as
/// a group of that one kind with its dice, or a list of kinds in `group`
/// and no name field: `(group: [("wolf", "1"), ("rat", "1d3")], bands: (1,
/// 5), weight: 1)`, each kind with its own dice, the first written leading.
/// Every count must come to at least one. A group is the row's whole draw,
/// so each entry's [`BandedEntry::group`] is one. `names` resolves the
/// names; `defs` is the registry they belong to, which fixes the id type.
///
/// ```
/// use atglyph_rules::{Named, Names, Registry, SpawnFile, load_spawn_groups};
///
/// struct Beast(&'static str);
/// impl Named for Beast {
///     fn name(&self) -> &str {
///         self.0
///     }
/// }
///
/// let beasts = Registry::from_defs(vec![Beast("rat"), Beast("wolf")]).unwrap();
/// let names = Names::new().with("monster", &beasts);
/// let text = r#"[
///     (monster: "rat", bands: (1, 3), weight: 4, group: "1d3"),
///     (group: [("wolf", "1"), ("rat", "1d2")], bands: (2, 5), weight: 1),
/// ]"#;
/// let table = load_spawn_groups(text, SpawnFile::default(), &names, &beasts).unwrap();
/// assert_eq!(table.entries()[0].item.members(), &[(beasts.expect("rat"), atglyph_core::DiceRoll::new(1, 3))]);
/// assert_eq!(*table.entries()[1].item.leader(), beasts.expect("wolf"));
/// ```
pub fn load_spawn_groups<D: Named + 'static>(
    text: &str,
    file: SpawnFile<'_>,
    names: &Names<'_>,
    defs: &Registry<D>,
) -> Result<BandedTable<SpawnGroup<Id<D>>>, ContentError> {
    // `defs` only fixes the id type; `names` resolves the names.
    let _ = defs;
    let rows = read_spawn_file::<D>(text, file, Kinds::Several, names)?;
    Ok(BandedTable::new(
        rows.into_iter().map(|row| BandedEntry::new(SpawnGroup { members: row.members }).bands(row.bands.0, row.bands.1).weight(row.weight)).collect(),
    ))
}

/// Whether a loader keeps a row with a list of kinds.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kinds {
    One,
    Several,
}

/// A spawn row read and checked: never empty, the leader first.
struct Row<D> {
    members: Vec<(Id<D>, DiceRoll)>,
    bands: (i32, i32),
    weight: u32,
}

/// Every row of a spawn file, or every problem in it: what could not be
/// read or names nothing first, then what breaks a rule.
fn read_spawn_file<D: 'static>(text: &str, file: SpawnFile<'_>, kinds: Kinds, names: &Names<'_>) -> Result<Vec<Row<D>>, ContentError> {
    let options = crate::names::options();
    let written: Vec<Box<RawValue>> = options.from_str(text).map_err(|e| ContentError::Parse(e.to_string()))?;
    let mut problems = Problems::default();
    let mut rows = Vec::new();
    for (i, raw) in written.iter().enumerate() {
        match options.from_str::<Fields>(raw.get_ron()) {
            Ok(fields) => rows.extend(read_row(&fields, i + 1, file, kinds, names, &mut problems)),
            Err(e) => problems.unread.push(format!("entry {}: {}", i + 1, e.code)),
        }
    }
    if problems.unread.is_empty() && problems.broken.is_empty() {
        Ok(rows)
    } else {
        Err(ContentError::Invalid(problems.unread.into_iter().chain(problems.broken).collect()))
    }
}

/// What is wrong in a spawn file, in the two runs it is reported in.
#[derive(Default)]
struct Problems {
    /// Fields that do not parse, are unknown or missing, and names that
    /// resolve to nothing.
    unread: Vec<String>,
    /// Rows that read but break a rule.
    broken: Vec<String>,
}

/// The group a row writes: dice for its one kind, or a list of kinds.
enum Written {
    Dice(DiceRoll),
    List(Vec<(String, DiceRoll)>),
}

/// A row's fields as written, each read on its own so the field that names
/// the kind can be the caller's word, which serde's derive cannot take.
struct Fields(Vec<(String, Box<RawValue>)>);

impl Fields {
    /// Whether the row writes `field` at all, read or not.
    fn wrote(&self, field: &str) -> bool {
        self.0.iter().any(|(f, _)| f == field)
    }
}

impl<'de> Deserialize<'de> for Fields {
    fn deserialize<De: Deserializer<'de>>(deserializer: De) -> Result<Self, De::Error> {
        struct Visit;
        impl<'de> Visitor<'de> for Visit {
            type Value = Fields;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a spawn row, `(field: value, ..)`")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Fields, M::Error> {
                let mut fields = Vec::new();
                while let Some(field) = map.next_key::<String>()? {
                    fields.push((field, map.next_value::<Box<RawValue>>()?));
                }
                Ok(Fields(fields))
            }
        }
        deserializer.deserialize_struct("row", &[], Visit)
    }
}

/// A row's fields once each has been read, before any rule is checked.
#[derive(Default)]
struct Read {
    name: Option<String>,
    group: Option<Written>,
    bands: Option<(i32, i32)>,
    weight: Option<u32>,
}

impl Read {
    /// Reads each of `fields` as `file` names them, with what could not be
    /// read: a field that does not parse, an unknown or repeated one, and a
    /// required one left out.
    fn of(fields: &Fields, file: SpawnFile<'_>) -> (Self, Vec<String>) {
        let options = crate::names::options();
        let mut read = Read::default();
        let mut unread = Vec::new();
        for (i, (field, raw)) in fields.0.iter().enumerate() {
            if fields.0[..i].iter().any(|(earlier, _)| earlier == field) {
                unread.push(format!("`{field}` is written twice"));
                continue;
            }
            let text = raw.get_ron();
            let parsed = match field.as_str() {
                f if f == file.key => options.from_str(text).map(|n| read.name = Some(n)),
                "bands" => options.from_str(text).map(|b| read.bands = Some(b)),
                "weight" => options.from_str(text).map(|w| read.weight = Some(w)),
                "group" if text.trim_start().starts_with('[') => options.from_str(text).map(|l| read.group = Some(Written::List(l))),
                "group" => options.from_str(text).map(|d| read.group = Some(Written::Dice(d))),
                other => {
                    unread.push(format!("unknown field `{other}`; a row writes `{}`, `bands`, `weight` and `group`", file.key));
                    Ok(())
                }
            };
            if let Err(e) = parsed {
                unread.push(format!("`{field}`: {}", e.code));
            }
        }
        for (field, missing) in [("bands", read.bands.is_none()), ("weight", read.weight.is_none())] {
            if missing && !fields.wrote(field) {
                unread.push(format!("`{field}` is missing"));
            }
        }
        (read, unread)
    }

    /// What the row is called in a message: its kind, or its leader's.
    fn label(&self, entry: usize) -> String {
        let leader = match (&self.name, &self.group) {
            (Some(name), _) => Some(name),
            (None, Some(Written::List(list))) => list.first().map(|(name, _)| name),
            _ => None,
        };
        match leader {
            Some(name) => format!("entry {entry} ({name})"),
            None => format!("entry {entry}"),
        }
    }
}

/// Reads one row, the `entry`th, and checks it against every rule a spawn
/// row keeps, the one place those rules are: the row, or `None` with every
/// problem in it added to `problems`, each naming the entry.
///
/// A row whose kind resolves to nothing is still checked for the rest, so
/// a file is fixed in one round.
fn read_row<D: 'static>(fields: &Fields, entry: usize, file: SpawnFile<'_>, kinds: Kinds, names: &Names<'_>, problems: &mut Problems) -> Option<Row<D>> {
    let (read, mut unread) = Read::of(fields, file);
    let at = read.label(entry);
    let key = file.key;
    let mut broken = Vec::new();
    let written: Vec<(String, DiceRoll)> = match (read.name, read.group) {
        (Some(name), None) => vec![(name, DiceRoll::flat(1))],
        (Some(name), Some(Written::Dice(dice))) => {
            if dice.min() < 1 {
                broken.push(format!("a group of {dice} could come to no group at all"));
            }
            vec![(name, dice)]
        }
        (Some(_), Some(Written::List(_))) => {
            broken.push(format!("both a {key} and a list of kinds in its group; write one or the other"));
            Vec::new()
        }
        (None, Some(Written::List(list))) if list.is_empty() => {
            broken.push("a group of no kinds".to_string());
            Vec::new()
        }
        (None, Some(Written::List(list))) => {
            if kinds == Kinds::One {
                broken.push("a list of kinds in its group, but this table is read one kind a row".to_string());
            }
            for (kind, dice) in &list {
                if DiceRoll::min(*dice) < 1 {
                    broken.push(format!("{kind} at {dice} could come to none of it"));
                }
            }
            list
        }
        (None, group) if !fields.wrote(key) && (matches!(group, Some(Written::Dice(_))) || !fields.wrote("group")) => {
            broken.push(format!("neither a {key} nor a list of kinds in its group"));
            Vec::new()
        }
        // What it wrote did not read, which is already said.
        (None, _) => Vec::new(),
    };
    let mut members = Vec::new();
    for (kind, dice) in written {
        match names.id::<D>(&kind) {
            Ok(id) => members.push((id, dice)),
            Err(e) => unread.push(e),
        }
    }
    if let Some((shallowest, deepest)) = read.bands {
        if shallowest > deepest {
            broken.push(format!("bands {shallowest} to {deepest} is no range at all"));
        }
        if let Some(last) = file.deepest.filter(|last| deepest > *last) {
            broken.push(format!("bands reach {deepest}, past the deepest band {last}"));
        }
    }
    if read.weight == Some(0) {
        broken.push("a weight of nothing is never drawn; leave the row out instead".to_string());
    }
    let fine = unread.is_empty() && broken.is_empty();
    problems.unread.extend(unread.into_iter().map(|e| format!("{at}: {e}")));
    problems.broken.extend(broken.into_iter().map(|e| format!("{at}: {e}")));
    match (fine, read.bands, read.weight) {
        (true, Some(bands), Some(weight)) => Some(Row { members, bands, weight }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{SeedableRng, rngs::StdRng};

    fn table() -> BandedTable<&'static str> {
        BandedTable::new(vec![
            BandedEntry::new("rat").bands(1, 5).weight(3).group(DiceRoll::between(2, 4)),
            BandedEntry::new("wolf").bands(3, 10).weight(1),
            BandedEntry::new("bear").bands(8, 10).weight(2),
        ])
    }

    fn rows() -> BandedTable<&'static str> {
        BandedTable::new(vec![
            BandedEntry::new("rat").bands(1, 10).weight(5),
            BandedEntry::new("crab").bands(2, 7).weight(3),
            BandedEntry::new("heavy").bands(3, 8).weight(2),
            BandedEntry::new("ghost").bands(1, 10).weight(0),
        ])
    }

    #[test]
    fn rows_apply_by_band_and_weights_bias_the_draw() {
        let t = table();
        let mut rng = StdRng::seed_from_u64(1);
        let mut rats = 0;
        for _ in 0..1000 {
            if t.pick(4, &mut rng).unwrap().item == "rat" {
                rats += 1;
            }
        }
        assert!((650..850).contains(&rats), "{rats}");
        assert_eq!(t.pick(1, &mut rng).unwrap().item, "rat");
        assert!(t.pick(11, &mut rng).is_none());
        assert_eq!(t.gaps(0..=12), vec![0, 11, 12]);
        assert!(t.covers(9));
    }

    /// A group is dice, `1d3+1` rolling two to four: every size turns up
    /// and none outside, and a row written with none is a group of one.
    #[test]
    fn groups_roll_within_their_dice() {
        let t = table();
        let mut rng = StdRng::seed_from_u64(2);
        let sizes: Vec<u32> = (0..300).map(|_| t.pick_group(2, &mut rng).unwrap().1).collect();
        assert!(sizes.iter().all(|n| (2..=4).contains(n)) && [2, 3, 4].iter().all(|n| sizes.contains(n)), "{sizes:?}");
        assert_eq!(BandedEntry::new("wolf").group, DiceRoll::flat(1));
    }

    #[test]
    fn groups_stay_in_range() {
        let t = table();
        let mut rng = StdRng::seed_from_u64(2);
        for _ in 0..200 {
            let (item, n) = t.pick_group(2, &mut rng).unwrap();
            assert_eq!(*item, "rat");
            assert!((2..=4).contains(&n));
        }
    }

    #[test]
    fn loads_from_ron_with_defaults() {
        let t: BandedTable<String> = ron::from_str(r#"[(item: "a"), (item: "b", min_band: 5, weight: 0)]"#).unwrap();
        assert!(t.entries()[0].applies(i32::MAX));
        assert_eq!(t.entries()[1].weight, 0);
        assert!(!t.covers(6) || t.entries()[0].applies(6));
    }

    #[test]
    fn a_restricted_draw_never_returns_a_row_it_was_told_to_leave_out() {
        let table = rows();
        for s in 0..500 {
            let mut rng = StdRng::seed_from_u64(s);
            let e = table.pick_where(5, |n| *n != "rat", &mut rng).unwrap();
            assert_ne!(e.item, "rat", "seed {s}");
            assert_ne!(e.item, "ghost", "seed {s}: a row with no weight is never drawn");
        }
    }

    #[test]
    fn an_unrestricted_draw_is_the_plain_draw_over_a_span_of_seeds() {
        let table = rows();
        for s in 0..500 {
            let (mut a, mut b) = (StdRng::seed_from_u64(s), StdRng::seed_from_u64(s));
            assert_eq!(table.pick(4, &mut a).map(|e| e.item), table.pick_where(4, |_| true, &mut b).map(|e| e.item), "seed {s}");
        }
    }

    #[test]
    fn a_restricted_band_is_exact_where_a_kept_row_applies_and_falls_back_shallower_first() {
        let table = rows();
        let heavy_or_crab = |n: &&str| *n == "heavy" || *n == "crab";
        assert_eq!(table.band_where(5, heavy_or_crab), Some(5), "both apply at five");
        assert_eq!(table.band_where(12, heavy_or_crab), Some(8), "past the deepest, the deepest");
        assert_eq!(table.band_where(1, heavy_or_crab), Some(2), "shallower than all, the shallowest");
        assert_eq!(table.band_where(5, |n| *n == "ghost"), None, "a row with no weight covers nothing");
        assert_eq!(table.band_where(5, |n| *n == "nobody"), None);
    }

    struct Beast(&'static str);

    impl Named for Beast {
        fn name(&self) -> &str {
            self.0
        }
    }

    #[test]
    fn a_spawn_file_names_every_row_that_could_never_be_drawn_at_once() {
        let beasts = Registry::from_defs(vec![Beast("rat"), Beast("wolf")]).unwrap();
        let names = Names::new().with("monster", &beasts);
        let text = r#"[
            (monster: "rat", bands: (4, 2), weight: 1),
            (monster: "wolf", bands: (1, 3), weight: 0),
            (monster: "rat", bands: (1, 3), weight: 1, group: "1d2-2"),
        ]"#;
        let Err(ContentError::Invalid(errors)) = load_spawns(text, &names, &beasts) else { panic!("it read") };
        assert_eq!(errors.len(), 3, "{errors:?}");
        assert!(errors[0].starts_with("entry 1 (rat): bands 4 to 2"), "{errors:?}");
        assert!(errors[2].contains("1d2-2") && errors[2].contains("no group"), "{errors:?}");
        let ranged = load_spawns(r#"[(monster: "rat", bands: (1, 3), weight: 1, group: (2, 4))]"#, &names, &beasts);
        assert!(ranged.is_err(), "a group is dice now, not a range");
        assert!(load_spawns(r#"[(monster: "rat", floors: (1, 2), weight: 1)]"#, &names, &beasts).is_err(), "a band under a name of a game's own");
    }

    /// The made-up registry every spawn-file test reads against.
    fn beasts() -> Registry<Beast> {
        Registry::from_defs(vec![Beast("rat"), Beast("wolf")]).unwrap()
    }

    /// What a refused file says, every line of it.
    fn refusal<T: std::fmt::Debug>(loaded: Result<T, ContentError>) -> Vec<String> {
        match loaded {
            Err(ContentError::Invalid(errors)) => errors,
            other => panic!("not refused line by line: {other:?}"),
        }
    }

    #[test]
    fn a_row_is_keyed_by_the_callers_word() {
        let beasts = beasts();
        let names = Names::new().with("item", &beasts);
        let text = r#"[(item: "rat", bands: (1, 3), weight: 2)]"#;
        let table = load_spawn_rows(text, SpawnFile::keyed("item"), &names, &beasts).unwrap();
        assert_eq!(table.entries()[0].item, beasts.expect("rat"));
        assert_eq!((table.entries()[0].min_band, table.entries()[0].max_band, table.entries()[0].weight), (1, 3, 2));
        assert_eq!(table.entries()[0].group, DiceRoll::flat(1));
        let errors = refusal(load_spawn_rows(text, SpawnFile::keyed("monster"), &names, &beasts));
        assert!(errors.iter().any(|e| e.contains("item")), "{errors:?}");
        assert!(refusal(load_spawns(text, &names, &beasts)).iter().any(|e| e.contains("item")), "load_spawns still reads monster:");
    }

    #[test]
    fn a_group_of_several_kinds_rolls_its_leader_first() {
        let beasts = beasts();
        let names = Names::new().with("monster", &beasts);
        let text = r#"[(group: [("wolf", "1"), ("rat", "1d3")], bands: (1, 5), weight: 1)]"#;
        let table = load_spawn_groups(text, SpawnFile::default(), &names, &beasts).unwrap();
        let group = &table.entries()[0].item;
        let (wolf, rat) = (beasts.expect("wolf"), beasts.expect("rat"));
        assert_eq!(*group.leader(), wolf);
        assert_eq!(group.members(), &[(wolf, DiceRoll::flat(1)), (rat, DiceRoll::new(1, 3))]);
        let mut rng = StdRng::seed_from_u64(3);
        let mut counts = Vec::new();
        for _ in 0..200 {
            let rolled = group.roll(&mut rng);
            assert_eq!(rolled[0], wolf, "{rolled:?}");
            assert!(rolled[1..].iter().all(|id| *id == rat), "{rolled:?}");
            counts.push(rolled.len() - 1);
        }
        assert!(counts.iter().all(|n| (1..=3).contains(n)), "{counts:?}");
        assert!([1, 2, 3].iter().all(|n| counts.contains(n)), "{counts:?}");
        let errors = refusal(load_spawn_rows(text, SpawnFile::default(), &names, &beasts));
        assert!(errors[0].contains("a list of kinds in its group, but this table is read one kind a row"), "{errors:?}");
    }

    #[test]
    fn a_lone_kind_with_dice_is_a_group_of_one_kind() {
        let beasts = beasts();
        let names = Names::new().with("monster", &beasts);
        let text = r#"[(monster: "rat", group: "1d3+1", bands: (1, 5), weight: 1)]"#;
        let table = load_spawn_groups(text, SpawnFile::default(), &names, &beasts).unwrap();
        assert_eq!(table.entries()[0].item.members(), &[(beasts.expect("rat"), DiceRoll::between(2, 4))]);
    }

    #[test]
    fn every_problem_in_a_group_file_is_reported() {
        let beasts = beasts();
        let names = Names::new().with("monster", &beasts);
        let text = r#"[
            (monster: "rat", group: [("wolf", "1")], bands: (1, 3), weight: 1),
            (bands: (1, 3), weight: 1),
            (group: [], bands: (1, 3), weight: 1),
            (group: [("wolf", "1d2-1")], bands: (1, 3), weight: 1),
            (monster: "rat", bands: (5, 2), weight: 1),
            (monster: "wolf", bands: (1, 3), weight: 0),
            (monster: 5, group: "1d3", bands: (1, 3), weight: 1),
        ]"#;
        let errors = refusal(load_spawn_groups(text, SpawnFile::default(), &names, &beasts));
        assert_eq!(errors.len(), 7, "{errors:?}");
        let unread = &errors[0];
        assert!(unread.starts_with("entry 7: `monster`"), "a name that does not read is said once, first: {errors:?}");
        let errors = &errors[1..];
        for (i, e) in errors.iter().enumerate() {
            assert!(e.starts_with(&format!("entry {}", i + 1)), "{errors:?}");
        }
        assert!(errors[0].contains("one or the other"), "{errors:?}");
        assert!(errors[1].contains("neither"), "{errors:?}");
        assert!(errors[2].contains("no kinds"), "{errors:?}");
        assert!(errors[3].contains("1d2-1"), "{errors:?}");
        assert!(errors[4].contains("bands 5 to 2"), "{errors:?}");
        assert!(errors[5].contains("weight of nothing"), "{errors:?}");
    }

    #[test]
    fn an_unknown_kind_in_a_list_is_named() {
        let beasts = beasts();
        let names = Names::new().with("monster", &beasts);
        let text = r#"[
            (monster: "rat", bands: (4, 2), weight: 1),
            (group: [("wolf", "1"), ("wyrm", "1")], bands: (1, 3), weight: 1),
        ]"#;
        let errors = refusal(load_spawn_groups(text, SpawnFile::default(), &names, &beasts));
        assert_eq!(errors.len(), 2, "the unknown name and the band beside it: {errors:?}");
        assert!(errors[0].starts_with("entry 2") && errors[0].contains("\"wyrm\""), "unknown names first: {errors:?}");
        assert!(errors[1].starts_with("entry 1 (rat): bands 4 to 2"), "{errors:?}");
    }

    #[test]
    fn the_deepest_band_is_checked() {
        let beasts = beasts();
        let names = Names::new().with("monster", &beasts);
        let file = SpawnFile::default().deepest(10);
        assert!(load_spawn_rows(r#"[(monster: "rat", bands: (1, 10), weight: 1)]"#, file, &names, &beasts).is_ok());
        let errors = refusal(load_spawn_groups(r#"[(monster: "rat", bands: (9, 11), weight: 1)]"#, file, &names, &beasts));
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].starts_with("entry 1 (rat)") && errors[0].contains("11") && errors[0].contains("10"), "{errors:?}");
    }
}
