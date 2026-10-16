// The node canvas, without its drawing: where each node is, what a wire dropped somewhere means,
// and what the card under the cursor says. `ui/Flow.tsx` draws it with React Flow: drag a node to
// move it, drag from an output (right) to an input (left) to connect, drag the end of a wire away
// to detach it, drag the background to pan, wheel to zoom. A node is a card: its name, its op's
// icon in its sector's colour, and under them what it gave the last time it was computed (a
// thumbnail, a shape, its range) or how to get it. What the twin does with its layers (debug,
// inject, outputs and their schedules, `sides.ts`) are smaller nodes.

import type { Geometry, OpDoc, Spec } from "./api";
import { nodeTip } from "./explain";
import { boundsOf, givesShape, isShape, pathsOf, shapeKind, takesShape } from "./shapes";
import { esc } from "./html";
import { connect, httpCards, isCard, isPage, opKey, OUT_CARDS, outName, layers, urlPath, type Card, type Graph, type IrNode, type Loose, type Replacement } from "./graph";
import { entryOf, isSide, outputWord, sideNodes, type Debug, type Inject, type LooseSide, type Side } from "./sides";
import { isSetting, settingText, wiredParams } from "./settings";
import type { Kind } from "./series";
import { Tip } from "./tip";

export const W = 196;
/** The header (icon, name, op) and the body (what it gave) of a node. */
export const H = 48;
export const BODY = 100;
const PORT_GAP = 18;
export const GAP_X = 260;
/** An HTTP card: narrower and lower than a node. */
export const CW = 188;
export const CH = 50;
/** A side node (debug, inject, an output, a schedule). */
export const SW = 180;
export const SH = 50;
const GAP_Y = 44;

/** A node with nothing to show yet: its header only. */
const COMPACT = H + 6;

/** A node's height: its header, and its body when it has something to show; more for many input ports. */
export function heightOf(ports: number, step: Step | undefined): number {
  return Math.max(!step || step.kind === "none" ? COMPACT : H + BODY, ports * PORT_GAP + 10);
}

/** A node's values through time drawn as `kind` in a 1000 by 100 box, and the chosen day (0..1 across). */
export interface Spark {
  kind: Kind;
  lines: string[];
  at?: number;
}

/** What a node's body shows. */
export type Step =
  | { kind: "image"; href: string; range: string; stale: boolean; spark?: Spark }
  /** `text`: how far it got, while the engine says (`Downloading 37/117 scenes`, `Waiting for s2`). */
  | { kind: "computing"; text?: string }
  | { kind: "shape"; geometry: Geometry }
  | { kind: "value"; text: string; spark?: Spark }
  | { kind: "none" }
  | { kind: "error"; text: string }
  /** A shape still to be drawn: a dashed outline and what to do. */
  | { kind: "draw"; text: string };

/** A shape's outline (its rings, lines or dots) as an SVG path, fitted into a `w` by `h` box at (`x`, `y`). */
export function shapePath(g: Geometry, x: number, y: number, w: number, h: number): string {
  const [west, south, east, north] = boundsOf(g);
  // Degrees of longitude are shorter away from the equator.
  const k = Math.cos((((south + north) / 2) * Math.PI) / 180);
  const gw = Math.max((east - west) * k, 1e-12);
  const gh = Math.max(north - south, 1e-12);
  const s = Math.min(w / gw, h / gh);
  const ox = x + (w - gw * s) / 2;
  const oy = y + (h - gh * s) / 2;
  const kind = shapeKind(g);
  const xy = ([lon, lat]: number[]) => `${(ox + (lon - west) * k * s).toFixed(1)},${(oy + (north - lat) * s).toFixed(1)}`;
  // A point is a small dot; a line stays open; a ring closes.
  if (kind === "point") return pathsOf(g).map(([p]) => `M${xy(p)}m-3,0a3,3 0 1,0 6,0a3,3 0 1,0 -6,0`).join("");
  return pathsOf(g)
    .map((path) => `M${path.map(xy).join("L")}${kind === "area" ? "Z" : ""}`)
    .join("");
}

/** Where port `i` of `count` is, down a side `height` tall; one port is level with the output. */
export function portY(i: number, count: number, height: number): number {
  return (height * (i + 1)) / (count + 1);
}

export interface View {
  graph: Graph;
  specs: Record<string, Spec>;
  ops: Map<string, OpDoc>;
  selected?: string;
  edge?: string;
  failed?: string;
  /** The layers the scenario on show replaces. */
  replaced?: Record<string, Replacement>;
  /** What each node's body shows. */
  steps?: Record<string, Step>;
  /** HTTP cards dropped and not wired yet. */
  loose?: Loose[];
  /** Side nodes dropped and not saved yet. */
  sideLoose?: LooseSide[];
  /** What each debug node said last, by its id. */
  debugLines?: Record<string, string>;
  /** The nodes picked together (Shift+click), to put in a group. */
  picked?: string[];
  /** Inside a group: the nodes outside it that its steps read, drawn faded as its inputs. */
  ports?: string[];
  /** Inside a group: the name inside it of the input each of those nodes is, by their id. */
  pins?: Record<string, string>;
  /** Inside a group: the steps whose results are the group's. */
  outputs?: string[];
}

export interface Hooks {
  change(graph: Graph): void;
  select(id: string | undefined, edge?: string): void;
  refuse(reason: string): void;
  /** Computes a node (its "Compute to see" was clicked). */
  run(id: string): void;
  /** A wire dropped from `from` onto `to` where one of them is an HTTP card. */
  wire(from: string, to: string): void;
  /** A wire dropped from `from` onto `to` where one of them is a side node; `port` the input it was dropped on. */
  side(from: string, to: string, port: number | undefined): void;
  /** The ▶ of inject `id` was clicked. */
  inject(id: string): void;
  /** A wire dropped from the setting `from` onto node `to`: which param it goes into is asked. */
  param(from: string, to: string): void;
  /** Node `id` was Shift+clicked: it joins the nodes picked together, or leaves them. */
  pick(id: string): void;
  /** Node `id` was double-clicked: a group opens. */
  open(id: string): void;
  /** A wire from step `from` (or one of its outputs) dropped on no node, at `client` on the page. */
  loose(from: string, client: Point): void;
}

export type Point = { x: number; y: number };

/** The outputs of an op of several outputs, each read as `<node>.<name>`; none for one output. */
export function outputs(op: OpDoc | undefined): string[] {
  return op?.outputs?.map((o) => o.name) ?? [];
}

/** The ports down a node's longer side: its inputs, or its outputs. */
export function portCount(n: IrNode, op: OpDoc | undefined): number {
  return Math.max(slots(n, op).length, outputs(op).length);
}

/** The input slots a node shows: one per port of its op, and one more for an open-ended op. */
export function slots(n: IrNode, op: OpDoc | undefined): string[] {
  const have = n.inputs?.length ?? 0;
  if (!op) return Array.from({ length: have + 1 }, (_, i) => `in ${i + 1}`);
  const names = op.inputs.names;
  if (op.inputs.max === null) {
    return Array.from({ length: Math.max(op.inputs.min, have + 1) }, (_, i) =>
      i < have ? (n.inputs![i] ?? names[0]) : i === have ? "+" : names[i] ?? names[0],
    );
  }
  return Array.from({ length: op.inputs.max }, (_, i) => names[i] ?? `in ${i + 1}`);
}

/** Whether input slot `i` of `op` takes a shape (an open-ended op's slots are all alike). */
export function shapeSlot(op: OpDoc | undefined, i: number): boolean {
  if (!op) return false;
  return takesShape(op, op.inputs.max === null ? op.inputs.names[0] : op.inputs.names[i]);
}

/** Whether a link from a shape (`shape`) or a layer fits input slot `i` of `op`. */
export function fitsSlot(op: OpDoc | undefined, i: number, shape: boolean): boolean {
  const name = op?.inputs.max === null ? op.inputs.names[0] : op?.inputs.names[i];
  return (name !== undefined && !!op?.inputs.either?.includes(name)) || shapeSlot(op, i) === shape;
}

/** What a run did at a node (`2 computed · 3 cached`); nothing when it did not reach it. */
export function ranText(ran: { computed: number; cached: number } | undefined): string {
  if (!ran || ran.computed + ran.cached === 0) return "";
  return [ran.computed && `${ran.computed} computed`, ran.cached && `${ran.cached} cached`].filter(Boolean).join(" · ");
}

/** What an HTTP card says under its name: its route, or what it still needs. */
export function cardRoute(c: Card, graph: Graph, loose: Loose[]): string {
  const e = c.endpoint === undefined ? undefined : graph.endpoints?.[c.endpoint];
  const l = loose.find((x) => x.id === c.id);
  if (c.kind === "in") {
    if (e) return `${e.shape ? "GET·POST" : "GET"} /${urlPath(e.path)}`;
    if (l?.path) return `${l.wired ? "GET·POST" : "GET"} /${urlPath(l.path)} · wire into an out`;
    return "wire it into an HTTP out";
  }
  if (e) return isPage(e.format) ? `page · /${urlPath(e.path)}` : `answers ${e.format.toLowerCase()} · /${urlPath(e.path)}`;
  if (!c.request) return "wire an HTTP in into it";
  return c.wired ? "answers once paired" : "wire a step into it";
}

/** What a side node says (its name and one line), and its ports: inputs on the left, one output. */
export function sideText(s: Side, view: View, loose: LooseSide[]): { title: string; line: string; ins: number; out: boolean } {
  const { graph } = view;
  const entry = entryOf(graph, s.id);
  switch (s.kind) {
    case "debug": {
      const d = entry as Debug | undefined;
      const title = d?.as && d.as !== "summary" ? `debug · ${d.as}` : "debug";
      return { title, line: view.debugLines?.[s.id] ?? (s.wired ? `shows ${s.wired}` : "wire a step into it"), ins: 1, out: false };
    }
    case "inject": {
      const d = entry as Inject | undefined;
      return { title: "inject", line: d ? JSON.stringify(d.message) : "wire it into a live input", ins: 0, out: true };
    }
    case "schedule":
      return { title: "schedule", line: s.every ?? "say when, on the right", ins: 0, out: true };
    case "output": {
      const t = s.index !== undefined ? graph.triggers?.[s.index] : loose.find((l) => l.id === s.id)?.trigger;
      const to = Array.isArray(t?.notify) ? (t!.notify as { to?: string }[]).map((n) => (typeof n === "string" ? n : n.to)).filter(Boolean)[0] : undefined;
      let line = !s.wired ? "wire the layer it writes" : !s.when && !s.every ? "wire what fires it below" : (t?.uri ?? to ?? "say where, on the right");
      if (t?.uri) line = t.uri.replace(/^file:\/\//, "").split("/").filter(Boolean).slice(-2).join("/") + (t.uri.endsWith("/") ? "/" : "");
      return { title: outputWord(t), line, ins: 2, out: false };
    }
  }
}

/** What each kind of side node is for, under the cursor. */
const SIDE_TIPS: Record<string, string> = {
  debug: "<p><b>Debug</b>: shows what the step wired into it holds (a summary, statistics, the value of each zone or at a point) in the Debug tab and, under <code>agrotwin run</code>, on the console. It changes nothing.</p>",
  inject: "<p><b>Inject</b>: a test message for a live input (HTTP or MQTT readings). Click ▶ to send it, as if the sensor had sent it.</p>",
  out: "<p><b>Output</b>: what the twin does by itself while it runs: write a file, send a message (email, MQTT, HTTP, Telegram) or a Modbus register. The top dot takes the layer it writes; the bottom one what fires it: a condition (a layer of 0 and 1), a live input, or a schedule.</p>",
  every: "<p><b>Schedule</b>: when the outputs wired to it fire (<code>daily</code>, <code>monday 07:00</code>, <code>1h</code>).</p>",
};

/** What the drawing of the canvas lends the editor: the viewport, read and moved. */
export interface FlowApi {
  /** Every node (or `ids`) on screen. */
  fit(ids?: string[]): void;
  zoomBy(factor: number): void;
  /** A point on the page as a point of the graph. */
  toGraph(client: Point): Point;
  /** The canvas on the page. */
  rect(): DOMRect;
}

export class Editor {
  readonly at = new Map<string, Point>();
  /** HTTP cards dropped and not wired yet (the store's). */
  loose: Loose[] = [];
  /** Side nodes dropped and not saved yet (the store's). */
  sideLoose: LooseSide[] = [];
  view: View | undefined;
  private tip = new Tip();
  /** Fit to screen once the next view is drawn (a group opened or closed). */
  fitNext = false;
  private flow: FlowApi | undefined;
  private listeners = new Set<() => void>();
  private version = 0;

  constructor(
    readonly hooks: Hooks,
    private remember: (at: Map<string, Point>) => void,
  ) {}

  /** For `useSyncExternalStore`: called whenever the view or a node's place changes. */
  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  snapshot = (): number => this.version;

  private changed(): void {
    this.version++;
    for (const l of this.listeners) l();
  }

  /** The drawing of the canvas, once it is on the page (and `undefined` when it leaves). */
  attach(flow: FlowApi | undefined): void {
    this.flow = flow;
  }

  render(view: View): void {
    this.view = view;
    this.changed();
  }

  /** Where a new node goes: the middle of what is on screen. */
  centre(): Point {
    if (!this.flow) return { x: 0, y: 0 };
    const r = this.flow.rect();
    return this.flow.toGraph({ x: r.left + r.width / 2 - W / 2, y: r.top + r.height / 3 });
  }

  /** Where a node dropped at `client` (a point on the page) goes: its title under the pointer. */
  dropAt(client: Point): Point {
    if (!this.flow) return { x: 0, y: 0 };
    const p = this.flow.toGraph(client);
    return { x: p.x - W / 2, y: p.y - 16 };
  }

  /** Nodes without a place get one from their column and row; `all` lays every node out again. */
  place(graph: Graph, all = false): void {
    const grid = layers(graph);
    for (const n of graph.nodes) {
      if (!all && this.at.has(n.id)) continue;
      const [col, row] = grid.get(n.id) ?? [0, 0];
      this.at.set(n.id, { x: col * GAP_X, y: row * (H + BODY + GAP_Y) });
    }
    // An HTTP card goes next to what it is wired to: HTTP out after its layer, HTTP in before its shape.
    const cards = httpCards(graph, this.loose);
    const after = new Map<string, number>();
    for (const c of cards) {
      const p = c.wired ? this.at.get(c.wired) : undefined;
      if (!c.wired || !p) continue;
      // Each HTTP card of a node takes the next row on its side, placed or not.
      const key = `${c.kind}:${c.wired}`;
      const k = after.get(key) ?? 0;
      after.set(key, k + 1);
      if (!all && this.at.has(c.id)) continue;
      const y = p.y + k * (CH + 16);
      this.at.set(c.id, c.kind === "in" ? { x: p.x - CW - 70, y } : { x: p.x + W + 70, y });
    }
    // An HTTP in with no plot goes before and above the HTTP out it is wired into.
    for (const c of cards) {
      if (c.kind !== "out" || !c.request || this.at.has(c.request)) continue;
      const p = this.at.get(c.id);
      if (p) this.at.set(c.request, { x: p.x - CW - 90, y: p.y - CH - 30 });
    }
    // A side node goes next to what it is wired to: inputs (inject, schedule) on its left, the rest on its right.
    const sides = sideNodes(graph, this.sideLoose);
    const taken = new Map<string, number>();
    for (const s of sides) {
      const left = s.kind === "inject" || s.kind === "schedule";
      const anchor = s.kind === "schedule" ? s.fires?.[0] : (s.wired ?? s.when);
      const p = anchor ? this.at.get(anchor) : undefined;
      const key = `${left ? "l" : "r"}:${anchor}`;
      const k = taken.get(key) ?? 0;
      taken.set(key, k + 1);
      if (!all && this.at.has(s.id)) continue;
      if (!p) {
        this.at.set(s.id, { x: -SW - 80, y: k * (SH + 14) });
        continue;
      }
      const wide = isSide(anchor) ? SW : isCard(anchor) ? CW : W;
      const x = left ? p.x - SW - 60 : p.x + wide + 60;
      let y = p.y + k * (SH + 14);
      // Down past anything already there: a step of the next column, another side node.
      while (this.covered(x, y, graph)) y += SH + 14;
      this.at.set(s.id, { x, y });
    }
    for (const id of [...this.at.keys()]) {
      if (!graph.nodes.some((n) => n.id === id) && !cards.some((c) => c.id === id) && !sides.some((s) => s.id === id)) this.at.delete(id);
    }
  }

  /** Whether a side node at (`x`, `y`) would cover a step, a card or a side node already placed. */
  private covered(x: number, y: number, graph: Graph): boolean {
    for (const [id, p] of this.at) {
      const n = graph.nodes.find((m) => m.id === id);
      const [w, h] = isSide(id) ? [SW, SH] : isCard(id) ? [CW, CH] : n ? [W, heightOf(portCount(n, this.view?.ops.get(opKey(n))), this.view?.steps?.[n.id])] : [0, 0];
      if (x < p.x + w + 8 && p.x < x + SW + 8 && y < p.y + h + 8 && p.y < y + SH + 8) return true;
    }
    return false;
  }

  /** Node `id` dragged to `p`; `done` when it is let go, and its place is kept. */
  moved(id: string, p: Point, done: boolean): void {
    this.at.set(id, p);
    if (done) this.remember(this.at);
    this.changed();
  }

  /**
   * A wire from `from` (a node, or an output `<node>.<name>`) let go over node `onto` (on its input
   * `slot` when over one), or over no node at `client`.
   */
  drop(from: string, onto: string | undefined, slot: number | undefined, client: Point, graph?: Graph): void {
    const view = this.view;
    if (!view) return;
    const g = graph ?? view.graph;
    const step = g.nodes.find((n) => n.id === from.split(".")[0]);
    if (!onto) {
      if (step && !isSide(from) && !isCard(from) && !isSetting(step.op)) this.hooks.loose(from, client);
      return;
    }
    if (onto === from) return;
    if (isSide(from) || isSide(onto)) return this.hooks.side(from, onto, slot);
    if (isCard(from) || isCard(onto)) return this.hooks.wire(from, onto);
    // A setting goes into a param; a number dropped on an input is also a constant layer there.
    const setting = g.nodes.find((n) => n.id === from)?.op;
    if (isSetting(setting) && !(setting === "core/number@1" && slot !== undefined)) return this.hooks.param(from, onto);
    const at = this.slotFor(from, onto, slot, g);
    if (at === undefined) return this.hooks.refuse(`Drop it on one of the dots on the left of ${onto}.`);
    const done = connect(g, from, onto, at);
    if (typeof done === "string") this.hooks.refuse(done);
    else this.hooks.change(done);
  }

  /**
   * Where a link from `from` goes on node `to`: the slot it was dropped on, unless that slot takes a
   * shape and `from` is not one (or the other way round), when it goes to the first free slot
   * that fits; dropped on the node itself, the first free slot that fits.
   */
  private slotFor(from: string, to: string, dropped: number | undefined, graph: Graph): number | undefined {
    const view = this.view!;
    const n = graph.nodes.find((m) => m.id === to);
    if (!n) return undefined;
    const op = view.ops.get(opKey(n));
    const source = graph.nodes.find((m) => m.id === from);
    const shape = isShape(view.specs[from]) || givesShape(view.ops.get(source ? opKey(source) : ""));
    const count = slots(n, op).length;
    if (dropped !== undefined && (!op || fitsSlot(op, dropped, shape))) return dropped;
    const fits = Array.from({ length: count }, (_, i) => i).filter((i) => fitsSlot(op, i, shape));
    return fits.find((i) => !n.inputs?.[i]) ?? fits[0] ?? dropped;
  }

  hideTip(): void {
    this.tip.hide();
  }

  /** The card for what is under the cursor: a port says what goes in or out, a node what it does. */
  hover(e: { target: EventTarget | null; clientX: number; clientY: number }): void {
    const view = this.view;
    const target = e.target as Element | null;
    if (!view || !target?.closest) return this.tip.hide();
    const port = target.closest<HTMLElement>(".port");
    const box = target.closest<HTMLElement>("[data-node]");
    if (!box) return this.tip.hide();
    const id = box.dataset.node!;
    if (isSide(id)) {
      const kind = id.split(":")[0];
      return this.tip.show(id, () => SIDE_TIPS[kind] ?? "", e);
    }
    if (isCard(id)) {
      const c = httpCards(view.graph, this.loose).find((x) => x.id === id);
      return this.tip.show(id, () =>
        c?.kind === "in"
          ? `<p><b>HTTP in</b>: a route of the running twin. A request to it runs the flow it goes into and is answered by the HTTP out after it; wired into a Shape, the request may bring the plot (<code>?bbox=</code> or a POSTed GeoJSON).</p>`
          : `<p><b>${outName(c?.format)}</b>: answers the request of the HTTP in before it with ${OUT_CARDS.find((o) => o.format === c?.format)?.what ?? "the step wired into it"}.</p>`, e);
    }
    const n = view.graph.nodes.find((m) => m.id === id);
    if (!n) return this.tip.hide();
    if (port?.classList.contains("param")) {
      const name = port.dataset.param!;
      const w = wiredParams(view.graph, id).find((x) => x.param === name);
      const value = w && view.graph.nodes.find((m) => m.id === w.from)?.params?.value;
      return this.tip.show(`${id}:param:${name}`, () =>
        `<p><b>${esc(name)}</b> comes from the setting <b>${esc(w?.from ?? "")}</b>${value !== undefined ? ` (${esc(settingText(value))})` : ""}. Drag the end of its wire away to write it in the box instead, or onto another node.</p>`, e);
    }
    if (port?.classList.contains("out") && isSetting(n.op)) {
      return this.tip.show(`${id}:out`, () =>
        `<p>The setting <b>${esc(id)}</b>. Drag from here onto any node to wire it into one of its params; every node wired to it reads the same value.</p>`, e);
    }
    if (port?.classList.contains("in")) {
      const slot = Number(port.dataset.slot);
      const from = n.inputs?.[slot];
      const what = port.dataset.name === "+" ? "another input" : `input <b>${esc(port.dataset.name!)}</b>`;
      const shape = port.classList.contains("shape");
      return this.tip.show(`${id}:in:${slot}`, () =>
        from
          ? `<p>${what} reads <b>${esc(from)}</b>. Drag the end of its wire away to disconnect it.</p>`
          : shape
            ? `<p>${what} takes a shape: where to read or what to keep. Drag here the square dot of a Shape.</p>`
            : `<p>${what}: drag here the dot on the right of the node it should read.</p>`, e);
    }
    if (port) {
      const shape = isShape(view.specs[id]) || givesShape(view.ops.get(opKey(n)));
      return this.tip.show(`${id}:out`, () =>
        shape
          ? `<p>The shape <b>${esc(id)}</b>. Drag from here onto a square dot: a satellite or weather node's field, Cut to shape, or another shape op.</p>`
          : `<p>What <b>${esc(id)}</b> gives. Drag from here onto another node's left side to connect.</p>`, e);
    }
    this.tip.show(id, () => nodeTip({ node: n, op: view.ops.get(opKey(n)), spec: view.specs[id], failed: id === view.failed }), e);
  }

  /** Zooms in (`factor` > 1) or out about the middle of the canvas. */
  zoomBy(factor: number): void {
    this.flow?.zoomBy(factor);
  }

  /** Every node on screen, once the canvas has measured them (`fitted` does it). */
  fit(): void {
    this.fitNext = true;
    this.changed();
  }

  /** Fits what is asked to fit; inside a group, what it shows: its steps and its inputs. */
  fitted(): void {
    if (!this.fitNext || !this.view || !this.flow) return;
    this.fitNext = false;
    this.flow.fit(this.view.ports ? this.view.graph.nodes.map((n) => n.id) : undefined);
  }
}
