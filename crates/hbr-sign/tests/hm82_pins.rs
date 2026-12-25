//! The HM-82 pin suite (`hbr-sign` deep signing of bundles). The A1 and
//! A3 pins ride the real bundle trees: hand-built fixture apps with a
//! nested versioned framework, a bare dylib and an extension bundle,
//! sealed through the real ad-hoc signer. The A4 T3 clause runs on macOS
//! CI only (`corpus`, cfg'd out — never a session gate).

use std::path::{Path, PathBuf};

use hbr_events::{BuildId, Event, Journal, JournalReader};
// The trait rides only the A4 corpus-gated T3 clause (cfg'd out on the
// featureless G7 1.90 check — the session-126 handoff micro-debt).
#[cfg(feature = "corpus")]
use hbr_exec::ToolDriver as _;
use hbr_sign::{
    ADHOC_IDENTITY_TAG, ComponentKind, DeepComponent, DeepSealCache, DeepSealOptions, SealOutcome,
    deep_reseal, discover_components, sign_action_key, signing_order,
};

mod common;

/// The fixed profile bytes the embedded-copy pin rides (a recorded
/// HM-81 profile payload is the T3 lane; the copy pin only needs
/// deterministic bytes).
const EMBEDDED_PROFILE: &[u8] = b"fixture mobileprovision payload for the deep seal\n";

/// The Mach-O filetype of a fixture binary: an executable or a dylib.
const MH_EXECUTE: u32 = 2;
const MH_DYLIB: u32 = 6;

/// The signed-image fixture: a lean arm64 Mach-O with `__TEXT` and
/// `__LINKEDIT` segments (the shape `codesign --verify --strict` accepts),
/// carrying `payload` as its `__LINKEDIT` content. The seal inserts
/// `LC_CODE_SIGNATURE` and resizes `__LINKEDIT` (the HM-78 re-append
/// path).
fn sealed_image_with(filetype: u32, payload: &[u8]) -> Vec<u8> {
    const SEGMENT_SIZE: u32 = 72;
    const PAGE: usize = 4096;
    const SIGNATURE_SPACE: u32 = 4096;
    let payload_len = payload.len();
    let dataoff = PAGE + payload_len;
    let total_len = dataoff + SIGNATURE_SPACE as usize;
    let linkedit_filesize = (payload_len + SIGNATURE_SPACE as usize) as u64;
    let vmsize = usize::try_from(linkedit_filesize)
        .expect("the fixture linkedit fits usize")
        .div_ceil(0x4000)
        * 0x4000;
    let mut out = Vec::with_capacity(total_len);
    out.extend_from_slice(&0xFEED_FACF_u32.to_le_bytes()); // MH_MAGIC_64
    out.extend_from_slice(&0x0100_000C_u32.to_le_bytes()); // arm64
    out.extend_from_slice(&0_u32.to_le_bytes()); // cpusubtype
    out.extend_from_slice(&filetype.to_le_bytes());
    out.extend_from_slice(&3_u32.to_le_bytes()); // ncmds
    out.extend_from_slice(&(SEGMENT_SIZE * 2 + 16).to_le_bytes()); // sizeofcmds
    out.extend_from_slice(&0_u32.to_le_bytes()); // flags
    out.extend_from_slice(&0_u32.to_le_bytes()); // reserved
    // LC_SEGMENT_64 __TEXT: the header page
    out.extend_from_slice(&0x19_u32.to_le_bytes());
    out.extend_from_slice(&SEGMENT_SIZE.to_le_bytes());
    push_segment_name(&mut out, "__TEXT");
    out.extend_from_slice(&0_u64.to_le_bytes()); // vmaddr
    out.extend_from_slice(&(PAGE as u64).to_le_bytes()); // vmsize
    out.extend_from_slice(&0_u64.to_le_bytes()); // fileoff
    out.extend_from_slice(&(PAGE as u64).to_le_bytes()); // filesize
    out.extend_from_slice(&5_u32.to_le_bytes()); // maxprot R|X
    out.extend_from_slice(&5_u32.to_le_bytes()); // initprot R|X
    out.extend_from_slice(&0_u32.to_le_bytes()); // nsects
    out.extend_from_slice(&0_u32.to_le_bytes()); // flags
    // LC_SEGMENT_64 __LINKEDIT: the payload and the signature reservation
    out.extend_from_slice(&0x19_u32.to_le_bytes());
    out.extend_from_slice(&SEGMENT_SIZE.to_le_bytes());
    push_segment_name(&mut out, "__LINKEDIT");
    out.extend_from_slice(&(PAGE as u64).to_le_bytes()); // vmaddr
    out.extend_from_slice(&u64::try_from(vmsize).expect("vmsize").to_le_bytes());
    out.extend_from_slice(&(PAGE as u64).to_le_bytes()); // fileoff
    out.extend_from_slice(&linkedit_filesize.to_le_bytes()); // filesize
    out.extend_from_slice(&1_u32.to_le_bytes()); // maxprot R
    out.extend_from_slice(&1_u32.to_le_bytes()); // initprot R
    out.extend_from_slice(&0_u32.to_le_bytes()); // nsects
    out.extend_from_slice(&0_u32.to_le_bytes()); // flags
    // LC_CODE_SIGNATURE: the reserved blob region
    out.extend_from_slice(&0x1D_u32.to_le_bytes());
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(
        &u32::try_from(dataoff)
            .expect("fixture code region fits u32")
            .to_le_bytes(),
    );
    out.extend_from_slice(&SIGNATURE_SPACE.to_le_bytes());
    out.resize(PAGE, 0); // header page padding
    out.extend_from_slice(payload);
    out.resize(total_len, 0);
    out
}

/// Pushes a 16-byte NUL-padded segment name.
fn push_segment_name(out: &mut Vec<u8>, name: &str) {
    let mut bytes = [0_u8; 16];
    bytes[..name.len()].copy_from_slice(name.as_bytes());
    out.extend_from_slice(&bytes);
}

/// Marks a fixture binary executable (the `codesign` expectations of a
/// bundle executable).
fn mark_executable(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mut permissions = std::fs::metadata(path).expect("meta").permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(path, permissions).expect("chmod");
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// The canonical plist XML subset the assembly writes.
fn info_plist_xml(identifier: &str, executable: &str) -> Vec<u8> {
    format!(
        "<?xml version=\"1.0\"?>\n<plist><dict>\
         <key>CFBundleIdentifier</key><string>{identifier}</string>\
         <key>CFBundleExecutable</key><string>{executable}</string>\
         </dict></plist>\n"
    )
    .into_bytes()
}

/// A sealed-input fixture executable image.
fn sealed_image(text: &[u8]) -> Vec<u8> {
    sealed_image_with(MH_EXECUTE, text)
}

/// A sealed-input fixture dylib image.
fn sealed_dylib_image(text: &[u8]) -> Vec<u8> {
    sealed_image_with(MH_DYLIB, text)
}

/// Builds the deep-sign fixture: an app with a nested versioned
/// framework (`FruitKit.framework` carrying an inner
/// `InnerKit.framework`), a bare dylib and an extension bundle. Returns
/// the app directory.
fn build_deep_fixture(root: &Path) -> PathBuf {
    let app = root.join("Deep.app");
    let contents = app.join("Contents");
    std::fs::create_dir_all(contents.join("MacOS")).expect("app MacOS dir");
    std::fs::create_dir_all(contents.join("Resources")).expect("app Resources dir");
    std::fs::write(
        contents.join("Info.plist"),
        info_plist_xml("dev.elcoosp.deep", "DeepApp"),
    )
    .expect("app Info.plist written");
    std::fs::write(
        contents.join("MacOS/DeepApp"),
        sealed_image(b"deep app __TEXT"),
    )
    .expect("app exe written");
    mark_executable(&contents.join("MacOS/DeepApp"));
    std::fs::write(contents.join("Resources/carrot.txt"), b"carrot\n")
        .expect("app resource written");

    // The nested versioned framework, with its own nested framework.
    let fruitkit = contents.join("Frameworks/FruitKit.framework");
    let fruitkit_a = fruitkit.join("Versions/A");
    std::fs::create_dir_all(fruitkit_a.join("Resources")).expect("framework dirs");
    std::fs::write(
        fruitkit_a.join("FruitKit"),
        sealed_dylib_image(b"fruitkit __TEXT"),
    )
    .expect("framework binary written");
    mark_executable(&fruitkit_a.join("FruitKit"));
    std::fs::write(
        fruitkit_a.join("Resources/Info.plist"),
        info_plist_xml("dev.elcoosp.fruitkit", "FruitKit"),
    )
    .expect("framework Info.plist written");
    std::fs::write(fruitkit_a.join("Resources/asset.car"), b"car asset\n")
        .expect("framework resource written");
    let inner = fruitkit_a.join("Frameworks/InnerKit.framework");
    let inner_a = inner.join("Versions/A");
    std::fs::create_dir_all(inner_a.join("Resources")).expect("inner framework dirs");
    std::fs::write(
        inner_a.join("InnerKit"),
        sealed_dylib_image(b"innerkit __TEXT"),
    )
    .expect("inner framework binary written");
    mark_executable(&inner_a.join("InnerKit"));
    std::fs::write(
        inner_a.join("Resources/Info.plist"),
        info_plist_xml("dev.elcoosp.innerkit", "InnerKit"),
    )
    .expect("inner framework Info.plist written");
    std::fs::write(inner_a.join("Resources/leaf.bin"), b"leaf\n")
        .expect("inner framework resource written");
    // The versioned symlink web (recorded by the walk, never followed).
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("A", fruitkit.join("Versions/Current"))
            .expect("Versions/Current link");
        std::os::unix::fs::symlink("Versions/Current/FruitKit", fruitkit.join("FruitKit"))
            .expect("binary link");
        std::os::unix::fs::symlink("Versions/Current/Resources", fruitkit.join("Resources"))
            .expect("resources link");
        std::os::unix::fs::symlink("A", inner.join("Versions/Current")).expect("inner link");
    }

    // The bare dylib.
    std::fs::write(
        contents.join("Frameworks/libpeel.dylib"),
        sealed_dylib_image(b"peel dylib __TEXT"),
    )
    .expect("dylib written");
    mark_executable(&contents.join("Frameworks/libpeel.dylib"));

    // The extension bundle (Contents layout).
    let widget = contents.join("PlugIns/Widget.appex");
    std::fs::create_dir_all(widget.join("Contents/MacOS")).expect("appex dirs");
    std::fs::create_dir_all(widget.join("Contents/Resources")).expect("appex resources");
    std::fs::write(
        widget.join("Contents/Info.plist"),
        info_plist_xml("dev.elcoosp.widget", "Widget"),
    )
    .expect("appex Info.plist written");
    std::fs::write(
        widget.join("Contents/MacOS/Widget"),
        sealed_image(b"widget __TEXT"),
    )
    .expect("appex exe written");
    mark_executable(&widget.join("Contents/MacOS/Widget"));
    std::fs::write(widget.join("Contents/Resources/badge.png"), b"badge\n")
        .expect("appex resource written");

    app
}

/// The expected inside-out component order (A1): the nested framework
/// first, then its parent framework, the dylib, the appex, the app last.
fn expected_order_rels() -> &'static [&'static str] {
    &[
        "Contents/Frameworks/FruitKit.framework/Versions/A/Frameworks/InnerKit.framework",
        "Contents/Frameworks/FruitKit.framework",
        "Contents/Frameworks/libpeel.dylib",
        "Contents/PlugIns/Widget.appex",
        "",
    ]
}

/// **A1** "Signing order is dependencies-first and deterministic (graph
/// test)." (T2): the discovered graph orders children before parents,
/// siblings by path, and the app last; re-discovering yields the same
/// order.
#[test]
fn a1_t2_signing_order_is_dependencies_first_and_deterministic() {
    let root = common::scratch("hm82-a1");
    let app = build_deep_fixture(&root);
    let components = discover_components(&app).expect("the components discover");
    let first = signing_order(&components);
    let rels: Vec<&str> = first.iter().map(|c| c.rel.as_str()).collect();
    assert_eq!(rels, expected_order_rels(), "the order is inside-out");
    let kinds: Vec<ComponentKind> = first.iter().map(|c| c.kind).collect();
    assert_eq!(
        kinds,
        vec![
            ComponentKind::Framework,
            ComponentKind::Framework,
            ComponentKind::Dylib,
            ComponentKind::AppExtension,
            ComponentKind::App,
        ],
        "the kinds classify"
    );
    let second = signing_order(&discover_components(&app).expect("rediscover"));
    assert_eq!(
        first, second,
        "the order is deterministic over re-discovery"
    );
}

/// **A3** "Changing one resource re-signs only the owning bundle chain
/// (journal proof)." (T2): the first run seals every component; after
/// mutating one resource inside `FruitKit.framework`, the second run's
/// journal shows `CacheHit` for the unrelated components and the nested
/// framework, and `ActionEnd` exactly for `FruitKit.framework` and the
/// app — the owning chain.
#[test]
fn a3_t2_changing_one_resource_re_signs_only_the_owning_bundle_chain_journal_proof() {
    let root = common::scratch("hm82-a3");
    let app = build_deep_fixture(&root);
    let cache_dir = root.join("cache");
    let mut cache = DeepSealCache::default();

    let first_journal = Journal::open(&cache_dir, &BuildId::parse("hm82-run-1").expect("build id"))
        .expect("the first journal opens");
    let first = deep_reseal(
        &app,
        &mut cache,
        DeepSealOptions {
            journal: Some(&first_journal),
            ..DeepSealOptions::default()
        },
    )
    .expect("the first deep seal");
    first_journal.close().expect("the first journal closes");
    assert!(
        first
            .components
            .iter()
            .all(|seal| seal.outcome == SealOutcome::Resealed),
        "the first run seals every component"
    );

    // The one-resource mutation: a file inside FruitKit's Resources.
    let mutated = app.join("Contents/Frameworks/FruitKit.framework/Versions/A/Resources/asset.car");
    std::fs::write(&mutated, b"car asset v2\n").expect("the resource mutated");

    let second_journal =
        Journal::open(&cache_dir, &BuildId::parse("hm82-run-2").expect("build id"))
            .expect("the second journal opens");
    let second = deep_reseal(
        &app,
        &mut cache,
        DeepSealOptions {
            journal: Some(&second_journal),
            ..DeepSealOptions::default()
        },
    )
    .expect("the second deep seal");
    let journal_path = second_journal.path().to_path_buf();
    second_journal.close().expect("the second journal closes");

    let resealed: Vec<&str> = second
        .components
        .iter()
        .filter(|seal| seal.outcome == SealOutcome::Resealed)
        .map(|seal| seal.rel.as_str())
        .collect();
    assert_eq!(
        resealed,
        vec!["Contents/Frameworks/FruitKit.framework", "",],
        "only the owning chain re-seals"
    );

    // The journal proof: the recorded events match the outcomes.
    let entries = JournalReader::read_all(&journal_path).expect("the journal replays");
    let hit_ids: Vec<&str> = entries
        .iter()
        .filter_map(|entry| match &entry.event {
            Event::CacheHit { action_id, .. } => Some(action_id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        hit_ids,
        vec![
            "Contents/Frameworks/FruitKit.framework/Versions/A/Frameworks/InnerKit.framework",
            "Contents/Frameworks/libpeel.dylib",
            "Contents/PlugIns/Widget.appex",
        ],
        "the journal records every cache hit"
    );
    let ended_ids: Vec<&str> = entries
        .iter()
        .filter_map(|entry| match &entry.event {
            Event::ActionEnd { action_id, .. } => Some(action_id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        ended_ids,
        vec!["Contents/Frameworks/FruitKit.framework", ""],
        "the journal records exactly the owning chain's re-seals"
    );
}

/// **A3** (T2, the idempotence half): with no change at all, the second
/// run hits the cache for every component and rewrites nothing — the
/// sealed executable bytes are byte-identical.
#[test]
fn a3_t2_the_cache_prevents_reseal_without_a_change() {
    let root = common::scratch("hm82-a3-idem");
    let app = build_deep_fixture(&root);
    let mut cache = DeepSealCache::default();
    let options = DeepSealOptions::default();
    deep_reseal(&app, &mut cache, options).expect("the first deep seal");
    let exe_before =
        std::fs::read(app.join("Contents/Frameworks/FruitKit.framework/Versions/A/FruitKit"))
            .expect("sealed framework binary read");
    let second = deep_reseal(&app, &mut cache, options).expect("the second deep seal");
    assert!(
        second
            .components
            .iter()
            .all(|seal| seal.outcome == SealOutcome::CacheHit),
        "the unchanged tree hits every cache entry"
    );
    let exe_after =
        std::fs::read(app.join("Contents/Frameworks/FruitKit.framework/Versions/A/FruitKit"))
            .expect("sealed framework binary read");
    assert_eq!(exe_before, exe_after, "the sealed bytes are untouched");
}

/// **A2** (T2 half) "`CodeResources` rules and hashes match `codesign`'s for
/// fixture bundles (oracle golden)." — the deterministic rendering half:
/// the deep seal writes each component's `CodeResources` (framework
/// resources keyed by their framework-root-relative paths, the symlink
/// web excluded, the nested `files2` entries present) byte-identically
/// across identical trees; the codesign-match half rides the recorded
/// oracle on the macOS lane. The app's `CodeResources` is golden-pinned.
#[test]
fn a2_t2_the_nested_code_resources_render_deterministically() {
    let root_a = common::scratch("hm82-a2-a");
    let root_b = common::scratch("hm82-a2-b");
    let app_a = build_deep_fixture(&root_a);
    let app_b = build_deep_fixture(&root_b);
    deep_reseal(
        &app_a,
        &mut DeepSealCache::default(),
        DeepSealOptions::default(),
    )
    .expect("the first tree seals");
    deep_reseal(
        &app_b,
        &mut DeepSealCache::default(),
        DeepSealOptions::default(),
    )
    .expect("the second tree seals");

    let fruitkit_a = app_a.join("Contents/Frameworks/FruitKit.framework");
    let fruitkit_b = app_b.join("Contents/Frameworks/FruitKit.framework");
    let code_resources_a =
        std::fs::read_to_string(fruitkit_a.join("Versions/A/_CodeSignature/CodeResources"))
            .expect("the framework CodeResources reads");
    let code_resources_b =
        std::fs::read_to_string(fruitkit_b.join("Versions/A/_CodeSignature/CodeResources"))
            .expect("the framework CodeResources reads");
    assert_eq!(
        code_resources_a, code_resources_b,
        "identical trees render identical framework CodeResources"
    );
    assert!(
        code_resources_a.contains("asset.car"),
        "the framework resources hash by their framework-root-relative paths"
    );
    assert!(
        !code_resources_a.contains("_CodeSignature"),
        "the signature directory never hashes"
    );
    assert!(
        code_resources_a.contains("InnerKit.framework"),
        "the nested framework's files ride the parent's CodeResources"
    );

    let app_xml = std::fs::read_to_string(app_a.join("Contents/_CodeSignature/CodeResources"))
        .expect("the app CodeResources reads");
    let golden_path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/goldens/hm82_deep_code_resources.xml"
    );
    if std::env::var("HBR_UPDATE_GOLDENS").as_deref() == Ok("1") {
        std::fs::write(golden_path, &app_xml).expect("the golden updates");
    }
    let golden = std::fs::read_to_string(golden_path).expect("the deep golden is present");
    assert_eq!(app_xml, golden, "the app CodeResources matches the golden");
}

/// Canonicalises a `CodeResources` XML text: every line is trimmed and
/// concatenated, and the whitespace real `codesign` puts inside
/// multi-line `<data>` elements is removed. Both producers then render
/// the same tag sequence for equal content.
fn canonical_code_resources(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut in_data = false;
    let mut data = String::new();
    for line in xml.lines() {
        let trimmed = line.trim();
        if in_data {
            if trimmed == "</data>" {
                in_data = false;
                out.push_str("<data>");
                out.push_str(&data);
                out.push_str("</data>");
                data.clear();
            } else {
                data.push_str(trimmed);
            }
        } else if trimmed == "<data>" {
            in_data = true;
            data.clear();
        } else if !trimmed.is_empty() {
            out.push_str(trimmed);
        }
    }
    out
}

/// Replaces every nested-code `<cdhash>`/`<requirement>` pair in the
/// canonical manifest with a fixed placeholder after checking the pair
/// is self-consistent (`requirement == cdhash H"<hex of cdhash>"`): the
/// `CDHash` itself is a digest of the component's own signature, which
/// differs by signer by design.
fn mask_nested_cdhashes(canonical: &str, label: &str) -> String {
    let mut out = String::with_capacity(canonical.len());
    let mut rest = canonical;
    let marker = "<key>cdhash</key><data>";
    while let Some(at) = rest.find(marker) {
        out.push_str(&rest[..at]);
        let after = &rest[at + marker.len()..];
        let data_end = after.find("</data>").expect("cdhash data closes");
        let cdhash_b64 = &after[..data_end];
        let after_data = &after[data_end + "</data>".len()..];
        let req_marker = "<key>requirement</key><string>cdhash H\"";
        let req = after_data
            .strip_prefix(req_marker)
            .expect("cdhash is followed by its requirement");
        let req_end = req.find('"').expect("requirement hex closes");
        let hex = &req[..req_end];
        let bytes: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("hex pair"))
            .collect();
        assert_eq!(
            cdhash_b64,
            hbr_sign::code_resources::base64_standard(&bytes),
            "{label}: the requirement encodes its own cdhash"
        );
        out.push_str(
            "<key>cdhash</key><data>CDHASH</data><key>requirement</key><string>REQ</string>",
        );
        rest = &req[req_end + "\"</string>".len()..];
    }
    out.push_str(rest);
    out
}

/// Compares one rendered `CodeResources` against the recorded `codesign`
/// oracle: the canonical manifests (both rule sets, the legacy `files`
/// dict, the `files2` content hashes and the nested-code entry keys and
/// self-consistent requirements) must be identical.
fn assert_code_resources_match_oracle(ours: &str, oracle: &str, label: &str) {
    let ours = mask_nested_cdhashes(&canonical_code_resources(ours), label);
    let oracle = mask_nested_cdhashes(&canonical_code_resources(oracle), label);
    assert_eq!(
        ours, oracle,
        "{label}: the CodeResources rules and hashes match the codesign oracle"
    );
}

/// The recorded `codesign` oracle for the fixture app's manifest.
const ORACLE_APP: &str = include_str!("goldens/hm82_codesign_oracle_app.xml");
/// The recorded `codesign` oracle for the fixture framework's manifest.
const ORACLE_FRUITKIT: &str = include_str!("goldens/hm82_codesign_oracle_fruitkit.xml");
/// The recorded `codesign` oracle for the inner framework's manifest.
const ORACLE_INNERKIT: &str = include_str!("goldens/hm82_codesign_oracle_innerkit.xml");
/// The recorded `codesign` oracle for the fixture appex's manifest.
const ORACLE_WIDGET: &str = include_str!("goldens/hm82_codesign_oracle_widget.xml");

/// **A2** "`CodeResources` rules and hashes match `codesign`'s for
/// fixture bundles (oracle golden)." (T2): the recorded `codesign`
/// manifests for the fixture app and each nested component — the
/// oracle fixtures `tests/goldens/hm82_codesign_oracle_*.xml` —
/// match the deep seal's own manifests: identical `rules`/`rules2`,
/// identical resource SHA-1/SHA-256 hashes, and nested-code entries
/// keyed identically with self-consistent requirements.
#[test]
fn a2_t2_code_resources_rules_and_hashes_match_codesign_oracle() {
    let root = common::scratch("hm82-a2-oracle");
    let app = build_deep_fixture(&root);
    deep_reseal(
        &app,
        &mut DeepSealCache::default(),
        DeepSealOptions::default(),
    )
    .expect("the deep seal");
    let app_xml = std::fs::read_to_string(app.join("Contents/_CodeSignature/CodeResources"))
        .expect("the app CodeResources reads");
    assert_code_resources_match_oracle(&app_xml, ORACLE_APP, "app");

    let fruitkit = app.join("Contents/Frameworks/FruitKit.framework");
    let fruitkit_xml =
        std::fs::read_to_string(fruitkit.join("Versions/A/_CodeSignature/CodeResources"))
            .expect("the framework CodeResources reads");
    assert_code_resources_match_oracle(&fruitkit_xml, ORACLE_FRUITKIT, "FruitKit.framework");

    let inner = fruitkit.join("Versions/A/Frameworks/InnerKit.framework");
    let inner_xml = std::fs::read_to_string(inner.join("Versions/A/_CodeSignature/CodeResources"))
        .expect("the inner framework CodeResources reads");
    assert_code_resources_match_oracle(&inner_xml, ORACLE_INNERKIT, "InnerKit.framework");

    let widget = app.join("Contents/PlugIns/Widget.appex");
    let widget_xml = std::fs::read_to_string(widget.join("Contents/_CodeSignature/CodeResources"))
        .expect("the appex CodeResources reads");
    assert_code_resources_match_oracle(&widget_xml, ORACLE_WIDGET, "Widget.appex");
}

/// The embedded-profile copy: the profile lands at
/// `Contents/embedded.mobileprovision` before the app seals, and the
/// app's `CodeResources` covers it (a plain resource, like real
/// codesign's copy).
#[test]
fn the_embedded_profile_copy_is_hashed_into_the_code_resources() {
    let root = common::scratch("hm82-embedded");
    let app = build_deep_fixture(&root);
    let mut cache = DeepSealCache::default();
    deep_reseal(
        &app,
        &mut cache,
        DeepSealOptions {
            embedded_profile: Some(EMBEDDED_PROFILE),
            ..DeepSealOptions::default()
        },
    )
    .expect("the deep seal with the profile copy");
    let copied = std::fs::read(app.join("Contents/embedded.mobileprovision"))
        .expect("the profile copy reads");
    assert_eq!(copied, EMBEDDED_PROFILE, "the copy is byte-faithful");
    let app_xml = std::fs::read_to_string(app.join("Contents/_CodeSignature/CodeResources"))
        .expect("the app CodeResources reads");
    assert!(
        app_xml.contains("embedded.mobileprovision"),
        "the copy is hashed by the app's CodeResources"
    );
}

/// The action-key shape rides the A.6 contract: `hbr:v1:sign:<blake3>`,
/// stable for a fixed input digest + identity, and distinct across
/// identities (a re-sign under a different identity never hits the old
/// entry).
#[test]
fn the_sign_action_key_hashes_digest_and_identity() {
    let key = sign_action_key("abc", ADHOC_IDENTITY_TAG);
    assert!(key.starts_with("hbr:v1:sign:"), "the key is sign-domain");
    assert_eq!(key.len(), "hbr:v1:sign:".len() + 64, "blake3 hex width");
    assert_eq!(
        key,
        sign_action_key("abc", ADHOC_IDENTITY_TAG),
        "the key is deterministic"
    );
    assert_ne!(
        key,
        sign_action_key("abc", "identity-signer"),
        "the identity is part of the key"
    );
    assert_ne!(
        key,
        sign_action_key("abd", ADHOC_IDENTITY_TAG),
        "the digest is part of the key"
    );
}

/// The discovery reports the component kinds and never chases symlinks:
/// the versioned framework's top-level link web yields no phantom
/// components.
#[test]
fn discovery_reports_kinds_and_skips_symlinks() {
    let root = common::scratch("hm82-discover");
    let app = build_deep_fixture(&root);
    let components = discover_components(&app).expect("the components discover");
    let by_rel: std::collections::BTreeMap<&str, ComponentKind> = components
        .iter()
        .map(|component: &DeepComponent| (component.rel.as_str(), component.kind))
        .collect();
    assert_eq!(
        by_rel.get("Contents/Frameworks/FruitKit.framework"),
        Some(&ComponentKind::Framework),
    );
    assert_eq!(
        by_rel
            .get("Contents/Frameworks/FruitKit.framework/Versions/A/Frameworks/InnerKit.framework"),
        Some(&ComponentKind::Framework),
    );
    assert_eq!(
        by_rel.get("Contents/Frameworks/libpeel.dylib"),
        Some(&ComponentKind::Dylib),
    );
    assert_eq!(
        by_rel.get("Contents/PlugIns/Widget.appex"),
        Some(&ComponentKind::AppExtension),
    );
    assert!(by_rel.contains_key(""), "the app itself reports");
    assert!(
        by_rel.keys().all(|rel| !rel.ends_with("/Versions/Current")),
        "no symlink phantom components"
    );
}

/// **A2** (T3 clause) "`CodeResources` rules and hashes match
/// `codesign`'s for fixture bundles (oracle golden).": the live oracle
/// check — `codesign --force --deep --sign -` runs over a copy of the
/// fixture, and the manifest it emits matches the deep seal's manifest
/// for every component. `HBR_UPDATE_GOLDENS=1` re-records the oracle
/// goldens from the live host.
///
/// macOS `corpus` lane only; never a session gate (A.12).
#[cfg(feature = "corpus")]
#[ignore = "T3 real toolchain: needs a host codesign; run with --ignored on macOS"]
#[test]
fn a2_t3_live_codesign_code_resources_parity() {
    use hbr_exec::ToolDriver as _;

    let root = corpus_scratch("hm82-a2-live");
    let oracle_app = build_deep_fixture(&root.join("oracle"));
    let our_app = build_deep_fixture(&root.join("ours"));
    let driver = hbr_exec::RealDriver::new();
    // The synthetic fixture images are valid enough for our own signer;
    // real `codesign --sign` wants clang-built Mach-Os. The binaries are
    // not hashed in `CodeResources`, so swapping them preserves the
    // oracle's resource hashes.
    let main_src = root.join("main.c");
    std::fs::write(&main_src, "int main(void) { return 0; }\n").expect("main.c");
    let lib_src = root.join("lib.c");
    std::fs::write(&lib_src, "int fixture_symbol(void) { return 1; }\n").expect("lib.c");
    let binaries: [(&str, &Path, bool); 5] = [
        ("oracle-app", &oracle_app, false),
        ("oracle-appex", &oracle_app, false),
        ("oracle-fruitkit", &oracle_app, true),
        ("oracle-innerkit", &oracle_app, true),
        ("oracle-dylib", &oracle_app, true),
    ];
    let exe_rels = [
        "Contents/MacOS/DeepApp",
        "Contents/PlugIns/Widget.appex/Contents/MacOS/Widget",
        "Contents/Frameworks/FruitKit.framework/Versions/A/FruitKit",
        "Contents/Frameworks/FruitKit.framework/Versions/A/Frameworks/InnerKit.framework/Versions/A/InnerKit",
        "Contents/Frameworks/libpeel.dylib",
    ];
    for ((label, app_root, dynamic), rel) in binaries.iter().zip(exe_rels) {
        let target = app_root.join(rel);
        let output = target.to_string_lossy().into_owned();
        let source = if *dynamic {
            lib_src.to_string_lossy().into_owned()
        } else {
            main_src.to_string_lossy().into_owned()
        };
        let argv: Vec<&str> = if *dynamic {
            vec!["clang", "-dynamiclib", "-o", &output, &source]
        } else {
            vec!["clang", "-o", &output, &source]
        };
        let compiled = driver
            .run(&hbr_exec::ToolRequest::new(&argv, &root, *label))
            .expect("clang spawns on the macOS lane");
        assert_eq!(
            compiled.exit,
            0,
            "clang builds the oracle binary {rel}: {}",
            String::from_utf8_lossy(&compiled.stderr)
        );
    }
    let response = driver
        .run(&hbr_exec::ToolRequest::new(
            &[
                "codesign",
                "--force",
                "--deep",
                "--sign",
                "-",
                oracle_app.to_string_lossy().as_ref(),
            ],
            &root,
            "hm82-a2-live-codesign",
        ))
        .expect("codesign spawns on the macOS lane");
    assert_eq!(
        response.exit,
        0,
        "codesign --force --deep --sign - signs the fixture: {}",
        String::from_utf8_lossy(&response.stderr)
    );
    deep_reseal(
        &our_app,
        &mut DeepSealCache::default(),
        DeepSealOptions::default(),
    )
    .expect("the deep seal");

    let manifests: [(&str, &str); 4] = [
        ("Contents/_CodeSignature/CodeResources", "app"),
        (
            "Contents/Frameworks/FruitKit.framework/Versions/A/_CodeSignature/CodeResources",
            "fruitkit",
        ),
        (
            "Contents/Frameworks/FruitKit.framework/Versions/A/Frameworks/InnerKit.framework/Versions/A/_CodeSignature/CodeResources",
            "innerkit",
        ),
        (
            "Contents/PlugIns/Widget.appex/Contents/_CodeSignature/CodeResources",
            "widget",
        ),
    ];
    for (rel, golden_name) in manifests {
        let oracle_xml =
            std::fs::read_to_string(oracle_app.join(rel)).expect("the codesign manifest reads");
        let our_xml =
            std::fs::read_to_string(our_app.join(rel)).expect("the deep-seal manifest reads");
        assert_code_resources_match_oracle(&our_xml, &oracle_xml, golden_name);
        if std::env::var("HBR_UPDATE_GOLDENS").as_deref() == Ok("1") {
            let golden_path = format!(
                "{}/tests/goldens/hm82_codesign_oracle_{golden_name}.xml",
                env!("CARGO_MANIFEST_DIR")
            );
            std::fs::write(golden_path, &oracle_xml).expect("the oracle golden updates");
        }
    }
}

/// **A4** "codesign --verify --deep --strict accepts the output (T3)."
/// macOS `corpus` lane only; never a session gate. The T2 tier covers
/// the structure (A1/A3 above); the real `codesign` accepts only on a
/// host with the toolchain.
#[cfg(feature = "corpus")]
#[ignore = "T3 real toolchain: needs a host codesign; run with --ignored on macOS"]
#[test]
fn a4_t3_codesign_verify_deep_strict_accepts_the_output() {
    let root = corpus_scratch("hm82-a4");
    let app = build_deep_fixture(&root);
    deep_reseal(
        &app,
        &mut DeepSealCache::default(),
        DeepSealOptions::default(),
    )
    .expect("the deep seal");
    // The spawn rides the sanctioned `hbr_exec` seam (HM-07 A1): the
    // only process spawns in the repo live in `crates/hbr-exec`.
    let driver = hbr_exec::RealDriver::new();
    let verdict = driver.run(&hbr_exec::ToolRequest::new(
        &[
            "codesign",
            "--verify",
            "--deep",
            "--strict",
            app.to_string_lossy().as_ref(),
        ],
        &root,
        "hm82-a4-verify",
    ));
    let response = verdict.expect("the tool driver runs on the macOS lane");
    assert_eq!(
        response.exit,
        0,
        "codesign --verify --deep --strict accepts the deep-sealed bundle: {}",
        String::from_utf8_lossy(&response.stderr)
    );
}

/// The corpus-only scratch root (the T3 lane is the sole user, so no
/// shared helper exists for it).
#[cfg(feature = "corpus")]
fn corpus_scratch(label: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-sign-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}
