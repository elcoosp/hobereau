//! The [`ActionKey`] content-addressed key and its [`KeyInput`] preimage
//! (docs/ARCHITECTURE.md §5.2).

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;
use std::str::FromStr;

use hbr_fs::PathToken;

use crate::domain::Domain;
use crate::error::CasError;

/// A content-addressed action key: `hbr:v1:<domain>:<blake3-hex>` (§5.2).
/// The digest is the BLAKE3 hash of the canonical JSON preimage built by
/// [`ActionKey::build`]. Absolute paths are rewritten to `@repo/...` tokens
/// before hashing; mtimes, non-whitelisted env, hostname, username,
/// wall-clock and hash-map iteration order have no field to live in
/// ([`KeyInput`] is the closed preimage set).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ActionKey {
    domain: Domain,
    digest: String,
}

impl ActionKey {
    const PREFIX: &'static str = "hbr:v1:";

    /// Hashes the canonical JSON preimage of `input` (with absolute argv
    /// paths rewritten to `@repo/...` tokens relative to `root`) into the
    /// resulting key.
    ///
    /// # Errors
    ///
    /// [`CasError::UnrewritablePath`] (`HBR-0102`) when an argv element is an
    /// absolute path outside `root` (or contains `..`), so it cannot become a
    /// hermetic token.
    pub fn build(input: &KeyInput, root: &Path) -> Result<Self, CasError> {
        let preimage = Self::preimage(input, root)?;
        let digest = blake3::hash(preimage.as_bytes()).to_hex().to_string();
        Ok(ActionKey {
            domain: input.domain,
            digest,
        })
    }

    /// The exact canonical JSON text [`ActionKey::build`] hashes: compact
    /// separators and structurally sorted keys (the preimage is a
    /// `BTreeMap`, and the `(PathToken, digest)` inputs are a `BTreeMap`).
    ///
    /// The field set is closed per §5.2: domain, toolchain fingerprint, SDK
    /// fingerprint, normalized argv, sorted inputs, key-affecting settings.
    ///
    /// # Errors
    ///
    /// [`CasError::UnrewritablePath`] (`HBR-0102`) as for [`ActionKey::build`].
    ///
    /// # Panics
    ///
    /// Panics only if `serde_json` fails to serialize plain strings and
    /// `BTreeMap`s, which cannot happen in practice; serialization here has
    /// no fallible inputs.
    pub fn preimage(input: &KeyInput, root: &Path) -> Result<String, CasError> {
        let mut argv = Vec::with_capacity(input.argv.len());
        for element in &input.argv {
            argv.push(normalize_arg(element, root)?);
        }
        let inputs: BTreeMap<String, String> = input
            .inputs
            .iter()
            .map(|(token, digest)| (token.to_string(), digest.clone()))
            .collect();
        // A BTreeMap serializes with keys in sorted order: this is the
        // §5.2 "canonical JSON, sorted keys" contract, structurally.
        let preimage: BTreeMap<&str, serde_json::Value> = BTreeMap::from([
            (
                "argv",
                serde_json::to_value(argv).expect("argv of plain strings cannot fail to serialize"),
            ),
            (
                "domain",
                serde_json::Value::String(input.domain.to_string()),
            ),
            (
                "inputs",
                serde_json::to_value(inputs).expect("a BTreeMap of strings cannot fail"),
            ),
            (
                "sdk_fingerprint",
                serde_json::Value::String(input.sdk_fingerprint.clone()),
            ),
            (
                "settings",
                serde_json::to_value(input.settings.clone())
                    .expect("a BTreeMap of strings cannot fail"),
            ),
            (
                "toolchain_fingerprint",
                serde_json::Value::String(input.toolchain_fingerprint.clone()),
            ),
        ]);
        serde_json::to_string(&preimage).map_err(|e| CasError::InvalidKey {
            detail: format!("preimage serialization failed: {e}"),
        })
    }

    /// The key's domain separator.
    #[must_use]
    pub const fn domain(&self) -> Domain {
        self.domain
    }

    /// The BLAKE3 hex digest (64 lowercase hex characters). This is the
    /// CAS blob name.
    #[must_use]
    pub fn digest_hex(&self) -> &str {
        &self.digest
    }
}

impl fmt::Display for ActionKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}:{}", Self::PREFIX, self.domain, self.digest)
    }
}

impl FromStr for ActionKey {
    type Err = CasError;

    /// Parses a key in its canonical `hbr:v1:<domain>:<blake3-hex>` form.
    ///
    /// # Errors
    ///
    /// [`CasError::InvalidKey`] (`HBR-0101`) when the prefix, domain or
    /// digest shape is wrong (the digest must be 64 lowercase hex chars).
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let rest = s
            .strip_prefix(Self::PREFIX)
            .ok_or_else(|| CasError::InvalidKey {
                detail: format!("missing hbr:v1: prefix: {s}"),
            })?;
        let (domain_text, digest) = rest.split_once(':').ok_or_else(|| CasError::InvalidKey {
            detail: format!("missing domain separator: {s}"),
        })?;
        let domain = domain_text.parse()?;
        if digest.len() != 64 || digest.bytes().any(|b| !b.is_ascii_hexdigit()) {
            return Err(CasError::InvalidKey {
                detail: format!("digest must be 64 hex chars: {s}"),
            });
        }
        if digest.bytes().any(|b| b.is_ascii_uppercase()) {
            return Err(CasError::InvalidKey {
                detail: format!("digest must be lowercase hex: {s}"),
            });
        }
        Ok(ActionKey {
            domain,
            digest: digest.to_owned(),
        })
    }
}

/// The §5.2 key preimage: the CLOSED set of inputs an [`ActionKey`] may
/// depend on — domain, toolchain + SDK fingerprints, normalized argv, sorted
/// `(PathToken, digest)` inputs, and explicit key-affecting settings. There
/// is deliberately no field for environment, stat data, absolute paths,
/// host/user identity or wall-clock, so none of those can enter a key.
#[derive(Clone, Debug)]
pub struct KeyInput {
    /// The producer domain.
    pub domain: Domain,
    /// The toolchain fingerprint (built by hbr-toolchain, HM-06).
    pub toolchain_fingerprint: String,
    /// The SDK fingerprint (built by hbr-toolchain, HM-06).
    pub sdk_fingerprint: String,
    /// The tool argv; absolute paths are rewritten to `@repo/...` tokens
    /// relative to `root` when the key is built. Non-absolute elements pass
    /// through unchanged.
    pub argv: Vec<String>,
    /// The sorted `(PathToken, digest)` input files; the digest is the
    /// content identity (e.g. from `StatCache`), never a stat triple.
    pub inputs: BTreeMap<PathToken, String>,
    /// Explicit key-affecting build settings only. Env vars never belong
    /// here; anything the whitelist allows and that affects output must be
    /// captured by the toolchain/SDK fingerprints instead.
    pub settings: BTreeMap<String, String>,
}

/// Rewrites one argv element: absolute paths under `root` become `@repo/...`
/// tokens; `*-prefix-map` flags (`<flag>=<path>=<replacement>`, e.g.
/// `-fdebug-prefix-map=/worktree=@repo`, the §6.2 compile flags) get their
/// embedded path rewritten the same way, so the worktree root never enters
/// a preimage through them; anything absolute that cannot be rewritten is
/// rejected; relative elements pass through.
fn normalize_arg(element: &str, root: &Path) -> Result<String, CasError> {
    if let Some((flag, rest)) = element.split_once('=')
        && flag.starts_with('-')
        && flag.ends_with("prefix-map")
    {
        let (path, replacement) = rest.split_once('=').ok_or_else(|| CasError::InvalidKey {
            detail: format!("prefix-map flag needs <path>=<replacement>: {element}"),
        })?;
        let token = normalize_embedded_path(path, root)?;
        return Ok(format!("{flag}={token}={replacement}"));
    }
    let path = Path::new(element);
    if !path.is_absolute() {
        return Ok(element.to_owned());
    }
    let token = PathToken::relative_to(root, path).map_err(|_| CasError::UnrewritablePath {
        path: element.to_owned(),
    })?;
    Ok(token.to_string())
}

/// Normalizes one embedded prefix-map path: the worktree root itself
/// renders as `@repo` (the token stem), absolute paths under `root` become
/// tokens, relative paths pass through verbatim.
fn normalize_embedded_path(path: &str, root: &Path) -> Result<String, CasError> {
    let candidate = Path::new(path);
    if candidate == root {
        return Ok("@repo".to_owned());
    }
    if candidate.is_absolute() {
        let token =
            PathToken::relative_to(root, candidate).map_err(|_| CasError::UnrewritablePath {
                path: path.to_owned(),
            })?;
        return Ok(token.to_string());
    }
    if path.is_empty() {
        return Err(CasError::InvalidKey {
            detail: "prefix-map flag carries an empty path".to_owned(),
        });
    }
    Ok(path.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_arg_rewrites_under_root_and_rejects_the_rest() {
        let root = Path::new("/tmp/fake-root");
        assert_eq!(
            normalize_arg("/tmp/fake-root/src/main.swift", root).expect("rewritten"),
            "@repo/src/main.swift"
        );
        assert_eq!(
            normalize_arg("-Onone", root).expect("flag passes through"),
            "-Onone"
        );
        assert_eq!(
            normalize_arg("-fdebug-prefix-map=/tmp/fake-root=@repo", root).expect("rewritten"),
            "-fdebug-prefix-map=@repo=@repo",
            "the §6.2 prefix-map flags must not carry the worktree root into a preimage"
        );
        assert_eq!(
            normalize_arg("-file-prefix-map=rel/sub=@repo", root).expect("relative stays"),
            "-file-prefix-map=rel/sub=@repo"
        );
        let malformed = normalize_arg("-fdebug-prefix-map=only-path", root)
            .expect_err("missing replacement half");
        assert_eq!(malformed.diagnostic().code().to_string(), "HBR-0101");
        let outside = normalize_arg("/etc/passwd", root).expect_err("outside root");
        assert_eq!(outside.diagnostic().code().to_string(), "HBR-0102");
        let escaped = normalize_arg("/tmp/fake-root/../escapee", root)
            .expect_err("'..' must not normalize into a token");
        assert_eq!(escaped.diagnostic().code().to_string(), "HBR-0102");
    }
}
