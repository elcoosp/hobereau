//! Deterministic sharding (HM-92 A2): a test run splits across N shards
//! by the content hash of each test's id — the same id set and plan
//! always produce the same assignment on every host, and the union of
//! the shards is the full set with no overlap (the pin's property). The
//! hash is BLAKE3, the workspace's digest domain (P1: nothing
//! wall-clock, path or host keyed enters the bucket decision). The
//! selected ids ride the existing selection lane ([`crate::select`] —
//! `OnlyTestIdentifiers` on the xcodebuild lane), so sharding composes
//! with `-only-testing`/`-skip-testing` instead of inventing a second
//! selection surface.

use blake3::Hasher;

use crate::error::{TestError, TestResult};

/// One shard of a run: index `shard` of `of` (0-based, `shard < of`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShardPlan {
    /// This shard's index (0-based).
    pub shard: u32,
    /// The total shard count.
    pub of: u32,
}

impl ShardPlan {
    /// Plans a shard, refusing the invalid plans typed.
    ///
    /// # Errors
    ///
    /// [`TestError::ShardPlanInvalid`] when `of` is zero or `shard` is
    /// outside the plan (`shard >= of`).
    pub fn new(shard: u32, of: u32) -> TestResult<Self> {
        if of == 0 {
            return Err(TestError::ShardPlanInvalid {
                detail: "zero shards is not a plan (of must be >= 1)".to_owned(),
            });
        }
        if shard >= of {
            return Err(TestError::ShardPlanInvalid {
                detail: format!("shard {shard} is outside the {of}-shard plan (0..{of})"),
            });
        }
        Ok(Self { shard, of })
    }

    /// The bucket this plan assigns a test id to: the first 8 bytes of
    /// the id's BLAKE3 digest as a little-endian u64, modulo the shard
    /// count. Deterministic across hosts and runs (content-derived, no
    /// wall-clock, no path, no map iteration order).
    #[must_use]
    pub fn bucket(&self, test_id: &str) -> u32 {
        let mut hasher = Hasher::new();
        hasher.update(test_id.as_bytes());
        let digest = hasher.finalize();
        let mut bytes = [0u8; 8];
        bytes.copy_from_slice(&digest.as_bytes()[..8]);
        let word = u64::from_le_bytes(bytes);
        u32::try_from(word % u64::from(self.of)).unwrap_or(0)
    }

    /// The ids this plan selects: every id whose bucket is this shard's
    /// index, in the caller's order (stable — the assignment never
    /// reorders).
    #[must_use]
    pub fn select<'a>(&self, test_ids: impl IntoIterator<Item = &'a str>) -> Vec<String> {
        test_ids
            .into_iter()
            .filter(|test_id| self.bucket(test_id) == self.shard)
            .map(str::to_owned)
            .collect()
    }
}

/// The shard argv for one planned shard on the delegation lane: the
/// shard's selected ids spell the existing `-only-testing` selection
/// (the delegation consumes the shard as an ordinary selection — no new
/// flag surface). A shard whose hash bucket selected nothing spells the
/// documented skip-target form `-skip-testing:<blueprint>` — an empty
/// argv would mean "run everything", which is the one thing a shard
/// must never mean.
///
/// # Errors
///
/// [`TestError::SelectionConflict`] when the shard's ids cannot form a
/// selection (the shard lane reuses the selection contract).
pub fn shard_argv(
    plan: &ShardPlan,
    test_ids: &[String],
    blueprint_name: &str,
) -> TestResult<Vec<String>> {
    let selected = plan.select(test_ids.iter().map(String::as_str));
    if selected.is_empty() {
        return Ok(vec![format!("-skip-testing:{blueprint_name}")]);
    }
    // The selection lane scopes each identifier to the blueprint (the
    // documented `Target/Class[/method]` argv form) — the caller's ids
    // are the lane's bare identifiers.
    let selection = crate::select::Selection::from_cli(&selected, &[])?;
    Ok(crate::select::selection_argv(&selection, blueprint_name))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic id set: 512 ids derived from the workspace's digest
    /// domain (content-derived, no wall-clock) so the property set is
    /// stable across runs without a random generator.
    fn property_ids() -> Vec<String> {
        (0..512)
            .map(|index| format!("Module.Suite/test{index}()/Suite.swift:{}:1", index + 1))
            .collect()
    }

    #[test]
    fn invalid_plans_refuse_typed() {
        let zero = ShardPlan::new(0, 0).expect_err("zero shards refuse");
        assert_eq!(zero.diagnostic().code().raw(), 1712, "HBR-1712");
        let outside = ShardPlan::new(3, 3).expect_err("an outside index refuses");
        assert_eq!(outside.diagnostic().code().raw(), 1712, "HBR-1712");
        let valid = ShardPlan::new(2, 3).expect("2 of 3 is valid");
        assert_eq!(valid.of, 3);
    }

    /// **A2** "Sharding is deterministic: the union of shards equals the
    /// full set with no overlap (property test)." (T1: the property
    /// holds for every shard count 1..=8 over the 512-id set; the
    /// assignment is stable across repeated calls.)
    #[test]
    fn a2_t1_shard_property_union_equals_full_set_no_overlap() {
        let ids = property_ids();
        for of in 1u32..=8u32 {
            let mut union: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
            let mut assigned_count = 0usize;
            for shard in 0..of {
                let plan = ShardPlan::new(shard, of).expect("the plan validates");
                let selected = plan.select(ids.iter().map(String::as_str));
                assigned_count += selected.len();
                for test_id in &selected {
                    assert!(
                        union.insert(test_id.clone()),
                        "shard {shard} of {of} double-assigns {test_id} (overlap)"
                    );
                }
            }
            assert_eq!(
                assigned_count,
                ids.len(),
                "shard count {of}: the union of shards equals the full set"
            );
            let id_set: std::collections::BTreeSet<String> = ids.iter().cloned().collect();
            assert_eq!(union, id_set, "shard count {of}: no id lost or added");
        }
    }

    /// **A2** "Sharding is deterministic: …" (T1, determinism half): the
    /// same plan over the same set always assigns identically, and a
    /// shard's selection is a subset of the set (nothing invented).
    #[test]
    fn a2_t1_shard_assignment_is_stable_across_calls() {
        let ids = property_ids();
        let plan = ShardPlan::new(1, 4).expect("1 of 4 is valid");
        let first = plan.select(ids.iter().map(String::as_str));
        let second = plan.select(ids.iter().map(String::as_str));
        assert_eq!(first, second, "the assignment is content-derived");
        assert!(
            first.iter().all(|test_id| ids.contains(test_id)),
            "the shard invents nothing"
        );
        // And the bucket decision itself is a pure function of the id.
        assert_eq!(
            plan.bucket("Module.Suite/test1()/Suite.swift:2:1"),
            plan.bucket("Module.Suite/test1()/Suite.swift:2:1")
        );
    }

    /// The shard selection spells the existing `-only-testing` argv (the
    /// shard rides the selection lane, no new surface).
    #[test]
    fn shard_argv_rides_the_selection_lane() {
        let ids = vec![
            "Module.Suite/test1()/Suite.swift:2:1".to_owned(),
            "Module.Suite/test2()/Suite.swift:3:1".to_owned(),
        ];
        let plan = ShardPlan::new(0, 1).expect("0 of 1 selects everything");
        let argv = shard_argv(&plan, &ids, "CartTests").expect("the selection forms");
        assert!(
            argv.iter()
                .all(|element| element.starts_with("-only-testing:CartTests/")),
            "the documented spelling, scoped to the blueprint: {argv:?}"
        );
    }
}
