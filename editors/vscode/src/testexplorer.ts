//! The Test Explorer (HM-107 A3): the native `TestController` over the
//! real `hobereau test --list --json` document and the run's event
//! stream. Discovery rides `test --list --json`; a run spawns
//! `hobereau test` and maps the stream's events onto results — pass,
//! fail (with the registered diagnostic) and skip, never a guess.

import * as vscode from "vscode";
import { diagnosticFromStderr, runCliJson } from "./cli";
import {
  PersistedSelection,
  TestListDocument,
  TestRunDocument,
  caseResults,
  parseDocument,
  readSelection,
  selectionFlags,
} from "./shapes";

/** The controller id the extension registers (the tests view's root). */
const CONTROLLER_ID = "hobereau-tests";

/** The profile the run button binds (the real CLI run). */
const RUN_PROFILE = vscode.TestRunProfileKind.Run;

/** The cancellation token type the run bridge receives. */
type RunToken = vscode.CancellationToken;

/** Builds the controller: discovery, run profile, refresh command. */
export function registerTestExplorer(
  context: vscode.ExtensionContext,
): vscode.TestController {
  const controller = vscode.tests.createTestController(CONTROLLER_ID, "Hobereau Tests");
  controller.refreshHandler = () => void refresh(controller, context.workspaceState);
  const profile = controller.createRunProfile("Run Tests", RUN_PROFILE, (request, token) => {
    const run = controller.createTestRun(request, "hobereau test", false);
    return runTests(controller, request, run, context.workspaceState, token).finally(() => {
      // The run ends in runTests; the profile callback only bridges.
    });
  });
  profile.isDefault = true;
  refresh(controller, context.workspaceState).catch((error: unknown) => {
    void vscode.window.showErrorMessage(`hobereau test discovery failed: ${String(error)}`);
  });
  context.subscriptions.push(controller);
  return controller;
}

/** The id one test item carries (target/case ids stay URI-safe). */
function caseItemId(target: string, caseId: string): string {
  return `${target}::${caseId}`;
}

/**
 * Discovery (A3, the list half): `hobereau test --list --json` over the
 * real lowering; every target becomes a suite item, every recorded case
 * a leaf. Absent discovery shows the target with the typed guidance as
 * its description — the extension never invents cases.
 */
export async function refresh(
  controller: vscode.TestController,
  state: vscode.Memento,
): Promise<void> {
  const selection = readSelection(state);
  const result = await runCliJson<unknown>({
    verb: "test",
    args: ["--list", ...selectionFlags(selection)],
    repoRoot: workspaceRoot(),
  });
  const document = parseDocument<TestListDocument>(result.document, "hobereau-test-list-v1");
  controller.items.replace([]);
  if (!document) {
    return;
  }
  for (const target of document.targets) {
    const suite = controller.createTestItem(target.name, target.name);
    suite.description =
      target.discovery === "recorded"
        ? undefined
        : "run `hobereau test` once to record the discovery stream";
    for (const testCase of target.cases) {
      const filePath = testCase.source?.filePath;
      const uri = filePath
        ? vscode.Uri.joinPath(vscode.Uri.file(workspaceRoot()), filePath)
        : undefined;
      const item = controller.createTestItem(
        caseItemId(target.name, testCase.id),
        testCase.displayName ?? testCase.name,
        uri,
      );
      if (filePath && testCase.source?.line !== undefined) {
        item.range = new vscode.Range(
          new vscode.Position(testCase.source.line - 1, testCase.source.column ?? 1),
          new vscode.Position(testCase.source.line - 1, testCase.source.column ?? 1),
        );
      }
      suite.children.add(item);
    }
    controller.items.add(suite);
  }
}

/** The workspace root the verbs run against. */
function workspaceRoot(): string {
  const configuration = vscode.workspace.getConfiguration("hobereau");
  const folder = vscode.workspace.workspaceFolders?.[0]?.uri.fsPath ?? process.cwd();
  return configuration.get<string>("repoRoot", "${workspaceFolder}").replace(
    "${workspaceFolder}",
    folder,
  );
}

/** The run (A3, the results half): spawns `hobereau test`, maps the
 * event stream onto the run's results. */
export async function runTests(
  controller: vscode.TestController,
  request: vscode.TestRunRequest,
  run: vscode.TestRun,
  state: vscode.Memento,
  token?: RunToken,
): Promise<void> {
  const selection: PersistedSelection = readSelection(state);
  const queued = collectRequested(controller, request);
  for (const item of queued) {
    run.enqueued(item);
  }
  const result = await runCliJson<unknown>({
    verb: "test",
    args: selectionFlags(selection),
    repoRoot: workspaceRoot(),
  });
  const document = parseDocument<TestRunDocument>(result.document, "hobereau-test-run-v1");
  if (!document) {
    const diagnostic = diagnosticFromStderr(result.stderr);
    const message = diagnostic?.code
      ? `hobereau test refused (${diagnostic.code})`
      : "hobereau test did not return a hobereau-test-run-v1 document";
    for (const item of queued) {
      run.failed(item, new vscode.TestMessage(message), undefined);
    }
    run.end();
    return;
  }
  const outcomes = caseResults(document);
  const byId = new Map(queued.map((item) => [item.id, item]));
  for (const outcome of outcomes) {
    for (const [target, items] of itemsByCaseId(queued)) {
      const item = items.get(`${target}::${outcome.id}`);
      if (!item) {
        continue;
      }
      const duration = outcome.durationMs;
      if (outcome.outcome === "passed") {
        run.passed(item, duration);
      } else if (outcome.outcome === "skipped") {
        run.skipped(item);
      } else {
        run.failed(
          item,
          new vscode.TestMessage(outcome.message ?? "the test case failed"),
          duration,
        );
      }
      byId.delete(item.id);
    }
  }
  for (const item of byId.values()) {
    run.errored(item, new vscode.TestMessage("the event stream reported no result for this item"));
  }
  if (token?.isCancellationRequested) {
    run.end();
    return;
  }
  run.end();
}

/** The requested items (children ride their parents). */
function collectRequested(
  controller: vscode.TestController,
  request: vscode.TestRunRequest,
): vscode.TestItem[] {
  const collected: vscode.TestItem[] = [];
  const visit = (item: vscode.TestItem): void => {
    collected.push(item);
    item.children.forEach(visit);
  };
  if (request.include) {
    for (const item of request.include) {
      visit(item);
    }
  } else {
    controller.items.forEach(visit);
  }
  return collected;
}

/** Indexes the requested leaves by their case id (the target prefix). */
function itemsByCaseId(
  items: readonly vscode.TestItem[],
): Map<string, Map<string, vscode.TestItem>> {
  const byTarget = new Map<string, Map<string, vscode.TestItem>>();
  for (const item of items) {
    const separator = item.id.indexOf("::");
    if (separator === -1) {
      continue;
    }
    const target = item.id.slice(0, separator);
    const caseId = item.id.slice(separator + 2);
    const inner = byTarget.get(target) ?? new Map<string, vscode.TestItem>();
    inner.set(caseId, item);
    byTarget.set(target, inner);
  }
  return byTarget;
}
