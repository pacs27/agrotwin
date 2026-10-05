// What a twin does with its layers, drawn as Node-RED draws it: nodes on the canvas wired to the
// steps. Each is a view of an entry of the twin's own blocks, and wiring one writes that entry
// back; nothing here is new IR, and the engine still reads and checks every entry.
//
// | node     | ports            | entry it stands for                                            |
// |----------|------------------|----------------------------------------------------------------|
// | debug    | in: the layer    | `debug: {node, as}`                                            |
// | inject   | out: a live node | `inject: {node, message, topic?}`                              |
// | output   | in: layer, when  | `triggers: {layer, on | on_new, every?, format, uri, notify}`  |
// | schedule | out: outputs     | the `every` of the triggers it is wired to (one per spelling)  |
//
// An output's second port is what makes it fire: a condition (`on`, a layer of 0 and 1), a live
// input (`on_new`) and/or a schedule (`every`). A node not wired yet, or an output with nothing
// to write or nothing to fire it, is the editor's alone (`loose`), drawn dashed, and not saved.

import type { Graph, IrNode, Trigger } from "./graph";

/** A debug entry: a layer shown while the twin runs. */
export interface Debug {
  node: string;
  as?: string;
  point?: unknown;
}

/** A test message for a live input, sent by hand. */
export interface Inject {
  node: string;
  message: unknown;
  topic?: string;
}

/** A notification of a trigger, as the editor writes it (the engine reads more spellings). */
export interface Notify {
  to: string;
  subject?: string;
  message?: string;
}

export type SideKind = "debug" | "inject" | "output" | "schedule";

/** A side node on the canvas. Ids have a `:`, which no node id has. */
export interface Side {
  id: string;
  kind: SideKind;
  /** debug: the layer shown; inject: the live node it goes into; output: the layer written. */
  wired?: string;
  /** output: the layer or live input that fires it (`on` / `on_new`). */
  when?: string;
  /** schedule: its spelling of `every`; output: the schedule wired into it. */
  every?: string;
  /** schedule: the outputs it fires. */
  fires?: string[];
  /** Its entry in its block (`debug`, `inject`, `triggers`); none for a schedule or a loose node. */
  index?: number;
  loose?: boolean;
}

/** A side node not saved yet: what it has so far. */
export interface LooseSide {
  id: string;
  kind: SideKind;
  wired?: string;
  /** output: what it writes and sends so far, and what fires it. */
  trigger?: Trigger;
  /** schedule: its spelling, and the loose outputs it goes into. */
  every?: string;
  fires?: string[];
  /** inject: its message so far. */
  message?: unknown;
  topic?: string;
}

export const isSide = (id: string | undefined): boolean => !!id && /^(debug|inject|out|every):/.test(id);

export const LIVE = /^(http\/webhook|mqtt\/subscribe)@/;
export const isLiveOp = (op: string | undefined) => !!op && LIVE.test(op);

const debugs = (g: Graph) => (g.debug as Debug[] | undefined) ?? [];
const injects = (g: Graph) => (g.inject as Inject[] | undefined) ?? [];

/** The spellings of `every` the twin's triggers use, each once, in order: one schedule node each. */
export function scheduleTexts(g: Graph): string[] {
  return [...new Set((g.triggers ?? []).map((t) => t.every).filter((e): e is string => !!e))];
}

/** What fires output `t`: the layer or live input it waits for. */
function whenOf(t: Trigger): string | undefined {
  return t.on ?? t.on_new;
}

/** The side nodes the canvas shows: one per entry of the twin's blocks, a schedule per spelling, then the loose ones. */
export function sideNodes(g: Graph, loose: LooseSide[] = []): Side[] {
  const every = scheduleTexts(g);
  const out: Side[] = [
    ...debugs(g).map((d, i): Side => ({ id: `debug:${i}`, kind: "debug", wired: d.node, index: i })),
    ...injects(g).map((d, i): Side => ({ id: `inject:${i}`, kind: "inject", wired: d.node, index: i })),
    ...(g.triggers ?? []).map(
      (t, i): Side => ({
        id: `out:${i}`,
        kind: "output",
        wired: t.layer ?? t.on,
        when: whenOf(t),
        every: t.every === undefined ? undefined : `every:${every.indexOf(t.every)}`,
        index: i,
      }),
    ),
    ...every.map(
      (text, k): Side => ({
        id: `every:${k}`,
        kind: "schedule",
        every: text,
        fires: (g.triggers ?? []).flatMap((t, i) => (t.every === text ? [`out:${i}`] : [])),
      }),
    ),
  ];
  for (const l of loose) {
    const s: Side = { id: l.id, kind: l.kind, wired: l.wired, loose: true };
    if (l.kind === "output") {
      s.wired = l.trigger?.layer ?? l.trigger?.on;
      s.when = l.trigger && whenOf(l.trigger);
      const k = l.trigger?.every === undefined ? -1 : every.indexOf(l.trigger.every);
      if (k >= 0) s.every = `every:${k}`;
    }
    if (l.kind === "schedule") {
      s.every = l.every;
      s.fires = l.fires ?? [];
    }
    out.push(s);
  }
  // A loose output is fired by the schedule that lists it.
  for (const s of out) {
    if (s.kind !== "schedule" || !s.loose) continue;
    for (const f of s.fires ?? []) {
      const o = out.find((x) => x.id === f);
      if (o) o.every = s.id;
    }
  }
  return out;
}

/** What an output does, in a word or two: `file`, `notify`, `file + notify`, `modbus`. */
export function outputWord(t: Trigger | undefined): string {
  if (!t) return "output";
  const notify = Array.isArray(t.notify) ? t.notify.length > 0 : !!t.notify;
  const where = t.uri?.trim().toLowerCase().startsWith("modbus:") ? "modbus" : t.uri ? "file" : "";
  return [where, notify && "notify"].filter(Boolean).join(" + ") || "output";
}

/** Whether a trigger has what the engine needs to save it: something to write or send, and something that fires it. */
export function complete(t: Trigger): boolean {
  const notify = Array.isArray(t.notify) ? t.notify.some((n) => typeof n === "string" ? n.trim() : (n as Notify).to?.trim()) : !!t.notify;
  const fires = t.every !== undefined || t.on !== undefined || t.on_new !== undefined;
  const writes = !!t.layer || !!t.on;
  return fires && writes && (!!t.uri || notify);
}

/** The block entry of a side node, if it is saved. */
export function entryOf(g: Graph, id: string): Debug | Inject | Trigger | undefined {
  const [kind, i] = id.split(":");
  const n = Number(i);
  if (kind === "debug") return debugs(g)[n];
  if (kind === "inject") return injects(g)[n];
  if (kind === "out") return g.triggers?.[n];
  return undefined;
}

function setAt<T>(list: T[], i: number, item: T | undefined): T[] {
  const out = [...list];
  if (item === undefined) out.splice(i, 1);
  else out[Math.min(i, out.length)] = item;
  return out;
}

/** The graph with block `key` set to `list`, or without it when empty. */
function withBlock(g: Graph, key: "debug" | "inject" | "triggers", list: unknown[]): Graph {
  const out: Graph = { ...g, [key]: list };
  if (!list.length) delete out[key];
  return out;
}

export function setDebug(g: Graph, i: number, d: Debug | undefined): Graph {
  return withBlock(g, "debug", setAt(debugs(g), i, d));
}

export function setInject(g: Graph, i: number, d: Inject | undefined): Graph {
  return withBlock(g, "inject", setAt(injects(g), i, d));
}

export function setOutput(g: Graph, i: number, t: Trigger | undefined): Graph {
  return withBlock(g, "triggers", setAt(g.triggers ?? [], i, t));
}

/** Every trigger fired by `from` (a spelling of `every`) fired by `to` instead; `undefined` removes it. */
export function respell(g: Graph, from: string, to: string | undefined): Graph {
  const triggers = (g.triggers ?? []).map((t) => {
    if (t.every !== from) return t;
    const next = { ...t };
    if (to === undefined) delete next.every;
    else next.every = to;
    return next;
  });
  return { ...g, triggers };
}

/** A message the live node `n` reads, as a value: the number where `value` points, the sensor and time where theirs do. */
export function exampleMessage(n: IrNode | undefined): unknown {
  const p = n?.params ?? {};
  const pointer = (v: unknown) => (typeof v === "string" && v.trim() ? (v.startsWith("/") ? v : `/${v.replace(/\./g, "/")}`) : undefined);
  const sensors = p.sensors && typeof p.sensors === "object" ? Object.keys(p.sensors as object) : [];
  const fields: [string | undefined, unknown][] = [
    [pointer(p.sensor), sensors[0] ?? "north"],
    [pointer(p.value), 0.31],
  ];
  if (!fields.some(([at]) => at)) return 0.31;
  const out: Record<string, unknown> = {};
  for (const [at, v] of fields) {
    if (!at) continue;
    const keys = at.slice(1).split("/");
    let into = out;
    keys.slice(0, -1).forEach((k) => (into = (into[k] ??= {}) as Record<string, unknown>));
    into[keys.at(-1)!] = v;
  }
  return out;
}

/**
 * Where a wire from `from` onto side node `to` (or from side node `from` onto node `to`) goes:
 * the graph and loose nodes after it, and the id of the node it made or changed; or why not.
 * `port` is the input port it was dropped on (an output's 0: what it writes, 1: what fires it).
 */
export function wireSide(
  g: Graph,
  loose: LooseSide[],
  from: string,
  to: string,
  port: number | undefined,
): { graph: Graph; loose: LooseSide[]; id: string } | string {
  const nodeOf = (id: string) => g.nodes.find((n) => n.id === id);
  const sides = sideNodes(g, loose);
  const src = sides.find((s) => s.id === from);
  const dst = sides.find((s) => s.id === to);
  if (src && dst) {
    if (src.kind !== "schedule" || dst.kind !== "output") return "A schedule goes into the second dot of an output (file, notify, Modbus): it says when it fires.";
    return fire(g, loose, src, dst);
  }
  if (src) {
    if (src.kind !== "inject") return src.kind === "schedule" ? "A schedule goes into an output: a file, a notification or Modbus." : "Wires go from a step into a debug or an output.";
    const n = nodeOf(to);
    if (!isLiveOp(n?.op)) return "An inject goes into a live input (HTTP readings or MQTT readings): it sends it a test message.";
    if (src.index !== undefined) {
      const was = injects(g)[src.index];
      const message = was.node === to ? was.message : exampleMessage(n);
      const next: Inject = { node: to, message };
      if (was.topic && was.node === to) next.topic = was.topic;
      return { graph: setInject(g, src.index, next), loose, id: src.id };
    }
    const l = loose.find((x) => x.id === from)!;
    const i = injects(g).length;
    const next: Inject = { node: to, message: l.message ?? exampleMessage(n) };
    if (l.topic) next.topic = l.topic;
    return { graph: setInject(g, i, next), loose: loose.filter((x) => x !== l), id: `inject:${i}` };
  }
  if (!dst) return "Wires between steps are drawn on their dots.";
  if (!nodeOf(from)) return `${from} is not a step.`;
  if (dst.kind === "debug") {
    if (dst.index !== undefined) return { graph: setDebug(g, dst.index, { ...debugs(g)[dst.index], node: from }), loose, id: dst.id };
    const i = debugs(g).length;
    return { graph: setDebug(g, i, { node: from }), loose: loose.filter((x) => x.id !== to), id: `debug:${i}` };
  }
  if (dst.kind !== "output") return dst.kind === "inject" ? "An inject sends a message into a live input: wire from its dot to the input." : "A schedule says when; wire it into an output.";
  const live = isLiveOp(nodeOf(from)?.op);
  const set = (t: Trigger): Trigger => {
    const next = { ...t };
    if (port === 1 || (port === undefined && live && (t.layer || t.on))) {
      delete next.on;
      delete next.on_new;
      if (live) next.on_new = from;
      else next.on = from;
    } else next.layer = from;
    return next;
  };
  return putOutput(g, loose, dst, set);
}

/** Output `dst` changed by `f`: saved when it is complete, kept loose otherwise. */
export function putOutput(g: Graph, loose: LooseSide[], dst: Side, f: (t: Trigger) => Trigger): { graph: Graph; loose: LooseSide[]; id: string } {
  if (dst.index !== undefined) {
    const t = f(g.triggers![dst.index]);
    if (complete(t)) return { graph: setOutput(g, dst.index, t), loose, id: dst.id };
    // No longer complete: it goes back to the editor alone, where it was.
    const id = `out:new:${Date.now().toString(36)}${dst.index}`;
    return { graph: setOutput(g, dst.index, undefined), loose: [...loose, { id, kind: "output", trigger: t }], id };
  }
  const l = loose.find((x) => x.id === dst.id)!;
  // A loose schedule that fires it lends it its spelling.
  const schedule = loose.find((x) => x.kind === "schedule" && x.fires?.includes(dst.id));
  const t = f({ ...(l.trigger ?? {}), ...(schedule?.every && !l.trigger?.every ? { every: schedule.every } : {}) });
  if (!complete(t)) return { graph: g, loose: loose.map((x) => (x === l ? { ...l, trigger: t } : x)), id: l.id };
  const i = g.triggers?.length ?? 0;
  // The loose schedule that lent it its spelling is now that spelling's schedule node, unless
  // it still fires other loose outputs.
  const rest = loose
    .filter((x) => x !== l)
    .map((x) => (x === schedule ? { ...x, fires: x.fires!.filter((f) => f !== l.id) } : x))
    .filter((x) => !(x.id === schedule?.id && !x.fires?.length));
  return { graph: setOutput(g, i, t), loose: rest, id: `out:${i}` };
}

/** Schedule `src` wired into output `dst`: the output fires at its times. */
function fire(g: Graph, loose: LooseSide[], src: Side, dst: Side): { graph: Graph; loose: LooseSide[]; id: string } {
  if (src.every && !src.loose) return putOutput(g, loose, dst, (t) => ({ ...t, every: src.every }));
  if (src.every) {
    // A loose schedule fires the output; once the output is saved, the schedule of its spelling
    // is drawn from the twin, and the loose one goes unless it fires other loose outputs.
    const done = putOutput(g, loose, dst, (t) => ({ ...t, every: src.every }));
    const saved = !done.id.includes(":new:");
    const rest = done.loose
      .map((x) => (x.id !== src.id ? x : { ...x, fires: saved ? (x.fires ?? []).filter((f) => f !== dst.id) : [...new Set([...(x.fires ?? []), dst.id])] }))
      .filter((x) => !(saved && x.id === src.id && !x.fires?.length));
    return { ...done, loose: rest };
  }
  // A schedule with no spelling yet keeps the output it goes into, for when it has one.
  return {
    graph: g,
    loose: loose.map((x) => (x.id === src.id ? { ...x, fires: [...new Set([...(x.fires ?? []), dst.id])] } : x)),
    id: src.id,
  };
}

/**
 * A wire into side node `id` taken out: port 0 of an output (what it writes), port 1 (what fires
 * it), the schedule `from`, or the one wire of a debug or an inject.
 */
export function unwireSide(g: Graph, loose: LooseSide[], id: string, port: number, from?: string): { graph: Graph; loose: LooseSide[]; id: string } {
  const side = sideNodes(g, loose).find((s) => s.id === id);
  if (!side) return { graph: g, loose, id };
  if (side.kind === "output") {
    if (from?.startsWith("every:")) return putOutput(g, loose, side, (t) => {
      const next = { ...t };
      delete next.every;
      return next;
    });
    return putOutput(g, loose, side, (t) => {
      const next = { ...t };
      if (port === 0) delete next.layer;
      else {
        delete next.on;
        delete next.on_new;
      }
      return next;
    });
  }
  if ((side.kind === "debug" || side.kind === "inject") && side.index !== undefined) {
    const lid = `${side.kind}:new:${Date.now().toString(36)}`;
    const entry = entryOf(g, id) as Inject;
    const graph = side.kind === "debug" ? setDebug(g, side.index, undefined) : setInject(g, side.index, undefined);
    const l: LooseSide = { id: lid, kind: side.kind };
    if (side.kind === "inject") Object.assign(l, { message: entry.message, topic: entry.topic });
    return { graph, loose: [...loose, l], id: lid };
  }
  return { graph: g, loose, id };
}

/** Side node `id` taken off the canvas: its entry removed, or the loose node dropped. */
export function removeSide(g: Graph, loose: LooseSide[], id: string): { graph: Graph; loose: LooseSide[] } {
  const side = sideNodes(g, loose).find((s) => s.id === id);
  if (!side) return { graph: g, loose };
  if (side.loose) return { graph: g, loose: loose.filter((x) => x.id !== id) };
  if (side.kind === "schedule") return { graph: respell(g, side.every!, undefined), loose };
  const i = side.index!;
  if (side.kind === "debug") return { graph: setDebug(g, i, undefined), loose };
  if (side.kind === "inject") return { graph: setInject(g, i, undefined), loose };
  return { graph: setOutput(g, i, undefined), loose };
}

/** A node's side nodes go with it: the debug and inject entries that name it. Triggers stay, for the engine to say so. */
export function dropNodeSides(g: Graph, id: string): Graph {
  let out = g;
  if (debugs(g).some((d) => d.node === id)) out = withBlock(out, "debug", debugs(g).filter((d) => d.node !== id));
  if (injects(g).some((d) => d.node === id)) out = withBlock(out, "inject", injects(g).filter((d) => d.node !== id));
  return out;
}

/** A node renamed in the debug and inject entries that name it. */
export function renameSides(g: Graph, from: string, to: string): Graph {
  let out = g;
  if (debugs(g).length) out = { ...out, debug: debugs(g).map((d) => (d.node === from ? { ...d, node: to } : d)) };
  if (injects(g).length) out = { ...out, inject: injects(g).map((d) => (d.node === from ? { ...d, node: to } : d)) };
  return out;
}
