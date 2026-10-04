// The node canvas: an SVG of the graph's nodes and edges. Drag a node to move it, drag from an
// output (right) to an input (left) to connect, drag a connected input away to detach it, drag the
// background to pan, wheel to zoom. A node shows only its name and a bar of its sector's colour;
// the cursor over it shows what it does in plain words.

import type { OpDoc, Report, Spec } from "./api";
import { portColor } from "./colors";
import { nodeTip, sectorColor } from "./explain";
import { esc } from "./html";
import { connect, disconnect, layers, showReplacement, type Graph, type IrNode, type Replacement } from "./graph";
import { Tip } from "./tip";

const W = 150;
const H = 36;
const PORT_GAP = 16;
const GAP_X = 210;
const GAP_Y = 34;

/** A node's height: room for its input ports. */
function heightOf(ports: number): number {
  return Math.max(H, ports * PORT_GAP + 8);
}

/** Where input port `i` of `count` is, down the left side; one port is level with the output. */
function portY(i: number, count: number, height: number): number {
  return (height * (i + 1)) / (count + 1);
}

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

export class Editor {
  readonly svg: SVGSVGElement;
  readonly at = new Map<string, Point>();
  private view: View | undefined;
  private tip = new Tip();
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
    this.svg.addEventListener("pointerleave", () => this.tip.hide());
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
      this.at.set(n.id, { x: col * GAP_X, y: row * (H + 2 * PORT_GAP + GAP_Y) });
    }
    for (const id of [...this.at.keys()]) if (!graph.nodes.some((n) => n.id === id)) this.at.delete(id);
  }

  render(view: View): void {
    this.view = view;
    const { graph, specs, ops } = view;
    const edges: string[] = [];
    const boxes: string[] = [];
    const height = new Map(graph.nodes.map((n) => [n.id, heightOf(slots(n, ops.get(n.op)).length)]));
    for (const n of graph.nodes) {
      const p = this.at.get(n.id) ?? { x: 0, y: 0 };
      const op = ops.get(n.op);
      const names = slots(n, op);
      const h = height.get(n.id)!;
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
          ? `<text class="swap" x="${W - 2}" y="-7" text-anchor="end">= ${esc(showReplacement(swap))}</text>`
          : "";
      const ports = names
        .map((name, i) => {
          const from = n.inputs?.[i];
          const color = from ? portColor(specs[from]) : "transparent";
          return `<g class="port in" data-node="${esc(n.id)}" data-slot="${i}" data-name="${esc(name)}">
            <circle cx="0" cy="${portY(i, names.length, h)}" r="6" fill="${color}" /></g>`;
        })
        .join("");
      boxes.push(`<g class="${cls}" data-node="${esc(n.id)}" transform="translate(${p.x},${p.y})">
        <rect class="box" width="${W}" height="${h}" rx="6" />
        <rect class="stripe" x="10" y="0" width="${W - 20}" height="3" fill="${sectorColor(op?.sector)}" />
        <text class="id" x="14" y="${h / 2 + 5}">${esc(n.id)}</text>
        ${replaced}${badge}
        ${ports}
        <g class="port out" data-node="${esc(n.id)}">
          <circle cx="${W}" cy="${h / 2}" r="7" fill="${portColor(spec)}" />
        </g>
      </g>`);
      n.inputs?.forEach((from, i) => {
        const a = this.at.get(from);
        if (!a) return;
        const key = `${n.id}:${i}`;
        const d = this.curve(
          { x: a.x + W, y: a.y + height.get(from)! / 2 },
          { x: p.x, y: p.y + portY(i, names.length, h) },
        );
        edges.push(`<g class="edge${key === view.edge ? " selected" : ""}" data-edge="${key}">
          <path class="hit" d="${d}" /><path d="${d}" stroke="${portColor(specs[from])}" /></g>`);
      });
    }
    let link = "";
    if (this.drag?.kind === "link") {
      const a = this.at.get(this.drag.from)!;
      link = `<path class="link" d="${this.curve({ x: a.x + W, y: a.y + height.get(this.drag.from)! / 2 }, this.drag.to)}" />`;
    }
    const empty = graph.nodes.length
      ? ""
      : `<text class="hint" x="0" y="0">Add something from the left, or open a .twin.yaml.</text>`;
    this.svg.innerHTML = `<g transform="translate(${this.pan.x},${this.pan.y}) scale(${this.zoom})">
      ${edges.join("")}${link}${boxes.join("")}${empty}</g>`;
  }

  /** The card for what is under the cursor: a port says what goes in or out, a node what it does. */
  private hover(e: PointerEvent): void {
    const view = this.view!;
    const target = e.target as Element;
    const port = target.closest(".port") as SVGGElement | null;
    const box = target.closest(".node") as SVGGElement | null;
    if (!box) return this.tip.hide();
    const id = box.dataset.node!;
    const n = view.graph.nodes.find((m) => m.id === id)!;
    if (port?.classList.contains("in")) {
      const slot = Number(port.dataset.slot);
      const from = n.inputs?.[slot];
      const what = port.dataset.name === "+" ? "another input" : `input <b>${esc(port.dataset.name!)}</b>`;
      return this.tip.show(`${id}:in:${slot}`, () =>
        from
          ? `<p>${what} reads <b>${esc(from)}</b>. Drag it away to disconnect it.</p>`
          : `<p>${what}: drag here the dot on the right of the node it should read.</p>`, e);
    }
    if (port) {
      return this.tip.show(`${id}:out`, () => `<p>What <b>${esc(id)}</b> gives. Drag from here onto another node's left side to connect.</p>`, e);
    }
    this.tip.show(id, () => nodeTip({ node: n, op: view.ops.get(n.op), spec: view.specs[id], failed: id === view.failed }), e);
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
    const h = Math.max(...ys) - Math.min(...ys) + H + 2 * PORT_GAP + 80;
    this.zoom = Math.min(1.2, Math.max(0.25, Math.min(r.width / w, r.height / h)));
    this.pan = { x: 40 - Math.min(...xs) * this.zoom, y: 40 - Math.min(...ys) * this.zoom };
    this.render(this.view);
  }
}
