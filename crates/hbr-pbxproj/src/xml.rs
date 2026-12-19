//! The minimal pull-style XML parser for the HM-38 document formats
//! (`.xcworkspace/contents.xcworkspacedata` and `.xcscheme`): elements
//! with attributes, nested children, text content, XML declarations,
//! comments and the five named entities plus numeric character
//! references.
//!
//! It exists because the workspace and scheme formats are small, stable
//! XML dialects and the milestone names no XML dependency (C.3: only the
//! approved list plus what a milestone names) — the parser is in-house,
//! depth-limited and never panics on adversarial input: nesting is
//! checked before recursion against [`ParseLimits::max_depth`] (the
//! `HBR-3001` contract) and the input size against [`ParseLimits::max_size`]
//! (`HBR-3002`), both before any scan. Every other malformation is a
//! typed diagnostic naming the offending offset, routed by
//! [`XmlDocumentKind`] to the caller's document code (`HBR-0431` for a
//! workspace document, `HBR-0433` for a scheme document).
//!
//! Unknown attributes on known elements are tolerated (Xcode writes UI
//! metadata that grows with every release); unknown elements surface to
//! the caller, which decides fail-closed vs record (the scheme lowering
//! records unconsumed action elements, ADR-0017 decision 3 precedent).

use std::collections::BTreeMap;
use std::fmt;

use crate::error::{ParseLimits, PbxprojError, PbxprojResult};

/// Which document the XML is parsed as — decides the diagnostic code for
/// malformations that are not the crate-neutral limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum XmlDocumentKind {
    /// `contents.xcworkspacedata` (`HBR-0431`).
    Workspace,
    /// `.xcscheme` (`HBR-0433`).
    Scheme,
}

impl XmlDocumentKind {
    /// The document's expected root element name.
    fn root(self) -> &'static str {
        match self {
            XmlDocumentKind::Workspace => "Workspace",
            XmlDocumentKind::Scheme => "Scheme",
        }
    }

    /// The document-kind diagnostic for a malformation.
    fn invalid(self, detail: impl fmt::Display) -> PbxprojError {
        match self {
            XmlDocumentKind::Workspace => PbxprojError::WorkspaceDocumentInvalid {
                detail: detail.to_string(),
            },
            XmlDocumentKind::Scheme => PbxprojError::SchemeDocumentInvalid {
                detail: detail.to_string(),
            },
        }
    }
}

/// One parsed XML element: its name, its attributes (sorted — the dump
/// and diagnostic contracts are deterministic), its element children in
/// document order and its non-whitespace text content.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct XmlNode {
    /// The element name (`Workspace`, `BuildActionEntry`, …).
    pub name: String,
    /// The attributes, sorted by name.
    pub attributes: BTreeMap<String, String>,
    /// The element children, document order.
    pub children: Vec<XmlNode>,
    /// The concatenated non-whitespace text content (scheme documents
    /// carry none; kept for honest parsing).
    pub text: String,
}

impl XmlNode {
    /// The first child element named `name`, if any.
    pub(crate) fn child(&self, name: &str) -> Option<&XmlNode> {
        self.children.iter().find(|child| child.name == name)
    }

    /// The value of the attribute `name`, if present.
    pub(crate) fn attr(&self, name: &str) -> Option<&str> {
        self.attributes.get(name).map(String::as_str)
    }
}

/// Parses `text` as one XML document of `kind`.
///
/// # Errors
///
/// [`PbxprojError::SizeLimitExceeded`] (`HBR-3002`) before any scan,
/// [`PbxprojError::DepthLimitExceeded`] (`HBR-3001`) when nesting crosses
/// the limit, and the kind's document diagnostic (`HBR-0431`/`HBR-0433`)
/// for every other malformation, naming the byte offset.
pub(crate) fn parse_xml(
    text: &str,
    file: &str,
    kind: XmlDocumentKind,
    limits: &ParseLimits,
) -> PbxprojResult<XmlNode> {
    if text.len() > limits.max_size {
        return Err(PbxprojError::SizeLimitExceeded {
            limit: limits.max_size,
            actual: text.len(),
            span: hbr_diag::Span::new(file, 1, 1, 1, 2),
        });
    }
    let mut parser = XmlParser {
        text,
        file,
        kind,
        limits,
        bytes: text.as_bytes(),
        pos: 0,
        lines: LineIndex::new(text),
    };
    parser.skip_prologue();
    let root = parser.parse_element(0)?;
    if root.name != kind.root() {
        return Err(kind.invalid(format!(
            "the root element is {:?}, expected {:?}",
            root.name,
            kind.root()
        )));
    }
    parser.skip_trivia();
    if parser.pos != parser.bytes.len() {
        return Err(kind.invalid(format!(
            "trailing content after the root element at byte {}",
            parser.pos
        )));
    }
    Ok(root)
}

/// The byte offset → (line, column) mapper for spans (1-based, the
/// `hbr-diag` convention).
struct LineIndex {
    line_starts: Vec<usize>,
}

impl LineIndex {
    fn new(text: &str) -> Self {
        let mut line_starts = vec![0];
        for (offset, byte) in text.bytes().enumerate() {
            if byte == b'\n' {
                line_starts.push(offset + 1);
            }
        }
        LineIndex { line_starts }
    }

    /// The 1-based (line, column) of a byte offset.
    fn position(&self, offset: usize) -> (usize, usize) {
        let line = match self.line_starts.binary_search(&offset) {
            Ok(index) => index,
            Err(index) => index - 1,
        };
        let start = self.line_starts[line];
        (line + 1, offset - start + 1)
    }
}

/// The recursive-descent XML scanner over `text` (the document lifetime).
struct XmlParser<'a> {
    text: &'a str,
    file: &'a str,
    kind: XmlDocumentKind,
    limits: &'a ParseLimits,
    bytes: &'a [u8],
    pos: usize,
    lines: LineIndex,
}

impl XmlParser<'_> {
    /// The span covering one byte offset (1-based half-open, the parser's
    /// diagnostic shape).
    fn span_at(&self, offset: usize) -> hbr_diag::Span {
        let (line, column) = self.lines.position(offset.min(self.text.len()));
        let (line, column) = (
            u32::try_from(line).unwrap_or(u32::MAX),
            u32::try_from(column).unwrap_or(u32::MAX),
        );
        hbr_diag::Span::new(self.file, line, column, line, column.saturating_add(1))
    }

    /// Skips the `<?xml …?>` declaration and any comments before the root.
    fn skip_prologue(&mut self) {
        loop {
            self.skip_trivia();
            if self.starts_with(b"<?") {
                let _ = self.scan_until(b"?>");
            } else {
                return;
            }
        }
    }

    /// Skips whitespace and comments.
    fn skip_trivia(&mut self) {
        loop {
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
                self.pos += 1;
            }
            if self.starts_with(b"<!--") {
                let _ = self.scan_until(b"-->");
            } else {
                return;
            }
        }
    }

    /// Skips ASCII whitespace inside a tag.
    fn skip_ascii_space(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    /// Advances past `needle`, or to the end (the caller checks what it
    /// found — a missing terminator surfaces as a parse error at the
    /// construct's opening offset).
    fn scan_until(&mut self, needle: &[u8]) -> bool {
        if let Some(found) = find(self.bytes, needle, self.pos) {
            self.pos = found + needle.len();
            true
        } else {
            self.pos = self.bytes.len();
            false
        }
    }

    fn starts_with(&self, needle: &[u8]) -> bool {
        find(self.bytes, needle, self.pos) == Some(self.pos)
    }

    /// Parses one element (recursively for its children).
    fn parse_element(&mut self, depth: u32) -> PbxprojResult<XmlNode> {
        if depth >= self.limits.max_depth {
            return Err(PbxprojError::DepthLimitExceeded {
                limit: self.limits.max_depth,
                span: self.span_at(self.pos),
            });
        }
        let open_offset = self.pos;
        if !self.starts_with(b"<") || self.starts_with(b"</") || self.starts_with(b"<!--") {
            return Err(self
                .kind
                .invalid(format!("expected an element at byte {open_offset}")));
        }
        self.pos += 1; // the `<`
        let name = self.scan_name()?;
        let mut element = XmlNode {
            name,
            ..XmlNode::default()
        };
        // Attributes and the tag terminator.
        loop {
            self.skip_ascii_space();
            if self.starts_with(b"/>") {
                self.pos += 2;
                return Ok(element);
            }
            if self.starts_with(b">") {
                self.pos += 1;
                break;
            }
            let attr_offset = self.pos;
            let attribute = self.scan_name()?;
            self.skip_ascii_space();
            if !self.starts_with(b"=") {
                return Err(self.kind.invalid(format!(
                    "attribute {attribute:?} at byte {attr_offset} has no `=`"
                )));
            }
            self.pos += 1;
            self.skip_ascii_space();
            let value = self.scan_attribute_value(attr_offset)?;
            if element
                .attributes
                .insert(attribute.clone(), value)
                .is_some()
            {
                return Err(self.kind.invalid(format!(
                    "element {:?} carries duplicate attribute {:?}",
                    element.name, attribute
                )));
            }
        }
        // Children until the matching close tag.
        let mut text = String::new();
        loop {
            self.skip_trivia();
            if self.pos >= self.bytes.len() {
                return Err(self.kind.invalid(format!(
                    "element {:?} opened at byte {open_offset} is never closed",
                    element.name
                )));
            }
            if self.starts_with(b"</") {
                self.scan_close_tag(&element.name)?;
                element.text = text;
                return Ok(element);
            }
            if self.starts_with(b"<!--") {
                let _ = self.scan_until(b"-->");
                continue;
            }
            if self.starts_with(b"<![CDATA[") {
                self.scan_cdata(&mut text)?;
                continue;
            }
            if self.starts_with(b"<") {
                let child = self.parse_element(depth + 1)?;
                element.children.push(child);
                continue;
            }
            self.scan_text(&mut text)?;
        }
    }

    /// Scans the matching close tag of `element` (the name must match and
    /// the tag must terminate with `>`).
    fn scan_close_tag(&mut self, element: &str) -> PbxprojResult<()> {
        let close_offset = self.pos;
        self.pos += 2;
        let close_name = self.scan_name()?;
        if close_name != element {
            return Err(self.kind.invalid(format!(
                "close tag {close_name:?} at byte {close_offset} does not match the open \
                 element {element:?}"
            )));
        }
        self.skip_ascii_space();
        if self.starts_with(b">") {
            self.pos += 1;
            Ok(())
        } else {
            Err(self.kind.invalid(format!(
                "close tag for {element:?} at byte {close_offset} has no `>`"
            )))
        }
    }

    /// Scans one verbatim CDATA section into `text`.
    fn scan_cdata(&mut self, text: &mut String) -> PbxprojResult<()> {
        self.pos += 9;
        let start = self.pos;
        match find(self.bytes, b"]]>", self.pos) {
            Some(end) => {
                text.push_str(&self.text[start..end]);
                self.pos = end + 3;
                Ok(())
            }
            None => Err(self
                .kind
                .invalid(format!("CDATA section at byte {start} is never closed"))),
        }
    }

    /// Scans one run of text content until the next `<` (entities
    /// decoded).
    fn scan_text(&mut self, text: &mut String) -> PbxprojResult<()> {
        let start = self.pos;
        while self.pos < self.bytes.len() && self.bytes[self.pos] != b'<' {
            self.pos += 1;
        }
        let raw = &self.text[start..self.pos];
        let decoded = self.decode_entities(raw, start)?;
        text.push_str(&decoded);
        Ok(())
    }

    /// Scans an element or attribute name (`[A-Za-z_:][A-Za-z0-9._:-]*`).
    fn scan_name(&mut self) -> PbxprojResult<String> {
        let start = self.pos;
        while self.pos < self.bytes.len() {
            let byte = self.bytes[self.pos];
            if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b':' | b'.' | b'-') {
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == start {
            return Err(self.kind.invalid(format!(
                "expected a name at byte {start} (found {:?})",
                self.text[start..].chars().next().unwrap_or('\u{0}')
            )));
        }
        Ok(self.text[start..self.pos].to_owned())
    }

    /// Scans a quoted attribute value with entity decoding.
    fn scan_attribute_value(&mut self, attr_offset: usize) -> PbxprojResult<String> {
        let Some(&quote) = self.bytes.get(self.pos) else {
            return Err(self
                .kind
                .invalid(format!("attribute at byte {attr_offset} has no value")));
        };
        if quote != b'"' && quote != b'\'' {
            return Err(self.kind.invalid(format!(
                "attribute value at byte {} is not quoted",
                self.pos
            )));
        }
        self.pos += 1;
        let start = self.pos;
        while self.pos < self.bytes.len() && self.bytes[self.pos] != quote {
            self.pos += 1;
        }
        if self.pos >= self.bytes.len() {
            return Err(self.kind.invalid(format!(
                "attribute value at byte {attr_offset} is never terminated"
            )));
        }
        let raw = &self.text[start..self.pos];
        let decoded = self.decode_entities(raw, start)?;
        self.pos += 1; // the closing quote
        Ok(decoded)
    }

    /// Decodes the five named entities and numeric character references;
    /// an unknown named entity fails closed (it is invalid XML).
    fn decode_entities(&self, raw: &str, offset: usize) -> PbxprojResult<String> {
        if !raw.contains('&') {
            return Ok(raw.to_owned());
        }
        let mut decoded = String::with_capacity(raw.len());
        let mut chars = raw.char_indices().peekable();
        while let Some((index, ch)) = chars.next() {
            if ch != '&' {
                decoded.push(ch);
                continue;
            }
            let entity_offset = offset + index;
            let mut entity = String::new();
            let mut terminated = false;
            for (_, inner) in chars.by_ref() {
                if inner == ';' {
                    terminated = true;
                    break;
                }
                entity.push(inner);
                if entity.len() > 32 {
                    break;
                }
            }
            if !terminated {
                return Err(self
                    .kind
                    .invalid(format!("unterminated entity at byte {entity_offset}")));
            }
            match entity.as_str() {
                "amp" => decoded.push('&'),
                "lt" => decoded.push('<'),
                "gt" => decoded.push('>'),
                "quot" => decoded.push('"'),
                "apos" => decoded.push('\''),
                other => {
                    if let Some(hex) = other
                        .strip_prefix("#x")
                        .or_else(|| other.strip_prefix("#X"))
                    {
                        decoded.push(self.code_point(hex, 16, entity_offset)?);
                    } else if let Some(dec) = other.strip_prefix('#') {
                        decoded.push(self.code_point(dec, 10, entity_offset)?);
                    } else {
                        return Err(self
                            .kind
                            .invalid(format!("unknown entity &{other}; at byte {entity_offset}")));
                    }
                }
            }
        }
        Ok(decoded)
    }

    /// One numeric character reference, refusing out-of-range values.
    fn code_point(&self, digits: &str, radix: u32, offset: usize) -> PbxprojResult<char> {
        let value = u32::from_str_radix(digits, radix).map_err(|_| {
            self.kind.invalid(format!(
                "character reference &#{digits}; at byte {offset} is not a number"
            ))
        })?;
        char::from_u32(value).ok_or_else(|| {
            self.kind.invalid(format!(
                "character reference &#{digits}; at byte {offset} is not a Unicode scalar"
            ))
        })
    }
}

/// The raw byte search the scanner uses (the `memchr`-free, dependency-
/// free shape; documents are megabytes at worst and the pbxproj parser's
/// budget covers them).
fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || from >= haystack.len() {
        return None;
    }
    haystack[from..]
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|index| index + from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    fn limits() -> ParseLimits {
        ParseLimits::default()
    }

    #[test]
    fn parses_attributes_children_and_comments() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<!-- a comment -->
<Workspace version = "1.0">
   <FileRef location = "group:App.xcodeproj"> </FileRef>
</Workspace>
"#;
        let root = parse_xml(
            xml,
            "contents.xcworkspacedata",
            XmlDocumentKind::Workspace,
            &limits(),
        )
        .expect("the workspace parses");
        assert_eq!(root.name, "Workspace");
        assert_eq!(root.attr("version"), Some("1.0"));
        let file_ref = root.child("FileRef").expect("the FileRef lowers");
        assert_eq!(file_ref.attr("location"), Some("group:App.xcodeproj"));
    }

    #[test]
    fn entities_decode_and_unknown_entities_fail_closed() {
        let xml = r#"<Scheme name = "a &amp; b" os = "&#78;">&#x41;&lt;</Scheme>"#;
        let root = parse_xml(xml, "s.xcscheme", XmlDocumentKind::Scheme, &limits())
            .expect("entities decode");
        assert_eq!(root.attr("name"), Some("a & b"));
        assert_eq!(root.attr("os"), Some("N"));
        assert_eq!(root.text, "A<");

        let error = parse_xml(
            "<Scheme name = \"&bogus;\">x</Scheme>",
            "s.xcscheme",
            XmlDocumentKind::Scheme,
            &limits(),
        )
        .expect_err("unknown entity refuses");
        assert_eq!(
            error.diagnostic().code(),
            hbr_diag::Code::from_str("HBR-0433").expect("valid code")
        );
    }

    #[test]
    fn malformed_documents_fail_closed_with_the_kind_code() {
        for (kind, code) in [
            (XmlDocumentKind::Workspace, "HBR-0431"),
            (XmlDocumentKind::Scheme, "HBR-0433"),
        ] {
            let unclosed = parse_xml("<A><B></A>", "doc", kind, &limits())
                .expect_err("an unclosed element refuses");
            assert_eq!(unclosed.diagnostic().code().to_string(), code);
            let wrong_root =
                parse_xml("<Other/>", "doc", kind, &limits()).expect_err("a wrong root refuses");
            assert_eq!(wrong_root.diagnostic().code().to_string(), code);
            let trailing =
                parse_xml("<A/>x", "doc", kind, &limits()).expect_err("trailing content refuses");
            assert_eq!(trailing.diagnostic().code().to_string(), code);
            let no_quote = parse_xml("<A x=1/>", "doc", kind, &limits())
                .expect_err("an unquoted attribute refuses");
            assert_eq!(no_quote.diagnostic().code().to_string(), code);
        }
    }

    #[test]
    fn depth_limit_fires_before_recursion() {
        let mut xml = String::new();
        for _ in 0..200 {
            xml.push_str("<A>");
        }
        xml.push_str("</A>");
        let error = parse_xml(&xml, "doc", XmlDocumentKind::Scheme, &limits())
            .expect_err("excessive nesting refuses");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-3001");
    }

    #[test]
    fn garbage_never_panics() {
        for input in [
            "",
            "<",
            "</",
            "<a",
            "<a attr",
            "<a attr=",
            "<a attr=\"unterminated",
            "<a>&",
            "<a>&#;",
            "<a>&#xZZ;</a>",
            "<a></b>",
            "<!-- unterminated",
            "<a><![CDATA[unterminated",
            "text only",
            "<a b c='1'>",
        ] {
            let _ = parse_xml(input, "doc", XmlDocumentKind::Scheme, &limits());
        }
    }

    #[test]
    fn self_closing_and_duplicate_attributes() {
        let ok = parse_xml(
            "<Scheme><A x=\"1\"/></Scheme>",
            "doc",
            XmlDocumentKind::Scheme,
            &limits(),
        )
        .expect("self-closing parses");
        assert_eq!(ok.child("A").expect("child").attr("x"), Some("1"));
        let error = parse_xml(
            "<Scheme><A x=\"1\" x=\"2\"/></Scheme>",
            "doc",
            XmlDocumentKind::Scheme,
            &limits(),
        )
        .expect_err("duplicate attribute refuses");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0433");
    }
}
