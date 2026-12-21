//! HM-129 pin suite, slice c (the autoscaler): the pool's scaling
//! decisions are a PURE function over the queue depth and the pool
//! state, unit-tested against golden decisions — the fixed scenario
//! table below. The vocabulary is the farm's own: the queue keys on the
//! `hbr.toolchain-fingerprint` property the client lowers (HM-99 A2),
//! the pool keys on what the enrolled worker agents (slice a) really
//! advertise.

use std::collections::BTreeMap;

use hbr_remote::autoscaler::{PoolState, QueueDepth, Scale, ScalePolicy, decide};
use hbr_remote::exec::PROPERTY_TOOLCHAIN_FINGERPRINT;
use hbr_remote::worker::WorkerAgent;
use hbr_toolchain::Fingerprints;

/// HM-129 A3, quoted verbatim:
/// "Autoscaler decisions are a unit-tested pure function over simulated
/// load (golden decisions)."
const PIN_A3: &str = "Autoscaler decisions are a unit-tested pure \
function over simulated load (golden decisions).";

/// The golden policy the table rides: one worker drains one waiting
/// action, the warm floor is one worker per serving fingerprint, the
/// ceiling is eight.
fn golden_policy() -> ScalePolicy {
    ScalePolicy::new(1, 1, 8).expect("the golden policy is valid")
}

/// The golden decision table: one row per simulated load shape, the
/// expected verdict fixed. This is the A3 evidence — the pure function
/// must reproduce every row, every run.
#[test]
fn the_decisions_match_the_golden_table() {
    println!("pin: {PIN_A3}");
    let policy = golden_policy();
    let queue_of = |waiting: u64, fingerprint: &str| {
        let mut map = BTreeMap::new();
        let _ = map.insert(String::from(fingerprint), waiting);
        QueueDepth { waiting: map }
    };
    let pool_of = |workers: u64, fingerprint: &str| {
        let mut map = BTreeMap::new();
        let _ = map.insert(String::from(fingerprint), workers);
        PoolState { workers: map }
    };

    // (waiting, workers) -> verdict, one golden per load shape.
    let goldens: &[(u64, u64, Scale)] = &[
        // The cold start: work arrives, no worker exists yet.
        (4, 0, Scale::Out { count: 4 }),
        // The farm at capacity: the pool already matches the need.
        (3, 3, Scale::Hold),
        // A burst: five waiting, two enrolled — grow by the delta.
        (5, 2, Scale::Out { count: 3 }),
        // The idle pool: the queue drained, the workers shrink toward
        // the warm floor (5 -> 1).
        (0, 5, Scale::In { count: 4 }),
        // The floor holds: a serving fingerprint never shrinks below it.
        (0, 1, Scale::Hold),
        // The ceiling holds: demand far past the cap grows no further.
        (100, 8, Scale::Hold),
        // The ramp toward the ceiling: 8 waiting, 8-cap.
        (8, 6, Scale::Out { count: 2 }),
        // Shrink stops at the floor: 1 waiting, 6 enrolled, target 1.
        (1, 6, Scale::In { count: 5 }),
    ];
    for &(waiting, workers, expected) in goldens {
        let decision = decide(
            &queue_of(waiting, "golden-tc"),
            &pool_of(workers, "golden-tc"),
            &policy,
        );
        assert_eq!(
            decision.len(),
            1,
            "one fingerprint, one decision ({waiting}, {workers})"
        );
        let decision = &decision[0];
        assert_eq!(decision.fingerprint, "golden-tc");
        assert_eq!(decision.waiting, waiting, "the golden names its input");
        assert_eq!(decision.workers, workers, "the golden names its input");
        assert_eq!(
            decision.scale, expected,
            "the golden verdict for waiting={waiting} workers={workers}"
        );
    }
}

/// The decision is PURE: the same load, decided twice, yields the same
/// verdicts — and two fingerprints are decided independently, sorted by
/// fingerprint, each speaking its own golden.
#[test]
fn the_function_is_pure_and_per_fingerprint() {
    let policy = golden_policy();
    let mut waiting = BTreeMap::new();
    let _ = waiting.insert(String::from("tc-b"), 2);
    let _ = waiting.insert(String::from("tc-a"), 1);
    let mut workers = BTreeMap::new();
    let _ = workers.insert(String::from("tc-b"), 0);
    let _ = workers.insert(String::from("tc-a"), 3);
    let queue = QueueDepth { waiting };
    let pool = PoolState { workers };

    let first = decide(&queue, &pool, &policy);
    let second = decide(&queue, &pool, &policy);
    assert_eq!(first, second, "the same load decides identically");

    assert_eq!(
        first
            .iter()
            .map(|d| d.fingerprint.as_str())
            .collect::<Vec<_>>(),
        ["tc-a", "tc-b"],
        "the verdicts are sorted by fingerprint"
    );
    // tc-a: 1 waiting over 3 workers -> shrink to the floor (1): In 2.
    assert_eq!(first[0].scale, Scale::In { count: 2 });
    // tc-b: 2 waiting, no worker -> Out 2 (the cold start).
    assert_eq!(first[1].scale, Scale::Out { count: 2 });

    // The verdicts ride the same wire constants the actions require:
    // building the inputs through the REAL platform-property lists and
    // the REAL enrolled agents lands on the same goldens.
    let agents = [
        WorkerAgent::from_fingerprints(Fingerprints {
            toolchain: String::from("tc-a"),
            sdk: None,
        }),
        WorkerAgent::from_fingerprints(Fingerprints {
            toolchain: String::from("tc-a"),
            sdk: None,
        }),
        WorkerAgent::from_fingerprints(Fingerprints {
            toolchain: String::from("tc-a"),
            sdk: None,
        }),
        WorkerAgent::from_fingerprints(Fingerprints {
            toolchain: String::from("tc-b"),
            sdk: None,
        }),
    ];
    let counted_pool = PoolState::of_advertisements(agents.iter());
    let actions: Vec<Vec<(String, String)>> = vec![
        vec![(
            PROPERTY_TOOLCHAIN_FINGERPRINT.to_owned(),
            String::from("tc-a"),
        )],
        vec![(
            PROPERTY_TOOLCHAIN_FINGERPRINT.to_owned(),
            String::from("tc-b"),
        )],
        vec![(
            PROPERTY_TOOLCHAIN_FINGERPRINT.to_owned(),
            String::from("tc-b"),
        )],
    ];
    let depth = QueueDepth::of_platform_properties(actions.iter().map(Vec::as_slice));
    let counted = decide(&depth, &counted_pool, &policy);
    assert_eq!(
        counted_pool.workers.get("tc-a").copied(),
        Some(3),
        "the pool counts the enrolled agents"
    );
    assert_eq!(counted[0].waiting, 1, "the queue counts tc-a's one action");
    // tc-a: 1 waiting, 3 workers, floor 1 -> In 2 (the same golden as
    // the table row above).
    assert_eq!(counted[0].scale, Scale::In { count: 2 });
    // tc-b: 2 waiting over 1 worker -> Out 1 (need 2, enrolled 1).
    assert_eq!(counted[1].scale, Scale::Out { count: 1 });
}

/// The edge shapes: an empty farm and an empty queue decide nothing,
/// an invalid policy is refused at construction, and the ceiling
/// interacts with the floor honestly (floor <= ceiling enforced).
#[test]
fn the_edge_shapes_stay_deterministic() {
    let policy = golden_policy();
    let idle = decide(&QueueDepth::default(), &PoolState::default(), &policy);
    assert!(
        idle.is_empty(),
        "an idle farm (no fingerprints on either side) decides nothing"
    );

    // A fingerprint with workers but no waiting work shrinks to the
    // floor; a fingerprint with waiting work but no worker grows from
    // zero — the two cold/warm halves of the same contract.
    let mut pool_map = BTreeMap::new();
    let _ = pool_map.insert(String::from("idle-tc"), 2);
    let verdict = decide(
        &QueueDepth::default(),
        &PoolState { workers: pool_map },
        &policy,
    );
    assert_eq!(verdict.len(), 1);
    assert_eq!(verdict[0].scale, Scale::In { count: 1 }, "2 -> floor 1");

    assert!(
        ScalePolicy::new(0, 1, 4).is_none() && ScalePolicy::new(1, 9, 4).is_none(),
        "the zero-capacity and inverted-range policies refuse"
    );
}
