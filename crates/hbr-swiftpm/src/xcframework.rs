//! The `XCFramework` consumption seam (HM-50 A2: "`XCFramework` slice
//! selection picks the variant matching platform, arch and
//! simulator/catalyst variant"): the framework's `Info.plist` parses
//! with zero subprocess calls and zero third-party dependencies — the
//! same culture as the declarative `Package.swift` subset parser. The
//! plist reader accepts exactly the XML-plist subset Apple's
//! `xcodebuild -create-xcframework` emits (`dict`, `array`, `string`,
//! `key`); the binary plist form and every other node fail closed with
//! a typed diagnostic, never guessed around.

use std::path::Path;

use crate::error::{SwiftpmError, SwiftpmResult};

/// The Info.plist file name at the framework root.
const PLIST_FILE: &str = "Info.plist";

/// The binary-plist magic: outside the subset, refused by name.
const BINARY_PLIST_MAGIC: &[u8] = b"bplist00";

/// The `Info.plist` input size ceiling: an input past it refuses typed
/// before the scanner reads it (HM-118 A2).
const MAX_XC_PLIST_BYTES: usize = 8 * 1024 * 1024;

/// The nesting ceiling for the XML plist scanner: a deeper document
/// refuses typed instead of risking the stack (HM-118 A2).
const MAX_XC_PLIST_DEPTH: u32 = 128;

/// The slice variant a `LibraryIdentifier` suffix or a
/// `SupportedPlatformVariant` key names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum XcVariant {
    /// The simulator variant of an Apple platform.
    Simulator,
    /// The Mac Catalyst variant.
    MacCatalyst,
}

impl std::fmt::Display for XcVariant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl XcVariant {
    /// The plist spelling (`"simulator"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            XcVariant::Simulator => "simulator",
            XcVariant::MacCatalyst => "maccatalyst",
        }
    }

    /// Parses the plist spelling; `None` for anything else (the caller
    /// fails closed).
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "simulator" => Some(XcVariant::Simulator),
            "maccatalyst" => Some(XcVariant::MacCatalyst),
            _ => None,
        }
    }
}

/// The destination a build selects a slice for: the platform, the
/// architecture and the variant (a device build carries no variant).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SliceDestination {
    /// The lowercase platform (`"ios"`, `"macos"`, `"maccatalyst"`, …).
    pub platform: String,
    /// The architecture (`"arm64"`, `"x86_64"`).
    pub arch: String,
    /// The destination variant; `None` is the device form.
    pub variant: Option<XcVariant>,
}

impl SliceDestination {
    /// Builds a destination; the platform is lowercased (the plist
    /// spellings are lowercase and the destination comes from argv).
    #[must_use]
    pub fn new(
        platform: impl Into<String>,
        arch: impl Into<String>,
        variant: Option<XcVariant>,
    ) -> Self {
        SliceDestination {
            platform: platform.into().to_ascii_lowercase(),
            arch: arch.into(),
            variant,
        }
    }
}

/// One entry of the `AvailableLibraries` array.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AvailableLibrary {
    /// The slice directory name (`"ios-arm64_x86_64-simulator"`).
    pub library_identifier: String,
    /// The product inside the slice directory (`"CartHost.framework"`).
    pub library_path: String,
    /// The architectures the slice carries, from
    /// `SupportedArchitectures` (absent in legacy frameworks).
    pub supported_architectures: Vec<String>,
    /// The declared variant, from `SupportedPlatformVariant`.
    pub variant: Option<XcVariant>,
}

/// The parsed `XCFramework` manifest: the `AvailableLibraries` array plus
/// the selection that picks one slice per build destination.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XcFramework {
    libraries: Vec<AvailableLibrary>,
}

impl XcFramework {
    /// Opens a framework directory by reading its real `Info.plist`.
    ///
    /// # Errors
    ///
    /// [`SwiftpmError::XcFrameworkPlistInvalid`] (`HBR-0519`) when the
    /// plist is missing, binary-form or outside the parsed subset.
    pub fn open(framework_dir: &Path) -> SwiftpmResult<Self> {
        let path = framework_dir.join(PLIST_FILE);
        let bytes =
            std::fs::read(&path).map_err(|error| SwiftpmError::XcFrameworkPlistInvalid {
                detail: format!("{PLIST_FILE} could not be read: {error}"),
            })?;
        Self::from_plist(&bytes)
    }

    /// Parses the real `Info.plist` bytes: the XML-plist subset only.
    ///
    /// # Errors
    ///
    /// [`SwiftpmError::XcFrameworkPlistInvalid`] (`HBR-0519`) for the
    /// binary-plist magic, unsupported nodes or a missing/ill-shaped
    /// `AvailableLibraries` array.
    pub fn from_plist(bytes: &[u8]) -> SwiftpmResult<Self> {
        if bytes.len() > MAX_XC_PLIST_BYTES {
            return Err(SwiftpmError::XcFrameworkPlistInvalid {
                detail: format!(
                    "the Info.plist is {} bytes over the {MAX_XC_PLIST_BYTES}-byte parse limit",
                    bytes.len() - MAX_XC_PLIST_BYTES
                ),
            });
        }
        if bytes.starts_with(BINARY_PLIST_MAGIC) {
            return Err(SwiftpmError::XcFrameworkPlistInvalid {
                detail: "the Info.plist is the binary plist form; the parsed subset is the XML \
                         plist Apple's -create-xcframework emits"
                    .to_owned(),
            });
        }
        let root = plist_root(bytes)?;
        let dict = root.as_dict()?;
        let Some(libraries) = dict_entry(dict, "AvailableLibraries") else {
            return Err(SwiftpmError::XcFrameworkPlistInvalid {
                detail: "the Info.plist carries no AvailableLibraries array".to_owned(),
            });
        };
        let entries = libraries.as_array()?;
        let mut libs = Vec::with_capacity(entries.len());
        for entry in entries {
            let dict = entry.as_dict()?;
            let identifier = required_string(dict, "LibraryIdentifier")?;
            let library_path = required_string(dict, "LibraryPath")?;
            let architectures = match dict_entry(dict, "SupportedArchitectures") {
                Some(value) => {
                    let items = value.as_array()?;
                    let mut archs = Vec::with_capacity(items.len());
                    for item in items {
                        archs.push(required_string_value(item)?);
                    }
                    archs
                }
                None => Vec::new(),
            };
            let variant = match dict_entry(dict, "SupportedPlatformVariant") {
                Some(value) => {
                    let raw = required_string_value(value)?;
                    Some(XcVariant::parse(&raw).ok_or_else(|| {
                        SwiftpmError::XcFrameworkPlistInvalid {
                            detail: format!(
                                "the SupportedPlatformVariant {raw:?} is outside the parsed \
                                 subset (simulator | maccatalyst)"
                            ),
                        }
                    })?)
                }
                None => None,
            };
            libs.push(AvailableLibrary {
                library_identifier: identifier,
                library_path,
                supported_architectures: architectures,
                variant,
            });
        }
        Ok(XcFramework { libraries: libs })
    }

    /// Every declared slice, in plist order.
    #[must_use]
    pub fn libraries(&self) -> &[AvailableLibrary] {
        &self.libraries
    }

    /// Picks the slice matching `destination` (HM-50 A2): the platform
    /// and variant must match and the architecture must be declared
    /// (from `SupportedArchitectures`, or the identifier's arch list in
    /// legacy exports). Declared architectures rank above identifier
    /// archs; ties resolve deterministically on the sorted identifier.
    /// Catalyst destinations match the `maccatalyst` variant first
    /// (legacy catalyst slices ride an `ios` identifier prefix).
    ///
    /// # Errors
    ///
    /// [`SwiftpmError::XcFrameworkSliceMissing`] (`HBR-0520`) naming the
    /// destination and the available identifiers.
    pub fn select_slice(&self, destination: &SliceDestination) -> SwiftpmResult<&AvailableLibrary> {
        let platform_matches = |library: &AvailableLibrary| {
            let (identifier_platform, _, identifier_variant) =
                parse_identifier(&library.library_identifier);
            let declared_variant = library.variant.or(identifier_variant);
            match declared_variant {
                Some(variant) => {
                    destination.variant == Some(variant)
                        && (destination.platform == identifier_platform
                            || variant == XcVariant::MacCatalyst)
                }
                None => {
                    destination.variant.is_none() && destination.platform == identifier_platform
                }
            }
        };
        let arch_rank = |library: &AvailableLibrary| {
            if library
                .supported_architectures
                .iter()
                .any(|arch| arch == &destination.arch)
            {
                2
            } else {
                let (_, identifier_archs, _) = parse_identifier(&library.library_identifier);
                usize::from(
                    identifier_archs
                        .iter()
                        .any(|arch| arch == &destination.arch),
                )
            }
        };
        let mut candidates: Vec<(&AvailableLibrary, usize)> = self
            .libraries
            .iter()
            .filter(|library| platform_matches(library))
            .map(|library| (library, arch_rank(library)))
            .filter(|(_, rank)| *rank > 0)
            .collect();
        candidates.sort_by(|(left, left_rank), (right, right_rank)| {
            right_rank
                .cmp(left_rank)
                .then_with(|| left.library_identifier.cmp(&right.library_identifier))
        });
        candidates
            .first()
            .map(|(library, _)| *library)
            .ok_or_else(|| SwiftpmError::XcFrameworkSliceMissing {
                detail: format!(
                    "{} on {} — the framework carries [{}]",
                    destination.arch,
                    destination
                        .variant
                        .map_or(destination.platform.clone(), |variant| {
                            format!("{}-{}", destination.platform, variant.as_str())
                        }),
                    self.libraries
                        .iter()
                        .map(|library| library.library_identifier.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            })
    }
}

/// The grammar of a `LibraryIdentifier`:
/// `<platform>[-<arch>[<arch>…]][-<variant>]` — archs are
/// underscore-joined (`ios-arm64_x86_64-simulator`).
fn parse_identifier(identifier: &str) -> (String, Vec<String>, Option<XcVariant>) {
    let mut segments = identifier.split('-');
    let platform = segments.next().unwrap_or_default().to_owned();
    let mut archs_raw = String::new();
    let mut variant = None;
    for segment in segments {
        if let Some(parsed) = XcVariant::parse(segment) {
            variant = Some(parsed);
        } else if archs_raw.is_empty() {
            archs_raw.push_str(segment);
        } else {
            archs_raw.push('-');
            archs_raw.push_str(segment);
        }
    }
    let archs = archs_raw
        .split('_')
        .filter(|arch| !arch.is_empty())
        .map(str::to_owned)
        .collect();
    (platform, archs, variant)
}

// ---------------------------------------------------------------------------
// The XML-plist subset reader (dict | array | string + key labels).
// ---------------------------------------------------------------------------

/// A parsed plist value.
#[derive(Clone, Debug, PartialEq, Eq)]
enum PlistValue {
    String(String),
    Array(Vec<PlistValue>),
    Dict(Vec<(String, PlistValue)>),
}

impl PlistValue {
    fn as_dict(&self) -> SwiftpmResult<&Vec<(String, PlistValue)>> {
        match self {
            PlistValue::Dict(entries) => Ok(entries),
            other => Err(SwiftpmError::XcFrameworkPlistInvalid {
                detail: format!("expected a <dict>, found {other:?}"),
            }),
        }
    }

    fn as_array(&self) -> SwiftpmResult<&Vec<PlistValue>> {
        match self {
            PlistValue::Array(items) => Ok(items),
            other => Err(SwiftpmError::XcFrameworkPlistInvalid {
                detail: format!("expected an <array>, found {other:?}"),
            }),
        }
    }
}

/// The scanner over the plist bytes: tags, text and entity-decoded
/// strings, positioned for diagnostics.
struct PlistScanner<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> PlistScanner<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        PlistScanner { bytes, pos: 0 }
    }

    /// Skips whitespace, comments, the XML declaration and doctype.
    fn skip_ignorable(&mut self) {
        loop {
            while self
                .bytes
                .get(self.pos)
                .is_some_and(u8::is_ascii_whitespace)
            {
                self.pos += 1;
            }
            if self.bytes[self.pos..].starts_with(b"<!--")
                && let Some(end) = find(self.bytes, self.pos, b"-->")
            {
                self.pos = end + 3;
                continue;
            }
            if (self.bytes[self.pos..].starts_with(b"<?")
                || self.bytes[self.pos..].starts_with(b"<!"))
                && let Some(end) = find(self.bytes, self.pos, b">")
            {
                self.pos = end + 1;
                continue;
            }
            return;
        }
    }

    fn expect(&mut self, token: &[u8]) -> SwiftpmResult<()> {
        if self.bytes[self.pos..].starts_with(token) {
            self.pos += token.len();
            Ok(())
        } else {
            Err(SwiftpmError::XcFrameworkPlistInvalid {
                detail: format!(
                    "expected {} at byte {}",
                    String::from_utf8_lossy(token),
                    self.pos
                ),
            })
        }
    }

    /// Consumes one `<name>`/`</name>` tag and returns the bare name.
    fn tag(&mut self) -> SwiftpmResult<String> {
        self.expect(b"<")?;
        let start = self.pos;
        while self.bytes.get(self.pos).is_some_and(|byte| *byte != b'>') {
            self.pos += 1;
        }
        let raw = self.bytes.get(start..self.pos).ok_or_else(|| {
            SwiftpmError::XcFrameworkPlistInvalid {
                detail: "unterminated tag".to_owned(),
            }
        })?;
        self.expect(b">")?;
        let raw = String::from_utf8_lossy(raw).to_string();
        let name = raw.trim().trim_start_matches('/').trim_end_matches('/');
        // Attributes ride after whitespace (`<plist version="1.0">`); the
        // subset only needs the element name.
        let name = name
            .split_ascii_whitespace()
            .next()
            .unwrap_or_default()
            .to_owned();
        Ok(name)
    }

    /// Reads the decoded text up to the next `<`.
    fn text(&mut self) -> SwiftpmResult<String> {
        let start = self.pos;
        while self.bytes.get(self.pos).is_some_and(|byte| *byte != b'<') {
            self.pos += 1;
        }
        let raw = self.bytes.get(start..self.pos).ok_or_else(|| {
            SwiftpmError::XcFrameworkPlistInvalid {
                detail: "unterminated text".to_owned(),
            }
        })?;
        Ok(decode_entities(&String::from_utf8_lossy(raw)))
    }

    /// Whether a closing tag starts here.
    fn at_closing(&self) -> bool {
        self.bytes[self.pos..].starts_with(b"</")
    }
}

fn find(haystack: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    if haystack.len() < needle.len() {
        return None;
    }
    (from..=haystack.len() - needle.len()).find(|offset| haystack[*offset..].starts_with(needle))
}

/// Decodes the five XML entities Apple's plist emitter can write.
fn decode_entities(raw: &str) -> String {
    let entities: [(&str, char); 5] = [
        ("&amp;", '&'),
        ("&lt;", '<'),
        ("&gt;", '>'),
        ("&quot;", '"'),
        ("&apos;", '\''),
    ];
    let mut decoded = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(position) = rest.find('&') {
        decoded.push_str(&rest[..position]);
        let tail = &rest[position..];
        if let Some((entity, char)) = entities.iter().find(|(entity, _)| tail.starts_with(entity)) {
            decoded.push(*char);
            rest = &tail[entity.len()..];
        } else {
            decoded.push('&');
            rest = &tail[1..];
        }
    }
    decoded.push_str(rest);
    decoded
}

/// Parses one element (recursively): `<string>`, `<array>`, `<dict>` —
/// anything else is outside the subset and refused by name.
fn parse_element(scanner: &mut PlistScanner<'_>, depth: u32) -> SwiftpmResult<PlistValue> {
    if depth > MAX_XC_PLIST_DEPTH {
        return Err(SwiftpmError::XcFrameworkPlistInvalid {
            detail: format!(
                "the plist nests deeper than the {MAX_XC_PLIST_DEPTH}-level parse limit"
            ),
        });
    }
    scanner.skip_ignorable();
    let name = scanner.tag()?;
    match name.as_str() {
        "string" => {
            let value = scanner.text()?;
            scanner.expect(b"</string>")?;
            Ok(PlistValue::String(value))
        }
        "array" => {
            let mut items = Vec::new();
            loop {
                scanner.skip_ignorable();
                if scanner.at_closing() {
                    scanner.tag()?;
                    return Ok(PlistValue::Array(items));
                }
                items.push(parse_element(scanner, depth + 1)?);
            }
        }
        "dict" => {
            let mut entries: Vec<(String, PlistValue)> = Vec::new();
            loop {
                scanner.skip_ignorable();
                if scanner.at_closing() {
                    scanner.tag()?;
                    return Ok(PlistValue::Dict(entries));
                }
                let key_name = scanner.tag()?;
                if key_name != "key" {
                    return Err(SwiftpmError::XcFrameworkPlistInvalid {
                        detail: format!(
                            "the <dict> entry names <{key_name}> where only <key> is legal"
                        ),
                    });
                }
                let key = scanner.text()?;
                scanner.expect(b"</key>")?;
                let value = parse_element(scanner, depth + 1)?;
                entries.push((key, value));
            }
        }
        other => Err(SwiftpmError::XcFrameworkPlistInvalid {
            detail: format!(
                "the <{other}> node is outside the parsed subset (dict, array, string, key)"
            ),
        }),
    }
}

/// Parses the whole document into its root value (the `<plist>` wrapper
/// plus exactly one root element).
fn plist_root(bytes: &[u8]) -> SwiftpmResult<PlistValue> {
    let mut scanner = PlistScanner::new(bytes);
    scanner.skip_ignorable();
    let name = scanner.tag()?;
    if name != "plist" {
        return Err(SwiftpmError::XcFrameworkPlistInvalid {
            detail: format!(
                "the document root is <{name}>, not the <plist> wrapper the subset parses"
            ),
        });
    }
    let value = parse_element(&mut scanner, 0)?;
    scanner.skip_ignorable();
    let closing = scanner.tag()?;
    if closing != "plist" {
        return Err(SwiftpmError::XcFrameworkPlistInvalid {
            detail: format!("the <plist> wrapper closes with </{closing}>"),
        });
    }
    Ok(value)
}

/// The dict entry for `key`, if present (the parsed dict is a vec of
/// pairs; plist order is preserved).
fn dict_entry<'a>(dict: &'a [(String, PlistValue)], key: &str) -> Option<&'a PlistValue> {
    dict.iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value)
}

/// Reads a required string entry from a dict.
fn required_string(dict: &[(String, PlistValue)], key: &str) -> SwiftpmResult<String> {
    let value = dict_entry(dict, key).ok_or_else(|| SwiftpmError::XcFrameworkPlistInvalid {
        detail: format!("the entry carries no {key} string"),
    })?;
    required_string_value(value)
}

fn required_string_value(value: &PlistValue) -> SwiftpmResult<String> {
    match value {
        PlistValue::String(text) => Ok(text.clone()),
        other => Err(SwiftpmError::XcFrameworkPlistInvalid {
            detail: format!("expected a <string>, found {other:?}"),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The parser walks the real plist shape (entities decode, doctype
    /// and comments are ignorable, nesting nests).
    #[test]
    fn the_subset_parses_the_documented_shape() {
        let plist = r#"<?xml version="1.0" encoding="UTF-8"?>
<!-- a comment -->
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>LibraryIdentifier</key>
	<string>ios-arm64_x86_64-simulator</string>
	<key>SupportedArchitectures</key>
	<array>
		<string>arm64</string>
		<string>x86_64</string>
	</array>
	<key>Notes</key>
	<string>a &amp; b &lt;c&gt;</string>
</dict>
</plist>
"#;
        let root = plist_root(plist.as_bytes()).expect("parses");
        let dict = root.as_dict().expect("dict");
        assert_eq!(
            required_string(dict, "LibraryIdentifier").expect("identifier"),
            "ios-arm64_x86_64-simulator"
        );
        assert_eq!(
            required_string(dict, "Notes").expect("notes"),
            "a & b <c>",
            "the XML entities decode"
        );
        let archs = dict
            .iter()
            .find(|(name, _)| name == "SupportedArchitectures")
            .map(|(_, value)| value)
            .expect("the array")
            .as_array()
            .expect("array");
        assert_eq!(archs.len(), 2);
    }

    /// Unknown nodes and malformed nesting fail closed with the typed
    /// diagnostic.
    #[test]
    fn unsupported_nodes_fail_closed() {
        let integer =
            "<plist version=\"1.0\"><dict><key>X</key><integer>7</integer></dict></plist>";
        let error = plist_root(integer.as_bytes()).expect_err("integer is outside the subset");
        assert!(
            error.diagnostic().message().contains("<integer>"),
            "the offending node is named: {}",
            error.diagnostic().message()
        );
        let mismatched =
            "<plist version=\"1.0\"><dict><key>X</key><string>v</array></dict></plist>";
        plist_root(mismatched.as_bytes()).expect_err("the mismatched closer refuses");
    }

    #[test]
    fn deep_nesting_refuses_past_the_depth_limit() {
        let mut text = String::from("<plist version=\"1.0\">");
        for _ in 0..256 {
            text.push_str("<array>");
        }
        text.push_str("<string>leaf</string>");
        for _ in 0..256 {
            text.push_str("</array>");
        }
        text.push_str("</plist>");
        let error = plist_root(text.as_bytes()).expect_err("the nesting crosses the depth limit");
        let rendered = error.diagnostic().message().to_owned();
        assert!(
            rendered.contains("parse limit"),
            "the refusal names the depth limit: {rendered}"
        );
    }

    #[test]
    fn an_oversized_info_plist_refuses_before_scanning() {
        let huge = vec![b' '; 8 * 1024 * 1024 + 1];
        let error = XcFramework::from_plist(&huge).expect_err("the plist crosses the size limit");
        let rendered = error.diagnostic().message().to_owned();
        assert!(
            rendered.contains("parse limit"),
            "the refusal names the parse limit: {rendered}"
        );
    }
}
