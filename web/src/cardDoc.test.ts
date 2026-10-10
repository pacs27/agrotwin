import { describe, expect, it } from "vitest";
import { fromEditor, toEditor, wordCount } from "./cardDoc";
import { spans } from "./markdown";

const CARD = `The water a **vine** needs, zone by zone.

## What it does

- Reads _Sentinel-2_ and [Open-Meteo](https://open-meteo.com)
- Splits the plot in \`3\` zones

1. Draw the plot
2. Run it

> Check the **dates** first.

\`\`\`
ir: agrotwin/1
\`\`\`

---`;

describe("a card in the word processor", () => {
  it("goes there and back unchanged", () => {
    expect(fromEditor(toEditor(CARD))).toBe(CARD);
  });

  it("is a document of headings, lists, quotes, code and marked words", () => {
    const doc = toEditor(CARD);
    expect(doc.content?.map((n) => n.type)).toEqual(["paragraph", "heading", "bulletList", "orderedList", "blockquote", "codeBlock", "horizontalRule"]);
    expect(doc.content?.[0].content?.[1]).toEqual({ type: "text", text: "vine", marks: [{ type: "bold" }] });
    expect(doc.content?.[2].content?.[0].content?.[0].content?.[1]).toEqual({ type: "text", text: "Sentinel-2", marks: [{ type: "italic" }] });
  });

  it("writes marks that overlap so they read back the same", () => {
    const md = fromEditor({
      type: "doc",
      content: [
        {
          type: "paragraph",
          content: [
            { type: "text", text: "all ", marks: [{ type: "bold" }] },
            { type: "text", text: "of", marks: [{ type: "bold" }, { type: "italic" }] },
            { type: "text", text: " it", marks: [{ type: "bold" }] },
          ],
        },
      ],
    });
    expect(md).toBe("**all _of_ it**");
    expect(fromEditor(toEditor(md))).toBe(md);
    expect(fromEditor(toEditor("_all **of** it_"))).toBe("_all **of** it_");
    expect(fromEditor(toEditor("*old italic*"))).toBe("_old italic_");
  });

  it("keeps typed marks as characters, and drops links that are not https", () => {
    const md = fromEditor({
      type: "doc",
      content: [
        { type: "paragraph", content: [{ type: "text", text: "- 2*3 is snake_case [x]" }] },
        { type: "paragraph", content: [{ type: "text", text: "2024. A year" }] },
        { type: "paragraph", content: [{ type: "text", text: "run", marks: [{ type: "link", attrs: { href: "javascript:alert(1)" } }] }] },
      ],
    });
    expect(md).toBe("\\- 2\\*3 is snake\\_case \\[x\\]\n\n2024\\. A year\n\nrun");
    expect(toEditor(md).content?.map((n) => n.content?.[0].text)).toEqual(["- 2*3 is snake_case [x]", "2024. A year", "run"]);
    expect(spans("a \\*b\\* c")).toEqual([{ kind: "text", text: "a *b* c" }]);
  });

  it("flattens a list inside a list, and counts words", () => {
    const md = fromEditor({
      type: "doc",
      content: [
        {
          type: "bulletList",
          content: [
            {
              type: "listItem",
              content: [
                { type: "paragraph", content: [{ type: "text", text: "one" }] },
                { type: "bulletList", content: [{ type: "listItem", content: [{ type: "paragraph", content: [{ type: "text", text: "two" }] }] }] },
              ],
            },
          ],
        },
      ],
    });
    expect(md).toBe("- one\n- two");
    expect(wordCount(toEditor("A **bo**ld card\n\n- with words"))).toBe(5);
    expect(fromEditor(toEditor(""))).toBe("");
  });
});
