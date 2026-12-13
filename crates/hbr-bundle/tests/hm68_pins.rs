//! HM-68 pin tests (milestones/HM-68.md): every acceptance pin is quoted
//! verbatim above the test that encodes it, over the real seams — the
//! extension-point catalog ([`hbr_bundle::extension_point`]), the
//! extension link policy ([`hbr_bundle::extension_link_policy`]), the
//! `.appex` product shape, the `PlugIns`/`AppClips`/`XPCServices`
//! embedding paths and the bundle-identifier prefix rule (T1 for the
//! pure catalog logic, T2 for the file-writing seams — zero real tools).
//!
// Plan pins (milestones/HM-68.md, Acceptance pins):
// - A1: "An app embedding a widget extension places the .appex under
//   PlugIns with the correct Info.plist NSExtension keys (golden)."
// - A2: "An extension whose bundle identifier is not prefixed by the
//   host's yields a typed diagnostic."
// - A3: "Extension binaries link with application-extension-safe flags
//   and entry point per extension kind."
// - A4: "Watch and App Clip embedding places bundles at the documented
//   paths."

#![deny(missing_docs)]

mod common;

use std::collections::BTreeMap;
use std::path::Path;

use common::{scratch, write_inputs};
use hbr_bundle::{
    BundlePlan, EmbedDestination, extension_link_policy, extension_point, nsextension_entries,
};
use hbr_fixtures::golden_check_str;
use hbr_fs::FileCopy;
use hbr_model::{Destination, Environment, Platform, Product, Target};

/// The iOS demo host app (the HM-67 `ios_target` shape: one resource, the
/// launch-screen generation, the host bundle identifier).
fn ios_host() -> Target {
    Target {
        name: "HelloApp".to_owned(),
        product: Product::Application,
        platforms: vec![Platform::Ios],
        headers: Vec::new(),
        phases: Vec::new(),
        build_rules: Vec::new(),
        provenance: None,
        min_os: "18.0".to_owned(),
        sources: vec!["Sources/HelloApp/main.swift".to_owned()],
        resources: vec!["Sources/HelloApp/Assets/carrot.txt".to_owned()],
        deps: Vec::new(),
        settings: BTreeMap::from([
            (
                "PRODUCT_BUNDLE_IDENTIFIER".to_owned(),
                "dev.elcoosp.hello".to_owned(),
            ),
            ("MARKETING_VERSION".to_owned(), "1.2.0".to_owned()),
            ("TARGETED_DEVICE_FAMILY".to_owned(), "1,2".to_owned()),
            (
                "INFOPLIST_KEY_UILaunchScreen_Generation".to_owned(),
                "YES".to_owned(),
            ),
        ]),
    }
}

/// The widget extension target: an `AppExtension` on the host's platform
/// whose bundle identifier is prefixed by the host's.
fn widget_target(identifier: &str) -> Target {
    Target {
        name: "HelloWidget".to_owned(),
        product: Product::AppExtension,
        platforms: vec![Platform::Ios],
        headers: Vec::new(),
        phases: Vec::new(),
        build_rules: Vec::new(),
        provenance: None,
        min_os: "18.0".to_owned(),
        sources: vec!["Sources/HelloWidget/widget.swift".to_owned()],
        resources: Vec::new(),
        deps: Vec::new(),
        settings: BTreeMap::from([
            (
                "PRODUCT_BUNDLE_IDENTIFIER".to_owned(),
                identifier.to_owned(),
            ),
            ("MARKETING_VERSION".to_owned(), "1.2.0".to_owned()),
        ]),
    }
}

/// Stages one linked executable fixture at `build/bin/<name>`.
fn stage_executable(root: &Path, name: &str) {
    std::fs::create_dir_all(root.join("build/bin")).expect("bin dir");
    std::fs::write(root.join("build/bin").join(name), b"linked Mach-O").expect("exe written");
}

/// Plans the demo host for the iOS device destination over a workspace
/// root with the staged inputs written.
fn host_plan(root: &Path, target: &Target) -> BundlePlan {
    let device = Destination::new(Platform::Ios, Environment::Device).expect("admitted");
    BundlePlan::for_destination(target, device, "build/bin/HelloApp", root, None)
        .expect("the destination plan lowers")
}

/// Plans the widget extension for the iOS device destination.
fn widget_plan(root: &Path, target: &Target) -> BundlePlan {
    let device = Destination::new(Platform::Ios, Environment::Device).expect("admitted");
    BundlePlan::for_destination(target, device, "build/bin/HelloWidget", root, None)
        .expect("the destination plan lowers")
}

/// The tree listing (sorted, relative slash paths, files and dirs).
fn tree_listing(app_dir: &Path) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, listing: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).expect("readable dir") {
            let path = entry.expect("entry").path();
            let relative = path
                .strip_prefix(root)
                .expect("tree-relative")
                .display()
                .to_string();
            if path.is_dir() {
                listing.push(format!("{relative}/"));
                walk(root, &path, listing);
            } else {
                listing.push(relative);
            }
        }
    }
    let mut listing = Vec::new();
    walk(app_dir, app_dir, &mut listing);
    listing.sort();
    listing
}

// A1: "An app embedding a widget extension places the .appex under
// PlugIns with the correct Info.plist NSExtension keys (golden)."
/// The flat iOS host carries `PlugIns/HelloWidget.appex/` whose Info.plist
/// names the `WidgetKit` extension point (the golden) and carries the
/// `XPC!` package type; the assembly stays tool-free.
#[test]
fn a1_widget_appex_installs_under_plugins_with_nsextension_keys() {
    let root = scratch("hm68-a1");
    let host_target = ios_host();
    let widget = widget_target("dev.elcoosp.hello.widget");
    let _ = write_inputs(&root, &host_target);
    stage_executable(&root, "HelloWidget");

    let extension = widget_plan(&root, &widget)
        .with_extension_point("com.apple.widgetkit-extension")
        .expect("the widget point is in the catalog");
    let host = host_plan(&root, &host_target)
        .with_extension(extension)
        .expect("the prefixed extension embeds");
    // The §5.4 seam stays clean through the embed install: the scripted
    // driver's invocation log is empty after assembly (no tool runs).
    let driver = common::driver();
    let output = assemble_host(&host, &root);
    assert!(
        driver.invocations().is_empty(),
        "bundle assembly never invokes a tool"
    );

    let listing = tree_listing(&output.app_dir);
    assert!(
        listing
            .iter()
            .any(|token| token == "PlugIns/HelloWidget.appex/Info.plist"),
        "the .appex installs under PlugIns: {listing:?}"
    );
    let appex_plist =
        std::fs::read_to_string(output.app_dir.join("PlugIns/HelloWidget.appex/Info.plist"))
            .expect("appex plist");
    golden_check_str(
        Path::new("tests/goldens/hm68_widget_appex_info_plist_v1.txt"),
        &appex_plist,
    )
    .expect("the widget appex plist golden");
    let pkg_info =
        std::fs::read_to_string(output.app_dir.join("PlugIns/HelloWidget.appex/PkgInfo"))
            .expect("appex PkgInfo");
    assert_eq!(pkg_info, "XPC!????\n", "the appex package signature");
}

/// The host assembly helper (the §5.4 seam stays clean: no tool runs).
fn assemble_host(host: &BundlePlan, root: &Path) -> hbr_bundle::BundleOutput {
    hbr_bundle::assemble(host, root, &FileCopy::default()).expect("assembles")
}

/// A1 (the macOS half): a Contents-tree host embeds the appex at
/// `Contents/PlugIns/` — the same catalog, the layout-dependent path.
#[test]
fn a1_macos_host_embeds_the_appex_at_contents_plugins() {
    let root = scratch("hm68-a1-macos");
    let mut host_target = ios_host();
    host_target.platforms = vec![Platform::MacOs];
    host_target.settings.insert(
        "PRODUCT_BUNDLE_IDENTIFIER".to_owned(),
        "dev.elcoosp.hello".to_owned(),
    );
    host_target.min_os = "13.0".to_owned();
    let mut widget = widget_target("dev.elcoosp.hello.widget");
    widget.platforms = vec![Platform::MacOs];
    widget.min_os = "13.0".to_owned();

    let _ = write_inputs(&root, &host_target);
    stage_executable(&root, "HelloWidget");

    let extension = BundlePlan::for_target(&widget, "build/bin/HelloWidget")
        .expect("the extension plan lowers")
        .with_extension_point("com.apple.widgetkit-extension")
        .expect("the widget point is in the catalog");
    let host = BundlePlan::for_target(&host_target, "build/bin/HelloApp")
        .expect("the host plan lowers")
        .with_extension(extension)
        .expect("the prefixed extension embeds");
    let output = assemble_host(&host, &root);
    let listing = tree_listing(&output.app_dir);
    assert!(
        listing
            .iter()
            .any(|token| token == "Contents/PlugIns/HelloWidget.appex/Contents/Info.plist"),
        "the macOS host embeds at Contents/PlugIns (the macOS appex keeps a \
         Contents tree): {listing:?}"
    );
}

// A2: "An extension whose bundle identifier is not prefixed by the
// host's yields a typed diagnostic."
/// The sibling identifier
/// (`dev.elcoosp.other.widget`) refuses `HBR-0822`, as does an
/// unprefixed App Clip and an extension with no identifier at all.
#[test]
fn a2_unprefixed_extension_identifier_refuses_typed() {
    let root = scratch("hm68-a2");
    let host_target = ios_host();
    let _ = write_inputs(&root, &host_target);
    stage_executable(&root, "HelloWidget");
    let host = host_plan(&root, &host_target);

    let sibling = widget_target("dev.elcoosp.other.widget");
    let extension = widget_plan(&root, &sibling)
        .with_extension_point("com.apple.widgetkit-extension")
        .expect("the widget point is in the catalog");
    let error = host
        .clone()
        .with_extension(extension)
        .expect_err("the sibling identifier is not prefixed by the host's");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0822");

    // The rule guards the App Clip embed too (the documented App Clip
    // identifier rule).
    let clip_target = ios_clip_target("dev.elcoosp.clip");
    let clip = clip_plan(&root, &clip_target).expect("the clip plan lowers");
    let error = host
        .clone()
        .with_app_clip(clip)
        .expect_err("the clip identifier is not prefixed by the host's");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0822");

    // An extension without any identifier cannot be validated — fail
    // closed, never a silent skip.
    let anonymous = widget_target("");
    let extension = widget_plan(&root, &anonymous)
        .with_extension_point("com.apple.widgetkit-extension")
        .expect("the widget point is in the catalog");
    let error = host
        .with_extension(extension)
        .expect_err("the anonymous extension has no identifier");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0822");
}

/// The App Clip target (an `.app` Application on iOS).
fn ios_clip_target(identifier: &str) -> Target {
    Target {
        name: "HelloClip".to_owned(),
        product: Product::Application,
        platforms: vec![Platform::Ios],
        headers: Vec::new(),
        phases: Vec::new(),
        build_rules: Vec::new(),
        provenance: None,
        min_os: "18.0".to_owned(),
        sources: vec!["Sources/HelloClip/clip.swift".to_owned()],
        resources: Vec::new(),
        deps: Vec::new(),
        settings: BTreeMap::from([(
            "PRODUCT_BUNDLE_IDENTIFIER".to_owned(),
            identifier.to_owned(),
        )]),
    }
}

/// Plans the App Clip for the iOS device destination.
fn clip_plan(root: &Path, target: &Target) -> BundleResult<BundlePlan> {
    let device = Destination::new(Platform::Ios, Environment::Device).expect("admitted");
    BundlePlan::for_destination(target, device, "build/bin/HelloClip", root, None)
}

// A3: "Extension binaries link with application-extension-safe flags and
// entry point per extension kind."
/// The `WidgetKit` consult carries the
/// `-application_extension` flag with the `_main` entry point; the
/// `NSExtension` principal-class model (`com.apple.intents-service`) links
/// `_NSExtensionMain`; the flags ride the link request's per-platform
/// policy channel as canonical argv elements. An unknown extension point
/// fails closed with the canary diagnostic (`HBR-0821`).
#[test]
fn a3_extension_link_policy_flags_and_entry_point_per_kind() {
    let widget = extension_point("com.apple.widgetkit-extension").expect("catalog row");
    let widget_policy = extension_link_policy(widget);
    assert!(
        widget_policy
            .flags
            .iter()
            .any(|flag| flag == "-application_extension"),
        "the safe flag rides the policy: {:?}",
        widget_policy.flags
    );
    assert_eq!(
        widget_policy.entry_point, "_main",
        "the SwiftUI @main model"
    );

    let intents = extension_point("com.apple.intents-service").expect("catalog row");
    let intents_policy = extension_link_policy(intents);
    assert_eq!(intents_policy.entry_point, "_NSExtensionMain");
    assert_ne!(
        widget_policy.entry_point, intents_policy.entry_point,
        "the entry point differs per extension kind"
    );

    // The NSExtension plist dict the extension point synthesizes.
    let entries = nsextension_entries(widget);
    let expected = PlistEntry::Dictionary(BTreeMap::from([(
        "NSExtensionPointIdentifier".to_owned(),
        PlistEntry::String("com.apple.widgetkit-extension".to_owned()),
    )]));
    assert_eq!(entries.get("NSExtension"), Some(&expected));

    // The catalog canary: an unlisted extension point refuses typed, so a
    // grown catalog cannot be silently guessed.
    let error =
        extension_point("com.apple.tomorrow-never-known").expect_err("the unknown point refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0821");
}

// A4: "Watch and App Clip embedding places bundles at the documented
// paths."
/// The watchOS companion installs at `Watch/<app>.app` (the
/// HM-67 seam), the App Clip at `AppClips/<app>.app` and the XPC service
/// at `XPCServices/<name>.xpc` — all in one assembled host tree.
#[test]
fn a4_watch_and_app_clip_embed_at_the_documented_paths() {
    let root = scratch("hm68-a4");
    let host_target = ios_host();
    let _ = write_inputs(&root, &host_target);
    stage_executable(&root, "HelloWidget");
    stage_executable(&root, "HelloClip");
    stage_executable(&root, "HelloWatch");
    stage_executable(&root, "HelloService");

    // The watchOS companion (HM-67's `with_companion` seam).
    let watch_target = Target {
        name: "HelloWatch".to_owned(),
        product: Product::Application,
        platforms: vec![Platform::WatchOs],
        headers: Vec::new(),
        phases: Vec::new(),
        build_rules: Vec::new(),
        provenance: None,
        min_os: "10.0".to_owned(),
        sources: vec!["Sources/HelloWatch/main.swift".to_owned()],
        resources: Vec::new(),
        deps: Vec::new(),
        settings: BTreeMap::from([(
            "PRODUCT_BUNDLE_IDENTIFIER".to_owned(),
            "dev.elcoosp.hello.watchkitapp".to_owned(),
        )]),
    };
    let companion = BundlePlan::for_target(&watch_target, "build/bin/HelloWatch")
        .expect("the watch plan lowers");

    // The App Clip and the XPC service.
    let clip =
        clip_plan(&root, &ios_clip_target("dev.elcoosp.hello.clip")).expect("the clip plan lowers");
    let service = BundlePlan::from_entries(
        "HelloService",
        Product::Bundle,
        "ios",
        "18.0",
        "build/bin/HelloService",
        Vec::new(),
        BTreeMap::from([
            (
                "CFBundleExecutable".to_owned(),
                PlistEntry::String("HelloService".to_owned()),
            ),
            (
                "CFBundleName".to_owned(),
                PlistEntry::String("HelloService".to_owned()),
            ),
            (
                "CFBundleIdentifier".to_owned(),
                PlistEntry::String("dev.elcoosp.hello.service".to_owned()),
            ),
            (
                "CFBundlePackageType".to_owned(),
                PlistEntry::String("BNDL".to_owned()),
            ),
            (
                "CFBundleShortVersionString".to_owned(),
                PlistEntry::String("1.2.0".to_owned()),
            ),
            (
                "CFBundleVersion".to_owned(),
                PlistEntry::String("1".to_owned()),
            ),
        ]),
    )
    .expect("the service plan lowers");

    let extension = widget_plan(&root, &widget_target("dev.elcoosp.hello.widget"))
        .with_extension_point("com.apple.widgetkit-extension")
        .expect("the widget point is in the catalog");

    let host = host_plan(&root, &host_target)
        .with_companion(companion)
        .expect("the watch companion embeds")
        .with_app_clip(clip)
        .expect("the prefixed clip embeds")
        .with_xpc_service(service)
        .expect("the service embeds")
        .with_extension(extension)
        .expect("the prefixed extension embeds");
    let output = assemble_host(&host, &root);

    let listing = tree_listing(&output.app_dir);
    for path in [
        "Watch/HelloWatch.app/Info.plist",
        "AppClips/HelloClip.app/Info.plist",
        "XPCServices/HelloService.xpc/Info.plist",
        "PlugIns/HelloWidget.appex/Info.plist",
    ] {
        assert!(
            listing.iter().any(|token| token == path),
            "the documented embed path is present: {path} in {listing:?}"
        );
    }
    // Every embedded executable normalizes to 0755 (the A4 mode set).
    let watch_exe_mode = file_mode(&output.app_dir.join("Watch/HelloWatch.app/HelloWatch"));
    assert_eq!(watch_exe_mode, 0o755, "the companion executable mode");
    let clip_exe_mode = file_mode(&output.app_dir.join("AppClips/HelloClip.app/HelloClip"));
    assert_eq!(clip_exe_mode, 0o755, "the app-clip executable mode");
}

/// The unix mode of one staged file (the flat embed executables).
#[cfg(unix)]
fn file_mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .expect("embed file exists")
        .permissions()
        .mode()
        & 0o777
}

/// The non-unix stub (mode normalization is a POSIX property; the
/// supported hosts run the unix path).
#[cfg(not(unix))]
fn file_mode(_path: &Path) -> u32 {
    0o644
}

/// The malformed embed shapes refuse typed: an extension on the wrong
/// platform, an app clip on a non-iOS host, a nested extension and a
/// second App Clip slot (`HBR-0820`/`HBR-0823`/`HBR-0824`).
#[test]
fn the_embed_builders_fail_closed_on_wrong_shapes() {
    let root = scratch("hm68-shapes");
    let host_target = ios_host();
    let _ = write_inputs(&root, &host_target);
    stage_executable(&root, "HelloWidget");
    stage_executable(&root, "HelloClip");
    let host = host_plan(&root, &host_target);

    // An extension whose platform is not the host's.
    let mut tv_widget = widget_target("dev.elcoosp.hello.widget");
    tv_widget.platforms = vec![Platform::TvOs];
    let device = Destination::new(Platform::TvOs, Environment::Device).expect("admitted");
    let tv_extension =
        BundlePlan::for_destination(&tv_widget, device, "build/bin/HelloWidget", &root, None)
            .expect("the tvOS plan lowers")
            .with_extension_point("com.apple.widgetkit-extension")
            .expect("the widget point is in the catalog");
    let error = host
        .clone()
        .with_extension(tv_extension)
        .expect_err("the tvOS extension does not embed into an iOS host");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0820");

    // A nested extension (an appex carrying its own appex) refuses.
    let inner = widget_plan(&root, &widget_target("dev.elcoosp.hello.widget.inner"))
        .with_extension_point("com.apple.widgetkit-extension")
        .expect("the widget point is in the catalog");
    let error = widget_plan(&root, &widget_target("dev.elcoosp.hello.widget"))
        .with_extension_point("com.apple.widgetkit-extension")
        .expect("the widget point is in the catalog")
        .with_extension(inner)
        .expect_err("an appex cannot carry its own appex");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0820");

    // A second App Clip slot refuses (one clip per app).
    let clip =
        clip_plan(&root, &ios_clip_target("dev.elcoosp.hello.clip")).expect("the clip plan lowers");
    let host_with_clip = host
        .clone()
        .with_app_clip(clip.clone())
        .expect("the first clip embeds");
    let error = host_with_clip
        .with_app_clip(clip)
        .expect_err("one App Clip slot per app");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0823");

    // An XPC service must be a Bundle product on the host's platform.
    let wrong_service = BundlePlan::from_entries(
        "HelloService",
        Product::Application,
        "macos",
        "13.0",
        "build/bin/HelloService",
        Vec::new(),
        BTreeMap::new(),
    )
    .expect("plan lowers");
    let error = host
        .with_xpc_service(wrong_service)
        .expect_err("an application is not an XPC service");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0824");
}

/// The cached-action half (HM-29 convention): an embed edit — its
/// Info.plist digest — invalidates the host's bundle state key, so a
/// widget change re-assembles the app instead of replaying a stale tree.
#[test]
fn the_embed_edit_changes_the_bundle_state_key() {
    let key_input = |plist_digest: &str| hbr_bundle::BundleKeyInput {
        toolchain_fingerprint: "fp".to_owned(),
        sdk_fingerprint: String::new(),
        executable: (
            hbr_fs::PathToken::new("build/bin/HelloApp").expect("token"),
            "a".repeat(64),
        ),
        resources: BTreeMap::new(),
        resource_bundles: BTreeMap::new(),
        info_plist_digest: "b".repeat(64),
        product: "Application".to_owned(),
        platform: "ios".to_owned(),
        min_os: "18.0".to_owned(),
        companion: None,
        embeds: vec![hbr_bundle::EmbeddedKeyInput {
            slot: "plugin:HelloWidget".to_owned(),
            executable: (
                hbr_fs::PathToken::new("PlugIns/HelloWidget.appex/HelloWidget").expect("token"),
                "c".repeat(64),
            ),
            resources: BTreeMap::new(),
            info_plist_digest: plist_digest.to_owned(),
            product: "AppExtension".to_owned(),
            platform: "ios".to_owned(),
        }],
    };
    let first = hbr_bundle::state_key(&key_input("d".repeat(64).as_str())).expect("key");
    let second = hbr_bundle::state_key(&key_input("e".repeat(64).as_str())).expect("key");
    assert_ne!(first, second, "an embed plist edit invalidates the key");
}

/// The embed destinations the layouts select (T1): `PlugIns`/`XPCServices`
/// ride the layout (`Contents/PlugIns` in the tree, `PlugIns` flat) and
/// the App Clip slot stays iOS-only.
#[test]
fn the_embed_destination_directories_follow_the_layout() {
    let device = Destination::new(Platform::Ios, Environment::Device).expect("admitted");
    let policy = PlatformBundlePolicy::new(device, "18.0", None).expect("policy");
    assert_eq!(policy.embed_dir(EmbedDestination::PlugIns), "PlugIns");
    assert_eq!(
        policy.embed_dir(EmbedDestination::XpcServices),
        "XPCServices"
    );
    let macos = Destination::new(Platform::MacOs, Environment::Device).expect("admitted");
    let mac_policy = PlatformBundlePolicy::new(macos, "13.0", None).expect("policy");
    assert_eq!(
        mac_policy.embed_dir(EmbedDestination::PlugIns),
        "Contents/PlugIns"
    );
    assert_eq!(
        mac_policy.embed_dir(EmbedDestination::XpcServices),
        "Contents/XPCServices"
    );
}

use hbr_bundle::{BundleResult, PlatformBundlePolicy, PlistEntry};
