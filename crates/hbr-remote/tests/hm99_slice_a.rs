//! HM-99 pin suite, slice a (the execution lane): the `REAPI`
//! `Execution` service vocabulary over the real tonic lane — the Merkle input root
//! builder, the missing-blobs-only input upload and the fake REAPI
//! executor the later slices lower `ToolRequest`s onto. A4 exercises the
//! call-recording reference server's request journal: the input tree's
//! upload consults `FindMissingBlobs` first and only the missing blobs
//! cross the wire.

use std::collections::BTreeMap;

use hbr_cas::Digest;
use hbr_remote::digest::{DigestFunction, RemoteDigest};
use hbr_remote::error::RemoteError;
use hbr_remote::grpc::GrpcCasBackend;
use hbr_remote::merkle::MerkleTree;
use hbr_remote::mock_reapi::MockReapiServer;
use hbr_remote::reapi::build::bazel::remote::execution::v2 as reapi;
use prost::Message as _;

fn files() -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    let _ = files.insert("a.txt".to_owned(), b"alpha".to_vec());
    let _ = files.insert("dir/b.txt".to_owned(), b"beta".to_vec());
    let _ = files.insert("dir/c.bin".to_owned(), vec![7_u8; 128]);
    files
}

// HM-99 A4: "Input trees upload only missing blobs (FindMissingBlobs
// call-recording test)."
//
// The tree builder produces every blob the REAPI contract needs (the
// leaf files and the directory protos); the upload consults
// `FindMissingBlobs` with the whole set and puts ONLY the missing
// subset — and a repeat upload of the unchanged tree issues no
// `BatchUpdateBlobs` at all. The recording is the reference server's
// request journal (the HM-98 slice-a precedent).
#[test]
fn the_input_tree_uploads_only_missing_blobs() {
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = GrpcCasBackend::connect(server.addr(), "").expect("backend connects");

    let tree = MerkleTree::build(&files(), DigestFunction::Blake3);
    // Five blobs: three leaf files, the `dir/` directory proto and the
    // root directory proto.
    assert_eq!(tree.blobs.len(), 5, "the tree carries every blob it names");

    // One blob is already on the server: it must never cross the wire.
    let known = &tree.blobs[1];
    server.put_blob(&known.0.hash, &known.1);

    let report = backend
        .upload_missing(&tree.blobs)
        .expect("the first upload succeeds");
    assert_eq!(
        (report.requested, report.missing, report.uploaded),
        (5, 4, 4),
        "only the missing four are requested of the put verb"
    );

    let updates: Vec<String> = server
        .requests()
        .into_iter()
        .filter(|line| line.starts_with("ContentAddressableStorage/BatchUpdateBlobs"))
        .collect();
    assert_eq!(
        updates,
        vec!["ContentAddressableStorage/BatchUpdateBlobs 4".to_owned()],
        "one batch put carrying exactly the missing blobs"
    );

    // The unchanged tree re-uploads nothing: the server already holds
    // every blob the digests name.
    let second = backend
        .upload_missing(&tree.blobs)
        .expect("the repeat upload succeeds");
    assert_eq!(
        (second.missing, second.uploaded),
        (0, 0),
        "an unchanged tree uploads nothing"
    );
    let updates: Vec<String> = server
        .requests()
        .into_iter()
        .filter(|line| line.starts_with("ContentAddressableStorage/BatchUpdateBlobs"))
        .collect();
    assert_eq!(
        updates.len(),
        1,
        "no second BatchUpdateBlobs crossed the wire: {updates:?}"
    );
}

// HM-99 scope: "Merkle input roots". The T1 correctness pins for the
// builder: every blob the tree names hashes to the digest that names it
// (content identity), the nodes of each `Directory` sort by name (the
// REAPI contract), a nested directory contributes its own proto blob
// and the root digest is the digest of the encoded root proto.
#[test]
fn the_merkle_tree_digests_verify_and_nodes_sort() {
    let tree = MerkleTree::build(&files(), DigestFunction::Blake3);

    for (digest, bytes) in &tree.blobs {
        let identity = Digest::of_bytes(bytes);
        assert_eq!(
            digest.hash,
            identity.to_hex(),
            "the blob hashes to its digest"
        );
        assert_eq!(
            u64::try_from(digest.size_bytes).unwrap_or(u64::MAX),
            bytes.len() as u64,
            "the digest size names the blob size"
        );
    }

    let root = reapi::Directory::decode(tree.root_digest_bytes().as_slice())
        .expect("the root proto decodes");
    let names: Vec<&str> = root.files.iter().map(|file| file.name.as_str()).collect();
    assert_eq!(names, vec!["a.txt"], "the root's files sort by name");
    let dirs: Vec<&str> = root
        .directories
        .iter()
        .map(|dir| dir.name.as_str())
        .collect();
    assert_eq!(dirs, vec!["dir"], "the root's directories sort by name");

    let dir_node = &root.directories[0];
    let dir_digest = tree
        .blobs
        .iter()
        .find(|(digest, _)| digest.hash == dir_node.digest.as_ref().unwrap().hash)
        .expect("the child directory proto is one of the tree's blobs");
    let child = reapi::Directory::decode(dir_digest.1.as_slice()).expect("the child decodes");
    let child_names: Vec<&str> = child.files.iter().map(|file| file.name.as_str()).collect();
    assert_eq!(
        child_names,
        vec!["b.txt", "c.bin"],
        "the child's files sort by name"
    );

    let root_identity = Digest::of_bytes(&tree.root_digest_bytes());
    assert_eq!(
        tree.root_digest.hash,
        root_identity.to_hex(),
        "the root digest is the encoded root proto's identity"
    );

    let empty = MerkleTree::build(&BTreeMap::new(), DigestFunction::Blake3);
    let empty_root =
        reapi::Directory::decode(empty.root_digest_bytes().as_slice()).expect("the empty decodes");
    assert!(
        empty_root.files.is_empty() && empty_root.directories.is_empty(),
        "an empty input tree is the valid empty Directory"
    );
    assert_eq!(
        empty.blobs.len(),
        1,
        "the empty tree contributes its root proto"
    );
}

fn outcome_result(exit: i32, stdout: &[u8]) -> reapi::ActionResult {
    reapi::ActionResult {
        exit_code: exit,
        stdout_raw: stdout.to_vec(),
        ..reapi::ActionResult::default()
    }
}

// HM-99 scope: "REAPI Execute/WaitExecution". The client is a real
// tonic `gRPC` client over the `Execution` service: it streams the
// operations (the queued update arrives before the completion), decodes
// the `ExecuteResponse` Any and surfaces the action result; the
// reference server's journal carries the call.
#[test]
fn the_executor_completes_the_seeded_action() {
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let action = RemoteDigest::of(DigestFunction::Blake3, b"the-action-bytes");
    server.seed_execution(&action.hash, outcome_result(0, b"remote-stdout"), false);
    let executor = hbr_remote::exec::RemoteExecutor::connect(server.addr(), "")
        .expect("the executor connects");

    let outcome = executor.execute(&action).expect("the execution completes");
    assert_eq!(outcome.result.exit_code, 0);
    assert_eq!(outcome.result.stdout_raw, b"remote-stdout");
    assert!(!outcome.cached, "a freshly executed action is not cached");
    assert_eq!(
        outcome.updates, 1,
        "one queued update streamed before the completion"
    );
    let key = format!("{}-{}", action.hash, action.size);
    assert!(
        server
            .requests()
            .iter()
            .any(|line| line.starts_with(&format!("Execution/Execute {key}"))),
        "the execute call rides the real Execution service"
    );

    // The completed-with-status shape: the execution ended but failed —
    // the typed refusal, never a silent drop.
    let failed = RemoteDigest::of(DigestFunction::Blake3, b"the-failed-action");
    server.fail_execution(&failed.hash, 13, "the fake worker exploded");
    let error = executor.execute(&failed).expect_err("the failure is typed");
    assert!(
        matches!(error, RemoteError::ExecFailed { .. }),
        "a completed-with-status execution is the ExecFailed variant: {error}"
    );

    // The operation-error shape: the operation itself ended in an error.
    let errored = RemoteDigest::of(DigestFunction::Blake3, b"the-errored-action");
    server.error_operation(&errored.hash, 2, "the operation was cancelled");
    let error = executor.execute(&errored).expect_err("the error is typed");
    assert!(
        matches!(error, RemoteError::ExecFailed { .. }),
        "an operation error is the ExecFailed variant: {error}"
    );
}
