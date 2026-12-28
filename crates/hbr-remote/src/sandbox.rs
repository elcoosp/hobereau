//! The worker execution edge (HM-129 slice b, A2): an accepted action is
//! fetched from the CAS lane through the real [`BlobBackend`] seam, its
//! input tree is materialized into a FRESH sandbox directory under the
//! pool's root, and the command runs through the REAL
//! [`hbr_exec::ToolDriver`] spawn seam (`hbr-exec::RealDriver` — the
//! workspace's only sanctioned spawn site) with exactly the declared
//! environment (the driver clears the parent environment first, so
//! nothing leaks by accident). The sandbox is removed on EVERY exit path
//! — success, nonzero exit, refusal after creation — and a cleanup
//! failure is the typed [`RemoteError::WorkerSandbox`] (`HBR-1919`),
//! never a silent leak.
//!
//! The refusals run before any directory exists: the fingerprint gate
//! ([`WorkerAgent::accept`], slice a's `HBR-1916`) and the sandbox
//! containment check (`HBR-1918` — a working directory or output path
//! that escapes the sandbox is an invalid action, never a partial
//! execution). The decision layer is pure and unit-tested; the I/O edge
//! (fetch, materialize, spawn, remove) is exercised end-to-end by the
//! pin suite over the mock REAPI transport (the HM-98/99 T2 convention).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use prost::Message as _;

use crate::backend::BlobBackend;
use crate::digest::RemoteDigest;
use crate::error::{RemoteError, RemoteResult};
use crate::reapi::build::bazel::remote::execution::v2 as reapi;
use crate::worker::WorkerAgent;

/// The per-process serial the ephemeral directory names ride: together
/// with the pid they keep two sandboxes distinct even when the pool runs
/// several workers in one process.
static SANDBOX_SERIAL: AtomicU64 = AtomicU64::new(0);

/// The prefix of every ephemeral sandbox directory the worker creates
/// (the leak test and any operator's `ls` key on the shape).
const SANDBOX_PREFIX: &str = "hbr-sandbox-";

/// The worker's execution edge: the enrolled [`WorkerAgent`], the CAS
/// backend the inputs and outputs ride, the driver the command spawns
/// through, and the pool-configured root every ephemeral sandbox
/// directory is created under (and removed from — the leak contract).
pub struct WorkerSandbox {
    agent: WorkerAgent,
    backend: Arc<dyn BlobBackend>,
    driver: Arc<dyn hbr_exec::ToolDriver>,
    root: PathBuf,
}

/// The outcome of one cache-aware execution (HM-129 slice j): the
/// action result and whether the REAPI `ActionCache` answered it — a
/// cache hit never creates a sandbox.
#[derive(Clone, Debug, PartialEq)]
pub struct SandboxExecution {
    /// The action result the worker reports.
    pub result: reapi::ActionResult,
    /// `true` when the result came from the `ActionCache` (the wire
    /// `ExecuteResponse.cached_result` flag).
    pub cached: bool,
}

impl WorkerSandbox {
    /// Builds the edge over the workspace's real process driver
    /// ([`hbr_exec::RealDriver`]): the sandbox root must exist (the pool
    /// operator provisions it; the worker never creates the root
    /// itself).
    #[must_use]
    pub fn new(
        agent: WorkerAgent,
        backend: Arc<dyn BlobBackend>,
        root: impl Into<PathBuf>,
    ) -> Self {
        Self {
            agent,
            backend,
            driver: Arc::new(hbr_exec::RealDriver::new()),
            root: root.into(),
        }
    }

    /// Overrides the driver (the T2 fake-driver seam: the pin suites may
    /// inject a scripted driver; production always rides the real one).
    #[must_use]
    pub fn with_driver(mut self, driver: Arc<dyn hbr_exec::ToolDriver>) -> Self {
        self.driver = driver;
        self
    }

    /// The enrolled agent the fingerprint gate consults.
    #[must_use]
    pub fn agent(&self) -> &WorkerAgent {
        &self.agent
    }

    /// The pool root every sandbox directory is created under.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The digest function the CAS backend negotiated (the vocabulary
    /// the sandbox's fetches and uploads key on — the advertisement the
    /// served worker endpoint mirrors, HM-129 slice i).
    #[must_use]
    pub fn digest_function(&self) -> crate::digest::DigestFunction {
        self.backend.digest_function()
    }

    /// The `ActionCache` read verb forwarded to the CAS lane (HM-129
    /// slice j): the stored action result under the action digest, or
    /// `None` for the documented miss.
    ///
    /// # Errors
    ///
    /// As [`BlobBackend::get_action_result`].
    pub fn get_action_result(
        &self,
        action_digest: &RemoteDigest,
    ) -> RemoteResult<Option<reapi::ActionResult>> {
        self.backend.get_action_result(action_digest)
    }

    /// The `ActionCache` write verb forwarded to the CAS lane (HM-129
    /// slice j).
    ///
    /// # Errors
    ///
    /// As [`BlobBackend::update_action_result`].
    pub fn update_action_result(
        &self,
        action_digest: &RemoteDigest,
        result: &reapi::ActionResult,
    ) -> RemoteResult<()> {
        self.backend.update_action_result(action_digest, result)
    }

    /// Executes one action under the REAPI action-cache contract
    /// (HM-129 slice j): when `skip_cache_lookup` is false the lane's
    /// `ActionCache` is consulted first and a hit returns the stored
    /// result (`cached: true`) WITHOUT creating a sandbox; a miss runs
    /// the action through [`WorkerSandbox::run`] and, when
    /// `store_in_cache` is true, writes the successful result back.
    /// Refusals are never cached and a lane failure fails closed (the
    /// typed error propagates, nothing executes on an unverifiable
    /// cache).
    ///
    /// # Errors
    ///
    /// As [`WorkerSandbox::run`], plus the lane's
    /// [`BlobBackend::get_action_result`] /
    /// [`BlobBackend::update_action_result`] errors.
    pub fn execute_cached(
        &self,
        action_digest: &RemoteDigest,
        skip_cache_lookup: bool,
        store_in_cache: bool,
    ) -> RemoteResult<SandboxExecution> {
        if !skip_cache_lookup && let Some(result) = self.backend.get_action_result(action_digest)? {
            return Ok(SandboxExecution {
                result,
                cached: true,
            });
        }
        let result = self.run(action_digest)?;
        if store_in_cache {
            self.backend.update_action_result(action_digest, &result)?;
        }
        Ok(SandboxExecution {
            result,
            cached: false,
        })
    }

    /// Executes one action: fetches the `Action` and its `Command` from
    /// the CAS lane, refuses mismatches and escapes BEFORE any directory
    /// exists, materializes the input tree into a fresh sandbox, spawns
    /// the command through the real driver seam, collects the declared
    /// outputs into the CAS, and removes the sandbox — on every exit
    /// path.
    ///
    /// # Errors
    ///
    /// [`RemoteError::WorkerFingerprint`] (`HBR-1916`) when the command's
    /// platform properties disagree with the agent's advertisement;
    /// [`RemoteError::WorkerSandboxEscape`] (`HBR-1918`) when a working
    /// directory or output path escapes the sandbox;
    /// [`RemoteError::ResponseInvalid`] when the action vocabulary is
    /// missing or malformed;
    /// [`RemoteError::ExecFailed`] (`HBR-1913`) when the command cannot
    /// run or a declared output was not produced;
    /// [`RemoteError::WorkerSandbox`] (`HBR-1919`) when the sandbox
    /// directory cannot be created or removed. A nonzero command exit is
    /// NOT an error: it rides the result's `exit_code` (the REAPI
    /// contract).
    pub fn run(&self, action_digest: &RemoteDigest) -> RemoteResult<reapi::ActionResult> {
        let action_bytes = self.fetch_blob(&reapi::Digest {
            hash: action_digest.hash.clone(),
            size_bytes: i64::try_from(action_digest.size).unwrap_or(i64::MAX),
        })?;
        let action = reapi::Action::decode(action_bytes.as_slice()).map_err(|source| {
            RemoteError::ResponseInvalid {
                detail: format!("the action blob does not decode: {source}"),
            }
        })?;
        let command_bytes =
            self.fetch_blob(action.command_digest.as_ref().ok_or_else(|| {
                RemoteError::ResponseInvalid {
                    detail: "the action names no command digest".to_owned(),
                }
            })?)?;
        let command = reapi::Command::decode(command_bytes.as_slice()).map_err(|source| {
            RemoteError::ResponseInvalid {
                detail: format!("the command blob does not decode: {source}"),
            }
        })?;

        // The refusals run before any sandbox exists: the fingerprint
        // gate first (slice a), then the containment check.
        let required: Vec<(String, String)> = command
            .platform
            .iter()
            .flat_map(|platform| platform.properties.iter())
            .map(|property| (property.name.clone(), property.value.clone()))
            .collect();
        self.agent.accept(&required)?;
        let working_directory = command.working_directory.clone();
        if !working_directory.is_empty() && !is_inside_sandbox(&working_directory) {
            return Err(RemoteError::WorkerSandboxEscape {
                detail: format!("the working directory {working_directory} escapes the sandbox"),
            });
        }
        for output in &command.output_paths {
            if output.is_empty() || !is_inside_sandbox(output) {
                return Err(RemoteError::WorkerSandboxEscape {
                    detail: format!("the output path {output} escapes the sandbox"),
                });
            }
        }
        for output in legacy_output_directories(&command) {
            if output.is_empty() || !is_inside_sandbox(&output) {
                return Err(RemoteError::WorkerSandboxEscape {
                    detail: format!("the output directory path {output} escapes the sandbox"),
                });
            }
        }

        let timeout = duration_of(action.timeout.as_ref())?;
        let sandbox = self.fresh_dir()?;
        let result = self.execute_in(&sandbox, &action, &command, timeout);
        // The leak contract: the sandbox is removed on EVERY exit path,
        // and a failed removal is the typed refusal — the pin's leak test
        // fails loudly, never silently.
        if let Err(remove_error) = std::fs::remove_dir_all(&sandbox) {
            return Err(RemoteError::WorkerSandbox {
                detail: format!(
                    "the sandbox {} could not be removed: {remove_error}",
                    sandbox.display()
                ),
            });
        }
        result
    }

    /// The execution half: materialize, spawn, collect. Runs only after
    /// the refusals passed and the sandbox directory exists; the caller
    /// owns the cleanup.
    fn execute_in(
        &self,
        sandbox: &Path,
        action: &reapi::Action,
        command: &reapi::Command,
        timeout: Option<Duration>,
    ) -> RemoteResult<reapi::ActionResult> {
        let root_digest =
            action
                .input_root_digest
                .as_ref()
                .ok_or_else(|| RemoteError::ResponseInvalid {
                    detail: "the action names no input root digest".to_owned(),
                })?;
        self.materialize(sandbox, 0, root_digest)?;

        let working_directory = &command.working_directory;
        let cwd = if working_directory.is_empty() {
            sandbox.to_path_buf()
        } else {
            let joined = sandbox.join(working_directory);
            std::fs::create_dir_all(&joined).map_err(|error| RemoteError::WorkerSandbox {
                detail: format!(
                    "the working directory {} cannot be created: {error}",
                    joined.display()
                ),
            })?;
            // An input symlink may name the working directory: resolve it
            // and verify the real directory stays inside the sandbox
            // before the child is allowed to chdir there.
            ensure_inside_sandbox(sandbox, &joined, working_directory)?;
            joined
        };

        // The clean environment: exactly the declared variables ride the
        // request — the real driver clears the parent environment before
        // applying them, so nothing else reaches the child.
        let mut env = BTreeMap::new();
        for variable in &command.environment_variables {
            let _ = env.insert(variable.name.clone(), variable.value.clone());
        }
        let request = hbr_exec::ToolRequest {
            argv: command.arguments.clone(),
            env,
            cwd,
            stdin: None,
            timeout,
            limits: hbr_exec::Limits::default(),
            tag: format!("hbr-worker-sandbox-{}", action_digest_tag(action)),
        };
        let response = self
            .driver
            .run(&request)
            .map_err(|diagnostic| RemoteError::ExecFailed {
                detail: format!("the command could not run in the sandbox: {diagnostic:?}"),
            })?;

        // The declared outputs: every one must exist after the run (the
        // REAPI contract — a worker fails the action otherwise); files
        // upload under their digests, directories collect as a REAPI
        // `Tree`. Both the modern `output_paths` (files OR directories)
        // and the deprecated `output_directories` vocabulary are honored.
        let mut output_files = Vec::new();
        let mut output_directories = Vec::new();
        let mut collected: BTreeSet<String> = BTreeSet::new();
        for path in &command.output_paths {
            match self.collect_declared_output(sandbox, path, false)? {
                CollectedOutput::File(file) => output_files.push(file),
                CollectedOutput::Directory(directory) => {
                    collected.insert(path.clone());
                    output_directories.push(directory);
                }
            }
        }
        for path in legacy_output_directories(command) {
            if collected.contains(&path) {
                continue;
            }
            match self.collect_declared_output(sandbox, &path, true)? {
                CollectedOutput::Directory(directory) => output_directories.push(directory),
                CollectedOutput::File(_) => {
                    return Err(RemoteError::ResponseInvalid {
                        detail: format!("the declared output directory {path} is a file"),
                    });
                }
            }
        }

        Ok(reapi::ActionResult {
            exit_code: response.exit,
            stdout_raw: response.stdout,
            stderr_raw: response.stderr,
            output_files,
            output_directories,
            ..reapi::ActionResult::default()
        })
    }

    /// Materializes the input tree under `base`: each `Directory` proto
    /// is fetched by digest, its files written (the executable bit
    /// restored where the tree carries it), its child directories
    /// recursed, and its symlink nodes created with their declared
    /// target. Every node name is a plain basename, no two nodes claim
    /// the same name, and every symlink target stays inside the sandbox
    /// — validated before a byte is written. The backend verifies every
    /// fetch against its digest (the cache lane's A1 discipline).
    fn materialize(
        &self,
        base: &Path,
        rel_depth: usize,
        directory_digest: &reapi::Digest,
    ) -> RemoteResult<()> {
        let bytes = self.fetch_blob(directory_digest)?;
        let directory = reapi::Directory::decode(bytes.as_slice()).map_err(|source| {
            RemoteError::ResponseInvalid {
                detail: format!("a directory proto does not decode: {source}"),
            }
        })?;
        validate_directory_nodes(&directory, rel_depth)?;
        for file in &directory.files {
            let digest = file
                .digest
                .as_ref()
                .ok_or_else(|| RemoteError::ResponseInvalid {
                    detail: format!("the file node {} names no digest", file.name),
                })?;
            let contents = self.fetch_blob(digest)?;
            let target = node_target(base, &file.name)?;
            std::fs::write(&target, &contents).map_err(|error| RemoteError::WorkerSandbox {
                detail: format!(
                    "the input {} cannot be materialized: {error}",
                    target.display()
                ),
            })?;
            if file.is_executable {
                set_executable(&target);
            }
        }
        for child in &directory.directories {
            let digest = child
                .digest
                .as_ref()
                .ok_or_else(|| RemoteError::ResponseInvalid {
                    detail: format!("the directory node {} names no digest", child.name),
                })?;
            let target = node_target(base, &child.name)?;
            std::fs::create_dir(&target).map_err(|error| RemoteError::WorkerSandbox {
                detail: format!(
                    "the input directory {} cannot be created: {error}",
                    target.display()
                ),
            })?;
            self.materialize(&target, rel_depth + 1, digest)?;
        }
        for symlink in &directory.symlinks {
            let target = node_target(base, &symlink.name)?;
            create_symlink(&symlink.target, &target).map_err(|error| {
                RemoteError::WorkerSandbox {
                    detail: format!(
                        "the input symlink {} cannot be created: {error}",
                        target.display()
                    ),
                }
            })?;
        }
        Ok(())
    }

    /// Collects one declared output into the CAS: a regular file uploads
    /// its bytes under their digest; a directory collects as a REAPI
    /// `Tree`. `require_directory` is true for the deprecated
    /// `output_directories` vocabulary (a file there is an invalid
    /// action, never silently reported as a file).
    fn collect_declared_output(
        &self,
        sandbox: &Path,
        path: &str,
        require_directory: bool,
    ) -> RemoteResult<CollectedOutput> {
        let target = contained_node(sandbox, path)?;
        let metadata =
            std::fs::symlink_metadata(&target).map_err(|error| RemoteError::WorkerSandbox {
                detail: format!("the output {path} cannot be inspected: {error}"),
            })?;
        if metadata.is_dir() {
            let tree = self.collect_directory_tree(&target)?;
            let tree_bytes = tree.encode_to_vec();
            let tree_identity = RemoteDigest::of(self.backend.digest_function(), &tree_bytes);
            self.backend.put(&tree_identity.hash, &tree_bytes)?;
            let root = tree.root.as_ref().expect("a collected tree carries a root");
            let root_bytes = root.encode_to_vec();
            let root_identity = RemoteDigest::of(self.backend.digest_function(), &root_bytes);
            self.backend.put(&root_identity.hash, &root_bytes)?;
            Ok(CollectedOutput::Directory(reapi::OutputDirectory {
                path: path.to_owned(),
                tree_digest: Some(wire_digest(&tree_identity)),
                is_topologically_sorted: false,
                root_directory_digest: Some(wire_digest(&root_identity)),
            }))
        } else if metadata.is_file() && !require_directory {
            let bytes = std::fs::read(&target).map_err(|error| RemoteError::WorkerSandbox {
                detail: format!("the output {path} cannot be read: {error}"),
            })?;
            let identity = RemoteDigest::of(self.backend.digest_function(), &bytes);
            self.backend.put(&identity.hash, &bytes)?;
            Ok(CollectedOutput::File(reapi::OutputFile {
                path: path.to_owned(),
                digest: Some(wire_digest(&identity)),
                is_executable: is_executable(&target),
                contents: Vec::new(),
                node_properties: None,
            }))
        } else if metadata.is_file() {
            Err(RemoteError::ResponseInvalid {
                detail: format!("the declared output directory {path} is a file"),
            })
        } else {
            Err(RemoteError::ExecFailed {
                detail: format!("the declared output {path} was not produced"),
            })
        }
    }

    /// Collects one produced directory into a REAPI `Tree`: every file
    /// uploads under its digest, every child directory recurses (and
    /// embeds its proto into `children`), and every nested symlink is
    /// RECORDED by name and target — never followed, so the worker can
    /// not read host bytes through an output symlink.
    fn collect_directory_tree(&self, directory: &Path) -> RemoteResult<reapi::Tree> {
        let mut children = Vec::new();
        let root = self.collect_directory_node(directory, &mut children)?;
        Ok(reapi::Tree {
            root: Some(root),
            children,
        })
    }

    /// Recurses one produced directory, appending each non-root child
    /// directory to `children` (the `Tree.children` list).
    fn collect_directory_node(
        &self,
        directory: &Path,
        children: &mut Vec<reapi::Directory>,
    ) -> RemoteResult<reapi::Directory> {
        let read_error = |error: std::io::Error| RemoteError::WorkerSandbox {
            detail: format!(
                "the output directory {} cannot be read: {error}",
                directory.display()
            ),
        };
        let mut entries: Vec<std::fs::DirEntry> = std::fs::read_dir(directory)
            .map_err(read_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(read_error)?;
        entries.sort_by_key(std::fs::DirEntry::file_name);
        let mut files = Vec::new();
        let mut directories = Vec::new();
        let mut symlinks = Vec::new();
        for entry in entries {
            let path = entry.path();
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| RemoteError::WorkerSandbox {
                    detail: format!(
                        "an output entry name under {} is not UTF-8",
                        directory.display()
                    ),
                })?;
            let metadata =
                std::fs::symlink_metadata(&path).map_err(|error| RemoteError::WorkerSandbox {
                    detail: format!(
                        "the output entry {} cannot be inspected: {error}",
                        path.display()
                    ),
                })?;
            if metadata.file_type().is_symlink() {
                let target = std::fs::read_link(&path)
                    .map_err(|error| RemoteError::WorkerSandbox {
                        detail: format!(
                            "the output symlink {} cannot be read: {error}",
                            path.display()
                        ),
                    })?
                    .to_str()
                    .map(str::to_owned)
                    .ok_or_else(|| RemoteError::WorkerSandbox {
                        detail: format!(
                            "the output symlink {} has a non-UTF-8 target",
                            path.display()
                        ),
                    })?;
                symlinks.push(reapi::SymlinkNode {
                    name,
                    target,
                    node_properties: None,
                });
            } else if metadata.is_dir() {
                let child = self.collect_directory_node(&path, children)?;
                let child_bytes = child.encode_to_vec();
                let identity = RemoteDigest::of(self.backend.digest_function(), &child_bytes);
                self.backend.put(&identity.hash, &child_bytes)?;
                children.push(child);
                directories.push(reapi::DirectoryNode {
                    name,
                    digest: Some(wire_digest(&identity)),
                });
            } else if metadata.is_file() {
                let bytes = std::fs::read(&path).map_err(|error| RemoteError::WorkerSandbox {
                    detail: format!("the output file {} cannot be read: {error}", path.display()),
                })?;
                let identity = RemoteDigest::of(self.backend.digest_function(), &bytes);
                self.backend.put(&identity.hash, &bytes)?;
                files.push(reapi::FileNode {
                    name,
                    digest: Some(wire_digest(&identity)),
                    is_executable: is_executable(&path),
                    node_properties: None,
                });
            } else {
                return Err(RemoteError::WorkerSandbox {
                    detail: format!(
                        "the output entry {} is neither a file, a directory nor a symlink",
                        path.display()
                    ),
                });
            }
        }
        files.sort_by(|first, second| first.name.cmp(&second.name));
        directories.sort_by(|first, second| first.name.cmp(&second.name));
        symlinks.sort_by(|first, second| first.name.cmp(&second.name));
        Ok(reapi::Directory {
            files,
            directories,
            symlinks,
            node_properties: None,
        })
    }

    /// Fetches one blob through the real backend seam. An honest miss is
    /// the invalid-action refusal naming the digest — a queued action
    /// whose vocabulary is absent never runs on a guessed input.
    fn fetch_blob(&self, digest: &reapi::Digest) -> RemoteResult<Vec<u8>> {
        let size = u64::try_from(digest.size_bytes).unwrap_or(u64::MAX);
        self.backend
            .fetch(&digest.hash, size)?
            .ok_or_else(|| RemoteError::ResponseInvalid {
                detail: format!(
                    "the CAS does not hold the blob {} the action names",
                    digest.hash
                ),
            })
    }

    /// Creates one fresh ephemeral directory under the pool root. The
    /// pid plus a per-process serial keep concurrent workers distinct.
    fn fresh_dir(&self) -> RemoteResult<PathBuf> {
        let serial = SANDBOX_SERIAL.fetch_add(1, Ordering::Relaxed);
        let dir = self.root.join(sandbox_dir_name(std::process::id(), serial));
        // `create_dir`, never `create_dir_all`: a leftover directory
        // under the same name (a recycled pid after a crash) must refuse
        // typed rather than be silently reused with stale contents.
        std::fs::create_dir(&dir).map_err(|error| RemoteError::WorkerSandbox {
            detail: format!(
                "the sandbox root {} cannot hold a new sandbox: {error}",
                self.root.display()
            ),
        })?;
        Ok(dir)
    }
}

/// The ephemeral directory's name: the pid plus the per-process serial
/// keep concurrent sandboxes distinct (pure, so the shape is T1-tested).
fn sandbox_dir_name(pid: u32, serial: u64) -> String {
    format!("{SANDBOX_PREFIX}{pid}-{serial}")
}

/// A REAPI input-tree node name must be one plain basename: non-empty,
/// relative, no separator, no parent or current-directory component — a
/// hostile Directory proto cannot steer materialization outside the
/// sandbox.
fn is_safe_node_name(name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    let mut components = Path::new(name).components();
    matches!(components.next(), Some(std::path::Component::Normal(_)))
        && components.next().is_none()
}

/// The materialization target of one input-tree node: its name is
/// validated as a single basename BEFORE any write can happen, and an
/// escape is the typed `HBR-1918` refusal.
fn node_target(base: &Path, name: &str) -> RemoteResult<PathBuf> {
    if !is_safe_node_name(name) {
        return Err(RemoteError::WorkerSandboxEscape {
            detail: format!("the input tree node {name:?} escapes the sandbox"),
        });
    }
    Ok(base.join(name))
}

/// Resolves one declared output inside the sandbox, fail-closed: a
/// symlinked output (or a path traversing a symlinked directory) is an
/// `HBR-1918` escape — the worker never reads host bytes into the CAS;
/// a missing output stays the execution failure it always was. The
/// node kind (file or directory) is the caller's decision.
fn contained_node(sandbox: &Path, path: &str) -> RemoteResult<PathBuf> {
    let target = sandbox.join(path);
    let metadata = match std::fs::symlink_metadata(&target) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(RemoteError::ExecFailed {
                detail: format!("the declared output {path} was not produced"),
            });
        }
        Err(error) => {
            return Err(RemoteError::WorkerSandbox {
                detail: format!("the output {path} cannot be inspected: {error}"),
            });
        }
    };
    if metadata.file_type().is_symlink() {
        return Err(RemoteError::WorkerSandboxEscape {
            detail: format!("the output path {path} is a symlink that escapes the sandbox"),
        });
    }
    let root = std::fs::canonicalize(sandbox).map_err(|error| RemoteError::WorkerSandbox {
        detail: format!(
            "the sandbox {} cannot be resolved: {error}",
            sandbox.display()
        ),
    })?;
    let parent = target
        .parent()
        .ok_or_else(|| RemoteError::WorkerSandboxEscape {
            detail: format!("the output path {path} escapes the sandbox"),
        })?;
    let resolved_parent =
        std::fs::canonicalize(parent).map_err(|error| RemoteError::WorkerSandbox {
            detail: format!("the output path {path} cannot be resolved: {error}"),
        })?;
    if !resolved_parent.starts_with(&root) {
        return Err(RemoteError::WorkerSandboxEscape {
            detail: format!("the output path {path} escapes the sandbox"),
        });
    }
    Ok(target)
}

/// One declared output the worker collected: a file result or a
/// directory `Tree` result.
enum CollectedOutput {
    File(reapi::OutputFile),
    Directory(reapi::OutputDirectory),
}

/// Verifies that `target` (a working directory resolved after input
/// materialization, symlinks included) really resolves inside the
/// sandbox root.
fn ensure_inside_sandbox(sandbox: &Path, target: &Path, label: &str) -> RemoteResult<()> {
    let root = std::fs::canonicalize(sandbox).map_err(|error| RemoteError::WorkerSandbox {
        detail: format!(
            "the sandbox {} cannot be resolved: {error}",
            sandbox.display()
        ),
    })?;
    let resolved = std::fs::canonicalize(target).map_err(|error| RemoteError::WorkerSandbox {
        detail: format!("the working directory {label} cannot be resolved: {error}"),
    })?;
    if !resolved.starts_with(&root) {
        return Err(RemoteError::WorkerSandboxEscape {
            detail: format!("the working directory {label} escapes the sandbox"),
        });
    }
    Ok(())
}

/// Validates every node of one input `Directory` BEFORE a byte is
/// written: each name is a plain basename, no two nodes claim the same
/// name, and every symlink target stays inside the sandbox given the
/// directory's depth below the sandbox root.
fn validate_directory_nodes(directory: &reapi::Directory, rel_depth: usize) -> RemoteResult<()> {
    let mut names: BTreeSet<&str> = BTreeSet::new();
    for file in &directory.files {
        claim_node_name(&mut names, &file.name)?;
    }
    for child in &directory.directories {
        claim_node_name(&mut names, &child.name)?;
    }
    for symlink in &directory.symlinks {
        claim_node_name(&mut names, &symlink.name)?;
        if !symlink_target_is_contained(rel_depth, &symlink.target) {
            return Err(RemoteError::WorkerSandboxEscape {
                detail: format!(
                    "the input symlink {} -> {} escapes the sandbox",
                    symlink.name, symlink.target
                ),
            });
        }
    }
    Ok(())
}

/// Claims one input-tree node name in the directory's name set: a safe
/// basename, never a duplicate.
fn claim_node_name<'a>(names: &mut BTreeSet<&'a str>, name: &'a str) -> RemoteResult<()> {
    if !is_safe_node_name(name) {
        return Err(RemoteError::WorkerSandboxEscape {
            detail: format!("the input tree node {name:?} escapes the sandbox"),
        });
    }
    if !names.insert(name) {
        return Err(RemoteError::ResponseInvalid {
            detail: format!("the input tree names {name:?} twice in one directory"),
        });
    }
    Ok(())
}

/// Whether a symlink target stays inside the sandbox: given the depth of
/// the directory holding the link (0 = the sandbox root), a relative
/// target may climb with `..` but never above the sandbox root, and an
/// absolute target always escapes. Pure, so the shapes are T1-tested.
fn symlink_target_is_contained(link_dir_depth: usize, target: &str) -> bool {
    if target.is_empty() {
        return false;
    }
    let path = Path::new(target);
    if path.is_absolute() {
        return false;
    }
    let mut depth = isize::try_from(link_dir_depth).unwrap_or(isize::MAX);
    for component in path.components() {
        match component {
            std::path::Component::Normal(_) => depth = depth.saturating_add(1),
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            std::path::Component::RootDir | std::path::Component::Prefix(_) => return false,
        }
    }
    true
}

/// Creates one input symlink (Unix); elsewhere the node is a typed
/// refusal rather than a silent skip.
#[cfg(unix)]
fn create_symlink(target: &str, path: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, path)
}

#[cfg(not(unix))]
fn create_symlink(_target: &str, _path: &Path) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "input symlink nodes are not supported on this platform",
    ))
}

/// The REAPI wire digest of a computed identity.
fn wire_digest(identity: &RemoteDigest) -> reapi::Digest {
    reapi::Digest {
        hash: identity.hash.clone(),
        size_bytes: i64::try_from(identity.size).unwrap_or(i64::MAX),
    }
}

/// The deprecated `Command.output_directories` field (REAPI v2 tag 4),
/// read from the encoded command: the generated proto marks the field
/// with `#[deprecated]`, but honoring it keeps an older client's
/// directory outputs from being silently dropped. Pure, so the wire
/// scan is T1-tested.
fn legacy_output_directories(command: &reapi::Command) -> Vec<String> {
    let bytes = command.encode_to_vec();
    let mut directories = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        let Some((tag, next)) = varint(&bytes, index) else {
            break;
        };
        index = next;
        match tag & 7 {
            0 => {
                let Some((_, after)) = varint(&bytes, index) else {
                    break;
                };
                index = after;
            }
            1 => index = index.saturating_add(8),
            2 => {
                let Some((length, after)) = varint(&bytes, index) else {
                    break;
                };
                let Ok(length) = usize::try_from(length) else {
                    break;
                };
                let Some(end) = after.checked_add(length).filter(|end| *end <= bytes.len()) else {
                    break;
                };
                if tag >> 3 == 4
                    && let Ok(text) = std::str::from_utf8(&bytes[after..end])
                {
                    directories.push(text.to_owned());
                }
                index = end;
            }
            5 => index = index.saturating_add(4),
            _ => break,
        }
    }
    directories
}

/// Reads one protobuf varint starting at `index`.
fn varint(bytes: &[u8], mut index: usize) -> Option<(u64, usize)> {
    let mut value: u64 = 0;
    let mut shift = 0u32;
    loop {
        let byte = *bytes.get(index)?;
        index += 1;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some((value, index));
        }
        shift += 7;
        if shift >= 64 {
            return None;
        }
    }
}

/// The containment check (the `HBR-1918` gate): a path stays inside the
/// sandbox when it is relative and names no parent or current-directory
/// component. An empty path is the caller's decision (the working
/// directory may be the sandbox root; an output path may not).
fn is_inside_sandbox(path: &str) -> bool {
    let path = Path::new(path);
    if path.is_absolute() {
        return false;
    }
    path.components().all(|component| {
        !matches!(
            component,
            std::path::Component::ParentDir | std::path::Component::CurDir
        )
    })
}

/// The wire duration conversion: a negative or out-of-range timeout is
/// an invalid action, never a guessed budget.
fn duration_of(timeout: Option<&prost_types::Duration>) -> RemoteResult<Option<Duration>> {
    let Some(timeout) = timeout else {
        return Ok(None);
    };
    if timeout.seconds < 0 || timeout.nanos < 0 || timeout.nanos >= 1_000_000_000 {
        return Err(RemoteError::ResponseInvalid {
            detail: format!(
                "the action timeout {}s {}ns is negative or out of range",
                timeout.seconds, timeout.nanos
            ),
        });
    }
    let seconds = u64::try_from(timeout.seconds).unwrap_or(u64::MAX);
    let nanos = u32::try_from(timeout.nanos).unwrap_or(0);
    Ok(Some(Duration::new(seconds, nanos)))
}

/// The executable bit of a produced output, read from the filesystem
/// where the platform carries one (Unix); elsewhere the bit is unset.
#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|metadata| metadata.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(_path: &Path) -> bool {
    false
}

/// Restores the executable bit of a materialized input (Unix only; the
/// tree's `is_executable` flag is the only source of the bit).
#[cfg(unix)]
fn set_executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(metadata) = std::fs::metadata(path) {
        let mut permissions = metadata.permissions();
        permissions.set_mode(permissions.mode() | 0o111);
        let _ = std::fs::set_permissions(path, permissions);
    }
}

#[cfg(not(unix))]
fn set_executable(_path: &Path) {}

/// The tag the sandbox request rides: the action's digest prefix, so a
/// journal names which action a spawn belonged to.
fn action_digest_tag(action: &reapi::Action) -> String {
    action.command_digest.as_ref().map_or_else(
        || "no-command".to_owned(),
        |digest| digest.hash.chars().take(12).collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cache-only backend for the `execute_cached` T1 units: answers
    /// the action-cache lookup with a scripted outcome and fails every
    /// blob verb (a cache hit must never reach the CAS or a sandbox).
    struct CacheOnlyBackend {
        cached: Option<reapi::ActionResult>,
        lookup_fails: bool,
        lookups: std::sync::atomic::AtomicUsize,
        updates: std::sync::atomic::AtomicUsize,
    }

    impl CacheOnlyBackend {
        fn hit(result: reapi::ActionResult) -> Self {
            Self {
                cached: Some(result),
                lookup_fails: false,
                lookups: std::sync::atomic::AtomicUsize::new(0),
                updates: std::sync::atomic::AtomicUsize::new(0),
            }
        }

        fn failing() -> Self {
            Self {
                cached: None,
                lookup_fails: true,
                lookups: std::sync::atomic::AtomicUsize::new(0),
                updates: std::sync::atomic::AtomicUsize::new(0),
            }
        }
    }

    impl BlobBackend for CacheOnlyBackend {
        fn digest_function(&self) -> crate::digest::DigestFunction {
            crate::digest::DigestFunction::Blake3
        }

        fn fetch(&self, _hash_hex: &str, _size: u64) -> RemoteResult<Option<Vec<u8>>> {
            Err(RemoteError::BackendUnreachable {
                detail: String::from("the CAS lane is unreachable"),
            })
        }

        fn contains(&self, _hash_hex: &str, _size: u64) -> RemoteResult<bool> {
            Err(RemoteError::BackendUnreachable {
                detail: String::from("the CAS lane is unreachable"),
            })
        }

        fn put(&self, _hash_hex: &str, _bytes: &[u8]) -> RemoteResult<()> {
            Err(RemoteError::BackendUnreachable {
                detail: String::from("the CAS lane is unreachable"),
            })
        }

        fn get_action_result(
            &self,
            _action_digest: &RemoteDigest,
        ) -> RemoteResult<Option<reapi::ActionResult>> {
            let _ = self
                .lookups
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if self.lookup_fails {
                return Err(RemoteError::BackendUnreachable {
                    detail: String::from("the action-cache lane is unreachable"),
                });
            }
            Ok(self.cached.clone())
        }

        fn update_action_result(
            &self,
            _action_digest: &RemoteDigest,
            _result: &reapi::ActionResult,
        ) -> RemoteResult<()> {
            let _ = self
                .updates
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Ok(())
        }
    }

    fn test_agent() -> WorkerAgent {
        WorkerAgent::from_fingerprints(hbr_toolchain::Fingerprints {
            toolchain: String::from("tc-digest"),
            sdk: None,
        })
    }

    fn test_digest() -> RemoteDigest {
        RemoteDigest {
            hash: String::from("abc123"),
            size: 7,
        }
    }

    /// T1 (pure logic + fake backend): an action-cache hit answers the
    /// stored result with `cached: true`, consults the cache once, and
    /// creates NO sandbox directory (the root stays empty).
    #[test]
    fn the_cache_hit_never_creates_a_sandbox() {
        let root = tempfile::tempdir().expect("root created");
        let backend = Arc::new(CacheOnlyBackend::hit(reapi::ActionResult {
            exit_code: 5,
            ..reapi::ActionResult::default()
        }));
        let sandbox = WorkerSandbox::new(test_agent(), Arc::clone(&backend) as _, root.path());
        let executed = sandbox
            .execute_cached(&test_digest(), false, true)
            .expect("the cache hit answers");
        assert!(executed.cached, "the hit is reported as cached");
        assert_eq!(executed.result.exit_code, 5);
        assert_eq!(
            backend.lookups.load(std::sync::atomic::Ordering::Relaxed),
            1,
            "the cache was consulted exactly once"
        );
        assert_eq!(
            backend.updates.load(std::sync::atomic::Ordering::Relaxed),
            0,
            "a hit is not written back"
        );
        assert_eq!(
            std::fs::read_dir(root.path())
                .expect("root readable")
                .count(),
            0,
            "a cache hit creates no sandbox"
        );
    }

    /// T1 (pure logic + fake backend): `skip_cache_lookup` bypasses the
    /// stored result entirely — the cache is never consulted and the
    /// execution path runs (the unreachable CAS refuses typed).
    #[test]
    fn skipping_the_cache_bypasses_the_stored_result() {
        let root = tempfile::tempdir().expect("root created");
        let backend = Arc::new(CacheOnlyBackend::hit(reapi::ActionResult {
            exit_code: 0,
            ..reapi::ActionResult::default()
        }));
        let sandbox = WorkerSandbox::new(test_agent(), Arc::clone(&backend) as _, root.path());
        let error = sandbox
            .execute_cached(&test_digest(), true, true)
            .expect_err("the skip path runs the execution (the CAS refuses)");
        assert!(
            matches!(error, RemoteError::BackendUnreachable { .. }),
            "the execution path was taken: {error:?}"
        );
        assert_eq!(
            backend.lookups.load(std::sync::atomic::Ordering::Relaxed),
            0,
            "skip_cache_lookup never consults the action cache"
        );
        assert_eq!(
            std::fs::read_dir(root.path())
                .expect("root readable")
                .count(),
            0,
            "the failed lookup path created no sandbox"
        );
    }

    /// T1 (pure logic + fake backend): a cache-lane failure fails CLOSED
    /// — the typed error propagates and nothing executes.
    #[test]
    fn a_cache_lane_failure_fails_closed_in_the_sandbox() {
        let root = tempfile::tempdir().expect("root created");
        let backend = Arc::new(CacheOnlyBackend::failing());
        let sandbox = WorkerSandbox::new(test_agent(), Arc::clone(&backend) as _, root.path());
        let error = sandbox
            .execute_cached(&test_digest(), false, true)
            .expect_err("the unreachable cache refuses");
        assert!(
            matches!(error, RemoteError::BackendUnreachable { .. }),
            "the lane failure propagates typed: {error:?}"
        );
        assert_eq!(
            std::fs::read_dir(root.path())
                .expect("root readable")
                .count(),
            0,
            "the fail-closed lookup created no sandbox"
        );
    }

    /// T1 (pure logic): the containment check — relative paths inside
    /// pass, absolute paths, parent components and current-directory
    /// components refuse.
    #[test]
    fn the_containment_check_refuses_every_escape_shape() {
        assert!(is_inside_sandbox("src"));
        assert!(is_inside_sandbox("out/intermediate.o"));
        assert!(is_inside_sandbox("deep/nested/dir/file"));
        assert!(!is_inside_sandbox("/tmp/absolute"), "absolute refuses");
        assert!(!is_inside_sandbox("../outside"), "parent refuses");
        assert!(
            !is_inside_sandbox("src/../escape"),
            "embedded parent refuses"
        );
        assert!(!is_inside_sandbox("./here"), "current-directory refuses");
    }

    /// T1 (pure logic): an empty working directory is the sandbox root
    /// (the REAPI contract), an empty output path is never inside.
    #[test]
    fn the_empty_workdir_is_the_root_but_not_an_output() {
        // The shape check passes the empty path (it names no component);
        // the working-directory branch treats it as the sandbox root,
        // the output loop refuses it by its own is_empty guard.
        assert!(is_inside_sandbox(""));
    }

    /// T1 (pure logic): the duration conversion — the absent timeout is
    /// no budget, a valid wire duration converts, negative and
    /// out-of-range nanos refuse typed.
    #[test]
    fn the_duration_conversion_is_total_and_typed() {
        assert!(duration_of(None).expect("absent converts").is_none());
        let valid = prost_types::Duration {
            seconds: 90,
            nanos: 500_000_000,
        };
        assert_eq!(
            duration_of(Some(&valid))
                .expect("valid converts")
                .expect("some budget"),
            Duration::from_millis(90_500)
        );
        for invalid in [
            prost_types::Duration {
                seconds: -1,
                nanos: 0,
            },
            prost_types::Duration {
                seconds: 1,
                nanos: -1,
            },
            prost_types::Duration {
                seconds: 1,
                nanos: 1_000_000_000,
            },
        ] {
            assert!(
                matches!(
                    duration_of(Some(&invalid)),
                    Err(RemoteError::ResponseInvalid { .. })
                ),
                "the invalid timeout refuses: {invalid:?}"
            );
        }
    }

    /// T1 (pure logic): the ephemeral naming — two serials differ, the
    /// prefix is stable (the leak test and the operator key on it).
    #[test]
    fn the_ephemeral_names_are_serialized() {
        let first = SANDBOX_SERIAL.fetch_add(1, Ordering::Relaxed);
        let second = SANDBOX_SERIAL.fetch_add(1, Ordering::Relaxed);
        assert_ne!(first, second, "two sandboxes never share a serial");
        assert!(SANDBOX_PREFIX.starts_with("hbr-"));
        assert_ne!(
            sandbox_dir_name(42, first),
            sandbox_dir_name(42, second),
            "the directory names carry the serial"
        );
        assert_ne!(
            sandbox_dir_name(42, 1),
            sandbox_dir_name(43, 1),
            "the directory names carry the pid"
        );
    }

    /// T1 (pure logic): only a single plain basename is a safe input
    /// tree node — empty, parent, absolute, nested and current-directory
    /// names all refuse.
    #[test]
    fn the_input_node_names_are_basenames_only() {
        for safe in ["main.swift", "a.o", "dir", "with space.txt"] {
            assert!(is_safe_node_name(safe), "{safe:?} is a plain basename");
        }
        for hostile in [
            "",
            ".",
            "..",
            "../escape.txt",
            "dir/file",
            "dir/../file",
            "/abs/path",
            "./here",
        ] {
            assert!(
                !is_safe_node_name(hostile),
                "{hostile:?} is not a single basename"
            );
        }
    }

    /// T1 (pure logic): a symlink target stays inside the sandbox only
    /// when it is relative and never climbs above the sandbox root —
    /// the depth of the directory holding the link bounds the `..`
    /// components.
    #[test]
    fn the_symlink_target_containment_refuses_every_escape_shape() {
        assert!(symlink_target_is_contained(0, "real.txt"));
        assert!(symlink_target_is_contained(0, "sub/real.txt"));
        assert!(symlink_target_is_contained(1, "../real.txt"));
        assert!(symlink_target_is_contained(2, "../sibling/file"));
        assert!(symlink_target_is_contained(0, "."));
        for escape in [
            "",
            "..",
            "../escape",
            "a/../../escape",
            "/etc/passwd",
            "sub/../../../escape",
        ] {
            assert!(
                !symlink_target_is_contained(0, escape),
                "{escape:?} escapes the sandbox root"
            );
        }
        assert!(!symlink_target_is_contained(1, "../../escape"));
        assert!(!symlink_target_is_contained(1, "/absolute"));
    }

    /// T1 (pure logic): the deprecated `output_directories` field (tag
    /// 4) is read from the encoded command; modern `output_paths` (tag
    /// 7) is never mistaken for it.
    #[test]
    fn the_legacy_output_directories_scan_reads_field_four() {
        let raw = b"\x0a\x04/bin\x22\x03dir\x22\x04dir2";
        let command = reapi::Command::decode(&raw[..]).expect("the raw command decodes");
        assert_eq!(
            legacy_output_directories(&command),
            vec![String::from("dir"), String::from("dir2")]
        );
        let modern = reapi::Command {
            output_paths: vec![String::from("modern")],
            ..reapi::Command::default()
        };
        assert!(
            legacy_output_directories(&modern).is_empty(),
            "the modern output_paths field is not the deprecated one"
        );
    }
}
