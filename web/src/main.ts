// The editor page: a palette of the engine's ops, the node canvas, the inspector and the map.
// Every change is sent to `graph.add`, so ports, specs and errors are always the engine's.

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
import {
  addNode,
  disconnect,
  emptyGraph,
  nodeAt,
  removeNode,
  scenarioAt,
  setParam,
  toIr,
  triggerAt,
  type Graph,
  type Trigger,
} from "./graph";
import { newest, opTip, sectorColor } from "./explain";
import { errorHtml, esc } from "./html";
import { Inspector } from "./inspector";
import { ResultMap } from "./map";
import { decode } from "./raster";
import { readGeoJson } from "./shapes";
import { Tip } from "./tip";
import "./style.css";

const $ = <T extends HTMLElement>(sel: string) => document.querySelector<T>(sel)!;

const state = {
  graph: emptyGraph(),
  specs: {} as Record<string, Spec>,
  ops: new Map<string, OpDoc>(),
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
};
const undo: Graph[] = [];
const redo: Graph[] = [];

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

function status(text: string, kind: "" | "ok" | "bad" = ""): void {
  const el = $("#status");
  el.textContent = text;
  el.className = kind;
}

const editor = new Editor(
  $("#canvas"),
  {
    change: (g) => change(g),
    select: (id, edge) => select(id, edge),
    refuse: (reason) => status(reason, "bad"),
  },
  remember,
);
const inspector = new Inspector($("#inspector"), {
  change: (g, id) => change(g, id),
  refuse: (reason) => status(reason, "bad"),
  run: (id) => run(id),
  remove: (id) => change(removeNode(state.graph, id), null),
  draw: (id, param) => drawField(id, param),
  load: (id, param) => loadField(id, param),
  scenario: (name) => showScenario(name),
  tick: () => void tick(),
});
const map = new ResultMap($("#map"), (id) => select(id));
/** Zoom the map to the shapes once the engine has checked the graph (after opening a twin). */
let focusShapes = false;
const tip = new Tip();

function render(): void {
  const replaced = state.scenario ? state.graph.scenarios?.[state.scenario] : undefined;
  editor.render({ ...state, replaced });
  inspector.render(state);
  const pick = $<HTMLSelectElement>("#scenario");
  const names = Object.keys(state.graph.scenarios ?? {});
  pick.innerHTML = `<option value="">Base</option>${names.map((n) => `<option>${n}</option>`).join("")}`;
  pick.value = state.scenario ?? "";
  pick.hidden = !names.length;
  $("#save").textContent = state.twinFile ? "Save" : "Download";
  $<HTMLButtonElement>("#save").classList.toggle("dirty", state.dirty);
  const banner = $("#banner");
  const inPanel = triggerAt(state.error?.where) || scenarioAt(state.error?.where);
  banner.innerHTML = state.error && !state.selected && !inPanel ? errorHtml(state.error) : "";
  banner.hidden = !banner.innerHTML;
}

function select(id: string | undefined, edge?: string): void {
  state.selected = id;
  state.edge = edge;
  void map.fields(state.graph, state.specs, id);
  render();
}

/** A new graph: kept for undo, checked by the engine, drawn. `select: null` clears the selection. */
function change(graph: Graph, select?: string | null, record = true): void {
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
  render();
}

let checking = 0;
/** `graph.add` over the whole graph; on an error, again over the nodes before it for their specs. */
async function check(): Promise<void> {
  const ticket = ++checking;
  const sent = toIr(state.graph);
  if (!sent.nodes.length) {
    Object.assign(state, { specs: {}, error: undefined, failed: undefined });
    return render();
  }
  try {
    const { specs, triggers } = await api.add(sent);
    if (ticket !== checking) return;
    Object.assign(state, { specs, canonical: triggers, error: undefined, failed: undefined });
    status(`${sent.nodes.length} nodes, all checked by the engine`, "ok");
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
  render();
  // The map may still be loading; a later check (another change meanwhile) draws over this one.
  const any = await map.fields(state.graph, state.specs, state.selected);
  if (focusShapes && any) {
    map.focus();
    focusShapes = false;
  }
}

async function run(id: string): Promise<void> {
  if (state.specs[id]?.kind === "shape") {
    map.focus(id);
    return status(`${id} is a shape: it says where, and has no values. Connect it to a square dot to use it.`, "ok");
  }
  state.busy = true;
  render();
  const of = state.scenario ? ` in scenario ${state.scenario}` : "";
  status(`Running ${id}${of}…`);
  const started = performance.now();
  try {
    const answer = await api.view(toIr(state.graph), id, state.scenario);
    const raster = decode(answer);
    state.report = answer.report;
    const report = answer.report;
    await map.show(id, raster, state.specs[id]);
    const r = Object.values(report).reduce((a, b) => ({ computed: a.computed + b.computed, cached: a.cached + b.cached }), {
      computed: 0,
      cached: 0,
    });
    const secs = ((performance.now() - started) / 1000).toFixed(1);
    status(
      `${id}${of}: ${raster.width}×${raster.height} pixels, ${raster.steps.length} time${raster.steps.length === 1 ? "" : "s"} in ${secs} s (${r.computed} steps computed, ${r.cached} from the cache; each node says what it did)`,
      "ok",
    );
  } catch (e) {
    if (e instanceof ApiError) {
      state.error = e.error;
      state.failed = nodeAt(toIr(state.graph), e.error.where) ?? (e.error.where ? undefined : id);
      status(`${e.error.code}: ${e.error.detail}`, "bad");
    } else status(String(e), "bad");
  } finally {
    state.busy = false;
    render();
  }
}

function showScenario(name: string | undefined): void {
  state.scenario = name;
  state.report = undefined;
  map.clear();
  status(name ? `Scenario ${name}: select a layer to replace it, Run on map to see it.` : "The twin as it is (no scenario).");
  render();
}

/** Saves the twin, then ticks what the saved file says: the server takes no triggers from a request. */
async function tick(): Promise<void> {
  if (state.dirty && !(await save())) return;
  state.busy = true;
  render();
  try {
    const t = await api.tick();
    Object.assign(state, { ticked: t, report: t.report });
    const what = t.fired.map((f) => `${f.layer} → ${f.path}`).join(", ");
    status(t.fired.length ? `Tick: wrote ${what}` : "Tick: nothing was due.", "ok");
  } catch (e) {
    if (e instanceof ApiError) {
      state.error = e.error;
      state.failed = nodeAt(toIr(state.graph), e.error.where);
      status(`${e.error.code}: ${e.error.detail}`, "bad");
    } else status(String(e), "bad");
  } finally {
    state.busy = false;
    render();
  }
}

async function drawField(id: string, param: string): Promise<void> {
  status("Click the corners of the field on the map; Enter or a double click ends it, Escape drops it.");
  const polygon = await map.draw();
  if (!polygon) return status("No field drawn.");
  change(setParam(state.graph, id, param, polygon));
}

/** A GeoJSON file (from SIGPAC, QGIS, a drawing tool) into a node's field. */
function loadField(id: string, param: string): void {
  const input = document.createElement("input");
  input.type = "file";
  input.accept = ".geojson,.json,application/geo+json,application/json";
  input.onchange = async () => {
    const file = input.files?.[0];
    if (!file) return;
    const read = readGeoJson(await file.text());
    if ("why" in read) return status(`${file.name}: ${read.why}`, "bad");
    focusShapes = true;
    change(setParam(state.graph, id, param, read.value));
    status(`Read ${file.name}.`);
  };
  input.click();
}

// --- palette -------------------------------------------------------------------------------

/** The ops by sector, each by its plain name; the cursor over one says what it is for. */
function palette(doc: Describe): void {
  const list = $("#ops");
  const search = $<HTMLInputElement>("#search");
  const ops = newest(doc.ops);
  const sectors = new Map(doc.sectors.map((s) => [s.key, s]));
  const draw = () => {
    const q = search.value.trim().toLowerCase();
    list.innerHTML = doc.sectors
      .map((s) => {
        const mine = ops.filter(
          (o) => o.sector === s.key && (!q || `${o.title} ${o.help} ${o.op} ${s.title}`.toLowerCase().includes(q)),
        );
        if (!mine.length) return "";
        return `<h4 title="${esc(s.summary)}"><i style="background:${sectorColor(s.key)}"></i>${esc(s.title)}</h4>${mine
          .map((o) => `<button data-op="${esc(o.op)}">${esc(o.title)}</button>`)
          .join("")}`;
      })
      .join("");
  };
  search.oninput = draw;
  list.onclick = async (e) => {
    const op = (e.target as HTMLElement).closest<HTMLButtonElement>("[data-op]")?.dataset.op;
    if (!op) return;
    tip.hide();
    // A new shape is drawn first, so that it is never a node without its geometry.
    let geometry: unknown;
    if (op === "core/shape@1") {
      status("Click the corners of the field on the map; Enter or a double click ends it, Escape drops it.");
      geometry = await map.draw();
      if (!geometry) return status("No shape drawn.");
    }
    let [graph, id] = addNode(state.graph, op);
    if (geometry) graph = setParam(graph, id, "geometry", geometry);
    editor.at.set(id, editor.centre());
    change(graph, id);
  };
  list.onpointermove = (e) => {
    const op = state.ops.get((e.target as HTMLElement).closest<HTMLButtonElement>("[data-op]")?.dataset.op ?? "");
    if (op) tip.show(op.op, () => opTip(op, sectors.get(op.sector)), e);
    else tip.hide();
  };
  list.onpointerleave = () => tip.hide();
  draw();
}

// --- files ---------------------------------------------------------------------------------

async function save(): Promise<boolean> {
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
    render();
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
  map.clear();
  Object.assign(state, { scenario: undefined, report: undefined, ticked: undefined });
  focusShapes = true;
  change(graph, null, false);
  state.dirty = false;
  editor.fit();
  status(`Opened ${what}.`);
}

$("#open").onclick = () => $<HTMLInputElement>("#file").click();
$<HTMLInputElement>("#file").onchange = async (e) => {
  const file = (e.target as HTMLInputElement).files?.[0];
  if (!file) return;
  try {
    open(await api.load(await file.text()), file.name);
  } catch (err) {
    status(err instanceof ApiError ? `${err.error.code}: ${err.error.detail}` : String(err), "bad");
  }
  (e.target as HTMLInputElement).value = "";
};
$("#save").onclick = () => void save();
$<HTMLSelectElement>("#scenario").onchange = (e) => showScenario((e.target as HTMLSelectElement).value || undefined);
$("#layout").onclick = () => {
  editor.place(state.graph, true);
  remember(editor.at);
  editor.fit();
};
$("#new").onclick = () => {
  if (state.graph.nodes.length && !confirmNew()) return;
  open(emptyGraph(), "an empty twin");
};
function confirmNew(): boolean {
  return window.confirm("Start an empty twin? Unsaved changes are lost.");
}

// --- keys ----------------------------------------------------------------------------------

document.addEventListener("keydown", (e) => {
  const typing = (e.target as HTMLElement).closest("input, textarea, select");
  const mod = e.metaKey || e.ctrlKey;
  if (mod && e.key.toLowerCase() === "s") {
    e.preventDefault();
    void save();
  } else if (typing) {
    return;
  } else if (mod && e.key.toLowerCase() === "z") {
    e.preventDefault();
    const [from, to] = e.shiftKey ? [redo, undo] : [undo, redo];
    const g = from.pop();
    if (!g) return;
    to.push(state.graph);
    change(g, undefined, false);
  } else if (e.key === "Delete" || e.key === "Backspace") {
    if (state.edge) {
      const [to, slot] = state.edge.split(":");
      change(disconnect(state.graph, to, Number(slot)));
    } else if (state.selected) change(removeNode(state.graph, state.selected), null);
  } else if (e.key === "Escape") select(undefined);
});
window.addEventListener("beforeunload", (e) => {
  if (state.dirty && state.graph.nodes.length) e.preventDefault();
});

// --- start ---------------------------------------------------------------------------------

async function start(): Promise<void> {
  render();
  try {
    const doc = await api.describe();
    state.ops = new Map(doc.ops.map((o) => [o.op, o]));
    state.doc = doc.triggers;
    $("#version").textContent = `engine ${doc.engine} · catalog ${doc.catalog}`;
    palette(doc);
  } catch (e) {
    status(e instanceof ApiError ? `${e.error.detail}: ${e.error.fix[0]}` : String(e), "bad");
    return;
  }
  try {
    const graph = await api.twin();
    state.twinFile = true;
    open(graph, "the twin file of the server");
  } catch (e) {
    if (!(e instanceof ApiError && e.status === 404)) throw e;
    status("No twin file: start with `agrotwin serve field.twin.yaml` to save to one, or Download.");
    render();
  }
}

void start();
