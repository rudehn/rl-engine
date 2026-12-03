//! What a tile is and how it looks, read from a file.
//!
//! A game keeps everything about a tile on one line of one file: whether
//! it can be walked and seen through, what it opens into and whether it
//! shuts by itself, how it burns,
//! what it becomes under a body or by chance,
//! the light it sheds, and its glyph, or the glyphs each cell picks among,
//! and colours, and how it looks while it warns. [`load`] reads the file
//! once into a [`TileRegistry`], with no renderer, so a game builds and
//! tests its map headless; the renderer builds its colour table from the
//! registry.
//!
//! ```
//! use atglyph_grid::{Glow, Rgb};
//!
//! let file = r#"[
//!     (tile: "rock", opaque: true, blocks_projectiles: true, glyph: '#', fg: (0.6, 0.6, 0.6)),
//!     (tile: "lava", walkable: true, light: (intensity: 200, radius: 3, color: (r: 255, g: 133, b: 38)), glyph: '~', fg: (1.0, 0.5, 0.1)),
//!     (tile: "grass", walkable: true, glyph: ['"', '"', ','], fg: (0.3, 0.6, 0.2)),
//! ]"#;
//! let tiles = atglyph_rules::tiles::load(file).unwrap();
//! assert!(tiles.get(tiles.expect("rock")).opaque);
//! assert!(tiles.get(tiles.expect("rock")).look.as_ref().is_some_and(|l| l.glyph == '#'));
//! let grass = tiles.get(tiles.expect("grass")).look.as_ref().unwrap();
//! assert_eq!(grass.glyph.as_slice(), ['"', '"', ',']);
//! assert_eq!(tiles.get(tiles.expect("lava")).light, Some(Glow::new(200, 3, Rgb::new(255, 133, 38))));
//! ```

use atglyph_grid::{TileProps, TileRegistry};

use crate::content::ContentError;

/// Reads a tiles file into a registry: one tile a line, in the file's
/// order, with every property and the look the line writes.
///
/// The full option space of a line: `tile`, its name, always; `walkable`,
/// `opaque`, `blocks_projectiles`, `cover`, `surface` and `douses`, false when left out;
/// `passable`, as `walkable` when left out; `footing`, one of `Ground`, `Deep`, `Drop` or
/// `Molten`, `Ground` when left out; `rank`, `0..=255`, lower holding the surface
/// against what is laid over it and, on a cell's own tile, showing through what lies on it, `100` when left out; `move_cost`, hundredths of a step, normal when
/// left out; `opens_to` and `closes_to`, a door's other self by name;
/// `shuts`, false when left out, an open door shutting by itself once the
/// last thing standing or lying in it has left, only beside `closes_to`;
/// `burn`, `(catch_pct:, turns:, leaves:)`, a tile with `surface: true`
/// leaving out `leaves` to burn away to the bare ground; `trample`, by name
/// the tile a body on it makes it, and `becomes`, `(chance:, to:)`, the tile
/// it becomes by `chance` in 10,000 each whole turn, both only on and into a
/// tile with `surface: true`; `light`, a
/// [`Glow`](atglyph_grid::Glow); and its look, `glyph` and `fg`, `(r, g,
/// b)` in `0..=1`, with `bg`, `vary: (brightness, hue)`, `shimmer`, a
/// brightness drifting over time in `0..=1`, and `dance`, `(fg: (r:, g:,
/// b:, all:), bg: (...))`, how far each channel of the glyph and of the
/// fill may drift over time and how far all three together, in colour
/// units in `0..=1` ([`TileDance`](atglyph_grid::TileDance)), a side or a
/// channel left out being nought, when wanted. `glyph` is one character, `'.'`, or a list of at least one,
/// `['"', '"', ',']`, each cell drawing the one its position picks and a
/// glyph listed twice picked twice as often
/// ([`TileGlyphs`](atglyph_grid::TileGlyphs)); and `warning`, a second
/// look written with the look's own fields, `(glyph: 'o', fg: (1.0, 1.0,
/// 1.0), bg: (0.3, 0.3, 0.3))`, drawn while a cycle the tile runs on warns.
/// Refuses the file when it does not parse, or when a line writes half a
/// look, a warning beside no look, or a shimmer or a dance range outside
/// `0..=1`, naming the first such tile, since these are found while the
/// file is read; and otherwise refuses it naming every problem at once when
/// it defines no tile, defines one twice, names
/// in `opens_to`, `closes_to`, `burn`, `trample` or `becomes` a tile it does not define, or breaks
/// a rule of the two layers or writes `shuts` with no `closes_to`
/// ([`layer_problems`](atglyph_grid::TileRegistry::layer_problems)).
pub fn load(text: &str) -> Result<TileRegistry, ContentError> {
    let options = ron::Options::default().with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME);
    let lines: Vec<TileProps> = options.from_str(text).map_err(|e| ContentError::Parse(e.to_string()))?;
    if lines.is_empty() {
        return Err(ContentError::Invalid(vec!["the file defines no tiles".into()]));
    }
    let mut tiles = TileRegistry::new();
    let mut errors = Vec::new();
    for line in lines {
        let name = line.name.clone();
        if tiles.register(line).is_err() {
            errors.push(format!("{name}: defined twice"));
        }
    }
    for (_, tile) in tiles.iter() {
        let named = [
            ("opens_to names", tile.opens_to.as_ref()),
            ("closes_to names", tile.closes_to.as_ref()),
            ("burn leaves", tile.burn.as_ref().and_then(|b| b.leaves.as_ref())),
            ("trample names", tile.trample.as_ref()),
            ("becomes names", tile.becomes.as_ref().map(|b| &b.to)),
        ];
        for (what, other) in named {
            if let Some(other) = other.filter(|o| tiles.id(o).is_none()) {
                errors.push(format!("{}: {what} {other:?}, which the file does not define", tile.name));
            }
        }
    }
    errors.extend(tiles.layer_problems());
    if errors.is_empty() { Ok(tiles) } else { Err(ContentError::Invalid(errors)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use atglyph_grid::{Glow, Rgb, TileLook, TileProps};

    /// A line says everything about its tile, its look included, in the
    /// order the file writes them.
    #[test]
    fn a_tiles_file_defines_every_tile_it_lists_with_its_look() {
        let text = r#"[
            (tile: "rock", opaque: true, blocks_projectiles: true, glyph: '#', fg: (0.6, 0.6, 0.6)),
            (tile: "moss", walkable: true, move_cost: 150, glyph: '.', fg: (0.4, 0.7, 0.3), vary: (0.3, 0.1)),
            (tile: "shut", passable: true, opaque: true, opens_to: "open", glyph: '+', fg: (0.5, 0.3, 0.1)),
            (tile: "open", walkable: true, closes_to: "shut", glyph: '/', fg: (0.5, 0.3, 0.1)),
            (tile: "brush", walkable: true, burn: (catch_pct: 30, turns: 3, leaves: "moss"), glyph: '"', fg: (0.3, 0.6, 0.2)),
            (tile: "lava", light: (intensity: 200, radius: 3, color: (r: 255, g: 133, b: 38)), glyph: '~', fg: (1.0, 0.5, 0.1)),
        ]"#;
        let tiles = load(text).unwrap();
        let names: Vec<&str> = tiles.iter().map(|(_, t)| t.name.as_str()).collect();
        assert_eq!(names, ["rock", "moss", "shut", "open", "brush", "lava"], "registered in the file's order");
        assert_eq!(tiles.get(tiles.expect("rock")), &TileProps::wall("rock").look(TileLook::new('#', (0.6, 0.6, 0.6))));
        assert_eq!(tiles.get(tiles.expect("moss")), &TileProps::floor("moss").move_cost(150).look(TileLook::new('.', (0.4, 0.7, 0.3)).vary(0.3, 0.1)));
        assert_eq!(tiles.get(tiles.expect("shut")).opens_to.as_deref(), Some("open"));
        assert!(tiles.get(tiles.expect("shut")).opaque && tiles.get(tiles.expect("shut")).passable == Some(true));
        assert_eq!(tiles.get(tiles.expect("brush")).burn.as_ref().and_then(|b| b.leaves.as_deref()), Some("moss"));
        assert_eq!(tiles.get(tiles.expect("lava")).light, Some(Glow::new(200, 3, Rgb::new(255, 133, 38))));
    }

    /// A tile written twice, and a door or a fire naming a tile the file
    /// does not have, are refused by name, every one at once.
    #[test]
    fn a_tiles_file_with_a_doubled_tile_or_a_missing_name_is_refused_whole() {
        let text = r#"[
            (tile: "rock", opaque: true, glyph: '#', fg: (0.6, 0.6, 0.6)),
            (tile: "rock", glyph: '#', fg: (0.6, 0.6, 0.6)),
            (tile: "shut", opens_to: "ajar", glyph: '+', fg: (0.5, 0.3, 0.1)),
            (tile: "open", walkable: true, closes_to: "closed", glyph: '/', fg: (0.5, 0.3, 0.1)),
            (tile: "brush", burn: (catch_pct: 30, turns: 3, leaves: "ash"), glyph: '"', fg: (0.3, 0.6, 0.2)),
        ]"#;
        let Err(ContentError::Invalid(errors)) = load(text) else { panic!("a broken file was taken") };
        assert_eq!(
            errors,
            vec![
                "rock: defined twice",
                "shut: opens_to names \"ajar\", which the file does not define",
                "open: closes_to names \"closed\", which the file does not define",
                "brush: burn leaves \"ash\", which the file does not define",
            ]
        );
        assert!(matches!(load("[]"), Err(ContentError::Invalid(_))), "a file of no tiles is refused");
        let half = load(r#"[(tile: "rock", glyph: '#')]"#);
        assert!(matches!(&half, Err(ContentError::Parse(e)) if e.contains("rock: a look needs a glyph and an fg")), "half a look: {half:?}");
        assert!(matches!(load("not ron"), Err(ContentError::Parse(_))));
    }

    /// A change by trampling or by chance names its tile like a door or a
    /// fire does, and one naming a tile the file lacks is refused by name.
    #[test]
    fn a_tiles_file_naming_a_change_into_a_tile_it_does_not_define_is_refused_by_name() {
        let text = r#"[
            (tile: "tall", surface: true, opaque: true, trample: "flat", glyph: '"', fg: (0.3, 0.6, 0.2)),
            (tile: "flat", surface: true, walkable: true, becomes: (chance: 100, to: "tall"), glyph: ',', fg: (0.3, 0.6, 0.2)),
            (tile: "reed", surface: true, trample: "bent", glyph: '|', fg: (0.3, 0.6, 0.2)),
            (tile: "sprig", surface: true, walkable: true, becomes: (chance: 100, to: "bush"), glyph: '.', fg: (0.3, 0.6, 0.2)),
        ]"#;
        let Err(ContentError::Invalid(errors)) = load(text) else { panic!("a broken file was taken") };
        assert_eq!(
            errors,
            vec!["reed: trample names \"bent\", which the file does not define", "sprig: becomes names \"bush\", which the file does not define"]
        );
        let tiles = load(&text.replace("\"bent\"", "\"flat\"").replace("\"bush\"", "\"tall\"")).unwrap();
        assert_eq!(tiles.get(tiles.expect("reed")).trample.as_deref(), Some("flat"));
        assert_eq!(tiles.get(tiles.expect("flat")).becomes, Some(atglyph_grid::Becomes { chance: 100, to: "tall".into() }));
    }

    /// `glyph` is one field of two forms: one character as ever, or a list
    /// a cell picks among, and a list of none is refused.
    #[test]
    fn a_glyph_is_written_as_one_character_or_as_a_list_of_them() {
        let tiles = load(
            r#"[
            (tile: "dirt", walkable: true, glyph: '.', fg: (0.6, 0.5, 0.4)),
            (tile: "grass", walkable: true, glyph: ['"', '"', ','], fg: (0.3, 0.6, 0.2)),
            (tile: "forest", opaque: true, glyph: ['♠', '♣'], fg: (0.1, 0.4, 0.1)),
        ]"#,
        )
        .unwrap();
        let glyphs = |name: &str| tiles.get(tiles.expect(name)).look.as_ref().expect("a look").glyph.as_slice().to_vec();
        assert_eq!(tiles.get(tiles.expect("dirt")), &TileProps::floor("dirt").look(TileLook::new('.', (0.6, 0.5, 0.4))));
        assert_eq!(glyphs("grass"), ['"', '"', ',']);
        assert_eq!(tiles.get(tiles.expect("forest")), &TileProps::named("forest").opaque(true).look(TileLook::new(['♠', '♣'], (0.1, 0.4, 0.1))));
        let none = load(r#"[(tile: "bare", glyph: [], fg: (1.0, 1.0, 1.0))]"#);
        assert!(matches!(&none, Err(ContentError::Parse(e)) if e.contains("at least one")), "no glyph at all: {none:?}");
    }

    #[test]
    fn a_tiles_file_can_lay_a_tile_on_the_surface_that_burns_away() {
        let tiles = load(
            r#"[
                (tile: "rock", walkable: true, glyph: '.', fg: (0.6, 0.6, 0.6)),
                (tile: "fern", surface: true, walkable: true, cover: true, opaque: true, burn: (catch_pct: 40, turns: 2), glyph: '"', fg: (0.3, 0.6, 0.2)),
            ]"#,
        )
        .unwrap();
        let fern = tiles.get(tiles.expect("fern"));
        assert!(fern.surface && fern.cover && fern.opaque);
        assert_eq!(fern.burn.as_ref().map(|b| (b.catch_pct, b.leaves.clone())), Some((40, None)));
    }

    #[test]
    fn a_tiles_file_that_breaks_a_rule_of_the_layers_is_refused_with_every_problem() {
        let text = r#"[
            (tile: "ash", walkable: true, glyph: '.', fg: (0.3, 0.3, 0.3)),
            (tile: "turf", walkable: true, burn: (catch_pct: 40, turns: 2), glyph: ',', fg: (0.3, 0.6, 0.2)),
            (tile: "fern", surface: true, walkable: true, burn: (catch_pct: 40, turns: 2, leaves: "ash"), glyph: '"', fg: (0.3, 0.6, 0.2)),
            (tile: "flap", surface: true, opens_to: "ash", glyph: '+', fg: (0.5, 0.3, 0.1)),
        ]"#;
        let Err(ContentError::Invalid(errors)) = load(text) else { panic!("a broken file was taken") };
        assert_eq!(
            errors,
            vec![
                "turf: burns away to nothing, which only a tile on the surface can",
                "fern: burn leaves \"ash\", a tile of the other layer",
                "flap: lies on the surface, where nothing opens or closes",
            ]
        );
    }
}
