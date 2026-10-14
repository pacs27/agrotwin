// The node canvas: an SVG of the graph's nodes and edges. Drag a node to move it, drag from an
// output (right) to an input (left) to connect, drag a connected input away to detach it, drag the
// background to pan, wheel to zoom. A node is a card: its name and a bar of its sector's colour,
// and under them what it gave the last time it was computed (a thumbnail, a shape, its range) or
// how to get it; the cursor over it shows what it does in plain words. What the twin does with its
// layers (debug, inject, outputs and their schedules, `sides.ts`) are smaller nodes.

import type { Geometry, OpDoc, Spec } from "./api";
import { portColor, SETTING_COLOR, SHAPE_COLOR } from "./colors";
import { nodeTip, sectorColor } from "./explain";
import { boundsOf, givesShape, isShape, pathsOf, shapeKind, takesShape } from "./shapes";
import { esc } from "./html";
import { connect, disconnect, GROUP, httpCards, isCard, isPage, opKey, OUT_CARDS, outName, layers, showReplacement, urlPath, type Card, type Graph, type IrNode, type Loose, type Replacement } from "./graph";
import { entryOf, isSide, outputWord, sideNodes, type Debug, type Inject, type LooseSide, type Side } from "./sides";
import { isSetting, settingText, unwire, wiredParams } from "./settings";
import type { Kind } from "./series";
import { Tip } from "./tip";

const W = 184;
/** The header (name) and the body (what it gave) of a node. */
const H = 38;
const BODY = 92;
const PORT_GAP = 16;
export const GAP_X = 250;
/** An HTTP card: narrower and lower than a node. */
const CW = 184;
const CH = 46;
/** A side node (debug, inject, an output, a schedule). */
const SW = 172;
const SH = 46;
const GAP_Y = 44;

/** A node with nothing to show yet: its header only. */
const COMPACT = H + 8;

/** A node's height: its header, and its body when it has something to show; more for many input ports. */
function heightOf(ports: number, step: Step | undefined): number {
  return Math.max(!step || step.kind === "none" ? COMPACT : H + BODY, ports * PORT_GAP + 8);
}

/** What a node's body shows. */
/** A node's values through time drawn as `kind` in a 1000 by 100 box, and the chosen day (0..1 across). */
export interface Spark {
  kind: Kind;
  lines: string[];
  at?: number;
}

export type Step =
  | { kind: "image"; href: string; range: string; stale: boolean; spark?: Spark }
  | { kind: "computing" }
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

/** A node's values through time, drawn small in a `w` by `h` box at (`x`, `y`). */
function sparkSvg(spark: Spark, x: number, y: number, w: number, h: number): string {
  const lines = spark.lines
    .map((d, i) => `<path class="spark-${spark.kind}" d="${d}" style="stroke: var(--spark-${i % 6}); fill: var(--spark-${i % 6})" vector-effect="non-scaling-stroke" />`)
    .join("");
  const at = spark.at === undefined ? "" : `<line class="spark-at" x1="${spark.at * 1000}" x2="${spark.at * 1000}" y1="0" y2="100" vector-effect="non-scaling-stroke" />`;
  return `<svg class="spark" x="${x}" y="${y}" width="${w}" height="${h}" viewBox="0 -4 1000 108" preserveAspectRatio="none">${lines}${at}</svg>`;
}

/** The body of a node: under its header, what it gave or how to get it. */
function body(step: Step | undefined, selected: boolean, h: number): string {
  const top = H;
  const mid = top + BODY / 2;
  const cx = W / 2;
  const line = `<line class="sep" x1="0" x2="${W}" y1="${top}" y2="${top}" />`;
  if (!step) return "";
  switch (step.kind) {
    case "image": {
      // A map through time keeps a strip under its picture for the line of its mean.
      const pic = step.spark ? 44 : 58;
      const strip = step.spark ? sparkSvg(step.spark, 12, top + pic + 11, W - 24, 14) : "";
      return `${line}<g class="thumb${step.stale ? " stale" : ""}">
        <rect class="thumb-bg" x="8" y="${top + 6}" width="${W - 16}" height="62" rx="6" />
        <image href="${step.href}" x="10" y="${top + 8}" width="${W - 20}" height="${pic}" preserveAspectRatio="xMidYMid meet" />
        ${strip}
        <text class="range" x="${cx}" y="${top + 84}" text-anchor="middle">${esc(step.stale ? "out of date · Run again" : step.range)}</text></g>`;
    }
    case "computing":
      return `${line}<g class="computing"><rect class="bar-bg" x="24" y="${mid - 3}" width="${W - 48}" height="6" rx="3" />
        <rect class="bar" x="24" y="${mid - 3}" width="40" height="6" rx="3">
          <animate attributeName="x" values="24;${W - 64};24" dur="1.4s" repeatCount="indefinite" /></rect>
        <text class="body-text" x="${cx}" y="${mid + 22}" text-anchor="middle">Computing…</text></g>`;
    case "shape":
      return `${line}<path class="shape-thumb" d="${shapePath(step.geometry, 16, top + 8, W - 32, BODY - 16)}" fill="${shapeKind(step.geometry) === "line" ? "none" : SHAPE_COLOR}" />`;
    case "value":
      if (step.spark) {
        return `${line}${sparkSvg(step.spark, 12, top + 8, W - 24, 50)}
          <text class="value small" x="${cx}" y="${top + 80}" text-anchor="middle">${esc(step.text)}</text>`;
      }
      return `${line}<text class="value" x="${cx}" y="${mid + 8}" text-anchor="middle">${esc(step.text)}</text>`;
    case "error":
      return `${line}<text class="body-text bad" x="${cx}" y="${mid + 4}" text-anchor="middle">${esc(step.text)}</text>`;
    case "draw":
      return `${line}<rect class="draw-slot" x="16" y="${top + 8}" width="${W - 32}" height="${BODY - 16}" rx="6" />
        <text class="body-text strong" x="${cx}" y="${mid + 4}" text-anchor="middle">${esc(step.text)}</text>`;
    case "none":
      // Nothing to show yet: no body, a small ▶ in the header computes it.
      return `<g class="run-link${selected ? " strong" : ""}"><circle class="run-hit" cx="${W - 20}" cy="${h / 2}" r="11" />
        <path class="run-icon" d="M${W - 23.5},${h / 2 - 5} L${W - 15.5},${h / 2} L${W - 23.5},${h / 2 + 5}Z" /></g>`;
  }
}

/** Where input port `i` of `count` is, down the left side; one port is level with the output. */
/** A tag over a node: an input or the output of the group open. */
function tag(text: string, kind: "in" | "out"): string {
  const w = 14 + text.length * 6.4;
  const x = kind === "in" ? 0 : W - w;
  return `<g class="io-tag ${kind}" transform="translate(${x},-24)">
    <rect width="${w}" height="18" rx="9" /><text x="${w / 2}" y="12.5" text-anchor="middle">${esc(text)}</text></g>`;
}

function portY(i: number, count: number, height: number): number {
  return (height * (i + 1)) / (count + 1);
}

/** Where the port of the `k`-th of `count` wired params is, along the top of a node. */
function paramX(k: number, count: number): number {
  return 30 + ((W - 44) * (k + 0.5)) / Math.max(count, 1);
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
  /** Inside a group: the step whose result is the group's. */
  output?: string;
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
function outputs(op: OpDoc | undefined): string[] {
  return op?.outputs?.map((o) => o.name) ?? [];
}

/** The ports down a node's longer side: its inputs, or its outputs. */
function portCount(n: IrNode, op: OpDoc | undefined): number {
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

/** A port's dot: round for a layer with values, square for a shape. */
function dot(x: number, y: number, r: number, fill: string, square: boolean | "diamond"): string {
  if (square === "diamond") {
    const k = r * 1.25;
    return `<path d="M${x},${y - k} L${x + k},${y} L${x},${y + k} L${x - k},${y} Z" fill="${fill}" />`;
  }
  return square
    ? `<rect x="${x - r}" y="${y - r}" width="${2 * r}" height="${2 * r}" rx="2" fill="${fill}" />`
    : `<circle cx="${x}" cy="${y}" r="${r}" fill="${fill}" />`;
}

/** A node's note under its card: at most two lines of `n` characters, cut with an ellipsis. */
function noteLines(note: string, n: number): string[] {
  const lines: string[] = [];
  let line = "";
  for (const word of note.split(/\s+/).filter(Boolean)) {
    if (line && line.length + 1 + word.length > n) {
      lines.push(line);
      line = "";
      if (lines.length === 2) break;
    }
    line = line ? `${line} ${word}` : word;
  }
  if (lines.length < 2 && line) lines.push(line);
  const all = note.split(/\s+/).filter(Boolean).join(" ");
  if (lines.join(" ").length < all.length) lines[lines.length - 1] = clip(`${lines[lines.length - 1]} …`, n);
  return lines.map((l) => clip(l, n));
}

function clip(text: string, n: number): string {
  return text.length > n ? `${text.slice(0, n - 1)}…` : text;
}

/** What a run did at a node (`2 computed · 3 cached`); nothing when it did not reach it. */
export function ranText(ran: { computed: number; cached: number } | undefined): string {
  if (!ran || ran.computed + ran.cached === 0) return "";
  return [ran.computed && `${ran.computed} computed`, ran.cached && `${ran.cached} cached`].filter(Boolean).join(" · ");
}

/** What each kind of side node is for, under the cursor. */
const SIDE_TIPS: Record<string, string> = {
  debug: "<p><b>Debug</b>: shows what the step wired into it holds (a summary, statistics, the value of each zone or at a point) in the Debug tab and, under <code>agrotwin run</code>, on the console. It changes nothing.</p>",
  inject: "<p><b>Inject</b>: a test message for a live input (HTTP or MQTT readings). Click ▶ to send it, as if the sensor had sent it.</p>",
  out: "<p><b>Output</b>: what the twin does by itself while it runs: write a file, send a message (email, MQTT, HTTP, Telegram) or a Modbus register. The top dot takes the layer it writes; the bottom one what fires it: a condition (a layer of 0 and 1), a live input, or a schedule.</p>",
  every: "<p><b>Schedule</b>: when the outputs wired to it fire (<code>daily</code>, <code>monday 07:00</code>, <code>1h</code>).</p>",
};

export class Editor {
  readonly svg: SVGSVGElement;
  readonly at = new Map<string, Point>();
  /** HTTP cards dropped and not wired yet (the store's). */
  loose: Loose[] = [];
  /** Side nodes dropped and not saved yet (the store's). */
  sideLoose: LooseSide[] = [];
  private view: View | undefined;
  private tip = new Tip();
  private lastDown: { id: string; at: number } | undefined;
  /** Fit to screen once the next view is drawn (a group opened or closed). */
  fitNext = false;
  private pan: Point = { x: 40, y: 40 };
  private zoom = 1;
  private drag:
    | { kind: "node"; id: string; from: Point; start: Point; moved: boolean }
    | { kind: "pan"; from: Point; start: Point; moved: boolean }
    | { kind: "link"; from: string; to: Point }
    | undefined;

  constructor(
    private hooks: Hooks,
    private remember: (at: Map<string, Point>) => void,
  ) {
    this.svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
    this.svg.classList.add("canvas");
    this.svg.addEventListener("pointerdown", (e) => this.down(e));
    this.svg.addEventListener("pointermove", (e) => this.move(e));
    this.svg.addEventListener("pointerleave", () => this.tip.hide());
    this.svg.addEventListener("pointerup", (e) => this.up(e));
    this.svg.addEventListener("wheel", (e) => this.wheel(e), { passive: false });
  }

  /** Puts the canvas in `root` (the page's canvas pane). */
  mount(root: HTMLElement): void {
    root.append(this.svg);
    if (this.view) this.render(this.view);
  }

  /** Where a new node goes: the middle of what is on screen. */
  centre(): Point {
    const r = this.svg.getBoundingClientRect();
    return this.toGraph({ x: r.left + r.width / 2 - W / 2, y: r.top + r.height / 3 });
  }

  /** Where a node dropped at `client` (a point on the page) goes: its title under the pointer. */
  dropAt(client: Point): Point {
    return this.toGraph({ x: client.x - W / 2, y: client.y - 16 });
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

  /** Where wires leave `id` (a node, an output `<node>.<name>`, or an HTTP in card). */
  private outAt(id: string): Point | undefined {
    if (!this.view) return undefined;
    const dot = id.indexOf(".");
    const [base, output] = dot > 0 && !this.at.has(id) ? [id.slice(0, dot), id.slice(dot + 1)] : [id, undefined];
    const p = this.at.get(base);
    if (!p) return undefined;
    if (isCard(base)) return { x: p.x + CW, y: p.y + CH / 2 };
    if (isSide(base)) return { x: p.x + SW, y: p.y + SH / 2 };
    const n = this.view.graph.nodes.find((m) => m.id === base);
    if (!n) return undefined;
    const op = this.view.ops.get(opKey(n));
    const h = heightOf(portCount(n, op), this.view.steps?.[n.id]);
    const names = outputs(op);
    const i = output === undefined ? -1 : names.indexOf(output);
    return { x: p.x + W, y: p.y + (i < 0 ? h / 2 : portY(i, names.length, h)) };
  }

  /** An HTTP card: a route on the canvas, wired like a node. */
  private card(c: Card, view: View): { box: string; edge: string } {
    const p = this.at.get(c.id) ?? { x: 0, y: 0 };
    const { graph, specs } = view;
    const i = c.endpoint;
    const e = i === undefined ? undefined : graph.endpoints?.[i];
    const loose = this.loose.find((l) => l.id === c.id);
    const route =
      c.kind === "in"
        ? e
          ? `${e.shape ? "GET·POST" : "GET"} /${urlPath(e.path)}`
          : loose?.path
            ? `GET /${urlPath(loose.path)}`
            : c.wired
              ? "wire the flow to an HTTP out"
              : "wire it into the flow"
        : e
          ? isPage(e.format)
            ? `page · /${urlPath(e.path)}`
            : `answers ${e.format.toLowerCase()} · /${urlPath(e.path)}`
          : c.wired
            ? "needs an HTTP in before it"
            : "wire a step into it";
    const color = c.kind === "out" ? (c.wired ? portColor(specs[c.wired]) : "transparent") : e?.shape ? SHAPE_COLOR : "var(--mantine-color-orange-6)";
    const port =
      c.kind === "out"
        ? `<g class="port in" data-node="${esc(c.id)}" data-slot="0">${dot(0, CH / 2, 5.5, color, false)}</g>`
        : `<g class="port out" data-node="${esc(c.id)}">${dot(CW, CH / 2, 6, color, !!e?.shape)}</g>`;
    const cls = ["node", "http-card", c.kind, c.id === view.selected && "selected", i === undefined && "loose"].filter(Boolean).join(" ");
    const box = `<g class="${cls}" data-node="${esc(c.id)}" transform="translate(${p.x},${p.y})">
      <rect class="box" width="${CW}" height="${CH}" rx="10" />
      <rect class="stripe" x="10" y="8" width="4" height="${CH - 16}" rx="2" />
      <text class="id" x="22" y="19">${c.kind === "in" ? "HTTP in" : outName(c.format)}</text>
      <text class="op-title route" x="22" y="34">${esc(clip(route, 26))}</text>
      ${port}
    </g>`;
    let edge = "";
    const wired = c.wired ? this.at.get(c.wired) : undefined;
    if (c.wired && wired) {
      const n = graph.nodes.find((m) => m.id === c.wired);
      const h = n ? heightOf(portCount(n, view.ops.get(opKey(n))), view.steps?.[n.id]) : H;
      const d =
        c.kind === "out"
          ? this.curve(this.outAt(c.wired)!, { x: p.x, y: p.y + CH / 2 })
          : this.curve({ x: p.x + CW, y: p.y + CH / 2 }, { x: wired.x, y: wired.y + h / 2 });
      edge = `<g class="edge http" data-card="${esc(c.id)}"><path class="hit" d="${d}" /><path d="${d}" stroke="${color}" /></g>`;
    }
    return { box, edge };
  }

  /** Where the left side of node `id` takes a wire: a step's middle, a side node's port `port`. */
  private inAt(id: string, port = 0, ports = 1): Point | undefined {
    const p = this.at.get(id);
    if (!p || !this.view) return undefined;
    if (isSide(id)) return { x: p.x, y: p.y + (SH * (port + 1)) / (ports + 1) };
    if (isCard(id)) return { x: p.x, y: p.y + CH / 2 };
    const n = this.view.graph.nodes.find((m) => m.id === id);
    return n && { x: p.x, y: p.y + heightOf(portCount(n, this.view.ops.get(opKey(n))), this.view.steps?.[n.id]) / 2 };
  }

  /** A side node: what the twin does with a layer, drawn small. */
  private side(s: Side, view: View): { box: string; edges: string[] } {
    const p = this.at.get(s.id) ?? { x: 0, y: 0 };
    const { graph, specs } = view;
    const entry = entryOf(graph, s.id);
    const loose = this.sideLoose.find((l) => l.id === s.id);
    let title: string;
    let line: string;
    let ins = 0;
    let out = false;
    switch (s.kind) {
      case "debug": {
        const d = entry as Debug | undefined;
        title = d?.as && d.as !== "summary" ? `debug · ${d.as}` : "debug";
        line = view.debugLines?.[s.id] ?? (s.wired ? `shows ${s.wired}` : "wire a step into it");
        ins = 1;
        break;
      }
      case "inject": {
        const d = entry as Inject | undefined;
        title = "inject";
        line = d ? JSON.stringify(d.message) : "wire it into a live input";
        out = true;
        break;
      }
      case "schedule":
        title = "schedule";
        line = s.every ?? "say when, on the right";
        out = true;
        break;
      case "output": {
        const t = s.index !== undefined ? graph.triggers?.[s.index] : loose?.trigger;
        title = outputWord(t);
        const to = Array.isArray(t?.notify) ? (t!.notify as { to?: string }[]).map((n) => (typeof n === "string" ? n : n.to)).filter(Boolean)[0] : undefined;
        line = !s.wired ? "wire the layer it writes" : !s.when && !s.every ? "wire what fires it below" : (t?.uri ?? to ?? "say where, on the right");
        if (t?.uri) line = t.uri.replace(/^file:\/\//, "").split("/").filter(Boolean).slice(-2).join("/") + (t.uri.endsWith("/") ? "/" : "");
        ins = 2;
        break;
      }
    }
    const cls = ["node", "side", s.kind, s.id === view.selected && "selected", s.loose && "loose"].filter(Boolean).join(" ");
    const ports: string[] = [];
    for (let i = 0; i < ins; i++) {
      const from = i === 0 ? s.wired : (s.when ?? s.every);
      const color = from && !isSide(from) ? portColor(specs[from]) : from ? "var(--muted)" : "transparent";
      ports.push(`<g class="port in" data-node="${esc(s.id)}" data-slot="${i}">${dot(0, (SH * (i + 1)) / (ins + 1), 5, color, false)}</g>`);
    }
    if (out) ports.push(`<g class="port out" data-node="${esc(s.id)}">${dot(SW, SH / 2, 5.5, "var(--muted)", false)}</g>`);
    const button =
      s.kind === "inject" && !s.loose
        ? `<g class="inject-btn"><rect x="-22" y="${SH / 2 - 11}" width="20" height="22" rx="5" /><text x="-12" y="${SH / 2 + 4}" text-anchor="middle">▶</text></g>`
        : "";
    const box = `<g class="${cls}" data-node="${esc(s.id)}" transform="translate(${p.x},${p.y})">
      ${button}
      <rect class="box" width="${SW}" height="${SH}" rx="8" />
      <text class="id" x="12" y="19">${esc(clip(title, 22))}</text>
      <text class="op-title" x="12" y="34">${esc(clip(line, 27))}</text>
      ${ports.join("")}
    </g>`;
    const edges: string[] = [];
    const edge = (from: string, port: number, a: Point | undefined, b: Point | undefined, color: string) => {
      if (!a || !b) return;
      const d = this.curve(a, b);
      const key = `side|${s.id}|${port}|${from}`;
      edges.push(`<g class="edge side${key === view.edge ? " selected" : ""}" data-side="${esc(s.id)}" data-key="${esc(key)}"><path class="hit" d="${d}" /><path d="${d}" stroke="${color}" /></g>`);
    };
    const colorOf = (id: string) => (isSide(id) ? "var(--muted)" : portColor(specs[id]));
    if (s.kind === "inject" && s.wired) edge(s.wired, 0, this.outAt(s.id), this.inAt(s.wired), "var(--muted)");
    if ((s.kind === "debug" || s.kind === "output") && s.wired) edge(s.wired, 0, this.outAt(s.wired), this.inAt(s.id, 0, ins), colorOf(s.wired));
    if (s.kind === "output" && s.when) edge(s.when, 1, this.outAt(s.when), this.inAt(s.id, 1, 2), colorOf(s.when));
    if (s.kind === "output" && s.every) edge(s.every, 1, this.outAt(s.every), this.inAt(s.id, 1, 2), "var(--muted)");
    return { box, edges };
  }

  render(view: View): void {
    this.view = view;
    const { graph, specs, ops } = view;
    const edges: string[] = [];
    const boxes: string[] = [];
    const height = new Map(graph.nodes.map((n) => [n.id, heightOf(portCount(n, ops.get(opKey(n))), view.steps?.[n.id])]));
    for (const n of graph.nodes) {
      const p = this.at.get(n.id) ?? { x: 0, y: 0 };
      const op = ops.get(opKey(n));
      const names = slots(n, op);
      const h = height.get(n.id)!;
      const spec = specs[n.id];
      const step = view.steps?.[n.id];
      const small = !step || step.kind === "none";
      // A header alone sits in the middle of a node made taller by its ports.
      const dy = small ? (h - COMPACT) / 2 : 0;
      const swap = view.replaced?.[n.id];
      const cls = [
        "node",
        n.id === view.selected && "selected",
        view.picked?.includes(n.id) && "picked",
        view.ports?.includes(n.id) && "port-node",
        n.op === GROUP && "group",
        n.id === view.failed && view.steps?.[n.id]?.kind !== "draw" && "failed",
        !op && "unknown",
        swap !== undefined && "replaced",
      ]
        .filter(Boolean)
        .join(" ");
      const replaced =
        swap !== undefined
          ? `<text class="swap" x="${W - 4}" y="-8" text-anchor="end">= ${esc(showReplacement(swap))}</text>`
          : "";
      // A webhook shows its route where its op's title goes.
      const inRoute = n.op.startsWith("http/webhook@")
        ? `POST /${urlPath(String(n.params?.path ?? "") || n.id)}`
        : isSetting(n.op)
          ? `${op?.title ?? "Setting"} · ${settingText(n.params?.value) || "not set"}`
          : undefined;
      // The params wired from a setting: a diamond each along the top, and a dashed wire to it.
      const wired = wiredParams(graph, n.id);
      const paramPorts = wired
        .map((w, k) => {
          const x = paramX(k, wired.length);
          return `<g class="port param" data-node="${esc(n.id)}" data-param="${esc(w.param)}">
            <text class="param-name" x="${x}" y="-7" text-anchor="middle">${esc(clip(w.param, 12))}</text>
            ${dot(x, 0, 4.5, SETTING_COLOR, "diamond")}</g>`;
        })
        .join("");
      wired.forEach((w, k) => {
        const a = this.outAt(w.from);
        if (!a) return;
        const b = { x: p.x + paramX(k, wired.length), y: p.y };
        const key = `param:${n.id}:${w.param}`;
        const dx = Math.max(40, Math.abs(b.x - a.x) / 2);
        const d = `M${a.x},${a.y} C${a.x + dx},${a.y} ${b.x},${b.y - Math.max(40, Math.abs(b.y - a.y) / 2)} ${b.x},${b.y}`;
        edges.push(`<g class="edge wire${key === view.edge ? " selected" : ""}" data-edge="${esc(key)}">
          <path class="hit" d="${d}" /><path d="${d}" stroke="${SETTING_COLOR}" /></g>`);
      });
      const ports = names
        .map((name, i) => {
          const from = n.inputs?.[i];
          const color = from ? portColor(specs[from]) : "transparent";
          const shape = shapeSlot(op, i);
          return `<g class="port in${shape ? " shape" : ""}" data-node="${esc(n.id)}" data-slot="${i}" data-name="${esc(name)}">
            ${dot(0, portY(i, names.length, h), shape ? 5 : 5.5, color, shape)}</g>`;
        })
        .join("");
      // A layer with many times looks like a pile of cards: one per time, the newest on top.
      const stack =
        spec?.freq || (step && "spark" in step && step.spark)
          ? `<rect class="stack back" x="8" y="-8" width="${W}" height="${h}" rx="10" />
             <rect class="stack" x="4" y="-4" width="${W}" height="${h}" rx="10" />`
          : "";
      // Inside a group, a tag on what comes in and on what goes out, like a sheet's pins.
      const pin = view.ports?.includes(n.id)
        ? tag(view.pins?.[n.id] ? `IN · ${view.pins[n.id]}` : "IN · setting", "in")
        : n.id === view.output
          ? tag("OUT", "out")
          : "";
      // A group's inputs named where they come in.
      const pinNames =
        n.op === GROUP
          ? names
              .map((name, i) => `<text class="pin-name" x="-9" y="${portY(i, names.length, h) - 6}" text-anchor="end">${esc(clip(name, 14))}</text>`)
              .join("")
          : "";
      // One dot per output, named outside, for an op of several; else one dot in the middle.
      const outs = outputs(op);
      const outPorts = outs.length
        ? outs
            .map((name, i) => {
              const y = portY(i, outs.length, h);
              return `<g class="port out" data-node="${esc(`${n.id}.${name}`)}">
                <text class="pin-name" x="${W + 9}" y="${y + 3}">${esc(clip(name, 14))}</text>
                ${dot(W, y, 5.5, portColor(specs[`${n.id}.${name}`]), false)}</g>`;
            })
            .join("")
        : `<g class="port out" data-node="${esc(n.id)}">
          ${dot(W, h / 2, 6, isSetting(n.op) ? SETTING_COLOR : portColor(spec), isSetting(n.op) ? "diamond" : isShape(spec) || givesShape(op))}
        </g>`;
      boxes.push(`<g class="${cls}" data-node="${esc(n.id)}" transform="translate(${p.x},${p.y})">
        ${pin}
        ${stack}
        <rect class="box" width="${W}" height="${h}" rx="10" />
        ${n.op === GROUP ? `<rect class="frame" x="4" y="4" width="${W - 8}" height="${h - 8}" rx="7" />` : ""}
        <rect class="stripe" x="10" y="${small ? 10 + dy : 8}" width="4" height="${H - 14}" rx="2" fill="${sectorColor(op?.sector)}" />
        <text class="id" x="22" y="${small ? 21 + dy : 19}">${esc(clip(n.id, small ? 18 : 22))}</text>
        <text class="op-title${isSetting(n.op) ? " setting" : inRoute ? " route" : ""}" x="22" y="${small ? 35 + dy : 32}">${esc(clip(inRoute ?? op?.title ?? n.op, small ? 24 : 28))}</text>
        ${body(step, n.id === view.selected, h)}
        ${n.note ? `<text class="note">${noteLines(n.note, 34).map((l, i) => `<tspan x="4" y="${h + 15 + i * 13}">${esc(l)}</tspan>`).join("")}</text>` : ""}
        ${replaced}
        ${ports}
        ${pinNames}
        ${paramPorts}
        ${outPorts}
      </g>`);
      n.inputs?.forEach((from, i) => {
        const a = this.outAt(from);
        if (!a) return;
        const key = `${n.id}:${i}`;
        const d = this.curve(a, { x: p.x, y: p.y + portY(i, names.length, h) });
        edges.push(`<g class="edge${key === view.edge ? " selected" : ""}" data-edge="${key}">
          <path class="hit" d="${d}" /><path d="${d}" stroke="${portColor(specs[from])}" /></g>`);
      });
    }
    for (const c of httpCards(graph, this.loose)) {
      const { box, edge } = this.card(c, view);
      boxes.push(box);
      if (edge) edges.push(edge);
    }
    for (const s of sideNodes(graph, this.sideLoose)) {
      const { box, edges: wires } = this.side(s, view);
      boxes.push(box);
      edges.push(...wires);
    }
    let link = "";
    const start = this.drag?.kind === "link" ? this.outAt(this.drag.from) : undefined;
    if (this.drag?.kind === "link" && start) link = `<path class="link" d="${this.curve(start, this.drag.to)}" />`;
    // An empty canvas says how to start in a card of its own (`ui/Workspace.tsx`).
    const empty = "";
    this.svg.innerHTML = `<g transform="translate(${this.pan.x},${this.pan.y}) scale(${this.zoom})">
      ${edges.join("")}${link}${boxes.join("")}${empty}</g>`;
    if (this.fitNext) {
      this.fitNext = false;
      this.fit();
    }
  }

  /** The card for what is under the cursor: a port says what goes in or out, a node what it does. */
  private hover(e: PointerEvent): void {
    const view = this.view!;
    const target = e.target as Element;
    const port = target.closest(".port") as SVGGElement | null;
    const box = target.closest(".node") as SVGGElement | null;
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
    const n = view.graph.nodes.find((m) => m.id === id)!;
    if (port?.classList.contains("param")) {
      const name = port.dataset.param!;
      const w = wiredParams(view.graph, id).find((x) => x.param === name);
      const value = w && view.graph.nodes.find((m) => m.id === w.from)?.params?.value;
      return this.tip.show(`${id}:param:${name}`, () =>
        `<p><b>${esc(name)}</b> comes from the setting <b>${esc(w?.from ?? "")}</b>${value !== undefined ? ` (${esc(settingText(value))})` : ""}. Drag it away to write it in the box instead, or onto another node.</p>`, e);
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
          ? `<p>${what} reads <b>${esc(from)}</b>. Drag it away to disconnect it.</p>`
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

  private curve(a: Point, b: Point): string {
    const dx = Math.max(40, Math.abs(b.x - a.x) / 2);
    return `M${a.x},${a.y} C${a.x + dx},${a.y} ${b.x - dx},${b.y} ${b.x},${b.y}`;
  }

  private toGraph(client: Point): Point {
    const r = this.svg.getBoundingClientRect();
    return { x: (client.x - r.left - this.pan.x) / this.zoom, y: (client.y - r.top - this.pan.y) / this.zoom };
  }

  private down(e: PointerEvent): void {
    if (!this.view || e.button !== 0) return;
    this.tip.hide();
    const target = e.target as Element;
    const at = { x: e.clientX, y: e.clientY };
    const port = target.closest(".port") as SVGGElement | null;
    const edge = target.closest(".edge") as SVGGElement | null;
    const box = target.closest(".node") as SVGGElement | null;
    const runLink = target.closest(".run-link");
    if (target.closest(".inject-btn") && box) return this.hooks.inject(box.dataset.node!);
    if (runLink && box) {
      this.hooks.select(box.dataset.node!);
      return this.hooks.run(box.dataset.node!);
    }
    this.svg.setPointerCapture(e.pointerId);
    if (port?.classList.contains("out")) {
      this.drag = { kind: "link", from: port.dataset.node!, to: this.toGraph(at) };
    } else if (port?.classList.contains("param")) {
      // A wired param is picked up from its setting, to drop on another node or nowhere (then
      // the param keeps the setting's value, written in its box).
      const id = port.dataset.node!;
      const name = port.dataset.param!;
      const w = wiredParams(this.view.graph, id).find((x) => x.param === name);
      if (w) {
        this.drag = { kind: "link", from: w.from, to: this.toGraph(at) };
        this.hooks.change(unwire(this.view.graph, id, name));
      }
    } else if (port?.classList.contains("in") && !isCard(port.dataset.node) && !isSide(port.dataset.node)) {
      // A connected input is picked up from its source, to drop elsewhere or nowhere.
      const id = port.dataset.node!;
      const slot = Number(port.dataset.slot);
      const from = this.view.graph.nodes.find((n) => n.id === id)?.inputs?.[slot];
      if (from) {
        this.drag = { kind: "link", from, to: this.toGraph(at) };
        this.hooks.change(disconnect(this.view.graph, id, slot));
      }
    } else if (edge?.dataset.side) {
      this.hooks.select(edge.dataset.side, edge.dataset.key);
    } else if (edge?.dataset.card) {
      this.hooks.select(edge.dataset.card);
    } else if (edge?.dataset.edge?.startsWith("param:")) {
      this.hooks.select(edge.dataset.edge.split(":")[1], edge.dataset.edge);
    } else if (edge) {
      const [to] = edge.dataset.edge!.split(":");
      this.hooks.select(to, edge.dataset.edge);
    } else if (box && e.shiftKey && !isCard(box.dataset.node) && !isSide(box.dataset.node)) {
      this.hooks.pick(box.dataset.node!);
    } else if (box) {
      const id = box.dataset.node!;
      // A second press on a group soon after the first opens it.
      const again = this.lastDown?.id === id && e.timeStamp - this.lastDown.at < 400;
      this.lastDown = { id, at: e.timeStamp };
      if (again && this.view.graph.nodes.find((n) => n.id === id)?.op === GROUP) {
        this.lastDown = undefined;
        return this.hooks.open(id);
      }
      this.drag = { kind: "node", id, from: at, start: { ...this.at.get(id)! }, moved: false };
      if (id !== this.view.selected || this.view.edge || this.view.picked?.length) this.hooks.select(id);
    } else {
      this.drag = { kind: "pan", from: at, start: { ...this.pan }, moved: false };
    }
  }

  private move(e: PointerEvent): void {
    const d = this.drag;
    if (!this.view) return;
    if (!d) return this.hover(e);
    this.tip.hide();
    if (d.kind === "link") {
      d.to = this.toGraph({ x: e.clientX, y: e.clientY });
    } else {
      const dx = e.clientX - d.from.x;
      const dy = e.clientY - d.from.y;
      d.moved ||= Math.abs(dx) + Math.abs(dy) > 3;
      if (d.kind === "node") this.at.set(d.id, { x: d.start.x + dx / this.zoom, y: d.start.y + dy / this.zoom });
      else this.pan = { x: d.start.x + dx, y: d.start.y + dy };
    }
    this.render(this.view);
  }

  private up(e: PointerEvent): void {
    const d = this.drag;
    this.drag = undefined;
    if (!d || !this.view) return;
    if (d.kind === "link") {
      const point = document.elementFromPoint(e.clientX, e.clientY);
      const under = point?.closest(".port.in") as SVGGElement | null;
      const onto = (under ?? point?.closest(".node")) as SVGGElement | null;
      const base = d.from.split(".")[0];
      const step = this.view.graph.nodes.find((n) => n.id === base);
      if (!onto && step && !isSide(d.from) && !isCard(d.from) && !isSetting(step.op)) {
        this.render(this.view);
        return this.hooks.loose(d.from, { x: e.clientX, y: e.clientY });
      }
      if (onto && (isSide(d.from) || isSide(onto.dataset.node))) {
        if (onto.dataset.node !== d.from) return this.hooks.side(d.from, onto.dataset.node!, under ? Number(under.dataset.slot) : undefined);
      } else if (onto && (isCard(d.from) || isCard(onto.dataset.node))) {
        if (onto.dataset.node !== d.from) return this.hooks.wire(d.from, onto.dataset.node!);
      } else if (onto && isSetting(this.view.graph.nodes.find((n) => n.id === d.from)?.op)) {
        if (onto.dataset.node !== d.from) return this.hooks.param(d.from, onto.dataset.node!);
      } else if (onto) {
        const to = onto.dataset.node!;
        const slot = this.slotFor(d.from, to, under ? Number(under.dataset.slot) : undefined);
        if (slot === undefined) {
          this.hooks.refuse(`Drop it on one of the dots on the left of ${to}.`);
          return this.render(this.view);
        }
        const done = connect(this.view.graph, d.from, to, slot);
        if (typeof done === "string") this.hooks.refuse(done);
        else return this.hooks.change(done);
      }
      this.render(this.view);
    } else if (d.kind === "node" && d.moved) {
      this.remember(this.at);
    } else if (d.kind === "pan" && !d.moved) {
      this.hooks.select(undefined);
    }
  }

  /**
   * Where a link from `from` goes on node `to`: the slot it was dropped on, unless that slot takes a
   * shape and `from` is not one (or the other way round), when it goes to the first free slot
   * that fits; dropped on the node itself, the first free slot that fits.
   */
  private slotFor(from: string, to: string, dropped: number | undefined): number | undefined {
    const view = this.view!;
    const n = view.graph.nodes.find((m) => m.id === to)!;
    const op = view.ops.get(opKey(n));
    const source = view.graph.nodes.find((m) => m.id === from);
    const shape = isShape(view.specs[from]) || givesShape(view.ops.get(source ? opKey(source) : ""));
    const count = slots(n, op).length;
    if (dropped !== undefined && (!op || fitsSlot(op, dropped, shape))) return dropped;
    const fits = Array.from({ length: count }, (_, i) => i).filter((i) => fitsSlot(op, i, shape));
    return fits.find((i) => !n.inputs?.[i]) ?? fits[0] ?? dropped;
  }

  private wheel(e: WheelEvent): void {
    if (!this.view) return;
    e.preventDefault();
    const before = this.toGraph({ x: e.clientX, y: e.clientY });
    this.zoom = Math.min(2.5, Math.max(0.25, this.zoom * Math.exp(-e.deltaY / 500)));
    const r = this.svg.getBoundingClientRect();
    this.pan = { x: e.clientX - r.left - before.x * this.zoom, y: e.clientY - r.top - before.y * this.zoom };
    this.render(this.view);
  }

  /** Zooms in (`factor` > 1) or out about the middle of the canvas. */
  zoomBy(factor: number): void {
    if (!this.view) return;
    const r = this.svg.getBoundingClientRect();
    const mid = { x: r.left + r.width / 2, y: r.top + r.height / 2 };
    const before = this.toGraph(mid);
    this.zoom = Math.min(2.5, Math.max(0.25, this.zoom * factor));
    this.pan = { x: mid.x - r.left - before.x * this.zoom, y: mid.y - r.top - before.y * this.zoom };
    this.render(this.view);
  }

  /** Every node on screen. */
  fit(): void {
    if (!this.view || !this.at.size) return;
    const r = this.svg.getBoundingClientRect();
    // Inside a group, what it shows: its steps and its inputs.
    const shown = this.view.ports
      ? this.view.graph.nodes.flatMap((n) => this.at.get(n.id) ?? [])
      : [...this.at.values()];
    const points = shown.length ? shown : [...this.at.values()];
    const xs = points.map((p) => p.x);
    const ys = points.map((p) => p.y);
    const w = Math.max(...xs) - Math.min(...xs) + W + 80;
    const h = Math.max(...ys) - Math.min(...ys) + H + BODY + (this.view.ports ? 104 : 80);
    this.zoom = Math.min(1.2, Math.max(0.25, Math.min(r.width / w, r.height / h)));
    // Inside a group, below the bar that says which.
    const top = this.view.ports ? 64 : 40;
    this.pan = { x: 40 - Math.min(...xs) * this.zoom, y: top - Math.min(...ys) * this.zoom };
    this.render(this.view);
  }
}
