//! The `.lproj` layer (HM-72 scope: ".lproj and development region
//! inference"): the deterministic development-region inference over a
//! resource set and the development-table audit (A3: "Missing
//! development-region strings yield a diagnostic listing every missing
//! key").
//!
//! Inference rule (documented, deterministic):
//! 1. String catalogs are authoritative: the development region is the
//!    catalogs' `sourceLanguage` — every catalog must agree, a conflict
//!    yields `None` (the caller declares it explicitly instead of the
//!    compiler guessing).
//! 2. Without catalogs, exactly one non-`Base` `.lproj` directory infers
//!    its locale; `Base.lproj` is a layout marker, not a language.

use std::collections::BTreeMap;
use std::path::Path;

use crate::error::{ResourceError, ResourceResult};
use crate::strings::parse_strings;

/// Infers the development region of a resource set.
///
/// `catalog_source_languages` carries every `.xcstrings` catalog's
/// `sourceLanguage` (empty when no catalog exists); `lproj_locales`
/// carries every `.lproj` directory's locale (`"Base"` included).
///
/// # Errors
///
/// Never fails: ambiguity is reported as `None`, not as an error, so a
/// caller can declare the region explicitly instead of the compiler
/// guessing.
#[must_use]
pub fn infer_development_region(
    catalog_source_languages: &[&str],
    lproj_locales: &[&str],
) -> Option<String> {
    if !catalog_source_languages.is_empty() {
        let first = catalog_source_languages[0];
        if catalog_source_languages.iter().all(|lang| lang == &first) {
            return Some(first.to_owned());
        }
        return None;
    }
    let mut non_base = lproj_locales
        .iter()
        .filter(|locale| locale != &&"Base")
        .collect::<Vec<_>>();
    non_base.sort_unstable();
    non_base.dedup();
    if non_base.len() == 1 {
        return Some((*non_base[0]).to_owned());
    }
    None
}

/// Audits the development region's `.strings` table against every other
/// locale's table (A3): one diagnostic listing every key the other
/// locales carry but the development table lacks, sorted.
///
/// The tables are `(locale, old-style .strings source)` pairs; each
/// source parses through the real `.strings` reader, so a syntax error
/// in any table surfaces as [`ResourceError::StringsInvalid`].
///
/// # Errors
///
/// [`ResourceError::StringsInvalid`] when a source fails to parse;
/// [`ResourceError::DevelopmentRegionStringsMissing`] (A3) when the
/// development table is missing keys.
pub fn audit_development_region(
    development_region: &str,
    tables: &[(&str, &str)],
) -> ResourceResult<()> {
    let mut parsed: BTreeMap<&str, std::collections::BTreeSet<String>> = BTreeMap::new();
    for (locale, source) in tables {
        let pairs = parse_strings(source, Path::new(locale))?;
        let keys = parsed.entry(locale).or_default();
        keys.extend(pairs.into_iter().map(|(key, _)| key));
    }
    let mut missing = std::collections::BTreeSet::new();
    let mut union = std::collections::BTreeSet::new();
    for (locale, keys) in &parsed {
        if *locale != development_region {
            union.extend(keys.iter().cloned());
        }
    }
    let development_keys = parsed.get(development_region).cloned().unwrap_or_default();
    for key in &union {
        if !development_keys.contains(key) {
            missing.insert(key.clone());
        }
    }
    if missing.is_empty() {
        return Ok(());
    }
    Err(ResourceError::DevelopmentRegionStringsMissing {
        development_region: development_region.to_owned(),
        missing_keys: missing.into_iter().collect(),
    })
}
