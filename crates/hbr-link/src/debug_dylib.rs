//! The debug-dylib layout planner (HM-96 A1, spike S5's go — see
//! `docs/adr/0029-s5-hot-reload-debug-dylib.md`): with
//! `ENABLE_DEBUG_DYLIB` the build product splits into the stub
//! executor (the product name stays the main binary — the build
//! settings reference: "A stub executor that loads the dylib will be
//! the main binary") plus the sibling `<name>.debug.dylib`, whose
//! install name is `@rpath/<name>.debug.dylib` and whose loader
//! resolution rides the stub's `@executable_path` rpath inside the
//! shared bundle root. The planner spells the documented Xcode 16+
//! oracle layout and the two link-side argv fragments (the dylib's
//! `-install_name`, the stub's `-rpath` plus the dylib reference);
//! the golden pins the shape (documented sources, not a local
//! capture — the ADR carries the provenance table).
//!
//! Plan pin, quoted verbatim from `milestones/HM-96.md`:
//!
//! > **A1** "With ENABLE_DEBUG_DYLIB the build plans a stub
//! > executable plus `<name>.debug.dylib` with correct install names and
//! > rpaths (golden, matches the Xcode oracle layout)."

use std::path::Path;

use crate::error::{LinkError, LinkResult};

/// The debug dylib's file suffix (the documented `<name>.debug.dylib`
/// form).
pub const DEBUG_DYLIB_SUFFIX: &str = ".debug.dylib";

/// The planned `ENABLE_DEBUG_DYLIB` layout for one product: the stub
/// executable, the debug dylib, the dylib's install name and the
/// stub's rpath — all paths relative to the bundle root (the stub and
/// the dylib share it, so the `@executable_path` rpath resolves the
/// `@rpath` install name at launch).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DebugDylibLayout {
    /// The product's name (the stub keeps it as the main binary).
    pub product_name: String,
    /// The stub executor's path under the bundle root (the product
    /// name itself).
    pub stub_path: String,
    /// The debug dylib's path under the bundle root
    /// (`<name>.debug.dylib`).
    pub dylib_path: String,
    /// The dylib's install name (`@rpath/<name>.debug.dylib`).
    pub dylib_install_name: String,
    /// The stub's rpath entry (`@executable_path` — the bundle root).
    pub stub_rpath: String,
}

/// Plans the documented `ENABLE_DEBUG_DYLIB` layout for the product
/// (HM-96 A1).
///
/// # Errors
///
/// [`LinkError::DebugDylibInvalid`] when the product name is empty
/// (an empty name plans nothing — the refusal is typed, never a
/// silently-planned empty layout).
pub fn debug_dylib_layout(product_name: &str) -> LinkResult<DebugDylibLayout> {
    if product_name.trim().is_empty() {
        return Err(LinkError::DebugDylibInvalid {
            detail: "the product name is empty".to_owned(),
        });
    }
    let name = product_name.to_owned();
    Ok(DebugDylibLayout {
        stub_path: name.clone(),
        dylib_path: format!("{name}{DEBUG_DYLIB_SUFFIX}"),
        dylib_install_name: format!("@rpath/{name}{DEBUG_DYLIB_SUFFIX}"),
        stub_rpath: "@executable_path".to_owned(),
        product_name: name,
    })
}

/// The dylib link's argv fragment (HM-96 A1): the `-install_name`
/// flag spelling the `@rpath/<name>.debug.dylib` form the stub's rpath
/// resolves. The `-dynamiclib` output itself rides the caller's link
/// factory (the layout planner names the fragment, not the whole
/// link).
#[must_use]
pub fn dylib_link_argv(layout: &DebugDylibLayout) -> Vec<String> {
    vec![
        "-install_name".to_owned(),
        layout.dylib_install_name.clone(),
    ]
}

/// The stub link's argv fragment (HM-96 A1): the `-rpath
/// @executable_path` entry (the bundle root the dylib sits beside)
/// plus the reference to the built dylib by its build-tree path (the
/// linker records the dylib's install name from the file, the loader
/// resolves it through the rpath at launch).
#[must_use]
pub fn stub_link_argv(layout: &DebugDylibLayout, dylib_in_build: &Path) -> Vec<String> {
    vec![
        "-rpath".to_owned(),
        layout.stub_rpath.clone(),
        dylib_in_build.display().to_string(),
    ]
}
