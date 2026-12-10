//! Deterministic link-input ordering (HM-49 A1): the canonical
//! topological order of the declared object/archive inputs with a stable
//! content tie-break, so permuting the declaration order of independent
//! deps changes neither the synthesized argv nor the A.6
//! [`link_key`](crate::link_key) — and declared dependency edges still
//! place every dependency after its dependent (the single-pass
//! static-archive resolution order: an archive pulls members for the
//! undefined symbols earlier argv elements left behind).

use std::collections::BTreeSet;

use crate::error::{LinkError, LinkResult};
use crate::request::{LinkInput, LinkRequest};

/// One declared dependency edge between two link inputs (indices into
/// the declaration list): `declarations[dependent]` requires symbols
/// from `declarations[dependency]`, so the dependency must link after
/// the dependent. Indices refer to the declaration order the caller
/// passes — the canonical order is computed over them, never mutated
/// into them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinkOrderEdge {
    /// The index of the input that requires the other.
    pub dependent: usize,
    /// The index of the input it requires.
    pub dependency: usize,
}

/// The stable tie-break key: (repo-relative token path, digest). Both
/// halves are content-derived, so the canonical order carries no
/// wall-clock, iteration-order or host dependence (§6.3, C.3).
fn tie_break(input: &LinkInput, index: usize) -> (String, String, usize) {
    (
        input.token.as_path().display().to_string(),
        input.digest.clone(),
        index,
    )
}

/// Orders the declared inputs (HM-49 A1): Kahn's algorithm over the
/// declared edges with the ready frontier held in a
/// [`BTreeSet`](std::collections::BTreeSet) of tie-break keys — every
/// dependency lands after its dependent, and among the inputs free to
/// move the lexicographically smallest (token, digest) goes first. The
/// result is the unique canonical order: independent inputs come out in
/// tie-break order no matter how they were declared, so permuting
/// declarations changes neither argv nor key.
///
/// # Errors
///
/// [`LinkError::LinkOrderInvalid`] (`HBR-0724`) when an edge names an
/// index outside the declaration list; [`LinkError::LinkOrderCycle`]
/// (`HBR-0723`) when the edges form a cycle (or a self-edge) — a
/// single-pass link cannot resolve one, so it is refused with the
/// remaining inputs named, never silently ordered arbitrarily.
pub fn canonical_input_order(
    declarations: &[LinkInput],
    edges: &[LinkOrderEdge],
) -> LinkResult<Vec<LinkInput>> {
    for edge in edges {
        if edge.dependent >= declarations.len() || edge.dependency >= declarations.len() {
            return Err(LinkError::LinkOrderInvalid {
                detail: format!(
                    "the order edge ({}, {}) names an index outside the {} declared link inputs",
                    edge.dependent,
                    edge.dependency,
                    declarations.len()
                ),
            });
        }
    }
    // Kahn's algorithm in the dependent-before-dependency direction: an
    // input waits until every input declared to require it has been
    // placed.
    let mut waiters: Vec<Vec<usize>> = vec![Vec::new(); declarations.len()];
    let mut unplaced_requirements: Vec<usize> = vec![0; declarations.len()];
    for edge in edges {
        waiters[edge.dependent].push(edge.dependency);
        unplaced_requirements[edge.dependency] += 1;
    }
    let mut ready: BTreeSet<(String, String, usize)> = BTreeSet::new();
    for (index, count) in unplaced_requirements.iter().enumerate() {
        if *count == 0 {
            ready.insert(tie_break(&declarations[index], index));
        }
    }
    let mut ordered: Vec<LinkInput> = Vec::with_capacity(declarations.len());
    let mut placed: Vec<bool> = vec![false; declarations.len()];
    while let Some((_, _, index)) = ready.pop_first() {
        placed[index] = true;
        ordered.push(declarations[index].clone());
        for &successor in &waiters[index] {
            unplaced_requirements[successor] -= 1;
            if unplaced_requirements[successor] == 0 {
                ready.insert(tie_break(&declarations[successor], successor));
            }
        }
    }
    if ordered.len() != declarations.len() {
        let stuck: Vec<String> = declarations
            .iter()
            .enumerate()
            .filter(|(index, _)| !placed[*index])
            .map(|(index, input)| {
                format!("{} (declaration {index})", input.token.as_path().display())
            })
            .collect();
        return Err(LinkError::LinkOrderCycle {
            detail: format!(
                "the declared link-input dependencies form a cycle trapping {}",
                stuck.join(", ")
            ),
        });
    }
    Ok(ordered)
}

impl LinkRequest {
    /// Re-orders `inputs` into the canonical HM-49 A1 order over `edges`
    /// (indices into the current inputs), the real seam the pin asserts:
    /// two requests built from permuted declarations of the same deps
    /// canonicalize into the same request, so
    /// [`build_ld64_argv`](crate::build_ld64_argv) and
    /// [`link_key`](crate::link_key) agree on both.
    ///
    /// # Errors
    ///
    /// The [`canonical_input_order`] refusals (`HBR-0723`/`HBR-0724`).
    pub fn with_canonical_input_order(mut self, edges: &[LinkOrderEdge]) -> LinkResult<Self> {
        self.inputs = canonical_input_order(&self.inputs, edges)?;
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hbr_fs::PathToken;

    fn input(rel: &str, index: usize) -> LinkInput {
        LinkInput {
            token: PathToken::new(rel).expect("valid token"),
            digest: format!("{index:064}"),
        }
    }

    #[test]
    fn an_empty_declaration_list_orders_to_empty() {
        assert_eq!(canonical_input_order(&[], &[]).expect("orders"), Vec::new());
    }

    #[test]
    fn a_self_edge_is_a_cycle_refusal() {
        let declarations = vec![input("a.o", 0), input("b.o", 1)];
        let edges = [LinkOrderEdge {
            dependent: 1,
            dependency: 1,
        }];
        let error = canonical_input_order(&declarations, &edges).expect_err("self-edge");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0723");
    }

    #[test]
    fn an_out_of_range_edge_is_the_invalid_order_refusal() {
        let declarations = vec![input("a.o", 0)];
        let edges = [LinkOrderEdge {
            dependent: 0,
            dependency: 7,
        }];
        let error = canonical_input_order(&declarations, &edges).expect_err("out of range");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0724");
    }

    #[test]
    fn duplicate_declarations_stay_distinguishable_and_ordered() {
        // Two identical (token, digest) declarations: the tie-break key
        // carries the declaration index for uniqueness, the token order
        // still decides.
        let declarations = vec![input("same.a", 3), input("same.a", 3), input("z.a", 4)];
        let ordered = canonical_input_order(&declarations, &[]).expect("orders");
        let tokens: Vec<String> = ordered
            .iter()
            .map(|i| i.token.as_path().display().to_string())
            .collect();
        assert_eq!(tokens, vec!["same.a", "same.a", "z.a"]);
    }
}
