//! Import provenance for the canonical IR (HM-18 scope:
//! "`ImportProvenance` for diagnostics with spans"): where a lowered node came from and where
//! in the source document it came from, as plain data. Importer types
//! never leak past the model (HM-18 A1) — the provenance records the
//! importer's identity as an enum of names and byte spans as
//! `(offset, length)` pairs, so `hbr-diag` diagnostics can cite the
//! original document without `hbr-model` knowing anything about parsers.

use std::collections::BTreeMap;
use std::fmt;

/// The importer that lowered a node into the model (HM-18 A1: importer
/// identity as data, not types; the set extends additively — HM-113
/// adds the `XcodeGen` `project.yml` importer).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Importer {
    /// The `hobereau.toml` manifest loader ([`crate::Manifest`]).
    Manifest,
    /// The `pbxproj` importer (HM-35+).
    Pbxproj,
    /// The `SwiftPM` importer (HM-21+).
    SwiftPm,
    /// The `XcodeGen` `project.yml` importer (HM-113).
    Xcodegen,
}

impl Importer {
    /// The stable importer name (`"manifest"`, `"pbxproj"`, `"swiftpm"`) —
    /// the only trace of the importer inside the model.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Importer::Manifest => "manifest",
            Importer::Pbxproj => "pbxproj",
            Importer::SwiftPm => "swiftpm",
            Importer::Xcodegen => "xcodegen",
        }
    }
}

impl fmt::Display for Importer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One source-document span: a byte offset and length inside the
/// importer's document. Offsets are byte-based and document-relative;
/// they never contain paths (the source path rides
/// [`ImportProvenance::source`], which must stay repo-relative).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Span {
    /// Byte offset in the source document.
    pub offset: u64,
    /// Byte length of the span.
    pub length: u64,
}

impl Span {
    /// A span over `length` bytes starting at `offset`.
    #[must_use]
    pub const fn new(offset: u64, length: u64) -> Self {
        Span { offset, length }
    }
}

/// Where a lowered node came from: the importer, an optional
/// repo-relative source path and the spans of the node's fields (keyed by
/// field name, sorted — a `BTreeMap` keeps dumps and diagnostics
/// deterministic).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportProvenance {
    /// The importer identity.
    pub importer: Importer,
    /// The repo-relative source document, when the importer knows it
    /// (`hobereau.toml`, `Hello.xcodeproj/project.pbxproj`, …).
    pub source: Option<String>,
    /// Field spans keyed by field name (`sources`, `deps`, …).
    pub spans: BTreeMap<String, Span>,
}

impl ImportProvenance {
    /// Provenance for one importer with no source or spans yet.
    #[must_use]
    pub fn new(importer: Importer) -> Self {
        ImportProvenance {
            importer,
            source: None,
            spans: BTreeMap::new(),
        }
    }

    /// Sets the repo-relative source document.
    #[must_use]
    pub fn with_source(mut self, source: impl Into<String>) -> Self {
        self.source = Some(source.into());
        self
    }

    /// Records one field span.
    #[must_use]
    pub fn with_span(mut self, field: impl Into<String>, span: Span) -> Self {
        self.spans.insert(field.into(), span);
        self
    }

    /// The importer name (see [`Importer::as_str`]).
    #[must_use]
    pub fn importer_name(&self) -> &'static str {
        self.importer.as_str()
    }
}
