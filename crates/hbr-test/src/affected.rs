//! `--affected` selection (HM-92 A3): the test targets whose transitive
//! dependency closure includes a changed file. The closure walks the
//! real build graph — `hbr-graph`'s [`ActionGraph`]
//! (HM-12's validated DAG), the same graph the planner hands the
//! scheduler, no mirror — in two moves: the changed files mark the
//! actions whose declared inputs carry
//! them, and the dependents closure follows the graph's own dependency
//! edges upward. A target is selected when any action it declared is in
//! that closure. Nothing wall-clock or path-keyed: the changed set is
//! the caller's declared file tokens (hermetic `@repo/` tokens, P1).

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use hbr_fs::PathToken;
use hbr_graph::{ActionGraph, ActionId, ActionInput};

use crate::error::{TestError, TestResult};

/// One test target as the run lane declares it to the selection: the
/// target's identifier (the suite/module name the selection lane uses)
/// and the build-graph action ids that constitute it (the planner's ids
/// — the compile, link and bundle actions the target's build planned).
/// The selection never invents nodes: an id the graph does not know
/// refuses typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AffectedTarget {
    /// The target's identifier (the selection lane's name).
    pub name: String,
    /// The build-graph action ids the target's build planned.
    pub actions: Vec<ActionId>,
}

impl AffectedTarget {
    /// Declares one target over its action ids.
    ///
    /// # Errors
    ///
    /// [`TestError::AffectedGraphInvalid`] when an id is empty (the
    /// graph's own contract — the real ids come from the planner).
    pub fn new(name: impl Into<String>, actions: Vec<ActionId>) -> TestResult<Self> {
        for action in &actions {
            if action.as_str().is_empty() {
                return Err(TestError::AffectedGraphInvalid {
                    detail: "a target declares an empty action id".to_owned(),
                });
            }
        }
        Ok(Self {
            name: name.into(),
            actions,
        })
    }
}

/// Selects the affected targets: exactly the targets whose transitive
/// dependencies include a changed file. The walk is the graph's own
/// edges — the changed files mark the actions that read them, the
/// dependents closure follows `deps()` upward, the targets select on
/// membership.
///
/// # Errors
///
/// [`TestError::AffectedGraphInvalid`] when a declared target action is
/// not in the graph (the selection walks the real graph, it never
/// invents nodes).
pub fn select_affected(
    graph: &ActionGraph,
    changed: &[PathToken],
    targets: &[AffectedTarget],
) -> TestResult<Vec<String>> {
    // Every declared action must exist in the graph before anything is
    // selected (the refusal names the missing id).
    for target in targets {
        for action in &target.actions {
            if graph.get(action).is_none() {
                return Err(TestError::AffectedGraphInvalid {
                    detail: format!(
                        "the target {} declares the action {}, which is not in the build graph",
                        target.name,
                        action.as_str()
                    ),
                });
            }
        }
    }

    // The actions that read a changed file: one scan of the graph's
    // declared inputs (BTreeMap — deterministic, never hash-map order).
    let mut changed_actions: BTreeSet<String> = BTreeSet::new();
    let changed_set: BTreeSet<&str> = changed.iter().map(PathToken::as_str).collect();
    for action in graph.actions() {
        for input in action.inputs() {
            if let ActionInput::File(token) = input
                && changed_set.contains(token.as_str())
            {
                changed_actions.insert(action.id().as_str().to_owned());
            }
        }
    }

    // The dependents closure: from the changed actions upward along the
    // graph's own dependency edges (BFS over the dependents map).
    let mut dependents: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for action in graph.actions() {
        for dep in action.deps() {
            dependents
                .entry(dep.as_str().to_owned())
                .or_default()
                .push(action.id().as_str().to_owned());
        }
    }
    let mut affected: BTreeSet<String> = changed_actions;
    let mut queue: VecDeque<String> = affected.iter().cloned().collect();
    while let Some(action) = queue.pop_front() {
        for dependent in dependents.get(&action).into_iter().flatten() {
            if affected.insert(dependent.clone()) {
                queue.push_back(dependent.clone());
            }
        }
    }

    // The targets whose declared actions are in the closure, in the
    // caller's declaration order (stable output).
    Ok(targets
        .iter()
        .filter(|target| {
            target
                .actions
                .iter()
                .any(|action| affected.contains(action.as_str()))
        })
        .map(|target| target.name.clone())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hbr_cas::{ActionKey, ArgToken, Domain, KeyBuilder};
    use hbr_diag::Diagnostic;
    use hbr_graph::{Action, ActionKind, ActionOutput, ExecCtx, OutputSlot};

    /// A minimal build action declaring file inputs and deps (the same
    /// shape the graph pins' fakes use — the real trait, test-local).
    struct DeclaredAction {
        id: ActionId,
        key: ActionKey,
        deps: Vec<ActionId>,
        files: Vec<PathToken>,
    }

    impl DeclaredAction {
        fn new(id: &str, deps: &[&str], files: &[&str]) -> Self {
            // The same key construction the graph pins' fakes use: a
            // keyed preimage over the id (these actions never execute in
            // the selection lane; the key is the structural identity the
            // trait requires).
            let preimage = KeyBuilder::new(Domain::Module)
                .toolchain_fingerprint("hm92-test-toolchain")
                .sdk_fingerprint("hm92-test-sdk")
                .arg(ArgToken::lit("declared"))
                .arg(ArgToken::lit(format!("@repo/{id}")))
                .build();
            Self {
                id: ActionId::new(id).expect("the id is non-empty"),
                key: ActionKey::of(&preimage),
                deps: deps
                    .iter()
                    .map(|dep| ActionId::new(*dep).expect("the dep id"))
                    .collect(),
                files: files
                    .iter()
                    .map(|file| PathToken::new(file).expect("the token is repo-relative"))
                    .collect(),
            }
        }
    }

    impl Action for DeclaredAction {
        fn id(&self) -> ActionId {
            self.id.clone()
        }

        fn kind(&self) -> ActionKind {
            ActionKind::custom("test-build")
        }

        fn key(&self) -> ActionKey {
            self.key.clone()
        }

        fn deps(&self) -> &[ActionId] {
            &self.deps
        }

        fn inputs(&self) -> Vec<ActionInput> {
            self.files.iter().cloned().map(ActionInput::File).collect()
        }

        fn outputs(&self) -> Vec<OutputSlot> {
            Vec::new()
        }

        fn run(&self, _ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
            Ok(ActionOutput {
                payload: b"declared".to_vec(),
            })
        }
    }

    /// The graph the pins walk:
    /// `sources` (S1.swift, S2.swift) -> `module_a` -> `link_app`;
    /// `sources` -> `module_b` -> `test_bundle` (S3.swift as a direct
    /// input of the bundle step).
    fn affected_graph() -> ActionGraph {
        let mut graph = ActionGraph::new();
        for action in [
            DeclaredAction::new("compile:S1", &[], &["Sources/App/S1.swift"]),
            DeclaredAction::new("compile:S2", &[], &["Sources/App/S2.swift"]),
            DeclaredAction::new(
                "module:a",
                &["compile:S1", "compile:S2"],
                &["Sources/App/S1.swift"],
            ),
            DeclaredAction::new("link:app", &["module:a"], &[]),
            DeclaredAction::new("module:b", &["compile:S2"], &[]),
            DeclaredAction::new(
                "bundle:test",
                &["module:a", "module:b"],
                &["Tests/Cart/S3.swift"],
            ),
        ] {
            graph
                .add(std::sync::Arc::new(action))
                .expect("the DAG validates");
        }
        graph
    }

    /// **A3** "--affected selects exactly the test targets whose
    /// transitive dependencies include changed files (graph test)." The
    /// graph test: `S1.swift` reaches `link_app` and `bundle:test`
    /// transitively; `S3.swift` is the bundle step's own declared input;
    /// `S2.swift` reaches everything; a changed file no test reads
    /// (a doc) selects nothing. One target, `CartTests`, declared over
    /// `bundle:test`.
    #[test]
    fn a3_t2_affected_selects_the_transitive_closure() {
        let graph = affected_graph();
        let targets = vec![
            AffectedTarget::new(
                "CartTests",
                vec![ActionId::new("bundle:test").expect("the id")],
            )
            .expect("the target validates"),
        ];

        // S1.swift: compile:S1 -> module:a -> {link:app, bundle:test}.
        let selected = select_affected(
            &graph,
            &[PathToken::new("Sources/App/S1.swift").expect("the token")],
            &targets,
        )
        .expect("the walk reads");
        assert_eq!(
            selected,
            vec!["CartTests"],
            "S1 is transitive to the target"
        );

        // A doc nobody reads: nothing is affected.
        let selected = select_affected(
            &graph,
            &[PathToken::new("docs/notes.md").expect("the token")],
            &targets,
        )
        .expect("the walk reads");
        assert!(selected.is_empty(), "an unread file affects no test");

        // The full set is selected when everything changed (union sanity
        // with the shard property's spirit: exact selection, no more, no
        // fewer).
        let selected = select_affected(
            &graph,
            &[
                PathToken::new("Sources/App/S1.swift").expect("the token"),
                PathToken::new("Sources/App/S2.swift").expect("the token"),
                PathToken::new("Tests/Cart/S3.swift").expect("the token"),
            ],
            &targets,
        )
        .expect("the walk reads");
        assert_eq!(selected, vec!["CartTests"]);
    }

    /// **A3** (graph test, multi-target half): two targets over
    /// different members — the one whose closure crosses the changed
    /// file selects, the other does not, even though it shares the
    /// graph. The output keeps the caller's declaration order.
    #[test]
    fn a3_t2_affected_selects_exactly_the_crossing_targets() {
        let graph = affected_graph();
        let targets = vec![
            AffectedTarget::new("AppTests", vec![ActionId::new("link:app").expect("the id")])
                .expect("the target validates"),
            AffectedTarget::new(
                "CartTests",
                vec![ActionId::new("bundle:test").expect("the id")],
            )
            .expect("the target validates"),
        ];
        // S2.swift feeds both module:a and module:b — both targets cross
        // it (link:app -> module:a -> compile:S2 and bundle:test ->
        // module:b -> compile:S2).
        let selected = select_affected(
            &graph,
            &[PathToken::new("Sources/App/S2.swift").expect("the token")],
            &targets,
        )
        .expect("the walk reads");
        assert_eq!(selected, vec!["AppTests", "CartTests"], "both cross S2");

        // S3.swift is the bundle step's own input — only CartTests.
        let selected = select_affected(
            &graph,
            &[PathToken::new("Tests/Cart/S3.swift").expect("the token")],
            &targets,
        )
        .expect("the walk reads");
        assert_eq!(selected, vec!["CartTests"], "only the bundle target");
    }

    /// The refusal: a target declaring an action the graph does not
    /// carry refuses typed before anything is selected (`HBR-1713`).
    #[test]
    fn a3_t1_unknown_action_refuses_typed() {
        let graph = affected_graph();
        let targets = vec![
            AffectedTarget::new(
                "GhostTests",
                vec![ActionId::new("bundle:ghost").expect("the id")],
            )
            .expect("the target validates"),
        ];
        let error = select_affected(
            &graph,
            &[PathToken::new("Sources/App/S1.swift").expect("the token")],
            &targets,
        )
        .expect_err("a ghost action refuses");
        assert_eq!(error.diagnostic().code().raw(), 1713, "HBR-1713");
        assert!(error.to_string().contains("bundle:ghost"));
    }
}
