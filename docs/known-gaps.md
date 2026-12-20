# Known gaps

<!-- generated: `cargo xtask ga-gaps` renders the unsupported-feature registry (crates/hbr-import/src/registry.rs, REGISTRY); regenerate, never hand-edit. -->

hobereau refuses or gates the upstream features below instead of failing silently: every entry carries its diagnostic code, the severity, the milestone that closes the gap and the workaround until then.

| feature | code | severity | planned milestone | workaround |
|---|---|---|---|---|
| script-phase | HBR-2801 | gated | HM-52 | set scripts.mode = "declared" (sandboxed, cached) or "trusted" (digest allowlist) in hobereau.toml |
| plugin-target | HBR-2901 | blocked | HM-53 | run the plugin's tool manually before the build, or drop the plugin target until HM-53 lands |
| non-macos-platform | HBR-2902 | blocked | HM-66 | target macos only until HM-66 expands the platform model to the iOS family |
| asset-catalog | HBR-2903 | blocked | HM-73 | precompile the asset catalog with actool outside hobereau and reference the compiled output until HM-73 lands |
| code-signing-identity | HBR-2904 | blocked | HM-85 | build unsigned or seal ad-hoc until HM-85 lands, then move the signing settings into the [signing] manifest table |
| storyboard-xib | HBR-2907 | blocked | HM-75 | precompile the storyboard or xib with ibtool outside hobereau and reference the compiled output until HM-75 lands |
| macro-target | HBR-3101 | gated | HM-44 | add the package name to the [macros] trusted list in hobereau.toml |
