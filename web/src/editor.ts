// The node canvas: an SVG of the graph's nodes and edges. Drag a node to move it, drag from an
// output (right) to an input (left) to connect, drag a connected input away to detach it, drag the
// background to pan, wheel to zoom.

import type { OpDoc, Report, Spec } from "./api";
import { portColor, portKey } from "./colors";
import { esc } from "./html";
import { connect, disconnect, layers, showReplacement, type Graph, type IrNode, type Replacement } from "./graph";

const W = 200;
const HEAD = 46;
const ROW = 20;
const GAP_X = 260;
const GAP_Y = 40;

export interface View {
  graph: Graph;
  specs: Record<string, Spec>;
  ops: Map<string, OpDoc>;
  selected?: string;
  edge?: string;
  failed?: string;
  /** What the last run or tick computed and read from the cache, by node. */
  report?: Report;
  /** The layers the scenario on show replaces. */
  replaced?: Record<string, Replacement>;
}

export interface Hooks {
  change(graph: Graph): void;
  select(id: string | undefined, edge?: string): void;
  refuse(reason: string): void;
}

type Point = { x: number; y: number };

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

/** What a run did at a node (`2 computed · 3 cached`); nothing when it did not reach it. */
export function ranText(ran: { computed: number; cached: number } | undefined): string {
  if (!ran || ran.computed + ran.cached === 0) return "";
  return [ran.computed && `${ran.computed} computed`, ran.cached && `${ran.cached} cached`].filter(Boolean).join(" · ");
}

function describeSpec(spec: Spec | undefined): string {
  if (!spec) return "no spec";
  const parts = [spec.variable ?? null, spec.units === "1" ? "unitless" : spec.units, spec.freq, spec.kind];
  return parts.filter(Boolean).join(" · ");
}

export class Editor {
  readonly svg: SVGSVGElement;
  readonly at = new Map<string, Point>();
  private view: View | undefined;
  private pan: Point = { x: 40, y: 40 };
  private zoom = 1;
  private drag:
    | { kind: "node"; id: string; from: Point; start: Point; moved: boolean }
    | { kind: "pan"; from: Point; start: Point; moved: boolean }
    | { kind: "link"; from: string; to: Point }
    | undefined;

  constructor(
    root: HTMLElement,
    private hooks: Hooks,
    private remember: (at: Map<string, Point>) => void,
  ) {
    this.svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
    this.svg.classList.add("canvas");
    root.append(this.svg);
    this.svg.addEventListener("pointerdown", (e) => this.down(e));
    this.svg.addEventListener("pointermove", (e) => this.move(e));
    this.svg.addEventListener("pointerup", (e) => this.up(e));
    this.svg.addEventListener("wheel", (e) => this.wheel(e), { passive: false });
  }

  /** Where a new node goes: the middle of what is on screen. */
  centre(): Point {
    const r = this.svg.getBoundingClientRect();
    return this.toGraph({ x: r.left + r.width / 2 - W / 2, y: r.top + r.height / 3 });
  }

  /** Nodes without a place get one from their column and row; `all` lays every node out again. */
  place(graph: Graph, all = false): void {
    const grid = layers(graph);
    for (const n of graph.nodes) {
      if (!all && this.at.has(n.id)) continue;
      const [col, row] = grid.get(n.id) ?? [0, 0];
      this.at.set(n.id, { x: col * GAP_X, y: row * (HEAD + 3 * ROW + GAP_Y) });
    }
    for (const id of [...this.at.keys()]) if (!graph.nodes.some((n) => n.id === id)) this.at.delete(id);
  }

  render(view: View): void {
    this.view = view;
    const { graph, specs, ops } = view;
    const edges: string[] = [];
    const boxes: string[] = [];
    for (const n of graph.nodes) {
      const p = this.at.get(n.id) ?? { x: 0, y: 0 };
      const op = ops.get(n.op);
      const names = slots(n, op);
      const height = HEAD + Math.max(1, names.length) * ROW + 8;
      const spec = specs[n.id];
      const swap = view.replaced?.[n.id];
      const ran = view.report?.[n.id];
      const cls = [
        "node",
        n.id === view.selected && "selected",
        n.id === view.failed && "failed",
        !op && "unknown",
        swap !== undefined && "replaced",
      ]
        .filter(Boolean)
        .join(" ");
      const badge = ranText(ran)
        ? `<text class="ran${ran!.computed ? " computed" : ""}" x="2" y="-7">${esc(ranText(ran))}</text>`
        : "";
      const replaced =
        swap !== undefined
          ? `<text class="swap" x="${W - 14}" y="17" text-anchor="end">= ${esc(showReplacement(swap))}</text>`
          : "";
      const ports = names
        .map((name, i) => {
          const from = n.inputs?.[i];
          const y = HEAD + i * ROW + ROW / 2;
          const color = from ? portColor(specs[from]) : "transparent";
          const label = from && op?.inputs.max !== null ? `${name}: ${from}` : name;
          return `<g class="port in" data-node="${esc(n.id)}" data-slot="${i}">
            <circle cx="0" cy="${y}" r="6" fill="${color}" />
            <text x="12" y="${y + 4}">${esc(label)}</text></g>`;
        })
        .join("");
      boxes.push(`<g class="${cls}" data-node="${esc(n.id)}" transform="translate(${p.x},${p.y})">
        <rect class="box" width="${W}" height="${height}" rx="6" />
        <rect class="head" width="${W}" height="${HEAD - 6}" rx="6" />
        <text class="id" x="10" y="17">${esc(n.id)}</text>
        <text class="op" x="10" y="33">${esc(n.op)}</text>
        ${replaced}${badge}
        <title>${esc(op?.summary ?? "not an op this engine knows")}\n${esc(describeSpec(spec))}</title>
        ${ports}
        <g class="port out" data-node="${esc(n.id)}">
          <circle cx="${W}" cy="${HEAD / 2 - 3}" r="7" fill="${portColor(spec)}" />
          <title>${esc(portKey(spec) ?? "no spec: see the error")}</title>
        </g>
        <text class="spec" x="${W - 10}" y="${height - 6}" text-anchor="end">${esc(describeSpec(spec))}</text>
      </g>`);
      n.inputs?.forEach((from, i) => {
        const a = this.at.get(from);
        if (!a) return;
        const key = `${n.id}:${i}`;
        const d = this.curve({ x: a.x + W, y: a.y + HEAD / 2 - 3 }, { x: p.x, y: p.y + HEAD + i * ROW + ROW / 2 });
        edges.push(`<g class="edge${key === view.edge ? " selected" : ""}" data-edge="${key}">
          <path class="hit" d="${d}" /><path d="${d}" stroke="${portColor(specs[from])}" /></g>`);
      });
    }
    let link = "";
    if (this.drag?.kind === "link") {
      const a = this.at.get(this.drag.from)!;
      link = `<path class="link" d="${this.curve({ x: a.x + W, y: a.y + HEAD / 2 - 3 }, this.drag.to)}" />`;
    }
    const empty = graph.nodes.length
      ? ""
      : `<text class="hint" x="0" y="0">Add an op from the left, or open a .twin.yaml.</text>`;
    this.svg.innerHTML = `<g transform="translate(${this.pan.x},${this.pan.y}) scale(${this.zoom})">
      ${edges.join("")}${link}${boxes.join("")}${empty}</g>`;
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
    const target = e.target as Element;
    const at = { x: e.clientX, y: e.clientY };
    const port = target.closest(".port") as SVGGElement | null;
    const edge = target.closest(".edge") as SVGGElement | null;
    const box = target.closest(".node") as SVGGElement | null;
    this.svg.setPointerCapture(e.pointerId);
    if (port?.classList.contains("out")) {
      this.drag = { kind: "link", from: port.dataset.node!, to: this.toGraph(at) };
    } else if (port?.classList.contains("in")) {
      // A connected input is picked up from its source, to drop elsewhere or nowhere.
      const id = port.dataset.node!;
      const slot = Number(port.dataset.slot);
      const from = this.view.graph.nodes.find((n) => n.id === id)?.inputs?.[slot];
      if (from) {
        this.drag = { kind: "link", from, to: this.toGraph(at) };
        this.hooks.change(disconnect(this.view.graph, id, slot));
      }
    } else if (edge) {
      const [to] = edge.dataset.edge!.split(":");
      this.hooks.select(to, edge.dataset.edge);
    } else if (box) {
      const id = box.dataset.node!;
      this.drag = { kind: "node", id, from: at, start: { ...this.at.get(id)! }, moved: false };
      if (id !== this.view.selected || this.view.edge) this.hooks.select(id);
    } else {
      this.drag = { kind: "pan", from: at, start: { ...this.pan }, moved: false };
    }
  }

  private move(e: PointerEvent): void {
    const d = this.drag;
    if (!d || !this.view) return;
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
      const under = document.elementFromPoint(e.clientX, e.clientY)?.closest(".port.in") as SVGGElement | null;
      if (under) {
        const done = connect(this.view.graph, d.from, under.dataset.node!, Number(under.dataset.slot));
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

  private wheel(e: WheelEvent): void {
    if (!this.view) return;
    e.preventDefault();
    const before = this.toGraph({ x: e.clientX, y: e.clientY });
    this.zoom = Math.min(2.5, Math.max(0.25, this.zoom * Math.exp(-e.deltaY / 500)));
    const r = this.svg.getBoundingClientRect();
    this.pan = { x: e.clientX - r.left - before.x * this.zoom, y: e.clientY - r.top - before.y * this.zoom };
    this.render(this.view);
  }

  /** Every node on screen. */
  fit(): void {
    if (!this.view || !this.at.size) return;
    const r = this.svg.getBoundingClientRect();
    const xs = [...this.at.values()].map((p) => p.x);
    const ys = [...this.at.values()].map((p) => p.y);
    const w = Math.max(...xs) - Math.min(...xs) + W + 80;
    const h = Math.max(...ys) - Math.min(...ys) + HEAD + 4 * ROW + 80;
    this.zoom = Math.min(1.2, Math.max(0.25, Math.min(r.width / w, r.height / h)));
    this.pan = { x: 40 - Math.min(...xs) * this.zoom, y: 40 - Math.min(...ys) * this.zoom };
    this.render(this.view);
  }
}
