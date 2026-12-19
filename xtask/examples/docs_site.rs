//! The HM-117 docs-site demo: the reference pages are generated from the
//! real code surfaces, the version selector from the milestone front
//! matter, and the link check walks the committed site tree. The demo
//! renders the generated set into a scratch directory (never the
//! committed tree — `cargo xtask docs-site generate` owns that) and
//! prints the report. Linux-safe: generation and link checking are pure
//! reads; no Apple tool is needed.

use std::fs;
use std::path::PathBuf;

fn main() {
    // 1. Generate the page set into a scratch directory: every page is a
    //    pure function of the code surfaces (command tree, config schema,
    //    registry, journal events, milestone front matter).
    let scratch = std::env::temp_dir().join("hobereau-docs-site-demo");
    let _ = fs::remove_dir_all(&scratch);
    let set = xtask::docs_site::pages().expect("the generated page set");
    for page in &set {
        let path = scratch.join(&page.path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("scratch parent");
        }
        fs::write(&path, &page.content).expect("scratch page write");
    }
    println!("generated pages:");
    for page in &set {
        println!("  docs/site/{} ({} bytes)", page.path, page.content.len());
    }

    // 2. The committed tree must carry exactly these bytes — the
    //    staleness check is what CI runs (HM-117 A1).
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let report = xtask::docs_site::check(&root).expect("the committed pages are fresh");
    println!(
        "check: {} pages fresh, {} released minor(s) listed",
        report.reference_pages, report.released_minors,
    );

    // 3. The link check resolves every internal link (page + anchor) and
    //    refuses unpinned external links (HM-117 A3).
    let links = xtask::docs_site::link_check(&root).expect("every link resolves");
    println!(
        "links: {} pages walked, {} links resolved",
        links.pages_walked, links.links_checked,
    );

    let _ = fs::remove_dir_all(&scratch);
}
