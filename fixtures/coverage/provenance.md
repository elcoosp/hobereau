# HM-93 A1 fixture provenance — recorded llvm-cov JSON export

Recorded on the session host (linux, x86_64) on 2026-12-15 by the
session's recorder script (`scripts/hm93_record_coverage.sh` in the
session workspace; every command ran against the pinned toolchain).

## Commands (verbatim, run in order)

```
rustc --edition 2021 -C instrument-coverage -o fixture_bin src/fixture_main.rs
LLVM_PROFILE_FILE=<work>/fixture.profraw ./fixture_bin 4
llvm-profdata merge -sparse fixture.profraw -output fixture.profdata
llvm-cov export ./fixture_bin -instr-profile=fixture.profdata > llvm-cov-export.json
```

## Version stamps

```
rustc 1.99.1 (58cf8f9c3 2026-10-13)
LLVM (http://llvm.org/):
LLVM (http://llvm.org/):
```

## Files

- `fixture_main.rs` — the fixture source, compiled verbatim (the
  coverage mapping's file entry).
- `llvm-cov-export.json` — the export's verbatim stdout bytes; the
  file entries name the work directory the recording ran in (the
  pins map them to repo tokens through the coverage prefix map —
  that mapping is the pinned noun).
