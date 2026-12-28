//! The pbxproj object graph (HM-36 scope: "isa object types, 24-hex
//! references"): every object of the `objects` dictionary indexed by id,
//! with the isa recorded, the 24-hex reference rule enforced on lookups
//! and the child→parent map the group-ancestry resolution walks.
//!
//! The 24-hex rule stays strict even though Xcode's reader tolerates
//! hand-authored ids: wikipedia-ios's checked-in project carries ten
//! non-hex ids (`AB0NB0B260E0E9F600ABCD12`, `AA03LEGACYANN0003TEST0003`, …)
//! — an upstream data defect against the documented 24-hex format. The
//! reference fails closed with `HBR-0407` naming the offending id instead
//! of lowering an unkeyed reference.
//!
//! ADR-0017 decision 3: unknown `isa` kinds are *recorded* (sorted, deduped
//! in [`ObjectGraph::unknown_isas`]), not fatal — real documents carry isa
//! kinds the phase-1 lowering does not consume. Objects the lowering
//! *does* consume must resolve; broken references fail closed
//! ([`PbxprojError::InvalidObject`]).

use std::collections::{BTreeMap, BTreeSet};

use crate::error::{PbxprojError, PbxprojResult};
use crate::plist::PlistValue;

/// The isa kinds the graph knows: everything the lowering consumes plus
/// the kinds real documents carry that phase 1 tolerates (build phases
/// other than sources/resources/headers, build rules, variant groups).
/// Anything outside this set lands in [`ObjectGraph::unknown_isas`].
const KNOWN_ISAS: &[&str] = &[
    "PBXAggregateTarget",
    "PBXBuildFile",
    "PBXBuildRule",
    "PBXContainerItemProxy",
    "PBXCopyFilesBuildPhase",
    "PBXFileReference",
    "PBXFileSystemSynchronizedBuildFileExceptionSet",
    "PBXFileSystemSynchronizedFolderExceptionSet",
    "PBXFileSystemSynchronizedRootGroup",
    "PBXFrameworksBuildPhase",
    "PBXGroup",
    "PBXHeadersBuildPhase",
    "PBXLegacyTarget",
    "PBXNativeTarget",
    "PBXProject",
    "PBXResourcesBuildPhase",
    "PBXShellScriptBuildPhase",
    "PBXSourcesBuildPhase",
    "PBXTargetDependency",
    "PBXVariantGroup",
    "XCBuildConfiguration",
    "XCConfigurationList",
    "XCLocalSwiftPackageReference",
    "XCRemoteSwiftPackageReference",
    "XCSwiftPackageProductDependency",
];

/// One indexed object: its id, its `isa` and its remaining fields.
#[derive(Clone, Copy, Debug)]
pub struct PbxObject<'a> {
    /// The 24-hex object id.
    pub id: &'a str,
    /// The object's `isa` string.
    pub isa: &'a str,
    /// The object's fields (the `isa` included).
    pub fields: &'a BTreeMap<String, PlistValue>,
}

impl<'a> PbxObject<'a> {
    /// A string field of the object (lifetime-tied to the document, not
    /// the accessor borrow: the fields map rides the document's `'a`).
    pub(crate) fn str_field(&self, key: &str) -> Option<&'a str> {
        self.fields.get(key).and_then(PlistValue::as_str)
    }

    /// A list-of-ids field of the object.
    pub(crate) fn id_list(&self, key: &str) -> Vec<&'a str> {
        self.fields
            .get(key)
            .and_then(PlistValue::as_array)
            .map(|items| items.iter().filter_map(PlistValue::as_str).collect())
            .unwrap_or_default()
    }

    /// An optional single-id reference field of the object.
    pub(crate) fn id_field(&self, key: &str) -> Option<&'a str> {
        self.str_field(key)
    }

    /// The object's id-list field, with non-string entries preserved as an
    /// error the caller raises (the v1 importer's strictness, kept).
    pub(crate) fn strict_id_list(&self, key: &str) -> PbxprojResult<Vec<&'a str>> {
        let mut ids = Vec::new();
        if let Some(items) = self.fields.get(key).and_then(PlistValue::as_array) {
            for item in items {
                let Some(id) = item.as_str() else {
                    return Err(PbxprojError::InvalidObject {
                        detail: format!("object {} has a non-string id in {key}", self.id),
                    });
                };
                ids.push(id);
            }
        }
        Ok(ids)
    }
}

/// The indexed object graph of one `.pbxproj` document.
pub struct ObjectGraph<'a> {
    objects: BTreeMap<&'a str, PbxObject<'a>>,
    /// The project object's `mainGroup` (the root of the group ancestry).
    main_group: Option<&'a str>,
    /// child id → parent group id, from every group's `children` list.
    parent_of: BTreeMap<&'a str, &'a str>,
    /// isa kinds outside [`KNOWN_ISAS`], sorted and deduped (ADR-0017
    /// decision 3).
    unknown_isas: BTreeSet<String>,
    /// The parsed `objectVersion` (46-77; enforced by [`Self::from_ast`]).
    object_version: u32,
}

/// True when `id` is a 24-character lowercase/uppercase hex string — the
/// reference format Xcode writes ("Any unique 24-hex-character IDs are
/// accepted").
#[must_use]
pub fn is_24_hex(id: &str) -> bool {
    id.len() == 24 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

impl<'a> ObjectGraph<'a> {
    /// Indexes the graph from the canonical AST of a parsed document.
    ///
    /// # Errors
    ///
    /// [`PbxprojError::InvalidDocument`] when the root or `objects` dict is
    /// missing; [`PbxprojError::ObjectVersionUnmapped`] (`HBR-0425`) when
    /// `objectVersion` is missing or outside the 46-77 matrix
    /// (ADR-0017 decision 2).
    pub fn from_ast(root: &'a PlistValue) -> PbxprojResult<Self> {
        let dict = root
            .as_dict()
            .ok_or_else(|| PbxprojError::InvalidDocument {
                detail: "the document root is not a dictionary".to_owned(),
            })?;
        let objects = dict
            .get("objects")
            .and_then(PlistValue::as_dict)
            .ok_or_else(|| PbxprojError::InvalidDocument {
                detail: "the document has no objects dictionary".to_owned(),
            })?;

        let version_text = dict
            .get("objectVersion")
            .and_then(PlistValue::as_str)
            .ok_or_else(|| PbxprojError::ObjectVersionUnmapped {
                detail: "the document carries no objectVersion".to_owned(),
            })?;
        let object_version: u32 =
            version_text
                .parse()
                .map_err(|_| PbxprojError::ObjectVersionUnmapped {
                    detail: format!("objectVersion {version_text:?} is not a number"),
                })?;
        if !(46..=77).contains(&object_version) {
            return Err(PbxprojError::ObjectVersionUnmapped {
                detail: format!(
                    "objectVersion {object_version} is outside the mapped 46-77 matrix \
                     (ADR-0017)"
                ),
            });
        }

        let mut graph = ObjectGraph {
            objects: BTreeMap::new(),
            main_group: None,
            parent_of: BTreeMap::new(),
            unknown_isas: BTreeSet::new(),
            object_version,
        };

        for (id, value) in objects {
            let Some(fields) = value.as_dict() else {
                continue;
            };
            let Some(isa) = fields.get("isa").and_then(PlistValue::as_str) else {
                continue;
            };
            graph.objects.insert(
                id.as_str(),
                PbxObject {
                    id: id.as_str(),
                    isa,
                    fields,
                },
            );
            if !KNOWN_ISAS.contains(&isa) {
                graph.unknown_isas.insert(isa.to_owned());
            }
        }

        // The project object's main group anchors the group ancestry.
        graph.main_group = graph
            .objects
            .values()
            .find(|object| object.isa == "PBXProject")
            .and_then(|project| project.id_field("mainGroup"));

        // The child→parent map: every group's children list (groups and
        // variant groups both nest).
        for object in graph.objects.values() {
            if matches!(object.isa, "PBXGroup" | "PBXVariantGroup") {
                for child in object.id_list("children") {
                    graph.parent_of.insert(child, object.id);
                }
            }
        }

        Ok(graph)
    }

    /// The parsed `objectVersion` (46-77).
    #[must_use]
    pub const fn object_version(&self) -> u32 {
        self.object_version
    }

    /// The isa kinds the lowering does not know, sorted and deduped.
    #[must_use]
    pub fn unknown_isas(&self) -> &BTreeSet<String> {
        &self.unknown_isas
    }

    /// The project object's `mainGroup` id.
    #[must_use]
    pub fn main_group(&self) -> Option<&'a str> {
        self.main_group
    }

    /// The recorded parent of `id` (from the enclosing group's children
    /// list), if any.
    #[must_use]
    pub fn parent_of(&self, id: &str) -> Option<&'a str> {
        self.parent_of.get(id).copied()
    }

    /// Looks up one object by id without reference validation (the outer
    /// reference ties to the graph borrow; the object carries the
    /// document's lifetime).
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&PbxObject<'a>> {
        self.objects.get(id)
    }

    /// Every object carrying one `isa`, in id order (tied to the graph
    /// borrow).
    pub fn objects_of_isa<'s>(
        &'s self,
        isa: &'s str,
    ) -> impl Iterator<Item = &'s PbxObject<'a>> + 's {
        self.objects
            .values()
            .filter(move |object| object.isa == isa)
    }

    /// Resolves one reference: the id must be 24-hex (HM-36 scope: "24-hex
    /// references"), must exist and must carry the expected `isa`.
    /// `context` names the referencing object for the diagnostic.
    ///
    /// # Errors
    ///
    /// [`PbxprojError::InvalidObject`] (`HBR-0407`) for a malformed id, a
    /// missing object, a non-dictionary object, a missing `isa` or an isa
    /// mismatch.
    pub fn resolve<'s>(
        &'s self,
        id: &str,
        expected_isa: &str,
        context: &str,
    ) -> PbxprojResult<&'s PbxObject<'a>> {
        if !is_24_hex(id) {
            return Err(PbxprojError::InvalidObject {
                detail: format!(
                    "{context} references object id {id:?}, which is not a 24-hex object id \
                     (Xcode writes 24 hexadecimal characters; a hand-edited or upstream id \
                     fails closed)"
                ),
            });
        }
        let object = self
            .objects
            .get(id)
            .ok_or_else(|| PbxprojError::InvalidObject {
                detail: format!("{context} references missing object id {id}"),
            })?;
        if object.isa != expected_isa {
            return Err(PbxprojError::InvalidObject {
                detail: format!(
                    "object {id} referenced by {context} has isa {:?}, expected \
                     {expected_isa:?}",
                    object.isa
                ),
            });
        }
        Ok(object)
    }

    /// The `PBXProject` object (there is exactly one in a valid document).
    ///
    /// # Errors
    ///
    /// [`PbxprojError::InvalidDocument`] when no project object exists.
    pub fn project<'s>(&'s self) -> PbxprojResult<&'s PbxObject<'a>> {
        self.objects_of_isa("PBXProject")
            .next()
            .ok_or_else(|| PbxprojError::InvalidDocument {
                detail: "the document has no PBXProject object".to_owned(),
            })
    }
}
