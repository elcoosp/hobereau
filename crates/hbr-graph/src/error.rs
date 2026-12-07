//! The `hbr-graph` error type and its mapping into [`Diagnostic`]s
//! (`HBR-0201`…`HBR-0207`, docs/ARCHITECTURE.md A.10). Journal failures
//! are not graph errors: the journal lives in `hbr-events` (ADR-0007) and
//! reports its own `HBR-1102` diagnostics.

use hbr_diag::{Code, Diagnostic};

/// The diagnostic codes for this crate, per the append-only registry.
pub(crate) mod codes {
    /// `HBR-0201`: action graph is invalid.
    pub const INVALID_GRAPH: u16 = 201;
    /// `HBR-0202`: action graph has a dependency cycle.
    pub const CYCLE: u16 = 202;
    /// `HBR-0205`: two actions declare the same output.
    pub const OUTPUT_CONFLICT: u16 = 205;
    /// `HBR-0204`: an action panicked inside the scheduler.
    pub const ACTION_PANIC: u16 = 204;
    /// `HBR-0206`: a jobserver token-pipe operation failed.
    pub const JOBSERVER_IO: u16 = 206;
    /// `HBR-0207`: a build-scratch directory operation failed.
    pub const SCRATCH_IO: u16 = 207;
}

/// Remediation hints for the registry codes this crate emits, kept in
/// registry order.
mod remediations {
    /// `HBR-0201`
    pub const INVALID_GRAPH: &str =
        "check for duplicate action ids and references to actions that were never added";
    /// `HBR-0202`
    pub const CYCLE: &str =
        "break the cycle between the listed actions; the scheduler requires a DAG";
    /// `HBR-0205`
    pub const OUTPUT_CONFLICT: &str = "give every declared output a unique path; a shared \
                                      artifact must be produced by one action and consumed \
                                      through an output-slot input";
    /// `HBR-0206`
    pub const JOBSERVER_IO: &str = "check the scratch directory permissions and free space; \
                                    the scheduler falls back to its own jobs bound without a \
                                    jobserver";
    /// `HBR-0207`
    pub const SCRATCH_IO: &str =
        "check cache directory permissions and free space for the build scratch root";
}

/// Errors raised by `hbr-graph` operations. Every variant maps to a
/// registered HBR code via [`GraphError::diagnostic`] (A.10 convention).
/// Action failures are not `GraphError`s: they surface as the action's own
/// [`Diagnostic`], journalled by the scheduler.
#[derive(Debug, thiserror::Error)]
pub enum GraphError {
    /// The action graph violates a DAG invariant: a duplicate action id, an
    /// empty id, a dependency on an action that was never added, or an
    /// output path that is not a repo-relative token.
    #[error("action graph is invalid: {detail}")]
    InvalidGraph {
        /// What is wrong and which action id is involved.
        detail: String,
    },
    /// The dependency edges form a cycle; the scheduler requires a DAG.
    /// The message names the cycle path in edge order, back to its start.
    #[error("action graph has a dependency cycle: {cycle}")]
    Cycle {
        /// The cycle path, e.g. `a -> b -> a`.
        cycle: String,
    },
    /// Two actions declare the same output path (HM-12 A3).
    #[error("two actions declare the same output: {detail}")]
    OutputConflict {
        /// The output path token and the two conflicting action ids.
        detail: String,
    },
    /// A jobserver token-pipe operation failed (HM-13): the FIFO could
    /// not be created, opened, read or written.
    #[error("jobserver token pipe failed: {detail}")]
    Jobserver {
        /// The failing operation and the underlying io error.
        detail: String,
    },
    /// The per-build scratch directory (`<cache>/tmp/<build-id>`, A.11)
    /// could not be created (HM-13).
    #[error("scratch directory io failed: {detail}")]
    Scratch {
        /// The failing operation and the underlying io error.
        detail: String,
    },
}

impl GraphError {
    /// Maps this error into its registered [`Diagnostic`].
    ///
    /// Codes (append-only registry, `crates/hbr-diag/registry.toml`):
    /// `HBR-0201` invalid graph, `HBR-0202` cycle, `HBR-0205` output
    /// conflict, `HBR-0206` jobserver io.
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let (code, remediation, message, context) = match self {
            GraphError::InvalidGraph { detail } => (
                codes::INVALID_GRAPH,
                remediations::INVALID_GRAPH,
                format!("action graph is invalid: {detail}"),
                vec![("detail", detail.clone())],
            ),
            GraphError::Cycle { cycle } => (
                codes::CYCLE,
                remediations::CYCLE,
                format!("action graph has a dependency cycle: {cycle}"),
                vec![("cycle", cycle.clone())],
            ),
            GraphError::OutputConflict { detail } => (
                codes::OUTPUT_CONFLICT,
                remediations::OUTPUT_CONFLICT,
                format!("two actions declare the same output: {detail}"),
                vec![("detail", detail.clone())],
            ),
            GraphError::Jobserver { detail } => (
                codes::JOBSERVER_IO,
                remediations::JOBSERVER_IO,
                format!("jobserver token pipe failed: {detail}"),
                vec![("detail", detail.clone())],
            ),
            GraphError::Scratch { detail } => (
                codes::SCRATCH_IO,
                remediations::SCRATCH_IO,
                format!("scratch directory io failed: {detail}"),
                vec![("detail", detail.clone())],
            ),
        };
        let mut diagnostic = Diagnostic::new(Code::new(code), message, remediation)
            .with_context("origin", "hbr-graph");
        for (key, value) in context {
            diagnostic = diagnostic.with_context(key, value);
        }
        diagnostic
    }
}

/// Convenience alias for `hbr-graph` results.
pub type GraphResult<T> = Result<T, GraphError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_variant_maps_to_its_registered_code() {
        let cases: [(GraphError, &str); 5] = [
            (
                GraphError::InvalidGraph {
                    detail: "duplicate action id a".to_owned(),
                },
                "HBR-0201",
            ),
            (
                GraphError::Cycle {
                    cycle: "a -> b -> a".to_owned(),
                },
                "HBR-0202",
            ),
            (
                GraphError::OutputConflict {
                    detail: "@repo/build/out.o (a, b)".to_owned(),
                },
                "HBR-0205",
            ),
            (
                GraphError::Jobserver {
                    detail: "cannot create <scratch>/jobserver.fifo: EACCES".to_owned(),
                },
                "HBR-0206",
            ),
            (
                GraphError::Scratch {
                    detail: "cannot create <cache>/tmp/b1: EACCES".to_owned(),
                },
                "HBR-0207",
            ),
        ];
        for (error, code) in cases {
            assert_eq!(error.diagnostic().code().to_string(), code);
            assert_ne!(error.diagnostic().remediation(), "");
            assert_eq!(
                error
                    .diagnostic()
                    .context()
                    .get("origin")
                    .map(String::as_str),
                Some("hbr-graph")
            );
        }
    }
}
