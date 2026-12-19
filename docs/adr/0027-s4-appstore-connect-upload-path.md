# ADR-0027 — S4: the App Store Connect build upload rides the ASC API
backend (chunked, resumable); the iTMSTransporter delegation stays the
fallback variant of the same trait (HM-87)

Status: accepted (HM-87 spike S4). HM-87's scope names the spike: "ASC
build-upload API vs iTMSTransporter delegation; UploadBackend trait
{Transporter, AscApi}", and the spike protocol (ROADMAP C.6) requires this
ADR to name the decision before production code starts. This ADR records
the decision and the wire shapes the implementation pins.

## Question

Should the HM-87 upload flow (create, chunked transfer, commit, processing
poll, and the TestFlight steps that hang off the resulting build) ride the
App Store Connect REST API's `buildUploads` resource family, or delegate
to Apple's `iTMSTransporter` tool the way the notarization flow delegates
to `xcrun stapler` (HM-85 slice c) and the dmg flow to `hdiutil` (HM-86)?

## Method and evidence

Web evidence, gathered 2026-12-14 (this sandbox holds no ASC credentials
or macOS host, so no live upload was recorded; the recorded-vs-live
canary stays the T4 lane with real credentials). Every field name below
was read from Apple's own documentation pages this session:

- "Uploading Assets to App Store Connect"
  (https://developer.apple.com/documentation/appstoreconnectapi/uploading-assets-to-app-store-connect,
  read via https://developer.apple.com/tutorials/data/documentation/appstoreconnectapi/uploading-assets-to-app-store-connect.json):
  the four-step protocol — "Make an asset reservation. Upload an asset,
  potentially in multiple parts. Commit the upload. Verify that App Store
  Connect processed the asset successfully." — with the verbatim shapes:
  the reservation response carries `uploadOperations`, each
  `{"method": "PUT", "url": …, "length": …, "offset": …, "requestHeaders":
  [{"name": …, "value": …}]}`; the delivery state is
  `assetDeliveryState: {"errors": [], "state": "AWAITING_UPLOAD"}`; the
  commit is `PATCH …` with attributes `{"uploaded": true,
  "sourceFileChecksum": "<md5 of the whole file>"}`; "App Store Connect
  compares the bytes received with the total bytes you described for your
  asset in the asset reservation request"; the states move
  AWAITING_UPLOAD → COMPLETE, and "FAILED … is a terminal state"; the
  upload URLs are "unauthenticated and time-limited" with an `Expires`
  unix-timestamp query parameter; and resumability is Apple's own
  sentence: "If one part doesn't upload correctly, you can resend it at
  any time before you commit the asset" — retry covers exactly the failed
  parts, never the committed ones.
- The `buildUploads` resource family (App Store Connect API 4.1+, read
  via the /tutorials/data JSON endpoints, 2026-12-14): `BuildUpload`
  ("A multi-file upload operation for submitting an app build to App
  Store Connect"), `BuildUploadFile` ("A single file upload record within
  a build upload operation, containing the upload URL and checksum for
  verification"), `BuildUploadFileCreateRequest`,
  `BuildUploadFileUpdateRequest` ("The request body you use to commit a
  build upload file"), `BuildUploadState` ("A string that represents the
  state of a build upload"), `StateDetail` ("A resource describing import
  validation errors, warnings and information"), `Checksums` ("A
  collection of integrity checksums for a background asset upload file"),
  `DeliveryFileUploadOperation` ("An upload operation descriptor
  containing the URL, HTTP method, and required headers for uploading a
  background asset file to Apple's servers"), `HttpHeader` ("A name-value
  pair representing an HTTP header included in an upload operation
  request"), `AppMediaAssetState` ("The state of an app or media upload,
  including any errors and warnings"), `AppMediaStateError` ("An error
  code and description" — a `code` and a `description`), and the read
  endpoint GET `/v1/buildUploads/{id}/buildUploadFiles` ("Read build
  upload file information for a build upload"). The
  `BUILD_UPLOAD_STATE_UPDATED` webhook event type exists on the
  build-uploads overview page.
- The TestFlight half: `BetaGroup` ("A group of beta testers and builds
  that you use to manage TestFlight distribution for an app"),
  `BuildBetaGroupsLinkagesRequest` ("A request body you use to add or
  remove beta groups from a build" — the group-assignment write is a
  relationships POST on the build), `BetaBuildLocalization` ("The
  localized 'What's New' text shown to TestFlight testers in a specific
  language for a build"; the `whatsNew` attribute is what the "What to
  Test" page shows), and `Build.Attributes.usesNonExemptEncryption`
  (present in the Build/Attributes dictionary JSON; the export-compliance
  answer the milestone scopes).
- `iTMSTransporter`: no Apple documentation page documents its argv or
  its upload state machine in the /tutorials/data JSON this session; the
  tool is macOS-only and undocumented for scripting stability purposes.
  The delegation pattern the repo already has (`StaplerDelegate`,
  `DmgDelegate`) rides the sanctioned `hbr-exec` `ToolDriver` seam and
  needs a macOS host for anything beyond the planned argv.

## Decision

**Go on the AscApi backend as the primary implementation; the trait keeps
the Transporter variant as the named fallback.** Concretely:

1. `hbr-dist` grows an `UploadBackend` trait whose implementations are
   `AscUploadBackend` (the ASC REST API over the already-landed HM-81
   `AscAuth`/`AscTransport` seam for the JWT calls plus a dedicated
   `ChunkTransport` seam for the unauthenticated presigned PUTs) and
   `TransporterBackend` (the `iTMSTransporter -m upload` delegation that
   rides the HM-07 `ToolDriver` spawn seam — planned argv at the T2 lane,
   the real spawn is the macOS T3 lane, a typed refusal everywhere else).
2. The chunked transfer follows the documented reservation → PUT parts →
   commit → poll protocol with the verbatim field names above. Resumable
   progress is a first-class object (`ChunkJournal` records the completed
   chunk indexes; a resume re-sends only the chunks not yet recorded),
   which is exactly Apple's "resend it at any time before you commit"
   sentence made structural — the A2 pin.
3. The processing poll reads the `buildUploadFiles` records' media-asset
   state; every `errors[]` entry (the `AppMediaStateError` code +
   description pair) becomes its own diagnostic that preserves the ASC
   code in its context — the A3 pin. State strings the documentation does
   not list refuse with a typed diagnostic naming the value (the same
   posture HM-85 took for undocumented notary statuses).
4. The TestFlight steps ride the same write posture the crate already
   has: group assignment is a relationships POST
   (`/v1/builds/{id}/relationships/betaGroups`) planned against the
   groups the build already has, so a second run plans zero writes — the
   A4 pin; the what-to-test text is the `whatsNew` attribute of
   `betaBuildLocalizations`; export compliance is the build's
   `usesNonExemptEncryption`. Every write is dry-run by default
   (`WriteMode::DryRun` refuses with `HBR-1503`; the preview is
   byte-identical to what `--allow-writes` emits) — the A1 pin.

Why not the Transporter delegation as primary: the API path is the only
one that (a) rides the auth, transport, write-gate and secret seams the
workspace already owns (HM-79/HM-81), (b) exposes the chunk-offset
protocol the resumability pin needs — a tool delegation offers no
chunk-level control to resume deterministically — and (c) runs its T2
lane entirely on Linux against recorded fixtures, while the delegation's
real edge needs macOS before anything is observable. The delegation stays
in the trait (the scope names both variants; the risk table's mitigation
is "backend trait, Transporter fallback") and is implemented to the same
planned-argv standard as the stapler delegation.

## Consequences

- HM-87 lands entirely in `hbr-dist` on Linux-runnable T2 fixtures
  (`fixtures/asc/`, provenance in `fixtures/asc/provenance.md`); the
  real HTTPS edge (the ASC calls) and the real transporter spawn stay
  the T3/T4 lane with real credentials, as C.7 requires.
- The commit's `sourceFileChecksum` is the MD5 of the whole file per the
  documented protocol, so `hbr-dist` gains the RustCrypto `md-5` crate
  (MIT OR Apache-2.0, no_std, no dependencies — the same family as the
  `sha2` the crate already carries); the addition is justified per C.3
  and rides the G4 allow list's dual-license set unchanged.
- The `BuildUploadState` enumeration values are not extractable from
  Apple's documentation JSON this session (the page is a stub without
  case values); the parser maps only the states the fixtures carry
  (verified for the media-asset delivery state: AWAITING_UPLOAD,
  COMPLETE, FAILED) and refuses any other string with a typed diagnostic
  naming it, so an undocumented value can never be silently coerced.
  The recorded-fixture canary lane updates this mapping when real
  credentials record the full state machine.
