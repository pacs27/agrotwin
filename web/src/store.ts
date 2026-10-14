// What the editor holds and does, without any UI: the graph, the engine's answers about it, and
// the actions (check, run, tick, open, save). Every change is sent to `graph.add`, so ports,
// specs and errors are always the engine's. React reads it through `useStore`.

import { useSyncExternalStore } from "react";
import { cuts, sortedValues, tableOf, wholeValues } from "./classes";
import {
  api,
  ApiError,
  type DebugLine,
  type Describe,
  type Inside,
  type EngineError,
  type Module,
  type OpDoc,
  type Report,
  type Spec,
  type Ticked,
  type TriggerDoc,
  type TwinFiles,
} from "./api";
import { Editor, GAP_X, type Point, type Spark, type Step } from "./editor";
import { unitsWords } from "./explain";
import { show } from "./params";
import {
  addNode,
  cardEndpoint,
  disconnect,
  emptyGraph,
  formatFor,
  GROUP,
  opKey,
  httpCards,
  isCard,
  isPage,
  outName,
  OUT_CARDS,
  pair,
  unpair,
  upstreamOf,
  setEndpoint,
  shapesOf,
  type Loose,
  newId,
  node,
  nodeAt,
  pasteNodes,
  removeNode,
  rename,
  setParam,
  signature,
  sinks,
  toIr,
  upstream,
  type Endpoint,
  type Graph,
  type IrNode,
  type Trigger,
} from "./graph";
import type { ResultMap } from "./map";
import { addAfter, givesShapeOut, starting } from "./next";
import { decode, paintAll, rangeText, scaleOf, type Raster } from "./raster";
import { defaultPalette, spanOf, stopsOf } from "./colors";
import { addPin, compareUrl, pinKey, setTwinLayers, twinKey, type Pin } from "./compare";
import { DRAWN, readGeoJson, type ShapeKind } from "./shapes";
import { merge, thingsOf, type Layer, type SceneEntry, type Things } from "./scene3d";
import { isTwinText, twinFromText } from "./share";
import { kindFor, nearest, xAt, ofRaster, ofZones, paths, type Kind, type Series } from "./series";
import { isSetting, paramsFor, SETTINGS, unwire, wire as wireParam } from "./settings";
import { isSide, isLiveOp, removeSide, respell, sideNodes, unwireSide, wireSide, putOutput, type LooseSide } from "./sides";

export type StatusKind = "" | "ok" | "bad" | "busy";

/**
 * What a node computed, under the signature of the graph it was computed for (`graph.ts`): its
 * pixels, a thumbnail and its range in words; or why it has no map.
 */
export interface Result {
  sig: string;
  raster?: Raster;
  thumb?: string;
  range?: string;
  /** A step of one value per zone (a count, a mean over a field): the values in words. */
  value?: string;
  why?: string;
  /** `raster` is drawn as a dot at each pixel that is not 0: a count's raster is what it counted. */
  marks?: boolean;
  /** Its values through time, when it has more than one (the Chart tab, the line in its box). */
  series?: Series;
}

/** Where the palette and the chart kind picked for each node are kept in this browser. */
const PALETTES_KEY = "agrotwin.palettes";
const CHART_KINDS_KEY = "agrotwin.chartKinds";

export const state = {
  graph: emptyGraph(),
  specs: {} as Record<string, Spec>,
  ops: new Map<string, OpDoc>(),
  describe: undefined as Describe | undefined,
  selected: undefined as string | undefined,
  /** HTTP cards dropped from the palette and not wired yet (not saved). */
  loose: [] as Loose[],
  /** Side nodes (debug, inject, outputs, schedules) dropped and not saved yet. */
  sideLoose: [] as LooseSide[],
  /** What the debug entries showed the last time they were asked (after a run, an inject, a tick), newest first. */
  debugLog: [] as (DebugLine & { at: string; id: string })[],
  edge: undefined as string | undefined,
  error: undefined as EngineError | undefined,
  failed: undefined as string | undefined,
  busy: false,
  twinFile: false,
  /** The file open (a file of the server's folder, or one from this computer), if any. */
  file: undefined as string | undefined,
  /** The server's folder of twin files, and the one Save writes to. */
  twins: undefined as TwinFiles | undefined,
  dirty: false,
  /** The example the twin open was copied from, while the copy is not saved in the folder yet. */
  copyOf: undefined as string | undefined,
  /** The scenario on show: runs and the canvas are of it. */
  scenario: undefined as string | undefined,
  /** What the last run or tick computed and read from the cache, by node. */
  report: undefined as Report | undefined,
  canonical: [] as Trigger[],
  /** The endpoints as the engine wrote them back, by index. */
  served: [] as Endpoint[],
  doc: undefined as TriggerDoc | undefined,
  ticked: undefined as Ticked | undefined,
  status: { text: "Starting…", kind: "" as StatusKind },
  /** Whether a polygon is being drawn on the map, and for which node. */
  drawing: false,
  drawingFor: undefined as string | undefined,
  /** What the drawing under way makes: a polygon, a line or points. */
  drawingKind: "area" as ShapeKind,
  /** What each node computed last, and the nodes being computed now. */
  results: {} as Record<string, Result>,
  computing: new Set<string>(),
  /** The palette each node's map is drawn with, when the user picked one (`colors.ts`). */
  palettes: rememberedChoices(PALETTES_KEY),
  /** How each node's values through time are drawn, when the user chose (`series.ts`). */
  chartKinds: rememberedChoices(CHART_KINDS_KEY),
  /** The ops starred in the palette, names without version (`~/agrotwin/favourites.yaml`). */
  favourites: [] as string[],
  /** Counts the times a step's ⓘ asked for its documentation: the Docs tab opens on each. */
  docsAsked: 0,
  /** How the twin's layers stand on the ground in 3D (`scene:`), as the engine wrote them back. */
  scene: [] as SceneEntry[],
  /** Whether the map is in 3D: the scene stands on the ground only then. */
  relief: false,
  /** A setting dropped on a node with several params it fits: which one it goes into is asked. */
  pick: undefined as { from: string; to: string; params: string[] } | undefined,
  /** The day chosen on the map or the chart (ISO 8601): both show the time nearest to it. */
  at: undefined as string | undefined,
  /** The nodes picked together with Shift+click, to put in a group. */
  picked: [] as string[],
  /** The groups open, the outermost first: the canvas shows the steps of the last one. */
  inside: [] as Level[],
  /** The output on show of each node of several outputs, when the user chose one (else its first). */
  outputOnShow: {} as Record<string, string>,
  /** A wire dropped on no node: the steps that can read it are offered where it was dropped. */
  dropMenu: undefined as { from: string; client: Point } | undefined,
};

/** The outputs of node `id`, when its op has several (`sentinel2/l2a@2`: one per band). */
export function outputsOf(id: string): { name: string; title: string }[] {
  const n = node(state.graph, id);
  return (n && state.ops.get(opKey(n))?.outputs) ?? [];
}

/** What the map and the node's box show of node `id`: the node, or its output on show. */
export function outputOnShow(id: string): string | undefined {
  const outs = outputsOf(id);
  if (!outs.length) return undefined;
  const chosen = state.outputOnShow[id];
  return outs.some((o) => o.name === chosen) ? chosen : outs[0].name;
}

/** The layer computed for node `id`: `<node>.<output>` for a node of several outputs. */
function layerOf(id: string): string {
  const out = outputOnShow(id);
  return out ? `${id}.${out}` : id;
}

/** What a result of node `id` was computed for: its graph upstream, and the output on show. */
function sigOf(id: string): string {
  const sig = signature(state.graph, id, state.scenario);
  const out = outputOnShow(id);
  return out ? `${sig}.${out}` : sig;
}

/** Shows output `name` of node `id` on the map, computing it when it has not been. */
export async function showOutput(id: string, name: string): Promise<void> {
  state.outputOnShow = { ...state.outputOnShow, [id]: name };
  emit();
  const had = fresh(id);
  if (had?.raster) return showOnMap(id, had.raster);
  await run(id);
}

/** A group open in the canvas: its steps are nodes of the twin until it is left. */
export interface Level {
  id: string;
  title: string;
  /** What the engine needs to put the steps back in the group. */
  inside: Inside;
  /** The group's steps in the twin, and the nodes added while it was open. */
  ids: string[];
  /** The undo history as it was when the group was opened: undoing past it closes the group. */
  depth: number;
  /** Where the group and the nodes outside it that it reads were, put back when it closes. */
  outside: Map<string, Point>;
}

/** Where each group's steps were inside it (`<group>/<step>`), kept while the page is open. */
const insideAt = new Map<string, Point>();
export type State = typeof state;

// --- subscription --------------------------------------------------------------------------

let version = 0;
const listeners = new Set<() => void>();

function emit(): void {
  version++;
  showGroupsInUrl();
  for (const l of listeners) l();
}

function subscribe(l: () => void): () => void {
  listeners.add(l);
  return () => listeners.delete(l);
}

/** The state, read again whenever it changes. */
export function useStore(): State {
  useSyncExternalStore(subscribe, () => version);
  return state;
}

// --- positions -----------------------------------------------------------------------------

// Kept per twin: two twins often have nodes of the same id (`plot`, `ndvi`) in other places.
const POSITIONS = "agrotwin.positions";
const positionsKey = (twin = state.twinFile ? state.twins?.current : undefined) =>
  twin ? `${POSITIONS}:${twin}` : POSITIONS;
function remembered(): Record<string, { x: number; y: number }> {
  try {
    return JSON.parse(localStorage.getItem(positionsKey()) ?? "{}");
  } catch {
    return {};
  }
}
function remember(at: Map<string, { x: number; y: number }>): void {
  try {
    localStorage.setItem(positionsKey(), JSON.stringify({ ...remembered(), ...Object.fromEntries(at) }));
  } catch {
    // Private windows and blocked storage: positions are only a convenience.
  }
}

// --- palettes ------------------------------------------------------------------------------

/** A choice per node kept in this browser under `key`; none when storage is blocked. */
function rememberedChoices(key: string): Record<string, string> {
  try {
    return JSON.parse(localStorage.getItem(key) ?? "{}");
  } catch {
    return {};
  }
}

/** The palette node `id` is drawn with: the one picked, else the one for what it measures. */
export function paletteOf(id: string): string {
  return state.palettes[id] ?? defaultPalette(state.specs[id]);
}

// --- chart kinds ---------------------------------------------------------------------------

/** How node `id`'s values through time are drawn: as the user chose, else as its variable adds up. */
export function chartKindOf(id: string): Kind {
  const chosen = state.chartKinds[id] as Kind | undefined;
  if (chosen) return chosen;
  const variable = state.specs[id]?.variable;
  const v = variable ? state.describe?.variables.find((x) => x.alias === variable) : undefined;
  return kindFor(v?.cell_methods?.time ?? undefined);
}

/** Draws node `id`'s values through time as `kind` from now on: in the Chart tab and in its box. */
export function setChartKind(id: string, kind: Kind): void {
  state.chartKinds = { ...state.chartKinds, [id]: kind };
  try {
    localStorage.setItem(CHART_KINDS_KEY, JSON.stringify(state.chartKinds));
  } catch {
    // Private windows and blocked storage: the choice lasts until the page is reloaded.
  }
  emit();
}

/** Draws node `id` with `palette` from now on: its thumbnail and, if on show, the map. */
export function setPalette(id: string, palette: string): void {
  state.palettes = { ...state.palettes, [id]: palette };
  try {
    localStorage.setItem(PALETTES_KEY, JSON.stringify(state.palettes));
  } catch {
    // Private windows and blocked storage: the choice lasts until the page is reloaded.
  }
  const r = state.results[id];
  if (r?.raster) {
    state.results = { ...state.results, [id]: { ...r, ...thumbnail(r.raster, id) } };
    if (map?.showing() === id) void showOnMap(id, r.raster);
  }
  emit();
}

/** Puts node `id`'s pixels on the map, in its palette; tree tops and what a count counted as dots. */
function showOnMap(id: string, raster: Raster): Promise<void> | undefined {
  const marks = state.results[id]?.marks || ["core/peaks@1", "core/region_centres@1"].includes(opOf(id) ?? "");
  return map
    ?.show(id, raster, state.specs[id], stopsOf(paletteOf(id)), spanOf(paletteOf(id)), marks)
    ?.then(() => {
      move();
      followMapTab();
    });
}

/** The scene's machines move, and its pipes flow, when the layer on show is computed from them. */
function move(): void {
  const on = map?.showing();
  map?.setMoving(on ? upstreamOf(state.graph, on.split(".")[0]) : new Set());
}

/** The name the twin open goes by in Compare's lists, without its extension. */
function twinName(): string | undefined {
  return (state.twins?.current ?? state.file)?.replace(TWIN_EXT, "");
}

/** Layer `layer` of node `id` as Compare reads it (`compare.ts`): the graph as it is now, and its colours. */
function pinOf(id: string, layer: string, units: string | undefined, key: string, marks: boolean): Pin {
  const twin = twinName();
  const scenario = state.scenario;
  const palette = paletteOf(id);
  return {
    key,
    label: `${twin ? `${twin} · ` : ""}${layer}${scenario ? ` (${scenario})` : ""}`,
    twin,
    layer,
    scenario,
    graph: toIr(state.graph),
    units: units && units !== "1" ? units : "",
    stops: stopsOf(palette),
    span: spanOf(palette),
    marks,
    at: new Date().toISOString(),
  };
}

/** Whether node `id` draws dots (tree tops, centres) rather than colours. */
function dotted(id: string): boolean {
  return !!state.results[id]?.marks || ["core/peaks@1", "core/region_centres@1"].includes(opOf(id) ?? "");
}

/** Pins the layer on the map to compare (`compare.ts`): its twin's graph as it is now, and its colours. */
export function pinShown(): void {
  const id = map?.showing();
  const r = id ? state.results[id] : undefined;
  if (!id || !r?.raster) return status("Show a layer on the map first: Compare pins the layer on show.", "bad");
  const counted = state.specs[id]?.kind === "reduce" ? countedOf(id) : undefined;
  const layer = counted ?? layerOf(id);
  const pin = pinOf(id, layer, state.specs[counted ?? id]?.units, pinKey(twinName(), layer, state.scenario), dotted(id));
  if (!addPin(pin)) return status("This browser keeps nothing (private window?): the layer could not be pinned.", "bad");
  status(`Pinned ${pin.label} to compare: open Compare to put it beside another layer, of this twin or any other.`, "ok");
}

/** Every layer of the twin open that Compare can draw: each node on a grid, each output of a node of several. */
function twinLayers(): Pin[] {
  const out: Pin[] = [];
  const twin = twinName();
  for (const n of state.graph.nodes) {
    const kind = state.specs[n.id]?.kind;
    if (!kind || ["shape", "param"].includes(kind)) continue;
    const outputs = outputsOf(n.id);
    const spec = state.ops.get(opKey(n))?.outputs;
    if (outputs.length) {
      for (const o of outputs) {
        const layer = `${n.id}.${o.name}`;
        out.push(pinOf(n.id, layer, spec?.find((s) => s.name === o.name)?.units, twinKey(twin, layer), false));
      }
      continue;
    }
    const counted = kind === "reduce" ? countedOf(n.id) : undefined;
    if (kind === "reduce" && !counted) continue;
    const layer = counted ?? n.id;
    out.push(pinOf(n.id, layer, state.specs[layer]?.units, twinKey(twin, layer), dotted(n.id)));
  }
  return out;
}

/** Opens Compare (`?view=compare`) with the layers of the twin open to pick from, beside the pinned ones. */
export function openCompare(): void {
  setTwinLayers(twinLayers());
  window.open(compareUrl(), "agrotwin-compare");
}

/** The op of node `id`, or of a step inside a flow node (`<node>__<step>`). */
function opOf(id: string): string | undefined {
  const n = state.graph.nodes.find((n) => n.id === id);
  if (n) return n.op;
  const [flow, step] = id.split("__");
  const f = state.graph.nodes.find((n) => n.id === flow);
  return step ? state.ops.get(f ? opKey(f) : "")?.steps?.find((s) => s.id === step)?.op : undefined;
}

/**
 * The layer a count adds up, to draw what it counted: the values of a sum per zone, or inside a
 * flow whose result is one, its last step on a grid before the result (`tree_tops`).
 */
function countedOf(id: string): string | undefined {
  const n = state.graph.nodes.find((n) => n.id === id);
  if (!n) return undefined;
  const grid = (x: string | undefined) => x && state.specs[x] && !["shape", "reduce"].includes(state.specs[x].kind ?? "");
  const sums = (op: string | undefined, params?: Record<string, unknown>) =>
    (op === "core/aggregate@1" || op === "core/zonal_stats@1") && (!params || ["sum", "count"].includes(String(params.stat ?? "")));
  if (sums(n.op, n.params)) return grid(n.inputs?.[0]) ? n.inputs![0] : undefined;
  const steps = state.ops.get(opKey(n))?.steps;
  if (!steps || !sums(steps.find((s) => s.result)?.op)) return undefined;
  return steps
    .filter((s) => !s.result)
    .map((s) => `${id}__${s.id}`)
    .reverse()
    .find(grid);
}

/** Whether a layer reads as things counted: whole numbers, and few pixels that are not 0. */
function countable(raster: Raster): boolean {
  let some = 0;
  let all = 0;
  for (const step of raster.steps) {
    for (const v of step) {
      if (!Number.isFinite(v)) continue;
      all++;
      if (v < 0 || v !== Math.round(v)) return false;
      if (v !== 0) some++;
    }
  }
  return some > 0 && some <= 0.2 * all;
}

// --- the canvas and the map ----------------------------------------------------------------

export const editor = new Editor(
  {
    change: (g) => change(g),
    select: (id, edge) => select(id, edge),
    refuse: (reason) => status(reason, "bad"),
    run: (id) => void run(id),
    wire: (from, to) => wire(from, to),
    side: (from, to, port) => wireSideAt(from, to, port),
    inject: (id) => void sendInject(id),
    param: (from, to) => dropSetting(from, to),
    pick: (id) => pick(id),
    open: (id) => void enterGroup(id),
    loose: (from, client) => openDropMenu(from, client),
  },
  remember,
);

let map: ResultMap | undefined;
/** Zoom the map to the shapes once the engine has checked the graph (after opening a twin). */
let focusShapes = false;

/** The map, once its component has made it. */
export function attachMap(m: ResultMap | undefined): void {
  map = m;
  if (m) void showFields();
}

async function showFields(): Promise<void> {
  const any = await map?.fields(state.graph, state.specs, state.selected);
  if (focusShapes && any) {
    map?.focus();
    focusShapes = false;
  }
}

// --- actions -------------------------------------------------------------------------------

const undo: Graph[] = [];
const redo: Graph[] = [];

export function status(text: string, kind: StatusKind = ""): void {
  state.status = { text, kind };
  emit();
}

/** The setting `from` dropped on node `to`: wired into the one param it fits, or asked which. */
function dropSetting(from: string, to: string): void {
  const params = paramsFor(state.graph, state.ops, from, to);
  if (!params.length) {
    const kind = SETTINGS[node(state.graph, from)?.op ?? ""];
    const what = kind === "choice" ? "word" : kind === "data" ? "record or table" : kind;
    return status(`${to} has no param a ${what} can go into.`, "bad");
  }
  if (params.length === 1) return wireSetting(to, params[0].name, from);
  state.pick = { from, to, params: params.map((p) => p.name) };
  emit();
}

/** Param `param` of `to` wired from the setting `from` (and the question of which, if asked, closed). */
export function wireSetting(to: string, param: string, from: string): void {
  state.pick = undefined;
  change(wireParam(state.graph, to, param, from));
}

/** The question of which param a setting goes into, closed without wiring it. */
export function cancelPick(): void {
  state.pick = undefined;
  emit();
}

/** Param `param` of `to` no longer wired from its setting: it keeps the value, in its box. */
export function unwireSetting(to: string, param: string): void {
  change(unwire(state.graph, to, param));
}

export function select(id: string | undefined, edge?: string): void {
  const was = state.selected;
  state.picked = [];
  state.selected = id;
  state.edge = edge;
  void map?.fields(state.graph, state.specs, id);
  // A step that has been computed shows on the map as soon as it is picked.
  if (id && id !== was) {
    const r = fresh(id);
    if (r?.raster) void showOnMap(id, r.raster);
  }
  // And leaves it when let go (with a step of it, inside a flow node): the map shows no layer.
  const on = map?.showing();
  if (!id && was && on && (on === was || on.startsWith(`${was}__`))) map?.clear();
  emit();
}

/** The node's result, if it was computed for the graph as it is now. */
export function fresh(id: string): Result | undefined {
  const r = state.results[id];
  return r && r.sig === sigOf(id) ? r : undefined;
}

/** What each node's card shows under its name. */
export function steps(): Record<string, Step> {
  const out: Record<string, Step> = {};
  for (const n of state.graph.nodes) {
    const id = n.id;
    const spec = state.specs[id];
    const r = state.results[id];
    const ok = fresh(id);
    const undrawn = n.op in DRAWN && n.params?.geometry === undefined;
    if (state.computing.has(id)) out[id] = { kind: "computing" };
    else if (undrawn) out[id] = { kind: "draw", text: state.drawingFor === id ? "Drawing it on the map…" : "Not drawn yet: click it" };
    else if (state.failed === id) out[id] = { kind: "error", text: "Needs a fix: click it" };
    else if (!spec) out[id] = { kind: "error", text: "Waits for a fix before it" };
    else if (spec.kind === "shape" && spec.shape) out[id] = { kind: "shape", geometry: spec.shape };
    // A setting shows its value in its title, and stays small: it has nothing to compute.
    else if (isSetting(n.op)) out[id] = { kind: "none" };
    else if (n.op.startsWith("core/const@") && n.params?.value !== undefined) {
      const units = spec.units && spec.units !== "1" ? ` ${unitsWords(spec.units)}` : "";
      out[id] = { kind: "value", text: `${show(n.params.value)}${units}` };
    } else if (ok?.why) out[id] = { kind: "error", text: "No map for this step" };
    else if (r?.value !== undefined) out[id] = ok ? { kind: "value", text: r.value, ...spark(id, r) } : { kind: "none" };
    else if (r?.thumb) out[id] = { kind: "image", href: r.thumb, range: r.range ?? "", stale: !ok, ...spark(id, r) };
    else out[id] = { kind: "none" };
  }
  return out;
}

/** The line a node's box draws of its values through time, and where the chosen day is on it. */
function spark(id: string, r: Result): { spark?: Spark } {
  const s = r.series;
  if (!s) return {};
  const kind = chartKindOf(id);
  const k = nearest(s.times, state.at);
  return { spark: { kind, lines: paths(s, 1000, 100, kind), at: k === undefined ? undefined : xAt(kind, k, s.times.length, 1) } };
}

/** The values of a points layer at its last time, in words: the one value, or how many and their range. */
function pointsText(raster: Raster, id: string): string {
  const values = Array.from(raster.steps[raster.steps.length - 1]).filter(Number.isFinite);
  const units = state.specs[id]?.units;
  const tail = units && units !== "1" ? ` ${unitsWords(units) ?? units}` : "";
  const fmt = (v: number) => v.toLocaleString(undefined, { maximumFractionDigits: Math.abs(v) >= 100 ? 0 : 3 });
  if (!values.length) return "No value";
  if (values.length === 1) return `${fmt(values[0])}${tail}`;
  const lo = values.reduce((a, b) => Math.min(a, b));
  const hi = values.reduce((a, b) => Math.max(a, b));
  return `${values.length.toLocaleString()} points: ${fmt(lo)} – ${fmt(hi)}${tail}`;
}

/** Pixels a side of a node's thumbnail at most. */
const THUMB = 512;

/** A thumbnail of the last time of a raster, as a data URL, and its range in words. */
function thumbnail(raster: Raster, id: string): { thumb?: string; range: string } {
  const units = state.specs[id]?.units;
  const scale = scaleOf(raster.steps, stopsOf(paletteOf(id)), spanOf(paletteOf(id)));
  const range = rangeText(scale, units && units !== "1" ? (unitsWords(units) ?? "") : "");
  if (scale.kind === "empty" || !raster.width || !raster.height) return { range };
  const full = document.createElement("canvas");
  full.width = raster.width;
  full.height = raster.height;
  const ctx = full.getContext("2d");
  if (!ctx) return { range };
  ctx.putImageData(new ImageData(paintAll(raster, raster.steps.length - 1, scale), raster.width, raster.height), 0, 0);
  // A node's box draws it small: encoding a large layer whole would hold the page for seconds.
  const fit = Math.min(1, THUMB / Math.max(raster.width, raster.height));
  if (fit === 1) return { thumb: full.toDataURL(), range };
  const canvas = document.createElement("canvas");
  canvas.width = Math.max(1, Math.round(raster.width * fit));
  canvas.height = Math.max(1, Math.round(raster.height * fit));
  canvas.getContext("2d")?.drawImage(full, 0, 0, canvas.width, canvas.height);
  return { thumb: canvas.toDataURL(), range };
}

/** The step the Chart tab draws: the one selected when it has a series, else the one on the map. */
export function charted(): string | undefined {
  const selected = state.selected;
  if (selected && state.results[selected]?.series) return selected;
  const shown = map?.showing();
  return shown && state.results[shown]?.series ? shown : undefined;
}

/** Chooses the day `at` (ISO 8601): the map and the chart show their time nearest to it. */
export function setTime(at: string | undefined): void {
  if (!at || at === state.at) return;
  state.at = at;
  if (map) {
    map.at = at;
    const shown = map.showing();
    const times = shown ? state.results[shown]?.raster?.times : undefined;
    const k = times ? nearest(times, at) : undefined;
    if (k !== undefined) map.showTime(k);
  }
  emit();
}

/** Computes node `id` (the engine reads what it can from its cache) and keeps its result. */
async function compute(id: string): Promise<Result> {
  const sig = sigOf(id);
  state.computing.add(id);
  emit();
  try {
    if (state.specs[id]?.kind === "reduce") {
      const { value, series } = await zoneValues(id);
      // A count brings what it counted, to draw on the map (the trees, as dots).
      const counted = countedOf(id);
      const answer = counted ? await api.view(toIr(state.graph), counted, state.scenario).catch(() => undefined) : undefined;
      const raster = answer && decode(answer);
      const r: Result = { sig, value, series, ...(raster && countable(raster) ? { raster, marks: true } : {}) };
      state.results = { ...state.results, [id]: r };
      return r;
    }
    const answer = await api.view(toIr(state.graph), layerOf(id), state.scenario);
    const raster = decode(answer);
    // A points layer (each dripper of a network) says its values in words; the map draws its dots.
    const series = ofRaster(raster);
    const r: Result = { sig, raster, series, ...(raster.step === 0 ? { value: pointsText(raster, id) } : thumbnail(raster, id)) };
    state.results = { ...state.results, [id]: r };
    state.report = { ...state.report, ...answer.report };
    return r;
  } finally {
    state.computing.delete(id);
    emit();
  }
}

/**
 * A step of one value per zone, written as GeoJSON by the engine: its values in words, and the
 * values of every time when it has several (`/api/run`), one line per zone. The words of a series
 * say its range over all of its times, as a map's range does.
 */
async function zoneValues(id: string): Promise<{ value: string; series?: Series }> {
  const graph = toIr(state.graph);
  const { files, report } = await api.output(graph, id, "geojson", false, state.scenario);
  state.report = { ...state.report, ...report };
  const res = await fetch(files[0]);
  const fc = (await res.json()) as { features: { properties: Record<string, unknown> }[] };
  const names = fc.features.map((f, i) => (f.properties.zone !== undefined ? `zone ${show(f.properties.zone)}` : `zone ${i + 1}`));
  let series: Series | undefined;
  if (state.specs[id]?.freq) {
    const layer = (await api.run(graph, [id], state.scenario)).layers[id];
    if (layer?.times) series = ofZones(layer.width * layer.height, layer.times, layer.values, names);
  }
  const values = series
    ? series.lines.flatMap((l) => l.values).filter(Number.isFinite)
    : fc.features.map((f) => f.properties[id]).filter((v): v is number => typeof v === "number");
  const units = state.specs[id]?.units;
  const tail = units && units !== "1" ? ` ${unitsWords(units) ?? units}` : "";
  const fmt = (v: number) => v.toLocaleString(undefined, { maximumFractionDigits: Math.abs(v) >= 100 ? 0 : 3 });
  const lo = values.reduce((a, b) => Math.min(a, b), Infinity);
  const hi = values.reduce((a, b) => Math.max(a, b), -Infinity);
  const zones = fc.features.length;
  if (!values.length) return { value: "No value", series };
  if (zones === 1 && !series) return { value: `${fmt(values[0])}${tail}`, series };
  const where = zones === 1 ? "" : `${zones} zones: `;
  return { value: `${where}${lo === hi ? fmt(lo) : `${fmt(lo)} – ${fmt(hi)}`}${tail}`, series };
}

/** The steps before `ids` that are not computed yet, each from the engine's cache, quietly. */
async function computeSteps(ids: string[]): Promise<void> {
  for (const id of ids) {
    if (fresh(id) || state.specs[id]?.kind === "shape" || state.specs[id]?.kind === "param" || !state.specs[id]) continue;
    try {
      await compute(id);
    } catch (e) {
      const why = e instanceof ApiError ? e.error.detail : String(e);
      state.results = { ...state.results, [id]: { sig: sigOf(id), why } };
      emit();
    }
  }
}

// The twin as last opened or saved: it has changes (`dirty`) only while it differs from this, so
// an edit undone, or a field left with the value it had, asks nothing when leaving.
let savedIr = "";
function markSaved(): void {
  savedIr = JSON.stringify(toIr(state.graph));
  state.dirty = false;
}

/** A new graph: kept for undo, checked by the engine, drawn. `select: null` clears the selection. */
export function change(graph: Graph, select?: string | null, record = true): void {
  if (record) {
    undo.push(state.graph);
    redo.length = 0;
  }
  // A node added while a group is open is one of its steps.
  const top = state.inside.at(-1);
  if (top) {
    const had = new Set(state.graph.nodes.map((n) => n.id));
    for (const n of graph.nodes) if (!had.has(n.id) && !top.ids.includes(n.id)) top.ids.push(n.id);
  }
  state.graph = graph;
  state.dirty = JSON.stringify(toIr(graph)) !== savedIr;
  if (state.scenario && !graph.scenarios?.[state.scenario]) state.scenario = undefined;
  if (select !== undefined) state.selected = select ?? undefined;
  const gone = isSide(state.selected)
    ? !sideNodes(graph, state.sideLoose).some((s) => s.id === state.selected)
    : isCard(state.selected)
      ? !httpCards(graph, state.loose).some((c) => c.id === state.selected)
      : !graph.nodes.some((n) => n.id === state.selected);
  if (state.selected && gone) state.selected = undefined;
  state.edge = undefined;
  editor.place(graph);
  void check();
  emit();
}

let checking = 0;
/** `graph.add` over the whole graph; on an error, again over the nodes before it for their specs. */
async function check(): Promise<void> {
  const ticket = ++checking;
  const sent = toIr(state.graph);
  if (!sent.nodes.length) {
    Object.assign(state, { specs: {}, error: undefined, failed: undefined });
    void showFields();
    return emit();
  }
  try {
    const { specs, triggers, endpoints, groups, scene } = await api.add(sent);
    if (ticket !== checking) return;
    describeGroups(groups ?? {});
    Object.assign(state, { specs, canonical: triggers, served: endpoints ?? [], scene: scene ?? [], error: undefined, failed: undefined });
    status(`${sent.nodes.length} node${sent.nodes.length === 1 ? "" : "s"}, all checked by the engine`, "ok");
  } catch (e) {
    if (ticket !== checking) return;
    const error = e instanceof ApiError ? e.error : { code: "Error", where: null, detail: String(e), fix: ["reload the page"] };
    const failed = nodeAt(sent, error.where);
    // The nodes the engine did not refuse keep their specs: those before the node it refused, or
    // all of them when it refused a trigger, an endpoint or a scenario.
    let specs: Record<string, Spec> = {};
    const nodes = sent.nodes.slice(0, failed ? sent.nodes.findIndex((n) => n.id === failed) : error.where?.startsWith("/nodes") ? 0 : undefined);
    const bare: Graph = { ...sent, nodes };
    delete bare.triggers;
    delete bare.endpoints;
    delete bare.scenarios;
    if (nodes.length) specs = await api.add(bare).then((a) => a.specs, () => ({}));
    const groups = sent.nodes.some((n) => n.op === GROUP) ? await api.groups(sent).catch(() => ({})) : {};
    if (ticket !== checking) return;
    describeGroups(groups);
    Object.assign(state, { specs, canonical: [], served: [], error, failed });
    status(`${error.code}${failed ? ` in ${failed}` : ""}: ${error.detail}`, "bad");
  }
  // The map may still be loading; a later check (another change meanwhile) draws over this one.
  await showFields();
  void showScene();
}

/** The groups' descriptions, under their own keys in the ops (`opKey`). */
function describeGroups(groups: Record<string, OpDoc>): void {
  for (const key of [...state.ops.keys()]) if (key.startsWith("group:")) state.ops.delete(key);
  for (const [id, doc] of Object.entries(groups)) state.ops.set(`group:${id}`, doc);
}

function refused(e: unknown, id?: string): void {
  if (e instanceof ApiError) {
    state.error = e.error;
    state.failed = nodeAt(toIr(state.graph), e.error.where) ?? (e.error.where || !id ? undefined : id);
    status(`${e.error.code}: ${e.error.detail}`, "bad");
  } else status(String(e), "bad");
}

/** 2D or 3D: in 3D the map tilts over the relief and the twin's `scene:` stands on it. */
export async function setRelief(on: boolean): Promise<void> {
  state.relief = on;
  emit();
  await map?.setRelief(on, state.scene.length > 0);
  await showScene();
}

let staged = "";
/**
 * The twin's `scene:` on the map, in 3D: each entry's layer (computed when it was not yet, its
 * values read from the cache after) or shape, coloured by the layer it names.
 */
async function showScene(): Promise<void> {
  const entries = state.relief ? state.scene : [];
  const key = JSON.stringify(entries);
  if (!entries.length) {
    staged = key;
    return map?.setScene(undefined);
  }
  const ids = [...new Set(entries.flatMap((e) => [e.node, ...(e.colour ? [e.colour] : [])]))];
  const missing = ids.filter((id) => state.specs[id]?.kind !== "shape" && !fresh(id)?.raster);
  const sigs = key + ids.map((id) => fresh(id)?.sig ?? "").join();
  if (!missing.length && sigs === staged) return;
  if (missing.length) status(`Computing ${missing.join(", ")} for the 3D scene…`, "busy");
  try {
    for (const id of missing) await compute(id);
  } catch (e) {
    return refused(e);
  }
  const layerOf3d = (id: string): Layer => {
    const spec = state.specs[id];
    if (spec?.kind === "shape") return { shape: spec.shape };
    const raster = state.results[id]?.raster;
    const palette = paletteOf(id);
    return { name: id, raster, units: spec?.units, scale: raster ? scaleOf(raster.steps, stopsOf(palette), spanOf(palette)) : undefined };
  };
  const things = merge(entries.map((e) => thingsOf(e, layerOf3d(e.node), e.colour ? layerOf3d(e.colour) : undefined)));
  staged = key + ids.map((id) => fresh(id)?.sig ?? "").join();
  await map?.setScene(things);
  move();
  status(`In 3D: ${sceneWords(entries, things)}.`, "ok");
}

/** What the scene holds, in words: `812 trees (colour: ndvi), 1 pivot`. */
function sceneWords(entries: SceneEntry[], things: Things): string {
  const counts: [SceneEntry["as"], number, string, string][] = [
    ["tree", things.trees.length, "tree", "trees"],
    ["dripper", things.drippers.length, "dripper", "drippers"],
    ["tube", things.tubes.length, "pipe", "pipes"],
    ["block", things.buildings.length, "building", "buildings"],
    ["pivot", things.pivots.length, "pivot", "pivots"],
    ["machine", things.linears.length, "lateral move", "lateral moves"],
    ["water", things.waters.length, "pond", "ponds"],
    ["pump", things.pumps.length, "pump", "pumps"],
  ];
  const words = counts
    .filter(([, n]) => n > 0)
    .map(([as, n, one, many]) => {
      const by = entries.find((e) => e.as === as && e.colour)?.colour;
      return `${n} ${n === 1 ? one : many}${by ? ` (colour: ${by})` : ""}`;
    });
  const point = things.trees.length || things.drippers.length ? ". Point at a tree or a dripper to read its value" : "";
  const moves = things.pivots.length || things.linears.length ? ". The machines move on the layers computed from them (what they apply, their speed)" : "";
  return `${words.join(", ") || "nothing on the ground yet"}${point}${moves}`;
}

export async function run(id: string): Promise<void> {
  if (isSetting(node(state.graph, id)?.op)) {
    return status(`${id} is a setting: it has nothing to compute. Its value goes into the params wired from it.`, "ok");
  }
  if (state.specs[id]?.kind === "shape") {
    map?.focus(id);
    return status(`${id} is a shape: it says where, and has no values. Connect it to a square dot to use it.`, "ok");
  }
  state.busy = true;
  const of = state.scenario ? ` in scenario ${state.scenario}` : "";
  status(`Computing ${id}${of}…`, "busy");
  const started = performance.now();
  try {
    const r = await compute(id);
    const raster = r.raster;
    if (raster && (state.selected === id || !state.selected)) await showOnMap(id, raster);
    const secs = ((performance.now() - started) / 1000).toFixed(1);
    status(
      raster && r.value === undefined
        ? `${id}${of}: ${raster.width}×${raster.height} pixels, ${raster.steps.length} time${raster.steps.length === 1 ? "" : "s"} in ${secs} s. Click any step to see it on the map.`
        : `${id}${of}: ${r.value} in ${secs} s.`,
      "ok",
    );
    state.busy = false;
    emit();
    await computeSteps(upstream(state.graph, id));
    await refreshDebug();
  } catch (e) {
    refused(e, id);
  } finally {
    state.busy = false;
    emit();
  }
}

/**
 * Stops what is computing: the server starts itself again, its memory freed at once. Its first
 * answer brings the new token; then it is told again which twin is open, and the graph here stays.
 */
export async function stop(): Promise<void> {
  status("Stopping: the server starts again…", "busy");
  try {
    await api.restart();
  } catch (e) {
    return refused(e);
  }
  for (let i = 0; i < 120; i++) {
    await new Promise((r) => setTimeout(r, 500));
    try {
      await api.describe();
    } catch {
      continue; // still starting
    }
    const current = state.twins?.current;
    if (current) {
      // A twin not written yet (new, or an example) is opened again as new.
      await api
        .openTwin(current)
        .then((r) => (twinStamp = r.stamp))
        .catch(() => api.newTwin(current))
        .catch(() => undefined);
    }
    state.busy = false;
    state.computing.clear();
    status("Stopped. Run again when you are ready.", "ok");
    return;
  }
  status("The server did not come back: start it again from the terminal.", "bad");
}

/** Computes `id`, a step inside a flow node (`<node>__<step>`), and draws it on the map. */
export async function showStep(id: string): Promise<void> {
  state.busy = true;
  status(`Computing ${id}…`, "busy");
  try {
    const had = fresh(id);
    const r = had?.raster || had?.value !== undefined ? had : await compute(id);
    if (r.raster) await showOnMap(id, r.raster);
    status(r.value !== undefined ? `${id}: ${r.value}.` : `${id}: on the map.`, "ok");
  } catch (e) {
    refused(e, id);
  } finally {
    state.busy = false;
    emit();
  }
}

/** Computes what the twin is for (the nodes no other reads) and every step before them. */
export async function runAll(): Promise<void> {
  const ends = sinks(state.graph).filter((id) => state.specs[id] && state.specs[id].kind !== "shape");
  if (!ends.length) {
    return status(state.error ? "Fix the error first: the engine refused the twin." : "Nothing to compute yet: add a source.", "bad");
  }
  const show = state.selected && state.specs[state.selected]?.kind !== "shape" ? state.selected : ends[0];
  state.busy = true;
  status(`Computing ${ends.join(", ")}…`, "busy");
  const started = performance.now();
  try {
    for (const id of ends) {
      const r = await compute(id);
      if (id === show && r.raster) await showOnMap(id, r.raster);
    }
    await computeSteps(state.graph.nodes.map((n) => n.id));
    const r = fresh(show);
    if (r?.raster && !ends.includes(show)) await showOnMap(show, r.raster);
    const secs = ((performance.now() - started) / 1000).toFixed(1);
    status(`Computed in ${secs} s. Each step shows its result; click one to see it on the map.`, "ok");
    await refreshDebug();
  } catch (e) {
    refused(e);
  } finally {
    state.busy = false;
    emit();
  }
}

/** Offers the steps that can read `from` at `client`, where a wire from it was dropped. */
export function openDropMenu(from: string, client: Point): void {
  state.dropMenu = { from, client };
  emit();
}

export function closeDropMenu(): void {
  state.dropMenu = undefined;
  emit();
}

/** A node of `op` reading the wire dropped on no node, placed where it was dropped. */
export function addAtDrop(op: OpDoc, from?: string): void {
  const drop = state.dropMenu;
  if (!drop) return;
  state.dropMenu = undefined;
  addNext(from ?? drop.from, op, editor.dropAt(drop.client));
}

/** A node of `op` after `from`, already reading it, placed to its right. */
export function addNext(from: string, op: OpDoc, place?: Point, params?: Record<string, unknown>): string | undefined {
  // `from` is a node, or one output of a node of several (`s2.nir`), placed where its node is.
  const base = from.split(".")[0];
  const fromNode = state.graph.nodes.find((n) => n.id === base);
  const shape = givesShapeOut(state.ops.get(fromNode ? opKey(fromNode) : ""), state.specs[from]);
  const done = addAfter(state.graph, from, op, shape, { ...starting(op, new Date()), ...params });
  if (typeof done === "string") {
    status(done, "bad");
    return undefined;
  }
  const [graph, id] = done;
  const at = editor.at.get(base) ?? { x: 0, y: 0 };
  const taken = (y: number) => [...editor.at.values()].some((p) => Math.abs(p.x - (at.x + GAP_X)) < 40 && Math.abs(p.y - y) < 60);
  let y = at.y;
  while (taken(y)) y += 90;
  editor.at.set(id, place ?? { x: at.x + GAP_X, y });
  remember(editor.at);
  change(graph, id);
  const dates = starting(op, new Date()).start ? " Its dates are the last 30 days; change them on the right." : "";
  status(`Added ${op.title}, reading ${from}.${dates} Run to see its result.`, "ok");
  return id;
}

/**
 * Adds classes and rates (`core/reclassify@2`) after map `from`, computing it first: one class per
 * zone when it holds a few whole numbers (management zones), else three of the same area. Each
 * class starts with its number as its value; the panel turns them into rates.
 */
export async function addClasses(from: string): Promise<void> {
  const op = state.ops.get("core/reclassify@2");
  if (!op) return status("This engine has no core/reclassify@2.", "bad");
  if (!fresh(from)?.raster) await run(from);
  const raster = fresh(from)?.raster;
  if (!raster) return;
  const sorted = sortedValues(raster.steps);
  const whole = wholeValues(sorted, 7);
  const rows = tableOf(cuts(sorted, whole?.length ?? 3, whole ? "each" : "area"), []);
  const id = addNext(from, op, undefined, { table: rows });
  if (!id) return;
  await run(id);
  status(`Added ${id}: ${rows.length} classes of ${from}. Give each one its rate on the right.`, "ok");
}

export function showScenario(name: string | undefined): void {
  state.scenario = name;
  state.report = undefined;
  map?.clear();
  status(name ? `Scenario ${name}: select a layer to replace it, Run on map to see it.` : "The twin as it is (no scenario).");
}

/** Saves the twin, then ticks what the saved file says: the server takes no triggers from a request. */
export async function tick(): Promise<void> {
  // An example opened and not saved yet is in no folder: Tick saves it first.
  if ((state.dirty || state.copyOf) && !(await save())) return;
  state.busy = true;
  status("Ticking the saved twin…", "busy");
  try {
    const t = await api.tick();
    Object.assign(state, { ticked: t, report: t.report });
    const what = t.fired
      .flatMap((f) => [f.path, ...(f.messages ?? []).map((m) => m.to)].filter(Boolean).map((to) => `${f.layer} → ${to}`))
      .join(", ");
    status(t.fired.length ? `Tick: ${what}` : "Tick: nothing was due.", "ok");
    await refreshDebug();
  } catch (e) {
    refused(e);
  } finally {
    state.busy = false;
    emit();
  }
}

/** How to draw each kind of shape on the map. */
const DRAW_HELP: Record<ShapeKind, string> = {
  area: "Click the corners on the map: from the third one it is the shape. Enter or a double click ends it, Escape drops it.",
  line: "Click the corners of the line on the map: from the second one it is the line. Enter or a double click ends it, Escape drops it.",
  point: "Click each point on the map. Enter or a double click ends it, Escape drops it.",
};

async function drawn(id?: string, onShape?: (p: unknown) => void): Promise<unknown> {
  if (!map) return undefined;
  const n = state.graph.nodes.find((m) => m.id === id);
  const kind = DRAWN[n?.op ?? ""] ?? "area";
  Object.assign(state, { drawing: true, drawingFor: id, drawingKind: kind });
  status(DRAW_HELP[kind], "busy");
  const polygon = await map.draw(kind, onShape);
  Object.assign(state, { drawing: false, drawingFor: undefined });
  emit();
  return polygon;
}

/**
 * A polygon, a line or points (as the node draws) drawn on the map into a node's field. It is
 * there once it is one, and each corner after that updates it; Escape puts back what was there
 * before (one undo step).
 */
export async function drawField(id: string, param: string): Promise<void> {
  const before = state.graph;
  let live = false;
  const polygon = await drawn(id, (p) => {
    change(setParam(state.graph, id, param, p), undefined, !live);
    live = true;
  });
  if (polygon) return change(setParam(state.graph, id, param, polygon), undefined, !live);
  if (!live) return status("Nothing drawn.");
  undo.pop();
  change(before, undefined, false);
  status("Drawing dropped.");
}

/** A polygon whose corners were moved, added or dropped on the map. */
export function reshape(id: string, param: string, value: unknown): void {
  change(setParam(state.graph, id, param, value));
}

/** Ends a drawing under way, keeping what was drawn. */
export function endDrawing(): void {
  map?.endDrawing();
}

/** Drops a drawing under way. */
export function stopDrawing(): void {
  map?.stopDrawing();
}

/** A GeoJSON file (from SIGPAC, QGIS, a drawing tool) into a node's field. */
export async function loadField(id: string, param: string, file: File): Promise<void> {
  const read = readGeoJson(await file.text());
  if ("why" in read) return status(`${file.name}: ${read.why}`, "bad");
  focusShapes = true;
  change(setParam(state.graph, id, param, read.value));
  status(`Read ${file.name}.`);
}

/**
 * A node of `op`, placed where it was dropped (`client`, a point on the page) or in the middle of
 * the canvas. A new shape shows at once and its drawing on the map starts; until it is drawn the
 * engine says it needs its geometry, and the inspector offers to draw or load it.
 */
export async function add(op: string, client?: Point): Promise<void> {
  const place = client ? editor.dropAt(client) : undefined;
  if (op === HTTP_IN) return addCard("in", place);
  if (op.startsWith(OUT_CARD)) return addCard("out", place, op.slice(OUT_CARD.length) || undefined);
  if (op in SIDES) return addSide(op as SideOp, place);
  const doc = state.ops.get(op);
  if (op in DRAWN) {
    let [graph, id] = addNode(state.graph, op, {});
    // The first field is called `field`.
    if (op === "core/shape@1" && id === "shape" && !graph.nodes.some((n) => n.id === "field")) {
      const named = rename(graph, id, "field");
      if (typeof named !== "string") [graph, id] = [named, "field"];
    }
    editor.at.set(id, place ?? editor.centre());
    change(graph, id);
    return drawField(id, "geometry");
  }
  // Added on its own: the user wires it (the inspector's next steps add a node already wired).
  const [graph, id] = addNode(state.graph, op, doc ? starting(doc, new Date()) : {});
  editor.at.set(id, place ?? editor.centre());
  change(graph, id);
}

/**
 * Adds a shared model by its link (`https://huggingface.co/owner/repo` or `hf://owner/repo`): the
 * server fetches its card and weights, pins the commit and keeps it for every twin; it then shows
 * in the palette's Models and a node of it lands on the canvas. Saving pins it in the twin's `uses:`.
 */
/** Opens the Docs tab under the canvas on the selected step's documentation. */
export function showDocs(): void {
  state.docsAsked++;
  emit();
}

/** Stars or unstars an op in the palette; the server keeps the stars in the user's folder. */
export async function toggleFavourite(op: string): Promise<void> {
  const name = op.split("@")[0];
  const was = state.favourites;
  state.favourites = was.includes(name) ? was.filter((f) => f !== name) : [...was, name];
  emit();
  try {
    state.favourites = (await api.putFavourites(state.favourites)).ops;
    emit();
  } catch (e) {
    state.favourites = was;
    emit();
    status(e instanceof ApiError ? `${e.error.detail} (${e.error.fix[0] ?? ""})` : String(e), "bad");
  }
}

export async function addModel(ref: string): Promise<boolean> {
  status("Downloading the model…", "busy");
  try {
    const { op } = await api.addModel(ref);
    const doc = await api.describe();
    state.describe = doc;
    state.ops = new Map(doc.ops.map((o) => [o.op, o]));
    emit();
    await add(op);
    status(`Added ${state.ops.get(op)?.title ?? op}: it stays in Models for every twin.`, "ok");
    return true;
  } catch (e) {
    status(e instanceof ApiError ? `${e.error.code}: ${e.error.detail} (${e.error.fix[0] ?? ""})` : String(e), "bad");
    return false;
  }
}

/** Installs the plugin in WebAssembly `name` the twin's `modules:` names, from the flows hub by its
 * hash, and checks the twin again with its ops. A module runs sandboxed: it reads nothing but its
 * inputs, so it needs no trust in who shared it. */
export async function installModule(name: string): Promise<void> {
  const sha = (state.graph.modules as Record<string, string> | undefined)?.[name];
  if (!sha) return status(`The twin names no module \`${name}\``, "bad");
  status(`Installing ${name} from the flows hub…`, "busy");
  try {
    const got = await api.fetchModule(sha);
    const doc = await api.describe();
    state.describe = doc;
    state.ops = new Map(doc.ops.map((o) => [o.op, o]));
    emit();
    await check();
    status(`Installed ${got.name}: ${got.ops?.length ?? 0} steps, in the palette for every twin.`, "ok");
  } catch (e) {
    status(e instanceof ApiError ? `${e.error.detail} (${e.error.fix[0] ?? ""})` : String(e), "bad");
  }
}

/**
 * Installs a plugin in WebAssembly from a `.wasm` file or, given `sha256:<hex>`, from the flows
 * hub, and puts its ops in the palette with no restart. Throws the server's `ApiError`.
 */
export async function installPlugin(what: File | string): Promise<Module> {
  const got =
    typeof what === "string"
      ? await api.fetchModule(what.trim())
      : await api.addModule(base64(new Uint8Array(await what.arrayBuffer())));
  const doc = await api.describe();
  state.describe = doc;
  state.ops = new Map(doc.ops.map((o) => [o.op, o]));
  emit();
  await check();
  return got;
}

/** Bytes as base64, in chunks so a large file does not overflow the call stack. */
function base64(bytes: Uint8Array): string {
  let text = "";
  for (let i = 0; i < bytes.length; i += 0x8000) text += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(text);
}

/**
 * A GeoTIFF as a new `core/input` node named after the file: the server keeps it as that node's
 * data and says the grid it is on, which becomes the node's params. Its units start as `1`.
 */
export async function importRaster(file: File, client?: Point): Promise<boolean> {
  return keepRaster(file.name, async (id) => api.importRaster(id, file.name, base64(new Uint8Array(await file.arrayBuffer()))), client);
}

/** GeoTIFFs as new layers, one after the other (a folder of drone flights, several files). */
export async function importRasters(files: File[]): Promise<number> {
  const rasters = files.filter((f) => /\.tiff?$/i.test(f.name));
  if (!rasters.length) {
    status("There is no GeoTIFF (.tif, .tiff) there.", "bad");
    return 0;
  }
  let done = 0;
  for (const f of rasters) if (await importRaster(f)) done++;
  if (rasters.length > 1) status(`Imported ${done} of ${rasters.length} GeoTIFFs.`, done === rasters.length ? "ok" : "bad");
  return done;
}

/** The GeoTIFF a link shares (Google Drive, Dropbox, OneDrive, `s3://`, any `https://`), downloaded
 * by the server, as a new layer. */
export async function importLink(url: string): Promise<boolean> {
  status(`Downloading ${url}…`, "busy");
  let got: { filename: string; ticket: string };
  try {
    got = await api.importLink(url);
  } catch (e) {
    status(e instanceof ApiError ? `${e.error.detail} (${e.error.fix.join("; ")})` : String(e), "bad");
    return false;
  }
  return keepRaster(got.filename, (id) => api.importTicket(id, got.filename, got.ticket));
}

async function keepRaster(
  name: string,
  keep: (id: string) => Promise<{ params: Record<string, unknown>; nodes?: string[] }>,
  client?: Point,
): Promise<boolean> {
  const place = client ? editor.dropAt(client) : undefined;
  // A base no node id starts with, so the band nodes (`<id>_red`…) and their files are new too.
  const stem = name.replace(/\.[^.]*$/, "");
  let id = newId(state.graph, `raster/${stem}`);
  for (let i = 2; state.graph.nodes.some((n) => n.id.startsWith(`${id}_`)); i++) id = newId(state.graph, `raster/${stem}_${i}`);
  status(`Reading ${name}…`, "busy");
  try {
    const { params, nodes } = await keep(id);
    // A multi-band file (an RGB orthophoto) is one input per band, each its own node.
    const ids = nodes?.length ? nodes : [id];
    const taken = new Set(state.graph.nodes.map((n) => n.id));
    const clash = ids.find((n) => taken.has(n));
    if (clash) throw new Error(`there is already a node ${clash}; rename it and import again`);
    const from = place ?? editor.centre();
    const added: IrNode[] = ids.map((n, i) => {
      editor.at.set(n, { x: from.x, y: from.y + 70 * i });
      return { id: n, op: "core/input@1", inputs: [], params: { units: "1", ...params } };
    });
    change({ ...state.graph, nodes: [...state.graph.nodes, ...added] }, ids[0]);
    const what = ids.length > 1 ? `${ids.length} bands: ${ids.join(", ")}` : ids[0];
    status(`Imported ${name} as ${what}. Set the units if they have any.`, "ok");
    return true;
  } catch (e) {
    status(`${name}: ${e instanceof ApiError ? `${e.error.detail} (${e.error.fix.join("; ")})` : String(e)}`, "bad");
    return false;
  }
}

export function remove(id: string): void {
  if (isSide(id)) {
    const done = removeSide(state.graph, state.sideLoose, id);
    setSideLoose(done.loose);
    return change(done.graph, null);
  }
  if (!isCard(id)) return change(removeNode(state.graph, id), null);
  const i = cardEndpoint(id);
  if (i === undefined) {
    setLoose(state.loose.filter((c) => c.id !== id));
    return select(undefined);
  }
  // The other card of the pair stays, loose, where it was.
  const [graph, [inCard, outCard]] = unpairAt(i);
  setLoose([...state.loose, id.startsWith("http:in:") ? outCard : inCard]);
  change(graph, null);
}

// --- side nodes: debug, inject, outputs, schedules -------------------------------------------

/** What the palette's side nodes carry while dragged (not ops of the engine). */
export const SIDES = {
  "side:inject": { kind: "inject", title: "Inject", what: "A test message for a live input; ▶ sends it." },
  "side:schedule": { kind: "schedule", title: "Schedule", what: "When the outputs wired to it fire: daily, monday 07:00, 1h." },
  "side:debug": { kind: "debug", title: "Debug", what: "Shows what a step holds in the Debug tab and on the console of agrotwin run." },
  "side:file": { kind: "output", title: "Write file", what: "A layer as a file: a prescription for the machine (Shapefile, KML, ISOXML), a GeoTIFF or GeoJSON; download it, or wire what fires it." },
  "side:notify": { kind: "output", title: "Notify", what: "Sends an email, an MQTT or HTTP message or a Telegram when it fires." },
  "side:modbus": { kind: "output", title: "Modbus", what: "Writes a value to a register of a device (a PLC, a valve controller) when it fires." },
} as const;
export type SideOp = keyof typeof SIDES;

let sideCount = 0;

function setSideLoose(list: LooseSide[]): void {
  state.sideLoose = list;
  editor.sideLoose = list;
}

/** A side node from the palette: wired at once to the selected step when it fits, else loose until wired. */
function addSide(op: SideOp, place: Point | undefined): void {
  const kind = SIDES[op].kind;
  const id = `${kind === "output" ? "out" : kind === "schedule" ? "every" : kind}:new:${++sideCount}`;
  const l: LooseSide = { id, kind };
  if (op === "side:schedule") l.every = "daily";
  if (op === "side:file") l.trigger = { format: "shp" };
  if (op === "side:notify") l.trigger = { notify: [{ to: "" }] };
  if (op === "side:modbus") l.trigger = { format: "modbus" };
  setSideLoose([...state.sideLoose, l]);
  const from = state.selected && !isCard(state.selected) && !isSide(state.selected) ? state.selected : undefined;
  const live = from && isLiveOp(state.graph.nodes.find((n) => n.id === from)?.op);
  const fits = from && (kind === "debug" || kind === "output" || (kind === "inject" && live));
  // Dropped, it stays where it was dropped; wired at once, it goes next to its step.
  if (place || !fits) editor.at.set(id, place ?? editor.centre());
  if (from && kind === "inject" && live) return wireSideAt(id, from, undefined);
  if (from && (kind === "debug" || kind === "output")) return wireSideAt(from, id, kind === "output" ? 0 : undefined);
  select(id);
  status(
    kind === "inject"
      ? "Wire the inject's dot into a live input (HTTP or MQTT readings)."
      : kind === "schedule"
        ? "Wire the schedule's dot into the bottom dot of an output."
        : kind === "debug"
          ? "Wire a step's dot into the debug."
          : "Wire the layer to write into the top dot, and what fires it into the bottom one: a condition, a live input or a schedule.",
  );
}

/** Side node `op` added after step `from`, already wired to it. */
export function addSideAfter(from: string, op: SideOp): void {
  state.selected = from;
  addSide(op, undefined);
}

/** A wire between a step and a side node, or a schedule and an output. */
export function wireSideAt(from: string, to: string, port: number | undefined): void {
  const done = wireSide(state.graph, state.sideLoose, from, to, port);
  if (typeof done === "string") return status(done, "bad");
  const before = new Set(sideNodes(state.graph, state.sideLoose).map((s) => s.id));
  // A loose node saved takes its new id; keep it where it was drawn.
  for (const id of [from, to]) if (isSide(id) && !done.loose.some((l) => l.id === id) && before.has(id) && id.includes(":new:")) moveAt(id, done.id);
  setSideLoose(done.loose);
  change(done.graph, done.id);
  const saved = !done.id.includes(":new:");
  if (!saved && done.id.startsWith("out:")) status("Now say where it writes or sends, on the right, and wire what fires it into its bottom dot.");
}

/** A loose or saved output changed from the inspector (where it writes, what it sends). */
export function editOutput(id: string, f: (t: Trigger) => Trigger): void {
  const side = sideNodes(state.graph, state.sideLoose).find((s) => s.id === id);
  if (!side) return;
  const done = putOutput(state.graph, state.sideLoose, side, f);
  if (done.id !== id) moveAt(id, done.id);
  setSideLoose(done.loose);
  change(done.graph, done.id);
}

/** A loose side node changed from the inspector. */
export function editLoose(l: LooseSide): void {
  setSideLoose(state.sideLoose.map((x) => (x.id === l.id ? l : x)));
  emit();
}

/** Schedule `id` says `text` now: every output it fires fires then. */
export function respellSchedule(id: string, text: string): void {
  const side = sideNodes(state.graph, state.sideLoose).find((s) => s.id === id);
  if (!side || !text.trim()) return;
  if (side.loose) return editLoose({ ...state.sideLoose.find((l) => l.id === id)!, every: text.trim() });
  change(respell(state.graph, side.every!, text.trim()), id);
}

/** Asks the engine what every debug entry shows now, and keeps it on top of the log. */
export async function refreshDebug(): Promise<void> {
  if (!(state.graph.debug as unknown[] | undefined)?.length) return;
  try {
    const { lines } = await api.debug(toIr(state.graph));
    const at = new Date().toISOString().slice(11, 19);
    const tagged = lines.map((l, i) => ({ ...l, at, id: `debug:${i}` }));
    state.debugLog = [...tagged, ...state.debugLog].slice(0, 200);
    emit();
  } catch (e) {
    refused(e);
  }
}

/** Forgets what the debug nodes said. */
export function clearDebug(): void {
  state.debugLog = [];
  emit();
}

/** The latest line of each debug node, for the canvas. */
export function debugLines(): Record<string, string> {
  const out: Record<string, string> = {};
  for (const l of [...state.debugLog].reverse()) out[l.id] = l.error ? `⚠ ${l.error.detail}` : (l.text ?? "");
  return out;
}

/** Sends inject `id` (its ▶): its message kept as a reading of its live input; the debug nodes say what changed. */
export async function sendInject(id: string): Promise<void> {
  const i = Number(id.split(":")[1]);
  if (!Number.isInteger(i)) return;
  try {
    const { node, readings } = await api.inject(toIr(state.graph), i);
    status(`Sent to ${node}: ${readings.length} reading${readings.length === 1 ? "" : "s"} kept, as if the sensor had sent them.`, "ok");
    await refreshDebug();
  } catch (e) {
    refused(e);
  }
}

// --- HTTP cards ----------------------------------------------------------------------------

/** What the palette's HTTP cards carry while dragged (not ops of the engine). */
export const HTTP_IN = "http:card:in";
/** An out card of one format, `http:card:out:<format>` (`OUT_CARDS`): Image out, CSV out, HTML out... */
export const OUT_CARD = "http:card:out:";
export const outCard = (format: string) => `${OUT_CARD}${format}`;

let looseCount = 0;
const looseId = () => `http:loose:${++looseCount}`;

function setLoose(list: Loose[]): void {
  state.loose = list;
  editor.loose = list;
}

/** A loose card changed (an HTTP in's route typed before it is paired). */
export function setLooseCard(card: Loose): void {
  setLoose(state.loose.map((c) => (c.id === card.id ? card : c)));
  emit();
}

/** Moves a card's place on the canvas to its new id. */
function moveAt(from: string, to: string): void {
  const at = editor.at.get(from);
  if (at) editor.at.set(to, at);
}

/**
 * Endpoint `i` taken apart into two loose cards (in, out) kept where they were; the cards of the
 * endpoints after it take its place, so their places move down one.
 */
function unpairAt(i: number): [Graph, [Loose, Loose]] {
  const ids: [string, string] = [looseId(), looseId()];
  moveAt(`http:in:${i}`, ids[0]);
  moveAt(`http:out:${i}`, ids[1]);
  const [graph, loose] = unpair(state.graph, i, ids);
  const n = state.graph.endpoints?.length ?? 0;
  for (let j = i; j < n - 1; j++) {
    moveAt(`http:in:${j + 1}`, `http:in:${j}`);
    moveAt(`http:out:${j + 1}`, `http:out:${j}`);
  }
  return [graph, loose as [Loose, Loose]];
}

/**
 * Pairs the loose card `id` with a loose card of the other kind it now meets through the flow (an
 * HTTP in before an HTTP out); the pair becomes an endpoint. Otherwise it waits.
 */
function tryPair(id: string, graph: Graph): void {
  const card = state.loose.find((c) => c.id === id);
  const other = state.loose.find(
    (c) =>
      c.kind !== card?.kind &&
      c.wired &&
      card?.wired &&
      upstreamOf(graph, card.kind === "out" ? card.wired : c.wired).has(card.kind === "out" ? c.wired : card.wired),
  );
  if (!card?.wired || !other) {
    change(graph, id);
    return status(
      card?.kind === "in"
        ? "Now wire what the flow gives into an HTTP out: it answers this request."
        : "Now an HTTP in before it in the flow: its route is where this answers.",
    );
  }
  const [inCard, outCard] = card.kind === "in" ? [card, other] : [other, card];
  const done = pair(graph, inCard.wired!, outCard.wired!, { path: inCard.path, format: outCard.format ?? formatFor(state.specs[outCard.wired!]), options: outCard.options });
  if (typeof done === "string") {
    change(graph, id);
    return status(done, "bad");
  }
  const i = graph.endpoints?.length ?? 0;
  moveAt(inCard.id, `http:in:${i}`);
  moveAt(outCard.id, `http:out:${i}`);
  setLoose(state.loose.filter((c) => c !== inCard && c !== outCard));
  change(setEndpoint(graph, i, done), `http:${card.kind}:${i}`);
  status(
    isPage(done.format)
      ? `GET /${done.path} is a web page with ${done.layer} on a map while the twin runs.`
      : `GET /${done.path} answers with ${done.layer} while the twin runs.`,
    "ok",
  );
}

/** An HTTP card from the palette, wired to the selected step when there is one. */
function addCard(kind: "in" | "out", place: Point | undefined, format?: string): void {
  const from = state.selected && !isCard(state.selected) ? state.selected : undefined;
  const spec = from ? state.specs[from] : undefined;
  const id = looseId();
  editor.at.set(id, place ?? editor.centre());
  const wired = kind === "in" || (spec && spec.kind !== "shape") ? from : undefined;
  setLoose([...state.loose, format ? { id, kind, wired, format } : { id, kind, wired }]);
  if (wired) return tryPair(id, state.graph);
  select(id);
  status(
    kind === "in"
      ? "Wire the HTTP in's dot into where the flow starts: a Shape, and a request may bring the plot."
      : `Wire a step's dot into the ${outName(format)}: it will answer with ${OUT_CARDS.find((c) => c.format === format)?.what ?? "that step"}.`,
  );
}

/** The answer of a step at a URL at once: an HTTP in into its plot (or its source) and an HTTP out of it. */
export function answerAt(layer: string, format = formatFor(state.specs[layer])): void {
  const shapes = shapesOf(state.graph, layer);
  const e = pair(state.graph, shapes[0] ?? layer, layer, { format });
  if (typeof e === "string") return status(e, "bad");
  const i = state.graph.endpoints?.length ?? 0;
  change(setEndpoint(state.graph, i, e), `http:out:${i}`);
}

/** A wire dropped from `from` onto `to`, one of them an HTTP card. */
export function wire(from: string, to: string): void {
  const g = state.graph;
  const card = httpCards(g, state.loose).find((c) => c.id === (isCard(to) ? to : from));
  if (!card || (isCard(from) && isCard(to)) || (isCard(to) ? card.kind !== "out" : card.kind !== "in")) {
    return status("An HTTP in goes into the flow, and the flow goes into an HTTP out.", "bad");
  }
  if (card.kind === "out") {
    const spec = state.specs[from];
    if (!spec || spec.kind === "shape") return status(`${from} is a shape: it says where. Wire a step with values into the ${outName(card.format)}.`, "bad");
  }
  const i = card.endpoint;
  if (i !== undefined) {
    // A paired card rewired: still paired if the flow still goes from its HTTP in to its HTTP out.
    const e = g.endpoints![i];
    const done =
      card.kind === "in"
        ? pair(g, to, e.layer, { path: e.path, format: e.format, options: e.options })
        : pair(g, httpCards(g).find((c) => c.id === `http:in:${i}`)?.wired ?? from, from, {
            path: e.path,
            format: e.format,
            options: e.options,
          });
    if (typeof done !== "string") return change(setEndpoint(g, i, done), card.id);
    const [graph, [inCard, outCard]] = unpairAt(i);
    if (card.kind === "in") inCard.wired = to;
    else outCard.wired = from;
    setLoose([...state.loose, inCard, outCard]);
    return tryPair(card.kind === "in" ? inCard.id : outCard.id, graph);
  }
  setLoose(state.loose.map((c) => (c.id === card.id ? { ...c, wired: card.kind === "in" ? to : from } : c)));
  tryPair(card.id, g);
}

/** The node Ctrl+C took, as it was then; Ctrl+V adds a copy of it without its links. */
let copied: IrNode[] = [];
let copiedAt: Point | undefined;

const MOD = navigator.platform.startsWith("Mac") ? "⌘" : "Ctrl+";

/** The steps the keys act on: the ones picked together, else the one selected. */
function acted(): string[] {
  if (state.picked.length) return state.picked;
  return state.selected && node(state.graph, state.selected) ? [state.selected] : [];
}

/** Steps `ids` (the one selected when none are given) kept to paste. */
export function copy(ids: string | string[] = acted()): void {
  const want = new Set(typeof ids === "string" ? [ids] : ids);
  const nodes = state.graph.nodes.filter((m) => want.has(m.id));
  if (!nodes.length) return;
  copied = structuredClone(nodes);
  copiedAt = editor.at.get(nodes[0].id);
  const what = nodes.length > 1 ? `${nodes.length} steps` : nodes[0].id;
  status(`Copied ${what}. Paste with ${MOD}V.`);
}

/** The steps copied added again, a little down and right of where they were, and picked. */
export function paste(): void {
  if (!copied.length) return;
  const [graph, ids] = pasteNodes(state.graph, copied);
  const from = copiedAt ?? editor.centre();
  let shift = 30;
  while ([...editor.at.values()].some((p) => Math.abs(p.x - from.x - shift) < 10 && Math.abs(p.y - from.y - shift) < 10)) shift += 30;
  copied.forEach((c, i) => {
    const p = editor.at.get(c.id) ?? from;
    editor.at.set(ids[i], { x: p.x + shift, y: p.y + shift });
  });
  remember(editor.at);
  if (ids.length > 1) {
    change(graph, null);
    state.picked = ids;
    emit();
    status(`Pasted ${ids.length} steps, wired among them as they were. Connect them to use them.`, "ok");
  } else {
    change(graph, ids[0]);
    status(`Pasted ${ids[0]}, a copy of ${copied[0].id} without its inputs. Connect it to use it.`, "ok");
  }
}

/** The steps picked together removed in one change (one undo step). */
function removePicked(): void {
  let graph = state.graph;
  for (const id of state.picked) if (node(graph, id)) graph = removeNode(graph, id);
  state.picked = [];
  change(graph, null);
}

/** Every step on screen picked, to copy, delete or group them. */
function pickAll(): void {
  state.picked = shown().graph.nodes.map((n) => n.id);
  state.selected = undefined;
  state.edge = undefined;
  status(`${state.picked.length} steps picked.`);
  emit();
}

/**
 * Writes step `id` as a file for a machine or another program (`shp` and `kml` prescriptions with
 * their `options`: working width, heading, units, calibration) in the scenario shown, and
 * downloads it as `<id>.<ext>`.
 */
export async function download(id: string, format: string, options: Record<string, unknown>): Promise<void> {
  state.busy = true;
  status(`Writing ${id} as ${format}…`, "busy");
  emit();
  try {
    const opts = Object.keys(options).length ? options : undefined;
    const { files, report } = await api.output(toIr(state.graph), id, format, false, state.scenario, opts);
    state.report = { ...state.report, ...report };
    const ext = files[0].split(".").pop();
    const a = document.createElement("a");
    a.href = files[0];
    a.download = `${id}${state.scenario ? `-${state.scenario}` : ""}.${ext}`;
    a.click();
    state.error = undefined;
    status(`Downloaded ${a.download}.`, "ok");
  } catch (e) {
    refused(e, id);
  } finally {
    state.busy = false;
    emit();
  }
}

/**
 * Puts the steps of flow node `id` in the graph in its place, as ordinary nodes to see and change
 * (the engine splits it: the last step keeps the node's id, so what read it reads that step).
 */
export async function splitFlow(id: string): Promise<void> {
  const n = state.graph.nodes.find((m) => m.id === id);
  if (!n) return;
  try {
    const split = await api.split(toIr(state.graph), id);
    const nodes = split.nodes.map((s) => ({ ...state.graph.nodes.find((m) => m.id === s.id), ...s }));
    const steps = nodes.length - state.graph.nodes.length + 1;
    const graph = { ...state.graph, nodes };
    change(graph, id);
    editor.place(graph, true);
    remember(editor.at);
    editor.fit();
    status(`Split ${id} into its ${steps} steps: each is a node you can change. Undo puts it back.`, "ok");
  } catch (e) {
    refused(e, id);
  }
}

export function arrange(): void {
  editor.place(state.graph, true);
  remember(editor.at);
  editor.fit();
}

export function history(back: boolean): void {
  const [from, to] = back ? [undo, redo] : [redo, undo];
  const g = from.pop();
  if (!g) return;
  to.push(state.graph);
  // Undoing the opening of a group closes it: the graph before had it closed.
  while (back && state.inside.length && undo.length < state.inside.at(-1)!.depth) state.inside.pop();
  change(g, undefined, false);
}

// --- groups --------------------------------------------------------------------------------

/** Node `id` joins the nodes picked together (with the one selected, if any), or leaves them. */
export function pick(id: string): void {
  if (!state.picked.length && state.selected && state.selected !== id && node(state.graph, state.selected)) state.picked = [state.selected];
  state.picked = state.picked.includes(id) ? state.picked.filter((p) => p !== id) : [...state.picked, id];
  state.selected = undefined;
  state.edge = undefined;
  status(
    state.picked.length > 1
      ? `${state.picked.length} nodes picked: Group (${navigator.platform.startsWith("Mac") ? "⌘" : "Ctrl+"}G) puts them in one node.`
      : "Shift+click more nodes to put them in a group.",
  );
  emit();
}

/** The nodes picked put in one group, which takes the id of their result; double-click opens it. */
export async function groupPicked(title?: string): Promise<void> {
  const ids = state.picked;
  if (ids.length < 1) return;
  try {
    const graph = await api.group(toIr(state.graph), ids, title);
    const made = graph.nodes.find((n) => n.op === GROUP && ids.includes(n.id));
    state.picked = [];
    change(graph, made?.id ?? null);
    status(`Put ${ids.length} nodes in the group ${made?.id ?? ""}: double-click it to open it, Split puts them back.`, "ok");
  } catch (e) {
    refused(e);
    emit();
  }
}

/** Names group `id` `title` (its `steps.title`); an empty one leaves it to the engine's. */
export function retitleGroup(id: string, title: string): void {
  const to = title.trim();
  const write = (steps: Record<string, unknown>) => {
    if (to) steps.title = to;
    else delete steps.title;
  };
  // An open group keeps its steps aside until it closes: the name goes in with them.
  const level = state.inside.find((l) => l.id === id);
  if (level) {
    const node = level.inside.node as { steps?: Record<string, unknown> };
    node.steps = { ...node.steps };
    write(node.steps);
    level.title = to || id;
    state.dirty = true;
    status(`Renamed the group ${id}: ${level.title}.`, "ok");
    emit();
    return;
  }
  const n = state.graph.nodes.find((x) => x.id === id);
  if (!n || n.op !== GROUP) return;
  const steps = { ...n.steps };
  write(steps);
  const doc = state.ops.get(`group:${id}`);
  if (doc && to) state.ops.set(`group:${id}`, { ...doc, title: to });
  change({ ...state.graph, nodes: state.graph.nodes.map((x) => (x === n ? { ...x, steps } : x)) });
}

/** Opens group `id`: the canvas shows its steps, as nodes of the twin to run and change. */
export async function enterGroup(id: string): Promise<void> {
  const title = state.ops.get(`group:${id}`)?.title ?? id;
  const wasDirty = state.dirty;
  try {
    const { graph, inside } = await api.enter(toIr(state.graph), id);
    const names = (inside.names ?? {}) as Record<string, string>;
    const ids = Object.values(names);
    undo.push(state.graph);
    redo.length = 0;
    const level: Level = { id, title, inside, ids, depth: undo.length, outside: new Map() };
    state.inside.push(level);
    state.picked = [];
    const groupAt = editor.at.get(id);
    change(graph, null, false);
    // The steps where they were last time; otherwise laid out afresh, with what they read.
    const { graph: seen, ports } = shown();
    if (groupAt) level.outside.set(id, groupAt);
    for (const p of ports ?? []) {
      const at = editor.at.get(p);
      if (at) level.outside.set(p, at);
    }
    const known = Object.entries(names).every(([step, as]) => {
      const at = insideAt.get(`${id}/${step}`);
      if (at) editor.at.set(as, at);
      return at !== undefined;
    });
    for (const p of ports ?? []) {
      const at = insideAt.get(`${id}/<${p}`);
      if (at && known) editor.at.set(p, at);
    }
    if (!known) {
      const kept = new Map(editor.at);
      editor.place(seen, true);
      for (const [k, at] of kept) if (!seen.nodes.some((n) => n.id === k)) editor.at.set(k, at);
    }
    remember(editor.at);
    if (!wasDirty) markSaved();
    // Once the canvas draws what the group shows.
    editor.fitNext = true;
    status(`Inside ${title}: its ${ids.length} steps. Back (Esc) closes it again.`, "ok");
  } catch (e) {
    refused(e, id);
    emit();
  }
}

/** Closes the group open last: its steps, and the nodes added to it, go back in it. */
export async function leaveGroup(): Promise<void> {
  const top = state.inside.at(-1);
  if (!top) return;
  const wasDirty = state.dirty;
  try {
    const graph = await closeLevel(toIr(state.graph), top);
    // Each step's place inside, under its name in the group.
    const names = (top.inside.names ?? {}) as Record<string, string>;
    const stepOf = new Map(Object.entries(names).map(([step, as]) => [as, step]));
    for (const as of top.ids) {
      const at = editor.at.get(as);
      if (at) insideAt.set(`${top.id}/${stepOf.get(as) ?? as}`, at);
    }
    // What it reads from outside, where it was drawn inside.
    for (const p of shown().ports ?? []) {
      const at = editor.at.get(p);
      if (at) insideAt.set(`${top.id}/<${p}`, at);
    }
    state.inside.pop();
    for (const [k, at] of top.outside) editor.at.set(k, at);
    change(graph, top.id);
    remember(editor.at);
    if (!wasDirty) markSaved();
    // Once the canvas draws what the group shows.
    editor.fitNext = true;
    status(state.inside.length ? `Back in ${state.inside.at(-1)!.title}.` : "Back in the twin.", "ok");
  } catch (e) {
    refused(e, top.id);
    emit();
  }
}

function closeLevel(graph: Graph, level: Level): Promise<Graph> {
  const there = new Set(graph.nodes.map((n) => n.id));
  return api.leave(graph, level.inside, level.ids.filter((i) => there.has(i)));
}

/** The twin with every group open closed again: what is saved and sent. */
async function closed(): Promise<Graph> {
  let graph = toIr(state.graph);
  for (const level of [...state.inside].reverse()) graph = await closeLevel(graph, level);
  return graph;
}

/**
 * What the canvas shows: the twin, or inside a group its steps and, faded, the nodes outside it
 * that they read (its inputs and the settings wired into them).
 */
export function shown(): { graph: Graph; ports?: string[]; pins?: Record<string, string>; output?: string } {
  const top = state.inside.at(-1);
  if (!top) return { graph: state.graph };
  const steps = new Set(top.ids);
  const ports = new Set<string>();
  for (const n of state.graph.nodes) {
    if (!steps.has(n.id)) continue;
    for (const i of n.inputs ?? []) if (!steps.has(i)) ports.add(i);
    for (const v of Object.values(n.params ?? {})) {
      const from = (v as { from?: unknown } | null)?.from;
      if (typeof from === "string" && !steps.has(from)) ports.add(from);
    }
  }
  return {
    graph: { ...state.graph, nodes: state.graph.nodes.filter((n) => steps.has(n.id) || ports.has(n.id)) },
    ports: [...ports],
    pins: pinsOf(top),
    output: top.id,
  };
}

/** The group's inputs, by the node outside it each reads: the name each has inside the group. */
function pinsOf(level: Level): Record<string, string> {
  const node = level.inside.node as { inputs?: string[]; steps?: { inputs?: string[] } } | undefined;
  const names = node?.steps?.inputs ?? [];
  const pins: Record<string, string> = {};
  (node?.inputs ?? []).forEach((from, i) => {
    if (names[i] !== undefined) pins[from] = pins[from] ? `${pins[from]}, ${names[i]}` : names[i];
  });
  return pins;
}

// --- files ---------------------------------------------------------------------------------

export async function save(): Promise<boolean> {
  try {
    const graph = await closed();
    if (state.twinFile) {
      twinStamp = (await api.saveTwin(graph)).stamp;
      status("Saved, written canonically by the engine.", "ok");
    } else {
      const { text } = await api.dump(graph);
      const a = document.createElement("a");
      a.href = URL.createObjectURL(new Blob([text], { type: "application/yaml" }));
      a.download = "field.twin.yaml";
      a.click();
      URL.revokeObjectURL(a.href);
      status("Downloaded field.twin.yaml.", "ok");
    }
    markSaved();
    state.copyOf = undefined;
    emit();
    return true;
  } catch (e) {
    status(e instanceof ApiError ? `${e.error.code}: ${e.error.detail}` : String(e), "bad");
    return false;
  }
}

// The twin open is in the address (`?twin=ndvi`): the link opens it again, and a reload keeps it.
const TWIN_EXT = /\.twin\.ya?ml$/;
function showInUrl(file: string | undefined): void {
  const url = new URL(location.href);
  if (file) url.searchParams.set("twin", file.replace(TWIN_EXT, ""));
  else url.searchParams.delete("twin");
  if (url.href !== location.href) window.history.replaceState(null, "", url);
}

// The groups open are in the address too (`?group=sector/valves`, outermost first): the link,
// or a reload, opens the twin and goes into them again.
const askedGroups = (new URL(location.href).searchParams.get("group") ?? "").split("/").filter(Boolean);
function showGroupsInUrl(): void {
  // The map and compare pages show no groups (and are set up after this).
  if (new URLSearchParams(location.search).get("view")) return;
  const url = new URL(location.href);
  const path = state.inside.map((l) => l.id).join("/");
  if (path) url.searchParams.set("group", path);
  else url.searchParams.delete("group");
  if (url.href !== location.href) window.history.replaceState(window.history.state, "", url);
}

/** Goes into the groups the address named when the page was loaded, as far as they are there. */
async function enterAskedGroups(): Promise<void> {
  for (const id of askedGroups) {
    if (!state.graph.nodes.some((n) => n.id === id && n.op === GROUP)) {
      return status(`No group ${id} here: showing ${state.inside.at(-1)?.title ?? "the twin"}.`, "bad");
    }
    // The check that names the groups may not have come back yet: their titles, asked now.
    if (!state.ops.has(`group:${id}`)) describeGroups(await api.groups(toIr(state.graph)).catch(() => ({})));
    await enterGroup(id);
    if (state.inside.at(-1)?.id !== id) return;
  }
}

function open(graph: Graph, what: string, file?: string): void {
  state.file = file;
  showInUrl(state.twinFile ? file : undefined);
  const saved = remembered();
  editor.at.clear();
  for (const n of graph.nodes) if (saved[n.id]) editor.at.set(n.id, saved[n.id]);
  undo.length = 0;
  redo.length = 0;
  map?.clear();
  Object.assign(state, { scenario: undefined, report: undefined, ticked: undefined, debugLog: [], picked: [], inside: [] });
  setSideLoose([]);
  focusShapes = true;
  change(graph, null, false);
  markSaved();
  state.copyOf = undefined;
  editor.fit();
  status(`Opened ${what}.`);
}

/** A twin from this computer: the server cannot write it back, so Save downloads it. */
export async function openFile(file: File): Promise<void> {
  await openText(await file.text(), file.name);
}

/** A twin someone sent as text (a chat message, the clipboard), opened like a file from this computer. */
export async function openText(text: string, name: string): Promise<void> {
  try {
    const graph = await api.load(text);
    state.twinFile = false;
    open(graph, `${name} (Save downloads it)`, name);
  } catch (err) {
    status(err instanceof ApiError ? `${err.error.code}: ${err.error.detail}` : String(err), "bad");
  }
}

let twinPasted: (text: string) => void = (text) => void openText(text, "the twin from the clipboard");

/** What ⌘V does with a twin pasted (the top bar asks first when there are changes to lose). */
export function onTwinPasted(go: (text: string) => void): void {
  twinPasted = go;
}

/** The twin open as the engine writes it, to send to someone; undefined (said in the status bar) if it cannot. */
export async function twinText(): Promise<string | undefined> {
  try {
    return (await api.dump(await closed())).text;
  } catch (e) {
    status(e instanceof ApiError ? `${e.error.code}: ${e.error.detail}` : String(e), "bad");
    return undefined;
  }
}

/** The twin files in the server's folder, for Open. */
export async function listTwins(): Promise<void> {
  try {
    state.twins = await api.twins();
    emit();
  } catch {
    state.twins = undefined;
  }
}

/** Shows the server's folder of twins in the file manager (Finder, Explorer...). */
export async function revealTwins(): Promise<void> {
  try {
    await api.revealTwins();
  } catch (e) {
    status(e instanceof ApiError ? `${e.error.code}: ${e.error.detail}` : String(e), "bad");
  }
}

/** Opens `name` of the server's folder: from now on Save writes to it. */
export async function openTwin(name: string): Promise<void> {
  try {
    const { graph, stamp } = await api.openTwin(name);
    twinStamp = stamp;
    state.twinFile = true;
    if (state.twins) state.twins = { ...state.twins, current: name };
    open(graph, name, name);
  } catch (e) {
    status(e instanceof ApiError ? `${e.error.code}: ${e.error.detail}` : String(e), "bad");
  }
}

/** Renames `from` (default: the twin open) in the server's folder; the twin open follows its file. */
export async function renameTwin(to: string, from?: string): Promise<boolean> {
  try {
    const { name, ...twins } = await api.renameTwin(to, from);
    try {
      const kept = localStorage.getItem(positionsKey(from ?? state.twins?.current));
      if (kept) localStorage.setItem(positionsKey(name), kept);
    } catch {
      // Positions are only a convenience.
    }
    if (state.twinFile && (from ?? state.file) === state.file) {
      state.file = name;
      showInUrl(name);
    }
    state.twins = twins;
    status(`Renamed to ${name}.`, "ok");
    emit();
    return true;
  } catch (e) {
    status(e instanceof ApiError ? `${e.error.code}: ${e.error.detail}` : String(e), "bad");
    return false;
  }
}

/** A new, empty twin `name` in the server's folder: the first Save writes it. */
export async function newTwin(name: string): Promise<void> {
  try {
    state.twins = await api.newTwin(name);
    twinStamp = null;
    state.twinFile = true;
    open(emptyGraph(), `${state.twins.current} (Save writes it)`, state.twins.current);
  } catch (e) {
    status(e instanceof ApiError ? `${e.error.code}: ${e.error.detail}` : String(e), "bad");
  }
}

/** Example `name` as a new twin of the server's folder: unsaved, the first Save writes the copy. */
export async function openExample(name: string): Promise<void> {
  try {
    const { graph, ...twins } = await api.openExample(name);
    state.twins = twins;
    twinStamp = null;
    state.twinFile = true;
    open(graph, `the example ${name} (Save keeps your copy as ${twins.current})`, twins.current);
    // Not one of the folder's twins until saved: leaving it loses only the changes, the example stays.
    state.copyOf = name;
    emit();
  } catch (e) {
    status(e instanceof ApiError ? `${e.error.code}: ${e.error.detail}` : String(e), "bad");
  }
}

export function openEmpty(): void {
  open(emptyGraph(), "an empty twin");
}

// When the twin file last changed, as this page wrote or read it.
let twinStamp: number | null = null;
let twinWarned: number | null = null;

/** Reads the twin file again when another program (an assistant in the console) changed it: as one
 * more change, so Undo goes back, unless this page has changes of its own it would lose. */
async function followTwin(): Promise<void> {
  if (!state.twinFile) return;
  let stamp: number | null;
  try {
    stamp = (await api.twinStamp()).stamp;
  } catch {
    return;
  }
  if (stamp === null || stamp === twinStamp) return;
  if (state.dirty && state.graph.nodes.length) {
    if (twinWarned !== stamp) status("The twin file changed on disk: Save keeps your version, reload the page to take its.", "bad");
    twinWarned = stamp;
    return;
  }
  try {
    const graph = await api.twin();
    twinStamp = stamp;
    change(graph);
    markSaved();
    emit();
    status("The twin file changed on disk: read again (Undo goes back).", "ok");
  } catch (e) {
    // Half written, or not a twin yet: the next look tries again, and says why.
    if (twinWarned !== stamp) status(e instanceof ApiError ? `The twin file: ${e.error.code}: ${e.error.detail}` : String(e), "bad");
    twinWarned = stamp;
  }
}

// --- draft ---------------------------------------------------------------------------------

// What this page shows, sent to the server a moment after it changes, so the assistant in the
// console reads the work as it is (`agrotwin draft`), not only as it was last saved.
let draftSent = "";
let draftTimer: ReturnType<typeof setTimeout> | undefined;

function sendDraft(): void {
  const draft = { graph: toIr(state.graph), file: state.file, dirty: state.dirty, selected: state.selected };
  const text = JSON.stringify(draft);
  if (text === draftSent) return;
  draftSent = text;
  // An older server without the route, or one restarting: the next change tries again.
  api.putDraft(draft).catch(() => (draftSent = ""));
}

function followDraft(): void {
  clearTimeout(draftTimer);
  draftTimer = setTimeout(sendDraft, 600);
}

// --- the map in a tab of its own -----------------------------------------------------------

// `?view=map` is a page with only the map, for a second screen: it shows what the map of the
// editor's page shows (the same step, output, time and scenario), told over a channel of the
// browser. The editor's page says what it shows a moment after it changes, and again when a map
// page opens; the map page computes from the engine's cache what it has not got yet.

/** Whether this page is only the map, following the editor's page. */
export const mapOnly = new URLSearchParams(location.search).get("view") === "map";
/** Whether this page is the comparison of pinned layers (`compare.ts`): no twin is open in it. */
export const comparing = new URLSearchParams(location.search).get("view") === "compare";
const mapChannel = typeof BroadcastChannel === "undefined" ? undefined : new BroadcastChannel("agrotwin.map");

interface MapView {
  graph: Graph;
  file?: string;
  selected?: string;
  showing?: string;
  scenario?: string;
  at?: string;
  outputOnShow: Record<string, string>;
  palettes: Record<string, string>;
}

/** The address of the map page of the twin open. */
export function mapTabUrl(): string {
  const url = new URL(location.href);
  for (const k of [...url.searchParams.keys()]) if (k !== "twin") url.searchParams.delete(k);
  url.searchParams.set("view", "map");
  return url.href;
}

let mapSent = "";
let mapTimer: ReturnType<typeof setTimeout> | undefined;

function sendMapView(): void {
  const view: MapView = {
    graph: state.graph,
    file: state.file,
    selected: state.selected,
    showing: map?.showing(),
    scenario: state.scenario,
    at: state.at,
    outputOnShow: state.outputOnShow,
    palettes: state.palettes,
  };
  const text = JSON.stringify(view);
  if (text === mapSent) return;
  mapSent = text;
  mapChannel?.postMessage(JSON.parse(text));
}

function followMapTab(): void {
  if (mapOnly || !mapChannel) return;
  clearTimeout(mapTimer);
  mapTimer = setTimeout(sendMapView, 150);
}

let followedIr = "";
let latestView: MapView | undefined;
let following = Promise.resolve();

/** The map page shows what the editor's page said its map shows. */
async function followEditor(view: MapView): Promise<void> {
  if (view !== latestView) return;
  Object.assign(state, { file: view.file, scenario: view.scenario, outputOnShow: view.outputOnShow, palettes: view.palettes });
  const ir = JSON.stringify(view.graph);
  if (ir !== followedIr) {
    if (!followedIr) focusShapes = true;
    followedIr = ir;
    state.graph = view.graph;
    markSaved();
    await check();
    if (view !== latestView) return;
  }
  state.selected = view.selected;
  void map?.fields(state.graph, state.specs, view.selected);
  const want = view.showing;
  if (!want) map?.clear();
  else if (want !== map?.showing() || !fresh(want)) {
    try {
      const r = fresh(want) ?? (await compute(want));
      if (view === latestView && r.raster) await showOnMap(want, r.raster);
    } catch (e) {
      refused(e, want);
    }
  }
  if (view.at) setTime(view.at);
  emit();
}

if (mapChannel) {
  mapChannel.onmessage = (e: MessageEvent<MapView | { hello: true }>) => {
    if ("hello" in e.data) {
      // A map page opened: it is told at once what the map shows.
      if (mapOnly) return;
      mapSent = "";
      return sendMapView();
    }
    if (!mapOnly) return;
    const view = e.data;
    latestView = view;
    following = following.then(() => followEditor(view));
  };
}

// --- keys ----------------------------------------------------------------------------------

document.addEventListener("keydown", (e) => {
  // The map and compare pages show no groups (and are set up after this).
  if (new URLSearchParams(location.search).get("view")) return;
  const typing = (e.target as HTMLElement).closest("input, textarea, select, [contenteditable]");
  const mod = e.metaKey || e.ctrlKey;
  if (mod && e.key.toLowerCase() === "s") {
    e.preventDefault();
    void save();
  } else if (typing || state.drawing) {
    return;
  } else if (mod && (e.key.toLowerCase() === "z" || e.key.toLowerCase() === "y")) {
    // ⌘Z back, ⇧⌘Z or Ctrl+Y forward.
    e.preventDefault();
    history(e.key.toLowerCase() === "z" && !e.shiftKey);
  } else if (mod && e.key.toLowerCase() === "g" && state.picked.length) {
    e.preventDefault();
    void groupPicked();
  } else if (mod && e.key.toLowerCase() === "a") {
    e.preventDefault();
    pickAll();
  } else if (mod && "cxd".includes(e.key.toLowerCase()) && acted().length && !state.edge) {
    if (window.getSelection()?.toString()) return;
    e.preventDefault();
    const ids = [...acted()];
    copy(ids);
    // The system clipboard follows, so ⌘V pastes these steps and not a twin copied before.
    if (e.key.toLowerCase() !== "d") navigator.clipboard?.writeText(JSON.stringify(copied, null, 2)).catch(() => {});
    if (e.key.toLowerCase() === "d") paste();
    else if (e.key.toLowerCase() === "x") {
      if (state.picked.length) removePicked();
      else remove(ids[0]);
      status(`Cut ${ids.length > 1 ? `${ids.length} steps` : ids[0]}. Paste with ${MOD}V.`);
    }
  } else if (e.key === "Delete" || e.key === "Backspace") {
    e.preventDefault();
    if (state.edge?.startsWith("side|")) {
      const [, id, port, from] = state.edge.split("|");
      const done = unwireSide(state.graph, state.sideLoose, id, Number(port), from);
      setSideLoose(done.loose);
      change(done.graph, done.id);
    } else if (state.edge) {
      const [to, slot] = state.edge.split(":");
      change(disconnect(state.graph, to, Number(slot)));
    } else if (state.picked.length) removePicked();
    else if (state.selected) remove(state.selected);
  } else if (e.key === "Escape") {
    if (state.picked.length || state.selected) select(undefined);
    else if (state.inside.length) void leaveGroup();
  }
});
// ⌘V: a twin copied as text (Share ▸ Copy as text, a chat message) opens; anything else pastes
// the steps copied here.
document.addEventListener("paste", (e) => {
  // The map and compare pages show no groups (and are set up after this).
  if (new URLSearchParams(location.search).get("view")) return;
  const typing = (e.target as HTMLElement).closest("input, textarea, select, [contenteditable]");
  if (typing || state.drawing) return;
  const text = e.clipboardData?.getData("text/plain") ?? "";
  if (isTwinText(text)) {
    e.preventDefault();
    twinPasted(twinFromText(text));
  } else if (copied.length) {
    e.preventDefault();
    paste();
  }
});
window.addEventListener("beforeunload", (e) => {
  if (state.dirty && state.graph.nodes.length) e.preventDefault();
});

// --- start ---------------------------------------------------------------------------------

export async function start(): Promise<void> {
  try {
    const doc = await api.describe();
    state.describe = doc;
    state.ops = new Map(doc.ops.map((o) => [o.op, o]));
    state.doc = doc.triggers;
    emit();
  } catch (e) {
    return status(e instanceof ApiError ? `${e.error.detail}: ${e.error.fix[0]}` : String(e), "bad");
  }
  if (mapOnly) {
    status("Showing what the map of the editor's page shows.");
    mapChannel?.postMessage({ hello: true });
    return;
  }
  subscribe(followMapTab);
  // Stars are a convenience: an older server without them leaves the palette as it is.
  api
    .favourites()
    .then(({ ops }) => {
      state.favourites = ops;
      emit();
    })
    .catch(() => undefined);
  try {
    twinStamp = (await api.twinStamp()).stamp;
    const graph = await api.twin();
    state.twinFile = true;
    await listTwins();
    // A link to another twin of the folder (`?twin=ndvi`) opens that one.
    const asked = new URL(location.href).searchParams.get("twin")?.trim();
    const same = (f: string) => !!asked && f.replace(TWIN_EXT, "") === asked.replace(TWIN_EXT, "");
    // The server lists its current twin even before the first Save writes it.
    const written = (f: string) => f !== state.twins?.current || twinStamp !== null;
    const file = state.twins?.files.find((f) => same(f) && written(f));
    // An example opened and not saved yet is in no folder: the link opens the example again.
    const example = !file ? state.twins?.examples?.find((e) => same(e.name))?.name : undefined;
    if (file && file !== state.twins?.current) await openTwin(file);
    else if (example) await openExample(example);
    else open(graph, state.twins?.current ?? "the twin file of the server", state.twins?.current);
    if (asked && !file && !example && !same(state.twins?.current ?? "")) status(`No twin ${asked} in ${state.twins?.folder ?? "the server's folder"}: opened ${state.twins?.current}.`, "bad");
    else await enterAskedGroups();
    setInterval(() => void followTwin(), 1500);
    subscribe(followDraft);
    sendDraft();
  } catch (e) {
    if (!(e instanceof ApiError && e.status === 404)) throw e;
    status("No twin file: start with `agrotwin serve field.twin.yaml` to save to one, or Download.");
  }
}
