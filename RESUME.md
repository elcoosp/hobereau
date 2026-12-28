# RESUME — hobereau session state

Written after the 2026-12-28 reboot. `status.md` carries the full session
history; this is the short pointer.

## Head

`main` = `9dd56139` (feat(cli): resolve remote SwiftPM binary targets
through the checksum lane (HM-55 A4 sparkle), PR #190). Remote holds only
`main` and the open Renovate onboarding PR (#2). No worktrees, no open
branches.

## Last wave landed (2026-12-28)

- #186 HM-129 slice j — the worker serves `ActionCache` and `Execute`
  honours it.
- #187 in-package SwiftPM source directory links are followed.
- #188 iina availability macro expansion (`$AVAILABLE_$(SDK_VERSION_MAJOR)`).
- #189 SwiftPM's Objective-C resource bundle accessor.
- #190 remote SwiftPM `binaryTarget` through the checksum lane (sparkle).
- #191 HM-55 Progress-log fold.

## Corpus status (HM-55, A4 requires >= 3 external entries on macOS)

Last full `cargo xtask corpus run --attempts 2` (PR #183): 2 of 13
external (`swift-nio`, `sdwebimage`) plus the in-repo `hello-macos`.
Since then `sparkle` was reported verifying (`reproducible: true`) but the
corpus has **not** been re-measured — do that first.

## Next steps

1. `cargo xtask corpus run --attempts 2` with a private `HBR_CACHE_DIR`;
   confirm the external R0 count and fold the verdict into
   `milestones/HM-55.md`.
2. Remaining HM-55 blockers (from the agents' reports): sentry-cocoa —
   the Swift compile does not forward C preprocessor definitions to the
   Clang importer (`-Xcc -DSWIFT_PACKAGE=1`); composable-architecture —
   `SwiftSyntax` compiles `Documentation.docc` resource snippets
   (`no such module 'SwiftParser'`), SwiftPM excludes those; iina —
   `FRAMEWORK_SEARCH_PATHS` uses `$(SYSTEM_LIBRARY_DIR)`; vapor needs
   Swift tools 6.4; swiftuix has its own `compiler(>=6.3.1)` gate.
3. Still `partial`: HM-55, HM-85, HM-86, HM-102, HM-127, HM-129. HM-102 A1
   is blocked by a cross-host digest mismatch (C.9 decision pending);
   HM-85/HM-86 need a Developer ID identity; HM-127 needs the beta host;
   HM-129's T4 image lane is hardware/runner-gated.
4. The hosted `macos` CI job is never provisioned — merge on the Linux
   gate set only.
