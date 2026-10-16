// Runs in the editor: the twin open shown over one run, a twin of the folder with values of its
// own (`runs/<name>/run.yaml`; the engine's `run.rs`). The canvas keeps the twin: its nodes and
// wires are the twin's for every run. What the run holds is a value of a node: a setting's value,
// a drawn shape, a param of the twin's `flow:` block, or any param the run sets as `<node>.<param>`.
// While a run is on show, the editor shows those values (`overlay`) and an edit to one of them goes
// to the run, not to the twin (`divert`). The engine reads and checks the values; this only puts
// them where they go.

import { setParam, type Graph } from "./graph";
import { isSetting } from "./settings";
import { DRAWN } from "./shapes";

/** A param of a node a run's value goes to. */
export interface Target {
  node: string;
  param: string;
}

/** What a run sets by a name of its own, in the order of the twin, with where each value goes:
 * a setting by its id (its `value`), a drawn shape by its id (its `geometry`), a param of the
 * twin's `flow:` block by its name (each node it sets). */
export function runKeys(graph: Graph): Map<string, Target[]> {
  const out = new Map<string, Target[]>();
  for (const n of graph.nodes) {
    if (isSetting(n.op)) out.set(n.id, [{ node: n.id, param: "value" }]);
    else if (DRAWN[n.op] !== undefined) out.set(n.id, [{ node: n.id, param: "geometry" }]);
  }
  const flow = graph.flow as { params?: Record<string, { set?: string | string[] }> } | undefined;
  for (const [name, p] of Object.entries(flow?.params ?? {})) {
    if (out.has(name)) continue;
    const sets = typeof p?.set === "string" ? [p.set] : Array.isArray(p?.set) ? p.set : [];
    const targets = sets.flatMap((s) => {
      const [node, param] = s.split(".");
      return node && param ? [{ node: node.trim(), param: param.trim() }] : [];
    });
    if (targets.length) out.set(name, targets);
  }
  return out;
}

/** Where the value `key` of a run goes: its targets, or the node and param `<node>.<param>` names. */
function targetsOf(keys: Map<string, Target[]>, key: string): Target[] {
  const named = keys.get(key);
  if (named) return named;
  const [node, param] = key.split(".");
  return node && param ? [{ node, param }] : [];
}

/** The key of a run's values that the param `param` of node `node` is: one of `runKeys`, or
 * `<node>.<param>` when the run sets it so; none for a param that stays the twin's. */
export function keyOf(graph: Graph, set: Record<string, unknown>, node: string, param: string): string | undefined {
  for (const [key, targets] of runKeys(graph)) if (targets.some((t) => t.node === node && t.param === param)) return key;
  const dotted = `${node}.${param}`;
  return dotted in set ? dotted : undefined;
}

/** `graph` with the values of a run in place, as it is computed for that run. */
export function overlay(graph: Graph, set: Record<string, unknown>): Graph {
  const keys = runKeys(graph);
  let out = graph;
  for (const [key, value] of Object.entries(set)) {
    for (const t of targetsOf(keys, key)) {
      if (out.nodes.some((n) => n.id === t.node)) out = setParam(out, t.node, t.param, value);
    }
  }
  return out;
}

const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);

/**
 * The edit from `prev` to `next` (both the twin, without a run's values) split in two: the params a
 * run holds that changed go into its values (`set`, a new object, or none when nothing went
 * there), and `graph` is `next` with those params as `prev` had them; nodes and wires stay. A
 * value of a node no longer in the twin is dropped from the run's.
 */
export function divert(prev: Graph, next: Graph, set: Record<string, unknown>): { graph: Graph; set?: Record<string, unknown> } {
  let graph = next;
  let out: Record<string, unknown> | undefined;
  const before = new Map(prev.nodes.map((n) => [n.id, n]));
  for (const n of next.nodes) {
    const was = before.get(n.id);
    if (!was || was.op !== n.op) continue; // a node added (or remade): the twin's
    const names = new Set([...Object.keys(n.params ?? {}), ...Object.keys(was.params ?? {})]);
    for (const p of names) {
      const now = n.params?.[p];
      const then = was.params?.[p];
      if (same(now, then)) continue;
      const key = keyOf(next, set, n.id, p);
      if (!key) continue;
      out ??= { ...set };
      if (now === undefined) delete out[key];
      else out[key] = now;
      graph = setParam(graph, n.id, p, then);
    }
  }
  // Values whose node is gone: the run cannot set them any more.
  const keys = runKeys(graph);
  for (const key of Object.keys(out ?? set)) {
    const targets = targetsOf(keys, key);
    if (targets.length && targets.every((t) => graph.nodes.some((n) => n.id === t.node))) continue;
    out ??= { ...set };
    delete out[key];
  }
  return { graph, set: out };
}

/** A value on a short line: a shape as its type and parts, a long text cut. */
export function shortValue(value: unknown): string {
  if (value && typeof value === "object" && "type" in value) {
    const g = value as { type: string; coordinates?: unknown[] };
    const parts = Array.isArray(g.coordinates) && g.type.startsWith("Multi") ? ` · ${g.coordinates.length}` : "";
    return `${g.type}${parts}`;
  }
  const text = typeof value === "string" ? value.replace(/T00:00:00Z$/, "") : JSON.stringify(value);
  return text.length > 32 ? `${text.slice(0, 29)}…` : text;
}
