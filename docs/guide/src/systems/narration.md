<!-- documents:
     plugins: NarratorPlugin, NarrationViewPlugin
     files: crates/atglyph-ui/src/narrate.rs
            crates/atglyph-core/src/noun.rs
            crates/atglyph-bevy/src/items.rs
            crates/atglyph-bevy/src/throwing.rs
            crates/atglyph-bevy/src/status.rs
            crates/atglyph-bevy/src/remains.rs
            crates/atglyph-ui/src/log.rs
            crates/atglyph-ui/src/tone.rs
            crates/atglyph-ui/src/lib.rs
            crates/atglyph-bevy/src/combat.rs
            crates/atglyph-bevy/src/accuracy.rs
            crates/atglyph-bevy/src/plugin.rs
            crates/atglyph-rules/src/status.rs
            crates/atglyph-bevy/src/ability.rs
            crates/atglyph-bevy/src/lighting.rs
            crates/atglyph-rules/src/damage.rs
     fingerprint: 06f974a7 -->

# Narration

Every game with a log writes the same system: read the blows and the deaths, branch on whether the player did it or had it done to it, pick a tone, push a line.
Ten copies of that, each getting the order wrong when two monsters act in one frame, and each narrating blows nobody saw.
So narration is a view, a collector and a presenter, the split every panel has, with one twist in where the collector runs: inside the turn rather than inside the frame, because that is the only place the order is knowable.

## Turning it on

`NarrationViewPlugin` keeps the view current and speaks nothing: it registers every message it reads, so a game without the plugin that raises one still has an empty buffer rather than a missing resource, and adds `collect_narration` to the `Turn` schedule in `TurnSet::Record`.
That set is its own phase rather than a reader in `TurnSet::React`, because a reader there races the game's own reactions and whichever the executor ran first would decide whether a game's line landed in this pass or trailed into the next; it is before `TurnSet::Cleanup`, so the dead still stand where they fell when the row is made.
`NarratorPlugin` is the presenter, and it adds `NarrationViewPlugin` if the game has not, so a game that wants the engine's words adds one plugin and a game that wants the rows adds the other.
It inserts its `Phrasebook` and runs `speak` in `ViewSet::Speak`, the last of the five view phases, which is after `ViewSet::Annotate` and `ViewSet::Settle` and therefore after the game has had its say about the rows.
Both declare `depends_on::<UiPlugin>`, which is where the `MessageLog` the narrator writes into lives.
A game changes a phrase, silences one or asks for the unseen to be spoken by building the plugin: `NarratorPlugin::default().phrase(..)`, `.silence(..)` and `.speaking_the_unseen()`, or through the `Phrasebook` resource afterwards.

## The model

`NarrationView` is the rows a pass produced, oldest first, spoken and cleared once a frame.
A `Said` is one thing that happened as the narrator reads it: its `words`, a `who`, a `whom` and a `what`, a `with` for what `who` did it with when the line names that as well as `what`, a `named` for a registry's word, a `detail`, an `amount`, an `at`, the `use_word` of what was used, whether it was `seen`, whether the doer was `who_seen` and whom it was done to `whom_seen`, and the `turn`.
`Words` is either a `Phrase`, one of the engine's own events, or `Own { text, tone }`, a game's line already worded.
Two kinds rather than a phrase a game may add to, because `Phrase` enumerates what the engine raises and nothing else, and a game's line needs no entry in a table, only a place in the order.
`Phrase` is closed for the same reason, and it is split by perspective and by how the damage arrived: `YouHit`, `HitsYou` and `OthersFight` for a blow, `YouShoot`, `ShootsYou` and `OthersShoot` for a shot, `YouThrowAt`, `ThrowsAtYou` and `OthersThrowAt` for a thing thrown by hand that struck, and `YourUseHits`, `UseHitsYou` and `OthersUseHits` for harm an ability or a thing landed, each of the twelve with a twin for the one that got through nothing, so no grammar and no branch on who did it lives in the engine.
What tells them apart is `DamageRoute`, which rides `DamageEvent` down the pipeline to `DamageDealt` untouched: `Shot` is worded as a shot, `Ability` and `Thing` as harm named by what landed it, `Your ash rod hits the rat for 4.` and `The goblin's firebolt hits you for 3.`, `Thrown` as one line with the throw it came of, a shot for what a worn launcher launched and a throw at them for what was thrown by hand, and `Melee` and `Effect` keep the blow's words, as does a `Thrown` with no throw in its pass, since a poison is already narrated by whatever inflicted it.
A hit of a `DamageKind` written `told: false` leaves no row at all, whichever way it arrived, for a kind a game tells itself or not at all, a price paid in health or a fall it words in its own line; a death it deals is still told, since a death is read from `DeathEvent` and not from the hit.
A rolled attack that missed is read from `Missed` and said in the muted tone of a blow that did nothing, in the words of the way it travelled: a blow's miss is `YouMiss`, `MissesYou` or `OthersMiss`, a shot's is `YouShootAndMiss`, `ShootsAtYouAndMisses` or `OthersShootAndMiss`, `You shoot at the goblin and miss.`, and a thing thrown by hand that missed is `YouThrowAndMiss`, `ThrowsAtYouAndMisses` or `OthersThrowAndMiss`.
A blow, a shot or a throw a shield turned aside, an `AttackBlocked`, is told where the hit would have been, shield first, by the nine block phrases: `YourBlowIsBlocked`, `YourShotIsBlocked` and `YourThrowIsBlocked` for the player's, `YouBlockBlow`, `YouBlockShot` and `YouBlockThrow` for the player's shield, `Your round shield turns aside the goblin's blow.`, and `OthersBlockBlow`, `OthersBlockShot` and `OthersBlockThrow` between two others, which name the struck one's shield and not the attacker, `The goblin's round shield catches a knife.`, so each fits a narrow log strip whole.
Using an ability or a thing from the pack is told apart from what it hit: `YouUse` and `Uses` are all it says of one aimed at nobody or that caught nobody by name, `You use burst.`, since only one caught alone, by `witness.aims_at_someone(ability)`, is told as `YouUseOn` or `UsesOn`, `The necromancer uses blink on you.`; several caught by a ground-aimed use are still counted, `You use burst, catching 2.`, which says nothing of being aimed at any one of them, and an ability that harmed someone is told by its harm line alone, `Your bolt hits the rat for 3.`
A use a `Reflects` body turns back is told before the harm line it caused, so a caster hurt by its own cast is never met with no reason first: `YouReflect`, `ReflectsOntoYou` or `OthersReflect`, naming who turned it back and whom it landed on in its place.
A status refused by an actor `StatusImmunities` makes immune to it, a `StatusEvent::Refused`, is `YouAreNotAfflicted` or `IsNotAfflicted`, `The zombie is not paralysed.`, in the muted tone, since nothing happened.
Only a refusal marked `aimed`, a status somebody put on, is told, because whoever aimed it wants to know it did nothing; one nobody aimed, a cloud breathed or a worn thing asking for its status again every turn, is refused in silence however often it comes.
A status landing on the player is `YouAreAfflicted`, or `YouGainABoon` for a `StatusDef` marked `boon`, the same words told as good news; one running out is `YouAreNoLonger`, and a cure is `YourAfflictionPasses`, except that a boon broken off, a cloak ended by a blow or by its plate coming off, is lost rather than cured and says `YouAreNoLonger`.
A status that another `lifts` as it lands, a web a burning burns away, comes off as a `StatusEvent::Cured` and is told as any cure is.
Every one of them says "you are", because a status is named as what its holder is, `warded` or `scorched`, and each is told when a status begins and never when a `StatusEvent::Renewed` keeps it up, so a cloud is told once and not every turn it is breathed.
`called` is what `who` and `whom` were called when the row was made, and `called_thing` what `what` was, a `Called` of its name, its count and whether it takes an article, and `called_with` the same of `with`, filled in by the collector, because a row is made inside the pass and spoken after it and things change in between: what dies becomes remains and is renamed, what is thrown merges into a stack.
A use is named as one of the thing, `You use a stim.`, since the stack already counts one fewer, and only a use of a thing with a `use` trigger is said at all: what using anything else means is the game's to say, the way a crust of bread is.
A thing with a `UseWord` is used in its own verb, `You drink a flask.` and `The rat drinks a flask.`, the word read when the row is made, since a thing used up is gone by the time it is said, and put in the third person for anyone else by `noun::third_person`; a thing with none is `use`.
A thing thrown is told in one line with whatever came of it, so the throw's own row goes: one a worn launcher launched, which a `Launched` beside its `ItemEvent::Thrown` marks, that struck someone is a shot, `You shoot the goblin for 5.`, one thrown by hand that struck is a throw at them, `You throw the dagger at the goblin for 1.`, and one that missed or was caught is told by the miss or the catch alone.
Only a throw that came down on nobody keeps its own line, `YouThrow` or `Throws`, or `YouLaunch` or `Launches` for a launcher's, `You shoot a pellet.`, so what a launcher sends is told as shot rather than thrown.
What the player puts on, wields, takes off and drops is said as theirs, `You drop your sword.`, where `a sword` read as though it were any sword.
A worn thing that would not come off when the player tried is `WillNotComeOff`, `Your ring will not come off.`, told as bad news.
A thing the player's `WearBans` bar is refused in the words the `WearBan` carries, as bad news, with the thing named where the words say `{item}`, `The chain mail chafes. You will not fight in it.`; anyone else's refusal is not told.
An `Undying` holder that took a killing hit and stood, an `Endured`, is `YouEndure`, `You refuse to fall.`, in the good tone, or `Endures` for anyone else, and the death it would have been is not told.
A step or swap of the player's that a grapple refused, a `Grappled`, is `HoldsYou`, `The goblin holds you.`, once a press, or `HoldsThem` when the player's swap failed because the other one is held, `The goblin holds the rat.`, both in the bad tone; anyone else's refusal is not told.
Remains that would have risen and that the player stood on, a `Scattered`, are `YouScatter`, `You scatter {whom}.`, in the kill tone; a monster's scattering is not told.
A death on the player's side, as `CombatRules` says, is `AllyDies`, `KillsAlly` or `YouKillAlly` in the bad tone, and one that came through a way after the player is told as following them, `FollowsYou`, where anyone else leaving is `Leaves`.
`seen` is whether the player saw it, which is either that it happened to the player or that it happened where the player can see, and `Phrasebook::speak_unseen` decides whether an unseen row is spoken at all.
`who_seen` is the narrower fact beside it, whether the player could see the doer itself by `PlayerSight::shows`, the question the map asks, so the log never names what the map left out, a thing `Concealed` in the dark among them, and `whom_seen` is the same of whom it was done to; what to do about an unseen one is the presenter's setting rather than the row's business.
A doer that may not be named is `UNSEEN`, the one word `something`, and `speak` names it anyway while `speak_unseen` is on, because a game that asked for the unseen to be narrated asked for it named.
The two were one field until a shot out of an unlit room named the shooter, a thing the player had never laid eyes on: being shot from the dark is always worth telling you, which is what `seen` answers, and that answer is not permission to say who fired.
`Tell` is a game's own line told in its place among what the turns did: a template, a tone, and up to three entities for its placeholders, with `by`, `to` and `about` to name them.
`Tell::counting(n)` names as many of `{what}` as the line is about, `You sell 3 arrows.`, whatever its stack holds by the time the line is read, where a `Tell` with no `count` counts the stack as it stands.
It is written from inside a pass, usually in `TurnSet::React`, and the collector reads it with that pass's events and after them, so it lands in the log below what it answers and above whatever the next actor does.
A line written outside the turns, a deal struck at a counter or a key answered before any turn is spent, has no pass to wait for, and a `Tell` written then would wait for the next one, so it goes through the `Teller` param instead: `teller.tell(tell)` puts it among the rows this frame speaks, its names in their colours as a `Tell`'s are, after whatever the frame's passes did, from a system that runs before `ViewSet::Speak`.
A line that names nothing, the one a run opens with, may still go to the log directly through the `Log` param, `log.notice`, `info`, `muted` or `push`, which stamps it with the current turn.
`Phrasebook` is the words for every phrase, one entry per phrase with a tone of its own, and `set`, `silence` and `get` are all of it.
The placeholders are `{who}` and `{whom}`, which are `you` or the name through `noun::with_the`, `the goblin`, or as written for one that carries its own article or starts with a capital, `the Drowned King` or `Grubnak`, `{what}`, which is a thing's name said with its stack's count through `noun::counted_as`, `a sword`, or bare for a thing carrying `MassNoun`, `chain mail`, `{your what}`, the same thing as the player's own through `noun::owned`, `your sword`, `{whose what}`, the same thing as `{whom}`'s own, `your round shield` or `the bandit's kite shield`, `{whose with}`, the thing `{who}` did it with as `{who}`'s own, `the goblin's knife`, `{with}`, that thing said as `{what}` is, `a knife`, and `{the with}`, the same as one already spoken of, `the dagger`, where an owner's name and the thing it owns each wear their own colour, a proper name is said by itself and a thing with no name is `something`, `{item}`, the thing's name alone with no article or count, for a game's words that bring their own, `The {item} chafes.`, `{use}` and `{uses}`, what using `{what}` is called, its `UseWord` and the word in the third person, `use` and `uses` for a thing that names none, `{n}` for the amount, `{named}` for a registry's word and `{detail}` for whatever more there is to say, each capitalised by writing the key capitalised.
`render` fills a template and answers with the text and a `Span` per name that has a colour, and an unknown key is left in the text as it was written rather than dropped.
`speak` walks the view, skips what was not seen unless the book says otherwise, looks each phrase up, renders it, and pushes it to the log with its tone and its turn.
The log is a bounded ring of `LogEntry`, each a text, a tone, a turn, a count and its spans, and a line repeated folds into the one above it with a count rather than filling the panel, because a four-line log filled by one event is a log that has stopped reporting.
A `Span` is a run of a line's characters in a colour of its own, which is how a name in the log wears the colour of the thing it names; that colour is content the way a glyph's is, not a tone, and a presenter keeps it legible against its surface with `readable`.
`ToneId` is the other half: a semantic role interned in `Tones`, coloured by the `Palette`, so a game recolours every line the narrator will ever speak by replacing one resource.

## Using it

The engine's words are one plugin, and changing any of them is one call on it.

<!-- include: ../../../../examples/tutorial/src/bin/step09_panels.rs:narrator -->
```rust,no_run
/// The engine narrates blows and deaths into the log. Warren changes one
/// phrase: what a rat does to you is a bite.
fn narrator() -> NarratorPlugin {
    NarratorPlugin::default().phrase(Phrase::HitsYou, "{Who} bites you for {n}.", Tones::BAD)
}
```

A line the engine has no phrase for is a `Tell`, written from inside the pass it answers: a system reading `WorkBegan` for a kind of work of the game's writes `Tell::new("{Who} starts signalling.", Tones::NOTICE).by(actor)`, and the narrator says it, with the actor's name in its colours, after what it answers and before whatever the next actor does.

## The line

The engine has no vocabulary of its own, so a line gets its words from exactly two places and neither is a type in an engine crate.
The first is the `Phrasebook`, a table of English a game may overwrite entry by entry; the default is the English the games spoke before the narrator existed, and nothing reads it but the presenter.
The second is a `Name` on an entity, which is the game's word for the thing, reaching the line through a placeholder and wearing the thing's own colour.
That is why `Phrase` can be a closed enum without breaking the no-theme-words rule: it enumerates the events the engine raises, `YouHit`, `NoticesYou`, `YouAreAfflicted`, and every one of those is a shape rather than a subject.
A game's own events are the game's to narrate, and the engine will not guess: it offers a `Tell` and the order to put it in, and asks for the words.
The order is the part worth taking, and it is the part a game cannot easily get right: one pass is one actor's action, so reading a pass's events in a fixed order gives the true order across a frame of many turns.
A collector in the drawing phase sees a whole frame's buffers at once and cannot know which blow followed which cast, which is the bug this exists to make impossible.
Within a pass the order is by kind and it is deliberate: a use before the blows it landed, blows before the deaths they caused, and a game's `Tell`s last, since they answer what the pass did.
The one exception is a notice by whoever holds the turn, which is read first, because that was rolled as the actor looked round before it did anything; a notice by anyone else came of what the turn did and keeps its place after the blows.
What the engine decides about a row is what it can know: who, to whom, with what, how much, where, whether the player was in a position to see it, and whether whoever did it was in sight to be named.
What it cannot know is a game's line, so `Tell` carries no tone the engine picked and is always spoken: the game chose to say it, so whether the player saw who it names is the game's to have weighed.
Between the two sits `ViewSet::Annotate`, where a game may edit or remove rows before they are spoken, and behind both sits the view itself, which a game may read and speak in its own words with no presenter at all.
What the engine does not get is grammar beyond a noun's: `atglyph::primitives::noun` counts a name, pluralises its head and decides whether it takes `the` or `a`, and `noun::third_person` puts a thing's use word in the third person, `drink` to `drinks`; there is no agreement of a verb beyond that and no second language.
Whether a name is a stuff that takes no `a` is the one fact about a noun its spelling does not give away, `mail` being one and `nail` not, so the game that named the thing says so with `MassNoun`, and the engine keeps no list of words.
A template with a placeholder in it is the whole mechanism, because the alternative is a grammar engine that every game would fight.

## Where it lives

Both halves are in `atglyph-ui` and tier 2, because a row names an `Entity` and the words are read off components.
The collector and the presenter are one module rather than two, since the twist that makes narration different from a panel is exactly the relation between them, and splitting the file would hide it.
The log is a module of its own, and it is on `UiPlugin` rather than on either plugin here, because a game writes to it from its own systems whether or not anything narrates or draws: a headless test adds the base plugin and has a log.
`MessageLog` holds no `Color` except inside a `Span`, and a `Span`'s colour comes off a `Glyph`, which is content; everything else is a `ToneId`, which is why the same rows read correctly in a palette the narrator never heard of.
Nothing here is in a tier 1 crate, and nothing needs to be: there is no arithmetic in narration, only order, and order is tested by running a pass.
