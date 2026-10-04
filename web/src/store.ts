// What the editor holds and does, without any UI: the graph, the engine's answers about it, and
// the actions (check, run, tick, open, save). Every change is sent to `graph.add`, so ports,
// specs and errors are always the engine's. React reads it through `useStore`.

import { useSyncExternalStore } from "react";
import {
  api,
  ApiError,
  type Describe,
  type EngineError,
  type OpDoc,
  type Report,
  type Spec,
  type Ticked,
  type TriggerDoc,
} from "./api";
import { Editor } from "./editor";
import { addNode, disconnect, emptyGraph, nodeAt, removeNode, setParam, toIr, type Graph, type Trigger } from "./graph";
import type { ResultMap } from "./map";
import { decode } from "./raster";
import { readGeoJson } from "./shapes";

export type StatusKind = "" | "ok" | "bad" | "busy";

export const state = {
  graph: emptyGraph(),
  specs: {} as Record<string, Spec>,
  ops: new Map<string, OpDoc>(),
  describe: undefined as Describe | undefined,
  selected: undefined as string | undefined,
  edge: undefined as string | undefined,
  error: undefined as EngineError | undefined,
  failed: undefined as string | undefined,
  busy: false,
  twinFile: false,
  dirty: false,
  /** The scenario on show: runs and the canvas are of it. */
  scenario: undefined as string | undefined,
  /** What the last run or tick computed and read from the cache, by node. */
  report: undefined as Report | undefined,
  canonical: [] as Trigger[],
  doc: undefined as TriggerDoc | undefined,
  ticked: undefined as Ticked | undefined,
  status: { text: "Starting…", kind: "" as StatusKind },
  /** Whether a polygon is being drawn on the map. */
  drawing: false,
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

const POSITIONS = "agrotwin.positions";
function remembered(): Record<string, { x: number; y: number }> {
  try {
    return JSON.parse(localStorage.getItem(POSITIONS) ?? "{}");
  } catch {
    return {};
  }
}
function remember(at: Map<string, { x: number; y: number }>): void {
  try {
    localStorage.setItem(POSITIONS, JSON.stringify({ ...remembered(), ...Object.fromEntries(at) }));
  } catch {
    // Private windows and blocked storage: positions are only a convenience.
  }
}

// --- the canvas and the map ----------------------------------------------------------------

export const editor = new Editor(
  {
    change: (g) => change(g),
    select: (id, edge) => select(id, edge),
    refuse: (reason) => status(reason, "bad"),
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

export function select(id: string | undefined, edge?: string): void {
  state.selected = id;
  state.edge = edge;
  void map?.fields(state.graph, state.specs, id);
  emit();
}

/** A new graph: kept for undo, checked by the engine, drawn. `select: null` clears the selection. */
export function change(graph: Graph, select?: string | null, record = true): void {
  if (record) {
    undo.push(state.graph);
    redo.length = 0;
  }
  state.graph = graph;
  state.dirty = true;
  if (state.scenario && !graph.scenarios?.[state.scenario]) state.scenario = undefined;
  if (select !== undefined) state.selected = select ?? undefined;
  if (state.selected && !graph.nodes.some((n) => n.id === state.selected)) state.selected = undefined;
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
    const { specs, triggers } = await api.add(sent);
    if (ticket !== checking) return;
    Object.assign(state, { specs, canonical: triggers, error: undefined, failed: undefined });
    status(`${sent.nodes.length} node${sent.nodes.length === 1 ? "" : "s"}, all checked by the engine`, "ok");
  } catch (e) {
    if (ticket !== checking) return;
    const error = e instanceof ApiError ? e.error : { code: "Error", where: null, detail: String(e), fix: ["reload the page"] };
    const failed = nodeAt(sent, error.where);
    // The nodes the engine did not refuse keep their specs: those before the node it refused, or
    // all of them when it refused a trigger or a scenario.
    let specs: Record<string, Spec> = {};
    const nodes = sent.nodes.slice(0, failed ? sent.nodes.findIndex((n) => n.id === failed) : error.where?.startsWith("/nodes") ? 0 : undefined);
    const bare: Graph = { ...sent, nodes };
    delete bare.triggers;
    delete bare.scenarios;
    if (nodes.length) specs = await api.add(bare).then((a) => a.specs, () => ({}));
    if (ticket !== checking) return;
    Object.assign(state, { specs, canonical: [], error, failed });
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
  if (state.specs[id]?.kind === "shape") {
    map?.focus(id);
    return status(`${id} is a shape: it says where, and has no values. Connect it to a square dot to use it.`, "ok");
  }
  state.busy = true;
  const of = state.scenario ? ` in scenario ${state.scenario}` : "";
  status(`Running ${id}${of}…`, "busy");
  const started = performance.now();
  try {
    const answer = await api.view(toIr(state.graph), id, state.scenario);
    const raster = decode(answer);
    state.report = answer.report;
    await map?.show(id, raster, state.specs[id]);
    const r = Object.values(answer.report).reduce((a, b) => ({ computed: a.computed + b.computed, cached: a.cached + b.cached }), {
      computed: 0,
      cached: 0,
    });
    const secs = ((performance.now() - started) / 1000).toFixed(1);
    status(
      `${id}${of}: ${raster.width}×${raster.height} pixels, ${raster.steps.length} time${raster.steps.length === 1 ? "" : "s"} in ${secs} s (${r.computed} steps computed, ${r.cached} from the cache)`,
      "ok",
    );
  } catch (e) {
    refused(e, id);
  } finally {
    state.busy = false;
    emit();
  }
}

export function showScenario(name: string | undefined): void {
  state.scenario = name;
  state.report = undefined;
  map?.clear();
  status(name ? `Scenario ${name}: select a layer to replace it, Run on map to see it.` : "The twin as it is (no scenario).");
}

/** Saves the twin, then ticks what the saved file says: the server takes no triggers from a request. */
export async function tick(): Promise<void> {
  if (state.dirty && !(await save())) return;
  state.busy = true;
  status("Ticking the saved twin…", "busy");
  try {
    const t = await api.tick();
    Object.assign(state, { ticked: t, report: t.report });
    const what = t.fired.map((f) => `${f.layer} → ${f.path}`).join(", ");
    status(t.fired.length ? `Tick: wrote ${what}` : "Tick: nothing was due.", "ok");
  } catch (e) {
    refused(e);
  } finally {
    state.busy = false;
    emit();
  }
}

const DRAW_HELP = "Click the corners on the map; Enter or a double click ends it, Escape drops it.";

async function drawn(): Promise<unknown> {
  if (!map) return undefined;
  state.drawing = true;
  status(DRAW_HELP, "busy");
  const polygon = await map.draw();
  state.drawing = false;
  emit();
  return polygon;
}

export async function drawField(id: string, param: string): Promise<void> {
  const polygon = await drawn();
  if (!polygon) return status("Nothing drawn.");
  change(setParam(state.graph, id, param, polygon));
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

/** A node of `op`, placed in the middle of the canvas; a new shape is drawn first. */
export async function add(op: string): Promise<void> {
  // A new shape is drawn first, so that it is never a node without its geometry.
  let geometry: unknown;
  if (op === "core/shape@1") {
    geometry = await drawn();
    if (!geometry) return status("No shape drawn.");
  }
  let [graph, id] = addNode(state.graph, op);
  if (geometry) graph = setParam(graph, id, "geometry", geometry);
  editor.at.set(id, editor.centre());
  change(graph, id);
}

export function remove(id: string): void {
  change(removeNode(state.graph, id), null);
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
      await api.saveTwin(toIr(state.graph));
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
    state.dirty = false;
    emit();
    return true;
  } catch (e) {
    status(e instanceof ApiError ? `${e.error.code}: ${e.error.detail}` : String(e), "bad");
    return false;
  }
}

function open(graph: Graph, what: string): void {
  const saved = remembered();
  editor.at.clear();
  for (const n of graph.nodes) if (saved[n.id]) editor.at.set(n.id, saved[n.id]);
  undo.length = 0;
  redo.length = 0;
  map?.clear();
  Object.assign(state, { scenario: undefined, report: undefined, ticked: undefined });
  focusShapes = true;
  change(graph, null, false);
  state.dirty = false;
  editor.fit();
  status(`Opened ${what}.`);
}

export async function openFile(file: File): Promise<void> {
  try {
    open(await api.load(await file.text()), file.name);
  } catch (err) {
    status(err instanceof ApiError ? `${err.error.code}: ${err.error.detail}` : String(err), "bad");
  }
}

export function openEmpty(): void {
  open(emptyGraph(), "an empty twin");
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
  } else if (e.key === "Delete" || e.key === "Backspace") {
    if (state.edge) {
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
  try {
    const graph = await api.twin();
    state.twinFile = true;
    open(graph, "the twin file of the server");
  } catch (e) {
    if (!(e instanceof ApiError && e.status === 404)) throw e;
    status("No twin file: start with `agrotwin serve field.twin.yaml` to save to one, or Download.");
  }
}
