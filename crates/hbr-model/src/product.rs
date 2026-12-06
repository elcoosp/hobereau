//! The closed §5.6 product and platform sets. Unknown names fail closed
//! with typed diagnostics (HM-07 A3), never a silent skip.

use std::fmt;
use std::str::FromStr;

use crate::error::ModelError;

/// The closed product set of the canonical IR (docs/ARCHITECTURE.md §5.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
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
}

impl Product {
    /// All products in §5.6 declaration order.
    pub const ALL: [Product; 7] = [
        Product::Application,
        Product::Framework,
        Product::StaticLib,
        Product::DynamicLib,
        Product::Bundle,
        Product::AppExtension,
        Product::TestBundle,
    ];

    /// The canonical §5.6 name (`"Application"`, `"StaticLib"`, …).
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
        }
    }

    /// Parses a canonical §5.6 product name.
    ///
    /// # Errors
    ///
    /// [`ModelError::UnknownProduct`] (`HBR-0403`) for every name outside
    /// the closed set — unknown product types produce a diagnostic, never a
    /// silent skip (HM-07 A3).
    pub fn from_name(name: &str) -> Result<Self, ModelError> {
        match name {
            "Application" => Ok(Product::Application),
            "Framework" => Ok(Product::Framework),
            "StaticLib" => Ok(Product::StaticLib),
            "DynamicLib" => Ok(Product::DynamicLib),
            "Bundle" => Ok(Product::Bundle),
            "AppExtension" => Ok(Product::AppExtension),
            "TestBundle" => Ok(Product::TestBundle),
            other => Err(ModelError::UnknownProduct {
                detail: format!("{other:?} is not one of the seven §5.6 product names"),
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
    fn product_names_are_exactly_the_section_5_6_set() {
        assert_eq!(Product::ALL.len(), 7);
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
