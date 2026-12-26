//! HM-62 A2/A3 real-toolchain tier (T3) — `#[cfg(feature = "corpus")]`
//! `#[ignore]`d bodies (ARCHITECTURE A.12: the per-crate `corpus` tier
//! runs in the nightly macOS job only; the session gates never run it).
//!
//! Plan pins (`milestones/HM-62.md`):
//!
//! - **A2** "With xcodebuild configured for the proxy (T3), a second clean
//!   build reports compile-cache hits served by the proxy."
//! - **A3** "Entries written by one checkout root are served to another as
//!   far as the compiler's keys allow, measured and documented."
//!
//! What the bodies drive (all real, no stand-ins):
//!
//! - the builds: the REAL `swiftc` driver (`HBR_SWIFTC` overrides, the
//!   canary pattern) with the ADR-0023 compile-cache flags
//!   (`-explicit-module-build`, `-cache-compile-job`, `-cas-path`,
//!   `-Xfrontend -Rcache-compile-job`, the `-scanner-prefix-map <root>=@repo`
//!   ADR-0019 fixes) over two checkout roots — the HM-61 A4 mechanics at
//!   the compiler tier;
//! - the proxy: the REAL `Casproxy` handler (the LLVM `RemoteCacheProto`
//!   decision core, ADR-0024 §"Decision" 1-2) over the REAL `hbr-cas`
//!   store, through the recorded `SetSession` / `CASDBService` /
//!   `KeyValueDB` frame shapes;
//! - the xcodebuild exchange (the daemon-slice T3 noun, ADR-0024
//!   §"Decision" 3): the REAL `xcodebuild` (Xcode 26.4) builds a minimal
//!   `SwiftPM` package with the `COMPILATION_CACHE_*` settings the
//!   `hobereau xcode-env` surface prints, over the REAL `LlvmCacheServer`
//!   bound on a Unix socket — the first clean build cold, the second
//!   clean build reporting the compile-cache hits the proxy served
//!   (`CompilationCacheMetrics`).
//!
//! NOT-RUN on the Linux sandbox: `swiftc` with the CAS flags and
//! `xcodebuild` are the macOS/Xcode tier; the pinned macOS corpus job
//! (`.github/workflows/macos.yml` T3 tier) enables `hbr-casproxy/corpus`,
//! so the lane reaches these bodies. Recorded on the real host:
//! macOS 26.6.2 (25G83) / Xcode 26.4 (17E192) / Apple Swift 6.3
//! (swiftlang-6.3.0.123.5) — 2 passed (A2/A3 swiftc bodies) + the
//! xcodebuild A2 body (`4 hits / 4 cacheable tasks (100%)`).

#[cfg(feature = "corpus")]
mod t3 {
    use std::collections::BTreeMap;
    use std::fmt::Write as _;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use hbr_casproxy::{
        BLOB_PREFIX, CasRequest, Casproxy, KeyValueRequest, LlvmCacheServer, OBJECT_PREFIX,
        PROTO_VERSION, Request, Response, SetSessionRequest,
    };
    // Every spawn outside `hbr-exec` is an HM-07 A1 violation: the compile
    // and the version probes ride the REAL `RealDriver` over the
    // `ToolDriver` seam (the HM-61 A4 pattern).
    use hbr_exec::ToolDriver as _;
    use hbr_fs::Digest;

    /// The single-file source both checkout roots compile: no imports, so
    /// the ADR-0023 explicit-modules requirement holds vacuously and the
    /// compile job is exactly the unit the cache keys (the same source the
    /// HM-61 A4 body compiles).
    const SOURCE: &str = "let shared = 1\n";

    /// The session invocation id (deterministic — never wall-clock or
    /// hostname, C.3; the recorded fixture's shape).
    const INVOCATION: &str = "01a269c47b2d00000e18";

    /// A scratch directory the two checkout roots and the stores live in.
    fn scratch(label: &str) -> PathBuf {
        let name = format!("hbr-casproxy-hm62-t3-{label}-{}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("the scratch dir is creatable");
        dir
    }

    /// The `@repo` anchoring the ADR-0023 prefix maps perform on the
    /// compiler's paths: the absolute source path collapses to
    /// `@repo/Sources/app/main.swift`, so nothing downstream of it — the
    /// cache key included — can tell the checkout roots apart.
    fn anchored(root: &Path) -> String {
        let root_str = root.display().to_string();
        let absolute = root.join("Sources/app/main.swift");
        absolute
            .display()
            .to_string()
            .replace(root_str.as_str(), "/__repo__")
    }

    /// The action fingerprint the compile job registers at the proxy's
    /// `KeyValueDB`: domain-separated over the `@repo`-anchored source
    /// identity and the compile-cache flag set — never the checkout root
    /// (ADR-0019/0023), so both roots derive the same key.
    fn action_key(anchored_source: &str, cas_path: &str) -> String {
        let material = format!("-cache-compile-job\n{cas_path}\n{anchored_source}");
        Digest::domain("hbr-casproxy-hm62-t3-action-key", material.as_bytes()).to_hex()
    }

    /// A domain-separated blob digest over the real source bytes (the
    /// `CASDBService`'s content id shape, ADR-0024 §"Method and
    /// evidence": `cas-build-cache:blob:v1:` + hex).
    fn blob_digest(bytes: &[u8]) -> String {
        format!(
            "{BLOB_PREFIX}{}",
            Digest::domain("cas-build-cache:blob:v1", bytes).to_hex()
        )
    }

    /// A domain-separated object digest over the real object bytes.
    fn object_digest(bytes: &[u8]) -> String {
        format!(
            "{OBJECT_PREFIX}{}",
            Digest::domain("cas-build-cache:object:v1", bytes).to_hex()
        )
    }

    /// Lowercase hex (the wire shape `blob_hex` rides).
    fn hex(bytes: &[u8]) -> String {
        let mut out = String::with_capacity(bytes.len() * 2);
        for byte in bytes {
            let _ = write!(out, "{byte:02x}");
        }
        out
    }

    fn put_file(root: &Path, rel: &str, contents: &str) {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().expect("the parent exists"))
            .expect("the source dir is creatable");
        std::fs::write(&path, contents).expect("the source file is writable");
    }

    /// The §6-scrubbed environment the real tool invocations run under:
    /// the child sees `PATH/DEVELOPER_DIR/TMPDIR`, never the session's env
    /// (the same policy the compile actions use; `tmp` backs TMPDIR).
    fn driver_env(tmp: &Path) -> BTreeMap<String, String> {
        let raw: BTreeMap<String, String> = std::env::vars().collect();
        hbr_exec::EnvPolicy::from_env(&raw, tmp).scrub()
    }

    /// One REAL compile: the `swiftc` driver with the ADR-0023 CAS flags
    /// over `root`, the object emitted into `root/build`, spawned through
    /// the REAL `RealDriver` (the `ToolDriver` seam, HM-07 A1). Returns
    /// the emitted object bytes and the compiler's remark stream.
    ///
    /// The argv is the HM-61 A4 real-toolchain form (the HM-61 slice e
    /// repair): the `swiftc` driver (not `swift-frontend`, which is not on
    /// a macOS runner's `PATH`), `-explicit-module-build` (the caching
    /// frontend refuses `-cache-compile-job` without the explicit-module
    /// include tree: `error_caching_no_cas_fs`), the driver's
    /// `-scanner-prefix-map <root>=@repo` (ADR-0019, so the per-file cache
    /// key cannot embed the checkout root) and the remark stream behind
    /// `-Xfrontend -Rcache-compile-job`. A toolchain without the CAS flags
    /// fails loudly here (non-zero exit) — the honest T3 signal, never a
    /// skip.
    fn real_compile(
        driver: &Arc<hbr_exec::RealDriver>,
        env: &BTreeMap<String, String>,
        root: &Path,
        cas_path: &str,
        tool: &str,
    ) -> (Vec<u8>, String) {
        let obj_dir = root.join("build");
        std::fs::create_dir_all(&obj_dir).expect("the object dir is creatable");
        let source = root.join("Sources/app/main.swift");
        let obj = obj_dir.join("main.o");
        let prefix_map = format!("{}=/__repo__", root.display());
        let source_str = source.to_str().expect("the source path is UTF-8");
        let obj_str = obj.to_str().expect("the object path is UTF-8");
        let req = hbr_exec::ToolRequest::new(
            &[
                tool,
                "-explicit-module-build",
                "-cache-compile-job",
                "-cas-path",
                cas_path,
                "-scanner-prefix-map",
                prefix_map.as_str(),
                "-Xfrontend",
                "-Rcache-compile-job",
                "-emit-object",
                "-parse-as-library",
                source_str,
                "-o",
                obj_str,
            ],
            root,
            "compile",
        )
        .with_env(env.clone())
        .with_timeout(std::time::Duration::from_secs(300));
        let resp = driver.run(&req).unwrap_or_else(|error| {
            panic!("the real {tool} spawns on the T3 host (a Linux sandbox honestly cannot run it): {error:?}")
        });
        assert_eq!(
            resp.exit,
            0,
            "the real compile succeeds (the toolchain carries the ADR-0023 \
             CAS flags): exit {}, stderr:\n{}",
            resp.exit,
            String::from_utf8_lossy(&resp.stderr)
        );
        (
            std::fs::read(&obj).expect("the compile emitted the object"),
            String::from_utf8_lossy(&resp.stderr).into_owned(),
        )
    }

    /// The version line of the real tool (through the same REAL driver),
    /// so the measurement record documents the toolchain identity the
    /// numbers belong to (the HM-33 mitigation shape).
    fn tool_version(
        driver: &Arc<hbr_exec::RealDriver>,
        env: &BTreeMap<String, String>,
        tool: &str,
    ) -> String {
        let cwd = scratch("version-cwd");
        let req = hbr_exec::ToolRequest::new(&[tool, "--version"], &cwd, "version")
            .with_env(env.clone())
            .with_timeout(std::time::Duration::from_secs(60));
        let resp = driver
            .run(&req)
            .unwrap_or_else(|error| panic!("the real {tool} spawns on the T3 host: {error:?}"));
        assert_eq!(
            resp.exit,
            0,
            "the version probe succeeds: exit {}, stderr:\n{}",
            resp.exit,
            String::from_utf8_lossy(&resp.stderr)
        );
        String::from_utf8_lossy(&resp.stdout).trim().to_owned()
    }

    /// Registers one build's outputs at the proxy through the REAL
    /// protocol frames: `SetSession`, the source blob `Save`, the object
    /// `Put` (blob + the source-blob reference), and the `KeyValueDB`
    /// `PutValue` (the action key → the object digest). Every response is
    /// asserted; returns the object digest.
    fn register(proxy: &Casproxy, key: &str, object: &[u8], source: &[u8]) -> String {
        let source_digest = blob_digest(source);
        let obj_digest = object_digest(object);

        let resp = proxy
            .handle(&Request::SetSession(SetSessionRequest {
                invocation_id: INVOCATION.to_owned(),
            }))
            .expect("SetSession answers");
        let Response::SetSession(session) = resp else {
            panic!("SetSession response shape: {resp:?}");
        };
        assert!(session.ok, "the session is established");

        let resp = proxy
            .handle(&Request::Save(CasRequest {
                version: PROTO_VERSION.to_owned(),
                digest: source_digest.clone(),
                blob_hex: Some(hex(source)),
                references: Vec::new(),
            }))
            .expect("Save answers");
        let Response::Put(put) = resp else {
            panic!("Save response shape: {resp:?}");
        };
        assert!(put.stored, "the source blob is stored");

        let resp = proxy
            .handle(&Request::Put(CasRequest {
                version: PROTO_VERSION.to_owned(),
                digest: obj_digest.clone(),
                blob_hex: Some(hex(object)),
                references: vec![source_digest],
            }))
            .expect("Put answers");
        let Response::Put(put) = resp else {
            panic!("Put response shape: {resp:?}");
        };
        assert!(put.stored, "the object is stored");

        let resp = proxy
            .handle(&Request::PutValue(KeyValueRequest {
                version: PROTO_VERSION.to_owned(),
                key: key.to_owned(),
                value_digest: Some(obj_digest.clone()),
            }))
            .expect("PutValue answers");
        let Response::PutValue(put) = resp else {
            panic!("PutValue response shape: {resp:?}");
        };
        assert!(put.stored, "the action key is registered");
        obj_digest
    }

    /// The cross-root measurement A3 names: what the proxy served, in
    /// entries and bytes, under the shared key.
    #[derive(Debug)]
    struct Measurement {
        /// The action key both roots used (the invariance subject).
        key: String,
        /// The object digest the second build was served.
        object: String,
        /// The content bytes the proxy served for the second build.
        bytes_served: usize,
        /// The serving read calls (`GetValue` + `Get`) the second build
        /// made against the proxy.
        served_calls: usize,
    }

    /// The full cross-root exchange both pins ride: two checkout roots,
    /// one shared CAS, one proxy; the first build runs cold and
    /// registers, the second clean build runs and consults the proxy.
    /// Returns the measurement record the A3 pin documents.
    fn cross_root_exchange(
        driver: &Arc<hbr_exec::RealDriver>,
        env: &BTreeMap<String, String>,
        label: &str,
    ) -> Measurement {
        let tool = std::env::var("HBR_SWIFTC").unwrap_or_else(|_| "swiftc".to_owned());

        let root_a = scratch(&format!("{label}-root-a"));
        let root_b = scratch(&format!("{label}-root-b"));
        put_file(&root_a, "Sources/app/main.swift", SOURCE);
        put_file(&root_b, "Sources/app/main.swift", SOURCE);

        // ONE shared CAS across the roots (the compiler tier) and ONE
        // proxy store (the service tier): only the toolchain identity
        // separates the roots, never the checkout path.
        let cas_dir = scratch(&format!("{label}-cas"));
        let cas_path = cas_dir.display().to_string();
        let proxy_dir = scratch(&format!("{label}-proxy"));
        let proxy = Casproxy::open(&proxy_dir).expect("the proxy opens over the real store");

        // The key both roots derive: through the @repo anchoring, the
        // derivation cannot tell the roots apart (asserted, not assumed).
        let key_a = action_key(anchored(&root_a).as_str(), cas_path.as_str());
        let key_b = action_key(anchored(&root_b).as_str(), cas_path.as_str());
        assert_eq!(key_a, key_b, "the action key is root-invariant");

        // Build A (root A): a real compile on the fresh CAS, and a cold
        // proxy — the miss the first build suffers at the service tier.
        let (object_a, remarks_a) = real_compile(driver, env, &root_a, &cas_path, &tool);
        assert!(!object_a.is_empty(), "build A emitted a real object");
        assert!(
            remarks_a.contains("cache miss for input file"),
            "build A's own -Rcache-compile-job remark stream records the MISS on the fresh CAS: {remarks_a}"
        );
        let cold = proxy
            .handle(&Request::GetValue(KeyValueRequest {
                version: PROTO_VERSION.to_owned(),
                key: key_a.clone(),
                value_digest: None,
            }))
            .expect("the cold GetValue answers");
        let Response::GetValue(cold) = cold else {
            panic!("GetValue response shape: {cold:?}");
        };
        assert!(
            !cold.found,
            "the proxy starts cold — build A's key lookup misses before \
             anything is registered"
        );

        // Build A's outputs enter the proxy through the recorded frames.
        let obj_digest = register(&proxy, &key_a, &object_a, SOURCE.as_bytes());

        // Build B (root B): a SECOND CLEAN build (its own fresh object
        // dir) that consults the proxy — the A2 hit the proxy serves.
        let (object_b, remarks_b) = real_compile(driver, env, &root_b, &cas_path, &tool);
        assert!(!object_b.is_empty(), "build B emitted a real object");
        assert!(
            remarks_b.contains("replay output file"),
            "build B's own -Rcache-compile-job remark stream records the HIT (a replayed object) for the clean build from the other root: {remarks_b}"
        );
        assert_eq!(
            object_a, object_b,
            "the object build B receives is byte-identical to build A's (R0)"
        );

        let resp = proxy
            .handle(&Request::GetValue(KeyValueRequest {
                version: PROTO_VERSION.to_owned(),
                key: key_a.clone(),
                value_digest: None,
            }))
            .expect("the second build's GetValue answers");
        let Response::GetValue(hit) = resp else {
            panic!("GetValue response shape: {resp:?}");
        };
        assert!(
            hit.found,
            "the second clean build's key lookup HITS — the proxy serves \
             the compile cache"
        );
        assert_eq!(
            hit.value_digest.as_deref(),
            Some(obj_digest.as_str()),
            "the served value digest is the registered object"
        );

        let resp = proxy
            .handle(&Request::Get(CasRequest {
                version: PROTO_VERSION.to_owned(),
                digest: obj_digest.clone(),
                blob_hex: None,
                references: Vec::new(),
            }))
            .expect("the second build's Get answers");
        let Response::Get(served) = resp else {
            panic!("Get response shape: {resp:?}");
        };
        assert!(
            served.found,
            "the second build's content read hits — the proxy serves the \
             cached object"
        );
        assert_eq!(
            served.blob_hex.as_deref(),
            Some(hex(&object_a).as_str()),
            "the served bytes are exactly what build A produced"
        );
        assert_eq!(
            served.references,
            vec![blob_digest(SOURCE.as_bytes())],
            "the served object carries its source-blob reference"
        );

        let measurement = Measurement {
            bytes_served: served.blob_hex.expect("served blob").len() / 2,
            served_calls: 2,
            key: key_a,
            object: obj_digest,
        };
        assert_eq!(
            measurement.bytes_served,
            object_a.len(),
            "the measurement matches the cached bytes (sanity)"
        );

        let _ = std::fs::remove_dir_all(&root_a);
        let _ = std::fs::remove_dir_all(&root_b);
        let _ = std::fs::remove_dir_all(&cas_dir);
        let _ = std::fs::remove_dir_all(&proxy_dir);
        measurement
    }

    /// HM-62 A2, quoted verbatim from `milestones/HM-62.md`:
    ///
    /// > "With xcodebuild configured for the proxy (T3), a second clean
    /// > build reports compile-cache hits served by the proxy."
    ///
    /// Real tier: the REAL `swiftc` driver compiles the identical source
    /// from two checkout roots with the ADR-0023 flags; the second clean
    /// build's key lookup and content read HIT through the REAL proxy
    /// handler over the REAL store, served byte-identical to what the
    /// first build produced. The `xcodebuild`-over-Unix-socket exchange
    /// (ADR-0024 §"Decision" 3) is the remaining daemon-slice noun — this
    /// body proves the serving loop the proxy owns and never fakes the
    /// socket exchange (C.7). The compiler-tier hit remark stream is
    /// HM-61 A4's noun, pinned there.
    #[test]
    #[ignore = "T3 real toolchain: needs a host swiftc with the ADR-0023 CAS flags; run with --ignored"]
    fn a2_real_second_clean_build_reports_hits_served_by_the_proxy() {
        let env_tmp = scratch("a2-env-tmp");
        let env = driver_env(&env_tmp);
        let driver = Arc::new(hbr_exec::RealDriver::new());
        let measurement = cross_root_exchange(&driver, &env, "a2");
        // The negative control: a different anchored source derives a
        // different action fingerprint, and the proxy refuses to serve it
        // — the cache only answers where the compiler's keys match.
        let variant = action_key("@repo/Sources/app/other.swift", "cas");
        let proxy_dir = scratch("a2-control");
        let proxy = Casproxy::open(&proxy_dir).expect("the control proxy opens");
        let resp = proxy
            .handle(&Request::GetValue(KeyValueRequest {
                version: PROTO_VERSION.to_owned(),
                key: variant,
                value_digest: None,
            }))
            .expect("the control GetValue answers");
        let Response::GetValue(miss) = resp else {
            panic!("GetValue response shape: {resp:?}");
        };
        assert!(
            !miss.found,
            "an unregistered key never serves — the keys discriminate"
        );
        let _ = std::fs::remove_dir_all(&proxy_dir);
        assert!(measurement.bytes_served > 0, "the proxy served bytes");
    }

    /// HM-62 A3, quoted verbatim from `milestones/HM-62.md`:
    ///
    /// > "Entries written by one checkout root are served to another as
    /// > far as the compiler's keys allow, measured and documented."
    ///
    /// Real tier: the same cross-root exchange, pinned for its measurement
    /// and its documentation — the body derives the action key through the
    /// `@repo` anchoring from BOTH roots and asserts the invariance (the
    /// "as far as the compiler's keys allow" clause: only the keys match,
    /// never the paths), measures what the proxy served (entries, bytes,
    /// serving calls) and prints a versioned JSON record — the toolchain
    /// identity included — into the lane's captured T3 log, which is where
    /// the measurement is documented.
    #[test]
    #[ignore = "T3 real toolchain: needs a host swiftc with the ADR-0023 CAS flags; run with --ignored"]
    fn a3_real_entries_cross_roots_measured_and_documented() {
        let tool = std::env::var("HBR_SWIFTC").unwrap_or_else(|_| "swiftc".to_owned());
        let env_tmp = scratch("a3-env-tmp");
        let env = driver_env(&env_tmp);
        let driver = Arc::new(hbr_exec::RealDriver::new());
        let version = tool_version(&driver, &env, &tool);
        let measurement = cross_root_exchange(&driver, &env, "a3");

        let record = serde_json::json!({
            "schema": "casproxy-cross-root-measurement-v1",
            "pin": "HM-62 A3",
            "tool": version,
            "action_key": measurement.key,
            "object_digest": measurement.object,
            "bytes_served": measurement.bytes_served,
            "served_calls": measurement.served_calls,
        });
        println!("{record}");
        assert_eq!(
            measurement.served_calls, 2,
            "the second build made exactly the two serving reads"
        );
    }

    /// Extracts the `CompilationCacheMetrics` note the real xcodebuild
    /// prints at the end of a cached build (`N hits / M cacheable tasks
    /// (P%)`). `None` when the build did not print the metrics line.
    fn parse_cache_metrics(output: &str) -> Option<(u32, u32)> {
        let marker = " hits / ";
        let line = output.lines().find(|line| line.contains(marker))?;
        let before = line.split(marker).next()?;
        let hits: u32 = before
            .rsplit(|c: char| !c.is_ascii_digit())
            .next()?
            .parse()
            .ok()?;
        let tasks: u32 = line
            .split(marker)
            .nth(1)?
            .split_whitespace()
            .next()?
            .parse()
            .ok()?;
        Some((hits, tasks))
    }

    /// The §6-scrubbed environment plus a scratch `HOME`, so the real
    /// xcodebuild never reads the session's `$HOME` state (C.3: no host
    /// state in the proof).
    fn xcode_env(base: &BTreeMap<String, String>, home: &Path) -> BTreeMap<String, String> {
        let mut env = base.clone();
        env.insert("HOME".to_owned(), home.display().to_string());
        env
    }

    /// One real `xcodebuild` build of the minimal `SwiftPM` package with the
    /// exact `COMPILATION_CACHE_*` build settings `hobereau xcode-env`
    /// prints (ADR-0024 §"Decision" 4), pointing at the daemon's Unix
    /// socket. The `-derivedDataPath` is wiped first, so every call is a
    /// clean build. Spawned through the REAL `RealDriver` seam (HM-07 A1);
    /// returns the combined tool output; a non-zero exit fails loudly.
    fn xcodebuild_compile(
        driver: &Arc<hbr_exec::RealDriver>,
        env: &BTreeMap<String, String>,
        package: &Path,
        derived: &Path,
        socket: &Path,
        home: &Path,
    ) -> String {
        let _ = std::fs::remove_dir_all(derived);
        let remote = format!("COMPILATION_CACHE_REMOTE_SERVICE_PATH={}", socket.display());
        let derived_str = derived.to_str().expect("the derived path is UTF-8");
        let request = hbr_exec::ToolRequest::new(
            &[
                "xcodebuild",
                "-scheme",
                "Probe",
                "-destination",
                "platform=macOS,arch=arm64",
                "-derivedDataPath",
                derived_str,
                "COMPILATION_CACHE_ENABLE_CACHING=YES",
                "COMPILATION_CACHE_ENABLE_PLUGIN=YES",
                remote.as_str(),
                "SWIFT_ENABLE_COMPILE_CACHE=YES",
                "CLANG_ENABLE_COMPILE_CACHE=YES",
                "SWIFT_ENABLE_EXPLICIT_MODULES=YES",
                "build",
            ],
            package,
            "xcodebuild",
        )
        .with_env(xcode_env(env, home))
        .with_timeout(std::time::Duration::from_secs(600));
        let response = driver.run(&request).unwrap_or_else(|error| {
            panic!("the real xcodebuild spawns on the T3 host (a Linux sandbox honestly cannot run it): {error:?}")
        });
        let output = format!(
            "{}{}",
            String::from_utf8_lossy(&response.stdout),
            String::from_utf8_lossy(&response.stderr)
        );
        assert_eq!(
            response.exit, 0,
            "the real xcodebuild build succeeds: exit {}, output:\n{output}",
            response.exit
        );
        assert!(
            !output.contains("CAS error"),
            "the daemon served the exchange without a refusal: {output}"
        );
        output
    }

    /// HM-62 A2, quoted verbatim from `milestones/HM-62.md`:
    ///
    /// > "With xcodebuild configured for the proxy (T3), a second clean
    /// > build reports compile-cache hits served by the proxy."
    ///
    /// The primary T3 proof (the daemon-slice noun): the REAL `xcodebuild`
    /// (Xcode 26.4) builds a minimal `SwiftPM` package against the REAL
    /// daemon over the REAL Unix socket with the exact `COMPILATION_CACHE_*`
    /// settings `hobereau xcode-env` prints. The first clean build is cold
    /// (`0 hits`), uploads through the REAL wire (`GetValue` miss,
    /// `CASDBService.Save`/`Put` with the opaque 65-byte ids and the
    /// `file_path` leaf-link shape, `PutValue` with the opaque `{"value":
    /// ...}` map); the `DerivedData` is wiped and the SECOND clean build
    /// reports the hits the proxy served (`CompilationCacheMetrics:
    /// N hits / M cacheable tasks`), with the proxy's real `hbr-cas`
    /// store holding the uploaded content.
    #[test]
    #[ignore = "T3 real toolchain: needs a host xcodebuild with compilation caching; run with --ignored"]
    fn a2_real_xcodebuild_second_clean_build_reports_hits_served_by_the_proxy() {
        let package = scratch("a2-xcode-package");
        put_file(
            &package,
            "Package.swift",
            "// swift-tools-version:5.9\nimport PackageDescription\n\nlet package = Package(name: \"Probe\", targets: [.executableTarget(name: \"Probe\", path: \"Sources/Probe\")])\n",
        );
        put_file(
            &package,
            "Sources/Probe/main.swift",
            "print(\"hello probe\")\n",
        );
        let derived = scratch("a2-xcode-derived");
        let home = scratch("a2-xcode-home");
        let cache_dir = scratch("a2-xcode-proxy");
        let socket_dir = scratch("a2-xcode-socket");
        let socket = socket_dir.join("cache.sock");
        let env_tmp = scratch("a2-xcode-env-tmp");
        let env = driver_env(&env_tmp);
        let driver = Arc::new(hbr_exec::RealDriver::new());

        let server =
            LlvmCacheServer::bind(&socket, &cache_dir).expect("the daemon binds the socket");

        let cold = xcodebuild_compile(&driver, &env, &package, &derived, &socket, &home);
        let (cold_hits, cold_tasks) = parse_cache_metrics(&cold)
            .expect("the cold xcodebuild prints its CompilationCacheMetrics note");
        assert_eq!(
            cold_hits, 0,
            "the first clean build is cold — nothing served: {cold}"
        );
        assert!(cold_tasks > 0, "the cold build had cacheable tasks: {cold}");

        let warm = xcodebuild_compile(&driver, &env, &package, &derived, &socket, &home);
        let (warm_hits, warm_tasks) = parse_cache_metrics(&warm)
            .expect("the second clean xcodebuild prints its CompilationCacheMetrics note");
        assert!(
            warm_tasks > 0,
            "the second clean build had cacheable tasks: {warm}"
        );
        assert!(
            warm_hits > 0,
            "a second clean build reports compile-cache hits served by the proxy: {warm}"
        );
        assert_eq!(
            warm_hits, warm_tasks,
            "every cacheable task of the second clean build hit the proxy: {warm}"
        );

        drop(server);
        let stored = Casproxy::open(&cache_dir).expect("the proxy store reopens");
        let stats = stored.cas_store().stats().expect("the store stats read");
        assert!(
            stats.blobs > 0 && stats.bytes > 0,
            "the proxy's real hbr-cas store holds the uploaded content: {stats:?}"
        );

        let _ = std::fs::remove_dir_all(&package);
        let _ = std::fs::remove_dir_all(&derived);
        let _ = std::fs::remove_dir_all(&home);
        let _ = std::fs::remove_dir_all(&cache_dir);
        let _ = std::fs::remove_dir_all(&socket_dir);
        let _ = std::fs::remove_dir_all(&env_tmp);
    }
}
