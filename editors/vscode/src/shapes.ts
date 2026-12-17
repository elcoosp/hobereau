//! The pure document layer (T1): the versioned CLI documents the
//! extension consumes, parsed with no editor API in scope so `node
//! --test` exercises the exact bytes the real CLI prints.
//!
//! Schemas (append-only, C.8):
//! - `hobereau-list-v1` — `hobereau list --json` (HM-55 A2);
//! - `hobereau-test-list-v1` — `hobereau test --list --json` (HM-107 A3);
//! - `hobereau-test-run-v1` — `hobereau test --json` (HM-107 A3), whose
//!   `events` array is the event stream the results render from.

/** The pickers' document (`hobereau-list-v1`). */
export interface ListDocument {
  /** The schema tag. */
  readonly schema: string;
  /** The project label the lowering produced. */
  readonly project: string;
  /** The lowered targets. */
  readonly targets: readonly { readonly name: string; readonly product: string; readonly sources: number }[];
  /** The configurations (`Debug`, `Release`). */
  readonly configurations: readonly string[];
  /** The schemes (phase 1: the implicit project scheme). */
  readonly schemes: readonly string[];
}

/** One collected test case (`hobereau-test-list-v1`). */
export interface TestListCase {
  /** The opaque test id the event stream references (`testID`). */
  readonly id: string;
  /** The function name. */
  readonly name: string;
  /** The display name, when the test has one. */
  readonly displayName?: string;
  /** The test kind (`function`, `suite`, ...). */
  readonly kind: string;
  /** Whether the case is parameterized. */
  readonly parameterized: boolean;
  /** The declaration site, when the stream names it. */
  readonly source?: { readonly fileID?: string; readonly filePath?: string; readonly line?: number; readonly column?: number };
}

/** One test target's list entry. */
export interface TestListTarget {
  /** The target name. */
  readonly name: string;
  /** `recorded` when a stream carried cases, `absent` otherwise. */
  readonly discovery: string;
  /** The collected cases (empty when discovery is absent). */
  readonly cases: readonly TestListCase[];
}

/** The Test Explorer's document (`hobereau-test-list-v1`). */
export interface TestListDocument {
  /** The schema tag. */
  readonly schema: string;
  /** The project label. */
  readonly project: string;
  /** The test targets. */
  readonly targets: readonly TestListTarget[];
  /** The typed guidance notes (absent discovery, refusals). */
  readonly notes: readonly string[];
}

/** One event of the run's event stream (the journal event maps). */
export interface RunEvent {
  /** The event kind (`action_start`, `action_end`, `diagnostic`, ...). */
  readonly kind: string;
  /** The action id (the test id for swift-testing cases). */
  readonly action_id?: string;
  /** The producer domain (`swift-testing` for test cases). */
  readonly domain?: string;
  /** The registered diagnostic code (`HBR-1704` for a failed case). */
  readonly code?: string;
  /** The diagnostic's message (the failure text). */
  readonly message?: string;
  /** The end event's duration. */
  readonly dur_ms?: number;
  /** The extension payloads (attachment paths, run instants). */
  readonly path?: string;
  readonly since1970?: number;
}

/** The run document (`hobereau-test-run-v1`). */
export interface TestRunDocument {
  /** The schema tag. */
  readonly schema: string;
  /** The project label. */
  readonly project: string;
  /** The build id the journal wrote (the durable stream's key). */
  readonly build_id: string;
  /** The verdict (false on any failed case or lane refusal). */
  readonly ok: boolean;
  /** The report counts. */
  readonly report: { readonly total: number; readonly passed: number; readonly failed: number; readonly skipped: number; readonly total_time_ms: number };
  /** The event stream. */
  readonly events: readonly RunEvent[];
  /** The typed notes (lane refusals, runner exits). */
  readonly notes: readonly string[];
}

/** The per-case outcome the event stream reports. */
export type CaseOutcome = "passed" | "failed" | "skipped";

/** One rendered case result. */
export interface CaseResult {
  /** The test id. */
  readonly id: string;
  /** The outcome. */
  readonly outcome: CaseOutcome;
  /** The duration the end event carried. */
  readonly durationMs: number;
  /** The failure message, when the case failed. */
  readonly message?: string;
}

/** The domain the swift-testing case events ride (the CLI's fold). */
export const SWIFT_TESTING_DOMAIN = "swift-testing";

/** The registered code a failed case's diagnostic carries. */
export const TEST_CASE_FAILED_CODE = "HBR-1704";

/**
 * Parses a `--json` document after checking its schema tag: a foreign
 * object refuses (`undefined`) — the extension never renders bytes the
 * CLI did not declare.
 */
export function parseDocument<T extends { schema: string }>(
  raw: unknown,
  schema: string,
): T | undefined {
  if (!raw || typeof raw !== "object") {
    return undefined;
  }
  const candidate = raw as { schema?: unknown };
  if (candidate.schema !== schema) {
    return undefined;
  }
  return raw as T;
}

/** The scheme entries the scheme picker renders. */
export function schemeEntries(document: ListDocument): string[] {
  return [...document.schemes];
}

/** The configuration entries the configuration picker renders. */
export function configurationEntries(document: ListDocument): string[] {
  return [...document.configurations];
}

/**
 * The destination entries the destination picker renders: the phase-1
 * document carries the configurations and the project label — the
 * generic macOS destination rides the SDK selection (the real device
 * routing is the `hbr-device` resolver, surfaced once the CLI reports
 * the resolved destination list). Every entry is the documented
 * `generic/platform=<platform>` form the build selection accepts.
 */
export function destinationEntries(_document: ListDocument): string[] {
  return ["generic/platform=macOS"];
}

/** The persisted selection (`workspaceState` memento, A2). */
export interface PersistedSelection {
  /** The chosen scheme. */
  scheme?: string;
  /** The chosen configuration. */
  configuration?: string;
  /** The chosen destination. */
  destination?: string;
  /** The chosen target filter. */
  target?: string;
}

/** The memento key the selection persists under. */
export const SELECTION_KEY = "hobereau.selection.v1";

/** Reads the persisted selection (only the stored fields ride). */
export function readSelection(state: { get(key: string): unknown }): PersistedSelection {
  const stored = state.get(SELECTION_KEY);
  if (!stored || typeof stored !== "object") {
    return {};
  }
  const raw = stored as Record<string, unknown>;
  const selection: PersistedSelection = {};
  for (const key of ["scheme", "configuration", "destination", "target"] as const) {
    const value = raw[key];
    if (typeof value === "string" && value.length > 0) {
      selection[key] = value;
    }
  }
  return selection;
}

/** The memento payload for one updated selection field. */
export function withSelection(
  selection: PersistedSelection,
  update: Partial<PersistedSelection>,
): PersistedSelection {
  const merged: PersistedSelection = { ...selection };
  for (const key of ["scheme", "configuration", "destination", "target"] as const) {
    const value = update[key];
    if (value !== undefined) {
      merged[key] = value;
    }
  }
  return merged;
}

/** The selection flags the CLI verbs accept (`--scheme ...`). */
export function selectionFlags(selection: PersistedSelection): string[] {
  const flags: string[] = [];
  if (selection.scheme) {
    flags.push("--scheme", selection.scheme);
  }
  if (selection.configuration) {
    flags.push("--configuration", selection.configuration);
  }
  if (selection.destination) {
    flags.push("--destination", selection.destination);
  }
  if (selection.target) {
    flags.push("--target", selection.target);
  }
  return flags;
}

/**
 * Renders the run document's event stream into per-case results: the
 * `action_end` events in the `swift-testing` domain close a case (the
 * verdict comes from the case's diagnostic and skip extension, never
 * from a guess), the failure message rides the registered diagnostic.
 */
export function caseResults(document: TestRunDocument): CaseResult[] {
  const durations = new Map<string, number>();
  const failures = new Map<string, string>();
  const skipped = new Set<string>();
  for (const event of document.events) {
    if (event.kind === "action_end") {
      if (event.domain === SWIFT_TESTING_DOMAIN && event.action_id) {
        durations.set(event.action_id, event.dur_ms ?? 0);
      }
    } else if (event.kind === "diagnostic" && event.code === TEST_CASE_FAILED_CODE) {
      if (event.action_id) {
        failures.set(event.action_id, event.message ?? event.code);
      }
    } else if (event.kind === "test_skipped") {
      // The extension map flattens its fields: `action_id` rides at the
      // top level (the journal wire form).
      if (event.action_id) {
        skipped.add(event.action_id);
      }
    }
  }
  const results: CaseResult[] = [];
  for (const [id, durationMs] of durations) {
    if (skipped.has(id)) {
      results.push({ id, outcome: "skipped", durationMs });
    } else if (failures.has(id)) {
      results.push({ id, outcome: "failed", durationMs, message: failures.get(id) });
    } else {
      results.push({ id, outcome: "passed", durationMs });
    }
  }
  results.sort((a, b) => a.id.localeCompare(b.id));
  return results;
}
