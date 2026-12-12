//! HM-63 slice a (A1) demo: the pack store's crash-safe append over the
//! real on-disk pack file. The demo opens a `PackStore` over a temp cache,
//! appends two blobs (each a clean temp-stage + atomic rename), reads them
//! back, then simulates a crash mid-append of a third blob by writing a
//! TORN `pack.pack.tmp` directly and reopens — showing reads observe the
//! old committed pack (the first two blobs), never the torn object. No
//! macOS toolchain is consulted; the pack is the real on-disk file on
//! Linux.
//!
//! Run: `cargo run -p hbr-cas --example cas_packs`

use std::path::PathBuf;

use hbr_cas::{Digest, Get, PackStore};

/// A scratch cache dir for the demo (fresh per run).
fn cache_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-cas-packs-demo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn main() {
    let dir = cache_dir();
    let mut store = PackStore::open(&dir).expect("open pack store");
    println!("hbr-cas HM-63 slice a demo — crash-safe pack append\n");

    let one = Digest::of_bytes(b"pack-payload-one");
    let two = Digest::of_bytes(b"pack-payload-two");
    store
        .append(&[(&one, b"pack-payload-one"), (&two, b"pack-payload-two")])
        .expect("append two blobs");
    print!("- get(one): ");
    match store.get(&one).expect("get one") {
        Get::Hit(b) => println!("Hit ({} bytes)", b.len()),
        Get::Miss => println!("Miss"),
    }
    print!("- get(two): ");
    match store.get(&two).expect("get two") {
        Get::Hit(b) => println!("Hit ({} bytes)", b.len()),
        Get::Miss => println!("Miss"),
    }
    println!("- committed pack: {} entries", store.len());

    // Simulate a crash mid-append of a third blob: write a TORN
    // `pack.pack.tmp` directly (the new record's digest + length header +
    // only part of the data). A crashed writer leaves exactly this.
    let three = Digest::of_bytes(b"pack-payload-three");
    let mut torn = Vec::new();
    torn.extend_from_slice(three.as_bytes());
    torn.extend_from_slice(&18u32.to_be_bytes()); // declared length
    torn.extend_from_slice(b"pack-pay"); // only 8 of the 18 declared bytes
    std::fs::write(store.tmp_path(), &torn).expect("write torn temp (simulated crash)");

    // Recovery: reopen. The stale torn temp is removed; the committed pack
    // (one + two) is scanned whole.
    let store = PackStore::open(&dir).expect("reopen after crash");
    print!("- after crash, get(one): ");
    match store.get(&one).expect("get one after crash") {
        Get::Hit(_) => println!("Hit (the OLD committed pack survived)"),
        Get::Miss => println!("Miss"),
    }
    print!("- after crash, get(three): ");
    match store.get(&three).expect("get three after crash") {
        Get::Hit(_) => println!("Hit (UNEXPECTED — torn object leaked!)"),
        Get::Miss => println!("Miss (the crashed append never committed — never torn)"),
    }
    println!("- committed pack after crash: {} entries", store.len());

    let _ = std::fs::remove_dir_all(&dir);
    println!(
        "\ndemo complete: reads after the crash observed the old committed pack, never the torn object."
    );
}
