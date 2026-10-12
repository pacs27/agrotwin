// The twin's `scene:` as things standing on the ground: trees, drippers, buildings, pipes,
// ponds, pumps, centre pivots and lateral moves, each where its layer or shape puts it and in the
// colour of the layer it is coloured by. The engine checked and wrote every entry (`scene3d.rs`); this only places them.
// Drawing them is `scene3dDeck.ts`'s.

import type { Geometry } from "./api";
import { blocks, cellAt, cellCorners, colourOf, type Block, type Raster, type Scale } from "./raster";

/** One entry of `scene:`, as the engine writes it. */
export interface SceneEntry {
  node: string;
  as: "tree" | "dripper" | "block" | "tube" | "pivot" | "machine" | "water" | "pump";
  colour?: string;
  height?: string;
  size?: string;
  turn?: string;
}

export type Lnglat = [number, number];
export type Rgb = [number, number, number];

export interface Tree {
  at: Lnglat;
  height: number;
  crown: number;
  colour: Rgb;
  /** What its colour says, in words (`ndvi 0.62`). */
  about?: string;
}

export interface Dripper {
  at: Lnglat;
  colour: Rgb;
  about?: string;
}

export interface Building {
  /** Outer ring first, then its holes. */
  rings: Lnglat[][];
  height: number;
  colour: Rgb;
}

export interface Tube {
  /** The node it is drawn from: water flows in it on the layers computed from that node. */
  node: string;
  path: Lnglat[];
  width: number;
  colour: Rgb;
}

export interface Pivot {
  /** The node it is drawn from: it turns on the layers computed from that node, and stands still on the others. */
  node: string;
  centre: Lnglat;
  /** Metres from the centre to the last tower. */
  radius: number;
  /** Metres from the centre to each tower, when the machine's spans are known. */
  towers?: number[];
  height: number;
  colour: Rgb;
  /** Seconds a lap takes. */
  lap: number;
}

/** A lateral move: its cart runs along its way from `from` to `to`, its spans reaching `across`. */
export interface Linear {
  /** As a pivot's. */
  node: string;
  from: Lnglat;
  to: Lnglat;
  /** Where the machine reaches from `from`: its last span's end. */
  across: Lnglat;
  /** Metres from the cart to each tower, when the machine's spans are known. */
  towers?: number[];
  height: number;
  colour: Rgb;
  /** Seconds a pass (from one end of its way to the other) takes. */
  pass: number;
}

/** A water surface in its banks. */
export interface Water {
  rings: Lnglat[][];
  colour: Rgb;
}

export interface Pump {
  node: string;
  at: Lnglat;
  /** Metres across its house. */
  size: number;
  colour: Rgb;
}

export interface Things {
  trees: Tree[];
  drippers: Dripper[];
  buildings: Building[];
  tubes: Tube[];
  pivots: Pivot[];
  linears: Linear[];
  waters: Water[];
  pumps: Pump[];
}

export function noThings(): Things {
  return { trees: [], drippers: [], buildings: [], tubes: [], pivots: [], linears: [], waters: [], pumps: [] };
}

/** What a node is: its values (a grid or points) or its geometry (a shape). */
export interface Layer {
  /** The node, to say what a value is. */
  name?: string;
  raster?: Raster;
  /** A machine's shape carries what laid it (`machine: {kind, params}`). */
  shape?: Geometry & { machine?: { kind?: string; params?: Record<string, unknown> } };
  units?: string;
  scale?: Scale;
}

/** The colours of things with nothing to colour them by. */
export const PLAIN: Record<SceneEntry["as"], Rgb> = {
  tree: [74, 128, 58],
  dripper: [30, 120, 220],
  block: [214, 210, 200],
  tube: [36, 36, 40],
  pivot: [190, 196, 204],
  machine: [190, 196, 204],
  water: [52, 112, 168],
  pump: [214, 120, 40],
};

/** Things drawn at most per entry: past that, every n-th one. */
export const MAX_THINGS = 60_000;

/** A length the engine wrote (`4m`) in metres. */
export function metres(text: string | undefined): number | undefined {
  if (!text) return undefined;
  const n = Number.parseFloat(text);
  return Number.isFinite(n) && n > 0 ? n : undefined;
}

/** An ISO 8601 duration the engine wrote (`PT20H`, `P1D`, `P1W`) in seconds. */
export function seconds(text: string | undefined): number | undefined {
  const m = text && /^P(?:(\d+(?:\.\d+)?)W)?(?:(\d+(?:\.\d+)?)D)?(?:T(?:(\d+(?:\.\d+)?)H)?(?:(\d+(?:\.\d+)?)M)?(?:(\d+(?:\.\d+)?)S)?)?$/.exec(text);
  if (!m) return undefined;
  const [w, d, h, min, s] = m.slice(1).map((v) => Number(v ?? 0));
  const total = w * 604_800 + d * 86_400 + h * 3600 + min * 60 + s;
  return total > 0 ? total : undefined;
}

/** Metres between two places (equirectangular: exact enough across a farm). */
export function distance(a: Lnglat, b: Lnglat): number {
  const k = Math.cos((((a[1] + b[1]) / 2) * Math.PI) / 180);
  return Math.hypot((a[0] - b[0]) * k, a[1] - b[1]) * 111_320;
}

/** Each point of a layer with its value: a points layer's points, a grid's pixels that are neither 0 nor nodata, a shape's points. */
export function pointsOf(layer: Layer): { at: Lnglat; value?: number }[] {
  const r = layer.raster;
  if (r) {
    const values = r.steps[r.steps.length - 1];
    if (r.step === 0) return r.lattice.flatMap((at, i) => (Number.isFinite(values[i]) ? [{ at, value: values[i] }] : []));
    const bs = blocks(r);
    const out: { at: Lnglat; value?: number }[] = [];
    for (let row = 0; row < r.height; row++) {
      for (let col = 0; col < r.width; col++) {
        const v = values[row * r.width + col];
        if (!Number.isFinite(v) || v === 0) continue;
        const ring = cellCorners(bs, col, row);
        if (ring) out.push({ at: centre(ring), value: v });
      }
    }
    return out;
  }
  const g = layer.shape;
  if (g?.type === "Point") return [{ at: g.coordinates as Lnglat }];
  if (g?.type === "MultiPoint") return (g.coordinates as Lnglat[]).map((at) => ({ at }));
  return [];
}

/** A shape's polygons, each its rings. */
export function polygonsOf(g: Geometry | undefined): Lnglat[][][] {
  if (g?.type === "Polygon") return [g.coordinates as Lnglat[][]];
  if (g?.type === "MultiPolygon") return g.coordinates as Lnglat[][][];
  return [];
}

/** A shape's lines; a polygon's rings are its edges. */
export function linesOf(g: Geometry | undefined): Lnglat[][] {
  if (g?.type === "LineString") return [g.coordinates as Lnglat[]];
  if (g?.type === "MultiLineString") return g.coordinates as Lnglat[][];
  return polygonsOf(g).flat();
}

function centre(ring: Lnglat[]): Lnglat {
  const pts = ring.length > 1 && ring[0][0] === ring.at(-1)![0] && ring[0][1] === ring.at(-1)![1] ? ring.slice(0, -1) : ring;
  return [pts.reduce((s, p) => s + p[0], 0) / pts.length, pts.reduce((s, p) => s + p[1], 0) / pts.length];
}

/** Reads a layer's latest values under places: the pixel there, or the nearest point of a points layer. */
export class Sampler {
  private bs: Block[] = [];
  private cells = new Map<string, number[]>();
  private static CELL = 0.0005;

  constructor(private layer: Layer) {
    const r = layer.raster;
    if (!r) return;
    if (r.step > 0) this.bs = blocks(r);
    else r.lattice.forEach((p, i) => {
      const k = this.key(p);
      (this.cells.get(k) ?? this.cells.set(k, []).get(k)!).push(i);
    });
  }

  private key(p: Lnglat, dx = 0, dy = 0): string {
    return `${Math.floor(p[0] / Sampler.CELL) + dx},${Math.floor(p[1] / Sampler.CELL) + dy}`;
  }

  value(at: Lnglat): number | undefined {
    const r = this.layer.raster;
    if (!r) return undefined;
    const values = r.steps[r.steps.length - 1];
    if (r.step > 0) {
      const cell = cellAt(this.bs, at);
      return cell ? values[cell[1] * r.width + cell[0]] : undefined;
    }
    let best: number | undefined;
    let near = Infinity;
    for (let dx = -1; dx <= 1; dx++) {
      for (let dy = -1; dy <= 1; dy++) {
        for (const i of this.cells.get(this.key(at, dx, dy)) ?? []) {
          const d = distance(at, r.lattice[i]);
          if (d < near) [near, best] = [d, values[i]];
        }
      }
    }
    return best;
  }

  colour(at: Lnglat): Rgb | undefined {
    const v = this.value(at);
    return v === undefined || !this.layer.scale ? undefined : colourOf(this.layer.scale, v);
  }
}

/** Every n-th of `xs`, so that at most `max` are kept. */
function thin<T>(xs: T[], max = MAX_THINGS): T[] {
  if (xs.length <= max) return xs;
  const every = Math.ceil(xs.length / max);
  return xs.filter((_, i) => i % every === 0);
}

/**
 * The things of one entry: `layer` is its node's, `by` the layer it is coloured by (its own
 * values colour it when it has none and they have a scale).
 */
export function thingsOf(entry: SceneEntry, layer: Layer, by?: Layer): Things {
  const out = noThings();
  const sample = by ? new Sampler(by) : undefined;
  const own = (v: number | undefined): Rgb | undefined => (v === undefined || !layer.scale ? undefined : colourOf(layer.scale, v));
  const tint = (at: Lnglat, v?: number): Rgb => (sample ? sample.colour(at) : own(v)) ?? PLAIN[entry.as];
  const height = metres(entry.height);
  const size = metres(entry.size);
  // What a thing's colour says: the layer it is coloured by under it, else its own value.
  const about = (at: Lnglat, v?: number): string | undefined => {
    const [of, value] = sample ? [by, sample.value(at)] : [layer, v];
    if (value === undefined || !Number.isFinite(value) || !of?.name) return undefined;
    const units = of.units && of.units !== "1" ? ` ${of.units}` : "";
    return `${of.name} ${Number(value.toPrecision(3))}${units}`;
  };
  switch (entry.as) {
    case "tree": {
      const tall = layer.units === "m";
      out.trees = thin(pointsOf(layer)).map(({ at, value }) => {
        const h = height ?? (tall && value !== undefined && value > 0.3 ? value : 4);
        return { at, height: h, crown: size ?? h * 1.1, colour: sample ? (sample.colour(at) ?? PLAIN.tree) : PLAIN.tree, about: about(at, value) };
      });
      break;
    }
    case "dripper":
      out.drippers = thin(pointsOf(layer)).map(({ at, value }) => ({ at, colour: tint(at, value), about: about(at, value) }));
      break;
    case "block":
      out.buildings = polygonsOf(layer.shape).map((rings) => ({ rings, height: height ?? 6, colour: tint(centre(rings[0])) }));
      break;
    case "tube":
      out.tubes = linesOf(layer.shape).map((path) => ({ node: entry.node, path, width: size ?? 0.2, colour: tint(path[0]) }));
      break;
    case "pivot":
      out.pivots = polygonsOf(layer.shape).map((rings) => circle(entry, rings, height ?? 4, tint));
      break;
    case "machine": {
      const laid = layer.shape?.machine;
      const lengths = towersOf(laid?.params);
      const rings = polygonsOf(layer.shape)[0];
      if (!rings) break;
      if (laid?.kind?.startsWith("linear") && rings[0].length >= 4) {
        const [from, to, , across] = rings[0];
        out.linears = [{ node: entry.node, from, to, across, towers: lengths, height: height ?? 4, colour: tint(from), pass: seconds(entry.turn) ?? 72_000 }];
      } else {
        const pivot = circle(entry, rings, height ?? 4, tint);
        const at = laid?.params?.centre;
        if (Array.isArray(at) && at.length === 2) pivot.centre = at as Lnglat;
        out.pivots = [{ ...pivot, towers: lengths }];
      }
      break;
    }
    case "water":
      out.waters = polygonsOf(layer.shape).map((rings) => ({ rings, colour: sample ? (sample.colour(centre(rings[0])) ?? PLAIN.water) : PLAIN.water }));
      break;
    case "pump":
      out.pumps = pointsOf(layer).map(({ at, value }) => ({ node: entry.node, at, size: size ?? 4, colour: tint(at, value) }));
      break;
  }
  return out;
}

/** A pivot over a circle: its centre and its radius, the mean distance to its ring. */
function circle(entry: SceneEntry, rings: Lnglat[][], height: number, tint: (at: Lnglat) => Rgb): Pivot {
  const c = centre(rings[0]);
  const radius = rings[0].reduce((s, p) => s + distance(c, p), 0) / rings[0].length;
  return { node: entry.node, centre: c, radius, height, colour: tint(c), lap: seconds(entry.turn) ?? 72_000 };
}

/** Metres out to each tower of a laid machine, from its spans (`["54m", ...]`); its overhang reaches on past the last, with no tower. */
export function towersOf(params: Record<string, unknown> | undefined): number[] | undefined {
  const spans = params?.spans;
  if (!Array.isArray(spans) || !spans.length) return undefined;
  const out: number[] = [];
  let at = 0;
  for (const s of spans) {
    const m = typeof s === "number" ? s : metres(String(s));
    if (!m) return undefined;
    out.push((at += m));
  }
  return out;
}

/** The things of every entry together. */
export function merge(parts: Things[]): Things {
  const out = noThings();
  for (const p of parts) for (const k of Object.keys(out) as (keyof Things)[]) (out[k] as unknown[]).push(...p[k]);
  return out;
}

/** Places along a path at most `step` metres apart, so a pipe follows the ground between its corners. */
export function densify(path: Lnglat[], step = 8): Lnglat[] {
  const out: Lnglat[] = [];
  path.forEach((p, i) => {
    if (i > 0) {
      const a = path[i - 1];
      const n = Math.floor(distance(a, p) / step);
      for (let k = 1; k < n; k++) out.push([a[0] + ((p[0] - a[0]) * k) / n, a[1] + ((p[1] - a[1]) * k) / n]);
    }
    out.push(p);
  });
  return out;
}

/** The place `metres` east and `north` of `at`. */
export function offset(at: Lnglat, east: number, north: number): Lnglat {
  const k = Math.cos((at[1] * Math.PI) / 180);
  return [at[0] + east / (111_320 * k), at[1] + north / 111_320];
}

/** How many seconds of the farm pass in a second on screen: a 20 h lap of a pivot in 30 s. */
export const SPEEDUP = 2400;
