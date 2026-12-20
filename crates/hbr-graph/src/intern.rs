//! The interned id table the scheduler's hot path runs on (HM-122 A3):
//! the graph's action ids intern once into dense `u32` slots and every
//! per-action loop structure (the ready queue, the planning arena, the
//! settled/completed/dynamic slots) indexes by slot instead of cloning
//! the id text. The bench (`benches/scale.rs`) shows the allocation
//! drop the pin claims.
//!
//! The static ids intern in LEXICOGRAPHIC order, so slot order is id
//! order: the HM-13 deterministic tie-break ("smallest action id first")
//! compares the `u32` rank directly and stays byte-identical with the
//! string ordering. Dynamically expanded actions (HM-41) intern at run
//! time after the static range; their tie key packs the static rank the
//! id text would sort at with a global arrival serial — deterministic
//! (the same seed and graph reproduce the same admission order), with
//! one documented nuance: two newcomers from different expansion batches
//! whose texts sort at the same static rank admit in arrival order, not
//! string order (the batches' relative order is itself deterministic).

use std::collections::HashMap;

use crate::action::{Action, ActionId};
use std::sync::Arc;

/// The interned id table: dense `u32` slots for the graph's action ids.
/// Static slots intern in lexicographic order; dynamically expanded
/// actions append after them at run time.
#[derive(Debug, Default)]
pub struct IdTable {
    /// The static ids in lexicographic order (`ids[i]` has slot `i`).
    /// Static lookups binary-search this list — no string-keyed map (the
    /// cold `intern` path is O(log n) against a sorted slice).
    ids: Vec<ActionId>,
    /// The run-time newcomers in arrival order (their slots start at
    /// `ids.len()`); the tiny newcomer map serves their lookups.
    newcomers: Vec<ActionId>,
    /// The static rank each newcomer sorts at (parallel to
    /// `newcomers`).
    newcomer_ranks: Vec<u32>,
    /// The newcomer text-to-slot map (small: newcomers arrive only
    /// through HM-41 expansion batches).
    newcomer_lookup: HashMap<String, u32>,
}

/// A dynamically expanded action admitted into the table: its slot, the
/// tie rank its text sorts at among the static ids, and the global
/// arrival serial (the tie key's low word).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Newcomer {
    /// The newcomer's slot (beyond the static range).
    pub slot: u32,
    /// The static rank the newcomer's text sorts at (its tie key's high
    /// word).
    pub rank: u32,
    /// The global arrival serial (its tie key's low word; every
    /// newcomer carries a distinct one).
    pub serial: u32,
}

impl IdTable {
    /// Interns the graph's actions: the static ids, sorted
    /// lexicographically.
    #[must_use]
    pub fn of_actions(actions: &[Arc<dyn Action>]) -> Self {
        let mut ids: Vec<ActionId> = actions.iter().map(|action| action.id()).collect();
        ids.sort();
        IdTable {
            ids,
            newcomers: Vec::new(),
            newcomer_ranks: Vec::new(),
            newcomer_lookup: HashMap::new(),
        }
    }

    /// The number of static slots.
    #[must_use]
    pub fn static_len(&self) -> usize {
        self.ids.len()
    }

    /// The slot of a static id; `None` when the id is not part of the
    /// graph (a record naming an action this graph lost, for example).
    #[must_use]
    pub fn intern(&self, id: &ActionId) -> Option<u32> {
        self.intern_text(id.as_str())
    }

    /// The slot of any interned id (static or newcomer); a text that is
    /// not interned returns `None` — the caller decides the policy.
    ///
    /// # Panics
    ///
    /// Panics when the lookup exceeds `u32` — unreachable at any
    /// realistic graph size (a construction invariant of the HM-122
    /// arena).
    #[must_use]
    pub fn intern_text(&self, text: &str) -> Option<u32> {
        let position = self.ids.partition_point(|id| id.as_str() < text);
        if position < self.ids.len() && self.ids[position].as_str() == text {
            return Some(u32::try_from(position).expect("slot counts fit u32"));
        }
        self.newcomer_lookup.get(text).copied()
    }

    /// Interns one dynamically expanded action: appends it after the
    /// static range and returns its slot, tie rank and arrival serial. A
    /// newcomer whose text is already interned returns the existing
    /// slot — the batch validation (HM-41 A1) refuses duplicate ids
    /// before this runs.
    ///
    /// # Panics
    ///
    /// Panics when the table exceeds `u32` slots — unreachable at any
    /// realistic graph size (a construction invariant of the HM-122
    /// arena).
    pub fn admit_newcomer(&mut self, id: &ActionId) -> Newcomer {
        if let Some(slot) = self.intern(id) {
            return Newcomer {
                slot,
                rank: slot,
                serial: u32::MAX,
            };
        }
        let rank = self.rank_of(id.as_str());
        let slot =
            u32::try_from(self.ids.len() + self.newcomers.len()).expect("slot counts fit u32");
        let serial = u32::try_from(self.newcomers.len()).expect("slot counts fit u32");
        self.newcomer_lookup.insert(id.as_str().to_owned(), slot);
        self.newcomers.push(id.clone());
        self.newcomer_ranks.push(rank);
        Newcomer { slot, rank, serial }
    }

    /// The static rank the given text sorts at among the static ids
    /// (its binary search insert position).
    ///
    /// # Panics
    ///
    /// Panics when the rank exceeds `u32` — unreachable at any realistic
    /// graph size (a construction invariant of the HM-122 arena).
    #[must_use]
    pub fn rank_of(&self, text: &str) -> u32 {
        u32::try_from(self.ids.partition_point(|id| id.as_str() < text))
            .expect("slot counts fit u32")
    }

    /// The packed tie key of a slot (HM-122 A3): static slots carry their
    /// lexicographic rank with the sentinel low word; dynamic newcomers
    /// carry their sort rank in the high word and their global arrival
    /// serial in the low word. The ready queue compares these keys
    /// directly — slot order is id order.
    ///
    /// # Panics
    ///
    /// Panics when `slot` is out of range.
    #[must_use]
    pub fn tie_key_for(&self, slot: u32) -> u64 {
        let index = slot as usize;
        if index < self.ids.len() {
            (u64::from(slot) << 32) | u64::from(u32::MAX)
        } else {
            let newcomer_index = index - self.ids.len();
            (u64::from(self.newcomer_ranks[newcomer_index]) << 32)
                | u64::from(u32::try_from(newcomer_index).expect("slot counts fit u32"))
        }
    }

    /// The id text of a slot (static or newcomer).
    ///
    /// # Panics
    ///
    /// Panics when `slot` is out of range — only slots the table
    /// interned can reach the run loop.
    #[must_use]
    pub fn text(&self, slot: u32) -> &str {
        let index = slot as usize;
        if index < self.ids.len() {
            self.ids[index].as_str()
        } else {
            self.newcomers[index - self.ids.len()].as_str()
        }
    }

    /// The [`ActionId`] of a slot (a clone; the cold emission paths use
    /// this, the hot loop never does).
    ///
    /// # Panics
    ///
    /// Panics when `slot` is out of range.
    #[must_use]
    pub fn action_id(&self, slot: u32) -> ActionId {
        ActionId::new(self.text(slot)).expect("interned slots are non-empty")
    }

    /// The static actions in slot order (the sorted view of the graph the
    /// arena indexes into).
    #[must_use]
    pub fn static_ids(&self) -> &[ActionId] {
        &self.ids
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::action::ActionId;

    /// A helper building the table over plain ids (the test peer of
    /// `of_actions`, which needs real actions).
    fn table(ids: &[&str]) -> IdTable {
        let mut ids: Vec<ActionId> = ids
            .iter()
            .map(|text| ActionId::new(*text).expect("test ids are non-empty"))
            .collect();
        ids.sort();
        IdTable {
            ids,
            newcomers: Vec::new(),
            newcomer_ranks: Vec::new(),
            newcomer_lookup: HashMap::new(),
        }
    }

    /// Static slots intern in lexicographic order: slot order is id
    /// order, so the u32 tie-break stays the string tie-break.
    #[test]
    fn static_slots_are_lexicographic() {
        let ids = table(&["swiftc:b", "swiftc:a", "swiftc:c"]);
        assert_eq!(ids.static_len(), 3);
        assert_eq!(ids.text(0), "swiftc:a");
        assert_eq!(ids.text(1), "swiftc:b");
        assert_eq!(ids.text(2), "swiftc:c");
        assert_eq!(ids.intern_text("swiftc:b"), Some(1));
    }

    /// Newcomers intern beyond the static range; their rank is the
    /// static position their text sorts at.
    #[test]
    fn newcomers_append_with_sort_rank() {
        let mut ids = table(&["a", "c"]);
        let first = ids.admit_newcomer(&ActionId::new("b").expect("non-empty"));
        assert_eq!(first.slot, 2);
        assert_eq!(first.rank, 1);
        assert_eq!(ids.text(2), "b");
        let second = ids.admit_newcomer(&ActionId::new("d").expect("non-empty"));
        assert_eq!(second.slot, 3);
        assert_eq!(second.rank, 2);
    }

    /// An unknown text is `None`, never a guessed slot.
    #[test]
    fn unknown_text_interns_to_none() {
        let ids = table(&["a"]);
        assert_eq!(ids.intern_text("ghost"), None);
    }
}
