//! The `TestFlight` distribution planner (HM-87): group assignment (A4 —
//! idempotent by construction, the write plan diffs the target groups
//! against the ones the build already carries), the what-to-test text
//! (the documented `whatsNew` attribute of the `betaBuildLocalizations`
//! resource) and the export-compliance answer (the documented
//! `usesNonExemptEncryption` build attribute). Every write rides the
//! HM-81 [`WriteMode`] posture: dry-run by default, the write refuses
//! with `HBR-1503` and the `plan_*` preview is byte-identical to what
//! `--allow-writes` emits (A1).
//!
//! Plan pins, quoted verbatim from `milestones/HM-87.md`:
//!
//! > **A1** "Uploads are dry-run by default and require --allow-writes."
//!
//! > **A4** "`TestFlight` group assignment is idempotent (a second run
//! > makes no write calls)."
//!
//! The idempotency shape: the caller reads the build's current group
//! linkages (`GET /v1/builds/{id}/relationships/betaGroups`), hands
//! them to [`TestFlightClient::plan_assign_groups`], and the plan
//! carries exactly the missing groups' linkage writes
//! ([`BuildBetaGroupsLinkagesRequest`](https://developer.apple.com/documentation/appstoreconnectapi/buildbetagroupslinkagesrequest):
//! "A request body you use to add or remove beta groups from a build").
//! A second run against the now-current set plans zero requests — no
//! write call reaches the transport at all.

use crate::auth::AscAuth;
use crate::client::AscRequest;
use crate::client::{AscMethod, WriteMode};
use crate::error::{DistError, DistResult};

/// The `TestFlight` distribution planner: the same ASC auth and write
/// posture as the upload backend (HM-81's [`WriteMode`]).
pub struct TestFlightClient {
    auth: AscAuth,
    write_mode: WriteMode,
}

impl TestFlightClient {
    /// Builds the planner in the default dry-run posture (A1).
    #[must_use]
    pub fn new(auth: AscAuth) -> Self {
        Self {
            auth,
            write_mode: WriteMode::default(),
        }
    }

    /// Builds the planner with an explicit write posture
    /// ([`WriteMode::AllowWrites`] is what the `--allow-writes` flag
    /// maps to).
    #[must_use]
    pub fn with_write_mode(auth: AscAuth, write_mode: WriteMode) -> Self {
        Self { auth, write_mode }
    }

    /// The planner's write posture.
    #[must_use]
    pub fn write_mode(&self) -> WriteMode {
        self.write_mode
    }

    /// Plans the beta-group assignments (A4): for every target group
    /// the build does not already carry, one relationships POST; for a
    /// target set the build already carries, an empty plan — a second
    /// run makes no write calls.
    ///
    /// # Errors
    ///
    /// [`DistError::RequestInvalid`] when the build id or a group id is
    /// empty; [`DistError::JwtSignFailed`] when the token build fails.
    pub fn plan_assign_groups(
        &self,
        now: u64,
        build_id: &str,
        current: &[String],
        target: &[String],
    ) -> DistResult<Vec<AscRequest>> {
        if build_id.is_empty() {
            return Err(DistError::RequestInvalid {
                detail: "the build id must name the build the groups hang under".to_owned(),
            });
        }
        if target.iter().any(String::is_empty) {
            return Err(DistError::RequestInvalid {
                detail: "every target beta group id must be non-empty".to_owned(),
            });
        }
        let missing: Vec<&String> = target
            .iter()
            .filter(|group| !current.contains(group))
            .collect();
        missing
            .iter()
            .map(|group| {
                let body = serde_json::json!({
                    "data": [
                        { "type": "betaGroups", "id": (*group).clone() },
                    ],
                });
                Ok(AscRequest {
                    method: AscMethod::Post,
                    path: format!("/v1/builds/{build_id}/relationships/betaGroups"),
                    query: Vec::new(),
                    bearer_jwt: self.auth.bearer_token(now)?,
                    body: Some(body.to_string()),
                })
            })
            .collect()
    }

    /// Emits the beta-group assignments (A4/A1): in the default dry-run
    /// posture the write refuses with `HBR-1503` when any group is
    /// missing (the caller previews via
    /// [`TestFlightClient::plan_assign_groups`]); with
    /// `--allow-writes` the emitted requests are byte-identical to the
    /// preview. An already-idempotent run (nothing missing) emits
    /// nothing in either posture.
    ///
    /// # Errors
    ///
    /// [`DistError::WritesBlocked`] when the planner runs dry-run and a
    /// group is missing; [`DistError::RequestInvalid`] /
    /// [`DistError::JwtSignFailed`] as for the preview.
    pub fn assign_groups(
        &self,
        now: u64,
        build_id: &str,
        current: &[String],
        target: &[String],
    ) -> DistResult<Vec<AscRequest>> {
        let plan = self.plan_assign_groups(now, build_id, current, target)?;
        if plan.is_empty() {
            return Ok(plan);
        }
        if self.write_mode == WriteMode::DryRun {
            return Err(DistError::WritesBlocked {
                op: format!(
                    "POST /v1/builds/{build_id}/relationships/betaGroups (assign beta groups)"
                ),
            });
        }
        Ok(plan)
    }

    /// Plans the what-to-test write: the documented `whatsNew`
    /// attribute of the `betaBuildLocalizations` resource ("The
    /// localized 'What's New' text shown to `TestFlight` testers in a
    /// specific language for a build"), created for `locale` against
    /// the build.
    ///
    /// # Errors
    ///
    /// [`DistError::RequestInvalid`] when the build id, the locale or
    /// the text is empty; [`DistError::JwtSignFailed`] when the token
    /// build fails.
    pub fn plan_whats_new(
        &self,
        now: u64,
        build_id: &str,
        locale: &str,
        whats_new: &str,
    ) -> DistResult<AscRequest> {
        validate_testflight_args(build_id, locale, whats_new)?;
        let body = serde_json::json!({
            "data": {
                "type": "betaBuildLocalizations",
                "attributes": {
                    "locale": locale,
                    "whatsNew": whats_new,
                },
                "relationships": {
                    "build": {
                        "data": { "type": "builds", "id": build_id },
                    },
                },
            },
        });
        Ok(AscRequest {
            method: AscMethod::Post,
            path: format!("/v1/builds/{build_id}/betaBuildLocalizations"),
            query: Vec::new(),
            bearer_jwt: self.auth.bearer_token(now)?,
            body: Some(body.to_string()),
        })
    }

    /// Emits the what-to-test write (A1's posture on the `TestFlight`
    /// surface).
    ///
    /// # Errors
    ///
    /// [`DistError::WritesBlocked`] when the planner runs dry-run;
    /// [`DistError::RequestInvalid`] / [`DistError::JwtSignFailed`] as
    /// for the preview.
    pub fn whats_new(
        &self,
        now: u64,
        build_id: &str,
        locale: &str,
        whats_new: &str,
    ) -> DistResult<AscRequest> {
        if self.write_mode == WriteMode::DryRun {
            return Err(DistError::WritesBlocked {
                op: format!("POST /v1/builds/{build_id}/betaBuildLocalizations (what to test)"),
            });
        }
        self.plan_whats_new(now, build_id, locale, whats_new)
    }

    /// Plans the export-compliance answer: the documented
    /// `usesNonExemptEncryption` attribute of the build resource
    /// (whether the build uses non-exempt encryption).
    ///
    /// # Errors
    ///
    /// [`DistError::RequestInvalid`] when the build id is empty;
    /// [`DistError::JwtSignFailed`] when the token build fails.
    pub fn plan_export_compliance(
        &self,
        now: u64,
        build_id: &str,
        uses_non_exempt_encryption: bool,
    ) -> DistResult<AscRequest> {
        if build_id.is_empty() {
            return Err(DistError::RequestInvalid {
                detail: "the build id must name the build the compliance answer patches".to_owned(),
            });
        }
        let body = serde_json::json!({
            "data": {
                "type": "builds",
                "id": build_id,
                "attributes": {
                    "usesNonExemptEncryption": uses_non_exempt_encryption,
                },
            },
        });
        Ok(AscRequest {
            method: AscMethod::Patch,
            path: format!("/v1/builds/{build_id}"),
            query: Vec::new(),
            bearer_jwt: self.auth.bearer_token(now)?,
            body: Some(body.to_string()),
        })
    }

    /// Emits the export-compliance write (A1's posture on the
    /// `TestFlight` surface).
    ///
    /// # Errors
    ///
    /// [`DistError::WritesBlocked`] when the planner runs dry-run;
    /// [`DistError::RequestInvalid`] / [`DistError::JwtSignFailed`] as
    /// for the preview.
    pub fn export_compliance(
        &self,
        now: u64,
        build_id: &str,
        uses_non_exempt_encryption: bool,
    ) -> DistResult<AscRequest> {
        if self.write_mode == WriteMode::DryRun {
            return Err(DistError::WritesBlocked {
                op: format!("PATCH /v1/builds/{build_id} (export compliance)"),
            });
        }
        self.plan_export_compliance(now, build_id, uses_non_exempt_encryption)
    }
}

/// The shared `TestFlight` argument validation: the build id and the
/// locale are non-empty; the what-to-test text is non-empty.
fn validate_testflight_args(build_id: &str, locale: &str, whats_new: &str) -> DistResult<()> {
    if build_id.is_empty() {
        return Err(DistError::RequestInvalid {
            detail: "the build id must name the build the localization hangs under".to_owned(),
        });
    }
    if locale.is_empty() {
        return Err(DistError::RequestInvalid {
            detail: "the locale must name the localization's language (en-US, de-DE, ...)"
                .to_owned(),
        });
    }
    if whats_new.is_empty() {
        return Err(DistError::RequestInvalid {
            detail: "the what-to-test text must be non-empty: testers read it on the \
                     TestFlight page"
                .to_owned(),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::TestFlightClient;
    use crate::auth::AscAuth;
    use crate::client::WriteMode;
    use crate::error::DistError;
    use hbr_model::Secret;

    #[test]
    fn the_testflight_validation_refuses_the_documented_violations() {
        let demo_key = Secret::new(vec![0x42; 32]);
        let auth =
            AscAuth::from_raw_scalar("KEY", "00000000-0000-0000-0000-000000000000", &demo_key)
                .expect("the scalar builds");
        let client = TestFlightClient::with_write_mode(auth, WriteMode::AllowWrites);
        assert!(matches!(
            client.plan_assign_groups(0, "", &[], &["g".to_owned()]),
            Err(DistError::RequestInvalid { .. })
        ));
        assert!(matches!(
            client.plan_assign_groups(0, "b", &[], &[String::new()]),
            Err(DistError::RequestInvalid { .. })
        ));
        assert!(matches!(
            client.plan_whats_new(0, "b", "", "text"),
            Err(DistError::RequestInvalid { .. })
        ));
        assert!(matches!(
            client.plan_whats_new(0, "b", "en-US", ""),
            Err(DistError::RequestInvalid { .. })
        ));
        assert!(matches!(
            client.plan_export_compliance(0, "", false),
            Err(DistError::RequestInvalid { .. })
        ));
    }
}
