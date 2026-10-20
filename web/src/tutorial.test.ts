import { describe, expect, it } from "vitest";
import { chapterOf, links, parts } from "./tutorial";

const chapters = [
  { slug: "01-first-twin", title: "Your first twin" },
  { slug: "02-concepts", title: "Key concepts" },
];

describe("tutorial parts", () => {
  it("cuts the text at its screenshots", () => {
    const doc = "# A\n\ntext\n\n![the editor](../images/tutorial-1-open.webp)\n\nmore\n";
    const out = parts(doc);
    expect(out.map((p) => ("text" in p ? p.text.trim() : p.src))).toEqual(["# A\n\ntext", "images/tutorial-1-open.webp", "more"]);
  });

  it("shows no picture but the tutorial's own", () => {
    const doc = "![x](https://example.com/a.webp)\n![y](../images/../../secret.webp)\n![z](../images/hero.webp)";
    expect(parts(doc).every((p) => "text" in p)).toBe(true);
  });
});

describe("tutorial links", () => {
  it("sends a link to a chapter to the chapter", () => {
    const out = links("see [concepts](02-concepts.md) and [more](02-concepts.md#units)", chapters);
    expect(out).toBe("see [concepts](https://chapter.invalid/02-concepts) and [more](https://chapter.invalid/02-concepts)");
    expect(chapterOf("https://chapter.invalid/02-concepts")).toBe("02-concepts");
    expect(chapterOf("https://example.com/")).toBeNull();
  });

  it("sends any other file to its page on GitHub", () => {
    expect(links("[ops](../ops/README.md)", chapters)).toBe("[ops](https://github.com/pacs27/agrotwin/blob/main/docs/ops/README.md)");
    expect(links("[examples](../../examples/README.md)", chapters)).toBe("[examples](https://github.com/pacs27/agrotwin/blob/main/examples/README.md)");
  });

  it("leaves web addresses alone", () => {
    expect(links("[a](https://example.com/x)", chapters)).toBe("[a](https://example.com/x)");
  });
});
