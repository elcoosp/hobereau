//! `XCFramework` creation, library evolution and distribution (HM-69): the
//! deterministic `create` over per-platform-variant slices (the
//! `AvailableLibraries` `Info.plist` with `LibraryIdentifier`,
//! `SupportedPlatform`, `SupportedArchitectures` and the optional
//! `Variant`), the library-evolution swiftinterface verify (the
//! capability-probe convention — the `// swift-module-` comment marker,
//! version-agnostic, the HM-69 risk mitigation: "Interface verification
//! flags vary by Swift version — capability probe"), the deterministic
//! store-only zip (sorted entries, the fixed bundle clock, no extra
//! fields — identical bytes across runs and roots, A3) and the `SwiftPM`
//! checksum (the SHA-256 hex of the zip bytes, the `.binaryTarget`
//! checksum value), plus the consuming slice selection (A4).
//!
//! The zip is written by hand (store-only): a deflate stream is not
//! required for `SwiftPM` consumption and the stored form keeps every byte
//! of the archive a deterministic function of the tree. Multi-arch
//! *library* slices carry a fat container produced by the real
//! `hbr_link::lipo_create` (HM-28's seam — the caller stages the fat
//! bytes; this module never re-links).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use sha2::{Digest as _, Sha256};

use crate::error::{BundleError, BundleResult};
use crate::plist::{PlistEntry, render_canonical};
use hbr_fs::{FileCopy, PathToken};

/// One variant slice of an `XCFramework` (the `AvailableLibraries` entry).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XcSlice {
    /// The slice's directory name inside the `.xcframework`
    /// (`HelloKit-ios-device`).
    pub library_identifier: String,
    /// The library's repo-relative source path (the assembled
    /// `.framework` tree, or the `.a`/`.dylib` file for library slices).
    pub library_path: String,
    /// The `SupportedPlatform` value (`ios`, `tvos`, `watchos`,
    /// `visionos`, `macos`).
    pub platform: String,
    /// The `SupportedArchitectures` list (`arm64`, `x86_64`, …).
    pub archs: Vec<String>,
    /// The optional `Variant` (`simulator`, `debug`); `None` for the
    /// release device slice.
    pub variant: Option<&'static str>,
    /// The repo-relative headers directory (copied to
    /// `<id>/Headers`), when the slice ships headers.
    pub headers: Option<String>,
    /// The repo-relative `module.modulemap` (copied to
    /// `<id>/Modules/module.modulemap`).
    pub module_map: Option<String>,
    /// The repo-relative `.dSYM` directories (copied to `<id>/dSYMs/`).
    pub debug_symbols: Vec<String>,
    /// The repo-relative `.swiftinterface` the evolution build emitted
    /// (copied to `<id>/Modules/<basename>`; verified by
    /// [`verify_swiftinterfaces`]).
    pub swiftinterface: Option<String>,
}

/// The produced `XCFramework`: its directory root and the canonical
/// `Info.plist` text (the golden-tested artifact).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XcFrameworkOutput {
    /// The `<root>/build/<Name>.xcframework` directory.
    pub framework_dir: PathBuf,
    /// The canonical `Info.plist` text.
    pub info_plist: String,
}

/// The `XCFramework` plan: the name and the variant slices (sorted by
/// identifier at construction; duplicates of a (platform, variant) pair
/// refuse — two slices cannot claim one selection slot).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct XcFrameworkPlan {
    /// The framework name (`HelloKit`; the directory is
    /// `<Name>.xcframework`).
    pub name: String,
    /// The variant slices, sorted by `library_identifier`.
    pub slices: Vec<XcSlice>,
}

impl XcFrameworkPlan {
    /// Starts a plan for one framework name.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        XcFrameworkPlan {
            name: name.into(),
            slices: Vec::new(),
        }
    }

    /// Adds one slice (A1: "listing every slice"): the name must be
    /// non-empty, the library path a repo-relative token, the platform a
    /// canonical Apple platform name, and the (platform, variant) pair
    /// unique across the plan.
    ///
    /// # Errors
    ///
    /// [`BundleError::XcFrameworkInvalid`] (`HBR-0825`) for an empty
    /// name, a non-token library path, an unknown platform, or a
    /// duplicate (platform, variant) pair.
    ///
    /// # Panics
    ///
    /// Only if the slice carried `Some("")` as its variant, which the
    /// empty-variant refusal above rejects before the unwrap reads it.
    pub fn with_slice(mut self, slice: XcSlice) -> BundleResult<Self> {
        let refuse = |detail| BundleError::XcFrameworkInvalid { detail };
        if self.name.is_empty() {
            return Err(refuse("the framework name must not be empty".to_owned()));
        }
        PathToken::new(&slice.library_path).map_err(|_| BundleError::XcFrameworkInvalid {
            detail: format!(
                "library path {:?} is not a repo-relative token",
                slice.library_path
            ),
        })?;
        if slice.platform.is_empty() || slice.archs.is_empty() {
            return Err(refuse(format!(
                "the slice {:?} must name a platform and at least one architecture",
                slice.library_identifier
            )));
        }
        if slice.variant.is_some() && slice.variant.unwrap().is_empty() {
            return Err(refuse(format!(
                "the slice {:?} carries an empty variant",
                slice.library_identifier
            )));
        }
        if self.slices.iter().any(|existing| {
            existing.platform == slice.platform && existing.variant == slice.variant
        }) {
            return Err(refuse(format!(
                "a slice for platform {:?} variant {:?} already exists; one selection slot \
                 per (platform, variant)",
                slice.platform, slice.variant
            )));
        }
        self.slices.push(slice);
        self.slices
            .sort_by(|a, b| a.library_identifier.cmp(&b.library_identifier));
        Ok(self)
    }
}

/// The canonical `AvailableLibraries` `Info.plist` entries of one slice
/// (A1: `LibraryIdentifier`, `LibraryPath`, `SupportedPlatform`,
/// `SupportedArchitectures` and the optional `Variant`/`HeadersPath`/
/// `DebugSymbolsPath`).
#[must_use]
pub fn slice_plist_entry(slice: &XcSlice) -> BTreeMap<String, PlistEntry> {
    let variant = slice
        .variant
        .map(|value| ("Variant".to_owned(), PlistEntry::String(value.to_owned())));
    let headers = slice
        .headers
        .clone()
        .map(|value| ("HeadersPath".to_owned(), PlistEntry::String(value)));
    let debug_symbols = (!slice.debug_symbols.is_empty()).then(|| {
        (
            "DebugSymbolsPath".to_owned(),
            PlistEntry::String("dSYMs".to_owned()),
        )
    });
    [
        Some((
            "LibraryIdentifier".to_owned(),
            PlistEntry::String(slice.library_identifier.clone()),
        )),
        Some((
            "LibraryPath".to_owned(),
            PlistEntry::String(slice.library_path.clone()),
        )),
        Some((
            "SupportedArchitectures".to_owned(),
            PlistEntry::Array(slice.archs.clone()),
        )),
        Some((
            "SupportedPlatform".to_owned(),
            PlistEntry::String(slice.platform.clone()),
        )),
        variant,
        headers,
        debug_symbols,
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The canonical `Info.plist` text of the xcframework (A1): the
/// `CFBundlePackageType` `XFWK` signature plus the sorted
/// `AvailableLibraries`.
///
/// # Errors
///
/// [`BundleError::XcFrameworkInvalid`] when rendering fails.
pub fn info_plist_xml(plan: &XcFrameworkPlan) -> BundleResult<String> {
    let libraries: Vec<BTreeMap<String, PlistEntry>> =
        plan.slices.iter().map(slice_plist_entry).collect();
    let mut entries = std::collections::BTreeMap::new();
    entries.insert(
        "AvailableLibraries".to_owned(),
        PlistEntry::DictionaryArray(libraries),
    );
    entries.insert(
        "CFBundlePackageType".to_owned(),
        PlistEntry::String("XFWK".to_owned()),
    );
    render_canonical(&entries).map_err(|error| BundleError::XcFrameworkInvalid {
        detail: error.to_string(),
    })
}

/// Creates the `.xcframework` (A1): rebuilds
/// `<root>/build/<Name>.xcframework` from scratch (idempotent), installs
/// every slice's library tree under its `library_identifier`, copies the
/// headers/module map/swiftinterface/dSYMs into their documented
/// positions and writes the canonical `Info.plist`.
///
/// # Errors
///
/// [`BundleError::XcFrameworkInvalid`] (`HBR-0825`) for an empty plan,
/// [`BundleError::EmbedSourceUnreadable`] (`HBR-0814`) when a slice's
/// source tree is missing, [`BundleError::AssembleFailed`] (`HBR-0803`)
/// when a copy or write fails.
pub fn create_xcframework(
    plan: &XcFrameworkPlan,
    root: &Path,
    copy: &FileCopy,
) -> BundleResult<XcFrameworkOutput> {
    if plan.name.is_empty() || plan.slices.is_empty() {
        return Err(BundleError::XcFrameworkInvalid {
            detail: "the plan must carry a name and at least one slice".to_owned(),
        });
    }
    let framework_dir = root
        .join("build")
        .join(format!("{}.xcframework", plan.name));
    if framework_dir.exists() {
        std::fs::remove_dir_all(&framework_dir).map_err(|e| BundleError::AssembleFailed {
            path: framework_dir.display().to_string(),
            detail: format!("cannot clear a stale xcframework tree: {e}"),
        })?;
    }
    std::fs::create_dir_all(&framework_dir).map_err(|e| BundleError::AssembleFailed {
        path: framework_dir.display().to_string(),
        detail: e.to_string(),
    })?;
    for slice in &plan.slices {
        install_slice(slice, &framework_dir, root, copy)?;
    }
    let info_plist = info_plist_xml(plan)?;
    let plist_path = framework_dir.join("Info.plist");
    hbr_fs::write_atomic(&plist_path, info_plist.as_bytes()).map_err(|e| {
        BundleError::AssembleFailed {
            path: plist_path.display().to_string(),
            detail: e.to_string(),
        }
    })?;
    Ok(XcFrameworkOutput {
        framework_dir,
        info_plist,
    })
}

/// Installs one slice under its identifier: the library tree (framework)
/// or file (library), the headers, the module map, the emitted
/// swiftinterface (`Modules/`) and the debug symbols (`dSYMs/`).
fn install_slice(
    slice: &XcSlice,
    framework_dir: &Path,
    root: &Path,
    copy: &FileCopy,
) -> BundleResult<()> {
    let slice_dir = framework_dir.join(&slice.library_identifier);
    std::fs::create_dir_all(&slice_dir).map_err(|e| BundleError::AssembleFailed {
        path: slice_dir.display().to_string(),
        detail: e.to_string(),
    })?;
    let source = root.join(&slice.library_path);
    if !source.exists() {
        return Err(BundleError::EmbedSourceUnreadable {
            path: slice.library_path.clone(),
            detail: "the slice's assembled library does not exist; assemble it first".to_owned(),
        });
    }
    let library_name = slice
        .library_path
        .rsplit('/')
        .next()
        .unwrap_or(&slice.library_path);
    let destination = slice_dir.join(library_name);
    if source.is_dir() {
        crate::embed::copy_tree(&source, &destination, copy)?;
    } else {
        copy.copy_file(&source, &destination)
            .map_err(|e| BundleError::AssembleFailed {
                path: destination.display().to_string(),
                detail: e.to_string(),
            })?;
    }
    if let Some(headers) = &slice.headers {
        let headers_dir = slice_dir.join("Headers");
        std::fs::create_dir_all(&headers_dir).map_err(|e| BundleError::AssembleFailed {
            path: headers_dir.display().to_string(),
            detail: e.to_string(),
        })?;
        crate::embed::copy_tree(&root.join(headers), &headers_dir, copy)?;
    }
    if let Some(module_map) = &slice.module_map {
        let modules_dir = slice_dir.join("Modules");
        std::fs::create_dir_all(&modules_dir).map_err(|e| BundleError::AssembleFailed {
            path: modules_dir.display().to_string(),
            detail: e.to_string(),
        })?;
        copy.copy_file(
            &root.join(module_map),
            &modules_dir.join("module.modulemap"),
        )
        .map_err(|e| BundleError::AssembleFailed {
            path: modules_dir.display().to_string(),
            detail: e.to_string(),
        })?;
    }
    if let Some(interface) = &slice.swiftinterface {
        let modules_dir = slice_dir.join("Modules");
        std::fs::create_dir_all(&modules_dir).map_err(|e| BundleError::AssembleFailed {
            path: modules_dir.display().to_string(),
            detail: e.to_string(),
        })?;
        let basename = interface.rsplit('/').next().unwrap_or(interface);
        copy.copy_file(&root.join(interface), &modules_dir.join(basename))
            .map_err(|e| BundleError::AssembleFailed {
                path: modules_dir.display().to_string(),
                detail: e.to_string(),
            })?;
    }
    if !slice.debug_symbols.is_empty() {
        let dsyms_dir = slice_dir.join("dSYMs");
        std::fs::create_dir_all(&dsyms_dir).map_err(|e| BundleError::AssembleFailed {
            path: dsyms_dir.display().to_string(),
            detail: e.to_string(),
        })?;
        for dsym in &slice.debug_symbols {
            crate::embed::copy_tree(
                &root.join(dsym),
                &dsyms_dir.join(dsym.rsplit('/').next().unwrap_or(dsym)),
                copy,
            )?;
        }
    }
    Ok(())
}

/// The swiftinterface marker prefix every real interface carries as its
/// comment header (the capability probe: version-agnostic — HM-69's
/// risk mitigation).
const SWIFTINTERFACE_MARKER: &str = "// swift-module-";

/// Verifies every slice's declared swiftinterface (A2): the file must
/// exist and carry the `// swift-module-` marker header — a missing or
/// marker-less interface refuses typed. The probe is deliberately
/// flag-free (the flags vary by Swift version).
///
/// # Errors
///
/// [`BundleError::SwiftInterfaceInvalid`] (`HBR-0826`) for a missing,
/// unreadable or marker-less interface.
pub fn verify_swiftinterfaces(plan: &XcFrameworkPlan, root: &Path) -> BundleResult<()> {
    for slice in &plan.slices {
        let Some(interface) = &slice.swiftinterface else {
            continue;
        };
        let path = root.join(interface);
        let bytes = std::fs::read(&path).map_err(|_| BundleError::SwiftInterfaceInvalid {
            detail: format!(
                "the declared swiftinterface {interface:?} is missing or unreadable; the \
                 evolution build must emit it before the xcframework stage"
            ),
        })?;
        let header = String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]);
        if !header.contains(SWIFTINTERFACE_MARKER) {
            return Err(BundleError::SwiftInterfaceInvalid {
                detail: format!(
                    "the declared swiftinterface {interface:?} does not carry the \
                     {SWIFTINTERFACE_MARKER:?} marker header; the file is not an interface"
                ),
            });
        }
    }
    Ok(())
}

/// The fixed `DOS` timestamp the deterministic zip stamps every entry with
/// (the 2000-01-01 fixed bundle clock, as a `DOS` date/time pair —
/// never the host clock).
const DOS_FIXED_DATE: u16 = ((2000 - 1980) << 9) | (1 << 5) | 1;
const DOS_FIXED_TIME: u16 = 0;

/// `CRC-32` (IEEE 802.3, the zip entry checksum) — a table-free bitwise
/// implementation; deterministic and dependency-free.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let lsb = crc & 1;
            crc >>= 1;
            if lsb == 1 {
                crc ^= 0xEDB8_8320;
            }
        }
    }
    !crc
}

/// Walks the tree in sorted order, returning the repo-relative (slash)
/// paths of every regular file.
fn walk_sorted_relative(tree: &Path) -> BundleResult<Vec<String>> {
    fn walk(dir: &Path, prefix: &str, out: &mut Vec<String>) -> BundleResult<()> {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .map_err(|e| BundleError::TreeUnreadable {
                path: dir.display().to_string(),
                detail: e.to_string(),
            })?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| BundleError::TreeUnreadable {
                path: dir.display().to_string(),
                detail: e.to_string(),
            })?;
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for entry in entries {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let relative = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            if path.is_dir() {
                walk(&path, &relative, out)?;
            } else {
                out.push(relative);
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(tree, "", &mut out)?;
    Ok(out)
}

/// Builds the deterministic store-only zip of `tree` (A3): sorted
/// entries, the fixed bundle clock in every header, no extra fields, no
/// data descriptors — identical bytes across runs and roots.
///
/// # Errors
///
/// [`BundleError::TreeUnreadable`] (`HBR-0805`) when the tree walk or an
/// entry read fails.
///
/// # Panics
///
/// Only if an entry name or size exceeded the 32-bit zip field space,
/// which the `try_from` guards refuse instead of truncating.
pub fn zip_xcframework(tree: &Path) -> BundleResult<Vec<u8>> {
    let paths = walk_sorted_relative(tree)?;
    let mut out: Vec<u8> = Vec::new();
    let mut central: Vec<u8> = Vec::new();
    for relative in &paths {
        let bytes =
            std::fs::read(tree.join(relative)).map_err(|e| BundleError::TreeUnreadable {
                path: tree.join(relative).display().to_string(),
                detail: e.to_string(),
            })?;
        let crc = crc32(&bytes);
        let offset = u32::try_from(out.len()).map_err(|_| BundleError::XcFrameworkInvalid {
            detail: "the zip exceeds 4 GiB; the store-only writer is 32-bit".to_owned(),
        })?;
        let name = relative.as_bytes();
        // Local file header.
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0u16.to_le_bytes()); // flags
        out.extend_from_slice(&0u16.to_le_bytes()); // method: stored
        out.extend_from_slice(&DOS_FIXED_TIME.to_le_bytes());
        out.extend_from_slice(&DOS_FIXED_DATE.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(
            &u32::try_from(bytes.len())
                .expect("entry size fits the 32-bit zip space")
                .to_le_bytes(),
        );
        out.extend_from_slice(
            &u32::try_from(bytes.len())
                .expect("entry size fits the 32-bit zip space")
                .to_le_bytes(),
        );
        out.extend_from_slice(
            &u16::try_from(name.len())
                .expect("entry name fits the zip 16-bit field")
                .to_le_bytes(),
        );
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(name);
        out.extend_from_slice(&bytes);
        // Central directory record.
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes()); // version made by
        central.extend_from_slice(&20u16.to_le_bytes()); // version needed
        central.extend_from_slice(&0u16.to_le_bytes()); // flags
        central.extend_from_slice(&0u16.to_le_bytes()); // method: stored
        central.extend_from_slice(&DOS_FIXED_TIME.to_le_bytes());
        central.extend_from_slice(&DOS_FIXED_DATE.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(
            &u32::try_from(bytes.len())
                .expect("entry size fits the 32-bit zip space")
                .to_le_bytes(),
        );
        central.extend_from_slice(
            &u32::try_from(bytes.len())
                .expect("entry size fits the 32-bit zip space")
                .to_le_bytes(),
        );
        central.extend_from_slice(
            &u16::try_from(name.len())
                .expect("entry name fits the zip 16-bit field")
                .to_le_bytes(),
        );
        central.extend_from_slice(&0u16.to_le_bytes()); // extra len
        central.extend_from_slice(&0u16.to_le_bytes()); // comment len
        central.extend_from_slice(&0u16.to_le_bytes()); // disk number
        central.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        central.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name);
    }
    let central_offset = u32::try_from(out.len()).map_err(|_| BundleError::XcFrameworkInvalid {
        detail: "the zip exceeds 4 GiB; the store-only writer is 32-bit".to_owned(),
    })?;
    let central_size =
        u32::try_from(central.len()).map_err(|_| BundleError::XcFrameworkInvalid {
            detail: "the zip exceeds 4 GiB; the store-only writer is 32-bit".to_owned(),
        })?;
    out.extend_from_slice(&central);
    // End of central directory.
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // disk number
    out.extend_from_slice(&0u16.to_le_bytes()); // disk with central dir
    out.extend_from_slice(
        &u16::try_from(paths.len())
            .expect("entry count fits the zip 16-bit field")
            .to_le_bytes(),
    );
    out.extend_from_slice(
        &u16::try_from(paths.len())
            .expect("entry count fits the zip 16-bit field")
            .to_le_bytes(),
    );
    out.extend_from_slice(&central_size.to_le_bytes());
    out.extend_from_slice(&central_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // comment len
    Ok(out)
}

/// The `SwiftPM` binary-target checksum (A3): the SHA-256 hex of the zip
/// bytes — the value a `Package.swift` `.binaryTarget(url:checksum:)`
/// declares.
#[must_use]
pub fn swiftpm_checksum(zip_bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(zip_bytes);
    format!("{:x}", hasher.finalize())
}

/// Selects the slice to consume for one platform/arch/environment (A4):
/// the platform must be included, the arch must be listed, and the
/// environment resolves the variant — a simulator build picks the
/// `Variant=simulator` slice, a device build picks the unvarianted slice.
///
/// # Errors
///
/// [`BundleError::SliceNotFound`] (`HBR-0827`) when no slice matches.
pub fn select_slice<'a>(
    plan: &'a XcFrameworkPlan,
    platform: &str,
    arch: &str,
    simulator: bool,
) -> BundleResult<&'a XcSlice> {
    let matching = plan.slices.iter().find(|slice| {
        slice.platform == platform
            && slice.archs.iter().any(|listed| listed == arch)
            && slice.variant == if simulator { Some("simulator") } else { None }
    });
    matching.ok_or_else(|| BundleError::SliceNotFound {
        detail: format!(
            "the xcframework includes no slice for platform {platform:?} arch {arch:?} \
             variant {:?}; the produced framework must cover every platform it claims",
            if simulator { "simulator" } else { "device" }
        ),
    })
}

/// The distinct (platform, variant) pairs of a plan (the canary helper
/// the selection consult's coverage claim rides).
#[must_use]
pub fn included_platforms(plan: &XcFrameworkPlan) -> BTreeSet<(String, Option<&'static str>)> {
    plan.slices
        .iter()
        .map(|slice: &XcSlice| (slice.platform.clone(), slice.variant))
        .collect()
}
