// Where each step of an example sits in its small drawing (`ui/ExampleSketch.tsx`).

import type { OpExample } from "./api";

/** Each step's column (the longest chain of wires reaching it) and row within that column. */
export function layout(ex: OpExample): Map<string, { col: number; row: number }> {
  const depth = new Map(ex.nodes.map((n) => [n.id, 0]));
  for (let pass = 0; pass < ex.nodes.length; pass++) {
    let moved = false;
    for (const [from, to] of ex.wires) {
      const d = (depth.get(from) ?? 0) + 1;
      if (from !== to && d > (depth.get(to) ?? 0)) {
        depth.set(to, d);
        moved = true;
      }
    }
    if (!moved) break;
  }
  const rows = new Map<number, number>();
  const at = new Map<string, { col: number; row: number }>();
  for (const n of ex.nodes) {
    const col = depth.get(n.id) ?? 0;
    const row = rows.get(col) ?? 0;
    rows.set(col, row + 1);
    at.set(n.id, { col, row });
  }
  return at;
}
