//! The map every reader reads: every built place, one of which is current.
//!
//! Everything that reads tiles reads through [`WorldMap`], in the current
//! place's own coordinates (see [`places`](crate::places)), and gets `None`
//! outside it or while no place is current.
//!
//! What readers can read of the current place is its window: the whole of
//! a place built whole, and the chunks loaded round the player of a
//! [`Streamed`] one, which [`stream`](WorldMap::stream) moves as the player
//! does. A tile outside the window is not there to read, as a tile off the
//! map is not.
//!
//! The current map is also ground a patch grows on in play
//! ([`PatchGround`]), as a floor's patches grow in generation.

use std::collections::{BTreeMap, BTreeSet};

use atglyph_core::{Grid2D, GridRect, Point};
use atglyph_grid::{BitGrid, CostSource, Footing, OpacitySource, SurfaceLayer, Terrain, TileId, TileStack, TileTables};
use atglyph_mapgen::PatchGround;
use bevy::prelude::*;

use crate::ground::{Chunked, Ground, Loaded};
use crate::places::{BuildError, ChunkLoaded, Lock, MapId, PlaceBuild, Spot, Streamed};
use crate::secrets::Secret;

/// A built place: its tiles, kept whole or streamed, and what its builder
/// said of it.
#[derive(Debug)]
pub struct PlaceMap {
    /// The tiles, edits included.
    ground: Ground,
    /// What lies on them. Kept beside the ground rather than in it, so a
    /// streamed place keeps it whichever chunks are loaded.
    surface: SurfaceLayer,
    /// The way in: where an arrival from above stands, or the stair it
    /// arrives by when [`landings`](Self::landings) names one.
    pub entry: Point,
    /// The way out, if it goes deeper, read as the entry is.
    pub exit: Option<Point>,
    /// Each stair set into a wall and the open cell in front of it, where
    /// an arrival by it stands, as its builder said.
    pub landings: Vec<(Point, Point)>,
    /// The builder's points of interest.
    pub spots: Vec<Spot>,
    /// Every lock and seal not yet opened or lifted.
    pub locks: Vec<Lock>,
    /// Every cell still hiding what it is, walled over in its tiles.
    pub secrets: Vec<Secret>,
    /// Every cell the light search has been made from, by its offset from
    /// the place's top-left; empty, and no grid at all, until the first.
    searched: BitGrid,
    /// The light everywhere in it before anything is lit, as its builder
    /// chose.
    pub ambient: atglyph_grid::Light,
    /// Whether nothing in it is harmed, as its builder chose.
    pub peaceful: bool,
    /// Whether the player has arrived here yet. A place is built for
    /// whoever gets there first, and a monster that ran down the stairs
    /// ahead of the player builds the floor it lands on; the game still
    /// fills that floor the first time the player sees it.
    pub visited: bool,
    /// Whether the light its tiles shed by themselves has been put up
    /// since it was built or restored. Never saved: that light is the
    /// tiles', so a restored place puts it up again from them, the way its
    /// building did.
    lit: bool,
}

impl PlaceMap {
    /// Where an arrival by the way in or out at `stair` stands: its
    /// landing, when its builder set it into a wall, and the stair itself
    /// otherwise.
    pub fn landing(&self, stair: Point) -> Point {
        self.landings.iter().find(|(s, _)| *s == stair).map_or(stair, |(_, at)| *at)
    }

    /// Whether `p` is one of its stairs: its entry, its exit, or a stair
    /// set into one of its walls. Nobody is put on one who did not ask for
    /// it: a stair in a wall is open floor in its niche, yet stepping into
    /// it takes it, so a body put there stands where nobody walks.
    pub fn is_stair(&self, p: Point) -> bool {
        p == self.entry || Some(p) == self.exit || self.landings.iter().any(|(stair, _)| *stair == p)
    }

    /// The whole place, in its own coordinates, loaded or not.
    pub fn bounds(&self) -> GridRect {
        self.ground.bounds()
    }

    /// Whether the light search has been made from `at`, which it is once
    /// a cell for good, as [`SearchPlugin::light`](crate::search::SearchPlugin::light)
    /// makes it.
    pub fn searched_from(&self, at: Point) -> bool {
        self.searched.contains(at - self.ground.bounds().origin())
    }

    /// The tile at `p`, or `None` off the place or, on a streamed place, on
    /// a chunk not loaded.
    pub fn tile(&self, p: Point) -> Option<TileId> {
        self.ground.get(p)
    }

    /// What lies on the ground at `p`, if anything.
    pub fn surface(&self, p: Point) -> Option<TileId> {
        self.surface.get(p)
    }

    /// Everything lying on the ground of the place, by cell in order.
    pub fn surface_tiles(&self) -> impl Iterator<Item = (Point, TileId)> + '_ {
        self.surface.iter()
    }

    /// Both tiles at `p`, or `None` where [`tile`](Self::tile) has none.
    pub fn stack(&self, p: Point) -> Option<TileStack> {
        Some(TileStack::new(self.ground.get(p)?, self.surface.get(p)))
    }

    /// Every tile of a place built whole; `None` for a streamed one, which
    /// is never all there at once.
    pub fn terrain(&self) -> Option<&Terrain> {
        match &self.ground {
            Ground::Whole(terrain) => Some(terrain),
            Ground::Streamed(_) => None,
        }
    }

    /// How the place is streamed, or `None` for a place built whole.
    pub fn streamed(&self) -> Option<&Streamed> {
        match &self.ground {
            Ground::Whole(_) => None,
            Ground::Streamed(chunked) => Some(&chunked.layout),
        }
    }
}

/// The map every reader reads: every built place, one of which may be the
/// current map.
#[derive(Resource, Debug)]
pub struct WorldMap {
    tables: TileTables,
    /// Bumped every time the current map changes or its window moves, so
    /// whatever is cast over the window knows to look again.
    generation: u64,
    /// Bumped every time the current map changes or a run is restored:
    /// an arrival, after which nothing cast over the window before is any
    /// guide, where a window that only moved left what it still holds as
    /// it was.
    arrival: u64,
    /// Bumped every time an edit changes what blocks sight, so viewsheds
    /// and light know to recompute without anyone moving.
    opacity_epoch: u64,
    /// Bumped every time an edit changes where an actor may walk or what a
    /// step costs, so flow fields know a door opened while nobody moved.
    cost_epoch: u64,
    current: MapId,
    places: BTreeMap<MapId, PlaceMap>,
    /// Cells of the current map that hide what is behind them for a
    /// reason other than their tile, such as thick smoke, and the world cell
    /// at its top-left.
    veil: (Point, BitGrid),
    /// Cells whose surface changed what light they shed, for the lighting
    /// to put right. A set, so a cell changed twice in a pass is lit once.
    surface_lights: BTreeSet<(MapId, Point)>,
    /// The cells of the current map's window holding each watched tile, in
    /// either layer, so a rule over every cell of a tile reads those and
    /// not the whole map: what changes by chance, a door that shuts, and
    /// whatever else asks with [`watch`](Self::watch). Never saved, since the tiles say it
    /// all: built again on every arrival, window move and load, and kept by
    /// every edit between. Ordered sets, so the cells come in one order
    /// every run.
    watched: BTreeMap<TileId, BTreeSet<Point>>,
}

impl WorldMap {
    /// An empty map: no place built, and none current.
    pub fn new(tables: TileTables) -> Self {
        let changing: Vec<TileId> = (0..tables.becomes.len()).filter(|&i| tables.becomes[i].is_some() || tables.shuts[i]).map(|i| TileId(i as u16)).collect();
        let mut map = Self {
            generation: 0,
            arrival: 0,
            opacity_epoch: 0,
            cost_epoch: 0,
            current: MapId::ZERO,
            places: BTreeMap::new(),
            veil: (Point::ZERO, BitGrid::new(0, 0)),
            surface_lights: BTreeSet::new(),
            watched: BTreeMap::new(),
            tables,
        };
        for tile in changing {
            map.watch(tile);
        }
        map
    }

    /// Indexes the current map's cells of `tile` from now on, as every
    /// tile that [`becomes`](atglyph_grid::TileProps::becomes) another or
    /// [`shuts`](atglyph_grid::TileProps::shuts) is from the start, for a
    /// rule that visits every cell of it each turn.
    pub(crate) fn watch(&mut self, tile: TileId) {
        if let std::collections::btree_map::Entry::Vacant(unwatched) = self.watched.entry(tile) {
            unwatched.insert(BTreeSet::new());
            self.reindex();
        }
    }

    /// The current map's cells holding `tile` in either layer, in order,
    /// where its window holds them; none for a tile nobody
    /// [`watch`](Self::watch)es.
    pub(crate) fn cells_of(&self, tile: TileId) -> impl Iterator<Item = Point> + '_ {
        self.watched.get(&tile).into_iter().flatten().copied()
    }

    /// How many tiles are watched and how many cells hold them.
    #[cfg(test)]
    pub(crate) fn index_size(&self) -> (usize, usize) {
        (self.watched.len(), self.watched.values().map(BTreeSet::len).sum())
    }

    /// Builds the index of watched tiles again over the current window:
    /// on arriving, on the window moving, on loading. Nothing to do, and
    /// nothing read, while nothing is watched.
    fn reindex(&mut self) {
        if self.watched.is_empty() {
            return;
        }
        for cells in self.watched.values_mut() {
            cells.clear();
        }
        let Some(place) = self.places.get(&self.current) else { return };
        for p in place.ground.window().cells() {
            for tile in [place.ground.get(p), place.surface.get(p)].into_iter().flatten() {
                if let Some(cells) = self.watched.get_mut(&tile) {
                    cells.insert(p);
                }
            }
        }
    }

    /// Keeps the index as a cell of the current map's layer changes from
    /// `was` to `now`.
    fn reindex_cell(&mut self, p: Point, was: Option<TileId>, now: Option<TileId>) {
        if was == now {
            return;
        }
        if let Some(cells) = was.and_then(|t| self.watched.get_mut(&t)) {
            cells.remove(&p);
        }
        if let Some(cells) = now.and_then(|t| self.watched.get_mut(&t)) {
            cells.insert(p);
        }
    }

    /// Hides what is behind every cell in `cells` on the current map, on top
    /// of what its tile hides, replacing the veil set before: thick smoke,
    /// rewritten every turn by what makes it.
    ///
    /// Field of view and light both read opacity through the map, so a veil
    /// stops sight and light alike, and changing it moves the opacity epoch
    /// so every viewshed and the light are recast without anyone moving. The
    /// veil is lifted whenever the current map changes, until
    /// whatever set it sets it again.
    pub(crate) fn set_veil(&mut self, cells: impl IntoIterator<Item = Point>) {
        let window = self.window_tiles();
        let mut veil = BitGrid::new(window.width, window.height);
        for p in cells {
            veil.insert(p - window.origin());
        }
        let (was_origin, was) = &self.veil;
        let moved = *was_origin != window.origin() && !(was.is_clear() && veil.is_clear());
        if moved || was.count() != veil.count() || was.iter().ne(veil.iter()) {
            self.opacity_epoch += 1;
        }
        self.veil = (window.origin(), veil);
    }

    /// Lifts the veil, when the map under it changes.
    fn lift_veil(&mut self) {
        if !self.veil.1.is_clear() {
            self.opacity_epoch += 1;
        }
        self.veil = (Point::ZERO, BitGrid::new(0, 0));
    }

    /// The map every reader reads right now.
    pub fn current(&self) -> MapId {
        self.current
    }

    /// The place being read, if the current map is one.
    fn active_place(&self) -> Option<&PlaceMap> {
        self.places.get(&self.current)
    }

    /// Whether nothing on `map` is harmed: a built place its builder made
    /// [`peaceful`](PlaceBuild::peaceful).
    pub fn is_peaceful(&self, map: MapId) -> bool {
        self.places.get(&map).is_some_and(|p| p.peaceful)
    }

    /// Whether `map` has been built.
    pub(crate) fn has_place(&self, map: MapId) -> bool {
        self.places.contains_key(&map)
    }

    /// A built place, current or not.
    pub fn place(&self, map: MapId) -> Option<&PlaceMap> {
        self.places.get(&map)
    }

    /// The lock on `at` in the map being read, if one is still shut there.
    pub fn lock(&self, at: Point) -> Option<Lock> {
        self.places.get(&self.current)?.locks.iter().find(|l| l.at == at).copied()
    }

    /// Takes the lock on `at` in `map` off, and hands it back: how a game
    /// lifts a seal, and how an opener carrying the key spends a lock.
    /// What the cell then is stays its tile's business, so a game lifting
    /// a seal that does not open sets the tile it becomes itself.
    ///
    /// The cost epoch moves when the current map's lock goes, since the
    /// opening view routed nothing through it until now.
    pub fn unlock(&mut self, map: MapId, at: Point) -> Option<Lock> {
        let locks = &mut self.places.get_mut(&map)?.locks;
        let i = locks.iter().position(|l| l.at == at)?;
        let lock = locks.remove(i);
        if map == self.current {
            self.cost_epoch += 1;
        }
        Some(lock)
    }

    /// Keeps a freshly built place. Does not switch to it.
    pub fn install_place(&mut self, map: MapId, build: PlaceBuild) {
        let secrets = build.secrets.into_iter().map(|s| Secret::hidden(s, build.terrain.get(s.at).unwrap_or(s.is))).collect();
        let place = PlaceMap {
            ground: Ground::Whole(build.terrain),
            surface: build.surface,
            entry: build.entry,
            exit: build.exit,
            landings: build.landings,
            spots: build.spots,
            locks: build.locks,
            secrets,
            searched: BitGrid::new(0, 0),
            ambient: build.ambient,
            peaceful: build.peaceful,
            visited: false,
            lit: false,
        };
        self.places.insert(map, place);
        if map == self.current {
            self.reindex();
        }
    }

    /// Every cell of `map` still hiding what it is, in the order its builder
    /// hid them. None once every one is found.
    pub fn secrets(&self, map: MapId) -> &[Secret] {
        self.places.get(&map).map_or(&[], |p| p.secrets.as_slice())
    }

    /// Finds the secret on `at` in `map` and every other cell of its
    /// group, lays each one's real tile, and hands them back; empty when
    /// nothing is hidden there. How the spotting roll finds one, and how a
    /// game finds one by any other means.
    ///
    /// The whole group, because a mouth wider than a cell is one opening:
    /// half of one found would show a wall with a hole in it. When `map`
    /// is the one being read the opacity epoch moves if what a cell hides
    /// lets sight through, and the cost epoch always, even where no tile
    /// changed how it is walked, since a found door is one a mind may
    /// now path through by opening it, which the opening view did not route
    /// through while it was wall.
    ///
    /// A cell no longer showing the tile it hid behind, because a game
    /// changed it since, keeps the change and is found all the same: the
    /// door a found mouth would have been is not laid over a cell dug
    /// out or built over.
    pub fn find_secret(&mut self, map: MapId, at: Point) -> Vec<Secret> {
        let Some(place) = self.places.get_mut(&map) else { return Vec::new() };
        let Some(group) = place.secrets.iter().find(|s| s.at == at).map(|s| s.group) else { return Vec::new() };
        let (found, kept): (Vec<Secret>, Vec<Secret>) = std::mem::take(&mut place.secrets).into_iter().partition(|s| s.group == group);
        place.secrets = kept;
        let mut sight_changed = false;
        let mut laid = Vec::new();
        for secret in &found {
            if place.ground.get(secret.at) != Some(secret.shows) {
                continue;
            }
            place.ground.set(secret.at, secret.is);
            laid.push(secret);
            sight_changed |= self.tables.opaque[secret.shows.index()] != self.tables.opaque[secret.is.index()];
        }
        if map == self.current {
            for secret in laid {
                self.reindex_cell(secret.at, Some(secret.shows), Some(secret.is));
            }
            self.opacity_epoch += u64::from(sight_changed);
            self.cost_epoch += 1;
        }
        found
    }

    /// Notes that the light search has been made from `at` on `map`, and
    /// answers whether it had not been before: a cell off the place, or on
    /// no place built, is never searched from.
    ///
    /// A grid the size of the place, made the first time one is noted, so
    /// a place nobody searched keeps none and saves none.
    pub(crate) fn note_searched_from(&mut self, map: MapId, at: Point) -> bool {
        let Some(place) = self.places.get_mut(&map) else { return false };
        let bounds = place.ground.bounds();
        if !bounds.contains(at) {
            return false;
        }
        if place.searched.width() != bounds.width || place.searched.height() != bounds.height {
            place.searched = BitGrid::new(bounds.width, bounds.height);
        }
        let local = at - bounds.origin();
        !place.searched.contains(local) && place.searched.insert(local)
    }

    /// Every built place whose tiles' own light is not up yet: each one
    /// built or restored since the lighting last looked.
    pub(crate) fn unlit_places(&self) -> impl Iterator<Item = MapId> + '_ {
        self.places.iter().filter(|(_, p)| !p.lit).map(|(id, _)| *id)
    }

    /// Notes that the light of `map`'s tiles is up.
    pub(crate) fn mark_lit(&mut self, map: MapId) {
        if let Some(place) = self.places.get_mut(&map) {
            place.lit = true;
        }
    }

    /// Marks `map` as somewhere the player has arrived, and answers
    /// whether this was the first time.
    pub(crate) fn visit(&mut self, map: MapId) -> bool {
        self.places.get_mut(&map).is_some_and(|place| !std::mem::replace(&mut place.visited, true))
    }

    /// Whether `p` on `map` can be walked on, whether or not `map` is the
    /// one being read: an arrival on a map nobody is looking at still has
    /// to land on floor. False where the tile is not known.
    pub fn is_walkable_on(&self, map: MapId, p: Point) -> bool {
        self.places.get(&map).and_then(|place| place.stack(p)).is_some_and(|s| s.walkable(&self.tables))
    }

    /// Makes the built place `map` the one readers read. Returns whether it
    /// existed.
    pub fn switch_to(&mut self, map: MapId) -> bool {
        if !self.places.contains_key(&map) {
            return false;
        }
        if self.current != map {
            self.current = map;
            self.generation += 1;
            self.arrival += 1;
            self.lift_veil();
            self.reindex();
        }
        true
    }

    /// What readers can read of the current place: the whole of a place
    /// built whole, the loaded chunks of a streamed one; empty while no
    /// place is current.
    pub fn window_tiles(&self) -> GridRect {
        self.active_place().map_or(GridRect::new(0, 0, 0, 0), |place| place.ground.window())
    }

    /// Keeps a streamed place, nothing of it loaded yet. Does not switch to
    /// it; [`stream`](Self::stream) loads what is round whoever arrives.
    pub fn install_streamed(&mut self, map: MapId, layout: Streamed) {
        let place = PlaceMap {
            ground: Ground::Streamed(Chunked::new(layout)),
            surface: SurfaceLayer::default(),
            entry: layout.entry,
            exit: None,
            landings: Vec::new(),
            spots: Vec::new(),
            locks: Vec::new(),
            secrets: Vec::new(),
            searched: BitGrid::new(0, 0),
            ambient: layout.ambient,
            peaceful: layout.peaceful,
            visited: false,
            lit: false,
        };
        self.places.insert(map, place);
        if map == self.current {
            self.reindex();
        }
    }

    /// Moves the window of the streamed place `map` to the chunks round
    /// `around`, building what comes into it with `build` and letting go
    /// of what leaves, and answers every chunk that came in. Nothing for a
    /// place built whole, or one already loaded round `around`, which a
    /// window is while `around` is within the place's
    /// [`slack`](Streamed::slack) of the chunk it was made round.
    ///
    /// When `map` is the one being read, the generation moves and the veil
    /// is lifted, but neither epoch: no tile changed, and what the window
    /// still holds is as it was, so a viewshed whose sight lies in it is
    /// kept, and whatever else was cast over the window is cast again by
    /// whoever cast it, as far as the move reaches it.
    pub fn stream(&mut self, map: MapId, around: Point, build: impl FnMut(Point) -> Result<Terrain, BuildError>) -> Result<Vec<ChunkLoaded>, BuildError> {
        let Some(Ground::Streamed(chunked)) = self.places.get_mut(&map).map(|p| &mut p.ground) else { return Ok(Vec::new()) };
        let Some((centre, wanted)) = chunked.following(around) else { return Ok(Vec::new()) };
        if chunked.holds(wanted) {
            return Ok(Vec::new());
        }
        let loaded = chunked.load_round(centre, build)?;
        let layout = chunked.layout;
        if map == self.current {
            self.generation += 1;
            self.lift_veil();
            self.reindex();
        }
        Ok(loaded.into_iter().map(|Loaded { chunk, first }| ChunkLoaded { map, chunk, bounds: layout.chunk_bounds(chunk), first }).collect())
    }

    /// Whether the streamed place `map` would move its window to stand
    /// round `around`: false for a place built whole, or one already
    /// loaded round it, slack and all.
    pub(crate) fn wants_streaming(&self, map: MapId, around: Point) -> bool {
        let Some(Ground::Streamed(chunked)) = self.places.get(&map).map(|p| &p.ground) else { return false };
        chunked.following(around).is_some_and(|(_, wanted)| !chunked.holds(wanted))
    }

    /// Whether `p` on `map` is there to read, whether or not `map` is the
    /// one being read.
    pub fn is_loaded_on(&self, map: MapId, p: Point) -> bool {
        self.places.get(&map).is_some_and(|place| place.ground.get(p).is_some())
    }

    /// Every loaded chunk of a streamed place whose glowing tiles have no
    /// light up yet, by place.
    pub(crate) fn unlit_chunks(&self) -> Vec<(MapId, Point)> {
        self.places
            .iter()
            .filter_map(|(id, p)| match &p.ground {
                Ground::Streamed(chunked) => Some(chunked.unlit().map(move |c| (*id, c))),
                Ground::Whole(_) => None,
            })
            .flatten()
            .collect()
    }

    /// The tiles of a loaded chunk of the streamed place `map`, by cell.
    pub(crate) fn chunk_tiles(&self, map: MapId, chunk: Point) -> Vec<(Point, TileId)> {
        match self.places.get(&map).map(|p| &p.ground) {
            Some(Ground::Streamed(chunked)) => chunked.chunk_tiles(chunk).collect(),
            _ => Vec::new(),
        }
    }

    /// Notes that `chunk` of `map` has its light up.
    pub(crate) fn mark_chunk_lit(&mut self, map: MapId, chunk: Point) {
        if let Some(Ground::Streamed(chunked)) = self.places.get_mut(&map).map(|p| &mut p.ground) {
            chunked.mark_lit(chunk);
        }
    }

    /// Changes whenever the current map changes or its window moves.
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// Changes whenever the current map changes or a run is restored, and
    /// not when the window only moves.
    pub(crate) fn arrival(&self) -> u64 {
        self.arrival
    }

    /// The whole of the current place, loaded or not; empty while no place
    /// is current.
    pub(crate) fn place_bounds(&self) -> GridRect {
        self.active_place().map_or(GridRect::new(0, 0, 0, 0), |place| place.ground.bounds())
    }

    /// Changes whenever an edit changes what blocks sight.
    pub(crate) fn opacity_epoch(&self) -> u64 {
        self.opacity_epoch
    }

    /// Changes whenever an edit changes where an actor may walk or what a
    /// step costs.
    pub(crate) fn cost_epoch(&self) -> u64 {
        self.cost_epoch
    }

    /// The flag tables tiles are read through.
    pub fn tables(&self) -> &TileTables {
        &self.tables
    }

    /// The tile at `p`, or `None` outside the current map. The cell's own
    /// tile, whatever lies on it: [`stack`](Self::stack) is both.
    pub fn tile(&self, p: Point) -> Option<TileId> {
        self.active_place()?.ground.get(p)
    }

    /// What lies on the ground at `p` of the current map, if anything.
    pub fn surface(&self, p: Point) -> Option<TileId> {
        self.active_place()?.surface.get(p)
    }

    /// Both tiles at `p`, read as the one thing every rule sees, or `None`
    /// outside the current map.
    pub fn stack(&self, p: Point) -> Option<TileStack> {
        self.active_place()?.stack(p)
    }

    /// Lays `tile` on the ground at `p` of the current map, or clears it
    /// with `None`. Returns whether `p` was there to write.
    ///
    /// Sight, paths and any light it sheds follow, as for
    /// [`set_tile`](Self::set_tile), and the ground under it is untouched.
    ///
    /// # Panics
    /// Panics naming the tile if it is not one that lies on the surface:
    /// what only a surface tile may do, burning away, would otherwise be
    /// found out in the middle of a fire.
    pub fn set_surface(&mut self, p: Point, tile: Option<TileId>) -> bool {
        if let Some(t) = tile {
            assert!(self.tables.surface[t.index()], "tile {:?} is a cell's own tile and cannot lie on the surface", self.tables.names[t.index()]);
        }
        let current = self.current;
        let Some(place) = self.places.get_mut(&current) else { return false };
        let Some(ground) = place.ground.get(p) else { return false };
        let was = place.surface.set(p, tile);
        self.note_change(TileStack::new(ground, was), TileStack::new(ground, tile));
        self.reindex_cell(p, was, tile);
        let glow = |t: Option<TileId>| t.and_then(|t| self.tables.lights[t.index()]);
        if glow(was) != glow(tile) {
            self.surface_lights.insert((current, p));
        }
        true
    }

    /// Lays `tile` on the ground at `p` of the current map only if nothing
    /// lies there or its rank is no weaker than what lies there, lower
    /// being stronger, and returns whether it did.
    ///
    /// Laid through [`set_surface`](Self::set_surface), so sight, paths and
    /// light follow. `false` when `p` is off the current map or the tile
    /// was refused.
    ///
    /// # Panics
    /// Panics as `set_surface` does for a tile that is not on the surface.
    pub fn lay_surface(&mut self, p: Point, tile: TileId) -> bool {
        if let Some(lying) = self.surface(p)
            && self.tables.rank[tile.index()] > self.tables.rank[lying.index()]
        {
            return false;
        }
        self.set_surface(p, Some(tile))
    }

    /// Moves the epochs a change of a cell from `was` to `now` calls for.
    fn note_change(&mut self, was: TileStack, now: TileStack) {
        if was.opaque(&self.tables) != now.opaque(&self.tables) {
            self.opacity_epoch += 1;
        }
        let footing = was.footing(&self.tables) != now.footing(&self.tables);
        if footing || was.walkable(&self.tables) != now.walkable(&self.tables) || was.move_cost(&self.tables) != now.move_cost(&self.tables) {
            self.cost_epoch += 1;
        }
    }

    /// Whether any surface change has left a light to put right.
    pub(crate) fn has_surface_lights(&self) -> bool {
        !self.surface_lights.is_empty()
    }

    /// The cells whose surface changed what light they shed since last
    /// asked.
    pub(crate) fn take_surface_lights(&mut self) -> BTreeSet<(MapId, Point)> {
        std::mem::take(&mut self.surface_lights)
    }

    /// Whether the glowing tiles round `p` on `map` have had their light put
    /// up. Until they have, whatever puts it up reads the surface as it then
    /// is, so a change before then needs no light of its own.
    pub(crate) fn has_light_up(&self, map: MapId, p: Point) -> bool {
        self.places.get(&map).is_some_and(|place| match &place.ground {
            Ground::Whole(_) => place.lit,
            Ground::Streamed(chunked) => chunked.is_lit_at(p),
        })
    }

    /// Sets the tile at `p` of the current map. Returns whether `p` was
    /// there to write.
    pub fn set_tile(&mut self, p: Point, id: TileId) -> bool {
        let Some(place) = self.places.get_mut(&self.current) else { return false };
        let Some(was) = place.ground.set(p, id) else { return false };
        let lying = place.surface.get(p);
        self.note_change(TileStack::new(was, lying), TileStack::new(id, lying));
        self.reindex_cell(p, Some(was), Some(id));
        true
    }

    /// Whether an actor can stand on `p` now.
    pub fn is_walkable(&self, p: Point) -> bool {
        self.stack(p).is_some_and(|s| s.walkable(&self.tables))
    }

    /// What a body finds underfoot at `p` of the current map: ground, off
    /// the map too, or one of the liquids.
    pub fn footing(&self, p: Point) -> Footing {
        self.stack(p).map_or(Footing::Ground, |s| s.footing(&self.tables))
    }

    /// What a body finds underfoot at `p` of `map`, whether or not `map` is
    /// the one being read.
    pub fn footing_on(&self, map: MapId, p: Point) -> Footing {
        self.places.get(&map).and_then(|place| place.stack(p)).map_or(Footing::Ground, |s| s.footing(&self.tables))
    }

    /// Whether `p` of the current map puts out whoever burns on it.
    pub fn douses(&self, p: Point) -> bool {
        self.stack(p).is_some_and(|s| s.douses(&self.tables))
    }

    /// Whether a diagonal step may pass beside `p`: only beside something
    /// an actor could stand on now or a liquid, which has no corner to
    /// catch on, so never past a wall's corner nor a closed door's.
    ///
    /// The one corner rule, read by the move resolver and by every view a
    /// flood or a search runs over, [`Self::opening_view`] included. That
    /// view prices a closed door at its opening, so a door can be entered
    /// on it; asked whether a diagonal slips past the door's corner, it
    /// answers as the move resolver will, or a mind plans a step it is
    /// refused every turn and never moves.
    pub(crate) fn lets_diagonal_past(&self, p: Point) -> bool {
        self.stack(p).is_some_and(|s| s.walkable(&self.tables) || s.footing(&self.tables).is_liquid())
    }

    /// What `p` becomes when opened, if it is something that opens.
    pub fn opens(&self, p: Point) -> Option<TileId> {
        self.tile(p).and_then(|t| self.tables.opens[t.index()])
    }

    /// What `p` becomes when closed, if it is something that closes.
    pub fn closes(&self, p: Point) -> Option<TileId> {
        self.tile(p).and_then(|t| self.tables.closes[t.index()])
    }

    /// Whether `p` stops a projectile, a thrown thing or a spark: a wall or
    /// a shut door, but not deep water or a drop. Unloaded tiles do.
    pub fn blocks_projectiles(&self, p: Point) -> bool {
        self.stack(p).is_none_or(|s| s.blocks_projectiles(&self.tables))
    }

    /// Entry cost of `p`, or `None` if not walkable or not loaded.
    pub(crate) fn cost(&self, p: Point) -> Option<u32> {
        let stack = self.stack(p)?;
        stack.walkable(&self.tables).then(|| stack.move_cost(&self.tables))
    }

    /// Whether `p` is inside the current map's window: anywhere on a place
    /// built whole, on a loaded chunk of a streamed one.
    pub fn is_loaded(&self, p: Point) -> bool {
        self.tile(p).is_some()
    }

    /// World coordinates of window-local `local`.
    pub fn to_world(&self, local: Point) -> Point {
        local + self.window_tiles().origin()
    }

    /// Window-local coordinates of world `p`, or `None` outside the window.
    pub fn to_local(&self, p: Point) -> Option<Point> {
        let w = self.window_tiles();
        w.contains(p).then(|| p - w.origin())
    }

    /// A view of the window that grid algorithms can run over, in
    /// window-local coordinates.
    pub fn view(&self) -> WindowView<'_> {
        WindowView::of(self, false)
    }

    /// The same view for a mover that opens what it walks into: a closed
    /// door costs the turn spent opening it and then the step onto what it
    /// opens into, so a flood routes through it when that is shorter. A
    /// door under a [`Lock`] is wall here, key or no key, so no mind is
    /// led to one.
    pub fn opening_view(&self) -> WindowView<'_> {
        WindowView::of(self, true)
    }

    /// Every built place, for saving: a place built whole with every
    /// tile, a streamed one with only what was changed on it and which of
    /// its chunks were ever built.
    pub fn export(&self) -> WorldMapSave {
        let places = self
            .places
            .iter()
            .map(|(id, p)| {
                let (terrain, streamed) = match &p.ground {
                    Ground::Whole(terrain) => (terrain.clone(), None),
                    Ground::Streamed(chunked) => {
                        (Terrain::filled(0, 0, TileId(0)), Some(StreamedSave { layout: chunked.layout, edits: chunked.edits(), made: chunked.made() }))
                    }
                };
                (
                    *id,
                    PlaceSave {
                        terrain,
                        surface: p.surface.clone(),
                        streamed,
                        entry: p.entry,
                        exit: p.exit,
                        landings: p.landings.clone(),
                        spots: p.spots.clone(),
                        locks: p.locks.clone(),
                        secrets: p.secrets.clone(),
                        searched: p.searched.clone(),
                        ambient: p.ambient,
                        peaceful: p.peaceful,
                        visited: p.visited,
                    },
                )
            })
            .collect();
        WorldMapSave { current: self.current, places }
    }

    /// Restores places from a save and switches to its current map. A
    /// streamed place comes back with nothing loaded, and is streamed in
    /// again round the player before anyone is dealt a turn on it.
    pub fn import(&mut self, save: WorldMapSave) {
        self.places = save
            .places
            .into_iter()
            .map(|(id, p)| {
                let ground = match p.streamed {
                    Some(StreamedSave { layout, edits, made }) => Ground::Streamed(Chunked::restored(layout, edits, made)),
                    None => Ground::Whole(p.terrain),
                };
                let mut secrets = p.secrets;
                for s in secrets.iter_mut().filter(|s| s.shows == Secret::unread()) {
                    s.shows = ground.get(s.at).unwrap_or(s.is);
                }
                let place = PlaceMap {
                    ground,
                    surface: p.surface,
                    entry: p.entry,
                    exit: p.exit,
                    landings: p.landings,
                    spots: p.spots,
                    locks: p.locks,
                    secrets,
                    searched: p.searched,
                    ambient: p.ambient,
                    peaceful: p.peaceful,
                    visited: p.visited,
                    lit: false,
                };
                (id, place)
            })
            .collect();
        self.surface_lights.clear();
        self.current = MapId::ZERO;
        self.switch_to(save.current);
        self.generation += 1;
        self.arrival += 1;
        self.reindex();
    }
}

/// The current map as ground a patch grows on in play, its window the
/// cells it may take, so [`Patches::grow`](atglyph_mapgen::Patches::grow)
/// lays in play what it lays in generation.
///
/// It lays through [`set_surface`](WorldMap::set_surface) and
/// [`set_tile`](WorldMap::set_tile), so sight, paths, light and the
/// watched cells follow as for any other edit; a surface tile is laid
/// whatever its rank, as generation lays it.
impl PatchGround for WorldMap {
    fn bounds(&self) -> GridRect {
        self.window_tiles()
    }

    fn ground(&self, p: Point) -> Option<TileId> {
        self.tile(p)
    }

    fn lying(&self, p: Point) -> Option<TileId> {
        self.surface(p)
    }

    fn lay(&mut self, p: Point, tile: TileId) {
        if self.tables.surface[tile.index()] {
            self.set_surface(p, Some(tile));
        } else {
            self.set_tile(p, tile);
        }
    }
}

/// A place as saved.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PlaceSave {
    /// The tiles of a place built whole; none for a streamed place, whose
    /// chunks are built again from its rules.
    pub terrain: atglyph_grid::Terrain,
    /// What lies on the ground; nothing in a save written before anything
    /// could, and left out of a save where nothing does.
    #[serde(default, skip_serializing_if = "SurfaceLayer::is_empty")]
    pub surface: SurfaceLayer,
    /// How a streamed place is laid out and what was changed on it; none
    /// for a place built whole, and in a save written before places could
    /// be streamed.
    #[serde(default)]
    pub streamed: Option<StreamedSave>,
    /// The entry.
    pub entry: Point,
    /// The exit.
    pub exit: Option<Point>,
    /// Each stair set into a wall and its landing; none in a save written
    /// before stairs had landings, and left out of a save where none does.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub landings: Vec<(Point, Point)>,
    /// The builder's spots.
    pub spots: Vec<Spot>,
    /// Every lock and seal still shut; none in a save written before
    /// places had locks.
    #[serde(default)]
    pub locks: Vec<Lock>,
    /// Every cell still hiding what it is; none in a save written before
    /// places had secrets, whose walls then stay walls.
    #[serde(default)]
    pub secrets: Vec<Secret>,
    /// Every cell the light search has been made from; none in a save
    /// written before there was one, and left out of a save where none
    /// has.
    #[serde(default = "unsearched", skip_serializing_if = "BitGrid::is_clear")]
    pub searched: BitGrid,
    /// The light everywhere in it before anything is lit; dark in a save
    /// written before places carried their own.
    #[serde(default)]
    pub ambient: atglyph_grid::Light,
    /// Whether nothing in it is harmed; not, in a save written before a
    /// place could be peaceful.
    #[serde(default)]
    pub peaceful: bool,
    /// Whether the player had arrived there. A save written before anyone
    /// but the player travelled holds only places the player built by
    /// arriving, so one with no word on it reads as visited.
    #[serde(default = "visited_by_default")]
    pub visited: bool,
}

fn visited_by_default() -> bool {
    true
}

/// No cell searched from, and no grid to hold one.
fn unsearched() -> BitGrid {
    BitGrid::new(0, 0)
}

/// A streamed place as saved: its layout, the edits of every chunk that
/// has any, each tile's last by its index in the chunk, and every chunk
/// ever built.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct StreamedSave {
    /// How the place is laid out.
    pub layout: Streamed,
    /// What was changed, chunk by chunk.
    pub edits: Vec<(Point, Vec<(u32, TileId)>)>,
    /// Every chunk built before the save, so none is populated twice.
    pub made: Vec<Point>,
}

/// What [`WorldMap::export`] produces.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct WorldMapSave {
    /// The map being read.
    pub current: MapId,
    /// Every built place.
    pub places: Vec<(MapId, PlaceSave)>,
}

/// The current place as a grid in its own coordinates.
///
/// The window and the place are found once, when the view is made, and
/// not again for every cell a scan or a flood reads: finding them was
/// most of what reading a cell cost, and a shadowcast or a flood reads
/// thousands.
#[derive(Debug, Clone, Copy)]
pub struct WindowView<'a> {
    map: &'a WorldMap,
    /// Whether a tile that opens costs its opening rather than blocking.
    opening: bool,
    /// The window, in world tiles.
    window: GridRect,
    /// The current place, if there is one.
    place: Option<&'a PlaceMap>,
}

impl<'a> WindowView<'a> {
    fn of(map: &'a WorldMap, opening: bool) -> Self {
        WindowView { map, opening, window: map.window_tiles(), place: map.active_place() }
    }

    /// The map this views.
    pub fn map(&self) -> &WorldMap {
        self.map
    }

    fn world(&self, idx: usize) -> Point {
        self.idx_point(idx) + self.window.origin()
    }

    /// Both tiles at world `p`, as [`WorldMap::stack`] reads them.
    fn stack(&self, p: Point) -> Option<TileStack> {
        self.place?.stack(p)
    }
}

impl Grid2D for WindowView<'_> {
    fn width(&self) -> i32 {
        self.window.width
    }

    fn height(&self) -> i32 {
        self.window.height
    }
}

/// Whether a cell blocks sight: its tile does, or the veil over it.
/// Unloaded tiles do.
impl OpacitySource for WindowView<'_> {
    fn is_opaque_idx(&self, idx: usize) -> bool {
        let p = self.world(idx);
        let (origin, veil) = &self.map.veil;
        self.stack(p).is_none_or(|s| s.opaque(&self.map.tables)) || veil.contains(p - *origin)
    }
}

impl CostSource for WindowView<'_> {
    fn cost_idx(&self, idx: usize) -> Option<u32> {
        let p = self.world(idx);
        // A locked door or a seal is a wall to every mind: none is asked
        // whether it carries the key, so none walks up to a door it would
        // then be refused at every turn.
        let opened = || {
            if self.map.lock(p).is_some() {
                return None;
            }
            let shut = self.stack(p)?;
            let open = TileStack::new(self.map.tables.opens[shut.ground.index()]?, shut.surface);
            open.walkable(&self.map.tables).then(|| atglyph_core::turn::BASE_ACTION_COST + open.move_cost(&self.map.tables))
        };
        let stack = self.stack(p)?;
        let walked = stack.walkable(&self.map.tables).then(|| stack.move_cost(&self.map.tables));
        walked.or_else(|| if self.opening { opened() } else { None })
    }

    /// The map's own corner rule, `WorldMap::lets_diagonal_past`, read
    /// through the view.
    fn lets_diagonal_past(&self, p: Point) -> bool {
        self.checked_idx(p).and_then(|idx| self.stack(self.world(idx))).is_some_and(|s| s.walkable(&self.map.tables) || s.footing(&self.map.tables).is_liquid())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use atglyph_grid::{Terrain, TileRegistry};

    /// A place holding a door locked to tag 5 and a seal, as built.
    fn locked_place() -> (WorldMap, MapId, [Lock; 2]) {
        let tiles = TileRegistry::standard();
        let locks = [Lock { at: Point::new(3, 1), key: Some(5) }, Lock { at: Point::new(6, 1), key: None }];
        let build = PlaceBuild {
            surface: Default::default(),
            terrain: Terrain::filled(9, 3, tiles.expect("floor")),
            entry: Point::new(1, 1),
            exit: None,
            landings: Vec::new(),
            spots: Vec::new(),
            locks: locks.to_vec(),
            secrets: Vec::new(),
            ambient: atglyph_grid::Light::DARK,
            peaceful: false,
        };
        let mut map = WorldMap::new(tiles.tables());
        map.install_place(MapId(1), build);
        map.switch_to(MapId(1));
        (map, MapId(1), locks)
    }

    #[test]
    fn a_place_s_locks_and_seals_come_back_from_a_save_and_a_save_without_them_loads_with_none() {
        let (map, place, [lock, seal]) = locked_place();
        let text = ron::to_string(&map.export()).unwrap();
        let mut back = WorldMap::new(TileRegistry::standard().tables());
        back.import(ron::from_str(&text).unwrap());
        assert_eq!((back.lock(lock.at), back.lock(seal.at)), (Some(lock), Some(seal)), "both come back where they were");
        assert_eq!(back.unlock(place, seal.at), Some(seal), "and a seal is still the game's to lift");

        // A save written before places had locks has no word on them.
        let start = text.find("locks:[").expect("the save names its locks");
        let end = start + text[start..].find(']').expect("the list ends") + 1;
        let old = format!("{}{}", &text[..start], text[end..].trim_start_matches(','));
        assert!(!old.contains("locks"), "{old}");
        let mut older = WorldMap::new(TileRegistry::standard().tables());
        older.import(ron::from_str(&old).unwrap());
        assert_eq!((older.lock(lock.at), older.lock(seal.at)), (None, None), "it loads, with nothing locked");
    }

    /// A peaceful place stays peaceful through a save, and one that is not
    /// stays at war; a save written before a place could be peaceful loads
    /// every place at war, as every place was.
    #[test]
    fn a_place_s_peace_comes_back_from_a_save_and_a_save_without_it_loads_none() {
        let tiles = TileRegistry::standard();
        let build = |peaceful| PlaceBuild {
            surface: Default::default(),
            terrain: Terrain::filled(4, 4, tiles.expect("floor")),
            entry: Point::new(1, 1),
            exit: None,
            landings: Vec::new(),
            spots: Vec::new(),
            locks: Vec::new(),
            secrets: Vec::new(),
            ambient: atglyph_grid::Light::DARK,
            peaceful,
        };
        let mut map = WorldMap::new(tiles.tables());
        map.install_place(MapId(1), build(true));
        map.install_place(MapId(2), build(false));
        let text = ron::to_string(&map.export()).unwrap();
        let mut back = WorldMap::new(tiles.tables());
        back.import(ron::from_str(&text).unwrap());
        assert_eq!((back.is_peaceful(MapId(1)), back.is_peaceful(MapId(2)), back.is_peaceful(MapId::ZERO)), (true, false, false));

        let old = text.replace(",peaceful:true", "").replace(",peaceful:false", "");
        assert!(!old.contains("peaceful"), "{old}");
        let mut older = WorldMap::new(tiles.tables());
        older.import(ron::from_str(&old).unwrap());
        assert!(!older.is_peaceful(MapId(1)), "it loads, with no place at peace");
    }

    /// A place of open floor with `lying` on it, and the map holding it.
    fn floor_with(tiles: &TileRegistry, lying: &[(Point, TileId)]) -> WorldMap {
        let mut surface = SurfaceLayer::default();
        for (p, tile) in lying {
            surface.set(*p, Some(*tile));
        }
        let build = PlaceBuild {
            surface,
            terrain: Terrain::filled(8, 4, tiles.expect("floor")),
            entry: Point::new(1, 1),
            exit: None,
            landings: Vec::new(),
            spots: Vec::new(),
            locks: Vec::new(),
            secrets: Vec::new(),
            ambient: atglyph_grid::Light::DARK,
            peaceful: false,
        };
        let mut map = WorldMap::new(tiles.tables());
        map.install_place(MapId(1), build);
        map.switch_to(MapId(1));
        map
    }

    #[test]
    fn every_reading_of_a_cell_counts_what_lies_on_it() {
        let mut tiles = TileRegistry::standard();
        let mire = tiles.register(atglyph_grid::TileProps::floor("mire").on_surface().move_cost(250)).unwrap();
        let block = tiles.register(atglyph_grid::TileProps::named("block").on_surface().opaque(true).blocks_projectiles(true)).unwrap();
        let (slow, solid, open) = (Point::new(2, 1), Point::new(4, 1), Point::new(6, 1));
        let map = floor_with(&tiles, &[(slow, mire), (solid, block)]);
        assert_eq!((map.cost(slow), map.cost(solid), map.cost(open)), (Some(250), None, Some(100)));
        assert!(map.is_walkable(slow) && !map.is_walkable(solid) && map.is_walkable(open));
        assert!(!map.is_walkable_on(MapId(1), solid), "on a map being read or not");
        assert!(map.blocks_projectiles(solid) && !map.blocks_projectiles(slow));
        let view = map.view();
        let idx = |p: Point| view.checked_idx(p).unwrap();
        assert_eq!((view.cost_idx(idx(slow)), view.cost_idx(idx(solid))), (Some(250), None), "a flood prices it the same");
        assert!(view.is_opaque_idx(idx(solid)) && !view.is_opaque_idx(idx(slow)), "and sight stops at it");
        assert_eq!(map.tile(solid), Some(tiles.expect("floor")), "the ground under it is still the ground");
    }

    #[test]
    fn what_is_laid_by_rank_lands_on_the_bare_the_weaker_and_the_equal_and_never_on_the_stronger() {
        let mut tiles = TileRegistry::standard();
        let stain = tiles.register(atglyph_grid::TileProps::floor("stain").on_surface().rank(80)).unwrap();
        let sprout = tiles.register(atglyph_grid::TileProps::floor("sprout").on_surface().rank(60)).unwrap();
        let cinders = tiles.register(atglyph_grid::TileProps::floor("cinders").on_surface().rank(80)).unwrap();
        let (bare, sprouting, on_cinders) = (Point::new(1, 1), Point::new(2, 1), Point::new(3, 1));
        let mut map = floor_with(&tiles, &[(sprouting, sprout), (on_cinders, cinders)]);
        assert!(map.lay_surface(bare, stain) && map.surface(bare) == Some(stain));
        assert!(!map.lay_surface(sprouting, stain) && map.surface(sprouting) == Some(sprout));
        assert!(map.lay_surface(on_cinders, stain), "an equal rank gives way");
        assert!(map.lay_surface(bare, stain), "and older of the same");
        assert!(!map.lay_surface(Point::new(400, 400), stain), "nothing off the map");
    }

    /// A patch grown in play is the one generation grows, draw for draw,
    /// and what it lays is laid as any edit is.
    #[test]
    fn a_patch_grown_on_a_live_map_lays_the_cells_it_lays_in_generation() {
        use atglyph_mapgen::BaseContext;
        use atglyph_mapgen::patches::{KeepOff, PatchOn, Patches};
        use rand::SeedableRng;
        use rand::rngs::StdRng;

        let mut tiles = TileRegistry::standard();
        let moss = tiles.register(atglyph_grid::TileProps::floor("moss")).unwrap();
        let ash = tiles.register(atglyph_grid::TileProps::floor("ash").on_surface()).unwrap();
        let (wall, floor) = (tiles.expect("wall"), tiles.expect("floor"));
        let bounds = GridRect::new(0, 0, 24, 16);
        let terrain = Terrain::from_fn(24, 16, |p| if bounds.is_border(p) || (p.x == 12 && p.y < 10) { wall } else { floor });
        let keep = KeepOff { ways: vec![Point::new(1, 1), Point::new(22, 14)], shores: Vec::new(), fixed: vec![Point::new(12, 12)] };
        let mut mask = BitGrid::new(24, 16);
        for p in GridRect::new(0, 0, 18, 16).cells() {
            mask.insert(p);
        }
        let growths = [
            Patches::new("moss", moss, 6, (5, 20)).clear(2),
            Patches::new("ash", ash, 6, (5, 20)).on(PatchOn::Corners).within(mask),
            Patches::new("more ash", ash, 3, (5, 20)).on(PatchOn::Beside(ash)),
        ];
        let tables = tiles.tables();
        let mut generating = BaseContext::new(terrain.clone(), tiles.clone());
        let mut map = WorldMap::new(tables.clone());
        let build = PlaceBuild {
            surface: SurfaceLayer::default(),
            terrain,
            entry: Point::new(1, 1),
            exit: None,
            landings: Vec::new(),
            spots: Vec::new(),
            locks: Vec::new(),
            secrets: Vec::new(),
            ambient: atglyph_grid::Light::DARK,
            peaceful: false,
        };
        map.install_place(MapId(1), build);
        map.switch_to(MapId(1));
        map.watch(ash);
        let (mut drawn, mut played) = (StdRng::seed_from_u64(9), StdRng::seed_from_u64(9));
        let mut ashen = BTreeSet::new();
        for growth in &growths {
            let patches = growth.grow(&mut generating, &tables, &keep, &mut drawn);
            assert!(!patches.is_empty(), "{} grew", growth.name);
            assert_eq!(growth.grow(&mut map, &tables, &keep, &mut played), patches, "{} grew the same in play", growth.name);
            ashen.extend(patches.iter().filter(|p| p.tile == ash).flat_map(|p| p.cells.iter().copied()));
        }
        assert_eq!(map.bounds(), bounds);
        for p in bounds.cells() {
            assert_eq!((map.tile(p), map.surface(p)), (generating.terrain().get(p), generating.surface().get(p)), "{p:?} is as generation left it");
        }
        assert_eq!(map.cells_of(ash).collect::<BTreeSet<_>>(), ashen, "and every cell laid is indexed as an edit's is");
    }

    /// Whatever would change a cached flood or sight moves its epoch, and
    /// laying what changes neither moves neither.
    #[test]
    fn laying_something_moves_the_epochs_only_for_what_it_changes() {
        let mut tiles = TileRegistry::standard();
        let stain = tiles.register(atglyph_grid::TileProps::floor("stain").on_surface()).unwrap();
        let screen = tiles.register(atglyph_grid::TileProps::floor("screen").on_surface().opaque(true)).unwrap();
        let mire = tiles.register(atglyph_grid::TileProps::floor("mire").on_surface().move_cost(250)).unwrap();
        let mut map = floor_with(&tiles, &[]);
        let at = Point::new(3, 2);
        let epochs = |map: &WorldMap| (map.opacity_epoch(), map.cost_epoch());
        let start = epochs(&map);
        map.set_surface(at, Some(stain));
        assert_eq!(epochs(&map), start, "a stain changes neither");
        map.set_surface(at, Some(screen));
        assert_eq!(epochs(&map), (start.0 + 1, start.1), "a screen changes sight");
        map.set_surface(at, Some(mire));
        assert_eq!(epochs(&map), (start.0 + 2, start.1 + 1), "and a mire in its place changes both back and over");
    }

    /// A change of the ground under something that hides the cell hides
    /// nothing new, so no sight is cast again for it.
    #[test]
    fn changing_the_ground_under_what_hides_it_moves_no_sight() {
        let mut tiles = TileRegistry::standard();
        let screen = tiles.register(atglyph_grid::TileProps::floor("screen").on_surface().opaque(true)).unwrap();
        let at = Point::new(3, 2);
        let mut map = floor_with(&tiles, &[(at, screen)]);
        let start = map.opacity_epoch();
        map.set_tile(at, tiles.expect("wall"));
        assert_eq!(map.opacity_epoch(), start);
    }

    /// The index of a watched tile follows every edit of either layer, is
    /// the current map's alone, and is found again on arriving back and on
    /// loading, never having been saved.
    #[test]
    fn the_cells_of_a_watched_tile_follow_every_edit_and_are_found_again_on_arrival_and_through_a_save() {
        let mut tiles = TileRegistry::standard();
        let sprig = tiles.register(atglyph_grid::TileProps::floor("sprig").on_surface().becomes(5, "stain")).unwrap();
        tiles.register(atglyph_grid::TileProps::floor("stain").on_surface()).unwrap();
        let (door, floor) = (tiles.expect("door_closed"), tiles.expect("floor"));
        let (a, b, c) = (Point::new(1, 1), Point::new(2, 1), Point::new(3, 2));
        let mut map = floor_with(&tiles, &[(a, sprig)]);
        let cells = |map: &WorldMap, tile| map.cells_of(tile).collect::<Vec<_>>();
        assert_eq!(cells(&map, sprig), [a], "a tile that changes is watched from the start");
        assert_eq!(cells(&map, door), [], "and one nobody watches is never indexed");
        map.watch(door);
        map.set_tile(c, door);
        map.set_surface(b, Some(sprig));
        map.set_surface(a, None);
        assert_eq!((cells(&map, sprig), cells(&map, door)), (vec![b], vec![c]), "in either layer, as it is laid and taken up");

        map.install_place(MapId(2), bare_place(floor));
        map.switch_to(MapId(2));
        assert_eq!(cells(&map, sprig), [], "another map's cells are not the current map's");
        map.switch_to(MapId(1));
        assert_eq!(cells(&map, sprig), [b], "and arriving back finds them again");

        let mut back = WorldMap::new(tiles.tables());
        back.import(ron::from_str(&ron::to_string(&map.export()).unwrap()).unwrap());
        assert_eq!(cells(&back, sprig), [b], "as loading does");
    }

    /// A small place of `floor` with nothing on it, for a test that wants
    /// a second one.
    fn bare_place(floor: TileId) -> PlaceBuild {
        PlaceBuild {
            surface: Default::default(),
            terrain: Terrain::filled(4, 4, floor),
            entry: Point::new(1, 1),
            exit: None,
            landings: Vec::new(),
            spots: Vec::new(),
            locks: Vec::new(),
            secrets: Vec::new(),
            ambient: atglyph_grid::Light::DARK,
            peaceful: false,
        }
    }

    #[test]
    #[should_panic(expected = "\"floor\" is a cell's own tile")]
    fn a_cell_s_own_tile_cannot_be_laid_on_the_surface() {
        let tiles = TileRegistry::standard();
        let mut map = floor_with(&tiles, &[]);
        map.set_surface(Point::new(1, 1), Some(tiles.expect("floor")));
    }

    #[test]
    fn nothing_can_be_laid_off_the_map() {
        let mut tiles = TileRegistry::standard();
        let stain = tiles.register(atglyph_grid::TileProps::floor("stain").on_surface()).unwrap();
        let mut map = floor_with(&tiles, &[]);
        assert!(!map.set_surface(Point::new(40, 40), Some(stain)));
        assert_eq!(map.surface(Point::new(40, 40)), None);
    }

    #[test]
    fn what_lies_on_a_place_comes_back_from_a_save_and_a_save_with_nothing_on_it_names_none() {
        let mut tiles = TileRegistry::standard();
        let stain = tiles.register(atglyph_grid::TileProps::floor("stain").on_surface()).unwrap();
        let at = Point::new(5, 2);
        let text = ron::to_string(&floor_with(&tiles, &[(at, stain)]).export()).unwrap();
        let mut back = WorldMap::new(tiles.tables());
        back.import(ron::from_str(&text).unwrap());
        assert_eq!((back.surface(at), back.tile(at)), (Some(stain), Some(tiles.expect("floor"))));

        let bare = ron::to_string(&floor_with(&tiles, &[]).export()).unwrap();
        assert!(!bare.contains("surface"), "{bare}");
        let mut older = WorldMap::new(tiles.tables());
        older.import(ron::from_str(&bare).unwrap());
        assert_eq!(older.surface(at), None, "and one written before there was a surface loads with nothing on it");
    }

    /// Kept beside the chunks, so it is there again when its chunk comes
    /// back into the window and when a save brings the place back.
    #[test]
    fn what_lies_on_a_streamed_chunk_comes_back_with_the_chunk_and_through_a_save() {
        use crate::testing::{STREAMED_CHUNK, StreamedGround};
        let mut tiles = TileRegistry::standard();
        let stain = tiles.register(atglyph_grid::TileProps::floor("stain").on_surface()).unwrap();
        let floor = tiles.expect("floor");
        let build = |_: Point| -> Result<Terrain, BuildError> { Ok(Terrain::filled(STREAMED_CHUNK, STREAMED_CHUNK, floor)) };
        let layout = StreamedGround::layout();
        let home = layout.entry;
        let away = home.offset(3 * STREAMED_CHUNK, 0);
        let mut map = WorldMap::new(tiles.tables());
        map.install_streamed(MapId(1), layout);
        map.switch_to(MapId(1));
        map.stream(MapId(1), home, build).unwrap();
        assert!(map.set_surface(home, Some(stain)));

        map.stream(MapId(1), away, build).unwrap();
        assert_eq!((map.tile(home), map.stack(home)), (None, None), "its chunk has left the window");
        assert!(!map.set_surface(home, None), "and what is not loaded cannot be written");
        map.stream(MapId(1), home, build).unwrap();
        assert_eq!(map.surface(home), Some(stain), "it came back with its chunk");

        let text = ron::to_string(&map.export()).unwrap();
        let mut back = WorldMap::new(tiles.tables());
        back.import(ron::from_str(&text).unwrap());
        back.stream(MapId(1), home, build).unwrap();
        assert_eq!(back.stack(home), Some(TileStack::new(floor, Some(stain))), "and through a save");
    }
}
