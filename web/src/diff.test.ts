import { describe, expect, it } from "vitest";
import { around, counts, diffLines } from "./diff";

const kinds = (before: string, after: string) => diffLines(before, after).map((l) => (l.kind === "skip" ? "skip" : `${l.kind}:${l.text}`));

describe("diffLines", () => {
  it("keeps equal texts as they are", () => {
    expect(kinds("a\nb", "a\nb")).toEqual(["same:a", "same:b"]);
  });

  it("finds a changed parameter between kept lines", () => {
    expect(kinds("id: ndvi\n  freq: P1D\nend", "id: ndvi\n  freq: P1W\nend")).toEqual([
      "same:id: ndvi",
      "del:  freq: P1D",
      "add:  freq: P1W",
      "same:end",
    ]);
  });

  it("finds nodes put in and taken out", () => {
    const lines = diffLines("a\nb\nc\nd", "a\nc\nd\ne");
    expect(counts(lines)).toEqual({ added: 1, removed: 1 });
    expect(lines.find((l) => l.kind === "del")).toMatchObject({ text: "b", a: 2 });
    expect(lines.find((l) => l.kind === "add")).toMatchObject({ text: "e", b: 4 });
  });

  it("numbers lines in each text", () => {
    const lines = diffLines("x\ny", "new\nx\ny");
    expect(lines[0]).toEqual({ kind: "add", text: "new", b: 1 });
    expect(lines[1]).toEqual({ kind: "same", text: "x", a: 1, b: 2 });
  });
});

describe("around", () => {
  it("leaves out the unchanged lines far from a change", () => {
    const before = Array.from({ length: 20 }, (_, i) => `l${i}`).join("\n");
    const after = before.replace("l10", "L10");
    const shown = around(diffLines(before, after), 2);
    expect(shown[0]).toEqual({ kind: "skip", lines: 8 });
    expect(shown.filter((l) => l.kind !== "skip")).toHaveLength(6);
    expect(shown.at(-1)).toEqual({ kind: "skip", lines: 7 });
  });

  it("shows nothing but a skip for equal texts", () => {
    expect(around(diffLines("a\nb", "a\nb"))).toEqual([{ kind: "skip", lines: 2 }]);
  });
});
