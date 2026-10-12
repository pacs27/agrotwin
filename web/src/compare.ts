// Layers to compare: those of the twin open in the editor, and those pinned: what a layer on the map was computed from (its twin's graph, the
// layer, the scenario) and how it was drawn, kept in this browser so that layers of different
// twins and flows can be put side by side. The comparison page (`?view=compare`) asks the engine
// for each pinned layer again; the engine reads them from its cache. Nothing is computed here but
// colours: a difference of values the engine would have to align is a node of a twin, not this.

import { api } from "./api";
import type { Graph } from "./graph";
import { decode, scaleOf, type Raster } from "./raster";

/** A layer pinned to compare. */
export interface Pin {
  /** What it is, unique among the pins: twin, layer and scenario. */
  key: string;
  /** How it is named in the lists: `field · ndvi (dry year)`. */
  label: string;
  twin?: string;
  layer: string;
  scenario?: string;
  /** The twin's graph (IR) the layer was computed from, as it was when pinned. */
  graph: Graph;
  units: string;
  stops: string[];
  span?: [number, number];
  /** Drawn as a dot at each pixel that is not 0 (what a count counted). */
  marks: boolean;
  /** When it was pinned (ISO 8601). */
  at: string;
}

const KEY = "agrotwin.compare";
/** The layers of the twin open in the editor when Compare was opened from it. */
const TWIN_KEY = "agrotwin.compare.twin";

/** At most this many pins: the oldest go first. */
export const MAX_PINS = 12;

/** The address of the comparison page, next to the editor's. */
export function compareUrl(): string {
  const url = new URL(location.href);
  for (const k of [...url.searchParams.keys()]) url.searchParams.delete(k);
  url.searchParams.set("view", "compare");
  return url.href;
}

export function pinKey(twin: string | undefined, layer: string, scenario: string | undefined): string {
  return [twin ?? "", layer, scenario ?? ""].join("|");
}

/** The pins kept in this browser, newest first; none when storage is blocked. */
export function pins(): Pin[] {
  try {
    const list = JSON.parse(localStorage.getItem(KEY) ?? "[]");
    return Array.isArray(list) ? list : [];
  } catch {
    return [];
  }
}

function keep(list: Pin[]): boolean {
  try {
    localStorage.setItem(KEY, JSON.stringify(list.slice(0, MAX_PINS)));
    window.dispatchEvent(new Event(KEY));
    return true;
  } catch {
    return false;
  }
}

/** Pins a layer (again: the newer graph replaces the older); returns whether it could be kept. */
export function addPin(pin: Pin): boolean {
  return keep([pin, ...pins().filter((p) => p.key !== pin.key)]);
}

export function removePin(key: string): void {
  keep(pins().filter((p) => p.key !== key));
}

/** The key of a layer of the twin open: apart from the pins, which may hold the same layer as it was. */
export function twinKey(twin: string | undefined, layer: string): string {
  return `now|${twin ?? ""}|${layer}`;
}

/** Keeps the layers of the twin open for the comparison page; returns whether they could be kept. */
export function setTwinLayers(list: Pin[]): boolean {
  try {
    localStorage.setItem(TWIN_KEY, JSON.stringify(list));
    window.dispatchEvent(new Event(KEY));
    return true;
  } catch {
    return false;
  }
}

/** The layers of the twin last opened Compare from; none when storage is blocked. */
export function twinLayers(): Pin[] {
  try {
    const list = JSON.parse(localStorage.getItem(TWIN_KEY) ?? "[]");
    return Array.isArray(list) ? list : [];
  } catch {
    return [];
  }
}

export function isPinned(key: string): boolean {
  return pins().some((p) => p.key === key);
}

/** Calls `f` whenever the pins, or the twin's layers, change, in this tab or another; returns how to stop. */
export function onPins(f: () => void): () => void {
  const storage = (e: StorageEvent) => (e.key === KEY || e.key === TWIN_KEY) && f();
  window.addEventListener(KEY, f);
  window.addEventListener("storage", storage);
  return () => {
    window.removeEventListener(KEY, f);
    window.removeEventListener("storage", storage);
  };
}

const loaded = new Map<string, Promise<Raster>>();

/** A pin's pixels, from the engine (its cache, when the layer was computed before). */
export function rasterOf(pin: Pin): Promise<Raster> {
  const id = `${pin.key}|${pin.at}`;
  let r = loaded.get(id);
  if (!r) {
    r = api.view(pin.graph, pin.layer, pin.scenario).then(decode);
    r.catch(() => loaded.delete(id));
    loaded.set(id, r);
  }
  return r;
}

/**
 * The span both layers' colours stretch over, when they measure the same thing in the same units
 * and both are ramps: one colour is then one value on either side. `undefined` otherwise (each
 * keeps its own colours; a palette with a fixed span keeps it).
 */
export function sharedSpan(a: Pin, ra: Raster, b: Pin, rb: Raster): [number, number] | undefined {
  if (a.units !== b.units || a.span || b.span) return undefined;
  const scale = scaleOf([...ra.steps, ...rb.steps]);
  return scale.kind === "ramp" ? [scale.lo, scale.hi] : undefined;
}

/** Whether a difference of the two values means something: the same units, both values there. */
export function delta(a: Pin, va: number | undefined, b: Pin, vb: number | undefined): number | undefined {
  if (a.units !== b.units || va === undefined || vb === undefined) return undefined;
  return Number.isFinite(va) && Number.isFinite(vb) ? vb - va : undefined;
}
