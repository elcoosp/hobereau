//! The product-type consults (HM-70): the bundle stage reads the
//! product-type registry (`hbr_model::product_type`) instead of
//! branching on [`Product`] kinds or raw product-type strings (HM-70
//! A1). The wrapper shape the assemblers consume — package signature,
//! wrapper extension, embed install directory, required Info.plist keys
//! — consults the registry column, and the two link consults the HM-70
//! scope names live here: the loadable-bundle shape (A2) and the
//! command-line tool's requested `Info.plist` section (A4). Their
//! elements ride the real link seam as request fields
//! ([`hbr_link::LinkRequest::bundle_loader`],
//! [`hbr_link::LinkRequest::sectcreate_plist`]).
//!
//! The registry's wrapper rows carry the same shapes the HM-29/HM-68
//! branch tables recorded (`APPL`/`FMWK`/`BNDL`/`XPC!` and
//! `.app`/`.appex`/`.framework`/`.bundle`/`.xctest`); the parity tests
//! in `tests/hm70_pins.rs` keep the registry column and the universal
//! key set locked.

use hbr_fs::PathToken;
use hbr_model::{MachOType, Product, ProductTypeSpec, spec};

use crate::error::{BundleError, BundleResult};

/// The package signature of one bundle-shaped product (`APPL`, `FMWK`,
/// `BNDL`, `XPC!`) — the registry consult (HM-70 A1).
///
/// # Errors
///
/// [`BundleError::ProductNotBundle`] (`HBR-0804`) for a product without
/// a wrapper signature — including a future `non_exhaustive` kind whose
/// milestone has not landed a registry row yet.
pub(crate) fn package_type(product: Product) -> BundleResult<&'static str> {
    let row = registry_row(product)?;
    row.package_type.ok_or(BundleError::ProductNotBundle {
        product: product.to_string(),
    })
}

/// The wrapper file extension of one bundle-shaped product (`app`,
/// `appex`, `framework`, `bundle`, `xctest`) — the registry consult.
///
/// # Errors
///
/// [`BundleError::ProductNotBundle`] (`HBR-0804`) for a product without
/// a wrapper extension.
pub(crate) fn wrapper_extension(product: Product) -> BundleResult<&'static str> {
    let row = registry_row(product)?;
    row.extension.ok_or(BundleError::ProductNotBundle {
        product: product.to_string(),
    })
}

/// The canonical embed install directory of one product (`PlugIns`,
/// `Frameworks`), when the record declares one — the registry consult
/// the plan's embed paths read. Slot policies override (`Watch/` for the
/// watch companion (HM-67), `AppClips` for the App Clip and
/// `XPCServices` for the XPC services (HM-68)).
pub(crate) fn install_dir(product: Product) -> Option<&'static str> {
    spec(product).and_then(|row| row.install_dir)
}

/// The Info.plist keys the product's bundle REQUIRES — the registry
/// consult the plan validator reads: the universal six for wrapped
/// products, the wrapper's own key for the `XCFramework`, none for loose
/// products.
pub(crate) fn required_plist_keys(product: Product) -> &'static [&'static str] {
    spec(product).map_or(&[], |row| row.required_plist_keys)
}

/// One registry row; a future kind without a row refuses typed.
fn registry_row(product: Product) -> BundleResult<&'static ProductTypeSpec> {
    spec(product).ok_or_else(|| BundleError::ProductNotBundle {
        product: product.to_string(),
    })
}

/// The link request shape for one loadable bundle (HM-70 A2): the
/// registry's binary type and, when a host is declared, the host
/// executable the bundle links against (`-bundle_loader`, repo-relative
/// — the field rides the link request's `bundle_loader`, and the
/// pair lands at the canonical argv element 6.5).
///
/// # Errors
///
/// [`BundleError::ProductNotBundle`] (`HBR-0804`) when the product is
/// not a loadable shape (its registry binary type is not
/// [`MachOType::Bundle`]); [`BundleError::PlanInvalid`] (`HBR-0801`)
/// when the declared host is not a repo-relative token.
pub fn loadable_bundle_link(
    product: Product,
    host: Option<&str>,
) -> BundleResult<LoadableBundleLink> {
    let row = registry_row(product)?;
    if row.binary_type != MachOType::Bundle {
        return Err(BundleError::ProductNotBundle {
            product: product.to_string(),
        });
    }
    let bundle_loader = host
        .map(|path| {
            PathToken::new(path).map_err(|_| BundleError::PlanInvalid {
                detail: format!("bundle loader {path:?} is not a repo-relative token"),
            })?;
            Ok(path.to_owned())
        })
        .transpose()?;
    Ok(LoadableBundleLink {
        binary_type: row.binary_type,
        bundle_loader,
    })
}

/// The link request shape of one loadable-bundle consult (HM-70 A2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadableBundleLink {
    /// The Mach-O binary type the bundle links as (`MH_BUNDLE`; the
    /// `OutputKind::Bundle` half of the real link request).
    pub binary_type: MachOType,
    /// The declared host executable (`-bundle_loader <path>`),
    /// repo-relative, when a host is declared.
    pub bundle_loader: Option<String>,
}

/// The command-line tool's `Info.plist` section consult (HM-70 A4): the
/// canonical `-sectcreate __TEXT __info_plist <path>` argv triplet when
/// a plist is requested, nothing otherwise — the section never appears
/// by default. The triplet rides the link request's `sectcreate_plist`
/// (the canonical argv element 6.6).
///
/// # Errors
///
/// [`BundleError::PlanInvalid`] (`HBR-0801`) when the requested path is
/// not a repo-relative token.
pub fn cli_info_plist_section(plist: Option<&str>) -> BundleResult<Vec<String>> {
    let Some(path) = plist else {
        return Ok(Vec::new());
    };
    PathToken::new(path).map_err(|_| BundleError::PlanInvalid {
        detail: format!("Info.plist section path {path:?} is not a repo-relative token"),
    })?;
    Ok(vec![
        "-sectcreate".to_owned(),
        "__TEXT".to_owned(),
        "__info_plist".to_owned(),
        path.to_owned(),
    ])
}
