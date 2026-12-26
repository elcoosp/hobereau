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

use std::collections::BTreeMap;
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
        self.materialize(sandbox, root_digest)?;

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
        // REAPI contract — a worker fails the action otherwise), the
        // bytes upload into the CAS under their digests.
        let mut output_files = Vec::new();
        for path in &command.output_paths {
            let target = contained_output(sandbox, path)?;
            let bytes = std::fs::read(&target).map_err(|error| RemoteError::WorkerSandbox {
                detail: format!("the output {path} cannot be read: {error}"),
            })?;
            let identity = RemoteDigest::of(self.backend.digest_function(), &bytes);
            self.backend.put(&identity.hash, &bytes)?;
            output_files.push(reapi::OutputFile {
                path: path.clone(),
                digest: Some(reapi::Digest {
                    hash: identity.hash,
                    size_bytes: i64::try_from(identity.size).unwrap_or(i64::MAX),
                }),
                is_executable: is_executable(&target),
                contents: Vec::new(),
                node_properties: None,
            });
        }

        Ok(reapi::ActionResult {
            exit_code: response.exit,
            stdout_raw: response.stdout,
            stderr_raw: response.stderr,
            output_files,
            ..reapi::ActionResult::default()
        })
    }

    /// Materializes the input tree under `base`: each `Directory` proto
    /// is fetched by digest, its files written (the executable bit
    /// restored where the tree carries it), its child directories
    /// recursed. The backend verifies every fetch against its digest
    /// (the cache lane's A1 discipline).
    fn materialize(&self, base: &Path, directory_digest: &reapi::Digest) -> RemoteResult<()> {
        let bytes = self.fetch_blob(directory_digest)?;
        let directory = reapi::Directory::decode(bytes.as_slice()).map_err(|source| {
            RemoteError::ResponseInvalid {
                detail: format!("a directory proto does not decode: {source}"),
            }
        })?;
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
            std::fs::create_dir_all(&target).map_err(|error| RemoteError::WorkerSandbox {
                detail: format!(
                    "the input directory {} cannot be created: {error}",
                    target.display()
                ),
            })?;
            self.materialize(&target, digest)?;
        }
        Ok(())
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
/// a missing output stays the execution failure it always was.
fn contained_output(sandbox: &Path, path: &str) -> RemoteResult<PathBuf> {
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
    if !metadata.is_file() {
        return Err(RemoteError::ExecFailed {
            detail: format!("the declared output {path} was not produced"),
        });
    }
    Ok(target)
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
}
