# ADR-0033 — HM-85: the stapled notarization ticket lives at `Contents/CodeResources` in the recorded `s8ch` container

Status: accepted (HM-85 ticket-location spike, verified against real
`xcrun stapler` output on a macOS host). HM-85's scope names the
"Stapling ticket retrieval and embedding at the documented location
(verified in a spike against stapler output)" and the A4 pin requires
"A stapled bundle contains the ticket at the documented location and
stapler validate accepts it (T3/T4)." The progress log carried the
ticket-location half open as the spike; this ADR records the observed
location and container shape that the production reader
(`hbr-dist::ticket`) encodes.

## Question

Where does `xcrun stapler staple` embed the notarization ticket inside a
code-signed executable bundle, what container shape does the ticket file
carry, and which check can hobereau run without re-implementing Apple's
cryptographic validation?

## Method and evidence

Measured 2026-12-26 on a real macOS host (`sw_vers`: macOS 26.6.2, build
25G83, arm64; `xcrun --find stapler` resolves the Xcode toolchain
`stapler`, PROJECT:libticket-36, man page "attaches tickets for notarized
executables to app bundles, disk images, and packages"):

- **Stapled bundles exist on the host and `stapler validate` accepts
  them.** `xcrun stapler validate -q <bundle>` exited 0 for 29 installed
  `.app` bundles (e.g. LuLu.app, Signal.app, Brave Browser.app,
  Firefox.app, Google Chrome.app, VSCodium.app, Raycast.app); a
  non-stapled bundle answered "Xcode.app does not have a ticket stapled
  to it." and carries no ticket file.
- **The ticket is a regular file at `<bundle>/Contents/CodeResources`.**
  The directory listing of a stapled bundle shows both
  `Contents/CodeResources` (the ticket, e.g. 1758 bytes for LuLu.app,
  2073 for Signal.app, 2724 for Brave Browser.app, 2766 for Firefox.app)
  and `Contents/_CodeSignature/CodeResources` (the 80625-byte XML
  resource seal). The non-stapled bundle has the `_CodeSignature` seal
  and no `Contents/CodeResources` at all: the seal is not the ticket
  location.
- **The ticket container is the `s8ch` header plus the CMS payload plus
  the `g8tk` record.** Across every sampled stapled bundle the first 16
  bytes are: the magic `s8ch` (`73 38 63 68`), a little-endian `u32`
  version `1`, a little-endian `u32` CMS payload length (`1520` in every
  sampled ticket), and a little-endian `u32` record length that varies
  with the ticket (LuLu 150, Signal 465, Brave 1116). At offset 16 the
  CMS SignedData DER begins (`30 82 05 ec` for LuLu; the signer is
  Apple's "Software Ticket Signing" certificate under the Apple System
  Integration CA). Immediately after the CMS payload the trailing record
  starts with the magic `g8tk`; its code-directory hash (the 20-byte
  `fbdb2c29…171c30` for LuLu.app) equals the `cdhash` `xcrun stapler
  validate -v` prints for the same bundle. The file's total length is
  `16 + cms_len + record_len + 72` bytes on all three sampled tickets,
  so the reader bounds the declared record with `<=`, not `==`, and
  never interprets the unrecorded trailing bytes.
- **The hashes are not the validation.** `stapler validate` performs
  the ticket-service comparison and exit-code verdict; the container
  check only says the ticket is present at the documented location in
  the recorded shape.

## Decision

`hbr-dist` exposes the documented location as
`BUNDLE_TICKET_LOCATION = "Contents/CodeResources"` and reads it through
`read_stapled_ticket`: the ticket must be a regular file (never a
symlink, and the `Contents` directory must not be a symlink that escapes
the bundle), its container must carry the recorded `s8ch` magic, version
1, a non-empty DER-SEQUENCE CMS payload that fits and a `g8tk` record
that fits. Anything else refuses typed (`HBR-1532`, `ticket_unreadable`).
The cryptographic verdict stays `xcrun stapler validate` through the
existing `StaplerDelegate` (A4's T3 half); the safest bundle check is the
pair: ticket present in the recorded shape at the documented location
and `validate` accepted.

## Consequences

- The A4 pin's T3 test now asserts both halves: `read_stapled_ticket`
  reads the ticket at `Contents/CodeResources` and the real
  `xcrun stapler validate` accepts the bundle.
- The reader is bundle-scoped: disk-image and flat-package ticket
  embeddings are not parsed here (the milestone's A4 pin is written for
  a bundle).
- A future Apple container version bump fails closed with a diagnostic
  naming the observed version, which is the signal to re-run this spike.
- The T4 half (a real Developer ID notarization + staple with
  credentials) remains scheduled work: this host carried the toolchain
  and real stapled bundles, not a notarization identity.
