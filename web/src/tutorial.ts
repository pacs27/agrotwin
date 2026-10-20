// The tutorial (`docs/guide/*.md`, listed by `docs/TUTORIAL.md`) as the editor shows it: chapters
// cut at their screenshots, and links that go where a page of the editor can take them.

export interface Chapter {
  slug: string;
  title: string;
}

export type Part = { text: string } | { alt: string; src: string };

// Only the tutorial's own screenshots are pictures; `../images/` is where the Markdown files
// (read on GitHub too) keep them, and `/tutorial/images/` where the editor serves them.
const IMAGE = /^!\[([^\]]*)\]\((?:\.\.\/)?(images\/tutorial-[\w-]+\.(?:webp|svg))\)$/;

/** The lines of a chapter cut at its pictures: text to lay out, or a picture with its words. */
export function parts(doc: string): Part[] {
  const out: Part[] = [];
  let text: string[] = [];
  const flush = () => {
    if (text.some((l) => l.trim())) out.push({ text: text.join("\n") });
    text = [];
  };
  for (const line of doc.replace(/\r\n?/g, "\n").split("\n")) {
    const m = IMAGE.exec(line.trim());
    if (m) {
      flush();
      out.push({ alt: m[1], src: m[2] });
    } else text.push(line);
  }
  flush();
  return out;
}

/** The host a link to another chapter is written with, to catch its click (never visited). */
export const CHAPTER_HOST = "https://chapter.invalid/";
const REPO = "https://github.com/pacs27/agrotwin/blob/main/";

/** A chapter's links made ones the document renderer keeps (it keeps only web addresses): a
 * link to another chapter (`03-build-a-twin.md`) becomes one on `CHAPTER_HOST`; any other file of
 * the repository (`../ops/README.md`) becomes its page on GitHub; `#anchors` stay text. */
export function links(doc: string, chapters: Chapter[]): string {
  return doc.replace(/\]\(([^)\s]+)\)/g, (all, href: string) => {
    if (/^(https?:|#|mailto:)/i.test(href)) return all;
    const [file, anchor] = href.split("#");
    const slug = file.replace(/\.md$/, "");
    if (!file.includes("/") && chapters.some((c) => c.slug === slug)) return `](${CHAPTER_HOST}${slug})`;
    const path: string[] = ["docs", "guide"];
    for (const part of file.split("/")) {
      if (part === "..") path.pop();
      else if (part && part !== ".") path.push(part);
    }
    return `](${REPO}${path.join("/")}${anchor ? `#${anchor}` : ""})`;
  });
}

/** The chapter a click on a link names, if it names one. */
export function chapterOf(href: string): string | null {
  return href.startsWith(CHAPTER_HOST) ? href.slice(CHAPTER_HOST.length) : null;
}
