//! The documentation-site engine (`cargo xtask docs-site`, HM-117).
//!
//! Docs that cannot drift: the reference pages are generated from code
//! every run — the CLI page from the real `hbr_cli::cli::command_tree()`,
//! the config page from the real `hbr_model::config_json_schema()`,
//! the diagnostics page from the real registry (`hbr_diag::registry::Registry`
//! over `crates/hbr-diag/registry.toml`) and the events page from the real
//! journal schema (`hbr_events::Event::known_kinds`, `JOURNAL_SCHEMA`).
//! `check` regenerates every page in memory and byte-compares it with the
//! committed file, so a stale page fails CI (HM-117 A1). The link check
//! resolves every internal link to an existing page (and anchor) and
//! refuses any external link that is not pinned in
//! `docs/site/external-links.toml` (HM-117 A3). The snippet runner
//! executes every sh-tagged fence of the site tree against a copy of the
//! pinned fixture project with the real `hobereau` binary (HM-117 A2).
//! The version selector is generated from the milestone front matter: a
//! release minor lists exactly when every milestone row of its train is
//! done (HM-117 A4).

use std::collections::BTreeSet;
use std::fmt::Write as FmtWrite;
use std::fs;
use std::path::{Path, PathBuf};

use hbr_exec::{RealDriver, ToolDriver as _};

use crate::error::{XtaskError, XtaskResult, io_repo};

/// The site tree root, relative to the repository root.
pub const SITE_ROOT: &str = "docs/site";
/// The mdBook source directory inside the site tree.
pub const SITE_SRC: &str = "src";
/// The generated reference pages directory inside the site source.
pub const REFERENCE_DIR: &str = "src/reference";
/// The version-selector page (generated, HM-117 A4).
pub const VERSIONS_PAGE: &str = "src/versions.md";
/// The pinned external links (every non-internal link must appear here).
pub const EXTERNAL_LINKS: &str = "external-links.toml";
/// The pinned fixture project the snippets run against (the real
/// `SwiftPM` sample checked in under `examples/` — the corpus entry's
/// package, with real sources).
pub const SNIPPET_FIXTURE: &str = "examples/hello-macos";

/// One generated or checked page: a path relative to the site root and
/// the exact bytes it must carry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SitePage {
    /// Path relative to `docs/site` (`src/reference/cli.md`).
    pub path: String,
    /// The page content (Markdown).
    pub content: String,
}

/// Summary of one generation/check run, rendered by the CLI and example.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SiteReport {
    /// Number of reference pages in the generated set.
    pub reference_pages: usize,
    /// Number of released minors the version selector lists (HM-117 A4).
    pub released_minors: usize,
}

/// Summary of one link-check run (HM-117 A3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkReport {
    /// Markdown files walked.
    pub pages_walked: usize,
    /// Links resolved (internal and pinned external).
    pub links_checked: usize,
}

/// Summary of one snippet run (HM-117 A2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnippetReport {
    /// Sh-tagged fences executed (each against a fresh fixture copy).
    pub executed: usize,
    /// Fences skipped because they are tagged `sh macos` and the host is
    /// not macOS (the macOS CI job runs them; a Linux docs job fails
    /// while this count is non-zero).
    pub skipped_macos: usize,
}

/// The generated page set: the four reference pages plus the version
/// selector. Pure — nothing touches the filesystem. The registry page
/// requires the registry text, so the set is fallible: a checkout
/// without the registry fails the generation rather than silently
/// rendering a placeholder.
///
/// # Errors
///
/// [`XtaskError::RepoFile`] when the registry text cannot be read,
/// [`XtaskError::DocsSiteStep`] when the registry does not parse.
pub fn pages() -> XtaskResult<Vec<SitePage>> {
    let registry_text = registry_text()?;
    let registry = match hbr_diag::registry::Registry::load(&registry_text) {
        Ok(registry) => registry,
        Err(error) => {
            return Err(XtaskError::DocsSiteStep {
                step: "generate".to_owned(),
                detail: format!("the diagnostic registry does not parse: {error}"),
            });
        }
    };
    let mut set = vec![
        SitePage {
            path: format!("{REFERENCE_DIR}/cli.md"),
            content: cli_reference(),
        },
        SitePage {
            path: format!("{REFERENCE_DIR}/config.md"),
            content: config_reference(),
        },
        SitePage {
            path: format!("{REFERENCE_DIR}/diagnostics.md"),
            content: registry_reference(Some(&registry)),
        },
        SitePage {
            path: format!("{REFERENCE_DIR}/events.md"),
            content: events_reference(),
        },
    ];
    set.push(SitePage {
        path: VERSIONS_PAGE.to_owned(),
        content: versions_page(),
    });
    Ok(set)
}

fn registry_text() -> XtaskResult<String> {
    // The registry path is resolved relative to this crate's manifest so
    // the pure `pages()` stays a pure function of the repository layout.
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../crates/hbr-diag/registry.toml");
    fs::read_to_string(&path).map_err(|e| io_repo(&path, e))
}

/// Writes the generated page set into the committed site tree.
///
/// # Errors
///
/// [`XtaskError::RepoFile`] when a page cannot be written.
pub fn generate(repo_root: &Path) -> XtaskResult<SiteReport> {
    let set = pages()?;
    for page in &set {
        let path = repo_root.join(SITE_ROOT).join(&page.path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| io_repo(parent, e))?;
        }
        fs::write(&path, &page.content).map_err(|e| io_repo(&path, e))?;
    }
    let released = released_minors()?;
    Ok(SiteReport {
        reference_pages: set.len(),
        released_minors: released.len(),
    })
}

/// The staleness check (HM-117 A1): every generated page must equal the
/// committed bytes.
///
/// # Errors
///
/// [`XtaskError::DocsSiteStep`] naming the first stale or missing page;
/// [`XtaskError::RepoFile`] when the site tree is unreadable.
pub fn check(repo_root: &Path) -> XtaskResult<SiteReport> {
    let set = pages()?;
    for page in &set {
        let path = repo_root.join(SITE_ROOT).join(&page.path);
        let committed = fs::read_to_string(&path).map_err(|e| io_repo(&path, e))?;
        if committed != page.content {
            return Err(XtaskError::DocsSiteStep {
                step: "check".to_owned(),
                detail: format!(
                    "generated page is stale: docs/site/{} (regenerate with `cargo xtask \
                     docs-site generate`)",
                    page.path
                ),
            });
        }
    }
    let released = released_minors()?;
    Ok(SiteReport {
        reference_pages: set.len(),
        released_minors: released.len(),
    })
}

// ---------------------------------------------------------------------------
// Reference generators — every page is derived from the real crates.
// ---------------------------------------------------------------------------

/// The CLI reference (HM-117 A1, the CLI half): one section per
/// subcommand of the real `Cli::command()` tree, in declaration order,
/// with each argument's long name, value name and help.
fn cli_reference() -> String {
    let mut page = String::from(
        "# CLI reference\n\n\
         Generated from the real command tree (`hbr_cli::cli::command_tree`),\n\
         in declaration order. Regenerate with `cargo xtask docs-site generate`.\n\n",
    );
    let mut command = hbr_cli::cli::command_tree();
    command.build();
    let name = command.get_name().to_owned();
    let _ = write!(page, "## `{name}`\n\n");
    if let Some(about) = command.get_about() {
        let _ = writeln!(page, "{about}\n");
    }
    render_arguments(&mut page, &command);
    for sub in command.get_subcommands() {
        let sub_name = sub.get_name().to_owned();
        let _ = write!(page, "## `hobereau {sub_name}`\n\n");
        if let Some(about) = sub.get_about() {
            let _ = writeln!(page, "{about}\n");
        }
        render_arguments(&mut page, sub);
        for nested in sub.get_subcommands() {
            let nested_name = nested.get_name().to_owned();
            let _ = write!(page, "### `hobereau {sub_name} {nested_name}`\n\n");
            if let Some(about) = nested.get_about() {
                let _ = writeln!(page, "{about}\n");
            }
            render_arguments(&mut page, nested);
        }
    }
    page
}

fn render_arguments(page: &mut String, command: &clap::Command) {
    let arguments: Vec<&clap::Arg> = command.get_arguments().collect();
    if arguments.len() <= 1 {
        return;
    }
    page.push_str("Arguments:\n\n");
    for argument in arguments {
        let Some(long) = argument.get_long() else {
            continue; // the catch-all `-h/--help` pair keeps only --help
        };
        let value = argument
            .get_value_names()
            .map_or_else(String::new, |names| {
                let mut rendered = String::new();
                for name in names {
                    let _ = write!(rendered, " <{name}>");
                }
                rendered
            });
        let help = argument.get_help().unwrap_or_default();
        let _ = writeln!(page, "- `--{long}{value}` — {help}");
    }
    page.push('\n');
}

/// The config reference (HM-117 A1, the config-schema half): every leaf
/// key of the real schema (`hbr_model::config_json_schema`) with its
/// type, default and description, dotted like the resolved keys the
/// `config` surface names. Reserved tables (`schema_version` and the
/// registry-reserved set) render as declared but carry no leaf rows,
/// matching `hbr_model::schema_config_keys`'s walk.
fn config_reference() -> String {
    let mut page = String::from(
        "# Configuration reference\n\n\
         Generated from the real config schema\n\
         (`hbr_model::config_json_schema`, schema `hbr-config-v1`).\n\
         The layered stack resolves defaults < user config < `hobereau.toml`\n\
         < `hobereau.local.toml` < `HBR_*` env < CLI flags.\n\n\
         | key | type | default | description |\n\
         |---|---|---|---|\n",
    );
    let schema = hbr_model::config_json_schema();
    if let Some(properties) = schema.get("properties").and_then(|props| props.as_object()) {
        for (section, body) in properties {
            let section_description = body
                .get("description")
                .and_then(|value| value.as_str())
                .unwrap_or("");
            if section_description.is_empty() {
                let _ = writeln!(page, "| `{section}` | object | - | |");
            } else {
                let _ = writeln!(page, "| `{section}` | object | - | {section_description} |");
            }
            let Some(section_properties) =
                body.get("properties").and_then(|value| value.as_object())
            else {
                continue;
            };
            for (key, property) in section_properties {
                let kind = property
                    .get("type")
                    .and_then(|value| value.as_str())
                    .unwrap_or("-");
                let default = property.get("default").map_or_else(
                    || "-".to_owned(),
                    |value| match value {
                        serde_json::Value::String(text) => text.clone(),
                        other => other.to_string(),
                    },
                );
                let description = property
                    .get("description")
                    .and_then(|value| value.as_str())
                    .unwrap_or("");
                let _ = writeln!(
                    page,
                    "| `{section}.{key}` | {kind} | {default} | {description} |"
                );
            }
        }
    }
    page.push_str(
        "\nEvery writable key is surface-checked by `hobereau config set`; the\n\
         manifest and the `HBR_*` env keep their precedence over the user\n\
         layer.\n",
    );
    page
}

/// The diagnostics reference (HM-117 A1, the registry half): every
/// registered code with its crate, name, message and remediation
/// template, in strictly ascending registry order.
fn registry_reference(registry: Option<&hbr_diag::registry::Registry>) -> String {
    let mut page = String::from(
        "# Diagnostic registry reference\n\n\
         Generated from the real registry (`crates/hbr-diag/registry.toml`,\n\
         parsed by `hbr_diag::registry::Registry::load`). Codes are\n\
         append-only: never renumbered or reused. `hobereau explain\n\
         HBR-xxxx` renders one entry.\n\n",
    );
    let Some(registry) = registry else {
        page.push_str("(the registry text is unavailable in this checkout)\n");
        return page;
    };
    for entry in registry.entries() {
        let _ = write!(
            page,
            "### {}\n\n\
             - crate: `{}`\n\
             - name: `{}`\n\
             - message: {}\n\
             - remediation: {}\n\n",
            entry.code(),
            entry.crate_name(),
            entry.name(),
            entry.message(),
            entry.remediation(),
        );
    }
    page
}

/// The events reference (HM-117 A1, the events half): the journal
/// envelope and every known event kind, both from the real
/// `hbr_events` schema.
fn events_reference() -> String {
    let mut page = String::from(
        "# Journal events reference\n\n\
         Generated from the real journal schema (`hbr_events`):\n\
         every journal line is an envelope — `schema`, `ts_ms`,\n\
         `build_id` — plus the typed event object, tagged by its `kind`\n\
         field. The schema is additive-only: newer readers accept older\n\
         journals, producers never mutate an existing kind's fields.\n\n\
         Known kinds (from `hbr_events::Event::known_kinds`):\n\n",
    );
    for kind in hbr_events::Event::known_kinds() {
        let _ = writeln!(page, "- `{kind}`");
    }
    page.push_str(
        "\nAn unknown `kind` rides `extension` and round-trips losslessly\n\
         (the payload fields are preserved verbatim).\n",
    );
    page
}

// ---------------------------------------------------------------------------
// Version selector — HM-117 A4: "The docs version selector lists every
// released minor." A minor is released exactly when every milestone row
// of its train is done; the list derives from the milestone front matter,
// so the selector cannot drift from the plan.
// ---------------------------------------------------------------------------

/// One released minor train as the selector renders it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleasedMinor {
    /// The release train (`v0.8`).
    pub release: String,
    /// Number of milestone rows in the train.
    pub milestones: usize,
}

/// Computes the released minors from the milestone front matter: a
/// release train lists when every milestone carrying it is `done`.
///
/// # Errors
///
/// [`XtaskError::RepoFile`] when a milestone file cannot be read,
/// [`XtaskError::FrontMatter`] when its front matter does not parse.
pub fn released_minors() -> XtaskResult<Vec<ReleasedMinor>> {
    let milestones_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../milestones");
    let mut files: Vec<PathBuf> = Vec::new();
    for entry in fs::read_dir(&milestones_dir).map_err(|e| io_repo(&milestones_dir, e))? {
        let path = entry.map_err(|e| io_repo(&milestones_dir, e))?.path();
        if path.extension().is_some_and(|ext| ext == "md") {
            files.push(path);
        }
    }
    files.sort();
    // release -> (total rows, done rows)
    let mut trains: std::collections::BTreeMap<String, (usize, usize)> =
        std::collections::BTreeMap::new();
    for path in &files {
        let stem = path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let text = fs::read_to_string(path).map_err(|e| io_repo(path, e))?;
        let doc = crate::docs_check::parse_front_matter(&text, &stem)?;
        let train = trains.entry(doc.release).or_insert((0, 0));
        train.0 += 1;
        if doc.status == "done" {
            train.1 += 1;
        }
    }
    Ok(trains
        .into_iter()
        .filter(|(_, (total, done))| total == done)
        .map(|(release, (milestones, _))| ReleasedMinor {
            release,
            milestones,
        })
        .collect())
}

/// Renders the version-selector page (HM-117 A4) from
/// [`released_minors`]. The current train's reference set is this tree's
/// `reference/` directory; older trains link their tagged source tree.
/// Infallible at the page level: a checkout whose milestones cannot be
/// read renders the empty selector and the check pins catch the drift.
#[must_use]
pub fn versions_page() -> String {
    let released = released_minors().unwrap_or_default();
    let mut page = String::from(
        "# Versions\n\n\
         Every released minor (generated from the milestone front matter:\n\
         a release lists exactly when all of its milestone rows are done).\n\
         The current train renders this site; older trains link their\n\
         tagged source tree.\n\n\
         | version | milestones | reference |\n\
         |---|---|---|\n",
    );
    for minor in &released {
        let _ = writeln!(
            page,
            "| {} | {} | [reference set](reference/config.md) |",
            minor.release, minor.milestones,
        );
    }
    if released.is_empty() {
        page.push_str("| (none yet) | - | - |\n");
    }
    page.push_str(
        "\nThe selector regenerates with `cargo xtask docs-site generate`; the\n\
         staleness check (`cargo xtask docs-site check`) fails CI when the\n\
         committed page no longer matches the plan state.\n",
    );
    page
}

// ---------------------------------------------------------------------------
// Link check — HM-117 A3: "The link check passes for internal and pinned
// external links." Internal links must resolve to an existing page (and
// anchor); external links must be pinned in `external-links.toml`.
// ---------------------------------------------------------------------------

/// The pinned external links: one exact URL per line (the file carries a
/// comment header; `#` lines are comments).
///
/// # Errors
///
/// [`XtaskError::RepoFile`] when the pin list cannot be read.
pub fn pinned_external_links(repo_root: &Path) -> XtaskResult<BTreeSet<String>> {
    let path = repo_root.join(SITE_ROOT).join(EXTERNAL_LINKS);
    let text = fs::read_to_string(&path).map_err(|e| io_repo(&path, e))?;
    Ok(text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_owned)
        .collect())
}

/// Walks every Markdown page of the site source and resolves every
/// inline link.
///
/// # Errors
///
/// [`XtaskError::RepoFile`] when a page cannot be read,
/// [`XtaskError::DocsSiteStep`] naming the first broken or unpinned link.
pub fn link_check(repo_root: &Path) -> XtaskResult<LinkReport> {
    let pins = pinned_external_links(repo_root)?;
    let src = repo_root.join(SITE_ROOT).join(SITE_SRC);
    let mut pages: Vec<PathBuf> = Vec::new();
    collect_markdown(&src, &mut pages)?;
    pages.sort();
    let mut links_checked = 0usize;
    for page in &pages {
        let text = fs::read_to_string(page).map_err(|e| io_repo(page, e))?;
        for (line_index, line) in text.lines().enumerate() {
            for target in inline_link_targets(line) {
                links_checked += 1;
                resolve_link(page, &src, &target, &pins).map_err(|detail| {
                    XtaskError::DocsSiteStep {
                        step: "links".to_owned(),
                        detail: format!(
                            "{}:{}: {detail}",
                            page.strip_prefix(&src).unwrap_or(page).display(),
                            line_index + 1,
                        ),
                    }
                })?;
            }
        }
    }
    Ok(LinkReport {
        pages_walked: pages.len(),
        links_checked,
    })
}

fn collect_markdown(dir: &Path, out: &mut Vec<PathBuf>) -> XtaskResult<()> {
    if dir.is_file() {
        out.push(dir.to_owned());
        return Ok(());
    }
    let entries = fs::read_dir(dir).map_err(|e| io_repo(dir, e))?;
    for entry in entries {
        let path = entry.map_err(|e| io_repo(dir, e))?.path();
        if path.is_dir() {
            collect_markdown(&path, out)?;
        } else if path.extension().is_some_and(|ext| ext == "md") {
            out.push(path);
        }
    }
    Ok(())
}

/// Extracts inline-link targets from one line: the text inside
/// `](…)`, skipping image lines whose link text is empty is not needed —
/// `![alt](…)` is also an image reference and resolves the same way.
fn inline_link_targets(line: &str) -> Vec<String> {
    let mut targets = Vec::new();
    let mut rest = line;
    while let Some(start) = rest.find("](") {
        let Some(end_rel) = rest[start + 2..].find(')') else {
            break;
        };
        let target = &rest[start + 2..start + 2 + end_rel];
        if !target.is_empty() {
            targets.push(target.to_owned());
        }
        rest = &rest[start + 2 + end_rel + 1..];
    }
    targets
}

/// Resolves one link target relative to `page` in the site source tree.
fn resolve_link(
    page: &Path,
    src: &Path,
    target: &str,
    pins: &BTreeSet<String>,
) -> Result<(), String> {
    if target.starts_with("https://") || target.starts_with("http://") {
        if pins.contains(target) {
            return Ok(());
        }
        // A fragment on a pinned URL is still pinned: compare without it.
        if let Some(hash) = target.rfind('#')
            && pins.contains(&target[..hash])
        {
            return Ok(());
        }
        return Err(format!(
            "external link is not pinned in docs/site/{EXTERNAL_LINKS}: {target}"
        ));
    }
    // Self-page anchor or bare fragment.
    let (path_part, anchor) = match target.split_once('#') {
        Some((path, anchor)) => (path, Some(anchor)),
        None => (target, None),
    };
    let resolved = if path_part.is_empty() {
        page.to_owned()
    } else {
        let joined = page.parent().unwrap_or(src).join(path_part);
        if fs::metadata(&joined).is_ok() {
            joined
        } else {
            // mdBook links use the `.md` form; allow the path without
            // a suffix to resolve to its `.md` page.
            let with_md = PathBuf::from(format!("{}.md", joined.display()));
            if fs::metadata(&with_md).is_ok() {
                with_md
            } else {
                return Err(format!("internal link target does not exist: {target}"));
            }
        }
    };
    if let Some(anchor) = anchor {
        let text = fs::read_to_string(&resolved).unwrap_or_default();
        let slugs: BTreeSet<String> = text
            .lines()
            .filter(|line| line.starts_with('#'))
            .map(heading_slug)
            .collect();
        if !slugs.contains(anchor) {
            return Err(format!("internal link anchor does not resolve: {target}"));
        }
    }
    Ok(())
}

/// The GitHub-style heading slug (`## Cache keys!` -> `cache-keys`).
fn heading_slug(line: &str) -> String {
    let hash_stripped = line.trim_start_matches('#').trim();
    hash_stripped
        .to_lowercase()
        .chars()
        .filter_map(|c| {
            if c.is_alphanumeric() {
                Some(c)
            } else if c == ' ' || c == '-' || c == '_' {
                Some('-')
            } else {
                None
            }
        })
        .collect::<String>()
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<&str>>()
        .join("-")
}

// ---------------------------------------------------------------------------
// Snippet runner — HM-117 A2: "All tagged shell snippets execute against
// the fixture project in CI." Every sh-tagged fence of the site source
// runs through the sanctioned `hbr_exec` seam with the real `hobereau`
// binary, each against a fresh copy of the pinned fixture project.
// ---------------------------------------------------------------------------

/// Extracts the sh-tagged fences of one page: `(script, macos_only)`
/// pairs. Fences tagged `sh macos` run on the macOS docs job; a Linux
/// docs job reports them as skipped and fails while they are unexecuted.
#[must_use]
pub fn shell_fences(content: &str) -> Vec<(String, bool)> {
    let mut fences = Vec::new();
    let mut lines = content.lines().peekable();
    while let Some(line) = lines.next() {
        let Some(info) = line.trim().strip_prefix("```") else {
            continue;
        };
        let tags: Vec<&str> = info.split_whitespace().collect();
        if tags.first() != Some(&"sh") {
            // Skip the block body of a non-shell fence.
            for body in lines.by_ref() {
                if body.trim() == "```" {
                    break;
                }
            }
            continue;
        }
        let macos_only = tags.contains(&"macos");
        let mut script = String::new();
        for body in lines.by_ref() {
            if body.trim() == "```" {
                break;
            }
            script.push_str(body);
            script.push('\n');
        }
        if !script.trim().is_empty() {
            fences.push((script, macos_only));
        }
    }
    fences
}

/// Runs every tagged shell snippet of the site tree through the real
/// binary. `binary` is the `hobereau` executable path.
///
/// # Errors
///
/// [`XtaskError::DocsSiteStep`] when a snippet fails (or is skipped on a
/// non-macOS host), [`XtaskError::RepoFile`] on filesystem errors.
pub fn run_snippets(repo_root: &Path, binary: &Path) -> XtaskResult<SnippetReport> {
    let src = repo_root.join(SITE_ROOT).join(SITE_SRC);
    let mut pages: Vec<PathBuf> = Vec::new();
    collect_markdown(&src, &mut pages)?;
    pages.sort();
    let mut executed = 0usize;
    let mut skipped_macos = 0usize;
    for page in &pages {
        let text = fs::read_to_string(page).map_err(|e| io_repo(page, e))?;
        let page_label = page
            .strip_prefix(&src)
            .unwrap_or(page)
            .display()
            .to_string();
        for (snippet_index, (script, macos_only)) in shell_fences(&text).into_iter().enumerate() {
            if macos_only && !cfg!(target_os = "macos") {
                skipped_macos += 1;
                continue;
            }
            run_one_snippet(repo_root, binary, &script).map_err(|error| {
                let XtaskError::DocsSiteStep { step, detail } = error else {
                    return error;
                };
                XtaskError::DocsSiteStep {
                    step,
                    detail: format!("{page_label} snippet #{}: {detail}", snippet_index + 1),
                }
            })?;
            executed += 1;
        }
    }
    let report = SnippetReport {
        executed,
        skipped_macos,
    };
    if skipped_macos > 0 {
        return Err(XtaskError::DocsSiteStep {
            step: "snippets".to_owned(),
            detail: format!(
                "{} macos-tagged snippet(s) did not run on this host; the macOS docs job \
                 must execute them",
                report.skipped_macos
            ),
        });
    }
    Ok(report)
}

/// One snippet: a fresh fixture copy, the script as `sh -c` through the
/// seam, `hobereau` on PATH, the expected exit from its
/// `# expect-exit: N` line (default 0).
fn run_one_snippet(repo_root: &Path, binary: &Path, script: &str) -> XtaskResult<()> {
    let fixture = repo_root.join(SNIPPET_FIXTURE);
    let scratch = tempfile_dir()?;
    copy_dir(&fixture, &scratch).map_err(|e| io_repo(&fixture, e))?;
    let (script, expected) = parse_expect_exit(script);
    let bin_dir = binary
        .parent()
        .unwrap_or(Path::new("."))
        .to_string_lossy()
        .into_owned();
    let mut env: std::collections::BTreeMap<String, String> = std::env::vars().collect();
    let existing_path = env.get("PATH").cloned().unwrap_or_default();
    env.insert("PATH".to_owned(), format!("{bin_dir}:{existing_path}"));
    env.remove("HBR_CONFIG_DIR");
    let request = hbr_exec::ToolRequest {
        argv: vec!["sh".to_owned(), "-c".to_owned(), script.to_owned()],
        env,
        cwd: scratch.clone(),
        stdin: None,
        timeout: Some(std::time::Duration::from_secs(120)),
        limits: hbr_exec::Limits::default(),
        tag: "docs-site-snippet".to_owned(),
    };
    let response =
        RealDriver::new()
            .run(&request)
            .map_err(|diagnostic| XtaskError::DocsSiteStep {
                step: "snippets".to_owned(),
                detail: diagnostic.message().to_owned(),
            })?;
    let _ = fs::remove_dir_all(&scratch);
    if response.exit != expected {
        return Err(XtaskError::DocsSiteStep {
            step: "snippets".to_owned(),
            detail: format!(
                "snippet exited {} (expected {expected}); stdout tail: {} | stderr tail: {}",
                response.exit,
                tail(&response.stdout, 400),
                tail(&response.stderr, 400),
            ),
        });
    }
    Ok(())
}

/// The `# expect-exit: N` convention (trycmd-style): the first such
/// comment line in the script sets the expected exit; the line is left in
/// the script (shell comments are inert). Returns `(script, expected)`.
#[must_use]
pub fn parse_expect_exit(script: &str) -> (&str, i32) {
    for line in script.lines() {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("# expect-exit:")
            && let Ok(code) = rest.trim().parse::<i32>()
        {
            return (script, code);
        }
    }
    (script, 0)
}

fn tail(bytes: &[u8], cap: usize) -> String {
    let text = String::from_utf8_lossy(bytes);
    if text.len() <= cap {
        text.replace('\n', " | ")
    } else {
        text[text.len() - cap..].replace('\n', " | ")
    }
}

fn tempfile_dir() -> XtaskResult<PathBuf> {
    let base = std::env::temp_dir().join("hobereau-docs-site-snippets");
    let _ = fs::create_dir_all(&base);
    for index in 0..u32::MAX {
        let candidate = base.join(format!("run-{index}"));
        if fs::metadata(&candidate).is_err() {
            fs::create_dir_all(&candidate).map_err(|e| io_repo(&candidate, e))?;
            return Ok(candidate);
        }
    }
    Err(XtaskError::DocsSiteStep {
        step: "snippets".to_owned(),
        detail: "no scratch directory could be created".to_owned(),
    })
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}
