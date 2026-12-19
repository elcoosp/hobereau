//! v1-heritage golden AST tests (v1 subject docs/ARCHITECTURE.md §12
//! HM-07, re-audited by HM-35: the goldens hold unchanged over the
//! lossless v2 parser's AST view).
//!
//! Plan pin (docs/ARCHITECTURE.md §12, HM-07 A1): "The `OpenStep` parser
//! handles comments, nested dicts/arrays, quoted strings and data blobs,
//! matching golden AST JSON for the fixture corpus."
//!
//! Goldens refresh ONLY with `HBR_UPDATE_GOLDENS=1` (§A.12 T2); the local
//! harness predates the shared `hbr-fixtures` helper the HM-35 pins use.

use std::path::PathBuf;

use hbr_pbxproj::{PlistValue, parse_document};

/// The fixture corpus: `OpenStep` documents the parser must handle. The
/// `app` document is shaped like a real `.pbxproj` (prologue, objects);
/// `escapes` exercises every supported string escape; `minimal` pins the
/// empty-value forms.
const CORPUS: &[(&str, &str)] = &[
    ("ast_minimal", "{ a = (); b = {}; c = <>; }"),
    (
        "ast_escapes",
        r#"{ quoted = "say \"hi\" \n\t\\ \U00e9 \101"; data = <00FF10>; atoms = ( PBXNativeTarget, 1A2B000000000000000000CD, com.apple.product-type.application ); }"#,
    ),
    (
        "ast_app",
        r#"// !$*UTF8*$!
{
	archiveVersion = "1";
	objectVersion = "56";
	classes = ();
	objects = {
/* native target with a sources build phase */
		1A2B000000000000000000A1 = {
			isa = PBXNativeTarget;
			name = "HelloApp";
			productType = "com.apple.product-type.application";
			buildPhases = (
				1A2B000000000000000000S1,
			);
		};
		1A2B000000000000000000S1 = {
			isa = PBXSourcesBuildPhase;
			files = (
				1A2B000000000000000000BF,
			);
		};
		1A2B000000000000000000BF = {
			isa = PBXBuildFile;
			fileRef = 1A2B000000000000000000FR;
		};
		1A2B000000000000000000FR = {
			isa = PBXFileReference;
			path = "src/app/main.swift";
		};
	};
}
"#,
    ),
];

fn golden_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(format!("{name}.json"))
}

/// `PlistValue` serializes with externally tagged variants (`{"Str": …}`,
/// `{"Data": "HEX"}`, `{"Array": […]}`, `{"Dict": {…}}`) and `BTreeMap`
/// sorts dict keys, so renders are golden-stable across runs. The same
/// derive gives the JSON round-trip checked below.

#[test]
fn a1_corpus_matches_the_golden_ast_json() {
    for (name, text) in CORPUS {
        let value = parse_document(text).unwrap_or_else(|error| panic!("{name} parses: {error}"));
        let rendered = serde_json::to_string_pretty(&value).expect("AST serializes");
        let path = golden_path(name);
        if std::env::var("HBR_UPDATE_GOLDENS").as_deref() == Ok("1") {
            std::fs::create_dir_all(path.parent().unwrap()).expect("golden dir exists");
            std::fs::write(&path, format!("{rendered}\n")).expect("golden file is writable");
            continue;
        }
        let golden = std::fs::read_to_string(&path).unwrap_or_else(|error| {
            panic!("golden {name} exists; refresh with HBR_UPDATE_GOLDENS=1: {error}")
        });
        assert_eq!(
            rendered.trim_end(),
            golden.trim_end(),
            "AST JSON for {name} must be golden-stable"
        );
    }
}

#[test]
fn a1_ast_json_round_trips_through_serde() {
    for (name, text) in CORPUS {
        let value = parse_document(text).unwrap_or_else(|error| panic!("{name} parses: {error}"));
        let json = serde_json::to_string(&value).expect("serializes");
        let back: PlistValue = serde_json::from_str(&json).expect("deserializes");
        assert_eq!(back, value, "{name} round-trips through AST JSON");
    }
}
