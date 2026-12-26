//! HM-101 real-toolchain tier (T3) — the `#[cfg(feature = "corpus")]`
//! `#[ignore]`d body (ARCHITECTURE A.12: the per-crate `corpus` tier runs
//! in the nightly macOS job only; the session gates never run it).
//!
//! The body drives the REAL `/usr/bin/xar` — the Apple archive tool the
//! real `Xcode.xip` containers are built with — over a synthetic pbzx
//! payload. The TOC it writes carries the real grammar the fixture
//! builder never emits: a top-level TOC checksum, property elements
//! (`inode`, `mode`, `user`, times), an `<ea>` extended-attribute block,
//! `<encoding style>` attributes, and separate `archived-`/`extracted-`
//! checksums. Importing the archive proves `parse_toc` accepts the real
//! container end to end, and the extracted tree matches the fixture
//! tree's report.

#[cfg(feature = "corpus")]
mod t3 {
    use hbr_exec::{RealDriver, ToolDriver as _, ToolRequest};
    use hbr_fixtures::xip::{cpio, iphoneos_sdk_tree, pbzx};
    use hbr_sdk::import_archive;

    /// HM-101 A1 (the real-toolchain half): "sdk import from a fixture
    /// archive extracts into a fingerprinted directory and no export
    /// command exists." — the archive here is built by Apple's real
    /// `xar`, not the fixture encoder, and the import must land the same
    /// SDK tree.
    #[ignore = "T3 real xar: needs Apple's /usr/bin/xar; run with --features corpus -- --ignored"]
    #[test]
    fn a_real_xar_container_imports_through_the_parser() {
        let driver = RealDriver::new();
        let work = tempfile::tempdir().expect("the work dir creates");
        let cache = tempfile::tempdir().expect("the cache root creates");
        let payload = pbzx(&[&cpio(&iphoneos_sdk_tree())]);
        std::fs::write(work.path().join("payload"), &payload).expect("the payload writes");
        let response = driver
            .run(&ToolRequest::new(
                &[
                    "/usr/bin/xar",
                    "-cf",
                    "real-xar.xip",
                    "--compression=none",
                    "payload",
                ],
                work.path(),
                "t3-real-xar",
            ))
            .expect("the real xar runs through the driver seam");
        assert_eq!(
            response.exit,
            0,
            "xar -cf succeeds (stderr: {})",
            String::from_utf8_lossy(&response.stderr)
        );
        let archive = work.path().join("real-xar.xip");
        assert!(archive.is_file(), "the real xar archive landed");

        let report =
            import_archive(&archive, cache.path()).expect("the real xar container imports");
        assert_eq!(report.files, 2, "the SDK tree's files extracted");
        assert_eq!(report.symlinks, 1, "the SDK tree's symlink extracted");
        assert_eq!(
            report.top_level,
            vec!["iPhoneOS.sdk".to_owned()],
            "the SDK root name is the top-level entry"
        );
        let destination = cache.path().join(&report.destination);
        assert!(
            destination.join("iPhoneOS.sdk/SDKSettings.plist").is_file(),
            "the extracted plist landed under the fingerprinted directory"
        );
        let marker = destination.join("hobereau-sdk-import.json");
        assert!(marker.is_file(), "the import marker landed");
    }
}
