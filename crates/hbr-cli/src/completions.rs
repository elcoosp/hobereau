//! The HM-116 completion surfaces: `hobereau complete <shell>` prints the
//! static completion script for one of the five shells, generated over
//! the real `Cli::command()` tree, and `hobereau complete-words -- ...`
//! answers the dynamic value completion — targets, schemes and
//! destinations come from the real project lowering, the fixed-value
//! flags from the surface itself. Completion never errors: a project
//! that cannot load simply offers no dynamic candidates.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use clap_complete::shells::Shell;
use hbr_exec::ToolDriver;
use hbr_model::Platform;

use crate::project;

/// The five shells the static scripts generate for — `clap_complete`'s
/// `Shell` re-exported so the A.11 surface names exactly the supported
/// set (bash, zsh, fish, elvish, powershell).
pub use clap_complete::shells::Shell as CompletionShell;

/// The dynamic value flags whose candidates `complete-words` answers:
/// the project-derived nouns (targets, schemes, destinations) plus the
/// fixed-value surface flags.
const DYNAMIC_FLAGS: [&str; 8] = [
    "--target",
    "--scheme",
    "-destination",
    "--profile",
    "--progress",
    "--linker",
    "--format",
    "--host",
];

/// Renders the static completion script for `shell` over the real A.11
/// command tree. The script follows the surface automatically: a new
/// subcommand or flag appears in the next generated script with no
/// hand-maintained list.
#[must_use]
pub fn script(shell: Shell) -> String {
    let mut command = crate::cli::command_tree();
    let mut buffer = Vec::new();
    clap_complete::generate(shell, &mut command, "hobereau", &mut buffer);
    String::from_utf8(buffer).unwrap_or_default()
}

/// One rendered man page: the page name (`hobereau`, `hobereau-build`,
/// …) and the roff text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManPage {
    /// The page name (the file a man installation would use).
    pub name: String,
    /// The rendered roff document.
    pub roff: String,
}

/// Renders the man pages over the real A.11 command tree: one root page
/// plus one page per top-level subcommand (clap's built-in `help` page is
/// the root page's own section, not a separate page). Every page carries
/// the same text the `--help` renders, so the manual cannot drift from
/// the surface.
#[must_use]
pub fn man_pages() -> Vec<ManPage> {
    let command = crate::cli::command_tree();
    let mut pages = Vec::new();
    let root_name = command.get_name().to_owned();
    let root = render_man_page(&command, &root_name);
    pages.push(root);
    for sub in command.get_subcommands() {
        if sub.get_name() == "help" {
            continue;
        }
        let name = format!("{root_name}-{}", sub.get_name());
        pages.push(render_man_page(sub, &name));
    }
    pages
}

/// Renders one man page (title section plus roff body) for `command`.
fn render_man_page(command: &clap::Command, name: &str) -> ManPage {
    let man = clap_mangen::Man::new(command.clone());
    let mut buffer = Vec::new();
    // The title carries the section 1 page name; the body is the same
    // about/usage/options text the CLI renders.
    man.render_title(&mut buffer)
        .expect("an in-memory roff render cannot fail");
    man.render(&mut buffer)
        .expect("an in-memory roff render cannot fail");
    ManPage {
        name: name.to_owned(),
        roff: String::from_utf8(buffer).unwrap_or_default(),
    }
}

/// The xcodebuild destination spelling of one platform: the real
/// `-destination 'platform=…'` strings xcodebuild's shim passes through.
fn destination_for(platform: Platform) -> String {
    match platform {
        Platform::MacOs => "platform=macOS",
        Platform::Ios => "platform=iOS Simulator",
        Platform::TvOs => "platform=tvOS Simulator",
        Platform::WatchOs => "platform=watchOS Simulator",
        Platform::VisionOs => "platform=visionOS Simulator",
        Platform::Catalyst => "platform=macOS,variant=Mac Catalyst",
    }
    .to_owned()
}

/// The fixed-value candidates the surface itself defines (no project
/// needed): the profile presets, the progress modes, the backend policy,
/// the graph formats and the doctor host class.
fn fixed_values(flag: &str) -> Vec<String> {
    match flag {
        "--profile" => vec!["default".to_owned(), "dev-loop".to_owned()],
        "--progress" => ["auto", "tui", "plain", "json", "ninja"]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        "--linker" => ["auto", "peregrine", "ld64"]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        "--format" => ["dot", "json", "mermaid"]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        "--host" => vec!["linux".to_owned()],
        _ => Vec::new(),
    }
}

/// Answers the dynamic value completion for `words`: the command line so
/// far, whose last element is the partial being completed. The word
/// before it decides the candidate set:
///
/// - `--target` — the real target table's names, from the project
///   lowering;
/// - `--scheme` — the project's schemes (the manifest project name and
///   any workspace package names);
/// - `-destination` — the destination strings the project's platforms
///   spell (`platform=macOS`, …);
/// - the fixed-value flags — the surface's own enum values;
/// - no trigger — the subcommand names, when completing the first word.
///
/// Every candidate is filtered by the partial prefix. A project that
/// cannot load yields no project-derived candidates and no error —
/// completion must never fail the shell.
pub fn dynamic_values(
    root: &Path,
    env: &BTreeMap<String, String>,
    driver: &Arc<dyn ToolDriver>,
    words: &[String],
) -> Vec<String> {
    let Some(partial) = words.last().map(String::as_str) else {
        return Vec::new();
    };
    let trigger = words
        .len()
        .checked_sub(2)
        .and_then(|index| words.get(index))
        .map(String::as_str);
    let unfiltered: Vec<String> = match trigger {
        Some(flag) if flag == "--target" || flag == "--scheme" || flag == "-destination" => {
            project_values(root, env, driver, flag)
        }
        Some(flag) if DYNAMIC_FLAGS.contains(&flag) => fixed_values(flag),
        _ if words.len() == 1 => crate::suggest::subcommand_names(),
        _ => Vec::new(),
    };
    unfiltered
        .into_iter()
        .filter(|candidate| candidate.starts_with(partial))
        .collect()
}

/// The project-derived candidates (targets, schemes, destinations) from
/// the real lowering; a load failure returns an empty set.
fn project_values(
    root: &Path,
    env: &BTreeMap<String, String>,
    driver: &Arc<dyn ToolDriver>,
    flag: &str,
) -> Vec<String> {
    let Ok(loaded) = project::load_project(root, env, driver) else {
        return Vec::new();
    };
    match flag {
        "--target" => loaded.targets.iter().map(|t| t.name.clone()).collect(),
        // The scheme the A.11 surface reports (`hobereau list`): the
        // manifest project name — one shared scheme per package.
        "--scheme" => vec![loaded.manifest.project.name.clone()],
        "-destination" => {
            let mut destinations: Vec<String> = loaded
                .targets
                .iter()
                .flat_map(|target| target.platforms.iter())
                .copied()
                .map(destination_for)
                .collect();
            destinations.sort_unstable();
            destinations.dedup();
            destinations
        }
        _ => Vec::new(),
    }
}
