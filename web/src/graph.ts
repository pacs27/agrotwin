// The graph the editor holds: Twin IR as the engine reads it, edited without side effects.
// Nothing here knows what an op does; `describe` and `graph.add` answer that.

import { isSetting, renameWires, unwireAll, wiredFrom } from "./settings";
import { dropNodeSides, renameSides } from "./sides";
import type { SceneEntry } from "./scene3d";

export interface IrNode {
  id: string;
  op: string;
  inputs?: string[];
  params?: Record<string, unknown>;
  /** A group's own nodes, its inputs, params and result (`core/group@1`); the engine reads them. */
  steps?: Record<string, unknown>;
  /** What the node is there for, in the author's words; the engine keeps it and never reads it. */
  note?: string;
}

/** The op of a group, a node made of nodes, its steps written in the node. */
export const GROUP = "core/group@1";

/**
 * The key a node's description is under in the editor's ops: its op's, or for a group its own
 * (`group:<id>`), which the engine writes after each check.
 */
export function opKey(n: Pick<IrNode, "id" | "op">): string {
  return n.op === GROUP ? `group:${n.id}` : n.op;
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
  /** Where its messages go: one destination, `{to, subject, message}`, or a list of them. */
  notify?: unknown;
}

/**
 * A URL the running twin answers with a layer (`GET /<path>`); the engine writes it back canonical.
 * With `shape`, a request may bring that drawn shape instead (`?bbox=` or a `POST` of GeoJSON).
 */
export interface Endpoint {
  path: string;
  layer: string;
  format: string;
  options?: Record<string, unknown>;
  shape?: string;
  /** Settings a request may set, each as `?<id>=<value>`. */
  params?: string[];
}

/** What a scenario puts in place of a layer: a number in its units, or another layer. */
export type Replacement = number | { layer: string };

export interface Graph {
  ir: string;
  nodes: IrNode[];
  triggers?: Trigger[];
  endpoints?: Endpoint[];
  scenarios?: Record<string, Record<string, Replacement>>;
  /** How layers stand on the ground in 3D: `{node, as, colour?, height?, size?, turn?}`. */
  scene?: SceneEntry[];
  /** The CRS the twin computes in (`EPSG:25830`); absent is `auto`, the field's UTM zone. */
  crs?: string;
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

/** The twin computing in `crs` (`auto` leaves `crs:` out). */
export function withCrs(graph: Graph, crs: string): Graph {
  const out: Graph = { ...graph };
  if (crs === "auto") delete out.crs;
  else out.crs = crs;
  return out;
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
  // A group is copied whole, with all its nodes inside; the copy is its own.
  const steps = copied.steps && { steps: structuredClone(copied.steps) };
  return [replace(graph, [...graph.nodes, { id, op: copied.op, inputs: [], params, ...steps }]), id];
}

/**
 * Copies of several nodes added together, each under a free id: the wires among them (inputs and
 * settings) follow the copies, the inputs from nodes left out are dropped.
 */
export function pasteNodes(graph: Graph, copied: IrNode[]): [Graph, string[]] {
  const taken = new Set(graph.nodes.map((n) => n.id));
  const ids = new Map<string, string>();
  for (const c of copied) {
    const base = c.id.replace(/_\d+$/, "");
    let id = base;
    for (let i = 2; taken.has(id); i++) id = `${base}_${i}`;
    taken.add(id);
    ids.set(c.id, id);
  }
  const added = copied.map((c) => {
    const params = structuredClone(c.params ?? {});
    for (const [k, v] of Object.entries(params)) {
      const from = wiredFrom(v);
      if (from && ids.has(from)) params[k] = { from: ids.get(from) };
    }
    const inputs = (c.inputs ?? []).filter((i) => ids.has(base(i))).map((i) => ids.get(base(i))! + i.slice(base(i).length));
    const steps = c.steps && { steps: structuredClone(c.steps) };
    const note = c.note && { note: c.note };
    return { id: ids.get(c.id)!, op: c.op, inputs, params, ...steps, ...note };
  });
  return [replace(graph, [...graph.nodes, ...added]), [...ids.values()]];
}

/**
 * Without the node, without it among the inputs of the others, and without the replacements of it
 * or by it. A trigger that names it stays, for the engine to say so.
 */
export function removeNode(graph: Graph, id: string): Graph {
  // The params wired from a setting keep its value.
  graph = unwireAll(graph, id);
  const out = replace(
    dropNodeSides(graph, id),
    graph.nodes
      .filter((n) => n.id !== id)
      .map((n) => (n.inputs?.some((i) => base(i) === id) ? { ...n, inputs: n.inputs.filter((i) => base(i) !== id) } : n)),
  );
  // A node's URLs go with it, as an HTTP out wired to it would.
  if (graph.endpoints) {
    out.endpoints = graph.endpoints
      .filter((e) => e.layer !== id)
      .map((e) => {
        if (e.shape === id) {
          const { shape: _, ...rest } = e;
          e = rest;
        }
        return e.params?.includes(id) ? withoutParam(e, id) : e;
      });
  }
  // What stood in 3D on it goes with it; what was coloured by it keeps its own colour.
  if (graph.scene) {
    out.scene = graph.scene.filter((e) => e.node !== id).map((e) => {
      if (e.colour !== id) return e;
      const { colour: _, ...rest } = e;
      return rest;
    });
  }
  if (!graph.scenarios) return out;
  const uses = ([k, r]: [string, Replacement]) => k === id || (typeof r === "object" && r.layer === id);
  const scenarios = Object.fromEntries(
    Object.entries(graph.scenarios).map(([name, rs]) => [name, Object.fromEntries(Object.entries(rs).filter((e) => !uses(e)))]),
  );
  return { ...out, scenarios };
}

/** The node an input names: `weather` for its output `weather.et0`, else the input itself. */
export function base(input: string): string {
  const dot = input.indexOf(".");
  return dot > 0 ? input.slice(0, dot) : input;
}

/** Whether `to` is reached from `from` through inputs (so `from` → `to` would be a cycle back). */
export function dependsOn(graph: Graph, from: string, to: string): boolean {
  const seen = new Set<string>();
  const stack = [from];
  while (stack.length) {
    const id = base(stack.pop()!);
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

/** Node `id` with the note `text`; a blank one takes the note away. */
export function setNote(graph: Graph, id: string, text: string): Graph {
  const note = text.trim();
  return replace(
    graph,
    graph.nodes.map((n) => {
      if (n.id !== id) return n;
      const { note: _, ...rest } = n;
      return note ? { ...rest, note } : rest;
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
    renameSides(renameWires(graph, from, to), from, to),
    renameWires(graph, from, to).nodes.map((n) => {
      const inputs = n.inputs?.map((i) => (base(i) === from ? to + i.slice(from.length) : i));
      let params = n.params;
      if (n.op.startsWith("core/expr@") && n.inputs?.some((i) => base(i) === from) && typeof params?.expr === "string") {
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
  if (graph.endpoints) {
    out.endpoints = graph.endpoints.map((e) => {
      const renamed: Endpoint = e.shape ? { ...e, layer: id(e.layer)!, shape: id(e.shape)! } : { ...e, layer: id(e.layer)! };
      if (e.params) renamed.params = e.params.map((p) => id(p)!);
      return renamed;
    });
  }
  if (graph.scene) {
    out.scene = graph.scene.map((e) => (e.colour ? { ...e, node: id(e.node)!, colour: id(e.colour)! } : { ...e, node: id(e.node)! }));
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

/** Endpoint `e` without request param `id`. */
function withoutParam(e: Endpoint, id: string): Endpoint {
  const params = (e.params ?? []).filter((p) => p !== id);
  const { params: _, ...rest } = e;
  return params.length ? { ...rest, params } : rest;
}

/** The settings a request may set, each with the HTTP in (paired or loose) whose port it is. */
export function requestParams(graph: Graph, loose: Loose[] = []): Map<string, CardId> {
  const out = new Map<string, CardId>();
  (graph.endpoints ?? []).forEach((e, i) => e.params?.forEach((p) => out.has(p) || out.set(p, `http:in:${i}`)));
  for (const l of loose) if (l.kind === "in") l.params?.forEach((p) => out.has(p) || out.set(p, l.id));
  return out;
}

/** The words a request already says, which a request param cannot be called (`endpoint.rs`). */
export const QUERY_WORDS = ["at", "point", "zone", "bbox", "as", "token"];

/**
 * Endpoint `i` with a new request param: a setting of `op` (`core/number@1`...) holding `value` as
 * its default, whose id is the word the request sets it with. Returns the new setting's id.
 */
export function addRequestParam(graph: Graph, i: number, op: string, value: unknown, name?: string): [Graph, string] {
  const [out, id] = addParamSetting(graph, op, value, name);
  const e = graph.endpoints![i];
  return [setEndpoint(out, i, { ...e, params: [...(e.params ?? []), id] }), id];
}

/** A new setting of `op` holding `value`, for a request to set: its id is the word it is set with. */
export function addParamSetting(graph: Graph, op: string, value: unknown, name?: string): [Graph, string] {
  const taken = new Set([...graph.nodes.map((n) => n.id), ...QUERY_WORDS]);
  const base = name && validId(name) && !QUERY_WORDS.includes(name) ? name : op.split("/").pop()!.split("@")[0];
  let id = base;
  for (let k = 2; taken.has(id); k++) id = `${base}_${k}`;
  return [replace(graph, [...graph.nodes, { id, op, params: { value } }]), id];
}

/** Endpoint `i` without request param `id`; the setting goes too, the params wired from it keep its value. */
export function removeRequestParam(graph: Graph, i: number, id: string): Graph {
  const out = setEndpoint(graph, i, withoutParam(graph.endpoints![i], id));
  return removeNode(out, id);
}

/** Endpoint `i` replaced, appended when `i` is past the end, or removed when `undefined`. */
export function setEndpoint(graph: Graph, i: number, endpoint: Endpoint | undefined): Graph {
  const endpoints = [...(graph.endpoints ?? [])];
  if (endpoint === undefined) endpoints.splice(i, 1);
  else endpoints[Math.min(i, endpoints.length)] = endpoint;
  return { ...graph, endpoints };
}

/**
 * A URL path as people write it, the way the engine reads it (no slashes at the ends, lower case),
 * for comparing and showing before the engine has answered.
 */
export function urlPath(text: string): string {
  return text.trim().replace(/^\/+|\/+$/g, "").toLowerCase();
}

/** A path for a new URL of `layer`: its id, then `<id>_2`, … past the paths taken. */
export function freePath(graph: Graph, layer: string): string {
  const taken = new Set([
    ...(graph.endpoints ?? []).map((e) => urlPath(e.path)),
    ...graph.nodes.filter((n) => n.op.startsWith("http/webhook@")).map((n) => urlPath(String(n.params?.path ?? n.id))),
  ]);
  if (!taken.has(layer)) return layer;
  for (let i = 2; ; i++) if (!taken.has(`${layer}_${i}`)) return `${layer}_${i}`;
}

/** The drawn shapes (`core/shape@1`) `layer` is computed from: the ones a request may give instead. */
export function shapesOf(graph: Graph, layer: string): string[] {
  const seen = new Set<string>();
  const todo = [layer];
  while (todo.length) {
    const id = todo.pop()!;
    if (seen.has(id)) continue;
    seen.add(id);
    todo.push(...(graph.nodes.find((n) => n.id === id)?.inputs ?? []).map(base));
  }
  return graph.nodes.filter((n) => n.op === "core/shape@1" && seen.has(n.id)).map((n) => n.id);
}

/** The `west,south,east,north` around a GeoJSON geometry, Feature or FeatureCollection, rounded. */
export function bboxOf(geojson: unknown): string | undefined {
  const xs: number[] = [];
  const ys: number[] = [];
  const walk = (v: unknown) => {
    if (!Array.isArray(v)) {
      if (v && typeof v === "object") for (const k of ["coordinates", "geometry", "features", "geometries"]) walk((v as Record<string, unknown>)[k]);
      return;
    }
    if (v.length >= 2 && typeof v[0] === "number" && typeof v[1] === "number") {
      xs.push(v[0]);
      ys.push(v[1]);
    } else v.forEach(walk);
  };
  walk(geojson);
  if (!xs.length) return undefined;
  const r = (x: number) => String(Math.round(x * 1e5) / 1e5);
  return [Math.min(...xs), Math.min(...ys), Math.max(...xs), Math.max(...ys)].map(r).join(",");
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
  // A setting wired into a param comes before the node, as an input does.
  const needs = (n: IrNode) => [...(n.inputs ?? []).map(base), ...Object.values(n.params ?? {}).map(wiredFrom).filter((w): w is string => !!w)];
  const ids = new Set(graph.nodes.map((n) => n.id));
  const done = new Set<string>();
  const out: IrNode[] = [];
  let rest = graph.nodes;
  while (rest.length) {
    const ready = rest.filter((n) => needs(n).every((i) => done.has(i) || !ids.has(i)));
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
 * The graph as sent to the engine: ordered, with empty `inputs`, `params`, `triggers`,
 * `endpoints` and `scenarios` left out.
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
      if (n.steps) out.steps = n.steps;
      if (n.note?.trim()) out.note = n.note.trim();
      return out;
    }),
  };
  if (!g.triggers?.length) delete out.triggers;
  if (!g.endpoints?.length) delete out.endpoints;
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

/** The endpoint and field an error is about (`/endpoints/0/path` → `[0, "path"]`). */
export function endpointAt(where: string | null | undefined): [number, string | undefined] | undefined {
  const m = /^\/endpoints\/(\d+)(?:\/([^/]+))?/.exec(where ?? "");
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

/** Column and row of each node: a column per longest path from a source, a row near its inputs'. */
export function layers(graph: Graph): Map<string, [number, number]> {
  const depth = new Map<string, number>();
  const visit = (id: string, trail: Set<string>): number => {
    const known = depth.get(id);
    if (known !== undefined) return known;
    const n = node(graph, id);
    if (!n || trail.has(id)) return -1;
    trail.add(id);
    const d = Math.max(-1, ...(n.inputs ?? []).map((i) => visit(base(i), trail))) + 1;
    trail.delete(id);
    depth.set(id, d);
    return d;
  };
  const users = new Map<string, string[]>();
  for (const n of graph.nodes) for (const i of (n.inputs ?? []).map(base)) users.set(i, [...(users.get(i) ?? []), n.id]);
  // A setting is read through the params wired from it, and sits before them as a source does.
  for (const n of graph.nodes) {
    for (const v of Object.values(n.params ?? {})) {
      const from = wiredFrom(v);
      if (from) users.set(from, [...(users.get(from) ?? []), n.id]);
    }
  }
  const col = new Map(graph.nodes.map((n) => [n.id, visit(n.id, new Set())]));
  // A source (a number, a weather series) sits just before the first step that reads it, not far
  // to the left of everything.
  for (const n of graph.nodes) {
    const read = users.get(n.id);
    if (!(n.inputs ?? []).length && read?.length) col.set(n.id, Math.max(0, Math.min(...read.map((u) => col.get(u) ?? 0)) - 1));
  }
  // Column by column, each node goes level with the mean row of its inputs, in that order, one row
  // apart at least: a chain stays on one line and fewer wires cross.
  const out = new Map<string, [number, number]>();
  const columns = [...new Set(col.values())].sort((x, y) => x - y);
  for (const c of columns) {
    const here = graph.nodes.filter((n) => col.get(n.id) === c);
    const wanted = here.map((n, k) => {
      const rows = (n.inputs ?? []).map((i) => out.get(base(i))?.[1]).filter((r): r is number => r !== undefined);
      return { id: n.id, at: rows.length ? rows.reduce((x, y) => x + y, 0) / rows.length : undefined, k };
    });
    // Nodes with no placed input keep their file order, after the others' first wanted row.
    wanted.sort((x, y) => (x.at ?? Infinity) - (y.at ?? Infinity) || x.k - y.k);
    let last = -1;
    for (const w of wanted) {
      const row = Math.max(w.at ?? last + 1, last + 1);
      out.set(w.id, [c, row]);
      last = row;
    }
  }
  // Then a source with no step before it goes level with the steps that read it.
  for (const c of columns) {
    const here = graph.nodes.filter((n) => col.get(n.id) === c);
    if (!here.some((n) => !(n.inputs ?? []).length && users.has(n.id))) continue;
    const wanted = here.map((n, k) => {
      const read = !(n.inputs ?? []).length ? (users.get(n.id) ?? []) : [];
      const rows = read.map((u) => out.get(u)?.[1]).filter((r): r is number => r !== undefined);
      return { id: n.id, at: rows.length ? rows.reduce((x, y) => x + y, 0) / rows.length : out.get(n.id)![1], k };
    });
    wanted.sort((x, y) => x.at - y.at || x.k - y.k);
    let last = -1;
    for (const w of wanted) {
      const row = Math.max(w.at, last + 1);
      out.set(w.id, [c, row]);
      last = row;
    }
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
    const n = node(graph, at);
    for (const i of n ? reads(n) : []) visit(i);
    if (n) out.push(at);
  };
  visit(id);
  return out;
}

/** The nodes no other node reads: what a twin is for, and what Run computes. */
export function sinks(graph: Graph): string[] {
  const read = new Set(graph.nodes.flatMap((n) => (n.inputs ?? []).map(base)));
  // A setting has nothing to compute, wired or not.
  return graph.nodes.filter((n) => !read.has(n.id) && !isSetting(n.op)).map((n) => n.id);
}

/** What a node reads: its inputs, and the settings its params are wired from. */
export function reads(n: IrNode): string[] {
  const wired = Object.values(n.params ?? {})
    .map(wiredFrom)
    .filter((w): w is string => !!w);
  return [...(n.inputs ?? []).map(base), ...wired];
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
    // A group's steps are what it computes: two groups of one name are two things.
    return [n.id, n.op, n.inputs ?? [], n.params ?? {}, n.steps ?? null];
  });
  const swaps = scenario ? (graph.scenarios?.[scenario] ?? {}) : {};
  return JSON.stringify([nodes, scenario ?? null, swaps]);
}

// --- HTTP in and HTTP out as cards on the canvas ----------------------------------------------
//
// An HTTP in says the route (`GET·POST /ndvi`) and what a request may bring: the settings it may
// set (`?dose=30`, a port each) and the plot. An HTTP out says how the answer goes back, and a wire
// from an HTTP in into its `request` port pairs them. A pair is one entry of `endpoints:`: its
// `path` and `params` are the HTTP in's, its `layer` the step wired into the HTTP out, its `format`
// and `options` the HTTP out's, and its `shape` the drawn shape the HTTP in is wired to (a request
// may bring that plot instead). Cards not paired yet are the editor's alone (`loose`) and are not
// saved; the settings of a loose HTTP in are nodes of the twin from the start.

/** A card's id: `http:in:<i>` / `http:out:<i>` for endpoint `i`, `http:loose:<n>`; never a node id. */
export type CardId = string;

export interface Card {
  id: CardId;
  kind: "in" | "out";
  /** What an HTTP out answers in (`map` makes it an HTML out). */
  format?: string;
  /** The shape an HTTP in goes into, or the step wired into an HTTP out. */
  wired?: string;
  /** The HTTP in an HTTP out answers the request of. */
  request?: CardId;
  /** The endpoint of a paired card. */
  endpoint?: number;
}

/** A card not paired yet: an HTTP in with its route, or an HTTP out with its format. */
export interface Loose {
  id: CardId;
  kind: "in" | "out";
  wired?: string;
  path?: string;
  /** The settings a request may set (an HTTP in). */
  params?: string[];
  /** The HTTP in it answers (an HTTP out). */
  request?: CardId;
  format?: string;
  options?: Record<string, unknown>;
}

export const isCard = (id: string | undefined): id is CardId => !!id?.startsWith("http:");

/** The format of an HTML out: a web page with the step on a map (the engine's `map`). */
export const PAGE = "map";

/** Whether an out card answering in `format` is an HTML out (a page) rather than one of data. */
export const isPage = (format: string | undefined): boolean => format?.trim().toLowerCase() === PAGE;

/** The out cards, one per format the engine answers in (`endpoint.rs`): each does one thing. */
export const OUT_CARDS: { format: string; title: string; what: string }[] = [
  { format: "png", title: "Image out", what: "an image of the step (PNG), coloured, nodata transparent" },
  { format: "cog", title: "GeoTIFF out", what: "the step as a GeoTIFF (COG), to open in QGIS" },
  { format: "geojson", title: "GeoJSON out", what: "the step as GeoJSON: a point per cell, a feature per point or per zone" },
  { format: "json", title: "JSON out", what: "the step as JSON: its value at a point, per zone, or a grid's statistics" },
  { format: "csv", title: "CSV out", what: "the step as a table (CSV): a row per cell, point or zone, for a spreadsheet" },
  { format: PAGE, title: "HTML out", what: "a web page with the step on a map, its value under the pointer" },
];

/** Whether a layer of `spec` can be answered in `format`: an image, a GeoTIFF and a page need a place. */
export function outFits(format: string, spec: { kind?: string; points?: unknown; resolution?: unknown } | undefined): boolean {
  if (!spec || spec.kind === "shape") return false;
  const grid = !!spec.resolution && !spec.points && spec.kind !== "reduce";
  if (format === "png" || format === "cog") return grid;
  if (format === PAGE) return grid || !!spec.points;
  return true;
}

/** What an out card answering in `format` is called (`HTTP out` when it has no format yet). */
export function outName(format: string | undefined): string {
  const f = format?.trim().toLowerCase();
  return OUT_CARDS.find((c) => c.format === f)?.title ?? "HTTP out";
}

/** The endpoint a paired card stands for. */
export function cardEndpoint(id: CardId): number | undefined {
  const m = /^http:(?:in|out):(\d+)$/.exec(id);
  return m ? Number(m[1]) : undefined;
}

/** `id` and every node it is computed from. */
export function upstreamOf(graph: Graph, id: string): Set<string> {
  const seen = new Set<string>();
  const todo = [id];
  while (todo.length) {
    const at = todo.pop()!;
    if (seen.has(at)) continue;
    seen.add(at);
    const n = node(graph, at);
    todo.push(...(n ? reads(n) : []));
  }
  return seen;
}

/**
 * `ends` in lanes that can run side by side: two ends share a lane when they read a common step
 * (other than the cheap ones, `cheap(id)`: shapes, settings), so what they share is computed once,
 * by the first, and read from the cache by the rest. Lanes and the ends in them keep their order.
 */
export function lanes(graph: Graph, ends: string[], cheap: (id: string) => boolean = () => false): string[][] {
  const out: { ids: string[]; steps: Set<string> }[] = [];
  for (const id of ends) {
    const steps = new Set([...upstreamOf(graph, id)].filter((s) => !cheap(s)));
    const joined = out.filter((l) => [...steps].some((s) => l.steps.has(s)));
    const lane = { ids: [...joined.flatMap((l) => l.ids), id], steps: new Set([...joined.flatMap((l) => [...l.steps]), ...steps]) };
    const at = joined.length ? out.indexOf(joined[0]) : out.length;
    for (const l of joined) out.splice(out.indexOf(l), 1);
    out.splice(at, 0, lane);
  }
  return out.map((l) => l.ids);
}

/** The HTTP cards the canvas shows: an HTTP in and an HTTP out per endpoint, then the loose ones. */
export function httpCards(graph: Graph, loose: Loose[] = []): Card[] {
  const pairs = (graph.endpoints ?? []).flatMap((e, i): Card[] => [
    { id: `http:in:${i}`, kind: "in", wired: e.shape, endpoint: i },
    { id: `http:out:${i}`, kind: "out", wired: e.layer || undefined, request: `http:in:${i}`, endpoint: i, format: e.format },
  ]);
  return [...pairs, ...loose.map((l) => ({ id: l.id, kind: l.kind, wired: l.wired, request: l.request, format: l.format }))];
}

/** The route of an HTTP in: its path, the plot a request may bring and the settings it may set. */
export interface Route {
  path?: string;
  shape?: string;
  params?: string[];
}

/** The route of a card that is an HTTP in, paired or loose. */
export function routeOf(graph: Graph, loose: Loose[], id: CardId): Route | undefined {
  const i = cardEndpoint(id);
  if (i !== undefined) {
    const e = graph.endpoints?.[i];
    return e && id.startsWith("http:in:") ? { path: e.path, shape: e.shape, params: e.params } : undefined;
  }
  const l = loose.find((c) => c.id === id && c.kind === "in");
  return l && { path: l.path, shape: l.wired, params: l.params };
}

/** An HTTP in of `route` wired into an HTTP out of `layer`, as an endpoint; or why they do not pair. */
export function pair(graph: Graph, route: Route, layer: string, out: { format: string; options?: Record<string, unknown> }): Endpoint | string {
  if (route.shape && !upstreamOf(graph, layer).has(route.shape)) {
    return `${layer} is not computed from ${route.shape}: a plot a request brings has to be one the answer is computed over.`;
  }
  const e: Endpoint = { path: route.path?.trim() || freePath(graph, layer), layer, format: out.format };
  if (out.options && Object.keys(out.options).length) e.options = out.options;
  if (route.shape) e.shape = route.shape;
  if (route.params?.length) e.params = route.params;
  return e;
}

/** The two loose cards endpoint `i` leaves when it is unpaired, wired as they were (the out to the in). */
export function unpair(graph: Graph, i: number, ids: [CardId, CardId]): [Graph, Loose[]] {
  const e = graph.endpoints![i];
  const inCard: Loose = { id: ids[0], kind: "in", wired: e.shape, path: e.path };
  if (e.params) inCard.params = e.params;
  const loose: Loose[] = [inCard, { id: ids[1], kind: "out", wired: e.layer, request: ids[0], format: e.format, options: e.options }];
  return [setEndpoint(graph, i, undefined), loose];
}

/** The format a new URL answers a layer in: an image of a grid, GeoJSON of points, else JSON. */
export function formatFor(spec: { kind?: string; points?: unknown; resolution?: unknown } | undefined): string {
  if (!spec || spec.kind === "shape" || spec.points) return "geojson";
  if (spec.resolution && spec.kind !== "reduce") return "png";
  return "json";
}

/** The graph with node `id` standing in 3D as `entry` (its first entry replaced), or not at all. */
export function setSceneEntry(graph: Graph, id: string, entry: SceneEntry | undefined): Graph {
  const rest = (graph.scene ?? []).filter((e) => e.node !== id);
  const at = (graph.scene ?? []).findIndex((e) => e.node === id);
  const scene = entry ? [...rest.slice(0, at < 0 ? rest.length : at), entry, ...rest.slice(at < 0 ? rest.length : at)] : rest;
  const out: Graph = { ...graph, scene };
  if (!scene.length) delete out.scene;
  return out;
}
