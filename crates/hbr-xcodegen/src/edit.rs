//! The lossless pbxproj editor (HM-110 A3): one build setting changes,
//! every other byte of the document survives.
//!
//! The editor navigates the REAL `hbr_pbxproj` CST — the lossless tree
//! whose nodes carry verbatim byte ranges into [`Cst::source`] —
//! locates the anchor (a target's or the project's
//! `buildConfigurationList` → each `XCBuildConfiguration` → its
//! `buildSettings` dict), and splices exactly the value node's byte
//! range (or one inserted entry line). The spliced text re-parses into
//! a fresh lossless CST, so the result is again a real tree, and
//! `parse ∘ print` equals the spliced bytes (the HM-35 A2 guarantee,
//! unchanged). An anchor the tree does not locate refuses typed
//! (`HBR-2503`) — never a silent no-op.

use std::ops::Range;

use hbr_pbxproj::{Cst, CstNode, NodeKind};

use crate::error::{XcodegenError, XcodegenResult};
use crate::generate::escape_string;

/// One byte splice: the replaced (or zero-width inserted) range in the
/// ORIGINAL source, the old verbatim text (`None` for an insert) and
/// the new verbatim text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Splice {
    /// The half-open byte range in the original source (start == end for
    /// an insertion).
    pub range: Range<usize>,
    /// The replaced verbatim text, when this splice replaced a value.
    pub old_verbatim: Option<String>,
    /// The new verbatim text (the quoted value, or the inserted entry).
    pub new_verbatim: String,
}

/// What one edit did: the anchor it resolved to and every splice it
/// applied (one per configuration of the anchor's list).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditReport {
    /// The human name of the edited anchor (`target App`,
    /// `project Simple`).
    pub anchor: String,
    /// The edited setting key.
    pub key: String,
    /// The new value (decoded, unquoted).
    pub new_value: String,
    /// The splices, in source order.
    pub splices: Vec<Splice>,
}

/// Sets one build setting on a named target: every configuration of the
/// target's own `buildConfigurationList` carries the key afterwards.
///
/// # Errors
///
/// [`XcodegenError::EditRefused`] (`HBR-2503`) when the target does not
/// exist, carries no configuration list, or a configuration carries no
/// `buildSettings` dictionary.
pub fn set_target_build_setting(
    cst: &Cst,
    target: &str,
    key: &str,
    value: &str,
) -> XcodegenResult<(Cst, EditReport)> {
    let source = cst.source();
    let objects = objects_dict(cst)?;
    let target_dict =
        find_target(objects, source, target).ok_or_else(|| XcodegenError::EditRefused {
            detail: format!(
                "the document carries no target named {target:?}; the editor splices only \
                 through anchors the CST locates"
            ),
        })?;
    let Some(list_id) = id_field(target_dict, source, "buildConfigurationList") else {
        return Err(XcodegenError::EditRefused {
            detail: format!(
                "target {target:?} carries no buildConfigurationList; the editor never \
                 inserts a configuration list that is not there"
            ),
        });
    };
    apply_through_list(
        cst,
        objects,
        source,
        &list_id,
        &format!("target {target}"),
        key,
        value,
    )
}

/// Sets one build setting on the project's own configuration list (the
/// `PBXProject.buildConfigurationList`): every configuration carries
/// the key afterwards.
///
/// # Errors
///
/// [`XcodegenError::EditRefused`] (`HBR-2503`) when the document carries
/// no project object or configuration list.
pub fn set_project_build_setting(
    cst: &Cst,
    key: &str,
    value: &str,
) -> XcodegenResult<(Cst, EditReport)> {
    let source = cst.source();
    let objects = objects_dict(cst)?;
    let project = find_object(objects, source, &|object, source| {
        isa_of(object, source).is_some_and(|isa| isa == "PBXProject")
    })
    .ok_or_else(|| XcodegenError::EditRefused {
        detail: "the document carries no PBXProject object".to_owned(),
    })?;
    let Some(list_id) = id_field(project, source, "buildConfigurationList") else {
        return Err(XcodegenError::EditRefused {
            detail: "the project carries no buildConfigurationList".to_owned(),
        });
    };
    apply_through_list(cst, objects, source, &list_id, "project", key, value)
}

/// Resolves one configuration-list id and applies the setting to every
/// configuration it carries.
fn apply_through_list(
    cst: &Cst,
    objects: &CstNode,
    source: &str,
    list_id: &str,
    anchor: &str,
    key: &str,
    value: &str,
) -> XcodegenResult<(Cst, EditReport)> {
    let list =
        object_by_id(objects, source, list_id).ok_or_else(|| XcodegenError::EditRefused {
            detail: format!("{anchor}: the configuration list {list_id} does not resolve"),
        })?;
    let config_ids =
        id_list(list, source, "buildConfigurations").ok_or_else(|| XcodegenError::EditRefused {
            detail: format!(
                "{anchor}: the configuration list {list_id} carries no buildConfigurations \
                 array"
            ),
        })?;
    if config_ids.is_empty() {
        return Err(XcodegenError::EditRefused {
            detail: format!("{anchor}: the configuration list carries no configurations"),
        });
    }
    let mut splices = Vec::new();
    for config_id in &config_ids {
        let config =
            object_by_id(objects, source, config_id).ok_or_else(|| XcodegenError::EditRefused {
                detail: format!("{anchor}: the configuration {config_id} does not resolve"),
            })?;
        let config_name = string_field(config, source, "name").unwrap_or_else(|| config_id.clone());
        let settings = dict_entries(config)
            .iter()
            .find(|entry| {
                entry_key(entry, source).is_some_and(|carried| carried == "buildSettings")
            })
            .and_then(|entry| entry_value_node(entry))
            .filter(|value| value.kind == NodeKind::Dict)
            .ok_or_else(|| XcodegenError::EditRefused {
                detail: format!(
                    "{anchor}: configuration {config_name:?} carries no buildSettings \
                     dictionary"
                ),
            })?;
        splice_settings(settings, source, &config_name, key, value, &mut splices)?;
    }
    finish(cst, source, splices, anchor, key, value)
}

/// Computes one configuration's splice (the value range replaced, or
/// one entry line inserted before the dict's closing brace).
fn splice_settings(
    settings: &CstNode,
    source: &str,
    config_name: &str,
    key: &str,
    value: &str,
    splices: &mut Vec<Splice>,
) -> XcodegenResult<()> {
    let entries = dict_entries(settings);
    let existing = entries
        .iter()
        .find(|entry| entry_key(entry, source).is_some_and(|carried| carried == key))
        .and_then(|entry| entry_value_node(entry));
    if let Some(value_node) = existing {
        let range = value_node.range();
        splices.push(Splice {
            range,
            old_verbatim: Some(verbatim(value_node, source).to_owned()),
            new_verbatim: escape_string(value),
        });
        return Ok(());
    }
    let close = settings
        .children
        .iter()
        .rev()
        .find(|node| node.kind == NodeKind::Punct('}'))
        .ok_or_else(|| XcodegenError::EditRefused {
            detail: format!(
                "configuration {config_name:?} has a malformed buildSettings dictionary"
            ),
        })?;
    let entry_indent = entries
        .last()
        .and_then(|entry| leading_indent(entry, source))
        .unwrap_or_default();
    let inserted = if entry_indent.is_empty() {
        format!(" {key} = {};", escape_string(value))
    } else {
        format!("\n{entry_indent}{key} = {};", escape_string(value))
    };
    let insert_at = insertion_point(settings, close.range().start);
    splices.push(Splice {
        range: insert_at..insert_at,
        old_verbatim: None,
        new_verbatim: inserted,
    });
    Ok(())
}

/// Applies the splices to the source and re-parses the edited bytes
/// into the returned lossless CST.
fn finish(
    cst: &Cst,
    source: &str,
    mut splices: Vec<Splice>,
    anchor: &str,
    key: &str,
    value: &str,
) -> XcodegenResult<(Cst, EditReport)> {
    splices.sort_by_key(|splice| splice.range.start);
    let mut edited = String::with_capacity(source.len());
    let mut cursor = 0usize;
    for splice in &splices {
        edited.push_str(&source[cursor..splice.range.start]);
        edited.push_str(&splice.new_verbatim);
        cursor = splice.range.end;
    }
    edited.push_str(&source[cursor..]);

    let edited_cst = hbr_pbxproj::parse(&edited, cst.file(), &hbr_pbxproj::ParseLimits::default())
        .map_err(|error| XcodegenError::EditRefused {
            detail: format!("the edited document does not re-parse: {error}"),
        })?;

    Ok((
        edited_cst,
        EditReport {
            anchor: anchor.to_owned(),
            key: key.to_owned(),
            new_value: value.to_owned(),
            splices,
        },
    ))
}

/// The `objects` dictionary node of one document.
fn objects_dict(cst: &Cst) -> XcodegenResult<&CstNode> {
    let root = cst.root_dict().ok_or_else(|| XcodegenError::EditRefused {
        detail: "the document root is not a dictionary".to_owned(),
    })?;
    let source = cst.source();
    dict_entries(root)
        .iter()
        .find(|entry| entry_key(entry, source).is_some_and(|key| key == "objects"))
        .and_then(|entry| entry_value_node(entry))
        .filter(|value| value.kind == NodeKind::Dict)
        .ok_or_else(|| XcodegenError::EditRefused {
            detail: "the document carries no objects dictionary".to_owned(),
        })
}

/// One dictionary's `key = value;` entries.
fn dict_entries(dict: &CstNode) -> Vec<&CstNode> {
    dict.children
        .iter()
        .filter(|node| node.kind == NodeKind::DictEntry)
        .collect()
}

/// The decoded key of one `key = value;` entry.
fn entry_key(entry: &CstNode, source: &str) -> Option<String> {
    let key_node = entry.children.first()?;
    match key_node.kind {
        NodeKind::QuotedString | NodeKind::Atom => {
            Some(hbr_pbxproj::decode_string(verbatim(key_node, source)))
        }
        _ => None,
    }
}

/// The value node of one `key = value;` entry (the first non-trivia
/// child after the `=` punctuation).
fn entry_value_node(entry: &CstNode) -> Option<&CstNode> {
    let mut seen_equal = false;
    for node in &entry.children {
        match node.kind {
            NodeKind::Punct('=') => seen_equal = true,
            NodeKind::Punct(';') => return None,
            NodeKind::Whitespace | NodeKind::LineComment | NodeKind::BlockComment => {}
            _ if seen_equal => return Some(node),
            _ => {}
        }
    }
    None
}

/// The decoded text of one quoted-string or atom node.
fn value_text(node: &CstNode, source: &str) -> Option<String> {
    match node.kind {
        NodeKind::QuotedString | NodeKind::Atom => {
            Some(hbr_pbxproj::decode_string(verbatim(node, source)))
        }
        _ => None,
    }
}

/// The isa value of one object dictionary, when carried.
fn isa_of(object: &CstNode, source: &str) -> Option<String> {
    string_field(object, source, "isa")
}

/// The decoded string value of one object field.
fn string_field(object: &CstNode, source: &str, key: &str) -> Option<String> {
    dict_entries(object)
        .iter()
        .find(|entry| entry_key(entry, source).is_some_and(|carried| carried == key))
        .and_then(|entry| entry_value_node(entry))
        .and_then(|value| value_text(value, source))
}

/// The id (unquoted atom) value of one object field.
fn id_field(object: &CstNode, source: &str, key: &str) -> Option<String> {
    dict_entries(object)
        .iter()
        .find(|entry| entry_key(entry, source).is_some_and(|carried| carried == key))
        .and_then(|entry| entry_value_node(entry))
        .filter(|value| value.kind == NodeKind::Atom)
        .map(|value| hbr_pbxproj::decode_string(verbatim(value, source)))
}

/// The id list of one object field (the `(id, id)` array's atoms).
fn id_list(object: &CstNode, source: &str, key: &str) -> Option<Vec<String>> {
    let entry = dict_entries(object)
        .into_iter()
        .find(|entry| entry_key(entry, source).is_some_and(|carried| carried == key))?;
    let value = entry_value_node(entry)?;
    if value.kind != NodeKind::Array {
        return None;
    }
    let mut ids = Vec::new();
    for item in &value.children {
        if item.kind != NodeKind::ArrayItem {
            continue;
        }
        for node in &item.children {
            if node.kind == NodeKind::Atom {
                ids.push(hbr_pbxproj::decode_string(verbatim(node, source)));
            }
        }
    }
    Some(ids)
}

/// The first object dictionary matching `predicate`.
fn find_object<'a>(
    objects: &'a CstNode,
    source: &str,
    predicate: &dyn Fn(&CstNode, &str) -> bool,
) -> Option<&'a CstNode> {
    dict_entries(objects).iter().find_map(|entry| {
        let value = entry_value_node(entry)?;
        if value.kind == NodeKind::Dict && predicate(value, source) {
            Some(value)
        } else {
            None
        }
    })
}

/// The object dictionary with the given id (the dict entry whose KEY is
/// the id).
fn object_by_id<'a>(objects: &'a CstNode, source: &str, id: &str) -> Option<&'a CstNode> {
    dict_entries(objects).iter().find_map(|entry| {
        let key = entry_key(entry, source)?;
        if key != id {
            return None;
        }
        let value = entry_value_node(entry)?;
        (value.kind == NodeKind::Dict).then_some(value)
    })
}

/// The native/aggregate target dictionary named `name`.
fn find_target<'a>(objects: &'a CstNode, source: &str, name: &str) -> Option<&'a CstNode> {
    find_object(objects, source, &|object, source| {
        let isa = isa_of(object, source);
        if !matches!(
            isa.as_deref(),
            Some("PBXNativeTarget" | "PBXAggregateTarget")
        ) {
            return false;
        }
        string_field(object, source, "name").is_some_and(|carried| carried == name)
    })
}

/// The verbatim source text one node covers.
fn verbatim<'a>(node: &CstNode, source: &'a str) -> &'a str {
    let range = node.range();
    &source[range]
}

/// The leading indentation text of one entry (the whitespace run before
/// its key, newlines stripped).
fn leading_indent(entry: &CstNode, source: &str) -> Option<String> {
    let first = entry.children.first()?;
    if first.kind != NodeKind::Whitespace {
        return None;
    }
    let text = verbatim(first, source);
    Some(text.trim_start_matches(['\n', '\r']).to_owned())
}

/// The byte offset where an inserted entry line starts: the beginning
/// of the whitespace run between the last entry and the closing brace.
fn insertion_point(dict: &CstNode, close_start: usize) -> usize {
    let before_close = dict
        .children
        .iter()
        .take_while(|node| node.range().start < close_start)
        .filter(|node| node.kind != NodeKind::Punct('}'))
        .collect::<Vec<_>>();
    match before_close.last() {
        Some(node) if node.kind == NodeKind::Whitespace => node.range().start,
        Some(node) => node.range().end,
        None => close_start,
    }
}
