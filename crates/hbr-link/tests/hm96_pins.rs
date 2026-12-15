//! The HM-96 slice-a pin suite (`hbr-link`, the debug-dylib layout).
//! The layout plans the documented `ENABLE_DEBUG_DYLIB` build product
//! shape — the stub executor stays the main binary and the product's
//! code moves into `<name>.debug.dylib` with the `@rpath` install
//! name and the stub's `@executable_path` rpath — and the golden pins
//! the documented Xcode 16+ oracle layout (see
//! `docs/adr/0029-s5-hot-reload-debug-dylib.md` for the sources).
//!
//! Plan pins, quoted verbatim from `milestones/HM-96.md`:
//!
//! > **A1** "With `ENABLE_DEBUG_DYLIB` the build plans a stub executable
//! > plus `<name>.debug.dylib` with correct install names and rpaths
//! > (golden, matches the Xcode oracle layout)."

use hbr_link::{LinkError, debug_dylib_layout, dylib_link_argv, stub_link_argv};

/// The golden layout transcript (update with `HBR_UPDATE_GOLDENS=1`).
const LAYOUT_GOLDEN: &str = include_str!("goldens/hm96_debug_dylib_layout.txt");

fn rewrite_golden(name: &str, body: &str) {
    if std::env::var("HBR_UPDATE_GOLDENS").as_deref() == Ok("1") {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/goldens/").to_owned() + name;
        std::fs::write(path, body).expect("the golden rewrites");
    }
}

/// **A1** "With `ENABLE_DEBUG_DYLIB` the build plans a stub executable
/// plus `<name>.debug.dylib` with correct install names and rpaths
/// (golden, matches the Xcode oracle layout)." (T1/T2): the layout for
/// the product `OvernightTextEditor` names the stub (the product name
/// stays the main binary — the build-settings reference: "A stub
/// executor that loads the dylib will be the main binary"), the
/// sibling `<name>.debug.dylib`, the dylib's `@rpath/<name>.debug.dylib`
/// install name, and the stub's `@executable_path` rpath; the dylib
/// link carries `-install_name` and the stub link carries the rpath
/// plus the dylib reference; the transcript equals the checked-in
/// golden (the documented oracle shape — not a local capture, see the
/// ADR's provenance table).
#[test]
fn a1_with_enable_debug_dylib_the_build_plans_a_stub_executable_plus_namedotdebugdotdylib_with_correct_install_names_and_rpaths()
 {
    let layout = debug_dylib_layout("OvernightTextEditor").expect("the layout plans");
    assert_eq!(layout.product_name, "OvernightTextEditor");
    assert_eq!(layout.stub_path, "OvernightTextEditor");
    assert_eq!(layout.dylib_path, "OvernightTextEditor.debug.dylib");
    assert_eq!(
        layout.dylib_install_name,
        "@rpath/OvernightTextEditor.debug.dylib"
    );
    assert_eq!(layout.stub_rpath, "@executable_path");

    let mut lines = Vec::new();
    lines.push(format!(
        "stub {}\ndylib {}\ninstall_name {}\nrpath {}",
        layout.stub_path, layout.dylib_path, layout.dylib_install_name, layout.stub_rpath
    ));
    lines.push(dylib_link_argv(&layout).join(" "));
    lines.push(
        stub_link_argv(&layout, Path::new("Intermediates/OvernightTextEditor.build/Debug-iphonesimulator/OvernightTextEditor.build/Objects-normal/arm64/OvernightTextEditor.debug.dylib")).join(" "),
    );
    let body = format!("{}\n", lines.join("\n"));
    rewrite_golden("hm96_debug_dylib_layout.txt", &body);
    assert_eq!(
        body, LAYOUT_GOLDEN,
        "the debug-dylib layout drifted from the golden"
    );

    // The install name is exactly the rpath-relative form the stub's
    // own `@executable_path` rpath resolves: the stub and the dylib
    // share the bundle root.
    assert!(layout.dylib_install_name.starts_with("@rpath/"));
    assert_eq!(
        layout.dylib_install_name.trim_start_matches("@rpath/"),
        layout.dylib_path
    );
}

/// The invalid product name refuses typed
/// ([`LinkError::DebugDylibInvalid`], HBR-0736): an empty name plans
/// nothing.
#[test]
fn the_invalid_product_name_refuses_typed() {
    let err = debug_dylib_layout("").expect_err("the empty name refuses");
    assert!(
        matches!(err, LinkError::DebugDylibInvalid { .. }),
        "got: {err:?}"
    );
    assert_eq!(err.diagnostic().code().raw(), 736);
}

use std::path::Path;
