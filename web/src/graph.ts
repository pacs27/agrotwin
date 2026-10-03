// The graph the editor holds: Twin IR as the engine reads it, edited without side effects.
// Nothing here knows what an op does; `describe` and `graph.add` answer that.

export interface IrNode {
  id: string;
  op: string;
  inputs?: string[];
  params?: Record<string, unknown>;
}

export interface Graph {
  ir: string;
  nodes: IrNode[];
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

/** Without the node, and without it among the inputs of the others. */
export function removeNode(graph: Graph, id: string): Graph {
  return replace(
    graph,
    graph.nodes
      .filter((n) => n.id !== id)
      .map((n) => (n.inputs?.includes(id) ? { ...n, inputs: n.inputs.filter((i) => i !== id) } : n)),
  );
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
  return replace(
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

/** The graph as sent to the engine: ordered, with empty `inputs` and `params` left out. */
export function toIr(graph: Graph): Graph {
  const g = ordered(graph);
  return {
    ...g,
    ir: g.ir || IR,
    nodes: g.nodes.map((n) => {
      const out: IrNode = { id: n.id, op: n.op };
      if (n.inputs?.length) out.inputs = n.inputs;
      if (n.params && Object.keys(n.params).length) out.params = n.params;
      return out;
    }),
  };
}

/** The node an engine error is about: `where` is a JSON pointer into the graph as sent. */
export function nodeAt(sent: Graph, where: string | null | undefined): string | undefined {
  const m = /^\/nodes\/(\d+)(\/|$)/.exec(where ?? "");
  return m ? sent.nodes[Number(m[1])]?.id : undefined;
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
