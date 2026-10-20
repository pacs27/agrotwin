// A flow's card is a short document in Markdown, written by anyone: it is read here into blocks
// and spans that the page lays out as React elements, never as HTML, so nothing in it runs. Only
// what a card needs: headings, paragraphs, lists, quotes, code, bold, italic and https links.

export type Span =
  | { kind: "text"; text: string }
  | { kind: "bold" | "italic"; spans: Span[] }
  | { kind: "code"; text: string }
  | { kind: "link"; href: string; spans: Span[] };

export type Block =
  | { kind: "heading"; level: 1 | 2 | 3; spans: Span[] }
  | { kind: "paragraph" | "quote"; spans: Span[] }
  | { kind: "list"; ordered: boolean; items: Span[][] }
  | { kind: "code"; text: string }
  | { kind: "rule" };

const INLINE = /(\\[\\`*_[\]()#>+\-.!])|(`[^`]+`)|(\*\*[^*]+\*\*|__[^_]+__)|(\*[^*\s][^*]*\*|_[^_\s][^_]*_)|(\[[^\]]+\]\([^)\s]+\))/;

/** The spans of one line: `code`, **bold**, *italic*, [text](https://…), and `\*` for a mark
 * that is only a character; the rest is text. */
export function spans(line: string): Span[] {
  const out: Span[] = [];
  const text = (t: string) => {
    const last = out[out.length - 1];
    if (last?.kind === "text") last.text += t;
    else out.push({ kind: "text", text: t });
  };
  let rest = line;
  while (rest) {
    const m = INLINE.exec(rest);
    if (!m) {
      text(rest);
      break;
    }
    if (m.index) text(rest.slice(0, m.index));
    const [all, escaped, code, bold, italic, link] = m;
    if (escaped) text(escaped[1]);
    else if (code) out.push({ kind: "code", text: code.slice(1, -1) });
    else if (bold) out.push({ kind: "bold", spans: spans(bold.slice(2, -2)) });
    else if (italic) out.push({ kind: "italic", spans: spans(italic.slice(1, -1)) });
    else if (link) {
      const [, words, href] = /^\[([^\]]+)\]\(([^)\s]+)\)$/.exec(link)!;
      // Only a web address is a link; anything else (javascript:, data:, a path) stays text.
      if (/^https:\/\//i.test(href)) out.push({ kind: "link", href, spans: spans(words) });
      else text(words);
    }
    rest = rest.slice(m.index + all.length);
  }
  return out;
}

/** The blocks of a document. */
export function blocks(doc: string): Block[] {
  const lines = doc.replace(/\r\n?/g, "\n").split("\n");
  const out: Block[] = [];
  let para: string[] = [];
  const flush = () => {
    if (para.length) out.push({ kind: "paragraph", spans: spans(para.join(" ")) });
    para = [];
  };
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    const trimmed = line.trim();
    if (!trimmed) {
      flush();
      continue;
    }
    if (trimmed.startsWith("```")) {
      flush();
      const code: string[] = [];
      while (++i < lines.length && !lines[i].trim().startsWith("```")) code.push(lines[i]);
      out.push({ kind: "code", text: code.join("\n") });
      continue;
    }
    const heading = /^(#{1,3})\s+(.*)$/.exec(trimmed);
    if (heading) {
      flush();
      out.push({ kind: "heading", level: heading[1].length as 1 | 2 | 3, spans: spans(heading[2].replace(/\s#+$/, "")) });
      continue;
    }
    if (/^(-{3,}|\*{3,})$/.test(trimmed)) {
      flush();
      out.push({ kind: "rule" });
      continue;
    }
    const item = /^([-*+]|\d+[.)])\s+(.*)$/.exec(trimmed);
    if (item) {
      flush();
      const ordered = /\d/.test(item[1]);
      // An item goes on over the indented lines that follow it, with no blank between.
      const words = [item[2]];
      while (i + 1 < lines.length && /^\s{2,}\S/.test(lines[i + 1]) && !/^([-*+]|\d+[.)])\s+/.test(lines[i + 1].trim()) && !lines[i + 1].trim().startsWith("```"))
        words.push(lines[++i].trim());
      const last = out[out.length - 1];
      if (last?.kind === "list" && last.ordered === ordered) last.items.push(spans(words.join(" ")));
      else out.push({ kind: "list", ordered, items: [spans(words.join(" "))] });
      continue;
    }
    if (trimmed.startsWith(">")) {
      flush();
      const quote = [trimmed.replace(/^>\s?/, "")];
      while (i + 1 < lines.length && lines[i + 1].trim().startsWith(">")) quote.push(lines[++i].trim().replace(/^>\s?/, ""));
      out.push({ kind: "quote", spans: spans(quote.join(" ")) });
      continue;
    }
    para.push(trimmed);
  }
  flush();
  return out;
}

function plain(s: Span[]): string {
  return s.map((x) => ("spans" in x ? plain(x.spans) : x.text)).join("");
}

/** What a list of flows shows of a card: its first paragraph (or list, or heading) as plain text. */
export function summaryOf(doc: string): string {
  const all = blocks(doc);
  const first = all.find((b) => b.kind === "paragraph") ?? all.find((b) => b.kind !== "code" && b.kind !== "rule");
  if (!first) return "";
  if (first.kind === "list") return first.items.map(plain).join(" · ");
  return "spans" in first ? plain(first.spans) : "";
}

/** The card a flow starts with: the sections people look for. */
export const CARD_TEMPLATE = `What this flow works out, in one sentence.

## What it does

- Step by step, what each node brings or computes.

## What it needs

- The plot (a shape), dates, and any keys of your own.

## How to use it

1. Open it in the editor.
2. Draw or paste your plot.
3. Run it.

## Results

What comes out, and how to read it.
`;
