# Pressed casters: casting while backing off, and escaping a corner

Engine work for [Dungeon Crawler](https://github.com/rudehn/dungeon-crawler)'s necromancer and lich, and the game changes that take it up.

## Intent

A caster that keeps its distance should be dangerous to chase and hard to corner.
Today it is neither: pressed, it steps back every turn and casts nothing, and cornered, it slides along the wall instead of using its escape.
Both monsters therefore play against their bestiary entries, and a game cannot fix it honestly from outside the engine.

What a player should meet:

- Chased at its own speed, a caster casts whenever a spell is ready and worth casting, and steps back otherwise.
  Each cast costs it the cell it did not step, or a blow when the player is already beside it, so every cast is the player's opening.
- Cornered with an escape ready, it uses the escape to get out of reach, ahead of any other spell.
- It never lands on a wall or on anyone.
- Cornered with nothing worth casting, it strikes.

## Goals

- The four points above hold by rule, with no code for any one monster in the game.
- A game that does not ask for the new order keeps its chain exactly as it is, tactic by tactic.
- `Teleport` can be registered on its own.
- A kind can prize mending its allies without prizing mending itself as much.

## Non-goals

- The look cursor's duel outlook counting spells, and saves keyed by ability name rather than raw id.
  Both stay recorded in the game's spec as engine pressure, for projects of their own.
- The same treatment for kinds that shoot or throw.
  A shot is ready every turn, so shooting first would mean never stepping back, which is a different question.
- Scoring a step back against a cast on one scale (see Approaches).
- Moving Undermere, Delve or Foundry to the new order.
- Minds that are running.
  Flight comes first in the chain and what a running mind's blink is worth stays priced as today; no kind in this game both runs and blinks.
- Letting a grappled mind choose a blink to get free.
  `can_step` refuses every cell to a held mind, so it foresees no landing, today and after this; `docs/design/minds.md` is corrected to say a mind does not choose that way out, though the effect itself is not refused.

## Anti-goals

- A caster that blinks when a step would do.
- A caster that becomes a turret, standing beside the player with nothing ready instead of stepping away.
- Behaviour that only holds for particular balance numbers.

## Constraints

- The rules live in tier 1 (`atglyph-rules`), where they are unit tested without an `App`; a decision stays a plain function of the snapshot and context.
- No theme words in engine crates, no `HashMap`, and the number of random draws a chain makes does not change.
- One `CHANGELOG.md` line per change under `## [Unreleased]`, `**Breaking:**` where a game's code must change.
- The game uses only atglyph's public API.

## Approaches

1. **A new chain order a game turns on (chosen by Nate).**
   Predictable and testable, and other games keep today's order.
   The cost is a second order to document and maintain.
2. **Score the step against the spells.**
   Flexible and tunable per kind, but behaviour then hangs on balancing numbers, and since a ready spell should win, it would nearly always reach the same answer as the first.
3. **Change the order for every game.**
   One order and no switch, but Undermere's casters would change without anyone asking for it.

Nate also chose, of two readings of "backing off would only hold the gap", the one where a caster casts whenever a spell is ready, rather than only when no step gains a cell.

## The engine

### The order

`Standard` gains a `bool`, `keep_after_abilities`, off in `Standard::NONE`, the sibling of `flee_after_attacks`.
With it on, the chain is:

1. `first`;
2. flee, unless it flees after its attacks;
3. `before_attacks`;
4. `UseAbility`;
5. the keep, stepping back only where that gains ground;
6. melee, shoot and throw, as today;
7. flee here instead, when it flees after its attacks;
8. the keep in full, so a kind with nothing to strike at may still step sideways;
9. scavenge, `before_hunt`, hunt, search, `before_idle` and idle, as today.

With it off, the chain is what it is today.
It changes nothing for a kind that keeps no distance, whatever its abilities.

"Gains ground" means the step ends farther from the nearest foe than the mind stands, as `Keep` already measures.
Today `Keep` tries steps that widen the gap and then steps that only hold it; the first keep in the new chain tries only the first kind.
Both keeps close a gap that is too wide, as today, so a caster out of range walks in.

How `Keep` is told to try only widening steps is the builder's, a field and a builder method in the style of `watching` being the obvious way.
The default, and every existing constructor, behaves as today.

### Escape

`UseAbility` gains one rule, for every game and in either order, ahead of its scoring.

A mind is **pressed** when both hold:

- it wants a band and stands nearer its nearest foe than the band's near edge;
- no step it may take gains ground, ending farther from its nearest foe than it stands.

So a caster on open floor is never pressed, however deep its near edge: it casts or steps back.
A mind that is running, wants no distance, or has no foe in sight and no last known cell, is never pressed.

A use is an **escape** when landing it is certain to carry its user to a cell inside the band.
Certain means its effect's chance is a hundred.
Only the user's own move counts: a shove that sends the foe off stays priced as it is today.

A pressed mind with an escape ready takes it, ahead of every other use.
Among several escapes it takes the one with the best landing by the order below, then the first it knows.
`CastWeights` do not enter, since this is a rule and not a price.

`UseAbility`'s `chance_pct` still comes first, so a kind that reaches for an ability 35 times in a hundred escapes no more often than that, and the draws stay the same.

Why a rule: a cell gained is priced at one point of health, so a blink one cell clear of an adjacent foe scores 1 where a ready 1d8 bolt scores about 4.
Any price can be beaten by a big enough spell.

A pressed mind whose move would only bring it nearer its band, not into it, is not escaping; that move is scored as today.

### Walking is left to the keep

With `UseAbility` ahead of the keep, today's pricing would have a caster spend its blink on ground it could walk: away from a foe beside it when its near edge is 3 or more, and toward a foe beyond its far edge, arriving with its escape cooling.
So in the new order, a use that carries its own user is worth nothing for that move while some step would gain the same way: farther from the nearest foe for a mind too near, nearer to it for a mind too far.
Only the new order has this rule.
In today's order the keep has already taken such a step, and a kind with no keep may still blink in to reach a foe, which the engine tests as a feature.

### Where an escape is aimed

`ground_aims` tries two cells per foe: toward it, and straight away from it.
In a corner, straight away is a wall.

For a pressed mind, every cell within the use's reach is considered, in this order:

1. a cell inside the band before one outside it, and of those outside, the nearest the band;
2. a cell with a clear line to the nearest foe before one without, as `Keep` prefers, so it can fight on from there;
3. the farthest from the nearest foe;
4. row by row, top left first, so two runs agree.

The first of these the use is foreseen to carry its user to is the cell.
"Foreseen" is the existing check: the flight lands there (`TacticCtx::lands`), the effect predicts the move (`predict_at`), and the mind may stand there (`can_step`).
So it never aims at a wall, a body, a hazard it would not step on, or a cell the resolver would refuse.

A mind that is not pressed is aimed exactly as today, so the wider search costs nothing on an ordinary turn.

### `Teleport`

`Teleport` is exported beside `Harm`, `Mend` and the rest, so a game registers it with `add_effect::<Teleport>()`.

### Mending an ally and mending itself

`CastWeights::mend` is replaced by `mend_self` and `mend_ally`, each a hundred by default.
`Weighted` scales a heal worth doing by `mend_self` when it lands on the mind itself and by `mend_ally` otherwise.
Replacing the name, rather than adding one beside it, makes every game that wrote `mend` choose.

## The game

- `CHAIN` in `src/monsters.rs` turns on `keep_after_abilities`.
- `assets/abilities.ron` gains `blink` as stashed (`Ground`, `Bolt(range: 6)`, cooldown 8 turns, the ice look), and `src/main.rs` registers `Teleport` by name rather than calling `add_engine_effects()`.
- The lich learns blink.
- `monsters.ron`'s `cast_weights` takes `mend_self` and `mend_ally` in place of `mend`.
- The lich is written `cast_weights: (mend_ally: 200)`.
  By the engine's scoring that gives:
  - whole, it feeds a skeleton at half health or worse, and drains the player otherwise, as today;
  - hurt, it feeds a skeleton on 3 of 10 until it has lost 5 of its own 45, and one on its last health until it has lost 13, where today 2 and 4 are the most it bears.

  Nate chose 200 over 230, which would feed a skeleton on its last health until the lich had 8 left.
  The behaviour is what is decided; the number may move to keep it.
- `docs/bestiary.md`: the lich knows blink, its touch lands when the player reaches it with nothing ready and no ground to give, and both casters' entries say a pressed caster casts when it can and steps back when it cannot.
- The game's monster spells spec: the engine pressure entries this closes ("A cornered caster never blinks", "One weight for every mend", "Keeping off silences a caster") and the blink line in "What waits for the engine" are brought up to date.

## Tests

Reproduce first: before any fix, a game test shows the necromancer chased across open floor casting nothing, and the stash's two failing blink tests fail.

In the engine, as unit tests beside the tactics:

- The chain with the switch on holds its tactics in the order above, and with it off is unchanged.
- The widening keep takes a step that gains ground, and answers nothing where only a sideways step is open.
- A pressed mind escapes ahead of a stronger bolt; one with a clearing step beside it does not; one with no landing cell falls through to its other uses and then strikes.
- Walled straight away but open to the sides, an escape finds a side cell.
- An escape never picks a wall, a body, a cell a body stands in the way of, or a cell the mind may not stand on.
- A mind with a near edge of 3 and a foe beside it on open floor steps back rather than blink, and one whose foe is beyond its far edge walks in rather than blink, in the new order.
- A running mind, and a kind with no keep, choose as they do today.
- `mend_self` and `mend_ally` each scale only their own.

In the game, through the real turn loop:

- The four stashed blink tests.
- A necromancer and a lich, each chased at equal speed across open floor, cast when a spell is ready, step back when none is, and never stand idle beside the player.
- The lich, cornered with every spell cooling, strikes and chills.
- The feed tests in `src/tests/drain.rs`, re-pinned to the behaviour above.

Then it is played by hand: a chase in the open and a corner, with the necromancer and with the lich.

## Landing

Engine work is on branch `pressed-casters`, and the game's patch points at that worktree until both gates pass.
Both branches then merge locally.
Pushing the engine, tagging it, moving the game's pin and dropping the patch wait for Nate's word.
The tag also needs the release documentation pass for this and the untagged work already on `main`.

## My calls, for Nate to check

- Escape respects a kind's chance to use an ability at all.
- Escape prefers a cell that can still see the player over one farther off but hidden.
- A caster never blinks to close in on the player while it can walk: blink is its way out.
- A running or grappled caster gets no new escape rule.
- A shove is not an escape.
- `mend` splits into two names rather than gaining a sibling.

## Left to the builder

- The names of fields and functions, in the engine's existing style.
- Whether the escape rule sits inside `best_foreseen_aim` or beside it.
- `docs/design/minds.md` and `abilities.md` wording, which record the new order, the rule and the rejected approaches.
