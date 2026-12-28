//! The recursive expansion engine (HM-19): the `$(VAR)` / `${VAR}` /
//! `$(VAR:modifier)` syntax with nested names, `$(inherited)`, the `$$`
//! escape, the cycle guard (HM-19 A5) and the depth cap. Syntax and
//! semantics verified against the open-source Swift Build sources
//! (`SWBMacro/MacroExpressionParsing.swift`, `MacroEvaluationProgram.swift`;
//! docs/adr/0016).

use crate::error::{ModelError, ModelResult};
use crate::settings::condition::{Condition, ConditionValues, parse_key};
use crate::settings::modifiers::{Modifier, apply_modifiers, parse_modifier};

/// The belt-and-braces cap on expansion nesting; reaching it means
/// pathological (but acyclic) nesting — a typed failure, never a stack
/// overflow.
pub(crate) const MAX_EXPANSION_DEPTH: usize = 64;

/// The expansion driver: the stack it resolves against and the optional
/// condition context (`sdk`/`arch`) conditionals match against.
pub(crate) struct Expander<'a> {
    /// The layers, in ascending precedence.
    pub stack: &'a crate::settings::SettingsStack,
    /// The condition context; `None` evaluates conditionals with all
    /// parameters absent (a missing value matches only `*`).
    pub context: Option<&'a crate::settings::builtins::SettingsContext>,
}

impl Expander<'_> {
    /// The condition values of this evaluation.
    fn condition_values(&self) -> ConditionValues<'_> {
        match self.context {
            Some(context) => context.condition_values(),
            None => [("sdk", None), ("arch", None), ("platform", None)],
        }
    }

    /// The raw (unexpanded) assignment of `var`, conditional-aware:
    /// layers are walked from the highest precedence downwards; within a
    /// layer a matching conditional assignment beats the plain one, and
    /// non-matching conditionals do not shadow. `below` restricts the
    /// search to layers strictly below that index (the `$(inherited)`
    /// walk).
    pub(crate) fn lookup_raw(
        &self,
        var: &str,
        below: Option<usize>,
    ) -> ModelResult<Option<(String, usize)>> {
        let values = self.condition_values();
        for (idx, layer) in self.stack.layers().iter().enumerate().rev() {
            // `below` cuts the walk off at the layer it names (the
            // $(inherited) anchor); the iteration is descending, so the
            // remaining layers are all below the cap.
            if below.is_some_and(|cap| idx >= cap) {
                continue;
            }
            let mut matches: Vec<(usize, String, String)> = Vec::new();
            for (key, value) in layer.values() {
                let Some(rest) = key.strip_prefix(var) else {
                    continue;
                };
                if !rest.starts_with('[') {
                    continue;
                }
                let (_, conditions) = parse_key(key)?;
                if Condition::all_match(&conditions, &values) {
                    matches.push((
                        conditions.len(),
                        Condition::canonical(&conditions),
                        value.clone(),
                    ));
                }
            }
            if !matches.is_empty() {
                // Most conditions win; the tie-break is the
                // lexicographically smallest canonical condition string
                // (HM-19 A3: deterministic).
                matches.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
                return Ok(Some((matches.remove(0).2, idx)));
            }
            if let Some(value) = layer.values().get(var) {
                return Ok(Some((value.clone(), idx)));
            }
        }
        Ok(None)
    }

    /// Expands one template. `chain` holds the variables whose values are
    /// currently being expanded (the cycle guard); `current` is the
    /// variable being expanded and the layer that provided its value (the
    /// `$(inherited)` anchor); `depth` bounds nesting.
    pub(crate) fn expand_template(
        &self,
        template: &str,
        chain: &mut Vec<String>,
        current: Option<(&str, usize)>,
        depth: usize,
    ) -> ModelResult<String> {
        if depth > MAX_EXPANSION_DEPTH {
            return Err(ModelError::SettingsExpansion {
                detail: format!(
                    "expansion depth exceeded (limit {MAX_EXPANSION_DEPTH}); is a value \
                     nesting references without cycling?"
                ),
            });
        }
        let mut out = String::with_capacity(template.len());
        let mut chars = template.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch != '$' {
                out.push(ch);
                continue;
            }
            match chars.peek() {
                Some('(' | '{') => {
                    let close = if chars.peek() == Some(&'(') { ')' } else { '}' };
                    chars.next();
                    let inner = Self::scan_reference(&mut chars, close)?;
                    out.push_str(&self.expand_reference(&inner, chain, current, depth)?);
                }
                // Swift Build: "$$" is an escape for "$".
                Some('$') => {
                    chars.next();
                    out.push('$');
                }
                // The deprecated unbracketed form `$MACRO`
                // (`MacroExpressionParsing.swift`): the name is the
                // identifier run, and an immediately adjacent `$(…)`
                // subexpression is parsed as part of the macro name
                // (evaluated innermost-first).
                Some(&ch) if is_unbracketed_name_start(ch) => {
                    let mut name = String::new();
                    name.push(chars.next().expect("peeked character"));
                    while let Some(&next) = chars.peek() {
                        if is_unbracketed_name_char(next) {
                            name.push(chars.next().expect("peeked character"));
                        } else {
                            break;
                        }
                    }
                    loop {
                        let mut look = chars.clone();
                        if look.next() == Some('$') && look.next() == Some('(') {
                            chars.next();
                            chars.next();
                            let inner = Self::scan_reference(&mut chars, ')')?;
                            let expanded =
                                self.expand_reference(&inner, chain, current, depth + 1)?;
                            name.push_str(&expanded);
                        } else {
                            break;
                        }
                    }
                    let expanded = self.resolve_variable(&name, chain, depth + 1)?;
                    out.push_str(&expanded);
                }
                _ => out.push('$'),
            }
        }
        Ok(out)
    }

    /// Scans the inside of one reference until its matching close
    /// delimiter, keeping `$`-initiated subexpressions balanced (bare
    /// parentheses are literal, like the Swift Build parser).
    fn scan_reference(
        chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
        close: char,
    ) -> ModelResult<String> {
        let mut inner = String::new();
        let mut sub_depth = 0usize;
        let mut closed = false;
        while let Some(c) = chars.next() {
            if c == close {
                if sub_depth == 0 {
                    closed = true;
                    break;
                }
                sub_depth -= 1;
                inner.push(c);
                continue;
            }
            if c == '$' {
                if matches!(chars.peek(), Some('(' | '{')) {
                    sub_depth += 1;
                    inner.push('$');
                    inner.push(chars.next().expect("peeked character"));
                    continue;
                }
                inner.push('$');
                continue;
            }
            inner.push(c);
        }
        if !closed {
            return Err(ModelError::SettingsExpansion {
                detail: format!("unterminated reference after '$({inner}'"),
            });
        }
        Ok(inner)
    }

    /// Expands one scanned reference: nested names first (innermost
    /// first), then the modifiers, then the variable resolution with the
    /// cycle guard. Every nesting level bumps the depth cap counter.
    fn expand_reference(
        &self,
        inner: &str,
        chain: &mut Vec<String>,
        current: Option<(&str, usize)>,
        depth: usize,
    ) -> ModelResult<String> {
        let nested = depth + 1;
        let segments = split_segments(inner);
        let (name_expr, operator_segments) = segments
            .split_first()
            .expect("split_segments returns at least one segment");
        let expanded_name = self.expand_template(name_expr, chain, current, nested)?;
        if expanded_name.is_empty() {
            return Err(ModelError::SettingsExpansion {
                detail: format!("empty macro name in $({inner})"),
            });
        }
        let modifiers = operator_segments
            .iter()
            .map(|segment| parse_modifier(segment, &format!("$({inner})")))
            .collect::<ModelResult<Vec<Modifier>>>()?;

        // The reference value, before the modifiers run.
        let value = if expanded_name == "inherited" {
            match current {
                Some((var, layer_idx)) => match self.lookup_raw(var, Some(layer_idx))? {
                    Some((raw, inherited_idx)) => {
                        self.expand_template(&raw, chain, Some((var, inherited_idx)), nested)?
                    }
                    // No lower-layer value: $(inherited) contributes nothing.
                    None => String::new(),
                },
                // Expanding a template that is not a variable's value.
                None => String::new(),
            }
        } else {
            match self.lookup_expanded(&expanded_name, chain, nested)? {
                None => {
                    // `default=` exists to substitute for an undefined
                    // variable (Swift Build applies it to the empty
                    // result), so it suppresses the unknown-variable
                    // error and lets the replacement fire below.
                    if modifiers
                        .iter()
                        .any(|modifier| matches!(modifier, Modifier::Default(_)))
                    {
                        String::new()
                    } else {
                        return Err(ModelError::SettingsExpansion {
                            detail: format!("unknown variable $({inner})"),
                        });
                    }
                }
                Some(value) => value,
            }
        };
        apply_modifiers(self, value, &modifiers, chain, current, nested)
    }

    /// Resolves one fully expanded macro name through the stack: the
    /// cycle guard, the raw lookup and the recursive value expansion.
    /// `None` when no layer defines the name.
    fn lookup_expanded(
        &self,
        name: &str,
        chain: &mut Vec<String>,
        depth: usize,
    ) -> ModelResult<Option<String>> {
        if chain.iter().any(|seen| seen == name) {
            let mut path = chain.clone();
            path.push(name.to_owned());
            return Err(ModelError::SettingsCycle {
                path: path.join(" -> "),
            });
        }
        match self.lookup_raw(name, None)? {
            None => Ok(None),
            Some((raw, idx)) => {
                chain.push(name.to_owned());
                let expanded = self.expand_template(&raw, chain, Some((name, idx)), depth);
                chain.pop();
                Ok(Some(expanded?))
            }
        }
    }

    /// Resolves one unbracketed `$NAME` reference, failing closed when
    /// the assembled name is undefined.
    fn resolve_variable(
        &self,
        name: &str,
        chain: &mut Vec<String>,
        depth: usize,
    ) -> ModelResult<String> {
        match self.lookup_expanded(name, chain, depth)? {
            Some(value) => Ok(value),
            None => Err(ModelError::SettingsExpansion {
                detail: format!("unknown variable ${name}"),
            }),
        }
    }
}

/// First character of a deprecated unbracketed `$MACRO` name:
/// `[A-Za-z_]` (Swift Build `isValidMacroName1stChar`).
const fn is_unbracketed_name_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '_'
}

/// Subsequent character of a deprecated unbracketed `$MACRO` name:
/// `[A-Za-z0-9._]` (Swift Build `isValidMacroNameNthChar`).
const fn is_unbracketed_name_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '.' || ch == '_'
}

/// Splits the inside of a reference at top-level `:` separators (a `:`
/// inside a nested `$()` subexpression does not split, matching the Swift
/// Build operator syntax).
fn split_segments(inner: &str) -> Vec<&str> {
    let mut segments = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    let mut chars = inner.char_indices().peekable();
    while let Some((index, c)) = chars.next() {
        match c {
            '$' if matches!(chars.peek(), Some((_, '(' | '{'))) => {
                depth += 1;
                chars.next();
            }
            ')' | '}' if depth > 0 => depth -= 1,
            ':' if depth == 0 => {
                segments.push(&inner[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    segments.push(&inner[start..]);
    segments
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_split_only_at_top_level_colons() {
        assert_eq!(split_segments("NAME:identifier"), ["NAME", "identifier"]);
        assert_eq!(
            split_segments("NAME:default=$(OTHER:lower)"),
            ["NAME", "default=$(OTHER:lower)"]
        );
        assert_eq!(split_segments("NAME"), ["NAME"]);
    }

    #[test]
    fn scan_reference_keeps_nested_subexpressions_balanced() {
        let mut chars = "$($(B))rest".chars().peekable();
        chars.next(); // consume '$'
        chars.next(); // consume the opening '('
        let inner = Expander::scan_reference(&mut chars, ')').expect("closed");
        assert_eq!(
            inner, "$(B)",
            "the nested subexpression is part of the name"
        );
        assert_eq!(
            chars.next(),
            Some('r'),
            "the final ')' was the closing delimiter"
        );
    }
}
