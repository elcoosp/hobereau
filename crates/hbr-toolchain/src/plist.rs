//! The minimal XML plist reader for `SDKSettings.plist` (HM-17 scope:
//! "SDKSettings.plist/json parse"). Apple SDK settings ship as XML plists
//! (or, in newer Xcodes, plain JSON); this reader covers the plist subset
//! `SDKSettings` actually uses — `<dict>`, `<array>`, `<string>`,
//! `<integer>`, `<real>`, `<true/>`, `<false/>` — and fails closed with
//! [`ToolchainError::SdkSettings`] for anything else (binary plists,
//! `<data>`, `<date>`), never a silent guess. Binary plists are rare for
//! `SDKSettings` and the JSON sibling file is preferred by discovery; the
//! limitation is documented in the doctor's sdk check docs.

use std::collections::BTreeMap;

use crate::error::{ToolchainError, ToolchainResult};
use crate::sdk::SdkValue;

/// The input size ceiling for `SDKSettings.plist`: an input past it
/// refuses typed before the scanner reads it (HM-118 A2).
const MAX_PLIST_BYTES: usize = 16 * 1024 * 1024;

/// The nesting ceiling for the XML plist scanner: a deeper document
/// refuses typed instead of risking the stack (HM-118 A2).
const MAX_PLIST_DEPTH: u32 = 128;

/// One scalar or collection node of the parsed plist tree.
enum PlistNode {
    String(String),
    Integer(i64),
    Real(String),
    Boolean(bool),
    Array(Vec<PlistNode>),
    Dict(BTreeMap<String, PlistNode>),
}

/// Parses an XML plist document into the [`SdkValue`] tree (dicts sorted
/// by their `BTreeMap` keys, arrays in document order).
///
/// # Errors
///
/// [`ToolchainError::SdkSettings`] when the document is not an XML plist
/// in the supported subset (bad XML, unsupported node kinds, binary
/// plists).
pub fn parse_xml_plist(bytes: &[u8]) -> ToolchainResult<BTreeMap<String, SdkValue>> {
    if bytes.len() > MAX_PLIST_BYTES {
        return Err(invalid(
            "<root>",
            &format!(
                "the plist is {} bytes over the {MAX_PLIST_BYTES}-byte parse limit",
                bytes.len() - MAX_PLIST_BYTES
            ),
        ));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| invalid("<root>", "not UTF-8"))?;
    let mut parser = Parser::new(text);
    parser.skip_prologue()?;
    let root = parser.parse_value(0)?;
    match root {
        PlistNode::Dict(dict) => {
            let mut out = BTreeMap::new();
            for (key, node) in dict {
                out.insert(key, node.into_value("<root>")?);
            }
            Ok(out)
        }
        _ => Err(invalid("<root>", "the plist root must be a dict")),
    }
}

fn invalid(context: &str, detail: &str) -> ToolchainError {
    ToolchainError::SdkSettings {
        root: std::path::PathBuf::from(context),
        detail: format!("plist parse failed: {detail}"),
    }
}

/// The recursive-descent scanner over the XML plist subset. The scanner is
/// deliberately tiny: it knows whitespace, elements, the six value kinds
/// and nothing else — unknown tags fail closed.
struct Parser<'a> {
    text: &'a str,
    bytes: &'a [u8],
    cursor: usize,
}

impl<'a> Parser<'a> {
    fn new(text: &'a str) -> Self {
        Parser {
            text,
            bytes: text.as_bytes(),
            cursor: 0,
        }
    }

    fn invalid(&self, detail: &str) -> ToolchainError {
        ToolchainError::SdkSettings {
            root: std::path::PathBuf::from(format!("<offset {}>", self.cursor)),
            detail: format!("plist parse failed: {detail}"),
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.cursor).copied()
    }

    fn starts_with(&self, needle: &str) -> bool {
        self.text[self.cursor.min(self.text.len())..].starts_with(needle)
    }

    fn eat(&mut self, needle: &str) -> ToolchainResult<()> {
        if self.starts_with(needle) {
            self.cursor += needle.len();
            Ok(())
        } else {
            Err(self.invalid(&format!("expected {needle:?}")))
        }
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.cursor += 1;
        }
    }

    /// Skips the `<?xml …?>` prologue, comments and the `<plist …>` wrapper.
    fn skip_prologue(&mut self) -> ToolchainResult<()> {
        loop {
            self.skip_ws();
            if self.starts_with("<?") {
                let end = self.text[self.cursor..]
                    .find("?>")
                    .ok_or_else(|| self.invalid("unterminated <?xml?> prologue"))?;
                self.cursor += end + 2;
            } else if self.starts_with("<!--") {
                let end = self.text[self.cursor..]
                    .find("-->")
                    .ok_or_else(|| self.invalid("unterminated comment"))?;
                self.cursor += end + 3;
            } else if self.starts_with("<!DOCTYPE") {
                let end = self.text[self.cursor..]
                    .find('>')
                    .ok_or_else(|| self.invalid("unterminated DOCTYPE"))?;
                self.cursor += end + 1;
            } else if self.starts_with("<plist") {
                let end = self.text[self.cursor..]
                    .find('>')
                    .ok_or_else(|| self.invalid("unterminated <plist> tag"))?;
                self.cursor += end + 1;
                break;
            } else if self.starts_with("<dict") || self.starts_with("<array") {
                // A root without the <plist> wrapper is still accepted.
                break;
            } else {
                return Err(self.invalid("expected <?xml?>, <plist> or a value element"));
            }
        }
        Ok(())
    }

    /// Parses one value node at the cursor.
    fn parse_value(&mut self, depth: u32) -> ToolchainResult<PlistNode> {
        if depth > MAX_PLIST_DEPTH {
            return Err(self.invalid(&format!(
                "the plist nests deeper than the {MAX_PLIST_DEPTH}-level depth limit"
            )));
        }
        self.skip_ws();
        if self.starts_with("<dict>") || self.starts_with("<dict ") {
            self.parse_dict(depth)
        } else if self.starts_with("<array>") || self.starts_with("<array ") {
            self.parse_array(depth)
        } else if self.starts_with("<string>") || self.starts_with("<string ") {
            self.parse_text("string").map(PlistNode::String)
        } else if self.starts_with("<integer>") {
            let raw = self.parse_text("integer")?;
            raw.trim()
                .parse::<i64>()
                .map(PlistNode::Integer)
                .map_err(|_| self.invalid(&format!("not an integer: {raw:?}")))
        } else if self.starts_with("<real>") {
            self.parse_text("real").map(PlistNode::Real)
        } else if self.starts_with("<true/>") {
            self.cursor += "<true/>".len();
            Ok(PlistNode::Boolean(true))
        } else if self.starts_with("<false/>") {
            self.cursor += "<false/>".len();
            Ok(PlistNode::Boolean(false))
        } else {
            Err(self.invalid("unsupported or unknown plist element"))
        }
    }

    /// Parses `<tag>text</tag>` with entity unescaping.
    fn parse_text(&mut self, tag: &str) -> ToolchainResult<String> {
        let open = format!("<{tag}>");
        let close = format!("</{tag}>");
        self.eat(&open)?;
        let end_rel = self.text[self.cursor..]
            .find(&close)
            .ok_or_else(|| self.invalid(&format!("unterminated <{tag}>")))?;
        let raw = &self.text[self.cursor..self.cursor + end_rel];
        self.cursor += end_rel + close.len();
        unescape(raw).map_err(|detail| self.invalid(&detail))
    }

    fn parse_dict(&mut self, depth: u32) -> ToolchainResult<PlistNode> {
        let open_end = self.text[self.cursor..]
            .find('>')
            .ok_or_else(|| self.invalid("unterminated <dict>"))?;
        self.cursor += open_end + 1;
        let mut dict = BTreeMap::new();
        loop {
            self.skip_ws();
            if self.starts_with("</dict>") {
                self.cursor += "</dict>".len();
                return Ok(PlistNode::Dict(dict));
            }
            let key = self.parse_text("key")?;
            let value = self.parse_value(depth + 1)?;
            if dict.insert(key.clone(), value).is_some() {
                return Err(self.invalid(&format!("duplicate plist key: {key:?}")));
            }
        }
    }

    fn parse_array(&mut self, depth: u32) -> ToolchainResult<PlistNode> {
        let open_end = self.text[self.cursor..]
            .find('>')
            .ok_or_else(|| self.invalid("unterminated <array>"))?;
        self.cursor += open_end + 1;
        let mut items = Vec::new();
        loop {
            self.skip_ws();
            if self.starts_with("</array>") {
                self.cursor += "</array>".len();
                return Ok(PlistNode::Array(items));
            }
            items.push(self.parse_value(depth + 1)?);
        }
    }
}

/// Unescapes the five XML predefined entities (the subset plist text uses).
fn unescape(raw: &str) -> Result<String, String> {
    if !raw.contains('&') {
        return Ok(raw.to_owned());
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let tail = &rest[pos..];
        if let Some(body) = tail.strip_prefix("&amp;") {
            out.push('&');
            rest = body;
        } else if let Some(body) = tail.strip_prefix("&lt;") {
            out.push('<');
            rest = body;
        } else if let Some(body) = tail.strip_prefix("&gt;") {
            out.push('>');
            rest = body;
        } else if let Some(body) = tail.strip_prefix("&quot;") {
            out.push('"');
            rest = body;
        } else if let Some(body) = tail.strip_prefix("&apos;") {
            out.push('\'');
            rest = body;
        } else {
            return Err(format!("unsupported XML entity near {tail:?}"));
        }
    }
    out.push_str(rest);
    Ok(out)
}

impl PlistNode {
    /// Converts a parsed node into the public [`SdkValue`] tree; dicts keep
    /// their sorted key order.
    fn into_value(self, context: &str) -> ToolchainResult<SdkValue> {
        let _ = context;
        match self {
            PlistNode::String(value) => Ok(SdkValue::String(value)),
            PlistNode::Integer(value) => Ok(SdkValue::Integer(value)),
            PlistNode::Real(value) => Ok(SdkValue::Real(value)),
            PlistNode::Boolean(value) => Ok(SdkValue::Boolean(value)),
            PlistNode::Array(items) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    out.push(item.into_value(context)?);
                }
                Ok(SdkValue::Array(out))
            }
            PlistNode::Dict(dict) => {
                let mut out = BTreeMap::new();
                for (key, node) in dict {
                    out.insert(key, node.into_value(context)?);
                }
                Ok(SdkValue::Dict(out))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deep_nesting_refuses_past_the_depth_limit() {
        let mut text = String::from("<plist><dict><key>deep</key>");
        for _ in 0..256 {
            text.push_str("<array>");
        }
        text.push_str("<string>leaf</string>");
        for _ in 0..256 {
            text.push_str("</array>");
        }
        text.push_str("</dict></plist>");
        let error =
            parse_xml_plist(text.as_bytes()).expect_err("the nesting crosses the depth limit");
        let ToolchainError::SdkSettings { detail, .. } = error else {
            panic!("expected the typed SDK settings refusal, found {error:?}");
        };
        assert!(
            detail.contains("depth"),
            "the refusal names the depth limit: {detail}"
        );
    }

    #[test]
    fn an_oversized_plist_refuses_before_scanning() {
        let huge = vec![b' '; 16 * 1024 * 1024 + 1];
        let error = parse_xml_plist(&huge).expect_err("the plist crosses the size limit");
        let ToolchainError::SdkSettings { detail, .. } = error else {
            panic!("expected the typed SDK settings refusal, found {error:?}");
        };
        assert!(
            detail.contains("parse limit"),
            "the refusal names the parse limit: {detail}"
        );
    }

    #[test]
    fn parses_the_sdk_settings_shape() {
        let doc = br#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CanonicalName</key><string>macosx15.0</string>
  <key>Version</key><string>15.0</string>
  <key>IsBaseSdk</key><true/>
  <key>MaxDeploymentTarget</key><real>15.0</real>
  <key>SupportedTargets</key>
  <dict>
    <key>macosx</key>
    <dict>
      <key>TargetArchitecture</key><string>arm64</string>
      <key>TargetPlatform</key><string>macosx</string>
    </dict>
  </dict>
  <key>DefaultProperties</key>
  <dict>
    <key>PLATFORM_NAME</key><string>macosx</string>
  </dict>
</dict>
</plist>"#;
        let parsed = parse_xml_plist(doc).expect("the SDK settings shape parses");
        assert_eq!(
            parsed.get("CanonicalName").and_then(SdkValue::as_string),
            Some("macosx15.0")
        );
        assert_eq!(
            parsed.get("IsBaseSdk").and_then(SdkValue::as_boolean),
            Some(true)
        );
        let targets = parsed.get("SupportedTargets").expect("targets present");
        let macosx = targets
            .as_dict()
            .expect("targets are a dict")
            .get("macosx")
            .and_then(SdkValue::as_dict)
            .expect("macosx target is a dict");
        assert_eq!(
            macosx
                .get("TargetArchitecture")
                .and_then(SdkValue::as_string),
            Some("arm64")
        );
    }

    #[test]
    fn unsupported_shapes_fail_closed() {
        assert!(parse_xml_plist(b"bplist00binary").is_err(), "binary plist");
        assert!(parse_xml_plist(b"<plist><data>AAA=</data></plist>").is_err());
        assert!(parse_xml_plist(b"<plist><dict><key>k</key></dict></plist>").is_err());
    }

    #[test]
    fn entities_unescape_in_keys_and_strings() {
        let doc = b"<plist><dict><key>a&lt;b</key><string>x &amp; y</string></dict></plist>";
        let parsed = parse_xml_plist(doc).expect("parses");
        assert_eq!(
            parsed.get("a<b").and_then(SdkValue::as_string),
            Some("x & y")
        );
    }
}
