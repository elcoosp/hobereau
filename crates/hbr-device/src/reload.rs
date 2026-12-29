//! The hot-reload socket transport and the recompile-deliver loop
//! (HM-96 slice b, spike S5's go — see
//! `docs/adr/0029-s5-hot-reload-debug-dylib.md`): the changed file
//! recompiles through the REAL compile and link seams (the module
//! compile rides [`hbr_compile::swift_compile_argv`], the replacement
//! dylib rides hbr-link's `Ld64Linker` with the
//! `@rpath/<name>.debug.dylib` install name from slice a's layout
//! planner), and the linked bytes deliver to the injected agent over
//! the socket protocol. Every flow passes the slice-a gate
//! ([`crate::gate_hot_reload`]) before anything compiles or contacts
//! an agent.
//!
//! # The `hot-reload-v1` wire protocol
//!
//! The injected agent is hobereau's own process (the spike's
//! prototype lane — not a Previews replacement: the FENCE holds,
//! hobereau delivers dylibs to an agent, it does not render
//! previews), so the wire shape is this crate's contract, versioned
//! and additive like every other schema. Every frame is a 4-byte
//! big-endian length prefix followed by exactly that many bytes; the
//! first field of a JSON frame is the integer protocol version, and
//! the version gate reads BEFORE any op or payload field (the same
//! gate-first shape the Swift Testing ABI reader pins).
//!
//! | Step | Direction | Frame |
//! |---|---|---|
//! | announce | host → agent | `{"app":…,"dylib":"<name>.debug.dylib","op":"hello","size":N,"v":1}` |
//! | accept | agent → host | `{"op":"ready","v":1}` or `{"code":…,"detail":…,"op":"error","v":1}` |
//! | body | host → agent | the raw dylib bytes, one frame of exactly the announced `size` |
//! | staged | agent → host | `{"op":"staged","size":N,"v":1}` (the echo must equal `N`) |
//! | apply | host → agent | `{"op":"load","v":1}` (the agent loads the staged dylib; the `@_dynamicReplacement` thunks register at load) |
//! | done | agent → host | `{"op":"loaded","v":1}` |
//!
//! The transport rides the [`crate::native::DeviceLink`]-shaped seam
//! ([`ReloadLink`]): the real edge ([`AgentSocketLink`]) opens the
//! Unix-domain socket the agent listens on — the `connect(2)` runs
//! where the agent runs (the simulator/macOS lane, and any host a
//! test or an operator stands an agent up on); refusals are typed
//! (`HBR-1632` unreadable protocol message, `HBR-1633` the agent
//! refused or is absent, `HBR-1634` the recompile failed).
//!
//! Plan pin, quoted verbatim from `milestones/HM-96.md`:
//!
//! > **A2** "hobereau hot recompiles a changed file into a replacement
//! > dylib and delivers it to the agent over the socket protocol (fake
//! > agent test)."

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_compile::SwiftCompilePlan;
use hbr_model::DestinationSpec;

use crate::error::{DeviceError, DeviceResult};
use crate::hot_reload::gate_hot_reload;

/// The protocol name the module documents (the version field rides
/// every JSON frame).
pub const HOT_RELOAD_PROTOCOL: &str = "hot-reload-v1";

/// The protocol version the crate speaks (the version gate refuses
/// anything else before any op or payload reads).
pub(crate) const HOT_RELOAD_VERSION: u32 = 1;

/// The frame-length cap (a dylib rides in one frame; anything beyond
/// the cap is a protocol violation, never a partial delivery).
pub const MAX_FRAME_BYTES: usize = 64 * 1024 * 1024;

/// The byte-stream link one reload rides: the raw frames between the
/// host and the injected agent (the [`crate::native::DeviceLink`]-shaped seam — the
/// framing lives above the stream, not in it).
pub trait ReloadLink {
    /// Sends one frame whose body is `bytes` (the 4-byte length
    /// prefix rides inside the link's framing, never in the caller's
    /// bytes).
    ///
    /// # Errors
    ///
    /// [`DeviceError::HotReloadProtocolInvalid`] when the body is
    /// empty or oversized; [`DeviceError::HotReloadAgentRefused`]
    /// when the stream refuses the write.
    fn send(&mut self, bytes: &[u8]) -> DeviceResult<()>;

    /// Receives the next frame's body (the length prefix consumed).
    ///
    /// # Errors
    ///
    /// [`DeviceError::HotReloadProtocolInvalid`] when the frame does
    /// not read (a truncated length, an empty or oversized body);
    /// [`DeviceError::HotReloadAgentRefused`] when the stream refuses
    /// the read.
    fn recv(&mut self) -> DeviceResult<Vec<u8>>;
}

/// The real agent link: a Unix-domain socket to the path the plan
/// names. The syscall runs on any host the agent listens on.
#[derive(Debug)]
pub struct AgentSocketLink {
    stream: UnixStream,
}

impl AgentSocketLink {
    /// Opens the agent socket (`connect(2)` on the plan's path).
    ///
    /// # Errors
    ///
    /// [`DeviceError::HotReloadAgentRefused`] when no agent listens
    /// on the path (the honest "not runnable here" — the refusal
    /// names the socket).
    pub fn connect(path: &Path) -> DeviceResult<Self> {
        let stream =
            UnixStream::connect(path).map_err(|error| DeviceError::HotReloadAgentRefused {
                detail: format!("{}: {error}", path.display()),
            })?;
        Ok(Self { stream })
    }
}

impl ReloadLink for AgentSocketLink {
    fn send(&mut self, frame: &[u8]) -> DeviceResult<()> {
        write_frame(&self.stream, frame)
    }

    fn recv(&mut self) -> DeviceResult<Vec<u8>> {
        read_frame(&self.stream)
    }
}

/// Frames one body: the 4-byte big-endian length prefix, then the
/// bytes (the protocol's only shape; the wire form the golden pins).
#[must_use]
pub fn frame(body: &[u8]) -> Vec<u8> {
    let len = u32::try_from(body.len()).unwrap_or(u32::MAX);
    let mut out = Vec::with_capacity(4 + body.len());
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(body);
    out
}

/// Writes one frame to the stream (the empty and oversized bodies
/// refuse — the protocol carries messages, not padding).
///
/// # Errors
///
/// [`DeviceError::HotReloadProtocolInvalid`] when the body is empty
/// or beyond [`MAX_FRAME_BYTES`].
pub(crate) fn write_frame(stream: &UnixStream, body: &[u8]) -> DeviceResult<()> {
    if body.is_empty() {
        return Err(DeviceError::HotReloadProtocolInvalid {
            detail: "the host refuses to frame an empty body".to_owned(),
        });
    }
    if body.len() > MAX_FRAME_BYTES {
        return Err(DeviceError::HotReloadProtocolInvalid {
            detail: format!(
                "the {}-byte body exceeds the protocol's {}-byte frame cap",
                body.len(),
                MAX_FRAME_BYTES
            ),
        });
    }
    let wire = frame(body);
    let mut stream = stream;
    stream
        .write_all(&wire)
        .map_err(|error| DeviceError::HotReloadAgentRefused {
            detail: format!("the agent socket refused the write: {error}"),
        })
}

/// Reads one frame from the stream: the 4-byte big-endian length,
/// then exactly that many bytes.
///
/// # Errors
///
/// [`DeviceError::HotReloadProtocolInvalid`] when the length does not
/// read, is empty, or exceeds [`MAX_FRAME_BYTES`].
pub(crate) fn read_frame(stream: &UnixStream) -> DeviceResult<Vec<u8>> {
    let mut stream = stream;
    let mut prefix = [0u8; 4];
    stream
        .read_exact(&mut prefix)
        .map_err(|error| DeviceError::HotReloadProtocolInvalid {
            detail: format!("the agent's frame length does not read: {error}"),
        })?;
    let len = u32::from_be_bytes(prefix) as usize;
    if len == 0 {
        return Err(DeviceError::HotReloadProtocolInvalid {
            detail: "the agent framed an empty body".to_owned(),
        });
    }
    if len > MAX_FRAME_BYTES {
        return Err(DeviceError::HotReloadProtocolInvalid {
            detail: format!(
                "the agent announced a {len}-byte frame beyond the protocol's {MAX_FRAME_BYTES}-byte cap"
            ),
        });
    }
    let mut body = vec![0u8; len];
    stream
        .read_exact(&mut body)
        .map_err(|error| DeviceError::HotReloadProtocolInvalid {
            detail: format!("the agent's frame body does not read: {error}"),
        })?;
    Ok(body)
}

/// Builds the `hello` announcement body: the product, the
/// replacement dylib's name and the byte size the body frame will
/// carry (the agent's staging reads exactly this much). The caller
/// sends it through [`ReloadLink::send`], which frames it.
#[must_use]
pub fn hello_body(product: &str, dylib_name: &str, size: usize) -> Vec<u8> {
    let body = serde_json::json!({
        "v": HOT_RELOAD_VERSION,
        "op": "hello",
        "app": product,
        "dylib": dylib_name,
        "size": size,
    });
    body.to_string().into_bytes()
}

/// Builds the `load` request body: the agent loads the staged dylib
/// and the dynamic-replacement thunks register at load. The caller
/// sends it through [`ReloadLink::send`], which frames it.
#[must_use]
pub fn load_body() -> Vec<u8> {
    let body = serde_json::json!({
        "v": HOT_RELOAD_VERSION,
        "op": "load",
    });
    body.to_string().into_bytes()
}

/// The agent-side ready reply (the crate's `FakeAgent` sends it;
/// exposed for the fake's parity with the documented shape).
pub(crate) fn ready_json() -> Vec<u8> {
    serde_json::json!({ "v": HOT_RELOAD_VERSION, "op": "ready" })
        .to_string()
        .into_bytes()
}

/// The agent-side ready reply with an explicit (wrong) version — the
/// fault-injection shape the version gate must refuse.
pub(crate) fn versioned_json(version: u32, op: &str) -> Vec<u8> {
    serde_json::json!({ "v": version, "op": op })
        .to_string()
        .into_bytes()
}

/// The agent-side staged reply (the echo the host validates against
/// the announcement).
pub(crate) fn staged_json(size: usize) -> Vec<u8> {
    serde_json::json!({ "v": HOT_RELOAD_VERSION, "op": "staged", "size": size })
        .to_string()
        .into_bytes()
}

/// The agent-side loaded reply.
pub(crate) fn loaded_json() -> Vec<u8> {
    serde_json::json!({ "v": HOT_RELOAD_VERSION, "op": "loaded" })
        .to_string()
        .into_bytes()
}

/// The agent-side error reply (the agent's own code and detail ride
/// the host's typed refusal).
pub(crate) fn error_json(code: &str, detail: &str) -> Vec<u8> {
    serde_json::json!({ "v": HOT_RELOAD_VERSION, "op": "error", "code": code, "detail": detail })
        .to_string()
        .into_bytes()
}

/// One parsed agent message (the version gate has already passed).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AgentMsg {
    /// `{"op":"ready","v":1}` — the agent accepted the announcement.
    Ready,
    /// `{"op":"staged","size":N,"v":1}` — the agent received the body.
    Staged {
        /// The size the agent says it staged (the echo).
        size: usize,
    },
    /// `{"op":"loaded","v":1}` — the agent loaded the dylib.
    Loaded,
    /// `{"op":"error",...}` — the agent refused.
    Error {
        /// The agent's own code.
        code: String,
        /// The agent's own detail.
        detail: String,
    },
}

/// Reads and parses one agent message: the version gate reads FIRST
/// (a version outside the gate refuses before any op or payload
/// field), then the op dispatches; unknown ops and missing fields
/// refuse typed.
///
/// # Errors
///
/// [`DeviceError::HotReloadProtocolInvalid`] for every unreadable
/// shape; [`DeviceError::HotReloadAgentRefused`] carries the agent's
/// `error` reply.
pub(crate) fn recv_msg(link: &mut dyn ReloadLink) -> DeviceResult<AgentMsg> {
    let bytes = link.recv()?;
    crate::check_json_size(bytes.len())
        .map_err(|detail| DeviceError::HotReloadProtocolInvalid { detail })?;
    let value: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|error| DeviceError::HotReloadProtocolInvalid {
            detail: format!(
                "the agent's frame is not JSON: {error} (body: {})",
                String::from_utf8_lossy(&bytes)
            ),
        })?;
    let version = value.get("v").and_then(serde_json::Value::as_u64);
    match version {
        Some(v) if v == u64::from(HOT_RELOAD_VERSION) => {}
        other => {
            return Err(DeviceError::HotReloadProtocolInvalid {
                detail: format!(
                    "the agent spoke protocol version {other:?}, the host speaks {HOT_RELOAD_VERSION} ({HOT_RELOAD_PROTOCOL}); the version gate reads before any op or payload"
                ),
            });
        }
    }
    let op = value.get("op").and_then(serde_json::Value::as_str);
    match op {
        Some("ready") => Ok(AgentMsg::Ready),
        Some("staged") => {
            let size = value
                .get("size")
                .and_then(serde_json::Value::as_u64)
                .ok_or_else(|| DeviceError::HotReloadProtocolInvalid {
                    detail: "the staged reply carries no size".to_owned(),
                })?;
            Ok(AgentMsg::Staged {
                size: usize::try_from(size).unwrap_or(usize::MAX),
            })
        }
        Some("loaded") => Ok(AgentMsg::Loaded),
        Some("error") => {
            let code = value
                .get("code")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("unknown")
                .to_owned();
            let detail = value
                .get("detail")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("the agent carried no detail")
                .to_owned();
            Ok(AgentMsg::Error { code, detail })
        }
        other => Err(DeviceError::HotReloadProtocolInvalid {
            detail: format!("the agent's op {other:?} is outside the protocol"),
        }),
    }
}

/// The reload plan: the gate inputs, the module context the
/// replacement recompiles from, and the agent socket the delivery
/// rides.
#[derive(Clone, Debug)]
pub struct ReloadPlan {
    /// The worktree root (the compile's cwd and the link's root; the
    /// repo-relative paths resolve under it).
    pub root: PathBuf,
    /// The destination the reload runs against (the gate's input).
    pub spec: DestinationSpec,
    /// The build configuration (the gate's other input).
    pub configuration: String,
    /// The app module's product name (the stub keeps it; the dylib is
    /// the sibling `<name>.debug.dylib`).
    pub product_name: String,
    /// The changed source file (repo-relative; the loop's subject).
    pub changed_file: String,
    /// The module's sources (repo-relative; the compile compiles the
    /// module the changed file rides — the replacement dylib must
    /// carry the whole module's code).
    pub sources: Vec<String>,
    /// The module output dir (`build/<platform>/<module>`); the
    /// output-file-map and the replacement dylib live under it.
    pub module_dir: String,
    /// The deployment triple (`-target`).
    pub triple: String,
    /// The minimum deployment OS (`"13.0"`).
    pub min_os: String,
    /// The target architecture (`"arm64"`).
    pub arch: String,
    /// The canonical linker platform (`"ios-simulator"`, `"macos"`, …
    /// — the linker policy's spellings).
    pub platform: String,
    /// The SDK root for `-sdk`/`-syslibroot`, when probed.
    pub sdk_root: Option<PathBuf>,
    /// The toolchain fingerprint (the implicit module cache's scope).
    pub toolchain_fingerprint: String,
    /// The expanded build settings the compile lowers (the ADR's two
    /// frontend flags ride `OTHER_SWIFT_FLAGS` through the settings
    /// catalog, the same way every other setting lowers).
    pub settings: BTreeMap<String, String>,
    /// The linker tool path (`ld` on the toolchain's PATH spelling).
    pub ld_path: PathBuf,
    /// The agent's Unix-domain socket path.
    pub agent_socket: PathBuf,
}

/// The reload report: what recompiled, what delivered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReloadReport {
    /// The replacement dylib's bundle-relative name
    /// (`<name>.debug.dylib`).
    pub dylib_name: String,
    /// The dylib's install name (`@rpath/<name>.debug.dylib`).
    pub dylib_install_name: String,
    /// The linked dylib's build-tree path (repo-relative).
    pub dylib_path: PathBuf,
    /// The linked dylib's BLAKE3 digest (the link seam's own verdict).
    pub digest: String,
    /// The bytes the delivery carried (the whole dylib).
    pub delivered_bytes: usize,
    /// The changed file that drove the reload (repo-relative).
    pub changed_file: String,
}

/// The recompile-deliver loop (HM-96 A2): gate → plan the layout →
/// compile the module through the real compile seam → link the
/// replacement dylib through the real linker seam → deliver the bytes
/// over the socket protocol to the injected agent.
pub struct HotReloadRunner {
    driver: Arc<dyn hbr_exec::ToolDriver>,
}

impl HotReloadRunner {
    /// Builds the runner over the spawn seam (the real driver on the
    /// toolchain lane, the scripted fake in the T2 pins).
    #[must_use]
    pub fn new(driver: Arc<dyn hbr_exec::ToolDriver>) -> Self {
        Self { driver }
    }

    /// Runs one reload: the gate first, then recompile, then deliver.
    ///
    /// # Errors
    ///
    /// [`DeviceError::HotReloadDeviceRefused`]
    /// /[`DeviceError::HotReloadReleaseRefused`] from the gate;
    /// [`DeviceError::HotReloadRecompileFailed`] when the compile or
    /// the link fails; [`DeviceError::HotReloadProtocolInvalid`] when
    /// a frame does not read; [`DeviceError::HotReloadAgentRefused`]
    /// when the agent refuses or is absent.
    pub fn reload(
        &self,
        plan: &ReloadPlan,
        link: &mut dyn ReloadLink,
    ) -> DeviceResult<ReloadReport> {
        // The slice-a gate rides before anything compiles or connects.
        gate_hot_reload(&plan.spec, &plan.configuration)?;
        let layout = hbr_link::debug_dylib_layout(&plan.product_name).map_err(|error| {
            DeviceError::SpecInvalid {
                detail: format!("the replacement layout: {error}"),
            }
        })?;

        // The compile: the module the changed file rides, through the
        // real compile seam (the output-file-map and the objects ride
        // the module dir's deterministic convention).
        let compile_plan = SwiftCompilePlan {
            module_name: &plan.product_name,
            module_dir: &plan.module_dir,
            sources: &plan.sources,
            triple: &plan.triple,
            min_os: &plan.min_os,
            settings: &plan.settings,
            toolchain_fingerprint: &plan.toolchain_fingerprint,
            parse_as_library: false,
            num_threads: None,
            jobs: None,
            explicit_modules: false,
            bridging_header: None,
            macro_plugins: &[],
            toolchain_plugins: &[],
        };
        let argv =
            hbr_compile::swift_compile_argv(&plan.root, plan.sdk_root.as_deref(), compile_plan)
                .map_err(|error| DeviceError::HotReloadRecompileFailed {
                    detail: format!(
                        "the replacement compile plan refused: {}",
                        error.diagnostic().message()
                    ),
                })?;
        let response = self.spawn(&argv, &plan.root, "compile")?;
        if response.exit != 0 {
            return Err(DeviceError::HotReloadRecompileFailed {
                detail: format!(
                    "swiftc exited {}: {}",
                    response.exit,
                    captured_detail(&response)
                ),
            });
        }

        // The link: the compiled objects into the replacement dylib,
        // through the real linker seam with the rpath install name.
        let inputs = plan
            .sources
            .iter()
            .map(|source| object_input(&plan.root, &plan.module_dir, source))
            .collect::<DeviceResult<Vec<_>>>()?;
        let dylib_out = PathBuf::from(format!("{}/{}", plan.module_dir, layout.dylib_path));
        let platform_flags = hbr_link::platform_flags(&plan.platform, &plan.min_os, &plan.arch)
            .map_err(|error| DeviceError::HotReloadRecompileFailed {
                detail: format!("the link policy refused the platform: {error}"),
            })?;
        let linker = hbr_link::Ld64Linker::new(
            plan.ld_path.clone(),
            plan.root.clone(),
            Arc::clone(&self.driver),
        );
        let output = hbr_link::Linker::link(
            &linker,
            &hbr_link::LinkRequest {
                output_kind: hbr_link::OutputKind::Dylib,
                arch: plan.arch.clone(),
                inputs,
                libraries: Vec::new(),
                search_paths: Vec::new(),
                sdk_root: plan.sdk_root.clone(),
                toolchain_root: None,
                platform: plan.platform.clone(),
                min_os: plan.min_os.clone(),
                rpaths: Vec::new(),
                install_name: Some(layout.dylib_install_name.clone()),
                exports: None,
                order_file: None,
                map: None,
                dependency_info: None,
                output: dylib_out.clone(),
                flags: hbr_link::LinkFlags::empty(),
                platform_flags,
                mergeable_libraries: false,
                bundle_loader: None,
                sectcreate_plist: None,
            },
        )
        .map_err(|diagnostic| DeviceError::HotReloadRecompileFailed {
            detail: format!("the replacement link failed: {}", diagnostic.message()),
        })?;

        // The delivery: the linked bytes ride one body frame between
        // the hello announcement and the load request.
        let dylib_bytes = std::fs::read(plan.root.join(&output.path)).map_err(|error| {
            DeviceError::HotReloadRecompileFailed {
                detail: format!(
                    "the linked dylib did not appear at {}: {error}",
                    output.path.display()
                ),
            }
        })?;
        deliver(link, &plan.product_name, &layout.dylib_path, &dylib_bytes)?;

        Ok(ReloadReport {
            dylib_name: layout.dylib_path,
            dylib_install_name: layout.dylib_install_name,
            dylib_path: output.path,
            digest: output.digest,
            delivered_bytes: dylib_bytes.len(),
            changed_file: plan.changed_file.clone(),
        })
    }

    /// The shared spawn through the driver seam (the empty env, the
    /// plan's root as cwd — the repo-relative paths resolve there).
    ///
    /// # Errors
    ///
    /// [`DeviceError::HotReloadRecompileFailed`] when the spawn
    /// cannot run.
    fn spawn(
        &self,
        argv: &[String],
        cwd: &Path,
        tag: &str,
    ) -> DeviceResult<hbr_exec::ToolResponse> {
        let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
        let request = hbr_exec::ToolRequest::new(&refs, cwd, tag);
        self.driver
            .run(&request)
            .map_err(|diagnostic| DeviceError::HotReloadRecompileFailed {
                detail: format!("the {tag} spawn could not run: {}", diagnostic.message()),
            })
    }
}

/// One link input: the compiled object's content identity (the BLAKE3
/// digest the keying carries) under its repo token.
///
/// # Errors
///
/// [`DeviceError::HotReloadRecompileFailed`] when the compile
/// produced no object at the module dir's deterministic path.
fn object_input(root: &Path, module_dir: &str, source: &str) -> DeviceResult<hbr_link::LinkInput> {
    let stem = source.strip_suffix(".swift").unwrap_or(source);
    let rel = format!("{module_dir}/{stem}.o");
    let bytes =
        std::fs::read(root.join(&rel)).map_err(|error| DeviceError::HotReloadRecompileFailed {
            detail: format!("the compile produced no object at {rel}: {error}"),
        })?;
    let token =
        hbr_fs::PathToken::new(&rel).map_err(|error| DeviceError::HotReloadRecompileFailed {
            detail: format!("the object path does not tokenize: {error}"),
        })?;
    Ok(hbr_link::LinkInput {
        token,
        digest: blake3::hash(&bytes).to_hex().to_string(),
    })
}

/// The delivery: announce, carry the body, request the load. Every
/// agent reply passes the version gate first; an `error` reply
/// carries the agent's own code and detail into the typed refusal.
///
/// # Errors
///
/// [`DeviceError::HotReloadProtocolInvalid`]
/// /[`DeviceError::HotReloadAgentRefused`] per the protocol contract.
fn deliver(
    link: &mut dyn ReloadLink,
    product: &str,
    dylib_name: &str,
    bytes: &[u8],
) -> DeviceResult<usize> {
    link.send(&hello_body(product, dylib_name, bytes.len()))?;
    match recv_msg(link)? {
        AgentMsg::Ready => {}
        AgentMsg::Error { code, detail } => {
            return Err(DeviceError::HotReloadAgentRefused {
                detail: format!("{code}: {detail}"),
            });
        }
        other => {
            return Err(DeviceError::HotReloadProtocolInvalid {
                detail: format!("the agent answered the announcement with {other:?}"),
            });
        }
    }
    link.send(bytes)?;
    match recv_msg(link)? {
        AgentMsg::Staged { size } if size == bytes.len() => {}
        AgentMsg::Staged { size } => {
            return Err(DeviceError::HotReloadProtocolInvalid {
                detail: format!(
                    "the agent staged {} bytes, the announcement carried {}",
                    size,
                    bytes.len()
                ),
            });
        }
        AgentMsg::Error { code, detail } => {
            return Err(DeviceError::HotReloadAgentRefused {
                detail: format!("{code}: {detail}"),
            });
        }
        other => {
            return Err(DeviceError::HotReloadProtocolInvalid {
                detail: format!("the agent answered the body with {other:?}"),
            });
        }
    }
    link.send(&load_body())?;
    match recv_msg(link)? {
        AgentMsg::Loaded => {}
        AgentMsg::Error { code, detail } => {
            return Err(DeviceError::HotReloadAgentRefused {
                detail: format!("{code}: {detail}"),
            });
        }
        other => {
            return Err(DeviceError::HotReloadProtocolInvalid {
                detail: format!("the agent answered the load with {other:?}"),
            });
        }
    }
    Ok(bytes.len())
}

/// The captured-output excerpt a failure detail carries (the tool's
/// stderr, trimmed — never the whole capture).
fn captured_detail(response: &hbr_exec::ToolResponse) -> String {
    String::from_utf8_lossy(&response.stderr).trim().to_owned()
}
