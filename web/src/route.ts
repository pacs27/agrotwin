// Where the editor is, in the address: a link copied and pasted opens the same page, and the
// browser's back and forward move between pages. `?twin=` (store.ts) names the twin open;
// these name the page over it:
//   ?hub=explore                 the flows hub, everyone's flows (`&q=`, `&topic=`, `&tag=`, `&sort=`)
//   ?hub=mine                    the flows hub, one's own twins (`&q=`)
//   ?flow=<id>                   one flow's page (`&tab=community`)
//   ?page=tutorial               the tutorial, a page of its own
import { useSyncExternalStore } from "react";

export type HubPage = "explore" | "mine";

export interface Route {
  hub?: HubPage;
  page?: "tutorial";
  flow?: string;
  tab?: string;
  q?: string;
  topic?: string;
  tag?: string;
  sort?: string;
}

const KEYS = ["hub", "page", "flow", "tab", "q", "topic", "tag", "sort"] as const;

/** The route a query string names; a word it does not know is left out. */
export function parseRoute(search: string): Route {
  const p = new URLSearchParams(search);
  const route: Route = {};
  for (const k of KEYS) {
    // Kept as written: a search typed letter by letter keeps its spaces.
    const v = p.get(k);
    if (v?.trim()) route[k] = v as never;
  }
  if (route.page && route.page !== "tutorial") delete route.page;
  if (route.hub && route.hub !== "explore" && route.hub !== "mine") route.hub = "explore";
  return route;
}

/** `href` with its route set to `route`: the other words (`twin`) stay as they are. */
export function withRoute(href: string, route: Route): string {
  const url = new URL(href);
  for (const k of KEYS) url.searchParams.delete(k);
  for (const k of KEYS) if (route[k]) url.searchParams.set(k, route[k]!);
  return url.href;
}

const listeners = new Set<() => void>();
let seen = "";
let current: Route = {};

function snapshot(): Route {
  if (location.href !== seen) {
    seen = location.href;
    current = parseRoute(location.search);
  }
  return current;
}

function subscribe(fn: () => void): () => void {
  listeners.add(fn);
  window.addEventListener("popstate", fn);
  return () => {
    listeners.delete(fn);
    window.removeEventListener("popstate", fn);
  };
}

/** Goes to `route`: a new page in the browser's history, or (`replace`) the same page changed,
 * as a search typed letter by letter. */
export function go(route: Route, replace = false): void {
  const href = withRoute(location.href, route);
  if (href === location.href) return;
  if (replace) window.history.replaceState(window.history.state, "", href);
  else window.history.pushState(null, "", href);
  for (const fn of listeners) fn();
}

/** Changes some words of the route in place (a search, a filter). */
export function tweak(patch: Partial<Route>): void {
  go({ ...snapshot(), ...patch }, true);
}

export function useRoute(): Route {
  return useSyncExternalStore(subscribe, snapshot);
}
