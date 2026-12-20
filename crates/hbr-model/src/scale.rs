//! Scale helpers for large target graphs (HM-122): the lazy
//! requested-target closure selection and its instrumented load report.
//!
//! Planning a ten-thousand-target monorepo for one leaf target must load
//! only the target's transitive closure (HM-122 A1): the manifest's
//! declared edges are read for every target (they are one in-memory
//! transform of the parsed manifest), but the per-target materialization
//! (the source-tree walk) runs only for the closure. The selector is a
//! pure function over the declared edges so the CLI, the workspace layer
//! and the incremental re-plan (HM-122 A4) share one walk.

use std::collections::{BTreeMap, BTreeSet};

use crate::dependency::DependencyKind;
use crate::error::{ModelError, ModelResult};
use crate::target::Target;

/// The instrumented count of a scoped load (HM-122 A1): everything the
/// manifest declares was *seen* (cheap), and exactly the closure was
/// *loaded* (the per-target materialization). The CLI reports both
/// numbers in the `plan`/`build` JSON (`load.available` / `load.loaded`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct LoadReport {
    /// The number of targets the manifest declares (seen, not loaded).
    pub available: usize,
    /// The number of targets materialized (the requested closure).
    pub loaded: usize,
}

/// The selected closure of one requested target: the request itself plus
/// every transitive declared dependency, and how many targets the
/// manifest declares in total (the instrumented count's denominator).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClosureSelection {
    /// The requested target name.
    pub requested: String,
    /// The requested target and every transitive declared dependency,
    /// in sorted order (deterministic for the materialization loop).
    pub selected: BTreeSet<String>,
    /// The number of targets the manifest declares.
    pub available: usize,
}

/// The declared intra-project target edges of `targets`: one entry per
/// target, carrying the names of its local `DependencyKind::Target`
/// dependencies (the edges the lowering validates resolve within the
/// project). Product, framework, SDK-library, xcframework and package
/// edges are cross-package concerns the workspace layer resolves; they
/// are not part of the intra-project closure walk.
#[must_use]
pub fn declared_edges(targets: &[Target]) -> BTreeMap<String, BTreeSet<String>> {
    targets
        .iter()
        .map(|target| {
            let deps: BTreeSet<String> = target
                .deps
                .iter()
                .filter(|dependency| dependency.kind == DependencyKind::Target)
                .map(|dependency| dependency.name.clone())
                .collect();
            (target.name.clone(), deps)
        })
        .collect()
}

/// The reverse edges of [`declared_edges`]: one entry per target carrying
/// the names of the targets that declare it (the dependents). The
/// incremental re-plan (HM-122 A4) walks these to find everything an
/// edited target touches.
#[must_use]
pub fn dependents_edges(
    edges: &BTreeMap<String, BTreeSet<String>>,
) -> BTreeMap<String, BTreeSet<String>> {
    let mut reverse: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (name, deps) in edges {
        for dep in deps {
            reverse.entry(dep.clone()).or_default().insert(name.clone());
        }
    }
    reverse
}

/// Selects the transitive closure of `requested` over the declared
/// edges: the request itself plus every dependency reachable from it.
/// The requested name must be a key of `edges` — a request naming an
/// undeclared target is the typed [`ModelError::ScaleTargetUnknown`]
/// refusal (`HBR-3207`), never an empty closure.
///
/// # Errors
///
/// [`ModelError::ScaleTargetUnknown`] (`HBR-3207`) when `requested`
/// names no declared target.
pub fn select_closure(
    requested: &str,
    edges: &BTreeMap<String, BTreeSet<String>>,
) -> ModelResult<ClosureSelection> {
    if !edges.contains_key(requested) {
        return Err(ModelError::ScaleTargetUnknown {
            detail: requested.to_owned(),
        });
    }
    let mut selected: BTreeSet<String> = BTreeSet::new();
    let mut queue: Vec<&str> = vec![requested];
    while let Some(name) = queue.pop() {
        if selected.contains(name) {
            continue;
        }
        selected.insert(name.to_owned());
        if let Some(deps) = edges.get(name) {
            for dep in deps {
                if !selected.contains(dep) {
                    queue.push(dep);
                }
            }
        }
    }
    Ok(ClosureSelection {
        requested: requested.to_owned(),
        available: edges.len(),
        selected,
    })
}

/// The set of targets an incremental re-plan must re-plan (HM-122 A4):
/// every edited target plus its transitive dependents (the reverse
/// closure). Everything else reuses its previous plan untouched. Edited
/// names that declare no dependents stay themselves; the set is always
/// at least the edit list.
#[must_use]
pub fn touched_set(
    edited: &[String],
    dependents: &BTreeMap<String, BTreeSet<String>>,
) -> BTreeSet<String> {
    let mut touched: BTreeSet<String> = BTreeSet::new();
    let mut queue: Vec<&str> = edited.iter().map(String::as_str).collect();
    while let Some(name) = queue.pop() {
        if touched.contains(name) {
            continue;
        }
        touched.insert(name.to_owned());
        if let Some(upstream) = dependents.get(name) {
            for dependent in upstream {
                if !touched.contains(dependent) {
                    queue.push(dependent);
                }
            }
        }
    }
    touched
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edges() -> BTreeMap<String, BTreeSet<String>> {
        BTreeMap::from([
            (
                "app".to_owned(),
                BTreeSet::from(["lib_b".to_owned(), "lib_a".to_owned()]),
            ),
            ("lib_a".to_owned(), BTreeSet::from(["lib_c".to_owned()])),
            ("lib_b".to_owned(), BTreeSet::new()),
            ("lib_c".to_owned(), BTreeSet::new()),
            ("other".to_owned(), BTreeSet::new()),
        ])
    }

    /// The closure of a request is the request plus every transitive
    /// dependency — not the whole graph.
    #[test]
    fn the_closure_is_the_transitive_dependency_set() {
        let selection = select_closure("app", &edges()).expect("the request is declared");
        assert_eq!(
            selection.selected,
            BTreeSet::from([
                "app".to_owned(),
                "lib_a".to_owned(),
                "lib_b".to_owned(),
                "lib_c".to_owned(),
            ])
        );
        assert_eq!(selection.available, 5);
    }

    /// A request naming an undeclared target is the typed refusal
    /// (`HBR-3207`), never an empty closure.
    #[test]
    fn an_unknown_request_refuses_typed() {
        let error = select_closure("ghost", &edges()).expect_err("unknown requests refuse");
        assert_eq!(
            error,
            ModelError::ScaleTargetUnknown {
                detail: "ghost".to_owned(),
            }
        );
        let diagnostic = error.diagnostic();
        assert_eq!(diagnostic.code().to_string(), "HBR-3207");
    }

    /// The dependents edges reverse the declared edges; the touched set
    /// of an edit is the edit plus every transitive dependent (A4).
    #[test]
    fn the_touched_set_is_the_edit_and_its_dependents() {
        let reverse = dependents_edges(&edges());
        let touched = touched_set(&["lib_c".to_owned()], &reverse);
        assert_eq!(
            touched,
            BTreeSet::from(["lib_c".to_owned(), "lib_a".to_owned(), "app".to_owned()])
        );
    }

    /// An edit naming a target with no dependents stays itself.
    #[test]
    fn a_leaf_edit_touches_only_itself() {
        let reverse = dependents_edges(&edges());
        let touched = touched_set(&["other".to_owned()], &reverse);
        assert_eq!(touched, BTreeSet::from(["other".to_owned()]));
    }
}
