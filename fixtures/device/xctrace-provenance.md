# Fixture: `xctrace-time-profile.xml` (HM-95)

The Time Profiler export fixture the A2 pin's golden conversion rides:
the documented `xctrace export` row shape (the table-of-contents XPath
`/trace-toc/run[@number="1"]/data/table[@schema="time-profile"]`).

**Honesty note (C.7):** this is NOT a byte-capture of a real
`xctrace export` run — no macOS host or xctrace binary exists in this
sandbox (Linux), so nothing was recorded here. The fixture is the
documented export shape, field by field from published sources; values
marked *synthesized* below were written for the fixture and carry no
claim of being tool output.

## Field-by-field sources

| Field | Source |
|---|---|
| `xctrace export --input <TRACE> --xpath '/trace-toc[1]/run[1]/data[1]/table[@schema="time-profile"]'` | Benjamin Romano, "Extracting symbolicated call stacks from Instruments traces" (benromano.com/blog, 2023-11-10), which documents the export and shows real row XML. |
| `<table schema="time-profile" …/>` inside `<run number="1"><data>` | The same post's table-of-contents excerpt (real output); also the `xctrace(1)` man page's XPath example (keith.github.io/xcode-man-pages/xctrace.1.html). |
| `<row>` per sample; row carries when the sample was collected, which thread, the backtrace | The same post's prose ("This outputs a list of rows with each row corresponding to a sample"). |
| `<sample-time id="177" fmt="00:00.411.046">411046250</sample-time>` | The post's real row excerpt: id 177, fmt `00:00.411.046`, text `411046250` (nanoseconds; 0.411046250 s). |
| `<thread id="54" fmt="…0x627b (…, pid: 3221)"><tid id="55" fmt="0x627b">25211</tid><process ref="40"/></thread>` | The post's real row excerpt: thread id 54, tid id 55 text 25211 (fmt 0x627b), process ref 40. The fmt string's thread label here replaces the post's `Instruments` label with the process name — *synthesized* label text; the numeric shape is the published one. |
| `<process id="40" fmt="Console (3221)"><pid id="5" fmt="3221">3221</pid></process>` and the `ref`-node convention | The post's "Reference Nodes" section: originals carry `id`, references carry `ref` pointing back. The process name/pid (Console, 3221) is the post's own example. |
| `<core ref="171"/>`, `<thread-state ref="172"/>`, `<weight ref="173"/>` | The post's real row excerpt (reference nodes with those ids). The weight ORIGINAL (`<weight id="173" fmt="1.00 ms">1048576</weight>`) is *synthesized* — the post shows the row's ref only; the parser consumes the integer text as nanoseconds. |
| Post-Xcode-14.3 symbolicated backtrace: `<backtrace id="182"><frame id="183" name="tiny_malloc_should_clear" addr="0x7ff813c8cd06"/>…</backtrace>` | The post's "Example XCode 14.3+ backtrace" excerpt: frames carry `name` and `addr` attributes; the four published names (tiny_malloc_should_clear, szone_malloc_should_clear, __CFBasicHashRehash, __CFBasicHashAddValue) and their addresses are the post's own values. |
| Pre-Xcode-14.3 backtrace: `<text-addresses id="179" fmt="frag 801">4788389505</text-addresses>` | The post's pre-14.3 row excerpt: the frames ride `text-addresses` elements whose text is the raw virtual address; symbolication needs the dSYM plus the load address (the post's "Finding Load Addresses" section). |
| Timestamps are relative to the recording's start | Perfetto, "Visualizing external trace formats with Perfetto" (perfetto.dev/docs/getting-started/other-formats): "Timestamps in such an export are relative to the start of the recording." |
| `record`/`export`/`list` argv forms | The `xctrace(1)` man page (keith.github.io/xcode-man-pages/xctrace.1.html): `--template` (name or path), `--output`, `--device` (name or UDID), `--time-limit` (e.g. `5s`), `--append-run`, `--attach` (name or pid), `--launch` "should be passed as the last one in the xctrace command invocation", `export … --toc | --xpath`, `list templates`/`list devices`. |

## Synthesized values (no tool-output claim)

- The envelope root element (`<rows>`): the exact wrapper of the raw
  export output is not published; the parser scans for `<row>`
  elements at any depth, so any wrapping envelope parses.
- Rows 2-4: additional samples in the published shape — the same
  thread one 100 ms interval apart, a one-frame backtrace, and a
  second (main) thread (tid 39484) — with plausible frame names and
  addresses. The 1048576 ns weight, the fmt strings, and the id
  numbering of the synthesized nodes.
- The `run number="1"` and table-selection attributes ride the
  XPath constant (`TIME_PROFILE_XPATH`), not the fixture body.

## Parser contract pinned by this fixture

- `sample-time` text: nanoseconds (u64).
- `thread`/`tid` text: the thread id (u32); the thread's or the
  row's `<process ref>` resolves through the `process` originals.
- `weight`: a direct integer text, an `id`-original, or a `ref` to
  one.
- `backtrace` children: `frame` (`name`/`addr` attributes,
  post-14.3) or `text-addresses` (integer text, pre-14.3).
- Frames arrive leaf-first (the export's order); the converter
  reverses to the root-first speedscope stack order.
