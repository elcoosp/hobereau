//! `LC_LINKER_OPTION` autolink support (HM-49 A4): the scan of the
//! request's object inputs for the autolink entries clang embeds
//! (`@import`-style link hints), the per-backend capability probe over
//! the entries, and the mergeable-libraries refusal — a backend that
//! would silently drop an autolink entry is refused, not driven (the
//! link would miss frameworks the code requires).
//!
//! The scan reads the REAL object bytes the request declares and parses
//! them with the approved `object` crate's load-command reader (§5.5's
//! Mach-O inspection face) — no recorded-fixture stand-in.

use crate::error::{LinkError, LinkResult};
use crate::linker::LinkerId;
use crate::request::LinkRequest;
use std::path::Path;

/// One `LC_LINKER_OPTION` autolink entry: the raw option string clang
/// embedded (ld64 pairs the strings into flags — `"-framework"` then
/// `"Foo"` for a `@import Foo;`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutolinkEntry {
    /// The object the entry rides (repo-relative).
    pub object: String,
    /// The option string, exactly as embedded.
    pub option: String,
}

/// Parses the `LC_LINKER_OPTION` entries out of one Mach-O object's bytes
/// with the `object` crate (the same load-command walk the HM-48 UUID
/// parity check uses; `LC_LINKER_OPTION` is plain `0x2D`, not
/// `LC_REQ_DYLD`-tagged). The command payload is `count` concatenated
/// NUL-terminated strings (the LLVM/object-crate `LinkerOptionCommand`
/// layout).
///
/// # Errors
///
/// [`LinkError::OutputInvalid`] (`HBR-0706`) when the bytes are not a
/// parseable Mach-O or a linker-option command is malformed — a strict
/// reader, never a silent skip (P2).
pub fn linker_option_strings(bytes: &[u8]) -> LinkResult<Vec<String>> {
    // The `parse` face is the TRAIT method (the HM-48 gotcha): the trait
    // is imported locally so the raw-byte call reads directly.
    use object::read::macho::MachHeader as _;
    let header =
        object::macho::MachHeader64::<object::Endianness>::parse(bytes, 0).map_err(|e| {
            LinkError::OutputInvalid {
                detail: format!("not a parseable Mach-O: {e}"),
            }
        })?;
    let endian = header.endian().map_err(|e| LinkError::OutputInvalid {
        detail: format!("unreadable endianness: {e}"),
    })?;
    let mut commands =
        header
            .load_commands(endian, bytes, 0)
            .map_err(|e| LinkError::OutputInvalid {
                detail: format!("unreadable load commands: {e}"),
            })?;
    let mut options = Vec::new();
    while let Some(command) = commands.next().map_err(|e| LinkError::OutputInvalid {
        detail: format!("unreadable load command: {e}"),
    })? {
        if command.cmd() == object::macho::LC_LINKER_OPTION {
            let parsed: &object::macho::LinkerOptionCommand<object::Endianness> =
                command.data().map_err(|e| LinkError::OutputInvalid {
                    detail: format!("unreadable LC_LINKER_OPTION: {e}"),
                })?;
            let count = usize::try_from(parsed.count.get(endian)).unwrap_or(usize::MAX);
            let cmdsize = usize::try_from(parsed.cmdsize.get(endian)).unwrap_or(0);
            let payload =
                command
                    .raw_data()
                    .get(12..cmdsize)
                    .ok_or_else(|| LinkError::OutputInvalid {
                        detail: format!(
                            "the LC_LINKER_OPTION cmdsize {cmdsize} does not bound its string \
                         payload"
                        ),
                    })?;
            let strings: Vec<String> = payload
                .split(|byte| *byte == 0)
                .filter(|part| !part.is_empty())
                .map(|part| String::from_utf8_lossy(part).to_string())
                .collect();
            if strings.len() != count {
                return Err(LinkError::OutputInvalid {
                    detail: format!(
                        "the LC_LINKER_OPTION declares {count} strings but carries {}",
                        strings.len()
                    ),
                });
            }
            options.extend(strings);
        }
    }
    Ok(options)
}

/// Scans every object input the request declares for `LC_LINKER_OPTION`
/// autolink entries, reading the REAL bytes under the worktree root
/// (HM-49 A4). Archives are not scanned: ld64 honors the entries from
/// the objects it is handed directly, and the request's inputs are the
/// object face.
///
/// # Errors
///
/// [`LinkError::OutputInvalid`] (`HBR-0706`) when an input's bytes are
/// missing or not a parseable Mach-O (the strict-reader culture), or
/// [`LinkError::LinkOrderInvalid`]-adjacent token errors surface as
/// `HBR-0701` for a non-token input path.
pub fn scan_autolink_entries(root: &Path, req: &LinkRequest) -> LinkResult<Vec<AutolinkEntry>> {
    let mut entries = Vec::new();
    for input in &req.inputs {
        let rel = input.token.as_path().display().to_string();
        let bytes = std::fs::read(root.join(input.token.as_path())).map_err(|e| {
            LinkError::OutputInvalid {
                detail: format!("{rel}: {e}"),
            }
        })?;
        for option in linker_option_strings(&bytes)? {
            entries.push(AutolinkEntry {
                object: rel.clone(),
                option,
            });
        }
    }
    Ok(entries)
}

/// The per-backend `LC_LINKER_OPTION` capability (HM-49 scope: "probe
/// whether the selected linker honors them"): ld64 honors the entries —
/// its own autolinking mechanism, verified against ld64's `Options.cpp`
/// (the source this crate's flag spellings cite); peregrine's v0.22
/// contract does not document consuming them (the recorded gap
/// `pgr-linker-option`), so driving peregrine with autolink-carrying
/// objects would silently miss frameworks.
#[must_use]
pub fn honors_autolink(linker: LinkerId) -> bool {
    match linker {
        LinkerId::Ld64 => true,
        LinkerId::Peregrine => false,
    }
}

/// The autolink decision (HM-49 A4): `Ok` when the selected linker
/// honors the entries (or the request carries none); otherwise the typed
/// [`LinkError::AutolinkUnsupported`] (`HBR-0727`) naming the entries
/// and the refusing backend.
///
/// # Errors
///
/// [`LinkError::AutolinkUnsupported`] (`HBR-0727`).
pub fn autolink_decision(entries: &[AutolinkEntry], linker: LinkerId) -> Result<(), LinkError> {
    if entries.is_empty() || honors_autolink(linker) {
        return Ok(());
    }
    let named = entries
        .iter()
        .map(|entry| format!("{}: {:?}", entry.object, entry.option))
        .collect::<Vec<_>>()
        .join(", ");
    Err(LinkError::AutolinkUnsupported {
        detail: format!(
            "the {} backend does not honor the objects' LC_LINKER_OPTION autolink entries \
             ({} entr{}: {})",
            linker,
            entries.len(),
            if entries.len() == 1 { "y" } else { "ies" },
            named
        ),
    })
}

/// The mergeable-libraries decision (HM-49 scope: "mergeable libraries
/// refused with a typed reason when unsupported"): phase 1's capability
/// table does not carry the merged-binary workflow for either backend —
/// ld64 needs the real-tool probe to pin the mergeable-libraries spelling
/// (a T3-tier result, C.7: never faked), peregrine's v0.22 contract does
/// not document one — so a request that sets
/// [`LinkRequest::mergeable_libraries`] is refused with the typed
/// [`LinkError::MergeableUnsupported`] (`HBR-0728`) naming the backend.
///
/// # Errors
///
/// [`LinkError::MergeableUnsupported`] (`HBR-0728`).
pub fn mergeable_decision(req: &LinkRequest, linker: LinkerId) -> Result<(), LinkError> {
    if !req.mergeable_libraries {
        return Ok(());
    }
    Err(LinkError::MergeableUnsupported {
        detail: format!(
            "the {linker} backend does not carry the merged-binary capability the request \
             asked for"
        ),
    })
}
