//! The streaming sorted walk (milestones/HM-05.md scope: "Streaming sorted
//! walk (per-directory sort, optional parallel subtrees) with ignore rules
//! via the ignore crate; walk_sorted kept as convenience").
//!
//! Symlink safety: the underlying walkers never follow links themselves
//! (`follow_links(false)`). Every symlink is routed through the
//! [`SymlinkPolicy`] first — links resolving outside the policy root are a
//! typed diagnostic (`HBR-0013`), never silently followed (HM-05 A4).
//! `FollowWithin` walks through in-root directory links with explicit,
//! cycle-checked frames.

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ignore::WalkBuilder;

use crate::copy::SymlinkPolicy;
use crate::error::{FsError, FsResult, io_walk};
use crate::token::PathToken;

/// Options for the streaming walk. The default reproduces the HM-02
/// contract: every entry is a token, links are recorded (never followed),
/// ignore rules are not consulted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WalkOptions {
    /// How symlinks are treated (default: [`SymlinkPolicy::Record`]).
    pub symlinks: SymlinkPolicy,
    /// Honor `.gitignore`/`.ignore`/`.git/info/exclude` rules and parent
    /// ignore files when walking (default: off — every entry is visible).
    pub respect_ignore_rules: bool,
    /// Walk subtrees in parallel and sort the collected tokens
    /// (default: off).
    pub parallel: bool,
}

impl Default for WalkOptions {
    fn default() -> Self {
        WalkOptions {
            symlinks: SymlinkPolicy::Record,
            respect_ignore_rules: false,
            parallel: false,
        }
    }
}

/// Builds an `ignore::Walk` for one root with these options: per-directory
/// sorted, links never followed, ignore rules only when requested.
fn build_walk(root: &Path, options: &WalkOptions) -> ignore::Walk {
    let mut builder = WalkBuilder::new(root);
    builder
        .follow_links(false)
        .hidden(false)
        .sort_by_file_path(<Path as Ord>::cmp);
    if options.respect_ignore_rules {
        builder
            .ignore(true)
            .git_ignore(true)
            .git_global(true)
            .git_exclude(true)
            .parents(true)
            .require_git(false);
    } else {
        builder
            .ignore(false)
            .git_ignore(false)
            .git_global(false)
            .git_exclude(false)
            .parents(false);
    }
    builder.build()
}

/// One frame of the sequential walk: a walker over a directory plus the
/// token prefix its entries carry (non-empty only for `FollowWithin`
/// directory links).
struct Frame {
    walk: ignore::Walk,
    prefix: String,
    root: PathBuf,
}

/// What the policy says to do with one symlink entry.
enum LinkDecision {
    /// Yield the link's own token (record, or an in-root file link).
    Yield,
    /// Yield the link's token and also walk through this in-root
    /// directory link.
    WalkThrough(PathBuf),
    /// Refuse with a typed diagnostic; the walk stops.
    Refuse(FsError),
}

/// A lazy, per-directory-sorted walk. Items are yielded in depth-first
/// order with siblings sorted inside each directory; a policy or walk error
/// is the final item (the iterator stops after it, so a refused symlink is
/// never traversed).
pub struct WalkIter {
    frames: Vec<Frame>,
    options: WalkOptions,
    visited: HashSet<PathBuf>,
    errored: bool,
}

impl Iterator for WalkIter {
    type Item = FsResult<PathToken>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.errored {
            return None;
        }
        loop {
            if self.frames.is_empty() {
                return None;
            }
            let item = {
                let frame = self
                    .frames
                    .last_mut()
                    .expect("frames checked non-empty above");
                frame.walk.next()
            };
            let (frame_root, prefix) = {
                let frame = self.frames.last().expect("frames checked non-empty above");
                (frame.root.clone(), frame.prefix.clone())
            };
            match item {
                None => {
                    self.frames.pop();
                }
                Some(Err(error)) => {
                    self.errored = true;
                    let message = error.to_string();
                    return Some(Err(io_walk(
                        &frame_root,
                        error
                            .into_io_error()
                            .unwrap_or_else(|| std::io::Error::other(message)),
                    )));
                }
                Some(Ok(entry)) => {
                    if entry.depth() == 0 {
                        continue; // the root itself is never a token
                    }
                    let under = match entry.path().strip_prefix(&frame_root) {
                        Ok(rel) => rel.to_path_buf(),
                        Err(_) => {
                            self.errored = true;
                            return Some(Err(io_walk(
                                &frame_root,
                                std::io::Error::other("walk entry escaped its root"),
                            )));
                        }
                    };
                    let rel = if prefix.is_empty() {
                        under
                    } else {
                        Path::new(&prefix).join(under)
                    };
                    let descend: Option<PathBuf> =
                        if entry.file_type().is_some_and(|ft| ft.is_symlink()) {
                            match self.classify_link(entry.path()) {
                                LinkDecision::Yield => None,
                                LinkDecision::WalkThrough(resolved) => Some(resolved),
                                LinkDecision::Refuse(error) => {
                                    self.errored = true;
                                    return Some(Err(error));
                                }
                            }
                        } else {
                            None
                        };
                    let token = match PathToken::new(&rel) {
                        Ok(token) => token,
                        Err(error) => {
                            self.errored = true;
                            return Some(Err(error));
                        }
                    };
                    if let Some(resolved) = descend {
                        self.frames.push(Frame {
                            walk: build_walk(&resolved, &self.options),
                            prefix: rel.to_string_lossy().into_owned(),
                            root: resolved,
                        });
                    }
                    return Some(Ok(token));
                }
            }
        }
    }
}

impl WalkIter {
    /// Applies the symlink policy to one link entry.
    fn classify_link(&mut self, link: &Path) -> LinkDecision {
        match &self.options.symlinks {
            SymlinkPolicy::Reject => LinkDecision::Refuse(FsError::SymlinkPolicy {
                link: link.to_path_buf(),
                detail: "the reject policy refuses every symlink".to_owned(),
            }),
            SymlinkPolicy::Record => LinkDecision::Yield,
            SymlinkPolicy::FollowWithin(policy_root) => {
                let resolved = match std::fs::canonicalize(link) {
                    Ok(path) => path,
                    Err(source) => {
                        return LinkDecision::Refuse(FsError::SymlinkPolicy {
                            link: link.to_path_buf(),
                            detail: format!("the link target is unreadable: {source}"),
                        });
                    }
                };
                let policy_canonical = match std::fs::canonicalize(policy_root) {
                    Ok(path) => path,
                    Err(source) => {
                        return LinkDecision::Refuse(FsError::SymlinkPolicy {
                            link: link.to_path_buf(),
                            detail: format!("the policy root is unreadable: {source}"),
                        });
                    }
                };
                if !resolved.starts_with(&policy_canonical) {
                    return LinkDecision::Refuse(FsError::SymlinkPolicy {
                        link: link.to_path_buf(),
                        detail: format!("resolves outside the root: {}", resolved.display()),
                    });
                }
                let is_dir = std::fs::metadata(&resolved).is_ok_and(|meta| meta.is_dir());
                if is_dir {
                    if !self.visited.insert(resolved.clone()) {
                        return LinkDecision::Refuse(FsError::SymlinkPolicy {
                            link: link.to_path_buf(),
                            detail: format!("symlink cycle through {}", resolved.display()),
                        });
                    }
                    LinkDecision::WalkThrough(resolved)
                } else {
                    LinkDecision::Yield
                }
            }
        }
    }
}

/// Starts the lazy streaming walk. The root's own entry is never a token.
///
/// # Errors
///
/// [`FsError::Walk`] (`HBR-0007`) when the root cannot be canonicalized.
pub fn walk_iter(root: &Path, options: &WalkOptions) -> FsResult<WalkIter> {
    let root_canonical = std::fs::canonicalize(root).map_err(|source| io_walk(root, source))?;
    Ok(WalkIter {
        frames: vec![Frame {
            walk: build_walk(root, options),
            prefix: String::new(),
            root: root.to_path_buf(),
        }],
        options: options.clone(),
        visited: HashSet::from([root_canonical]),
        errored: false,
    })
}

/// Collects the streaming walk into a vector of tokens in per-directory
/// sorted depth-first order.
///
/// With `options.parallel` the walk runs on multiple threads and the
/// collected tokens are globally sorted for determinism.
///
/// # Errors
///
/// The first walk or policy error (`HBR-0007`, `HBR-0013`), or an invalid
/// token (`HBR-0003`).
pub fn walk_sorted_with(root: &Path, options: &WalkOptions) -> FsResult<Vec<PathToken>> {
    if !options.parallel {
        let mut tokens = Vec::new();
        for item in walk_iter(root, options)? {
            tokens.push(item?);
        }
        return Ok(tokens);
    }
    walk_sorted_parallel(root, options)
}

/// The parallel walk: subtrees on multiple threads, deterministic sorted
/// output, symlink policy applied per entry.
fn walk_sorted_parallel(root: &Path, options: &WalkOptions) -> FsResult<Vec<PathToken>> {
    let root_canonical = std::fs::canonicalize(root).map_err(|source| io_walk(root, source))?;
    let mut tokens: Vec<PathToken> = Vec::new();
    let mut queue: VecDeque<(PathBuf, String)> =
        VecDeque::from([(root.to_path_buf(), String::new())]);
    let mut visited = HashSet::from([root_canonical]);

    while let Some((walk_root, prefix)) = queue.pop_front() {
        let entries = collect_parallel(&walk_root)?;
        for entry in entries {
            let under = entry
                .path()
                .strip_prefix(&walk_root)
                .map_err(|_| io_walk(&walk_root, std::io::Error::other("entry escaped root")))?
                .to_path_buf();
            let rel = if prefix.is_empty() {
                under
            } else {
                Path::new(&prefix).join(under)
            };
            let descend = if entry.file_type().is_some_and(|ft| ft.is_symlink()) {
                match classify_parallel_link(entry.path(), options, &mut visited) {
                    ParallelLink::Yield => None,
                    ParallelLink::WalkThrough(resolved) => Some(resolved),
                    ParallelLink::Refuse(error) => return Err(error),
                }
            } else {
                None
            };
            if let Some(resolved) = descend {
                queue.push_back((resolved, rel.to_string_lossy().into_owned()));
            }
            tokens.push(PathToken::new(&rel)?);
        }
    }
    tokens.sort();
    Ok(tokens)
}

/// Collects one parallel walk's entries (sorted by path for determinism
/// before policy application).
fn collect_parallel(walk_root: &Path) -> FsResult<Vec<ignore::DirEntry>> {
    use ignore::WalkState;

    let entries = Arc::new(Mutex::new(Vec::<ignore::DirEntry>::new()));
    let failure = Arc::new(Mutex::new(None::<std::io::Error>));
    let entries_sink = Arc::clone(&entries);
    let failure_sink = Arc::clone(&failure);
    WalkBuilder::new(walk_root)
        .follow_links(false)
        .hidden(false)
        .build_parallel()
        .run(move || {
            let entries_sink = Arc::clone(&entries_sink);
            let failure_sink = Arc::clone(&failure_sink);
            Box::new(move |result| {
                match result {
                    Ok(entry) if entry.depth() > 0 => {
                        entries_sink.lock().expect("entries lock").push(entry);
                    }
                    Ok(_) => {}
                    Err(error) => {
                        let mut slot = failure_sink.lock().expect("failure lock");
                        if slot.is_none() {
                            let message = error.to_string();
                            *slot = error
                                .into_io_error()
                                .or_else(|| Some(std::io::Error::other(message)));
                        }
                    }
                }
                WalkState::Continue
            })
        });
    if let Some(source) = Arc::into_inner(failure)
        .expect("failure arc")
        .into_inner()
        .expect("failure mutex")
    {
        return Err(io_walk(walk_root, source));
    }
    let mut collected = Arc::into_inner(entries)
        .expect("entries arc")
        .into_inner()
        .expect("entries mutex");
    collected.sort_by(|a, b| a.path().cmp(b.path()));
    Ok(collected)
}

/// What the parallel walk does with one symlink entry.
enum ParallelLink {
    /// Emit the link's own token.
    Yield,
    /// Emit the link's token and queue a walk through this in-root link.
    WalkThrough(PathBuf),
    /// Refuse with a typed diagnostic.
    Refuse(FsError),
}

/// Applies the symlink policy in the parallel walk.
fn classify_parallel_link(
    link: &Path,
    options: &WalkOptions,
    visited: &mut HashSet<PathBuf>,
) -> ParallelLink {
    match &options.symlinks {
        SymlinkPolicy::Reject => ParallelLink::Refuse(FsError::SymlinkPolicy {
            link: link.to_path_buf(),
            detail: "the reject policy refuses every symlink".to_owned(),
        }),
        SymlinkPolicy::Record => ParallelLink::Yield,
        SymlinkPolicy::FollowWithin(root) => {
            let resolved = match std::fs::canonicalize(link) {
                Ok(path) => path,
                Err(source) => {
                    return ParallelLink::Refuse(FsError::SymlinkPolicy {
                        link: link.to_path_buf(),
                        detail: format!("the link target is unreadable: {source}"),
                    });
                }
            };
            let root_canonical = match std::fs::canonicalize(root) {
                Ok(path) => path,
                Err(source) => {
                    return ParallelLink::Refuse(FsError::SymlinkPolicy {
                        link: link.to_path_buf(),
                        detail: format!("the policy root is unreadable: {source}"),
                    });
                }
            };
            if !resolved.starts_with(&root_canonical) {
                return ParallelLink::Refuse(FsError::SymlinkPolicy {
                    link: link.to_path_buf(),
                    detail: format!("resolves outside the root: {}", resolved.display()),
                });
            }
            let is_dir = std::fs::metadata(&resolved).is_ok_and(|meta| meta.is_dir());
            if is_dir {
                if !visited.insert(resolved.clone()) {
                    return ParallelLink::Refuse(FsError::SymlinkPolicy {
                        link: link.to_path_buf(),
                        detail: format!("symlink cycle through {}", resolved.display()),
                    });
                }
                ParallelLink::WalkThrough(resolved)
            } else {
                ParallelLink::Yield
            }
        }
    }
}

/// The HM-02 convenience walk: every entry as a token, globally
/// lexicographically sorted, links recorded (never followed), no ignore
/// rules. Built on [`walk_sorted_with`] with default options plus a final
/// global sort, so its historical contract is preserved exactly.
///
/// # Errors
///
/// [`crate::error::FsError::Walk`] (`HBR-0007`) when the traversal itself
/// fails (missing or unreadable root, permission error).
pub fn walk_sorted(root: &Path) -> FsResult<Vec<PathToken>> {
    let mut tokens = walk_sorted_with(root, &WalkOptions::default())?;
    tokens.sort();
    Ok(tokens)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_root_walk_reports_the_root_path() {
        let ghost = Path::new("/definitely/missing/root");
        let error = walk_sorted(ghost).expect_err("missing root");
        assert!(error.to_string().contains("/definitely/missing/root"));
    }
}
