import { describe, expect, it } from "vitest";
import { blocks, spans, summaryOf } from "./markdown";

describe("a flow's card", () => {
  it("reads headings, paragraphs, lists, quotes and code", () => {
    const doc = "# NDVI\n\nThe *greenness* of a\nplot.\n\n## Steps\n\n- fetch\n- index\n\n1. one\n2. two\n\n> careful\n\n```\nir: x\n```\n---";
    expect(blocks(doc).map((b) => b.kind)).toEqual(["heading", "paragraph", "heading", "list", "list", "quote", "code", "rule"]);
    expect(blocks(doc)[1]).toEqual({
      kind: "paragraph",
      spans: [{ kind: "text", text: "The " }, { kind: "italic", spans: [{ kind: "text", text: "greenness" }] }, { kind: "text", text: " of a plot." }],
    });
    expect(blocks(doc)[4]).toMatchObject({ kind: "list", ordered: true, items: [[{ text: "one" }], [{ text: "two" }]] });
    expect(blocks(doc)[6]).toEqual({ kind: "code", text: "ir: x" });
  });

  it("keeps an item's indented lines in the item", () => {
    const [list] = blocks("- one that goes\n  on to a second line\n- two\n\nafter");
    expect(list).toMatchObject({ kind: "list", ordered: false });
    expect(list.kind === "list" && list.items.length).toBe(2);
    expect(list.kind === "list" && summaryOf("- one that goes\n  on to a second line")).toBe("one that goes on to a second line");
  });

  it("reads bold, code and links, and only https links are links", () => {
    expect(spans("**big** `x` [doc](https://example.org)")).toEqual([
      { kind: "bold", spans: [{ kind: "text", text: "big" }] },
      { kind: "text", text: " " },
      { kind: "code", text: "x" },
      { kind: "text", text: " " },
      { kind: "link", href: "https://example.org", spans: [{ kind: "text", text: "doc" }] },
    ]);
    expect(spans("[run](javascript:alert(1))")).toEqual([{ kind: "text", text: "run)" }]);
  });

  it("is summed up by its first paragraph, as plain text", () => {
    expect(summaryOf("# Title\n\nThe **water** a vine needs.\n\nMore.")).toBe("The water a vine needs.");
    expect(summaryOf("Plain words")).toBe("Plain words");
    expect(summaryOf("")).toBe("");
  });
});
