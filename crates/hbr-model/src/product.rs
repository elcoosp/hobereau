//! The product and platform sets of the canonical IR (HM-18; the archived
//! v1 §5.6 sketch grew a `non_exhaustive` nine-kind product set and the
//! platform set stays phase-1 macOS until HM-66 lifts the fence). Unknown
//! names fail closed with typed diagnostics (HM-18 A2), never a silent
//! skip.

use std::fmt;
use std::str::FromStr;

use crate::error::ModelError;

/// The product set of the canonical IR (HM-18 scope; A.5/A.6). The set is
/// `non_exhaustive`: downstream matches need a wildcard arm — Apple adds
/// product kinds, and an unknown one must produce a diagnostic (HM-18 A2),
/// never a silent guess.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum Product {
    /// A `.app` bundle (executable + resources, linked with `MH_EXECUTE`).
    Application,
    /// A `.framework` (dynamic library + headers + resources).
    Framework,
    /// A statically linked archive (`.a` / `.swiftmodule` pair).
    StaticLib,
    /// A dynamically linked library (`.dylib`).
    DynamicLib,
    /// A loadable `.bundle` (plug-in style, `MH_BUNDLE`).
    Bundle,
    /// An application extension (`.appex`).
    AppExtension,
    /// A unit-test bundle (`.xctest`).
    TestBundle,
    /// A command-line executable (HM-18: `SwiftPM` executable targets lower
    /// here instead of being folded into `Application`).
    CommandLineTool,
    /// An `XCFramework` product (consumed or produced; creation lands with
    /// HM-69).
    XCFramework,
    /// A `PBXAggregateTarget` (HM-36): no product of its own — the target
    /// exists to batch dependency edges. Validation exempts it from the
    /// sources invariant.
    Aggregate,
    /// A `SwiftPM` `.macro` target (HM-44): builds a host-platform plugin
    /// executable that dependents load with
    /// `-load-plugin-executable`. Never a device product — the bundle
    /// stage rejects it like every other non-bundle kind.
    Macro,
}

impl Product {
    /// All products in declaration order (HM-18: nine kinds; HM-36 adds
    /// the aggregate target as the tenth; HM-44 adds the macro target as
    /// the eleventh).
    pub const ALL: [Product; 11] = [
        Product::Application,
        Product::Framework,
        Product::StaticLib,
        Product::DynamicLib,
        Product::Bundle,
        Product::AppExtension,
        Product::TestBundle,
        Product::CommandLineTool,
        Product::XCFramework,
        Product::Aggregate,
        Product::Macro,
    ];

    /// The canonical product name (`"Application"`, `"StaticLib"`, …).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Product::Application => "Application",
            Product::Framework => "Framework",
            Product::StaticLib => "StaticLib",
            Product::DynamicLib => "DynamicLib",
            Product::Bundle => "Bundle",
            Product::AppExtension => "AppExtension",
            Product::TestBundle => "TestBundle",
            Product::CommandLineTool => "CommandLineTool",
            Product::XCFramework => "XCFramework",
            Product::Aggregate => "Aggregate",
            Product::Macro => "Macro",
        }
    }

    /// Parses a canonical product name.
    ///
    /// # Errors
    ///
    /// [`ModelError::UnknownProduct`] (`HBR-0403`) for every name outside
    /// the set — unknown product types produce a diagnostic, never a
    /// silent skip (HM-18 A2).
    pub fn from_name(name: &str) -> Result<Self, ModelError> {
        match name {
            "Application" => Ok(Product::Application),
            "Framework" => Ok(Product::Framework),
            "StaticLib" => Ok(Product::StaticLib),
            "DynamicLib" => Ok(Product::DynamicLib),
            "Bundle" => Ok(Product::Bundle),
            "AppExtension" => Ok(Product::AppExtension),
            "TestBundle" => Ok(Product::TestBundle),
            "CommandLineTool" => Ok(Product::CommandLineTool),
            "XCFramework" => Ok(Product::XCFramework),
            "Aggregate" => Ok(Product::Aggregate),
            "Macro" => Ok(Product::Macro),
            other => Err(ModelError::UnknownProduct {
                detail: format!("{other:?} is not one of the eleven product names"),
            }),
        }
    }
}

impl fmt::Display for Product {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Product {
    type Err = ModelError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Product::from_name(s)
    }
}

/// The platform set of phase 1 (docs/ARCHITECTURE.md §1 non-goals: macOS
/// arm64 only).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Platform {
    /// macOS (arm64 in phase 1), rendered `"macos"`.
    MacOs,
}

impl Platform {
    /// The canonical platform name (`"macos"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Platform::MacOs => "macos",
        }
    }

    /// Parses a canonical platform name.
    ///
    /// # Errors
    ///
    /// [`ModelError::UnknownPlatform`] (`HBR-0404`) for every name outside
    /// the phase-1 set.
    pub fn from_name(name: &str) -> Result<Self, ModelError> {
        match name {
            "macos" => Ok(Platform::MacOs),
            other => Err(ModelError::UnknownPlatform {
                detail: format!("{other:?} is outside the phase-1 platform set (macOS only)"),
            }),
        }
    }
}

impl fmt::Display for Platform {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Platform {
    type Err = ModelError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Platform::from_name(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn product_names_are_exactly_the_v2_set() {
        // HM-18 pinned nine kinds; HM-36 (ADR-0017 decision 4) adds the
        // aggregate target as the additive tenth; HM-44 adds the macro
        // target as the additive eleventh — the `non_exhaustive` set
        // anticipated growth, and the enum stays closed.
        assert_eq!(Product::ALL.len(), 11);
        for product in Product::ALL {
            assert_eq!(Product::from_name(product.as_str()), Ok(product));
        }
    }

    #[test]
    fn unknown_names_fail_closed() {
        assert!(Product::from_name("sharedlibrary").is_err());
        assert!(Product::from_name("").is_err());
        assert!(
            Platform::from_name("macosx").is_err(),
            "the pbxproj SDKROOT spelling is not the model name"
        );
    }
}
