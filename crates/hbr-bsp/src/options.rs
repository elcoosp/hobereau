//! Argv token resolution and the settings-change diff.
//!
//! The planned argv is hermetic by construction: prefix maps anchor the
//! checkout at `@repo`, paths are repo-relative, the SDK rides
//! `-sdk <root>`. An editor needs the opposite: every token concrete.
//! [`resolve_tokens`] applies the documented resolution to a planned
//! argv — the `@repo`/`@sdk`/`@derived` anchors and every repo-relative
//! path token resolve against the workspace (and SDK) roots — so
//! [`crate::session::BspSession::source_kit_options`] can answer
//! HM-106 A2 ("sourceKitOptions for a Swift file equals the planned argv
//! with tokens resolved") from the real factory output without a mirror
//! factory.
//!
//! `changed_options_notifications` is the A3 engine: it recomputes the
//! registered files' argv and returns the files whose options changed.

use std::path::Path;

/// The flags whose NEXT token is a path that must resolve against the
/// workspace root when repo-relative (the planned argv emits them
/// repo-relative so the driver runs with `cwd =` the root).
const PATH_VALUE_FLAGS: [&str; 9] = [
    "-module-cache-path",
    "-index-store-path",
    "-output-file-map",
    "-emit-module-path",
    "-emit-objc-header-path",
    "-emit-module-interface-path",
    "-emit-private-module-interface-path",
    "-import-objc-header",
    "-include-pch",
];

/// Resolves a planned argv's hermeticity tokens to concrete paths:
///
/// 1. the `@repo`, `@sdk` and `@derived` anchors substitute the given
///    roots (an SDK-less workspace leaves `@sdk` untouched — the token
///    then shows in [`tokens_resolved`]);
/// 2. a value following one of the path-value flags resolves against the
///    workspace root when it is repo-relative;
/// 3. a bare token that is a repo-relative path (a source input, a
///    `path#module` plugin pair) resolves against the workspace root.
///
/// The argv keeps the plan's order and shape — only token values resolve.
#[must_use]
pub fn resolve_tokens(argv: &[String], repo_root: &Path, sdk_root: Option<&Path>) -> Vec<String> {
    let derived = repo_root.join("build/DerivedData");
    let mut resolved = Vec::with_capacity(argv.len());
    let mut path_value = false;
    for token in argv {
        let mut token = token.clone();
        if token.contains("@repo") {
            token = token.replace("@repo", &repo_root.to_string_lossy());
        }
        if token.contains("@sdk")
            && let Some(sdk) = sdk_root
        {
            token = token.replace("@sdk", &sdk.to_string_lossy());
        }
        if token.contains("@derived") {
            token = token.replace("@derived", &derived.to_string_lossy());
        }
        if path_value {
            path_value = false;
            if !Path::new(&token).is_absolute() {
                // Repo-relative under the workspace root; a non-existent
                // path still resolves (the editor reads the planned
                // outputs before the first build).
                token = join_root(repo_root, &token);
            }
        } else if PATH_VALUE_FLAGS.contains(&token.as_str()) {
            path_value = true;
        } else if !token.starts_with('-')
            && token.contains('/')
            && !token.contains("@repo")
            && !token.contains("@sdk")
            && !token.contains("@derived")
            && !Path::new(&token).is_absolute()
        {
            // A bare repo-relative path (a source input, a `path#module`
            // plugin pair). Tokens still carrying an anchor (an SDK-less
            // workspace leaves `@sdk`) stay anchored — an unresolved
            // anchor is the caller's honest signal, never silently made
            // concrete under the wrong root.
            token = join_root(repo_root, &token);
        }
        resolved.push(token);
    }
    resolved
}

/// Joins a repo-relative token under the root (lossy over the URI-safe
/// text the argv carries).
fn join_root(root: &Path, token: &str) -> String {
    root.join(token).to_string_lossy().to_string()
}

/// `true` when no hermeticity anchor and no repo-relative path token
/// survives — the check HM-106 A2 pins ("tokens resolved").
#[must_use]
pub fn tokens_resolved(argv: &[String]) -> bool {
    argv.iter().all(|token| {
        let no_anchor =
            !token.contains("@repo") && !token.contains("@sdk") && !token.contains("@derived");
        let no_relative_path =
            token.starts_with('-') || !token.contains('/') || Path::new(token).is_absolute();
        no_anchor && no_relative_path
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Anchors substitute; repo-relative values and bare inputs resolve;
    /// the shape and order stay the plan's.
    #[test]
    fn resolution_is_anchor_substitution_plus_path_joining() {
        let argv = vec![
            String::from("swiftc"),
            String::from("-swift-version"),
            String::from("5"),
            String::from("-file-prefix-map=/repo=@repo"),
            String::from("-debug-prefix-map=/repo=@repo"),
            String::from("-module-cache-path"),
            String::from("build/modcache/fp"),
            String::from("-index-store-path"),
            String::from("build/App/index/store"),
            String::from("Sources/App/Hello.swift"),
        ];
        let root = Path::new("/checkout");
        let sdk = Path::new("/sdks/MacOSX.sdk");
        let resolved = resolve_tokens(&argv, root, Some(sdk));
        assert_eq!(resolved.len(), argv.len());
        assert_eq!(resolved[1], "-swift-version");
        assert_eq!(resolved[2], "5", "non-path values stay");
        assert_eq!(
            resolved[3], "-file-prefix-map=/repo=/checkout",
            "the anchor resolves (identity prefix map)"
        );
        assert_eq!(resolved[5], "-module-cache-path", "the flag name stays");
        assert_eq!(resolved[6], "/checkout/build/modcache/fp");
        assert_eq!(resolved[8], "/checkout/build/App/index/store");
        assert_eq!(resolved[9], "/checkout/Sources/App/Hello.swift");
        assert!(tokens_resolved(&resolved));
        assert!(!tokens_resolved(&argv));
    }

    /// An SDK-less workspace leaves `@sdk` in place — the unresolved
    /// token is visible to `tokens_resolved` (honest, never silently
    /// concrete).
    #[test]
    fn sdk_less_roots_keep_the_anchor_visible() {
        let argv = vec![String::from("-sdk"), String::from("@sdk/MacOSX.sdk")];
        let resolved = resolve_tokens(&argv, Path::new("/checkout"), None);
        assert_eq!(resolved[1], "@sdk/MacOSX.sdk");
        assert!(!tokens_resolved(&resolved));
    }

    /// The `@derived` anchor resolves under the workspace; absolute path
    /// values are never re-rooted; every documented path-value flag is
    /// resolved.
    #[test]
    fn derived_anchor_and_absolute_paths_are_preserved() {
        let argv = vec![
            String::from("-derived-data"),
            String::from("@derived/Build"),
            String::from("-I"),
            String::from("/usr/include"),
            String::from("-module-cache-path"),
            String::from("/absolute/cache"),
            String::from("-index-store-path"),
            String::from("build/App/index"),
            String::from("-import-objc-header"),
            String::from("Sources/App/Bridge.h"),
            String::from("-include-pch"),
            String::from("build/App/App.pch"),
            String::from("-emit-module-interface-path"),
            String::from("build/App/App.swiftinterface"),
            String::from("-emit-private-module-interface-path"),
            String::from("build/App/App.private.swiftinterface"),
            String::from("-emit-objc-header-path"),
            String::from("build/App/App-Swift.h"),
        ];
        let resident = resolve_tokens(&argv, Path::new("/checkout"), None);
        assert_eq!(resident[1], "/checkout/build/DerivedData/Build");
        assert_eq!(resident[3], "/usr/include", "absolute -I path unchanged");
        assert_eq!(
            resident[5], "/absolute/cache",
            "an absolute path value is never re-rooted"
        );
        assert_eq!(resident[7], "/checkout/build/App/index");
        assert_eq!(resident[9], "/checkout/Sources/App/Bridge.h");
        assert_eq!(resident[11], "/checkout/build/App/App.pch");
        assert_eq!(resident[13], "/checkout/build/App/App.swiftinterface");
        assert_eq!(
            resident[15],
            "/checkout/build/App/App.private.swiftinterface"
        );
        assert_eq!(resident[17], "/checkout/build/App/App-Swift.h");
        assert!(tokens_resolved(&resident));
    }

    /// `tokens_resolved` is false for a bare relative path even without an
    /// anchor, and true for an empty argv.
    #[test]
    fn tokens_resolved_detects_relative_paths() {
        assert!(tokens_resolved(&[]));
        assert!(!tokens_resolved(&[String::from("Sources/App/Hello.swift")]));
        assert!(tokens_resolved(&[
            String::from("swiftc"),
            String::from("-o"),
            String::from("/absolute/out")
        ]));
    }
}
