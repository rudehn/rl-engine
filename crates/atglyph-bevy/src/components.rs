//! The components engine systems read and write.

use atglyph_core::{GridRect, Point};
use atglyph_grid::BitGrid;
use bevy::prelude::*;

/// Where an entity stands, in world tile coordinates.
///
/// Authoritative. The render layer derives transforms from it; nothing
/// writes a transform for a grid entity directly.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Hash, Deref, DerefMut)]
pub struct Position(pub Point);

impl Position {
    /// A position at `(x, y)`.
    pub const fn new(x: i32, y: i32) -> Self {
        Self(Point::new(x, y))
    }
}

/// Takes turns.
///
/// Requires [`Speed`], at its normal hundred, so an actor spawned without
/// one moves at normal speed rather than leaving every reader to decide
/// what a missing speed means.
#[derive(Component, Debug, Clone, Copy, Default)]
#[require(Speed)]
pub struct Actor;

/// The one the game is shown to: the map being read follows it, the view
/// centres on it, and what it sees is what is drawn and told.
///
/// Almost always an [`Actor`] too, and then the one actor the game waits on
/// for input. One that is not an actor is an onlooker: it is never dealt a
/// turn, so the loop waits on nobody and runs at its
/// `WatchPace`, while everything that asks what the player
/// sees asks the onlooker. A run somebody watches and nobody plays is that.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct Player;

/// Occupies its cell: nothing else that blocks may enter it.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct Blocks;

/// Speed as a percentage of normal: 100 is normal, 200 twice as fast.
///
/// What the actor is, not what has happened to it: the turn loop reads it
/// through [`Speeds`](crate::turn::Speeds), with the stat
/// [`TurnRules`](crate::turn::TurnRules) names added as a percentage of
/// it and its multipliers scaling the sum, so haste and slowness are
/// statuses that come and go and this stays as the actor was spawned.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Speed(pub u32);

impl Default for Speed {
    fn default() -> Self {
        Self(100)
    }
}

/// How quickly the actor casts, in percent with a hundred ordinary: what
/// an ability's use is timed at, as [`Speed`] times a step, when the game
/// has called [`TurnRules::casting`](crate::turn::TurnRules::casting), so
/// a caster of 33 spends three times as long on a use of a hundred.
///
/// Read through [`Speeds`](crate::turn::Speeds) at
/// [`Pace::Cast`](crate::turn::Pace::Cast), with the haste stat
/// [`TurnRules`](crate::turn::TurnRules) names added on top and the total
/// held to the bounds `casting` was given. Without `casting` it changes
/// nothing: a use is timed at the common pace.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CastSpeed(pub u32);

impl Default for CastSpeed {
    fn default() -> Self {
        Self(100)
    }
}

/// How much the actor wants each kind of outcome of an ability it uses, as
/// [`CastWeights`](atglyph_rules::ai::CastWeights): what its mind scales the
/// worth of a foreseen damage, mend of itself, mend of an ally, boon or bane
/// by, a hundred each when it has none. Costs are never scaled.
///
/// Read into the mind's view of its own actor, as
/// [`ActorView::cast_weights`](atglyph_rules::ai::ActorView::cast_weights), and set from content through
/// [`ActorParts::cast_weights`](crate::parts::ActorParts::cast_weights).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Weighs(pub atglyph_rules::ai::CastWeights);

/// Worn by the actor whose turn it is. While an actor wears this it is out
/// of the queue; the scheduler puts it back when its action is done.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct MyTurn;

/// Marks the actor whose sight fills in the explored map.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct RevealsMap;

/// What an actor can see.
///
/// `line` is every tile the actor has an unobstructed line to; `visible`
/// is what it actually sees, which is the same set unless the game has
/// turned lighting on, and then only what is lit, within its dark sight
/// or adjacent. Both cover the window they were cast over, not the world,
/// and `origin` says which world tile their bit 0 is: a window that moves
/// while the actor's sight lies in what it holds both before and after
/// leaves them as they were cast, since they would be cast the same. Only
/// the FOV system clears `dirty`; anything that moves the actor or changes
/// what blocks sight or light sets it.
#[derive(Component, Debug, Clone)]
pub struct Viewshed {
    /// Sight radius in tiles.
    pub range: i32,
    /// Whether `visible` is stale.
    pub dirty: bool,
    /// The map's opacity epoch it was last cast under, so a viewshed cast
    /// before a door opened is stale whether or not its owner moved.
    pub epoch: u64,
    /// The world tile at the window's top-left.
    pub origin: Point,
    /// One bit per window tile: seen.
    pub visible: BitGrid,
    /// One bit per window tile: in line of sight, lit or not.
    pub line: BitGrid,
    /// Whether this sees the whole loaded window whatever stands in the
    /// way and however dark it is. Set by [`Viewshed::everywhere`].
    everywhere: bool,
    /// The window it was last cast over, in world tiles.
    over: GridRect,
}

impl Viewshed {
    /// A viewshed of `range` that has never been computed.
    pub fn new(range: i32) -> Self {
        Self {
            range,
            dirty: true,
            epoch: 0,
            origin: Point::ZERO,
            visible: BitGrid::new(0, 0),
            line: BitGrid::new(0, 0),
            everywhere: false,
            over: GridRect::new(0, 0, 0, 0),
        }
    }

    /// A viewshed that sees every tile of the loaded window: no wall stops
    /// it and no dark hides anything from it.
    ///
    /// What an onlooker carries, a [`Player`] that is no [`Actor`]: the
    /// map view, the lists of what is in sight and the narrator all read
    /// the player's viewshed, so one that sees everywhere shows and tells
    /// everything, with no second drawing path. Cast like any other, so it
    /// follows the window and the map as they change.
    pub fn everywhere() -> Self {
        Self { everywhere: true, ..Self::new(0) }
    }

    /// Whether this is one that [sees everywhere](Self::everywhere).
    pub(crate) fn sees_everywhere(&self) -> bool {
        self.everywhere
    }

    /// The window it was last cast over, in world tiles.
    pub(crate) fn cast_over(&self) -> GridRect {
        self.over
    }

    /// Notes the window it is being cast over.
    pub(crate) fn set_cast_over(&mut self, window: GridRect) {
        self.over = window;
    }

    /// Whether the world tile `p` is currently seen.
    pub fn can_see(&self, p: Point) -> bool {
        self.visible.contains(p - self.origin)
    }

    /// Whether there is an unobstructed line to the world tile `p`,
    /// whether or not it is lit.
    pub fn in_line(&self, p: Point) -> bool {
        self.line.contains(p - self.origin)
    }

    /// Every visible world tile, row-major.
    pub fn iter(&self) -> impl Iterator<Item = Point> + '_ {
        self.visible.iter().map(move |local| local + self.origin)
    }
}
