//! The [`ActionGraph`]: a validated DAG of [`Action`]s with topological
//! waves (docs/ARCHITECTURE.md A.6).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::action::{Action, ActionId};
use crate::error::GraphError;

/// A validated, acyclic collection of actions. The graph is the planning
/// unit: it checks duplicate ids, unknown deps, output-path conflicts and
/// cycles up front, and exposes the topological [`ActionGraph::waves`] the
/// scheduler executes (HM-12).
#[derive(Default)]
pub struct ActionGraph {
    actions: Vec<Arc<dyn Action>>,
    index: BTreeMap<ActionId, usize>,
}

impl ActionGraph {
    /// Creates an empty graph.
    #[must_use]
    pub const fn new() -> Self {
        ActionGraph {
            actions: Vec::new(),
            index: BTreeMap::new(),
        }
    }

    /// Adds an action. Ids must be unique.
    ///
    /// # Errors
    ///
    /// [`GraphError::InvalidGraph`] (`HBR-0201`) when an action with the
    /// same id was already added.
    pub fn add(&mut self, action: Arc<dyn Action>) -> Result<(), GraphError> {
        let id = action.id();
        if self.index.contains_key(&id) {
            return Err(GraphError::InvalidGraph {
                detail: format!("duplicate action id {id}"),
            });
        }
        self.index.insert(id, self.actions.len());
        self.actions.push(action);
        Ok(())
    }

    /// The actions in insertion order.
    #[must_use]
    pub fn actions(&self) -> &[Arc<dyn Action>] {
        &self.actions
    }

    /// The number of actions.
    #[must_use]
    pub fn len(&self) -> usize {
        self.actions.len()
    }

    /// The sorted ids of the actions that declare a dynamic expansion
    /// (HM-41 A2: the "dynamic expansion points" the `plan --dry-run` dump
    /// lists and `resolve_dynamic` runs). Validation is not re-run here;
    /// the callers validate through the normal paths.
    #[must_use]
    pub fn expansion_points(&self) -> Vec<ActionId> {
        let mut points: Vec<ActionId> = self
            .actions
            .iter()
            .filter(|action| action.may_expand())
            .map(|action| action.id())
            .collect();
        points.sort();
        points
    }

    /// `true` when the graph has no actions.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.actions.is_empty()
    }

    /// The action with the given id.
    #[must_use]
    pub fn get(&self, id: &ActionId) -> Option<&Arc<dyn Action>> {
        self.index.get(id).map(|&index| &self.actions[index])
    }

    /// Validates the DAG invariants: every dep references an added action,
    /// declared output paths are unique across the graph (HM-12 A3), and
    /// the edges are acyclic (HM-12 A2).
    ///
    /// # Errors
    ///
    /// [`GraphError::InvalidGraph`] (`HBR-0201`) for unknown deps;
    /// [`GraphError::OutputConflict`] (`HBR-0205`) for two actions
    /// declaring the same output path; [`GraphError::Cycle`] (`HBR-0202`)
    /// for a dependency cycle, naming the cycle path in edge order.
    ///
    /// # Panics
    ///
    /// Panics only on the internal `.expect("dependents reference known
    /// ids")` bookkeeping invariant, which is unreachable by construction:
    /// the dependents map is built from the same action set being updated.
    pub fn validate(&self) -> Result<(), GraphError> {
        for action in &self.actions {
            for dep in action.deps() {
                if !self.index.contains_key(dep) {
                    return Err(GraphError::InvalidGraph {
                        detail: format!(
                            "{} depends on {}, which was never added",
                            action.id(),
                            dep
                        ),
                    });
                }
            }
        }
        self.validate_outputs()?;
        self.validate_acyclic()
    }

    /// HM-12 A3: two actions declaring the same output path conflict —
    /// one artifact must have exactly one producer.
    fn validate_outputs(&self) -> Result<(), GraphError> {
        let mut owners: BTreeMap<String, ActionId> = BTreeMap::new();
        for action in &self.actions {
            for slot in action.outputs() {
                let path = slot.path_str().to_owned();
                match owners.get(&path) {
                    Some(first) => {
                        return Err(GraphError::OutputConflict {
                            detail: format!("{path} ({first}, {})", action.id()),
                        });
                    }
                    None => {
                        owners.insert(path, action.id());
                    }
                }
            }
        }
        Ok(())
    }

    /// HM-12 A2: Kahn's algorithm finds the leftover (cyclic) nodes; a
    /// deterministic walk then names the cycle path in edge order, back to
    /// its starting action.
    fn validate_acyclic(&self) -> Result<(), GraphError> {
        let mut indegree: BTreeMap<ActionId, usize> = self
            .actions
            .iter()
            .map(|action| (action.id(), action.deps().len()))
            .collect();
        let mut dependents: BTreeMap<&ActionId, Vec<ActionId>> = BTreeMap::new();
        for action in &self.actions {
            for dep in action.deps() {
                dependents.entry(dep).or_default().push(action.id());
            }
        }
        let mut ready: BTreeSet<ActionId> = indegree
            .iter()
            .filter(|(_, count)| **count == 0)
            .map(|(id, _)| id.clone())
            .collect();
        while let Some(id) = ready.pop_first() {
            for dependent in dependents.get(&id).into_iter().flatten() {
                let count = indegree
                    .get_mut(dependent)
                    .expect("dependents reference known ids");
                *count -= 1;
                if *count == 0 {
                    ready.insert(dependent.clone());
                }
            }
        }
        let leftover: BTreeSet<ActionId> = indegree
            .iter()
            .filter(|(_, count)| **count > 0)
            .map(|(id, _)| id.clone())
            .collect();
        if leftover.is_empty() {
            return Ok(());
        }
        Err(GraphError::Cycle {
            cycle: self.cycle_path(&leftover),
        })
    }

    /// Names one cycle in edge order, back to its starting action: a
    /// deterministic walk that always takes the smallest leftover
    /// dependency, closing the loop at the first revisited node (HM-12
    /// A2). Every leftover action has at least one dependency inside the
    /// leftover set — its indegree never reached zero — so the walk always
    /// terminates on a revisit.
    fn cycle_path(&self, leftover: &BTreeSet<ActionId>) -> String {
        let start = leftover
            .iter()
            .next()
            .expect("leftover is non-empty")
            .clone();
        let mut path: Vec<ActionId> = vec![start.clone()];
        let mut seen: BTreeMap<ActionId, usize> = BTreeMap::from_iter([(start.clone(), 0)]);
        let mut current = start;
        loop {
            let next = self
                .get(&current)
                .expect("leftover ids were added to the graph")
                .deps()
                .iter()
                .filter(|dep| leftover.contains(*dep))
                .min()
                .cloned()
                .expect("a leftover action always has a leftover dependency");
            if let Some(&position) = seen.get(&next) {
                let mut cycle: Vec<String> =
                    path[position..].iter().map(ToString::to_string).collect();
                cycle.push(next.to_string());
                return cycle.join(" -> ");
            }
            seen.insert(next.clone(), path.len());
            path.push(next.clone());
            current = next;
        }
    }

    /// Topological waves: every action appears exactly once, in the wave
    /// after all of its deps; within a wave, ids are sorted, so the wave
    /// sequence is fully deterministic.
    ///
    /// # Errors
    ///
    /// [`GraphError::InvalidGraph`] (`HBR-0201`) / [`GraphError::Cycle`]
    /// (`HBR-0202`) per [`ActionGraph::validate`].
    pub fn waves(&self) -> Result<Vec<Vec<ActionId>>, GraphError> {
        self.validate()?;
        let mut remaining_deps: BTreeMap<ActionId, BTreeSet<ActionId>> = self
            .actions
            .iter()
            .map(|action| (action.id(), action.deps().iter().cloned().collect()))
            .collect();
        let mut waves = Vec::new();
        while !remaining_deps.is_empty() {
            let ready: Vec<ActionId> = remaining_deps
                .iter()
                .filter(|(_, deps)| deps.is_empty())
                .map(|(id, _)| id.clone())
                .collect();
            for id in &ready {
                remaining_deps.remove(id);
            }
            for deps in remaining_deps.values_mut() {
                for id in &ready {
                    deps.remove(id);
                }
            }
            waves.push(ready);
        }
        Ok(waves)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_graph_validates_and_waves_to_nothing() {
        let graph = ActionGraph::new();
        graph.validate().expect("empty graph is a valid DAG");
        assert!(
            matches!(graph.waves().expect("no waves").as_slice(), []),
            "an empty graph waves to nothing"
        );
        assert_eq!(graph.len(), 0);
    }
}
