//! The [`ToolDriver`] trait — the single seam every crate drives external
//! processes through (docs/ARCHITECTURE.md §5.4, ADR-0001).

use hbr_diag::Diagnostic;

use crate::request::ToolRequest;
use crate::response::ToolResponse;

/// The shared-reference adapter: any driver is usable through a shared
/// reference (the pin suites build a flow over one driver object they
/// also assert on). The impl lives in the trait's own crate (hbr-exec),
/// which keeps the orphan rule satisfied for every downstream crate.
impl<T: ToolDriver> ToolDriver for &T {
    fn run(&self, req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
        T::run(self, req)
    }
}

/// The single seam every crate drives tools through (§5.4). No crate may
/// call `std::process::Command` directly; the only sanctioned spawn site in
/// the workspace is the [`RealDriver`](crate::RealDriver) inside
/// `crates/hbr-exec/src`, and the repository test
/// `crates/hbr-exec/tests/repo_spawn_seam.rs` fails on any other site.
///
/// The trait is synchronous: the scheduler (HM-13) parallelizes by running
/// drivers on its worker pool, not by adding an async dimension here.
pub trait ToolDriver: Send + Sync {
    /// Runs one tool invocation.
    ///
    /// # Errors
    ///
    /// A [`Diagnostic`] with a registered HBR code: `HBR-1006` when the
    /// tool could not be spawned, `HBR-1007` when the run exceeded its
    /// timeout (the whole process group is killed first), `HBR-1011` when
    /// the request itself is invalid. Implementations may surface their
    /// own registered codes (the scripted fake emits `HBR-0301` for an
    /// unmatched argv).
    fn run(&self, req: &ToolRequest) -> Result<ToolResponse, Diagnostic>;
}
