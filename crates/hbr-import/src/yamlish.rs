//! The YAML subset the `XcodeGen` importer reads (HM-113 A3): block
//! mappings, block sequences, single-line flow mappings and sequences,
//! quoted and plain scalars, comments and blank lines. Everything real
//! YAML carries beyond the subset — anchors (`&`), aliases (`*`), tags
//! (`!`), block scalars (`|`/`>`), multi-document streams (`---`) and
//! tab indentation — refuses typed (`HBR-2908`) instead of mis-parsing.
//!
//! The subset is deliberately small and honest: `XcodeGen`'s documented
//! manifest shape is ordinary block YAML, and every construct this
//! module refuses names itself in the diagnostic so a wider manifest
//! fails loudly rather than importing wrong. Widening the subset (or
//! naming a full YAML crate, which HM-113 does not do) is a docs
//! milestone's call (C.3/C.9), reported in the PR Drift section.

use std::collections::BTreeMap;

/// One parsed node of the subset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Yamlish {
    /// A scalar, quotes stripped; `true`/`false` ride [`Yamlish::Bool`],
    /// everything else stays text (settings values are strings anyway).
    Str(String),
    /// A boolean scalar (`true`/`false`).
    Bool(bool),
    /// A sequence of nodes.
    Seq(Vec<Yamlish>),
    /// A mapping, keys sorted (determinism is the crate's contract).
    Map(BTreeMap<String, Yamlish>),
}

impl Yamlish {
    /// The mapping's entries, or `None` for the other node kinds.
    #[must_use]
    pub fn as_map(&self) -> Option<&BTreeMap<String, Yamlish>> {
        match self {
            Self::Map(map) => Some(map),
            _ => None,
        }
    }

    /// The sequence's items, or `None` for the other node kinds.
    #[must_use]
    pub fn as_seq(&self) -> Option<&[Yamlish]> {
        match self {
            Self::Seq(items) => Some(items),
            _ => None,
        }
    }

    /// The scalar's text, or `None` for the other node kinds (booleans
    /// render their canonical spelling).
    #[must_use]
    pub fn as_str(&self) -> Option<String> {
        match self {
            Self::Str(text) => Some(text.clone()),
            Self::Bool(flag) => Some(flag.to_string()),
            Self::Seq(_) | Self::Map(_) => None,
        }
    }
}

/// One refused construct: what the subset does not carry and where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct YamlishRefusal {
    /// The refused construct, named (`anchor`, `alias`, `tag`, `block
    /// scalar`, `document separator`, `tab indentation`, `flow nesting
    /// beyond one level`, `bad indentation`).
    pub construct: &'static str,
    /// The 1-based line the construct appears on.
    pub line: usize,
    /// The short detail (`&anchor`, the offending text head).
    pub detail: String,
}

impl std::fmt::Display for YamlishRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} on line {}: {}",
            self.construct, self.line, self.detail
        )
    }
}

/// The maximum document size the YAML-ish subset parses (HM-118 A2): a
/// larger project file refuses with the typed [`YamlishRefusal`].
const MAX_YAMLISH_BYTES: usize = 4 * 1024 * 1024;

/// Parses one document of the subset into its root node.
///
/// # Errors
///
/// [`YamlishRefusal`] naming the construct and line for everything
/// outside the subset, and for indentation the subset cannot
/// interpret deterministically.
pub fn parse(text: &str) -> Result<Yamlish, YamlishRefusal> {
    // HM-118 A2: the project file is untrusted imported input; a document
    // over the parse limit refuses typed before any scan.
    if text.len() > MAX_YAMLISH_BYTES {
        return Err(YamlishRefusal {
            construct: "the oversized document",
            line: 1,
            detail: format!(
                "the document is {} bytes over the {MAX_YAMLISH_BYTES}-byte parse limit",
                text.len() - MAX_YAMLISH_BYTES
            ),
        });
    }
    let mut lines = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let line = strip_comment(raw);
        if line.trim().is_empty() {
            continue;
        }
        if line.trim_start().starts_with("---") || line.trim_start().starts_with("...") {
            return Err(YamlishRefusal {
                construct: "document separator",
                line: index + 1,
                detail: line.trim().to_owned(),
            });
        }
        lines.push(Line {
            number: index + 1,
            indent: indent_of(line, index + 1)?,
            content: line.trim_start().to_owned(),
        });
    }
    if lines.is_empty() {
        return Ok(Yamlish::Map(BTreeMap::new()));
    }
    let mut cursor = 0;
    let root = parse_block(&lines, &mut cursor, lines[0].indent)?;
    Ok(root)
}

/// One significant line: its 1-based number, its indentation and its
/// content with the indentation stripped.
struct Line {
    number: usize,
    indent: usize,
    content: String,
}

/// The column count of the leading spaces; a tab in the indentation
/// refuses (YAML forbids tabs there and the subset does not guess) — a
/// tab inside a value rides verbatim.
fn indent_of(line: &str, number: usize) -> Result<usize, YamlishRefusal> {
    let count = line.len() - line.trim_start_matches(' ').len();
    if line.trim_start_matches(' ').starts_with('\t') {
        return Err(YamlishRefusal {
            construct: "tab indentation",
            line: number,
            detail: "tabs are not valid YAML indentation".to_owned(),
        });
    }
    Ok(count)
}

/// Strips a trailing comment (`#` outside quotes); quoted scalars keep
/// their `#`.
fn strip_comment(line: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    for (index, ch) in line.char_indices() {
        match ch {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '#' if !in_single && !in_double => {
                let before = &line[..index];
                if before.is_empty() || before.ends_with(' ') {
                    return &line[..index];
                }
            }
            _ => {}
        }
    }
    line
}

/// Parses the block starting at `cursor` whose lines carry `indent`.
fn parse_block(
    lines: &[Line],
    cursor: &mut usize,
    indent: usize,
) -> Result<Yamlish, YamlishRefusal> {
    let first = &lines[*cursor];
    if first.content.starts_with("- ") || first.content == "-" {
        return parse_seq(lines, cursor, indent);
    }
    parse_map(lines, cursor, indent)
}

/// Parses a block sequence at `indent`.
fn parse_seq(lines: &[Line], cursor: &mut usize, indent: usize) -> Result<Yamlish, YamlishRefusal> {
    let mut items = Vec::new();
    while *cursor < lines.len() {
        let line = &lines[*cursor];
        if line.indent < indent {
            break;
        }
        if line.indent > indent {
            return Err(YamlishRefusal {
                construct: "bad indentation",
                line: line.number,
                detail: format!("sequence item indents {} past {}", line.indent, indent),
            });
        }
        let content = line.content.strip_prefix('-').unwrap_or("").trim_start();
        if content.is_empty() {
            // The item's value rides the nested block below the dash.
            *cursor += 1;
            if *cursor < lines.len() && lines[*cursor].indent > indent {
                let nested_indent = lines[*cursor].indent;
                items.push(parse_block(lines, cursor, nested_indent)?);
            } else {
                items.push(Yamlish::Str(String::new()));
            }
            continue;
        }
        // A scalar or flow item on the dash line itself.
        items.push(scalar_or_flow(content, line.number)?);
        *cursor += 1;
    }
    Ok(Yamlish::Seq(items))
}

/// Parses a block mapping at `indent`.
fn parse_map(lines: &[Line], cursor: &mut usize, indent: usize) -> Result<Yamlish, YamlishRefusal> {
    let mut map = BTreeMap::new();
    while *cursor < lines.len() {
        let line = &lines[*cursor];
        if line.indent < indent {
            break;
        }
        if line.indent > indent {
            return Err(YamlishRefusal {
                construct: "bad indentation",
                line: line.number,
                detail: format!("mapping key indents {} past {}", line.indent, indent),
            });
        }
        if line.content.starts_with("- ") || line.content == "-" {
            return Err(YamlishRefusal {
                construct: "bad indentation",
                line: line.number,
                detail: "a sequence item where a mapping key is required".to_owned(),
            });
        }
        let Some(colon) = split_key(&line.content) else {
            return Err(YamlishRefusal {
                construct: "bad indentation",
                line: line.number,
                detail: format!("no `key:` separator on {}", line.content),
            });
        };
        let key = unquote(colon.key.trim());
        let rest = colon.rest.trim();
        *cursor += 1;
        if rest.is_empty() {
            // The value rides the deeper block, or is the empty scalar.
            if *cursor < lines.len() && lines[*cursor].indent > indent {
                let nested_indent = lines[*cursor].indent;
                map.insert(key, parse_block(lines, cursor, nested_indent)?);
            } else {
                map.insert(key, Yamlish::Str(String::new()));
            }
        } else {
            map.insert(key, scalar_or_flow(rest, line.number)?);
        }
    }
    Ok(Yamlish::Map(map))
}

/// The `key:` split of one mapping line (quoted keys keep their colons).
fn split_key(content: &str) -> Option<SplitKey<'_>> {
    let mut in_single = false;
    let mut in_double = false;
    for (index, ch) in content.char_indices() {
        match ch {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            ':' if !in_single && !in_double => {
                let after = &content[index + 1..];
                if after.is_empty() || after.starts_with(' ') {
                    return Some(SplitKey {
                        key: &content[..index],
                        rest: after,
                    });
                }
            }
            _ => {}
        }
    }
    None
}

/// One split mapping line: the key text and the text after the colon.
struct SplitKey<'a> {
    key: &'a str,
    rest: &'a str,
}

/// Parses one inline value: a scalar, a flow sequence or a flow mapping.
fn scalar_or_flow(text: &str, line: usize) -> Result<Yamlish, YamlishRefusal> {
    let trimmed = text.trim();
    if trimmed.starts_with('&') {
        return Err(YamlishRefusal {
            construct: "anchor",
            line,
            detail: trimmed.to_owned(),
        });
    }
    if trimmed.starts_with('*') {
        return Err(YamlishRefusal {
            construct: "alias",
            line,
            detail: trimmed.to_owned(),
        });
    }
    if trimmed.starts_with('!') {
        return Err(YamlishRefusal {
            construct: "tag",
            line,
            detail: trimmed.to_owned(),
        });
    }
    if trimmed.starts_with('|') || trimmed.starts_with('>') {
        return Err(YamlishRefusal {
            construct: "block scalar",
            line,
            detail: trimmed.to_owned(),
        });
    }
    if trimmed.starts_with('[') {
        return flow_seq(trimmed, line);
    }
    if trimmed.starts_with('{') {
        return flow_map(trimmed, line);
    }
    Ok(scalar(trimmed))
}

/// Parses a single-line flow sequence (`[a, "b c"]`); nested flow
/// containers refuse (the subset keeps one level).
fn flow_seq(text: &str, line: usize) -> Result<Yamlish, YamlishRefusal> {
    let inner = text
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .ok_or_else(|| YamlishRefusal {
            construct: "bad indentation",
            line,
            detail: format!("unterminated flow sequence {text}"),
        })?
        .trim();
    let mut items = Vec::new();
    if inner.is_empty() {
        return Ok(Yamlish::Seq(items));
    }
    for item in split_flow(inner, line, '[', ']')? {
        let trimmed = item.trim();
        if trimmed.starts_with('[') || trimmed.starts_with('{') {
            return Err(YamlishRefusal {
                construct: "flow nesting beyond one level",
                line,
                detail: trimmed.to_owned(),
            });
        }
        items.push(scalar(trimmed));
    }
    Ok(Yamlish::Seq(items))
}

/// Parses a single-line flow mapping (`{a: 1, b: "two"}`); nested flow
/// containers refuse.
fn flow_map(text: &str, line: usize) -> Result<Yamlish, YamlishRefusal> {
    let inner = text
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
        .ok_or_else(|| YamlishRefusal {
            construct: "bad indentation",
            line,
            detail: format!("unterminated flow mapping {text}"),
        })?
        .trim();
    let mut map = BTreeMap::new();
    if inner.is_empty() {
        return Ok(Yamlish::Map(map));
    }
    for entry in split_flow(inner, line, '{', '}')? {
        let trimmed = entry.trim();
        let Some((key, value)) = trimmed.split_once(':') else {
            return Err(YamlishRefusal {
                construct: "bad indentation",
                line,
                detail: format!("no `key:` separator in flow entry {trimmed}"),
            });
        };
        let value = value.trim();
        if value.starts_with('[') || value.starts_with('{') {
            return Err(YamlishRefusal {
                construct: "flow nesting beyond one level",
                line,
                detail: value.to_owned(),
            });
        }
        map.insert(unquote(key.trim()), scalar(value));
    }
    Ok(Yamlish::Map(map))
}

/// Splits one flow container's inner text on the commas that sit
/// outside quotes.
fn split_flow(
    inner: &str,
    line: usize,
    _open: char,
    _close: char,
) -> Result<Vec<String>, YamlishRefusal> {
    let mut items = Vec::new();
    let mut current = String::new();
    let mut in_single = false;
    let mut in_double = false;
    for ch in inner.chars() {
        match ch {
            '\'' if !in_double => {
                in_single = !in_single;
                current.push(ch);
            }
            '"' if !in_single => {
                in_double = !in_double;
                current.push(ch);
            }
            ',' if !in_single && !in_double => {
                items.push(std::mem::take(&mut current));
            }
            other => current.push(other),
        }
    }
    if in_single || in_double {
        return Err(YamlishRefusal {
            construct: "bad indentation",
            line,
            detail: "unterminated quote in a flow container".to_owned(),
        });
    }
    if !current.trim().is_empty() {
        items.push(current);
    }
    Ok(items)
}

/// One plain or quoted scalar: quotes strip, `true`/`false` become
/// booleans, everything else stays text.
fn scalar(text: &str) -> Yamlish {
    if text.len() >= 2
        && ((text.starts_with('"') && text.ends_with('"'))
            || (text.starts_with('\'') && text.ends_with('\'')))
    {
        return Yamlish::Str(unquote(text));
    }
    match text {
        "true" => Yamlish::Bool(true),
        "false" => Yamlish::Bool(false),
        other => Yamlish::Str(other.to_owned()),
    }
}

/// Strips one matched quoting pair; a lone quote rides verbatim (the
/// subset does not guess at escapes).
fn unquote(text: &str) -> String {
    if text.len() >= 2
        && ((text.starts_with('"') && text.ends_with('"'))
            || (text.starts_with('\'') && text.ends_with('\'')))
    {
        return text[1..text.len() - 1].to_owned();
    }
    text.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The documented shape parses: block mappings, nested maps,
    /// sequences and quoted scalars.
    #[test]
    fn the_documented_shape_parses() {
        let text = "name: Demo\nsettings:\n  base:\n    SWIFT_VERSION: \"5.9\"\ntargets:\n  Demo:\n    type: application\n    sources:\n      - App/Main.swift\n      - App/Other.swift\n";
        let parsed = parse(text).expect("the shape parses");
        let map = parsed.as_map().expect("a mapping");
        assert_eq!(
            map.get("name").and_then(Yamlish::as_str),
            Some("Demo".to_owned())
        );
        let targets = map
            .get("targets")
            .and_then(Yamlish::as_map)
            .expect("targets");
        let demo = targets.get("Demo").and_then(Yamlish::as_map).expect("Demo");
        assert_eq!(
            demo.get("type").and_then(Yamlish::as_str),
            Some("application".to_owned())
        );
        let sources = demo
            .get("sources")
            .and_then(Yamlish::as_seq)
            .expect("sources");
        assert_eq!(sources.len(), 2);
    }

    /// The refused constructs name themselves.
    #[test]
    fn refused_constructs_name_themselves() {
        for (text, construct) in [
            ("a: &anchor 1", "anchor"),
            ("a: *alias", "alias"),
            ("a: !!str 1", "tag"),
            ("a: |\n  block", "block scalar"),
            ("---\na: 1", "document separator"),
            ("\ta: 1", "tab indentation"),
        ] {
            let error = parse(text).expect_err(construct);
            assert_eq!(error.construct, construct, "{text}");
        }
    }

    /// Flow containers parse one level deep.
    #[test]
    fn flow_containers_parse_one_level() {
        let parsed = parse("options: {bundleIdPrefix: com.example}\nflags: [a, \"b c\"]\n")
            .expect("flow parses");
        let map = parsed.as_map().expect("a mapping");
        let options = map
            .get("options")
            .and_then(Yamlish::as_map)
            .expect("flow map");
        assert_eq!(
            options.get("bundleIdPrefix").and_then(Yamlish::as_str),
            Some("com.example".to_owned())
        );
        let flags = map
            .get("flags")
            .and_then(Yamlish::as_seq)
            .expect("flow seq");
        assert_eq!(flags.len(), 2);
    }

    /// Comments and blank lines ride nowhere.
    #[test]
    fn comments_and_blank_lines_ride_nowhere() {
        let parsed = parse("# leading\n\nname: Demo # trailing\n").expect("parses");
        let map = parsed.as_map().expect("a mapping");
        assert_eq!(
            map.get("name").and_then(Yamlish::as_str),
            Some("Demo".to_owned())
        );
    }
}
