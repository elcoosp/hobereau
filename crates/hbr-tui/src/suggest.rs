//! The framework/library suggestions (HM-105 A3): an undefined-symbol
//! link error is matched against the SDK's recorded `.tbd` export index
//! (stub libraries) and the near candidates are suggested — the
//! dashboard's "did you forget to link" answer. The index reads recorded
//! tbd stubs only; nothing downloads or redistributes SDK content.

use crate::error::TuiError;

/// One recorded stub library's export table (the tapi-tbd-v3/v4 subset
/// the suggestions read: the install name plus the symbol and
/// ObjC-class lists).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TbdEntry {
    /// The stub's install name, e.g.
    /// `/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics`.
    pub install_name: String,
    /// The exported C symbols, as recorded (underscore-prefixed).
    pub symbols: Vec<String>,
    /// The exported `ObjC` classes, as recorded (unprefixed).
    pub objc_classes: Vec<String>,
}

/// The parsed export index.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TbdIndex {
    entries: Vec<TbdEntry>,
}

impl TbdIndex {
    /// The entries in recorded order.
    #[must_use]
    pub fn entries(&self) -> &[TbdEntry] {
        &self.entries
    }
}

/// Parses one recorded tbd stub: the `--- !tapi-tbd-v3|-v4` header, the
/// `install-name:` line and the `symbols:` / `objc-classes:` lists in
/// both the inline `[a, b]` and the block `- item` styles.
///
/// # Errors
///
/// [`TuiError::TbdIndexUnreadable`] when the stub is outside the
/// recorded subset (`HBR-2306`).
pub fn parse_tbd(text: &str) -> Result<TbdEntry, TuiError> {
    let mut install_name: Option<String> = None;
    let mut symbols: Vec<String> = Vec::new();
    let mut classes: Vec<String> = Vec::new();
    // The list the current `- item` lines append to.
    let mut list_target: Option<&'static str> = None;
    let mut header_seen = false;
    let mut exports_seen = false;
    for raw in text.lines() {
        let line = raw.trim_end();
        if line.starts_with("--- !tapi-tbd-v") {
            header_seen = true;
            continue;
        }
        if let Some(rest) = line.trim().strip_prefix("install-name:") {
            install_name = Some(rest.trim().trim_matches('\'').to_owned());
            continue;
        }
        if line.trim().starts_with("exports:") {
            exports_seen = true;
            list_target = None;
            continue;
        }
        if !exports_seen {
            continue;
        }
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("symbols:") {
            list_target = Some("symbols");
            symbols.extend(inline_list(rest));
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("objc-classes:") {
            list_target = Some("objc-classes");
            classes.extend(inline_list(rest));
            continue;
        }
        if let Some(item) = trimmed.strip_prefix("- ") {
            match list_target {
                Some("symbols") => symbols.push(item.trim().to_owned()),
                Some("objc-classes") => classes.push(item.trim().to_owned()),
                _ => {}
            }
            continue;
        }
        // Any other export key (archs:, uuids:, reexported-libraries:,
        // ...) ends the current block list.
        if trimmed.contains(':') {
            list_target = None;
        }
    }
    match install_name {
        Some(install_name) if header_seen => Ok(TbdEntry {
            install_name,
            symbols,
            objc_classes: classes,
        }),
        Some(_) => Err(TuiError::TbdIndexUnreadable {
            detail: "no '--- !tapi-tbd-v3' header".to_owned(),
        }),
        None => Err(TuiError::TbdIndexUnreadable {
            detail: "no install-name line".to_owned(),
        }),
    }
}

/// Builds the index from several recorded stubs.
///
/// # Errors
///
/// [`TuiError::TbdIndexUnreadable`] when any stub refuses.
pub fn parse_tbd_index(stubs: &[&str]) -> Result<TbdIndex, TuiError> {
    let mut entries = Vec::with_capacity(stubs.len());
    for stub in stubs {
        entries.push(parse_tbd(stub)?);
    }
    Ok(TbdIndex { entries })
}

/// The inline `[ a, b, c ]` list form (empty when the list continues on
/// the following block lines).
fn inline_list(rest: &str) -> Vec<String> {
    let rest = rest.trim();
    if !rest.starts_with('[') {
        return Vec::new();
    }
    rest.trim_start_matches('[')
        .trim_end_matches(']')
        .split(',')
        .map(|item| item.trim().trim_matches('\'').to_owned())
        .filter(|item| !item.is_empty())
        .collect()
}

/// Strips the mangling prefixes ld prints: `_OBJC_CLASS_$_`,
/// `_OBJC_METACLASS_$_`, `_OBJC_IVAR_$_` and a bare C symbol's leading
/// underscore. e.g. `_OBJC_CLASS_$_CloudFormatter` -> `CloudFormatter`,
/// `_CGColorSpaceCreate` -> `CGColorSpaceCreate`.
#[must_use]
pub fn normalize_undefined(symbol: &str) -> &str {
    const PREFIXES: [&str; 3] = ["_OBJC_CLASS_$_", "_OBJC_METACLASS_$_", "_OBJC_IVAR_$_"];
    for prefix in PREFIXES {
        if let Some(rest) = symbol.strip_prefix(prefix) {
            return rest;
        }
    }
    symbol.strip_prefix('_').unwrap_or(symbol)
}

/// How a candidate matched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SuggestionKind {
    /// The exact symbol or class the link wanted.
    Exact,
    /// A near export (the wanted name is a prefix of or contains it).
    Near,
}

/// One candidate framework.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameworkSuggestion {
    /// The framework the stub belongs to, from the install name.
    pub framework: String,
    /// The match kind.
    pub kind: SuggestionKind,
    /// The exports that matched, sorted.
    pub matches: Vec<String>,
}

/// The framework name an install name renders as (the `.framework`
/// basename, or the install name's own basename for plain dylibs).
fn framework_name(install_name: &str) -> String {
    let trimmed = install_name.trim_end_matches('/');
    let base = trimmed.rsplit('/').next().unwrap_or(trimmed);
    base.trim_end_matches(".framework").to_owned()
}

/// Suggests candidate frameworks for one undefined symbol against the
/// index: exact export matches first, then near (prefix/containment)
/// matches, sorted deterministically, capped at five.
#[must_use]
pub fn suggest_frameworks(symbol: &str, index: &TbdIndex) -> Vec<FrameworkSuggestion> {
    let bare = normalize_undefined(symbol);
    let bare_lower = bare.to_lowercase();
    let mut suggestions: Vec<FrameworkSuggestion> = Vec::new();
    for entry in index.entries() {
        let mut exact: Vec<String> = Vec::new();
        let mut near: Vec<String> = Vec::new();
        for class in &entry.objc_classes {
            if class == bare {
                exact.push(class.clone());
            } else {
                let lowered = class.to_lowercase();
                if lowered.contains(&bare_lower) || bare_lower.contains(&lowered) {
                    near.push(class.clone());
                }
            }
        }
        for symbol in &entry.symbols {
            let unprefixed = symbol.strip_prefix('_').unwrap_or(symbol);
            if unprefixed == bare {
                exact.push(symbol.clone());
            } else {
                let lowered = unprefixed.to_lowercase();
                if lowered.starts_with(&bare_lower) || bare_lower.starts_with(&lowered) {
                    near.push(symbol.clone());
                }
            }
        }
        exact.sort();
        near.sort();
        let kind = if exact.is_empty() {
            if near.is_empty() {
                continue;
            }
            SuggestionKind::Near
        } else {
            SuggestionKind::Exact
        };
        let matches = if exact.is_empty() { near } else { exact };
        suggestions.push(FrameworkSuggestion {
            framework: framework_name(&entry.install_name),
            kind,
            matches,
        });
    }
    suggestions.sort_by(|a, b| {
        let rank = |kind: SuggestionKind| usize::from(kind != SuggestionKind::Exact);
        rank(a.kind)
            .cmp(&rank(b.kind))
            .then_with(|| a.framework.cmp(&b.framework))
    });
    suggestions.truncate(5);
    suggestions
}

/// The suggestion block an undefined-symbol error renders with
/// (deterministic, ASCII, no escapes — the golden A3 pins).
#[must_use]
pub fn render_suggestions(symbols: &[hbr_diag::UndefinedSymbol], index: &TbdIndex) -> String {
    let mut lines = Vec::new();
    for undefined in symbols {
        lines.push(format!("undefined: {}", undefined.symbol));
        let suggestions = suggest_frameworks(&undefined.symbol, index);
        if suggestions.is_empty() {
            lines.push("  no candidate in the recorded tbd index".to_owned());
        }
        for suggestion in suggestions {
            let kind = match suggestion.kind {
                SuggestionKind::Exact => "exact",
                SuggestionKind::Near => "near",
            };
            lines.push(format!(
                "  {} ({kind}): {}",
                suggestion.framework,
                suggestion.matches.join(", ")
            ));
        }
    }
    let mut text = lines.join("\n");
    text.push('\n');
    text
}
