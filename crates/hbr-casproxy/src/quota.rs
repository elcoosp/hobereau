//! The REAPI server's LRU quota core (HM-100 A2: "LRU eviction keeps
//! total size under the quota and never evicts blobs referenced by a
//! pinned recent `ActionResult`"): a sans-IO recency index and pin window
//! the wire server consults at its admission gate. No wall-clock, no
//! absolute paths — recency is a sequence of operations (C.3: nothing
//! keyed or cached carries wall-clock), and the order is deterministic
//! given the same operation sequence.
//!
//! Restart semantics: an index rebuilt after a server restart treats
//! every blob it has not yet seen as the least-recently-used (aged) —
//! eviction stays correct, just conservative about what it touches
//! first.

use std::collections::VecDeque;

/// The byte-budget the REAPI server enforces over its content store
/// (HM-100 A2). `max_bytes` is the hard ceiling on the live total of the
/// content blobs; a put that cannot fit under the ceiling after LRU
/// eviction is refused (`HBR-2004`, the registered quota refusal). A
/// `max_bytes` of `0` means unlimited — the default spawn's behavior,
/// preserved bit-for-bit.
///
/// `pin_window` is the number of most-recent `ActionResult`s whose
/// referenced blobs are protected from eviction ("a pinned recent
/// `ActionResult`"). A result that ages out of the window stops protecting
/// its blobs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReapiQuota {
    /// The hard byte ceiling on the content store. `0` = unlimited.
    pub max_bytes: u64,
    /// How many most-recent action results pin their referenced blobs.
    pub pin_window: usize,
}

impl ReapiQuota {
    /// An unlimited quota (the default spawn: no admission gate runs).
    #[must_use]
    pub const fn unlimited() -> Self {
        Self {
            max_bytes: 0,
            pin_window: Self::DEFAULT_PIN_WINDOW,
        }
    }

    /// A quota with the given byte ceiling (the default pin window).
    #[must_use]
    pub const fn bytes(max_bytes: u64) -> Self {
        Self {
            max_bytes,
            pin_window: Self::DEFAULT_PIN_WINDOW,
        }
    }

    /// The default pin window (`8` most-recent results): wide enough that
    /// a normal client's in-flight results stay protected, small enough
    /// that the protection set stays bounded.
    pub const DEFAULT_PIN_WINDOW: usize = 8;

    /// Sets the pin window (how many most-recent results pin their blobs).
    #[must_use]
    pub const fn with_pin_window(mut self, pin_window: usize) -> Self {
        self.pin_window = pin_window;
        self
    }

    /// `true` when the quota is unlimited (no admission gate runs).
    #[must_use]
    pub const fn is_unlimited(&self) -> bool {
        self.max_bytes == 0
    }
}

impl Default for ReapiQuota {
    fn default() -> Self {
        Self::unlimited()
    }
}

/// The report of one eviction pass (the admission gate's witness).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EvictionReport {
    /// Blobs removed by the pass.
    pub evicted_blobs: usize,
    /// Their total size in bytes.
    pub evicted_bytes: u64,
}

/// The sans-IO recency index over content blobs: an operation-ordered
/// deque of digest hexes, the front being the least-recently-used end the
/// eviction consults. `touch` marks use, `record_aged` seeds unseen blobs
/// at the oldest end (the restart semantics), and the index never holds a
/// wall-clock value.
#[derive(Debug, Default)]
pub struct LruIndex {
    order: VecDeque<String>,
}

impl LruIndex {
    /// Marks `hex` used: moves it to the most-recent end (appends when
    /// unknown). One operation, one position.
    pub fn touch(&mut self, hex: &str) {
        self.forget(hex);
        self.order.push_back(hex.to_owned());
    }

    /// Seeds an unseen blob at the least-recent end (the restart
    /// semantics: a blob the server has not touched this run ages first).
    /// Known blobs keep their position.
    pub fn record_aged(&mut self, hex: &str) {
        if !self.order.iter().any(|known| known == hex) {
            self.order.push_front(hex.to_owned());
        }
    }

    /// Drops `hex` from the index (after an eviction or an external
    /// removal).
    pub fn forget(&mut self, hex: &str) {
        self.order.retain(|known| known != hex);
    }

    /// The least-recently-used digest still indexed, if any.
    #[must_use]
    pub fn oldest(&self) -> Option<&str> {
        self.order.front().map(String::as_str)
    }

    /// How many digests the index tracks.
    #[must_use]
    pub fn len(&self) -> usize {
        self.order.len()
    }

    /// Whether the index tracks nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }
}

/// The pin window over recent `ActionResult`s: the union of the digests
/// referenced by the `window` most-recent results is the protected set
/// ("never evicts blobs referenced by a pinned recent `ActionResult`").
/// Recording beyond the window drops the oldest result — and its
/// protection.
#[derive(Debug, Default)]
pub struct PinWindow {
    window: usize,
    pinned: VecDeque<(String, Vec<String>)>,
}

impl PinWindow {
    /// A window over the given number of most-recent results. A window of
    /// `0` protects nothing.
    #[must_use]
    pub fn new(window: usize) -> Self {
        Self {
            window,
            pinned: VecDeque::new(),
        }
    }

    /// Records one result's referenced blob digests as the most-recent
    /// pin. A key recorded again moves to the most-recent end with its
    /// new reference set (an updated result re-pins itself).
    pub fn record(&mut self, key: &str, blobs: Vec<String>) {
        self.pinned.retain(|(known, _)| known != key);
        self.pinned.push_back((key.to_owned(), blobs));
        while self.pinned.len() > self.window {
            self.pinned.pop_front();
        }
    }

    /// Whether any pinned recent result references `hex`.
    #[must_use]
    pub fn protects(&self, hex: &str) -> bool {
        self.pinned
            .iter()
            .any(|(_, blobs)| blobs.iter().any(|blob| blob == hex))
    }

    /// How many results the window currently holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.pinned.len()
    }

    /// Whether the window holds no results.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.pinned.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The recency order is the operation order: touch moves to the
    /// most-recent end, and the eviction consults the front.
    #[test]
    fn recency_is_the_operation_order() {
        let mut index = LruIndex::default();
        index.touch("aa");
        index.touch("bb");
        index.touch("cc");
        assert_eq!(index.oldest(), Some("aa"), "the first put ages first");
        index.touch("aa");
        assert_eq!(index.oldest(), Some("bb"), "the touch moved aa to the back");
        index.forget("bb");
        assert_eq!(index.oldest(), Some("cc"));
    }

    /// Unseen blobs age at the front (the restart semantics) without
    /// disturbing known positions.
    #[test]
    fn unseen_blobs_aged_first() {
        let mut index = LruIndex::default();
        index.touch("bb");
        index.record_aged("aa");
        assert_eq!(index.oldest(), Some("aa"), "the unseen blob ages first");
        index.record_aged("bb");
        assert_eq!(
            index.oldest(),
            Some("aa"),
            "a known blob keeps its position"
        );
    }

    /// The pin window protects exactly the union of the held results'
    /// references, and the oldest result drops out beyond the window.
    #[test]
    fn the_pin_window_protects_the_recent_union() {
        let mut pins = PinWindow::new(2);
        pins.record("r1", vec!["aa".to_owned()]);
        pins.record("r2", vec!["bb".to_owned(), "cc".to_owned()]);
        assert!(pins.protects("aa"));
        assert!(pins.protects("bb"));
        assert_eq!(pins.len(), 2);
        pins.record("r3", vec!["dd".to_owned()]);
        assert_eq!(pins.len(), 2, "the window holds the two most recent");
        assert!(
            !pins.protects("aa"),
            "r1 aged out of the window: its blob is evictable again"
        );
        assert!(pins.protects("dd"));
    }

    /// A re-recorded key moves to the most-recent end with its new
    /// reference set (an updated result re-pins itself).
    #[test]
    fn re_recording_moves_the_key_to_the_recent_end() {
        let mut pins = PinWindow::new(2);
        pins.record("r1", vec!["aa".to_owned()]);
        pins.record("r2", vec!["bb".to_owned()]);
        pins.record("r1", vec!["ee".to_owned()]);
        assert!(pins.protects("ee"), "the new reference set is the pin");
        assert!(!pins.protects("aa"), "the old reference set is dropped");
        assert_eq!(pins.len(), 2, "the key moved, nothing was duplicated");
    }

    /// The quota defaults: unlimited ceiling, the documented pin window.
    #[test]
    fn the_quota_defaults_are_documented() {
        assert!(ReapiQuota::unlimited().is_unlimited());
        let bounded = ReapiQuota::bytes(4096);
        assert_eq!(bounded.max_bytes, 4096);
        assert_eq!(bounded.pin_window, ReapiQuota::DEFAULT_PIN_WINDOW);
        assert_eq!(bounded.with_pin_window(3).pin_window, 3);
    }
}
