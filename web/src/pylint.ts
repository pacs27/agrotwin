// Lint and format for a Python node's code. The engine runs the code as the body of a function of
// the node's inputs and `grid` (`engine/src/code_worker.py`, `source`), so Ruff reads it the same
// way: wrapped in that function, with `np`, `ndimage` and `math` as builtins, and what it says is
// moved back onto the code as written. Ruff (WebAssembly, ~11 MB) loads only when a code editor
// opens; until it has, the syntax errors come from the editor's own Python parser.

import type { Diagnostic } from "@codemirror/lint";
import type { EditorState } from "@codemirror/state";
import { syntaxTree } from "@codemirror/language";

/** The names the sandbox makes ready, with no import. */
export const READY = ["np", "ndimage", "math"];

/** What Ruff says of a place, as `@astral-sh/ruff-wasm-web` gives it (rows and columns from 1). */
export interface RuffDiagnostic {
  code: string | null;
  message: string;
  start_location: { row: number; column: number };
  end_location: { row: number; column: number };
  fix: {
    message: string | null;
    edits: { content: string | null; location: { row: number; column: number }; end_location: { row: number; column: number } }[];
  } | null;
}

/** The rules Ruff checks: syntax, pyflakes (undefined and unused names) and bugbear's common slips. */
export const SETTINGS = {
  "line-length": 100,
  "indent-width": 4,
  builtins: READY,
  lint: { select: ["E9", "F", "B"], ignore: ["F403", "F405"] },
  format: { "indent-style": "space", "quote-style": "double" },
};

const INDENT = "    ";

/** Whether `name` can be a parameter of the function the code is the body of. */
const isName = (name: string) => /^[A-Za-z_][A-Za-z0-9_]*$/.test(name);

/** The code as the engine runs it: the body of `def __agrotwin__(<inputs>, grid):` (line 1 is line 2). */
export function wrap(code: string, inputs: string[]): string {
  const params = [...inputs.filter(isName), "grid"].join(", ");
  const body = code.split("\n").map((l) => (l ? INDENT + l : l));
  return `def __agrotwin__(${params}):\n${body.join("\n")}${code.trim() ? "" : `${INDENT}pass`}\n`;
}

/** Formatted wrapped code back as the body: no `def` line, one indent less, one final newline. */
export function unwrap(wrapped: string): string {
  const lines = wrapped.split("\n").slice(1);
  const body = lines.map((l) => (l.startsWith(INDENT) ? l.slice(INDENT.length) : l.trimStart()));
  return body.join("\n").replace(/\s+$/, "") + "\n";
}

/** The offset in `code` of a Ruff place in the wrapped code. */
function offset(code: string, starts: number[], at: { row: number; column: number }): number {
  const line = Math.min(Math.max(at.row - 2, 0), starts.length - 1);
  const col = Math.max(at.column - 1 - INDENT.length, 0);
  const end = line + 1 < starts.length ? starts[line + 1] - 1 : code.length;
  return Math.min(starts[line] + col, end);
}

function lineStarts(code: string): number[] {
  const starts = [0];
  for (let i = 0; i < code.length; i++) if (code[i] === "\n") starts.push(i + 1);
  return starts;
}

/** Errors stop the code from running; the rest are warnings. */
function severity(code: string | null): "error" | "warning" {
  return !code || code === "invalid-syntax" || code.startsWith("E9") || ["F821", "F822", "F823", "F706", "F704"].includes(code) ? "error" : "warning";
}

/** Ruff's diagnostics of `wrap(code, …)` as the editor's, on `code`; a fix Ruff has becomes an action. */
export function fromRuff(code: string, diags: RuffDiagnostic[]): Diagnostic[] {
  const starts = lineStarts(code);
  return diags.map((d) => {
    const from = offset(code, starts, d.start_location);
    const to = Math.max(offset(code, starts, d.end_location), from);
    const out: Diagnostic = {
      from,
      to,
      severity: severity(d.code),
      source: d.code && d.code !== "invalid-syntax" ? `Ruff ${d.code}` : "Ruff",
      message: d.message,
    };
    const edits = d.fix?.edits ?? [];
    if (edits.length) {
      out.actions = [
        {
          name: d.fix?.message ?? "Fix",
          apply(view) {
            view.dispatch({
              changes: edits.map((e) => ({
                from: offset(code, starts, e.location),
                to: offset(code, starts, e.end_location),
                insert: (e.content ?? "").replace(/\n {4}/g, "\n"),
              })),
            });
          },
        },
      ];
    }
    return out;
  });
}

/** Where the editor's own Python parser could not read the code: what shows before Ruff has loaded. */
export function syntaxErrors(state: EditorState): Diagnostic[] {
  const out: Diagnostic[] = [];
  syntaxTree(state).iterate({
    enter(n) {
      if (!n.type.isError) return;
      const from = n.from;
      const to = Math.min(Math.max(n.to, from + 1), state.doc.length);
      if (out.some((d) => d.from === from)) return;
      out.push({ from: Math.min(from, to), to, severity: "error", source: "Python", message: "Python cannot read this" });
    },
  });
  return out;
}
