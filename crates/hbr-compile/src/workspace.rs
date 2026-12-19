//! The workspace scan action (HM-42 slice 2): the scan of one target's
//! sources is an HM-41 dynamic expansion point. The action runs the real
//! `swift-frontend -frontend -scan-dependencies` invocation through the
//! §5.4 driver seam ([`ScanAction`]'s argv), and after it settles — on a
//! run OR a verified cache hit, the HM-41 contract — expands into the
//! module-table batch built from the scan graph ([`module_actions`]): the
//! batch enters the live graph through the scheduler's union-graph
//! validation and `Plan::absorb`.
//!
//! Expansion source: the batch is a deterministic function of the scan
//! graph. The run path expands from the freshly parsed scanner output
//! (interior state recorded by `run`); the cache-hit path — `run` is
//! never called — expands from the graph the action was constructed with,
//! which is the caller's parse of the same scan key's payload (sources,
//! flags and SDK fingerprint; HM-42 Scope: "scan cached by sources, flags
//! and SDK"). Both paths therefore derive the batch from the settled scan
//! state.

use std::sync::{Arc, Mutex};

use hbr_diag::Diagnostic;
use hbr_graph::{Action, ActionId, ActionKind, ActionOutput, ExecCtx};

use crate::actions::{CompileConfig, ScanAction};
use crate::error::CompileResult;
use crate::scan::ModuleScanGraph;

/// One module action of an expansion batch, carrying the workspace scan
/// as an explicit graph dependency (the batch derives from the scan's
/// settled payload, and the plan dump renders the edge).
struct ScanDependent {
    inner: crate::ModuleBuildAction,
    deps: Vec<ActionId>,
}

impl Action for ScanDependent {
    fn kind(&self) -> ActionKind {
        self.inner.kind()
    }

    fn id(&self) -> ActionId {
        self.inner.id()
    }

    fn key(&self) -> hbr_cas::ActionKey {
        self.inner.key()
    }

    fn deps(&self) -> &[ActionId] {
        &self.deps
    }

    fn run(&self, ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        self.inner.run(ctx)
    }
}

/// The HM-41 expansion point for one target's workspace scan (HM-42):
/// runs the scanner over the target's sources and expands into the
/// explicit-module build batch after it settles.
pub struct WorkspaceScanAction {
    scan: ScanAction,
    config: CompileConfig,
    /// The graph the freshly executed scan produced (run path).
    fresh: Mutex<Option<ModuleScanGraph>>,
    /// The graph the action was constructed with (cache-hit path).
    fallback: ModuleScanGraph,
}

impl WorkspaceScanAction {
    /// Builds the workspace scan action for one target: the scan key
    /// covers the source digests, the scan flags and the SDK identity
    /// (the scan-cache policy), and `graph` is the scan graph the batch
    /// expands from on the cache-hit path.
    ///
    /// # Errors
    ///
    /// [`CompileError::SourceUnreadable`](crate::CompileError) /
    /// [`CompileError::KeyInvalid`](crate::CompileError) as
    /// [`scan_action`](crate::scan_action).
    pub fn new(
        config: &CompileConfig,
        module_name: &str,
        sources: &[&str],
        flags: &[String],
        graph: ModuleScanGraph,
    ) -> CompileResult<Self> {
        let scan = crate::scan_action(config, module_name, sources, flags)?;
        Ok(Self {
            scan,
            config: config.clone(),
            fresh: Mutex::new(None),
            fallback: graph,
        })
    }

    /// The scan action the expansion point wraps (argv inspection).
    #[must_use]
    pub fn scan(&self) -> &ScanAction {
        &self.scan
    }
}

impl Action for WorkspaceScanAction {
    fn kind(&self) -> ActionKind {
        self.scan.kind()
    }

    fn id(&self) -> ActionId {
        self.scan.id()
    }

    fn key(&self) -> hbr_cas::ActionKey {
        self.scan.key()
    }

    fn deps(&self) -> &[ActionId] {
        self.scan.deps()
    }

    /// HM-41: the workspace scan is a declared expansion point.
    fn may_expand(&self) -> bool {
        true
    }

    /// Runs the scanner through the driver seam and records the freshly
    /// parsed graph for [`Action::expand`]; the CAS payload is the
    /// canonical re-serialization of the settled scan.
    fn run(&self, ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        let graph = self.scan.scan(ctx)?;
        *self
            .fresh
            .lock()
            .expect("the scan state lock is never poisoned across a panic") = Some(graph.clone());
        Ok(ActionOutput {
            payload: graph.to_payload().into_bytes(),
        })
    }

    /// HM-41 A1: the batch derives from the settled scan — the freshly
    /// parsed graph on the run path, the construction graph on the
    /// cache-hit path — through [`module_actions`](crate::module_actions)
    /// (the merge, the topological schedule and the A3 sharing included).
    /// Every batch action depends on this scan.
    fn expand(&self, ctx: &ExecCtx) -> Vec<Arc<dyn Action>> {
        let graph = self
            .fresh
            .lock()
            .expect("the scan state lock is never poisoned across a panic")
            .take()
            .unwrap_or_else(|| self.fallback.clone());
        let actions = match crate::module_actions(&self.config, &[&graph]) {
            Ok(actions) => actions,
            // A batch that refuses (cycle, conflict, uncovered external)
            // fails the expansion point: HM-41 keeps the dependents
            // unstarted and the run is never silently partial — the
            // refusal surfaces through the observability sink.
            Err(error) => {
                self.report_expansion_failure(ctx, &error.diagnostic());
                return Vec::new();
            }
        };
        let scan_id = self.scan.id();
        actions
            .into_iter()
            .map(|inner| {
                let mut deps = vec![scan_id.clone()];
                deps.extend(inner.deps().iter().cloned());
                Arc::new(ScanDependent { inner, deps }) as Arc<dyn Action>
            })
            .collect()
    }
}

impl WorkspaceScanAction {
    /// Emits the refusal diagnostic through the observability sink (the
    /// journal), then returns the empty batch.
    fn report_expansion_failure(&self, ctx: &ExecCtx, diagnostic: &Diagnostic) {
        ctx.sink.emit(hbr_events::Event::Diagnostic {
            action_id: self.scan.id().as_str().to_owned(),
            code: diagnostic.code().to_string(),
            message: diagnostic.message().to_owned(),
        });
    }
}
