// The routes of `agrotwin serve` (bindings/python/python/agrotwin/serve.py), typed.

import type { Endpoint, Graph, Replacement, Trigger } from "./graph";
import type { SceneEntry } from "./scene3d";
import type { ViewAnswer } from "./raster";

export interface EngineError {
  code: string;
  where: string | null;
  detail: string;
  fix: string[];
}

/** A plugin in WebAssembly: its name, its hash as a twin's `modules:` writes it, and its ops. */
export interface Module {
  name: string;
  sha256: string;
  ops?: string[];
}

export class ApiError extends Error {
  constructor(
    readonly status: number,
    readonly error: EngineError,
  ) {
    super(`${error.code}: ${error.detail}`);
  }
}

export interface Param {
  name: string;
  summary?: string;
  required?: boolean;
  default?: unknown;
  schema?: { type?: string; examples?: unknown[]; enum?: unknown[]; [k: string]: unknown };
  spellings?: { from: unknown; to: unknown }[];
}

export interface OpDoc {
  op: string;
  origin: string;
  /** A short name in plain words, its sector and what it is for; `summary` is the exact sentence. */
  title: string;
  sector: string;
  help: string;
  summary: string;
  kinds: string[];
  /** `shapes`: the ports that take a shape (a field), not a layer with values. */
  /** `either`: the ports that take a shape or a layer alike (the zones of Zonal statistics). */
  inputs: { min: number; max: number | null; names: string[]; shapes?: string[]; either?: string[] };
  /** An op of several outputs (`openmeteo/daily@1`): each is read as `<node>.<name>`. */
  outputs?: { name: string; title: string; help: string; units: string; variable: string }[];
  params: Param[];
  /** The group of its sector it is listed under (`satellite`), its provider (`Sentinel-2`), and
   * the other sectors it is listed in too. */
  group?: string;
  family?: string;
  also?: string[];
  /** The QGIS Processing algorithm it does the same as (`Buffer`, `Reclassify by table`). */
  qgis?: string;
  /** The op that does this one's job now; the palette leaves this one out (twins using it still run). */
  replaced_by?: string;
  /** A specialist step: the palette lists it only when searched for, or when starred. */
  search_only?: boolean;
  /** A whole method built in as one node (count trees): the palette leaves it out, even when
   * searched for (twins using it still run); its steps are listed one by one. */
  hidden?: boolean;
  /** Other words it is looked for by (`runoff`, `USLE`): searched and shown as chips. */
  tags?: string[];
  /** A flow's steps inside, in the order they run: each is drawn as `<node>__<id>`, the result
   * (`result: true`) as the node itself. */
  steps?: { id: string; op: string; title: string; result?: boolean }[];
  /** A user's function (origin `function`): the file it was read from on this computer, the
   * SHA-256 of its text and the text itself, shown read only. */
  function?: { file: string; sha256: string; code: string };
}

export interface UnitChoice {
  code: string;
  title: string;
  /** As the engine writes it: `L3` for a volume, `L-2 M` for kg/ha, `1` for none. */
  dimension: string;
}

export interface Variable {
  alias: string;
  id: string;
  units: string;
  /** What each whole value of a map of classes means (`"8": "clay loam"`), when it has names. */
  labels?: Record<string, string>;
  /** CF `cell_methods`: how the variable is summed up over an area and over time (`time: sum` for rain). */
  cell_methods?: { area?: string | null; time?: string | null };
}

export interface TriggerDoc {
  when: { key: "on" | "every" | "on_new" | "every + on"; summary: string }[];
  schedule: { summary: string; spellings: { from: string; to: string }[] };
  formats: { format: string; options: { name: string; what: string }[] }[];
  uri: string;
}

/** What a running twin can answer at a URL (`endpoints:`): its formats and what a request may say. */
export interface EndpointDoc {
  summary: string;
  formats: { format: string; options: { name: string; what: string }[] }[];
  palettes: { name: string; stops: string[] }[];
  query: { name: string; what: string }[];
}

/** A plugin: a package of ops (EPANET, AquaCrop) that can be on or off. */
/** Something a plugin needs besides itself to compute (`agrotwin/needs.py`), and whether this
 * computer has it. A program or Python packages can be installed from the editor; an account
 * is the user's, said how to set up (`how`, `link`). */
export interface PluginNeed {
  id: string;
  kind: "program" | "python" | "account";
  what: string;
  ok: boolean;
  installable: boolean;
  detail: string;
  how?: string;
  link?: string;
  /** Why installing it failed, and what to do instead. */
  error?: string;
  fix?: string;
}

export interface PluginDoc {
  name: string;
  version: string;
  description: string;
  namespaces: string[];
  installed: boolean;
}

export interface Describe {
  format: string;
  engine: string;
  catalog: string;
  /** What ops are for, in the order a palette lists them. */
  sectors: Sector[];
  /** The sub-groups of a sector, in palette order. */
  groups?: Group[];
  ops: OpDoc[];
  variables: Variable[];
  /** `choices`: the units an editor lists for a `format: ucum` param. */
  units?: { choices?: UnitChoice[] };
  triggers: TriggerDoc;
  endpoints?: EndpointDoc;
  plugins?: PluginDoc[];
  /** The twin's `crs:`: the choices an editor lists, `auto` first. */
  crs?: { summary: string; default: string; choices: { value: string; label: string }[] };
}

export interface Sector {
  key: string;
  title: string;
  summary: string;
}

export interface Group {
  key: string;
  sector: string;
  title: string;
  summary: string;
}

export interface Spec {
  kind: string;
  units: string;
  variable?: string;
  freq?: string;
  crs?: string;
  resolution?: string;
  bbox?: number[];
  /** A shape's geometry (kind `shape`): GeoJSON in WGS 84, computed by the engine. */
  shape?: Geometry;
  [key: string]: unknown;
}

/** A GeoJSON Polygon or MultiPolygon, as the engine writes a shape. */
export interface Geometry {
  type: "Polygon" | "MultiPolygon" | "LineString" | "MultiLineString" | "Point" | "MultiPoint";
  coordinates: number[] | number[][] | number[][][] | number[][][][];
}

export type Report = Record<string, { computed: number; cached: number }>;

/** What `graph.add` answers: every node's spec, and the twin's triggers and scenarios canonical. */
export interface Added {
  specs: Record<string, Spec>;
  triggers: Trigger[];
  endpoints?: Endpoint[];
  scenarios: Record<string, Record<string, Replacement>>;
  /** How layers stand on the ground in 3D, canonical. */
  scene?: SceneEntry[];
  /** Each group of the graph described as an op, by node id. */
  groups?: Record<string, OpDoc>;
}

/** A group opened in the twin: what `leave` needs to put its steps back (the engine's own). */
export type Inside = Record<string, unknown>;

/** The twin files the server may open: those in the folder of the one it saves to. */
export interface TwinFiles {
  folder: string;
  files: string[];
  current: string;
  /** Example twins that come with agrotwin, to start from: what each is about in one sentence. */
  examples?: { name: string; about: string }[];
}

/** A tick of the saved twin: what fired (`trigger` is its index), and when each fires next. */
export interface Ticked {
  now: string;
  fired: {
    trigger: number;
    layer: string;
    /** What it wrote; none for a trigger that only sends messages. */
    path?: string;
    /** The messages of its `notify`, as the engine wrote them. */
    messages?: { to: string; subject?: string; text: string }[];
  }[];
  report: Report;
  next: (string | null)[];
}

/** What a debug entry shows (`engine/src/debug.rs`): a line for a console and the values behind it. */
export interface DebugLine {
  node: string;
  as: string;
  time?: string;
  units?: string;
  text?: string;
  value?: unknown;
  error?: { detail: string; fix: string | string[] };
}

/** A run of the folder (`GET /api/runs`): a twin with values of its own (`runs/<name>/run.yaml`),
 * or why its file does not read. */
export interface RunEntry {
  name: string;
  twin?: string;
  note?: string;
  set?: Record<string, unknown>;
  triggers?: boolean;
  error?: string;
}

// The run on show: what the twin is computed with (its values, its own data). Every route that
// computes a graph takes it, so the editor's twin is shown over that run's field.
let activeRun: string | undefined;
const WITH_RUN = new Set(["/api/add", "/api/plan", "/api/run", "/api/view", "/api/output", "/api/debug", "/api/inject"]);

/** Computes every graph sent from now on with the values of run `name` (none: the twin as it is). */
export function setActiveRun(name: string | undefined): void {
  activeRun = name;
}

async function call<T>(method: string, path: string, body?: unknown): Promise<T> {
  if (activeRun && WITH_RUN.has(path) && body && typeof body === "object") body = { ...body, run: activeRun };
  let res: Response;
  try {
    res = await fetch(path, {
      method,
      headers: body === undefined ? undefined : { "Content-Type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
  } catch (e) {
    throw new ApiError(0, {
      code: "Unreachable",
      where: null,
      detail: `the server did not answer (${e})`,
      fix: ["start it with `agrotwin serve --web web/dist`"],
    });
  }
  const answer = await res.json().catch(() => null);
  if (!res.ok) {
    const error = answer?.error ?? {
      code: `Http${res.status}`,
      where: null,
      detail: res.statusText,
      fix: ["see the server's output"],
    };
    throw new ApiError(res.status, error);
  }
  return answer as T;
}

/** What a run may use of this computer, what it has and the defaults; memory in bytes. */
export interface Resources {
  threads: number;
  memory: number;
  cores: number;
  ram: number;
  defaults: { threads: number; memory: number };
  set: { threads: number | null; memory: number | null };
  kept: string | null;
}

/** How much of the cache folder a twin holds; `own_bytes` is what clearing it frees. */
export interface CacheTwin {
  name: string;
  entries: number;
  bytes: number;
  own_bytes: number;
}

/** How the cache folder is used (`GET /api/cache`), sizes in bytes. */
export interface CacheUsage {
  enabled: boolean;
  folder?: string;
  /** The name of the twin open. */
  twin?: string | null;
  entries?: number;
  bytes?: number;
  twins?: CacheTwin[];
  /** Entries no twin is known to have used (kept before twins were written down). */
  untracked_entries?: number;
  untracked_bytes?: number;
  /** Folders kept beside the entries (a source's files, the state of triggers), not cleared. */
  other?: Record<string, number>;
  disk_free?: number | null;
  disk_total?: number | null;
}

/** A step worth adding after a node (`POST /api/next`), reading `from` on its first input. */
export interface NextStep {
  op: string;
  title: string;
  sector: string;
  /** The node, or one output of a node of several (`s2.nir`). */
  from: string;
  /** How many of the examples, twins and flows read the node's op this way. */
  seen: number;
  /** Whether its first input is named for the node's variable (`elevation` after a DEM). */
  named?: boolean;
  why: string;
}

/** A twin running (`GET /api/running`): where it answers and takes readings, or why not. */
export interface RunningTwin {
  /** The twin file, or `runs/<name>` for a run. */
  file: string;
  /** For a run: its name and the twin it runs. */
  run?: string;
  twin?: string;
  running: boolean;
  port?: number | null;
  url?: string;
  /** Whether it answers on the port the twins share (else on its own, behind a tunnel). */
  shared?: boolean;
  /** Its paths another twin on the shared port answers, having run first. */
  clashes?: { path: string; with: string }[];
  endpoints?: { url: string; layer: string; format: string }[];
  inputs?: { id: string; op: string; url?: string; topic?: string }[];
  triggers?: number;
  error?: string;
  /** Its public address through a tunnel program: up (`url`), `starting`, or why not. */
  tunnel?: { kind: TunnelKind; url?: string; starting?: boolean; error?: string };
  /** The token every request carries while it is behind a tunnel. */
  token?: string | null;
}

export type TunnelKind = "cloudflare" | "ngrok";

/** How far a run got with one node: results computed and read from the cache, and for a timed
 * source the times it gives in all (its scenes). */
export interface Progress {
  computed: number;
  cached: number;
  total?: number;
}

export const api = {
  describe: () => call<Describe>("GET", "/api/describe"),
  add: (graph: Graph) => call<Added>("POST", "/api/add", { graph }),
  /** The units a layer in `like` converts to, of describe's `units.choices`. */
  units: (like: string) => call<UnitChoice[]>("POST", "/api/units", { like }),
  /** The steps worth adding after `node`, best first. */
  next: (graph: Graph, node: string) => call<NextStep[]>("POST", "/api/next", { graph, node }),
  output: (graph: Graph, layer: string, format: string, series: boolean, scenario?: string, options?: Record<string, unknown>) =>
    call<{ files: string[]; report: Report }>("POST", "/api/output", { graph, layer, format, series, scenario, options }),
  /** The values of `want` at every time (a summary's one value per zone, time after time). */
  /** With `cachedOnly`, only from results the engine already keeps: nothing is downloaded (else `NotCached`). */
  run: (graph: Graph, want: string[], scenario?: string, cachedOnly = false) =>
    call<{ layers: Record<string, { width: number; height: number; values: (number | null)[]; times?: string[] }>; report: Report }>(
      "POST",
      "/api/run",
      { graph, want, scenario, ...(cachedOnly ? { cached_only: true } : {}) },
    ),
  /** `preview`: only the last time, sampled to at most that many pixels a side (a thumbnail). */
  view: (graph: Graph, layer: string, scenario?: string, cachedOnly = false, preview?: number) =>
    call<ViewAnswer & { report: Report }>("POST", "/api/view", {
      graph,
      layer,
      scenario,
      ...(cachedOnly ? { cached_only: true } : {}),
      ...(preview ? { preview } : {}),
    }),
  /** What the runs going on now have done, by node (`s2.nir` for an output): asked while one waits. */
  progress: () => call<{ running: boolean; nodes: Record<string, Progress> }>("GET", "/api/progress"),
  /** Stops whatever the server computes at once (it starts itself again, freeing the memory). */
  restart: () => call<{ restarting: boolean }>("POST", "/api/restart"),
  tick: (now?: string) => call<Ticked>("POST", "/api/tick", now ? { now } : {}),
  load: (text: string) => call<Graph>("POST", "/api/load", { text }),
  dump: (graph: Graph) => call<{ text: string }>("POST", "/api/dump", { graph }),
  /** The graph with flow node `node` split into its steps (the engine's `flow::split`). */
  split: (graph: Graph, node: string) => call<Graph>("POST", "/api/split", { graph, node }),
  /** The graph with `nodes` put in one group (`core/group@1`), under the id of its result. */
  group: (graph: Graph, nodes: string[], title?: string, output?: string) =>
    call<Graph>("POST", "/api/group", { graph, nodes, title, output }),
  /** Each group of the graph described as an op, by node id, also when the graph has an error. */
  groups: (graph: Graph) => call<Record<string, OpDoc>>("POST", "/api/groups", { graph }),
  /** The graph with group `node` opened in place, and what `leave` needs to close it. */
  enter: (graph: Graph, node: string) => call<{ graph: Graph; inside: Inside }>("POST", "/api/enter", { graph, node }),
  /** The graph with `nodes` put back in the group `inside` opened. */
  leave: (graph: Graph, inside: Inside, nodes: string[]) => call<Graph>("POST", "/api/leave", { graph, inside, nodes }),
  twin: () => call<Graph>("GET", "/api/twin"),
  saveTwin: (graph: Graph) => call<{ text: string; stamp: number }>("PUT", "/api/twin", { graph }),
  /** The `.twin.yaml` files in the twin file's folder, and the one open. */
  twins: () => call<TwinFiles>("GET", "/api/twins"),
  /** Makes `name`, a file of that folder, the twin file the server saves to. */
  openTwin: (name: string) => call<{ graph: Graph; stamp: number }>("POST", "/api/twins/open", { name }),
  /** Renames `from` (default: the twin open) to `to` in that folder; `olive grove` is enough. */
  renameTwin: (to: string, from?: string) => call<TwinFiles & { name: string }>("POST", "/api/twins/rename", { to, from }),
  /** Opens a new, empty twin `name` of that folder; the first Save writes it. */
  newTwin: (name: string) => call<TwinFiles>("POST", "/api/twins/new", { name }),
  /** Opens an example as a new, unsaved twin of the folder: the first Save writes the user's copy. */
  openExample: (name: string) => call<TwinFiles & { graph: Graph }>("POST", "/api/twins/example", { name }),
  /** Shows the twins' folder in the file manager of the computer serving agrotwin. */
  revealTwins: () => call<{ folder: string }>("POST", "/api/twins/reveal"),
  /** The text of every twin file of that folder, by name (the flows hub compares them with the cloud). */
  twinTexts: () => call<{ texts: Record<string, string> }>("POST", "/api/twins/texts", {}),
  /** Writes a twin from the flows hub as `name` of that folder, as the engine writes it. */
  writeTwin: (name: string, text: string, replace = false) =>
    call<TwinFiles & { name: string; text: string }>("POST", "/api/twins/write", { name, text, replace }),
  /** The twins of the folder running (every one open), on the port they share. */
  running: () => call<{ twins: RunningTwin[] }>("GET", "/api/running"),
  /** Runs the twin file `name` (`on`, as a tab opens it), or stops it (as its tab closes). */
  setRunning: (name: string, on: boolean) => call<{ twins: RunningTwin[] }>("PUT", "/api/running", { name, on }),
  /** Opens a public address to the running twin `name` through a tunnel program, or closes it. */
  setTunnel: (name: string, tunnel: TunnelKind | null) => call<{ twins: RunningTwin[] }>("PUT", "/api/running", { name, tunnel }),
  /** The runs of the folder: each a twin of it with values of its own. */
  runs: () => call<{ runs: RunEntry[] }>("GET", "/api/runs"),
  /** A new run of `twin` (the twin open by default) with `set`, or a copy of the run `from`. */
  newRun: (name: string, opts: { twin?: string; set?: Record<string, unknown>; note?: string; from?: string } = {}) =>
    call<{ runs: RunEntry[]; name: string }>("POST", "/api/runs/new", { name, ...opts }),
  /** Writes a run's values (each read by the engine; an error points at `/set/<key>`), note and triggers. */
  putRun: (name: string, fields: { set?: Record<string, unknown>; note?: string | null; triggers?: boolean }) =>
    call<{ runs: RunEntry[]; name: string }>("PUT", "/api/runs", { name, ...fields }),
  renameRun: (name: string, to: string) => call<{ runs: RunEntry[]; name: string }>("POST", "/api/runs/rename", { name, to }),
  /** Stops a run and deletes it, its readings with it. */
  deleteRun: (name: string) => call<{ runs: RunEntry[] }>("POST", "/api/runs/delete", { name }),
  /** Where the flows hub is and its public key, or `{}` when this server names none. */
  cloud: () => call<{ url?: string; key?: string }>("GET", "/api/cloud"),
  /** What the editor shows now, saved or not, for the console's assistant (`agrotwin draft`). */
  putDraft: (draft: { graph: Graph; file?: string; dirty: boolean; selected?: string }) =>
    call<object>("PUT", "/api/draft", draft),
  /** When the twin file last changed (`null` while there is none). */
  twinStamp: () => call<{ stamp: number | null }>("GET", "/api/twin/stamp"),
  /** Starts the console's shell (or sizes it); 404 when the server has no console. */
  consoleStart: (cols: number, rows: number) => call<{ folder: string }>("POST", "/api/console", { cols, rows }),
  consoleInput: (data: string) => call<object>("POST", "/api/console/input", { data }),
  /** What the graph's debug entries show now, from the data kept next to the twin. */
  debug: (graph: Graph) => call<{ lines: DebugLine[] }>("POST", "/api/debug", { graph }),
  /** Sends inject `index` of the graph to its live input, kept with its readings. */
  inject: (graph: Graph, index: number) => call<{ node: string; readings: unknown[] }>("POST", "/api/inject", { graph, index }),
  /** Keeps a GeoTIFF as the data of input node `id`; answers the params that place it. */
  importRaster: (id: string, filename: string, data: string) =>
    call<{ params: Record<string, unknown>; file: string; nodes?: string[] }>("POST", "/api/import", { id, filename, data }),
  /** Downloads the GeoTIFF a link shares (Drive, Dropbox, OneDrive, `s3://`, `https://`...);
   * `importTicket` then keeps it as an input node's data. */
  importLink: (url: string) => call<{ filename: string; ticket: string }>("POST", "/api/import/link", { url }),
  importTicket: (id: string, filename: string, ticket: string) =>
    call<{ params: Record<string, unknown>; file: string; nodes?: string[] }>("POST", "/api/import", { id, filename, ticket }),
  /** The models added on this computer (`~/agrotwin/models.yaml`), and those that did not load. */
  models: () => call<{ models: { op: string; ref: string }[]; errors: { op: string; ref: string; detail: string }[] }>("GET", "/api/models"),
  /** Adds a model by its HuggingFace link: fetched, pinned to its commit and kept for every twin. */
  addModel: (ref: string) => call<{ op: string; ref: string }>("POST", "/api/models", { ref }),
  /** The ops starred in the palette, by name without version; `kept` is false when the server keeps none. */
  /** Installs the plugin in WebAssembly a twin's `modules:` names, fetched from the flows hub by its
   * hash (`sha256:<hex>`); its ops are in the next `describe`. */
  fetchModule: (sha256: string) => call<Module>("POST", "/api/modules/fetch", { sha256 }),
  /** Installs a plugin in WebAssembly from its bytes (`wasm`, base64); its ops are in the next `describe`. */
  addModule: (wasm: string) => call<Module>("POST", "/api/modules", { wasm }),
  /** An installed module's bytes (`wasm`, base64), to share it with a flow. */
  readModule: (sha256: string) => call<Module & { wasm: string }>("POST", "/api/modules/read", { sha256 }),
  /** The plugins and whether each is on; `kept` is the file that says. */
  plugins: () => call<{ plugins: PluginDoc[]; kept: string; needs: Record<string, PluginNeed[]> }>("GET", "/api/plugins"),
  /** Installs what plugin `name` needs (turning it on), or with `null` every plugin and its needs. */
  installPlugins: (name: string | null) =>
    call<{ needs: Record<string, PluginNeed[]>; restarting: boolean }>("POST", "/api/plugins/install", name ? { name } : { all: true }),
  /** Turns a plugin on or off; the server starts again to load its ops. */
  putPlugin: (name: string, enabled: boolean) =>
    call<{ restarting: boolean }>("PUT", "/api/plugins", { name, enabled }),
  /** How the cache folder is used: its size and each twin's. */
  cacheUsage: () => call<CacheUsage>("GET", "/api/cache"),
  /** Clears one twin's entries, those of no twin known, or every entry; they are computed again when asked. */
  clearCache: (what: { twin: string } | { untracked: true } | { all: true }) =>
    call<{ cleared: { entries: number; bytes: number }; usage: CacheUsage }>("POST", "/api/cache/clear", what),
  /** Opens the cache folder, or one kept in it (a name of `CacheUsage.other`), in the file manager. */
  revealCache: (folder?: string) => call<{ folder: string }>("POST", "/api/cache/reveal", folder ? { folder } : {}),
  /** What a run may use of this computer (threads, memory in bytes), for every twin. */
  resources: () => call<Resources>("GET", "/api/resources"),
  /** Keeps threads and memory (`"8GB"`, bytes; null for the default) in `~/agrotwin/resources.yaml`. */
  putResources: (threads: number | null, memory: string | number | null) =>
    call<Resources>("PUT", "/api/resources", { threads, memory }),
  favourites: () => call<{ ops: string[]; kept: boolean }>("GET", "/api/favourites"),
  /** Stars exactly these ops (`~/agrotwin/favourites.yaml`). */
  putFavourites: (ops: string[]) => call<{ ops: string[]; kept: boolean }>("PUT", "/api/favourites", { ops }),
  /** A step's documentation page (`~/agrotwin/docs/<ns>/<name>.md`, else the built-in one). */
  opdoc: (op: string) => call<OpPage>("POST", "/api/opdoc", { op }),
  /** Writes the user's page of a step; empty text removes it. */
  putOpdoc: (op: string, text: string) => call<OpPage>("PUT", "/api/opdoc", { op, text }),
};

/** A step's documentation: `text` is null when nobody wrote one yet, `own` when it is the user's
 * (else built in), `kept` whether this server can save one. */
export interface OpPage {
  op: string;
  text: string | null;
  own: boolean;
  kept: boolean;
  /** The smallest examples using the step, to be drawn and opened. */
  examples?: OpExample[];
}

/** An example twin as its top-level steps and the wires between them. */
export interface OpExample {
  name: string;
  about: string;
  nodes: { id: string; op: string }[];
  wires: [string, string][];
}
