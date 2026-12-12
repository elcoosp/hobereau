//! The Swift back-deployment library table (HM-67 scope: "backdeploy
//! Swift libraries"): which Swift runtime dylibs a deployment target's
//! OS does NOT ship — `libswift_Concurrency.dylib` shipped in the OS
//! from iOS/tvOS 15.0, watchOS 8.0 and macOS 12.0; visionOS shipped it
//! from its first release. A target below its platform's threshold
//! back-deploys the library (the caller embeds the staged dylib into the
//! bundle's frameworks directory and weak-links it); at-or-above targets
//! embed nothing. An unparsable deployment target fails closed
//! (`HBR-0632`) and Mac Catalyst is HM-71's row — never a guess.

use hbr_model::Platform;

use crate::error::{CompileError, CompileResult};

/// The Swift runtime dylibs a deployment target's OS does not ship (the
/// back-deployment set). Empty = the OS ships every referenced Swift
/// runtime library; embed nothing.
///
/// # Errors
///
/// [`CompileError::BackdeployTargetInvalid`] (`HBR-0632`) for an
/// unparsable deployment target or a platform outside the table (Mac
/// Catalyst included — HM-71 owns its policy).
pub fn backdeploy_swift_libraries(
    platform: Platform,
    min_os: &str,
) -> CompileResult<&'static [&'static str]> {
    let threshold: (u64, u64) = match platform {
        Platform::Ios | Platform::TvOs => (15, 0),
        Platform::WatchOs => (8, 0),
        Platform::MacOs => (12, 0),
        // visionOS shipped the concurrency runtime from its first
        // release: every target is at-or-above.
        Platform::VisionOs => (0, 0),
        Platform::Catalyst => {
            return Err(CompileError::BackdeployTargetInvalid {
                detail: "the Mac Catalyst back-deployment policy is not taught yet (HM-71); \
                         refuse, never an iOS-shaped guess"
                    .to_owned(),
            });
        }
    };
    let target = parse_version(min_os)?;
    if target >= threshold {
        Ok(&[])
    } else {
        Ok(BACKDEPLOY_SWIFT_LIBRARIES)
    }
}

/// The back-deploying Swift runtime dylibs (the concurrency library, the
/// one library whose OS-shipping threshold postdates the others' — the
/// table extends append-only when a new runtime library back-deploys).
const BACKDEPLOY_SWIFT_LIBRARIES: &[&str] = &["libswift_Concurrency.dylib"];

/// Parses a dotted numeric version (`"14.5"`, `"15.0"`) into its first
/// two components; missing components read as zero (`"15"` = `15.0`).
fn parse_version(min_os: &str) -> CompileResult<(u64, u64)> {
    let mut components = min_os.split('.');
    let major = components.next().unwrap_or("");
    let minor = components.next().unwrap_or("0");
    let parse = |component: &str| -> CompileResult<u64> {
        component
            .parse::<u64>()
            .map_err(|_| CompileError::BackdeployTargetInvalid {
                detail: format!("the deployment target {min_os:?} is not a dotted numeric version"),
            })
    };
    let major = parse(major)?;
    let minor = parse(minor)?;
    Ok((major, minor))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_thresholds_decide_the_backdeploy_set() {
        assert_eq!(
            backdeploy_swift_libraries(Platform::Ios, "14.5").expect("table"),
            &["libswift_Concurrency.dylib"]
        );
        assert!(
            backdeploy_swift_libraries(Platform::Ios, "15.0")
                .expect("table")
                .is_empty()
        );
        assert!(
            backdeploy_swift_libraries(Platform::VisionOs, "1.0")
                .expect("table")
                .is_empty()
        );
        let error =
            backdeploy_swift_libraries(Platform::Ios, "fourteen").expect_err("unparsable refused");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0632");
        let error =
            backdeploy_swift_libraries(Platform::Catalyst, "1.0").expect_err("catalyst refused");
        assert!(error.to_string().contains("HM-71"));
    }
}
