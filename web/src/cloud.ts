// The flows hub: twins kept in the cloud (Supabase, `cloud/`), private or public, that people find,
// comment on and rate. Signing in (with Google) is optional: without it the public flows are read
// and opened; with it one keeps one's own, in sync with the twins of the folder. A flow from the
// cloud is only text: opening it runs nothing, and the engine checks it like any file.
//
// Who may see or change what is said by the database (row level security), not here.

import type { Session, SupabaseClient } from "@supabase/supabase-js";
import { useSyncExternalStore } from "react";
import { api } from "./api";

export type Visibility = "private" | "public";
export type Scope = "all" | "mine";
export type Sort = "top" | "new" | "name";

/** A flow as the hub lists it (`flow_cards`): no text. */
export interface Card {
  id: string;
  owner: string;
  name: string;
  about: string;
  tags: string[];
  visibility: Visibility;
  sha256: string;
  created_at: string;
  updated_at: string;
  owner_name: string;
  owner_avatar: string | null;
  /** The mean of its ratings (0 with none), how many, its comments, and one's own rating. */
  stars: number;
  ratings: number;
  comments: number;
  my_stars: number | null;
  /** The version its text is at (1, 2, 3...): every save of a new text is the next. */
  version: number;
}

/** One saved text of a flow (`flow_versions`), without the text. */
export interface Version {
  n: number;
  /** The version it was saved over (none for the first). */
  parent: number | null;
  message: string;
  sha256: string;
  author: string | null;
  created_at: string;
  profile: { name: string; avatar_url: string | null } | null;
}

/** A save refused because someone saved the flow since the version it started from (another
 * computer, another tab): `now` is the version the cloud is at. */
export class Conflict extends Error {
  constructor(
    message: string,
    readonly now: number,
  ) {
    super(message);
  }
}

export interface Comment {
  id: number;
  flow_id: string;
  author: string;
  body: string;
  created_at: string;
  profile: { name: string; avatar_url: string | null } | null;
}

export interface Person {
  id: string;
  name: string;
  avatar: string | null;
}

interface Cloud {
  /** `undefined` until the server said; `false` when it names no hub. */
  configured: boolean | undefined;
  person: Person | null;
}

let cloud: Cloud = { configured: undefined, person: null };
let client: SupabaseClient | null = null;
let starting: Promise<SupabaseClient | null> | undefined;
const listeners = new Set<() => void>();

function set(next: Partial<Cloud>): void {
  cloud = { ...cloud, ...next };
  for (const l of listeners) l();
}

function person(session: Session | null): Person | null {
  const user = session?.user;
  if (!user) return null;
  const meta = user.user_metadata ?? {};
  return {
    id: user.id,
    name: meta.full_name ?? meta.name ?? user.email ?? "",
    avatar: meta.avatar_url ?? meta.picture ?? null,
  };
}

/** The hub's client, made once from what the server says (`GET /api/cloud`); null without a hub.
 * Coming back from Google, it reads the sign in from the address and takes it out. */
export function connect(): Promise<SupabaseClient | null> {
  starting ??= (async () => {
    let where: { url?: string; key?: string };
    try {
      where = await api.cloud();
    } catch {
      where = {};
    }
    if (!where.url || !where.key) {
      set({ configured: false });
      return null;
    }
    const { createClient } = await import("@supabase/supabase-js");
    client = createClient(where.url, where.key, {
      auth: { flowType: "pkce", persistSession: true, detectSessionInUrl: true, storageKey: "agrotwin-cloud" },
    });
    const { data } = await client.auth.getSession();
    set({ configured: true, person: person(data.session) });
    client.auth.onAuthStateChange((_event, session) => set({ person: person(session) }));
    return client;
  })();
  return starting;
}

/** The hub as React sees it: whether there is one, and who is signed in. */
export function useCloud(): Cloud {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      void connect();
      return () => listeners.delete(l);
    },
    () => cloud,
  );
}

async function db(): Promise<SupabaseClient> {
  const c = await connect();
  if (!c) throw new Error("the flows hub is off here: `agrotwin cloud enable`, then reload");
  return c;
}

function ok<T>({ data, error }: { data: T | null; error: { message: string } | null }): T {
  if (error) throw new Error(error.message);
  return data as T;
}

/** Signs in with Google: the page goes there and comes back to the same address, signed in
 * (on the flows hub when it was there: the page is in the address, route.ts). */
export async function signIn(): Promise<void> {
  const c = await db();
  const { error } = await c.auth.signInWithOAuth({ provider: "google", options: { redirectTo: location.href } });
  if (error) throw new Error(error.message);
}

export async function signOut(): Promise<void> {
  await (await db()).auth.signOut();
}

/** The flows that match `q` (every word), best rated, newest or by name first. */
export async function findFlows(q: string, scope: Scope, sort: Sort): Promise<Card[]> {
  const c = await db();
  return ok(await c.rpc("find_flows", { q, scope, sort, lim: 120 }));
}

/** One flow's card, by its id (a link to its page); null when it is gone or not shown to one. */
export async function flowCard(id: string): Promise<Card | null> {
  const c = await db();
  return ok(await c.from("flow_cards").select("*").eq("id", id).maybeSingle<Card>());
}

/** A flow's text, the `.twin.yaml` it keeps. */
export async function flowText(id: string): Promise<string> {
  const c = await db();
  return ok(await c.from("flows").select("yaml").eq("id", id).single<{ yaml: string }>()).yaml;
}

export async function comments(id: string): Promise<Comment[]> {
  const c = await db();
  return ok(
    await c
      .from("flow_comments")
      .select("id, flow_id, author, body, created_at, profile:profiles(name, avatar_url)")
      .eq("flow_id", id)
      .order("created_at")
      .returns<Comment[]>(),
  );
}

export async function addComment(id: string, body: string): Promise<void> {
  ok(await (await db()).from("flow_comments").insert({ flow_id: id, body: body.trim() }));
}

export async function deleteComment(id: number): Promise<void> {
  ok(await (await db()).from("flow_comments").delete().eq("id", id));
}

/** Rates a flow 1 to 5 stars, or takes one's rating back with 0. */
export async function rate(id: string, stars: number): Promise<void> {
  ok(await (await db()).rpc("rate_flow", { flow: id, stars: Math.max(0, Math.round(stars)) }));
}

/** The tags of the public flows (the categories), the most used first. */
export async function flowTags(): Promise<{ tag: string; flows: number }[]> {
  return ok(await (await db()).rpc("flow_tags", { lim: 30 }));
}

/** How many public flows, people who shared one, and comments on them. */
export async function hubStats(): Promise<{ flows: number; people: number; comments: number }> {
  const rows: { flows: number; people: number; comments: number }[] = ok(await (await db()).rpc("hub_stats"));
  return rows[0] ?? { flows: 0, people: 0, comments: 0 };
}

/** What people said lately on public flows, newest first, each with its flow. */
export async function latestComments(n = 8): Promise<(Comment & { flow: { name: string; visibility: Visibility } })[]> {
  const c = await db();
  return ok(
    await c
      .from("flow_comments")
      .select("id, flow_id, author, body, created_at, profile:profiles(name, avatar_url), flow:flows!inner(name, visibility)")
      .eq("flow.visibility", "public")
      .order("created_at", { ascending: false })
      .limit(n)
      .returns<(Comment & { flow: { name: string; visibility: Visibility } })[]>(),
  );
}

/** The tag that marks a flow as a tutorial: one made to learn from, step by step. */
export const TUTORIAL = "tutorial";

export type Topic = "tutorial" | "satellite" | "water" | "weather" | "terrain" | "soil" | "trees" | "crops" | "other";

const TOPICS: [Topic, RegExp][] = [
  ["tutorial", /tutorial|learn|course|lesson|step by step|guide/],
  ["water", /irrigat|water|drip|pivot|epanet|hydraul|moisture|et0|evapo/],
  ["weather", /weather|rain|meteo|temperature|frost|climate|nasa power/],
  ["trees", /tree|olive|orchard|citrus|almond|crown|canopy|vine|vineyard/],
  ["crops", /crop|wheat|maize|corn|yield|harvest|aquacrop|season|weed/],
  ["terrain", /terrain|dem|lidar|slope|elevation|hydrolog|watershed|runoff/],
  ["soil", /soil|texture|lime|nitrogen|fertili|sample|prescription/],
  ["satellite", /satellite|sentinel|landsat|ndvi|ndre|ndwi|evi|hls|radar|sar|imagery|vigou?r/],
];

/** What a flow is mostly about, from its tags first, then its name and description: the picture
 * its card carries. */
export function topicOf(card: Pick<Card, "tags" | "name" | "about">): Topic {
  for (const text of [card.tags.join(" "), `${card.name} ${card.about}`]) {
    const lower = text.toLowerCase();
    for (const [topic, words] of TOPICS) if (words.test(lower)) return topic;
  }
  return "other";
}

/** A hue (0-359) that is always the same for the same name: the colour of its card. */
export function hueOf(name: string): number {
  let h = 0;
  for (const ch of name) h = (h * 31 + ch.codePointAt(0)!) % 360;
  return h;
}

/** Keeps a twin in the cloud as one of one's flows (new ones private), or its new text as the next
 * version, if the cloud is still at `existing.version` (else a `Conflict`, writing nothing). */
export async function upload(name: string, yaml: string, existing?: Card, message = ""): Promise<void> {
  const c = await db();
  await shareModules(c, yaml);
  if (!existing) {
    ok(await c.from("flows").insert({ name, yaml, visibility: "private", about: aboutOf(yaml) }));
    return;
  }
  const { error } = await c.rpc("save_flow", { flow: existing.id, yaml, message, base: existing.version });
  if (error?.code === "AT409") throw new Conflict(`${name} was saved again elsewhere: see its History`, Number(error.details));
  if (error) throw new Error(error.message);
}

/** The plugins in WebAssembly a twin runs, as the engine writes its `modules:` block:
 * `{name: "sha256:<hex>"}`. */
export function modulesOf(yaml: string): Record<string, string> {
  const out: Record<string, string> = {};
  const lines = yaml.split("\n");
  const start = lines.findIndex((l) => /^modules:\s*$/.test(l));
  if (start < 0) return out;
  for (const line of lines.slice(start + 1)) {
    const m = /^\s+([a-z0-9_]+):\s*["']?(sha256:[0-9a-f]{64})["']?\s*$/.exec(line);
    if (!m) break;
    out[m[1]] = m[2];
  }
  return out;
}

/** Puts in the hub each module the twin runs that is not there yet, read from this computer, so
 * whoever opens the flow can install it. The hub works out each one's hash from its bytes. */
async function shareModules(c: SupabaseClient, yaml: string): Promise<void> {
  for (const sha of Object.values(modulesOf(yaml))) {
    const hex = sha.slice("sha256:".length);
    const there: { sha256: string }[] = ok(await c.from("modules").select("sha256").eq("sha256", hex));
    if (there.length) continue;
    const module = await api.readModule(sha);
    const bytes = Uint8Array.from(atob(module.wasm), (ch) => ch.charCodeAt(0));
    const wasm = "\\x" + Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
    ok(await c.from("modules").insert({ name: module.name, wasm }));
  }
}

/** A flow's versions, newest first (not their texts). */
export async function history(id: string): Promise<Version[]> {
  const c = await db();
  return ok(
    await c
      .from("flow_versions")
      .select("n, parent, message, sha256, author, created_at, profile:profiles(name, avatar_url)")
      .eq("flow_id", id)
      .order("n", { ascending: false })
      .returns<Version[]>(),
  );
}

/** The text a flow had at version `n`. */
export async function versionText(id: string, n: number): Promise<string> {
  const c = await db();
  return ok(await c.from("flow_versions").select("yaml").eq("flow_id", id).eq("n", n).single<{ yaml: string }>()).yaml;
}

/** Goes back to version `n`: its text is saved again as a new version. Returns that version. */
export async function restore(id: string, n: number): Promise<number> {
  return ok(await (await db()).rpc("restore_flow", { flow: id, n }));
}

export async function change(id: string, fields: Partial<Pick<Card, "about" | "visibility" | "tags">>): Promise<void> {
  ok(await (await db()).from("flows").update(fields).eq("id", id));
}

export async function remove(id: string): Promise<void> {
  ok(await (await db()).from("flows").delete().eq("id", id));
}

// --- The twins of the folder and their copies in the cloud -----------------------------------

const TWIN = /\.twin\.ya?ml$/;

/** A twin file's name in the hub: the file's name without `.twin.yaml`. */
export function flowName(file: string): string {
  return file.replace(TWIN, "");
}

/** What a twin says it is about: the first sentence of the comment it starts with (as the
 * examples say it), or its `about:`, `title:` or `summary:` line. */
export function aboutOf(yaml: string): string {
  const lines: string[] = [];
  for (const line of yaml.split("\n")) {
    if (!line.startsWith("#") || !line.replace(/^[#\s]+/, "")) break;
    lines.push(line.replace(/^#+/, "").trim());
  }
  let text = lines.join(" ");
  const ends = [text.indexOf("? "), text.indexOf(". ")].filter((i) => i >= 0);
  if (ends.length) text = text.slice(0, Math.min(...ends) + 1);
  if (!text) text = /^\s*(?:about|title|summary):\s*(.+)$/m.exec(yaml)?.[1]?.trim().replace(/^(['"])(.*)\1$/, "$2") ?? "";
  return text.slice(0, 2000);
}

export async function sha256(text: string): Promise<string> {
  const bytes = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
  return [...new Uint8Array(bytes)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

export type SyncState = "here" | "cloud" | "same" | "changed";

/** A twin of the folder, its copy in the cloud, or both. */
export interface SyncRow {
  name: string;
  file?: string;
  card?: Card;
  state: SyncState;
}

/** The twins of the folder (`file → sha256` of its text) beside one's flows in the cloud, by name:
 * only here, only in the cloud, the same, or changed; by name. */
export function syncRows(local: Record<string, string>, mine: Card[]): SyncRow[] {
  const rows = new Map<string, SyncRow>();
  for (const file of Object.keys(local)) rows.set(flowName(file), { name: flowName(file), file, state: "here" });
  for (const card of mine) {
    const row = rows.get(card.name);
    if (!row) rows.set(card.name, { name: card.name, card, state: "cloud" });
    else {
      row.card = card;
      row.state = local[row.file!] === card.sha256 ? "same" : "changed";
    }
  }
  return [...rows.values()].sort((a, b) => a.name.localeCompare(b.name));
}

/** The twins of the folder by file, each with the SHA-256 of its text, and the texts. */
export async function localTwins(): Promise<{ texts: Record<string, string>; shas: Record<string, string> }> {
  const { texts } = await api.twinTexts();
  const shas: Record<string, string> = {};
  for (const [file, text] of Object.entries(texts)) shas[file] = await sha256(text);
  return { texts, shas };
}

/** "3 days ago": when something happened, in a few words. */
export function ago(when: string, now = Date.now()): string {
  const s = Math.max(0, (now - new Date(when).getTime()) / 1000);
  const steps: [number, string][] = [
    [60, "second"],
    [60, "minute"],
    [24, "hour"],
    [30, "day"],
    [12, "month"],
    [Infinity, "year"],
  ];
  let n = s;
  for (const [size, unit] of steps) {
    if (n < size) {
      const k = Math.floor(n);
      return unit === "second" ? "just now" : `${k} ${unit}${k === 1 ? "" : "s"} ago`;
    }
    n /= size;
  }
  return "";
}

/** A name for `name` that no twin of the folder has: `name`, else `name 2`, `name 3`... */
export function freeName(name: string, files: string[]): string {
  const taken = new Set(files.map((f) => flowName(f).toLowerCase()));
  if (!taken.has(name.toLowerCase())) return name;
  for (let i = 2; ; i++) if (!taken.has(`${name} ${i}`.toLowerCase())) return `${name} ${i}`;
}
