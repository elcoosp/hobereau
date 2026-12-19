//! The destination/scheme/config/target pickers (HM-107 A2): every
//! picker reads the real `hobereau list --json` document and persists the
//! selection to the workspace state (`workspaceState` memento) — the
//! verbs then ride the persisted selection flags.

import * as vscode from "vscode";
import { runCliJson } from "./cli";
import {
  ListDocument,
  PersistedSelection,
  configurationEntries,
  destinationEntries,
  parseDocument,
  readSelection,
  schemeEntries,
  withSelection,
} from "./shapes";

/** The repo root the commands run against (`hobereau.repoRoot`). */
export function repoRoot(): string {
  const configuration = vscode.workspace.getConfiguration("hobereau");
  const folder = vscode.workspace.workspaceFolders?.[0]?.uri.fsPath ?? process.cwd();
  return configuration.get<string>("repoRoot", "${workspaceFolder}").replace(
    "${workspaceFolder}",
    folder,
  );
}

/** The document the pickers read, or the typed refusal. */
export async function listDocument(): Promise<ListDocument | undefined> {
  const result = await runCliJson<unknown>({ verb: "list", repoRoot: repoRoot() });
  return parseDocument<ListDocument>(result.document, "hobereau-list-v1");
}

/** One picker item: the label plus the value it persists. */
interface PickerItem extends vscode.QuickPickItem {
  /** The value persisted to the workspace state. */
  readonly value: string;
}

/** Renders plain entries as QuickPick items. */
function items(entries: readonly string[], detail: string): PickerItem[] {
  return entries.map((entry) => ({
    label: entry,
    detail,
    value: entry,
  }));
}

/** Runs one picker and persists its value under `field`. */
async function pickAndPersist(
  state: vscode.Memento,
  field: keyof PersistedSelection,
  title: string,
  entries: readonly string[],
  detail: string,
): Promise<string | undefined> {
  const current = readSelection(state)[field];
  const picked = await vscode.window.showQuickPick(items(entries, detail), {
    title,
    placeHolder: current ? `current: ${current}` : undefined,
  });
  if (!picked) {
    return undefined;
  }
  await state.update("hobereau.selection.v1", withSelection(readSelection(state), { [field]: picked.value }));
  return picked.value;
}

/** The scheme picker (A2): reads `list --json`, persists the selection. */
export async function pickScheme(state: vscode.Memento): Promise<string | undefined> {
  const document = await listDocument();
  if (!document) {
    void vscode.window.showErrorMessage(
      "hobereau list --json did not return a hobereau-list-v1 document (is the CLI on PATH?)",
    );
    return undefined;
  }
  return pickAndPersist(
    state,
    "scheme",
    "Hobereau: Select Scheme",
    schemeEntries(document),
    `project ${document.project}`,
  );
}

/** The configuration picker (A2). */
export async function pickConfiguration(state: vscode.Memento): Promise<string | undefined> {
  const document = await listDocument();
  if (!document) {
    void vscode.window.showErrorMessage(
      "hobereau list --json did not return a hobereau-list-v1 document (is the CLI on PATH?)",
    );
    return undefined;
  }
  return pickAndPersist(
    state,
    "configuration",
    "Hobereau: Select Configuration",
    configurationEntries(document),
    `project ${document.project}`,
  );
}

/** The destination picker (A2): the generic platform destination. */
export async function pickDestination(state: vscode.Memento): Promise<string | undefined> {
  const document = await listDocument();
  if (!document) {
    void vscode.window.showErrorMessage(
      "hobereau list --json did not return a hobereau-list-v1 document (is the CLI on PATH?)",
    );
    return undefined;
  }
  return pickAndPersist(
    state,
    "destination",
    "Hobereau: Select Destination",
    destinationEntries(document),
    `project ${document.project}`,
  );
}

/** The target picker (A2): the lowered target names. */
export async function pickTarget(state: vscode.Memento): Promise<string | undefined> {
  const document = await listDocument();
  if (!document) {
    void vscode.window.showErrorMessage(
      "hobereau list --json did not return a hobereau-list-v1 document (is the CLI on PATH?)",
    );
    return undefined;
  }
  return pickAndPersist(
    state,
    "target",
    "Hobereau: Select Target",
    document.targets.map((target) => target.name),
    `product ${document.targets.length} lowered target(s)`,
  );
}
