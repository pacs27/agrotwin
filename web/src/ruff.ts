// Ruff in the browser (`@astral-sh/ruff-wasm-web`), loaded the first time a code editor asks for
// it so the editor's own bundle does not carry it. `undefined` while it loads, `null` if it could
// not (the editor then lints with its own parser only).

import { fromRuff, SETTINGS, unwrap, wrap, type RuffDiagnostic } from "./pylint";
import type { Diagnostic } from "@codemirror/lint";

interface Ruff {
  check(contents: string): RuffDiagnostic[];
  format(contents: string): string;
}

let loading: Promise<Ruff | null> | undefined;

/** Ruff, loaded once. */
export function ruff(): Promise<Ruff | null> {
  loading ??= import("@astral-sh/ruff-wasm-web")
    .then(async (m) => {
      await m.default();
      return new m.Workspace(SETTINGS, m.PositionEncoding.Utf16) as Ruff;
    })
    .catch((e: unknown) => {
      console.warn("Ruff did not load; the code is checked by the editor's parser only", e);
      return null;
    });
  return loading;
}

/** What Ruff says of a node's code, on the code as written. */
export function lint(r: Ruff, code: string, inputs: string[]): Diagnostic[] {
  return fromRuff(code, r.check(wrap(code, inputs)));
}

/** The node's code as Ruff formats it, or `undefined` when it cannot (a syntax error). */
export function format(r: Ruff, code: string, inputs: string[]): string | undefined {
  try {
    return unwrap(r.format(wrap(code, inputs)));
  } catch {
    return undefined;
  }
}
