//! The minimal Info.plist value subset and its canonical serialization
//! (HM-11 A1: "canonical plist serialization"). Dict keys render in sorted
//! order with fixed two-space indentation — the same canonical style as
//! the `hbr-fixtures` plist builder, so synthesized plists are byte-stable
//! across roots and golden-comparable.
//!
//! `hbr-bundle` cannot depend on `hbr-fixtures` at runtime (§3 DAG:
//! `hbr-bundle ← diag, fs, cas, model`), so the small writer lives here;
//! the format matches the fixture builder's `PlistValue::to_xml` subset.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::error::BundleResult;

/// The plist value subset an Info.plist needs (HM-11): strings, integers,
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

#[cfg(test)]
mod tests {
    use super::*;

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
