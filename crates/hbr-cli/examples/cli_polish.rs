//! The HM-116 CLI-polish demo (`milestones/HM-116.md`): the completions
//! (five shells + the dynamic `complete-words` verb), the man pages, the
//! did-you-mean suggestions, the help topics, the registry-wide explain
//! and the no-args status screen — all over the real `hbr-cli` surface
//! with fakes on Linux (the demo app fixture; zero real Apple tools).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use hbr_cli::completions::CompletionShell;
use hbr_exec::{ToolDriver, ToolResponse};
use hbr_fixtures::FakeDriver;

fn main() {
    // 1. The five shell scripts generate over the real command tree.
    for shell in [
        CompletionShell::Bash,
        CompletionShell::Zsh,
        CompletionShell::Fish,
        CompletionShell::Elvish,
        CompletionShell::PowerShell,
    ] {
        let script = hbr_cli::completions::script(shell);
        println!("complete {shell}: {} bytes", script.len());
    }

    // 2. The man pages: one page per subcommand over the same tree.
    let pages = hbr_cli::completions::man_pages();
    println!("man pages: {} (first: {})", pages.len(), pages[0].name);

    // 3. The dynamic completion over a fake project root: the targets
    //    come from the real lowering; without a project it answers
    //    empty and never errors.
    let empty: BTreeMap<String, String> = BTreeMap::new();
    let driver: Arc<dyn ToolDriver> = Arc::new(FakeDriver::new(Vec::new()));
    let candidates = hbr_cli::completions::dynamic_values(
        &PathBuf::from("."),
        &empty,
        &driver,
        &["build".to_owned()],
    );
    println!("complete-words build: {candidates:?}");

    // 4. The did-you-mean suggestion: a mistyped subcommand rides the
    //    usage path with the closest valid name.
    let mut out = Vec::new();
    let mut err = Vec::new();
    let exit = hbr_cli::run_argv_with_output(
        &["hobereau", "plam"],
        None,
        Some(&empty),
        &mut out,
        &mut err,
    )
    .expect("the argv parses");
    println!(
        "plam → exit {exit}: {}",
        String::from_utf8_lossy(&err).trim()
    );

    // 5. The help topics render without a project.
    let exit = hbr_cli::run_argv_with_output(
        &["hobereau", "help", "network"],
        None,
        Some(&empty),
        &mut out,
        &mut err,
    )
    .expect("the argv parses");
    println!(
        "help network → exit {exit}: {}",
        String::from_utf8_lossy(&err).lines().next().unwrap_or("")
    );

    // 6. The status screen answers with no subcommand at all.
    let exit = hbr_cli::run_argv_with_output(&["hobereau"], None, Some(&empty), &mut out, &mut err)
        .expect("the argv parses");
    println!(
        "no args → exit {exit}: {}",
        String::from_utf8_lossy(&err).trim()
    );

    // 7. The explain surface answers for a registered code through the
    //    scripted seam (the fake proves the seam, the pin suite iterates
    //    the whole registry).
    let scripted = Arc::new(FakeDriver::new(vec![])) as Arc<dyn ToolDriver>;
    let mut out2 = Vec::new();
    let mut err2 = Vec::new();
    let exit = hbr_cli::run_argv_with_output(
        &["hobereau", "explain", "HBR-0928"],
        Some(scripted),
        Some(&empty),
        &mut out2,
        &mut err2,
    )
    .expect("the argv parses");
    let _ = ToolResponse::plain(0, Vec::new(), Vec::new()); // the seam's shape
    println!(
        "explain HBR-0928 → exit {exit}: {}",
        String::from_utf8_lossy(&err2).trim()
    );
}
