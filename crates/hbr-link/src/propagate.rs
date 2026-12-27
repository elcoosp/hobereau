//! Static-library link-semantics propagation (HM-49 A2): the frameworks
//! and typed flags a static library declares ride onto the dependent's
//! link line when the archive is linked — the real Xcode behavior for
//! static-lib targets (the lib's own link inputs flow into every target
//! that links it), modeled as data the graph lowering carries.

use std::collections::BTreeSet;

use hbr_fs::PathToken;

use crate::error::{LinkError, LinkResult};
use crate::request::{LinkFlags, LinkLibrary, LinkRequest};

/// The link semantics one static library declares to its dependents
/// (HM-49 A2): the library references and the typed flag trio the lib's
/// own link line carries, replayed onto a dependent's request when that
/// dependent links the archive. `-dead_strip` is NOT carried — it is the
/// final binary's policy, not a propagating declaration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaticLibDeclarations {
    /// The archive's repo-relative token — it must name an archive the
    /// dependent request actually links (a [`LinkLibrary::Static`]
    /// reference or an input token), else the propagation is refused
    /// (`HBR-0726`): declarations for unlinked archives are a stale
    /// graph lowering, never silently applied or silently dropped.
    pub archive: PathToken,
    /// The library references the lib declares (the `Framework*` kinds
    /// are the HM-49 A2 case; the `Dylib*`/tbd kinds propagate the same
    /// way). `FrameworkHidden` propagates as modeled and still refuses at
    /// argv synthesis (`HBR-0708`) — the model never drops a declared
    /// kind silently.
    pub libs: Vec<LinkLibrary>,
    /// The typed flags the lib declares: `-ObjC` and `-all_load` OR-merge
    /// into the dependent's flags; `-force_load` arcs union into the
    /// dependent's paths. `-dead_strip` in this field is ignored (the
    /// final binary's policy).
    pub flags: LinkFlags,
}

/// The dedup key of a propagated library reference: its full argv
/// spelling (kind + name/path), so two references that would synthesize
/// the same argv elements collapse to one.
fn spelling(library: &LinkLibrary) -> String {
    library.clone().argv().join("\u{0}")
}

/// Propagates the static-library declarations onto the dependent's
/// request (HM-49 A2):
///
/// - every declaration's `archive` must be on the request's link line (a
///   `Static` library reference or an input token), else
///   [`LinkError::PropagationTargetMissing`] (`HBR-0726`);
/// - the declared library references append after the request's own,
///   deduplicated by argv spelling against both (the dependent's own
///   `-framework AppKit` and a propagated `-framework AppKit` collapse),
///   in canonical spelling order — the content-derived tie-break, so
///   permuting the declaration order of independent libs moves nothing;
/// - `-ObjC`/`-all_load` OR-merge; `-force_load` paths union (the
///   canonical sorted order comes from [`LinkFlags::argv_elements`]);
///   the request's own `-dead_strip` is untouched.
///
/// An empty declaration set returns the request unchanged (A3: the flags
/// appear only when the model requests them).
///
/// # Errors
///
/// [`LinkError::PropagationTargetMissing`] (`HBR-0726`) for a
/// declaration whose archive is not linked by the request.
pub fn propagate_static_lib_declarations(
    req: &LinkRequest,
    declarations: &[StaticLibDeclarations],
) -> LinkResult<LinkRequest> {
    // The link line: every archive the request references, by token.
    let mut linked: BTreeSet<PathToken> = req.inputs.iter().map(|i| i.token.clone()).collect();
    for library in &req.libraries {
        if let LinkLibrary::Static { token } = library {
            linked.insert(token.clone());
        }
    }
    for declaration in declarations {
        if !linked.contains(&declaration.archive) {
            return Err(LinkError::PropagationTargetMissing {
                detail: format!(
                    "{} is neither a static-library reference nor an input of the request \
                     (the linked archives are: {})",
                    declaration.archive.as_path().display(),
                    linked
                        .iter()
                        .map(|t| t.as_path().display().to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            });
        }
    }

    // Library references: the request's own stay in place; the declared
    // ones append deduplicated, in canonical spelling order.
    let mut seen: BTreeSet<String> = req.libraries.iter().map(spelling).collect();
    let mut propagated: Vec<&LinkLibrary> = declarations
        .iter()
        .flat_map(|d| d.libs.iter())
        .filter(|library| seen.insert(spelling(library)))
        .collect();
    propagated.sort_by_key(|library| spelling(library));
    let mut libraries = req.libraries.clone();
    libraries.extend(propagated.into_iter().cloned());

    // The typed flag trio: OR-merge / union, the request's dead_strip
    // untouched.
    let mut flags = req.flags.clone();
    for declaration in declarations {
        if declaration.flags.objc() {
            flags = flags.with_objc();
        }
        if declaration.flags.all_load() {
            flags = flags.with_all_load();
        }
        for arc in declaration.flags.force_load() {
            flags = flags.with_force_load(arc);
        }
    }

    Ok(LinkRequest {
        libraries,
        flags,
        ..req.clone()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::request::{LinkInput, OutputKind};
    use hbr_fs::PathToken;
    use std::path::PathBuf;

    fn request() -> LinkRequest {
        LinkRequest {
            output_kind: OutputKind::Execute,
            arch: "arm64".to_owned(),
            inputs: vec![],
            libraries: Vec::new(),
            search_paths: Vec::new(),
            sdk_root: None,
            toolchain_root: None,
            platform: "macos".to_owned(),
            min_os: "13.0".to_owned(),
            rpaths: Vec::new(),
            install_name: None,
            exports: None,
            order_file: None,
            map: None,
            dependency_info: None,
            output: PathBuf::from("build/bin/app"),
            flags: LinkFlags::empty(),
            platform_flags: Vec::new(),
            mergeable_libraries: false,
            bundle_loader: None,
            sectcreate_plist: None,
        }
    }

    #[test]
    fn a_tbd_declaration_propagates_like_a_framework() {
        let mut req = request();
        req.inputs.push(crate::request::LinkInput {
            token: PathToken::new("build/obj/main.o").expect("token"),
            digest: "0".repeat(64),
        });
        req.libraries.push(LinkLibrary::Static {
            token: PathToken::new("vendor/libUI.a").expect("token"),
        });
        let declarations = [StaticLibDeclarations {
            archive: PathToken::new("vendor/libUI.a").expect("token"),
            libs: vec![LinkLibrary::Tbd {
                token: PathToken::new("stubs/Foo.tbd").expect("token"),
            }],
            flags: LinkFlags::empty(),
        }];
        let propagated =
            propagate_static_lib_declarations(&req, &declarations).expect("propagates");
        let tokens: Vec<String> = propagated
            .libraries
            .iter()
            .map(|l| l.clone().argv().join(" "))
            .collect();
        assert!(
            tokens.contains(&"stubs/Foo.tbd".to_owned()),
            "the declared tbd rides the link line: {tokens:?}"
        );
    }

    #[test]
    fn a_dead_strip_declaration_does_not_propagate() {
        let mut req = request();
        req.inputs.push(LinkInput {
            token: PathToken::new("build/obj/main.o").expect("token"),
            digest: "0".repeat(64),
        });
        req.libraries.push(LinkLibrary::Static {
            token: PathToken::new("vendor/libUI.a").expect("token"),
        });
        let declarations = [StaticLibDeclarations {
            archive: PathToken::new("vendor/libUI.a").expect("token"),
            libs: Vec::new(),
            flags: LinkFlags::parse(&["-dead_strip".to_owned()]).expect("known flag"),
        }];
        let propagated =
            propagate_static_lib_declarations(&req, &declarations).expect("propagates");
        assert!(
            !propagated.flags.dead_strip(),
            "dead_strip is the final binary's policy, never a propagated declaration"
        );
    }

    #[test]
    fn force_load_arcs_union_across_declarations() {
        let mut req = request();
        req.inputs.push(LinkInput {
            token: PathToken::new("build/obj/main.o").expect("token"),
            digest: "0".repeat(64),
        });
        req.libraries.push(LinkLibrary::Static {
            token: PathToken::new("vendor/libUI.a").expect("token"),
        });
        let declaration = |path: &str| StaticLibDeclarations {
            archive: PathToken::new("vendor/libUI.a").expect("token"),
            libs: Vec::new(),
            flags: LinkFlags::parse(&["-force_load".to_owned(), path.to_owned()])
                .expect("the modeled flags parse"),
        };
        let declarations = [declaration("vendor/libA.a"), declaration("vendor/libB.a")];
        let propagated =
            propagate_static_lib_declarations(&req, &declarations).expect("propagates");
        let argv_elements = propagated.flags.argv_elements();
        assert_eq!(
            argv_elements,
            vec![
                "-force_load".to_owned(),
                "vendor/libA.a".to_owned(),
                "-force_load".to_owned(),
                "vendor/libB.a".to_owned(),
            ],
            "the arcs union in canonical order"
        );
    }
}
