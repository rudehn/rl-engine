# Looks as data

A look is a named entry in a game's content file, built from a few engine parts (a travelling path, emitters, cell effects, actor effects, light), and named by an ability's or an item trigger's `look`.
Asked for by [Delve](https://github.com/rudehn/delve)'s staffs and wands (`docs/superpowers/specs/2026-12-03-staffs-and-wands-design.md`, change E6), whose five picked looks are the acceptance test: their mockups are in Delve's `docs/superpowers/specs/2026-12-03-staffs-and-wands-looks/`, and the timings are in that spec's "The five" section.

## Intent

Today a look is one glyph and one colour (`ParticleLook`), and every flight, beam and burst is paced by one `ParticleStyle` for the whole game.
A lightning bolt and a sling stone fly the same way.
A game should shape what plays from data, so a staff, a spell and a monster's breath each look like what they are, with no game code and no engine code per effect.

## Goals

- A look file (`looks.ron` in a game) holds named looks, each a list of parts, every number an integer.
- An ability's `look` and an item trigger's `look` name a look; the old inline `(glyph:, color:)` still reads and plays exactly as it does today.
- A game's own effect can cue a named look with cells of its own (a tunnel's dug cells).
- Delve's five looks can be written in it as data and play as their mockups do.
- A look holds the turns while it plays, as cues do, and a key skips it.

## Non-goals

- Changing how today's flights, beams, bursts and blasts look: a game that names no look sees no change. (The staffs spec said they would "become looks of the same parts"; rewriting them buys nothing a game sees and risks moving what every game draws, so they stay as they are and a look is new beside them. My call.)
- Looks on melee and ranged attacks (`parts::Melee`/`Ranged`); they keep their inline glyph and colour for now.
- Sound.

## Anti-goals

- A look that changes play: nothing a look does reaches `Lighting`, sight, stealth or a rule. Light on a part is a screen-only overlay, as `Flare` is.
- A look that tells the player what they could not see: no part draws on a cell the player does not see now, and a dark void never shows terrain.
- Randomness from entropy: every varied choice is a pure hash, as particles are today.
- Theme words in the engine: parts are mechanisms (a path, a spray, a void), never "fire" or "frost".

## Constraints

- Tier 0 and 1 stay Bevy-free: `LookDef` and its loader live in `atglyph-rules` with `Rgb`; turning a look into what is drawn lives in `atglyph-render`.
- The frame stays a pure function of the time since the look began and its anchors, so a late frame shows a later moment, a skip just drops it, and tests are exact.
- Variety by `position_hash(salt, x, y)` with the look's name hash, the part's index and a time quantum in the salt (for a glyph that re-rolls), never a generator.
- `looks.ron` carries a top-of-file comment listing every field.
- Every public item documented; `CHANGELOG.md` lines; `docs/design/looks.md` for the reasoning, listed where the design docs are listed.

## Approaches

- **Looks as named data, played beside today's beats (chosen).** One new cue and one new beat; today's beats untouched.
- **Rewrite today's beats as looks.** One model for everything, but every game's flights and bursts would move a little, for nothing a player asked for.
- **A trait a game implements per look.** Most freedom, but it breaks the rule that a game shapes what plays through the cues it writes and never plays an animation itself.

## The design

### Content: `LookDef` (atglyph-rules, `look.rs`)

A look is `{ name, parts: Vec<Part> }`.
Every time is integer milliseconds from the look's start or from a named moment; every colour `Rgb`; every chance a percent.

When a part starts, `start:`
- `Begin` (the look's start);
- `Reached` (the moment the path's head reaches the cell the part is anchored on, for a part on the path's cells or on a struck actor);
- `Arrived` (the moment the path's head reaches its last cell);
- each with an optional `after: ms`.

Where a part plays, `on:`
- `User` (where the user stands when the look starts), `Origin` (that cell, not following), `Stop` (where the path came to rest), `Struck` (each actor the use struck, at the cell it stood on when struck), `Cells` (each cell the cue lists, in order), `Path` (each cell of the path).

The parts:

1. **`Path`**, a head travelling from the user along the cue's path:
   - `pace` (ms a cell), `glyphs` (re-rolled every `reroll` ms; one glyph, never re-rolled), `head` (the head's glyph, or none to use `glyphs`), `colors` (a ramp from fresh to old over `life`), `flicker` (percent the brightness wavers, re-rolled with the glyphs), `life` (ms a cell lives after the head passes);
   - `forks: (count, length, life)`, short side branches off cells already reached, re-rolled with the glyphs;
   - `light: (every, radius, strength)`, light on every `every`th cell, and `head_light: (radius, strength)` or none.
2. **`Spray`**: `count` particles out of the anchor, each with a direction (all round, or a cone of `spread` degrees along the path), a speed (`speed: (min, max)` cells a second), a life (`life: (min, max)`), `gravity` (cells a second each second), and `glyphs` and `colors` ramps over its life, `light` optional.
3. **`Converge`**: `count` particles from a ring of `radius` cells drawn in to the anchor over `ms`, with glyph and colour ramps.
4. **`Ripple`**: `count` rings, `interval` ms apart, each growing from `from` to `to` cells over `ms`, tinting the cells it crosses by `tint` (fore and back colours, fading with the ring).
5. **`Sink`**: particles appearing above the anchor every `every` ms for `for` ms, falling at `speed` cells a second, with glyph and colour ramps.
6. **`Flash`**: the anchor cell shows `glyph` (or keeps its own), `fg`, `bg` for `ms`, then eases back over `fade`.
7. **`Void`**: a disc round the anchor opening to `radius` over `open` ms and closing over `close` ms, its cells blank on `bg` with a `rim` glyph and colour; it hides the actor at its centre once `hides_at` percent of the close has passed.
8. **`Steps`**: for `Cells`, each cell plays its own sub-parts `delay` ms after the cell before, so a tunnel's walls crack one after another (`Flash`, `Spray` with a cone along the path, `Tint` for a lingering haze). `before: (glyph, fg, bg)` or none draws each cell as that until its step comes (my call): a tunnel's cells are already rubble when its look plays, and this shows them as wall until each cracks; it is a look's own glyph, not the tile, and it draws only on cells the player sees, which the dug cells now are.
9. **`Tint`**: the anchor cell's colours mixed toward `fg`/`bg` by a percent, fading over `ms`.
10. **`Actor`**: `hide` (the user's or a struck actor's glyph is not drawn at its real cell until `ms`), `ghost: (at, until, glyphs, colors)` (its glyph is drawn at `at`, `Origin`, `Stop` or the cell it was struck on, until `until`, changing through the ramps as it dissolves or forms), so a blink can dissolve at `Origin` and form at `Stop`, and a sent-away creature can stay visible in the void until it closes.

A look's duration is the latest end of any of its parts.

### Naming a look

- `Registries::looks: Registry<LookDef>`, loaded from the game's `looks.ron` before abilities, items and props; `Names` gains a `look` shelf.
- An ability's `look` and a `TriggerSpec`'s `look` take either a look's name, a string, or today's inline `(glyph:, color:)`, which plays exactly as now. In code, `ParticleLook` stays, and `LookRef { Named(Id<LookDef>), Inline(ParticleLook) }` is what the field holds (both `Copy`).
- `LookOf` gains `Named(Id<LookDef>)`.

### Cueing a look

- **New:** `Cue::Look { look: Id<LookDef>, phase: Phase, user: Anchor, origin: Point, path: Vec<Point>, stop: Option<Point>, struck: Vec<Anchor>, cells: Vec<Point> }`, `enum Phase { Flight, Impact, Whole }`.
- **When a use lands (my call): the model of today, a flight then a landing then a burst.** A look is played in two phases:
  - the **flight phase**: every part that starts at `Begin` or at `Reached` (the `Path`, and anything anchored on the path or on a struck actor timed by `Reached`) and every part on `Origin`, cued where today's flight is cued; the use's landing waits in the air until this phase has played, exactly as a flight's does now;
  - the **impact phase**: every part that starts at `Arrived`, or is anchored on `Stop` or `Cells` without `Reached`, cued where today's burst is cued in `land`, before the effects run, so it plays after the effects have moved, struck or changed what they do.
  So blinking moves the delver when its motes arrive and the converge plays at the cell they are already at; a creature sent away is already gone when its void opens, its glyph kept by the `Actor` ghost; lightning's damage lands when its path arrives, its flashes and sparks on a struck creature playing with the path as the head reaches it. Nothing in the turn loop changes.
- A game's own effect may write `Cued { actor, cue: Cue::Look { phase: Whole, .. } }` with cells of its own, as a drain writes a beam today; it plays whole and holds the turns as any cue does. Delve's tunneling staff names no look on its trigger, and its `Tunnel` effect cues the whole look, `Path` and the dug cells, once it has dug (my call).

### Playing it (atglyph-render)

- A `Beat::Look` built from the `LookDef` and the cue's anchors, its frame a pure function of `t`: each part yields cells to draw.
- `Spark` gains what the new parts need: the glyph may be kept (`None` keeps the cell's own), the background may be set (a void) as well as glowed, and a part may add light.
- **Light:** each part's light is added to the colours of the cells round it, screen only, after the map is drawn and before the sparks, the way `Flare` adds, and never to `Lighting`.
- **Sight:** a cell the player does not see now is never drawn on, and no light is added to it.
- **Actors:** a `Hiding` resource, refilled each frame in `PresentSet::Narrate` beside `Sliding`, lists the actors a playing look hides; `draw_map` skips them. A ghost is drawn as a spark.
- The look's animation waits on the turns for its duration, and a key skips it, as every cue does. Under `ParticleStyle::instant()` a named look takes no time and plays nothing, as every cue does then (my call).
- A particle that would enter a wall stops, and dies there (my call). Light falls off linearly to nothing at its radius, as a flare's does (my call).

## Delve's five, as data

Written in the spec's "The five" section; each must be expressible:
- lightning D: one `Path` (`pace` 14, 8 glyphs re-rolled every 45, no head glyph or light, `life` 460, `flicker` 35, `forks: (4, 2, 368)`, `light` every 2nd cell radius 3), and on `Struck` at `Reached` a `Flash` (white on pale blue, 140) and a `Spray` of 12;
- blinking A: `Actor` (`hide` the user until the converge ends, `ghost` at `Origin` dissolving over 160), a `Spray` of 10 at `Origin`, a `Path` of motes (`pace` 7, `life` 420), a `Converge` of 12 at `Stop` over 230;
- tunneling B: a `Path` (`pace` 8, `life` 200), `Steps` over `Cells` 28 apart, each a `Flash`, a `Spray` of 5 in a cone along the path with gravity, a `Tint` haze over 1400;
- slowness A: a `Path` (`pace` 28, two glyphs re-rolled, a head glyph, `life` 300), and at `Struck` a `Ripple` (3 rings, 350 apart, 1 to 4.5 cells over 900) and a `Sink` (every 110 for 1500);
- teleport other D: a `Path` (`pace` 12, `life` 280), at `Struck` an `Actor` `ghost` at its old cell, a `Void` (open 160, close 300, radius 2.6 as tenths, `hides_at` 50), then a `Flash` and a `Spray` of 18 at `Arrived` plus 460.

Fractions such as a radius of 2.6 are written in tenths of a cell, to keep every number an integer.

## Testing

- Unit, rules: `looks.ron` loading refuses every problem at once, naming the look and part (a ramp with no colours, a cone wider than 360, a `Steps` with no sub-parts, an unknown look named by an ability).
- Unit, render: each part's frame at chosen `t` gives the exact cells, glyphs and colours (as today's beat tests do); a cell the player does not see gets nothing; a void never draws terrain; `Hiding` lists an actor while hidden and not after; a look's duration is the latest end of its parts.
- `App`: an ability with a named look cues `Cue::Look` and its landing waits until the look's path has arrived; a key skips it; an inline look plays as today, byte for byte (today's beat tests unchanged).
- Delve's five are written into a test `looks.ron` in the engine's tests and load, so the parts are proved sufficient.

## Left to the builder

- The exact field names and RON shapes, as long as Delve's five read as above.
- How ramps interpolate (linear in sRGB is enough).
- The hash salts, so long as two parts of one look never share one.
