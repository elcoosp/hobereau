//! The package-traits seam (HM-50 A4: "Traits enable and disable
//! dependencies per Package.swift semantics (fixtures)"): the trait set
//! activates per SE-0450 — the requested traits union the declared
//! default trait unless explicitly disabled, trait composition
//! (`enabledTraits`) closes transitively and must stay acyclic, and
//! every `.package(url:, condition: .when(traits:))` dependency rides
//! exactly when one of its gate traits is active. The union is additive
//! (SE-0450): traits enable, they never remove — the only disable
//! semantics are the gates a dependency carries and the empty request
//! (`--disable-default-traits`), which switches everything off
//! including the default trait.

use std::collections::{BTreeMap, BTreeSet};

use crate::error::{SwiftpmError, SwiftpmResult};
use crate::manifest::{DependencyCondition, PackageManifest, TraitDecl, TraitSelection};
use crate::resolved::identity_for_url;

/// The reserved trait names (SE-0450: "`default` and `defaults` in any
/// letter casing combination are not allowed as trait names").
const RESERVED_NAMES: [&str; 2] = ["default", "defaults"];

/// What the caller requests: the declared default traits, an explicit
/// list (optionally composed with the defaults — the `--traits A,B`
/// / `--disable-default-traits` pair), everything
/// (`--enable-all-traits`), or nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum TraitRequest {
    /// The declared default traits ride (the resolve default).
    #[default]
    Defaults,
    /// The empty request: nothing activates, the default trait included.
    None,
    /// An explicit trait list; `include_defaults` composes the declared
    /// default traits on top (`--traits A,B` keeps them,
    /// `--disable-default-traits` drops them).
    Explicit {
        /// The requested trait names.
        names: Vec<String>,
        /// Whether the declared defaults compose on top.
        include_defaults: bool,
    },
    /// Every declared trait activates (`--enable-all-traits`).
    All,
}

impl TraitRequest {
    /// Builds the explicit form (the test and example constructor).
    #[must_use]
    pub fn explicit(names: Vec<String>, include_defaults: bool) -> Self {
        TraitRequest::Explicit {
            names,
            include_defaults,
        }
    }
}

/// One dependency the active trait set enables.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnabledDependency {
    /// The dependency identity (the declared `name:` or the URL/path
    /// identity `SwiftPM` derives).
    pub identity: String,
    /// The declared URL for remote dependencies.
    pub url: Option<String>,
    /// The declared path for path dependencies.
    pub path: Option<String>,
    /// The trait selection the resolver would enable in the dependency
    /// (the `.package(..., traits:)` consumer semantics, SE-0450).
    pub trait_selection: Vec<TraitSelection>,
}

impl EnabledDependency {
    /// Whether the selection re-enables the dependency's default traits
    /// (`.defaults` or no selection at all — the resolve default).
    #[must_use]
    pub fn trait_selection_includes_defaults(&self) -> bool {
        self.trait_selection.is_empty()
            || self
                .trait_selection
                .iter()
                .any(|selection| matches!(selection, TraitSelection::Defaults))
    }
}

/// One dependency the active trait set disables, with the gate that
/// disabled it (the `.when(traits:)` list, for the journal and the
/// `why` surface).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisabledDependency {
    /// The dependency identity.
    pub identity: String,
    /// The gate traits, sorted (none intersected the active set).
    pub gated_by: Vec<String>,
}

/// The outcome of the trait activation: the active trait set in
/// canonical (sorted) order plus every dependency's verdict.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TraitActivation {
    /// The active traits, sorted (determinism: the activation is a set).
    pub active_traits: Vec<String>,
    /// The dependencies the active set enables, in declaration order.
    pub enabled_dependencies: Vec<EnabledDependency>,
    /// The dependencies the active set disables, in declaration order.
    pub disabled_dependencies: Vec<DisabledDependency>,
}

/// Resolves the trait-gated dependency set of `manifest` for `request`
/// (HM-50 A4). The manifest's traits activate per SE-0450 and every
/// declared dependency gets its verdict.
///
/// # Errors
///
/// [`SwiftpmError::TraitDeclInvalid`] (`HBR-0521`) for duplicate trait
/// declarations, a trait using a reserved name, or a requested/enabled
/// trait name that no declaration provides, and
/// [`SwiftpmError::TraitCycle`] (`HBR-0522`) for a cycle in the
/// `enabledTraits` composition graph.
pub fn resolve_trait_gated_dependencies(
    manifest: &PackageManifest,
    request: &TraitRequest,
) -> SwiftpmResult<TraitActivation> {
    let active_traits = activate_traits(&manifest.traits, request)?;
    let mut activation = TraitActivation {
        active_traits,
        ..TraitActivation::default()
    };
    for dependency in &manifest.dependencies {
        let identity = dependency.name.clone().unwrap_or_else(|| {
            // `SwiftPM` keys dependencies by the URL/path identity
            // (`identity_for_url`, the HM-22 recipe).
            dependency
                .url
                .as_deref()
                .map(identity_for_url)
                .or_else(|| dependency.path.clone())
                .unwrap_or_default()
        });
        let verdict = dependency
            .condition
            .as_ref()
            .map_or(Verdict::Enabled, |gate| {
                gate_traits(gate, &activation.active_traits)
            });
        match verdict {
            Verdict::Enabled => {
                activation.enabled_dependencies.push(EnabledDependency {
                    identity,
                    url: dependency.url.clone(),
                    path: dependency.path.clone(),
                    trait_selection: dependency.trait_selection.clone(),
                });
            }
            Verdict::Disabled(gates) => {
                activation.disabled_dependencies.push(DisabledDependency {
                    identity,
                    gated_by: gates,
                });
            }
        }
    }
    Ok(activation)
}

enum Verdict {
    Enabled,
    Disabled(Vec<String>),
}

/// The gate's traits, sorted; an empty gate list disables (a
/// `.when(traits: [])` can never activate).
fn gate_traits(gate: &DependencyCondition, active: &[String]) -> Verdict {
    if gate.traits.is_empty() {
        return Verdict::Disabled(Vec::new());
    }
    if gate
        .traits
        .iter()
        .any(|trait_name| active.contains(trait_name))
    {
        return Verdict::Enabled;
    }
    Verdict::Disabled({
        let mut gates = gate.traits.clone();
        gates.sort();
        gates
    })
}

/// Activates the trait set for `request` over the declared traits:
/// validation (duplicates, reserved names, unknown names), the closure
/// of `enabledTraits` composition with cycle detection, and the
/// canonical sorted order.
///
/// # Errors
///
/// [`SwiftpmError::TraitDeclInvalid`] (`HBR-0521`) and
/// [`SwiftpmError::TraitCycle`] (`HBR-0522`) as documented on
/// [`resolve_trait_gated_dependencies`].
pub fn activate_traits(traits: &[TraitDecl], request: &TraitRequest) -> SwiftpmResult<Vec<String>> {
    let mut declared: Vec<&TraitDecl> = Vec::new();
    let mut names: BTreeSet<&str> = BTreeSet::new();
    let mut defaults: Option<&TraitDecl> = None;
    for decl in traits {
        if !names.insert(decl.name.as_str()) {
            return Err(SwiftpmError::TraitDeclInvalid {
                detail: format!("the trait {:?} is declared more than once", decl.name),
            });
        }
        if !decl.is_default && RESERVED_NAMES.contains(&decl.name.to_lowercase().as_str()) {
            return Err(SwiftpmError::TraitDeclInvalid {
                detail: format!(
                    "the trait name {:?} is reserved; the default list is the `.default` member",
                    decl.name
                ),
            });
        }
        if decl.is_default {
            if defaults.is_some() {
                return Err(SwiftpmError::TraitDeclInvalid {
                    detail: "the `.default` member is declared more than once".to_owned(),
                });
            }
            defaults = Some(decl);
        }
        declared.push(decl);
    }

    // The request's seed set, in a deterministic container.
    let mut seeds: BTreeSet<&str> = BTreeSet::new();
    match request {
        TraitRequest::None => {}
        TraitRequest::All => {
            for decl in &declared {
                seeds.insert(decl.name.as_str());
            }
        }
        TraitRequest::Defaults => {
            if let Some(default) = defaults {
                for name in &default.enabled_traits {
                    seeds.insert(name.as_str());
                }
            }
        }
        TraitRequest::Explicit {
            names,
            include_defaults,
        } => {
            for name in names {
                seeds.insert(name.as_str());
            }
            if *include_defaults && let Some(default) = defaults {
                for name in &default.enabled_traits {
                    seeds.insert(name.as_str());
                }
            }
        }
    }

    // Close the composition graph: every seed activates the traits its
    // declaration enables, transitively; unknown names and cycles fail
    // closed. The walk is a colored DFS (grey on the current path, black
    // when settled), so back edges — a cycle — are named by their path.
    let mut color: BTreeMap<&str, u8> = BTreeMap::new();
    let mut active: BTreeSet<&str> = BTreeSet::new();
    for name in &seeds {
        close(name, &declared, &mut color, &mut active, &mut Vec::new())?;
    }
    Ok(active.into_iter().map(ToString::to_string).collect())
}

/// The DFS colors: `1` = grey (on the current path), `2` = black
/// (settled).
const GREY: u8 = 1;
const BLACK: u8 = 2;

/// One depth-first visit of the composition graph: activates `name` and
/// everything its declaration enables, refusing unknown declarations and
/// back edges (cycles) with the walked path in the diagnostic.
fn close<'a>(
    name: &'a str,
    declared: &[&'a TraitDecl],
    color: &mut BTreeMap<&'a str, u8>,
    active: &mut BTreeSet<&'a str>,
    path: &mut Vec<&'a str>,
) -> SwiftpmResult<()> {
    match color.get(name).copied() {
        // GREY = the trait sits on the current path: a back edge, i.e. a
        // cycle. BLACK = already settled and active.
        Some(GREY) => {
            return Err(SwiftpmError::TraitCycle {
                detail: format!(
                    "the enabledTraits composition cycles back through {name:?} along \
                     {path:?}; traits compose acyclically"
                ),
            });
        }
        Some(_) => return Ok(()),
        None => {}
    }
    let decl = declared
        .iter()
        .find(|decl| decl.name == name)
        .ok_or_else(|| SwiftpmError::TraitDeclInvalid {
            detail: format!(
                "the trait {name:?} is requested or enabled but no declaration provides it"
            ),
        })?;
    color.insert(name, GREY);
    path.push(name);
    for enabled in &decl.enabled_traits {
        close(enabled.as_str(), declared, color, active, path)?;
    }
    path.pop();
    color.insert(name, BLACK);
    active.insert(name);
    Ok(())
}
