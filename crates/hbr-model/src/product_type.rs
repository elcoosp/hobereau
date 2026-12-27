//! The product-type registry (HM-70): product types become data, not
//! branches. One [`ProductTypeSpec`] record describes every supported
//! product kind — the pbxproj `productType` spelling it lowers from, the
//! Mach-O binary type its binary links as, the bundle shape (package
//! signature, wrapper extension, install directory), the product-default
//! link flags and the Info.plist keys the product's bundle requires.
//!
//! The consults are the only path from a raw product-type string to a
//! product: importers and builders ask the registry, never re-branch on
//! the strings (HM-70 A1). A spelling outside the registry fails closed
//! with a typed diagnostic — an unsupported type (kernel extension,
//! `DriverKit`; the A.1 non-goals and the HM-70 FENCE) through
//! [`ModelError::ProductTypeUnsupported`] with the type named
//! (HM-70 A3), anything else through the unknown-product refusal
//! (`HBR-0403`).
//!
//! The registry is append-only: rows and spellings enter with the
//! milestone that teaches the set about the kind (HM-18's nine kinds,
//! the HM-36 aggregate target, the HM-44 macro target), never renumbered
//! — the same contract the diagnostic registry and the extension-point
//! catalog (HM-68) carry. `prefPanes` and screen savers (HM-70 scope)
//! enter when a recorded corpus sample pins their real `productType`
//! spellings; until then the unknown-spelling refusal covers them typed.

use crate::error::ModelError;
use crate::product::Product;

/// The universal Info.plist keys every wrapped product's bundle carries
/// (the HM-29 bundle-stage required set; hbr-bundle's
/// `REQUIRED_INFO_PLIST_KEYS` is parity-checked against this column).
pub const UNIVERSAL_BUNDLE_PLIST_KEYS: [&str; 6] = [
    "CFBundleExecutable",
    "CFBundleIdentifier",
    "CFBundleName",
    "CFBundlePackageType",
    "CFBundleShortVersionString",
    "CFBundleVersion",
];

/// The Mach-O binary type the product's binary links as (the
/// `mach-o/loader.h` filetypes: `MH_EXECUTE` 0x2, `MH_DYLIB` 0x6,
/// `MH_BUNDLE` 0x8; a static archive is not a Mach-O image).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MachOType {
    /// `MH_EXECUTE` (0x2): a runnable executable (applications,
    /// command-line tools, host macro-plugin executables).
    Execute,
    /// `MH_DYLIB` (0x6): a dynamic library (frameworks, standalone
    /// dylibs).
    Dylib,
    /// `MH_BUNDLE` (0x8): a loadable bundle (plug-ins, XPC services,
    /// test bundles, app extensions).
    Bundle,
    /// A static archive (`ar`) — not a Mach-O image.
    StaticArchive,
    /// The product carries no binary of its own (aggregate targets,
    /// `XCFramework` wrappers).
    None,
}

impl MachOType {
    /// The `mach-o/loader.h` filetype constant; `None` for the shapes
    /// that are not Mach-O images.
    #[must_use]
    pub const fn filetype(self) -> Option<u32> {
        match self {
            MachOType::Execute => Some(0x2),
            MachOType::Dylib => Some(0x6),
            MachOType::Bundle => Some(0x8),
            MachOType::StaticArchive | MachOType::None => None,
        }
    }
}

/// One supported product type, as data (HM-70 A1): the record importers
/// lower from and builders consult — never a fresh branch on a
/// product-type string.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProductTypeSpec {
    /// The canonical IR kind the record describes.
    pub product: Product,
    /// The pbxproj `PBXNativeTarget.productType` spelling the kind
    /// lowers from, when pbxproj native targets carry the kind (`None`
    /// for the kinds other surfaces own: aggregate targets carry no
    /// product type, `SwiftPM` macros are manifest-only, `XCFramework`s are
    /// binary-target artifacts).
    pub product_type: Option<&'static str>,
    /// The Mach-O binary type the product's binary links as.
    pub binary_type: MachOType,
    /// Whether the product is a bundle wrapper (the shape the bundle
    /// stage assembles; the platform model refines Contents-tree vs
    /// flat, HM-67).
    pub bundled: bool,
    /// The `CFBundlePackageType` signature (`APPL`, `FMWK`, `BNDL`,
    /// `XPC!`, `XFWK`), when the product is a wrapper.
    pub package_type: Option<&'static str>,
    /// The wrapper's file extension (`app`, `appex`, `framework`,
    /// `bundle`, `xctest`, `xcframework`), when the product is a
    /// wrapper.
    pub extension: Option<&'static str>,
    /// The canonical directory the product installs into when it embeds
    /// into a host (`PlugIns`, `Frameworks`); `None` when the product
    /// is a host, a loose library or a distributed wrapper. Slot
    /// policies override: the watch companion rides `Watch/` (HM-67),
    /// the App Clip slot is `AppClips` and the XPC-service slot is
    /// `XPCServices` (HM-68's recorded embed policy).
    pub install_dir: Option<&'static str>,
    /// The product-default ld64 elements beyond the output-kind flag
    /// and the request-scoped policies (`-bundle_loader`, `-sectcreate`,
    /// HM-70 A2/A4). Empty for every current kind: the kinds' argv
    /// shapes are request-scoped, not registry data — the column
    /// widens append-only when a kind carries a fixed flag.
    pub link_flags: &'static [&'static str],
    /// The Info.plist keys the product's bundle REQUIRES at the bundle
    /// stage: the universal six for wrapped products, the wrapper's own
    /// key for the `XCFramework`, none for loose products.
    pub required_plist_keys: &'static [&'static str],
}

/// The registry (append-only; one row per [`Product`] kind, in the
/// kind's declaration order — never renumbered or dropped).
pub const SUPPORTED: &[ProductTypeSpec] = &[
    ProductTypeSpec {
        product: Product::Application,
        product_type: Some("com.apple.product-type.application"),
        binary_type: MachOType::Execute,
        bundled: true,
        package_type: Some("APPL"),
        extension: Some("app"),
        install_dir: None,
        link_flags: &[],
        required_plist_keys: &UNIVERSAL_BUNDLE_PLIST_KEYS,
    },
    ProductTypeSpec {
        product: Product::Framework,
        product_type: Some("com.apple.product-type.framework"),
        binary_type: MachOType::Dylib,
        bundled: true,
        package_type: Some("FMWK"),
        extension: Some("framework"),
        install_dir: Some("Frameworks"),
        link_flags: &[],
        required_plist_keys: &UNIVERSAL_BUNDLE_PLIST_KEYS,
    },
    ProductTypeSpec {
        product: Product::StaticLib,
        product_type: Some("com.apple.product-type.library.static"),
        binary_type: MachOType::StaticArchive,
        bundled: false,
        package_type: None,
        extension: None,
        install_dir: None,
        link_flags: &[],
        required_plist_keys: &[],
    },
    ProductTypeSpec {
        product: Product::DynamicLib,
        product_type: Some("com.apple.product-type.library.dynamic"),
        binary_type: MachOType::Dylib,
        bundled: false,
        package_type: None,
        extension: None,
        install_dir: None,
        link_flags: &[],
        required_plist_keys: &[],
    },
    ProductTypeSpec {
        product: Product::Bundle,
        product_type: Some("com.apple.product-type.bundle"),
        binary_type: MachOType::Bundle,
        bundled: true,
        package_type: Some("BNDL"),
        extension: Some("bundle"),
        install_dir: Some("PlugIns"),
        link_flags: &[],
        required_plist_keys: &UNIVERSAL_BUNDLE_PLIST_KEYS,
    },
    ProductTypeSpec {
        product: Product::AppExtension,
        product_type: Some("com.apple.product-type.app-extension"),
        binary_type: MachOType::Bundle,
        bundled: true,
        package_type: Some("XPC!"),
        extension: Some("appex"),
        install_dir: Some("PlugIns"),
        link_flags: &[],
        required_plist_keys: &UNIVERSAL_BUNDLE_PLIST_KEYS,
    },
    ProductTypeSpec {
        product: Product::TestBundle,
        product_type: Some("com.apple.product-type.bundle.unit-test"),
        binary_type: MachOType::Bundle,
        bundled: true,
        package_type: Some("BNDL"),
        extension: Some("xctest"),
        install_dir: Some("PlugIns"),
        link_flags: &[],
        required_plist_keys: &UNIVERSAL_BUNDLE_PLIST_KEYS,
    },
    ProductTypeSpec {
        product: Product::CommandLineTool,
        product_type: Some("com.apple.product-type.tool"),
        binary_type: MachOType::Execute,
        bundled: false,
        package_type: None,
        extension: None,
        install_dir: None,
        link_flags: &[],
        required_plist_keys: &[],
    },
    ProductTypeSpec {
        product: Product::XCFramework,
        product_type: None,
        binary_type: MachOType::None,
        bundled: true,
        package_type: Some("XFWK"),
        extension: Some("xcframework"),
        install_dir: None,
        link_flags: &[],
        required_plist_keys: &["AvailableLibraries"],
    },
    ProductTypeSpec {
        product: Product::Aggregate,
        product_type: None,
        binary_type: MachOType::None,
        bundled: false,
        package_type: None,
        extension: None,
        install_dir: None,
        link_flags: &[],
        required_plist_keys: &[],
    },
    ProductTypeSpec {
        product: Product::Macro,
        product_type: None,
        binary_type: MachOType::Execute,
        bundled: false,
        package_type: None,
        extension: None,
        install_dir: None,
        link_flags: &[],
        required_plist_keys: &[],
    },
];

/// One deliberately-unsupported Apple product type (the A.1 non-goals:
/// no kext products, no `DriverKit` — the HM-70 FENCE).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnsupportedProductType {
    /// The pbxproj `productType` spelling.
    pub product_type: &'static str,
    /// The short Apple name the refusal carries (`kext`, `dext`).
    pub name: &'static str,
}

/// The unsupported table (append-only): a hit refuses with
/// `HBR-3204` naming the type (HM-70 A3) instead of reading like a
/// typo'd unknown.
pub const UNSUPPORTED: &[UnsupportedProductType] = &[
    UnsupportedProductType {
        product_type: "com.apple.product-type.kernel-extension",
        name: "kext",
    },
    UnsupportedProductType {
        product_type: "com.apple.product-type.driverkit",
        name: "dext",
    },
];

/// Verified secondary spellings that lower into an existing record
/// (append-only; never a guess). The XPC-service spelling lowers into
/// the loadable-bundle record: services ARE bundles (HM-68's embed
/// policy installs them through the `XPCServices` slot). The UI-testing
/// bundle spelling lowers into the test-bundle record: UI test bundles
/// are loadable `.xctest` bundles with the same wrapper shape as the
/// unit-test spelling (meshtastic-apple declares it).
pub const ALIASES: &[(&str, Product)] = &[
    ("com.apple.product-type.xpc-service", Product::Bundle),
    (
        "com.apple.product-type.bundle.ui-testing",
        Product::TestBundle,
    ),
];

/// Resolves one registry row by canonical [`Product`] kind; `None` only
/// for a future `non_exhaustive` kind whose milestone has not landed a
/// row yet.
#[must_use]
pub fn spec(product: Product) -> Option<&'static ProductTypeSpec> {
    SUPPORTED.iter().find(|row| row.product == product)
}

/// Resolves one registry row by the raw pbxproj `productType` spelling
/// — the ONE consult importers and builders take instead of branching
/// on raw strings (HM-70 A1).
///
/// # Errors
///
/// [`ModelError::ProductTypeUnsupported`] (`HBR-3204`) for a
/// deliberately-unsupported type — kernel extensions and `DriverKit`
/// drivers (the HM-70 FENCE) — with the type named (HM-70 A3);
/// [`ModelError::UnknownProduct`] (`HBR-0403`) for any other spelling
/// outside the registry.
pub fn from_product_type(product_type: &str) -> Result<&'static ProductTypeSpec, ModelError> {
    if let Some(row) = UNSUPPORTED
        .iter()
        .find(|row| row.product_type == product_type)
    {
        return Err(ModelError::ProductTypeUnsupported {
            detail: format!(
                "productType {product_type:?} is a {} — hobereau builds no kernel \
                 extensions or `DriverKit` drivers",
                row.name
            ),
        });
    }
    SUPPORTED
        .iter()
        .find(|row| row.product_type == Some(product_type))
        .or_else(|| {
            ALIASES
                .iter()
                .find(|(spelling, _)| *spelling == product_type)
                .and_then(|(_, product)| spec(*product))
        })
        .ok_or_else(|| ModelError::UnknownProduct {
            detail: format!(
                "productType {product_type:?} is not one of the registered \
                            product-type spellings"
            ),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_registry_covers_the_closed_set_in_declaration_order() {
        for (index, product) in Product::ALL.iter().enumerate() {
            assert_eq!(SUPPORTED[index].product, *product, "row {index} order");
        }
    }

    #[test]
    fn verified_aliases_lower_into_their_records() {
        assert_eq!(
            from_product_type("com.apple.product-type.xpc-service").map(|row| row.product),
            Ok(Product::Bundle)
        );
        assert_eq!(
            from_product_type("com.apple.product-type.bundle.ui-testing").map(|row| row.product),
            Ok(Product::TestBundle)
        );
    }

    #[test]
    fn unsupported_refusals_name_the_type_and_the_fence() {
        let error =
            from_product_type("com.apple.product-type.kernel-extension").expect_err("kext refused");
        assert!(error.to_string().contains("kext"));
        let error =
            from_product_type("com.apple.product-type.driverkit").expect_err("dext refused");
        assert!(error.to_string().contains("dext"));
    }
}
