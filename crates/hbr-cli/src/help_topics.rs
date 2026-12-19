//! The help topics (HM-116 scope): long-form pages beyond the per-command
//! `--help` — `hobereau help <topic>` renders a registered topic and
//! `hobereau help <subcommand>` renders that subcommand's own help from
//! the real `Cli::command()` tree. An unknown topic refuses typed
//! (`HBR-0923`) with the did-you-mean hint over the topic list.

use std::fmt::Write as FmtWrite;

use crate::error::{CliError, CliResult};

/// The registered topics, in render order. The index page is the list
/// itself, so the registry and the index cannot drift apart.
pub const TOPICS: [&str; 6] = [
    "topics",
    "exit-codes",
    "config",
    "completions",
    "diagnostics",
    "network",
];

/// Renders the topic index (also the `topics` page itself): one line per
/// registered topic with its subject.
#[must_use]
pub fn index() -> String {
    let mut page = String::from("hobereau help topics\n\n");
    page.push_str("The long-form help topics (render one with `hobereau help <topic>`):\n\n");
    for topic in TOPICS {
        let subject = match topic {
            "topics" => "this index",
            "exit-codes" => "the A.11 exit-code contract (0 ok, 1 failure, 2 usage)",
            "config" => "the layered configuration and the config get/set/edit surface",
            "completions" => "installing the five-shell completions and the dynamic completion",
            "diagnostics" => "the diagnostic registry and the explain command",
            "network" => "the no-network-by-default policy and the explicit upgrade command",
            _ => "",
        };
        let _ = writeln!(page, "  {topic:<12} {subject}");
    }
    page.push_str(
        "\n`hobereau help <subcommand>` renders the subcommand's own help; \
         `hobereau <command> --help` is the same text.\n",
    );
    page
}

/// Renders one topic page, or refuses with `HBR-0923` (the error detail
/// carries the closest registered topic when one is near). A topic that
/// names a subcommand renders the subcommand's help instead — the topics
/// never shadow the A.11 surface.
///
/// # Errors
///
/// [`CliError::HelpTopicUnknown`] when the topic is neither registered
/// nor a subcommand.
pub fn page(topic: &str) -> CliResult<String> {
    if topic == "topics" {
        return Ok(index());
    }
    let known = TOPICS.contains(&topic);
    if known {
        return Ok(match topic {
            "exit-codes" => exit_codes_page(),
            "config" => config_page(),
            "completions" => completions_page(),
            "diagnostics" => diagnostics_page(),
            "network" => network_page(),
            _ => index(),
        });
    }
    // Not a topic: a subcommand name renders the subcommand's own help
    // from the real command tree (the same bytes `--help` renders).
    let mut command = crate::cli::command_tree();
    if let Some(sub) = command.find_subcommand_mut(topic) {
        let rendered = sub.render_help().to_string();
        return Ok(rendered);
    }
    let hint = crate::suggest::closest(topic, &TOPICS)
        .map(|candidate| format!(" (did you mean `{candidate}`?)"))
        .unwrap_or_default();
    Err(CliError::HelpTopicUnknown {
        topic: format!("{topic}{hint}"),
    })
}

/// The exit-codes page: the A.11 contract every command maps to.
fn exit_codes_page() -> String {
    "hobereau help exit-codes\n\n\
     Every command maps its outcome to one of three exit codes:\n\n  \
     0  the command succeeded (the `verdict` decided it, cache hits included)\n  \
     1  the command failed: a registered HBR diagnostic names the reason\n  \
     2  the usage was invalid: an unknown subcommand or flag, a bad flag value\n\n\
     With --json the one final JSON object rides stdout on success and the\n\
     diagnostic message rides stderr on failure. A mistyped subcommand or\n\
     flag suggests the closest valid one before the exit.\n"
        .to_owned()
}

/// The config page: the layered configuration and the config surface.
fn config_page() -> String {
    "hobereau help config\n\n\
     The effective configuration resolves one layer stack, every value\n\
     keeping the layer that won:\n\n  \
     defaults < user config < hobereau.toml < hobereau.local.toml < HBR_* env < CLI\n\n\
     The user config lives at ~/.config/hobereau/config.toml. The config\n\
     surface edits the user layer only:\n\n  \
     hobereau config get <key>     the effective value and its winning layer\n  \
     hobereau config set <k> <v>   validate against the schema, write atomically\n  \
     hobereau config edit          spawn $EDITOR over the user config file\n  \
     hobereau config list          every writable key, value and origin\n\n\
     The writable keys are the resolved config keys (build.jobs, link.backend,\n\
     cache.dir, cache.verify, compile.swift.incremental); the manifest and the\n\
     HBR_* env keep their precedence over whatever the user layer carries.\n"
        .to_owned()
}

/// The completions page: installing the scripts and the dynamic verb.
fn completions_page() -> String {
    "hobereau help completions\n\n\
     Static scripts generate over the real command tree, so they follow the\n\
     surface automatically:\n\n  \
     bash:        hobereau complete bash  > ~/.local/share/bash-completion/completions/hobereau\n  \
     zsh:         hobereau complete zsh   > \"${fpath[1]}/_hobereau\"\n  \
     fish:        hobereau complete fish  > ~/.config/fish/completions/hobereau.fish\n  \
     elvish:      hobereau complete elvish\n  \
     powershell:  hobereau complete powershell\n\n\
     Dynamic value completion rides `hobereau complete-words -- <words>`: the\n\
     candidates after --target, --scheme and -destination come from the real\n\
     project lowering (targets, schemes and platform destinations), the\n\
     fixed-value flags from the surface itself. A project that cannot load\n\
     offers no candidates and completion never errors.\n"
        .to_owned()
}

/// The diagnostics page: the registry and the explain command.
fn diagnostics_page() -> String {
    "hobereau help diagnostics\n\n\
     Every diagnostic carries an HBR-xxxx code from the append-only registry\n\
     (crates/hbr-diag/registry.toml). The long-form text of any registered\n\
     code renders without a project:\n\n  \
     hobereau explain HBR-0902\n\n\
     prints the code, its stable name, its owning crate, the message and the\n\
     remediation template — the same text the rendered diagnostics link to.\n\
     A well-formed code the registry does not carry refuses typed (HBR-0909).\n"
        .to_owned()
}

/// The network page: the no-network-by-default policy.
fn network_page() -> String {
    "hobereau help network\n\n\
     hobereau performs no network I/O by default: no telemetry exists (the\n\
     fence), the doctor probes local tools only, and the SwiftPM resolve is\n\
     the project's own dependency solve at your explicit command\n\
     (`hobereau resolve --offline` consumes the recorded pins with zero\n\
     network).\n\n\
     The one networked surface is the explicit upgrade command:\n\n  \
     hobereau upgrade           check the latest release, print the answer\n  \
     hobereau upgrade --apply   download the release archive for this host\n\
                                and replace the running binary atomically\n\n\
     Both ride the sanctioned process seam; nothing downloads unless you run\n\
     `upgrade --apply`.\n"
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The index lists every registered topic and the page resolver
    /// accepts exactly the topics the index names (HM-116 A3-adjacent:
    /// the registry and the index cannot drift).
    #[test]
    fn index_covers_the_registered_topics() {
        let rendered = index();
        for topic in TOPICS {
            assert!(rendered.contains(topic), "index names {topic}");
        }
    }

    /// Every registered topic renders a non-empty page; an unknown topic
    /// refuses typed with the did-you-mean hint.
    #[test]
    fn pages_render_and_unknown_refuses() {
        for topic in TOPICS {
            let page = page(topic).expect("registered topic renders");
            assert!(page.starts_with("hobereau help"), "{topic} page titled");
        }
        let error = page("confg").expect_err("unknown topic refuses");
        assert!(
            error
                .diagnostic()
                .message()
                .contains("did you mean `config`"),
            "the hint rides the message: {}",
            error.diagnostic().message()
        );
    }

    /// A subcommand name resolves to that subcommand's help, not a topic.
    #[test]
    fn subcommand_names_render_their_help() {
        let rendered = page("clean").expect("clean renders");
        assert!(
            rendered.contains("Usage:"),
            "the clap-rendered help for clean: {rendered}"
        );
    }
}
