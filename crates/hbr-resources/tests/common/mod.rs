//! Shared T2 fixtures for the `hbr-resources` tests: deterministic fixture
//! bytes written under a scratch worktree — zero tool invocations (HM-72
//! A4: every native engine is in-process).

use std::path::{Path, PathBuf};

/// A fresh scratch worktree rooted at `std::env::temp_dir()`.
pub fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-resources-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// Writes `bytes` to `path` creating parent directories.
pub fn write_file(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().expect("fixture parent")).expect("fixture dir");
    std::fs::write(path, bytes).expect("fixture written");
}

/// An XML plist fixture exercising every supported value type (A2 input).
pub const PLIST_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleName</key>
	<string>HelloApp</string>
	<key>CFBundleIdentifier</key>
	<string>com.example.hello</string>
	<key>CFBundleVersion</key>
	<integer>42</integer>
	<key>Ratio</key>
	<real>1.5</real>
	<key>Flag</key>
	<true/>
	<key>Off</key>
	<false/>
	<key>Stamp</key>
	<date>2001-01-01T00:00:00Z</date>
	<key>Blob</key>
	<data>
	Zm9vYmFy
	</data>
	<key>Deep</key>
	<array>
		<string>one</string>
		<dict>
			<key>nested</key>
			<integer>-7</integer>
		</dict>
	</array>
</dict>
</plist>
"#;

/// An old-style `.strings` fixture with escapes and comments (A1/A4
/// inputs).
pub const LOCALIZABLE_STRINGS: &str = r#"/* generated fixture */
// line comment
"app.title" = "Hobereau";
"greeting\tname" = "Hello \"you\"\nsecond line";
"#;

/// A minimal valid `.xcprivacy` fixture (structure validation input).
pub const PRIVACY_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>NSPrivacyTracking</key>
	<true/>
	<key>NSPrivacyTrackingDomains</key>
	<array>
		<string>example.com</string>
	</array>
	<key>NSPrivacyCollectedDataTypes</key>
	<array>
		<dict>
			<key>NSPrivacyCollectedDataType</key>
			<string>NSPrivacyCollectedDataTypeCrashData</string>
			<key>NSPrivacyCollectedDataTypeLinked</key>
			<false/>
			<key>NSPrivacyCollectedDataTypeTracking</key>
			<false/>
			<key>NSPrivacyCollectedDataTypePurposes</key>
			<array>
				<string>NSPrivacyCollectedDataTypePurposeAppFunctionality</string>
			</array>
		</dict>
	</array>
	<key>NSPrivacyAccessedAPITypes</key>
	<array>
		<dict>
			<key>NSPrivacyAccessedAPIType</key>
			<string>NSPrivacyAccessedAPICategoryFileTimestamp</string>
			<key>NSPrivacyAccessedAPITypeReasons</key>
			<array>
				<string>C617.1</string>
			</array>
		</dict>
		<dict>
			<key>NSPrivacyAccessedAPIType</key>
			<string>NSPrivacyAccessedAPICategorySystemBootTime</string>
			<key>NSPrivacyAccessedAPITypeReasons</key>
			<array>
				<string>35F9.1</string>
			</array>
		</dict>
	</array>
</dict>
</plist>
"#;
