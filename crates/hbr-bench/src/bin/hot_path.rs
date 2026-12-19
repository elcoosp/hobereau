//! The deterministic hot-path workloads the instruction-count gate
//! measures (HM-65 A2). Each workload is fixed-input, pure-compute and
//! sequential — the callgrind `Ir` total is reproducible for a pinned
//! toolchain, which is the whole contract of the gate.
//!
//! Run under callgrind (the `cargo xtask bench gate` plumbing):
//! `valgrind --tool=callgrind --callgrind-out-file=cap.out \
//!  target/release/hot-path pack-put`
//!
//! Workloads (see [`hbr_bench::instruction::HotPath`]):
//! - `diag-render`: 256 diagnostics rendered through `hbr_diag`.
//! - `pack-put`: 256 blobs appended to a fresh pack store and read back.
//! - `pbxproj-parse`: the checked-in corpus project parsed by
//!   `hbr-pbxproj`.

use std::hint::black_box;

use hbr_bench::instruction::HotPath;

/// The deterministic 2048-byte payload for the pack workload (never the
/// wall clock, C.3).
fn payload(i: usize) -> Vec<u8> {
    let mut out = vec![0u8; 2048];
    out[..8].copy_from_slice(&(u64::try_from(i).unwrap_or(0)).to_be_bytes());
    for (k, byte) in out.iter_mut().enumerate().skip(8) {
        *byte = u8::try_from((i.wrapping_mul(31).wrapping_add(k)) % 251).unwrap_or(0);
    }
    out
}

/// `diag-render`: 256 diagnostics (each with a span and notes) through
/// the human renderer.
fn diag_render() {
    for index in 0..256_usize {
        let diagnostic = hbr_diag::Diagnostic::new(
            hbr_diag::Code::new(1),
            format!("hot-path diagnostic {index}: the workload renders a fixed set"),
            "check the hot-path binary input; this text is fixed for determinism",
        )
        .with_context("origin", "hot-path")
        .with_context("index", index.to_string().as_str());
        let rendered = hbr_diag::render_human(&diagnostic);
        black_box(rendered);
    }
}

/// `pack-put`: 256 blobs appended to a fresh pack store at a fixed path
/// and read back (the HM-63 seam; zstd compression and CRC both
/// deterministic).
fn pack_put() {
    let dir = std::env::temp_dir().join("hbr-bench-hot-path-pack-put");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    let mut store = hbr_cas::PackStore::open(&dir).expect("pack store opens");
    let entries: Vec<(hbr_cas::Digest, Vec<u8>)> = (0..256_usize)
        .map(|index| {
            let bytes = payload(index);
            (hbr_cas::Digest::of_bytes(&bytes), bytes)
        })
        .collect();
    let refs: Vec<(&hbr_cas::Digest, &[u8])> = entries
        .iter()
        .map(|(digest, bytes)| (digest, bytes.as_slice()))
        .collect();
    store.append(&refs).expect("pack append");
    for (digest, bytes) in &entries {
        let read = store.get(digest).expect("pack get");
        match read {
            hbr_cas::Get::Hit(content) => {
                assert_eq!(
                    content, *bytes,
                    "read-back must match for the workload to be honest"
                );
            }
            hbr_cas::Get::Miss => panic!("the appended blob must be a hit"),
        }
    }
}

/// `pbxproj-parse`: the checked-in corpus project through the `OpenStep`
/// parser (the HM-35 seam; embedded so the input is fixed at compile
/// time).
fn pbxproj_parse() {
    const PROJECT: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/hello-pbxproj/HelloPbxproj.xcodeproj/project.pbxproj"
    ));
    let cst = hbr_pbxproj::parse(
        PROJECT,
        "project.pbxproj",
        &hbr_pbxproj::ParseLimits::default(),
    )
    .expect("the corpus project parses");
    black_box(cst);
}

fn main() {
    let Some(requested) = std::env::args().nth(1) else {
        eprintln!("usage: hot-path <diag-render|pack-put|pbxproj-parse>");
        std::process::exit(2);
    };
    let path = HotPath::parse(&requested).unwrap_or_else(|error| {
        eprintln!("{}", hbr_diag::render_human(&error.diagnostic()));
        std::process::exit(2);
    });
    match path {
        HotPath::DiagRender => diag_render(),
        HotPath::PackPut => pack_put(),
        HotPath::PbxprojParse => pbxproj_parse(),
    }
    // The scratch pack dir is removed after the run (the gate reruns
    // the workload; a fixed path keeps every syscall identical).
    let _ = std::fs::remove_dir_all(std::env::temp_dir().join("hbr-bench-hot-path-pack-put"));
}
