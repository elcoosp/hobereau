//! The lossless concrete syntax tree (HM-35 scope: "lexer, CST preserving
//! comments and order, AST view"). Every byte of the input is covered by
//! exactly one leaf node — whitespace runs and comments are first-class
//! trivia nodes, dict entries keep document order and duplicate keys — so
//! [`Cst::print`] re-renders the input bytes identically (HM-35 A2) and
//! the HM-110 writer can edit nodes without losing comments.
//!
//! The tree is plain data: nodes carry their verbatim byte [`CstNode::range`]
//! into [`Cst::source`] plus their children. The canonical AST view
//! ([`Cst::to_ast`], the sorted-key `PlistValue` the importer consumes) is
//! derived from the CST, so one parser feeds both the lossless layer and
//! the lowering.

use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::plist::PlistValue;

/// The kind of a [`CstNode`]. Leaf kinds carry their text verbatim in the
/// node range; interior kinds are fully tiled by their children.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeKind {
    /// The synthetic document root: leading trivia, the root value, the
    /// trailing trivia. Its children tile the whole input.
    Document,
    /// A run of whitespace (spaces, tabs, newlines, carriage returns).
    Whitespace,
    /// A `// …` line comment, including its terminating newline (or
    /// running to the end of input when the last line has no newline).
    LineComment,
    /// A `/* … */` block comment, delimiters included.
    BlockComment,
    /// A `{ … }` dictionary; children are trivia and [`NodeKind::DictEntry`]
    /// nodes.
    Dict,
    /// One `key = value ;` entry inside a dictionary; children are the key
    /// ([`NodeKind::QuotedString`] or [`NodeKind::Atom`]), trivia, the `=`
    /// punctuation, trivia, the value node, trivia and the `;`
    /// punctuation.
    DictEntry,
    /// A `( … )` array; children are trivia and [`NodeKind::ArrayItem`]
    /// nodes.
    Array,
    /// One item inside an array: the value node, optional trivia and the
    /// optional trailing `,` punctuation.
    ArrayItem,
    /// A `"…"` quoted string, delimiters included, escapes verbatim.
    QuotedString,
    /// An unquoted atom.
    Atom,
    /// A `<hex>` data blob, delimiters and interior whitespace included.
    Data,
    /// One structural punctuation character: `{`, `}`, `(`, `)`, `=`,
    /// `;` or `,`.
    Punct(char),
}

/// One node of the lossless tree: a kind, the verbatim byte range it
/// covers in [`Cst::source`], and its children (interior kinds).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CstNode {
    /// What this node is.
    pub kind: NodeKind,
    /// The verbatim byte range in [`Cst::source`] (half-open).
    pub range: Range<usize>,
    /// The child nodes; for leaf kinds this is empty, for interior kinds
    /// the children tile `range` exactly.
    pub children: Vec<CstNode>,
}

impl CstNode {
    /// The verbatim byte range of this node (half-open).
    #[must_use]
    pub fn range(&self) -> Range<usize> {
        self.range.clone()
    }

    /// Whether this node is a leaf (carries text, no children).
    #[must_use]
    pub const fn is_leaf(&self) -> bool {
        matches!(
            self.kind,
            NodeKind::Whitespace
                | NodeKind::LineComment
                | NodeKind::BlockComment
                | NodeKind::QuotedString
                | NodeKind::Atom
                | NodeKind::Data
                | NodeKind::Punct(_)
        )
    }
}

/// The document header summary (HM-35 scope: "header comment,
/// objectVersion 46-77"): the `archiveVersion` and `objectVersion` values
/// of the root dictionary, quoted or unquoted. Values stay strings — the
/// semantic object-version checks are HM-36's object layer, not the
/// parser's.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Header {
    /// The `archiveVersion` entry value, when present.
    pub archive_version: Option<String>,
    /// The `objectVersion` entry value, when present (real documents span
    /// `46`–`77`).
    pub object_version: Option<String>,
}

/// The lossless concrete syntax tree of one `OpenStep` document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cst {
    /// The display file name the parse was given (echoed in spans).
    file: String,
    /// The verbatim source bytes; every leaf node range indexes this.
    source: Box<str>,
    /// The synthetic [`NodeKind::Document`] root: leading trivia, the root
    /// value, trailing trivia.
    root: CstNode,
}

impl Cst {
    /// Assembles a CST from the parser's pieces. Internal to the crate.
    pub(crate) fn new(file: String, source: &str, root: CstNode) -> Self {
        Cst {
            file,
            source: source.to_owned().into_boxed_str(),
            root,
        }
    }

    /// The display file name the parse was given.
    #[must_use]
    pub fn file(&self) -> &str {
        &self.file
    }

    /// The verbatim source the tree was parsed from.
    #[must_use]
    pub fn source(&self) -> &str {
        &self.source
    }

    /// The synthetic document root node (leading trivia, the root value,
    /// trailing trivia).
    #[must_use]
    pub const fn root(&self) -> &CstNode {
        &self.root
    }

    /// The document root's direct children: the leading trivia nodes, the
    /// root value node, the trailing trivia nodes.
    #[must_use]
    pub fn root_children(&self) -> &[CstNode] {
        &self.root.children
    }

    /// The root value node, when it is a dictionary (the `.pbxproj` shape).
    #[must_use]
    pub fn root_dict(&self) -> Option<&CstNode> {
        let value = self.root.children.iter().find(|node| {
            !matches!(
                node.kind,
                NodeKind::Whitespace | NodeKind::LineComment | NodeKind::BlockComment
            )
        })?;
        (value.kind == NodeKind::Dict).then_some(value)
    }

    /// Re-renders the input bytes from the tree: the concatenation of
    /// every leaf node's verbatim slice. HM-35 A2 pins this to equal the
    /// input bytes for every fixture.
    #[must_use]
    pub fn print(&self) -> String {
        let mut out = String::with_capacity(self.source.len());
        Self::print_node(&self.root, &self.source, &mut out);
        out
    }

    /// Recursively appends a node's leaf slices to `out`.
    fn print_node(node: &CstNode, source: &str, out: &mut String) {
        if node.is_leaf() {
            out.push_str(&source[node.range.clone()]);
            return;
        }
        for child in &node.children {
            Self::print_node(child, source, out);
        }
    }

    /// The canonical AST view (the sorted-key [`PlistValue`] the importer
    /// lowers): dict keys are canonically sorted with the last duplicate
    /// winning, data blobs normalize to uppercase hex without whitespace,
    /// quoted strings decode their escapes. The CST keeps the raw order
    /// and duplicates; this view is what goldens pin and HM-36 lowers.
    #[must_use]
    pub fn to_ast(&self) -> PlistValue {
        self.root
            .children
            .iter()
            .find(|node| {
                matches!(
                    node.kind,
                    NodeKind::Dict
                        | NodeKind::Array
                        | NodeKind::QuotedString
                        | NodeKind::Atom
                        | NodeKind::Data
                )
            })
            .map_or(PlistValue::Str(String::new()), |node| {
                Self::ast_node(node, &self.source)
            })
    }

    /// Derives the AST value of one CST node.
    fn ast_node(node: &CstNode, source: &str) -> PlistValue {
        match node.kind {
            NodeKind::Dict => {
                let mut dict = std::collections::BTreeMap::new();
                for entry in node
                    .children
                    .iter()
                    .filter(|child| child.kind == NodeKind::DictEntry)
                {
                    let Some(key) = entry.children.first() else {
                        continue;
                    };
                    let key = match key.kind {
                        NodeKind::QuotedString => decode_string(&source[key.range.clone()]),
                        NodeKind::Atom => source[key.range.clone()].to_owned(),
                        _ => continue,
                    };
                    // The key is children[0]; the value is the first
                    // value-kind node after it (past the '=' trivia run).
                    let Some(value) = entry.children.iter().skip(1).find(|child| {
                        matches!(
                            child.kind,
                            NodeKind::Dict
                                | NodeKind::Array
                                | NodeKind::QuotedString
                                | NodeKind::Atom
                                | NodeKind::Data
                        )
                    }) else {
                        continue;
                    };
                    dict.insert(key, Self::ast_node(value, source));
                }
                PlistValue::Dict(dict)
            }
            NodeKind::Array => PlistValue::Array(
                node.children
                    .iter()
                    .filter(|child| child.kind == NodeKind::ArrayItem)
                    .filter_map(|item| {
                        item.children.iter().find(|child| {
                            matches!(
                                child.kind,
                                NodeKind::Dict
                                    | NodeKind::Array
                                    | NodeKind::QuotedString
                                    | NodeKind::Atom
                                    | NodeKind::Data
                            )
                        })
                    })
                    .map(|value| Self::ast_node(value, source))
                    .collect(),
            ),
            NodeKind::QuotedString => PlistValue::Str(decode_string(&source[node.range.clone()])),
            NodeKind::Atom => PlistValue::Str(source[node.range.clone()].to_owned()),
            NodeKind::Data => PlistValue::Data(normalize_data(&source[node.range.clone()])),
            // Unreachable on a validated tree; the other kinds are not
            // values.
            _ => PlistValue::Str(String::new()),
        }
    }

    /// The document header: the `archiveVersion` and `objectVersion` entry
    /// values of the root dictionary (HM-35 scope: "header comment,
    /// objectVersion 46-77"). Duplicate entries resolve last-wins, the
    /// same rule the AST view applies.
    #[must_use]
    pub fn header(&self) -> Header {
        let Some(dict) = self.root_dict() else {
            return Header::default();
        };
        let find_value = |key: &str| -> Option<String> {
            let mut found: Option<String> = None;
            for entry in dict
                .children
                .iter()
                .filter(|node| node.kind == NodeKind::DictEntry)
            {
                let Some(key_node) = entry.children.first() else {
                    continue;
                };
                let matches_key = matches!(key_node.kind, NodeKind::QuotedString | NodeKind::Atom)
                    && Self::key_text(key_node, &self.source) == key;
                if !matches_key {
                    continue;
                }
                let Some(value) = entry.children.iter().skip(1).find(|node| {
                    matches!(
                        node.kind,
                        NodeKind::Dict
                            | NodeKind::Array
                            | NodeKind::QuotedString
                            | NodeKind::Atom
                            | NodeKind::Data
                    )
                }) else {
                    continue;
                };
                found = Some(match value.kind {
                    NodeKind::QuotedString => decode_string(&self.source[value.range.clone()]),
                    NodeKind::Atom => self.source[value.range.clone()].to_owned(),
                    _ => String::new(),
                });
            }
            found
        };
        Header {
            archive_version: find_value("archiveVersion"),
            object_version: find_value("objectVersion"),
        }
    }

    /// The decoded text of a key node (quoted keys decode their escapes).
    fn key_text(key_node: &CstNode, source: &str) -> String {
        match key_node.kind {
            NodeKind::QuotedString => decode_string(&source[key_node.range.clone()]),
            NodeKind::Atom => source[key_node.range.clone()].to_owned(),
            _ => String::new(),
        }
    }
}

/// Decodes a verbatim quoted-string slice (delimiters included) into its
/// value: the escape set the parser validated (`\"` `\\` `\n` `\t` `\r`,
/// `\UXXXX`, octal `\ddd`, backslash-newline continuations). Invalid
/// scalars cannot occur — the parser rejected them before building the
/// node — and decode to the replacement character rather than panicking.
#[must_use]
pub fn decode_string(verbatim: &str) -> String {
    let inner = verbatim
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or(verbatim);
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        let Some(escaped) = chars.next() else {
            break;
        };
        match escaped {
            '"' => out.push('"'),
            '\\' => out.push('\\'),
            'n' => out.push('\n'),
            't' => out.push('\t'),
            'r' => out.push('\r'),
            '\n' => {}
            'U' | 'u' => {
                let mut value: u32 = 0;
                for _ in 0..4 {
                    let Some(digit) = chars.peek().and_then(|ch| ch.to_digit(16)) else {
                        break;
                    };
                    chars.next();
                    value = value * 16 + digit;
                }
                out.push(char::from_u32(value).unwrap_or('\u{FFFD}'));
            }
            '0'..='7' => {
                let mut value: u32 = escaped.to_digit(8).unwrap_or_default();
                for _ in 0..2 {
                    let Some(digit) = chars.peek().and_then(|ch| ch.to_digit(8)) else {
                        break;
                    };
                    chars.next();
                    value = value * 8 + digit;
                }
                out.push(char::from_u32(value).unwrap_or('\u{FFFD}'));
            }
            other => out.push(other),
        }
    }
    out
}

/// Normalizes a verbatim data-blob slice (`<…>` included) to uppercase hex
/// without interior whitespace, the canonical AST form.
#[must_use]
fn normalize_data(verbatim: &str) -> String {
    let inner = verbatim
        .strip_prefix('<')
        .and_then(|rest| rest.strip_suffix('>'))
        .unwrap_or(verbatim);
    inner
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .map(|ch| ch.to_ascii_uppercase())
        .collect()
}
