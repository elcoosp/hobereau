# Compiler diagnostics UX (HM-105)

hobereau's diagnostics UX: recorded compiler output — swiftc, clang and
ld's undefined-symbol block — parses into registry-shaped diagnostics
with their exact spans, notes, fix-its and warning categories, then the
dashboard folds it: duplicates collapse across compilation units with
occurrence counts, a warnings baseline ratchet fails runs only on new
warnings, and undefined-symbol errors suggest candidate frameworks from
the SDK's recorded tbd export index.

## Parsing recorded outputs

`hbr-diag::compiler::parse_text_diagnostics` reads the classic human
grammar (`file:line:col: severity: message` with the caret run, the
indented fix-it replacement line and attached `note:` headers). Every
parsed diagnostic carries the registry code `HBR-0017`
(`compiler_diagnostic`); the tool's own message, location, category and
fix-it ride the message, labels, context and fix — never a renumbered
code. A line outside the grammar refuses typed (`HBR-0016`).

`parse_undefined_symbols` reads the ld block:

```
Undefined symbols for architecture arm64:
  "_OBJC_CLASS_$_DateFormatter", referenced from:
      -[FlightViewModel render] in FlightViewModel.o
```

## Dedupe and the baseline ratchet

`hbr-tui::dedupe` folds per-TU streams and emits each distinct
(location, message) once with its occurrence count — the shared-header
warning compiled into three TUs prints once, marked `x3`. The
per-category `-Werror` policy (`enforce_category_policy`) escalates
exactly the categories in the policy set.

The warnings baseline (`hbr-tui::ratchet`) is schema-tagged NDJSON
(`warnings-baseline-v1`); `check_ratchet` fails a run only on warnings
the baseline does not carry, and `render_baseline` re-arms the ratchet
from a green run. A hand-edited baseline refuses typed (`HBR-2307`).

## Framework suggestions

`hbr-tui::suggest` matches undefined symbols against recorded
`tapi-tbd-v3/v4` stub libraries (`parse_tbd_index`; the index reads
recorded captures only — nothing downloads SDK content). Exact export
matches rank first, prefix/containment matches follow, deterministically
sorted, capped at five:

```
undefined: _OBJC_CLASS_$_DateFormatter
  Foundation (near): NSDateFormatter, NSFormatter
undefined: _CGColorSpaceCreate
  CoreGraphics (near): _CGColorSpaceCreateDeviceRGB
```
