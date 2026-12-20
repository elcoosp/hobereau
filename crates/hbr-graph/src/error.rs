//! The `hbr-graph` error type and its mapping into [`Diagnostic`]s
//! (`HBR-0201`…`HBR-0210`, docs/ARCHITECTURE.md A.10). Journal failures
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
    /// `HBR-0208`: a depfile is malformed or missing (HM-14 A4: parsing is
    /// total, malformed input is a diagnostic, never a panic).
    pub const DEPFILE_INVALID: u16 = 208;
    /// `HBR-0209`: a depfile path cannot be keyed (outside the worktree,
    /// SDK and toolchain roots).
    pub const DEPFILE_PATH: u16 = 209;
    /// `HBR-0210`: a discovered-input manifest operation failed.
    pub const MANIFEST_IO: u16 = 210;
    /// `HBR-0211`: persisted action-record state is corrupt or
    /// schema-mismatched and was discarded (HM-15 A4: never trusted).
    pub const STATE_INVALID: u16 = 211;
    /// `HBR-0212`: a persisted action-record state read or write failed
    /// (HM-15).
    pub const STATE_IO: u16 = 212;
    /// `HBR-0214`: a chaos fault was injected (HM-119).
    pub const SIM_FAULT: u16 = 214;
    /// `HBR-0215`: a chaos invariant was violated (HM-119).
    pub const SIM_INVARIANT: u16 = 215;
    /// `HBR-0216`: a chaos seed does not replay (HM-119).
    pub const SIM_REPLAY: u16 = 216;
    /// `HBR-0217`: a chaos schedule names an unknown action (HM-119).
    pub const SIM_SCHEDULE: u16 = 217;
    /// `HBR-0213`: an action's declared weight exceeds the resource pool's
    /// total capacity (HM-41: the scheduler refuses a build it could not
    /// finish instead of deadlocking the pool).
    pub const RESOURCE_OVERWEIGHT: u16 = 213;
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
    /// `HBR-0208`
    pub const DEPFILE_INVALID: &str = "check the tool's -MF output; a depfile must be \
                                       make-syntax with one or more `target: prerequisite` \
                                       rules, and an action that declares a depfile must \
                                       write it on every successful run";
    /// `HBR-0209`
    pub const DEPFILE_PATH: &str = "keep dependencies inside the worktree, SDK and \
                                    toolchain roots, and configure the SDK and toolchain \
                                    roots so absolute dependency paths can be keyed";
    /// `HBR-0210`
    pub const MANIFEST_IO: &str = "check cache directory permissions and free space; \
                                   discovered-input manifests are observational caches \
                                   and never invalidate a run";
    /// `HBR-0211`
    pub const STATE_INVALID: &str = "rely on the rebuild: the discarded state was never \
                                    trusted, the build continues from the cache and the \
                                    records are rewritten at the end of the run; if this \
                                    repeats, check the state file's writer";
    /// `HBR-0212`
    pub const STATE_IO: &str = "check the state directory permissions and free space; \
                               stale state only costs rebuild reasons, never correctness";
    /// `HBR-0213`
    pub const RESOURCE_OVERWEIGHT: &str = "raise the pool's cpu slots or memory budget, or \
                                          lower the action's declared weight; the scheduler \
                                          refuses to start a build it could not finish";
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
    /// A depfile is malformed or an action declared one but never wrote it
    /// (HM-14 A4: parsing is total — a diagnostic, never a panic).
    #[error("depfile is invalid: {detail}")]
    DepfileInvalid {
        /// What is wrong (missing rules, absent declared file) and which
        /// action id is involved.
        detail: String,
    },
    /// A depfile path cannot be keyed (HM-14): it is absolute outside the
    /// worktree, SDK and toolchain roots, or it escapes a root with `..`.
    #[error("depfile path is not keyable: {path}")]
    DepPathUnkeyable {
        /// The unkeyable path text.
        path: String,
    },
    /// A discovered-input manifest read or write failed (HM-14).
    #[error("discovered-input manifest io failed: {detail}")]
    ManifestIo {
        /// The failing operation and the underlying io error.
        detail: String,
    },
    /// The persisted action-record state (`.hobereau/state/graph.v1`,
    /// HM-15) is corrupt or schema-mismatched and was discarded (A4: never
    /// trusted, rebuilt from the cache instead).
    #[error("action-record state is invalid and was discarded: {detail}")]
    StateInvalid {
        /// What is wrong with the discarded frame.
        detail: String,
    },
    /// A persisted action-record state read or write failed (HM-15).
    #[error("action-record state io failed: {detail}")]
    StateIo {
        /// The failing operation and the underlying io error.
        detail: String,
    },
    /// An action's declared weight exceeds the resource pool's total
    /// capacity (HM-41): it could never start, so the run refuses before
    /// anything executes instead of deadlocking the pool.
    #[error("action weight exceeds the resource pool: {detail}")]
    ResourceOverweight {
        /// The action id and the weight versus the pool budgets.
        detail: String,
    },
    /// The HM-119 simulation machinery refused or detected something:
    /// an invalid fault schedule, an invariant violation, a seed that
    /// does not replay. The variant carries the sim error verbatim; the
    /// diagnostic mapping passes it through (the sim codes carry their
    /// own remediation text).
    #[error("{0}")]
    Sim(#[from] crate::sim::SimError),
}

impl GraphError {
    /// Maps this error into its registered [`Diagnostic`].
    ///
    /// Codes (append-only registry, `crates/hbr-diag/registry.toml`):
    /// `HBR-0201` invalid graph, `HBR-0202` cycle, `HBR-0205` output
    /// conflict, `HBR-0206` jobserver io, `HBR-0207` scratch io,
    /// `HBR-0208` depfile invalid, `HBR-0209` depfile path, `HBR-0210`
    /// manifest io, `HBR-0211` state invalid, `HBR-0212` state io.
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
            GraphError::DepfileInvalid { detail } => (
                codes::DEPFILE_INVALID,
                remediations::DEPFILE_INVALID,
                format!("depfile is invalid: {detail}"),
                vec![("detail", detail.clone())],
            ),
            GraphError::DepPathUnkeyable { path } => (
                codes::DEPFILE_PATH,
                remediations::DEPFILE_PATH,
                format!("depfile path is not keyable: {path}"),
                vec![("path", path.clone())],
            ),
            GraphError::ManifestIo { detail } => (
                codes::MANIFEST_IO,
                remediations::MANIFEST_IO,
                format!("discovered-input manifest io failed: {detail}"),
                vec![("detail", detail.clone())],
            ),
            GraphError::StateInvalid { detail } => (
                codes::STATE_INVALID,
                remediations::STATE_INVALID,
                format!("action-record state is invalid and was discarded: {detail}"),
                vec![("detail", detail.clone())],
            ),
            GraphError::StateIo { detail } => (
                codes::STATE_IO,
                remediations::STATE_IO,
                format!("action-record state io failed: {detail}"),
                vec![("detail", detail.clone())],
            ),
            GraphError::ResourceOverweight { detail } => (
                codes::RESOURCE_OVERWEIGHT,
                remediations::RESOURCE_OVERWEIGHT,
                format!("action weight exceeds the resource pool: {detail}"),
                vec![("detail", detail.clone())],
            ),
            // The sim codes map themselves (their remediation text is
            // the registry's); pass the diagnostic through untouched.
            GraphError::Sim(error) => {
                return error.diagnostic();
            }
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
        let cases: [(GraphError, &str); 11] = [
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
            (
                GraphError::DepfileInvalid {
                    detail: "no `target: dependencies` rule found".to_owned(),
                },
                "HBR-0208",
            ),
            (
                GraphError::DepPathUnkeyable {
                    path: "/etc/passwd".to_owned(),
                },
                "HBR-0209",
            ),
            (
                GraphError::ManifestIo {
                    detail: "cannot write <cache>/manifests/v1: EACCES".to_owned(),
                },
                "HBR-0210",
            ),
            (
                GraphError::StateInvalid {
                    detail: "checksum mismatch".to_owned(),
                },
                "HBR-0211",
            ),
            (
                GraphError::StateIo {
                    detail: "cannot write .hobereau/state/graph.v1: EACCES".to_owned(),
                },
                "HBR-0212",
            ),
            (
                GraphError::ResourceOverweight {
                    detail: "heavy declares 2000 MiB against a 1000 MiB pool".to_owned(),
                },
                "HBR-0213",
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
