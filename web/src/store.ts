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
  type EngineError,
  type OpDoc,
  type Report,
  type Spec,
  type Ticked,
  type TriggerDoc,
  type TwinFiles,
} from "./api";
import { Editor, GAP_X, type Point, type Step } from "./editor";
import { unitsWords } from "./explain";
import { show } from "./params";
import {
  addNode,
  cardEndpoint,
  disconnect,
  emptyGraph,
  formatFor,
  httpCards,
  isCard,
  pair,
  unpair,
  upstreamOf,
  setEndpoint,
  shapesOf,
  type Loose,
  newId,
  node,
  nodeAt,
  pasteNode,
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
import { addAfter, givesShapeOut, nextOps, starting } from "./next";
import { decode, paintAll, rangeText, scaleOf, type Raster } from "./raster";
import { defaultPalette, spanOf, stopsOf } from "./colors";
import { readGeoJson } from "./shapes";
import { nearest, ofRaster, ofZones, paths, type Series } from "./series";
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
  /** What each node computed last, and the nodes being computed now. */
  results: {} as Record<string, Result>,
  computing: new Set<string>(),
  /** The palette each node's map is drawn with, when the user picked one (`colors.ts`). */
  palettes: rememberedPalettes(),
  /** The ops starred in the palette, names without version (`~/agrotwin/favourites.yaml`). */
  favourites: [] as string[],
  /** A setting dropped on a node with several params it fits: which one it goes into is asked. */
  pick: undefined as { from: string; to: string; params: string[] } | undefined,
  /** The day chosen on the map or the chart (ISO 8601): both show the time nearest to it. */
  at: undefined as string | undefined,
};
export type State = typeof state;

// --- subscription --------------------------------------------------------------------------

let version = 0;
const listeners = new Set<() => void>();

function emit(): void {
  version++;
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

const PALETTES_KEY = "agrotwin.palettes";
function rememberedPalettes(): Record<string, string> {
  try {
    return JSON.parse(localStorage.getItem(PALETTES_KEY) ?? "{}");
  } catch {
    return {};
  }
}

/** The palette node `id` is drawn with: the one picked, else the one for what it measures. */
export function paletteOf(id: string): string {
  return state.palettes[id] ?? defaultPalette(state.specs[id]);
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
  const marks = state.results[id]?.marks || opOf(id) === "core/peaks@1";
  return map?.show(id, raster, state.specs[id], stopsOf(paletteOf(id)), spanOf(paletteOf(id)), marks);
}

/** The op of node `id`, or of a step inside a flow node (`<node>__<step>`). */
function opOf(id: string): string | undefined {
  const n = state.graph.nodes.find((n) => n.id === id);
  if (n) return n.op;
  const [flow, step] = id.split("__");
  const f = state.graph.nodes.find((n) => n.id === flow);
  return step ? state.ops.get(f?.op ?? "")?.steps?.find((s) => s.id === step)?.op : undefined;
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
    op === "core/aggregate@1" && (!params || ["sum", "count"].includes(String(params.stat ?? "")));
  if (sums(n.op, n.params)) return grid(n.inputs?.[0]) ? n.inputs![0] : undefined;
  const steps = state.ops.get(n.op)?.steps;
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
    return status(`${to} has no param a ${kind === "choice" ? "word" : kind} can go into.`, "bad");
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
  state.selected = id;
  state.edge = edge;
  void map?.fields(state.graph, state.specs, id);
  // A step that has been computed shows on the map as soon as it is picked.
  if (id && id !== was) {
    const r = fresh(id);
    if (r?.raster) void showOnMap(id, r.raster);
  }
  emit();
}

/** The node's result, if it was computed for the graph as it is now. */
export function fresh(id: string): Result | undefined {
  const r = state.results[id];
  return r && r.sig === signature(state.graph, id, state.scenario) ? r : undefined;
}

/** What each node's card shows under its name. */
export function steps(): Record<string, Step> {
  const out: Record<string, Step> = {};
  for (const n of state.graph.nodes) {
    const id = n.id;
    const spec = state.specs[id];
    const r = state.results[id];
    const ok = fresh(id);
    const undrawn = n.op === "core/shape@1" && n.params?.geometry === undefined;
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
    else if (r?.value !== undefined) out[id] = ok ? { kind: "value", text: r.value, ...spark(r) } : { kind: "none" };
    else if (r?.thumb) out[id] = { kind: "image", href: r.thumb, range: r.range ?? "", stale: !ok, ...spark(r) };
    else out[id] = { kind: "none" };
  }
  return out;
}

/** The line a node's box draws of its values through time, and where the chosen day is on it. */
function spark(r: Result): { spark?: { lines: string[]; at?: number } } {
  const s = r.series;
  if (!s) return {};
  const k = nearest(s.times, state.at);
  return { spark: { lines: paths(s, 1000, 100), at: k === undefined ? undefined : k / Math.max(1, s.times.length - 1) } };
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

/** A thumbnail of the last time of a raster, as a data URL, and its range in words. */
function thumbnail(raster: Raster, id: string): { thumb?: string; range: string } {
  const units = state.specs[id]?.units;
  const scale = scaleOf(raster.steps, stopsOf(paletteOf(id)), spanOf(paletteOf(id)));
  const range = rangeText(scale, units && units !== "1" ? (unitsWords(units) ?? "") : "");
  if (scale.kind === "empty" || !raster.width || !raster.height) return { range };
  const canvas = document.createElement("canvas");
  canvas.width = raster.width;
  canvas.height = raster.height;
  const ctx = canvas.getContext("2d");
  if (!ctx) return { range };
  ctx.putImageData(new ImageData(paintAll(raster, raster.steps.length - 1, scale), raster.width, raster.height), 0, 0);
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
  const sig = signature(state.graph, id, state.scenario);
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
    const answer = await api.view(toIr(state.graph), id, state.scenario);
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
      state.results = { ...state.results, [id]: { sig: signature(state.graph, id, state.scenario), why } };
      emit();
    }
  }
}

// The twin as last opened or saved: it has changes (`dirty`) only while it differs from this, so
// an edit undone, or a field left with the value it had, asks nothing when leaving.
let savedIr = "";
// An example opened as a twin of the folder and not saved yet: Tick saves it first.
let unsavedCopy = false;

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
    const { specs, triggers, endpoints } = await api.add(sent);
    if (ticket !== checking) return;
    Object.assign(state, { specs, canonical: triggers, served: endpoints ?? [], error: undefined, failed: undefined });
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
    if (ticket !== checking) return;
    Object.assign(state, { specs, canonical: [], served: [], error, failed });
    status(`${error.code}${failed ? ` in ${failed}` : ""}: ${error.detail}`, "bad");
  }
  // The map may still be loading; a later check (another change meanwhile) draws over this one.
  await showFields();
}

function refused(e: unknown, id?: string): void {
  if (e instanceof ApiError) {
    state.error = e.error;
    state.failed = nodeAt(toIr(state.graph), e.error.where) ?? (e.error.where || !id ? undefined : id);
    status(`${e.error.code}: ${e.error.detail}`, "bad");
  } else status(String(e), "bad");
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

/** A node of `op` after `from`, already reading it, placed to its right. */
export function addNext(from: string, op: OpDoc, place?: Point, params?: Record<string, unknown>): string | undefined {
  const shape = givesShapeOut(state.ops.get(state.graph.nodes.find((n) => n.id === from)?.op ?? ""), state.specs[from]);
  const done = addAfter(state.graph, from, op, shape, { ...starting(op, new Date()), ...params });
  if (typeof done === "string") {
    status(done, "bad");
    return undefined;
  }
  const [graph, id] = done;
  const at = editor.at.get(from) ?? { x: 0, y: 0 };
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
  if ((state.dirty || unsavedCopy) && !(await save())) return;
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

const DRAW_HELP = "Click the corners on the map: from the third one it is the shape. Enter or a double click ends it, Escape drops it.";

async function drawn(id?: string, onShape?: (p: unknown) => void): Promise<unknown> {
  if (!map) return undefined;
  Object.assign(state, { drawing: true, drawingFor: id });
  status(DRAW_HELP, "busy");
  const polygon = await map.draw(onShape);
  Object.assign(state, { drawing: false, drawingFor: undefined });
  emit();
  return polygon;
}

/**
 * A polygon drawn on the map into a node's field. It is there from the third corner on, and
 * each corner after that updates it; Escape puts back what was there before (one undo step).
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
  if (op === HTTP_IN || op === HTTP_OUT) return addCard(op === HTTP_IN ? "in" : "out", place);
  if (op in SIDES) return addSide(op as SideOp, place);
  const doc = state.ops.get(op);
  if (op === "core/shape@1") {
    let [graph, id] = addNode(state.graph, op, {});
    // The first field is called `field`.
    if (id === "shape" && !graph.nodes.some((n) => n.id === "field")) {
      const named = rename(graph, id, "field");
      if (typeof named !== "string") [graph, id] = [named, "field"];
    }
    editor.at.set(id, place ?? editor.centre());
    change(graph, id);
    return drawField(id, "geometry");
  }
  // Added after what it can read: the selected node, else the only shape there is.
  if (doc) {
    const shapeOf = (id: string) => givesShapeOut(state.ops.get(state.graph.nodes.find((n) => n.id === id)?.op ?? ""), state.specs[id]);
    const shapes = state.graph.nodes.filter((n) => shapeOf(n.id)).map((n) => n.id);
    const fits = (id: string | undefined) => id !== undefined && nextOps([doc], shapeOf(id)).length > 0;
    const from = [state.selected, shapes.length === 1 ? shapes[0] : undefined].find(fits);
    if (from) {
      addNext(from, doc, place);
      return;
    }
  }
  const [graph, id] = addNode(state.graph, op, doc ? starting(doc, new Date()) : {});
  editor.at.set(id, place ?? editor.centre());
  change(graph, id);
}

/**
 * Adds a shared model by its link (`https://huggingface.co/owner/repo` or `hf://owner/repo`): the
 * server fetches its card and weights, pins the commit and keeps it for every twin; it then shows
 * in the palette's Models and a node of it lands on the canvas. Saving pins it in the twin's `uses:`.
 */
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
export async function importRaster(file: File, client?: Point): Promise<void> {
  const place = client ? editor.dropAt(client) : undefined;
  // A base no node id starts with, so the band nodes (`<id>_red`…) and their files are new too.
  const stem = file.name.replace(/\.[^.]*$/, "");
  let id = newId(state.graph, `raster/${stem}`);
  for (let i = 2; state.graph.nodes.some((n) => n.id.startsWith(`${id}_`)); i++) id = newId(state.graph, `raster/${stem}_${i}`);
  status(`Reading ${file.name}…`, "busy");
  try {
    const data = base64(new Uint8Array(await file.arrayBuffer()));
    const { params, nodes } = await api.importRaster(id, file.name, data);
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
    status(`Imported ${file.name} as ${what}. Set the units if they have any.`, "ok");
  } catch (e) {
    status(`${file.name}: ${e instanceof ApiError ? `${e.error.detail} (${e.error.fix.join("; ")})` : String(e)}`, "bad");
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
export const HTTP_OUT = "http:card:out";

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
  status(`GET /${done.path} answers with ${done.layer} while the twin runs.`, "ok");
}

/** An HTTP card from the palette, wired to the selected step when there is one. */
function addCard(kind: "in" | "out", place: Point | undefined): void {
  const from = state.selected && !isCard(state.selected) ? state.selected : undefined;
  const spec = from ? state.specs[from] : undefined;
  const id = looseId();
  editor.at.set(id, place ?? editor.centre());
  const wired = kind === "in" || (spec && spec.kind !== "shape") ? from : undefined;
  setLoose([...state.loose, { id, kind, wired }]);
  if (wired) return tryPair(id, state.graph);
  select(id);
  status(kind === "in" ? "Wire the HTTP in's dot into where the flow starts: a Shape, and a request may bring the plot." : "Wire a step's dot into the HTTP out: it will answer with that step.");
}

/** The answer of a step at a URL at once: an HTTP in into its plot (or its source) and an HTTP out of it. */
export function answerAt(layer: string): void {
  const shapes = shapesOf(state.graph, layer);
  const e = pair(state.graph, shapes[0] ?? layer, layer, { format: formatFor(state.specs[layer]) });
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
    if (!spec || spec.kind === "shape") return status(`${from} is a shape: it says where. Wire a step with values into the HTTP out.`, "bad");
  }
  const i = card.endpoint;
  if (i !== undefined) {
    // A paired card rewired: still paired if the flow still goes from its HTTP in to its HTTP out.
    const e = g.endpoints![i];
    const done =
      card.kind === "in"
        ? pair(g, to, e.layer, { path: e.path, format: e.format, options: e.options })
        : pair(g, httpCards(g).find((c) => c.id === `http:in:${i}`)?.wired ?? from, from, { path: e.path, format: formatFor(state.specs[from]) });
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
let copied: IrNode | undefined;
let copiedAt: Point | undefined;

export function copy(id: string): void {
  const n = state.graph.nodes.find((m) => m.id === id);
  if (!n) return;
  copied = structuredClone(n);
  copiedAt = editor.at.get(id);
  status(`Copied ${id}. Paste it with ${navigator.platform.startsWith("Mac") ? "⌘" : "Ctrl+"}V.`);
}

export function paste(): void {
  if (!copied) return;
  const [graph, id] = pasteNode(state.graph, copied);
  const from = copiedAt ?? editor.centre();
  let at = { x: from.x + 30, y: from.y + 30 };
  while ([...editor.at.values()].some((p) => Math.abs(p.x - at.x) < 10 && Math.abs(p.y - at.y) < 10)) at = { x: at.x + 30, y: at.y + 30 };
  editor.at.set(id, at);
  remember(editor.at);
  change(graph, id);
  status(`Pasted ${id}, a copy of ${copied.id} without its inputs. Connect it to use it.`, "ok");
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
  change(g, undefined, false);
}

// --- files ---------------------------------------------------------------------------------

export async function save(): Promise<boolean> {
  try {
    if (state.twinFile) {
      twinStamp = (await api.saveTwin(toIr(state.graph))).stamp;
      status("Saved, written canonically by the engine.", "ok");
    } else {
      const { text } = await api.dump(toIr(state.graph));
      const a = document.createElement("a");
      a.href = URL.createObjectURL(new Blob([text], { type: "application/yaml" }));
      a.download = "field.twin.yaml";
      a.click();
      URL.revokeObjectURL(a.href);
      status("Downloaded field.twin.yaml.", "ok");
    }
    markSaved();
    unsavedCopy = false;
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

function open(graph: Graph, what: string, file?: string): void {
  state.file = file;
  showInUrl(state.twinFile ? file : undefined);
  const saved = remembered();
  editor.at.clear();
  for (const n of graph.nodes) if (saved[n.id]) editor.at.set(n.id, saved[n.id]);
  undo.length = 0;
  redo.length = 0;
  map?.clear();
  Object.assign(state, { scenario: undefined, report: undefined, ticked: undefined, debugLog: [] });
  setSideLoose([]);
  focusShapes = true;
  change(graph, null, false);
  markSaved();
  unsavedCopy = false;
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

/** The twin open as the engine writes it, to send to someone; undefined (said in the status bar) if it cannot. */
export async function twinText(): Promise<string | undefined> {
  try {
    return (await api.dump(toIr(state.graph))).text;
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
    // Not in the folder until saved, but leaving it untouched loses nothing: the dropdown opens it again.
    unsavedCopy = true;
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

// --- keys ----------------------------------------------------------------------------------

document.addEventListener("keydown", (e) => {
  const typing = (e.target as HTMLElement).closest("input, textarea, select, [contenteditable]");
  const mod = e.metaKey || e.ctrlKey;
  if (mod && e.key.toLowerCase() === "s") {
    e.preventDefault();
    void save();
  } else if (typing || state.drawing) {
    return;
  } else if (mod && e.key.toLowerCase() === "z") {
    e.preventDefault();
    history(!e.shiftKey);
  } else if (mod && e.key.toLowerCase() === "c" && state.selected && !state.edge) {
    if (window.getSelection()?.toString()) return;
    e.preventDefault();
    copy(state.selected);
  } else if (mod && e.key.toLowerCase() === "v" && copied) {
    e.preventDefault();
    paste();
  } else if (e.key === "Delete" || e.key === "Backspace") {
    if (state.edge?.startsWith("side|")) {
      const [, id, port, from] = state.edge.split("|");
      const done = unwireSide(state.graph, state.sideLoose, id, Number(port), from);
      setSideLoose(done.loose);
      change(done.graph, done.id);
    } else if (state.edge) {
      const [to, slot] = state.edge.split(":");
      change(disconnect(state.graph, to, Number(slot)));
    } else if (state.selected) remove(state.selected);
  } else if (e.key === "Escape") select(undefined);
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
    setInterval(() => void followTwin(), 1500);
    subscribe(followDraft);
    sendDraft();
  } catch (e) {
    if (!(e instanceof ApiError && e.status === 404)) throw e;
    status("No twin file: start with `agrotwin serve field.twin.yaml` to save to one, or Download.");
  }
}
