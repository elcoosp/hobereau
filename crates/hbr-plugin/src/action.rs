//! The graph face of a plugin action (HM-112 A2: "Plugin-defined actions
//! participate in the graph with keys from declared inputs and the
//! plugin digest; outputs are cached").
//!
//! [`GraphPluginAction`] implements the real [`hbr_graph::Action`] trait:
//! the content key is the [`hbr_cas::Domain::Plugin`] preimage over the
//! plugin's pinned digest (the toolchain fingerprint slot), the protocol
//! version and the action name, plus every declared input's digest — so
//! an input edit or a plugin re-pin moves the key. `run` drives the host
//! handshake + perform through the [`hbr_exec::ToolDriver`] in the
//! [`hbr_graph::ExecCtx`], materializes the declared outputs into the
//! worktree and returns the perform result as the cached payload. A
//! cache hit never calls `run` — the invocation-counter pin.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_cas::{ActionKey, Domain, KeyBuilder};
use hbr_diag::Diagnostic;
use hbr_exec::ToolDriver;
use hbr_fs::{Digest, PathToken};
use hbr_graph::{Action, ActionId, ActionInput, ActionKind, ExecCtx, OutputSlot};

use crate::error::{PluginError, PluginResult};
use crate::host::{PerformOutcome, PluginHost};
use crate::manifest::{PluginActionSpec, PluginDeclaration};

/// One plugin-defined action as a first-class DAG node.
#[derive(Clone, Debug)]
pub struct GraphPluginAction {
    host: PluginHost,
    action: PluginActionSpec,
    root: PathBuf,
    id: ActionId,
    inputs: Vec<(PathToken, Digest)>,
    outputs: Vec<OutputSlot>,
    key: ActionKey,
}

impl GraphPluginAction {
    /// Builds the graph action for `declaration.actions` entry `action`
    /// under `root` (the worktree the declared paths resolve under).
    /// The declared input digests hash here — the key carries real
    /// content digests, so a missing input refuses before any schedule
    /// (`HBR-2210`).
    ///
    /// # Errors
    ///
    /// [`PluginError::CapabilityUngranted`] (`HBR-2204`) when the action
    /// needs a capability the declaration does not grant,
    /// [`PluginError::ManifestInvalid`] for a non-hermetic declared
    /// path, [`PluginError::InputUnreadable`] (`HBR-2210`) for an input
    /// that does not exist.
    pub fn new(
        declaration: PluginDeclaration,
        action: PluginActionSpec,
        root: &Path,
    ) -> PluginResult<Self> {
        let host = PluginHost::new(declaration, root)?;
        host.check_capability(&action)?;

        let id =
            ActionId::new(format!("plugin:{}:{}", host.name(), action.name)).map_err(|_| {
                PluginError::ManifestInvalid {
                    detail: format!(
                        "action {:?} of plugin {:?} renders an empty action id",
                        action.name,
                        host.name()
                    ),
                }
            })?;

        let mut inputs = Vec::with_capacity(action.inputs.len());
        for input in &action.inputs {
            let token = PathToken::new(input).map_err(|error| PluginError::ManifestInvalid {
                detail: format!(
                    "declared input {input:?} of plugin {:?} is not a repo-relative token: {error}",
                    host.name()
                ),
            })?;
            let digest = Digest::of_file(&root.join(input)).map_err(|error| {
                PluginError::InputUnreadable {
                    path: input.clone(),
                    plugin: host.name().to_owned(),
                    detail: error.to_string(),
                }
            })?;
            inputs.push((token, digest));
        }

        let mut outputs = Vec::with_capacity(action.outputs.len());
        for (index, output) in action.outputs.iter().enumerate() {
            let slot = OutputSlot::new(u32::try_from(index).map_err(|_| PluginError::ManifestInvalid {
                detail: "more than u32::MAX declared outputs is not a graph".to_owned(),
            })?, output).map_err(|error| PluginError::ManifestInvalid {
                detail: format!(
                    "declared output {output:?} of plugin {:?} is not a repo-relative token: {error}",
                    host.name()
                ),
            })?;
            outputs.push(slot);
        }

        let key = Self::content_key(&host, &action, &inputs);

        Ok(GraphPluginAction {
            host,
            action,
            root: root.to_path_buf(),
            id,
            inputs,
            outputs,
            key,
        })
    }

    /// The `Domain::Plugin` preimage behind the content key (HM-112 A2:
    /// "keys from declared inputs and the plugin digest"). The pinned
    /// digest rides the toolchain-fingerprint slot, the protocol version
    /// and the action name ride settings, every declared input rides its
    /// digest.
    fn content_key(
        host: &PluginHost,
        action: &PluginActionSpec,
        inputs: &[(PathToken, Digest)],
    ) -> ActionKey {
        let declaration = host.declaration();
        let mut builder = KeyBuilder::new(Domain::Plugin)
            .toolchain_fingerprint(declaration.digest.clone())
            .setting(
                "plugin.protocol",
                crate::protocol::PROTOCOL_VERSION.to_string(),
            )
            .setting("plugin.action", action.name.clone())
            .setting("plugin.capability", action.capability.as_str());
        for (token, digest) in inputs {
            builder = builder.input(token.clone(), *digest);
        }
        builder.build().key()
    }

    /// The action's sandbox policy (HM-52 posture: declared reads are
    /// the inputs plus the plugin binary, writes exactly the declared
    /// outputs, network denied).
    ///
    /// # Errors
    ///
    /// [`PluginError::ManifestInvalid`] when a declared path is not
    /// hermetic.
    pub fn sandbox_policy(&self) -> PluginResult<hbr_trust::SandboxPolicy> {
        self.host.sandbox_policy(&self.action)
    }

    /// The action spec the node wraps.
    #[must_use]
    pub fn action(&self) -> &PluginActionSpec {
        &self.action
    }

    /// The declaration the node drives.
    #[must_use]
    pub fn declaration(&self) -> &PluginDeclaration {
        self.host.declaration()
    }

    /// Writes the performed outputs into the worktree (declared paths
    /// only — the host materializes, the plugin never writes undeclared
    /// paths).
    fn materialize_outputs(&self, outcome: &PerformOutcome) -> PluginResult<()> {
        for output in &outcome.outputs {
            let path = self.root.join(&output.path);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|error| PluginError::RunFailed {
                    plugin: self.host.name().to_owned(),
                    exit: -1,
                    detail: format!(
                        "the declared output dir {} is unwritable: {error}",
                        output.path
                    ),
                })?;
            }
            hbr_fs::write_atomic(&path, &output.content).map_err(|error| {
                PluginError::RunFailed {
                    plugin: self.host.name().to_owned(),
                    exit: -1,
                    detail: format!("the declared output {} is unwritable: {error}", output.path),
                }
            })?;
        }
        Ok(())
    }
}

impl Action for GraphPluginAction {
    fn id(&self) -> ActionId {
        self.id.clone()
    }

    fn kind(&self) -> ActionKind {
        ActionKind::custom("plugin")
    }

    fn key(&self) -> ActionKey {
        self.key.clone()
    }

    fn deps(&self) -> &[ActionId] {
        &[]
    }

    fn inputs(&self) -> Vec<ActionInput> {
        self.inputs
            .iter()
            .map(|(token, _digest)| ActionInput::File(token.clone()))
            .collect()
    }

    fn outputs(&self) -> Vec<OutputSlot> {
        self.outputs.clone()
    }

    /// Digest gate → handshake → perform → materialize: the whole
    /// protocol exchange through the ctx's spawn seam, the perform
    /// result as the cached payload.
    ///
    /// # Errors
    ///
    /// A [`Diagnostic`] with a registered `HBR-22xx` code; the scheduler
    /// journals it and cancels every downstream action.
    fn run(&self, ctx: &ExecCtx) -> Result<hbr_graph::ActionOutput, Diagnostic> {
        let driver: &dyn ToolDriver = &*ctx.driver;
        // A1 at run time: the pinned digest is re-checked before every
        // spawn (the binary may have changed since the action was built).
        self.host
            .verify_digest()
            .map_err(|error| error.diagnostic())?;
        let _handshake = self
            .host
            .handshake(driver)
            .map_err(|error| error.diagnostic())?;
        let inputs = self
            .inputs
            .iter()
            .map(|(token, digest)| (token.as_str().to_owned(), digest.to_hex()))
            .collect::<Vec<_>>();
        let outcome = self
            .host
            .perform(driver, &self.action, &inputs)
            .map_err(|error| error.diagnostic())?;
        self.materialize_outputs(&outcome)
            .map_err(|error| error.diagnostic())?;
        let payload = serde_json::to_vec(&serde_json::json!({
            "plugin": self.host.name(),
            "action": self.action.name,
            "outputs": outcome
                .outputs
                .iter()
                .map(|output| serde_json::json!({
                    "path": output.path,
                    "digest": Digest::of_bytes(&output.content).to_hex(),
                }))
                .collect::<Vec<_>>(),
        }))
        .map_err(|error| {
            PluginError::OutputInvalid {
                plugin: self.host.name().to_owned(),
                detail: format!("the perform result does not serialize: {error}"),
            }
            .diagnostic()
        })?;
        Ok(hbr_graph::ActionOutput { payload })
    }
}

/// The host the action drives (the SDK harness and the CLI reuse it).
///
/// # Errors
///
/// Passes [`PluginHost::new`]'s refusal through.
pub fn action_host(declaration: &PluginDeclaration, root: &Path) -> PluginResult<PluginHost> {
    PluginHost::new(declaration.clone(), root)
}

/// Re-export for the graph wiring: an action list entry is an
/// `Arc<dyn Action>` (the scheduler's element type).
#[doc(hidden)]
pub type DynAction = Arc<dyn Action>;
