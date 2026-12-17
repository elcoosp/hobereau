//! The extension entry point: the thin client over the real CLI only
//! (HM-107's risk-table mitigation). Activation registers the pickers
//! (A2), the Test Explorer (A3) and the task resolution for the
//! `hobereau` custom task type. The BSP surface stays a real process:
//! `hobereau bsp` writes `buildServer.json`/`.bsp/hobereau.json` on
//! startup and serves stdio — the extension never front-runs it; the
//! Neovim/VS Code sourcekit-lsp setups point the language server at the
//! running server's discovery files.

import * as vscode from "vscode";
import { pickConfiguration, pickDestination, pickScheme, pickTarget, repoRoot } from "./pickers";
import { registerTestExplorer } from "./testexplorer";

/**
 * Activates the extension: the commands, the Test Explorer and the
 * task resolution for the `hobereau` custom task type.
 */
export function activate(context: vscode.ExtensionContext): void {
  context.subscriptions.push(
    vscode.commands.registerCommand("hobereau.pickScheme", () =>
      pickScheme(context.workspaceState),
    ),
    vscode.commands.registerCommand("hobereau.pickDestination", () =>
      pickDestination(context.workspaceState),
    ),
    vscode.commands.registerCommand("hobereau.pickTarget", () =>
      pickTarget(context.workspaceState),
    ),
    vscode.commands.registerCommand("hobereau.pickConfiguration", () =>
      pickConfiguration(context.workspaceState),
    ),
    vscode.commands.registerCommand("hobereau.refreshTests", () =>
      vscode.commands.executeCommand("testing.refreshTests"),
    ),
    vscode.tasks.registerTaskProvider("hobereau", {
      provideTasks(token?: vscode.CancellationToken): vscode.Task[] {
        return hobereauTasks(context, token);
      },
      resolveTask(task: vscode.Task): vscode.Task {
        return task;
      },
    }),
  );
  registerTestExplorer(context);
}

/** Deactivates (nothing persistent — every seam is a spawned process). */
export function deactivate(): void {
  // The TestController and the command subscriptions ride the
  // extension context's disposal.
}

/** The contributed `hobereau` tasks: one shell task per CLI verb. */
function hobereauTasks(
  context: vscode.ExtensionContext,
  token?: vscode.CancellationToken,
): vscode.Task[] {
  void token;
  const root = vscode.workspace.workspaceFolders?.[0];
  if (!root) {
    return [];
  }
  const definitions = context.extensionUri;
  void definitions;
  const build = new vscode.Task(
    { type: "hobereau", command: "build" },
    root,
    "hobereau: build",
    "hobereau",
    new vscode.ShellExecution("hobereau", ["build", "--repo", repoRoot()], { cwd: root.uri.fsPath }),
    "$hobereau-swift",
  );
  build.group = vscode.TaskGroup.Build;
  const test = new vscode.Task(
    { type: "hobereau", command: "test" },
    root,
    "hobereau: test",
    "hobereau",
    new vscode.ShellExecution("hobereau", ["test", "--repo", repoRoot()], { cwd: root.uri.fsPath }),
  );
  test.group = vscode.TaskGroup.Test;
  const plan = new vscode.Task(
    { type: "hobereau", command: "plan" },
    root,
    "hobereau: plan",
    "hobereau",
    new vscode.ShellExecution("hobereau", ["plan", "--repo", repoRoot()], { cwd: root.uri.fsPath }),
  );
  return [build, test, plan];
}

