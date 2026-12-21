//! The autoscaler policy (HM-129 slice c, A3): the pool's scaling
//! decisions as a PURE function over the queue depth and the pool state
//! — no clocks, no I/O, no hidden state, so every decision is
//! reproducible and every load shape unit-testable against its golden.
//!
//! The vocabulary is the build farm's own: the queue depth keys on the
//! toolchain fingerprint each waiting action REQUIRES (the platform
//! properties the client side lowers — HM-99 A2's wire constants), and
//! the pool state keys on the fingerprint each enrolled worker
//! ADVERTISES ([`WorkerAgent::advertises`], slice a). One contract by
//! construction: the autoscaler can only speak fingerprints real workers
//! really advertise.
//!
//! The policy (one number per fingerprint, deterministic): a fingerprint
//! needs `ceil(waiting / capacity_per_worker)` workers; the target pool
//! is that need raised to the warm floor ([`ScalePolicy::min_pool`]) and
//! capped at the ceiling ([`ScalePolicy::max_pool`]); the decision is
//! the signed delta from the enrolled count — [`Scale::Out`], [`Scale::In`]
//! or [`Scale::Hold`]. Fingerprints present on neither side produce no
//! decision: an idle farm scales nothing.

use std::collections::BTreeMap;

use crate::exec::PROPERTY_TOOLCHAIN_FINGERPRINT;
use crate::worker::WorkerAgent;

/// The scaling verdict for one fingerprint: grow by `count` workers,
/// shrink by `count`, or hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scale {
    /// Enroll `count` more workers of this fingerprint.
    Out {
        /// How many workers to add.
        count: u64,
    },
    /// Retire `count` workers of this fingerprint (never below the
    /// policy floor — the arithmetic already clamps the target).
    In {
        /// How many workers to retire.
        count: u64,
    },
    /// The enrolled count already matches the target.
    Hold,
}

/// One fingerprint's decision: the inputs it was computed from (the
/// golden's evidence) and the verdict.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScaleDecision {
    /// The toolchain fingerprint the decision speaks.
    pub fingerprint: String,
    /// The actions waiting on this fingerprint.
    pub waiting: u64,
    /// The workers enrolled with this fingerprint.
    pub workers: u64,
    /// The verdict.
    pub scale: Scale,
}

/// The scaling policy: one worker drains `capacity_per_worker` waiting
/// actions concurrently; the pool per fingerprint stays between the warm
/// floor and the ceiling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScalePolicy {
    /// The concurrent actions one worker drains from the queue.
    pub capacity_per_worker: u64,
    /// The warm floor: workers a serving fingerprint keeps even when
    /// idle.
    pub min_pool: u64,
    /// The ceiling: the farm never grows a fingerprint past it.
    pub max_pool: u64,
}

impl ScalePolicy {
    /// Validates the policy: a worker must drain at least one action and
    /// the floor cannot exceed the ceiling. `None` is an invalid policy
    /// — the autoscaler refuses to guess what an inconsistent policy
    /// means.
    #[must_use]
    pub fn new(capacity_per_worker: u64, min_pool: u64, max_pool: u64) -> Option<Self> {
        (capacity_per_worker > 0 && min_pool <= max_pool).then_some(Self {
            capacity_per_worker,
            min_pool,
            max_pool,
        })
    }
}

/// The queue depth: waiting actions keyed by the toolchain fingerprint
/// each REQUIRES (the `hbr.toolchain-fingerprint` platform property the
/// client lowers; actions naming no fingerprint are scheduler property
/// and run anywhere — they key no pool).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QueueDepth {
    /// Waiting actions per required toolchain fingerprint.
    pub waiting: BTreeMap<String, u64>,
}

impl QueueDepth {
    /// Counts the queue from the actions' platform property lists (the
    /// same lists [`WorkerAgent::accept`] gates — one vocabulary).
    #[must_use]
    pub fn of_platform_properties<'a>(
        actions: impl IntoIterator<Item = &'a [(String, String)]>,
    ) -> Self {
        let mut waiting = BTreeMap::new();
        for properties in actions {
            if let Some((_, fingerprint)) = properties
                .iter()
                .find(|(name, _)| name == PROPERTY_TOOLCHAIN_FINGERPRINT)
            {
                let _ = waiting
                    .entry(fingerprint.clone())
                    .and_modify(|depth| *depth += 1)
                    .or_insert(1);
            }
        }
        Self { waiting }
    }
}

/// The pool state: enrolled workers keyed by the fingerprint each
/// ADVERTISES (the enrolled [`WorkerAgent`]s, slice a — the autoscaler
/// counts the farm as it is probed, never as it is configured).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PoolState {
    /// Enrolled workers per advertised toolchain fingerprint.
    pub workers: BTreeMap<String, u64>,
}

impl PoolState {
    /// Counts the pool from the enrolled agents' fingerprints.
    #[must_use]
    pub fn of_advertisements<'a>(agents: impl IntoIterator<Item = &'a WorkerAgent>) -> Self {
        let mut workers = BTreeMap::new();
        for agent in agents {
            let _ = workers
                .entry(agent.fingerprints().toolchain.clone())
                .and_modify(|count| *count += 1)
                .or_insert(1);
        }
        Self { workers }
    }
}

/// The A3 decision: one deterministic verdict per fingerprint present on
/// either side (queue or pool), sorted by fingerprint (the canonical
/// order every other module speaks). The target is the need
/// (`waiting / capacity`, rounded up) raised to the floor and capped at
/// the ceiling; the verdict is the signed delta from the enrolled count.
#[must_use]
pub fn decide(queue: &QueueDepth, pool: &PoolState, policy: &ScalePolicy) -> Vec<ScaleDecision> {
    let mut fingerprints: Vec<&String> = queue.waiting.keys().chain(pool.workers.keys()).collect();
    fingerprints.sort();
    fingerprints.dedup();
    fingerprints
        .into_iter()
        .map(|fingerprint| {
            let waiting = queue.waiting.get(fingerprint).copied().unwrap_or(0);
            let workers = pool.workers.get(fingerprint).copied().unwrap_or(0);
            let need = waiting.div_ceil(policy.capacity_per_worker);
            let target = need.max(policy.min_pool).min(policy.max_pool);
            let scale = match i64::try_from(target).unwrap_or(i64::MAX)
                - i64::try_from(workers).unwrap_or(i64::MAX)
            {
                delta if delta > 0 => Scale::Out {
                    count: delta.unsigned_abs(),
                },
                delta if delta < 0 => Scale::In {
                    count: delta.unsigned_abs(),
                },
                _ => Scale::Hold,
            };
            ScaleDecision {
                fingerprint: fingerprint.clone(),
                waiting,
                workers,
                scale,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// T1 (pure logic): an invalid policy refuses — zero capacity and an
    /// inverted floor both return `None` (the autoscaler never guesses).
    #[test]
    fn an_invalid_policy_refuses() {
        assert!(ScalePolicy::new(0, 1, 4).is_none(), "zero capacity refuses");
        assert!(
            ScalePolicy::new(1, 5, 4).is_none(),
            "floor above ceiling refuses"
        );
        assert!(ScalePolicy::new(2, 1, 4).is_some(), "a sane policy builds");
    }

    /// T1 (pure logic): the counters speak one vocabulary — only the
    /// fingerprint properties count, and the pool counts what the agents
    /// really advertise.
    #[test]
    fn the_counters_key_on_the_fingerprint_properties() {
        let fingerprints = |toolchain: &str| hbr_toolchain::Fingerprints {
            toolchain: toolchain.to_owned(),
            sdk: None,
        };
        let depth = QueueDepth::of_platform_properties([
            [
                (String::from("OSFamily"), String::from("darwin")),
                (
                    PROPERTY_TOOLCHAIN_FINGERPRINT.to_owned(),
                    String::from("tc-a"),
                ),
            ]
            .as_slice(),
            [(
                PROPERTY_TOOLCHAIN_FINGERPRINT.to_owned(),
                String::from("tc-a"),
            )]
            .as_slice(),
            [(
                crate::exec::PROPERTY_SDK_FINGERPRINT.to_owned(),
                String::from("sdk-x"),
            )]
            .as_slice(),
        ]);
        assert_eq!(
            depth.waiting.get("tc-a").copied(),
            Some(2),
            "two actions require tc-a"
        );
        assert!(
            !depth.waiting.contains_key("sdk-x"),
            "an sdk requirement is not a queue key"
        );

        let pool = PoolState::of_advertisements([
            &WorkerAgent::from_fingerprints(fingerprints("tc-a")),
            &WorkerAgent::from_fingerprints(fingerprints("tc-a")),
            &WorkerAgent::from_fingerprints(fingerprints("tc-b")),
        ]);
        assert_eq!(pool.workers.get("tc-a").copied(), Some(2));
        assert_eq!(pool.workers.get("tc-b").copied(), Some(1));
    }
}
