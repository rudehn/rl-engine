# Looks: what a use is seen to do, as data

Written 2026-12-09, and built over the next day.
The spec it was built from is `docs/superpowers/specs/2026-12-09-looks-as-data-design.md`; this page is the reasoning as it stands now, including what review and the acceptance test changed.

## 1. What it is for

Before this, what a use showed was one glyph and one colour, `ParticleLook`, and every flight, beam and burst was paced by one `ParticleStyle` for the whole game.
A forked bolt and a thrown stone flew the same way.

A game should shape what plays from data, so each use looks like what it does, with no game code and no engine code per effect.
The acceptance test was [Delve](https://github.com/rudehn/delve)'s first five named looks, each first drawn as a playable mockup: a forked bolt, a jump from one cell to another, a dig through rock, a slowing ring, and a creature sent away through a void.
"Done" meant each plays as its mockup does, frame for frame where the mockup is exact, and the frames were checked against the mockups' own formulas in tests.

## 2. What was considered

- **Looks as named data, played beside today's beats (chosen).**
  One new cue, `Cue::Look`, and one new beat; the trail, beam, burst and slide are untouched.
- **Rewriting today's beats as looks.**
  One model for everything, but every game's flights and bursts would move a little, for nothing a player asked for, and every existing beat test would be re-baselined.
- **A trait a game implements per look.**
  The most freedom, but it breaks the rule that a game shapes what plays through the cues it writes and never plays an animation itself.
  A game's code would also have to keep the frame a function of the time, which data keeps for free.

So a game that names no look sees no change, byte for byte.

## 3. The design

### 3.1 A look is a list of parts

A `LookDef` is a name and a list of `Part`s, loaded from a game's `looks.ron` by `look::load` and kept in `Registries::looks`.
The parts are mechanisms, not effects: a `Path` a head travels, a `Spray` thrown out, a `Converge` drawn in, `Ripple` rings, a `Sink` of falling motes, a `Flash` on a cell, a `Tint` of its colours, a `Void` that opens and closes, `Steps` over listed cells one after another, and an `Actor` part that hides whoever used it or was struck and draws a ghost of them.
Every part says where it plays, `on`, the user, the cell it stood on, where the path stopped, whoever was struck, the cells the cue lists or the path, and when it starts, `start`, at the look's beginning, as the head reaches its cell or as the head arrives, with a wait after.

A part is not a closed taxonomy of content: there is no part named for an effect.
The parts are the engine's drawing vocabulary, and a new look is a new entry in a file.

Every number is an integer: times in milliseconds, radii, heights and speeds in tenths of a cell or of a cell a second, strengths and chances in percent.
A radius of 2.6 cells is written 26.
So a look plays the same everywhere and its frames are tested exactly.

A ramp runs from a thing's start to its end.
A glyph ramp steps, each of its glyphs holding an even share; a colour ramp glides between evenly spaced stops, mixed linearly in sRGB, which was enough to match every mockup.

### 3.2 Parts draw in the order written

A later part draws over an earlier one, and each part of a `Steps` draws over every step's cell before the next part draws.
The second half matters: a run of steps whose haze is written before its flash keeps the haze under the flash on a neighbouring cell too, which drawing step by step did not.

Declined: a layer number on each part.
The order of the list already is one, and a number is a second thing to keep consistent with it.

### 3.3 Two phases, as a use already has

A use was already seen in two halves: a flight the landing waits on, then a burst as it lands, before its effects.
A named look keeps that shape rather than adding a third.
`LookDef::phase_of` puts each part in the `Flight`, if it starts at `Begin` or as the head reaches its cell, or plays on the cell the user stood on, and in the `Impact` otherwise.
The flight phase is cued where a flight would be and the impact phase where a burst would be, so the impact plays after what the use did has moved or struck whoever it did it to.
A creature sent away is already gone when its void opens, and the look draws it there as a ghost.

A flight phase holds the turns only until its head arrives, `LookDef::hold_ms`, since that is when the use lands; what of it outlasts the arrival, a trail fading, draws on beside the impact with nothing waiting on it, for `LookDef::phase_ms`.
A look a game's own effect plays is cued `Whole`, with cells of its own, as a dig cues the cells it dug.
Neither phase nor the whole changes the turn loop: the look is a cue like any other, waited on and skipped by a key.

Declined: one cue for the whole look, played after the use lands.
The flight would then be seen after the damage it carries.

### 3.4 A frame is a function of the time

What a look shows is worked out from its definition, the cue's anchors and the time since it began, never from what the last frame showed.
A late frame shows a later moment, a skipped look is just dropped, and a test asks for the frame at 100 ms and gets it.

The few things read from the world are read once, when the cue becomes a beat: the cells near where the look plays that stop a projectile, `WorldMap::blocks_projectiles`, and each actor's own glyph and colour.
A particle dies at the first such cell on its way, or 8 cells out, `MAX_REACH`, so the cells read stay few.
A cell nothing can walk on but a thrown thing crosses, deep water or a drop, does not stop a spark.

Variety is a hash, `position_hash`, salted by the look's name, the part's index and a time quantum, so a glyph that rerolls changes every quantum and holds between, and two looks of different names do not flicker alike.
No generator is drawn from, so a look never moves a run's randomness.

### 3.5 What a look may not do

Nothing a look does reaches a rule.
Its light is added to the screen and never to `Lighting`, so nothing is seen, spotted or hidden by it.
It draws only on cells the player sees now, so a bolt into the dark does not show the shape of the dark, and a void blanks its disc rather than show the terrain under it.
Without a player `Viewshed` it draws nothing.

### 3.6 Hiding by who, not where

An `Actor` part hides an actor from the map by entity, wherever it stands, through `map_view::Hiding`, refilled each frame.
By where was the first idea and the wrong one: the impact plays after the use has moved its target, so a creature sent away would be drawn at its destination for the whole look while its ghost played at the cell it left.
`hide: For(ms)` hides from the part's start; `Throughout` hides until the phase is over, and a flight the turns still wait on counts as not over, so a jumping user is not drawn for the frame between its flight and its landing.
A `Void` on an actor takes whoever stands at its centre from `Void::hides_ms`, partway through its close.

A ghost is the actor's glyph drawn as a spark at the cell it left, where it stopped or where it was struck, through ramps whose `Own` is its own glyph or colour as the look was cued, since by the time a ghost plays its actor may have moved, died or been taken off the map.
A ghost `at: Itself` is drawn over the actor wherever the map draws it now instead, and not at all once it is gone, for an actor the use leaves where it is: a cell taken as cued would draw a creature that stepped away twice, and one killed as a ghost over its remains.
A path leaves a cell the look draws a ghost on where the user stood or the use stopped to the ghost, unlit, as the mockups leave the cell a jump lands on.
A ghost where someone was struck is on a struck cell, which a path leaves to what plays there and still lights, as the forked bolt's mockup lights the creature it strikes.

### 3.7 Bounds at load

The loader refuses every problem in a file at once, each line naming the look and the part, as every content loader does.
It also bounds what would cost the renderer without limit: at most `MAX_FORKS` branches off a path and each at most `MAX_FORK_LENGTH` long, no light of radius 0, no light, ring, converge or void past `MAX_REACH`, at most `MAX_PARTICLES` particles or rings a part, no time past `MAX_LOOK_MS`, and no flash's light past `MAX_GLARE`, 200 percent, which one mockup's flash needed.
Every time a frame works a particle's way out from its age, so a life of minutes would be minutes of samples every frame; bounding the inputs, and saturating the timing arithmetic, means no file can hang a frame or overflow the sum of a long path.
A part of a `Steps` starts and ends from its step, so a moment of the head there is refused.

## 4. What the acceptance test added

Matching the five mockups frame by frame turned up what the first schema could not say.
Each was added as an option a look may leave out, so the parts stayed few.

- `behind` on a `Path`: a cell is drawn only once the head has left it, so the trail has no head to see, and the cell the head stops on is never drawn.
  Two mockups draw their trails that way.
- `ends` on a `Path`, a `Flash` and a ghost: the moment it is gone whatever its own time says, in the same words as a start, so a trail and what plays where the user stood can end together a set time after the arrival, however long the path.
  Durations count it.
- `crosses` on a `Ripple`, which cells its rings tint: all, the open ones, or the walls, so a glow beside a dig lands on the rock either side and never on the cut.
- `fg_percent` on a `Ripple` and a `Tint`: the glyph's share apart from the background's.
- A flash's light is a ramp of strengths, `Glare`, since the mockups' flashes fall and hold rather than fade linearly.
- `centre_bg` on a `Void`: what its centre shows once it starts to close.
- `wave` on a `Path`: a glyph picked by a sine travelling along the trail, since one mockup's trail wobbles in short gliding runs where a pick per cell speckles.
- `flicker` as one pick for the whole trail each `every`, mixing toward the ramp's oldest colour, since the forked bolt's mockup wavers the bolt as one and never darker than its violet.
- `glyphs` and `shimmer` on `Forks`: a branch drawn `/` or `\` at random in a colour picked at random along its ramp, as the forked bolt's mockup draws them; left out, a branch leans the way it steps and its colour runs down its ramp by age.

### 4.1 Light as the mockups compose it

A look's light was first added as a `Flare`'s is, in linear light, to glyph and background alike, falling to nothing at its radius.
On the mockups' dark floor that lit every cell two or three times as bright as the approved looks, and a light one cell across lit only its own cell.
So a look's light has a compositor of its own, `particles::look::light`, written from the mockups' `addLight`: colour times `strength * (1 - d / (r + 1/2))` in sRGB, a row counting 1.1 of a column, summed on a cell and added to its glyph whole and to its background at 0.55, after the sparks.
A flare keeps its own model, since a game's flares were tuned by it and nothing about them was asked to change.

### 4.2 Timing from the anchors a cue has

A phase is timed by `LookDef::hold_ms` and `phase_ms` over `look::Anchors`, the counts of what the cue gave it, and a part on what the cue has none of plays not at all.
Counting by the look alone held the turns for seconds of nothing when a bolt struck nobody, its impact's parts all on whoever was struck.
A phase with nothing to play holds nothing, so the impact of a miss is not seen as a pause.

### 4.3 When a part with no path plays

A part that starts at `Begin` plays in the flight whatever it is on, so a game's look with no path, a `Flash` on `Stop` say, plays as the use is made rather than as it lands; one that waits for `Arrived` plays in the impact.

## 5. What a game decides

The engine decides what a part does and when a phase plays; the game decides what each use looks like, by naming a look on an ability, a trigger or its own cue.
The older inline `(glyph:, color:)` still reads and plays exactly as before, so moving one use to a named look is a change of one line in its file.
Looks on melee and ranged attacks, and sound, are left for later.
