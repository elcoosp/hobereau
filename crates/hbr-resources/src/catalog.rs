//! The `.xcstrings` string-catalog compiler (HM-72 scope: ".xcstrings
//! string catalogs to per-locale .strings/.stringsdict with state and
//! variation handling").
//!
//! Documented native semantics (the deterministic subset of Xcode's):
//! - `sourceLanguage` names the development language; `version` must be
//!   `"1.0"`; unknown top-level or per-string keys refuse (fail closed).
//! - A `stringUnit` state of `translated` or `needs_review` compiles;
//!   `new` (no translation yet) omits the key for that locale. Unknown
//!   states refuse.
//! - A plural `variations.plural` compiles into the locale's
//!   `.stringsdict` as the `NSStringPluralRuleType` entry (categories
//!   `zero/one/two/few/many/other`); the format-value type derives from
//!   the first `%` specifier in the category values.
//! - A device `variations.device` compiles as the classic `key~device`
//!   suffix entries (`iphone/ipad/mac/tv/watch`); a device entry may
//!   carry its own nested plural table, which compiles into the
//!   `.stringsdict` under the `key~device` name. A top-level plural next
//!   to device variations stays the bare-key fallback.
//! - `shouldTranslate: false` compiles the key into the development
//!   language's table only.
//! - A locale with no compiled entries emits no file at all.
//! - The development-language audit (A3) runs before anything is
//!   written: every key another locale carries but the development
//!   table lacks is listed in one diagnostic.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value as Json;

use crate::error::{ResourceError, ResourceResult};
use crate::plist::write_binary_plist;
use crate::strings::PLURAL_CATEGORIES;
use crate::value::PlistValue;

/// The catalog engine's version: rides the action state key, so a
/// compiler change recompiles every catalog-derived output.
pub const CATALOG_ENGINE_VERSION: &str = "1";

/// The accepted stringUnit states (exact spellings).
const STATES: [&str; 3] = ["new", "translated", "needs_review"];

/// The catalog input size ceiling: an input past it refuses typed before
/// the JSON parser scans it (HM-118 A2).
const MAX_CATALOG_BYTES: usize = 16 * 1024 * 1024;

/// The accepted Apple device modifiers for `variations.device` (the
/// classic `key~device` scheme).
const DEVICES: [&str; 5] = ["iphone", "ipad", "mac", "tv", "watch"];

/// The options of a catalog compile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogCompileOptions {
    /// Whether the development language's own table compiles (default:
    /// yes — the runtime fallback reads it).
    pub include_source_language: bool,
}

impl Default for CatalogCompileOptions {
    fn default() -> Self {
        Self {
            include_source_language: true,
        }
    }
}

/// One catalog compile: the locales that produced files (sorted) and the
/// files as `(relative path, bytes)` pairs (sorted by path).
#[derive(Clone, Debug, PartialEq)]
pub struct CatalogOutput {
    /// The locales that produced at least one file, sorted.
    pub locales: Vec<String>,
    /// The compiled files, relative to the catalog's directory, sorted.
    pub files: Vec<(String, Vec<u8>)>,
}

/// Compiles an `.xcstrings` catalog into per-locale `.strings` /
/// `.stringsdict` outputs (A1). The paths mirror the catalog's own name:
/// `Resources/Catalog.xcstrings` compiles into
/// `Resources/<locale>.lproj/Catalog.strings|stringsdict`.
///
/// # Errors
///
/// [`ResourceError::CatalogInvalid`] on a structural refusal;
/// [`ResourceError::CatalogLocalizationInvalid`] on a malformed
/// localization; [`ResourceError::DeviceVariationUnknown`] on an unknown
/// device modifier; [`ResourceError::DevelopmentRegionStringsMissing`]
/// (A3) when the development table lacks keys other locales carry.
pub fn compile_catalog(
    source: &str,
    path: &Path,
    options: &CatalogCompileOptions,
) -> ResourceResult<CatalogOutput> {
    if source.len() > MAX_CATALOG_BYTES {
        return Err(ResourceError::CatalogInvalid {
            path: path.display().to_string(),
            detail: format!(
                "the catalog is {} bytes over the {MAX_CATALOG_BYTES}-byte parse limit",
                source.len() - MAX_CATALOG_BYTES
            ),
        });
    }
    let catalog = parse_catalog(source)?;
    let path_text = path.display().to_string();
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or_else(|| ResourceError::CatalogInvalid {
            path: path_text.clone(),
            detail: "the catalog file name is not UTF-8".to_owned(),
        })?
        .to_owned();
    let development = catalog.source_language.clone();

    // Per-locale tables: strings (simple + device-suffixed entries) and
    // stringsdict (plural entries), keyed by the compiled key.
    let mut strings_tables: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut stringsdict_tables: BTreeMap<String, BTreeMap<String, PlistValue>> = BTreeMap::new();
    for (key, entry) in &catalog.strings {
        for (locale, localization) in &entry.localizations {
            let is_source = locale == &development;
            if !entry.should_translate && !is_source {
                continue;
            }
            if is_source && !options.include_source_language {
                continue;
            }
            compile_localization(
                key,
                locale,
                localization,
                &path_text,
                &mut strings_tables,
                &mut stringsdict_tables,
            )?;
        }
    }

    // A3: the development language's table must carry every key another
    // locale compiled.
    audit_development_table(&development, &strings_tables, &stringsdict_tables)?;

    // Emit the files, relative to the catalog's directory:
    // <locale>.lproj/<stem>.strings|stringsdict, sorted.
    let mut locales = std::collections::BTreeSet::new();
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    for (locale, table) in &strings_tables {
        if table.is_empty() {
            continue;
        }
        locales.insert(locale.clone());
        let dictionary = table
            .iter()
            .map(|(key, value)| (key.clone(), PlistValue::String(value.clone())))
            .collect();
        files.push((
            format!("{locale}.lproj/{stem}.strings"),
            write_binary_plist(&PlistValue::Dictionary(dictionary))?,
        ));
    }
    for (locale, table) in &stringsdict_tables {
        if table.is_empty() {
            continue;
        }
        locales.insert(locale.clone());
        files.push((
            format!("{locale}.lproj/{stem}.stringsdict"),
            write_binary_plist(&PlistValue::Dictionary(table.clone()))?,
        ));
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(CatalogOutput {
        locales: locales.into_iter().collect(),
        files,
    })
}

/// The parsed catalog: the development language and the per-string
/// entries.
struct Catalog {
    /// The development language code.
    source_language: String,
    /// The per-key entries in catalog (JSON) order.
    strings: Vec<(String, StringEntry)>,
}

/// One per-string catalog entry.
struct StringEntry {
    /// Whether the string participates in translation (default true).
    should_translate: bool,
    /// The localizations by locale code.
    localizations: BTreeMap<String, Localization>,
}

/// One localization: a string unit or a variations object.
struct Localization {
    /// The simple string unit, when present.
    string_unit: Option<StringUnit>,
    /// The plural categories (string units by category).
    plural: Option<BTreeMap<String, StringUnit>>,
    /// The device variations (per device: a unit or a nested plural).
    device: Option<BTreeMap<String, DeviceVariant>>,
}

/// A device variation's inner shape.
enum DeviceVariant {
    /// A device-specific simple value.
    Simple(StringUnit),
    /// A device-specific plural table.
    Plural(BTreeMap<String, StringUnit>),
}

/// One `stringUnit`: the state and the value.
struct StringUnit {
    /// The state (`new`, `translated`, `needs_review`).
    state: String,
    /// The value.
    value: String,
}

/// Parses the catalog JSON into the typed shape, failing closed on
/// unknown top-level keys, wrong versions and malformed entries.
fn parse_catalog(source: &str) -> ResourceResult<Catalog> {
    let path_hint = "the catalog JSON";
    let json: Json =
        serde_json::from_str(source).map_err(|error| ResourceError::CatalogInvalid {
            path: path_hint.to_owned(),
            detail: format!("the JSON is malformed: {error}"),
        })?;
    let Json::Object(top) = json else {
        return Err(catalog_invalid(
            path_hint,
            "the top level is not a JSON object",
        ));
    };
    let mut source_language = None;
    let mut strings = None;
    let mut version = None;
    for (key, value) in top {
        match key.as_str() {
            "sourceLanguage" => {
                source_language = Some(expect_string(value, "sourceLanguage")?);
            }
            "version" => {
                version = Some(expect_string(value, "version")?);
            }
            "strings" => {
                strings = Some(value);
            }
            other => {
                return Err(catalog_invalid(
                    path_hint,
                    &format!("unknown top-level key {other:?}"),
                ));
            }
        }
    }
    let source_language = source_language
        .filter(|lang| !lang.is_empty())
        .ok_or_else(|| catalog_invalid(path_hint, "sourceLanguage is missing or empty"))?;
    let version = version
        .as_deref()
        .ok_or_else(|| catalog_invalid(path_hint, "version is missing"))?;
    if version != "1.0" {
        return Err(catalog_invalid(
            path_hint,
            &format!("the version {version:?} is not \"1.0\""),
        ));
    }
    let Json::Object(strings) =
        strings.ok_or_else(|| catalog_invalid(path_hint, "strings is missing or not an object"))?
    else {
        return Err(catalog_invalid(path_hint, "strings is not an object"));
    };
    let mut entries = Vec::new();
    for (key, value) in strings {
        entries.push((key, parse_string_entry(value)?));
    }
    Ok(Catalog {
        source_language,
        strings: entries,
    })
}

/// The generic catalog-shape refusal.
fn catalog_invalid(_hint: &str, detail: &str) -> ResourceError {
    ResourceError::CatalogInvalid {
        path: "the catalog JSON".to_owned(),
        detail: detail.to_owned(),
    }
}

/// Expects a non-empty JSON string.
fn expect_string(value: Json, what: &str) -> ResourceResult<String> {
    match value {
        Json::String(text) if !text.is_empty() => Ok(text),
        Json::String(_) => Err(catalog_invalid(
            "the catalog JSON",
            &format!("{what} is empty"),
        )),
        _ => Err(catalog_invalid(
            "the catalog JSON",
            &format!("{what} is not a string"),
        )),
    }
}

/// Parses one per-string entry.
fn parse_string_entry(value: Json) -> ResourceResult<StringEntry> {
    let Json::Object(object) = value else {
        return Err(catalog_invalid(
            "the catalog JSON",
            "a strings entry is not an object",
        ));
    };
    let mut entry = StringEntry {
        should_translate: true,
        localizations: BTreeMap::new(),
    };
    for (key, value) in object {
        match key.as_str() {
            "comment" | "extractionState" => {
                // Recorded, not interpreted: the native compiler's output
                // never depends on the comment or the extraction state.
                let _ = value;
            }
            "shouldTranslate" => {
                entry.should_translate = value.as_bool().ok_or_else(|| {
                    catalog_invalid("the catalog JSON", "shouldTranslate is not a boolean")
                })?;
            }
            "localizations" => {
                let Json::Object(localizations) = value else {
                    return Err(catalog_invalid(
                        "the catalog JSON",
                        "localizations is not an object",
                    ));
                };
                for (locale, localization) in localizations {
                    entry.localizations.insert(
                        locale.clone(),
                        parse_localization(localization, &key, &locale)?,
                    );
                }
            }
            other => {
                return Err(catalog_invalid(
                    "the catalog JSON",
                    &format!("unknown key {other:?} in a strings entry"),
                ));
            }
        }
    }
    Ok(entry)
}

/// Parses one localization; `key`/`locale` position the typed refusals
/// (`HBR-1308`) the compile loop would otherwise lose.
fn parse_localization(value: Json, key: &str, locale: &str) -> ResourceResult<Localization> {
    let Json::Object(object) = value else {
        return Err(localization_invalid(
            key,
            locale,
            "the localization is not an object",
        ));
    };
    let mut localization = Localization {
        string_unit: None,
        plural: None,
        device: None,
    };
    let mut string_unit_seen = false;
    for (name, value) in object {
        match name.as_str() {
            "stringUnit" => {
                string_unit_seen = true;
                localization.string_unit = Some(parse_string_unit(value, key, locale)?);
            }
            "variations" => {
                let Json::Object(variations) = value else {
                    return Err(localization_invalid(
                        key,
                        locale,
                        "the variations object is missing",
                    ));
                };
                for (kind, inner) in variations {
                    match kind.as_str() {
                        "plural" => {
                            localization.plural = Some(parse_plural(inner, key, locale)?);
                        }
                        "device" => {
                            localization.device = Some(parse_device(inner, key, locale)?);
                        }
                        other => {
                            return Err(localization_invalid(
                                key,
                                locale,
                                &format!("unknown variation kind {other:?}"),
                            ));
                        }
                    }
                }
            }
            other => {
                return Err(localization_invalid(
                    key,
                    locale,
                    &format!("unknown key {other:?} in a localization"),
                ));
            }
        }
    }
    if string_unit_seen && (localization.plural.is_some() || localization.device.is_some()) {
        return Err(localization_invalid(
            key,
            locale,
            "the localization carries both a stringUnit and variations",
        ));
    }
    Ok(localization)
}

/// The localization-shaped refusal (`HBR-1308`).
fn localization_invalid(key: &str, locale: &str, detail: &str) -> ResourceError {
    ResourceError::CatalogLocalizationInvalid {
        path: "the catalog JSON".to_owned(),
        locale: locale.to_owned(),
        key: key.to_owned(),
        detail: detail.to_owned(),
    }
}

/// Parses one `stringUnit`.
fn parse_string_unit(value: Json, key: &str, locale: &str) -> ResourceResult<StringUnit> {
    let Json::Object(object) = value else {
        return Err(localization_invalid(
            key,
            locale,
            "the stringUnit is not an object",
        ));
    };
    let mut state = None;
    let mut unit_value = None;
    for (name, value) in object {
        match name.as_str() {
            "state" => {
                state = Some(expect_string(value, "state")?);
            }
            "value" => {
                unit_value = Some(expect_string(value, "value")?);
            }
            other => {
                return Err(localization_invalid(
                    key,
                    locale,
                    &format!("unknown key {other:?} in a stringUnit"),
                ));
            }
        }
    }
    let state = state
        .ok_or_else(|| localization_invalid(key, locale, "the stringUnit state is missing"))?;
    if !STATES.contains(&state.as_str()) {
        return Err(localization_invalid(
            key,
            locale,
            &format!("the state {state:?} is not one of new, translated, needs_review"),
        ));
    }
    let value = unit_value
        .ok_or_else(|| localization_invalid(key, locale, "the stringUnit value is missing"))?;
    Ok(StringUnit { state, value })
}

/// Parses a plural table.
fn parse_plural(
    value: Json,
    key: &str,
    locale: &str,
) -> ResourceResult<BTreeMap<String, StringUnit>> {
    let Json::Object(categories) = value else {
        return Err(localization_invalid(
            key,
            locale,
            "the plural table is not an object",
        ));
    };
    let mut table = BTreeMap::new();
    for (category, unit) in categories {
        if !PLURAL_CATEGORIES.contains(&category.as_str()) {
            return Err(localization_invalid(
                key,
                locale,
                &format!("the plural category {category:?} is not a CLDR category"),
            ));
        }
        // The real format wraps each category's unit: the category value
        // is a localization carrying one `stringUnit`.
        let unwrapped = match &unit {
            Json::Object(inner) if inner.contains_key("stringUnit") => inner["stringUnit"].clone(),
            other => other.clone(),
        };
        table.insert(category, parse_string_unit(unwrapped, key, locale)?);
    }
    if table.is_empty() {
        return Err(localization_invalid(
            key,
            locale,
            "the plural table carries no category",
        ));
    }
    Ok(table)
}

/// Parses a device-variation table.
fn parse_device(
    value: Json,
    key: &str,
    locale: &str,
) -> ResourceResult<BTreeMap<String, DeviceVariant>> {
    let Json::Object(devices) = value else {
        return Err(localization_invalid(
            key,
            locale,
            "the device table is not an object",
        ));
    };
    let mut table = BTreeMap::new();
    for (device, inner) in devices {
        if !DEVICES.contains(&device.as_str()) {
            return Err(ResourceError::DeviceVariationUnknown {
                path: "the catalog JSON".to_owned(),
                device,
            });
        }
        let Json::Object(inner) = inner else {
            return Err(localization_invalid(
                key,
                locale,
                "a device variation is not an object",
            ));
        };
        let variant = if let Some(unit) = inner.get("stringUnit") {
            DeviceVariant::Simple(parse_string_unit(unit.clone(), key, locale)?)
        } else if let Some(plural) = inner.get("plural") {
            DeviceVariant::Plural(parse_plural(plural.clone(), key, locale)?)
        } else {
            return Err(localization_invalid(
                key,
                locale,
                "a device variation carries neither a stringUnit nor a plural table",
            ));
        };
        table.insert(device, variant);
    }
    Ok(table)
}

/// Compiles one localization into the locale's tables.
fn compile_localization(
    key: &str,
    locale: &str,
    localization: &Localization,
    path: &str,
    strings_tables: &mut BTreeMap<String, BTreeMap<String, String>>,
    stringsdict_tables: &mut BTreeMap<String, BTreeMap<String, PlistValue>>,
) -> ResourceResult<()> {
    let localization_invalid = |detail: String| ResourceError::CatalogLocalizationInvalid {
        path: path.to_owned(),
        locale: locale.to_owned(),
        key: key.to_owned(),
        detail,
    };
    let is_translated =
        |unit: &StringUnit| matches!(unit.state.as_str(), "translated" | "needs_review");
    let strings = strings_tables.entry(locale.to_owned()).or_default();
    let stringsdict = stringsdict_tables.entry(locale.to_owned()).or_default();
    if let Some(unit) = &localization.string_unit {
        if is_translated(unit) {
            strings.insert(key.to_owned(), unit.value.clone());
        }
        return Ok(());
    }
    // Plural fallback: the bare key carries the localized-format entry;
    // device variations override per device with the `key~device` name.
    let mut plural_categories: Option<&BTreeMap<String, StringUnit>> = localization.plural.as_ref();
    if let Some(devices) = &localization.device {
        for (device, variant) in devices {
            let suffixed = format!("{key}~{device}");
            match variant {
                DeviceVariant::Simple(unit) => {
                    if is_translated(unit) {
                        strings.insert(suffixed, unit.value.clone());
                    }
                }
                DeviceVariant::Plural(categories) => {
                    let entry = plural_entry(key, &suffixed, categories, &localization_invalid)?;
                    stringsdict.insert(suffixed, entry);
                }
            }
        }
    }
    if let Some(categories) = plural_categories.take() {
        let entry = plural_entry(key, key, categories, &localization_invalid)?;
        stringsdict.insert(key.to_owned(), entry);
    }
    Ok(())
}

/// Builds one `NSStringPluralRuleType` stringsdict entry: the localized
/// format key refers to the variable table that carries the categories.
fn plural_entry(
    key: &str,
    entry_name: &str,
    categories: &BTreeMap<String, StringUnit>,
    refuse: &dyn Fn(String) -> ResourceError,
) -> ResourceResult<PlistValue> {
    // The value-type specifier derives from the first `%` format in the
    // category values (`%lld item` → `lld`); a plural without one
    // refuses — the runtime needs the type to format the argument.
    let mut value_type = None;
    for unit in categories.values() {
        if let Some(spec) = format_specifier(&unit.value) {
            value_type = Some(spec);
            break;
        }
    }
    let Some(value_type) = value_type else {
        return Err(refuse(String::from(
            "the plural categories carry no % format specifier to derive the \
             NSStringFormatValueTypeKey from",
        )));
    };
    let mut table = BTreeMap::new();
    table.insert(
        "NSStringFormatSpecTypeKey".to_owned(),
        PlistValue::String("NSStringPluralRuleType".to_owned()),
    );
    table.insert(
        "NSStringFormatValueTypeKey".to_owned(),
        PlistValue::String(value_type),
    );
    for (category, unit) in categories {
        table.insert(category.clone(), PlistValue::String(unit.value.clone()));
    }
    let mut entry = BTreeMap::new();
    entry.insert(
        "NSStringLocalizedFormatKey".to_owned(),
        PlistValue::String(format!("%#@{key}@")),
    );
    entry.insert(entry_name.to_owned(), PlistValue::Dictionary(table));
    Ok(PlistValue::Dictionary(entry))
}

/// Extracts the format specifier's type portion (`%lld` → `lld`, `%@` →
/// `@`, `%.2f` → `.2f`): the flags, width and precision, then the length
/// modifiers, then the one conversion character.
fn format_specifier(value: &str) -> Option<String> {
    let percent = value.find('%')?;
    let rest = &value[percent + 1..];
    let mut end = rest
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '$' | '#' | '-' | '+' | ' ')))
        .or(Some(rest.len()))?;
    // Length modifiers, then exactly one conversion character.
    while end < rest.len()
        && matches!(
            rest.as_bytes()[end],
            b'l' | b'h' | b'z' | b'j' | b't' | b'L' | b'q'
        )
    {
        end += 1;
    }
    if end < rest.len() && rest.as_bytes()[end].is_ascii_alphabetic()
        || rest.as_bytes().get(end) == Some(&b'@')
    {
        end += 1;
    }
    if end == 0 {
        return None;
    }
    Some(rest[..end].to_owned())
}

/// The A3 audit over the compiled tables: every key another locale
/// carries but the development table lacks is one diagnostic, sorted.
fn audit_development_table(
    development: &str,
    strings_tables: &BTreeMap<String, BTreeMap<String, String>>,
    stringsdict_tables: &BTreeMap<String, BTreeMap<String, PlistValue>>,
) -> ResourceResult<()> {
    let mut missing = std::collections::BTreeSet::new();
    let mut union = std::collections::BTreeSet::new();
    for (locale, table) in strings_tables {
        for key in table.keys() {
            if locale != development {
                union.insert(key.clone());
            }
        }
    }
    for (locale, table) in stringsdict_tables {
        for key in table.keys() {
            if locale != development {
                union.insert(key.clone());
            }
        }
    }
    let mut development_keys: std::collections::BTreeSet<String> = strings_tables
        .get(development)
        .map(|table| {
            table
                .keys()
                .cloned()
                .collect::<std::collections::BTreeSet<String>>()
        })
        .unwrap_or_default();
    if let Some(table) = stringsdict_tables.get(development) {
        development_keys.extend(table.keys().cloned());
    }
    for key in &union {
        if !development_keys.contains(key) {
            missing.insert(key.clone());
        }
    }
    if missing.is_empty() {
        return Ok(());
    }
    Err(ResourceError::DevelopmentRegionStringsMissing {
        development_region: development.to_owned(),
        missing_keys: missing.into_iter().collect(),
    })
}
