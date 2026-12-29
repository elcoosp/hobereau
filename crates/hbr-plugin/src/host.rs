//! The plugin host: digest verification (A1), the versioned handshake
//! (A3) and action performance over the sanctioned spawn seam.
//!
//! Every spawn goes through the [`hbr_exec::ToolDriver`] seam (§5.4) —
//! the host never builds a private `Command` site — and behind the
//! trust model's deterministic [`SandboxPolicy`] profile (HM-52 /
//! ADR-0021): the profile declares exactly the action's inputs and the
//! plugin binary as reads, the declared outputs as writes, and denies
//! the network (`sandbox-exec` applies it on macOS; the Linux T2 lane
//! runs the same decision machinery unwrapped).
//!
//! The pinned digest is checked before EVERY spawn: a binary whose
//! digest differs from the declaration's refuses typed (`HBR-2202`) and
//! never executes (HM-112 A1).

use std::path::{Path, PathBuf};

use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};
use hbr_fs::Digest;
use hbr_trust::SandboxPolicy;
use serde_json::Value;

use crate::error::{PluginError, PluginResult};
use crate::manifest::{Capability, PluginActionSpec, PluginDeclaration};
use crate::protocol::{
    Handshake, HelloRequest, HelloResult, OutputFile, PROTOCOL_VERSION, PerformRequest,
    PerformResult,
};

/// The wall-clock budget for one plugin spawn (a plugin that hangs kills
/// its whole process group at the deadline, `HBR-1007` upstream).
const PLUGIN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

/// The host for one declared plugin: the declaration, the worktree root
/// and the resolved binary path.
#[derive(Clone, Debug)]
pub struct PluginHost {
    declaration: PluginDeclaration,
    root: PathBuf,
    binary: PathBuf,
}

impl PluginHost {
    /// Builds the host for a declaration under `root` (the worktree the
    /// declared paths resolve under and the child's cwd).
    ///
    /// # Errors
    ///
    /// [`PluginError::CapabilityUngranted`] is not raised here; this
    /// constructor only resolves paths and never touches the binary.
    pub fn new(declaration: PluginDeclaration, root: &Path) -> PluginResult<Self> {
        let binary = declaration.binary_path(root);
        Ok(PluginHost {
            declaration,
            root: root.to_path_buf(),
            binary,
        })
    }

    /// The declaration the host drives.
    #[must_use]
    pub fn declaration(&self) -> &PluginDeclaration {
        &self.declaration
    }

    /// The resolved plugin binary path.
    #[must_use]
    pub fn binary_path(&self) -> &Path {
        &self.binary
    }

    /// The plugin's name, as declared.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.declaration.name
    }

    /// Verifies the pinned digest against the binary's actual BLAKE3
    /// digest (HM-112 A1). Returns the actual hex on success.
    ///
    /// # Errors
    ///
    /// [`PluginError::DigestMismatch`] (`HBR-2202`) when the digests
    /// differ; an unreadable binary refuses through the same diagnostic
    /// (a missing binary is a mismatch against every pinned digest —
    /// there is nothing to trust).
    pub fn verify_digest(&self) -> PluginResult<String> {
        let actual =
            Digest::of_file(&self.binary).map_err(|error| PluginError::DigestMismatch {
                plugin: self.declaration.name.clone(),
                expected: self.declaration.digest.clone(),
                actual: format!("unreadable ({error})"),
            })?;
        let actual_hex = actual.to_hex();
        if actual_hex != self.declaration.digest {
            return Err(PluginError::DigestMismatch {
                plugin: self.declaration.name.clone(),
                expected: self.declaration.digest.clone(),
                actual: actual_hex,
            });
        }
        Ok(actual_hex)
    }

    /// The `initialize` handshake: digest gate first, then one spawn
    /// carrying the host's [`PROTOCOL_VERSION`] and granted capabilities;
    /// the plugin's answer is negotiated (HM-112 A3).
    ///
    /// # Errors
    ///
    /// [`PluginError::DigestMismatch`] before any spawn, then
    /// [`PluginError::RunFailed`] for a failed child and
    /// [`PluginError::ProtocolVersion`] for a version mismatch.
    pub fn handshake(&self, driver: &dyn ToolDriver) -> PluginResult<Handshake> {
        self.verify_digest()?;
        let request = HelloRequest {
            protocol_version: PROTOCOL_VERSION,
            capabilities: self
                .declaration
                .capabilities
                .iter()
                .map(|capability| capability.as_str().to_owned())
                .collect(),
        };
        let params =
            serde_json::to_value(&request).map_err(|error| PluginError::OutputInvalid {
                plugin: self.declaration.name.clone(),
                detail: format!("the hello request does not serialize: {error}"),
            })?;
        let response = self.spawn(driver, "initialize", &params)?;
        let result: HelloResult = Self::parse_result(&self.declaration.name, &response)?;
        Handshake::negotiate(&self.declaration.name, &result)
    }

    /// Performs one action: the capability grant is checked, the sandbox
    /// policy is built from the action's declared IO, the digest gate
    /// re-runs, and the perform spawn's outputs come back validated.
    ///
    /// `inputs` carries the declared input tokens with their digest hexes
    /// (the caller hashes them — the graph action keys on the same
    /// digests, HM-112 A2).
    ///
    /// # Errors
    ///
    /// [`PluginError::CapabilityUngranted`] (`HBR-2204`) when the action
    /// needs a capability the declaration does not grant,
    /// [`PluginError::DigestMismatch`] before any spawn,
    /// [`PluginError::RunFailed`] for a failed child,
    /// [`PluginError::OutputInvalid`] (`HBR-2206`) when the response is
    /// not schema-conformant or returns an undeclared path.
    pub fn perform(
        &self,
        driver: &dyn ToolDriver,
        action: &PluginActionSpec,
        inputs: &[(String, String)],
    ) -> PluginResult<PerformOutcome> {
        self.check_capability(action)?;
        let policy = self.sandbox_policy(action)?;
        self.verify_digest()?;

        let mut sorted_inputs = inputs.to_vec();
        sorted_inputs.sort_by(|left, right| left.0.cmp(&right.0));
        let mut sorted_outputs = action.outputs.clone();
        sorted_outputs.sort();

        let request = PerformRequest {
            action: action.name.clone(),
            inputs: sorted_inputs
                .into_iter()
                .map(|(token, digest)| crate::protocol::InputDigest { token, digest })
                .collect(),
            outputs: sorted_outputs,
        };
        let params =
            serde_json::to_value(&request).map_err(|error| PluginError::OutputInvalid {
                plugin: self.declaration.name.clone(),
                detail: format!("the perform request does not serialize: {error}"),
            })?;
        let response = self.spawn_policy(driver, "plugin/perform", &params, &policy)?;
        let result: PerformResult = Self::parse_result(&self.declaration.name, &response)?;

        let mut outputs = Vec::new();
        for output in result.outputs {
            let content = Self::output_content(&self.declaration.name, &output)?;
            if !action.outputs.contains(&output.path) {
                return Err(PluginError::OutputInvalid {
                    plugin: self.declaration.name.clone(),
                    detail: format!(
                        "the plugin returned undeclared output path {:?}; the declared \
                         outputs are exactly {:?}",
                        output.path, action.outputs
                    ),
                });
            }
            outputs.push(ResolvedOutput {
                path: output.path,
                content,
            });
        }
        Ok(PerformOutcome {
            outputs,
            stdout: result.stdout,
        })
    }

    /// The sandbox policy one action's run runs under (HM-52 posture):
    /// reads are the declared inputs plus the plugin binary itself,
    /// writes are exactly the declared outputs, network denied.
    ///
    /// # Errors
    ///
    /// [`PluginError::ManifestInvalid`] when a declared path is not
    /// hermetic (the same refusal the trust model's profile generator
    /// raises, mapped into this crate's diagnostics).
    pub fn sandbox_policy(&self, action: &PluginActionSpec) -> PluginResult<SandboxPolicy> {
        let mut reads = action.inputs.clone();
        // The plugin binary itself must be loadable: a binary inside the
        // worktree joins the declared reads as its repo-relative path; a
        // binary outside rides the macOS runtime floor (/usr/bin, /bin
        // and the system paths every executable loads).
        let binary_token = self
            .binary
            .strip_prefix(&self.root)
            .map(hbr_fs::PathToken::new);
        if let Ok(Ok(token)) = binary_token {
            reads.push(token.as_str().to_owned());
        }
        reads.sort();
        reads.dedup();
        let mut writes = action.outputs.clone();
        writes.sort();
        writes.dedup();
        SandboxPolicy::from_declared(&reads, &writes).map_err(|error| {
            PluginError::ManifestInvalid {
                detail: format!(
                    "the declared IO of plugin {:?} is not hermetic: {error}",
                    self.declaration.name
                ),
            }
        })
    }

    /// The capability grant check (`HBR-2204`): an action's capability
    /// must be in the declaration's granted list.
    ///
    /// # Errors
    ///
    /// [`PluginError::CapabilityUngranted`] when the capability is not
    /// granted.
    pub fn check_capability(&self, action: &PluginActionSpec) -> PluginResult<()> {
        if self.declaration.capabilities.contains(&action.capability) {
            return Ok(());
        }
        Err(PluginError::CapabilityUngranted {
            plugin: self.declaration.name.clone(),
            capability: action.capability.as_str().to_owned(),
            declared: self
                .declaration
                .capabilities
                .iter()
                .map(|capability| capability.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        })
    }

    /// Spawns one protocol exchange with the declaration's default
    /// sandbox (the whole-declaration IO — used by the handshake, whose
    /// surface is the plugin binary itself).
    fn spawn(
        &self,
        driver: &dyn ToolDriver,
        method: &str,
        params: &Value,
    ) -> PluginResult<ToolResponse> {
        // The handshake's surface is the plugin binary itself: it must
        // stay loadable inside the sandbox (a worktree binary joins the
        // reads as its repo-relative path; one outside rides the macOS
        // runtime floor).
        let mut reads = Vec::new();
        if let Ok(token) = self
            .binary
            .strip_prefix(&self.root)
            .map(hbr_fs::PathToken::new)
            && let Ok(token) = token
        {
            reads.push(token.as_str().to_owned());
        }
        let policy = SandboxPolicy::from_declared(&reads, &[]).map_err(|error| {
            PluginError::ManifestInvalid {
                detail: format!("the handshake policy refused: {error}"),
            }
        })?;
        self.spawn_policy(driver, method, params, &policy)
    }

    /// Spawns one protocol exchange: argv `[binary]` sandbox-wrapped,
    /// the JSON-RPC request on stdin, one JSON-RPC response parsed off
    /// stdout.
    fn spawn_policy(
        &self,
        driver: &dyn ToolDriver,
        method: &str,
        params: &Value,
        policy: &SandboxPolicy,
    ) -> PluginResult<ToolResponse> {
        let argv = vec![self.binary.display().to_string()];
        let argv = policy.wrap_argv(&argv, &self.root);
        let request_text = serde_json::to_string(&Value::Object({
            let mut object = serde_json::Map::new();
            object.insert("jsonrpc".to_owned(), Value::String("2.0".to_owned()));
            object.insert("id".to_owned(), Value::from(0u64));
            object.insert("method".to_owned(), Value::String(method.to_owned()));
            object.insert("params".to_owned(), params.clone());
            object
        }))
        .map_err(|error| PluginError::OutputInvalid {
            plugin: self.declaration.name.clone(),
            detail: format!("the request does not serialize: {error}"),
        })?;

        let mut request = ToolRequest::new(
            &argv.iter().map(String::as_str).collect::<Vec<_>>(),
            self.root.clone(),
            "plugin",
        );
        request.stdin = Some(request_text.into_bytes());
        request.timeout = Some(PLUGIN_TIMEOUT);
        driver
            .run(&request)
            .map_err(|diagnostic| PluginError::RunFailed {
                plugin: self.declaration.name.clone(),
                exit: -1,
                detail: diagnostic.message().to_owned(),
            })
    }

    /// Parses one JSON-RPC response into its `result` value, mapping
    /// every failure into the typed schema/run diagnostics.
    fn parse_result<P: serde::de::DeserializeOwned>(
        plugin: &str,
        response: &ToolResponse,
    ) -> PluginResult<P> {
        if response.exit != 0 {
            return Err(PluginError::RunFailed {
                plugin: plugin.to_owned(),
                exit: response.exit,
                detail: String::from_utf8_lossy(&response.stderr)
                    .lines()
                    .next_back()
                    .unwrap_or("no stderr captured")
                    .to_owned(),
            });
        }
        crate::check_json_size(response.stdout.len()).map_err(|detail| {
            PluginError::OutputInvalid {
                plugin: plugin.to_owned(),
                detail,
            }
        })?;
        let value: Value = serde_json::from_slice(&response.stdout).map_err(|error| {
            PluginError::OutputInvalid {
                plugin: plugin.to_owned(),
                detail: format!("stdout does not parse as JSON: {error}"),
            }
        })?;
        if let Some(error) = value.get("error") {
            return Err(PluginError::RunFailed {
                plugin: plugin.to_owned(),
                exit: response.exit,
                detail: format!(
                    "the plugin answered a JSON-RPC error: {}",
                    error
                        .get("message")
                        .and_then(|message| message.as_str())
                        .unwrap_or("no message")
                ),
            });
        }
        let result = value
            .get("result")
            .ok_or_else(|| PluginError::OutputInvalid {
                plugin: plugin.to_owned(),
                detail: "the response carries no result object".to_owned(),
            })?;
        serde_json::from_value(result.clone()).map_err(|error| PluginError::OutputInvalid {
            plugin: plugin.to_owned(),
            detail: format!("the result does not match the schema: {error}"),
        })
    }

    /// Resolves one output's bytes: `content` (UTF-8) or
    /// `content_base64`; exactly one must be present (`HBR-2206`).
    fn output_content(plugin: &str, output: &OutputFile) -> PluginResult<Vec<u8>> {
        match (&output.content, &output.content_base64) {
            (Some(text), None) => Ok(text.clone().into_bytes()),
            (None, Some(encoded)) => base64_decode(plugin, encoded),
            (Some(_), Some(_)) => Err(PluginError::OutputInvalid {
                plugin: plugin.to_owned(),
                detail: format!(
                    "output {:?} carries both content and content_base64",
                    output.path
                ),
            }),
            (None, None) => Err(PluginError::OutputInvalid {
                plugin: plugin.to_owned(),
                detail: format!("output {:?} carries no content", output.path),
            }),
        }
    }
}

/// The outcome of one performed action: the validated outputs (declared
/// paths with their resolved bytes) and the plugin's log line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PerformOutcome {
    /// The produced outputs, each a declared path with its bytes.
    pub outputs: Vec<ResolvedOutput>,
    /// The plugin's build-log line (never parsed).
    pub stdout: String,
}

/// One validated output: a declared path plus the resolved content
/// bytes (text or base64, unified).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedOutput {
    /// The declared output path the content belongs to.
    pub path: String,
    /// The resolved output bytes.
    pub content: Vec<u8>,
}

/// A conformance-oriented helper the SDK harness reuses: performs an
/// action through a host built from a raw binary path (no declaration —
/// the author has no `hobereau.toml` entry yet). See `hbr-plugin-sdk`.
#[doc(hidden)]
pub fn handshake_of(
    plugin: &str,
    binary: &Path,
    root: &Path,
    driver: &dyn ToolDriver,
    granted: &[Capability],
) -> PluginResult<Handshake> {
    let host = PluginHost::new(
        PluginDeclaration {
            name: plugin.to_owned(),
            url: binary.display().to_string(),
            digest: Digest::of_file(binary)
                .map_err(|error| PluginError::ManifestInvalid {
                    detail: format!("the binary does not hash: {error}"),
                })?
                .to_hex(),
            capabilities: granted.to_vec(),
            actions: Vec::new(),
        },
        root,
    )?;
    host.handshake(driver)
}

/// Standard base64 decode without a dependency (the protocol's
/// `contentBase64` field; 64-byte alphabet + padding, fail-closed).
fn base64_decode(plugin: &str, text: &str) -> PluginResult<Vec<u8>> {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let trim = text.trim();
    if trim.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::with_capacity(trim.len() / 4 * 3);
    let mut acc: u32 = 0;
    let mut bits = 0u32;
    for ch in trim.bytes() {
        if ch == b'=' {
            break;
        }
        let Some(index) = ALPHABET.iter().position(|candidate| *candidate == ch) else {
            return Err(PluginError::OutputInvalid {
                plugin: plugin.to_owned(),
                detail: "content_base64 is not standard base64".to_owned(),
            });
        };
        acc = (acc << 6) | u32::try_from(index).expect("alphabet index fits u32");
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xff) as u8);
        }
    }
    Ok(out)
}
