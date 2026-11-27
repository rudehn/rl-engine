//! Equipment slots and what occupies them.
//!
//! A slot is a registered id, so a game with hands, a head and a back has
//! three slots and a game with hardpoints on a hull has twelve. An item
//! says where it goes as an [`EquipShape`]: the slots it may take, and the
//! slots it also claims once it is there. A two-handed weapon takes the
//! main hand and also claims the off hand; a ring takes whichever finger
//! is free. [`Equipment`] keeps the claims and reports what each equip
//! displaced, so the game can put those items back in the bag.
//!
//! Generic over the item handle: the Bevy layer uses entities, a balance
//! tool can use definition ids, and the tests here use integers.

use crate::content::{Named, Registry};
use atglyph_core::Id;
use serde::{Deserialize, Serialize};

/// A registered equipment slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlotDef {
    /// The name content refers to it by.
    pub name: String,
    /// The slot this one is a pair with, by name: the other hand, the
    /// other finger. Written on either of the two, or both; what a thing
    /// that fits either of a pair, [`Wear::either`](crate::parts::Wear::either),
    /// reaches for. `None` for a slot that goes alone.
    #[serde(default)]
    pub pair: Option<String>,
}

impl SlotDef {
    /// A slot called `name`, of no pair.
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into(), pair: None }
    }

    /// The same, a pair with the slot called `other`.
    pub fn paired_with(mut self, other: impl Into<String>) -> Self {
        self.pair = Some(other.into());
        self
    }
}

/// The other slot of the pair `slot` is one of in `slots`, whichever of the
/// two names the other, or `None` for a slot that goes alone.
pub(crate) fn pair_of(slots: &Registry<SlotDef>, slot: SlotId) -> Option<SlotId> {
    let own = slots.get(slot).pair.as_deref().and_then(|other| slots.id(other));
    own.or_else(|| slots.iter().find(|(_, def)| def.pair.as_deref() == Some(slots.name(slot))).map(|(id, _)| id))
}

impl Named for SlotDef {
    fn name(&self) -> &str {
        &self.name
    }
}

/// A registered slot id.
pub type SlotId = Id<SlotDef>;

/// Where an item goes when worn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EquipShape {
    /// Slots the item may take. The first free one is taken; if none is
    /// free, the first is taken and its occupant displaced.
    pub any_of: Vec<SlotId>,
    /// Slots the item also claims wherever it went, displacing whatever
    /// holds them. A two-hander lists the off hand here.
    pub also: Vec<SlotId>,
}

impl EquipShape {
    /// An item that goes in exactly `slot`.
    pub fn in_slot(slot: SlotId) -> Self {
        Self { any_of: vec![slot], also: Vec::new() }
    }

    /// An item that goes in any of `slots`.
    pub fn in_any(slots: impl IntoIterator<Item = SlotId>) -> Self {
        Self { any_of: slots.into_iter().collect(), also: Vec::new() }
    }

    /// Also claims `slot`.
    pub fn and_claims(mut self, slot: SlotId) -> Self {
        self.also.push(slot);
        self
    }

    /// Every slot the shape names.
    pub fn slots(&self) -> impl Iterator<Item = SlotId> + '_ {
        self.any_of.iter().chain(self.also.iter()).copied()
    }
}

/// Why an item could not be equipped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EquipError {
    /// The shape names no slot to take.
    NoSlot,
    /// The shape names a slot this equipment does not have.
    UnknownSlot(SlotId),
    /// Every slot it may take, or one it must also claim, holds something
    /// that stays on: see [`Equipment::equip_keeping`]. The slot is named
    /// rather than its occupant so the error stays one type whatever the
    /// item handle is; [`Equipment::in_slot`] says what holds it.
    Kept(SlotId),
}

impl std::fmt::Display for EquipError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EquipError::NoSlot => write!(f, "the item names no slot to go in"),
            EquipError::UnknownSlot(s) => write!(f, "slot {} does not exist here", s.raw()),
            EquipError::Kept(s) => write!(f, "slot {} holds something that stays on", s.raw()),
        }
    }
}

impl std::error::Error for EquipError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Claim<I> {
    item: I,
    /// Whether this is the slot the item was equipped into, as opposed to
    /// one it also claims.
    primary: bool,
}

/// What one wearer has on, by slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Equipment<I> {
    slots: Vec<Option<Claim<I>>>,
}

impl<I: Copy + Eq> Equipment<I> {
    /// Empty equipment with one slot per definition in `slots`.
    pub fn for_slots(slots: &Registry<SlotDef>) -> Self {
        Self::with_slot_count(slots.len())
    }

    /// Empty equipment with `count` slots.
    pub fn with_slot_count(count: usize) -> Self {
        Self { slots: vec![None; count] }
    }

    /// How many slots there are.
    pub fn slot_count(&self) -> usize {
        self.slots.len()
    }

    /// Puts `item` on. Returns the items it displaced, each once, in slot
    /// order. An item already worn is taken off first, so equipping it
    /// again moves it rather than doubling it.
    pub fn equip(&mut self, item: I, shape: &EquipShape) -> Result<Vec<I>, EquipError> {
        self.equip_keeping(item, shape, |_| false)
    }

    /// Puts `item` on as [`equip`](Self::equip) does, displacing nothing
    /// `stays` holds on: of the slots it may take, a free one, else the
    /// first whose occupant may come off, and each slot it also claims must
    /// be free or hold something that may.
    ///
    /// What a thing that will not come off needs, here rather than in each
    /// caller, because which slot a ring goes on is this type's to choose:
    /// a caller that only refused what [`equip`](Self::equip) displaced
    /// would refuse a ring for the finger it picked while the other finger's
    /// ring could have come off. Refused as [`EquipError::Kept`] with
    /// nothing changed when no slot will do.
    pub fn equip_keeping(&mut self, item: I, shape: &EquipShape, stays: impl Fn(I) -> bool) -> Result<Vec<I>, EquipError> {
        let first = *shape.any_of.first().ok_or(EquipError::NoSlot)?;
        for slot in shape.slots() {
            if slot.index() >= self.slots.len() {
                return Err(EquipError::UnknownSlot(slot));
            }
        }
        // What holds a slot once `item` itself is off, since equipping a
        // worn thing again moves it, and whether that stays on.
        let held = |slot: SlotId| self.in_slot(slot).filter(|o| *o != item);
        let kept = |slot: SlotId| held(slot).is_some_and(&stays);
        let primary = shape.any_of.iter().copied().find(|s| held(*s).is_none()).or_else(|| shape.any_of.iter().copied().find(|s| !kept(*s)));
        let primary = primary.ok_or(EquipError::Kept(first))?;
        if let Some(slot) = shape.also.iter().copied().find(|s| kept(*s)) {
            return Err(EquipError::Kept(slot));
        }
        self.unequip(item);
        let mut displaced = Vec::new();
        for slot in std::iter::once(primary).chain(shape.also.iter().copied()) {
            if let Some(claim) = self.slots[slot.index()]
                && !displaced.contains(&claim.item)
            {
                displaced.push(claim.item);
            }
        }
        for other in &displaced {
            self.unequip(*other);
        }
        self.slots[primary.index()] = Some(Claim { item, primary: true });
        for slot in &shape.also {
            self.slots[slot.index()] = Some(Claim { item, primary: false });
        }
        Ok(displaced)
    }

    /// Takes `item` off, freeing every slot it claimed. Returns whether it
    /// was worn.
    pub fn unequip(&mut self, item: I) -> bool {
        let mut found = false;
        for slot in &mut self.slots {
            if slot.is_some_and(|c| c.item == item) {
                *slot = None;
                found = true;
            }
        }
        found
    }

    /// Whether `item` is worn.
    pub fn contains(&self, item: I) -> bool {
        self.slots.iter().flatten().any(|c| c.item == item)
    }

    /// What holds `slot`, whether as its own slot or a claimed one.
    pub fn in_slot(&self, slot: SlotId) -> Option<I> {
        self.slots.get(slot.index()).copied().flatten().map(|c| c.item)
    }

    /// The slot `item` was equipped into.
    pub fn slot_of(&self, item: I) -> Option<SlotId> {
        self.slots.iter().position(|s| s.is_some_and(|c| c.item == item && c.primary)).map(|i| SlotId::from_raw(i as u32))
    }

    /// Every worn item with the slot it was equipped into, in slot order.
    pub fn worn(&self) -> impl Iterator<Item = (SlotId, I)> + '_ {
        self.slots.iter().enumerate().filter_map(|(i, s)| s.filter(|c| c.primary).map(|c| (SlotId::from_raw(i as u32), c.item)))
    }

    /// Whether `slot` is free.
    pub fn is_free(&self, slot: SlotId) -> bool {
        self.in_slot(slot).is_none()
    }

    /// What putting `item` on in `shape` would change, without putting it
    /// on: the slot it would go in, what would come off and from which of
    /// its slots, the slots left empty, and what is worn after. Refused as
    /// [`equip_keeping`](Self::equip_keeping) refuses, with nothing that
    /// `stays` coming off.
    ///
    /// Worked out by equipping a copy, so a screen comparing a thing with
    /// what it replaces never names a slot or a thing the real equip would
    /// not.
    pub fn swap(&self, item: I, shape: &EquipShape, stays: impl Fn(I) -> bool) -> Result<Swap<I>, EquipError> {
        let mut after = self.clone();
        let displaced = after.equip_keeping(item, shape, stays)?;
        let slot = after.slot_of(item).expect("a thing just put on is worn");
        let taken: Vec<SlotId> = std::iter::once(slot).chain(shape.also.iter().copied()).collect();
        let held = |thing: I| (0..self.slots.len()).map(|i| SlotId::from_raw(i as u32)).filter(move |s| self.in_slot(*s) == Some(thing));
        let off = displaced.iter().map(|thing| (*thing, held(*thing).filter(|s| taken.contains(s)).collect())).collect();
        let frees = displaced.iter().flat_map(|thing| held(*thing)).filter(|s| !taken.contains(s)).collect();
        Ok(Swap { slot, off, frees, after })
    }
}

/// What putting a thing on would change, as [`Equipment::swap`] works it
/// out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Swap<I> {
    /// The slot it would go in.
    pub slot: SlotId,
    /// What would come off, each once, in the order the thing's slots are
    /// taken, with the slots of each that the thing would take: a
    /// two-hander takes the off hand from what holds only that.
    pub off: Vec<(I, Vec<SlotId>)>,
    /// The slots what comes off holds that the thing would not take, which
    /// are left empty: the off hand a one-hander frees, put on in place of
    /// a two-hander.
    pub frees: Vec<SlotId>,
    /// What is worn once it is on, for what the wearer would then strike,
    /// shoot and see with, which the first worn thing that has one decides
    /// rather than the things that came off.
    pub after: Equipment<I>,
}

/// What a thing is worth worn, to a mind weighing what it wears, in the
/// game's own units: see [`gain`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GearWorth {
    /// What wearing it is worth: for a thing with a blow, as the one its
    /// wearer strikes with.
    pub score: i32,
    /// What a thing with a blow is worth worn behind another with one,
    /// which is struck with in its place: what it still lends there, a blow
    /// a game strikes beside the other now and then, or nothing. In place
    /// of `score`; unused for a thing with no blow.
    pub beside: i32,
    /// What it is worth beyond, while the slot named is empty: a versatile
    /// weapon's roll in both hands while the other hand is free.
    pub while_free: Option<(SlotId, i32)>,
    /// Whether it has a blow: the first worn thing with one, in slot order,
    /// is the one its wearer strikes with.
    pub blow: bool,
}

impl GearWorth {
    /// Worth `score` wherever it is worn and beside whatever, with no blow.
    pub fn of(score: i32) -> Self {
        Self { score, beside: score, while_free: None, blow: false }
    }
}

/// How much better a wearer would be for putting `item` on in `shape`
/// than for what it wears now, `worth` reading each thing, `item` among
/// them; `None` when `item` cannot go on at all, since the shape names no
/// slot or every slot it may take holds something that `stays`.
///
/// What it wears is worth what each thing worn is worth, as it is worn
/// there: a thing with a blow at its [`beside`](GearWorth::beside) when
/// another is struck with ahead of it, and a thing at its
/// [`while_free`](GearWorth::while_free) more while that slot is empty. Its
/// own blow, `own_blow`, is given up only when `item` becomes the first
/// blow where it wears none now, since an actor strikes with its own only
/// while it wears no blow. A thing worth only its score wherever it is
/// worn gains its score less what it displaces, so only a game that says
/// more of a thing changes what the weighing reads.
///
/// Tried on a copy by [`Equipment::equip_keeping`], the rule the resolver
/// equips by, so a mind never counts a gain the real equip would refuse.
/// A thing with no score is worth nothing, so a caller answers
/// [`GearWorth::default`].
pub fn gain<I: Copy + Eq>(
    worn: &Equipment<I>,
    item: I,
    shape: &EquipShape,
    stays: impl Fn(I) -> bool,
    worth: impl Fn(I) -> GearWorth,
    own_blow: i32,
) -> Option<i32> {
    let mut after = worn.clone();
    after.equip_keeping(item, shape, stays).ok()?;
    let strikes_with = |worn: &Equipment<I>| worn.worn().map(|(_, thing)| thing).find(|thing| worth(*thing).blow);
    let value = |worn: &Equipment<I>| -> i32 {
        let struck = strikes_with(worn);
        worn.worn()
            .map(|(_, thing)| {
                let of = worth(thing);
                let base = if of.blow && struck != Some(thing) { of.beside } else { of.score };
                base + of.while_free.filter(|(slot, _)| worn.is_free(*slot)).map_or(0, |(_, more)| more)
            })
            .sum()
    };
    let own = match (strikes_with(worn), strikes_with(&after)) {
        (None, Some(blow)) if blow == item => own_blow,
        _ => 0,
    };
    Some(value(&after) - value(worn) - own)
}

/// Whether a thing may be used now: carried (`in_bag`), not known to be
/// empty, and, when it can be worn, worn.
///
/// `known_empty` is what its user knows, not what is true: a thing the
/// player has not learnt is empty is used empty, since a refusal for
/// nothing would tell the player it was. A wearable is used by wearing it,
/// known or not, since where it goes is shown; one used from the bottom of
/// the bag would let a wearer keep one plate on and spend another's charge.
pub fn may_use(in_bag: bool, known_empty: bool, wearable: bool, worn: bool) -> bool {
    in_bag && !known_empty && !(wearable && !worn)
}

/// The sight in the dark a wearer reads now: the best of its `own` and of
/// what it `worn` lends, none while `suppressed` and none when that comes
/// to nothing, since sight of no tiles is no sight.
///
/// Derived from what stands rather than answered as things go on and off,
/// so a thing swapped while the sight was suppressed is read as it stands
/// the pass the suppression ends.
pub fn dark_sight(own: Option<i32>, worn: impl IntoIterator<Item = i32>, suppressed: bool) -> Option<i32> {
    if suppressed {
        return None;
    }
    own.into_iter().chain(worn).max().filter(|tiles| *tiles > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hands_and_fingers() -> (Registry<SlotDef>, SlotId, SlotId, SlotId, SlotId) {
        let r = Registry::from_defs(vec![SlotDef::new("main hand"), SlotDef::new("off hand"), SlotDef::new("left ring"), SlotDef::new("right ring")]).unwrap();
        (r.clone(), r.expect("main hand"), r.expect("off hand"), r.expect("left ring"), r.expect("right ring"))
    }

    #[test]
    fn a_pair_is_found_from_either_of_its_slots_and_a_slot_alone_has_none() {
        let r = Registry::from_defs(vec![SlotDef::new("main hand").paired_with("off hand"), SlotDef::new("off hand"), SlotDef::new("head")]).unwrap();
        let (main, off, head) = (r.expect("main hand"), r.expect("off hand"), r.expect("head"));
        assert_eq!((pair_of(&r, main), pair_of(&r, off), pair_of(&r, head)), (Some(off), Some(main), None));
    }

    #[test]
    fn a_ring_takes_the_free_finger_then_displaces_the_first() {
        let (r, _, _, left, right) = hands_and_fingers();
        let mut eq: Equipment<u32> = Equipment::for_slots(&r);
        let ring = EquipShape::in_any([left, right]);
        assert_eq!(eq.equip(1, &ring), Ok(vec![]));
        assert_eq!(eq.equip(2, &ring), Ok(vec![]));
        assert_eq!(eq.in_slot(left), Some(1));
        assert_eq!(eq.in_slot(right), Some(2));
        assert_eq!(eq.equip(3, &ring), Ok(vec![1]), "no finger free: the first is displaced");
        assert_eq!(eq.in_slot(left), Some(3));
        assert!(!eq.contains(1));
    }

    #[test]
    fn a_two_hander_claims_both_hands_and_a_shield_takes_it_off() {
        let (r, main, off, _, _) = hands_and_fingers();
        let mut eq: Equipment<u32> = Equipment::for_slots(&r);
        let sword = EquipShape::in_slot(main);
        let shield = EquipShape::in_slot(off);
        let greatsword = EquipShape::in_slot(main).and_claims(off);
        eq.equip(1, &sword).unwrap();
        eq.equip(2, &shield).unwrap();
        assert_eq!(eq.equip(3, &greatsword), Ok(vec![1, 2]), "both hands were displaced, in slot order");
        assert_eq!(eq.in_slot(main), Some(3));
        assert_eq!(eq.in_slot(off), Some(3));
        assert_eq!(eq.slot_of(3), Some(main), "the off hand is a claim, not where it lives");
        assert_eq!(eq.worn().collect::<Vec<_>>(), vec![(main, 3)], "worn lists it once");
        assert_eq!(eq.equip(2, &shield), Ok(vec![3]), "a shield displaces the two-hander whole");
        assert!(eq.is_free(main));
        assert_eq!(eq.in_slot(off), Some(2));
    }

    /// What a swap says, without what is worn after it.
    type Said = (SlotId, Vec<(u32, Vec<SlotId>)>, Vec<SlotId>);

    /// A swap as [`Said`].
    fn said(swap: Swap<u32>) -> Said {
        (swap.slot, swap.off, swap.frees)
    }

    /// A thing put on over another says what comes off and from where,
    /// and what is worn once it is on, and changes nothing worn.
    #[test]
    fn a_swap_names_what_comes_off_from_which_slots_and_puts_nothing_on() {
        let (r, main, off, left, right) = hands_and_fingers();
        let mut eq: Equipment<u32> = Equipment::for_slots(&r);
        eq.equip(1, &EquipShape::in_slot(main)).unwrap();
        let before = eq.clone();
        let swap = eq.swap(2, &EquipShape::in_slot(main), |_| false).unwrap();
        let mut after = eq.clone();
        after.equip(2, &EquipShape::in_slot(main)).unwrap();
        assert_eq!(swap.after, after, "what is worn once it is on");
        assert_eq!(said(swap), (main, vec![(1, vec![main])], vec![]));
        assert_eq!(eq, before, "nothing went on");
        let ring = eq.swap(3, &EquipShape::in_any([left, right]), |_| false).unwrap();
        assert_eq!(said(ring), (left, vec![], vec![]), "a free slot, and nothing comes off");
        assert_eq!(eq.swap(4, &EquipShape::in_slot(off), |thing| thing == 1).map(|s| s.off), Ok(vec![]), "the off hand is free");
    }

    /// With both fingers full, a ring takes the finger whose ring may come
    /// off, as wearing it would.
    #[test]
    fn a_swap_with_both_fingers_full_takes_the_finger_wearing_it_would() {
        let (r, _, _, left, right) = hands_and_fingers();
        let mut eq: Equipment<u32> = Equipment::for_slots(&r);
        let ring = EquipShape::in_any([left, right]);
        eq.equip(1, &ring).unwrap();
        eq.equip(2, &ring).unwrap();
        assert_eq!(said(eq.swap(3, &ring, |_| false).unwrap()), (left, vec![(1, vec![left])], vec![]), "the first finger, both free to come off");
        assert_eq!(said(eq.swap(3, &ring, |thing| thing == 1).unwrap()), (right, vec![(2, vec![right])], vec![]), "the other finger, the first ring stuck");
    }

    /// A two-hander takes the second hand from what holds it, and a
    /// one-hander put on over a two-hander frees the hand it does not take.
    #[test]
    fn a_swap_says_the_hand_a_two_hander_takes_and_the_hand_a_one_hander_frees() {
        let (r, main, off, _, _) = hands_and_fingers();
        let mut eq: Equipment<u32> = Equipment::for_slots(&r);
        eq.equip(1, &EquipShape::in_slot(off)).unwrap();
        let bow = EquipShape::in_slot(main).and_claims(off);
        assert_eq!(eq.swap(2, &bow, |_| false).map(said), Ok((main, vec![(1, vec![off])], vec![])), "the bow takes the off hand from 1");

        eq.equip(2, &bow).unwrap();
        let sword = eq.swap(3, &EquipShape::in_slot(main), |_| false).unwrap();
        assert_eq!(said(sword), (main, vec![(2, vec![main])], vec![off]), "the bow comes off whole and the off hand is left empty");
    }

    /// A swap is refused as wearing it would be: nothing comes off that
    /// stays on.
    #[test]
    fn a_swap_is_refused_where_what_holds_the_slot_stays_on() {
        let (r, main, _, _, _) = hands_and_fingers();
        let mut eq: Equipment<u32> = Equipment::for_slots(&r);
        eq.equip(1, &EquipShape::in_slot(main)).unwrap();
        assert_eq!(eq.swap(2, &EquipShape::in_slot(main), |thing| thing == 1).map(said), Err(EquipError::Kept(main)));
    }

    #[test]
    fn unequip_frees_every_claim_and_re_equipping_moves() {
        let (r, main, off, _, _) = hands_and_fingers();
        let mut eq: Equipment<u32> = Equipment::for_slots(&r);
        eq.equip(3, &EquipShape::in_slot(main).and_claims(off)).unwrap();
        assert!(eq.unequip(3));
        assert!(!eq.unequip(3), "already off");
        assert!(eq.is_free(main) && eq.is_free(off));
        eq.equip(1, &EquipShape::in_slot(main)).unwrap();
        assert_eq!(eq.equip(1, &EquipShape::in_slot(off)), Ok(vec![]), "moving an item displaces nothing, least of all itself");
        assert!(eq.is_free(main));
        assert_eq!(eq.in_slot(off), Some(1));
    }

    /// What stays on is never pushed off: a ring goes on the finger whose
    /// ring may come off, a two-hander is refused the hand a shield that
    /// stays on holds, and with nowhere left to go an equip is refused
    /// naming the slot, with nothing moved. A plain equip keeps nothing.
    #[test]
    fn equipping_around_what_stays_on_takes_another_slot_or_is_refused_naming_it() {
        let (r, main, off, left, right) = hands_and_fingers();
        let mut eq: Equipment<u32> = Equipment::for_slots(&r);
        let ring = EquipShape::in_any([left, right]);
        let stays = |item: u32| item == 1 || item == 5;
        eq.equip(1, &ring).unwrap();
        eq.equip(2, &ring).unwrap();
        assert_eq!(eq.equip_keeping(3, &ring, stays), Ok(vec![2]), "the second finger's ring comes off, not the first's");
        assert_eq!((eq.in_slot(left), eq.in_slot(right)), (Some(1), Some(3)));
        assert_eq!(eq.equip_keeping(4, &ring, |i| i == 1 || i == 3), Err(EquipError::Kept(left)), "both fingers held");
        assert_eq!((eq.in_slot(left), eq.in_slot(right)), (Some(1), Some(3)), "and nothing moved");

        eq.equip(4, &EquipShape::in_slot(main)).unwrap();
        eq.equip(5, &EquipShape::in_slot(off)).unwrap();
        let two_hander = EquipShape::in_slot(main).and_claims(off);
        assert_eq!(eq.equip_keeping(6, &two_hander, stays), Err(EquipError::Kept(off)), "the shield keeps its hand");
        assert_eq!((eq.in_slot(main), eq.in_slot(off)), (Some(4), Some(5)), "and the sword is still in the other");
        assert_eq!(eq.equip_keeping(5, &EquipShape::in_slot(off), stays), Ok(vec![]), "putting on what is already on moves nothing off");
        assert_eq!(eq.equip(6, &two_hander), Ok(vec![4, 5]), "a plain equip keeps nothing on");
    }

    #[test]
    fn bad_shapes_are_refused_before_anything_changes() {
        let (r, main, _, _, _) = hands_and_fingers();
        let mut eq: Equipment<u32> = Equipment::for_slots(&r);
        eq.equip(1, &EquipShape::in_slot(main)).unwrap();
        assert_eq!(eq.equip(2, &EquipShape { any_of: vec![], also: vec![] }), Err(EquipError::NoSlot));
        let bogus = SlotId::from_raw(9);
        assert_eq!(eq.equip(2, &EquipShape::in_slot(main).and_claims(bogus)), Err(EquipError::UnknownSlot(bogus)));
        assert_eq!(eq.in_slot(main), Some(1), "the refused equip touched nothing");
    }

    /// A hand slot and a ring slot, items by number, each worth its own number
    /// unless a test says otherwise.
    fn one_hand() -> (EquipShape, Equipment<u32>) {
        let hand = EquipShape::in_slot(SlotId::from_raw(0));
        let mut worn = Equipment::with_slot_count(1);
        worn.equip(1, &hand).unwrap();
        (hand, worn)
    }

    /// GearWorth `score`, with no blow, unless `blow` says it has one.
    fn worth(score: i32, blow: bool) -> GearWorth {
        GearWorth { blow, ..GearWorth::of(score) }
    }

    #[test]
    fn a_better_thing_gains_by_how_much_it_beats_what_it_displaces() {
        let (hand, worn) = one_hand();
        let of = |better: i32| move |i: u32| worth(if i == 1 { 1 } else { better }, false);
        assert_eq!(gain(&worn, 2, &hand, |_| false, of(3), 0), Some(2));
        assert_eq!(gain(&worn, 2, &hand, |_| false, of(0), 0), Some(-1), "a worse thing gains less than nothing");
    }

    #[test]
    fn a_thing_with_no_score_for_what_it_displaces_counts_it_as_worth_nothing() {
        let (hand, worn) = one_hand();
        assert_eq!(gain(&worn, 2, &hand, |_| false, |i| worth(if i == 2 { 3 } else { 0 }, false), 0), Some(3));
    }

    #[test]
    fn a_thing_that_would_push_off_one_that_stays_gains_nothing_to_weigh() {
        let (hand, worn) = one_hand();
        assert_eq!(gain(&worn, 2, &hand, |i| i == 1, |_| worth(1, false), 0), None);
    }

    #[test]
    fn a_thing_for_a_shape_naming_no_slot_gains_nothing_to_weigh() {
        let (_, worn) = one_hand();
        let none = EquipShape { any_of: Vec::new(), also: Vec::new() };
        assert_eq!(gain(&worn, 2, &none, |_| false, |_| worth(1, false), 0), None);
    }

    #[test]
    fn a_blow_taking_the_place_of_the_own_blow_gives_it_up() {
        let (hand, worn) = one_hand();
        // Nothing worn strikes, so the actor strikes with its own; the new
        // thing's blow would replace it.
        let new = |score: i32| move |i: u32| if i == 2 { worth(score, true) } else { worth(0, false) };
        assert_eq!(gain(&worn, 2, &hand, |_| false, new(8), 5), Some(3));
        assert_eq!(gain(&worn, 2, &hand, |_| false, new(3), 5), Some(-2), "so a blow worth three does not beat the own five");
    }

    #[test]
    fn a_blow_gives_up_no_own_blow_when_one_is_worn_already_or_the_thing_has_none() {
        let (hand, worn) = one_hand();
        assert_eq!(gain(&worn, 2, &hand, |_| false, |i| worth(if i == 2 { 8 } else { 0 }, true), 5), Some(8), "already striking with a worn blow");
        assert_eq!(gain(&worn, 2, &hand, |_| false, |i| worth(if i == 2 { 8 } else { 0 }, false), 5), Some(8), "no blow on the new thing");
    }

    #[test]
    fn a_blow_gives_up_the_own_blow_only_by_being_the_first_worn_blow_in_slot_order() {
        let hands = EquipShape::in_any([SlotId::from_raw(0), SlotId::from_raw(1)]);
        let mut worn = Equipment::with_slot_count(2);
        worn.equip(1, &EquipShape::in_slot(SlotId::from_raw(1))).unwrap();
        // The new thing takes the free first slot, ahead of a worn thing with
        // no blow, so it is the first to strike with.
        assert_eq!(gain(&worn, 2, &hands, |_| false, |i| if i == 2 { worth(8, true) } else { worth(0, false) }, 5), Some(3));
        // Behind a worn blow in slot order it never strikes.
        let mut behind = Equipment::with_slot_count(2);
        behind.equip(1, &EquipShape::in_slot(SlotId::from_raw(0))).unwrap();
        assert_eq!(gain(&behind, 2, &hands, |_| false, |i| worth(if i == 2 { 8 } else { 0 }, true), 5), Some(8));
    }

    /// The right hand and the left, a thing for either and one for the
    /// right alone: a sword worth fifty struck with, a dagger worth
    /// twenty-five struck with and two worn behind it, both with blows.
    fn two_hands() -> (EquipShape, EquipShape, impl Fn(u32) -> GearWorth) {
        let (right, left) = (SlotId::from_raw(0), SlotId::from_raw(1));
        let worth = |i: u32| match i {
            1 => worth(50, true),
            2 => GearWorth { beside: 2, ..worth(25, true) },
            _ => worth(0, false),
        };
        (EquipShape::in_slot(right), EquipShape::in_any([right, left]), worth)
    }

    /// A thing with a blow worn behind the one struck with is worth what it
    /// lends there, not its blow: a dagger put in the left hand beside a
    /// sword gains its two, and one put on as the only blow its twenty-five.
    #[test]
    fn a_blow_worn_behind_the_one_struck_with_is_worth_its_worth_beside() {
        let (right, either, worth) = two_hands();
        let mut sword = Equipment::with_slot_count(2);
        sword.equip(1, &right).unwrap();
        assert_eq!(gain(&sword, 2, &either, |_| false, &worth, 0), Some(2), "beside the sword");
        assert_eq!(gain(&Equipment::with_slot_count(2), 2, &either, |_| false, &worth, 0), Some(25), "struck with");
    }

    /// The thing struck with changing changes what the one it displaces as
    /// the first is worth: a sword put in the right hand ahead of a dagger
    /// in the left gains its fifty less the dagger's twenty-five, and the
    /// two the dagger is still worth behind it.
    #[test]
    fn a_blow_struck_with_ahead_of_another_leaves_the_other_its_worth_beside() {
        let (right, _, worth) = two_hands();
        let mut dagger = Equipment::with_slot_count(2);
        dagger.equip(2, &EquipShape::in_slot(SlotId::from_raw(1))).unwrap();
        assert_eq!(gain(&dagger, 1, &right, |_| false, &worth, 0), Some(50 - 25 + 2));
    }

    /// A thing worth more while a slot is empty, a versatile weapon, is
    /// worth that only while the slot is: a dagger put in the hand it
    /// wants free costs it the more, and the weapon put on beside a full
    /// hand gains no more than its own.
    #[test]
    fn a_thing_worth_more_while_a_slot_is_empty_is_worth_it_only_while_it_is() {
        let (right, left) = (SlotId::from_raw(0), SlotId::from_raw(1));
        let worth = |i: u32| match i {
            1 => GearWorth { while_free: Some((left, 10)), ..worth(45, true) },
            2 => GearWorth { beside: 2, ..worth(25, true) },
            3 => worth(5, false),
            _ => worth(0, false),
        };
        let mut longsword = Equipment::with_slot_count(2);
        longsword.equip(1, &EquipShape::in_slot(right)).unwrap();
        assert_eq!(gain(&longsword, 2, &EquipShape::in_any([right, left]), |_| false, worth, 0), Some(2 - 10), "a dagger beside it costs it its both hands");
        let mut shield = Equipment::with_slot_count(2);
        shield.equip(3, &EquipShape::in_slot(left)).unwrap();
        assert_eq!(gain(&shield, 1, &EquipShape::in_slot(right), |_| false, worth, 0), Some(45), "beside a shield, its one hand");
        assert_eq!(gain(&Equipment::with_slot_count(2), 1, &EquipShape::in_slot(right), |_| false, worth, 0), Some(45 + 10), "and with the left free, both");
    }

    #[test]
    fn a_thing_may_be_used_only_from_the_bag_and_unless_known_empty() {
        assert!(may_use(true, false, false, false));
        assert!(!may_use(false, false, false, false), "not carried");
        assert!(!may_use(true, true, false, false), "known to be empty");
    }

    #[test]
    fn a_thing_that_can_be_worn_is_used_only_while_it_is_worn() {
        assert!(!may_use(true, false, true, false));
        assert!(may_use(true, false, true, true));
        assert!(!may_use(true, true, true, true), "worn but known empty");
    }

    #[test]
    fn dark_sight_is_the_best_of_the_own_and_what_is_worn() {
        assert_eq!(dark_sight(Some(2), [5, 3], false), Some(5));
        assert_eq!(dark_sight(Some(7), [5], false), Some(7));
        assert_eq!(dark_sight(None, [4, 5], false), Some(5));
        assert_eq!(dark_sight(Some(2), [], false), Some(2));
    }

    #[test]
    fn dark_sight_is_none_when_suppressed_or_when_it_comes_to_nothing() {
        assert_eq!(dark_sight(Some(2), [5], true), None);
        assert_eq!(dark_sight(None, [], false), None);
        assert_eq!(dark_sight(Some(0), [0], false), None);
        assert_eq!(dark_sight(Some(-1), [], false), None);
    }
}
