import { describe, expect, it } from "vitest";
import { layout } from "./sketch";

describe("example sketch", () => {
  it("puts each step one column after the longest chain reaching it", () => {
    const at = layout({
      name: "x.twin.yaml",
      about: "",
      nodes: [
        { id: "a", op: "core/const@1" },
        { id: "b", op: "core/const@1" },
        { id: "c", op: "core/mul@1" },
        { id: "d", op: "core/expr@1" },
      ],
      wires: [
        ["a", "c"],
        ["c", "d"],
        ["a", "d"],
        ["b", "c"],
      ],
    });
    expect(at.get("a")).toEqual({ col: 0, row: 0 });
    expect(at.get("b")).toEqual({ col: 0, row: 1 });
    expect(at.get("c")).toEqual({ col: 1, row: 0 });
    expect(at.get("d")).toEqual({ col: 2, row: 0 });
  });
});
