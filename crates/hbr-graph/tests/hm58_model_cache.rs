//! HM-58 A3 acceptance pin (T2). The pin is quoted verbatim in a comment
//! above the test that encodes it (ROADMAP section C.5 / ARCHITECTURE
//! testing tiers). The lowered-model cache is exercised over the real
//! `hbr_graph::model_cache` types — the key is the project file digests and
//! the settings digest the lowered artifact depends on, nothing else.

use hbr_graph::model_cache::{CacheVerdict, LoweredModelCache, ProjectDigests};

// A3: "The lowered-model cache is invalidated by exactly the project files
// and settings it depends on."
#[test]
fn a3_lowered_model_cache_invalidated_by_exactly_its_deps() {
    let mut cache: LoweredModelCache<String> = LoweredModelCache::new();
    let key = ProjectDigests::from_pairs([("Package.swift", "abc"), ("project.pbxproj", "def")]);
    cache.insert(
        key.clone(),
        "settings-v1".to_owned(),
        "lowered-model".to_owned(),
    );

    // Same key + settings -> hit (no re-parse of pbxproj/Package.swift).
    assert!(
        matches!(cache.consult(&key, "settings-v1"), CacheVerdict::Hit(_)),
        "an unchanged key + settings is a hit"
    );

    // A dependent project file changed -> miss (re-parse).
    let changed_file =
        ProjectDigests::from_pairs([("Package.swift", "CHANGED"), ("project.pbxproj", "def")]);
    assert!(
        matches!(
            cache.consult(&changed_file, "settings-v1"),
            CacheVerdict::Miss
        ),
        "a changed dependent project file busts the cache"
    );

    // The settings changed -> miss (re-lower under the new settings).
    assert!(
        matches!(cache.consult(&key, "settings-v2"), CacheVerdict::Miss),
        "a changed settings digest busts the cache"
    );

    // A file NOT in the key never busts: a source file `Sources/Foo.swift`
    // changed, but it is not a dependent project file, so the caller
    // consults with the SAME key (the project digests are unchanged) ->
    // hit. The cache is invalidated by exactly its deps, never a file
    // outside them.
    assert!(
        matches!(cache.consult(&key, "settings-v1"), CacheVerdict::Hit(_)),
        "a non-dependent file does not bust the cache"
    );

    // A dependent file removed (the key shrinks) -> miss.
    let shrunk = ProjectDigests::from_pairs([("Package.swift", "abc")]);
    assert!(
        matches!(cache.consult(&shrunk, "settings-v1"), CacheVerdict::Miss),
        "a removed dependent file busts the cache"
    );
}

/// A3 corollary: re-inserting after a miss makes the next consult a hit
/// (the cache recovers — a miss is not a permanent eviction).
#[test]
fn a3_cache_recovers_after_a_miss() {
    let mut cache: LoweredModelCache<u32> = LoweredModelCache::new();
    let key = ProjectDigests::from_pairs([("hobereau.toml", "x")]);
    cache.insert(key.clone(), "s".to_owned(), 42_u32);
    assert!(matches!(cache.consult(&key, "s"), CacheVerdict::Hit(42)));
    let changed = ProjectDigests::from_pairs([("hobereau.toml", "y")]);
    assert!(matches!(cache.consult(&changed, "s"), CacheVerdict::Miss));
    // Re-lower under the new key and insert: the next consult hits.
    cache.insert(changed.clone(), "s".to_owned(), 7_u32);
    assert!(matches!(cache.consult(&changed, "s"), CacheVerdict::Hit(7)));
}
