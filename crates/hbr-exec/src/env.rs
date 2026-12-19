//! The §6 env whitelist ([`EnvPolicy`]): tool children see exactly `PATH`,
//! `DEVELOPER_DIR`, `SDKROOT`, a redirected `TMPDIR`, `LANG=C` and
//! `ZERO_AR_DATE=1` — everything else is stripped by construction, so
//! `HBR_*` and unlisted variables can never reach a tool child (HM-07 A3).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The scrubbed tool environment (§6). Built from a raw env map plus the
/// probe/cache context; [`EnvPolicy::scrub`] emits exactly the whitelist,
/// so no unlisted variable can reach a tool child. This type moved here
/// from the legacy `hbr-toolchain::ToolEnv` (HM-07, ADR-0001): the policy
/// belongs to the crate that owns the spawn seam.
#[derive(Clone, Debug)]
pub struct EnvPolicy {
    path: String,
    developer_dir: Option<String>,
    sdk_root: Option<String>,
    tmp_dir: PathBuf,
}

impl EnvPolicy {
    /// Builds a policy from a raw env map and the redirected tmp dir
    /// (`<cache>/tmp/<build-id>` per §7). Only `PATH` and `DEVELOPER_DIR`
    /// are carried over; every other variable — including every `HBR_*`
    /// the orchestrator itself uses — is dropped here.
    #[must_use]
    pub fn from_env(input: &BTreeMap<String, String>, tmp_dir: &Path) -> Self {
        EnvPolicy {
            path: input
                .get("PATH")
                .cloned()
                .unwrap_or_else(|| "/usr/bin:/bin".to_owned()),
            developer_dir: input.get("DEVELOPER_DIR").cloned(),
            sdk_root: None,
            tmp_dir: tmp_dir.to_path_buf(),
        }
    }

    /// Overrides the developer dir (e.g. from a probe result).
    #[must_use]
    pub fn with_developer_dir(mut self, dir: impl Into<String>) -> Self {
        self.developer_dir = Some(dir.into());
        self
    }

    /// Sets the SDK root discovered by the probe.
    #[must_use]
    pub fn with_sdk_root(mut self, root: impl Into<String>) -> Self {
        self.sdk_root = Some(root.into());
        self
    }

    /// Emits exactly the §6 whitelist: `PATH` (constructed), `DEVELOPER_DIR`
    /// and `SDKROOT` only when resolved, the redirected `TMPDIR`, and the
    /// forced `LANG=C` / `ZERO_AR_DATE=1` pair. The emitted map is the
    /// entire child environment (HM-07 A3): the driver never merges the
    /// parent environment on top of it.
    #[must_use]
    pub fn scrub(&self) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        out.insert("PATH".to_owned(), self.path.clone());
        if let Some(dir) = &self.developer_dir {
            out.insert("DEVELOPER_DIR".to_owned(), dir.clone());
        }
        if let Some(sdk) = &self.sdk_root {
            out.insert("SDKROOT".to_owned(), sdk.clone());
        }
        out.insert("TMPDIR".to_owned(), self.tmp_dir.display().to_string());
        out.insert("LANG".to_owned(), "C".to_owned());
        out.insert("ZERO_AR_DATE".to_owned(), "1".to_owned());
        out
    }
}
