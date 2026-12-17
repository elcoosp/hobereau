//! The harness runner (the @vscode/test-electron convention): registers
//! the compiled suite files into mocha and runs them inside the
//! extension host.

import * as path from "path";
import Mocha from "mocha";

export function run(): Promise<void> {
  // The TDD UI: the suite/test globals the extension test file uses.
  const mocha = new Mocha({ ui: "tdd", color: true, timeout: 60_000 });
  return new Promise((resolve, reject) => {
    const testsRoot = path.resolve(__dirname, "..");
    mocha.addFile(path.resolve(testsRoot, "suite/extension.test.js"));
    mocha.run((failures) => {
      if (failures > 0) {
        reject(new Error(`${failures} tests failed`));
      } else {
        resolve();
      }
    });
  });
}
