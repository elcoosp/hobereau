//! The per-platform link policy (HM-67): the data-driven tables that
//! derive one [`LinkRequest`](crate::LinkRequest)'s platform-specific
//! flags — the chained-fixups floor decision and the app-frameworks
//! rpath spelling — from the linker platform name, the deployment target
//! and the arch.
//!
//! The linker platform names are the ld64 `-platform_version` spellings
//! (`macos`, `ios`, `tvos`, `watchos`, `xros` and the `-simulator`
//! forms, the same derivation the HM-66 model owns). Mac Catalyst
//! (`ios-macabi`) is HM-71's row and refuses typed; every unknown name
//! refuses typed (`HBR-0734`) — never a macOS-shaped guess, never a
//! silent skip. The flag spellings are verified against ld64's
//! `Options.cpp` (the same source the typed [`LinkFlags`](crate::LinkFlags)
//! table cites).

use crate::error::{LinkError, LinkResult};
use crate::request::SearchPathKind;

/// The rpath a macOS (Contents-tree) app's executable needs to resolve
/// its embedded frameworks (`Contents/Frameworks/`).
pub const RPATH_FRAMEWORKS_CONTENTS: &str = "@executable_path/../Frameworks";

/// The rpath a flat iOS-family app's executable needs to resolve its
/// embedded frameworks (`<Name>.app/Frameworks/`).
pub const RPATH_FRAMEWORKS_FLAT: &str = "@executable_path/Frameworks";

/// The chained-fixups floor per linker platform name: the minimum
/// deployment target that supports `LC_DYLD_CHAINED_FIXUPS` (macOS 11,
/// iOS/tvOS 14, watchOS 7; xros shipped with chained fixups from its
/// first release). `(major, minor)`; `None` = every version qualifies.
fn chained_fixups_floor(platform: &str) -> Option<(u64, u64)> {
    match platform {
        // Catalyst binaries are macOS-platform binaries (HM-71): the
        // macos chained-fixups floor applies to ios-macabi too.
        "macos" | "ios-macabi" => Some((11, 0)),
        // ios and tvos share the 14.0 floor; xros qualifies everywhere.
        "ios" | "ios-simulator" | "tvos" | "tvos-simulator" => Some((14, 0)),
        "watchos" | "watchos-simulator" => Some((7, 0)),
        // xros qualifies at every target: it falls to the catch-all.
        _ => None,
    }
}

/// The linker platform names the policy knows (the `-platform_version`
/// spellings; Mac Catalyst is deliberately absent — HM-71 owns it).
pub const KNOWN_PLATFORMS: [&str; 10] = [
    "macos",
    "ios-macabi",
    "ios",
    "ios-simulator",
    "tvos",
    "tvos-simulator",
    "watchos",
    "watchos-simulator",
    "xros",
    "xros-simulator",
];

/// Parses a dotted numeric version (`"14.0"`, `"10.15"`) into its first
/// two components; `Err` for an unparsable target (fail closed — the
/// policy never guesses a floor comparison).
fn parse_version(min_os: &str) -> Result<(u64, u64), LinkError> {
    let mut parts = min_os.split('.');
    let major = parts.next().unwrap_or("");
    let minor = parts.next().unwrap_or("0");
    let parse = |component: &str| -> Result<u64, LinkError> {
        component
            .parse::<u64>()
            .map_err(|_| LinkError::PlatformFlagsRefused {
                detail: format!("the deployment target {min_os:?} is not a dotted numeric version"),
            })
    };
    let major = parse(major)?;
    let minor = parse(minor)?;
    Ok((major, minor))
}

/// The per-platform link flags for one request (HM-67 scope: "per-platform
/// link flags, chained-fixups floors"): the derived ld64 flag elements,
/// in canonical order. Today the table derives one flag —
/// `-fixup_chains`, emitted at-or-above the platform's chained-fixups
/// floor or for `arm64e` at any target — and every future per-platform
/// flag extends this function's table, keeping one canonical derivation.
///
/// The flags ride [`LinkRequest::platform_flags`](crate::LinkRequest);
/// [`build_ld64_argv`](crate::build_ld64_argv) emits them after the typed
/// flag set, before `-install_name`, so the argv (and the key preimage)
/// carries them.
///
/// # Errors
///
/// [`LinkError::PlatformFlagsRefused`] (`HBR-0734`) for a platform
/// outside [`KNOWN_PLATFORMS`] (Mac Catalyst included — HM-71 owns its
/// policy) or an unparsable deployment target.
pub fn platform_flags(platform: &str, min_os: &str, arch: &str) -> LinkResult<Vec<String>> {
    if !KNOWN_PLATFORMS.contains(&platform) {
        let fix = "use a canonical linker platform name from the policy table (macos, \
             ios-macabi, ios, ios-simulator, tvos, tvos-simulator, watchos, \
             watchos-simulator, xros, xros-simulator) or extend the table with its \
             owning milestone";
        return Err(LinkError::PlatformFlagsRefused {
            detail: format!("{platform:?} is outside the per-platform link policy; {fix}"),
        });
    }
    let target = parse_version(min_os)?;
    let mut flags = Vec::new();
    let at_or_above_floor = match chained_fixups_floor(platform) {
        // Every version qualifies.
        None => true,
        Some(floor) => target >= floor,
    };
    if at_or_above_floor || arch == "arm64e" {
        flags.push("-fixup_chains".to_owned());
    }
    Ok(flags)
}

/// The iOSSupport SDK-relative search paths a Catalyst link derives
/// from the macOS SDK (HM-71 A1): the frameworks and lib directories
/// under `System/iOSSupport/` (the iOS-availability overlay inside the
/// macOS SDK), in canonical order. `build_ld64_argv` emits them as
/// `-F`/`-L` value pairs against the request's SDK root — SDK-absolute,
/// so the key argv drops the pairs (the `-syslibroot` contract). The
/// include overlay (`System/iOSSupport/usr/include`) rides the same
/// SDK-relative table for the compile-side consults.
pub const IOSSUPPORT_SEARCH_PATHS: [(&str, SearchPathKind); 2] = [
    (
        "System/iOSSupport/System/Library/Frameworks",
        SearchPathKind::Framework,
    ),
    ("System/iOSSupport/usr/lib", SearchPathKind::Library),
];

/// The toolchain Swift runtime subdirectory
/// (`<toolchain>/usr/lib/swift/<subdir>`) for one linker platform name:
/// the directory carrying the platform's Swift compatibility archives and
/// runtime stubs. `None` for an unknown platform (no guessed directory —
/// the caller emits no search path).
#[must_use]
pub fn swift_runtime_subdir(platform: &str) -> Option<&'static str> {
    match platform {
        "macos" => Some("macosx"),
        "ios-macabi" => Some("maccatalyst"),
        "ios" => Some("iphoneos"),
        "ios-simulator" => Some("iphonesimulator"),
        "tvos" => Some("appletvos"),
        "tvos-simulator" => Some("appletvsimulator"),
        "watchos" => Some("watchos"),
        "watchos-simulator" => Some("watchsimulator"),
        "xros" => Some("xros"),
        "xros-simulator" => Some("xrsimulator"),
        _ => None,
    }
}

/// The app-frameworks rpath for one linker platform name (HM-67 scope:
/// "Frameworks rpaths"): the flat iOS-family app resolves its embedded
/// frameworks at `@executable_path/Frameworks` (the executable sits at
/// the bundle root), the macOS Contents-tree app at
/// `@executable_path/../Frameworks` (the executable sits in
/// `Contents/MacOS/`). `None` for a platform whose app shape carries no
/// frameworks slot decision of its own — the caller supplies explicit
/// rpaths there.
#[must_use]
pub fn app_frameworks_rpath(platform: &str) -> Option<&'static str> {
    match platform {
        // Catalyst apps are Contents-tree .app bundles (HM-71): the
        // executable sits in Contents/MacOS/ like macOS.
        "macos" | "ios-macabi" => Some(RPATH_FRAMEWORKS_CONTENTS),
        // The canonical platform names and the linker spellings both
        // resolve (visionos spells xros in the linker table).
        "ios" | "ios-simulator" | "tvos" | "tvos-simulator" | "watchos" | "watchos-simulator"
        | "visionos" | "visionos-simulator" | "xros" | "xros-simulator" => {
            Some(RPATH_FRAMEWORKS_FLAT)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floors_decide_the_fixup_chains_flag() {
        assert!(
            !platform_flags("macos", "10.15", "arm64")
                .expect("policy")
                .contains(&"-fixup_chains".to_owned())
        );
        assert!(
            platform_flags("macos", "11.0", "arm64")
                .expect("policy")
                .contains(&"-fixup_chains".to_owned())
        );
        assert!(
            platform_flags("xros", "1.0", "arm64")
                .expect("policy")
                .contains(&"-fixup_chains".to_owned())
        );
        // HM-71 admitted ios-macabi with the macOS floor; a genuinely
        // unknown platform still refuses.
        let error = platform_flags("ios-macabi-unknown", "13.0", "arm64")
            .expect_err("outside the policy table");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0734");
    }

    #[test]
    fn rpaths_follow_the_layout_families() {
        assert_eq!(
            app_frameworks_rpath("ios"),
            Some("@executable_path/Frameworks")
        );
        assert_eq!(
            app_frameworks_rpath("macos"),
            Some("@executable_path/../Frameworks")
        );
        // HM-71: Catalyst apps are Contents-tree shapes too.
        assert_eq!(
            app_frameworks_rpath("ios-macabi"),
            Some("@executable_path/../Frameworks")
        );
    }
}
