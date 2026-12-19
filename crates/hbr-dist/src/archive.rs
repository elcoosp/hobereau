//! The xcarchive producer (HM-83 slice a): lay out an `.xcarchive` over
//! the deep-sealed app — the archive `Info.plist`, the product copy and
//! the dSYM inclusion — deterministically, with the fixed clock seam
//! carrying the creation date (C.3: no wall clock inside keyed or
//! golden-pinned content).
//!
//! Plan pins, quoted verbatim from `milestones/HM-83.md`:
//!
//! > **A1** "archive produces an xcarchive whose Info.plist and layout
//! > match the oracle fixtures (golden)."

use std::path::Path;

use crate::error::{DistError, DistResult};

/// The archive format version the producer writes (the documented
/// `ArchiveVersion` of the Xcode archive Info.plist).
pub const ARCHIVE_VERSION: i64 = 2;

/// One xcarchive input: the assembled, deep-sealed app bundle and the
/// dSYM tree to include.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchiveSpec {
    /// The archive display name (`Name`), e.g. `MyApp`.
    pub name: String,
    /// The scheme the archive was built from (`Scheme`).
    pub scheme: String,
    /// The bundle identifier of the archived app
    /// (`ApplicationProperties.CFBundleIdentifier`).
    pub bundle_identifier: String,
    /// The marketing version (`CFBundleShortVersionString`).
    pub short_version: String,
    /// The build version (`CFBundleVersion`).
    pub bundle_version: String,
    /// The app bundle path relative to its parent (the copy source).
    pub app_dir: std::path::PathBuf,
    /// The dSYM bundle paths relative to their parent, included verbatim
    /// under `dSYMs/` (HM-48's `link_dsym` products).
    pub dsym_dirs: Vec<std::path::PathBuf>,
    /// The creation instant as UNIX seconds (the fixed clock; rendered
    /// as the ISO-8601 `CreationDate`, never a wall clock).
    pub created_unix: u64,
}

/// The archive layout the producer writes, rooted at the `.xcarchive`
/// directory: the `Info.plist`, `Products/Applications/<app>` and
/// `dSYMs/<dSYM>` entries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchiveLayout {
    /// The archive-root-relative files, sorted (the deterministic order
    /// the golden pins).
    pub files: Vec<String>,
}

/// Renders the archive `Info.plist` for the spec (the fixed clock
/// renders the ISO-8601 `CreationDate`; every key sorts through
/// `serde_json`'s `BTreeMap` into the canonical XML subset the repo's
/// plist writer uses).
///
/// # Errors
///
/// [`DistError::RequestInvalid`] when the creation instant overflows
/// the civil-date conversion.
pub fn archive_info_plist(spec: &ArchiveSpec) -> DistResult<String> {
    let created = iso8601(spec.created_unix)?;
    let plist = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
         \x20 <key>ApplicationProperties</key>\n\
         \x20 <dict>\n\
         \x20   <key>ApplicationPath</key>\n\
         \x20   <string>Applications/{app}</string>\n\
         \x20   <key>CFBundleIdentifier</key>\n\
         \x20   <string>{identifier}</string>\n\
         \x20   <key>CFBundleShortVersionString</key>\n\
         \x20   <string>{short}</string>\n\
         \x20   <key>CFBundleVersion</key>\n\
         \x20   <string>{build}</string>\n\
         \x20 </dict>\n\
         \x20 <key>ArchiveVersion</key>\n\
         \x20 <integer>{version}</integer>\n\
         \x20 <key>CreationDate</key>\n\
         \x20 <date>{created}</date>\n\
         \x20 <key>Name</key>\n\
         \x20 <string>{name}</string>\n\
         \x20 <key>Scheme</key>\n\
         \x20 <string>{scheme}</string>\n\
         </dict>\n\
         </plist>\n",
        app = app_display_name(&spec.app_dir),
        identifier = spec.bundle_identifier,
        short = spec.short_version,
        build = spec.bundle_version,
        version = ARCHIVE_VERSION,
        name = spec.name,
        scheme = spec.scheme,
    );
    Ok(plist)
}

/// The `.app` display name of the archived app (the last path segment).
fn app_display_name(app_dir: &Path) -> String {
    app_dir
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .unwrap_or("Application.app")
        .to_owned()
}

/// The archive layout for the spec: every file the producer writes,
/// archive-root-relative and sorted (A1's deterministic layout). The app
/// copy lands under `Products/Applications/`, the dSYMs under `dSYMs/`.
#[must_use]
pub fn archive_layout(spec: &ArchiveSpec) -> ArchiveLayout {
    let mut files = vec![
        "Info.plist".to_owned(),
        format!("Products/Applications/{}", app_display_name(&spec.app_dir)),
    ];
    for dsym in &spec.dsym_dirs {
        let name = dsym
            .file_name()
            .and_then(std::ffi::OsStr::to_str)
            .unwrap_or("App.dSYM")
            .to_owned();
        files.push(format!("dSYMs/{name}"));
    }
    files.sort();
    ArchiveLayout { files }
}

/// Copies the archive tree to `archive_dir` per [`archive_layout`]: the
/// rendered `Info.plist`, the app bundle copy and the dSYM copies. The
/// copy is byte-faithful (the seal survives: the copy is pre-signed
/// content, re-sealing is the caller's decision through the HM-82 pass).
///
/// # Errors
///
/// [`DistError::RequestInvalid`] when the sources are unreadable or the
/// writes fail (the archive inputs must exist and be complete).
pub fn write_archive(archive_dir: &Path, spec: &ArchiveSpec) -> DistResult<ArchiveLayout> {
    let plist = archive_info_plist(spec)?;
    write_file(archive_dir, "Info.plist", plist.as_bytes())?;
    let app_name = app_display_name(&spec.app_dir);
    copy_tree(
        &spec.app_dir,
        &archive_dir
            .join("Products")
            .join("Applications")
            .join(&app_name),
    )?;
    for dsym in &spec.dsym_dirs {
        let name = dsym
            .file_name()
            .and_then(std::ffi::OsStr::to_str)
            .ok_or_else(|| DistError::RequestInvalid {
                detail: "the dSYM path carries no file name".to_owned(),
            })?
            .to_owned();
        copy_tree(dsym, &archive_dir.join("dSYMs").join(&name))?;
    }
    Ok(archive_layout(spec))
}

/// Writes one archive-root-relative file, creating the parents.
fn write_file(archive_dir: &Path, rel: &str, bytes: &[u8]) -> DistResult<()> {
    let path = archive_dir.join(rel);
    let parent = path.parent().ok_or_else(|| DistError::RequestInvalid {
        detail: format!("the archive path {rel} has no parent directory"),
    })?;
    std::fs::create_dir_all(parent).map_err(|error| DistError::RequestInvalid {
        detail: format!(
            "the archive parent {} is unwritable: {error}",
            parent.display()
        ),
    })?;
    std::fs::write(&path, bytes).map_err(|error| DistError::RequestInvalid {
        detail: format!("the archive file {rel} is unwritable: {error}"),
    })
}

/// Copies a directory tree byte-faithfully (files, nested directories;
/// symlinks are copied as links where the platform carries them, never
/// followed out of the tree).
fn copy_tree(source: &Path, target: &Path) -> DistResult<()> {
    let entries = hbr_fs::walk_sorted(source).map_err(|error| DistError::RequestInvalid {
        detail: format!(
            "the archive source {} is unreadable: {error}",
            source.display()
        ),
    })?;
    for token in &entries {
        let from = source.join(token.as_path());
        let to = target.join(token.as_path());
        let metadata =
            std::fs::symlink_metadata(&from).map_err(|error| DistError::RequestInvalid {
                detail: format!(
                    "the archive source entry {} is unreadable: {error}",
                    from.display()
                ),
            })?;
        if metadata.is_dir() {
            std::fs::create_dir_all(&to).map_err(|error| DistError::RequestInvalid {
                detail: format!(
                    "the archive directory {} is unwritable: {error}",
                    to.display()
                ),
            })?;
        } else if metadata.is_symlink() {
            #[cfg(unix)]
            {
                let link =
                    std::fs::read_link(&from).map_err(|error| DistError::RequestInvalid {
                        detail: format!(
                            "the archive link {} is unreadable: {error}",
                            from.display()
                        ),
                    })?;
                if let Some(parent) = to.parent() {
                    std::fs::create_dir_all(parent).map_err(|error| DistError::RequestInvalid {
                        detail: format!(
                            "the archive directory {} is unwritable: {error}",
                            parent.display()
                        ),
                    })?;
                }
                std::os::unix::fs::symlink(&link, &to).map_err(|error| {
                    DistError::RequestInvalid {
                        detail: format!("the archive link {} is unwritable: {error}", to.display()),
                    }
                })?;
            }
        } else {
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent).map_err(|error| DistError::RequestInvalid {
                    detail: format!(
                        "the archive directory {} is unwritable: {error}",
                        parent.display()
                    ),
                })?;
            }
            let bytes = std::fs::read(&from).map_err(|error| DistError::RequestInvalid {
                detail: format!(
                    "the archive source file {} is unreadable: {error}",
                    from.display()
                ),
            })?;
            std::fs::write(&to, &bytes).map_err(|error| DistError::RequestInvalid {
                detail: format!("the archive file {} is unwritable: {error}", to.display()),
            })?;
        }
    }
    Ok(())
}

/// Renders the ISO-8601 UTC instant (`YYYY-MM-DDTHH:MM:SSZ`) of the
/// fixed UNIX clock — the civil conversion the `CreationDate` needs,
/// computed without any wall clock.
///
/// # Errors
///
/// [`DistError::RequestInvalid`] when the instant overflows the civil
/// conversion (absurd clocks).
pub fn iso8601(unix: u64) -> DistResult<String> {
    let days = i64::try_from(unix / 86_400).map_err(|_| DistError::RequestInvalid {
        detail: format!("the creation instant {unix} overflows the civil conversion"),
    })?;
    let seconds_of_day = unix % 86_400;
    // The civil-from-days algorithm (Howard Hinnant's public-domain
    // formulation), so leap years and eras convert without a wall clock.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    let (hour, minute, second) = (
        seconds_of_day / 3600,
        (seconds_of_day % 3600) / 60,
        seconds_of_day % 60,
    );
    Ok(format!(
        "{year:04}-{m:02}-{d:02}T{hour:02}:{minute:02}:{second:02}Z"
    ))
}

#[cfg(test)]
mod tests {
    use super::{ARCHIVE_VERSION, iso8601};

    #[test]
    fn the_civil_conversion_is_utc_exact() {
        // 2026-01-01T00:00:00Z and a leap-day instant.
        assert_eq!(
            iso8601(1_767_225_600).as_deref(),
            Ok("2026-01-01T00:00:00Z")
        );
        assert_eq!(
            iso8601(951_782_400).as_deref(),
            Ok("2000-02-29T00:00:00Z"),
            "the leap day converts"
        );
        assert_eq!(
            iso8601(1_767_229_661).as_deref(),
            Ok("2026-01-01T01:07:41Z"),
            "the time of day converts"
        );
        assert_eq!(
            iso8601(0).as_deref(),
            Ok("1970-01-01T00:00:00Z"),
            "the epoch converts"
        );
        assert_eq!(
            ARCHIVE_VERSION, 2,
            "the archive version is the documented 2"
        );
    }
}
