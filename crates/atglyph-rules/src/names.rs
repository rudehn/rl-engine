//! Where a content file's names are looked up.
//!
//! A definition in RON names other content: an ability names the stat it
//! spends and the status it requires, a monster names the damage kind it
//! deals and the faction it fights for, an item names the slot it is worn
//! in. Every such name is resolved once, at load, so nothing compares
//! strings during play and a typo fails at startup saying what was wrong.
//!
//! [`Names`] borrows whichever registries a game has, the engine's and its
//! own alike, and every loader reads through it. A game's own definition
//! type writes a named field as a [`NameRef`], loads its file with
//! [`Names::load`], and holds ids from then on: no validation pass, no
//! second lookup at spawn, and no string that could still be wrong. A file
//! of rows that name content without being content, a spawn table, loads
//! the same way with [`Names::load_list`].
//!
//! Not every vocabulary is a registry loaded from a file. Some are names a
//! subsystem interns while the app is built, such as the sounds a game
//! declares beside the engine's own, and [`Names::interned`] puts one of
//! those in scope, so content names them the same way and a typo fails the
//! same way.

use std::any::TypeId;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt;

use atglyph_core::{Id, Interner};
use ron::extensions::Extensions;
use ron::options::Options;
use ron::value::RawValue;
use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer};

use crate::content::{ContentError, Named, Registry};
use crate::damage::{DamageKind, DamageKindId};
use crate::equip::{SlotDef, SlotId};
use crate::gas::{GasDef, GasId};
use crate::look::{LookDef, LookId};
use crate::stats::{StatDef, StatId};
use crate::status::{StatusDef, StatusId};
use crate::tag::{TagDef, TagId};

/// A registry, as far as looking a name up in it goes.
trait Table {
    /// Every name and its raw id.
    fn entries(&self) -> Vec<(String, u32)>;
    /// The raw id of `name`.
    fn raw(&self, name: &str) -> Option<u32>;
}

impl<T> Table for Registry<T> {
    fn entries(&self) -> Vec<(String, u32)> {
        (0..self.len() as u32).map(|raw| (self.name(Id::from_raw(raw)).to_string(), raw)).collect()
    }

    fn raw(&self, name: &str) -> Option<u32> {
        self.id(name).map(Id::raw)
    }
}

impl<T> Table for Interner<T> {
    fn entries(&self) -> Vec<(String, u32)> {
        self.iter().map(|(id, name)| (name.to_string(), id.raw())).collect()
    }

    fn raw(&self, name: &str) -> Option<u32> {
        self.get(name).map(Id::raw)
    }
}

/// One registry `Names` can look in, and what its entries are called.
#[derive(Clone, Copy)]
struct Shelf<'a> {
    kind: TypeId,
    what: &'static str,
    table: &'a dyn Table,
}

/// The registries a content file's names resolve against, borrowed for one
/// load.
///
/// Any may be left out. A name looked up in a registry that was never given
/// is reported as unknown, and says so, rather than panicking: a game with
/// no statuses loads abilities that name none, and one that names a status
/// anyway is told there is nothing to find it in.
///
/// Loads chain, because content names content: statuses name stats, and
/// abilities name statuses.
///
/// ```
/// use atglyph_rules::{DamageKind, Names, Registry, StatDef, ability, status};
///
/// let stats = Registry::from_defs(vec![StatDef::new("mana", 20)]).unwrap();
/// let kinds = Registry::from_defs(vec![DamageKind::new("fire")]).unwrap();
/// let names = Names::new().stats(&stats).damage_kinds(&kinds);
///
/// let statuses = status::load(r#"[(name: "burning", ticks: Some(("fire", 2)))]"#, &names).unwrap();
/// let names = names.statuses(&statuses);
/// let abilities = ability::load(r#"[(name: "ignite", mode: Adjacent, costs: [Pool("mana", 4)])]"#, &names).unwrap();
///
/// assert_eq!(statuses.get(statuses.expect("burning")).tick_damage, Some((kinds.expect("fire"), 2.into())));
/// assert_eq!(abilities.len(), 1);
/// assert!(names.tag("powder").is_err(), "no tags were given");
/// ```
#[derive(Clone, Default)]
pub struct Names<'a> {
    shelves: Vec<Shelf<'a>>,
}

impl<'a> Names<'a> {
    /// Nothing to look anything up in.
    pub fn new() -> Self {
        Self::default()
    }

    /// Any registry, the game's own included, with what one of its entries
    /// is called in a message: `with("item", &items)`.
    ///
    /// A second registry of the same type replaces the first.
    pub fn with<T: 'static>(self, what: &'static str, registry: &'a Registry<T>) -> Self {
        self.shelve(TypeId::of::<T>(), what, registry)
    }

    /// Names interned while the app was built rather than loaded from a
    /// file, with what one is called in a message: `interned("sound",
    /// &sounds)`. Looked up with [`id`](Self::id) and read as a
    /// [`NameRef`], exactly as a registry's are.
    ///
    /// A second set of the same type replaces the first, and replaces a
    /// registry of it too: one type has one place its names are looked up.
    pub fn interned<T: 'static>(self, what: &'static str, names: &'a Interner<T>) -> Self {
        self.shelve(TypeId::of::<T>(), what, names)
    }

    fn shelve(mut self, kind: TypeId, what: &'static str, table: &'a dyn Table) -> Self {
        self.shelves.retain(|s| s.kind != kind);
        self.shelves.push(Shelf { kind, what, table });
        self
    }

    /// Stats, for a cost, a requirement or a modifier.
    pub fn stats(self, stats: &'a Registry<StatDef>) -> Self {
        self.with("stat", stats)
    }

    /// Statuses, for a requirement or an effect that inflicts one.
    pub fn statuses(self, statuses: &'a Registry<StatusDef>) -> Self {
        self.with("status", statuses)
    }

    /// Item tags, for an item cost, a requirement or what a thing counts as.
    pub fn tags(self, tags: &'a Registry<TagDef>) -> Self {
        self.with("tag", tags)
    }

    /// Equipment slots, for a requirement or where a thing is worn.
    pub fn slots(self, slots: &'a Registry<SlotDef>) -> Self {
        self.with("slot", slots)
    }

    /// Damage kinds, for a tick, a strike or an effect that deals one.
    pub fn damage_kinds(self, damage_kinds: &'a Registry<DamageKind>) -> Self {
        self.with("damage kind", damage_kinds)
    }

    /// Gases, for an effect that gives one off.
    pub fn gases(self, gases: &'a Registry<GasDef>) -> Self {
        self.with("gas", gases)
    }

    /// Looks, for an ability's or a trigger's `look`, which a game loads
    /// before anything that names one.
    pub fn looks(self, looks: &'a Registry<LookDef>) -> Self {
        self.with("look", looks)
    }

    /// The look named `name`, or why there is none.
    pub fn look(&self, name: &str) -> Result<LookId, String> {
        self.find(TypeId::of::<LookDef>(), "look", name).map(Id::from_raw)
    }

    /// The gas named `name`, or why there is none.
    pub fn gas(&self, name: &str) -> Result<GasId, String> {
        self.id(name)
    }

    /// The `T` named `name`, or why there is none.
    pub fn id<T: 'static>(&self, name: &str) -> Result<Id<T>, String> {
        self.find(TypeId::of::<T>(), short_name::<T>(), name).map(Id::from_raw)
    }

    /// The stat named `name`, or why there is none.
    pub(crate) fn stat(&self, name: &str) -> Result<StatId, String> {
        self.find(TypeId::of::<StatDef>(), "stat", name).map(Id::from_raw)
    }

    /// The status named `name`, or why there is none.
    pub fn status(&self, name: &str) -> Result<StatusId, String> {
        self.find(TypeId::of::<StatusDef>(), "status", name).map(Id::from_raw)
    }

    /// The tag named `name`, or why there is none.
    pub fn tag(&self, name: &str) -> Result<TagId, String> {
        self.find(TypeId::of::<TagDef>(), "tag", name).map(Id::from_raw)
    }

    /// The slot named `name`, or why there is none.
    pub(crate) fn slot(&self, name: &str) -> Result<SlotId, String> {
        self.find(TypeId::of::<SlotDef>(), "slot", name).map(Id::from_raw)
    }

    /// The damage kind named `name`, or why there is none.
    pub fn damage_kind(&self, name: &str) -> Result<DamageKindId, String> {
        self.find(TypeId::of::<DamageKind>(), "damage kind", name).map(Id::from_raw)
    }

    /// Loads a registry of a game's own definitions from RON, resolving every
    /// [`NameRef`] in them through these names.
    ///
    /// Reports every unknown name in the file at once, each prefixed with the
    /// name of the definition it is in, and every entry that does not parse,
    /// prefixed with its position and the `name:` it writes, `entry 3
    /// (rapier)`, or its position alone when even that cannot be read. RON's
    /// `implicit_some` is on, so an optional field is written bare.
    pub fn load<T: DeserializeOwned + Named>(&self, text: &str) -> Result<Registry<T>, ContentError> {
        self.load_checked(text, |_: &T| Vec::new())
    }

    /// Loads a registry as [`load`](Self::load) does, with the game's own
    /// `check` of each definition joining the report: every entry that does
    /// not parse, every unknown name and every line `check` returns, the
    /// last prefixed with the definition's name, `rapier: two-handed and
    /// versatile at once`, all at once.
    ///
    /// For the rules serde cannot see, such as two fields that may not go
    /// together. Checked in [`load`](Self::load)'s `Ok` instead, a file
    /// with one entry that does not parse would hide every broken rule of
    /// the others until it was fixed, and the author would fix a file one
    /// round at a time. `check` sees only an entry whose every name
    /// resolved: an unknown name holds a placeholder id, and a check
    /// reading it would report something the author never wrote.
    ///
    /// ```
    /// use atglyph_rules::{ContentError, DamageKind, NameRef, Named, Names, Registry};
    ///
    /// #[derive(serde::Deserialize)]
    /// struct Blade {
    ///     name: String,
    ///     kind: NameRef<DamageKind>,
    ///     reach: i32,
    /// }
    ///
    /// impl Named for Blade {
    ///     fn name(&self) -> &str {
    ///         &self.name
    ///     }
    /// }
    ///
    /// let kinds = Registry::from_defs(vec![DamageKind::new("cut")]).unwrap();
    /// let names = Names::new().damage_kinds(&kinds);
    /// let reaches = |b: &Blade| if b.reach < 1 { vec![format!("reach {} touches nothing", b.reach)] } else { Vec::new() };
    /// let text = r#"[(name: "knife", kind: "cut", reach: 0), (name: "saw", kind: "rip", reach: 1)]"#;
    /// let Err(ContentError::Invalid(lines)) = names.load_checked::<Blade>(text, reaches) else { panic!("refused") };
    /// assert_eq!(lines, vec!["knife: reach 0 touches nothing".to_string(), "saw: unknown damage kind \"rip\"".to_string()]);
    /// ```
    pub fn load_checked<T: DeserializeOwned + Named>(&self, text: &str, check: impl Fn(&T) -> Vec<String>) -> Result<Registry<T>, ContentError> {
        self.load_checked_with(Extensions::IMPLICIT_SOME, text, check)
    }

    /// [`load_checked`](Self::load_checked) under RON `extensions` of the
    /// engine's choosing, for a file whose shapes read better with more
    /// than `implicit_some`: a look's parts, each written `Path(pace: 8)`
    /// rather than `Path((pace: 8))`.
    pub(crate) fn load_checked_with<T: DeserializeOwned + Named>(
        &self,
        extensions: Extensions,
        text: &str,
        check: impl Fn(&T) -> Vec<String>,
    ) -> Result<Registry<T>, ContentError> {
        let options = Options::default().with_default_extension(extensions);
        let unparsed = |entry: &RawValue, i| match options.from_str::<NameField>(entry.get_ron()) {
            Ok(NameField { name }) => format!("entry {i} ({name})"),
            Err(_) => format!("entry {i}"),
        };
        Registry::from_defs(self.parse(&options, text, |def: &T, _| def.name().to_string(), unparsed, check)?)
    }

    /// Loads a plain list from RON, resolving every [`NameRef`] in it
    /// through these names, for rows that name content without being
    /// content: a spawn table, where one monster has a row per band.
    ///
    /// A list rather than a [`Registry`] because a row has no name of its
    /// own and two rows may name the same thing. Errors are reported as
    /// [`load`](Self::load) reports them, each prefixed with the row's
    /// position, counted from one.
    ///
    /// ```
    /// use atglyph_rules::{DamageKind, NameRef, Names, Registry};
    ///
    /// #[derive(serde::Deserialize)]
    /// struct Weakness {
    ///     kind: NameRef<DamageKind>,
    ///     depth: (i32, i32),
    /// }
    ///
    /// let kinds = Registry::from_defs(vec![DamageKind::new("fire")]).unwrap();
    /// let names = Names::new().damage_kinds(&kinds);
    /// let rows: Vec<Weakness> = names.load_list(r#"[(kind: "fire", depth: (1, 3)), (kind: "fire", depth: (4, 9))]"#).unwrap();
    /// assert_eq!(rows.len(), 2);
    /// assert_eq!(rows[1].kind.id(), kinds.expect("fire"));
    /// assert_eq!(rows[1].depth, (4, 9));
    /// ```
    pub fn load_list<T: DeserializeOwned>(&self, text: &str) -> Result<Vec<T>, ContentError> {
        self.parse(&options(), text, |_: &T, i| format!("entry {i}"), |_, i| format!("entry {i}"), |_| Vec::new())
    }

    /// Every entry of a RON list, parsed with these names in scope, or
    /// every problem with them, each prefixed with what `label` calls the
    /// entry it is in: what does not parse, what names nothing, and what
    /// `check` finds in an entry whose every name resolved. An entry that
    /// does not parse has no value to label, so it is named by what
    /// `unparsed` makes of its text and position.
    fn parse<T: DeserializeOwned>(
        &self,
        options: &Options,
        text: &str,
        label: impl Fn(&T, usize) -> String,
        unparsed: impl Fn(&RawValue, usize) -> String,
        check: impl Fn(&T) -> Vec<String>,
    ) -> Result<Vec<T>, ContentError> {
        let entries: Vec<Box<RawValue>> = options.from_str(text).map_err(|e| ContentError::Parse(e.to_string()))?;
        let _scope = Scope::enter(self);
        let mut defs = Vec::new();
        let mut errors = Vec::new();
        for (i, entry) in entries.iter().enumerate() {
            let parsed = options.from_str::<T>(entry.get_ron());
            let unknown = Scope::take_unknown();
            match parsed {
                Ok(def) => {
                    let at = label(&def, i + 1);
                    let checked = if unknown.is_empty() { check(&def) } else { Vec::new() };
                    errors.extend(unknown.into_iter().chain(checked).map(|e| format!("{at}: {e}")));
                    defs.push(def);
                }
                Err(e) => errors.push(format!("{}: {e}", unparsed(entry, i + 1))),
            }
        }
        if !errors.is_empty() {
            return Err(ContentError::Invalid(errors));
        }
        Ok(defs)
    }

    fn find(&self, kind: TypeId, what: &str, name: &str) -> Result<u32, String> {
        match self.shelves.iter().find(|s| s.kind == kind) {
            Some(shelf) => shelf.table.raw(name).ok_or_else(|| unknown(shelf.what, name)),
            None => Err(format!("unknown {what} {name:?}: no {what} registry was given to look it up in")),
        }
    }
}

/// How every content file is read: RON with `implicit_some` on.
pub(crate) fn options() -> Options {
    Options::default().with_default_extension(Extensions::IMPLICIT_SOME)
}

/// A definition's `name:` field and nothing else, every other field passed
/// over unread: what an entry that does not parse is still called.
#[derive(Deserialize)]
struct NameField {
    name: String,
}

fn unknown(what: &str, name: &str) -> String {
    format!("unknown {what} {name:?}")
}

/// `T`'s name without its path, for a message about a registry of a type
/// no label was given for.
fn short_name<T>() -> &'static str {
    std::any::type_name::<T>().rsplit("::").next().unwrap_or("entry")
}

/// A name in a content file, and the id of the `T` it names once the file
/// is loaded.
///
/// Written as a plain string in RON: `kind: "bite"`. Read only through
/// [`Names::load`] or [`Names::load_list`], which know what registries the
/// names are in, so a `NameRef` that exists names something that exists.
/// Anywhere else it refuses to deserialize rather than hold a name nobody
/// checked.
pub struct NameRef<T>(Id<T>);

impl<T> NameRef<T> {
    /// The id it names.
    pub fn id(self) -> Id<T> {
        self.0
    }
}

impl<T> From<Id<T>> for NameRef<T> {
    fn from(id: Id<T>) -> Self {
        Self(id)
    }
}

impl<T> Clone for NameRef<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for NameRef<T> {}
impl<T> PartialEq for NameRef<T> {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}
impl<T> Eq for NameRef<T> {}
impl<T> fmt::Debug for NameRef<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl<'de, T: 'static> Deserialize<'de> for NameRef<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        match Scope::resolve::<T>(&name) {
            None => Err(D::Error::custom(format!(
                "{name:?} names a `{}`, and a name is read through `Names::load`, which knows where to look it up",
                short_name::<T>()
            ))),
            Some(Ok(raw)) => Ok(NameRef(Id::from_raw(raw))),
            // The load this is part of fails and reports it, so the
            // placeholder is never read.
            Some(Err(())) => Ok(NameRef(Id::from_raw(0))),
        }
    }
}

/// The names a load is reading against, as the deserializer sees them.
///
/// Owned copies of the name tables rather than the borrowed registries,
/// because serde gives a `Deserialize` impl no way to be handed context, and
/// the only place to put it is a thread-local, which cannot hold a borrow.
/// Loads nest, so it is a stack.
struct Scope {
    tables: Vec<(TypeId, &'static str, BTreeMap<String, u32>)>,
    unknown: Vec<String>,
}

thread_local! {
    static SCOPES: RefCell<Vec<Scope>> = const { RefCell::new(Vec::new()) };
}

impl Scope {
    /// Opens a scope over `names` for as long as the guard lives.
    fn enter(names: &Names<'_>) -> ScopeGuard {
        let tables = names.shelves.iter().map(|s| (s.kind, s.what, s.table.entries().into_iter().collect())).collect();
        SCOPES.with(|scopes| scopes.borrow_mut().push(Scope { tables, unknown: Vec::new() }));
        ScopeGuard
    }

    /// The raw id of the `T` named `name` in the innermost scope, `Err` when
    /// it names nothing (recorded for the load to report), and `None` when
    /// no load is under way.
    fn resolve<T: 'static>(name: &str) -> Option<Result<u32, ()>> {
        SCOPES.with(|scopes| {
            let mut scopes = scopes.borrow_mut();
            let scope = scopes.last_mut()?;
            let kind = TypeId::of::<T>();
            let found = match scope.tables.iter().find(|(k, _, _)| *k == kind) {
                Some((_, what, table)) => table.get(name).copied().ok_or_else(|| unknown(what, name)),
                None => {
                    let what = short_name::<T>();
                    Err(format!("unknown {what} {name:?}: no {what} registry was given to look it up in"))
                }
            };
            Some(found.map_err(|e| scope.unknown.push(e)))
        })
    }

    /// The unknown names recorded since the last call.
    fn take_unknown() -> Vec<String> {
        SCOPES.with(|scopes| scopes.borrow_mut().last_mut().map(|s| std::mem::take(&mut s.unknown)).unwrap_or_default())
    }
}

/// Closes the innermost scope when dropped, a panic included.
struct ScopeGuard;

impl Drop for ScopeGuard {
    fn drop(&mut self) {
        SCOPES.with(|scopes| {
            scopes.borrow_mut().pop();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::faction::FactionDef;

    #[test]
    fn a_name_resolves_to_the_id_its_registry_issued() {
        let stats = Registry::from_defs(vec![StatDef::new("mana", 10), StatDef::new("nerve", 5)]).unwrap();
        let names = Names::new().stats(&stats);
        assert_eq!(names.stat("nerve"), Ok(stats.expect("nerve")));
        assert_eq!(names.stat("wisdom"), Err("unknown stat \"wisdom\"".to_string()));
    }

    #[test]
    fn a_registry_that_was_never_given_is_named_in_the_failure() {
        let names = Names::new();
        let why = names.status("burning").expect_err("there are no statuses");
        assert!(why.starts_with("unknown status \"burning\""), "{why}");
        assert!(why.contains("no status registry was given"), "{why}");
    }

    /// A game's own definition, naming the engine's registries and its own.
    #[derive(Debug, Deserialize)]
    struct Beast {
        name: String,
        bite: NameRef<DamageKind>,
        side: NameRef<FactionDef>,
        #[serde(default)]
        drops: Vec<(NameRef<Loot>, u32)>,
        #[serde(default)]
        fears: Option<NameRef<DamageKind>>,
    }

    impl Named for Beast {
        fn name(&self) -> &str {
            &self.name
        }
    }

    #[derive(Debug, Deserialize)]
    struct Loot {
        name: String,
    }

    impl Named for Loot {
        fn name(&self) -> &str {
            &self.name
        }
    }

    struct Vocabulary {
        kinds: Registry<DamageKind>,
        sides: Registry<FactionDef>,
        loot: Registry<Loot>,
    }

    impl Vocabulary {
        fn new() -> Self {
            Self {
                kinds: Registry::from_defs(vec![DamageKind::new("bite"), DamageKind::new("fire")]).unwrap(),
                sides: Registry::from_defs(vec![FactionDef { name: "beasts".into() }]).unwrap(),
                loot: Registry::from_ron_str(r#"[(name: "hide"), (name: "tooth")]"#).unwrap(),
            }
        }

        fn names(&self) -> Names<'_> {
            Names::new().damage_kinds(&self.kinds).with("faction", &self.sides).with("item", &self.loot)
        }
    }

    #[test]
    fn a_games_own_definitions_hold_ids_for_every_name_they_were_written_with() {
        let v = Vocabulary::new();
        let beasts: Registry<Beast> = v
            .names()
            .load(
                r#"#![enable(implicit_some)]
                [
                    (name: "wolf", bite: "bite", side: "beasts", drops: [("hide", 1), ("tooth", 2)]),
                    (name: "salamander", bite: "fire", side: "beasts", fears: "bite"),
                ]"#,
            )
            .expect("the file loads");
        let wolf = beasts.get(beasts.expect("wolf"));
        assert_eq!(wolf.bite.id(), v.kinds.expect("bite"));
        assert_eq!(wolf.side.id(), v.sides.expect("beasts"));
        assert_eq!(wolf.drops.iter().map(|(r, n)| (r.id(), *n)).collect::<Vec<_>>(), vec![(v.loot.expect("hide"), 1), (v.loot.expect("tooth"), 2)]);
        assert_eq!(beasts.get(beasts.expect("salamander")).fears.map(NameRef::id), Some(v.kinds.expect("bite")), "an optional name, written bare");
    }

    #[test]
    fn every_unknown_name_is_reported_at_once_under_the_definition_it_is_in() {
        let v = Vocabulary::new();
        let bad = r#"[
            (name: "wolf", bite: "claw", side: "beasts", drops: [("pelt", 1)]),
            (name: "crab", bite: "bite", side: "crabs"),
            (name: "fine", bite: "bite", side: "beasts"),
            (name: "broken", bite: 3, side: "beasts"),
        ]"#;
        let Err(ContentError::Invalid(errs)) = v.names().load::<Beast>(bad) else { panic!("a file of unknown names loaded") };
        assert_eq!(errs.len(), 4, "{errs:#?}");
        assert!(errs.contains(&"wolf: unknown damage kind \"claw\"".to_string()), "{errs:#?}");
        assert!(errs.contains(&"wolf: unknown item \"pelt\"".to_string()), "{errs:#?}");
        assert!(errs.contains(&"crab: unknown faction \"crabs\"".to_string()), "{errs:#?}");
        assert!(errs.iter().any(|e| e.starts_with("entry 4 (broken): ")), "an entry that does not parse is named by its position and its name: {errs:#?}");
    }

    #[test]
    fn an_entry_that_does_not_parse_is_named_by_whatever_name_it_writes_or_else_its_position() {
        let v = Vocabulary::new();
        let bad = r#"#![enable(implicit_some)]
        [
            (name: "toad", bite: "bite", side: "beasts", drops: [("hide", 1)], fears: Loud(2, 6)),
            (bite: "bite", side: "beasts", hops: true),
            (name: 7, bite: "bite"),
        ]"#;
        let Err(ContentError::Invalid(errs)) = v.names().load::<Beast>(bad) else { panic!("a file of entries that do not parse loaded") };
        assert_eq!(errs.len(), 3, "{errs:#?}");
        assert!(errs[0].starts_with("entry 1 (toad): "), "named by its name, past whatever it writes: {errs:#?}");
        assert!(errs[1].starts_with("entry 2: "), "with no name, by position: {errs:#?}");
        assert!(errs[2].starts_with("entry 3: "), "with a name that is not one, by position: {errs:#?}");
    }

    #[test]
    fn a_checked_load_reports_unparsed_entries_unknown_names_and_failed_checks_together() {
        let v = Vocabulary::new();
        let fiery =
            |b: &Beast| if b.bite.id() == v.kinds.expect("fire") && b.fears.is_some() { vec!["fears what it bites with".to_string()] } else { Vec::new() };
        let bad = r#"#![enable(implicit_some)]
        [
            (name: "toad", bite: 3, side: "beasts"),
            (name: "crab", bite: "bite", side: "crabs", fears: "fire"),
            (name: "salamander", bite: "fire", side: "beasts", fears: "fire"),
            (name: "wolf", bite: "bite", side: "beasts"),
        ]"#;
        let Err(ContentError::Invalid(errs)) = v.names().load_checked::<Beast>(bad, fiery) else { panic!("a file with three broken entries loaded") };
        assert_eq!(errs.len(), 3, "{errs:#?}");
        assert!(errs[0].starts_with("entry 1 (toad): "), "what does not parse, by position and name: {errs:#?}");
        assert_eq!(errs[1], "crab: unknown faction \"crabs\"", "what names nothing, by name: {errs:#?}");
        assert_eq!(errs[2], "salamander: fears what it bites with", "what fails the check, by name: {errs:#?}");
        let clean = r#"[(name: "wolf", bite: "bite", side: "beasts"), (name: "salamander", bite: "fire", side: "beasts")]"#;
        assert_eq!(v.names().load_checked::<Beast>(clean, fiery).map(|r| r.len()).ok(), Some(2), "a clean file loads");
    }

    /// A row of a table that names things, such as where one turns up.
    /// No name of its own, so two rows may name the same item.
    #[derive(Deserialize)]
    struct Found {
        item: NameRef<Loot>,
        depth: (i32, i32),
    }

    #[test]
    fn a_list_of_rows_may_name_the_same_thing_twice_and_every_bad_row_is_reported_by_position() {
        let v = Vocabulary::new();
        let rows: Vec<Found> =
            v.names().load_list(r#"[(item: "hide", depth: (1, 3)), (item: "hide", depth: (4, 9)), (item: "tooth", depth: (2, 2))]"#).expect("the file loads");
        assert_eq!(
            rows.iter().map(|r| (r.item.id(), r.depth)).collect::<Vec<_>>(),
            vec![(v.loot.expect("hide"), (1, 3)), (v.loot.expect("hide"), (4, 9)), (v.loot.expect("tooth"), (2, 2)),]
        );
        let Err(ContentError::Invalid(errs)) =
            v.names().load_list::<Found>(r#"[(item: "pelt", depth: (1, 1)), (item: "hide", depth: (1, 1)), (item: "hide")]"#)
        else {
            panic!("a file with an unknown name loaded")
        };
        assert_eq!(errs.len(), 2, "{errs:#?}");
        assert!(errs.contains(&"entry 1: unknown item \"pelt\"".to_string()), "{errs:#?}");
        assert!(errs.iter().any(|e| e.starts_with("entry 3: ")), "{errs:#?}");
    }

    /// A vocabulary a subsystem interns, rather than loads, is looked up
    /// the way a registry is, in a plain lookup and in a file alike, and a
    /// name it never interned is reported under what it is called.
    #[test]
    fn a_name_an_interner_issued_resolves_as_a_registrys_does() {
        struct Chime;
        let mut chimes: Interner<Chime> = Interner::new();
        chimes.intern("low");
        let high = chimes.intern("high");
        let names = Names::new().interned("chime", &chimes);
        assert_eq!(names.id::<Chime>("high"), Ok(high));
        assert_eq!(names.id::<Chime>("middle"), Err("unknown chime \"middle\"".to_string()));

        #[derive(Deserialize)]
        struct Ring {
            chime: NameRef<Chime>,
        }
        let rows: Vec<Ring> = names.load_list(r#"[(chime: "high")]"#).expect("the file loads");
        assert_eq!(rows[0].chime.id(), high);
        let Err(ContentError::Invalid(errs)) = names.load_list::<Ring>(r#"[(chime: "middle")]"#) else { panic!("an unknown chime loaded") };
        assert_eq!(errs, vec!["entry 1: unknown chime \"middle\"".to_string()]);
    }

    #[test]
    fn a_name_read_outside_a_load_is_refused_rather_than_trusted() {
        let read: Result<NameRef<DamageKind>, _> = ron::from_str("\"bite\"");
        assert!(read.is_err_and(|e| e.to_string().contains("Names::load")));
        let generic = Names::new().id::<Loot>("hide").expect_err("no loot registry");
        assert!(generic.contains("unknown Loot \"hide\""), "{generic}");
    }
}
