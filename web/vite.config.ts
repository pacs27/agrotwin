// `pnpm dev` serves the editor with hot reload and sends the API to `agrotwin serve` on its
// default port; `pnpm build` writes `dist/`, which `agrotwin serve --web web/dist` serves.
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

const engine = "http://127.0.0.1:8765";

export default defineConfig({
  plugins: [react()],
  server: { proxy: { "/api": engine, "/files": engine } },
  build: { chunkSizeWarningLimit: 2500 },
});
