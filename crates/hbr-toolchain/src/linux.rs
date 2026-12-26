//! The Linux host probe (HM-101 A2: "The Linux host probe identifies
//! swift, clang, lld and pgr and builds a toolchain fingerprint; doctor
//! reports SDK and compiler compatibility"): the swift.org-toolchain lane
//! ADR-0031 puts under the Linux hosts. Tool discovery walks the `PATH`
//! the caller's env map carries (env-driven, so every verdict is
//! reproducible with fakes), versions come from one `--version` call per
//! found tool through the [`ToolDriver`] seam, and the fingerprint is a
//! domain-separated digest over the sorted (tool, version) pairs. The
//! compatibility table encodes ADR-0031's supported (Swift, SDK) matrix —
//! an unsupported pair is a typed refusal (`HBR-0317`), never a
//! best-effort build.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hbr_exec::{ToolDriver, ToolRequest};

use crate::error::{ToolchainError, ToolchainResult};

/// The tools the Linux lane probes, in probe order (the fingerprint is
/// built over the sorted hits, so the order here is only the report's).
pub const LINUX_PROBE_TOOLS: [&str; 4] = ["swift", "clang", "ld64.lld", "pgr"];

/// The fingerprint's domain-separation context.
const FINGERPRINT_DOMAIN: &str = "hbr-linux-toolchain-v1";

/// One found tool: its name, the path the PATH walk resolved, and the
/// first line of its `--version` output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolHit {
    /// The tool name (`swift`, `clang`, `ld64.lld`, `pgr`).
    pub tool: String,
    /// The executable path the PATH walk resolved.
    pub path: PathBuf,
    /// The first line of the tool's `--version` output (trimmed; may be
    /// empty when the tool printed nothing — the doctor treats that as
    /// unusable rather than guessing).
    pub version: String,
}

/// The Linux host probe result: the found tools (sorted by name) and the
/// probe tools that resolved nowhere (sorted, reported as data, never an
/// error — the doctor decides per check).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinuxProbe {
    /// The found tools, sorted by tool name.
    pub tools: Vec<ToolHit>,
    /// The probe tools that resolved to no executable, sorted.
    pub missing: Vec<String>,
}

impl LinuxProbe {
    /// The hit for `tool`, if it was found.
    #[must_use]
    pub fn hit(&self, tool: &str) -> Option<&ToolHit> {
        self.tools.iter().find(|hit| hit.tool == tool)
    }
}

/// Probes the Linux host: walks the `PATH` entries of `env`, records the
/// executable each probe tool resolves to, and reads its version through
/// one `--version` call over `driver`. A missing tool is recorded in
/// `missing`; a version call that fails leaves the tool found with an
/// empty version string (the doctor warns; the probe never invents a
/// version).
///
/// # Errors
///
/// [`ToolchainError::Probe`] (`HBR-0305`) when the driver itself fails a
/// version call (the seam's own refusal).
pub fn probe_linux(
    env: &BTreeMap<String, String>,
    driver: &dyn ToolDriver,
    tmp_dir: &Path,
) -> ToolchainResult<LinuxProbe> {
    let path = env.get("PATH").cloned().unwrap_or_default();
    let mut tools = Vec::new();
    let mut missing = Vec::new();
    for tool in LINUX_PROBE_TOOLS {
        let Some(executable) = find_on_path(&path, tool) else {
            missing.push(tool.to_owned());
            continue;
        };
        let mut request = ToolRequest::new(&[tool, "--version"], tmp_dir, "linux-probe");
        // The version call rides the same PATH the walk read: the driver
        // clears the parent environment (A.6), so without it the spawned
        // binary search falls back to the libc default path and a tool
        // resolved outside it (e.g. /opt/homebrew/bin on macOS) fails to
        // spawn even though the walk found it.
        request.env.insert("PATH".to_owned(), path.clone());
        let version = match driver.run(&request) {
            Ok(response) => String::from_utf8_lossy(&response.stdout)
                .lines()
                .next()
                .unwrap_or_default()
                .trim()
                .to_owned(),
            Err(diagnostic) => {
                return Err(ToolchainError::Probe {
                    detail: format!("{tool} --version failed: {}", diagnostic.message()),
                });
            }
        };
        tools.push(ToolHit {
            tool: tool.to_owned(),
            path: executable,
            version,
        });
    }
    tools.sort_by(|a, b| a.tool.cmp(&b.tool));
    missing.sort();
    Ok(LinuxProbe { tools, missing })
}

/// Finds the first executable named `tool` under the colon-separated
/// `path` value. Only regular files count (directories named `swift` are
/// not tools); the walk is in PATH order, which is the host's own
/// precedence, not a hobereau policy.
fn find_on_path(path: &str, tool: &str) -> Option<PathBuf> {
    for dir in path.split(':').filter(|dir| !dir.is_empty()) {
        let candidate = Path::new(dir).join(tool);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Builds the toolchain fingerprint: a domain-separated digest over the
/// sorted `tool=version` pairs (the PATH the host chose is reporting,
/// never identity — a relocated toolchain with the same versions must
/// fingerprint equal, matching the C.3 wall-clock rule in spirit).
#[must_use]
pub fn linux_fingerprint(probe: &LinuxProbe) -> String {
    use std::fmt::Write as _;
    let mut pairs: Vec<(&str, &str)> = probe
        .tools
        .iter()
        .filter(|hit| !hit.version.is_empty())
        .map(|hit| (hit.tool.as_str(), hit.version.as_str()))
        .collect();
    pairs.sort_unstable();
    let mut canonical = String::new();
    for (tool, version) in pairs {
        let _ = writeln!(canonical, "{tool}={version}");
    }
    hbr_fs::Digest::domain(FINGERPRINT_DOMAIN, canonical.as_bytes()).to_hex()
}

/// The (Swift, SDK) compatibility verdict for one pair, encoding the
/// ADR-0031 matrix rows: swift.org 6.x against an Xcode-26-era SDK is
/// the demonstrated pair; anything below either floor is the typed
/// unsupported default; a version the probe could not read is
/// undetermined (the doctor warns, the lane refuses, nobody invents).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairVerdict {
    /// The matrix row's verdict.
    pub supported: bool,
    /// False when the pair is unsupported (`HBR-0317`); true when a row
    /// cannot be decided from the versions at hand.
    pub decided: bool,
    /// The human reason (matrix-row wording, stable for the doctor).
    pub reason: String,
}

/// Decides one (Swift, SDK) pair against ADR-0031's matrix.
///
/// `swift_version` is the probe's `swift --version` first line; `sdk_version`
/// is the SDK's version string (`26.4`, as `SDKSettings.plist` records it —
/// a directory-name spelling like `iPhoneOS26.4.sdk` is normalized first).
#[must_use]
pub fn swift_sdk_compatibility(swift_version: &str, sdk_version: &str) -> PairVerdict {
    let Some(swift_major) = swift_major(swift_version) else {
        return PairVerdict {
            supported: false,
            decided: false,
            reason: format!("the swift version text is unreadable: {swift_version}"),
        };
    };
    let Some(sdk_major) = sdk_major(sdk_version) else {
        return PairVerdict {
            supported: false,
            decided: false,
            reason: format!("the SDK version text is unreadable: {sdk_version}"),
        };
    };
    if swift_major < 6 {
        return PairVerdict {
            supported: false,
            decided: true,
            reason: format!("swift {swift_major}.x is below the 6.x floor the matrix records"),
        };
    }
    if sdk_major < 26 {
        return PairVerdict {
            supported: false,
            decided: true,
            reason: format!("SDK {sdk_major}.x predates the Xcode-26-era floor the matrix records"),
        };
    }
    PairVerdict {
        supported: true,
        decided: true,
        reason: format!("swift {swift_major}.x with SDK {sdk_major}.x is a go row"),
    }
}

/// The Swift major version from a `swift --version` first line
/// (`Swift version 6.2.1 (swift-6.2.1-RELEASE) Target: ...`).
fn swift_major(version_line: &str) -> Option<u64> {
    let marker = "Swift version ";
    let rest = version_line.split(marker).nth(1)?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// The SDK major version from a version string (`26.4`) or a directory
/// spelling (`iPhoneOS26.4.sdk`, `MacOSX26.4.sdk`).
fn sdk_major(version: &str) -> Option<u64> {
    let trimmed = version.trim();
    // The trailing `.sdk` spelling: take the run of digits and dots before
    // it, then the leading digits.
    let base = trimmed
        .split(".sdk")
        .next()
        .unwrap_or(trimmed)
        .rsplit(|char: char| !(char.is_ascii_digit() || char == '.'))
        .next()
        .unwrap_or(trimmed);
    let digits: String = base.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(tool: &str, path: &str, version: &str) -> ToolHit {
        ToolHit {
            tool: tool.to_owned(),
            path: PathBuf::from(path),
            version: version.to_owned(),
        }
    }

    #[test]
    fn swift_major_reads_the_version_line() {
        assert_eq!(
            swift_major("Swift version 6.2.1 (swift-6.2.1-RELEASE) Target: x86_64"),
            Some(6)
        );
        assert_eq!(swift_major("Swift version 6"), Some(6));
        assert_eq!(swift_major("swift 6.2.1"), None, "the marker is required");
        assert_eq!(swift_major(""), None);
    }

    #[test]
    fn sdk_major_reads_both_version_spellings() {
        assert_eq!(sdk_major("26.4"), Some(26));
        assert_eq!(sdk_major("iPhoneOS26.4.sdk"), Some(26));
        assert_eq!(sdk_major("MacOSX26.4.sdk"), Some(26));
        assert_eq!(sdk_major(" 26.4 "), Some(26));
        assert_eq!(sdk_major("26"), Some(26));
        assert_eq!(sdk_major("SDK 26.4"), Some(26));
        assert_eq!(sdk_major("not-a-version"), None);
        assert_eq!(sdk_major(""), None);
    }

    #[test]
    fn compatibility_accepts_the_exact_floors_and_refuses_below_them() {
        for (swift, sdk) in [("Swift version 6", "26.0"), ("Swift version 6.0.0", "26")] {
            let verdict = swift_sdk_compatibility(swift, sdk);
            assert!(
                verdict.supported && verdict.decided,
                "{swift} with {sdk} is go"
            );
        }
        let old_swift = swift_sdk_compatibility("Swift version 5.99", "26.4");
        assert!(!old_swift.supported && old_swift.decided);
        let old_sdk = swift_sdk_compatibility("Swift version 6.2.1", "25.99");
        assert!(!old_sdk.supported && old_sdk.decided);
    }

    #[test]
    fn compatibility_is_undecided_on_unreadable_input() {
        for (swift, sdk) in [("", "26.4"), ("Swift version 6.2.1", ""), ("swift", "26.4")] {
            let verdict = swift_sdk_compatibility(swift, sdk);
            assert!(
                !verdict.supported && !verdict.decided,
                "{swift:?} with {sdk:?} is undecided, never invented"
            );
        }
    }

    #[test]
    fn the_fingerprint_is_order_independent_of_the_hit_vector() {
        let mut tools = vec![
            hit("swift", "/one/swift", "Swift version 6.2.1"),
            hit("clang", "/one/clang", "clang version 21.1.0"),
        ];
        let sorted_probe = LinuxProbe {
            tools: tools.clone(),
            missing: Vec::new(),
        };
        tools.reverse();
        let reversed_probe = LinuxProbe {
            tools,
            missing: Vec::new(),
        };
        assert_eq!(
            linux_fingerprint(&sorted_probe),
            linux_fingerprint(&reversed_probe),
            "the same toolchain fingerprints equal regardless of the probe's vector order"
        );
    }

    #[test]
    fn the_fingerprint_is_path_independent_and_skips_unreadable_versions() {
        let one = LinuxProbe {
            tools: vec![hit("swift", "/one/swift", "Swift version 6.2.1")],
            missing: Vec::new(),
        };
        let two = LinuxProbe {
            tools: vec![hit("swift", "/somewhere/else/swift", "Swift version 6.2.1")],
            missing: Vec::new(),
        };
        assert_eq!(
            linux_fingerprint(&one),
            linux_fingerprint(&two),
            "relocating the toolchain keeps the identity"
        );

        let unreadable = LinuxProbe {
            tools: vec![hit("swift", "/one/swift", "")],
            missing: Vec::new(),
        };
        assert_eq!(
            linux_fingerprint(&unreadable),
            hbr_fs::Digest::domain(FINGERPRINT_DOMAIN, b"").to_hex(),
            "an empty version is skipped, never hashed as text"
        );
    }
}
