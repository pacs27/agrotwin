import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { python } from "@codemirror/lang-python";
import { ensureSyntaxTree } from "@codemirror/language";
import { EditorState } from "@codemirror/state";
import { describe, expect, it } from "vitest";
import init, { PositionEncoding, Workspace } from "@astral-sh/ruff-wasm-web";
import { fromRuff, SETTINGS, syntaxErrors, unwrap, wrap, type RuffDiagnostic } from "./pylint";

describe("a Python node's code as Ruff reads it", () => {
  it("is the body of a function of the inputs and grid, as the engine runs it", () => {
    expect(wrap("x = ndvi * 2\n\nreturn x\n", ["ndvi", "weather.rain"])).toBe("def __agrotwin__(ndvi, grid):\n    x = ndvi * 2\n\n    return x\n\n");
    expect(wrap("", ["ndvi"])).toBe("def __agrotwin__(ndvi, grid):\n    pass\n");
  });

  it("comes back from the function as written, with one final newline", () => {
    expect(unwrap("def __agrotwin__(ndvi, grid):\n    x = 1\n\n    return x\n\n")).toBe("x = 1\n\nreturn x\n");
  });

  it("places what Ruff says on the code as written", () => {
    const code = "y = foo + 1\nreturn y\n";
    const said: RuffDiagnostic = {
      code: "F821",
      message: "Undefined name `foo`",
      start_location: { row: 2, column: 9 },
      end_location: { row: 2, column: 12 },
      fix: null,
    };
    const [d] = fromRuff(code, [said]);
    expect(code.slice(d.from, d.to)).toBe("foo");
    expect(d.severity).toBe("error");
    expect(d.source).toBe("Ruff F821");
  });

  it("sees where its own parser cannot read the code", () => {
    const state = EditorState.create({ doc: "return (ndvi +\n", extensions: [python()] });
    ensureSyntaxTree(state, state.doc.length, 1000);
    expect(syntaxErrors(state).length).toBeGreaterThan(0);
    const fine = EditorState.create({ doc: "return ndvi * 2\n", extensions: [python()] });
    ensureSyntaxTree(fine, fine.doc.length, 1000);
    expect(syntaxErrors(fine)).toEqual([]);
  });

  it("with Ruff itself: inputs and np are known, an unknown name and an unused one are not", async () => {
    const wasm = createRequire(import.meta.url).resolve("@astral-sh/ruff-wasm-web/ruff_wasm_bg.wasm");
    await init({ module_or_path: readFileSync(wasm) });
    const ruff = new Workspace(SETTINGS, PositionEncoding.Utf16);
    const code = "x = 1\ny = np.where(ndvi > 0, ndvi, other)\nreturn y\n";
    const found = fromRuff(code, ruff.check(wrap(code, ["ndvi"])));
    expect(found.map((d) => [d.source, code.slice(d.from, d.to)])).toEqual([
      ["Ruff F821", "other"],
      ["Ruff F841", "x"],
    ]);
    expect(unwrap(ruff.format(wrap("y=np.where(ndvi>0,ndvi,0)\nreturn y", ["ndvi"])))).toBe("y = np.where(ndvi > 0, ndvi, 0)\nreturn y\n");
  });
});
