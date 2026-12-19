//! The typed linker-flag record (HM-37): `OTHER_LDFLAGS` tokens mapped
//! into [`LinkFlag`] variants, the arch and runpath settings as token
//! lists, and the refusal for every token outside the mapped set (A3:
//! "`OTHER_LDFLAGS` tokens map to typed `LinkFlags` or a refusal naming
//! the token").
//!
//! The parse rides the raw settings of one target (the strings the
//! importers lower); expansion stays HM-19's stack, so a `$(VAR)` token
//! is carried verbatim like any other. The mapped flag set is the v0.2
//! minimum; widening it is HM-45's settings-to-flags catalog (the refusal
//! remediation points there).

use std::collections::BTreeMap;

/// One typed `OTHER_LDFLAGS` token (HM-37 A3). The set covers the tokens
/// the hermetic v0.2 model acts on; anything else refuses naming the
/// token instead of silently passing it through. HM-113 adds the
/// `$(inherited)` anchor: every real Pods xcconfig layers its flags as
/// `$(inherited) -framework "Pod"`, so the anchor is meaningful data
/// (it survives to HM-19's expansion) rather than an unmapped flag, and
/// the two-token arguments lose their xcconfig double quotes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkFlag {
    /// `-l<name>`: link the library `<name>`.
    Library(String),
    /// `-framework <name>`: link the framework (required).
    Framework(String),
    /// `-weak_framework <name>`: link the framework (weak).
    WeakFramework(String),
    /// `-weak_library <path>`: link the library (weak).
    WeakLibrary(String),
    /// `-rpath <path>`: add a runtime search path.
    RPath(String),
    /// The `$(inherited)` inheritance anchor, carried verbatim for the
    /// HM-19 settings expansion (HM-113: the Pods layer shape).
    Inherited,
}

impl LinkFlag {
    /// A short rendering (`"framework Foundation"`, `"rpath @loader_path"`,
    /// `"lib stdc++"`) for dumps and messages.
    #[must_use]
    pub fn render(&self) -> String {
        match self {
            LinkFlag::Library(name) => format!("lib {name}"),
            LinkFlag::Framework(name) => format!("framework {name}"),
            LinkFlag::WeakFramework(name) => format!("weak-framework {name}"),
            LinkFlag::WeakLibrary(name) => format!("weak-library {name}"),
            LinkFlag::RPath(path) => format!("rpath {path}"),
            LinkFlag::Inherited => "inherited".to_owned(),
        }
    }
}

/// The typed linker surface of one target (HM-37 scope): the arch lists,
/// the runpath search paths and the mapped `OTHER_LDFLAGS` tokens.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinkFlags {
    /// `ARCHS` tokens, verbatim (`"$(ARCHS_STANDARD)"` stays a token).
    pub archs: Vec<String>,
    /// `VALID_ARCHS` tokens, verbatim.
    pub valid_archs: Vec<String>,
    /// `EXCLUDED_ARCHS` tokens, verbatim.
    pub excluded_archs: Vec<String>,
    /// `LD_RUNPATH_SEARCH_PATHS` entries, verbatim.
    pub runpath_search_paths: Vec<String>,
    /// The mapped `OTHER_LDFLAGS` tokens, in document order.
    pub ldflags: Vec<LinkFlag>,
}

/// The refusal for one token outside the mapped linker-flag set (A3's
/// "or a refusal naming the token"): the setting it came from and the
/// offending token. The importer maps this into its registered
/// diagnostic; the model never refuses on its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkFlagsRefusal {
    /// The build setting the token came from (`OTHER_LDFLAGS`).
    pub setting: String,
    /// The token that is not one of the mapped flags.
    pub token: String,
}

impl std::fmt::Display for LinkFlagsRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the {} token {:?} is not one of the mapped linker flags",
            self.setting, self.token
        )
    }
}

impl LinkFlags {
    /// True when every list is empty (the target carried none of the
    /// five linker settings); such records are not recorded on the
    /// lowering report.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.archs.is_empty()
            && self.valid_archs.is_empty()
            && self.excluded_archs.is_empty()
            && self.runpath_search_paths.is_empty()
            && self.ldflags.is_empty()
    }

    /// Parses the linker settings of one target (`ARCHS`,
    /// `VALID_ARCHS`, `EXCLUDED_ARCHS`, `LD_RUNPATH_SEARCH_PATHS`,
    /// `OTHER_LDFLAGS`) into the typed record. Settings that are absent
    /// lower to empty lists.
    ///
    /// # Errors
    ///
    /// [`LinkFlagsRefusal`] naming the setting and the offending token
    /// when an `OTHER_LDFLAGS` token is outside the mapped set, or when
    /// a mapped two-token flag arrives without its argument.
    pub fn from_settings(
        settings: &BTreeMap<String, String>,
    ) -> Result<LinkFlags, LinkFlagsRefusal> {
        let tokens = |setting: &str| -> Vec<String> {
            settings
                .get(setting)
                .map(|value| value.split_whitespace().map(ToOwned::to_owned).collect())
                .unwrap_or_default()
        };
        let refusal = |setting: &str, token: &str| LinkFlagsRefusal {
            setting: setting.to_owned(),
            token: token.to_owned(),
        };

        let mut ldflags = Vec::new();
        let setting = "OTHER_LDFLAGS";
        let raw = tokens(setting);
        let mut index = 0;
        while index < raw.len() {
            let token = raw[index].as_str();
            if let Some(name) = token.strip_prefix("-l") {
                // The one merged form: `-l<name>` (a bare `-l` refuses).
                if name.is_empty() {
                    return Err(refusal(setting, token));
                }
                ldflags.push(LinkFlag::Library(name.to_owned()));
                index += 1;
                continue;
            }
            // The HM-113 inheritance anchor: `$(inherited)` is the
            // settings-expansion syntax the Pods layers lead with, not a
            // linker flag — carried verbatim like any other `$(VAR)`
            // token this module documents.
            if token == "$(inherited)" {
                ldflags.push(LinkFlag::Inherited);
                index += 1;
                continue;
            }
            // The two-token forms: flag plus argument; a mapped flag
            // without its argument refuses naming the flag. The xcconfig
            // double quotes group the argument and never reach the typed
            // record (`-framework "Alamofire"` links `Alamofire`).
            let raw_argument = raw
                .get(index + 1)
                .cloned()
                .ok_or_else(|| refusal(setting, token))?;
            let argument = match raw_argument
                .strip_prefix('"')
                .and_then(|stripped| stripped.strip_suffix('"'))
            {
                Some(stripped) => stripped.to_owned(),
                None => raw_argument,
            };
            ldflags.push(match token {
                "-framework" => LinkFlag::Framework(argument),
                "-weak_framework" => LinkFlag::WeakFramework(argument),
                "-weak_library" => LinkFlag::WeakLibrary(argument),
                "-rpath" => LinkFlag::RPath(argument),
                other => return Err(refusal(setting, other)),
            });
            index += 2;
        }

        Ok(LinkFlags {
            archs: tokens("ARCHS"),
            valid_archs: tokens("VALID_ARCHS"),
            excluded_archs: tokens("EXCLUDED_ARCHS"),
            runpath_search_paths: tokens("LD_RUNPATH_SEARCH_PATHS"),
            ldflags,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
        entries
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn every_documented_token_maps_to_its_variant() {
        let flags = LinkFlags::from_settings(&settings(&[(
            "OTHER_LDFLAGS",
            "-framework Foundation -weak_framework Sparkle -weak_library /usr/lib/libz.dylib \
                 -rpath @loader_path -lstdc++",
        )]))
        .expect("the documented tokens map");
        assert_eq!(
            flags.ldflags,
            vec![
                LinkFlag::Framework("Foundation".to_owned()),
                LinkFlag::WeakFramework("Sparkle".to_owned()),
                LinkFlag::WeakLibrary("/usr/lib/libz.dylib".to_owned()),
                LinkFlag::RPath("@loader_path".to_owned()),
                LinkFlag::Library("stdc++".to_owned()),
            ]
        );
    }

    #[test]
    fn an_unmapped_token_refuses_naming_the_token() {
        let error = LinkFlags::from_settings(&settings(&[(
            "OTHER_LDFLAGS",
            "-framework Foundation -sectcreate __TEXT __text",
        )]))
        .expect_err("the unmapped token refuses");
        assert_eq!(error.setting, "OTHER_LDFLAGS");
        assert_eq!(error.token, "-sectcreate");
        assert!(error.to_string().contains("-sectcreate"));
    }

    #[test]
    fn a_mapped_flag_without_its_argument_refuses_naming_the_flag() {
        let error = LinkFlags::from_settings(&settings(&[(
            "OTHER_LDFLAGS",
            "-framework Foundation -rpath",
        )]))
        .expect_err("the dangling flag refuses");
        assert_eq!(error.token, "-rpath");
        let error = LinkFlags::from_settings(&settings(&[("OTHER_LDFLAGS", "-l")]))
            .expect_err("a bare -l refuses");
        assert_eq!(error.token, "-l");
    }

    #[test]
    fn arch_and_runpath_settings_land_as_verbatim_token_lists() {
        let flags = LinkFlags::from_settings(&settings(&[
            ("ARCHS", "$(ARCHS_STANDARD)"),
            ("VALID_ARCHS", "x86_64 arm64"),
            ("EXCLUDED_ARCHS", "i386"),
            (
                "LD_RUNPATH_SEARCH_PATHS",
                "@executable_path/../Frameworks @loader_path",
            ),
        ]))
        .expect("the token lists parse");
        assert_eq!(flags.archs, vec!["$(ARCHS_STANDARD)"]);
        assert_eq!(flags.valid_archs, vec!["x86_64", "arm64"]);
        assert_eq!(flags.excluded_archs, vec!["i386"]);
        assert_eq!(
            flags.runpath_search_paths,
            vec!["@executable_path/../Frameworks", "@loader_path"]
        );
        assert_eq!(flags.ldflags, Vec::<LinkFlag>::new());
    }

    #[test]
    fn absent_settings_lower_to_the_empty_record() {
        let flags = LinkFlags::from_settings(&BTreeMap::new()).expect("absent settings parse");
        assert_eq!(flags, LinkFlags::default());
    }
}
