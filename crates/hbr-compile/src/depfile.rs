//! `.d` dependency-file normalization (docs/ARCHITECTURE.md §6 rule 2: "§6.2
//! `-MD -MF` deps post-normalized to `PathTokens`", §12 HM-09).

use std::collections::BTreeSet;
use std::path::Path;

use hbr_fs::PathToken;

use crate::error::{CompileError, CompileResult};

/// Joins GCC line continuations (`\` at end of line) into single logical
/// lines.
fn join_continuations(text: &str) -> String {
    let mut joined = String::with_capacity(text.len());
    for line in text.lines() {
        // A continuation splices the next line directly after the
        // backslash's position (whitespace-separated in practice).
        if let Some(head) = line.strip_suffix('\\') {
            joined.push_str(head.trim_end());
            joined.push(' ');
        } else {
            joined.push_str(line);
            joined.push('\n');
        }
    }
    joined
}

/// Unescapes-and-splits the dependency list: tokens separate on unescaped
/// whitespace, and the GCC dep-file escapes this parser accepts (`\ `
/// escaped space, `\#`, `\\`) become literal characters inside the token.
/// Any other backslash sequence is kept verbatim.
fn tokenize_deps(deps: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut chars = deps.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.peek().copied() {
                Some(' ' | '#' | '\\') => {
                    current.push(chars.next().expect("peeked"));
                }
                _ => current.push('\\'),
            },
            c if c.is_whitespace() => {
                if !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

/// Normalizes one path into a [`PathToken`]: relative paths pass through,
/// absolute paths under `root` are rewritten to `@repo` tokens, and
/// anything else fails closed with `HBR-0603` (§5.1: a token never contains
/// an absolute path or `..`).
fn normalize_path(path: &str, root: &Path) -> CompileResult<PathToken> {
    let candidate = Path::new(path);
    if candidate.is_absolute() {
        PathToken::relative_to(root, candidate).map_err(|_| CompileError::DepPathOutside {
            path: path.to_owned(),
        })
    } else {
        PathToken::new(candidate).map_err(|_| CompileError::DepPathOutside {
            path: path.to_owned(),
        })
    }
}

/// Parses a GCC-style `.d` dependency file and normalizes every listed
/// dependency path into sorted, deduplicated [`PathToken`]s (§6.2:
/// "`-MD -MF` deps post-normalized to `PathTokens`"). The rule targets (the
/// `.o` files) are not part of the result — only the inputs are.
///
/// The accepted subset is the clang `-MD -MF` output shape: one or more
/// `target: dependency...` rules, continuation lines spliced with `\`,
/// `\ `-escaped spaces, and no variable references.
///
/// # Errors
///
/// [`CompileError::DepfileInvalid`] (`HBR-0602`) when no `target: deps`
/// rule is present; [`CompileError::DepPathOutside`] (`HBR-0603`) when a
/// dependency path is absolute outside `root` or contains `..`.
pub fn normalize_depfile(depfile: &str, root: &Path) -> CompileResult<Vec<PathToken>> {
    let joined = join_continuations(depfile);
    let mut tokens = BTreeSet::new();
    let mut saw_rule = false;
    for line in joined.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Some((target, deps)) = split_rule(line) else {
            continue;
        };
        if target.trim().is_empty() {
            return Err(CompileError::DepfileInvalid {
                detail: format!("rule without a target: {line:?}"),
            });
        }
        saw_rule = true;
        for dep in deps {
            if dep.is_empty() {
                continue;
            }
            tokens.insert(normalize_path(&dep, root)?);
        }
    }
    if !saw_rule {
        return Err(CompileError::DepfileInvalid {
            detail: "no `target: dependencies` rule found".to_owned(),
        });
    }
    Ok(tokens.into_iter().collect())
}

/// Splits one logical rule line at the first unescaped `:`, returning the
/// target and the dependency tokens. Lines without a colon (e.g. the phony
/// target line some tools append) yield `None`.
fn split_rule(line: &str) -> Option<(&str, Vec<String>)> {
    let bytes = line.as_bytes();
    let mut colon = None;
    let mut escaped = false;
    for (index, b) in bytes.iter().enumerate() {
        match (escaped, b) {
            (true, _) => escaped = false,
            (false, b'\\') => escaped = true,
            // A colon directly after an escaped char stays literal.
            (false, b':') => {
                colon = Some(index);
                break;
            }
            (false, _) => {}
        }
    }
    let index = colon?;
    let (target, deps) = line.split_at(index);
    Some((target, tokenize_deps(&deps[1..])))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(text: &str) -> Vec<String> {
        normalize_depfile(text, Path::new("/tmp/fake-root"))
            .expect("dep file normalizes")
            .iter()
            .map(|t| t.as_str().to_owned())
            .collect()
    }

    #[test]
    fn simple_rule_normalizes_relative_paths() {
        let text = "build/app/main.o: src/main.c header.h\n";
        assert_eq!(tokens(text), vec!["header.h", "src/main.c"], "sorted");
    }

    #[test]
    fn continuations_and_escaped_spaces_parse() {
        let text = "build/app/main.o: src/main.c \\\n  Sources/My\\ File.h \\\n  src/b.h\n";
        assert_eq!(
            tokens(text),
            vec!["Sources/My File.h", "src/b.h", "src/main.c"]
        );
    }

    #[test]
    fn absolute_paths_under_root_rewrite_and_outside_paths_fail() {
        let text = "build/a.o: /tmp/fake-root/src/a.c /etc/passwd\n";
        let error = normalize_depfile(text, Path::new("/tmp/fake-root"))
            .expect_err("/etc/passwd is outside the root");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0603");
        assert_eq!(
            tokens("build/a.o: /tmp/fake-root/src/a.c"),
            vec!["src/a.c"],
            "absolute under root becomes a token"
        );
    }

    #[test]
    fn dotdot_and_empty_input_fail_closed() {
        let error = normalize_depfile("build/a.o: ../escape.c\n", Path::new("/tmp/fake-root"))
            .expect_err("'..' must not normalize");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0603");
        let error =
            normalize_depfile("no rule here\n", Path::new("/tmp/fake-root")).expect_err("no rule");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0602");
        let error = normalize_depfile("", Path::new("/tmp/fake-root")).expect_err("empty file");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0602");
    }

    #[test]
    fn duplicates_collapse_and_targets_are_excluded() {
        let text = "build/a.o: src/a.c src/a.c\nbuild/b.o: src/a.c src/b.c\n";
        assert_eq!(tokens(text), vec!["src/a.c", "src/b.c"]);
    }
}
