//! The libtool `-static` fallback archiver (HM-28 scope: "libtool -static
//! kept as an opt-in [`ToolDriver`] fallback"): drives the host `libtool`
//! through the §5.4 [`hbr_exec::ToolDriver`] seam — the only other
//! process spawn beside the linkers and the real sync seam (§5.5's
//! no-direct-spawns rule).
//!
//! The fallback is opt-in by construction: callers construct a
//! [`LibtoolArchiver`] explicitly instead of the in-process
//! [`DeterministicArchiver`](crate::DeterministicArchiver). The argv is
//! root-independent (`libtool -static -o <repo-relative output>
//! <repo-relative staged members>`, golden-pinned), the member bytes are
//! staged under `<root>/build/tmp/archive/<name>` by the caller-side
//! writer, and the §6-scrubbed environment carries `ZERO_AR_DATE=1` so a
//! real libtool stamps epoch timestamps.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_diag::Diagnostic;
use hbr_exec::ToolDriver;

use crate::archive::{ArchiveMember, ArchiveOutput, ArchiverId, StaticArchiver};
use crate::error::LinkError;
use crate::linker::run_tool;

/// The scratch lane the member bytes stage into before the tool runs
/// (repo-relative; the argv references these paths).
const STAGE_DIR: &str = "build/tmp/archive";

/// The libtool `-static` fallback archiver.
pub struct LibtoolArchiver {
    libtool_path: PathBuf,
    driver: Arc<dyn ToolDriver>,
}

impl LibtoolArchiver {
    /// Builds the fallback archiver over an explicit libtool path.
    #[must_use]
    pub fn new(libtool_path: PathBuf, driver: Arc<dyn ToolDriver>) -> Self {
        LibtoolArchiver {
            libtool_path,
            driver,
        }
    }

    /// The libtool path this archiver drives.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.libtool_path
    }
}

/// Synthesizes the `libtool -static` argv (root-independent, HM-28):
/// the tool, `-static`, `-o <repo-relative output>`, then one staged
/// member path per member in request order (archive order is
/// semantically meaningful, the same contract the link argv pins).
///
/// # Errors
///
/// [`LinkError::ArchiveWriteFailed`] (`HBR-0715`) when a member name is
/// empty or carries a path separator (the staged path would escape the
/// archive lane).
pub fn libtool_argv(
    libtool: &Path,
    output_rel: &Path,
    members: &[ArchiveMember],
) -> Result<Vec<String>, LinkError> {
    let mut argv = vec![
        libtool.display().to_string(),
        "-static".to_owned(),
        "-o".to_owned(),
        output_rel.display().to_string(),
    ];
    for member in members {
        if member.name.is_empty() {
            return Err(LinkError::ArchiveWriteFailed {
                detail: "the member name is empty".to_owned(),
            });
        }
        if member.name.contains('/') {
            return Err(LinkError::ArchiveWriteFailed {
                detail: format!("the member name carries a path separator: {}", member.name),
            });
        }
        argv.push(format!("{STAGE_DIR}/{}", member.name));
    }
    Ok(argv)
}

impl StaticArchiver for LibtoolArchiver {
    fn id(&self) -> ArchiverId {
        ArchiverId::Libtool
    }

    fn write(
        &self,
        root: &Path,
        output_rel: &Path,
        members: &[ArchiveMember],
    ) -> Result<ArchiveOutput, Diagnostic> {
        // The opt-in fallback is located before it runs: a missing binary
        // is refused closed (HBR-0704), never silently degraded to the
        // in-process writer.
        if !self.libtool_path.exists() {
            return Err(LinkError::LinkerMissing {
                detail: format!(
                    "the libtool fallback binary is missing: {}",
                    self.libtool_path.display()
                ),
            }
            .diagnostic());
        }
        let argv = libtool_argv(&self.libtool_path, output_rel, members)
            .map_err(|error| error.diagnostic())?;

        // Stage the member bytes where the argv references them.
        for member in members {
            let staged = root.join(STAGE_DIR).join(&member.name);
            std::fs::create_dir_all(staged.parent().expect("staged under the archive lane"))
                .map_err(|error| {
                    LinkError::ArchiveWriteFailed {
                        detail: format!("{STAGE_DIR}: {error}"),
                    }
                    .diagnostic()
                })?;
            std::fs::write(&staged, &member.bytes).map_err(|error| {
                LinkError::ArchiveWriteFailed {
                    detail: format!("{}: {error}", staged.display()),
                }
                .diagnostic()
            })?;
        }

        let response = run_tool(&argv, root, &*self.driver)?;
        if response.exit != 0 {
            return Err(LinkError::ToolFailed {
                detail: format!(
                    "{} exited {}: {}",
                    self.libtool_path.display(),
                    response.exit,
                    String::from_utf8_lossy(&response.stderr).trim()
                ),
            }
            .diagnostic());
        }
        let bytes = std::fs::read(root.join(output_rel)).map_err(|error| {
            LinkError::OutputInvalid {
                detail: format!("{}: {error}", output_rel.display()),
            }
            .diagnostic()
        })?;
        Ok(ArchiveOutput {
            path: output_rel.to_path_buf(),
            digest: blake3::hash(&bytes).to_hex().to_string(),
            bytes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argv_refuses_path_carrying_member_names() {
        let members = vec![ArchiveMember {
            name: "sub/dir.o".to_owned(),
            bytes: b"x".to_vec(),
        }];
        let error = libtool_argv(Path::new("libtool"), Path::new("build/liba.a"), &members)
            .expect_err("a path-carrying member name is refused");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0715");
    }
}
