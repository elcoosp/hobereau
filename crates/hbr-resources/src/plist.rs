//! The plist compiler (HM-72 scope: "plist xml to binary deterministic"):
//! the XML subset reader builds the [`PlistValue`] tree, the binary
//! writer serializes it to `bplist00` deterministically (sorted keys, no
//! interning, no timestamps — equal inputs compile to equal bytes, A2),
//! and the binary reader rebuilds the tree for round-trip proofs and for
//! reading back compiled `.strings` outputs.
//!
//! Engine identity: [`PLIST_ENGINE_VERSION`] rides the resource action
//! key, so a compiler change recompiles.

use std::collections::BTreeMap;
use std::path::Path;

use crate::error::{ResourceError, ResourceResult};
use crate::value::{PlistValue, parse_apple_date};

/// The plist engine's version: rides the action state key, so a compiler
/// change recompiles every plist-derived output.
pub const PLIST_ENGINE_VERSION: &str = "1";

/// The binary plist magic (`bplist00`, the format Xcode's
/// `CopyStringsFile` and `plutil -convert binary1` emit).
const MAGIC: &[u8; 8] = b"bplist00";

/// The depth cap the binary reader enforces against cyclic object
/// references.
const MAX_DEPTH: usize = 512;

/// The input size ceiling for the XML and binary plist readers: an input
/// past it refuses typed before any scan (HM-118 A2).
const MAX_PLIST_BYTES: usize = 16 * 1024 * 1024;

/// Parses the supported XML plist subset into a [`PlistValue`] tree.
///
/// The subset: an optional prolog and DOCTYPE, one top-level `<plist>`
/// element carrying a `<dict>` or `<array>`; values are `<string>`
/// (entity-decoded), `<integer>`, `<real>`, `<true/>`, `<false/>`,
/// `<data>` (whitespace-separated base64) and `<date>` (canonical
/// ISO-8601 UTC `Z` form). Anything else refuses with
/// [`ResourceError::PlistInvalid`] carrying the byte position.
///
/// # Errors
///
/// [`ResourceError::PlistInvalid`] on any malformed or unsupported input.
pub fn parse_xml_plist(source: &str, path: &Path) -> ResourceResult<PlistValue> {
    if source.len() > MAX_PLIST_BYTES {
        return Err(ResourceError::PlistInvalid {
            path: path.display().to_string(),
            detail: format!(
                "the plist is {} bytes over the {MAX_PLIST_BYTES}-byte parse limit",
                source.len() - MAX_PLIST_BYTES
            ),
        });
    }
    let mut reader = XmlReader {
        bytes: source.as_bytes(),
        pos: 0,
        depth: 0,
    };
    let value = reader
        .parse_document()
        .map_err(|detail| ResourceError::PlistInvalid {
            path: path.display().to_string(),
            detail,
        })?;
    Ok(value)
}

/// Compiles an XML plist to the deterministic binary form (A2): equal
/// inputs from any run or checkout root produce byte-identical output.
///
/// # Errors
///
/// [`ResourceError::PlistInvalid`] when the XML fails the subset reader;
/// [`ResourceError::PlistCompileFailed`] when the writer refuses the tree
/// (a dictionary key that is not a string).
pub fn compile_plist(source: &str, path: &Path) -> ResourceResult<Vec<u8>> {
    let value = parse_xml_plist(source, path)?;
    write_binary_plist(&value)
}

/// Serializes the value tree to the deterministic `bplist00` form.
///
/// # Errors
///
/// [`ResourceError::PlistCompileFailed`] when a dictionary key is not a
/// string (the binary format requires string keys).
pub fn write_binary_plist(value: &PlistValue) -> ResourceResult<Vec<u8>> {
    let count = count_objects(value);
    let ref_size = ref_size_for(count);
    let mut objects: Vec<Vec<u8>> = Vec::with_capacity(count);
    let top = collect(value, &mut objects, ref_size)?;
    // The offset table's width depends on the total output size, which
    // depends on the ref width but not on the offset width itself — one
    // sizing pass over the encoded objects is exact.
    let header_len = MAGIC.len();
    let objects_len: usize = objects.iter().map(Vec::len).sum();
    // The offset width depends on where the offset table lands, which
    // depends on the offset width — iterate to the fixed point (two
    // rounds at most).
    // The offset table sits right after the objects, before the trailer;
    // its size feeds the total file size the width must cover (fixed
    // point, two rounds at most).
    let table_start = header_len + objects_len;
    let mut offset_size = offset_size_for(table_start + 32);
    let offset_table_offset = loop {
        let total = table_start + count * offset_size + 32;
        let next = offset_size_for(total);
        if next == offset_size {
            break u64::try_from(table_start).map_err(|_| overflow())?;
        }
        offset_size = next;
    };
    let offsets_len = count * offset_size;
    let mut out = Vec::with_capacity(header_len + objects_len + offsets_len + 32);
    out.extend_from_slice(MAGIC);
    let mut offset_table: Vec<u64> = Vec::with_capacity(count);
    for object in &objects {
        offset_table.push(u64::try_from(out.len()).map_err(|_| overflow())?);
        out.extend_from_slice(object);
    }
    let width = offset_size;
    for offset in offset_table {
        let bytes = offset.to_be_bytes();
        out.extend_from_slice(&bytes[8 - width..]);
    }
    // The 32-byte trailer: 5 unused, sort version, offset width, object
    // reference width, object count, top-object index, offset-table
    // offset — all big-endian.
    out.push(0);
    out.push(0);
    out.push(0);
    out.push(0);
    out.push(0);
    out.push(0); // sort version
    out.push(u8::try_from(offset_size).map_err(|_| overflow())?);
    out.push(u8::try_from(ref_size).map_err(|_| overflow())?);
    out.extend_from_slice(&u64::try_from(count).map_err(|_| overflow())?.to_be_bytes());
    out.extend_from_slice(&u64::try_from(top).map_err(|_| overflow())?.to_be_bytes());
    out.extend_from_slice(&offset_table_offset.to_be_bytes());
    Ok(out)
}

/// The refusal for an output size outside the `usize`/`u64` domain — the
/// writer's only fatal sizing condition, never reachable from a real
/// input tree.
fn overflow() -> ResourceError {
    ResourceError::PlistCompileFailed {
        detail: "the encoded plist exceeds the size domain".to_owned(),
    }
}

/// The smallest offset width that fits `max_offset` (1, 2, 4 or 8).
fn offset_size_for(max_offset: usize) -> usize {
    if max_offset < 0x1_00 {
        1
    } else if max_offset < 0x1_0000 {
        2
    } else if max_offset < 0x1_0000_0000 {
        4
    } else {
        8
    }
}

/// The smallest object-reference width that fits `count` objects.
fn ref_size_for(count: usize) -> usize {
    offset_size_for(count)
}

/// The total number of binary objects the tree serializes into.
fn count_objects(value: &PlistValue) -> usize {
    match value {
        PlistValue::Array(items) => 1 + items.iter().map(count_objects).sum::<usize>(),
        PlistValue::Dictionary(table) => {
            1 + table.keys().count() + table.values().map(count_objects).sum::<usize>()
        }
        _ => 1,
    }
}

/// Encodes the tree depth-first (children before their parent, so the
/// parent's reference indices exist) and returns the top object's index.
fn collect(
    value: &PlistValue,
    objects: &mut Vec<Vec<u8>>,
    ref_size: usize,
) -> ResourceResult<usize> {
    match value {
        PlistValue::Array(items) => {
            let mut refs = Vec::with_capacity(items.len());
            for item in items {
                refs.push(collect(item, objects, ref_size)?);
            }
            let mut encoded = marker(0xA0, items.len());
            for index in refs {
                encoded.extend_from_slice(&ref_bytes(index, ref_size));
            }
            objects.push(encoded);
            Ok(objects.len() - 1)
        }
        PlistValue::Dictionary(table) => {
            let mut key_refs = Vec::with_capacity(table.len());
            for key in table.keys() {
                key_refs.push(collect(
                    &PlistValue::String(key.clone()),
                    objects,
                    ref_size,
                )?);
            }
            let mut value_refs = Vec::with_capacity(table.len());
            for entry in table.values() {
                value_refs.push(collect(entry, objects, ref_size)?);
            }
            let mut encoded = marker(0xD0, table.len());
            for index in key_refs.into_iter().chain(value_refs) {
                encoded.extend_from_slice(&ref_bytes(index, ref_size));
            }
            objects.push(encoded);
            Ok(objects.len() - 1)
        }
        PlistValue::Bool(inner) => {
            objects.push(vec![if *inner { 0x09 } else { 0x08 }]);
            Ok(objects.len() - 1)
        }
        PlistValue::Data(inner) => {
            let mut encoded = marker(0x40, inner.len());
            encoded.extend_from_slice(inner);
            objects.push(encoded);
            Ok(objects.len() - 1)
        }
        PlistValue::Date(seconds) => {
            let mut encoded = vec![0x33];
            encoded.extend_from_slice(&seconds.to_be_bytes());
            objects.push(encoded);
            Ok(objects.len() - 1)
        }
        PlistValue::Integer(inner) => {
            objects.push(int_object(*inner));
            Ok(objects.len() - 1)
        }
        PlistValue::Real(inner) => {
            let mut encoded = vec![0x23];
            encoded.extend_from_slice(&inner.to_be_bytes());
            objects.push(encoded);
            Ok(objects.len() - 1)
        }
        PlistValue::String(inner) => {
            objects.push(string_object(inner));
            Ok(objects.len() - 1)
        }
    }
}

/// The object marker byte for `base` (a type nibble in the high four
/// bits) carrying `len`: below 15 the length rides the low nibble, above
/// it the marker's low nibble is `0xF` and a full integer object
/// (marker included) follows.
fn marker(base: u8, len: usize) -> Vec<u8> {
    if len < 15 {
        // The guard makes the `try_from` infallible; the fallback is
        // unreachable.
        vec![base | u8::try_from(len).unwrap_or(0)]
    } else {
        let mut encoded = vec![base | 0x0F];
        encoded.extend_from_slice(&int_object(i64::try_from(len).unwrap_or(i64::MAX)));
        encoded
    }
}

/// A full integer object: marker `0x10|x` and a big-endian two's
/// complement payload of `2^x` bytes (negatives always take 8 bytes).
fn int_object(value: i64) -> Vec<u8> {
    let unsigned = value.cast_unsigned();
    let size: usize = if value < 0 {
        8
    } else if u8::try_from(unsigned).is_ok() {
        1
    } else if u16::try_from(unsigned).is_ok() {
        2
    } else if u32::try_from(unsigned).is_ok() {
        4
    } else {
        8
    };
    let mut encoded = vec![0x10 | u8::try_from(size.trailing_zeros()).unwrap_or(0)];
    encoded.extend_from_slice(&unsigned.to_be_bytes()[8 - size..]);
    encoded
}

/// The string object: ASCII takes the `0x5?` form with byte lengths,
/// anything else the `0x6?` UTF-16-BE form with code-unit lengths.
fn string_object(text: &str) -> Vec<u8> {
    if text.is_ascii() {
        let mut encoded = marker(0x50, text.len());
        encoded.extend_from_slice(text.as_bytes());
        encoded
    } else {
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut encoded = marker(0x60, units.len());
        for unit in units {
            encoded.extend_from_slice(&unit.to_be_bytes());
        }
        encoded
    }
}

/// The big-endian reference bytes of one object index.
fn ref_bytes(index: usize, ref_size: usize) -> Vec<u8> {
    let value = u64::try_from(index).unwrap_or(u64::MAX);
    let bytes = value.to_be_bytes();
    bytes[8 - ref_size..].to_vec()
}

/// Reads the binary plist back into the value tree (the round-trip half
/// of A2 and the reader for compiled `.strings` outputs).
///
/// # Errors
///
/// [`ResourceError::PlistInvalid`] on any malformed container (bad magic,
/// trailer, marker, reference or depth overflow).
pub fn parse_binary_plist(bytes: &[u8], path: &Path) -> ResourceResult<PlistValue> {
    parse_binary(bytes).map_err(|detail| ResourceError::PlistInvalid {
        path: path.display().to_string(),
        detail,
    })
}

/// A fatal binary-reader refusal.
type BinResult<T> = Result<T, String>;

/// Parses the `bplist00` container: header, object table, offset table
/// and trailer.
fn parse_binary(bytes: &[u8]) -> BinResult<PlistValue> {
    if bytes.len() > MAX_PLIST_BYTES {
        return Err(format!(
            "the plist is {} bytes over the {MAX_PLIST_BYTES}-byte parse limit",
            bytes.len() - MAX_PLIST_BYTES
        ));
    }
    if bytes.len() < 8 + 32 {
        return Err(format!(
            "binary plist is {} bytes, smaller than the header plus trailer",
            bytes.len()
        ));
    }
    if &bytes[..8] != MAGIC {
        return Err("binary plist magic is not bplist00".to_owned());
    }
    let trailer = &bytes[bytes.len() - 32..];
    let offset_size = usize::from(trailer[6]);
    let ref_size = usize::from(trailer[7]);
    let num_objects = be_u64(&trailer[8..16]);
    let top = be_u64(&trailer[16..24]);
    let offset_table_offset = be_u64(&trailer[24..32]);
    if offset_size == 0 || offset_size > 8 || ref_size == 0 || ref_size > 8 {
        return Err(format!(
            "trailer widths are outside 1..=8 (offset {offset_size}, ref {ref_size})"
        ));
    }
    if num_objects == 0 {
        return Err("the object table is empty".to_owned());
    }
    let count = usize::try_from(num_objects)
        .map_err(|_| "the object count exceeds the size domain".to_owned())?;
    let table_offset = usize::try_from(offset_table_offset)
        .map_err(|_| "the offset-table offset exceeds the size domain".to_owned())?;
    // The table's end is machine-sized arithmetic on a hostile trailer:
    // a count or an offset that overflows the usize range is a malformed
    // container, never a wrap-around.
    let table_len = count
        .checked_mul(offset_size)
        .and_then(|len| table_offset.checked_add(len))
        .ok_or_else(|| "the offset table size overflows the address space".to_owned())?;
    if table_len > bytes.len() - 32 {
        return Err("the offset table runs past the trailer".to_owned());
    }
    let offset_at = |index: usize| -> BinResult<usize> {
        let start = index
            .checked_mul(offset_size)
            .and_then(|step| table_offset.checked_add(step))
            .ok_or_else(|| "an offset-table entry overflows the address space".to_owned())?;
        let end = start
            .checked_add(offset_size)
            .ok_or_else(|| "an offset-table entry overflows the address space".to_owned())?;
        let slice = bytes
            .get(start..end)
            .ok_or_else(|| "an offset-table entry runs past the container".to_owned())?;
        usize::try_from(be_u64(slice)).map_err(|_| "offset exceeds the size domain".to_owned())
    };
    let reader = BinReader {
        bytes,
        offsets: offset_at,
        ref_size,
        count,
    };
    let index =
        usize::try_from(top).map_err(|_| "top object exceeds the size domain".to_owned())?;
    let depth = 0;
    reader.object(index, depth)
}

/// A big-endian unsigned read of `slice` (1..=8 bytes).
fn be_u64(slice: &[u8]) -> u64 {
    let mut value = 0u64;
    for byte in slice {
        value = (value << 8) | u64::from(*byte);
    }
    value
}

/// The stateful object-table reader (offsets resolved lazily).
struct BinReader<'a, F>
where
    F: Fn(usize) -> BinResult<usize>,
{
    bytes: &'a [u8],
    offsets: F,
    ref_size: usize,
    count: usize,
}

impl<F> BinReader<'_, F>
where
    F: Fn(usize) -> BinResult<usize>,
{
    /// Decodes one object by its marker byte; `depth` bounds recursion
    /// against cyclic references.
    fn object(&self, index: usize, depth: usize) -> BinResult<PlistValue> {
        if depth > MAX_DEPTH {
            return Err("the object graph exceeds the depth cap".to_owned());
        }
        if index >= self.count {
            return Err(format!("object index {index} is past the object count"));
        }
        let start = (self.offsets)(index)?;
        let bytes = self
            .bytes
            .get(start..)
            .ok_or_else(|| format!("object {index} starts past the container end ({start})"))?;
        let marker = *bytes.first().ok_or("an object marker is missing")?;
        match marker {
            0x08 => Ok(PlistValue::Bool(false)),
            0x09 => Ok(PlistValue::Bool(true)),
            0x00 | 0x0F => Err(format!(
                "object {index} carries the reserved marker 0x{marker:02X}"
            )),
            0x10..=0x13 => {
                let size = usize::from(1u8) << usize::from(marker & 0x0F);
                let payload = bytes
                    .get(1..1 + size)
                    .ok_or_else(|| format!("object {index} integer payload is truncated"))?;
                let mut full = [0u8; 8];
                full[8 - size..].copy_from_slice(payload);
                Ok(PlistValue::Integer(i64::from_be_bytes(full)))
            }
            0x22 | 0x23 => {
                // The low nibble is log2 of the byte width (0x22 = 4-byte
                // float, 0x23 = 8-byte double).
                let size = 1usize << usize::from(marker & 0x0F);
                let payload = bytes
                    .get(1..1 + size)
                    .ok_or_else(|| format!("object {index} real payload is truncated"))?;
                if size == 4 {
                    let mut full = [0u8; 4];
                    full.copy_from_slice(payload);
                    Ok(PlistValue::Real(f64::from(f32::from_be_bytes(full))))
                } else if size == 8 {
                    let mut full = [0u8; 8];
                    full.copy_from_slice(payload);
                    Ok(PlistValue::Real(f64::from_be_bytes(full)))
                } else {
                    Err(format!("object {index} real width {size} is not 4 or 8"))
                }
            }
            0x33 => {
                let payload = bytes
                    .get(1..9)
                    .ok_or_else(|| format!("object {index} date payload is truncated"))?;
                let mut full = [0u8; 8];
                full.copy_from_slice(payload);
                let seconds = f64::from_be_bytes(full);
                if !seconds.is_finite() {
                    return Err(format!("object {index} date is not finite"));
                }
                Ok(PlistValue::Date(seconds))
            }
            0x40..=0x6F => {
                let (len, after) = Self::length(bytes, marker & 0xF0)?;
                Self::data_or_string(bytes, marker, index, len, after)
            }
            0xA0..=0xAF => {
                let (len, after) = Self::length(bytes, 0xA0)?;
                self.array(bytes, len, after, depth)
            }
            0xD0..=0xDF => {
                let (len, after) = Self::length(bytes, 0xD0)?;
                self.dictionary(bytes, index, len, after, depth)
            }
            _ => Err(format!(
                "object {index} carries the unsupported marker 0x{marker:02X}"
            )),
        }
    }

    /// The `0x40..=0x6F` arm: data, ASCII and UTF-16-BE strings by the
    /// type nibble.
    fn data_or_string(
        bytes: &[u8],
        marker: u8,
        index: usize,
        len: usize,
        after: usize,
    ) -> BinResult<PlistValue> {
        let payload_end = |width: usize| -> BinResult<usize> {
            len.checked_mul(width)
                .and_then(|span| after.checked_add(span))
                .ok_or_else(|| format!("object {index} payload extent overflows (parse limit)"))
        };
        match marker & 0xF0 {
            0x40 => {
                let end = payload_end(1)?;
                Ok(PlistValue::Data(
                    bytes
                        .get(after..end)
                        .ok_or_else(|| format!("object {index} data payload is truncated"))?
                        .to_vec(),
                ))
            }
            0x50 => {
                let end = payload_end(1)?;
                let raw = bytes
                    .get(after..end)
                    .ok_or_else(|| format!("object {index} string payload is truncated"))?;
                let text = std::str::from_utf8(raw)
                    .map_err(|_| format!("object {index} ascii string is not UTF-8"))?;
                Ok(PlistValue::String(text.to_owned()))
            }
            _ => {
                let end = payload_end(2)?;
                let raw = bytes
                    .get(after..end)
                    .ok_or_else(|| format!("object {index} UTF-16 payload is truncated"))?;
                let units: Vec<u16> = raw
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|pair| u16::from_be_bytes(*pair))
                    .collect();
                String::from_utf16(&units)
                    .map(PlistValue::String)
                    .map_err(|_| format!("object {index} UTF-16 string is malformed"))
            }
        }
    }

    /// The `0xA0` arm: an array of object references.
    fn array(&self, bytes: &[u8], len: usize, after: usize, depth: usize) -> BinResult<PlistValue> {
        let extent = len
            .checked_mul(self.ref_size)
            .and_then(|span| after.checked_add(span))
            .ok_or("the array extent overflows (parse limit)")?;
        if extent > bytes.len() {
            return Err(format!(
                "the array of {len} entries runs past the object (parse limit)"
            ));
        }
        let mut items = Vec::with_capacity(len);
        for slot in 0..len {
            let child = self.ref_at(bytes, after + slot * self.ref_size)?;
            items.push(self.object(child, depth + 1)?);
        }
        Ok(PlistValue::Array(items))
    }

    /// The `0xD0` arm: a dictionary of string keys to values; a key that
    /// is not a string refuses.
    fn dictionary(
        &self,
        bytes: &[u8],
        index: usize,
        len: usize,
        after: usize,
        depth: usize,
    ) -> BinResult<PlistValue> {
        let extent = len
            .checked_mul(2)
            .and_then(|refs| refs.checked_mul(self.ref_size))
            .and_then(|span| after.checked_add(span))
            .ok_or("the dictionary extent overflows (parse limit)")?;
        if extent > bytes.len() {
            return Err(format!(
                "the dictionary of {len} entries runs past the object (parse limit)"
            ));
        }
        let mut table = BTreeMap::new();
        for slot in 0..len {
            let key_ref = self.ref_at(bytes, after + slot * self.ref_size)?;
            let value_ref = self.ref_at(bytes, after + (len + slot) * self.ref_size)?;
            let key = self.object(key_ref, depth + 1)?;
            let PlistValue::String(key) = key else {
                return Err(format!("object {index} dictionary key is not a string"));
            };
            table.insert(key, self.object(value_ref, depth + 1)?);
        }
        Ok(PlistValue::Dictionary(table))
    }

    /// Decodes the length form: the low nibble below 15, else an integer
    /// object following the `0xF` marker nibble.
    fn length(bytes: &[u8], base: u8) -> BinResult<(usize, usize)> {
        let nibble = usize::from(bytes.first().copied().unwrap_or(0) & 0x0F);
        if nibble < 0x0F {
            Ok((nibble, 1))
        } else {
            let size_marker = *bytes.get(1).ok_or("the length integer is missing")?;
            if size_marker & 0xF0 != 0x10 {
                return Err(format!(
                    "the length integer of a 0x{base:02X} object is not an integer marker"
                ));
            }
            let size = usize::from(1u8) << usize::from(size_marker & 0x0F);
            let payload = bytes
                .get(2..2 + size)
                .ok_or("the length integer payload is truncated")?;
            let len = usize::try_from(be_u64(payload))
                .map_err(|_| "the length exceeds the size domain".to_owned())?;
            if len > bytes.len() {
                return Err(format!(
                    "the declared length {len} exceeds the container (parse limit)"
                ));
            }
            Ok((len, 2 + size))
        }
    }

    /// Reads one object reference at `start` (big-endian, `ref_size`
    /// bytes wide).
    fn ref_at(&self, bytes: &[u8], start: usize) -> BinResult<usize> {
        let end = start
            .checked_add(self.ref_size)
            .ok_or("a child reference offset overflows (parse limit)")?;
        let payload = bytes
            .get(start..end)
            .ok_or("a child reference runs past the object end")?;
        usize::try_from(be_u64(payload))
            .map_err(|_| "a reference exceeds the size domain".to_owned())
    }
}

// ---------------------------------------------------------------------
// The XML subset reader.
// ---------------------------------------------------------------------

/// The byte-positioned XML reader over the supported subset.
struct XmlReader<'a> {
    bytes: &'a [u8],
    pos: usize,
    depth: usize,
}

impl<'a> XmlReader<'a> {
    /// The position-bearing refusal.
    fn err<T>(&self, detail: impl Into<String>) -> Result<T, String> {
        Err(format!("at byte {}: {}", self.pos, detail.into()))
    }

    /// Skips whitespace, `<?…?>` prologs, `<!DOCTYPE …>` declarations and
    /// `<!—…—>` comments.
    fn skip_noise(&mut self) {
        loop {
            let rest = &self.bytes[self.pos..];
            if rest.is_empty() {
                return;
            }
            if rest[0].is_ascii_whitespace() {
                self.pos += 1;
            } else if rest.starts_with(b"<?") {
                if let Some(end) = find(rest, b"?>") {
                    self.pos += end + 2;
                } else {
                    self.pos = self.bytes.len();
                }
            } else if rest.starts_with(b"<!DOCTYPE") {
                if let Some(end) = find(rest, b">") {
                    self.pos += end + 1;
                } else {
                    self.pos = self.bytes.len();
                }
            } else if rest.starts_with(b"<!--") {
                if let Some(end) = find(rest, b"-->") {
                    self.pos += end + 3;
                } else {
                    self.pos = self.bytes.len();
                }
            } else {
                return;
            }
        }
    }

    /// Consumes the exact `text` or refuses.
    fn expect(&mut self, text: &str) -> Result<(), String> {
        if self.bytes[self.pos..].starts_with(text.as_bytes()) {
            self.pos += text.len();
            Ok(())
        } else {
            self.err(format!("expected {text:?}"))
        }
    }

    /// The whole document: optional noise, `<plist …>`, one value,
    /// `</plist>`, optional noise, end of input.
    fn parse_document(&mut self) -> Result<PlistValue, String> {
        self.skip_noise();
        if self.bytes.is_empty() {
            return self.err("the document is empty");
        }
        self.expect("<plist")
            .map_err(|_| "the top-level element is not <plist>".to_owned())?;
        self.skip_to_tag_end();
        self.skip_noise();
        let value = self.parse_value()?;
        self.skip_noise();
        self.expect("</plist>")?;
        self.skip_noise();
        if self.pos != self.bytes.len() {
            return self.err("input remains after the top-level element");
        }
        Ok(value)
    }

    /// Skips the rest of an open tag (attributes included) up to `>`.
    fn skip_to_tag_end(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos] != b'>' {
            self.pos += 1;
        }
        if self.pos < self.bytes.len() {
            self.pos += 1;
        }
    }

    /// Skips the rest of an open tag and reports whether it self-closes
    /// (`<array/>`): the byte before the `>` is the `/`.
    fn consume_tag_end(&mut self) -> bool {
        let start = self.pos;
        while self.pos < self.bytes.len() && self.bytes[self.pos] != b'>' {
            self.pos += 1;
        }
        let self_closed = self.pos > start && self.bytes[self.pos - 1] == b'/';
        if self.pos < self.bytes.len() {
            self.pos += 1;
        }
        self_closed
    }

    /// One plist value at the current position, under the recursion cap
    /// (HM-118 A2): a deeper document refuses typed instead of risking
    /// the stack.
    fn parse_value(&mut self) -> Result<PlistValue, String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            let err = self.err(format!(
                "the plist nests deeper than the {MAX_DEPTH}-level parse limit"
            ));
            self.depth -= 1;
            return err;
        }
        let out = self.parse_value_inner();
        self.depth -= 1;
        out
    }

    fn parse_value_inner(&mut self) -> Result<PlistValue, String> {
        self.skip_noise();
        if !self.bytes[self.pos..].starts_with(b"<") {
            return self.err("expected an element");
        }
        if self.bytes[self.pos..].starts_with(b"<dict") {
            self.pos += 5;
            if self.consume_tag_end() {
                // A self-closed `<dict/>` is an empty dictionary.
                return Ok(PlistValue::Dictionary(BTreeMap::new()));
            }
            return self.parse_dict_body();
        }
        if self.bytes[self.pos..].starts_with(b"<array") {
            self.pos += 6;
            if self.consume_tag_end() {
                // A self-closed `<array/>` is an empty array.
                return Ok(PlistValue::Array(Vec::new()));
            }
            let mut items = Vec::new();
            loop {
                self.skip_noise();
                if self.bytes[self.pos..].starts_with(b"</array>") {
                    self.pos += 8;
                    return Ok(PlistValue::Array(items));
                }
                items.push(self.parse_value()?);
            }
        }
        if self.bytes[self.pos..].starts_with(b"<true") {
            self.pos += 5;
            self.skip_to_tag_end();
            return Ok(PlistValue::Bool(true));
        }
        if self.bytes[self.pos..].starts_with(b"<false") {
            self.pos += 6;
            self.skip_to_tag_end();
            return Ok(PlistValue::Bool(false));
        }
        let (tag, content_start) = self.open_tag()?;
        let content = self.text_until_close(tag)?;
        let value = match tag {
            "string" => PlistValue::String(decode_entities(&content, content_start)?),
            "integer" => {
                let text = content.trim();
                let value = text.parse::<i64>().map_err(|_| {
                    format!("at byte {content_start}: integer is malformed: {text:?}")
                })?;
                PlistValue::Integer(value)
            }
            "real" => {
                let text = content.trim();
                let value = text
                    .parse::<f64>()
                    .map_err(|_| format!("at byte {content_start}: real is malformed: {text:?}"))?;
                PlistValue::Real(value)
            }
            "data" => {
                let compact: String = content
                    .chars()
                    .filter(|c| !c.is_ascii_whitespace())
                    .collect();
                let bytes = base64_decode(compact.trim())
                    .map_err(|_| format!("at byte {content_start}: data is not valid base64"))?;
                PlistValue::Data(bytes)
            }
            "date" => {
                let text = content.trim();
                let seconds = parse_apple_date(text).ok_or_else(|| {
                    format!(
                        "at byte {content_start}: date is outside the canonical subset: {text:?}"
                    )
                })?;
                PlistValue::Date(seconds)
            }
            other => {
                return self.err(format!(
                    "the element <{other}> is outside the supported subset"
                ));
            }
        };
        Ok(value)
    }

    /// The `<key>…</key>` / dict body: alternating string keys and
    /// values.
    fn parse_dict_body(&mut self) -> Result<PlistValue, String> {
        let mut table = BTreeMap::new();
        loop {
            self.skip_noise();
            if self.bytes[self.pos..].starts_with(b"</dict>") {
                self.pos += 7;
                return Ok(PlistValue::Dictionary(table));
            }
            if !self.bytes[self.pos..].starts_with(b"<key>") {
                return self.err("expected a <key> element inside the dict");
            }
            self.pos += 5;
            let content_start = self.pos;
            let key = self.text_until_close("key")?;
            let key = decode_entities(&key, content_start)?;
            self.skip_noise();
            let value = self.parse_value()?;
            table.insert(key, value);
        }
    }

    /// Reads the open tag at the current position (`<name`): returns the
    /// tag name and the position after `>`.
    fn open_tag(&mut self) -> Result<(&'a str, usize), String> {
        let rest = &self.bytes[self.pos..];
        let name_start = self.pos + 1;
        let name_len = rest[1..]
            .iter()
            .position(|b| b.is_ascii_whitespace() || *b == b'>')
            .ok_or("the tag is unterminated")?;
        let name = std::str::from_utf8(&self.bytes[name_start..name_start + name_len])
            .map_err(|_| "the tag name is not UTF-8".to_owned())?;
        self.pos += 1 + name_len;
        self.skip_to_tag_end();
        Ok((name, self.pos))
    }

    /// Reads raw text up to `</name>`, refusing nested elements; returns
    /// the text and remembers the start position for error messages.
    fn text_until_close(&mut self, tag: &str) -> Result<String, String> {
        let close = format!("</{tag}>");
        let start = self.pos;
        let rest = &self.bytes[self.pos..];
        let end = find(rest, close.as_bytes())
            .ok_or_else(|| format!("at byte {start}: the <{tag}> element is unterminated"))?;
        let text = &rest[..end];
        if find(text, b"<").is_some() {
            return self.err(format!("the <{tag}> element carries a nested element"));
        }
        self.pos += end + close.len();
        Ok(String::from_utf8_lossy(text).into_owned())
    }
}

/// The index of `needle` in `haystack`, if present.
fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    (0..=haystack.len() - needle.len()).find(|i| haystack[*i..*i + needle.len()] == *needle)
}

/// Decodes the five named entities plus decimal and hex character
/// references; positions in refusals are relative to the element start.
fn decode_entities(text: &str, start: usize) -> Result<String, String> {
    if !text.contains('&') {
        return Ok(text.to_owned());
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.char_indices().peekable();
    while let Some((index, c)) = chars.next() {
        if c != '&' {
            out.push(c);
            continue;
        }
        let rest = &text[index + 1..];
        let semicolon = rest
            .find(';')
            .ok_or_else(|| format!("at byte {}: the entity is unterminated", start + index))?;
        let name = &rest[..semicolon];
        let decoded = match name {
            "lt" => "<".to_owned(),
            "gt" => ">".to_owned(),
            "amp" => "&".to_owned(),
            "quot" => "\"".to_owned(),
            "apos" => "'".to_owned(),
            _ if name.starts_with("#x") || name.starts_with("#X") => {
                let value = u32::from_str_radix(&name[2..], 16).map_err(|_| {
                    format!("at byte {}: the hex reference is malformed", start + index)
                })?;
                char::from_u32(value)
                    .ok_or_else(|| {
                        format!("at byte {}: the reference is out of range", start + index)
                    })?
                    .to_string()
            }
            _ if name.starts_with('#') => {
                let value = name[1..].parse::<u32>().map_err(|_| {
                    format!(
                        "at byte {}: the decimal reference is malformed",
                        start + index
                    )
                })?;
                char::from_u32(value)
                    .ok_or_else(|| {
                        format!("at byte {}: the reference is out of range", start + index)
                    })?
                    .to_string()
            }
            _ => {
                return Err(format!(
                    "at byte {}: the entity &{}; is outside the supported subset",
                    start + index,
                    name
                ));
            }
        };
        out.push_str(&decoded);
        for _ in 0..=semicolon {
            chars.next();
        }
    }
    Ok(out)
}

/// The in-house base64 decoder (standard alphabet, `=` padding, no
/// external dependency).
fn base64_decode(text: &str) -> Result<Vec<u8>, &'static str> {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let value_of = |byte: u8| -> Result<u8, &'static str> {
        match ALPHABET.iter().position(|a| *a == byte) {
            Some(position) => u8::try_from(position).map_err(|_| "the alphabet is ASCII"),
            None => Err("the data is not base64"),
        }
    };
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let mut buffer = 0u32;
    let mut bits = 0u32;
    let mut padding = 0u32;
    for byte in text.bytes() {
        if byte == b'=' {
            padding += 1;
            continue;
        }
        if padding > 0 {
            return Err("the data continues after the padding");
        }
        buffer = (buffer << 6) | u32::from(value_of(byte)?);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(
                u8::try_from((buffer >> bits) & 0xFF).map_err(|_| "the byte is out of range")?,
            );
        }
    }
    let padded = text.len() + usize::try_from(padding).unwrap_or(0);
    if padding > 2 || !padded.is_multiple_of(4) {
        return Err("the base64 block size is not a multiple of four");
    }
    Ok(out)
}
