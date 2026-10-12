// Settings: a value set once (a date, a number, a word, a record or a table) and wired into the params of many nodes,
// `start: {from: sowing}`. The engine puts the setting's value in place of the wire and checks it
// as that param (`engine/src/setting.rs`); here the editor only reads and writes the wires.

import type { OpDoc, Param } from "./api";
import { node, opKey, setParam, type Graph } from "./graph";
import { show, widgetOf, type Option } from "./params";

/** The ops of settings, and the kind of value each holds. */
export const SETTINGS: Record<string, SettingKind> = {
  "core/date@1": "date",
  "core/number@1": "number",
  "core/choice@1": "choice",
  "core/data@1": "data",
};

export type SettingKind = "date" | "number" | "choice" | "data";

export function isSetting(op: string | undefined): boolean {
  return op !== undefined && op in SETTINGS;
}

/** The setting a param value is wired from: `{from: <id>}`, or nothing for a value in the box. */
export function wiredFrom(value: unknown): string | undefined {
  if (!value || typeof value !== "object" || Array.isArray(value)) return undefined;
  const keys = Object.keys(value);
  const from = (value as { from?: unknown }).from;
  return keys.length === 1 && typeof from === "string" ? from.trim() : undefined;
}

export interface Wire {
  /** The node whose param is wired. */
  to: string;
  param: string;
  /** The setting it comes from. */
  from: string;
}

/** Every param wired from a setting, node by node in the graph's order. */
export function wires(graph: Graph): Wire[] {
  const out: Wire[] = [];
  for (const n of graph.nodes) {
    for (const [param, value] of Object.entries(n.params ?? {})) {
      const from = wiredFrom(value);
      if (from) out.push({ to: n.id, param, from });
    }
  }
  return out;
}

/** The params of node `id` that are wired, in their order. */
export function wiredParams(graph: Graph, id: string): Wire[] {
  return wires(graph).filter((w) => w.to === id);
}

/** The kind of setting a param takes: a date, a number or a word; none for the rest (a shape, a table). */
export function settingKindOf(p: Param): SettingKind | undefined {
  const s = p.schema ?? {};
  if (s.format === "date-time" || s.format === "date") return "date";
  const widget = widgetOf(p);
  switch (widget.kind) {
    case "time":
      return "date";
    case "number":
    case "slider":
      return "number";
    case "choice":
      return s.type === "number" || s.type === "integer" ? "number" : "choice";
    default:
      return s.type === "string" && p.name !== "expr" ? "choice" : undefined;
  }
}

/** Whether a setting of `kind` can be wired into `p`: one of its kind, or a Data setting into a param
 * that takes a record or a table (`x-data`, e.g. AquaCrop's `crop`). */
export function takesSetting(p: Param, kind: SettingKind | undefined): boolean {
  if (!kind) return false;
  return settingKindOf(p) === kind || (kind === "data" && p.schema?.["x-data"] === true);
}

/** The params of `to`'s op setting `from` can be wired into: those of its kind, the free ones first. */
export function paramsFor(graph: Graph, ops: Map<string, OpDoc>, from: string, to: string): Param[] {
  const source = node(graph, from);
  const target = node(graph, to);
  const kind = source && SETTINGS[source.op];
  const op = target && ops.get(opKey(target));
  if (!kind || !op || isSetting(target.op)) return [];
  const fits = op.params.filter((p) => takesSetting(p, kind));
  const free = (p: Param) => wiredFrom(target.params?.[p.name]) === undefined;
  return [...fits.filter(free), ...fits.filter((p) => !free(p))];
}

/** Param `param` of `to` wired from the setting `from`. */
export function wire(graph: Graph, to: string, param: string, from: string): Graph {
  return setParam(graph, to, param, { from });
}

/** Param `param` of `to` no longer wired: it keeps the setting's value, now written in its box. */
export function unwire(graph: Graph, to: string, param: string): Graph {
  const from = wiredFrom(node(graph, to)?.params?.[param]);
  const value = from ? node(graph, from)?.params?.value : undefined;
  return setParam(graph, to, param, value);
}

/** Every wire from `id` undone (the setting is going away): each param keeps its value. */
export function unwireAll(graph: Graph, id: string): Graph {
  let out = graph;
  for (const w of wires(graph)) if (w.from === id) out = unwire(out, w.to, w.param);
  return out;
}

/** Wires from `from` renamed to come from `to`. */
export function renameWires(graph: Graph, from: string, to: string): Graph {
  let out = graph;
  for (const w of wires(graph)) if (w.from === from) out = setParam(out, w.to, w.param, { from: to });
  return out;
}

/**
 * What a choice setting can be: the words of the params it is wired into (those every one of
 * them takes, when they are closed lists), or nothing when it is not wired yet.
 */
export function choicesOf(graph: Graph, ops: Map<string, OpDoc>, id: string): Option[] {
  let out: Option[] | undefined;
  for (const w of wires(graph)) {
    if (w.from !== id) continue;
    const to = node(graph, w.to);
    const p = ops.get(to ? opKey(to) : "")?.params.find((q) => q.name === w.param);
    const widget = p && widgetOf(p);
    if (widget?.kind !== "choice") continue;
    out = out ? out.filter((o) => widget.options.some((x) => x.value === o.value)) : widget.options;
  }
  return out ?? [];
}

/** The value a setting holds, in a few words for its node (`1 Apr 2026`, `60`, `refill`,
 * `maize_gdd + 2`, `3 rows`). */
export function settingText(value: unknown): string {
  if (Array.isArray(value)) return `${value.length} ${value.length === 1 ? "row" : "rows"}`;
  if (value && typeof value === "object") {
    const record = value as Record<string, unknown>;
    const keys = Object.keys(record).filter((k) => k !== "preset");
    if (typeof record.preset === "string") return keys.length ? `${record.preset} + ${keys.length}` : record.preset;
    return `${keys.length} ${keys.length === 1 ? "field" : "fields"}`;
  }
  const text = show(value);
  const day = /^(\d{4})-(\d{2})-(\d{2})T00:00:00Z$/.exec(text);
  if (!day) return text;
  const months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
  return `${Number(day[3])} ${months[Number(day[2]) - 1]} ${day[1]}`;
}
