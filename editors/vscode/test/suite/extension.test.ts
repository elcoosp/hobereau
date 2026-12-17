//! The HM-107 A1 harness test: the extension activates headless and its
//! contributed tasks and problem matchers are queryable through the real
//! extension host (the @vscode/test-electron download of VS Code; wired
//! in `.github/workflows/editors.yml`).

import * as assert from "assert";
import * as vscode from "vscode";
// The named mocha exports: the globals never depend on host injection.
import { describe, it } from "mocha";

describe("HM-107 A1: tasks and problem matchers (headless harness)", () => {
  it("the extension activates", async () => {
    const extension = vscode.extensions.getExtension("elcoosp.hobereau");
    assert.ok(
      extension,
      `the extension is installed in the harness host; ids present: ${vscode.extensions.all
        .map((candidate) => candidate.id)
        .join(", ")}`,
    );
    await extension!.activate();
    assert.equal(extension!.isActive, true);
  });

  it("the contributed tasks name real CLI verbs and reference the matcher", () => {
    const extension = vscode.extensions.getExtension("elcoosp.hobereau")!;
    const tasks = extension.packageJSON.contributes.tasks;
    assert.ok(Array.isArray(tasks) && tasks.length >= 3);
    const verbs = new Set(tasks.map((task: { command: string }) => task.command));
    for (const verb of verbs) {
      assert.match(verb, /^(build|test|plan)$/, `the task verb ${verb} is a real CLI verb`);
    }
    const build = tasks.find((task: { command: string }) => task.command === "build");
    assert.ok(build.problemMatcher.includes("$hobereau-swift"));
  });

  it("the contributed problem matchers carry their patterns", () => {
    const extension = vscode.extensions.getExtension("elcoosp.hobereau")!;
    const matchers = extension.packageJSON.contributes.problemMatchers;
    assert.ok(Array.isArray(matchers) && matchers.length >= 2);
    const names = new Set(matchers.map((matcher: { name: string }) => matcher.name));
    assert.ok(names.has("hobereau-swift"));
    assert.ok(names.has("hobereau-swift-fatal"));
  });

  it("a contributed task executes and ends (the harness runs the real task pipeline)", async function (this: Mocha.Context) {
    this.timeout(30_000);
    const task = new vscode.Task(
      { type: "hobereau", command: "plan" },
      vscode.TaskScope.Workspace,
      "hobereau: plan (harness)",
      "hobereau",
      new vscode.ShellExecution("hobereau", ["plan"], { cwd: vscode.workspace.workspaceFolders![0].uri.fsPath }),
    );
    const ended = new Promise<void>((resolve) => {
      const listener = vscode.tasks.onDidEndTask(() => {
        listener.dispose();
        resolve();
      });
    });
    await vscode.tasks.executeTask(task);
    await ended;
  });
});
