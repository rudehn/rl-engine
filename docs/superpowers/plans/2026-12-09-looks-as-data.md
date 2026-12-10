# Looks as data Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A game names looks built from engine parts in a content file, and abilities, item triggers and a game's own effects play them, in a flight phase and an impact phase.

**Architecture:** `LookDef` and its loader in `atglyph-rules` (`look.rs`), registered on `Registries::looks` and named through `LookRef`; `Cue::Look` with a `Phase` in `atglyph-bevy`, written where flights and bursts are written today; a `Beat::Look` in `atglyph-render` whose frame is a pure function of time, drawn with sight gating, a screen-only light overlay and a `Hiding` resource for actors.

**Tech Stack:** Rust workspace, Bevy (atglyph-bevy, atglyph-render), RON content, cargo test.

**Spec:** `docs/superpowers/specs/2026-12-09-looks-as-data-design.md`

## Global Constraints

- Work in a worktree made with `scripts/worktree.sh looks`; never switch the main checkout's branch.
- `scripts/gate.sh` passes before every commit; one subject line a commit; no co-author line.
- Tier 0 and 1 stay Bevy-free; `scripts/check-tiers.sh` passes: `LookDef` uses `Rgb`, never `bevy::Color`.
- Every number in a look is an integer: times in milliseconds, radii and speeds in tenths of a cell (or cells a second as tenths), chances in percent.
- No randomness but `position_hash` with salts built from the look's name hash, the part's index and a time quantum; no generator.
- Nothing a look does reaches `Lighting`, sight, stealth or a rule; a look draws only on cells the player sees now; a void never draws terrain.
- A game that names no look sees no change: today's beats and their tests are untouched.
- No theme words in engine types or docs; docs one sentence per line in Markdown; no em dash.
- `CHANGELOG.md` lines for every change a game sees, `**Breaking:**` leading where a game changes code (`Cue`, `LookOf`, `Spark` if public, an ability's or trigger's `look` type).

## Review Focus

1. **A look anchored on an actor that dies or despawns mid-look.** Expect the part to keep its last cell (`Anchor` fallback), never a panic or a jump. Test in Task 3.
2. **A look whose path is empty (a self-aimed use, or a use aimed at its own cell).** Expect parts on `Path` and `Reached` to play nothing and `Arrived` to be the start. Test in Task 3.
3. **A look cued on another map than the player's.** Expect it dropped as today's cues are. Test in Task 2.
4. **A key pressed during a look's flight phase.** Expect the flight skipped, the use landed, and the impact phase then held and skippable. Test in Task 2.
5. **A look whose cells are partly out of sight (lightning into the dark).** Expect the seen cells drawn and nothing on the unseen ones, and no light spilling onto them. Test in Task 3.

---

### Task 1: Looks as content

**Files:**
- Create: `crates/atglyph-rules/src/look.rs` (declared in `lib.rs`, re-exported as the crate does for `prop`), `crates/atglyph-rules/tests/looks/delve_five.ron` (test content)
- Modify: `crates/atglyph-rules/src/ability.rs` (`AbilityDef.look`, `Authored.look`, `TriggerSpec.look` take `LookRef`), `crates/atglyph-rules/src/names.rs` (`look` shelf), `crates/atglyph-bevy/src/registries.rs` (`Registries::looks`), every reader of `.look` the compiler names, `CHANGELOG.md`
- Test: `look.rs` tests

**Interfaces:**
- Produces: `pub struct LookDef { pub name: String, pub parts: Vec<Part> }` (`Named`); `pub enum Part { Path(PathPart), Spray(Spray), Converge(Converge), Ripple(Ripple), Sink(Sink), Flash(Flash), Void(Void), Steps(Steps), Tint(Tint), Actor(ActorPart) }`; `pub struct Start { pub at: Moment, pub after: u32 }`, `pub enum Moment { Begin, Reached, Arrived }`; `pub enum On { User, Origin, Stop, Struck, Cells, Path }`; `pub fn load(text: &str, names: &Names) -> Result<Registry<LookDef>, ContentError>`; `pub enum LookRef { Named(Id<LookDef>), Inline(ParticleLook) }` (`Copy`, deserialised from a string or from today's `(glyph:, color:)`); `LookDef::phase_of(part_index) -> Phase` and `pub enum Phase { Flight, Impact, Whole }` (here, so render and bevy agree): a part is Flight when it starts at `Begin` or `Reached` or plays on `Origin`, else Impact; `LookDef::duration_ms(&self, path_cells: u32, cells: u32) -> u32`.

Field names are the builder's within the spec's list for each part; every part has `start: Start` and `on: On`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn delves_five_looks_load()                                  // tests/looks/delve_five.ron: lightning D, blinking A, tunneling B, slowness A, teleport other D, as the spec's "Delve's five" lists
#[test] fn every_problem_in_a_look_file_is_refused_at_once_by_name() // empty ramp, cone over 360, Steps with no sub-parts, a Ripple to < from: one error each naming look and part
#[test] fn an_ability_names_a_look_or_writes_one_inline()           // look: "bolt" -> LookRef::Named; look: (glyph: '*', color: ..) -> LookRef::Inline
#[test] fn an_ability_naming_an_unknown_look_is_refused()
#[test] fn a_part_is_in_the_flight_phase_when_it_starts_with_the_path_or_plays_at_the_origin()
#[test] fn a_looks_duration_is_the_latest_end_of_its_parts()
```

- [ ] **Step 2: Run them to see them fail.**
- [ ] **Step 3: Implement.** `Registries::looks` is loaded first and `names()` gains `.with("look", &self.looks)`; `ability::load` resolves an `Authored` look string with `names.look(..)`; `TriggerSpec` (already inside a scope) reads a `LookRef` directly. The file's top comment lists every field, in `look.rs`'s module doc and the test asset.
- [ ] **Step 4: Run them, and the tutorial's knacks.ron load, to see them pass.**
- [ ] **Step 5: CHANGELOG lines, gate, commit.**

---

### Task 2: Cueing a look in two phases

**Files:**
- Modify: `crates/atglyph-bevy/src/cue.rs` (`Cue::Look`, `LookOf::Named`), `crates/atglyph-bevy/src/ability.rs` (`resolve_abilities` flight, `land` burst), `crates/atglyph-bevy/src/effects/mod.rs` (`Landing::flights`/`burst` siblings for a named look), `crates/atglyph-bevy/src/effects/triggers.rs` (aimed use and plain trigger), `CHANGELOG.md`
- Test: `ability.rs`, `triggers.rs` tests

**Interfaces:**
- Consumes: `LookRef`, `Phase`, `LookDef::phase_of` (Task 1).
- Produces: **Breaking:** `Cue::Look { look: Id<LookDef>, phase: Phase, user: Anchor, origin: Point, path: Vec<Point>, stop: Option<Point>, struck: Vec<Anchor>, cells: Vec<Point> }`; `LookOf::Named(Id<LookDef>)`; `Landing::look_cue(&self, world, look, phase) -> Cue`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn an_ability_with_a_named_look_cues_its_flight_phase_when_used_and_its_impact_phase_when_it_lands()
#[test] fn the_landing_of_a_named_look_waits_until_its_flight_phase_has_played()
#[test] fn an_inline_look_cues_the_flight_and_burst_it_always_did()      // today's Seen cues, byte for byte
#[test] fn an_aimed_use_with_a_named_look_cues_both_phases()
#[test] fn a_games_effect_cues_a_whole_look_with_cells_of_its_own()     // Cue::Look { phase: Whole, cells }
#[test] fn a_look_cued_on_another_map_is_dropped()                      // Review Focus 3 (with Task 3's player; here: the cue carries the map as cues do)
#[test] fn a_key_during_a_flight_phase_lands_the_use_and_holds_the_impact() // Review Focus 4, with ParticlesPlugin and a short look
```

- [ ] **Step 2: Run them to see them fail.**
- [ ] **Step 3: Implement.** A named look replaces today's flight and burst for that use; an inline one writes exactly what it writes today.
- [ ] **Step 4: Run them, and every existing cue test, to see them pass.**
- [ ] **Step 5: CHANGELOG lines, gate, commit.**

---

### Task 3: Playing a look: the path, sight and light

**Files:**
- Create: `crates/atglyph-render/src/looks/mod.rs`, `looks/path.rs` (or the crate's own layout), declared beside `particles.rs`
- Modify: `crates/atglyph-render/src/particles.rs` (`Beat::Look`, `Spark` keeps-glyph and set-background, `Cues::beat`, `draw_particles` sight gating for looks), a screen-only light overlay drawn after `draw_flares` and before `draw_particles`, `CHANGELOG.md`
- Test: render unit tests on `Beat::frame` with a fixed resolver, as today's beat tests are

**Interfaces:**
- Consumes: `LookDef`, `Part::Path`, `Phase` (Task 1); `Cue::Look` (Task 2).
- Produces: `pub(crate) struct LookBeat` with `frame(t: f32, at: &Resolve) -> Vec<Spark>` and `lights(t, at) -> Vec<(Point, Rgb, u32 radius, f32 strength)>`; `Spark { .., glyph: Option<char>, bg: Option<Color> }` (crate-private changes); `fn part_frame(part: &Part, ..)` dispatch that later tasks extend.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn a_path_grows_one_cell_each_pace_and_each_cell_lives_its_life_after_the_head()
#[test] fn a_paths_glyphs_reroll_every_reroll_ms_and_hold_between()
#[test] fn a_paths_forks_branch_only_off_cells_already_reached()
#[test] fn a_path_with_no_head_light_lights_only_every_nth_cell()
#[test] fn a_part_on_an_actor_that_despawns_keeps_its_last_cell()        // Review Focus 1
#[test] fn an_empty_path_plays_nothing_and_arrives_at_once()             // Review Focus 2
#[test] fn a_look_draws_nothing_and_lights_nothing_on_a_cell_out_of_sight() // Review Focus 5
#[test] fn a_looks_light_never_reaches_lighting()                        // Lighting unchanged across a look
#[test] fn the_lightning_look_frame_at_100ms_matches_its_mockup()        // head at cell 7 (100/14), zigzag glyphs, no head light
```

- [ ] **Step 2: Run them to see them fail.**
- [ ] **Step 3: Implement.** Re-rolls hash `(look name hash, part index, cell, floor(t_ms / reroll))`; colour ramps linear in sRGB; light falls off linearly to its radius, added to drawn colours like a flare's, only on seen cells.
- [ ] **Step 4: Run them, and every existing particles test, to see them pass.**
- [ ] **Step 5: CHANGELOG line, gate, commit.**

---

### Task 4: Emitters and cell effects

**Files:**
- Create: `crates/atglyph-render/src/looks/emit.rs`, `looks/cells.rs`
- Modify: the part dispatch from Task 3
- Test: render unit tests

**Interfaces:**
- Consumes: `LookBeat`, `part_frame`, extended `Spark` (Task 3).
- Produces: frames for `Spray`, `Converge`, `Ripple`, `Sink`, `Flash`, `Tint`, `Void`, `Steps` (with `before`).

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn a_spray_throws_its_count_out_and_each_particle_dies_at_its_life()
#[test] fn a_spray_in_a_cone_throws_only_within_its_spread_along_the_path()
#[test] fn a_spray_particle_that_would_enter_a_wall_dies_there()
#[test] fn a_converge_draws_its_ring_in_to_the_anchor_over_its_time()
#[test] fn a_ripple_grows_each_ring_from_its_from_to_its_to_and_tints_what_it_crosses()
#[test] fn a_sink_drops_a_particle_every_every_ms_for_its_time()
#[test] fn a_flash_holds_then_eases_back()
#[test] fn a_void_opens_and_closes_and_never_draws_terrain()
#[test] fn steps_play_each_cell_its_delay_after_the_one_before_and_draw_before_until_then()
```

- [ ] **Step 2: Run them to see them fail.**
- [ ] **Step 3: Implement,** every particle's direction, speed and life from `position_hash` with its index in the salt, as `Burst::thrown` does; positions closed-form in `t`.
- [ ] **Step 4: Run them to see them pass.**
- [ ] **Step 5: Gate, commit.**

---

### Task 5: Hiding and ghosting actors, and Delve's five end to end

**Files:**
- Create: `crates/atglyph-render/src/looks/actor.rs`
- Modify: `crates/atglyph-render/src/map_view.rs` (`draw_map` skips actors in `Hiding`), `particles.rs` (`place_hiding` beside `place_sliders` in `PresentSet::Narrate`), the part dispatch
- Test: render unit and plugin tests

**Interfaces:**
- Consumes: Tasks 1 to 4.
- Produces: `pub struct Hiding` resource (crate-public read like `Sliding`); `Actor` part frames (ghost sparks).

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn a_hidden_actor_is_not_drawn_at_its_cell_until_its_time_and_is_after()
#[test] fn a_ghost_is_drawn_at_its_cell_through_its_ramps_until_its_time()
#[test] fn a_void_hides_its_centres_actor_once_its_close_passes_hides_at()
#[test] fn each_of_delves_five_plays_to_its_duration_without_a_spark_off_the_seen_cells() // loads tests/looks/delve_five.ron, frames each at 10 ms steps
```

- [ ] **Step 2: Run them to see them fail.**
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run them to see them pass.**
- [ ] **Step 5: CHANGELOG line, gate, commit.**

---

### Task 6: The pages

**Files:**
- Create: `docs/design/looks.md` (the reasoning and the rejected approaches, from the spec)
- Modify: `docs/guide/src/systems/rendering.md` (a look, its parts, its phases; amend "the pace is the engine's and the look is the game's"), `docs/guide/src/systems/abilities.md` and `effects.md` (`look` names a look), `docs/OVERVIEW.md`, `docs/README.md` and the AGENTS.md layout list (the new design doc), the particles.rs and cue.rs module docs
- Test: `scripts/check-systems.py`, `scripts/check-overview.sh`

- [ ] **Step 1: Write the pages,** one sentence per line, no em dash, no theme words.
- [ ] **Step 2: Run the checks;** bless each system page after reading its diff.
- [ ] **Step 3: Gate, commit.**
