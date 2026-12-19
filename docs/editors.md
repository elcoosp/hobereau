# Editor integrations (HM-107)

First-class editor experience outside Xcode, over the real CLI and BSP
seams only (the thin-client mitigation the milestone's risk table names).

## VS Code (`editors/vscode`)

- Tasks and problem matchers: the `hobereau` custom task type carries the
  real verbs (`build`, `test`, `plan`); the `$hobereau-swift` matcher
  parses the real swiftc/clang diagnostic shape
  (`file:line:column: severity: message`). Validated by the headless
  extension harness (`npm test` under `xvfb-run` on CI; locally run
  `xvfb-run -a npm run test:harness` after `npm run compile`).
- Destination/scheme/target pickers (A2): every picker reads
  `hobereau list --json` (`hobereau-list-v1`) and persists the selection
  to the workspace state memento (`hobereau.selection.v1`); the verbs
  ride the persisted `--scheme/--configuration/--destination/--target`
  flags.
- Test Explorer (A3): discovery rides `hobereau test --list --json`
  (`hobereau-test-list-v1` — targets over the real lowering, cases from
  the recorded swift-testing stream); a run spawns `hobereau test` and
  renders results from the event stream (`hobereau-test-run-v1`'s
  `events`, the same fold the journal records). Absent discovery shows
  the typed guidance, never fake cases.
- The manifest schema: `schemas/hobereau-manifest-v1.json` mirrors the
  HM-20 manifest keys (additive, C.8).

## Zed (`editors/zed`) and Neovim (`editors/neovim`)

The Zed settings/tasks and the Neovim `hobereau.lua` (nvim-dap adapter
over the real lldb-dap with the HM-90 source map, sourcekit-lsp over the
`hobereau bsp` discovery files) parse in CI
(`.github/workflows/editors.yml`: JSON-with-comments parse + `luac -p`).

## The CLI surface the extension consumes

- `hobereau list --json` — `hobereau-list-v1` (HM-55).
- `hobereau test --list --json` — `hobereau-test-list-v1` (HM-107 A3).
- `hobereau test --json` — `hobereau-test-run-v1`; `ok: false` maps to
  exit 1 via the verdict. The xctest lanes refuse typed (`HBR-0918`),
  the missing toolchain refuses typed (`HBR-0919`), an unreadable stream
  refuses typed (`HBR-0917`).
- `hobereau bsp` — the real BSP server; writes `buildServer.json` +
  `.bsp/hobereau.json` on startup (HM-106).
