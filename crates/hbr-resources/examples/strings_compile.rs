//! The HM-72 runnable demo: an `.xcstrings` string catalog compiles into
//! per-locale `.strings`/`.stringsdict` outputs, an old-style `.strings`
//! file compiles to its deterministic binary form, an XML plist compiles
//! to `bplist00` bytes, and an `.xcprivacy` manifest validates — all
//! through the real rule registry, in-process, zero tool spawns (works
//! on Linux; the "fakes" the milestone names are the fixture files
//! themselves, written under a scratch root this example creates).
//!
//! Run: `cargo run -p hbr-resources --example strings_compile`

use hbr_resources::{
    CatalogCompileOptions, Engine, NativeEngine, ResourceOutputPlan, ResourceRule, ResourceRuleSet,
    compile_catalog, compile_plist, compile_resources, validate_xcprivacy,
};

/// The demo catalog: the development language `en`, a German
/// translation, a plural key and a device-variation key.
const CATALOG: &str = r#"{
  "sourceLanguage" : "en",
  "strings" : {
    "app.title" : {
      "localizations" : {
        "en" : { "stringUnit" : { "state" : "translated", "value" : "Hobereau" } },
        "de" : { "stringUnit" : { "state" : "translated", "value" : "Hobereau" } }
      }
    },
    "cart.items" : {
      "localizations" : {
        "en" : { "variations" : { "plural" : {
          "one" : { "stringUnit" : { "state" : "translated", "value" : "%lld item" } },
          "other" : { "stringUnit" : { "state" : "translated", "value" : "%lld items" } }
        } } }
      }
    },
    "run.on" : {
      "localizations" : {
        "en" : { "variations" : { "device" : {
          "iphone" : { "stringUnit" : { "state" : "translated", "value" : "Run on iPhone" } },
          "mac" : { "stringUnit" : { "state" : "translated", "value" : "Run on Mac" } }
        } } }
      }
    }
  },
  "version" : "1.0"
}
"#;

/// The demo privacy manifest.
const PRIVACY: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
	<key>NSPrivacyTracking</key>
	<false/>
	<key>NSPrivacyTrackingDomains</key>
	<array/>
	<key>NSPrivacyCollectedDataTypes</key>
	<array/>
	<key>NSPrivacyAccessedAPITypes</key>
	<array>
		<dict>
			<key>NSPrivacyAccessedAPIType</key>
			<string>NSPrivacyAccessedAPICategoryDiskSpace</string>
			<key>NSPrivacyAccessedAPITypeReasons</key>
			<array>
				<string>E174.1</string>
			</array>
		</dict>
	</array>
</dict>
</plist>
"#;

fn main() {
    let root = std::env::temp_dir().join(format!("hbr-strings-compile-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("the scratch root is creatable");
    println!("root: {}", root.display());

    // The fixtures (the fakes on Linux: real files, no real tools).
    let resources = root.join("Resources");
    std::fs::create_dir_all(&resources).expect("the Resources dir is creatable");
    std::fs::write(resources.join("Catalog.xcstrings"), CATALOG).expect("catalog written");
    std::fs::write(
        resources.join("InfoPlist.strings"),
        "\"CFBundleName\" = \"Hobereau\";\n",
    )
    .expect("InfoPlist.strings written");
    std::fs::write(resources.join("Info.plist"), info_plist_xml()).expect("Info.plist written");
    std::fs::write(resources.join("PrivacyInfo.xcprivacy"), PRIVACY)
        .expect("privacy manifest written");

    // The rule registry: one native rule per compiled family.
    let rules = ResourceRuleSet::new(vec![
        rule(".xcstrings", NativeEngine::Catalog),
        rule(".strings", NativeEngine::Strings),
        rule(".plist", NativeEngine::Plist),
        rule(".xcprivacy", NativeEngine::Privacy),
    ])
    .expect("the rules validate");

    // The rule consult compiles every input in-process (A4: no spawns).
    let out = root.join("build/resources");
    let output = compile_resources(
        &rules,
        &root,
        &[
            "Resources/Catalog.xcstrings".to_owned(),
            "Resources/InfoPlist.strings".to_owned(),
            "Resources/Info.plist".to_owned(),
            "Resources/PrivacyInfo.xcprivacy".to_owned(),
        ],
        &out,
    )
    .expect("the native compile runs");
    for file in &output.files {
        println!("compiled: {file}");
    }

    // The direct catalog compile: the per-locale layout with the decoded
    // tables (the pins' T2 shape).
    let catalog = resources.join("Catalog.xcstrings");
    let compiled =
        compile_catalog(CATALOG, &catalog, &CatalogCompileOptions::default()).expect("compiles");
    println!("locales: {}", compiled.locales.join(", "));
    for (path, bytes) in &compiled.files {
        println!(
            "{}: {} bytes, blake3 {}",
            path,
            bytes.len(),
            blake3::hash(bytes).to_hex()
        );
    }

    // The plist compiler: deterministic bplist00 bytes (A2).
    let plist_bytes =
        compile_plist(&info_plist_xml(), &resources.join("Info.plist")).expect("compiles");
    println!(
        "Info.plist compiled: {} bytes, magic bplist00",
        plist_bytes.len()
    );

    // The privacy validator: the typed report.
    let report = validate_xcprivacy(PRIVACY, &resources.join("PrivacyInfo.xcprivacy"))
        .expect("the manifest validates");
    println!(
        "privacy: tracking={} accessed_api_types={}",
        report.tracking,
        report.accessed_api_types.len()
    );

    // Clean the scratch root so re-runs start fresh.
    let _ = std::fs::remove_dir_all(root);
}

/// One native rule with a single binary output.
fn rule(suffix: &str, engine: NativeEngine) -> ResourceRule {
    ResourceRule::new(
        suffix,
        Engine::Native(engine),
        vec![ResourceOutputPlan {
            output: "compiled".to_owned(),
            binary: true,
        }],
    )
    .expect("the rule validates")
}

/// The demo Info.plist XML (every supported value type in miniature).
fn info_plist_xml() -> String {
    String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleName</key>
	<string>Hobereau</string>
	<key>CFBundleIdentifier</key>
	<string>com.example.hobereau</string>
	<key>CFBundleVersion</key>
	<integer>1</integer>
	<key>LSMinimumSystemVersion</key>
	<string>13.0</string>
</dict>
</plist>
"#,
    )
}
