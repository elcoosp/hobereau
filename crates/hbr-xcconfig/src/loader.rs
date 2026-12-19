//! Include resolution (HM-34 scope: "`#include` and `#include?` with
//! relative and `DEVELOPER_DIR` forms"): the loader reads the root file,
//! resolves every `#include` against the includer's directory and every
//! `<DEVELOPER_DIR>/...` request against the configured developer
//! directory, detects cycles, and produces the [`Document`] with the
//! assignment-push order the lowering replays.
//!
//! Semantics pinned to the open-source Swift Build loader
//! (`Sources/SWBCore/MacroConfigFileLoader.swift`, commit
//! `74f596481b6ee6de2e0c836a8b59d23b5c9a7dfe`): a relative request
//! resolves first against the including file's directory; the
//! `<DEVELOPER_DIR>` prefix substitutes the developer directory; the
//! `.xcconfig` extension is optional; a cycle is a warning diagnostic
//! naming the cycle path and the inclusion is skipped; an optional
//! (`#include?`) include of a missing file is silently skipped, but an
//! existing-but-unreadable file is an error either way (optionality
//! applies only to *finding* the file). Xcode's include *search paths*
//! beyond the includer's directory stay out of scope — the milestone
//! names only the relative and `DEVELOPER_DIR` forms (PR drift note).

use std::path::{Path, PathBuf};

use hbr_diag::Span;

use crate::ast::{AssignmentRef, Document, Entry};
use crate::error::XcconfigError;
use crate::parser::parse_str;

/// The loader options: the developer directory backing the
/// `<DEVELOPER_DIR>/...` include form. When `None`, the `DEVELOPER_DIR`
/// environment variable is consulted (it is on the A.6 `EnvPolicy`
/// whitelist); when that is unset too, such includes fail resolution and
/// the diagnostic names the request.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LoadOptions {
    /// The developer directory for `<DEVELOPER_DIR>/...` includes.
    pub developer_dir: Option<PathBuf>,
}

/// Loads the document rooted at `path`: reads the file, parses it,
/// resolves its include tree and returns the spanned document.
///
/// # Errors
///
/// [`XcconfigError::Unreadable`] when the root file itself cannot be read
/// (no directive exists to blame, so the span anchors at the file start).
/// Include-level failures (missing files, cycles, unreadable includes)
/// come back as [`Document::diagnostics`] — the parse recovers and the
/// rest of the chain still lowers (the Swift Build loader behavior).
pub fn load_file(path: &Path, options: &LoadOptions) -> Result<Document, XcconfigError> {
    let display = path.display().to_string();
    let content = read_utf8(path).map_err(|detail| XcconfigError::Unreadable {
        path: display.clone(),
        detail,
        span: Span::new(display.clone(), 1, 1, 1, 1),
    })?;
    let parsed = parse_str(&content, &display);
    let mut document = Document {
        root: display.clone(),
        diagnostics: parsed.diagnostics.clone(),
        ..Document::default()
    };
    // The root's own syntax diagnostics come first (they are discovered
    // by the initial parse), then the include-level diagnostics in
    // resolution order.
    document.push_file(parsed);

    let ancestors: Vec<(String, String)> = vec![(identity_of(path), display.clone())];
    let mut loader = Loader {
        options,
        document: &mut document,
        ancestors,
    };
    loader.walk(&display, path.parent().unwrap_or(Path::new("")));
    Ok(document)
}

/// Reads a file as UTF-8, mapping I/O and decoding failures into the
/// `{detail}` string of `HBR-1204`.
fn read_utf8(path: &Path) -> Result<String, String> {
    match std::fs::read(path) {
        Ok(bytes) => String::from_utf8(bytes)
            .map_err(|error| format!("not valid UTF-8: {}", error.utf8_error())),
        Err(error) => Err(error.to_string()),
    }
}

/// The include-resolution state: the mutable document plus the ancestor
/// chain used for cycle detection (the Swift Build `AncestorIncludes`).
struct Loader<'a> {
    options: &'a LoadOptions,
    document: &'a mut Document,
    /// The chain of `(identity, display)` paths currently being parsed,
    /// root first. Identities are canonicalized so symlinked and
    /// differently-spelled paths close cycles.
    ancestors: Vec<(String, String)>,
}

impl Loader<'_> {
    /// Walks one already-parsed file's entries in written order: each
    /// assignment's ref lands in the push order at this position, and
    /// each include resolves (and recursively walks) at its directive —
    /// the Swift Build assignment-push order.
    fn walk(&mut self, display: &str, base: &Path) {
        let entries = match self.document.files.get(display) {
            Some(parsed) => parsed.entries.clone(),
            None => return,
        };
        for (index, entry) in entries.iter().enumerate() {
            match entry {
                Entry::Assignment { .. } => {
                    self.document.order.push(AssignmentRef {
                        file: display.to_owned(),
                        entry: index,
                    });
                }
                Entry::Include {
                    request,
                    optional,
                    span,
                } => {
                    self.resolve_include(request, *optional, span, base);
                }
            }
        }
    }

    /// Resolves one include directive: `DEVELOPER_DIR` prefix, relative
    /// base, optional extension, cycle detection, read + parse + recurse.
    fn resolve_include(&mut self, request: &str, optional: bool, span: &Span, base: &Path) {
        let candidates = self.candidate_paths(request, base);
        let resolved = candidates.iter().find(|(_, path)| path.exists());
        let Some((display, path)) = resolved else {
            if !optional {
                let searched: Vec<String> = candidates
                    .iter()
                    .map(|(display, _)| display.clone())
                    .collect();
                self.document
                    .diagnostics
                    .push(XcconfigError::IncludeNotFound {
                        request: request.to_owned(),
                        searched,
                        span: span.clone(),
                    });
            }
            return;
        };
        let path = path.clone();
        let display = display.clone();

        // Cycle detection on the canonical identity (the Swift Build
        // loader compares resolved symlinks).
        let identity = identity_of(&path);
        if let Some(position) = self
            .ancestors
            .iter()
            .position(|(ancestor, _)| *ancestor == identity)
        {
            let mut cycle: Vec<String> = self
                .ancestors
                .iter()
                .skip(position)
                .map(|(_, ancestor_display)| ancestor_display.clone())
                .collect();
            cycle.push(display.clone());
            self.document.diagnostics.push(XcconfigError::IncludeCycle {
                cycle,
                span: span.clone(),
            });
            return;
        }

        let content = match read_utf8(&path) {
            Ok(content) => content,
            // An existing-but-unreadable file errors for the optional form
            // too (the Swift Build contract: optionality applies only to
            // *finding* the file).
            Err(read_detail) => {
                let detail = match std::fs::metadata(&path) {
                    Ok(metadata) if metadata.is_dir() => "is a directory".to_owned(),
                    _ => read_detail,
                };
                self.document.diagnostics.push(XcconfigError::Unreadable {
                    path: display.clone(),
                    detail,
                    span: span.clone(),
                });
                return;
            }
        };
        let parsed = parse_str(&content, &display);
        self.document
            .diagnostics
            .extend(parsed.diagnostics.iter().cloned());
        self.document.push_file(parsed);

        self.ancestors.push((identity, display.clone()));
        let nested_base = path.parent().unwrap_or(Path::new("")).to_path_buf();
        self.walk(&display, &nested_base);
        self.ancestors.pop();
    }

    /// The candidate paths for one request, in try order: the
    /// `<DEVELOPER_DIR>` form against the configured (or environmental)
    /// developer directory, an absolute path as itself, and a relative
    /// path against the including file's directory — each first bare,
    /// then with the optional `.xcconfig` extension.
    fn candidate_paths(&self, request: &str, base: &Path) -> Vec<(String, PathBuf)> {
        let (stem, root) = if let Some(rest) = request.strip_prefix("<DEVELOPER_DIR>") {
            let developer = self
                .options
                .developer_dir
                .clone()
                .or_else(|| std::env::var("DEVELOPER_DIR").ok().map(PathBuf::from));
            match developer {
                Some(developer) => (rest.trim_start_matches('/').to_owned(), developer),
                // No developer directory: only the literal request is
                // searched, so the diagnostic names the substitution that
                // could not happen.
                None => (request.to_owned(), PathBuf::new()),
            }
        } else {
            (request.to_owned(), base.to_path_buf())
        };
        let mut candidates = Vec::new();
        let direct = root.join(&stem);
        candidates.push((direct.display().to_string(), direct));
        if !stem.ends_with(".xcconfig") {
            let extended = root.join(format!("{stem}.xcconfig"));
            candidates.push((extended.display().to_string(), extended));
        }
        candidates
    }
}

/// The canonical identity of a path for cycle detection: the
/// canonicalized path when the filesystem resolves it, the normalized
/// path otherwise (the Swift Build `AncestorInclude` fallback).
fn identity_of(path: &Path) -> String {
    match std::fs::canonicalize(path) {
        Ok(canonical) => canonical.display().to_string(),
        Err(_) => path.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use hbr_diag::Code;

    use super::*;

    /// A per-test fixture directory (process-unique; no shared state).
    fn fixture_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("hbr-xcconfig-loader-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("fixture dir creates");
        dir
    }

    fn write(dir: &Path, name: &str, content: &str) {
        std::fs::write(dir.join(name), content).expect("fixture file writes");
    }

    #[test]
    fn extension_is_optional_and_relative_resolves_against_the_includer() {
        let dir = fixture_dir("extension");
        let nested = dir.join("nested");
        std::fs::create_dir_all(&nested).expect("nested dir creates");
        write(&dir, "root.xcconfig", "#include \"nested/base\"\n");
        write(&nested, "base.xcconfig", "A = 1\n");
        let document =
            load_file(&dir.join("root.xcconfig"), &LoadOptions::default()).expect("loads");
        assert!(
            document.diagnostics.is_empty(),
            "{:?}",
            document.diagnostics
        );
        assert_eq!(document.order.len(), 1);
        assert!(
            document
                .files
                .keys()
                .any(|path| path.ends_with("nested/base.xcconfig"))
        );
    }

    #[test]
    fn optional_includes_skip_missing_files_silently() {
        let dir = fixture_dir("optional");
        write(
            &dir,
            "root.xcconfig",
            "#include? \"missing.xcconfig\"\nA = 1\n",
        );
        let document =
            load_file(&dir.join("root.xcconfig"), &LoadOptions::default()).expect("loads");
        assert!(
            document.diagnostics.is_empty(),
            "{:?}",
            document.diagnostics
        );
        assert_eq!(document.order.len(), 1);
    }

    #[test]
    fn required_missing_includes_diagnose_with_the_searched_paths() {
        let dir = fixture_dir("missing");
        write(&dir, "root.xcconfig", "#include \"missing\"\n");
        let document = load_file(&dir.join("root.xcconfig"), &LoadOptions::default())
            .expect("loads with diagnostics");
        let XcconfigError::IncludeNotFound {
            request,
            searched,
            span,
        } = &document.diagnostics[0]
        else {
            unreachable!("include-not-found variant");
        };
        assert_eq!(request, "missing");
        // Both candidates are named: bare and extension-added.
        assert_eq!(searched.len(), 2);
        assert_eq!(diagnostic_code(&document.diagnostics[0]), Code::new(1202));
        assert_eq!(span.start.line, 1);
    }

    #[test]
    fn developer_dir_form_substitutes_the_prefix() {
        let dir = fixture_dir("developer");
        let developer = dir.join("Developer");
        std::fs::create_dir_all(&developer).expect("developer dir creates");
        write(
            &dir,
            "root.xcconfig",
            "#include \"<DEVELOPER_DIR>/share/tool\"\n",
        );
        std::fs::create_dir_all(developer.join("share")).expect("share dir creates");
        write(&developer.join("share"), "tool.xcconfig", "T = 1\n");
        let options = LoadOptions {
            developer_dir: Some(developer),
        };
        let document = load_file(&dir.join("root.xcconfig"), &options).expect("loads");
        assert!(
            document.diagnostics.is_empty(),
            "{:?}",
            document.diagnostics
        );
        assert_eq!(document.order.len(), 1);
    }

    #[test]
    fn the_cycle_is_reported_once_and_the_include_skipped() {
        let dir = fixture_dir("cycle");
        write(&dir, "a.xcconfig", "#include \"b.xcconfig\"\nA = 1\n");
        write(&dir, "b.xcconfig", "#include \"a.xcconfig\"\nB = 2\n");
        let document = load_file(&dir.join("a.xcconfig"), &LoadOptions::default())
            .expect("loads with diagnostics");
        let cycles = document
            .diagnostics
            .iter()
            .filter(|error| matches!(error, XcconfigError::IncludeCycle { .. }))
            .count();
        assert_eq!(cycles, 1, "{:?}", document.diagnostics);
        assert_eq!(document.order.len(), 2, "both files still lower");
    }

    #[test]
    fn an_unreadable_include_is_a_diagnostic_even_for_include_question() {
        let dir = fixture_dir("unreadable");
        write(&dir, "root.xcconfig", "#include? \"subdir.xcconfig\"\n");
        std::fs::create_dir_all(dir.join("subdir.xcconfig")).expect("dir fixture creates");
        let document = load_file(&dir.join("root.xcconfig"), &LoadOptions::default())
            .expect("loads with diagnostics");
        assert_eq!(document.diagnostics.len(), 1);
        assert!(matches!(
            document.diagnostics[0],
            XcconfigError::Unreadable { .. }
        ));
    }

    #[test]
    fn a_directory_root_fails_the_load_with_a_file_start_span() {
        let dir = fixture_dir("root-dir");
        std::fs::create_dir_all(dir.join("root.xcconfig")).expect("dir fixture creates");
        let error = load_file(&dir.join("root.xcconfig"), &LoadOptions::default())
            .expect_err("a directory root fails");
        let XcconfigError::Unreadable { span, .. } = &error else {
            unreachable!("unreadable variant");
        };
        assert_eq!((span.start.line, span.start.column), (1, 1));
    }

    /// The registered code of an error's diagnostic.
    fn diagnostic_code(error: &XcconfigError) -> Code {
        error.diagnostic().code()
    }
}
