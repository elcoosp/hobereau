//! Test selection (HM-91 A3): `-only-testing`/`-skip-testing` map to the
//! xctestrun document's `OnlyTestIdentifiers`/`SkipTestIdentifiers`
//! keys — the man page's identifier forms
//! `Test-Class-Name[/Test-Method-Name]`. The mapping is the contract:
//! the delegation reads the keys (the generated document carries them),
//! and the argv spelling is the equivalent `-only-testing:`/
//! `-skip-testing:` line the xcodebuild lane also accepts. One
//! identifier in both lists is contradictory and refuses typed
//! (`HBR-1709`) before any run.

use crate::error::{TestError, TestResult};
use crate::xctestrun::XctestrunTarget;

/// A test selection: the identifiers to include and to exclude.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    /// The identifiers to include (`OnlyTestIdentifiers`); empty means
    /// everything runs.
    pub only: Vec<String>,
    /// The identifiers to exclude (`SkipTestIdentifiers`).
    pub skip: Vec<String>,
}

impl Selection {
    /// Builds a selection from the CLI's `-only-testing`/`-skip-testing`
    /// values, refusing the contradictory form (one identifier in both
    /// lists) typed before any run is planned.
    ///
    /// # Errors
    ///
    /// [`TestError::SelectionConflict`] when an identifier appears in
    /// both lists.
    pub fn from_cli(only: &[String], skip: &[String]) -> TestResult<Self> {
        let selection = Self {
            only: only.to_vec(),
            skip: skip.to_vec(),
        };
        selection.validate()?;
        Ok(selection)
    }

    /// Validates the selection: no identifier in both lists.
    ///
    /// # Errors
    ///
    /// [`TestError::SelectionConflict`] naming the identifier.
    pub fn validate(&self) -> TestResult<()> {
        for identifier in &self.only {
            if self.skip.contains(identifier) {
                return Err(TestError::SelectionConflict {
                    detail: format!("{identifier} appears in both the only-list and the skip-list"),
                });
            }
        }
        Ok(())
    }

    /// Whether the selection selects nothing (no only- and no
    /// skip-entries): the document carries no selection keys then.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.only.is_empty() && self.skip.is_empty()
    }
}

/// Applies the selection to an xctestrun target: the identifiers land
/// in the target's `OnlyTestIdentifiers`/`SkipTestIdentifiers` keys —
/// deduplicated and sorted, so the generated document is deterministic
/// for a given selection.
///
/// # Errors
///
/// [`TestError::SelectionConflict`] when the selection is
/// contradictory.
pub fn apply_selection(target: &mut XctestrunTarget, selection: &Selection) -> TestResult<()> {
    selection.validate()?;
    let normalize = |values: &[String]| -> Vec<String> {
        let mut normalized: Vec<String> = values.to_vec();
        normalized.sort();
        normalized.dedup();
        normalized
    };
    target.only_test_identifiers = normalize(&selection.only);
    target.skip_test_identifiers = normalize(&selection.skip);
    Ok(())
}

/// The selection's argv spelling for the xcodebuild lane: the
/// `-only-testing:`/`-skip-testing:` elements, each scoped to the
/// target's `BlueprintName` (`Target/Class[/method]` is the argv
/// identifier form xcodebuild documents; the man page's per-target keys
/// stay the primary mapping — the argv form is what the delegation
/// passes when the caller prefers command-line selection).
#[must_use]
pub fn selection_argv(selection: &Selection, blueprint_name: &str) -> Vec<String> {
    let mut argv = Vec::new();
    for identifier in &selection.only {
        argv.push(format!("-only-testing:{blueprint_name}/{identifier}"));
    }
    for identifier in &selection.skip {
        argv.push(format!("-skip-testing:{blueprint_name}/{identifier}"));
    }
    argv
}
