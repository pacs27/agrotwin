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

/** The sections of the palette with the ops that match `query` (title, help, id, group, family). */
export function sections(doc: Describe, query = ""): Section[] {
  const q = query.trim().toLowerCase();
  const ops = newest(doc.ops);
  const groups = doc.groups ?? [];
  return doc.sectors
    .map((sector) => {
      const mine = groups.filter((g) => g.sector === sector.key);
      const words = (o: OpDoc) => {
        const g = groups.find((x) => x.key === o.group);
        return `${o.title} ${o.help} ${o.op} ${sector.title} ${g?.title ?? ""} ${o.family ?? ""} ${o.qgis ?? ""}`.toLowerCase();
      };
      const listed = ops.filter((o) => (o.sector === sector.key || o.also?.includes(sector.key)) && (!q || words(o).includes(q)));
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
