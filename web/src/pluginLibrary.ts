// The plugin library: each plugin with the steps it brings, searchable like a palette manager.

import type { OpDoc, PluginDoc } from "./api";

export type Filter = "all" | "on" | "off";

export interface Entry {
  plugin: PluginDoc;
  /** The steps of the plugin, in the order the engine lists them; empty when it is not on. */
  ops: OpDoc[];
}

/** The steps of a plugin: those whose op id is in one of its namespaces. */
export function entries(plugins: PluginDoc[], ops: OpDoc[]): Entry[] {
  return plugins
    .map((plugin) => ({
      plugin,
      ops: ops.filter((o) => plugin.namespaces.some((n) => o.op.startsWith(`${n}/`)) && !o.replaced_by && !o.hidden),
    }))
    .sort((a, b) => Number(b.plugin.installed) - Number(a.plugin.installed) || a.plugin.name.localeCompare(b.plugin.name));
}

/** What a query looks at: the plugin's name, words and namespaces, and each step's title, id,
 * summary and tags. Every word of the query must be found (any order, any case). */
export function search(list: Entry[], query: string, filter: Filter): Entry[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  return list.filter((e) => {
    if (filter === "on" && !e.plugin.installed) return false;
    if (filter === "off" && e.plugin.installed) return false;
    if (words.length === 0) return true;
    const text = [
      e.plugin.name,
      e.plugin.description,
      ...e.plugin.namespaces,
      ...e.ops.flatMap((o) => [o.op, o.title, o.summary, ...(o.tags ?? [])]),
    ]
      .join(" ")
      .toLowerCase();
    return words.every((w) => text.includes(w));
  });
}

/** The steps of an entry that a query points at (all of them when it is empty). */
export function matching(e: Entry, query: string): OpDoc[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (words.length === 0) return e.ops;
  return e.ops.filter((o) => {
    const text = [o.op, o.title, o.summary, ...(o.tags ?? [])].join(" ").toLowerCase();
    return words.every((w) => text.includes(w));
  });
}
