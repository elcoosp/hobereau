//! Make-syntax depfile parsing and hermetic path rewriting (HM-14,
//! docs/ARCHITECTURE.md A.6 "two-level lookup"). After an action runs, its
//! depfile is parsed into the discovered inputs a [`crate::CacheProvider`]
//! records under the action's pre-key; the next build verifies the stored
//! manifest by re-hashing (phase 2 of the two-level lookup, ADR-0003).
//!
//! The parser accepts the clang `-MD -MF` output shape — one or more
//! `target: prerequisite...` rules, `\`-newline continuations, `\ `-escaped
//! spaces, `\#`-escaped hashes and leading `#` comments — and is **total**
//! (HM-14 A4): malformed input is a typed diagnostic
// ([`GraphError::DepfileInvalid`], `HBR-0208`), never a panic.
//!
//! Every dependency path is rewritten to a hermetic token (P1): relative
//! paths are worktree-relative, absolute paths under the configured roots
//! become `@repo/`, `@sdk/` or `@toolchain/` tokens, and anything else is a
//! typed [`GraphError::DepPathUnkeyable`] (`HBR-0209`). SDK and toolchain
//! dependencies are keyed by the SDK/toolchain fingerprint rather than
//! per-file hashes, unless the discovery runs paranoid
//! ([`fingerprint_digest`], [`DiscoveryConfig::paranoid`], HM-14 A2).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use hbr_fs::{Digest, PathToken};

use crate::error::{GraphError, GraphResult};

/// The fingerprint digest a non-paranoid `@sdk/` or `@toolchain/` manifest
/// entry carries (HM-14 A2: "SDK and toolchain paths in depfiles are keyed
/// by the SDK/toolchain fingerprint, not per-file hashes, unless
/// --paranoid"). Domain-separated from content digests, so a fingerprint
/// entry can never collide with a file hash.
#[must_use]
pub fn fingerprint_digest(fingerprint: &str) -> Digest {
    Digest::domain("hbr:key:discovered-fingerprint", fingerprint.as_bytes())
}

/// Where discovered inputs are looked up and how SDK/toolchain dependencies
/// are keyed. The roots must match the absolute-path prefixes the tool
/// writes into its depfile (typically the worktree root and the active
/// SDK/toolchain roots).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoveryConfig {
    /// The worktree root: relative depfile paths and absolute paths under
    /// this root become `@repo/` tokens, and repo dependencies are re-hashed
    /// against it during manifest verification.
    pub repo_root: PathBuf,
    /// The SDK root, when one is configured: absolute paths under it become
    /// `@sdk/` tokens (fingerprint-keyed unless paranoid).
    pub sdk_root: Option<PathBuf>,
    /// The toolchain root, when one is configured: absolute paths under it
    /// become `@toolchain/` tokens (fingerprint-keyed unless paranoid).
    pub toolchain_root: Option<PathBuf>,
    /// `--paranoid` (HM-14 A2): SDK and toolchain dependencies are keyed by
    /// their per-file content hashes instead of the SDK/toolchain
    /// fingerprint.
    pub paranoid: bool,
}

impl DiscoveryConfig {
    /// A worktree-only configuration: no SDK or toolchain roots, not
    /// paranoid.
    #[must_use]
    pub fn new(repo_root: impl Into<PathBuf>) -> Self {
        DiscoveryConfig {
            repo_root: repo_root.into(),
            sdk_root: None,
            toolchain_root: None,
            paranoid: false,
        }
    }
}

/// One parsed depfile: the rule targets (the outputs the tool writes) and
/// the discovered inputs (its prerequisites), both as sorted, deduplicated
/// hermetic tokens. Only the inputs enter a manifest; the targets are
/// parsed to keep the shape honest and diagnosable.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Depfile {
    targets: Vec<PathToken>,
    inputs: Vec<PathToken>,
}

impl Depfile {
    /// The rule targets, sorted by token.
    #[must_use]
    pub fn targets(&self) -> &[PathToken] {
        &self.targets
    }

    /// The discovered inputs, sorted by token.
    #[must_use]
    pub fn inputs(&self) -> &[PathToken] {
        &self.inputs
    }
}

/// The make-syntax depfile parser bound to a [`DiscoveryConfig`]. Parsing
/// is pure logic and total (HM-14 A4); construction is infallible.
#[derive(Clone, Debug)]
pub struct DepfileParser {
    config: DiscoveryConfig,
}

/// The maximum depfile size the parser accepts (HM-118 A2): a larger
/// file refuses with the typed [`GraphError::DepfileInvalid`] before any
/// scan.
const MAX_DEPFILE_BYTES: usize = 8 * 1024 * 1024;

impl DepfileParser {
    /// A parser over `config`.
    #[must_use]
    pub fn new(config: DiscoveryConfig) -> Self {
        DepfileParser { config }
    }

    /// The configuration the parser rewrites paths against.
    #[must_use]
    pub const fn config(&self) -> &DiscoveryConfig {
        &self.config
    }

    /// Parses `text` into the depfile's targets and discovered inputs.
    ///
    /// # Errors
    ///
    /// [`GraphError::DepfileInvalid`] (`HBR-0208`) when no
    /// `target: prerequisites` rule is present or a rule has no target;
    /// [`GraphError::DepPathUnkeyable`] (`HBR-0209`) when a path cannot be
    /// rewritten to a hermetic token (absolute outside every configured
    /// root, or escaping a root with `..`). Parsing is total: malformed
    /// input is a diagnostic, never a panic (HM-14 A4).
    pub fn parse(&self, text: &str) -> GraphResult<Depfile> {
        // HM-118 A2: the depfile is untrusted build output; a file over
        // the parse limit refuses typed before any scan.
        if text.len() > MAX_DEPFILE_BYTES {
            return Err(GraphError::DepfileInvalid {
                detail: format!(
                    "the depfile is {} bytes over the {MAX_DEPFILE_BYTES}-byte parse limit",
                    text.len() - MAX_DEPFILE_BYTES
                ),
            });
        }
        let mut targets = BTreeSet::new();
        let mut inputs = BTreeSet::new();
        let mut saw_rule = false;
        for line in join_continuations(text).lines() {
            let line = strip_comment(line);
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let Some((target, prerequisites)) = split_rule(line) else {
                continue;
            };
            if target.is_empty() {
                return Err(GraphError::DepfileInvalid {
                    detail: format!("rule without a target: {line:?}"),
                });
            }
            saw_rule = true;
            targets.insert(self.rewrite(target)?);
            for prerequisite in prerequisites {
                if prerequisite.is_empty() {
                    continue;
                }
                inputs.insert(self.rewrite(&prerequisite)?);
            }
        }
        if !saw_rule {
            return Err(GraphError::DepfileInvalid {
                detail: "no `target: prerequisites` rule found".to_owned(),
            });
        }
        Ok(Depfile {
            targets: targets.into_iter().collect(),
            inputs: inputs.into_iter().collect(),
        })
    }

    /// Rewrites one depfile path into its hermetic token (HM-14 scope:
    /// "absolute paths rewritten to tokens; SDK and toolchain paths become
    /// `@sdk/` and `@toolchain/` tokens"). Precedence: SDK and toolchain
    /// roots are checked before the worktree root, so a path under both
    /// (an SDK nested inside the worktree) keys by the fingerprint namespace
    /// it semantically belongs to. Relative paths are worktree-relative;
    /// absolute paths must sit under a configured root.
    ///
    /// # Errors
    ///
    /// [`GraphError::DepPathUnkeyable`] (`HBR-0209`) for paths that escape
    /// every root.
    pub fn rewrite(&self, path_text: &str) -> GraphResult<PathToken> {
        let candidate = Path::new(path_text);
        let unkeyable = || GraphError::DepPathUnkeyable {
            path: path_text.to_owned(),
        };
        if candidate.is_absolute() {
            if let Some(sdk_root) = &self.config.sdk_root
                && let Ok(rel) = candidate.strip_prefix(sdk_root)
            {
                return PathToken::sdk(rel).map_err(|_| unkeyable());
            }
            if let Some(toolchain_root) = &self.config.toolchain_root
                && let Ok(rel) = candidate.strip_prefix(toolchain_root)
            {
                return PathToken::toolchain(rel).map_err(|_| unkeyable());
            }
            if let Ok(rel) = candidate.strip_prefix(&self.config.repo_root) {
                return PathToken::new(rel).map_err(|_| unkeyable());
            }
            return Err(unkeyable());
        }
        PathToken::new(candidate).map_err(|_| unkeyable())
    }
}

/// Splices make line continuations: a line whose trailing backslashes are
/// odd continues onto the next line, joined with a single space (the
/// gcc/clang depfile shape). An even trailing count stays literal.
fn join_continuations(text: &str) -> String {
    let mut joined = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let body = line.strip_suffix('\n').unwrap_or(line);
        let trailing = body.chars().rev().take_while(|c| *c == '\\').count();
        if trailing % 2 == 1 {
            let head = body.strip_suffix('\\').unwrap_or(body);
            joined.push_str(head.trim_end());
            joined.push(' ');
        } else {
            joined.push_str(body);
            joined.push('\n');
        }
    }
    joined
}

/// Strips a make comment: an unescaped `#` starts a comment anywhere in the
/// line; `\#` is a literal hash inside a path.
fn strip_comment(line: &str) -> &str {
    let mut escaped = false;
    for (index, byte) in line.bytes().enumerate() {
        match (escaped, byte) {
            (true, _) => escaped = false,
            (false, b'\\') => escaped = true,
            (false, b'#') => return &line[..index],
            (false, _) => {}
        }
    }
    line
}

/// Splits one logical rule line at the first unescaped `:`, tokenizing the
/// prerequisite list on unescaped whitespace (`\ `, `\#`, `\\` unescape
/// into literals; any other backslash sequence stays verbatim). Lines
/// without a colon are not rules.
fn split_rule(line: &str) -> Option<(&str, Vec<String>)> {
    let bytes = line.as_bytes();
    let mut colon = None;
    let mut escaped = false;
    for (index, byte) in bytes.iter().enumerate() {
        match (escaped, *byte) {
            (true, _) => escaped = false,
            (false, b'\\') => escaped = true,
            (false, b':') => {
                colon = Some(index);
                break;
            }
            (false, _) => {}
        }
    }
    let index = colon?;
    let (target, rest) = line.split_at(index);
    Some((target.trim(), tokenize_deps(&rest[1..])))
}

/// Unescapes-and-splits a dependency list: tokens separate on unescaped
/// whitespace; the accepted escapes (`\ `, `\#`, `\\`) become literal
/// characters inside the token.
fn tokenize_deps(deps: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut chars = deps.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.peek().copied() {
                Some(' ' | '#' | '\\') => {
                    current.push(chars.next().expect("peeked"));
                }
                _ => current.push('\\'),
            },
            c if c.is_whitespace() => {
                if !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> DiscoveryConfig {
        DiscoveryConfig {
            repo_root: PathBuf::from("/tmp/fake-root"),
            sdk_root: Some(PathBuf::from("/tmp/fake-sdk")),
            toolchain_root: Some(PathBuf::from("/tmp/fake-toolchain")),
            paranoid: false,
        }
    }

    fn inputs(text: &str) -> Vec<String> {
        DepfileParser::new(config())
            .parse(text)
            .expect("parses")
            .inputs()
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    #[test]
    fn simple_rule_rewrites_relative_and_absolute_paths() {
        let text = "build/app/main.o: src/main.c /tmp/fake-root/include/common.h\n";
        assert_eq!(
            inputs(text),
            ["@repo/include/common.h", "@repo/src/main.c"],
            "relative paths are worktree-relative, absolute paths under the root rewrite"
        );
    }

    #[test]
    fn sdk_and_toolchain_paths_rewrite_to_their_namespaces() {
        let text = "build/a.o: /tmp/fake-sdk/usr/include/assert.h \
                    /tmp/fake-toolchain/usr/bin/clang\n";
        assert_eq!(
            inputs(text),
            ["@sdk/usr/include/assert.h", "@toolchain/usr/bin/clang"],
            "HM-14 A2: SDK and toolchain paths land in their namespaces"
        );
    }

    #[test]
    fn continuations_escaped_spaces_and_hashes_parse() {
        let text =
            "build/app/main.o: src/main.c \\\n  Sources/My\\ File.h \\\n  a\\#b.h \\\n  src/b.h\n";
        assert_eq!(
            inputs(text),
            [
                "@repo/Sources/My File.h",
                "@repo/a#b.h",
                "@repo/src/b.h",
                "@repo/src/main.c"
            ],
            "continuations splice, escaped spaces and hashes stay inside the token"
        );
    }

    #[test]
    fn comments_are_stripped_and_blank_lines_skipped() {
        let text = "# a leading comment\n\nbuild/a.o: src/a.c # trailing comment\n";
        assert_eq!(inputs(text), ["@repo/src/a.c"]);
    }

    #[test]
    fn multiple_rules_merge_and_targets_are_reported() {
        let parsed = DepfileParser::new(config())
            .parse("build/a.o: src/a.c src/shared.h\nbuild/b.o: src/b.c src/shared.h\n")
            .expect("parses");
        assert_eq!(
            parsed
                .targets()
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            ["@repo/build/a.o", "@repo/build/b.o"]
        );
        assert_eq!(
            parsed
                .inputs()
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            ["@repo/src/a.c", "@repo/src/b.c", "@repo/src/shared.h"],
            "duplicates collapse across rules, sorted"
        );
    }

    #[test]
    fn sdk_and_toolchain_roots_take_precedence_over_the_worktree_root() {
        // An SDK nested inside the worktree: the path sits under both roots
        // and must land in the @sdk namespace (HM-14 A2's fingerprint
        // keying, not the repo namespace's per-file hashing).
        let config = DiscoveryConfig {
            repo_root: PathBuf::from("/tmp/fake-root"),
            sdk_root: Some(PathBuf::from("/tmp/fake-root/sdk")),
            toolchain_root: None,
            paranoid: false,
        };
        let parser = DepfileParser::new(config);
        let token = parser
            .rewrite("/tmp/fake-root/sdk/usr/include/assert.h")
            .expect("rewrites");
        assert_eq!(token.to_string(), "@sdk/usr/include/assert.h");
    }

    #[test]
    fn malformed_and_unkeyable_inputs_are_typed_diagnostics() {
        let parser = DepfileParser::new(config());
        for malformed in ["", "   ", "no rule here\n"] {
            let error = parser.parse(malformed).expect_err("no rules");
            assert_eq!(error.diagnostic().code().to_string(), "HBR-0208");
        }
        let error = parser
            .parse(": no target\n")
            .expect_err("a rule without a target");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0208");
        for unkeyable in ["build/a.o: ../escape.c\n", "build/a.o: /etc/passwd\n"] {
            let error = parser.parse(unkeyable).expect_err("escapes every root");
            assert_eq!(error.diagnostic().code().to_string(), "HBR-0209");
        }
    }

    #[test]
    fn relative_paths_reject_parent_components() {
        let parser = DepfileParser::new(config());
        let error = parser
            .rewrite("src/../src/a.c")
            .expect_err("'..' is unrepresentable in a token");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0209");
    }

    #[test]
    fn fingerprint_digest_is_domain_separated_and_stable() {
        let sdk = fingerprint_digest("ios-18.0-sdk");
        assert_ne!(sdk, Digest::of_bytes(b"ios-18.0-sdk"), "domain separated");
        assert_eq!(
            sdk,
            fingerprint_digest("ios-18.0-sdk"),
            "stable for a stable fingerprint"
        );
        assert_ne!(
            sdk,
            fingerprint_digest("ios-18.1-sdk"),
            "a fingerprint change changes the digest"
        );
    }
}
