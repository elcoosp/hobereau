# ADR-0017 — S13: pbxproj objectVersion 46-77 matrix, synchronized folders and exception sets (HM-36)

Status: accepted (HM-36 spike S13). HM-36's scope names the spike: "Differences
across objectVersion 46-77 incl. synchronized folders and exception sets", and
the spike protocol (ROADMAP C.6) requires this ADR to name the decisions before
production code starts.

## Question

What differs across `objectVersion` 46-77 — in particular the Xcode 16
synchronized-folder objects (`PBXFileSystemSynchronizedRootGroup` and its
exception sets) — and which of those differences does the HM-36 lowering
implement, tolerate, or reject? Should the lowering ride the lossless CST or
the canonical AST view?

## Method and evidence

Web research against real-world project files and the tools that parse them
(recorded 2026-12-09; no macOS host or Xcode available in this sandbox, so no
first-party capture — the recorded fixtures are hand-written documents shaped
by these sources, pinned by the HM-36 tests):

- CocoaPods issue #12583 ("pod init failed in Xcode 16"): Xcode 16.0
  (16A242d) writes `objectVersion = 77` plus `preferredProjectObjectVersion
  = 77` and `minimizedProjectReferenceProxies = 1` on the `PBXProject`
  object; the tool ecosystem downgrades to 56 for compatibility. The
  failure mode for older parsers is exactly "unknown ISA
  `PBXFileSystemSynchronizedRootGroup`" — the new objects appear in the same
  `objects` dict, not behind a version wall.
- StackOverflow 79203974 and CocoaPods issue #12840: the beta generation of
  Xcode 16 wrote `objectVersion = 70`; the release moved to 77 and CocoaPods
  added compatibility strings for both. 70 and 77 both carry synchronized
  folders.
- fastlane issue #21653: Xcode 15 bumps projects "from version 56 to 60"
  when string catalogs are enabled — 56 is the long-stable pre-Xcode-16
  baseline, 60 the Xcode 15 bump.
- Pedro Piñera, "How synchronized groups work at the .pbxproj level"
  (pepicrft.me, 2024-07-20): `PBXFileSystemSynchronizedRootGroup` carries
  `path` (relative to the parent group), `exceptions` (a list of exception-
  set ids), `explicitFileTypes` (a dict), `explicitFolders` (a list) and an
  empty-string `sourceTree`; targets connect through a new
  `fileSystemSynchronizedGroups` property on the target object; build phases
  stay empty and "files are picked up from disk".
- "Hand-written pbxproj with synchronized folders builds fine on Xcode 26"
  (chatoverflow.dev, 2026-11-21): a ~300-line hand-written document with
  `objectVersion = 77`, one root group per source folder,
  `PBXFileSystemSynchronizedBuildFileExceptionSet` with
  `membershipExceptions = (Info.plist)` carved out of the target's
  automatic membership (paired with `GENERATE_INFOPLIST_FILE = YES`),
  `PBXTargetDependency` + `PBXContainerItemProxy` for the test-target
  dependency chain, and "Any unique 24-hex-character IDs are accepted".

### The version matrix (what the lowering must accept)

| objectVersion | Xcode generation | Lowering behavior |
|---|---|---|
| 46 | legacy floor (pre-2014 documents still in the wild) | accepted; no new objects |
| 54, 56 | Xcode 13/14 baseline (56 = the ecosystem's downgrade target) | accepted |
| 60 | Xcode 15 (string catalogs) | accepted |
| 70 | Xcode 16 beta (synchronized folders) | accepted; synchronized lowering active |
| 77 | Xcode 16.0+ through Xcode 26 (synchronized folders; `preferredProjectObjectVersion`, `minimizedProjectReferenceProxies`, `XCODE_VERSION_MAJOR = 1600`-style attributes) | accepted; synchronized lowering active; the new PBXProject fields are tolerated (read if present, never required) |

The HM-35 header summary already accepts the 46-77 range as strings. The
lowering gates behavior on object *shape*, not on the version number: an
`objectVersion` outside the documented set (and outside 46-77) fails closed
with a diagnostic naming the value, because a version we cannot map means
object semantics we cannot promise. Inside the range, synchronized objects
lower regardless of the exact number (a 70 document and a 77 document carry
the same object shapes).

Upstream drift note (post-plan snapshot): Apple announced `project.xcproj`
— a JSON project format replacing `project.pbxproj` as the default — with
Xcode 27.2. That format is outside the HM-36 range (46-77) and outside
phase-1 scope; it belongs to the annual-compatibility milestones (HM-127)
and is recorded here so the drift is not silent.

### Synchronized folders (objectVersion 70/77)

- `PBXFileSystemSynchronizedRootGroup`: `path` names the on-disk folder
  relative to the *parent group's* resolved directory; `sourceTree` is an
  empty string; `exceptions` lists
  `PBXFileSystemSynchronizedBuildFileExceptionSet` (per-target file
  exceptions: `membershipExceptions` names files carved out of that
  target's automatic membership, `target` names the target the set applies
  to) and `PBXFileSystemSynchronizedFolderExceptionSet` (the same shape for
  whole subfolders) by id; `explicitFileTypes`/`explicitFolders` override
  file typing and folder treatment and are tolerated-but-not-lowered (no
  phase-1 consumer).
- Membership is *include everything under the folder, minus the target's
  exception sets*. The exceptions REMOVE files from the target; they do not
  add files to targets the folder is not attached to. A file named in
  `membershipExceptions` of a set whose target is T is excluded from T
  alone; other targets attached to the same group keep it.
- The sources/resources of a target attached to a synchronized group come
  from the enumeration of the real directory (deterministic: sorted walk,
  all files except the carve-outs), not from any build-phase list — the
  phases of such targets stay empty.
- `PBXGroup` and `PBXFileReference` objects continue to exist alongside
  synchronized groups; the graph resolution treats a synchronized root
  group as a group whose directory is fixed by its `path`.

### Container item proxies and package references (all versions)

- `PBXTargetDependency.target` names a target of the same document (the
  local edge). `PBXTargetDependency.targetProxy` names a
  `PBXContainerItemProxy` (`containerPortal` → the other project's
  PBXFileReference/PBXProject wrapper in *this* document, `proxyType`
  (1 = target dependency), `remoteGlobalIDString` → the referenced target's
  id in *that* project's namespace, `remoteInfo` → its name). The remote id
  is unresolvable from this document alone; `remoteInfo` is the resolvable
  name. A proxy with a broken field or an unresolvable `containerPortal`
  yields a typed diagnostic, never a silent skip (HM-36 A4).
- Swift packages: `XCRemoteSwiftPackageReference` (`repositoryURL`,
  `requirement` dict with `kind` = `exactVersion | range | branch |
  upToNextMajorVersion | upToNextMinorVersion | minimumVersion` and the
  matching version/branch fields), `XCLocalSwiftPackageReference`
  (`relativePath`), `XCSwiftPackageProductDependency` (`package` → the
  reference, `productName`). Targets carry `packageProductDependencies`;
  build files may carry `productRef`. Unknown requirement kinds fail closed.

## Decision

1. **The lowering rides the canonical AST view (`Cst::to_ast` /
   `PlistValue`), not the CST.** The v1 importer (`import_targets_from_ast`)
   already consumes the AST view, the v1 goldens pin it, and every HM-36
   object-graph walk (isa lookups, group ancestry) is dict-shape work the
   `BTreeMap` view serves directly. Span-carrying lowering diagnostics would
   require threading byte ranges through every accessor for one
   diagnostic's benefit; HM-36's lowering errors name the offending object
   id in the message instead (the existing `HBR-0407` shape). The CST stays
   the writer-side seam for HM-110 (xcodegen). Cost: an
   `InvalidObject` diagnostic cannot point at the source byte; accepted,
   and recorded as the follow-up seam if a user-visible need appears.
2. **Behavior gates on object shape, version numbers gate nothing.**
   Documents with `objectVersion` 46-77 (the HM-35-accepted range) lower
   with the same rules; the version matrix above is pinned by fixtures. An
   `objectVersion` outside 46-77 fails closed (`HBR-0425`), because the
   object semantics of an unmapped version cannot be promised. The new-in-77
   PBXProject fields (`preferredProjectObjectVersion`,
   `minimizedProjectReferenceProxies`) are tolerated.
3. **Unknown isa kinds are recorded, not fatal; unknown product types are
   fatal (A1, unchanged).** Real documents contain isa kinds the phase-1
   lowering does not consume (`PBXBuildRule`, `XCVersionGroup`, …); a
   fail-closed walk would reject every real project. The object graph keeps
   them in an `unknown_isas` set (sorted, deduped) surfaced by the lowering
   report; objects the lowering *consumes* must resolve (references broken
   = `HBR-0407`). Product types stay the closed A1 set: unknown →
   `HBR-0408`, missing on a native target → `HBR-0408`.
4. **`PBXAggregateTarget` lowers with an additive `Product::Aggregate`
   model kind** (the tenth product; the HM-18 doc line "nine kinds" grows to
   ten — an additive, `non_exhaustive`-anticipated change, reported in the
   PR body). Aggregate targets carry no productType and no product; they
   exist to batch dependency edges, which is exactly what the model needs
   them for. **`PBXLegacyTarget` is rejected** with `HBR-0420` (the scope:
   "legacy targets rejected"): external build tools are the trust-model
   territory of HM-52, and a build tool path in a project file is a
   non-hermetic input P1 forbids by default.
5. **sourceTree resolves to five typed renderings** (A3, goldens per kind):
   `""`/`"<group>"`/`SOURCE_ROOT` → `@repo/<rel>` (group ancestry relative
   to the project root), `SDKROOT` → `@sdk/<rel>`, `DEVELOPER_DIR` →
   `@toolchain/<rel>`, `BUILT_PRODUCTS_DIR` → `@products/<rel>` (a
   pbxproj-level namespace naming build products; the consuming milestone
   maps it onto the configured build dir), and `"<absolute>"` → a typed
   absolute path kept verbatim and *never* rendered as a hermetic token
   (P1: tokens never contain absolute paths — the honest representation is
   a distinct variant downstream consumers reject when keying). An unknown
   or unresolvable sourceTree yields `HBR-0421`.
6. **Synchronized groups enumerate the real directory at import** (A2):
   `import_project`/`import_targets`-level lowering takes the project root
   (the directory containing the `.xcodeproj`), resolves the group's parent
   chain, walks the folder with a sorted deterministic enumeration, applies
   the target's exception sets (file sets remove named files, folder sets
   remove named subtrees), and produces the sources/resources lists.
   Enumeration failures (missing folder, unreadable, path escaping the
   root) fail closed with `HBR-0424`. The pure-text entry points keep
   working; a synchronized group without a root is a typed diagnostic, not
   a silent skip.
7. **Cross-project container proxies resolve through `remoteInfo`** (A4):
   a well-formed proxy lowers as a `Dependency` of kind
   `DependencyKind::Product` named by the proxy's `remoteInfo` (the model
   documents that kind as "a product of another package or project");
   `containerPortal` is resolved far enough to name the other project
   (diagnostic if it dangles). A proxy with missing/broken fields yields
   `HBR-0423`. The referenced target's *id* stays unresolvable from this
   document by construction (a different namespace); the name is the
   contract.
8. **Swift package references lower into the model's package/product
   dependency kinds**: `XCSwiftPackageProductDependency` →
   `DependencyKind::Package` edges on the target (via
   `packageProductDependencies` and build files' `productRef`); the remote
   reference's `repositoryURL`/`requirement` parse into a typed requirement
   enum, unknown kinds fail closed (`HBR-0422`). Fetch/lock resolution
   stays HM-22's; this milestone parses and represents.
9. **New diagnostics continue the pbxproj block** (`HBR-0420..0499`
   already allocated to this crate): 0420 legacy target, 0421 sourceTree,
   0422 package requirement, 0423 container proxy, 0424 synchronized
   enumeration, 0425 unmapped objectVersion. Append-only; nothing
   renumbered.

## Consequences

- HM-36 lowers real Xcode 16-era projects (synchronized folders are the
  default for new Xcode projects) without any macOS dependency, and the
  goldens pin every sourceTree kind (A3) and the exception semantics (A2).
- The lowering reports (not fails on) unknown isa kinds; consumers that
  need exhaustive coverage get the report in the lowering summary. The
  closed product-type set keeps A1's fail-closed contract.
- `@products/<rel>` and the typed-absolute variant are pbxproj-level
  renderings; the graph/compile milestones map or reject them when they
  become action inputs (P1 enforcement stays at the hbr-fs token layer).
- The version matrix and the synchronized-object shapes are pinned by
  hand-written fixtures shaped from the recorded sources above; the first
  real-corpus macOS session (HM-33's nightly job, HM-120 corpus expansion)
  replaces them with captured Xcode documents.
- Xcode 27.2's `project.xcproj` JSON format is out of range and out of
  scope; HM-127 owns the compatibility canary.
