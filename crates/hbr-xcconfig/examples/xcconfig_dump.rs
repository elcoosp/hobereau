//! HM-34 demo (milestones/HM-34.md deliverable): the xcconfig capability
//! end-to-end on Linux with no Apple tools — a three-file include chain is
//! parsed (spans, diagnostics), the AST is rendered as JSON, the document
//! lowers onto a real [`SettingsStack`], and the Xcode-semantics
//! evaluation (`$(inherited)` accumulation, conditionals) resolves the
//! way the Swift Build chain model predicts.
//!
//! Run with: `cargo run -p hbr-xcconfig --example xcconfig_dump`

use std::collections::BTreeMap;

use hbr_model::{Platform, SettingsContext, SettingsStack};
use hbr_xcconfig::{Document, Entry, LoadOptions, load_file, lower_into};

fn main() {
    // The fixture: root includes pod-a then pod-b; pod-b accumulates with
    // $(inherited); root overrides both; one conditional flags arm64.
    let dir = std::env::temp_dir().join(format!("hbr-xcconfig-example-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("the example dir creates");
    std::fs::write(
        dir.join("root.xcconfig"),
        "// the project-level configuration\n\
         #include \"pod-a\"\n\
         #include \"pod-b\"\n\
         OTHER_LDFLAGS = $(inherited) -framework App\n\
         ARCH_FLAG = -generic\n\
         ARCH_FLAG[arch=arm64] = -mcpu=apple-m1\n\
         #include? \"optional.xcconfig\"\n",
    )
    .expect("the root fixture writes");
    std::fs::write(
        dir.join("pod-a.xcconfig"),
        "OTHER_LDFLAGS = -framework PodA\nEXTRA = $(inherited) -extra-a\n",
    )
    .expect("the pod-a fixture writes");
    std::fs::write(
        dir.join("pod-b.xcconfig"),
        "OTHER_LDFLAGS = $(inherited) -framework PodB\n",
    )
    .expect("the pod-b fixture writes");

    let document =
        load_file(&dir.join("root.xcconfig"), &LoadOptions::default()).expect("the fixture loads");
    dump_diagnostics(&document);
    dump_order(&document);

    let mut stack = SettingsStack::new();
    stack.push_layer(
        "project",
        BTreeMap::from([
            ("OTHER_LDFLAGS".to_owned(), "-framework Base".to_owned()),
            ("EXTRA".to_owned(), "-proj".to_owned()),
        ]),
    );
    lower_into(
        &document,
        &mut stack,
        hbr_model::layer_names::PROJECT_XCCONFIG,
    );
    println!("layers pushed: {}", stack.layers().len());

    let arm64 = SettingsContext::new("App", "App", "Debug", Platform::MacOs)
        .with_sdk("macosx")
        .with_arch("arm64");
    let x86 = SettingsContext::new("App", "App", "Debug", Platform::MacOs)
        .with_sdk("macosx")
        .with_arch("x86_64");
    for (label, context) in [("arm64", &arm64), ("x86_64", &x86)] {
        println!(
            "OTHER_LDFLAGS[{label}] = {:?}",
            stack
                .resolve_for("OTHER_LDFLAGS", context)
                .expect("expansion succeeds")
        );
        println!(
            "ARCH_FLAG[{label}] = {:?}",
            stack
                .resolve_for("ARCH_FLAG", context)
                .expect("expansion succeeds")
        );
    }
    println!(
        "EXTRA[arm64] = {:?} ($(inherited) reaches the caller's project layer)",
        stack
            .resolve_for("EXTRA", &arm64)
            .expect("expansion succeeds")
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// Prints every diagnostic with its primary span (empty for the happy
/// fixture — the loop is the demo of the `HBR-12xx` mapping).
fn dump_diagnostics(document: &Document) {
    println!("diagnostics: {}", document.diagnostics.len());
    for error in &document.diagnostics {
        let diagnostic = error.diagnostic();
        let primary = diagnostic
            .labels()
            .iter()
            .find(|label| label.primary)
            .map(|label| label.span.location())
            .unwrap_or_default();
        println!(
            "  {} [{}]: {}",
            diagnostic.code(),
            primary,
            diagnostic.message()
        );
    }
}

/// Prints the assignment-push order: the sequence the lowering replays.
fn dump_order(document: &Document) {
    println!("assignment push order ({} refs):", document.order.len());
    for reference in &document.order {
        let parsed = document
            .file(&reference.file)
            .expect("every order ref names a held file");
        let Entry::Assignment { key, value, .. } = &parsed.entries[reference.entry] else {
            continue;
        };
        println!(
            "  {}#{}: {} = {value}",
            std::path::Path::new(&reference.file)
                .file_name()
                .and_then(std::ffi::OsStr::to_str)
                .unwrap_or(&reference.file),
            reference.entry,
            key
        );
    }
}
