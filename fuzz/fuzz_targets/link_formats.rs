//! HM-118 fuzz target: the link-time binary readers
//! (`hbr_link::read_archive`, `hbr_link::read_fat`,
//! `hbr_link::decode_dependency_info`).
//!
//! Real public seams over untrusted binary formats — ar archives, fat
//! Mach-O containers and Apple linker `-dependency_info` records. Every
//! broken shape refuses through the typed `LinkError` variants
//! (`ArchiveInvalid`, `FatContainerInvalid`, `DependencyInfoInvalid`);
//! the HM-118 slice-count cap (A2) is part of the exercised surface.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = hbr_link::read_archive(data);
    let _ = hbr_link::read_fat(data);
    let _ = hbr_link::decode_dependency_info(data);
});
