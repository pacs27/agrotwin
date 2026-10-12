import { describe, expect, it } from "vitest";
import { builtScript } from "./fresh";

describe("builtScript", () => {
  it("finds the hashed script of a built page", () => {
    const html = `<head><script>theme()</script><script type="module" crossorigin src="/assets/index-AbC12.js"></script></head>`;
    expect(builtScript(html)).toBe("/assets/index-AbC12.js");
  });

  it("finds none in the page Vite serves while developing", () => {
    expect(builtScript(`<script type="module" src="/src/main.tsx"></script>`)).toBeUndefined();
  });
});
