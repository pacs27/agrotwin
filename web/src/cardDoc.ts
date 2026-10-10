// A flow's card in the word processor and back. The card is kept as Markdown (markdown.ts reads
// it, never as HTML); the editor works on a document of paragraphs, headings, lists, quotes, code
// and rules with bold, italic, code and https links on the words. Both ways go through the same
// blocks and spans, so what the editor shows is what the page shows, and anything the Markdown
// cannot say (an underline, a nested list) is not kept.

import type { JSONContent } from "@tiptap/react";
import { blocks, type Span } from "./markdown";

type Mark = NonNullable<JSONContent["marks"]>[number];

function inline(spans: Span[], marks: Mark[] = []): JSONContent[] {
  return spans.flatMap((s): JSONContent[] => {
    switch (s.kind) {
      case "text":
        return s.text ? [{ type: "text", text: s.text, ...(marks.length ? { marks } : {}) }] : [];
      case "code":
        return s.text ? [{ type: "text", text: s.text, marks: [...marks, { type: "code" }] }] : [];
      case "bold":
        return inline(s.spans, [...marks, { type: "bold" }]);
      case "italic":
        return inline(s.spans, [...marks, { type: "italic" }]);
      case "link":
        return inline(s.spans, [...marks, { type: "link", attrs: { href: s.href } }]);
    }
  });
}

function para(spans: Span[]): JSONContent {
  const content = inline(spans);
  return content.length ? { type: "paragraph", content } : { type: "paragraph" };
}

/** A card's Markdown as the editor's document. */
export function toEditor(doc: string): JSONContent {
  const content = blocks(doc).map((b): JSONContent => {
    switch (b.kind) {
      case "heading": {
        const content = inline(b.spans);
        return { type: "heading", attrs: { level: b.level }, ...(content.length ? { content } : {}) };
      }
      case "paragraph":
        return para(b.spans);
      case "quote":
        return { type: "blockquote", content: [para(b.spans)] };
      case "list":
        return {
          type: b.ordered ? "orderedList" : "bulletList",
          content: b.items.map((item) => ({ type: "listItem", content: [para(item)] })),
        };
      case "code":
        return { type: "codeBlock", ...(b.text ? { content: [{ type: "text", text: b.text }] } : {}) };
      case "rule":
        return { type: "horizontalRule" };
    }
  });
  return { type: "doc", content: content.length ? content : [{ type: "paragraph" }] };
}

/** Words as Markdown text: the characters that would be read as marks are escaped. */
function escape(text: string): string {
  return text.replace(/[\\`*_[\]]/g, "\\$&");
}

/** At the start of a block, what would make it a heading, a quote or a list item. */
function escapeStart(line: string): string {
  if (/^\d+[.)]\s/.test(line)) return line.replace(/^(\d+)([.)])/, "$1\\$2");
  return /^[#>+-]/.test(line) ? `\\${line}` : line;
}

const ORDER = ["link", "bold", "italic"] as const;
type Open = { type: (typeof ORDER)[number]; href?: string };

function sameMark(a: Open, b: Open): boolean {
  return a.type === b.type && a.href === b.href;
}

function close(m: Open): string {
  return m.type === "link" ? `](${m.href})` : m.type === "bold" ? "**" : "_";
}

function open(m: Open): string {
  return m.type === "link" ? "[" : m.type === "bold" ? "**" : "_";
}

/** The words of a block as Markdown: marks opened and closed around runs of text, bold as `**` and italic as `_`, so bold words with an italic one inside (or the other
 * way round) read back the same. */
function words(nodes: JSONContent[] = []): string {
  let out = "";
  const stack: Open[] = [];
  for (const n of nodes) {
    if (n.type === "hardBreak") {
      out += " ";
      continue;
    }
    if (n.type !== "text" || !n.text) {
      out += words(n.content);
      continue;
    }
    const marks = n.marks ?? [];
    const want: Open[] = ORDER.flatMap((t) =>
      marks
        .filter((m) => m.type === t)
        .map((m) => (t === "link" ? { type: t, href: safeHref(String(m.attrs?.href ?? "")) } : { type: t }))
        .filter((m) => m.type !== "link" || m.href),
    );
    // The marks already open stay open as long as they are wanted; the rest open inside them.
    let keep = 0;
    while (keep < stack.length && want.some((w) => sameMark(w, stack[keep]))) keep++;
    while (stack.length > keep) out += close(stack.pop()!);
    for (const m of want.filter((w) => !stack.some((o) => sameMark(o, w)))) {
      out += open(m);
      stack.push(m);
    }
    out += marks.some((m) => m.type === "code") ? `\`${n.text.replace(/`/g, "'")}\`` : escape(n.text);
  }
  while (stack.length) out += close(stack.pop()!);
  return out.replace(/\s*\n\s*/g, " ");
}

/** Only a web address is kept as a link, written so the Markdown reads it whole. */
function safeHref(href: string): string {
  const h = href.trim();
  return /^https:\/\//i.test(h) ? h.replace(/\s/g, "%20").replace(/\)/g, "%29") : "";
}

/** The text of a node: the words of a block run on, blocks are apart. */
function plain(n: JSONContent): string {
  const inline = n.type === "paragraph" || n.type === "heading" || n.type === "codeBlock";
  return n.text ?? (n.type === "hardBreak" ? " " : (n.content ?? []).map(plain).join(inline ? "" : " "));
}

function block(n: JSONContent): string[] {
  switch (n.type) {
    case "heading": {
      const level = Math.min(3, Math.max(1, Number(n.attrs?.level ?? 1)));
      const text = words(n.content).trim();
      return text ? [`${"#".repeat(level)} ${text}`] : [];
    }
    case "paragraph": {
      const text = words(n.content).trim();
      return text ? [escapeStart(text)] : [];
    }
    case "blockquote": {
      const text = (n.content ?? []).map((c) => words(c.content ?? [c]).trim()).filter(Boolean).join(" ");
      return text ? [`> ${text}`] : [];
    }
    case "bulletList":
    case "orderedList": {
      const items = listItems(n);
      return items.length ? [items.map((t, i) => (n.type === "orderedList" ? `${i + 1}. ` : "- ") + t).join("\n")] : [];
    }
    case "codeBlock":
      return [`\`\`\`\n${plain(n).replace(/^```/gm, "'''")}\n\`\`\``];
    case "horizontalRule":
      return ["---"];
    default: {
      const text = escapeStart(escape(plain(n).trim()));
      return text ? [text] : [];
    }
  }
}

/** A list's items, each one line; a list inside an item adds its items after it. */
function listItems(list: JSONContent): string[] {
  return (list.content ?? []).flatMap((item) => {
    const own = (item.content ?? [])
      .filter((c) => c.type !== "bulletList" && c.type !== "orderedList")
      .map((c) => words(c.content ?? []).trim())
      .filter(Boolean)
      .join(" ");
    const inner = (item.content ?? []).filter((c) => c.type === "bulletList" || c.type === "orderedList").flatMap(listItems);
    return [...(own ? [own] : []), ...inner];
  });
}

/** The editor's document as a card's Markdown. */
export function fromEditor(doc: JSONContent): string {
  return (doc.content ?? []).flatMap(block).join("\n\n");
}

/** How many words a card has, as a word processor counts them. */
export function wordCount(doc: JSONContent): number {
  return plain(doc).split(/\s+/).filter(Boolean).length;
}
