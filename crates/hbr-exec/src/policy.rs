//! The [`EnvPolicy`] whitelist value type (HM-07): the tool environment is
//! constructed, never inherited — `PATH` built from entries, the toolchain
//! context, a cache-scoped `TMPDIR`, and the forced `LANG=C` /
//! `ZERO_AR_DATE=1` pair. `HBR_*` keys are refused with a typed diagnostic
//! wherever a caller might inject them.

use std::collections::BTreeMap;
use std::path::Path;

use crate::error::ExecError;

/// The separator used to construct `PATH` (`:` on Unix targets, which is
/// where the Apple build tools run).
const PATH_SEP: char = ':';

/// The reserved repo-namespace prefix refused inside tool environments
/// (HM-07 scope: "HBR_* never leaks").
const RESERVED_PREFIX: &str = "HBR_";

/// The constructed tool environment whitelist (HM-07). A value type: the
/// map it emits is exactly what a tool child sees, byte for byte (HM-07
/// A3). Every build-relevant variable enters through the builder's named
/// fields or an explicit [`EnvPolicy::insert`]; nothing is inherited.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EnvPolicy {
    vars: BTreeMap<String, String>,
}

impl EnvPolicy {
    /// Starts the whitelist builder.
    #[must_use]
    pub fn builder() -> EnvPolicyBuilder {
        EnvPolicyBuilder::default()
    }

    /// The whitelist map exactly as a tool child will see it.
    #[must_use]
    pub fn env(&self) -> &BTreeMap<String, String> {
        &self.vars
    }

    /// One whitelist value.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&str> {
        self.vars.get(key).map(String::as_str)
    }

    /// Adds one explicit key. `HBR_*` keys are refused with a typed
    /// diagnostic (the namespace belongs to hobereau's own contract, not
    /// to tool children).
    ///
    /// # Errors
    ///
    /// [`ExecError::EnvPolicyViolation`] (`HBR-1010`) for `HBR_*` keys.
    pub fn insert(
        &mut self,
        key: impl Into<String>,
        value: impl Into<String>,
    ) -> Result<(), ExecError> {
        let key = key.into();
        if key.starts_with(RESERVED_PREFIX) {
            return Err(ExecError::EnvPolicyViolation { key });
        }
        self.vars.insert(key, value.into());
        Ok(())
    }
}

/// Builds an [`EnvPolicy`]: `PATH` constructed from entries, the optional
/// toolchain context, the cache-scoped `TMPDIR`, and the forced `LANG=C` /
/// `ZERO_AR_DATE=1` pair.
#[derive(Debug, Default)]
pub struct EnvPolicyBuilder {
    vars: BTreeMap<String, String>,
}

impl EnvPolicyBuilder {
    /// Constructs `PATH` from the entries in order, joined with the
    /// platform separator (`/toolchain/usr/bin:/usr/bin:/bin` shape).
    #[must_use]
    pub fn path_entries(mut self, entries: impl IntoIterator<Item = impl AsRef<Path>>) -> Self {
        let path = entries
            .into_iter()
            .map(|entry| entry.as_ref().display().to_string())
            .collect::<Vec<_>>()
            .join(&PATH_SEP.to_string());
        self.vars.insert("PATH".to_owned(), path);
        self
    }

    /// Sets `DEVELOPER_DIR` (the Apple toolchain context).
    #[must_use]
    pub fn developer_dir(mut self, dir: impl Into<String>) -> Self {
        self.vars.insert("DEVELOPER_DIR".to_owned(), dir.into());
        self
    }

    /// Sets `SDKROOT` (the Apple SDK context).
    #[must_use]
    pub fn sdk_root(mut self, dir: impl Into<String>) -> Self {
        self.vars.insert("SDKROOT".to_owned(), dir.into());
        self
    }

    /// Sets `TMPDIR` to the cache-scoped scratch directory the caller
    /// passes (`<cache>/tmp/<build-id>` per the manifest contract); the
    /// scope is the caller's responsibility and the value is recorded
    /// verbatim so tool children never see a system temp dir.
    #[must_use]
    pub fn tmp_dir(mut self, dir: impl AsRef<Path>) -> Self {
        self.vars
            .insert("TMPDIR".to_owned(), dir.as_ref().display().to_string());
        self
    }

    /// Freezes the whitelist, forcing the hermetic `LANG=C` and
    /// `ZERO_AR_DATE=1` pair on top of the built entries.
    #[must_use]
    pub fn build(self) -> EnvPolicy {
        let mut vars = self.vars;
        vars.insert("LANG".to_owned(), "C".to_owned());
        vars.insert("ZERO_AR_DATE".to_owned(), "1".to_owned());
        EnvPolicy { vars }
    }
}
