canary report (hbr-canary-report/v1)
  baseline xcode: Xcode 26.1
  fresh xcode:    Xcode 26.2
  verdict: drift
tool outputs:
  sdk_version 26.1 -> 26.2
  xcode_build 20B71 -> 20C75
  xcode_version Xcode 26.1 -> Xcode 26.2
sdk structure:
  added iphoneos26.2
settings oracle: parity ok
  compared 4 keys (2 matched, 2 ratcheted, 1 allowlisted), 0 regression(s), 0 improvement(s)
argv oracle: conformance drift
  checked 1 tuples / 1 TUs, 1 oracle-only flag(s), 0 improvement(s)
  oracle-only hello-macos-app-debug HelloApp (inputs)
capabilities:
  present metal-toolchain-component
  present peregrine-linker
  present keychain-security-cli
  unprobed iphoneos (SDK iphoneos26.2)
version gates:
  compilation-caching min 26.00 max none
  metal-toolchain-component min 26.00 max none
  pbxproj-synchronized-folders min 16.00 max 26.99
  swift-build-default-engine min 26.00 max none
  verdict: inside the validated range
