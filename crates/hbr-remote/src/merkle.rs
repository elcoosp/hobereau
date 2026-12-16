//! The REAPI Merkle input root (HM-99 scope: "Merkle input roots"): the
//! pure builder that lowers a set of input files into the canonical
//! `Directory` tree the REAPI contract digests — leaf files become
//! `FileNode`s, nested directories become their own `Directory` proto
//! blobs, and the root digest names the encoded root proto.
//!
//! Encoding is deterministic (prost serializes fields in tag order; the
//! file and directory lists ride `BTreeMap` iteration, so every node
//! list is sorted by name as the REAPI contract requires), so the same
//! input set always produces the same input-root digest — the identity
//! the `Action.input_root_digest` carries and the worker queues on.
//!
//! The wire half of the input upload (consult
//! [`crate::grpc::GrpcCasBackend::upload_missing`], put only what the
//! server lacks) rides the gRPC backend; this module is the pure
//! vocabulary.

use std::collections::BTreeMap;

use prost::Message as _;

use crate::digest::{DigestFunction, RemoteDigest};
use crate::reapi::build::bazel::remote::execution::v2 as reapi;

/// One Merkle tree over an input set: the encoded root `Directory`, the
/// digest that names it, and EVERY blob the tree contributes (the leaf
/// files and the directory protos, root included).
#[derive(Clone, Debug, PartialEq)]
pub struct MerkleTree {
    /// The root directory proto (decoded form; the encoded bytes are
    /// [`MerkleTree::root_digest_bytes`]).
    pub root: reapi::Directory,
    /// The digest of the encoded root proto (the
    /// `Action.input_root_digest`).
    pub root_digest: reapi::Digest,
    /// Every blob of the tree as `(digest, bytes)`: the leaf files, the
    /// nested directory protos and the root proto. Sorted by digest
    /// hash, deduplicated by digest — the exact list the
    /// `FindMissingBlobs` consult rides.
    pub blobs: Vec<(reapi::Digest, Vec<u8>)>,
}

impl MerkleTree {
    /// Builds the tree over `files` (relative POSIX-ish paths, `dir/name`
    /// for nesting) digested under `function`. An empty set is the valid
    /// empty `Directory` (an empty input root).
    ///
    /// # Panics
    ///
    /// Only if `prost` fails to encode a message of plain strings and
    /// digests — which cannot happen (the same expect the local action
    /// lowering puts rely on).
    #[must_use]
    pub fn build(files: &BTreeMap<String, Vec<u8>>, function: DigestFunction) -> Self {
        let mut blobs: Vec<(reapi::Digest, Vec<u8>)> = Vec::new();
        let root = build_directory(files, function, &mut blobs);
        let root_bytes = encode(&root);
        let root_identity = RemoteDigest::of(function, &root_bytes);
        blobs.push((
            reapi::Digest {
                hash: root_identity.hash.clone(),
                size_bytes: i64::try_from(root_bytes.len()).unwrap_or(i64::MAX),
            },
            root_bytes,
        ));
        blobs.sort_by(|left, right| left.0.hash.cmp(&right.0.hash));
        blobs.dedup_by(|left, right| left.0.hash == right.0.hash);
        let root_digest = reapi::Digest {
            hash: root_identity.hash,
            size_bytes: i64::try_from(root_identity.size).unwrap_or(i64::MAX),
        };
        Self {
            root,
            root_digest,
            blobs,
        }
    }

    /// The encoded root proto bytes (the blob the root digest names —
    /// the last entry the upload consult covers).
    ///
    /// # Panics
    ///
    /// Only if `prost` fails to encode — which cannot happen (the root
    /// was encoded once at construction).
    #[must_use]
    pub fn root_digest_bytes(&self) -> Vec<u8> {
        encode(&self.root)
    }
}

/// Encodes one proto message (the single expect site both the builder
/// and the root accessor ride).
fn encode(message: &reapi::Directory) -> Vec<u8> {
    let mut bytes = Vec::new();
    message
        .encode(&mut bytes)
        .expect("a Directory of strings and digests cannot fail to encode");
    bytes
}

/// Builds one `Directory` for the file set: the files at this level
/// become `FileNode`s, the nested sets become child `Directory` protos
/// (each contributing its blob). `BTreeMap` iteration keeps every node
/// list sorted by name.
fn build_directory(
    files: &BTreeMap<String, Vec<u8>>,
    function: DigestFunction,
    blobs: &mut Vec<(reapi::Digest, Vec<u8>)>,
) -> reapi::Directory {
    let mut directory = reapi::Directory::default();
    // The nested groups keyed by their first path segment.
    let mut nested: BTreeMap<&str, BTreeMap<String, Vec<u8>>> = BTreeMap::new();
    for (path, bytes) in files {
        match path.split_once('/') {
            None => {
                let identity = RemoteDigest::of(function, bytes);
                directory.files.push(reapi::FileNode {
                    name: path.clone(),
                    digest: Some(reapi::Digest {
                        hash: identity.hash.clone(),
                        size_bytes: i64::try_from(identity.size).unwrap_or(i64::MAX),
                    }),
                    is_executable: false,
                    node_properties: None,
                });
                blobs.push((
                    reapi::Digest {
                        hash: identity.hash.clone(),
                        size_bytes: i64::try_from(identity.size).unwrap_or(i64::MAX),
                    },
                    bytes.clone(),
                ));
            }
            Some((head, rest)) => {
                let group = nested.entry(head).or_default();
                let _ = group.insert(rest.to_owned(), bytes.clone());
            }
        }
    }
    for (name, group) in nested {
        let child = build_directory(&group, function, blobs);
        let child_bytes = encode(&child);
        let identity = RemoteDigest::of(function, &child_bytes);
        blobs.push((
            reapi::Digest {
                hash: identity.hash.clone(),
                size_bytes: i64::try_from(identity.size).unwrap_or(i64::MAX),
            },
            child_bytes,
        ));
        directory.directories.push(reapi::DirectoryNode {
            name: name.to_owned(),
            digest: Some(reapi::Digest {
                hash: identity.hash,
                size_bytes: i64::try_from(identity.size).unwrap_or(i64::MAX),
            }),
        });
    }
    directory
}

#[cfg(test)]
mod tests {
    use super::*;
    use hbr_cas::Digest;

    /// The digest identity is BLAKE3 (the workspace hash, §3) unless the
    /// negotiated function says otherwise: the same file set digests
    /// differently under SHA-256, identically under the same function.
    #[test]
    fn the_function_names_the_digests() {
        let mut files = BTreeMap::new();
        let _ = files.insert("f".to_owned(), b"bytes".to_vec());
        let blake = MerkleTree::build(&files, DigestFunction::Blake3);
        let sha = MerkleTree::build(&files, DigestFunction::Sha256);
        assert_ne!(
            blake.root_digest.hash, sha.root_digest.hash,
            "the same set digests differently under the other function"
        );
        let blake_again = MerkleTree::build(&files, DigestFunction::Blake3);
        assert_eq!(
            blake.root_digest.hash, blake_again.root_digest.hash,
            "the same set digests identically under the same function"
        );
    }

    /// Duplicate content (two names, one identity) contributes ONE file
    /// blob — the tree is content-addressed, and the blob list the
    /// upload consult rides is deduplicated.
    #[test]
    fn the_blob_list_dedups_by_identity() {
        let mut files = BTreeMap::new();
        let _ = files.insert("a".to_owned(), b"same".to_vec());
        let _ = files.insert("b".to_owned(), b"same".to_vec());
        let tree = MerkleTree::build(&files, DigestFunction::Blake3);
        // Two distinct FileNodes (the names differ), one content blob
        // plus the root proto.
        assert_eq!(tree.root.files.len(), 2);
        let file_blobs = tree
            .blobs
            .iter()
            .filter(|(digest, _)| digest.hash == Digest::of_bytes(b"same").to_hex())
            .count();
        assert_eq!(file_blobs, 1, "the shared identity contributes one blob");
    }
}
