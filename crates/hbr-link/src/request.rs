//! The [`LinkRequest`], its typed [`LinkFlags`], the output kinds and the
//! shared ld64-shaped argv builder (docs/ARCHITECTURE.md §5.5).

use std::path::{Path, PathBuf};

use hbr_fs::PathToken;

use crate::error::{LinkError, LinkResult};

/// The §5.5 output kinds: `MH_EXECUTE | MH_DYLIB | MH_BUNDLE | -r`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputKind {
    /// `MH_EXECUTE`: a runnable executable.
    Execute,
    /// `MH_DYLIB`: a dynamic library (`-dylib`).
    Dylib,
    /// `MH_BUNDLE`: a loadable bundle (`-bundle`).
    Bundle,
    /// A relocatable object (`-r`).
    Relocatable,
}

impl OutputKind {
    /// The ld64 flag selecting this kind; `None` for executables (the ld
    /// default).
    #[must_use]
    pub const fn flag(self) -> Option<&'static str> {
        match self {
            OutputKind::Execute => None,
            OutputKind::Dylib => Some("-dylib"),
            OutputKind::Bundle => Some("-bundle"),
            OutputKind::Relocatable => Some("-r"),
        }
    }
}

/// One ld input: a repo-relative [`PathToken`] plus its content digest
/// (§5.5: "objects/archives (PathTokens+digests)").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkInput {
    /// The repo-relative input path.
    pub token: PathToken,
    /// The input's BLAKE3 digest (content identity, not a stat triple).
    pub digest: String,
}

/// The validated linker flag set (§5.5: typed `LinkFlags`). Flags enter
/// the system as strings and are checked against the known-flag table;
/// unknown flags are refused with a fix string, never silently dropped
/// (A4).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinkFlags {
    flags: Vec<String>,
}

impl LinkFlags {
    /// The phase-1 known-flag table (arity-0 ld64 flags). Extending it is
    /// the documented fix path for new flags (A4).
    pub const KNOWN: [&'static str; 3] = ["-dead_strip", "-ObjC", "-all_load"];

    /// The empty flag set.
    #[must_use]
    pub fn empty() -> Self {
        Self::default()
    }

    /// Validates `values` against the known-flag table.
    ///
    /// # Errors
    ///
    /// [`LinkError::UnknownFlag`] (`HBR-0702`) when a flag is outside
    /// [`LinkFlags::KNOWN`]; the remediation carries the fix string.
    pub fn parse(values: &[String]) -> LinkResult<Self> {
        for value in values {
            if !Self::KNOWN.contains(&value.as_str()) {
                return Err(LinkError::UnknownFlag {
                    flag: value.clone(),
                    fix: format!(
                        "use a flag from hbr-link's known-flag table ({}) or extend the table \
                         with a typed entry; unknown flags are refused, never silently dropped",
                        Self::KNOWN.join(", ")
                    ),
                });
            }
        }
        Ok(LinkFlags {
            flags: values.to_vec(),
        })
    }

    /// The validated flags, in request order.
    #[must_use]
    pub fn flags(&self) -> &[String] {
        &self.flags
    }

    /// `true` when no flags are set.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.flags.is_empty()
    }
}

/// One link invocation (§5.5): objects/archives as `(PathToken, digest)`
/// inputs, dylib/tbd references, the SDK root, platform + minos, the
/// output kind, typed [`LinkFlags`] and the output path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkRequest {
    /// What the linker produces.
    pub output_kind: OutputKind,
    /// The ordered object/archive inputs.
    pub inputs: Vec<LinkInput>,
    /// Dylib/tbd references (`-lSystem`, `-lFoo`, tbd paths).
    pub libraries: Vec<String>,
    /// The SDK root for `-syslibroot`, when a SDK was probed.
    pub sdk_root: Option<PathBuf>,
    /// The canonical platform name (`"macos"`).
    pub platform: String,
    /// The minimum deployment OS (`"13.0"`).
    pub min_os: String,
    /// The output path (absolute, under the worktree).
    pub output: PathBuf,
    /// The validated extra flags.
    pub flags: LinkFlags,
}

impl LinkRequest {
    /// Validates the request before any tool runs.
    ///
    /// # Errors
    ///
    /// [`LinkError::RequestInvalid`] (`HBR-0701`) when there are no inputs
    /// or the output path is empty.
    pub fn validate(&self) -> LinkResult<()> {
        if self.inputs.is_empty() {
            return Err(LinkError::RequestInvalid {
                detail: "the request carries no object/archive inputs".to_owned(),
            });
        }
        if self.output.as_os_str().is_empty() {
            return Err(LinkError::RequestInvalid {
                detail: "the output path is empty".to_owned(),
            });
        }
        Ok(())
    }
}

/// Builds the ld64-shaped argv (§2: "hobereau builds ld64-style argv and
/// hands it to `pgr`"): `tool -o <out>` first (so drivers can address
/// outputs), then the architecture/platform pair, the SDK root, the output
/// kind, the validated flags, the root-resolved inputs and the library
/// references.
#[must_use]
pub fn build_ld64_argv(tool: &Path, req: &LinkRequest, root: &Path) -> Vec<String> {
    let mut argv = vec![
        tool.display().to_string(),
        "-o".to_owned(),
        req.output.display().to_string(),
        "-arch".to_owned(),
        "arm64".to_owned(),
        // The SDK version rides the platform pair; phase 1 pins it to the
        // deployment minimum (§1: macOS arm64 only).
        "-platform_version".to_owned(),
        req.platform.clone(),
        req.min_os.clone(),
        req.min_os.clone(),
    ];
    if let Some(sdk) = &req.sdk_root {
        argv.push("-syslibroot".to_owned());
        argv.push(sdk.display().to_string());
    }
    if let Some(kind) = req.output_kind.flag() {
        argv.push(kind.to_owned());
    }
    argv.extend(req.flags.flags().iter().cloned());
    for input in &req.inputs {
        argv.push(root.join(input.token.as_path()).display().to_string());
    }
    argv.extend(req.libraries.iter().cloned());
    argv
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> LinkRequest {
        LinkRequest {
            output_kind: OutputKind::Dylib,
            inputs: vec![LinkInput {
                token: PathToken::new("build/obj/a.o").expect("valid token"),
                digest: "0".repeat(64),
            }],
            libraries: vec!["-lSystem".to_owned()],
            sdk_root: Some(PathBuf::from("/fake/sdk")),
            platform: "macos".to_owned(),
            min_os: "13.0".to_owned(),
            output: PathBuf::from("/fake/root/build/liba.dylib"),
            flags: LinkFlags::parse(&["-dead_strip".to_owned()]).expect("known flag"),
        }
    }

    #[test]
    fn argv_is_ld64_shaped_and_deterministic() {
        let req = request();
        let argv = build_ld64_argv(Path::new("/fake/ld"), &req, Path::new("/fake/root"));
        assert_eq!(
            argv,
            vec![
                "/fake/ld",
                "-o",
                "/fake/root/build/liba.dylib",
                "-arch",
                "arm64",
                "-platform_version",
                "macos",
                "13.0",
                "13.0",
                "-syslibroot",
                "/fake/sdk",
                "-dylib",
                "-dead_strip",
                "/fake/root/build/obj/a.o",
                "-lSystem",
            ],
            "§2/§5.5: ld64-style argv in a deterministic order"
        );
    }

    #[test]
    fn output_kinds_map_to_their_flags() {
        assert_eq!(OutputKind::Execute.flag(), None);
        assert_eq!(OutputKind::Dylib.flag(), Some("-dylib"));
        assert_eq!(OutputKind::Bundle.flag(), Some("-bundle"));
        assert_eq!(OutputKind::Relocatable.flag(), Some("-r"));
    }

    #[test]
    fn validation_rejects_empty_requests() {
        let mut req = request();
        req.inputs.clear();
        let error = req.validate().expect_err("no inputs");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0701");
        req.inputs = vec![LinkInput {
            token: PathToken::new("a.o").expect("token"),
            digest: "0".repeat(64),
        }];
        req.output = PathBuf::new();
        let error = req.validate().expect_err("empty output");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0701");
    }
}
