//! The headless download-and-run entry (A1: the VS Code extension test
//! harness, headless). Wired in `.github/workflows/editors.yml`.

import * as path from "path";

async function main(): Promise<void> {
  const { runTests } = await import("@vscode/test-electron");
  try {
    await runTests({
      extensionDevelopmentPath: path.resolve(__dirname, "../../.."),
      extensionTestsPath: path.resolve(__dirname, "./index.js"),
      launchArgs: [
        "--disable-extensions",
        // The workspace folder the harness's task execution needs (the
        // extension root itself).
        path.resolve(__dirname, "../../.."),
      ],
    });
  } catch (error) {
    console.error("the headless harness failed:", error);
    process.exitCode = 1;
  }
}

void main();
