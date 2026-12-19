//! The REAPI `Action`/`Command` vocabulary lowering (HM-97 slice c,
//! scope line: "gRPC (tonic): `ContentAddressableStorage`, `ByteStream` with
//! compressed blobs, `ActionCache`, `Capabilities`" — the `ActionCache` verbs
//! key on the Action digest, and the digest is constructed from the
//! command). Pure logic, no wire: the spec lowers to the canonical
//! protobuf bytes the REAPI contract digests, and the digest rides the
//! negotiated function ([`crate::digest::RemoteDigest`]).
//!
//! Encoding is deterministic (prost serializes fields in tag order with
//! no map iteration), so the same spec always produces the same action
//! digest — the property the cache identity depends on.

use prost::Message as _;

use crate::digest::{DigestFunction, RemoteDigest};
use crate::reapi::build::bazel::remote::execution::v2 as reapi;

/// The hobereau-side description of one action: the command the remote
/// action cache keys on, plus the input tree identity the Action names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionSpec {
    /// The argv, exactly as the tool would spell it.
    pub argv: Vec<String>,
    /// The environment variables, in REAPI's name/value shape.
    pub env: Vec<(String, String)>,
    /// The working directory (the REAPI `Command.working_directory`).
    pub working_directory: String,
    /// The output paths the action declares.
    pub output_paths: Vec<String>,
    /// The input root's digest (lowercase hex, the local CAS's BLAKE3
    /// identity of the input tree).
    pub input_tree_hex: String,
    /// The input root's encoded size in bytes (the REAPI `Digest` shape
    /// is hash plus size; the Merkle builder [`crate::merkle::MerkleTree`]
    /// computes both). `0` is the neutral base for struct-update
    /// literals — a spec lowered through this field alone digests to an
    /// input root the worker cannot fetch.
    pub input_tree_size: i64,
    /// The platform properties the command declares (`Command.platform`
    /// — the wire carrier the REAPI vocabulary names), sorted by name
    /// (the REAPI contract). The fingerprints ride here (HM-99 A2).
    pub platform: Vec<(String, String)>,
    /// The action timeout (the REAPI `Action.timeout` — part of the
    /// action's identity: two actions differing only in timeout digest
    /// differently). `None` lets the server impose its own.
    pub timeout: Option<prost_types::Duration>,
}

impl Default for ActionSpec {
    /// The neutral base for struct-update literals (the `ToolRequest`
    /// pattern): no argv, no env, no platform, no timeout, an empty
    /// input root — never a spawnable spec by itself.
    fn default() -> Self {
        ActionSpec {
            argv: Vec::new(),
            env: Vec::new(),
            working_directory: String::new(),
            output_paths: Vec::new(),
            input_tree_hex: String::new(),
            input_tree_size: 0,
            platform: Vec::new(),
            timeout: None,
        }
    }
}

impl ActionSpec {
    /// Lowers the spec to the canonical `Command` bytes (the command blob
    /// the REAPI contract would store in the CAS).
    ///
    /// # Panics
    ///
    /// Only if `prost` fails to encode a message of plain strings — which
    /// cannot happen (the same expect the local manifest puts rely on).
    #[must_use]
    pub fn command_bytes(&self) -> Vec<u8> {
        let command = reapi::Command {
            arguments: self.argv.clone(),
            environment_variables: self
                .env
                .iter()
                .map(|(name, value)| reapi::command::EnvironmentVariable {
                    name: name.clone(),
                    value: value.clone(),
                })
                .collect(),
            working_directory: self.working_directory.clone(),
            output_paths: self.output_paths.clone(),
            platform: (!self.platform.is_empty()).then(|| reapi::Platform {
                properties: self
                    .platform
                    .iter()
                    .map(|(name, value)| reapi::platform::Property {
                        name: name.clone(),
                        value: value.clone(),
                    })
                    .collect(),
            }),
            ..reapi::Command::default()
        };
        let mut bytes = Vec::new();
        command
            .encode(&mut bytes)
            .expect("a Command of strings cannot fail to encode");
        bytes
    }

    /// Lowers the spec to the canonical `Action` bytes: the command
    /// digest over the lowered Command, the input root digest the spec
    /// carries, nothing else set.
    ///
    /// # Panics
    ///
    /// Only if `prost` fails to encode digests — which cannot happen.
    #[must_use]
    pub fn action_bytes(&self) -> Vec<u8> {
        let command_digest = reapi::Digest {
            hash: hbr_cas::Digest::of_bytes(&self.command_bytes()).to_hex(),
            size_bytes: i64::try_from(self.command_bytes().len()).unwrap_or(i64::MAX),
        };
        let action = reapi::Action {
            command_digest: Some(command_digest),
            input_root_digest: Some(reapi::Digest {
                hash: self.input_tree_hex.clone(),
                size_bytes: self.input_tree_size,
            }),
            timeout: self.timeout,
            ..reapi::Action::default()
        };
        let mut bytes = Vec::new();
        action
            .encode(&mut bytes)
            .expect("an Action of digests cannot fail to encode");
        bytes
    }

    /// The action digest under `function` — the key the `ActionCache` verbs
    /// ride (`GetActionResult`/`UpdateActionResult`).
    #[must_use]
    pub fn action_digest(&self, function: DigestFunction) -> RemoteDigest {
        RemoteDigest::of(function, &self.action_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> ActionSpec {
        ActionSpec {
            argv: vec![
                "swiftc".to_owned(),
                "-c".to_owned(),
                "main.swift".to_owned(),
            ],
            env: vec![("TOOLCHAIN_ROOT".to_owned(), "/opt/toolchain".to_owned())],
            working_directory: "src".to_owned(),
            output_paths: vec!["main.o".to_owned()],
            input_tree_hex: "ab".repeat(32),
            ..ActionSpec::default()
        }
    }

    /// The lowering is canonical and deterministic: the Command bytes
    /// decode back to the spec's fields, and the same spec always
    /// produces the same action digest (the cache-identity property).
    #[test]
    fn the_spec_lowers_deterministically() {
        let spec = spec();
        let command = reapi::Command::decode(spec.command_bytes().as_slice())
            .expect("the Command bytes decode");
        assert_eq!(command.arguments, spec.argv);
        assert_eq!(
            command
                .environment_variables
                .iter()
                .map(|variable| (variable.name.clone(), variable.value.clone()))
                .collect::<Vec<_>>(),
            spec.env
        );
        assert_eq!(command.working_directory, "src");
        assert_eq!(command.output_paths, vec!["main.o".to_owned()]);

        let first = spec.action_digest(DigestFunction::Blake3);
        let second = spec.action_digest(DigestFunction::Blake3);
        assert_eq!(first, second, "the same spec digests identically");

        let mut different = spec.clone();
        different.argv[1] = "-emit-object".to_owned();
        assert_ne!(
            spec.action_digest(DigestFunction::Blake3),
            different.action_digest(DigestFunction::Blake3),
            "a changed command changes the digest"
        );
    }
}
