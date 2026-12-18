//! The deterministic object-id allocator (HM-110 A2): every pbxproj
//! object id is the BLAKE3 digest of the object's semantic identity
//! (`isa|identity`), truncated to the 24-hex reference format Xcode
//! accepts.
//!
//! Determinism follows from the identity alone: two runs — and two
//! checkouts — derive the same ids for the same model, and an unrelated
//! edit (a new target, a changed setting) never renames an existing
//! object. A collision between two distinct identities refuses typed
//! (`HBR-2504`); the allocator never hands out an id twice.

use std::collections::BTreeMap;

use crate::error::{XcodegenError, XcodegenResult};

/// The object-id allocator for one generated document.
#[derive(Debug, Default)]
pub struct IdAllocator {
    /// id → the semantic identity it was derived from.
    assigned: BTreeMap<String, String>,
}

impl IdAllocator {
    /// An empty allocator.
    #[must_use]
    pub fn new() -> Self {
        IdAllocator {
            assigned: BTreeMap::new(),
        }
    }

    /// Derives the 24-hex id of one object identity, refusing a
    /// collision between distinct identities (`HBR-2504`).
    ///
    /// # Errors
    ///
    /// [`XcodegenError::IdentityCollision`] when two distinct identities
    /// hash to the same id — a generator bug by construction.
    pub fn assign(&mut self, identity: &str) -> XcodegenResult<String> {
        let digest = blake3::hash(identity.as_bytes()).to_hex();
        let id: String = digest.as_str()[..24].to_owned();
        if let Some(existing) = self.assigned.get(&id) {
            if existing != identity {
                return Err(XcodegenError::IdentityCollision {
                    detail: format!("id {id} is claimed by {existing:?} and {identity:?}"),
                });
            }
            return Ok(id);
        }
        self.assigned.insert(id.clone(), identity.to_owned());
        Ok(id)
    }

    /// The identity an id was derived from, when the allocator assigned it.
    #[must_use]
    pub fn identity_of(&self, id: &str) -> Option<&str> {
        self.assigned.get(id).map(String::as_str)
    }

    /// The number of assigned ids.
    #[must_use]
    pub fn len(&self) -> usize {
        self.assigned.len()
    }

    /// Whether no id was assigned.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.assigned.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_deterministic_24_hex_and_identity_backed() {
        let mut allocator = IdAllocator::new();
        let first = allocator.assign("PBXNativeTarget|App").expect("assigns");
        assert_eq!(first.len(), 24);
        assert!(first.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_eq!(
            allocator.assign("PBXNativeTarget|App").expect("idempotent"),
            first,
            "the same identity derives the same id"
        );
        assert_eq!(allocator.identity_of(&first), Some("PBXNativeTarget|App"));
        let second = allocator.assign("PBXNativeTarget|Extra").expect("assigns");
        assert_ne!(first, second, "distinct identities derive distinct ids");
        assert_eq!(allocator.len(), 2);
    }
}
