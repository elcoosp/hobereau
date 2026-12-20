//! The explicit `hobereau upgrade` command (HM-116 scope): the one
//! networked surface. `upgrade` (check-only, the default) asks the
//! GitHub releases API for the latest release tag through the sanctioned
//! process seam (`curl`) and compares it against the running version;
//! `upgrade --apply` additionally downloads the release archive for the
//! running host, extracts the `hobereau` binary through the same seam
//! (`tar`) and replaces the running executable atomically. Nothing
//! downloads unless `--apply` was passed, and nothing runs implicitly:
//! every other command is offline by construction.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};

use crate::error::{CliError, CliResult};

/// The releases API endpoint the check asks (the repo's latest release).
const RELEASES_API: &str = "https://api.github.com/repos/elcoosp/hobereau/releases/latest";

/// The release archive layout the binstall metadata names
/// (`hobereau-<target>.tar.gz` containing the `hobereau` binary, HM-32).
fn release_download(tag: &str, target: &str) -> String {
    format!("https://github.com/elcoosp/hobereau/releases/download/{tag}/hobereau-{target}.tar.gz")
}

/// The release target triple for the running host, spelled the way the
/// release workflow stages the archives (`hobereau-<target>.tar.gz`,
/// HM-32): the `arch-os` pair over the C-library suffix.
fn host_target() -> String {
    let arch = std::env::consts::ARCH;
    let os = std::env::consts::OS;
    match (arch, os) {
        ("x86_64", "linux") => "x86_64-unknown-linux-gnu",
        ("aarch64", "linux") => "aarch64-unknown-linux-gnu",
        ("x86_64", "macos") => "x86_64-apple-darwin",
        ("aarch64", "macos") => "aarch64-apple-darwin",
        ("x86_64", "windows") => "x86_64-pc-windows-msvc",
        ("aarch64", "windows") => "aarch64-pc-windows-msvc",
        _ => "unknown-target",
    }
    .to_owned()
}

/// Compares the running version against the latest release tag: `-1` when
/// the running version is older, `0` when equal, `1` when newer (a dev
/// build ahead of the release). Segment-wise numeric compare over the
/// `major.minor.patch` text; non-numeric segments compare as text.
fn compare_versions(running: &str, latest: &str) -> std::cmp::Ordering {
    let parse = |text: &str| -> Vec<(u64, String)> {
        text.split('.')
            .map(|segment| (segment.parse::<u64>().unwrap_or(0), segment.to_owned()))
            .collect()
    };
    let running = parse(running);
    let latest = parse(latest);
    for index in 0..running.len().max(latest.len()) {
        let left = running.get(index).cloned().unwrap_or((0, String::new()));
        let right = latest.get(index).cloned().unwrap_or((0, String::new()));
        if left != right {
            return left.cmp(&right);
        }
    }
    std::cmp::Ordering::Equal
}

/// Runs the upgrade surface: the check (and, under `apply`, the archive
/// download + extract + atomic replace) through `driver`.
///
/// # Errors
///
/// [`CliError::UpgradeCheckFailed`] when the release lookup fails or its
/// body does not parse; [`CliError::UpgradeApplyRefused`] when the apply
/// path refuses (no download URL, archive without a `hobereau` member,
/// replace failure).
pub fn upgrade(
    root: &Path,
    env: &BTreeMap<String, String>,
    driver: &Arc<dyn ToolDriver>,
    apply: bool,
) -> CliResult<serde_json::Value> {
    let running = env!("CARGO_PKG_VERSION");
    let tag = fetch_latest_tag(root, env, driver)?;
    let latest = tag.trim_start_matches('v');
    let ordering = compare_versions(running, latest);
    let mut report = serde_json::json!({
        "command": "upgrade",
        "running": running,
        "latest": tag,
        "up_to_date": ordering != std::cmp::Ordering::Less,
        "download": release_download(&tag, &host_target()),
    });
    if ordering != std::cmp::Ordering::Less {
        // Up to date (or ahead, a dev build): the apply has nothing to
        // replace and says so honestly.
        report["applied"] = serde_json::Value::Bool(false);
        return Ok(report);
    }
    if !apply {
        report["applied"] = serde_json::Value::Bool(false);
        report["note"] =
            serde_json::Value::String("re-run with --apply to replace the binary".to_owned());
        return Ok(report);
    }
    let replaced = apply_upgrade(root, env, driver, &tag)?;
    report["applied"] = serde_json::Value::Bool(true);
    report["replaced"] = serde_json::Value::String(replaced.display().to_string());
    Ok(report)
}

/// Fetches the latest release tag: `curl` through the sanctioned seam,
/// the `tag_name` member of the JSON body. A driver failure, a non-zero
/// curl exit or a body without the member refuses typed (`HBR-0928`).
fn fetch_latest_tag(
    root: &Path,
    env: &BTreeMap<String, String>,
    driver: &Arc<dyn ToolDriver>,
) -> CliResult<String> {
    let mut request = ToolRequest::new(&["curl", "-fsSL", RELEASES_API], root, "upgrade-check");
    request.env = env.clone();
    let response = driver
        .run(&request)
        .map_err(|diagnostic| CliError::UpgradeCheckFailed {
            detail: diagnostic.message().to_owned(),
        })?;
    if response.exit != 0 {
        return Err(CliError::UpgradeCheckFailed {
            detail: format!("the release lookup exited {}", response.exit),
        });
    }
    parse_tag(&response).ok_or_else(|| CliError::UpgradeCheckFailed {
        detail: "the release body carries no tag_name member".to_owned(),
    })
}

/// Parses the `tag_name` member from the release API body.
fn parse_tag(response: &ToolResponse) -> Option<String> {
    let body: serde_json::Value = serde_json::from_slice(&response.stdout).ok()?;
    body.get("tag_name")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
}

/// The apply half: download the host archive to a scratch dir, audit its
/// member listing (HM-123 A2: the traversal, absolute-path and symlink
/// escape refusals fire before any extraction), extract it through `tar`,
/// locate the `hobereau` member and replace the running executable
/// atomically (copy to a sibling temp file, rename over). The replace
/// never touches the running file until the extracted binary exists.
fn apply_upgrade(
    root: &Path,
    env: &BTreeMap<String, String>,
    driver: &Arc<dyn ToolDriver>,
    tag: &str,
) -> CliResult<PathBuf> {
    let scratch = root.join(".hobereau/tmp/upgrade");
    std::fs::create_dir_all(&scratch).map_err(|error| CliError::UpgradeApplyRefused {
        detail: format!("could not create the scratch dir: {error}"),
    })?;
    let url = release_download(tag, &host_target());
    let archive = scratch.join("hobereau-archive.tar.gz");
    let archive_text = archive.display().to_string();
    let mut request = ToolRequest::new(
        &["curl", "-fsSL", url.as_str(), "-o", archive_text.as_str()],
        root,
        "upgrade-download",
    );
    request.env = env.clone();
    let response = driver
        .run(&request)
        .map_err(|diagnostic| CliError::UpgradeApplyRefused {
            detail: diagnostic.message().to_owned(),
        })?;
    if response.exit != 0 {
        return Err(CliError::UpgradeApplyRefused {
            detail: format!("the archive download exited {}", response.exit),
        });
    }
    if !archive.is_file() {
        return Err(CliError::UpgradeApplyRefused {
            detail: format!("the archive did not materialize at {}", archive.display()),
        });
    }
    // The member audit (HM-123 A2): the listing is read through the same
    // sanctioned seam BEFORE any extraction runs — a hostile member never
    // reaches the filesystem.
    let mut listing_request = ToolRequest::new(
        &["tar", "-tvzf", archive_text.as_str()],
        root,
        "upgrade-audit",
    );
    listing_request.env = env.clone();
    let listing =
        driver
            .run(&listing_request)
            .map_err(|diagnostic| CliError::UpgradeApplyRefused {
                detail: diagnostic.message().to_owned(),
            })?;
    if listing.exit != 0 {
        return Err(CliError::UpgradeApplyRefused {
            detail: format!("the member listing exited {}", listing.exit),
        });
    }
    let body = String::from_utf8_lossy(&listing.stdout);
    audit_tar_members(&body)?;
    let extract_dir = scratch.join("extracted");
    let _ = std::fs::remove_dir_all(&extract_dir);
    std::fs::create_dir_all(&extract_dir).map_err(|error| CliError::UpgradeApplyRefused {
        detail: format!("could not create the extract dir: {error}"),
    })?;
    let extract_text = extract_dir.display().to_string();
    let tar = ToolRequest::new(
        &[
            "tar",
            "-xzf",
            archive_text.as_str(),
            "-C",
            extract_text.as_str(),
        ],
        root,
        "upgrade-extract",
    );
    let tar_response = driver
        .run(&tar)
        .map_err(|diagnostic| CliError::UpgradeApplyRefused {
            detail: diagnostic.message().to_owned(),
        })?;
    if tar_response.exit != 0 {
        return Err(CliError::UpgradeApplyRefused {
            detail: format!("the archive extraction exited {}", tar_response.exit),
        });
    }
    let extracted = extract_dir.join("hobereau");
    if !extracted.is_file() {
        return Err(CliError::UpgradeApplyRefused {
            detail: format!(
                "the archive carries no hobereau member under {}",
                extract_dir.display()
            ),
        });
    }
    let running_exe = std::env::current_exe().map_err(|error| CliError::UpgradeApplyRefused {
        detail: format!("the running executable path is unknown: {error}"),
    })?;
    replace_binary(&extracted, &running_exe)?;
    Ok(running_exe)
}

/// The HM-123 A2 member audit over a `tar -tvzf` listing: every member
/// name must stay inside the extraction root, and every symlink member's
/// target must stay inside it too. An absolute member path or a
/// parent-directory member is the traversal shape; a link whose target
/// is absolute or climbs out is the symlink-escape shape. Both refuse
/// typed (`UpgradeApplyRefused`) before the extract step is ever built.
///
/// # Errors
///
/// [`CliError::UpgradeApplyRefused`] naming the offending member.
pub fn audit_tar_members(listing: &str) -> CliResult<()> {
    for line in listing.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        // The `tar -tv` spelling of a link: `lrwxrwxrwx root/root a -> b`.
        if let Some((member, target)) = line.split_once(" -> ") {
            let member = member.rsplit(' ').next().unwrap_or(member);
            if let Some(reason) = unsafe_target_reason(target) {
                return Err(CliError::UpgradeApplyRefused {
                    detail: format!(
                        "the archive carries a symlink escape: {member} -> {target} ({reason})"
                    ),
                });
            }
            if let Some(reason) = unsafe_member_reason(member) {
                return Err(CliError::UpgradeApplyRefused {
                    detail: format!("the archive carries a hostile member: {member} ({reason})"),
                });
            }
            continue;
        }
        // The plain `-tv` member line: `lrwxrwxrwx root/root 4096 2026
        // name` — the name is everything after the size/date columns.
        // The link detection above already handled link lines, so any
        // remainder is a member name (possibly prefixed by metadata).
        let member = strip_tar_metadata(line);
        if let Some(reason) = unsafe_member_reason(member) {
            return Err(CliError::UpgradeApplyRefused {
                detail: format!("the archive carries a hostile member: {member} ({reason})"),
            });
        }
    }
    Ok(())
}

/// The refusal reason a member name carries, if any.
fn unsafe_member_reason(member: &str) -> Option<&'static str> {
    if member.starts_with('/') {
        return Some("absolute path");
    }
    if member.split('/').any(|component| component == "..") {
        return Some("parent-directory path");
    }
    None
}

/// The refusal reason a symlink target carries, if any.
fn unsafe_target_reason(target: &str) -> Option<&'static str> {
    if target.starts_with('/') {
        return Some("absolute target");
    }
    if target.split('/').any(|component| component == "..") {
        return Some("parent-directory target");
    }
    None
}

/// Strips the `-tv` metadata columns (mode, owner, size, date) from a
/// listing line, leaving the member name. The metadata is whitespace-
/// separated fixed columns; the member name is the last field (or the
/// whole line when the listing carries bare names, the plain `-t`
/// spelling).
fn strip_tar_metadata(line: &str) -> &str {
    let name = line.rsplit(' ').next().unwrap_or(line);
    if name.is_empty() { line } else { name }
}

/// The atomic replace: copy the new binary next to the running one, then
/// rename over it (same filesystem, one `rename` — no window where the
/// path is missing).
fn replace_binary(new_binary: &Path, running: &Path) -> CliResult<()> {
    let sibling = running.with_file_name(format!("hobereau.new-{}", std::process::id()));
    std::fs::copy(new_binary, &sibling).map_err(|error| CliError::UpgradeApplyRefused {
        detail: format!("could not stage the new binary: {error}"),
    })?;
    std::fs::rename(&sibling, running).map_err(|error| CliError::UpgradeApplyRefused {
        detail: format!("could not replace the running binary: {error}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The compare: older sorts less, equal sorts equal, a dev build
    /// ahead sorts greater.
    #[test]
    fn versions_compare_segment_wise() {
        use std::cmp::Ordering;
        assert_eq!(compare_versions("0.1.0", "0.2.0"), Ordering::Less);
        assert_eq!(compare_versions("0.2.0", "0.2.0"), Ordering::Equal);
        assert_eq!(compare_versions("0.3.0", "0.2.9"), Ordering::Greater);
        assert_eq!(compare_versions("0.10.0", "0.9.0"), Ordering::Greater);
        assert_eq!(
            compare_versions("v", "0.1.0"),
            Ordering::Greater,
            "non-numeric segments compare as text pairs"
        );
    }

    /// The download URL spells the binstall archive layout (HM-32).
    #[test]
    fn download_url_names_the_host_archive() {
        assert_eq!(
            release_download("v0.2.0", "aarch64-apple-darwin"),
            "https://github.com/elcoosp/hobereau/releases/download/v0.2.0/hobereau-aarch64-apple-darwin.tar.gz"
        );
    }

    /// The tag parser reads the release API body's `tag_name` member.
    #[test]
    fn tag_parses_from_the_release_body() {
        let response = ToolResponse::plain(
            0,
            b"{\"tag_name\":\"v0.2.0\",\"name\":\"v0.2.0\"}".to_vec(),
            Vec::new(),
        );
        assert_eq!(parse_tag(&response).as_deref(), Some("v0.2.0"));
        let empty = ToolResponse::plain(0, Vec::new(), Vec::new());
        assert_eq!(parse_tag(&empty), None);
    }

    /// The atomic replace: the staged sibling copy lands, the rename
    /// moves it over the target, and the target's bytes are the new
    /// binary's (proven over scratch files — never the running exe).
    #[test]
    fn replace_binary_moves_the_new_bytes_atomically() {
        let dir = tempfile::tempdir().expect("tempdir");
        let new_binary = dir.path().join("new-hobereau");
        let running = dir.path().join("running-hobereau");
        std::fs::write(&new_binary, b"new bytes").expect("the new binary writes");
        std::fs::write(&running, b"old bytes").expect("the running binary writes");
        replace_binary(&new_binary, &running).expect("the replace moves");
        let replaced = std::fs::read(&running).expect("the replaced binary reads");
        assert_eq!(
            replaced, b"new bytes",
            "the running path carries the new bytes"
        );
        // No staging sibling survives the rename.
        let siblings: Vec<_> = std::fs::read_dir(dir.path())
            .expect("the dir reads")
            .filter_map(std::result::Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(
            siblings.len(),
            2,
            "only the new binary and the running path remain: {siblings:?}"
        );
    }
}
