# fixtures/remote — recorded remote-cache fixtures (HM-97)

The fixtures in this directory are the HM-97 (hbr-remote) recorded
evidence. They are honest recordings, not captures from a live server:
no REAPI server was run in the analysis sandbox, so each row carries the
public source it was recorded from and the date it was checked.

- `digest-capabilities.json` — the spike S8 capability table (ADR-0030):
  the digest functions four REAPI-family server families advertise or are
  documented to accept (bazel-remote, NativeLink, Buildbarn, BuildBuddy),
  the digest function hobereau's negotiation selects for each, and the
  source. The T1 test in `crates/hbr-remote/tests/hm97_pins.rs` parses this
  file and pins `DigestFunction::negotiate` against every row.

The gRPC lane's recorded REAPI wire fixtures (Capabilities/CAS/ByteStream
request-response pairs for pin A5) land with that slice.
