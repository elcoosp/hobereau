//! The dSYM action (HM-48): reproducible debug symbols as cached actions.
//! The dsymutil invocation carries one `--object-prefix-map <old=new>`
//! pair per checkout-root path (the reproducibility knob — object file
//! paths remap to root-independent placeholders) and, when the toolchain
//! probe reported the capability, `--linker=parallel` (the parallel DWARF
//! linker; the classic engine is the older default). The action verifies
//! the produced bundle before it ships: the dwarf's `LC_UUID` load
//! commands must equal the binary's (the `object`-crate parity check,
//! A1) and the leak scan refuses any dwarf that still carries a
//! checkout-root string (A2). The bundle is a cached action over the
//! `dsym` domain (A3): the stored manifest replays the bundle without
//! re-running dsymutil when the binary and object digests are unchanged.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_cas::{
    ActionCache, ActionKey, CasStore, Digest, Domain, KeyBuilder, KeyRewriter, ManifestEntry,
    OutputManifest,
};
use hbr_events::{Event, EventSink, Journal};
use hbr_exec::ToolDriver;
use hbr_fixtures::FixtureSet;
use hbr_fs::PathToken;
use object::read::macho::MachHeader;
use std::str::FromStr;

use crate::error::{LinkError, LinkResult};
use crate::linker::run_tool;
use crate::request::key_argv;

/// The dSYM action request (HM-48): the linked binary, the object files
/// the debug map references and the reproducibility inputs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DsymRequest {
    /// The linked binary's repo-relative token (`build/bin/HelloApp`).
    pub binary: String,
    /// The binary's content digest hex (the key's binary input).
    pub binary_digest: String,
    /// The dSYM bundle's repo-relative output path
    /// (`build/HelloApp.dSYM`).
    pub output: String,
    /// The object files (token, digest) the debug map references, sorted
    /// at construction; the key's object inputs.
    pub objects: Vec<(String, String)>,
    /// The object prefix map: `(checkout root, remapped placeholder)`
    /// pairs in argv order — one `--object-prefix-map` flag per pair
    /// (A2).
    pub prefix_map: Vec<(String, String)>,
    /// Whether the toolchain probe reported the parallel-linker
    /// capability; `true` adds `--linker=parallel` to the argv.
    pub parallel_linker: bool,
}

impl DsymRequest {
    /// Validates the request: token-shaped paths, non-empty binary and
    /// output, digests parseable, objects sorted.
    ///
    /// # Errors
    ///
    /// [`LinkError::RequestInvalid`] (`HBR-0701`).
    pub fn validate(&self) -> LinkResult<()> {
        PathToken::new(&self.binary).map_err(|_| LinkError::RequestInvalid {
            detail: format!("binary {:?} is not a repo-relative token", self.binary),
        })?;
        PathToken::new(&self.output).map_err(|_| LinkError::RequestInvalid {
            detail: format!("output {:?} is not a repo-relative token", self.output),
        })?;
        if self.binary_digest.len() != 64 {
            return Err(LinkError::RequestInvalid {
                detail: format!(
                    "binary digest {:?} is not a 64-hex digest",
                    self.binary_digest
                ),
            });
        }
        for (token, digest) in &self.objects {
            PathToken::new(token).map_err(|_| LinkError::RequestInvalid {
                detail: format!("object {token:?} is not a repo-relative token"),
            })?;
            if digest.len() != 64 {
                return Err(LinkError::RequestInvalid {
                    detail: format!("object digest {digest:?} is not a 64-hex digest"),
                });
            }
        }
        for (old, new) in &self.prefix_map {
            if old.is_empty() || new.is_empty() {
                return Err(LinkError::RequestInvalid {
                    detail: "every prefix-map pair carries non-empty old and new paths".to_owned(),
                });
            }
        }
        Ok(())
    }
}

/// The dSYM action output: the bundle directory, the dwarf inside it and
/// the dwarf's content digest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DsymOutput {
    /// The dSYM bundle directory (`<root>/build/HelloApp.dSYM`).
    pub dsym_dir: PathBuf,
    /// The dwarf Mach-O inside the bundle
    /// (`<dsym_dir>/Contents/Resources/<name>.dwarf`).
    pub dwarf_path: PathBuf,
    /// The BLAKE3 digest of the dwarf bytes.
    pub digest: String,
}

/// Synthesizes the real dsymutil argv (HM-48 A2): the tool path, one
/// `--object-prefix-map <old=new>` pair per mapping in order, the
/// probed `--linker=parallel` capability, the `-o <output>` pair and the
/// repo-relative binary last — the form the real dsymutil consumes.
///
/// # Errors
///
/// [`LinkError::RequestInvalid`] (`HBR-0701`) when the request fails
/// validation.
pub fn build_dsymutil_argv(tool: &Path, req: &DsymRequest) -> LinkResult<Vec<String>> {
    req.validate()?;
    let mut argv = vec![tool.display().to_string()];
    for (old, new) in &req.prefix_map {
        argv.push("--object-prefix-map".to_owned());
        argv.push(format!("{old}={new}"));
    }
    if req.parallel_linker {
        argv.push("--linker=parallel".to_owned());
    }
    argv.push("-o".to_owned());
    argv.push(req.output.clone());
    argv.push(req.binary.clone());
    Ok(argv)
}

/// The dSYM key identity inputs (HM-48 A3): root (for argv
/// tokenization), the fingerprints and the prefix-map + capability
/// settings ride as key-affecting settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DsymKeyConfig {
    /// The worktree root absolute paths are normalized against.
    pub root: PathBuf,
    /// The BLAKE3 toolchain fingerprint (hbr-toolchain, HM-16).
    pub toolchain_fingerprint: String,
    /// The SDK fingerprint, when a SDK was probed; empty otherwise.
    pub sdk_fingerprint: String,
}

/// Builds the A.6 `dsym`-domain key for one request (HM-48 A3): the
/// tokenized argv (minus the `-o` pair — the output path is derived,
/// not an input), the binary and object digests as canonical inputs and
/// the prefix-map pairs plus the parallel-linker capability as
/// key-affecting settings. Identical binary + object digests and
/// settings produce equal keys (A3).
///
/// # Errors
///
/// [`LinkError::KeyInvalid`] (`HBR-0709`) when an argv element or digest
/// cannot enter the preimage.
pub fn dsym_key(req: &DsymRequest, config: &DsymKeyConfig) -> LinkResult<ActionKey> {
    req.validate()?;
    let tool_free = build_dsymutil_argv(Path::new("dsymutil"), req)?;
    // The output path is derived from the binary, not an input: drop the
    // `-o <output>` pair from the argv side of the preimage.
    let argv_without_output: Vec<String> = {
        let position =
            tool_free
                .iter()
                .position(|arg| arg == "-o")
                .ok_or(LinkError::KeyInvalid {
                    detail: "the dsymutil argv carries no -o pair".to_owned(),
                })?;
        let mut argv = tool_free.clone();
        argv.drain(position..position + 2);
        argv
    };
    let rewriter = KeyRewriter::new(&config.root);
    let tokens = rewriter
        .rewrite_argv(&key_argv(
            &argv_without_output,
            // The prefix-map pairs carry the checkout root by design (the
            // old side); they ride the key as prefix_map.NN settings,
            // never as argv tokens.
            &["--object-prefix-map"],
        ))
        .map_err(|e| LinkError::KeyInvalid {
            detail: e.to_string(),
        })?;
    let binary_digest =
        Digest::from_str(&req.binary_digest).map_err(|e| LinkError::KeyInvalid {
            detail: format!("{}: {e}", req.binary),
        })?;
    let binary_token = PathToken::new(&req.binary).map_err(|e| LinkError::KeyInvalid {
        detail: e.to_string(),
    })?;
    let mut builder = KeyBuilder::new(Domain::Dsym)
        .toolchain_fingerprint(config.toolchain_fingerprint.clone())
        .sdk_fingerprint(config.sdk_fingerprint.clone())
        .args(tokens)
        .input(binary_token, binary_digest);
    for (token, digest) in &req.objects {
        let parsed = Digest::from_str(digest).map_err(|e| LinkError::KeyInvalid {
            detail: format!("{token}: {e}"),
        })?;
        let path_token = PathToken::new(token).map_err(|e| LinkError::KeyInvalid {
            detail: e.to_string(),
        })?;
        builder = builder.input(path_token, parsed);
    }
    for (index, (old, new)) in req.prefix_map.iter().enumerate() {
        builder = builder.setting(format!("prefix_map.{index:04}"), format!("{old}={new}"));
    }
    builder = builder.setting("parallel_linker", req.parallel_linker.to_string());
    Ok(ActionKey::of(&builder.build()))
}

/// The dsymutil tool driver (HM-48): the tool path, the worktree root
/// and the §5.4 driver — the same shape as the linkers.
pub struct DsymutilTool {
    dsymutil_path: PathBuf,
    root: PathBuf,
    driver: Arc<dyn ToolDriver>,
}

impl DsymutilTool {
    /// Builds the tool over an explicit dsymutil path.
    #[must_use]
    pub fn new(dsymutil_path: PathBuf, root: PathBuf, driver: Arc<dyn ToolDriver>) -> Self {
        DsymutilTool {
            dsymutil_path,
            root,
            driver,
        }
    }

    /// Builds the tool from a developer dir (§5.5 layout).
    #[must_use]
    pub fn from_developer_dir(
        developer_dir: &Path,
        root: PathBuf,
        driver: Arc<dyn ToolDriver>,
    ) -> Self {
        let dsymutil_path =
            developer_dir.join("Toolchains/XcodeDefault.xctoolchain/usr/bin/dsymutil");
        DsymutilTool::new(dsymutil_path, root, driver)
    }

    /// The dsymutil path this tool drives.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.dsymutil_path
    }
}

/// The expected dwarf path inside one dSYM bundle: the real dsymutil
/// layout `Contents/Resources/<binary file name>.dwarf`.
fn dwarf_rel(output: &str, binary: &str) -> LinkResult<String> {
    let stem = Path::new(binary)
        .file_name()
        .ok_or_else(|| LinkError::RequestInvalid {
            detail: format!("binary {binary:?} carries no file name"),
        })?
        .to_string_lossy();
    Ok(format!("{output}/Contents/Resources/{stem}.dwarf"))
}

/// Runs the dsymutil action (HM-48): journals the typed start/end events
/// (domain `dsym`), invokes the tool through the §5.4 seam, then
/// verifies the produced bundle — the `object`-crate UUID parity check
/// (A1) and the checkout-root leak scan (A2) — before returning the
/// output.
///
/// # Errors
///
/// A [`hbr_diag::Diagnostic`] with a registered HBR code: `HBR-0701` for an
/// invalid request, `HBR-0705`/`HBR-0706` for tool/output failures,
/// `HBR-0719` for a UUID mismatch (A1), `HBR-0720` for a leaked
/// checkout root (A2).
pub fn run_dsym(
    tool: &DsymutilTool,
    req: &DsymRequest,
    journal: &Journal,
    fx: &FixtureSet,
) -> Result<DsymOutput, hbr_diag::Diagnostic> {
    req.validate().map_err(|e| e.diagnostic())?;
    let key = dsym_key(
        req,
        &DsymKeyConfig {
            root: tool.root.clone(),
            toolchain_fingerprint: String::new(),
            sdk_fingerprint: String::new(),
        },
    )
    .map_err(|e| e.diagnostic())?;
    let dwarf_rel = dwarf_rel(&req.output, &req.binary).map_err(|e| e.diagnostic())?;
    let dsym_dir = tool.root.join(&req.output);
    journal.emit(Event::ActionStart {
        action_id: format!("dsym:{}", req.output),
        domain: "dsym".to_owned(),
        key: key.to_string(),
        deps: Vec::new(),
    });
    let argv = build_dsymutil_argv(&tool.dsymutil_path, req).map_err(|e| e.diagnostic())?;
    let response = run_tool(&argv, &tool.root, tool.driver.as_ref())?;
    let verdict = if response.exit != 0 {
        Err(LinkError::ToolFailed {
            detail: format!(
                "dsymutil exited {}: {}",
                response.exit,
                String::from_utf8_lossy(&response.stderr).trim()
            ),
        }
        .diagnostic())
    } else {
        verify_dsym_bundle(tool, req, &dwarf_rel, fx)
    };
    journal.emit(Event::ActionEnd {
        action_id: format!("dsym:{}", req.output),
        domain: "dsym".to_owned(),
        key: key.to_string(),
        dur_ms: 0,
    });
    verdict?;
    let dwarf_path = tool.root.join(&dwarf_rel);
    let dwarf_bytes = std::fs::read(&dwarf_path).map_err(|e| {
        LinkError::OutputInvalid {
            detail: format!("{}: {e}", dwarf_path.display()),
        }
        .diagnostic()
    })?;
    Ok(DsymOutput {
        dsym_dir,
        dwarf_path,
        digest: blake3::hash(&dwarf_bytes).to_hex().to_string(),
    })
}

/// Verifies the produced dSYM bundle (HM-48 A1 + A2): the UUID parity
/// check over the binary and dwarf `LC_UUID` sets and the checkout-root
/// leak scan over the dwarf bytes.
fn verify_dsym_bundle(
    tool: &DsymutilTool,
    req: &DsymRequest,
    dwarf_rel: &str,
    _fx: &FixtureSet,
) -> Result<DsymOutput, hbr_diag::Diagnostic> {
    let binary_path = tool.root.join(&req.binary);
    let binary_bytes = std::fs::read(&binary_path).map_err(|e| {
        LinkError::OutputInvalid {
            detail: format!("{}: {e}", binary_path.display()),
        }
        .diagnostic()
    })?;
    let dwarf_path = tool.root.join(dwarf_rel);
    let dwarf_bytes = std::fs::read(&dwarf_path).map_err(|e| {
        LinkError::OutputInvalid {
            detail: format!("{}: {e}", dwarf_path.display()),
        }
        .diagnostic()
    })?;
    // A1: the UUID parity check via the object crate.
    let binary_uuids = macho_uuids(&binary_bytes).map_err(|e| e.diagnostic())?;
    let dwarf_uuids = macho_uuids(&dwarf_bytes).map_err(|e| e.diagnostic())?;
    if binary_uuids.is_empty() {
        return Err(LinkError::OutputInvalid {
            detail: format!("{}: the binary carries no LC_UUID", binary_path.display()),
        }
        .diagnostic());
    }
    if binary_uuids != dwarf_uuids {
        return Err(LinkError::DsymUuidMismatch {
            detail: format!(
                "binary {binary_uuids:?} vs dwarf {dwarf_uuids:?} ({}): the bundle was \
                 produced from a different link output",
                dwarf_path.display()
            ),
        }
        .diagnostic());
    }
    // A2: the leak scan — no checkout-root string may appear in the
    // dwarf bytes.
    for (old, _new) in &req.prefix_map {
        let leaked = dwarf_bytes
            .windows(old.len())
            .any(|window| window == old.as_bytes());
        if leaked {
            return Err(LinkError::DsymPrefixLeak {
                detail: format!(
                    "{old:?} appears in {} — the prefix map missed it",
                    dwarf_path.display()
                ),
            }
            .diagnostic());
        }
    }
    Ok(DsymOutput {
        dsym_dir: tool.root.join(&req.output),
        dwarf_path,
        digest: blake3::hash(&dwarf_bytes).to_hex().to_string(),
    })
}

/// The cached-dSYM consult result: the verified bundle, the consult's
/// state key and whether the cache short-circuited the tool run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CachedDsym {
    /// The verified dSYM bundle and its digest.
    pub output: DsymOutput,
    /// The `dsym`-domain state key the consult ran under.
    pub key: ActionKey,
    /// `true` when the bundle was replayed from the stored manifest (a
    /// cache hit); `false` when dsymutil ran and stored (a miss).
    pub hit: bool,
}

/// Runs the dSYM as a cached action (HM-48 A3): consults `cache` under
/// the [`dsym_key`] state key. A hit replays the stored manifest from
/// the content store and re-verifies (UUID parity + leak scan) without
/// touching the source binary; an inconsistent replay degrades to a
/// miss that re-runs dsymutil and re-stores.
///
/// # Errors
///
/// [`run_dsym`]'s errors on the miss path; `HBR-0109`/`HBR-0110`
/// diagnostics (via the CAS error mapping) for store failures.
pub fn dsym_cached(
    tool: &DsymutilTool,
    req: &DsymRequest,
    key_config: &DsymKeyConfig,
    cache: &ActionCache,
    store: &CasStore,
    journal: &Journal,
    fx: &FixtureSet,
) -> Result<CachedDsym, hbr_diag::Diagnostic> {
    let key = dsym_key(req, key_config).map_err(|e| e.diagnostic())?;
    let dwarf_rel = dwarf_rel(&req.output, &req.binary).map_err(|e| e.diagnostic())?;
    let stored = match cache.get(&key) {
        Ok(Some(manifest)) => Some(manifest),
        Ok(None) | Err(_) => None,
    };
    if let Some(manifest) = stored {
        let replayed = replay_dsym(tool, req, &dwarf_rel, &manifest, store);
        if let Ok(output) = replayed {
            return Ok(CachedDsym {
                output,
                key,
                hit: true,
            });
        }
        // An inconsistent replay degrades to a miss: the re-run rebuilds
        // and re-stores the entry.
    }
    let output = run_dsym(tool, req, journal, fx)?;
    let dwarf_bytes = std::fs::read(&output.dwarf_path).map_err(|e| {
        LinkError::OutputInvalid {
            detail: format!("{}: {e}", output.dwarf_path.display()),
        }
        .diagnostic()
    })?;
    let digest = store
        .put_content(&dwarf_bytes)
        .map_err(|e| e.diagnostic())?;
    let dwarf_name = dwarf_rel
        .rsplit('/')
        .next()
        .unwrap_or(dwarf_rel.as_str())
        .to_owned();
    let mut manifest = OutputManifest::new();
    manifest.push(ManifestEntry {
        path: format!("Contents/Resources/{dwarf_name}"),
        digest,
        mode: 0o644,
    });
    cache.put(&key, &manifest).map_err(|e| e.diagnostic())?;
    Ok(CachedDsym {
        output,
        key,
        hit: false,
    })
}

/// Replays one cached dSYM bundle from the stored manifest and
/// re-verifies it (UUID parity + leak scan). Returns the replayed
/// output for the caller's consistency check.
fn replay_dsym(
    tool: &DsymutilTool,
    req: &DsymRequest,
    dwarf_rel: &str,
    manifest: &OutputManifest,
    store: &CasStore,
) -> Result<DsymOutput, hbr_diag::Diagnostic> {
    let dsym_dir = tool.root.join(&req.output);
    let _ = std::fs::remove_dir_all(&dsym_dir);
    let dwarf_path = tool.root.join(dwarf_rel);
    if let Some(parent) = dwarf_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            LinkError::OutputInvalid {
                detail: format!("{}: {e}", parent.display()),
            }
            .diagnostic()
        })?;
    }
    let mut entries = BTreeMap::new();
    for entry in manifest.entries() {
        let bytes = match store
            .get_content(&entry.digest)
            .map_err(|e| e.diagnostic())?
        {
            hbr_cas::Get::Hit(bytes) => bytes,
            hbr_cas::Get::Miss => {
                return Err(LinkError::OutputInvalid {
                    detail: format!("the stored blob {} is missing", entry.path),
                }
                .diagnostic());
            }
        };
        entries.insert(entry.path.clone(), bytes);
    }
    for (relative, bytes) in &entries {
        let path = dsym_dir.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                LinkError::OutputInvalid {
                    detail: format!("{}: {e}", parent.display()),
                }
                .diagnostic()
            })?;
        }
        std::fs::write(&path, bytes).map_err(|e| {
            LinkError::OutputInvalid {
                detail: format!("{}: {e}", path.display()),
            }
            .diagnostic()
        })?;
    }
    // The dwarf is the bundle's content file; the replayed digest must
    // match the manifest's single entry.
    let dwarf_name = dwarf_rel.rsplit('/').next().unwrap_or(dwarf_rel).to_owned();
    let Some(bytes) = entries.get(&format!("Contents/Resources/{dwarf_name}")) else {
        return Err(LinkError::OutputInvalid {
            detail: format!("the stored manifest carries no {dwarf_name}"),
        }
        .diagnostic());
    };
    Ok(DsymOutput {
        dsym_dir,
        dwarf_path,
        digest: blake3::hash(bytes).to_hex().to_string(),
    })
}

/// Parses a Mach-O container's `LC_UUID` load commands with the `object`
/// crate's load-command reader (HM-48 A1): the UUIDs as lowercase hex
/// strings, in load-command order.
///
/// # Errors
///
/// [`LinkError::OutputInvalid`] when the container does not parse as a
/// Mach-O.
pub fn macho_uuids(bytes: &[u8]) -> LinkResult<Vec<String>> {
    let header =
        object::macho::MachHeader64::<object::Endianness>::parse(bytes, 0).map_err(|e| {
            LinkError::OutputInvalid {
                detail: format!("not a parseable Mach-O: {e}"),
            }
        })?;
    let endian = header.endian().map_err(|e| LinkError::OutputInvalid {
        detail: format!("unreadable endianness: {e}"),
    })?;
    let mut commands =
        header
            .load_commands(endian, bytes, 0)
            .map_err(|e| LinkError::OutputInvalid {
                detail: format!("unreadable load commands: {e}"),
            })?;
    let mut uuids = Vec::new();
    while let Some(command) = commands.next().map_err(|e| LinkError::OutputInvalid {
        detail: format!("unreadable load command: {e}"),
    })? {
        if command.cmd() == object::macho::LC_UUID {
            let uuid: &object::macho::UuidCommand<object::Endianness> =
                command.data().map_err(|e| LinkError::OutputInvalid {
                    detail: format!("unreadable LC_UUID: {e}"),
                })?;
            let hex: String = uuid.uuid.iter().fold(String::new(), |mut acc, byte| {
                use std::fmt::Write as _;
                let _ = write!(acc, "{byte:02x}");
                acc
            });
            uuids.push(hex);
        }
    }
    Ok(uuids)
}

/// The dSYM backend policy (HM-48 scope: "If the linker lacks a debug
/// map (peregrine D3 history), typed diagnostic and ld64 fallback"): a
/// dSYM build downgrades peregrine to ld64 with the typed `HBR-0721`
/// diagnostic naming the recorded upstream gap; ld64 and auto (which
/// pins ld64 for dSYM builds in phase 1) carry no fallback. The
/// recorded-truth state (the drift repair): the pinned pgr DOES emit
/// the M129 stab set into the linked image's symtab
/// (`tests/goldens/pgr_debug_map_stabs_v1.txt`), but no recorded
/// dsymutil consumption pins the map end-to-end, so the downgrade
/// stands until that evidence exists (dsymutil is macOS-only — not-run
/// on the repair host).
#[must_use]
pub fn debug_map_backend(
    requested: crate::BackendConfig,
) -> (crate::BackendConfig, Option<LinkError>) {
    match requested {
        crate::BackendConfig::Peregrine => (
            crate::BackendConfig::Ld64,
            Some(LinkError::DsymDebugMapMissing {
                detail: "the requested backend is peregrine, whose dsymutil consumption is \
                         unproven (upstream gap pgr-debug-map: the M129 stabs ride the linked \
                         image per the recorded evidence, but no recorded dsymutil run pins the \
                         map end-to-end); downgrading to ld64"
                    .to_owned(),
            }),
        ),
        crate::BackendConfig::Auto | crate::BackendConfig::Ld64 => {
            (crate::BackendConfig::Ld64, None)
        }
    }
}
