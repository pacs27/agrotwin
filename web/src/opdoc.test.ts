import { describe, expect, it } from "vitest";
import type { OpDoc } from "./api";
import { blocks } from "./markdown";
import { opTemplate } from "./opdoc";

const mul: OpDoc = {
  op: "core/mul@1",
  origin: "builtin",
  title: "Multiply",
  sector: "math",
  help: "Multiplies two layers.",
  summary: "a * b",
  kinds: ["layer"],
  inputs: { min: 2, max: 2, names: ["a", "b"] },
  params: [{ name: "scale", summary: "A factor.", default: 1 }],
};

describe("opTemplate", () => {
  it("starts from what the engine says, in the sections every page has", () => {
    const doc = opTemplate(mul);
    const heads = blocks(doc).filter((b) => b.kind === "heading").map((b) => (b.kind === "heading" ? b.level : 0));
    expect(heads[0]).toBe(1);
    expect(doc).toContain("`core/mul` · math");
    expect(doc).toContain("Multiplies two layers.");
    expect(doc).toContain("- **a**: what it takes.");
    expect(doc).toContain("- **scale** (default `1`): A factor.");
    for (const h of ["What it does", "When to use it", "Inputs", "Settings", "Output", "Example", "Limits", "References"]) expect(doc).toContain(`## ${h}`);
  });

  it("says a source takes nothing", () => {
    expect(opTemplate({ ...mul, inputs: { min: 0, max: 0, names: [] }, params: [] })).toContain("None: it is a source.");
  });
});
