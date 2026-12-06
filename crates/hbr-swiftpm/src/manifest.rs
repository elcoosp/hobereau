//! The declarative `Package.swift` subset parser (docs/ARCHITECTURE.md
//! §12, HM-08 A1).
//!
//! The subset: a leading `// swift-tools-version:` header, `import`
//! statements, and one `let package = Package(...)` call whose arguments
//! are `name`, `platforms`, `products`, `dependencies` and `targets`, with
//! the `.macOS(.v13)` platform cases, `.library/.executable` products,
//! `.package(url:|path:)` dependencies and `.target/.executableTarget/
//! .testTarget` targets (strings, `.target/.product/.byName` dependency
//! entries, string/`.process/.copy` resources). Everything else — control
//! flow, compiler directives, string interpolation, settings labels — is
//! reported as an [`UnsupportedReason`] so the caller falls back to
//! `dump-package` through the [`hbr_toolchain::ToolDriver`] seam.
//!
//! The parser is a pure function over text: it cannot spawn a subprocess,
//! which is the structural half of the A1 zero-subprocess guarantee.

use std::fmt;

/// Why a manifest is outside the declarative subset. Callers fall back to
/// `dump-package` through the `ToolDriver` seam when they see this.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnsupportedReason {
    /// What construct was found and why it is outside the subset.
    pub detail: String,
}

impl UnsupportedReason {
    fn new(detail: impl Into<String>) -> Self {
        UnsupportedReason {
            detail: detail.into(),
        }
    }
}

impl fmt::Display for UnsupportedReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "manifest is outside the declarative subset: {}",
            self.detail
        )
    }
}

/// A platform declaration (`.macOS(.v13)`): the model platform name and
/// the raw version token (`v13`, `v14_0`), converted to `min_os` at
/// lowering time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlatformDecl {
    /// The lowercase platform name (`"macos"`).
    pub name: String,
    /// The raw `SwiftPM` version token (`"v13"`, `"v14_0"`), if declared.
    pub version: Option<String>,
}

/// The product kind of a `.library` / `.executable` product declaration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProductKind {
    /// A library product, optionally declared dynamic.
    Library {
        /// `.library(type: .dynamic)`.
        dynamic: bool,
    },
    /// An executable product.
    Executable,
}

/// A product declaration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProductDecl {
    /// The product name.
    pub name: String,
    /// The product kind.
    pub kind: ProductKind,
    /// The target names the product bundles.
    pub targets: Vec<String>,
}

/// A `.package(...)` dependency declaration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DependencyDecl {
    /// An explicit `name:` override.
    pub name: Option<String>,
    /// The repository URL for remote dependencies.
    pub url: Option<String>,
    /// The local path for path dependencies (no pin required).
    pub path: Option<String>,
    /// The declared requirement, rendered for the journal (pins live in
    /// `Package.resolved`).
    pub requirement: Option<String>,
}

impl DependencyDecl {
    /// Whether the dependency is remote (URL-based) and thus needs a pin.
    #[must_use]
    pub const fn is_remote(&self) -> bool {
        self.url.is_some()
    }
}

/// The kind of a declared target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetKind {
    /// `.target` — a library target.
    Library {
        /// `.target` with `type: .dynamic`.
        dynamic: bool,
    },
    /// `.executableTarget`.
    Executable,
    /// `.testTarget`.
    Test,
}

/// One dependency entry of a target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TargetDependency {
    /// A bare string or `.byName(name:)`.
    ByName(String),
    /// `.target(name:)`.
    Target(String),
    /// `.product(name:, package:)`.
    Product {
        /// The product name in the other package.
        name: String,
        /// The package the product comes from.
        package: String,
    },
}

impl TargetDependency {
    /// The dependency name a lowered model edge carries.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            TargetDependency::Product { name, .. }
            | TargetDependency::ByName(name)
            | TargetDependency::Target(name) => name,
        }
    }
}

/// The rule attached to a resource declaration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourceRule {
    /// `.process(...)` (the default for bare strings).
    Process,
    /// `.copy(...)`.
    Copy,
}

/// A resource declaration on a target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceDecl {
    /// The resource path, relative to the target path.
    pub path: String,
    /// The declared rule.
    pub rule: ResourceRule,
}

/// A declared target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetDecl {
    /// The target name.
    pub name: String,
    /// The target kind.
    pub kind: TargetKind,
    /// The declared `path:` override; `SwiftPM` defaults apply otherwise.
    pub path: Option<String>,
    /// The dependency entries.
    pub dependencies: Vec<TargetDependency>,
    /// The resource declarations (A3: resource bundles lower into the
    /// model).
    pub resources: Vec<ResourceDecl>,
    /// The `exclude:` globs; preserved for the compile stage (HM-09),
    /// which materializes the file list from the target path.
    pub exclude: Vec<String>,
}

impl TargetDecl {
    /// Whether the target produces a runnable product.
    #[must_use]
    pub const fn is_executable(&self) -> bool {
        matches!(self.kind, TargetKind::Executable)
    }

    /// Whether the target is a test bundle.
    #[must_use]
    pub const fn is_test(&self) -> bool {
        matches!(self.kind, TargetKind::Test)
    }
}

/// The parsed declarative package manifest.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PackageManifest {
    /// The `swift-tools-version` header value, if present.
    pub tools_version: Option<String>,
    /// The package name.
    pub name: String,
    /// The declared platforms.
    pub platforms: Vec<PlatformDecl>,
    /// The declared products.
    pub products: Vec<ProductDecl>,
    /// The declared package dependencies.
    pub dependencies: Vec<DependencyDecl>,
    /// The declared targets.
    pub targets: Vec<TargetDecl>,
}

/// Words that make a manifest imperative (control flow and declarations).
const FORBIDDEN_WORDS: [&str; 15] = [
    "if",
    "for",
    "while",
    "switch",
    "guard",
    "do",
    "func",
    "var",
    "class",
    "struct",
    "enum",
    "extension",
    "return",
    "in",
    "defer",
];

/// Scans a string literal after the opening quote; `\(...)` interpolation
/// is the subset boundary the dump fallback exists for.
fn scan_string(
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
) -> Result<String, UnsupportedReason> {
    let mut value = String::new();
    loop {
        match chars.next() {
            Some('"') => return Ok(value),
            Some('\\') => match chars.next() {
                Some('"') => value.push('"'),
                Some('\\') => value.push('\\'),
                Some('n') => value.push('\n'),
                Some('t') => value.push('\t'),
                Some('r') => value.push('\r'),
                Some('(') => {
                    return Err(UnsupportedReason::new(
                        "string interpolation \\(...) is outside the subset",
                    ));
                }
                Some(other) => {
                    return Err(UnsupportedReason::new(format!(
                        "unsupported string escape \\{other}"
                    )));
                }
                None => Err(UnsupportedReason::new("unterminated string literal"))?,
            },
            Some(inner) => value.push(inner),
            None => {
                return Err(UnsupportedReason::new("unterminated string literal"));
            }
        }
    }
}

/// Scans a `//` or `/* */` comment after the leading slash.
fn scan_comment(
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
) -> Result<(), UnsupportedReason> {
    match chars.next() {
        Some('/') => {
            for inner in chars.by_ref() {
                if inner == '\n' {
                    break;
                }
            }
            Ok(())
        }
        Some('*') => loop {
            match chars.next() {
                Some('*') if chars.peek() == Some(&'/') => {
                    chars.next();
                    return Ok(());
                }
                Some(_) => {}
                None => return Err(UnsupportedReason::new("unterminated block comment")),
            }
        },
        _ => Err(UnsupportedReason::new(
            "a bare `/` outside a comment is outside the subset",
        )),
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Word(String),
    Str(String),
    Punct(char),
}

/// Reads the `swift-tools-version` header and tokenizes the rest.
fn tokenize(text: &str) -> Result<(Option<String>, Vec<Token>), UnsupportedReason> {
    let trimmed = text.trim_start();
    let Some(rest) = trimmed.strip_prefix("// swift-tools-version") else {
        return Err(UnsupportedReason::new(
            "the manifest must start with a `// swift-tools-version:` header",
        ));
    };
    let rest = rest.strip_prefix([':', ';']).ok_or_else(|| {
        UnsupportedReason::new("the tools-version header is missing its `:` separator")
    })?;
    let version: String = rest
        .chars()
        .take_while(|ch| ch.is_ascii_digit() || *ch == '.')
        .collect();
    if version.is_empty() {
        return Err(UnsupportedReason::new(
            "the tools-version header has no version number",
        ));
    }
    let body = &rest[rest.find('\n').unwrap_or(rest.len())..];

    let mut tokens = Vec::new();
    let mut chars = body.chars().peekable();
    while let Some(&ch) = chars.peek() {
        match ch {
            ch if ch.is_whitespace() => {
                chars.next();
            }
            '/' => {
                chars.next();
                scan_comment(&mut chars)?;
            }
            '"' => {
                chars.next();
                let value = scan_string(&mut chars)?;
                tokens.push(Token::Str(value));
            }
            '#' => {
                return Err(UnsupportedReason::new(
                    "compiler directives (#if os(...) and friends) make the manifest imperative",
                ));
            }
            '(' | ')' | '[' | ']' | '{' | '}' | ',' | ':' | '=' => {
                chars.next();
                tokens.push(Token::Punct(ch));
            }
            '.' => {
                chars.next();
                // A `.` before a word is part of an enum member; before
                // anything else it is outside the subset.
                let mut word = String::new();
                while let Some(&inner) = chars.peek() {
                    if inner.is_ascii_alphanumeric() || inner == '_' {
                        word.push(inner);
                        chars.next();
                    } else {
                        break;
                    }
                }
                if word.is_empty() {
                    return Err(UnsupportedReason::new("a bare `.` is outside the subset"));
                }
                tokens.push(Token::Word(format!(".{word}")));
            }
            ch if ch.is_ascii_alphanumeric() || ch == '_' => {
                let mut word = String::new();
                while let Some(&inner) = chars.peek() {
                    if inner.is_ascii_alphanumeric() || inner == '_' {
                        word.push(inner);
                        chars.next();
                    } else {
                        break;
                    }
                }
                if FORBIDDEN_WORDS.contains(&word.as_str()) {
                    return Err(UnsupportedReason::new(format!(
                        "the `{word}` statement makes the manifest imperative"
                    )));
                }
                tokens.push(Token::Word(word));
            }
            other => {
                return Err(UnsupportedReason::new(format!(
                    "the `{other}` character is outside the subset"
                )));
            }
        }
    }
    Ok((Some(version), tokens))
}

struct ArgParser {
    tokens: Vec<Token>,
    pos: usize,
}

fn unsupported(detail: impl Into<String>) -> UnsupportedReason {
    UnsupportedReason::new(detail)
}

impl ArgParser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.pos).cloned();
        if token.is_some() {
            self.pos += 1;
        }
        token
    }

    fn expect_punct(&mut self, ch: char, what: &str) -> Result<(), UnsupportedReason> {
        match self.next() {
            Some(Token::Punct(p)) if p == ch => Ok(()),
            other => Err(unsupported(format!(
                "expected {ch:?} {what}, found {other:?}"
            ))),
        }
    }

    fn expect_word(&mut self, what: &str) -> Result<String, UnsupportedReason> {
        match self.next() {
            Some(Token::Word(word)) => Ok(word),
            other => Err(unsupported(format!("expected {what}, found {other:?}"))),
        }
    }

    fn expect_str(&mut self, what: &str) -> Result<String, UnsupportedReason> {
        match self.next() {
            Some(Token::Str(value)) => Ok(value),
            other => Err(unsupported(format!("expected {what}, found {other:?}"))),
        }
    }

    /// Parses `[ value, value, ]` with optional trailing commas.
    fn parse_array<T>(
        &mut self,
        element: impl Fn(&mut Self) -> Result<T, UnsupportedReason>,
    ) -> Result<Vec<T>, UnsupportedReason> {
        self.expect_punct('[', "to open the array")?;
        let mut items = Vec::new();
        loop {
            match self.peek() {
                None => return Err(unsupported("unterminated array")),
                Some(Token::Punct(']')) => {
                    self.next();
                    return Ok(items);
                }
                Some(Token::Punct(',')) => {
                    self.next();
                }
                Some(_) => items.push(element(self)?),
            }
        }
    }

    /// Expects the single `name:` label used by `.target(name:)` and
    /// `.byName(name:)` entries.
    fn expect_label(&mut self, label: &str) -> Result<(), UnsupportedReason> {
        let word = self.expect_word(&format!("the `{label}:` label"))?;
        if word != label {
            return Err(unsupported(format!("expected `{label}:`, found `{word}`")));
        }
        self.expect_punct(':', &format!("after the `{label}` label"))
    }

    /// Parses a `.word` enum member (the leading dot is part of the token).
    fn expect_dot_word(&mut self, what: &str) -> Result<String, UnsupportedReason> {
        let word = self.expect_word(what)?;
        let stripped = word.strip_prefix('.').ok_or_else(|| {
            unsupported(format!("expected {what} as a `.member`, found {word:?}"))
        })?;
        Ok(stripped.to_owned())
    }
}

/// Parses a declarative `Package.swift` (the subset documented in the
/// module header). Pure text in, manifest or unsupported-reason out.
///
/// # Errors
///
/// [`UnsupportedReason`] when the manifest uses anything outside the
/// subset; callers fall back to `dump-package` through the `ToolDriver`
/// seam.
pub fn parse_manifest(text: &str) -> Result<PackageManifest, UnsupportedReason> {
    let (tools_version, tokens) = tokenize(text)?;
    let mut parser = ArgParser { tokens, pos: 0 };

    while matches!(parser.peek(), Some(Token::Word(word)) if word == "import") {
        parser.next();
        parser.expect_word("a module name after `import`")?;
    }

    expect_package_prelude(&mut parser)?;

    let mut manifest = PackageManifest {
        tools_version,
        ..PackageManifest::default()
    };
    loop {
        match parser.peek() {
            None => return Err(unsupported("unterminated Package(...) call")),
            Some(Token::Punct(')')) => {
                parser.next();
                break;
            }
            Some(Token::Punct(',')) => {
                parser.next();
            }
            Some(Token::Word(label)) => {
                let label = label.clone();
                parser.next();
                parser.expect_punct(':', &format!("after the `{label}` label"))?;
                parse_package_label(&mut parser, &label, &mut manifest)?;
            }
            Some(other) => {
                return Err(unsupported(format!(
                    "expected an argument label, found {other:?}"
                )));
            }
        }
    }
    if parser.pos != parser.tokens.len() {
        return Err(unsupported(
            "code after the Package(...) call is outside the subset",
        ));
    }
    Ok(manifest)
}

/// Consumes `import` statements and the `let package = Package(` prelude.
fn expect_package_prelude(parser: &mut ArgParser) -> Result<(), UnsupportedReason> {
    while matches!(parser.peek(), Some(Token::Word(word)) if word == "import") {
        parser.next();
        parser.expect_word("a module name after `import`")?;
    }
    for (expected, what) in [("let", "`let`"), ("package", "the `package` binding")] {
        let word = parser.expect_word("`let package = Package(...)`")?;
        if word != expected {
            return Err(unsupported(format!(
                "expected {what} in `let package = Package(...)`, found `{word}`"
            )));
        }
    }
    parser.expect_punct('=', "in `let package = Package(...)`")?;
    let word = parser.expect_word("`Package`")?;
    if word != "Package" {
        return Err(unsupported(format!("expected `Package`, found `{word}`")));
    }
    parser.expect_punct('(', "to open the Package arguments")
}

/// Dispatches one `Package(...)` argument label into the manifest.
fn parse_package_label(
    parser: &mut ArgParser,
    label: &str,
    manifest: &mut PackageManifest,
) -> Result<(), UnsupportedReason> {
    match label {
        "name" => manifest.name = parser.expect_str("the package name")?,
        "platforms" => {
            manifest.platforms = parser.parse_array(parse_platform)?;
        }
        "products" => {
            manifest.products = parser.parse_array(parse_product)?;
        }
        "dependencies" => {
            manifest.dependencies = parser.parse_array(parse_dependency)?;
        }
        "targets" => {
            manifest.targets = parser.parse_array(parse_target)?;
        }
        other => {
            return Err(unsupported(format!(
                "unsupported Package argument `{other}`"
            )));
        }
    }
    Ok(())
}

fn parse_platform(parser: &mut ArgParser) -> Result<PlatformDecl, UnsupportedReason> {
    let name = parser.expect_dot_word("a platform member")?.to_lowercase();
    if !matches!(
        name.as_str(),
        "macos" | "ios" | "tvos" | "watchos" | "visionos" | "linux"
    ) {
        return Err(unsupported(format!("unknown platform member {name:?}")));
    }
    let version = if matches!(parser.peek(), Some(Token::Punct('('))) {
        parser.next();
        let version = parser.expect_dot_word("a platform version token")?;
        parser.expect_punct(')', "after the platform version")?;
        Some(version)
    } else {
        None
    };
    Ok(PlatformDecl { name, version })
}

fn parse_product(parser: &mut ArgParser) -> Result<ProductDecl, UnsupportedReason> {
    let kind = parser.expect_dot_word("a product kind")?;
    parser.expect_punct('(', "after the product kind")?;
    let (mut decl_kind, mut name, mut targets) = match kind.as_str() {
        "library" => (ProductKind::Library { dynamic: false }, None, Vec::new()),
        "executable" => (ProductKind::Executable, None, Vec::new()),
        other => {
            return Err(unsupported(format!("unsupported product kind {other:?}")));
        }
    };
    loop {
        match parser.peek() {
            None => return Err(unsupported("unterminated product declaration")),
            Some(Token::Punct(')')) => {
                parser.next();
                break;
            }
            Some(Token::Punct(',')) => {
                parser.next();
            }
            Some(Token::Word(label)) => {
                let label = label.clone();
                parser.next();
                parser.expect_punct(':', "after the product label")?;
                match label.as_str() {
                    "name" => name = Some(parser.expect_str("the product name")?),
                    "targets" => {
                        targets =
                            parser.parse_array(|parser| parser.expect_str("a target name"))?;
                    }
                    "type" => {
                        let value = parser.expect_dot_word("a product type")?;
                        match value.as_str() {
                            "dynamic" => {
                                decl_kind = ProductKind::Library { dynamic: true };
                            }
                            "static" => {
                                decl_kind = ProductKind::Library { dynamic: false };
                            }
                            other => {
                                return Err(unsupported(format!("unknown product type {other:?}")));
                            }
                        }
                    }
                    other => {
                        return Err(unsupported(format!(
                            "unsupported product argument `{other}`"
                        )));
                    }
                }
            }
            Some(other) => {
                return Err(unsupported(format!(
                    "expected a product argument label, found {other:?}"
                )));
            }
        }
    }
    let name = name.ok_or_else(|| unsupported("a product declaration needs name:"))?;
    Ok(ProductDecl {
        name,
        kind: decl_kind,
        targets,
    })
}

fn parse_dependency(parser: &mut ArgParser) -> Result<DependencyDecl, UnsupportedReason> {
    let kind = parser.expect_dot_word("a dependency kind")?;
    if kind != "package" {
        return Err(unsupported(format!("unsupported dependency kind {kind:?}")));
    }
    parser.expect_punct('(', "after `.package`")?;
    let mut decl = DependencyDecl {
        name: None,
        url: None,
        path: None,
        requirement: None,
    };
    loop {
        match parser.peek() {
            None => return Err(unsupported("unterminated .package declaration")),
            Some(Token::Punct(')')) => {
                parser.next();
                break;
            }
            Some(Token::Punct(',')) => {
                parser.next();
            }
            Some(Token::Word(word)) => {
                let word = word.clone();
                parser.next();
                if let Some(member) = word.strip_prefix('.') {
                    // Positional requirement members: `.upToNextMajor(from: "1.0")`.
                    match member {
                        "upToNextMajor" | "upToNextMinor" | "exact" | "range" => {
                            parser.expect_punct('(', &format!("after `.{member}`"))?;
                            let label = parser.expect_word("the `from` label")?;
                            if label != "from" && label != "lowerBound" {
                                return Err(unsupported(format!(
                                    "unsupported requirement label `{label}`"
                                )));
                            }
                            parser.expect_punct(':', "after the requirement label")?;
                            decl.requirement = Some(parser.expect_str("the requirement version")?);
                            parser.expect_punct(')', "after the requirement")?;
                        }
                        other => {
                            return Err(unsupported(format!(
                                "unsupported requirement member `.{other}`"
                            )));
                        }
                    }
                    continue;
                }
                parser.expect_punct(':', &format!("after the `{word}` label"))?;
                match word.as_str() {
                    "name" => decl.name = Some(parser.expect_str("the dependency name")?),
                    "url" => decl.url = Some(parser.expect_str("the dependency URL")?),
                    "path" => decl.path = Some(parser.expect_str("the dependency path")?),
                    "from" | "exact" | "revision" | "branch" => {
                        decl.requirement = Some(parser.expect_str("the requirement value")?);
                    }
                    other => {
                        return Err(unsupported(format!(
                            "unsupported dependency argument `{other}`"
                        )));
                    }
                }
            }
            Some(other) => {
                return Err(unsupported(format!(
                    "expected a dependency argument, found {other:?}"
                )));
            }
        }
    }
    if decl.url.is_none() && decl.path.is_none() {
        return Err(unsupported(
            "a .package declaration needs either url: or path:",
        ));
    }
    Ok(decl)
}

fn parse_target(parser: &mut ArgParser) -> Result<TargetDecl, UnsupportedReason> {
    let kind = parser.expect_dot_word("a target kind")?;
    let decl_kind = match kind.as_str() {
        "target" => TargetKind::Library { dynamic: false },
        "executableTarget" => TargetKind::Executable,
        "testTarget" => TargetKind::Test,
        other => {
            return Err(unsupported(format!("unsupported target kind {other:?}")));
        }
    };
    parser.expect_punct('(', "after the target kind")?;
    let mut name = None;
    let mut path = None;
    let mut dependencies = Vec::new();
    let mut resources = Vec::new();
    let mut exclude = Vec::new();
    loop {
        match parser.peek() {
            None => return Err(unsupported("unterminated target declaration")),
            Some(Token::Punct(')')) => {
                parser.next();
                break;
            }
            Some(Token::Punct(',')) => {
                parser.next();
            }
            Some(Token::Word(label)) => {
                let label = label.clone();
                parser.next();
                parser.expect_punct(':', &format!("after the `{label}` label"))?;
                match label.as_str() {
                    "name" => name = Some(parser.expect_str("the target name")?),
                    "path" => path = Some(parser.expect_str("the target path")?),
                    "dependencies" => {
                        dependencies = parser.parse_array(parse_target_dependency)?;
                    }
                    "resources" => {
                        resources = parser.parse_array(parse_resource)?;
                    }
                    "exclude" => {
                        exclude =
                            parser.parse_array(|parser| parser.expect_str("an excluded path"))?;
                    }
                    other => {
                        return Err(unsupported(format!(
                            "unsupported target argument `{other}`"
                        )));
                    }
                }
            }
            Some(other) => {
                return Err(unsupported(format!(
                    "expected a target argument label, found {other:?}"
                )));
            }
        }
    }
    let name = name.ok_or_else(|| unsupported("a target declaration needs name:"))?;
    Ok(TargetDecl {
        name,
        kind: decl_kind,
        path,
        dependencies,
        resources,
        exclude,
    })
}

fn parse_target_dependency(parser: &mut ArgParser) -> Result<TargetDependency, UnsupportedReason> {
    match parser.next() {
        Some(Token::Str(value)) => Ok(TargetDependency::ByName(value)),
        Some(Token::Word(word)) => {
            let member = word.strip_prefix('.').ok_or_else(|| {
                unsupported(format!(
                    "a dependency entry is a string or a `.member`, found {word:?}"
                ))
            })?;
            parser.expect_punct('(', &format!("after `.{member}`"))?;
            let dependency = match member {
                "target" => {
                    parser.expect_label("name")?;
                    let name = parser.expect_str("the target name")?;
                    parser.expect_punct(')', "after the target name")?;
                    TargetDependency::Target(name)
                }
                "byName" => {
                    parser.expect_label("name")?;
                    let name = parser.expect_str("the name")?;
                    parser.expect_punct(')', "after the name")?;
                    TargetDependency::ByName(name)
                }
                "product" => {
                    let mut name = None;
                    let mut package = None;
                    loop {
                        match parser.peek() {
                            None => {
                                return Err(unsupported("unterminated .product"));
                            }
                            Some(Token::Punct(')')) => {
                                parser.next();
                                break;
                            }
                            Some(Token::Punct(',')) => {
                                parser.next();
                            }
                            Some(Token::Word(label)) => {
                                let label = label.clone();
                                parser.next();
                                parser.expect_punct(':', "after the label")?;
                                match label.as_str() {
                                    "name" => {
                                        name = Some(parser.expect_str("the product name")?);
                                    }
                                    "package" => {
                                        package = Some(parser.expect_str("the package name")?);
                                    }
                                    other => {
                                        return Err(unsupported(format!(
                                            "unsupported .product argument `{other}`"
                                        )));
                                    }
                                }
                            }
                            Some(other) => {
                                return Err(unsupported(format!(
                                    "expected a .product label, found {other:?}"
                                )));
                            }
                        }
                    }
                    let name = name.ok_or_else(|| unsupported(".product needs name:"))?;
                    let package = package.ok_or_else(|| unsupported(".product needs package:"))?;
                    TargetDependency::Product { name, package }
                }
                other => {
                    return Err(unsupported(format!(
                        "unsupported dependency member `.{other}`"
                    )));
                }
            };
            Ok(dependency)
        }
        other => Err(unsupported(format!(
            "a dependency entry is a string or a `.member`, found {other:?}"
        ))),
    }
}

fn parse_resource(parser: &mut ArgParser) -> Result<ResourceDecl, UnsupportedReason> {
    match parser.next() {
        Some(Token::Str(path)) => Ok(ResourceDecl {
            path,
            rule: ResourceRule::Process,
        }),
        Some(Token::Word(word)) => {
            let member = word.strip_prefix('.').ok_or_else(|| {
                unsupported(format!(
                    "a resource entry is a string or a `.member`, found {word:?}"
                ))
            })?;
            parser.expect_punct('(', &format!("after `.{member}`"))?;
            let path = parser.expect_str("the resource path")?;
            parser.expect_punct(')', "after the resource path")?;
            let rule = match member {
                "process" => ResourceRule::Process,
                "copy" => ResourceRule::Copy,
                other => {
                    return Err(unsupported(format!("unsupported resource rule `.{other}`")));
                }
            };
            Ok(ResourceDecl { path, rule })
        }
        other => Err(unsupported(format!(
            "a resource entry is a string or a `.member`, found {other:?}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_version_accepts_both_separators() {
        let (version, tokens) =
            tokenize("// swift-tools-version;5.7\nimport PackageDescription\n").expect("parses");
        assert_eq!(version.as_deref(), Some("5.7"));
        assert_eq!(
            tokens,
            vec![
                Token::Word("import".to_owned()),
                Token::Word("PackageDescription".to_owned())
            ]
        );
        assert!(
            tokenize("let package = Package(name: \"X\")").is_err(),
            "no header"
        );
    }
}
