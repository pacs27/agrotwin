// The palette as `describe` orders it: sector > group > family (a constellation, a provider) > op.
// An op is listed in its own sector and in the sectors it names in `also`; groups and families
// are optional, so a `describe` without them lists each sector's ops as they come.

import type { Describe, Group, OpDoc, Sector } from "./api";
import { newest } from "./explain";

export interface Family {
  family?: string;
  ops: OpDoc[];
}

export interface Section {
  sector: Sector;
  groups: { group?: Group; families: Family[] }[];
}

function families(ops: OpDoc[]): Family[] {
  const out: Family[] = [];
  for (const o of ops) {
    const at = out.find((f) => f.family === o.family);
    if (at) at.ops.push(o);
    else out.push({ family: o.family, ops: [o] });
  }
  // Ops of no family first, then each family where it first appears.
  return out.sort((a, b) => Number(a.family !== undefined) - Number(b.family !== undefined));
}

/** An op's name without its version (`terrain/wetness@1` → `terrain/wetness`): what a favourite keeps. */
export const opName = (op: string) => op.split("@")[0];

/** The words of a text, lowercased, split at anything that is not a letter or a digit. */
function terms(text: string): string[] {
  return text.toLowerCase().split(/[^\p{L}\p{N}]+/u).filter(Boolean);
}

/** Whether every word of the query starts a word of `text`, in any order (`fill dep` finds
 * "Fill depressions"; `rain` does not find "terrain"). */
function matches(q: string[], text: string): boolean {
  const words = terms(text);
  return q.every((t) => words.some((w) => w.startsWith(t)));
}

/**
 * The sections of the palette with the ops that match `query` (title, help, tags, id, group,
 * family, QGIS name; every word of it starts one of theirs, in any order). Without a query the palette is short: an op
 * the engine marks `search_only` is listed only when searched for or starred (in `favourites`,
 * names without version), so every step is still one search away.
 */
export function sections(doc: Describe, query = "", favourites: string[] = []): Section[] {
  const q = terms(query);
  const ops = newest(doc.ops);
  const groups = doc.groups ?? [];
  return doc.sectors
    .map((sector) => {
      const mine = groups.filter((g) => g.sector === sector.key);
      const words = (o: OpDoc) => {
        const g = groups.find((x) => x.key === o.group);
        return `${o.title} ${o.help} ${o.op} ${sector.title} ${g?.title ?? ""} ${o.family ?? ""} ${o.qgis ?? ""} ${(o.tags ?? []).join(" ")}`;
      };
      const shown = (o: OpDoc) => (q.length ? matches(q, words(o)) : !o.search_only || favourites.includes(opName(o.op)));
      const listed = ops.filter((o) => (o.sector === sector.key || o.also?.includes(sector.key)) && shown(o));
      // In a sector it is only listed in, an op's group (of its own sector) does not apply.
      const groupOf = (o: OpDoc) => (o.sector === sector.key ? mine.find((g) => g.key === o.group) : undefined);
      const out: Section["groups"] = [];
      const loose = listed.filter((o) => !groupOf(o));
      if (loose.length) out.push({ families: families(loose) });
      for (const g of mine) {
        const in_ = listed.filter((o) => groupOf(o) === g);
        if (in_.length) out.push({ group: g, families: families(in_) });
      }
      return { sector, groups: out };
    })
    .filter((s) => s.groups.length);
}

/** The ops starred, newest version of each, in the order they were starred. */
export function starred(doc: Describe, favourites: string[]): OpDoc[] {
  const ops = newest(doc.ops);
  return favourites.flatMap((name) => ops.filter((o) => opName(o.op) === name));
}

/** How many ops the palette lists only when searched for. */
export function hidden(doc: Describe): number {
  return newest(doc.ops).filter((o) => o.search_only).length;
}

/** The tags most ops share, most shared first: the chips under the search box. */
export function topTags(doc: Describe, count = 10): string[] {
  const seen = new Map<string, number>();
  for (const o of newest(doc.ops)) for (const t of new Set(o.tags ?? [])) seen.set(t, (seen.get(t) ?? 0) + 1);
  return [...seen]
    .filter(([, n]) => n > 1)
    .sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]))
    .slice(0, count)
    .map(([t]) => t);
}
