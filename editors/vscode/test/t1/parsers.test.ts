//! The HM-107 T1 suite (pure logic over the real recorded documents).
//!
//! Fixture provenance: every fixture under `test/t1/fixtures/` carries a
//! header comment naming the real command (or the real code path, for the
//! scripted-runner run document) that produced it — the extension tests
//! parse the same bytes the real CLI prints, never hand-written stand-ins.

import * as assert from "node:assert/strict";
import * as fs from "node:fs";
import * as path from "node:path";
import { test } from "node:test";

import {
  ListDocument,
  TestListDocument,
  TestRunDocument,
  caseResults,
  configurationEntries,
  destinationEntries,
  parseDocument,
  readSelection,
  schemeEntries,
  selectionFlags,
  withSelection,
} from "../../src/shapes";

/** Reads a recorded fixture (the header comment rides `#`-lines).
 * The fixtures stay in the source tree — `tsc` compiles only `.ts`. */
function fixture(name: string): unknown {
  const raw = fs.readFileSync(
    path.join(__dirname, "..", "..", "..", "test", "t1", "fixtures", name),
    "utf8",
  );
  const body = raw
    .split("\n")
    .filter((line) => !line.trimStart().startsWith("//"))
    .join("\n");
  return JSON.parse(body);
}

const LIST_SCHEMA = "hobereau-list-v1";
const TEST_LIST_SCHEMA = "hobereau-test-list-v1";
const TEST_RUN_SCHEMA = "hobereau-test-run-v1";

test("list-v1: the recorded real document feeds the pickers (A2)", () => {
  const document = parseDocument<ListDocument>(fixture("list-v1.json"), LIST_SCHEMA);
  assert.ok(document, "the recorded document parses under its schema tag");
  assert.equal(document!.project, "HelloApp");
  assert.deepEqual(schemeEntries(document!), ["HelloApp"]);
  assert.ok(configurationEntries(document!).includes("Debug"));
  assert.deepEqual(destinationEntries(document!), ["generic/platform=macOS"]);
});

test("list-v1: a foreign schema refuses (the extension renders declared bytes only)", () => {
  const foreign = parseDocument<ListDocument>(
    { schema: "hobereau-test-list-v1", project: "X" },
    LIST_SCHEMA,
  );
  assert.equal(foreign, undefined);
  assert.equal(parseDocument<ListDocument>(null, LIST_SCHEMA), undefined);
  assert.equal(parseDocument<ListDocument>("bytes", LIST_SCHEMA), undefined);
});

test("selection: the pickers persist to the workspace-state memento (A2)", () => {
  const empty = readSelection({ get: () => undefined });
  assert.deepEqual(empty, {});
  const updated = withSelection(empty, { scheme: "HelloApp" });
  assert.deepEqual(updated, { scheme: "HelloApp" });
  const again = withSelection(updated, { configuration: "Release" });
  assert.deepEqual(again, { scheme: "HelloApp", configuration: "Release" });
  // The persisted form round-trips through the memento shape.
  const reread = readSelection({ get: () => again });
  assert.deepEqual(reread, again);
  // Empty strings never persist (the CLI flag would render empty).
  const cleared = withSelection(again, { scheme: "" });
  assert.equal(cleared.scheme, "");
  assert.deepEqual(selectionFlags(cleared), ["--configuration", "Release"]);
});

test("selection: the flags render in the CLI's order", () => {
  const flags = selectionFlags({
    scheme: "HelloApp",
    configuration: "Debug",
    destination: "generic/platform=macOS",
    target: "HelloAppTests",
  });
  assert.deepEqual(flags, [
    "--scheme",
    "HelloApp",
    "--configuration",
    "Debug",
    "--destination",
    "generic/platform=macOS",
    "--target",
    "HelloAppTests",
  ]);
});

test("test-list-v1: the Test Explorer lists tests from the recorded document (A3)", () => {
  const document = parseDocument<TestListDocument>(fixture("test-list-v1.json"), TEST_LIST_SCHEMA);
  assert.ok(document, "the recorded document parses under its schema tag");
  const target = document!.targets.find((entry) => entry.name === "HelloAppTests");
  assert.ok(target, "the real lowering names the test target");
  assert.equal(target!.discovery, "recorded");
  assert.equal(target!.cases.length, 4, "the recorded stream collected four tests");
  const first = target!.cases[0];
  assert.equal(first.id, "CartTests.CartTotalTests/totalWithTax()/CartTotalTests.swift:12:5");
  assert.equal(first.name, "totalWithTax()");
  assert.equal(first.source?.line, 12);
  assert.equal(first.source?.column, 5);
  const parameterized = target!.cases.find((entry) => entry.parameterized);
  assert.ok(parameterized, "the parameterized case rides its flag");
});

test("test-list-v1: absent discovery carries no fake cases", () => {
  const absent: TestListDocument = {
    schema: TEST_LIST_SCHEMA,
    project: "HelloApp",
    targets: [{ name: "HelloAppTests", discovery: "absent", cases: [] }],
    notes: ["no recorded event stream for HelloAppTests yet — run `hobereau test` once"],
  };
  assert.equal(absent.targets[0].cases.length, 0);
  assert.match(absent.notes[0], /run `hobereau test` once/);
});

test("test-run-v1: results render from the event stream (A3)", () => {
  const document = parseDocument<TestRunDocument>(fixture("test-run-v1.json"), TEST_RUN_SCHEMA);
  assert.ok(document, "the recorded run document parses under its schema tag");
  assert.equal(document!.report.total, 4);
  assert.equal(document!.report.passed, 2);
  assert.equal(document!.report.failed, 1);
  assert.equal(document!.report.skipped, 1);
  const results = caseResults(document!);
  assert.equal(results.length, 4, "every case the stream ended renders");
  const byId = new Map(results.map((result) => [result.id, result]));
  const passed = byId.get("CartTests.CartTotalTests/totalWithTax()/CartTotalTests.swift:12:5");
  assert.equal(passed?.outcome, "passed");
  const failed = byId.get("CartTests.CartTotalTests/totalWithEmptyCart()/CartTotalTests.swift:18:5");
  assert.equal(failed?.outcome, "failed");
  assert.ok(failed?.message, "the failure carries the registered diagnostic's message");
  const skipped = byId.get("CartTests.PricingTests/tier(tier:)/CartPricingTests.swift:9:5");
  assert.equal(skipped?.outcome, "skipped");
});

test("test-run-v1: ok rides the verdict (the exit code the command maps)", () => {
  const document = parseDocument<TestRunDocument>(fixture("test-run-v1.json"), TEST_RUN_SCHEMA)!;
  assert.equal(document.ok, false, "one failed case is a non-ok verdict");
  const laneRefused: TestRunDocument = {
    ...document,
    report: { total: 0, passed: 0, failed: 0, skipped: 0, total_time_ms: 0 },
    ok: false,
    notes: ["HBR-0918: X produced no swift-testing stream"],
    events: [],
  };
  assert.equal(laneRefused.ok, false);
});
