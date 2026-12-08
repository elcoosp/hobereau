//! The `-dependency_info` record decoder (HM-27 A5): the ld64-family
//! binary build record peregrine writes beside the link (peregrine
//! README M60: "ld64's build-system dependency record written beside the
//! link: the linker version, every file the link read, the probed
//! misses, the output").
//!
//! Contract of record (peregrine README M60): opcode-tagged rows —
//! `0x00` the linker-version row (leads the file, the tool identity
//! string), `0x10` every file the link read, `0x11` the probed-but-
//! missing search candidates, `0x40` the output (and the `-map` beside
//! it) — sorted by `(opcode, path)` for build reproducibility, with a
//! strict reader that "restores the data or refuses broken shapes with
//! the byte position named". The byte layout below the opcode table
//! (header, length-prefixed tool/info blocks, entry encoding) is the
//! ld64-family layout; its exact header constants are the second entry
//! of [`crate::upstream_gaps`] — pinned by recorded real records, never
//! guessed into a hard-coded constant here.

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
    /// The format version field of the record header.
    pub format_version: u16,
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

    fn u16(&mut self, what: &str) -> Result<u16, LinkError> {
        let raw = self.take(2, what)?;
        Ok(u16::from_le_bytes([raw[0], raw[1]]))
    }

    fn u32(&mut self, what: &str) -> Result<u32, LinkError> {
        let raw = self.take(4, what)?;
        Ok(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
    }
}

/// The strict-reader refusal: what broke, with the byte position named
/// (peregrine M60's reader contract).
fn broken(pos: usize, what: &str) -> LinkError {
    LinkError::DependencyInfoInvalid {
        detail: format!("byte {pos}: {what}"),
    }
}

fn u16_len_string(reader: &mut Reader<'_>, what: &str) -> Result<String, LinkError> {
    let len = usize::from(reader.u16(what)?);
    let raw = reader.take(len, what)?;
    String::from_utf8(raw.to_vec()).map_err(|_| broken(reader.byte_position(), what))
}

fn u32_len_skip(reader: &mut Reader<'_>, what: &str) -> Result<(), LinkError> {
    let len =
        usize::try_from(reader.u32(what)?).map_err(|_| broken(reader.byte_position(), what))?;
    reader.take(len, what)?;
    Ok(())
}

/// Decodes the `-dependency_info` record bytes.
///
/// The reader is strict per the peregrine contract: a non-zero `zero`
/// header field, a truncated tool/info block, an unknown opcode, a
/// non-zero entry pad byte, or a truncated entry refuse the record with
/// the byte position named.
///
/// # Errors
///
/// [`LinkError::DependencyInfoInvalid`] (`HBR-0711`) with the byte
/// position in every refusal.
pub fn decode_dependency_info(bytes: &[u8]) -> Result<DependencyInfo, LinkError> {
    let mut reader = Reader::new(bytes);
    // Header: u32 zero, u16 format version, u16 variable.
    let zero = reader.u32("the header zero field")?;
    if zero != 0 {
        return Err(broken(0, "the header zero field is not zero"));
    }
    let format_version = reader.u16("the header format version")?;
    let _variable = reader.u16("the header variable field")?;
    // Tool block (u16 length + bytes) and info block (u32 length + bytes).
    let _tool = u16_len_string(&mut reader, "the tool block")?;
    u32_len_skip(&mut reader, "the info block")?;

    let mut info = DependencyInfo {
        format_version,
        linker_version: String::new(),
        inputs: Vec::new(),
        missing: Vec::new(),
        outputs: Vec::new(),
    };
    while reader.byte_position() < bytes.len() {
        let kind = reader.u8("an entry kind")?;
        let pad = reader.u8("an entry pad byte")?;
        if pad != 0 {
            return Err(broken(
                reader.byte_position() - 1,
                "an entry pad byte is not zero",
            ));
        }
        let path = u16_len_string(&mut reader, "an entry path")?;
        match kind {
            KIND_LINKER_VERSION => info.linker_version = path,
            KIND_INPUT_FILE => info.inputs.push(path),
            KIND_MISSING_FILE => info.missing.push(path),
            KIND_OUTPUT_FILE => info.outputs.push(path),
            other => {
                return Err(broken(
                    reader.byte_position(),
                    &format!("unknown opcode {other:#04x}"),
                ));
            }
        }
    }
    if info.linker_version.is_empty() {
        return Err(broken(
            bytes.len(),
            "the record carries no linker-version row",
        ));
    }
    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes a record in the documented layout (the test-side writer
    /// mirrors what a pgr link produces; the integration golden pins the
    /// byte shape).
    fn write_record(format_version: u16, _linker_version: &str, rows: &[(u8, &str)]) -> Vec<u8> {
        let mut record = Vec::new();
        record.extend_from_slice(&0u32.to_le_bytes());
        record.extend_from_slice(&format_version.to_le_bytes());
        record.extend_from_slice(&0u16.to_le_bytes());
        record.extend_from_slice(&3u16.to_le_bytes());
        record.extend_from_slice(b"pgr");
        record.extend_from_slice(&0u32.to_le_bytes());
        let mut rows: Vec<(u8, &str)> = rows.to_vec();
        rows.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(b.1)));
        for (kind, path) in rows {
            record.push(kind);
            record.push(0);
            record.extend_from_slice(&u16::try_from(path.len()).expect("len").to_le_bytes());
            record.extend_from_slice(path.as_bytes());
        }
        record
    }

    #[test]
    fn a_record_round_trips_with_sorted_rows() {
        let record = write_record(
            1,
            "pgr 1.2.3 (peregrine)",
            &[
                (KIND_OUTPUT_FILE, "build/bin/app"),
                (KIND_INPUT_FILE, "build/obj/main.o"),
                (KIND_INPUT_FILE, "build/obj/libfootbar.a"),
                (KIND_LINKER_VERSION, "pgr 1.2.3 (peregrine)"),
            ],
        );
        let info = decode_dependency_info(&record).expect("the record decodes");
        assert_eq!(info.format_version, 1);
        assert_eq!(info.linker_version, "pgr 1.2.3 (peregrine)");
        // The record's rows are sorted by (opcode, path) per the
        // peregrine contract, so the decoded input list is that sort.
        assert_eq!(
            info.inputs,
            vec!["build/obj/libfootbar.a", "build/obj/main.o"]
        );
        assert_eq!(info.outputs, vec!["build/bin/app"]);
        assert_eq!(info.missing, Vec::<String>::new(), "no missing rows");
    }

    #[test]
    fn broken_shapes_name_the_byte_position() {
        // The zero field is not zero.
        let mut record = write_record(1, "pgr 1.2.3", &[]);
        record[0] = 1;
        let error = decode_dependency_info(&record).expect_err("refused");
        assert!(error.to_string().contains("zero"), "{}", error);
        // A truncated entry.
        let record = write_record(1, "pgr 1.2.3", &[(KIND_INPUT_FILE, "a.o")]);
        let error = decode_dependency_info(&record[..record.len() - 1]).expect_err("refused");
        assert!(
            error.to_string().contains("byte"),
            "the refusal names the byte position: {error}"
        );
        // An unknown opcode.
        let record = write_record(1, "pgr 1.2.3", &[(0x7f, "mystery")]);
        let error = decode_dependency_info(&record).expect_err("refused");
        assert!(
            error.to_string().contains("0x7f"),
            "the refusal names the opcode: {error}"
        );
        // A non-zero pad byte.
        let mut record = write_record(1, "pgr 1.2.3", &[(KIND_INPUT_FILE, "a.o")]);
        let pad_offset = 8 + 2 + 3 + 4 + 1;
        record[pad_offset] = 1;
        let error = decode_dependency_info(&record).expect_err("refused");
        assert!(
            error.to_string().contains("pad"),
            "the refusal names the pad byte: {error}"
        );
        // No linker-version row.
        let record = write_record(1, "", &[(KIND_INPUT_FILE, "a.o")]);
        let error = decode_dependency_info(&record).expect_err("refused");
        assert!(error.to_string().contains("linker-version"), "{}", error);
    }
}
