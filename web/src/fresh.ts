// The editor's page follows its own build: when `web/dist` is built again (`just editor` keeps a
// build watching `web/src`), an open page reloads itself, or says so while it has unsaved changes.

/** The page's script a built `index.html` loads (`/assets/index-<hash>.js`); `undefined` when none. */
export function builtScript(html: string): string | undefined {
  return /<script[^>]*\ssrc="([^"]*\/assets\/[^"]+\.js)"/.exec(html)?.[1];
}

/**
 * Looks every `ms` for a newer build than the one this page runs. `busy` says whether reloading now
 * would lose work: then `told` is called once, and the page reloads as soon as it is not busy.
 */
export function followBuild(busy: () => boolean, told: () => void, ms = 2000): void {
  const mine = builtScript(document.documentElement.outerHTML);
  // A page Vite serves while developing reloads on its own, and has no built script.
  if (import.meta.env.DEV || !mine) return;
  let newer = false;
  setInterval(async () => {
    if (!newer) {
      try {
        const page = await fetch("/", { cache: "no-store" });
        const now = page.ok ? builtScript(await page.text()) : undefined;
        newer = !!now && now !== mine;
      } catch {
        return; // the server restarting: the next look tries again
      }
      if (newer && busy()) told();
    }
    if (newer && !busy()) location.reload();
  }, ms);
}
