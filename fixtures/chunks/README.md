# fixtures/chunks — the HM-63 A3 similar-binary pair

`binary-a.bin` and `binary-b.bin` (41,504 bytes each) are the fixture pair
for HM-63's acceptance pin: "Large-blob chunking round-trips and reduces
stored bytes for two similar binaries (fixture)." B is A with 96 bytes
patched at offset 30,820.

Both files are generated deterministically (no wall clock, no randomness,
C.3): a synthetic Mach-O-shaped image — header magic `0xFEEDFACF`, cputype
`arm64`, filetype `MH_EXECUTE`, a 40-entry section table, 40 code sections
of 1,024 bytes each drawn from a fixed xorshift stream, and a fixed 32-byte
tail. The patch bytes are `(i*7 + 13) % 251`.

The generator is the README: `scripts` in the session record regenerate the
pair byte-for-byte from the algorithm above; the files are committed so
tests and the example read them directly.
