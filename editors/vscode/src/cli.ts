//! The thin client over the real `hobereau` CLI (HM-107's risk-table
//! mitigation): the extension spawns the binary the `hobereau.cliPath`
//! setting names with the A.11 global flags (`--repo`, `--json`) and
//! parses the one-final-object contract — one JSON document on stdout,
//! diagnostics on stderr, exit code 0/1/2.

import * as child_process from "node:child_process";
import * as vscode from "vscode";

/** The CLI invocation the thin client performs. */
export interface CliInvocation {
  /** The verb (`list`, `test`, ...). */
  readonly verb: string;
  /** The verb's arguments (already rendered, e.g. `--list`). */
  readonly args?: readonly string[];
  /** The worktree root `--repo` names. */
  readonly repoRoot: string;
}

/** The one-final-object result of a `--json` invocation. */
export interface CliResult<T> {
  /** The parsed final object (empty when the command refused). */
  readonly document: T | undefined;
  /** The process exit code (0 ok, 1 failure, 2 usage). */
  readonly exitCode: number;
  /** The diagnostics the CLI wrote to stderr. */
  readonly stderr: string;
}

/** The hobereau diagnostic shape a stderr render carries (best effort). */
export interface HobereauDiagnostic {
  /** The registered code (`HBR-0917`...). */
  readonly code?: string;
  /** The message text. */
  readonly message?: string;
}

/** The `hobereau.cliPath` setting (default `hobereau`). */
export function cliPath(): string {
  const configuration = vscode.workspace.getConfiguration("hobereau");
  return configuration.get<string>("cliPath", "hobereau");
}

/** Renders the A.11 global flags: `--repo` names the worktree root. */
export function globalFlags(invocation: CliInvocation): string[] {
  return ["--repo", invocation.repoRoot, ...invocation.args ?? []];
}

/**
 * Spawns the real CLI and parses the one-final-object contract: the last
 * non-empty stdout line is the JSON document (the contract allows no
 * other stdout writes), stderr carries diagnostics verbatim.
 *
 * Never throws on a non-zero exit — the caller decides what a refusal
 * means; `document` is `undefined` when stdout carried no object.
 */
export function runCliJson<T>(invocation: CliInvocation): Promise<CliResult<T>> {
  const argv = [cliPath(), invocation.verb, ...globalFlags(invocation), "--json"];
  return new Promise((resolve) => {
    child_process.execFile(
      argv[0],
      argv.slice(1),
      { cwd: invocation.repoRoot, maxBuffer: 16 * 1024 * 1024, timeout: 120_000 },
      (error, stdout, stderr) => {
        const exitCode = exitOf(error);
        const document = lastJsonObject(stdout) as T | undefined;
        resolve({ document, exitCode, stderr: String(stderr ?? "") });
      },
    );
  });
}

/** The typed refusal the stderr render names, when one rides. */
export function diagnosticFromStderr(stderr: string): HobereauDiagnostic | undefined {
  const match = /HBR-(\d{4})[^\n]*\n?/.exec(stderr);
  if (!match) {
    return undefined;
  }
  return { code: `HBR-${match[1]}`, message: stderr.trim() };
}

/** The exit code the exec callback reports (spawn failures ride 127). */
function exitOf(error: Error | null): number {
  const withCode = error as (Error & { code?: number | string }) | null;
  if (withCode && typeof withCode.code === "number") {
    return withCode.code;
  }
  return error ? 127 : 0;
}

/** The last non-empty stdout line, parsed as JSON (`undefined` otherwise). */
export function lastJsonObject(stdout: string): unknown {
  const lines = stdout.split("\n").map((line) => line.trim()).filter((line) => line !== "");
  const last = lines.at(-1);
  if (!last) {
    return undefined;
  }
  try {
    return JSON.parse(last);
  } catch {
    return undefined;
  }
}
