//! The [`ActionGraph`]: a validated DAG of [`Action`]s with topological
//! waves (docs/ARCHITECTURE.md §5.3).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::action::{Action, ActionId};
use crate::error::GraphError;

/// A validated, acyclic collection of actions. The graph is the planning
/// unit: it checks duplicate ids, unknown deps and cycles up front, and
/// exposes the topological [`ActionGraph::waves`] the scheduler executes.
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
    /// and the edges are acyclic.
    ///
    /// # Errors
    ///
    /// [`GraphError::InvalidGraph`] (`HBR-0201`) for unknown deps;
    /// [`GraphError::Cycle`] (`HBR-0202`) for a dependency cycle, listing
    /// the actions involved.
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
        // Kahn's algorithm; leftovers sit on cycles.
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
        let leftover: Vec<&ActionId> = indegree
            .iter()
            .filter(|(_, count)| **count > 0)
            .map(|(id, _)| id)
            .collect();
        if leftover.is_empty() {
            Ok(())
        } else {
            Err(GraphError::Cycle {
                cycle: leftover
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", "),
            })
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
        assert_eq!(graph.len(), 0);
    }
}
