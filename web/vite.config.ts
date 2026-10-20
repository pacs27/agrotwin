// `pnpm dev` serves the editor with hot reload and sends the API to `agrotwin serve` on its
// default port; `pnpm build` writes `dist/`, which `agrotwin serve --web web/dist` serves.
// The tutorial (`docs/guide/*.md` and its screenshots) is published under `/tutorial/` in both,
// with `index.json` listing its chapters, so the editor shows the same pages the docs do.
import { readdirSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import react from "@vitejs/plugin-react";
import { defineConfig, type Plugin } from "vite";

const engine = "http://127.0.0.1:8765";
const docs = resolve(__dirname, "../docs");

/** The tutorial's files, by the path they are served at (below `/tutorial/`). */
function tutorialFiles(): Record<string, string | Buffer> {
  const files: Record<string, string | Buffer> = {};
  const chapters: { slug: string; title: string }[] = [];
  for (const f of readdirSync(resolve(docs, "guide")).sort()) {
    if (!/^\d\d-.*\.md$/.test(f)) continue;
    const text = readFileSync(resolve(docs, "guide", f), "utf8");
    const slug = f.replace(/\.md$/, "");
    files[`${slug}.md`] = text;
    chapters.push({ slug, title: /^# (.+)$/m.exec(text)?.[1] ?? slug });
  }
  files["index.json"] = JSON.stringify(chapters);
  for (const f of readdirSync(resolve(docs, "images")))
    if (/^tutorial-.*\.(webp|svg)$/.test(f)) files[`images/${f}`] = readFileSync(resolve(docs, "images", f));
  return files;
}

const KINDS: Record<string, string> = { md: "text/markdown; charset=utf-8", json: "application/json", webp: "image/webp", svg: "image/svg+xml" };

function tutorial(): Plugin {
  return {
    name: "agrotwin-tutorial",
    generateBundle() {
      for (const [name, source] of Object.entries(tutorialFiles()))
        this.emitFile({ type: "asset", fileName: `tutorial/${name}`, source });
    },
    configureServer(server) {
      server.middlewares.use("/tutorial", (req, res, next) => {
        const name = decodeURIComponent((req.url ?? "").split("?")[0]).replace(/^\//, "");
        const source = tutorialFiles()[name];
        if (source === undefined) return next();
        res.setHeader("Content-Type", KINDS[name.split(".").pop() ?? ""] ?? "application/octet-stream");
        res.end(source);
      });
    },
  };
}

export default defineConfig({
  plugins: [react(), tutorial()],
  server: { proxy: { "/api": engine, "/files": engine } },
  build: { chunkSizeWarningLimit: 2500 },
});
