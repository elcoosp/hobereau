//! Ad-hoc code-signature re-sealing for hobereau bundles
//! (docs/ARCHITECTURE.md §13 HM-13; full spec: docs/HM-13-SIGN.md).
//!
//! Plan pin, quoted verbatim from §13:
//!
//! > HM-13 hbr-sign: ad-hoc `CS_SuperBlob` re-seal after bundle mutation.
//! > Pin: "a mutated bundle re-seals to a blob that `codesign --verify
//! > --strict` accepts (T3) and matches golden blob structure (T2)."
//!
//! The crate emits the embedded Code Signing structures
//! ([`blob::SuperBlob`], [`code_directory::CodeDirectory`]), synthesizes
//! the resource manifest ([`code_resources::render`]), and re-seals an
//! assembled bundle tree ([`reseal::reseal`]) deterministically and with
//! zero tool invocations. CMS signing, entitlements and `Mach-O`
//! load-command insertion stay fenced (docs/HM-13-SIGN.md §1).

pub mod blob;
pub mod code_directory;
pub mod code_resources;
pub mod embedded;
pub mod error;
pub mod reseal;

pub use blob::{CSSLOT_CODEDIRECTORY, CSSLOT_REQUIREMENTS, CSSLOT_SIGNATURESLOT, Slot, SuperBlob};
pub use code_directory::{CodeDirectory, SpecialSlot};
pub use code_resources::ResourceEntry;
pub use embedded::{CodeRegion, SealMechanism};
pub use error::{SignError, SignResult};
pub use reseal::{ResealReport, reseal};
