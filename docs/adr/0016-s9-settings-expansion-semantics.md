# ADR-0016 — S9: settings-expansion semantics are pinned to the open-source Swift Build sources (HM-19, HM-40)

Status: accepted (HM-19 spike S9). HM-19's scope names spike S9: "verified
against Swift Build sources in spike S9" for the macro modifiers, and S9
asks for the "best stable source … and ingestion of Swift Build spec data
(Apache-2.0) for the settings catalog and modifiers".

## Question

Which source pins the semantics of the build-setting macro expansion
(`$(VAR)`, `${VAR}`, modifiers, `$(inherited)`, conditionals) that HM-19
implements, and which subset does phase 1 take?

## Method and evidence

`swiftlang/swift-build` (Apache-2.0, the open-sourced Xcode build engine)
at commit `d266bfc7940e3634e2411e308d5338aa885b0872` (main, 2026-12-07,
shallow clone). Files read:

- `Sources/SWBMacro/MacroExpressionParsing.swift` — the substitution
  parser: `$(` … `)` and deprecated-but-accepted `${` … `}`; the macro
  NAME is itself a parseable expression (nested refs such as
  `$($(A)_SUFFIX)` are legal, evaluated innermost-first); zero or more
  `:operator` clauses follow the name; an operator followed by `=` is a
  replacement operator whose right-hand side is again a full expression;
  `$$` is an escape for a literal `$` (comment verbatim: `"$$" is an
  escape for "$"`); unterminated subexpressions are parse errors.
  Operator-name characters: `[A-Za-z0-9+._-]`.
- `Sources/SWBMacro/MacroEvaluationProgram.swift` — retrieval operators
  (`quote`, `upper`, `lower`, `identifier`, `rfc1034identifier`,
  `c99extidentifier`, `__md5`, `__stripslash`, `dir`, `file`, `base`,
  `suffix`, `standardizepath`, `not`, `truncatedversion`) and replacement
  operators (`dir=`, `file=`, `base=`, `suffix=`, `default=`,
  `relativeto=`, `isancestor=`).
- `Sources/SWBMacro/MacroEvaluationScope.swift` — `$(inherited)` (and the
  legacy `$(value)`) resolve to the *next inherited value of the same
  macro* (the evaluation-context stack frames), i.e. the value from the
  lower-precedence layers; recursive references are supported with
  context frames rather than treated as errors.
- `Sources/SWBUtil/String.swift` — `asLegalCIdentifier` (keep
  `[A-Za-z_]`, keep digits only when not leading, everything else → `_`),
  `asLegalRfc1034Identifier` (keep `[A-Za-z-]`, non-leading digits,
  everything else → `-`), `mangledToC99ExtendedIdentifier` (SwiftPM
  mangling: digits allowed anywhere, invalid scalars → `_`, output
  non-empty for non-empty input), `quotedDescription` →
  `writeQuotedStringListRepresentation` — **backslash-escaping** of
  space/tab/CR/LF/`\`/`"`/`'` (empty string → `""`), NOT quote-wrapping.
- `Sources/SWBMacro/MacroCondition.swift` — conditions are
  `fnmatch()`-style patterns; a missing parameter value matches only the
  pattern `*`.
- `Sources/SWBCore/Specs/CoreBuildSystem.xcspec` — builtin defaults,
  e.g. `BUILT_PRODUCTS_DIR = $(CONFIGURATION_BUILD_DIR)`,
  `CONFIGURATION_BUILD_DIR = $(BUILD_DIR)`,
  `DERIVED_FILE_DIR = $(TEMP_DIR)/DerivedSources`,
  `TARGET_TEMP_DIR = $(CONFIGURATION_TEMP_DIR)/$(TARGET_NAME)….build`.

## Decision

1. HM-19 implements exactly the modifiers its scope lists —
   `identifier`, `c99extidentifier`, `rfc1034identifier`, `lower`,
   `upper`, `base`, `dir`, `file`, `suffix`, `standardizepath`, `quote`,
   `default=` — with the Swift Build semantics above. `base`, `dir`,
   `file` and `suffix` exist as retrieval operators; `default=` (and
   `dir=`/`file=`/`base=`/`suffix=`) as replacement operators; HM-19
   ships the retrieval forms plus `default=` because those are the ones
   the milestone names.
2. `$(inherited)` resolves to the same variable's value from the layers
   below the one being expanded (Swift Build context semantics).
   `$$` escapes to a literal `$`; `${VAR}` is accepted as a synonym of
   `$(VAR)`.
3. A **true expansion cycle** (`A → B → A`, including a self-reference
   with no lower-layer value) is a typed `HBR-0414` diagnostic naming the
   cycle path, never a panic (HM-19 A5). This differs from Swift Build,
   where a self-reference resolves to the inherited value; hobereau keeps
   that behavior only through the explicit `$(inherited)` spelling so
   that accidental self-reference fails closed. Drift note recorded in
   the HM-19 PR.
4. Phase-1 subset, failing closed with `HBR-0413`: the unbracketed
   `$NAME` form, and Swift-Build-internal operators (`__md5`,
   `__stripslash`, `not`, `truncatedversion`, `relativeto=`,
   `isancestor=`). None has a phase-1 consumer (A.2 F11 discipline:
   nothing without a user); they are additive when one appears.
5. Conditional settings (`KEY[sdk=pattern][arch=pattern]`) use
   fnmatch-style patterns with `*` and `?`; a missing context value
   matches only `*` (Swift Build semantics). Specificity is the number of
   conditions; the deterministic tie-break between equally specific
   matches is the lexicographically smallest canonical condition string
   (HM-19 A3 defines the rule; Swift Build leaves the ordering to spec
   tables). Only the `sdk` and `arch` parameters exist in phase 1 (HM-66
   widens the platform model).
6. The settings catalog (`known keys, types, defaults`) is a data file
   whose `attribution` column names the source row: Swift Build
   `CoreBuildSystem.xcspec` where extracted above, otherwise the Apple
   documentation of the setting. Ingestion stays manual (a small,
   reviewed TOML file), not an automated importer: the spec files change
   per toolchain release and the registry/catalog are append-only
   contracts.
7. **Oracle capture** (the other half of S9): recorded `xcodebuild`
   outputs require macOS hardware and belong to HM-39 (settings-parity
   oracle), which owns the recorded fixtures. This ADR covers only the
   source-of-truth question; no hardware claim is made here.

## Consequences

- HM-19 tests can quote Swift Build behavior as ground truth on Linux
  (T1/T2), without any macOS dependency; HM-39 adds the differential
  oracle against the real tool later, with a ratchet.
- `quote` producing backslash-escapes (not `"…"`) is a deliberate,
  source-pinned choice; consumers that need shell quoting get it by
  construction, matching Xcode's `$(VAR:quote)`.
- The modifier set is closed in phase 1: unknown modifiers fail closed
  with `HBR-0413` (HM-19 A2), keeping P2 (never silently skip).
