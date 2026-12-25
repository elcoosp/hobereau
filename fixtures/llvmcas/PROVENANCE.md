# Provenance — fixtures/llvmcas

`remarks_miss.txt` and `remarks_hit.txt` are a **primary recording** of the
real `swiftc -Rcache-compile-job` remark stream on macOS arm64, captured by
HM-61's T3 slice (ROADMAP C.7: "recorded fixtures must carry tool version
stamps").

- Recorded: 2026-12-25, macOS 26.6.2 (25G83), Xcode 26.4 (17E192),
  Apple Swift version 6.3 (swiftlang-6.3.0.123.5 clang-2100.0.123.102),
  target arm64-apple-macosx26.0.
- Recording commands (a scratch checkout root `/private/tmp/a4rec/root`
  mapped to the `/__repo__` anchor by the driver's `-scanner-prefix-map`,
  which is what makes the per-file key checkout-root free, ADR-0019):

  ```sh
  # miss run (fresh CAS): remarks_miss.txt
  swiftc -explicit-module-build -cache-compile-job \
    -cas-path /private/tmp/a4rec/cas \
    -scanner-prefix-map /private/tmp/a4rec/root=/__repo__ \
    -Xfrontend -Rcache-compile-job \
    -c -parse-as-library \
    /private/tmp/a4rec/root/Sources/app/alpha.swift \
    /private/tmp/a4rec/root/Sources/app/beta.swift

  # hit run (same CAS): remarks_hit.txt
  swiftc -explicit-module-build -cache-compile-job \
    -cas-path /private/tmp/a4rec/cas \
    -scanner-prefix-map /private/tmp/a4rec/root=/__repo__ \
    -Xfrontend -Rcache-compile-job \
    -c -parse-as-library \
    /private/tmp/a4rec/root/Sources/app/alpha.swift \
    /private/tmp/a4rec/root/Sources/app/beta.swift
  ```

- The two files are verbatim stderr from those runs. The paths are
  repo-relative (`/__repo__/Sources/app/*.swift`, `alpha.o`, `beta.o`) — no
  host checkout path, no wall-clock.
- The real stream is the compiler's **diagnostic** remark form, not LLVM
  remark YAML:

  ```text
  <unknown>:0: remark: cache miss for input file '<path>': key '<casid>'
  <unknown>:0: remark: replay output file '<path>': key '<casid>'
  ```

  A miss names the input file; a hit (a replayed cache result) names each
  replayed output file, plus the `<cached-diagnostics>` pseudo-output that
  `parse_compile_cache_remarks` drops. The compiler also defines
  `cache hit for input file '<path>'` (`diag::output_cache_hit`, emitted by
  `CachingUtils.cpp`), which the parser accepts as a hit too.
- The previous `remarks.yaml` was a **representative synthetic sample**
  constructed 2026-12-12 from secondary sources (the SE-0547 pitch, the
  SwiftPM compilation-caching PR #10246 and the LLVM CAS plugin API); it
  assumed LLVM remark YAML, which the real toolchain does not emit for
  `-Rcache-compile-job`. It was replaced by this primary recording.
- The miss/hit CASIDs above are the compiler's own content-addressed keys;
  they are not host-specific and carry no timestamp.
