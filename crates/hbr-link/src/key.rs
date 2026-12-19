//! The A.6 `link`-domain action key (HM-26 A2): the HM-09 TLV preimage
//! through the [`hbr_cas::KeyBuilder`], carrying the ordered object
//! digests, the SDK and toolchain fingerprints and the typed flags.

use std::path::{Path, PathBuf};
use std::str::FromStr;

use hbr_cas::{ActionKey, Domain, KeyBuilder, KeyRewriter};
use hbr_fs::Digest;

use crate::error::{LinkError, LinkResult};
use crate::request::{LinkRequest, build_ld64_argv, key_argv};
use crate::session::BackendConfig;

/// The identity inputs of a link key: the worktree root the preimage is
/// normalized against, the fingerprints, and the configured backend.
///
/// The root/fingerprints mirror the compile stage's config (§5.2); the
/// backend is part of the identity because the two backends link the
/// same request into (potentially) different bytes — the cache must
/// never serve a peregrine output under an ld64 key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkKeyConfig {
    /// The worktree root absolute paths are normalized against.
    pub root: PathBuf,
    /// The BLAKE3 toolchain fingerprint (hbr-toolchain, HM-16).
    pub toolchain_fingerprint: String,
    /// The SDK fingerprint, when a SDK was probed.
    pub sdk_fingerprint: Option<String>,
    /// The configured backend (`auto`/`peregrine`/`ld64`), journalled
    /// alongside the key and part of the cache identity.
    pub backend: BackendConfig,
}

/// Builds the A.6 `link`-domain key for one request (HM-26 A2: "Link
/// keys include object digests in order, SDK and toolchain fingerprints
/// and typed flags; reordering archive inputs changes the key.").
///
/// Preimage contents:
/// - the tokenized argv synthesized by [`build_ld64_argv`] over the
///   canonical tool name `ld` (the real ld lives under the fingerprinted
///   toolchain, so tool identity rides the fingerprint, and an absolute
///   tool path must never enter a preimage), minus the `-syslibroot`
///   pair — SDK identity rides `sdk_fingerprint`;
/// - the ordered object digests as zero-padded `ld_input.<index>`
///   settings (`@repo/<path>|<digest>` — argv order is semantically
///   meaningful for symbol resolution, so reordering inputs moves the
///   key), plus the same digests as the preimage's canonical input set;
/// - the backend as a setting.
///
/// # Errors
///
/// [`LinkError::LibraryKindUnsupported`] (`HBR-0708`) when the request
/// carries an un-synthesizable library kind; [`LinkError::KeyInvalid`]
/// (`HBR-0709`) when an argv element or digest cannot enter the preimage
/// (an out-of-worktree absolute path, a non-hex digest).
pub fn link_key(req: &LinkRequest, config: &LinkKeyConfig) -> LinkResult<ActionKey> {
    let argv = build_ld64_argv(Path::new("ld"), req)?;
    let rewriter = KeyRewriter::new(&config.root);
    // The SDK-absolute pairs (-syslibroot and the HM-71 Catalyst
    // iOSSupport -F/-L search pairs) never enter the preimage: SDK
    // identity rides sdk_fingerprint, and an out-of-root absolute path
    // is refused by the rewriter — the drop list is the contract.
    let tokens = rewriter
        .rewrite_argv(&key_argv(&argv, &["-syslibroot", "-F", "-L"]))
        .map_err(|e| LinkError::KeyInvalid {
            detail: e.to_string(),
        })?;
    let mut builder = KeyBuilder::new(Domain::Link)
        .toolchain_fingerprint(config.toolchain_fingerprint.clone())
        .sdk_fingerprint(config.sdk_fingerprint.clone().unwrap_or_default())
        .args(tokens);
    for (index, input) in req.inputs.iter().enumerate() {
        let digest = Digest::from_str(&input.digest).map_err(|e| LinkError::KeyInvalid {
            detail: format!("{}: {e}", input.token),
        })?;
        builder = builder.input(input.token.clone(), digest);
        // The order-sensitive overlay: the preimage's input map is
        // sorted by path, so the request order rides the zero-padded
        // settings (A2: "object digests in order").
        builder = builder.setting(
            format!("ld_input.{index:04}"),
            format!("{}|{}", input.token, input.digest),
        );
    }
    builder = builder.setting("backend", config.backend.as_str());
    Ok(ActionKey::of(&builder.build()))
}
