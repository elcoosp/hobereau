//! The Mach-O slice reader (HM-84 A2): the thin and fat header shapes
//! plus the load commands that declare the target platform — the real
//! bytes a framework binary carries, no `lipo`/`otool` invocation.
//! The simulator platforms (`ios-simulator`, `tvos-simulator`,
//! `watchos-simulator`, `visionos-simulator`) are what the preflight
//! reports inside device frameworks.

/// The 64-bit little-endian `Mach-O` magic (`MH_MAGIC_64`).
const MH_MAGIC_64: u32 = 0xfeed_facf;
/// The 32-bit little-endian `Mach-O` magic (`MH_MAGIC`).
const MH_MAGIC: u32 = 0xfeed_face;
/// `LC_BUILD_VERSION`: the platform field follows the command size.
const LC_BUILD_VERSION: u32 = 0x25;
/// The `LC_VERSION_MIN_*` commands whose platform the command implies.
const LC_VERSION_MIN_MACOSX: u32 = 0x10;
const LC_VERSION_MIN_IPHONEOS: u32 = 0x11;
const LC_VERSION_MIN_TVOS: u32 = 0x12;
const LC_VERSION_MIN_WATCHOS: u32 = 0x13;

/// One slice of a Mach-O image: the architecture, the declared target
/// platform and whether that platform is a simulator.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MachOSlice {
    /// The `cputype` the slice declares.
    pub cputype: u32,
    /// The architecture name (`arm64`, `x86_64`, …).
    pub arch: String,
    /// The platform the load commands declare.
    pub platform: u32,
    /// The platform name (`iphoneos`, `ios-simulator`, …).
    pub platform_name: String,
    /// Whether the platform is a simulator platform.
    pub is_simulator: bool,
}

/// The architecture name of a `cputype` (the ABI values).
fn arch_name(cputype: u32) -> String {
    match cputype {
        7 => "x86".to_owned(),
        0x0100_0007 => "x86_64".to_owned(),
        12 => "arm".to_owned(),
        0x0100_000C => "arm64".to_owned(),
        0x0200_000C => "arm64_32".to_owned(),
        other => format!("cputype({other:#x})"),
    }
}

/// The platform name of a Mach-O platform value (the `MachO.h`
/// `PLATFORM_*` values).
fn platform_name(platform: u32) -> String {
    match platform {
        1 => "macosx".to_owned(),
        2 => "iphoneos".to_owned(),
        3 => "tvos".to_owned(),
        4 => "watchos".to_owned(),
        5 => "bridgeos".to_owned(),
        6 => "mac-catalyst".to_owned(),
        7 => "ios-simulator".to_owned(),
        8 => "tvos-simulator".to_owned(),
        9 => "watchos-simulator".to_owned(),
        10 => "driverkit".to_owned(),
        11 => "visionos".to_owned(),
        12 => "visionos-simulator".to_owned(),
        other => format!("platform({other})"),
    }
}

/// Whether the platform value is a simulator platform.
#[must_use]
pub fn is_simulator_platform(platform: u32) -> bool {
    matches!(platform, 7 | 8 | 9 | 12)
}

/// Reads every slice of a Mach-O image: a fat image yields one entry
/// per `fat_arch` member (each member's own load commands declare its
/// platform), a thin image its single platform. A payload that is not
/// a Mach-O image yields no slices.
#[must_use]
pub fn slices(bytes: &[u8]) -> Vec<MachOSlice> {
    let (Some(magic), true) = (read_u32_le(bytes, 0), bytes.len() >= 32) else {
        return Vec::new();
    };
    match magic {
        // The fat header fields are big-endian, so the LE read of the
        // on-disk `CA FE BA BE` is the byte-swapped value.
        0xbeba_feca => fat_slices(bytes),
        MH_MAGIC_64 | MH_MAGIC => vec![thin_slice(bytes, magic == MH_MAGIC_64)],
        _ => Vec::new(),
    }
}

/// The slices of a fat image (big-endian fat header, each member a
/// thin image at its declared offset).
fn fat_slices(bytes: &[u8]) -> Vec<MachOSlice> {
    let Some(count) = read_u32_be(bytes, 4) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for index in 0..count {
        let Some(step) = index.checked_mul(20) else {
            break;
        };
        let base = 8 + step as usize;
        let Some(cputype) = read_u32_be(bytes, base) else {
            break;
        };
        let Some(offset) = read_u32_be(bytes, base + 8) else {
            break;
        };
        let Some(size) = read_u32_be(bytes, base + 12) else {
            break;
        };
        let start = offset as usize;
        let end = start.saturating_add(size as usize);
        let Some(member) = bytes.get(start..end) else {
            break;
        };
        let Some(member_magic) = read_u32_le(member, 0) else {
            break;
        };
        if member_magic == MH_MAGIC_64 || member_magic == MH_MAGIC {
            let mut slice = thin_slice(member, member_magic == MH_MAGIC_64);
            slice.cputype = cputype;
            slice.arch = arch_name(cputype);
            found.push(slice);
        }
    }
    found
}

/// The slice of one thin image: the header's cputype plus the platform
/// the load commands declare (`LC_BUILD_VERSION` carries it; the
/// `LC_VERSION_MIN_*` commands imply it).
fn thin_slice(bytes: &[u8], is_64: bool) -> MachOSlice {
    let cputype = read_u32_le(bytes, 4).unwrap_or(0);
    let ncmds = read_u32_le(bytes, 16).unwrap_or(0);
    let mut platform = 0u32;
    let mut at = if is_64 { 32usize } else { 28usize };
    for _ in 0..ncmins(ncmds) {
        let Some(cmd) = read_u32_le(bytes, at) else {
            break;
        };
        let Some(cmdsize) = read_u32_le(bytes, at + 4) else {
            break;
        };
        match cmd {
            LC_BUILD_VERSION => {
                platform = read_u32_le(bytes, at + 8).unwrap_or(0);
            }
            LC_VERSION_MIN_MACOSX => platform = 1,
            LC_VERSION_MIN_IPHONEOS => platform = 2,
            LC_VERSION_MIN_TVOS => platform = 3,
            LC_VERSION_MIN_WATCHOS => platform = 4,
            _ => {}
        }
        if platform != 0 {
            break;
        }
        at = at.saturating_add(cmdsize as usize);
    }
    MachOSlice {
        cputype,
        arch: arch_name(cputype),
        platform,
        platform_name: platform_name(platform),
        is_simulator: is_simulator_platform(platform),
    }
}

/// The load-command walk bound (a hostile header cannot spin the walk).
fn ncmins(ncmds: u32) -> u32 {
    ncmds.min(1024)
}

/// The little-endian `u32` at `offset`, if the bytes are there.
fn read_u32_le(bytes: &[u8], offset: usize) -> Option<u32> {
    let chunk = bytes.get(offset..offset + 4)?;
    Some(u32::from_le_bytes(chunk.try_into().ok()?))
}

/// The big-endian `u32` at `offset`, if the bytes are there.
fn read_u32_be(bytes: &[u8], offset: usize) -> Option<u32> {
    let chunk = bytes.get(offset..offset + 4)?;
    Some(u32::from_be_bytes(chunk.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::slices;

    /// A minimal thin arm64 image declaring the given platform.
    fn thin(platform: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&0xfeed_facf_u32.to_le_bytes());
        bytes.extend_from_slice(&0x0100_000Cu32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&6u32.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&32u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes()); // 64-bit header pad to 32
        bytes.extend_from_slice(&0x25u32.to_le_bytes());
        bytes.extend_from_slice(&32u32.to_le_bytes());
        bytes.extend_from_slice(&platform.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes
    }

    #[test]
    fn the_thin_header_declares_the_platform() {
        let slice = &slices(&thin(7))[0];
        assert_eq!(slice.arch, "arm64");
        assert_eq!(slice.platform_name, "ios-simulator");
        assert!(slice.is_simulator);
        let device = &slices(&thin(2))[0];
        assert_eq!(device.platform_name, "iphoneos");
        assert!(!device.is_simulator);
    }

    #[test]
    fn the_fat_header_yields_one_slice_per_member() {
        // The fat layout: the big-endian header, the member table (the
        // offsets point past it), then the members themselves.
        let header_len = 8 + 2 * 20;
        let member_a = thin(1);
        let member_b = thin(7);
        let mut rebuilt: Vec<u8> = Vec::new();
        rebuilt.extend_from_slice(&0xcafe_babe_u32.to_be_bytes());
        rebuilt.extend_from_slice(&2u32.to_be_bytes());
        let offsets = [
            (0x0100_0007u32, header_len, &member_a),
            (0x0100_000Cu32, header_len + member_a.len(), &member_b),
        ];
        for (cputype, offset, member) in offsets {
            let offset = u32::try_from(offset).expect("the fixture fits u32");
            let size = u32::try_from(member.len()).expect("the fixture fits u32");
            rebuilt.extend_from_slice(&cputype.to_be_bytes());
            rebuilt.extend_from_slice(&0u32.to_be_bytes());
            rebuilt.extend_from_slice(&offset.to_be_bytes());
            rebuilt.extend_from_slice(&size.to_be_bytes());
            rebuilt.extend_from_slice(&12u32.to_be_bytes());
        }
        rebuilt.extend_from_slice(&member_a);
        rebuilt.extend_from_slice(&member_b);
        let found = slices(&rebuilt);
        assert_eq!(found.len(), 2, "one slice per fat member");
        assert_eq!(found[0].arch, "x86_64");
        assert!(!found[0].is_simulator);
        assert_eq!(found[1].arch, "arm64");
        assert!(found[1].is_simulator);
    }

    #[test]
    fn a_non_macho_payload_yields_no_slices() {
        assert_eq!(slices(b"plain text\n").len(), 0, "text carries no slices");
        assert_eq!(slices(b"").len(), 0, "empty bytes carry no slices");
    }
}
