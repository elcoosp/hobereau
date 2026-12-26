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
/// paths written (`<root>/buildServer.json`, `<root>/.bsp/hobereau.json`).
///
/// # Errors
///
/// [`BspError::DiscoveryWriteFailed`] when the atomic write fails — the
/// root is read-only or the path is not creatable.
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
    write_atomic(&build_server, &bytes).map_err(|error| BspError::DiscoveryWriteFailed {
        detail: error.diagnostic().message().to_owned(),
    })?;
    if let Some(parent) = dot_bsp.parent() {
        std::fs::create_dir_all(parent).map_err(|error| BspError::DiscoveryWriteFailed {
            detail: error.to_string(),
        })?;
    }
    write_atomic(&dot_bsp, &bytes).map_err(|error| BspError::DiscoveryWriteFailed {
        detail: error.diagnostic().message().to_owned(),
    })?;
    Ok(vec![build_server, dot_bsp])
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
