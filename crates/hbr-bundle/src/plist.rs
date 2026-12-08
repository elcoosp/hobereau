//! The minimal Info.plist value subset and its canonical serialization
//! (HM-29 A1: "canonical plist serialization"). Dict keys render in sorted
//! order with fixed two-space indentation — the same canonical style as
//! the `hbr-fixtures` plist builder, so synthesized plists are byte-stable
//! across roots and golden-comparable. The phase-1 reader
//! ([`parse_info_plist_xml`]) accepts exactly this subset, so an
//! `INFOPLIST_FILE` parsed by the bundle stage round-trips through the
//! canonical writer byte-for-byte up to key order.
//!
//! `hbr-bundle` cannot depend on `hbr-fixtures` at runtime (§A.5 DAG:
//! `hbr-bundle ← diag, fs, cas, model`), so the small writer lives here;
//! the format matches the fixture builder's `PlistValue::to_xml` subset.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::error::{BundleError, BundleResult};

/// The plist value subset an Info.plist needs (HM-29): strings, integers,
/// booleans and string arrays. Dicts are the `BTreeMap` the renderer
/// walks; nested free-form dicts are out of the phase-1 subset and a
/// future extension (append-only, never a silent coercion).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlistEntry {
    /// A string value.
    String(String),
    /// A signed integer value.
    Integer(i64),
    /// A boolean value.
    Boolean(bool),
    /// An ordered array of strings (e.g. `UISupportedInterfaceOrientations`).
    Array(Vec<String>),
}

impl PlistEntry {
    /// Renders the canonical XML body for this value at `depth`.
    ///
    /// # Errors
    ///
    /// [`crate::error::BundleError::PlanInvalid`] is never produced here;
    /// the signature matches [`crate::plan::InfoPlist::to_xml`] for uniform
    /// `?` composition.
    pub fn write_xml(&self, out: &mut String, depth: u32) -> BundleResult<()> {
        for _ in 0..depth {
            out.push_str("  ");
        }
        match self {
            PlistEntry::String(text) => write_tag(out, "string", &xml_escape(text)),
            PlistEntry::Integer(value) => write_tag(out, "integer", &value.to_string()),
            PlistEntry::Boolean(value) => {
                let _ = writeln!(out, "<{}/>", if *value { "true" } else { "false" });
            }
            PlistEntry::Array(items) => {
                if items.is_empty() {
                    out.push_str("<array/>\n");
                    return Ok(());
                }
                out.push_str("<array>\n");
                for item in items {
                    for _ in 0..=(depth + 1) {
                        out.push_str("  ");
                    }
                    write_tag(out, "string", &xml_escape(item));
                }
                for _ in 0..depth {
                    out.push_str("  ");
                }
                out.push_str("</array>\n");
            }
        }
        Ok(())
    }
}

/// Renders the canonical XML plist for `entries` (full document, with the
/// `PropertyList-1.0.dtd` header and a trailing newline). Keys serialize
/// in sorted `BTreeMap` order.
///
/// # Errors
///
/// [`BundleError::PlanInvalid`] when the entries cannot be rendered — in
/// practice only through unexpected writer failures, which are carried as
/// detail text.
pub fn render_canonical(entries: &BTreeMap<String, PlistEntry>) -> BundleResult<String> {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n",
    );
    // BTreeMap iteration is sorted: canonical key order (A1).
    for (key, value) in entries {
        out.push_str("  ");
        write_tag(&mut out, "key", &xml_escape(key));
        value.write_xml(&mut out, 1)?;
    }
    out.push_str("</dict>\n</plist>\n");
    Ok(out)
}

/// Writes `<tag>body</tag>` on its own line.
fn write_tag(out: &mut String, tag: &str, body: &str) {
    let _ = writeln!(out, "<{tag}>{body}</{tag}>");
}

/// Escapes the five XML special characters.
fn xml_escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

/// Decodes the five XML entities the writer escapes (the reader inverse).
fn xml_unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// The strict phase-1 Info.plist reader (HM-29 scope: "`INFOPLIST_FILE`"):
/// parses a top-level `<dict>` of `string`/`integer`/`true`/`false`/
/// `array`-of-strings values — exactly the subset the crate's canonical
/// writer (the private `render_canonical`) emits — and
/// refuses everything else with [`BundleError::PlistFileInvalid`]
/// (`HBR-0811`) naming the offending tag and byte position. Nested dicts,
/// `data`, `date` and `real` values are the reader's refusals (P2: typed,
/// never a silent coercion); no comments, CDATA or PCDATA beyond the
/// element bodies are accepted.
///
/// # Errors
///
/// [`BundleError::PlistFileInvalid`] on any shape outside the subset.
pub fn parse_info_plist_xml(bytes: &[u8]) -> BundleResult<BTreeMap<String, PlistEntry>> {
    let text = std::str::from_utf8(bytes).map_err(|error| BundleError::PlistFileInvalid {
        path: PLIST_INPUT_NAME.to_owned(),
        detail: format!("the plist is not UTF-8: {error}"),
    })?;
    let mut parser = PlistParser::new(text);
    parser.parse()
}

/// The detail path the reader attributes shape failures to (the caller
/// wraps I/O failures with the concrete file path).
const PLIST_INPUT_NAME: &str = "<info-plist-file>";

/// The strict reader state: a cursor over the document text.
struct PlistParser<'a> {
    text: &'a str,
    pos: usize,
}

impl<'a> PlistParser<'a> {
    fn new(text: &'a str) -> Self {
        PlistParser { text, pos: 0 }
    }

    fn invalid(detail: String) -> BundleError {
        BundleError::PlistFileInvalid {
            path: PLIST_INPUT_NAME.to_owned(),
            detail,
        }
    }

    /// Skips whitespace, the XML declaration and the DOCTYPE.
    fn skip_prolog(&mut self) -> BundleResult<()> {
        self.skip_whitespace();
        for prolog_tag in ["<?", "<!"] {
            if self.text[self.pos..].starts_with(prolog_tag) {
                let close = self.text[self.pos + 2..]
                    .find('>')
                    .map(|at| self.pos + 2 + at)
                    .ok_or_else(|| {
                        Self::invalid(format!(
                            "unterminated {} prolog starting at byte {}",
                            if prolog_tag == "<?" {
                                "declaration"
                            } else {
                                "DOCTYPE"
                            },
                            self.pos
                        ))
                    })?;
                self.pos = close + 1;
                self.skip_whitespace();
            }
        }
        Ok(())
    }

    fn skip_whitespace(&mut self) {
        while self.text[self.pos..].starts_with(|ch: char| ch.is_whitespace()) {
            self.pos += 1;
        }
    }

    /// Requires `needle` at the cursor.
    fn expect(&mut self, needle: &str, what: &str) -> BundleResult<()> {
        if self.text[self.pos..].starts_with(needle) {
            self.pos += needle.len();
            Ok(())
        } else {
            Err(Self::invalid(format!(
                "expected {what} at byte {}, found {:?}",
                self.pos,
                self.text[self.pos..].chars().take(24).collect::<String>()
            )))
        }
    }

    /// Consumes `<tag>body</tag>` and returns the escaped body text.
    fn element_body(&mut self, tag: &str) -> BundleResult<String> {
        self.expect("<", &format!("<{tag}>"))?;
        self.expect(tag, &format!("<{tag}>"))?;
        self.expect(">", &format!("the end of the <{tag}> open tag"))?;
        let closing = format!("</{tag}>");
        let end = self.text[self.pos..].find(&closing).ok_or_else(|| {
            Self::invalid(format!(
                "unterminated <{tag}> element starting at byte {}",
                self.pos
            ))
        })? + self.pos;
        let body = self.text[self.pos..end].to_owned();
        self.pos = end + closing.len();
        Ok(body)
    }

    fn parse(&mut self) -> BundleResult<BTreeMap<String, PlistEntry>> {
        self.skip_prolog()?;
        self.expect("<plist", "<plist version=\"1.0\">")?;
        self.skip_whitespace();
        self.expect("version=\"1.0\"", "the plist version attribute")?;
        self.expect(">", "the end of the <plist> open tag")?;
        self.skip_whitespace();
        self.expect("<dict>", "the top-level <dict>")?;
        let mut entries = BTreeMap::new();
        loop {
            self.skip_whitespace();
            if self.text[self.pos..].starts_with("</dict>") {
                self.pos += "</dict>".len();
                break;
            }
            let key = self.element_body("key")?;
            self.skip_whitespace();
            let value = self.value()?;
            entries.insert(xml_unescape(&key), value);
        }
        self.skip_whitespace();
        self.expect("</plist>", "the closing </plist>")?;
        self.skip_whitespace();
        if self.pos != self.text.len() {
            return Err(Self::invalid(format!(
                "trailing bytes after the closing </plist> at byte {}",
                self.pos
            )));
        }
        Ok(entries)
    }

    /// Parses one value element (the phase-1 subset).
    fn value(&mut self) -> BundleResult<PlistEntry> {
        if self.text[self.pos..].starts_with("<true/>") {
            self.pos += "<true/>".len();
            return Ok(PlistEntry::Boolean(true));
        }
        if self.text[self.pos..].starts_with("<false/>") {
            self.pos += "<false/>".len();
            return Ok(PlistEntry::Boolean(false));
        }
        if self.text[self.pos..].starts_with("<array") {
            return self.array();
        }
        let element = self.next_element_name()?;
        match element.as_str() {
            "string" => {
                let body = self.element_body("string")?;
                Ok(PlistEntry::String(xml_unescape(&body)))
            }
            "integer" => {
                let body = self.element_body("integer")?;
                body.trim()
                    .parse::<i64>()
                    .map(PlistEntry::Integer)
                    .map_err(|error| {
                        Self::invalid(format!(
                            "<integer> carries {body:?}, not an i64, at byte {}: {error}",
                            self.pos
                        ))
                    })
            }
            other => Err(Self::invalid(format!(
                "unsupported <{other}> element at byte {} — the phase-1 subset accepts string, \
                 integer, boolean and string-array values",
                self.pos
            ))),
        }
    }

    /// Parses `<array>...</array>` or `<array/>` (string items only).
    fn array(&mut self) -> BundleResult<PlistEntry> {
        self.expect("<array", "<array>")?;
        self.skip_whitespace();
        if self.text[self.pos..].starts_with("/>") {
            self.pos += "/>".len();
            return Ok(PlistEntry::Array(Vec::new()));
        }
        self.expect(">", "the end of the <array> open tag")?;
        let mut items = Vec::new();
        loop {
            self.skip_whitespace();
            if self.text[self.pos..].starts_with("</array>") {
                self.pos += "</array>".len();
                break;
            }
            let body = self.element_body("string")?;
            items.push(xml_unescape(&body));
        }
        Ok(PlistEntry::Array(items))
    }

    /// Names the element at the cursor without consuming it.
    fn next_element_name(&mut self) -> BundleResult<String> {
        if !self.text[self.pos..].starts_with('<') {
            return Err(Self::invalid(format!(
                "expected an element at byte {}, found {:?}",
                self.pos,
                self.text[self.pos..].chars().take(16).collect::<String>()
            )));
        }
        let rest = &self.text[self.pos + 1..];
        let name: String = rest
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .collect();
        if name.is_empty() {
            return Err(Self::invalid(format!(
                "an anonymous element at byte {} — comments, CDATA and processing instructions \
                 are outside the phase-1 subset",
                self.pos
            )));
        }
        Ok(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reader_accepts_exactly_what_the_writer_renders() {
        let entries = BTreeMap::from([
            ("Version".to_owned(), PlistEntry::String("1.0".to_owned())),
            ("Count".to_owned(), PlistEntry::Integer(-3)),
            ("Flag".to_owned(), PlistEntry::Boolean(true)),
            (
                "Orientations".to_owned(),
                PlistEntry::Array(vec!["Portrait".to_owned(), "&<quoted>".to_owned()]),
            ),
            ("Empty".to_owned(), PlistEntry::Array(Vec::new())),
        ]);
        let xml = render_canonical(&entries).expect("renders");
        let parsed = parse_info_plist_xml(xml.as_bytes()).expect("parses");
        assert_eq!(parsed, entries, "the reader accepts the writer's output");
    }

    #[test]
    fn the_reader_refuses_shapes_outside_the_subset() {
        let nested = b"<plist version=\"1.0\"><dict><key>K</key><dict><key>B</key>\
<string>x</string></dict></dict></plist>";
        let error = parse_info_plist_xml(nested).expect_err("nested dict refused");
        assert!(error.to_string().contains("unsupported <dict>"), "{error}");

        let real = b"<plist version=\"1.0\"><dict><key>K</key><real>1.5</real>\
</dict></plist>";
        let error = parse_info_plist_xml(real).expect_err("real refused");
        assert!(error.to_string().contains("unsupported <real>"), "{error}");

        let bad_int = b"<plist version=\"1.0\"><dict><key>K</key>\
<integer>nope</integer></dict></plist>";
        let error = parse_info_plist_xml(bad_int).expect_err("bad integer refused");
        assert!(error.to_string().contains("not an i64"), "{error}");

        let trailing = b"<plist version=\"1.0\"><dict></dict></plist> trailing";
        let error = parse_info_plist_xml(trailing).expect_err("trailing bytes refused");
        assert!(error.to_string().contains("trailing bytes"), "{error}");
    }

    #[test]
    fn dict_keys_render_sorted_and_escaped() {
        let entries = BTreeMap::from([
            ("Zebra".to_owned(), PlistEntry::String("late".to_owned())),
            (
                "Alpha & <Beta>".to_owned(),
                PlistEntry::String("a&b<c>".to_owned()),
            ),
            (
                "Orientations".to_owned(),
                PlistEntry::Array(vec!["Portrait".to_owned(), "Landscape".to_owned()]),
            ),
            ("Count".to_owned(), PlistEntry::Integer(3)),
            ("Flag".to_owned(), PlistEntry::Boolean(true)),
        ]);
        let xml = render_canonical(&entries).expect("renders");
        let alpha = xml
            .find("<key>Alpha &amp; &lt;Beta&gt;</key>")
            .expect("escaped");
        let count = xml.find("<key>Count</key>").expect("int");
        let flag = xml.find("<key>Flag</key>").expect("bool");
        let orientations = xml.find("<key>Orientations</key>").expect("array");
        let zebra = xml.find("<key>Zebra</key>").expect("plain");
        assert!(alpha < count && count < flag && flag < orientations && orientations < zebra);
        assert!(xml.contains("<integer>3</integer>"));
        assert!(xml.contains("<true/>"));
        assert!(xml.contains("<string>Landscape</string>"));
    }
}
