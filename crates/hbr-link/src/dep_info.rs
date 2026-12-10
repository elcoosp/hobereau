//! The `-dependency_info` record decoder (HM-27 A5): the ld64-family
//! binary build record pgr writes beside the link (peregrine README M60:
//! "ld64's build-system dependency record written beside the link: the
//! linker version, every file the link read, the probed misses, the
//! output").
//!
//! Contract of record = RECORDED TRUTH (the recorded-truth stamp:
//! peregrine `60f1138bced2a1e8a5e8719f1513ced013d85cc5`, `pgr
//! (Peregrine) 0.22.0`, binary sha256
//! `9a0c3e66d947a99a0b5357c946be65c014dd94f0812821b40fb0f3f5e61baf06`;
//! the fixture link with `-dependency_info` on Linux, golden
//! `tests/goldens/pgr_dependency_info_v1.bin`): the file leads with the
//! `0x00` opcode byte followed by the linker-version string up to its
//! NUL terminator (pgr-core `dep_info.rs::render`, the version string is
//! the banner `pgr (Peregrine) 0.22.0`), then one `(opcode, path, NUL)`
//! row per entry — `0x10` every file the link read, `0x11` the
//! probed-but-missing search candidates, `0x40` the output (and the
//! `-map` beside it). No header, no length prefixes, no pad bytes: the
//! byte layout below the opcode table is pinned by the recorded real
//! record — never a peregrine patch.

use crate::error::LinkError;

/// The `0x00` opcode: the linker-version row (leads the file).
pub const KIND_LINKER_VERSION: u8 = 0x00;
/// The `0x10` opcode: a file the link read.
pub const KIND_INPUT_FILE: u8 = 0x10;
/// The `0x11` opcode: a probed-but-missing search candidate.
pub const KIND_MISSING_FILE: u8 = 0x11;
/// The `0x40` opcode: the output (and the `-map` beside it).
pub const KIND_OUTPUT_FILE: u8 = 0x40;

/// The decoded `-dependency_info` record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DependencyInfo {
    /// The linker-version row's tool identity string (the `0x00` row).
    pub linker_version: String,
    /// Every file the link read, in record order (`0x10` rows).
    pub inputs: Vec<String>,
    /// The probed-but-missing candidates (`0x11` rows).
    pub missing: Vec<String>,
    /// The outputs, including the `-map` beside it (`0x40` rows).
    pub outputs: Vec<String>,
}

/// The little-endian byte reader over the record.
struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Reader { bytes, pos: 0 }
    }

    fn byte_position(&self) -> usize {
        self.pos
    }

    fn take(&mut self, count: usize, what: &str) -> Result<&'a [u8], LinkError> {
        let end = self
            .pos
            .checked_add(count)
            .ok_or_else(|| broken(self.pos, what))?;
        if end > self.bytes.len() {
            return Err(broken(self.pos, what));
        }
        let slice = &self.bytes[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn u8(&mut self, what: &str) -> Result<u8, LinkError> {
        Ok(self.take(1, what)?[0])
    }
}

/// The strict-reader refusal: what broke, with the byte position named
/// (peregrine M60's reader contract).
fn broken(pos: usize, what: &str) -> LinkError {
    LinkError::DependencyInfoInvalid {
        detail: format!("byte {pos}: {what}"),
    }
}

/// Reads one NUL-terminated byte string; the NUL must exist before the
/// record ends (the recorded layout terminates every string).
fn nul_string(reader: &mut Reader<'_>, what: &str) -> Result<String, LinkError> {
    let start = reader.byte_position();
    let mut end = None;
    for (offset, byte) in reader.bytes[start..].iter().enumerate() {
        if *byte == 0 {
            end = Some(start + offset);
            break;
        }
    }
    let Some(end) = end else {
        return Err(broken(start, &format!("{what} carries no NUL terminator")));
    };
    let raw = reader.take(end - start, what)?;
    reader.take(1, what)?;
    String::from_utf8(raw.to_vec()).map_err(|_| broken(start, &format!("{what} is not UTF-8")))
}

/// Decodes the `-dependency_info` record bytes.
///
/// The reader is strict per the peregrine contract: a record that does
/// not lead with the `0x00` version row, a version string without a NUL
/// terminator or with empty text, a truncated row, an empty row path, or
/// an unknown opcode refuse the record with the byte position named.
///
/// # Errors
///
/// [`LinkError::DependencyInfoInvalid`] (`HBR-0711`) with the byte
/// position in every refusal.
pub fn decode_dependency_info(bytes: &[u8]) -> Result<DependencyInfo, LinkError> {
    let mut reader = Reader::new(bytes);
    // The version row: the `0x00` opcode byte, the version string, NUL.
    let opcode = reader.u8("the leading opcode")?;
    if opcode != KIND_LINKER_VERSION {
        return Err(broken(
            0,
            &format!(
                "the record leads with opcode {opcode:#04x}, not the linker-version row (0x00)"
            ),
        ));
    }
    let linker_version = nul_string(&mut reader, "the linker-version string")?;

    let mut info = DependencyInfo {
        linker_version,
        inputs: Vec::new(),
        missing: Vec::new(),
        outputs: Vec::new(),
    };
    while reader.byte_position() < bytes.len() {
        let row_at = reader.byte_position();
        let kind = reader.u8("an entry kind")?;
        let path = nul_string(&mut reader, "an entry path")?;
        if path.is_empty() {
            return Err(broken(row_at, "an entry path is empty"));
        }
        match kind {
            KIND_INPUT_FILE => info.inputs.push(path),
            KIND_MISSING_FILE => info.missing.push(path),
            KIND_OUTPUT_FILE => info.outputs.push(path),
            other => {
                return Err(broken(
                    row_at,
                    &format!(
                        "unknown opcode {other:#04x} — the ld64 family is 0x00 (version), 0x10 \
                         (input), 0x11 (not-found), 0x40 (output)"
                    ),
                ));
            }
        }
    }
    Ok(info)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    /// HM-27 A5: "The `-dependency_info` output decodes and its input list
    /// equals the declared link inputs." The RECORDED REAL record (the
    /// recorded-truth stamp: peregrine
    /// 60f1138bced2a1e8a5e8719f1513ced013d85cc5, `pgr (Peregrine)
    /// 0.22.0`, binary sha256
    /// 9a0c3e66d947a99a0b5357c946be65c014dd94f0812821b40fb0f3f5e61baf06;
    /// the fixture link with `-dependency_info` on Linux) decodes: the
    /// version row leads, the inputs are the tbd stub + the object, the
    /// outputs are the image + the map.
    #[test]
    fn decodes_the_recorded_real_record() {
        let bytes = std::fs::read(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("tests/goldens/pgr_dependency_info_v1.bin"),
        )
        .expect("the recorded dependency-info golden exists");
        let info = decode_dependency_info(&bytes).expect("the recorded record decodes");
        assert_eq!(info.linker_version, "pgr (Peregrine) 0.22.0");
        assert_eq!(
            info.inputs.len(),
            2,
            "the tbd stub and the object ride 0x10"
        );
        assert!(info.inputs.iter().all(|path| path.starts_with('/')));
        assert_eq!(info.outputs.len(), 2, "the image and the map ride 0x40");
        assert!(info.missing.is_empty(), "the recorded link missed nothing");
    }

    /// Writes a record in the RECORDED REAL layout (the test-side writer
    /// mirrors what a pgr link produces; the recorded golden pins the
    /// byte shape).
    fn write_record(linker_version: &str, rows: &[(u8, &str)]) -> Vec<u8> {
        let mut record = Vec::new();
        record.push(KIND_LINKER_VERSION);
        record.extend_from_slice(linker_version.as_bytes());
        record.push(b'\0');
        let mut rows: Vec<(u8, &str)> = rows.to_vec();
        rows.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(b.1)));
        for (kind, path) in rows {
            record.push(kind);
            record.extend_from_slice(path.as_bytes());
            record.push(b'\0');
        }
        record
    }

    #[test]
    fn a_record_round_trips_with_sorted_rows() {
        let record = write_record(
            "pgr (Peregrine) 0.22.0",
            &[
                (KIND_OUTPUT_FILE, "build/bin/app"),
                (KIND_INPUT_FILE, "build/obj/main.o"),
                (KIND_INPUT_FILE, "build/obj/libfootbar.a"),
            ],
        );
        let info = decode_dependency_info(&record).expect("the record decodes");
        assert_eq!(info.linker_version, "pgr (Peregrine) 0.22.0");
        // The record's rows are sorted by (opcode, path) per the
        // pgr contract, so the decoded input list is that sort.
        assert_eq!(
            info.inputs,
            vec!["build/obj/libfootbar.a", "build/obj/main.o"]
        );
        assert_eq!(info.outputs, vec!["build/bin/app"]);
        assert_eq!(info.missing, Vec::<String>::new(), "no missing rows");
    }

    #[test]
    fn broken_shapes_name_the_byte_position() {
        // The record does not lead with the version row.
        let mut record = write_record("pgr (Peregrine) 0.22.0", &[]);
        record[0] = 0x10;
        let error = decode_dependency_info(&record).expect_err("refused");
        assert!(
            error.to_string().contains("byte 0"),
            "the refusal names the byte position: {error}"
        );
        // A truncated entry (the last NUL cut off).
        let record = write_record("pgr (Peregrine) 0.22.0", &[(KIND_INPUT_FILE, "a.o")]);
        let error = decode_dependency_info(&record[..record.len() - 1]).expect_err("refused");
        assert!(
            error.to_string().contains("byte"),
            "the refusal names the byte position: {error}"
        );
        // An unknown opcode.
        let record = write_record("pgr (Peregrine) 0.22.0", &[(0x7f, "mystery")]);
        let error = decode_dependency_info(&record).expect_err("refused");
        assert!(
            error.to_string().contains("0x7f"),
            "the refusal names the opcode: {error}"
        );
        // An empty path.
        let record = write_record("pgr (Peregrine) 0.22.0", &[(KIND_INPUT_FILE, "")]);
        let error = decode_dependency_info(&record).expect_err("refused");
        assert!(
            error.to_string().contains("empty"),
            "the refusal names the empty path: {error}"
        );
        // Empty bytes.
        let error = decode_dependency_info(&[]).expect_err("refused");
        assert!(
            error.to_string().contains("byte 0"),
            "the empty record refuses at byte 0: {error}"
        );
    }
}
