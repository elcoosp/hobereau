//! HM-123 slice b — the A2 archive-extraction hardening pins for the
//! tar grammar (the `upgrade --apply` release archive).
//!
//! Plan pin, quoted verbatim from `milestones/HM-123.md`:
//!
//! > **A2** "Archive extraction rejects path traversal, absolute paths
//! > and symlink escapes (tests for zip, tar, xip, xar)."
//!
//! The apply path runs against the `hbr-fixtures` `FakeDriver` over the
//! real `hbr-exec` seam: the scripted `tar -tvzf` listing is what a
//! hostile release archive would make the real tar print, and the
//! refusal must fire before any `tar -xzf` extraction is spawned.

use std::collections::BTreeMap;
use std::sync::Arc;

use hbr_cli::upgrade::{audit_tar_members, upgrade};
use hbr_exec::{ToolDriver, ToolResponse};
use hbr_fixtures::{FakeDriver, ScriptStep};

/// The release-API body `curl` answers with (HM-116's shape): a newer
/// tag so the apply path proceeds past the version compare.
fn curl_json() -> Vec<u8> {
    br#"{"tag_name":"v9.9.9","name":"v9.9.9"}"#.to_vec()
}

/// The scripted driver for an apply run: the release lookup answers, the
/// archive materializes, and the member listing answers `listing`.
fn apply_driver(listing: &str) -> Arc<FakeDriver> {
    Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["curl", "-fsSL"],
            ToolResponse::plain(0, curl_json(), Vec::new()),
        )
        .creates(
            ".hobereau/tmp/upgrade/hobereau-archive.tar.gz",
            b"tar gz bytes".to_vec(),
        ),
        ScriptStep::new(
            &["tar", "-tvzf"],
            ToolResponse::plain(0, listing.as_bytes().to_vec(), Vec::new()),
        ),
        ScriptStep::new(
            &["tar", "-xzf"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        ),
    ]))
}

/// The `HOME` env the apply path resolves its scratch under.
fn apply_env(root: &std::path::Path) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    env.insert("HOME".to_owned(), root.display().to_string());
    env
}

/// The A2 pin over the tar grammar, member-listing half: the audit
/// refuses an absolute member path.
#[test]
fn a2_tar_absolute_member_refuses() {
    let error = audit_tar_members("hobereau\n/etc/evil\n").expect_err("the absolute refuses");
    assert!(
        format!("{error:?}").contains("absolute"),
        "the refusal names the absolute path: {error:?}"
    );
}

/// The A2 pin over the tar grammar, member-listing half: the audit
/// refuses a `..`-climbing member path.
#[test]
fn a2_tar_parent_directory_member_refuses() {
    let error = audit_tar_members("hobereau\nsub/../../evil\n").expect_err("the traversal refuses");
    assert!(
        format!("{error:?}").contains("parent-directory"),
        "the refusal names the traversal: {error:?}"
    );
}

/// The A2 pin over the tar grammar, symlink half: a symlink member whose
/// target is absolute (the `tar -tvzf` `link -> target` spelling) is an
/// escape — the audit refuses before extraction.
#[test]
fn a2_tar_symlink_absolute_target_refuses() {
    let listing = "lrwxrwxrwx root/root evil -> /etc/passwd\n";
    let error = audit_tar_members(listing).expect_err("the link escape refuses");
    assert!(
        format!("{error:?}").contains("symlink"),
        "the refusal names the symlink escape: {error:?}"
    );
}

/// The A2 pin over the tar grammar, symlink half: a symlink member whose
/// target climbs out with `..` refuses too.
#[test]
fn a2_tar_symlink_parent_target_refuses() {
    let listing = "lrwxrwxrwx root/root evil -> ../../etc/passwd\n";
    let error = audit_tar_members(listing).expect_err("the link escape refuses");
    assert!(
        format!("{error:?}").contains("symlink"),
        "the refusal names the symlink escape: {error:?}"
    );
}

/// A clean listing (the release layout HM-32 writes: a `hobereau`
/// member, directories, in-tree links) audits green.
#[test]
fn a2_tar_clean_listing_audits_green() {
    let listing = "drwxr-xr-x root/root hobereau/\n\
                   -rwxr-xr-x root/root hobereau/binary\n\
                   lrwxrwxrwx root/root hobereau/latest -> binary\n";
    audit_tar_members(listing).expect("the clean listing audits");
}

/// The e2e half: the real apply path audits the downloaded archive's
/// members through the seam and refuses a hostile listing BEFORE any
/// `tar -xzf` extraction is spawned — the extraction invocation never
/// reaches the driver.
#[test]
fn a2_upgrade_apply_audits_members_before_extraction() {
    let root = tempfile::tempdir().expect("the scratch root creates");
    // The hostile archive's member listing: an absolute path member.
    let listing = "hobereau\n/etc/evil\n";
    let driver = apply_driver(listing);
    let driver_dyn: Arc<dyn ToolDriver> = driver.clone();
    let env = apply_env(root.path());
    let error =
        upgrade(root.path(), &env, &driver_dyn, true).expect_err("the hostile archive refuses");
    assert!(
        format!("{error:?}").contains("absolute"),
        "the apply refusal names the hostile member: {error:?}"
    );
    let invocations = driver.invocations();
    assert!(
        invocations
            .iter()
            .all(|request| !request.argv.contains(&"-xzf".to_owned())),
        "no extraction was spawned: {invocations:?}"
    );
    assert!(
        invocations
            .iter()
            .any(|request| request.argv.contains(&"-tvzf".to_owned())),
        "the member audit ran through the real seam"
    );
}
