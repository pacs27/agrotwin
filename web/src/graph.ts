// The graph the editor holds: Twin IR as the engine reads it, edited without side effects.
// Nothing here knows what an op does; `describe` and `graph.add` answer that.

export interface IrNode {
  id: string;
  op: string;
  inputs?: string[];
  params?: Record<string, unknown>;
}

/** An output the twin writes by itself; the engine reads it and writes it back canonical. */
export interface Trigger {
  on?: string;
  every?: string;
  on_new?: string;
  layer?: string;
  format?: string;
  uri?: string;
  options?: Record<string, unknown>;
}

/** What a scenario puts in place of a layer: a number in its units, or another layer. */
export type Replacement = number | { layer: string };

export interface Graph {
  ir: string;
  nodes: IrNode[];
  triggers?: Trigger[];
  scenarios?: Record<string, Record<string, Replacement>>;
  // `catalog`, `area`, `period`, `crop`: kept as read.
  [key: string]: unknown;
}

export const IR = "agrotwin/1";

export function emptyGraph(): Graph {
  return { ir: IR, nodes: [] };
}

const ID = /^[a-z][a-z0-9_]*$/;

export function validId(id: string): boolean {
  return ID.test(id);
}

/** A fresh id from the op's name: `core/mul@1` → `mul`, then `mul_2`, `mul_3`. */
export function newId(graph: Graph, op: string): string {
  const name = op.split("/").pop()!.split("@")[0].toLowerCase().replace(/[^a-z0-9_]/g, "_");
  const base = validId(name) ? name : `n_${name}`;
  const taken = new Set(graph.nodes.map((n) => n.id));
  if (!taken.has(base)) return base;
  for (let i = 2; ; i++) if (!taken.has(`${base}_${i}`)) return `${base}_${i}`;
}

export function node(graph: Graph, id: string): IrNode | undefined {
  return graph.nodes.find((n) => n.id === id);
}

function replace(graph: Graph, nodes: IrNode[]): Graph {
  return { ...graph, nodes };
}

export function addNode(graph: Graph, op: string, params: Record<string, unknown> = {}): [Graph, string] {
  const id = newId(graph, op);
  const added: IrNode = { id, op, inputs: [], params };
  return [replace(graph, [...graph.nodes, added]), id];
}

/**
 * A copy of `copied` (from this graph or another): same op and params, no inputs, a fresh id
 * from its own (`ndvi` → `ndvi_2`).
 */
export function pasteNode(graph: Graph, copied: IrNode): [Graph, string] {
  const base = copied.id.replace(/_\d+$/, "");
  const taken = new Set(graph.nodes.map((n) => n.id));
  let id = base;
  for (let i = 2; taken.has(id); i++) id = `${base}_${i}`;
  const params = structuredClone(copied.params ?? {});
  return [replace(graph, [...graph.nodes, { id, op: copied.op, inputs: [], params }]), id];
}

/**
 * Without the node, without it among the inputs of the others, and without the replacements of it
 * or by it. A trigger that names it stays, for the engine to say so.
 */
export function removeNode(graph: Graph, id: string): Graph {
  const out = replace(
    graph,
    graph.nodes
      .filter((n) => n.id !== id)
      .map((n) => (n.inputs?.includes(id) ? { ...n, inputs: n.inputs.filter((i) => i !== id) } : n)),
  );
  if (!graph.scenarios) return out;
  const uses = ([k, r]: [string, Replacement]) => k === id || (typeof r === "object" && r.layer === id);
  const scenarios = Object.fromEntries(
    Object.entries(graph.scenarios).map(([name, rs]) => [name, Object.fromEntries(Object.entries(rs).filter((e) => !uses(e)))]),
  );
  return { ...out, scenarios };
}

/** Whether `to` is reached from `from` through inputs (so `from` → `to` would be a cycle back). */
export function dependsOn(graph: Graph, from: string, to: string): boolean {
  const seen = new Set<string>();
  const stack = [from];
  while (stack.length) {
    const id = stack.pop()!;
    if (id === to) return true;
    if (seen.has(id)) continue;
    seen.add(id);
    stack.push(...(node(graph, id)?.inputs ?? []));
  }
  return false;
}

/**
 * `from` into input `slot` of `to`. A slot past the end appends; a cycle is refused with the
 * reason, since the engine could not order it.
 */
export function connect(graph: Graph, from: string, to: string, slot: number): Graph | string {
  if (from === to) return "a node cannot take its own output";
  if (dependsOn(graph, from, to)) return `\`${from}\` already depends on \`${to}\``;
  return replace(
    graph,
    graph.nodes.map((n) => {
      if (n.id !== to) return n;
      const inputs = [...(n.inputs ?? [])];
      if (slot < inputs.length) inputs[slot] = from;
      else inputs.push(from);
      return { ...n, inputs };
    }),
  );
}

/** Input `slot` of `to` removed; the inputs after it move up one. */
export function disconnect(graph: Graph, to: string, slot: number): Graph {
  return replace(
    graph,
    graph.nodes.map((n) =>
      n.id === to ? { ...n, inputs: (n.inputs ?? []).filter((_, i) => i !== slot) } : n,
    ),
  );
}

/** A param set, or removed when `undefined`. */
export function setParam(graph: Graph, id: string, name: string, value: unknown): Graph {
  return replace(
    graph,
    graph.nodes.map((n) => {
      if (n.id !== id) return n;
      const params = { ...(n.params ?? {}) };
      if (value === undefined) delete params[name];
      else params[name] = value;
      return { ...n, params };
    }),
  );
}

/**
 * The node called `to`, its uses as an input renamed, and the formulas of `core/expr` nodes that
 * read it by name rewritten (a formula names its inputs by id).
 */
export function rename(graph: Graph, from: string, to: string): Graph | string {
  if (from === to) return graph;
  if (!validId(to)) return `\`${to}\` is not an id: write lowercase letters, digits and _, starting with a letter`;
  if (node(graph, to)) return `\`${to}\` is taken`;
  const word = new RegExp(`\\b${from}\\b`, "g");
  const id = (x: string | undefined) => (x === from ? to : x);
  const out = replace(
    graph,
    graph.nodes.map((n) => {
      const inputs = n.inputs?.map((i) => (i === from ? to : i));
      let params = n.params;
      if (n.op.startsWith("core/expr@") && n.inputs?.includes(from) && typeof params?.expr === "string") {
        params = { ...params, expr: params.expr.replace(word, to) };
      }
      return { ...n, id: n.id === from ? to : n.id, inputs, params };
    }),
  );
  if (graph.triggers) {
    out.triggers = graph.triggers.map((t) => {
      const renamed = { ...t, on: id(t.on), on_new: id(t.on_new), layer: id(t.layer) };
      for (const k of ["on", "on_new", "layer"] as const) if (renamed[k] === undefined) delete renamed[k];
      return renamed;
    });
  }
  if (graph.scenarios) {
    out.scenarios = Object.fromEntries(
      Object.entries(graph.scenarios).map(([name, rs]) => [
        name,
        Object.fromEntries(
          Object.entries(rs).map(([k, r]) => [id(k)!, typeof r === "object" ? { layer: id(r.layer)! } : r]),
        ),
      ]),
    );
  }
  return out;
}

/** Trigger `i` replaced, appended when `i` is past the end, or removed when `undefined`. */
export function setTrigger(graph: Graph, i: number, trigger: Trigger | undefined): Graph {
  const triggers = [...(graph.triggers ?? [])];
  if (trigger === undefined) triggers.splice(i, 1);
  else triggers[Math.min(i, triggers.length)] = trigger;
  return { ...graph, triggers };
}

/** A new scenario with nothing replaced yet, or why it cannot be. */
export function addScenario(graph: Graph, name: string): Graph | string {
  if (!validId(name)) return `\`${name}\` is not a name: write lowercase letters, digits and _, starting with a letter`;
  if (graph.scenarios?.[name]) return `there is a scenario \`${name}\` already`;
  return { ...graph, scenarios: { ...graph.scenarios, [name]: {} } };
}

export function removeScenario(graph: Graph, name: string): Graph {
  const scenarios = { ...graph.scenarios };
  delete scenarios[name];
  return { ...graph, scenarios };
}

/** Layer `id` replaced in scenario `name`, or no longer replaced when `undefined`. */
export function setReplacement(graph: Graph, name: string, id: string, with_: Replacement | undefined): Graph {
  const rs = { ...graph.scenarios?.[name] };
  if (with_ === undefined) delete rs[id];
  else rs[id] = with_;
  return { ...graph, scenarios: { ...graph.scenarios, [name]: rs } };
}

/** A replacement as typed: a number, or the id of another layer; empty is none. */
export function readReplacement(text: string): Replacement | undefined {
  const t = text.trim();
  if (!t) return undefined;
  const n = Number(t);
  return Number.isFinite(n) ? n : { layer: t };
}

export function showReplacement(r: Replacement | undefined): string {
  return r === undefined ? "" : typeof r === "number" ? String(r) : r.layer;
}

/**
 * The nodes with every input before the node that reads it (the engine adds them in order), in
 * the order they were drawn otherwise. A cycle or a missing input is left where it is, for the
 * engine to report.
 */
export function ordered(graph: Graph): Graph {
  const ids = new Set(graph.nodes.map((n) => n.id));
  const done = new Set<string>();
  const out: IrNode[] = [];
  let rest = graph.nodes;
  while (rest.length) {
    const ready = rest.filter((n) => (n.inputs ?? []).every((i) => done.has(i) || !ids.has(i)));
    if (!ready.length) {
      out.push(...rest);
      break;
    }
    const first = ready[0];
    out.push(first);
    done.add(first.id);
    rest = rest.filter((n) => n !== first);
  }
  return replace(graph, out);
}

/**
 * The graph as sent to the engine: ordered, with empty `inputs`, `params`, `triggers` and
 * `scenarios` left out.
 */
export function toIr(graph: Graph): Graph {
  const g = ordered(graph);
  const out: Graph = {
    ...g,
    ir: g.ir || IR,
    nodes: g.nodes.map((n) => {
      const out: IrNode = { id: n.id, op: n.op };
      if (n.inputs?.length) out.inputs = n.inputs;
      if (n.params && Object.keys(n.params).length) out.params = n.params;
      return out;
    }),
  };
  if (!g.triggers?.length) delete out.triggers;
  if (!g.scenarios || !Object.keys(g.scenarios).length) delete out.scenarios;
  return out;
}

/** The node an engine error is about: `where` is a JSON pointer into the graph as sent. */
export function nodeAt(sent: Graph, where: string | null | undefined): string | undefined {
  const m = /^\/nodes\/(\d+)(\/|$)/.exec(where ?? "");
  return m ? sent.nodes[Number(m[1])]?.id : undefined;
}

/** The trigger and field an error is about (`/triggers/1/every` → `[1, "every"]`). */
export function triggerAt(where: string | null | undefined): [number, string | undefined] | undefined {
  const m = /^\/triggers\/(\d+)(?:\/([^/]+))?/.exec(where ?? "");
  return m ? [Number(m[1]), m[2]] : undefined;
}

/** The scenario and layer an error is about (`/scenarios/dry/rain` → `["dry", "rain"]`). */
export function scenarioAt(where: string | null | undefined): [string, string | undefined] | undefined {
  const m = /^\/scenarios\/([^/]+)(?:\/([^/]+))?/.exec(where ?? "");
  return m ? [m[1], m[2]] : undefined;
}

/** The param an error is about (`/nodes/0/params/freq` → `freq`). */
export function paramAt(where: string | null | undefined): string | undefined {
  return /^\/nodes\/\d+\/params\/([^/]+)/.exec(where ?? "")?.[1];
}

/** Column and row of each node: a column per longest path from a source. */
export function layers(graph: Graph): Map<string, [number, number]> {
  const depth = new Map<string, number>();
  const visit = (id: string, trail: Set<string>): number => {
    const known = depth.get(id);
    if (known !== undefined) return known;
    const n = node(graph, id);
    if (!n || trail.has(id)) return -1;
    trail.add(id);
    const d = Math.max(-1, ...(n.inputs ?? []).map((i) => visit(i, trail))) + 1;
    trail.delete(id);
    depth.set(id, d);
    return d;
  };
  const rows = new Map<number, number>();
  const out = new Map<string, [number, number]>();
  for (const n of graph.nodes) {
    const col = visit(n.id, new Set());
    const row = rows.get(col) ?? 0;
    rows.set(col, row + 1);
    out.set(n.id, [col, row]);
  }
  return out;
}

/** `id` and every node it reads, directly or not, inputs first (the order the engine adds them). */
/** The flow node a step inside it belongs to (`trees__cover` → `trees`), if `id` is one. */
export function flowOf(graph: Graph, id: string): string | undefined {
  const at = id.indexOf("__");
  return at > 0 && node(graph, id.slice(0, at)) ? id.slice(0, at) : undefined;
}

export function upstream(graph: Graph, id: string): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  const visit = (at: string) => {
    if (seen.has(at)) return;
    seen.add(at);
    for (const i of node(graph, at)?.inputs ?? []) visit(i);
    if (node(graph, at)) out.push(at);
  };
  visit(id);
  return out;
}

/** The nodes no other node reads: what a twin is for, and what Run computes. */
export function sinks(graph: Graph): string[] {
  const read = new Set(graph.nodes.flatMap((n) => n.inputs ?? []));
  return graph.nodes.filter((n) => !read.has(n.id)).map((n) => n.id);
}

/**
 * What a node's values depend on: it and every node it reads (op, inputs, params), and the
 * scenario on show. A result computed under another signature is out of date.
 */
export function signature(graph: Graph, id: string, scenario?: string): string {
  // A step inside a flow node (`<node>__<step>`) changes when the node does.
  const outer = node(graph, id) ? undefined : flowOf(graph, id);
  if (outer) return JSON.stringify([signature(graph, outer, scenario), id]);
  const nodes = upstream(graph, id).map((i) => {
    const n = node(graph, i)!;
    return [n.id, n.op, n.inputs ?? [], n.params ?? {}];
  });
  const swaps = scenario ? (graph.scenarios?.[scenario] ?? {}) : {};
  return JSON.stringify([nodes, scenario ?? null, swaps]);
}
