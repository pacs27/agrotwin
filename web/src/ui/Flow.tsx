// The node canvas drawn with React Flow: each step, HTTP card and side node is a React card, and
// what a wire dropped somewhere means, where nodes are and the cards under the cursor stay in
// `editor.ts`, so the store talks to the same editor as before.

import {
  Background,
  BackgroundVariant,
  Handle,
  MiniMap,
  Position,
  ReactFlow,
  ReactFlowProvider,
  useNodesInitialized,
  useReactFlow,
  useUpdateNodeInternals,
  type Connection,
  type Edge,
  type FinalConnectionState,
  type Node,
  type NodeChange,
  type NodeProps,
} from "@xyflow/react";
import "@xyflow/react/dist/base.css";
import {
  IconBoxMultiple,
  IconBug,
  IconClockHour4,
  IconFolderOpen,
  IconPlayerPlayFilled,
  IconSend,
  IconWorldDownload,
  IconWorldUpload,
  type Icon,
} from "@tabler/icons-react";
import { useEffect, useMemo, useReducer, useRef, useSyncExternalStore, type CSSProperties } from "react";
import { portColor, SETTING_COLOR, SHAPE_COLOR } from "../colors";
import { BODY, CH, CW, SH, SW, W, cardRoute, heightOf, outputs, portCount, portY, shapePath, shapeSlot, sideText, slots, type Editor, type Point, type Spark, type Step, type View } from "../editor";
import { sectorColor } from "../explain";
import { disconnect, GROUP, httpCards, opKey, outName, requestParams, showReplacement, urlPath } from "../graph";
import { givesShape, isShape, shapeKind } from "../shapes";
import { isSetting, settingText, unwire, wiredParams } from "../settings";
import { isSide, sideNodes } from "../sides";
import { opIcon } from "./opIcons";

type Mark = "dot" | "square" | "diamond";

/** The height an HTTP in grows by for each setting a request may set. */
const PARAM_ROW = 22;

interface StepData extends Record<string, unknown> {
  kind: "step";
  id: string;
  sub: string;
  subKind: "" | "setting" | "route";
  color: string;
  icon: Icon;
  h: number;
  step?: Step;
  classes: string;
  selected: boolean;
  swap?: string;
  note?: string;
  tag?: { text: string; kind: "in" | "out" };
  ins: { name: string; color?: string; shape: boolean; y: number }[];
  /** Pins named outside: a group's inputs. */
  inNames: boolean;
  /** For a group, how many steps it holds. */
  group?: number;
  outs: { handle: string; name?: string; color: string; mark: Mark; y: number }[];
  params: { name: string; x: number }[];
}

interface CardData extends Record<string, unknown> {
  kind: "card";
  id: string;
  side: "in" | "out";
  title: string;
  route: string;
  color: string;
  classes: string;
  /** The settings a request may set: one port each, under the request's own. */
  params: { name: string; y: number }[];
  h: number;
}

interface SideData extends Record<string, unknown> {
  kind: "side";
  id: string;
  side: string;
  title: string;
  line: string;
  ins: { color?: string; y: number }[];
  out: boolean;
  inject: boolean;
  classes: string;
}

type Data = StepData | CardData | SideData;

interface EdgeData extends Record<string, unknown> {
  /** What the wire reads (a node or `<node>.<output>`). */
  from: string;
  /** What a click on it selects: a node, and the wire's key. */
  select: [string, string | undefined];
}

const SECTOR_ICON_BG = (color: string) => `color-mix(in srgb, ${color} 16%, transparent)`;

/** The handle a wire from `from` leaves: a node's own, or one of its outputs. */
function source(from: string, ids: Set<string>, asked: Map<string, string>): { source: string; sourceHandle: string } {
  // A setting a request may set is a port of its HTTP in.
  const card = asked.get(from);
  if (card !== undefined) return { source: card, sourceHandle: `param:${from}` };
  if (ids.has(from)) return { source: from, sourceHandle: "out" };
  const dot = from.indexOf(".");
  return dot > 0 ? { source: from.slice(0, dot), sourceHandle: `out:${from.slice(dot + 1)}` } : { source: from, sourceHandle: "out" };
}

/** What a wire leaving `handle` of node `node` reads. */
function fromOf(node: string, handle: string | null | undefined): string {
  if (handle?.startsWith("param:")) return handle.slice(6);
  return handle?.startsWith("out:") ? `${node}.${handle.slice(4)}` : node;
}

function slotOf(handle: string | null | undefined): number | undefined {
  return handle?.startsWith("in:") ? Number(handle.slice(3)) : undefined;
}

function clientOf(e: MouseEvent | TouchEvent): Point {
  const p = "changedTouches" in e ? e.changedTouches[0] : e;
  return { x: p.clientX, y: p.clientY };
}

/** The node and the input under a point of the page, where a wire was let go. */
function under(client: Point): { node?: string; slot?: number } {
  const el = document.elementFromPoint(client.x, client.y);
  const port = el?.closest<HTMLElement>(".port.in");
  const node = el?.closest<HTMLElement>("[data-node]")?.dataset.node;
  return { node, slot: port && port.dataset.node === node ? Number(port.dataset.slot) : undefined };
}

/** The canvas's nodes and wires for `view`. */
function build(view: View, editor: Editor, measured: Map<string, { width: number; height: number }>): { nodes: Node<Data>[]; edges: Edge<EdgeData>[] } {
  const { graph, specs, ops } = view;
  const nodes: Node<Data>[] = [];
  const edges: Edge<EdgeData>[] = [];
  const cards = httpCards(graph, editor.loose);
  const asked = requestParams(graph, editor.loose);
  const sides = sideNodes(graph, editor.sideLoose);
  const ids = new Set([...graph.nodes.map((n) => n.id), ...cards.map((c) => c.id), ...sides.map((s) => s.id)]);
  const node = (id: string, type: string, data: Data, selected: boolean): Node<Data> => ({
    id,
    type,
    data,
    position: editor.at.get(id) ?? { x: 0, y: 0 },
    measured: measured.get(id),
    selected,
  });
  const wire = (id: string, from: string, target: string, targetHandle: string, color: string, extra: Partial<Edge<EdgeData>> & { select: [string, string | undefined] }) => {
    const s = source(from, ids, asked);
    if (!ids.has(s.source) || !ids.has(target)) return;
    const { select, ...rest } = extra;
    edges.push({
      id,
      ...s,
      target,
      targetHandle,
      style: { stroke: color },
      className: [rest.className, id === view.edge && "selected"].filter(Boolean).join(" "),
      animated: rest.animated,
      interactionWidth: 18,
      data: { from, select },
    });
  };

  for (const n of graph.nodes) {
    // Drawn as a port of its HTTP in.
    if (asked.has(n.id)) continue;
    const op = ops.get(opKey(n));
    const names = slots(n, op);
    const step = view.steps?.[n.id];
    const h = heightOf(portCount(n, op), step);
    const spec = specs[n.id];
    const swap = view.replaced?.[n.id];
    const inRoute = n.op.startsWith("http/webhook@")
      ? `POST /${urlPath(String(n.params?.path ?? "") || n.id)}`
      : isSetting(n.op)
        ? `${op?.title ?? "Setting"} · ${settingText(n.params?.value) || "not set"}`
        : undefined;
    const outs = outputs(op);
    const wired = wiredParams(graph, n.id);
    const classes = [
      n.id === view.selected && "selected",
      view.picked?.includes(n.id) && "picked",
      view.ports?.includes(n.id) && "port-node",
      n.op === GROUP && "group",
      n.id === view.failed && step?.kind !== "draw" && "failed",
      !op && "unknown",
      swap !== undefined && "replaced",
      (spec?.freq || (step && "spark" in step && step.spark)) && "stacked",
      (!step || step.kind === "none") && "compact",
      step?.kind === "computing" && "computing",
    ]
      .filter(Boolean)
      .join(" ");
    const data: StepData = {
      kind: "step",
      id: n.id,
      sub: inRoute ?? op?.title ?? n.op,
      subKind: isSetting(n.op) ? "setting" : inRoute ? "route" : "",
      color: sectorColor(op?.sector),
      icon: n.op === GROUP ? IconBoxMultiple : opIcon({ op: n.op, group: op?.group, sector: op?.sector }),
      h,
      step,
      classes,
      selected: n.id === view.selected,
      swap: swap !== undefined ? showReplacement(swap) : undefined,
      note: n.note,
      tag: view.ports?.includes(n.id)
        ? { text: view.pins?.[n.id] ? `IN · ${view.pins[n.id]}` : "IN · setting", kind: "in" }
        : view.outputs?.includes(n.id)
          ? { text: view.outputs.length > 1 ? `OUT · ${n.id}` : "OUT", kind: "out" }
          : undefined,
      ins: names.map((name, i) => {
        const from = n.inputs?.[i];
        return { name, color: from ? portColor(specs[from]) : undefined, shape: shapeSlot(op, i), y: portY(i, names.length, h) };
      }),
      inNames: n.op === GROUP,
      group: n.op === GROUP ? ((n.steps as { nodes?: unknown[] } | undefined)?.nodes?.length ?? 0) : undefined,
      outs: outs.length
        ? outs.map((name, i) => ({ handle: `out:${name}`, name, color: portColor(specs[`${n.id}.${name}`]), mark: "dot" as Mark, y: portY(i, outs.length, h) }))
        : [
            {
              handle: "out",
              color: isSetting(n.op) ? SETTING_COLOR : portColor(spec),
              mark: isSetting(n.op) ? "diamond" : isShape(spec) || givesShape(op) ? "square" : "dot",
              y: h / 2,
            },
          ],
      params: wired.map((w, k) => ({ name: w.param, x: 30 + ((W - 44) * (k + 0.5)) / Math.max(wired.length, 1) })),
    };
    nodes.push(node(n.id, "step", data, n.id === view.selected));
    const computing = step?.kind === "computing";
    n.inputs?.forEach((from, i) => {
      const key = `${n.id}:${i}`;
      wire(key, from, n.id, `in:${i}`, portColor(specs[from]), { select: [n.id, key], animated: computing });
    });
    for (const w of wired) {
      const key = `param:${n.id}:${w.param}`;
      wire(key, w.from, n.id, `param:${w.param}`, SETTING_COLOR, { select: [n.id, key], className: "param-wire" });
    }
  }

  for (const c of cards) {
    const e = c.endpoint === undefined ? undefined : graph.endpoints?.[c.endpoint];
    const color = c.kind === "out" ? (c.wired ? portColor(specs[c.wired]) : "transparent") : e?.shape ? SHAPE_COLOR : "var(--mantine-color-orange-6)";
    const classes = [c.id === view.selected && "selected", c.endpoint === undefined && "loose"].filter(Boolean).join(" ");
    const names = c.kind === "in" ? ((e ? e.params : editor.loose.find((l) => l.id === c.id)?.params) ?? []) : [];
    // An HTTP out: its request in the head, what it answers with on the row below.
    const h = CH + (c.kind === "out" ? PARAM_ROW : names.length * PARAM_ROW);
    const params = names.map((name, k) => ({ name, y: CH + k * PARAM_ROW + PARAM_ROW / 2 }));
    nodes.push(
      node(c.id, "card", { kind: "card", id: c.id, side: c.kind, title: c.kind === "in" ? "HTTP in" : outName(c.format), route: cardRoute(c, graph, editor.loose), color, classes, params, h }, c.id === view.selected),
    );
    if (c.kind === "out" && c.request) wire(`request:${c.id}`, c.request, c.id, "request", "var(--mantine-color-orange-6)", { select: [c.id, undefined], className: "request-wire" });
    if (!c.wired) continue;
    if (c.kind === "out") wire(`card:${c.id}`, c.wired, c.id, "in:0", color, { select: [c.id, undefined] });
    else wire(`card:${c.id}`, c.id, c.wired, "mid", color, { select: [c.id, undefined] });
  }

  for (const s of sides) {
    const t = sideText(s, view, editor.sideLoose);
    const colorOf = (id: string) => (isSide(id) ? "var(--muted)" : portColor(specs[id]));
    const ins = Array.from({ length: t.ins }, (_, i) => {
      const from = i === 0 ? s.wired : (s.when ?? s.every);
      return { color: from ? colorOf(from) : undefined, y: (SH * (i + 1)) / (t.ins + 1) };
    });
    const classes = [s.id === view.selected && "selected", s.loose && "loose"].filter(Boolean).join(" ");
    nodes.push(
      node(s.id, "side", { kind: "side", id: s.id, side: s.kind, title: t.title, line: t.line, ins, out: t.out, inject: s.kind === "inject" && !s.loose, classes }, s.id === view.selected),
    );
    const key = (port: number, from: string) => `side|${s.id}|${port}|${from}`;
    if (s.kind === "inject" && s.wired) wire(key(0, s.wired), s.id, s.wired, "mid", "var(--muted)", { select: [s.id, key(0, s.wired)] });
    if ((s.kind === "debug" || s.kind === "output") && s.wired) wire(key(0, s.wired), s.wired, s.id, "in:0", colorOf(s.wired), { select: [s.id, key(0, s.wired)] });
    if (s.kind === "output" && s.when) wire(key(1, s.when), s.when, s.id, "in:1", colorOf(s.when), { select: [s.id, key(1, s.when)] });
    if (s.kind === "output" && s.every) wire(key(1, s.every), s.every, s.id, "in:1", "var(--muted)", { select: [s.id, key(1, s.every)] });
  }
  return { nodes, edges };
}

// --- the nodes --------------------------------------------------------------------------------

function SparkLines({ spark, className }: { spark: Spark; className?: string }) {
  return (
    <svg className={`spark ${className ?? ""}`} viewBox="0 -4 1000 108" preserveAspectRatio="none">
      {spark.lines.map((d, i) => (
        <path key={i} className={`spark-${spark.kind}`} d={d} style={{ stroke: `var(--spark-${i % 6})`, fill: `var(--spark-${i % 6})` }} vectorEffect="non-scaling-stroke" />
      ))}
      {spark.at !== undefined && <line className="spark-at" x1={spark.at * 1000} x2={spark.at * 1000} y1={0} y2={100} vectorEffect="non-scaling-stroke" />}
    </svg>
  );
}

/** Under a step's header: what it gave, or how to get it. */
function StepBody({ step }: { step: Step | undefined }) {
  if (!step || step.kind === "none") return null;
  switch (step.kind) {
    case "image":
      return (
        <div className={`node-body thumb${step.stale ? " stale" : ""}`}>
          <div className="thumb-pic">
            <img src={step.href} alt="" draggable={false} />
          </div>
          {step.spark && <SparkLines spark={step.spark} className="strip" />}
          <div className="range">{step.stale ? "out of date · Run again" : step.range}</div>
        </div>
      );
    case "computing":
      return (
        <div className="node-body center">
          <div className="bar">
            <span />
          </div>
          <div className="body-text">{step.text || "Computing…"}</div>
        </div>
      );
    case "shape": {
      const w = W - 32;
      const h = BODY - 16;
      return (
        <div className="node-body center">
          <svg className="shape-thumb" width={w} height={h} viewBox={`0 0 ${w} ${h}`}>
            <path d={shapePath(step.geometry, 2, 2, w - 4, h - 4)} fill={shapeKind(step.geometry) === "line" ? "none" : SHAPE_COLOR} />
          </svg>
        </div>
      );
    }
    case "value":
      return step.spark ? (
        <div className="node-body">
          <SparkLines spark={step.spark} className="big" />
          <div className="value small">{step.text}</div>
        </div>
      ) : (
        <div className="node-body center">
          <div className="value">{step.text}</div>
        </div>
      );
    case "error":
      return (
        <div className="node-body center">
          <div className="body-text bad">{step.text}</div>
        </div>
      );
    case "draw":
      return (
        <div className="node-body center">
          <div className="draw-slot">{step.text}</div>
        </div>
      );
  }
}

function markClass(mark: Mark): string {
  return mark === "dot" ? "" : ` ${mark}`;
}

/** Re-measures a node's ports when they change (an input added, an output named). */
function usePorts(id: string, key: string): void {
  const update = useUpdateNodeInternals();
  useEffect(() => update(id), [id, key, update]);
}

function StepNode({ data }: NodeProps<Node<StepData>>) {
  const d = data;
  usePorts(d.id, `${d.h}|${d.ins.length}|${d.outs.map((o) => o.handle).join()}|${d.params.map((p) => p.name).join()}`);
  const Icon = d.icon;
  const runnable = !d.step || d.step.kind === "none";
  const hooks = useHooks();
  return (
    <div className={`node step ${d.classes}`} data-node={d.id} style={{ width: W, height: d.h, "--sector": d.color } as CSSProperties}>
      {d.tag && <div className={`io-tag ${d.tag.kind}`}>{d.tag.text}</div>}
      {d.group !== undefined && (
        <button
          className="group-tab nodrag"
          title="Open the group (or double-click it)"
          onClick={(e) => {
            e.stopPropagation();
            hooks.open(d.id);
          }}
        >
          <IconFolderOpen size={12} stroke={2} />
          Group · {d.group} {d.group === 1 ? "step" : "steps"}
        </button>
      )}
      {d.swap !== undefined && <div className="swap-label">= {d.swap}</div>}
      <div className="node-head">
        <span className="node-icon" style={{ color: d.color, background: SECTOR_ICON_BG(d.color) }}>
          <Icon size={17} stroke={1.8} />
        </span>
        <div className="node-names">
          <div className="node-id">{d.id}</div>
          <div className={`node-op ${d.subKind}`}>{d.sub}</div>
        </div>
        {runnable && (
          <button
            className="node-run nodrag"
            title="Compute this step"
            onClick={(e) => {
              e.stopPropagation();
              hooks.select(d.id);
              hooks.run(d.id);
            }}
          >
            <IconPlayerPlayFilled size={11} />
          </button>
        )}
      </div>
      <StepBody step={d.step} />
      {d.note && <div className="node-note">{d.note}</div>}
      {d.ins.map((p, i) => (
        <Handle
          key={`in:${i}`}
          id={`in:${i}`}
          type="target"
          position={Position.Left}
          isConnectableStart={!!p.color}
          className={`port in${p.shape ? " square" : ""}${p.color ? "" : " empty"}`}
          style={{ top: p.y, background: p.color }}
          data-node={d.id}
          data-slot={i}
          data-name={p.name}
        >
          {d.inNames && <span className="pin-name left">{p.name}</span>}
        </Handle>
      ))}
      <Handle id="mid" type="target" position={Position.Left} isConnectable={false} className="mid" style={{ top: d.h / 2 }} />
      {d.params.map((p) => (
        <span key={`label:${p.name}`} className="param-name" style={{ left: p.x }}>
          {p.name}
        </span>
      ))}
      {d.params.map((p) => (
        <Handle
          key={`param:${p.name}`}
          id={`param:${p.name}`}
          type="target"
          position={Position.Top}
          className="port param diamond"
          style={{ left: p.x, background: SETTING_COLOR }}
          data-node={d.id}
          data-param={p.name}
         />
      ))}
      {d.outs.map((o) => (
        <Handle
          key={o.handle}
          id={o.handle}
          type="source"
          position={Position.Right}
          isConnectableEnd={false}
          className={`port out${markClass(o.mark)}`}
          style={{ top: o.y, background: o.color }}
          data-node={d.id}
        >
          {o.name && <span className="pin-name right">{o.name}</span>}
        </Handle>
      ))}
    </div>
  );
}

function CardNode({ data }: NodeProps<Node<CardData>>) {
  const d = data;
  const Icon = d.side === "in" ? IconWorldDownload : IconWorldUpload;
  return (
    <div className={`node http-card ${d.side} ${d.classes}`} data-node={d.id} style={{ width: CW, height: d.h }}>
      <div className="node-head">
        <span className="node-icon">
          <Icon size={17} stroke={1.8} />
        </span>
        <div className="node-names">
          <div className="node-id">{d.title}</div>
          <div className="node-op route">{d.route}</div>
        </div>
      </div>
      {d.side === "out" ? (
        <>
          <Handle id="request" type="target" position={Position.Left} isConnectableStart={false} className="port in request" style={{ top: CH / 2 }} data-node={d.id} />
          <span className="card-pin" style={{ top: CH + PARAM_ROW / 2 }}>
            answers with
          </span>
          <Handle id="in:0" type="target" position={Position.Left} isConnectableStart={false} className={`port in${d.color === "transparent" ? " empty" : ""}`} style={{ top: CH + PARAM_ROW / 2, background: d.color }} data-node={d.id} data-slot={0} />
        </>
      ) : (
        <Handle id="out" type="source" position={Position.Right} isConnectableEnd={false} className="port out" style={{ top: CH / 2, background: d.color }} data-node={d.id} />
      )}
      {d.params.map((p) => (
        <span key={`name:${p.name}`} className="request-param" style={{ top: p.y }}>
          ?{p.name}
        </span>
      ))}
      {d.params.map((p) => (
        <Handle
          key={p.name}
          id={`param:${p.name}`}
          type="source"
          position={Position.Right}
          isConnectableEnd={false}
          className="port out diamond"
          style={{ top: p.y, background: SETTING_COLOR }}
          data-node={d.id}
        />
      ))}
    </div>
  );
}

const SIDE_ICONS: Record<string, Icon> = { debug: IconBug, inject: IconPlayerPlayFilled, schedule: IconClockHour4, output: IconSend };

function SideNode({ data }: NodeProps<Node<SideData>>) {
  const d = data;
  usePorts(d.id, `${d.ins.length}|${d.out}`);
  const Icon = SIDE_ICONS[d.side] ?? IconSend;
  const hooks = useHooks();
  return (
    <div className={`node side ${d.side} ${d.classes}`} data-node={d.id} style={{ width: SW, height: SH }}>
      <div className="node-head">
        {d.inject ? (
          <button
            className="node-icon inject-btn nodrag"
            title="Send this test message"
            onClick={(e) => {
              e.stopPropagation();
              hooks.inject(d.id);
            }}
          >
            <Icon size={15} />
          </button>
        ) : (
          <span className="node-icon">
            <Icon size={16} stroke={1.8} />
          </span>
        )}
        <div className="node-names">
          <div className="node-id">{d.title}</div>
          <div className="node-op">{d.line}</div>
        </div>
      </div>
      {d.ins.map((p, i) => (
        <Handle
          key={`in:${i}`}
          id={`in:${i}`}
          type="target"
          position={Position.Left}
          isConnectableStart={false}
          className={`port in small${p.color ? "" : " empty"}`}
          style={{ top: p.y, background: p.color }}
          data-node={d.id}
          data-slot={i}
        />
      ))}
      {d.out && <Handle id="out" type="source" position={Position.Right} isConnectableEnd={false} className="port out small" style={{ background: "var(--muted)" }} data-node={d.id} />}
    </div>
  );
}

const NODE_TYPES = { step: StepNode, card: CardNode, side: SideNode };

// --- the canvas -------------------------------------------------------------------------------

let current: Editor | undefined;
function useHooks() {
  return current!.hooks;
}

function Canvas({ editor }: { editor: Editor }) {
  current = editor;
  const version = useSyncExternalStore(editor.subscribe, editor.snapshot);
  const rf = useReactFlow();
  const box = useRef<HTMLDivElement>(null);
  const measured = useRef(new Map<string, { width: number; height: number }>());
  const [sized, resized] = useReducer((x: number) => x + 1, 0);
  const view = editor.view;
  const { nodes, edges } = useMemo(
    () => (view ? build(view, editor, measured.current) : { nodes: [], edges: [] }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [version, sized, view],
  );

  useEffect(() => {
    editor.attach({
      fit: (ids) => void rf.fitView({ nodes: ids?.map((id) => ({ id })), padding: 0.16, maxZoom: 1.15, duration: 220 }),
      zoomBy: (f) => void rf.zoomTo(rf.getZoom() * f, { duration: 150 }),
      toGraph: (p) => rf.screenToFlowPosition(p),
      rect: () => box.current!.getBoundingClientRect(),
    });
    return () => editor.attach(undefined);
  }, [editor, rf]);

  // A twin opened, a group entered or left, a layout redone: fit once the nodes are measured.
  const ready = useNodesInitialized();
  const count = nodes.length;
  useEffect(() => {
    if (ready) editor.fitted();
  }, [ready, version, editor]);

  const onNodesChange = (changes: NodeChange<Node<Data>>[]) => {
    let grew = false;
    for (const c of changes) {
      if (c.type === "position" && c.position) editor.moved(c.id, c.position, !c.dragging);
      else if (c.type === "dimensions" && c.dimensions) {
        measured.current.set(c.id, c.dimensions);
        grew = true;
      }
    }
    if (grew) {
      resized();
      // Measured at last: a fit asked for before can be done now.
      if (editor.fitNext) requestAnimationFrame(() => editor.fitted());
    }
  };

  const pick = (e: { shiftKey: boolean }, n: Node<Data>) => {
    const hooks = editor.hooks;
    if (e.shiftKey && n.type === "step") return hooks.pick(n.id);
    if (n.id !== view?.selected || view?.edge || view?.picked?.length) hooks.select(n.id);
  };

  /**
   * A connected input (or a param wired from a setting) pressed and dragged picks its wire up: let
   * go, it leaves that input and goes where it was let go (onto a node), or nowhere.
   */
  const lifting = useRef<Edge<EdgeData> | undefined>(undefined);
  const [lifted, lift] = useReducer((_: string | undefined, id: string | undefined) => id, undefined);
  const pickUp = (node: string | null, handle: string | null, type: string | null) => {
    if (type !== "target" || !node || !handle) return;
    const key = handle.startsWith("param:") ? `param:${node}:${handle.slice(6)}` : `${node}:${handle.slice(3)}`;
    lifting.current = edges.find((e) => e.id === key);
    lift(lifting.current?.id);
  };
  const letGo = (edge: Edge<EdgeData>, client: Point) => {
    lifting.current = undefined;
    lift(undefined);
    if (!view || !edge.data) return;
    const { node, slot } = under(client);
    // Let go where it was: nothing changes.
    if (node === edge.target && (edge.id.startsWith("param:") || slot === slotOf(edge.targetHandle))) return;
    const graph = edge.id.startsWith("param:")
      ? unwire(view.graph, edge.target, edge.id.split(":").slice(2).join(":"))
      : disconnect(view.graph, edge.target, Number(edge.id.split(":").at(-1)));
    editor.hooks.change(graph);
    if (node) editor.drop(edge.data.from, node, slot, client, graph);
  };
  const shown = lifted ? edges.filter((e) => e.id !== lifted) : edges;

  return (
    <div
      ref={box}
      className="flow"
      onPointerMove={(e) => {
        lastPointer = { x: e.clientX, y: e.clientY };
        if (e.buttons) editor.hideTip();
        else editor.hover(e);
      }}
      onPointerLeave={() => editor.hideTip()}
      onPointerDown={() => editor.hideTip()}
    >
      <ReactFlow<Node<Data>, Edge<EdgeData>>
        nodes={nodes}
        edges={shown}
        nodeTypes={NODE_TYPES}
        onNodesChange={onNodesChange}
        onNodeClick={pick}
        onNodeDragStart={(e, n) => !e.shiftKey && pick(e, n)}
        onNodeDoubleClick={(_, n) => view?.graph.nodes.find((m) => m.id === n.id)?.op === GROUP && editor.hooks.open(n.id)}
        onEdgeClick={(_, edge) => edge.data && editor.hooks.select(...edge.data.select)}
        onPaneClick={() => editor.hooks.select(undefined)}
        onConnectStart={(_, p) => pickUp(p.nodeId, p.handleId, p.handleType)}
        onConnect={(c: Connection) => {
          if (lifting.current) return;
          const { node, slot } = under(lastPointer);
          editor.drop(fromOf(c.source, c.sourceHandle), c.target, slotOf(c.targetHandle) ?? (node === c.target ? slot : undefined), lastPointer);
        }}
        onConnectEnd={(e, st: FinalConnectionState) => {
          if (lifting.current) return letGo(lifting.current, clientOf(e));
          if (st.isValid || !st.fromNode) return;
          const client = clientOf(e);
          const { node, slot } = under(client);
          editor.drop(fromOf(st.fromNode.id, st.fromHandle?.id), node, slot, client);
        }}
        elementsSelectable={false}
        nodesFocusable={false}
        edgesFocusable={false}
        disableKeyboardA11y
        deleteKeyCode={null}
        selectionKeyCode={null}
        multiSelectionKeyCode={null}
        zoomOnDoubleClick={false}
        minZoom={0.2}
        maxZoom={2.5}
        proOptions={{ hideAttribution: true }}
        connectionLineStyle={{ stroke: "var(--accent)", strokeWidth: 2, strokeDasharray: "5 4" }}
        defaultViewport={{ x: 40, y: 40, zoom: 1 }}
      >
        <Background variant={BackgroundVariant.Dots} gap={22} size={1.4} color="var(--canvas-dots)" />
        {count > 5 && (
          <MiniMap
            pannable
            zoomable
            position="bottom-right"
            className="minimap"
            nodeColor={(n) => ((n.data as Data).kind === "step" ? (n.data as StepData).color : "var(--muted)")}
            nodeBorderRadius={6}
            nodeStrokeWidth={0}
            maskColor="var(--minimap-mask)"
            style={{ width: 168, height: 108 }}
          />
        )}
      </ReactFlow>
    </div>
  );
}

let lastPointer: Point = { x: 0, y: 0 };

/** The node canvas of `editor`, filling the pane it is in. */
export function Flow({ editor }: { editor: Editor }) {
  return (
    <ReactFlowProvider>
      <Canvas editor={editor} />
    </ReactFlowProvider>
  );
}
