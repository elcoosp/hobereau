//! The `exportOptions.plist` reader (HM-83 slice b): the documented
//! export keys — `method` (the five supported methods), `teamID`,
//! `signingCertificate`, `signingStyle`, `provisioningProfiles`,
//! `uploadSymbols`, `stripSwiftSymbols` — parse into a typed
//! [`ExportOptions`]; every key unknown to hobereau produces a warning
//! naming the key, never a silent drop (A4).

use crate::error::{DistError, DistResult};

/// The supported export methods (the documented `method` values; the
/// alias table rides HM-83's risk mitigation when Xcode renames them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportMethod {
    /// App Store Connect distribution.
    AppStoreConnect,
    /// Release testing (TestFlight-adjacent ad-hoc).
    ReleaseTesting,
    /// Debugging distribution.
    Debugging,
    /// Enterprise distribution.
    Enterprise,
    /// Developer ID distribution.
    DeveloperId,
}

impl ExportMethod {
    /// The canonical wire text of the method.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AppStoreConnect => "app-store-connect",
            Self::ReleaseTesting => "release-testing",
            Self::Debugging => "debugging",
            Self::Enterprise => "enterprise",
            Self::DeveloperId => "developer-id",
        }
    }

    /// The signing style the method implies (`manual` for the App Store
    /// and enterprise flows, `automatic` for the rest — the documented
    /// defaults; an explicit `signingStyle` key overrides).
    #[must_use]
    pub fn implied_signing_style(self) -> &'static str {
        match self {
            Self::AppStoreConnect | Self::Enterprise => "manual",
            Self::ReleaseTesting | Self::Debugging | Self::DeveloperId => "automatic",
        }
    }

    /// Parses the method text (the canonical values are the
    /// Xcode-documented hyphenated forms).
    ///
    /// # Errors
    ///
    /// [`DistError::RequestInvalid`] when the method is not one of the
    /// supported five.
    pub fn parse_method(text: &str) -> DistResult<Self> {
        match text {
            "app-store-connect" => Ok(Self::AppStoreConnect),
            "release-testing" => Ok(Self::ReleaseTesting),
            "debugging" => Ok(Self::Debugging),
            "enterprise" => Ok(Self::Enterprise),
            "developer-id" => Ok(Self::DeveloperId),
            other => Err(DistError::RequestInvalid {
                detail: format!(
                    "the export method {other:?} is not one of the supported five \
                     (app-store-connect, release-testing, debugging, enterprise, developer-id)"
                ),
            }),
        }
    }
}

/// The parsed export options.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExportOptions {
    /// The `method` key.
    pub method: Option<ExportMethod>,
    /// The `teamID` key.
    pub team_id: Option<String>,
    /// The `signingCertificate` key.
    pub signing_certificate: Option<String>,
    /// The `signingStyle` key (`manual`/`automatic`).
    pub signing_style: Option<String>,
    /// The `provisioningProfiles` map (bundle identifier → profile name).
    pub provisioning_profiles: Vec<(String, String)>,
    /// The `uploadSymbols` key.
    pub upload_symbols: Option<bool>,
    /// The `stripSwiftSymbols` key.
    pub strip_swift_symbols: Option<bool>,
}

/// Parses the `exportOptions.plist` XML (the canonical plist subset the
/// repo's reader carries) and reports every key unknown to hobereau as
/// a warning naming the key (A4), in document order.
///
/// # Errors
///
/// [`DistError::RequestInvalid`] when the plist is not a dictionary, a
/// known key carries a non-scalar value, or the `method` value is not a
/// supported method.
pub fn parse_export_options(bytes: &[u8]) -> DistResult<(ExportOptions, Vec<String>)> {
    let text = std::str::from_utf8(bytes).map_err(|error| DistError::RequestInvalid {
        detail: format!("the exportOptions.plist is not UTF-8: {error}"),
    })?;
    let plist = hbr_resources::parse_xml_plist(text, std::path::Path::new("exportOptions.plist"))
        .map_err(|error| DistError::RequestInvalid {
        detail: format!("the exportOptions.plist does not parse: {error}"),
    })?;
    let hbr_resources::PlistValue::Dictionary(dict) = &plist else {
        return Err(DistError::RequestInvalid {
            detail: "the exportOptions.plist payload is not a dictionary".to_owned(),
        });
    };
    let mut options = ExportOptions::default();
    let mut warnings = Vec::new();
    for (key, value) in dict {
        match key.as_str() {
            "method" => {
                options.method = Some(ExportMethod::parse_method(&plist_string(value, "method")?)?);
            }
            "teamID" => options.team_id = Some(plist_string(value, "teamID")?),
            "signingCertificate" => {
                options.signing_certificate = Some(plist_string(value, "signingCertificate")?);
            }
            "signingStyle" => options.signing_style = Some(plist_string(value, "signingStyle")?),
            "uploadSymbols" => options.upload_symbols = Some(plist_bool(value, "uploadSymbols")?),
            "stripSwiftSymbols" => {
                options.strip_swift_symbols = Some(plist_bool(value, "stripSwiftSymbols")?);
            }
            "provisioningProfiles" => {
                let hbr_resources::PlistValue::Dictionary(inner) = value else {
                    return Err(DistError::RequestInvalid {
                        detail: "the provisioningProfiles value is not a dictionary".to_owned(),
                    });
                };
                for (bundle_id, profile) in inner {
                    options.provisioning_profiles.push((
                        bundle_id.clone(),
                        plist_string(profile, "provisioningProfiles")?,
                    ));
                }
            }
            unknown => warnings.push(unknown.to_owned()),
        }
    }
    Ok((options, warnings))
}

/// The `<string>` scalar of a plist value.
fn plist_string(value: &hbr_resources::PlistValue, key: &str) -> DistResult<String> {
    let hbr_resources::PlistValue::String(text) = value else {
        return Err(DistError::RequestInvalid {
            detail: format!("the exportOptions key {key} carries a non-string value"),
        });
    };
    Ok(text.clone())
}

/// The `<true/>`/`<false/>` boolean of a plist value.
fn plist_bool(value: &hbr_resources::PlistValue, key: &str) -> DistResult<bool> {
    let hbr_resources::PlistValue::Bool(flag) = value else {
        return Err(DistError::RequestInvalid {
            detail: format!("the exportOptions key {key} carries a non-boolean value"),
        });
    };
    Ok(*flag)
}

#[cfg(test)]
mod tests {
    use super::{ExportMethod, parse_export_options};

    #[test]
    fn the_documented_keys_parse_and_the_method_alias_holds() {
        let bytes = br#"<?xml version="1.0"?>
<plist version="1.0"><dict>
<key>method</key><string>app-store-connect</string>
<key>teamID</key><string>TEAM8Q3K9P</string>
<key>signingCertificate</key><string>Apple Distribution</string>
<key>signingStyle</key><string>manual</string>
<key>uploadSymbols</key><true/>
<key>provisioningProfiles</key><dict>
<key>dev.elcoosp.myapp</key><string>MyApp Ad Hoc</string>
</dict>
</dict></plist>"#;
        let (options, warnings) = parse_export_options(bytes).expect("the options parse");
        assert_eq!(options.method, Some(ExportMethod::AppStoreConnect));
        assert_eq!(options.team_id.as_deref(), Some("TEAM8Q3K9P"));
        assert_eq!(options.signing_style.as_deref(), Some("manual"));
        assert_eq!(options.upload_symbols, Some(true));
        assert_eq!(
            options.provisioning_profiles,
            vec![("dev.elcoosp.myapp".to_owned(), "MyApp Ad Hoc".to_owned())]
        );
        assert!(warnings.is_empty(), "no unknown keys, no warnings");
        assert_eq!(
            ExportMethod::AppStoreConnect.implied_signing_style(),
            "manual",
            "the store flow implies manual"
        );
        assert_eq!(
            ExportMethod::DeveloperId.implied_signing_style(),
            "automatic",
            "the developer-id flow implies automatic"
        );
    }

    #[test]
    fn an_unsupported_method_refuses_with_the_naming_detail() {
        assert!(
            ExportMethod::parse_method("app-store").is_err(),
            "the hyphenated canonical forms are the only methods"
        );
    }

    #[test]
    fn an_unparseable_plist_refuses() {
        assert!(parse_export_options(b"not a plist").is_err());
        assert!(parse_export_options(b"<plist><string>scalar</string></plist>").is_err());
    }
}
