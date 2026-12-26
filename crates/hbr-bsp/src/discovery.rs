//! The BSP discovery files: `buildServer.json` at the workspace root and
//! `.bsp/hobereau.json` inside it (the two locations the BSP discovery
//! spec names). Deterministic bytes, written through the atomic-write
//! seam; a refused write is typed (`HBR-2106`), never a partial file.

use std::path::PathBuf;

use hbr_fs::write_atomic;

use crate::error::BspError;

/// The server name the discovery files carry.
pub const BSP_SERVER_NAME: &str = "hobereau-bsp";
/// The BSP version the server speaks.
pub const BSP_VERSION: &str = "2.0.0";

/// The `buildServer.json` document: the server identity, its capabilities
/// and the argv a BSP client spawns.
#[must_use]
pub fn build_server_json(version: &str) -> serde_json::Value {
    serde_json::json!({
        "name": BSP_SERVER_NAME,
        "version": version,
        "bspVersion": BSP_VERSION,
        "languages": ["swift", "c", "cpp", "objective-c", "objective-c++"],
        "capabilities": {
            "compileProvider": {
                "languageIds": ["swift", "c", "cpp", "objective-c", "objective-c++"]
            },
            "inverseSourceProvider": true,
            "sourcesProvider": true
        },
        "argv": ["hobereau", "bsp"]
    })
}

/// Writes both discovery files under the workspace root and returns the
/// paths (`<root>/buildServer.json`, `<root>/.bsp/hobereau.json`).
///
/// A discovery file that already exists is left untouched: a client (or
/// the recording harness) may own it with a different argv, and the
/// atomic-write seam never clobbers it. A missing file lands
/// deterministically from [`build_server_json`].
///
/// # Errors
///
/// [`BspError::DiscoveryWriteFailed`] when a missing file cannot be
/// written — the root is read-only or the path is not creatable.
pub fn write_discovery(
    root: &std::path::Path,
    version: &str,
) -> crate::error::BspResult<Vec<PathBuf>> {
    let document = build_server_json(version);
    let bytes =
        serde_json::to_vec_pretty(&document).map_err(|error| BspError::DiscoveryWriteFailed {
            detail: error.to_string(),
        })?;
    let build_server = root.join("buildServer.json");
    let dot_bsp = root.join(".bsp").join("hobereau.json");
    write_discovery_file(&build_server, &bytes)?;
    if let Some(parent) = dot_bsp.parent() {
        std::fs::create_dir_all(parent).map_err(|error| BspError::DiscoveryWriteFailed {
            detail: error.to_string(),
        })?;
    }
    write_discovery_file(&dot_bsp, &bytes)?;
    Ok(vec![build_server, dot_bsp])
}

/// Writes one discovery file when it does not exist yet; an existing file
/// is the client's and stays byte-for-byte untouched.
fn write_discovery_file(path: &std::path::Path, bytes: &[u8]) -> crate::error::BspResult<()> {
    if path.is_file() {
        return Ok(());
    }
    write_atomic(path, bytes).map_err(|error| BspError::DiscoveryWriteFailed {
        detail: error.diagnostic().message().to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both files land under the root with the documented identity and
    /// the spawnable argv.
    #[test]
    fn discovery_files_land_atomically_under_the_root() {
        let dir = std::env::temp_dir().join(format!("hm106-discovery-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let written = write_discovery(&dir, env!("CARGO_PKG_VERSION")).expect("writes");
        assert_eq!(written.len(), 2);
        assert!(written[0].ends_with("buildServer.json"));
        assert!(written[1].ends_with(".bsp/hobereau.json"));
        let text = std::fs::read_to_string(&written[0]).expect("reads");
        let document: serde_json::Value = serde_json::from_str(&text).expect("parses");
        assert_eq!(document["name"], BSP_SERVER_NAME);
        assert_eq!(document["bspVersion"], BSP_VERSION);
        assert_eq!(document["argv"][0], "hobereau");
        assert_eq!(document["argv"][1], "bsp");
        // SourceKit-LSP's BuildServerConfig requires the languages array.
        let languages = document["languages"].as_array().expect("languages array");
        for language in ["swift", "c", "cpp", "objective-c", "objective-c++"] {
            assert!(
                languages.iter().any(|value| value == language),
                "buildServer.json carries {language}"
            );
        }
        let second = std::fs::read_to_string(&written[1]).expect("reads");
        assert_eq!(text, second, "both files carry identical bytes");
    }

    /// An existing discovery file belongs to the client and is never
    /// clobbered: the server's startup write preserves its bytes while
    /// still landing the missing sibling file.
    #[test]
    fn existing_discovery_files_are_never_clobbered() {
        let dir = std::env::temp_dir().join(format!("hm106-discovery-keep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let client_owned = br#"{"name":"client","argv":["./custom-server"]}"#;
        std::fs::write(dir.join("buildServer.json"), client_owned).expect("seed client file");

        let written = write_discovery(&dir, env!("CARGO_PKG_VERSION")).expect("writes");
        assert_eq!(written.len(), 2);
        assert_eq!(
            std::fs::read_to_string(&written[0]).expect("reads"),
            String::from_utf8_lossy(client_owned),
            "a client-owned buildServer.json is preserved byte-for-byte"
        );
        assert!(
            written[1].is_file(),
            "the missing .bsp/hobereau.json still lands"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The discovery document is deterministic and never carries the
    /// host's workspace root (nothing keyed or cached may embed it).
    #[test]
    fn discovery_document_is_deterministic_and_host_neutral() {
        let first = build_server_json("1.2.3");
        let second = build_server_json("1.2.3");
        assert_eq!(first, second);
        let rendered = serde_json::to_string(&first).expect("renders");
        assert!(!rendered.contains("/Users/"), "no user path: {rendered}");
        assert!(
            !rendered.contains(std::env::temp_dir().to_string_lossy().as_ref()),
            "no temp path: {rendered}"
        );
        let renamed = build_server_json("9.9.9");
        assert_eq!(renamed["version"], "9.9.9", "the version rides through");
    }
}
