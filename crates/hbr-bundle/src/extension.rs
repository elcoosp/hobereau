//! The extension product policy (HM-68): the extension-point catalog (the
//! risk mitigation: "Extension point catalog grows yearly — data file
//! plus canary"), the `NSExtension` Info.plist dict each point
//! synthesizes, the application-extension-safe link policy per extension
//! kind and the bundle-identifier prefix rule the embedded bundles
//! validate against.
//!
//! The catalog is data: every row carries the `NSExtensionPointIdentifier`
//! spelling and the linker entry point the kind's binary model needs (the
//! `SwiftUI` `@main` model links the default `_main` entry; the
//! `NSExtension` principal-class model links `_NSExtensionMain`). An
//! identifier outside the catalog fails closed with the canary diagnostic
//! (`HBR-0821`) — never a guessed point — and the catalog extends
//! append-only through a docs milestone when a new Apple point arrives.
//! The `-application_extension` flag spelling is ld64's (the same source
//! the typed [`crate::BundleError`] link tables cite); the T3 corpus
//! cross-checks the real linker's acceptance.

use std::collections::BTreeMap;

use crate::error::{BundleError, BundleResult};
use crate::plist::PlistEntry;

/// One extension point of the catalog: the `NSExtensionPointIdentifier`
/// and the linker entry point the kind's binary links with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExtensionPoint {
    /// The `NSExtension` point identifier (`com.apple.widgetkit-extension`).
    pub identifier: &'static str,
    /// The entry point symbol the extension binary links (`_main`).
    pub entry_point: &'static str,
    /// Whether the entry point needs the explicit `-e` element (`false`
    /// for the default `_main` entry, `true` for `_NSExtensionMain`).
    pub explicit_entry: bool,
}

/// The catalog (append-only; never renumber or drop a row — the canary
/// keeps unknown points refusing, so consumers cannot silently rely on a
/// guessed point).
pub const CATALOG: &[ExtensionPoint] = &[
    ExtensionPoint {
        identifier: "com.apple.widgetkit-extension",
        entry_point: "_main",
        explicit_entry: false,
    },
    ExtensionPoint {
        identifier: "com.apple.intents-service",
        entry_point: "_NSExtensionMain",
        explicit_entry: true,
    },
    ExtensionPoint {
        identifier: "com.apple.usernotifications.service",
        entry_point: "_NSExtensionMain",
        explicit_entry: true,
    },
];

/// Resolves one catalog row by `NSExtensionPointIdentifier`.
///
/// # Errors
///
/// [`BundleError::ExtensionPointUnknown`] (`HBR-0821`) for an identifier
/// outside the catalog — the canary convention, never a guess.
pub fn extension_point(identifier: &str) -> BundleResult<&'static ExtensionPoint> {
    CATALOG
        .iter()
        .find(|point| point.identifier == identifier)
        .ok_or_else(|| BundleError::ExtensionPointUnknown {
            detail: format!(
                "{identifier:?} is not in the extension-point catalog; the catalog extends \
                 append-only through a docs milestone"
            ),
        })
}

/// The link policy of one extension kind (A3): the canonical ld64 argv
/// elements the extension binary's link request carries in its
/// per-platform policy channel, plus the entry point the kind links.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtensionLinkPolicy {
    /// The canonical ld64 argv elements: always `-application_extension`
    /// (the application-extension-safe flag), plus `-e <symbol>` when the
    /// kind's entry point is not the default `_main`.
    pub flags: Vec<String>,
    /// The entry point symbol the binary links (`_main`,
    /// `_NSExtensionMain`).
    pub entry_point: &'static str,
}

/// Consults the link policy for one catalog row (A3: "application-
/// extension-safe flags and entry point per extension kind").
#[must_use]
pub fn extension_link_policy(point: &ExtensionPoint) -> ExtensionLinkPolicy {
    let mut flags = vec!["-application_extension".to_owned()];
    if point.explicit_entry {
        flags.push("-e".to_owned());
        flags.push(point.entry_point.to_owned());
    }
    ExtensionLinkPolicy {
        flags,
        entry_point: point.entry_point,
    }
}

/// The `NSExtension` Info.plist entries one point synthesizes: the
/// `NSExtension` dict carrying the `NSExtensionPointIdentifier`. The
/// caller rides additional attributes (`NSExtensionAttributes`,
/// principal classes) through the merge's `INFOPLIST_FILE` tier.
#[must_use]
pub fn nsextension_entries(point: &ExtensionPoint) -> BTreeMap<String, PlistEntry> {
    BTreeMap::from([(
        "NSExtension".to_owned(),
        PlistEntry::Dictionary(BTreeMap::from([(
            "NSExtensionPointIdentifier".to_owned(),
            PlistEntry::String(point.identifier.to_owned()),
        )])),
    )])
}

/// The bundle-identifier prefix rule (A2): an embedded bundle's
/// identifier must be the host's plus a dot-separated suffix
/// (`dev.elcoosp.hello` embeds `dev.elcoosp.hello.widget`). A missing
/// identifier on either side fails closed — the rule cannot be validated.
///
/// # Errors
///
/// [`BundleError::IdentifierPrefixInvalid`] (`HBR-0822`) when either
/// identifier is absent or the embedded one is not prefixed by the
/// host's.
pub fn validate_identifier_prefix(
    host_id: Option<&str>,
    embedded_id: Option<&str>,
) -> BundleResult<()> {
    let Some(host_id) = host_id else {
        return Err(BundleError::IdentifierPrefixInvalid {
            detail: "the host carries no CFBundleIdentifier; the prefix rule cannot be \
                     validated"
                .to_owned(),
        });
    };
    let Some(embedded_id) = embedded_id else {
        return Err(BundleError::IdentifierPrefixInvalid {
            detail: "the embedded bundle carries no CFBundleIdentifier; the prefix rule \
                     cannot be validated"
                .to_owned(),
        });
    };
    let prefix = format!("{host_id}.");
    if embedded_id.starts_with(&prefix) && embedded_id.len() > prefix.len() {
        return Ok(());
    }
    Err(BundleError::IdentifierPrefixInvalid {
        detail: format!(
            "the embedded identifier {embedded_id:?} is not prefixed by the host's \
             {host_id:?}"
        ),
    })
}

/// Reads the `CFBundleIdentifier` string entry out of a plist entry map.
pub(crate) fn bundle_identifier_of(entries: &BTreeMap<String, PlistEntry>) -> Option<&str> {
    match entries.get("CFBundleIdentifier") {
        Some(PlistEntry::String(identifier)) => Some(identifier.as_str()),
        _ => None,
    }
}

/// Whether the plan carries any embed of its own (embeds never nest).
pub(crate) fn carries_embeds(plan: &crate::plan::BundlePlan) -> bool {
    plan.companion.is_some()
        || !plan.extensions.is_empty()
        || plan.app_clip.is_some()
        || !plan.xpc_services.is_empty()
}

/// Re-validates every embed of a plan (the [`BundlePlan::validate`]
/// re-check, so a hand-built plan cannot bypass the builders): the
/// extension, App Clip and XPC service shapes plus the identifier prefix
/// rule, recursively.
///
/// # Errors
///
/// [`BundleError::ExtensionInvalid`], [`BundleError::AppClipInvalid`],
/// [`BundleError::XpcServiceInvalid`] or
/// [`BundleError::IdentifierPrefixInvalid`] for the first refused embed.
pub(crate) fn validate_embeds(plan: &crate::plan::BundlePlan) -> BundleResult<()> {
    let host_id = bundle_identifier_of(plan.info_plist.entries());
    for extension in &plan.extensions {
        validate_extension_embed(plan.product, &plan.platform, extension)?;
        validate_identifier_prefix(
            host_id,
            bundle_identifier_of(extension.info_plist.entries()),
        )?;
        validate_embeds(extension)?;
    }
    if let Some(clip) = &plan.app_clip {
        validate_app_clip_embed(plan.product, &plan.platform, clip)?;
        validate_identifier_prefix(host_id, bundle_identifier_of(clip.info_plist.entries()))?;
        validate_embeds(clip)?;
    }
    for service in &plan.xpc_services {
        validate_xpc_service_embed(plan.product, &plan.platform, service)?;
        validate_embeds(service)?;
    }
    Ok(())
}

/// Validates one `.appex` extension embed (HM-68): an application host on
/// the same platform, an `AppExtension`-shaped embed carrying no embeds
/// of its own.
///
/// # Errors
///
/// [`BundleError::ExtensionInvalid`] (`HBR-0820`) for every refused shape.
pub(crate) fn validate_extension_embed(
    host_product: hbr_model::Product,
    host_platform: &str,
    extension: &crate::plan::BundlePlan,
) -> BundleResult<()> {
    let refuse = |detail| BundleError::ExtensionInvalid { detail };
    if host_product != hbr_model::Product::Application {
        return Err(refuse(format!(
            "the host product is {host_product}; extensions embed into applications"
        )));
    }
    if extension.product != hbr_model::Product::AppExtension {
        let product = extension.product;
        return Err(refuse(format!(
            "the embed product is {product}; an extension embed is an AppExtension"
        )));
    }
    if extension.platform != host_platform {
        return Err(refuse(format!(
            "the extension platform is {:?}; the host platform is {host_platform:?} — an \
             extension embeds on its host's platform",
            extension.platform
        )));
    }
    if carries_embeds(extension) {
        return Err(refuse(
            "the extension carries embeds of its own; embeds do not nest".to_owned(),
        ));
    }
    Ok(())
}

/// Validates one App Clip embed (HM-68): an iOS application host, an
/// `Application`-shaped iOS embed, one slot per app.
///
/// # Errors
///
/// [`BundleError::AppClipInvalid`] (`HBR-0823`) for every refused shape.
pub(crate) fn validate_app_clip_embed(
    host_product: hbr_model::Product,
    host_platform: &str,
    clip: &crate::plan::BundlePlan,
) -> BundleResult<()> {
    let refuse = |detail| BundleError::AppClipInvalid { detail };
    if host_product != hbr_model::Product::Application {
        return Err(refuse(format!(
            "the host product is {host_product}; an App Clip embeds into an application"
        )));
    }
    if host_platform != "ios" {
        return Err(refuse(format!(
            "the host platform is {host_platform:?}; an App Clip embeds into an iOS app"
        )));
    }
    if clip.product != hbr_model::Product::Application {
        let product = clip.product;
        return Err(refuse(format!(
            "the clip product is {product}; an App Clip embed is an application"
        )));
    }
    if clip.platform != "ios" {
        return Err(refuse(format!(
            "the clip platform is {:?}; an App Clip is an iOS bundle",
            clip.platform
        )));
    }
    if carries_embeds(clip) {
        return Err(refuse(
            "the App Clip carries embeds of its own; embeds do not nest".to_owned(),
        ));
    }
    Ok(())
}

/// Validates one XPC service embed (HM-68): an application host on the
/// same platform, a `Bundle`-shaped service carrying no embeds of its
/// own.
///
/// # Errors
///
/// [`BundleError::XpcServiceInvalid`] (`HBR-0824`) for every refused
/// shape.
pub(crate) fn validate_xpc_service_embed(
    host_product: hbr_model::Product,
    host_platform: &str,
    service: &crate::plan::BundlePlan,
) -> BundleResult<()> {
    let refuse = |detail| BundleError::XpcServiceInvalid { detail };
    if host_product != hbr_model::Product::Application {
        return Err(refuse(format!(
            "the host product is {host_product}; an XPC service embeds into an application"
        )));
    }
    if service.product != hbr_model::Product::Bundle {
        let product = service.product;
        return Err(refuse(format!(
            "the service product is {product}; an XPC service embed is a loadable bundle"
        )));
    }
    if service.platform != host_platform {
        return Err(refuse(format!(
            "the service platform is {:?}; the host platform is {host_platform:?} — an \
             XPC service embeds on its host's platform",
            service.platform
        )));
    }
    if carries_embeds(service) {
        return Err(refuse(
            "the XPC service carries embeds of its own; embeds do not nest".to_owned(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_catalog_resolves_rows_and_refuses_unknown_points() {
        let widget = extension_point("com.apple.widgetkit-extension").expect("catalog row");
        assert_eq!(widget.entry_point, "_main");
        assert!(!widget.explicit_entry);
        let intents = extension_point("com.apple.intents-service").expect("catalog row");
        assert_eq!(intents.entry_point, "_NSExtensionMain");
        assert!(intents.explicit_entry);
        let error = extension_point("com.apple.unknown").expect_err("canary");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0821");
    }

    #[test]
    fn the_link_policy_carries_the_safe_flag_and_the_kind_entry() {
        let widget =
            extension_link_policy(extension_point("com.apple.widgetkit-extension").expect("row"));
        assert_eq!(widget.flags, ["-application_extension"]);
        assert_eq!(widget.entry_point, "_main");
        let intents =
            extension_link_policy(extension_point("com.apple.intents-service").expect("row"));
        assert_eq!(
            intents.flags,
            ["-application_extension", "-e", "_NSExtensionMain"]
        );
        assert_eq!(intents.entry_point, "_NSExtensionMain");
    }

    #[test]
    fn the_prefix_rule_accepts_suffixes_and_refuses_siblings() {
        validate_identifier_prefix(Some("dev.elcoosp.hello"), Some("dev.elcoosp.hello.widget"))
            .expect("prefixed");
        let error =
            validate_identifier_prefix(Some("dev.elcoosp.hello"), Some("dev.elcoosp.other.widget"))
                .expect_err("sibling refused");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0822");
        let error =
            validate_identifier_prefix(Some("dev.elcoosp.hello"), Some("dev.elcoosp.hello"))
                .expect_err("the bare host id is not a suffix");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0822");
        let error = validate_identifier_prefix(None, Some("dev.elcoosp.hello.widget"))
            .expect_err("no host id");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0822");
    }

    #[test]
    fn the_nsextension_dict_carries_the_point_identifier() {
        let entries =
            nsextension_entries(extension_point("com.apple.intents-service").expect("row"));
        assert_eq!(
            entries.get("NSExtension"),
            Some(&PlistEntry::Dictionary(BTreeMap::from([(
                "NSExtensionPointIdentifier".to_owned(),
                PlistEntry::String("com.apple.intents-service".to_owned())
            )])))
        );
    }
}
