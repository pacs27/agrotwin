// A layer's values as the map draws them: the engine's own pixels (`/api/view`), coloured here
// and pinned to the map block by block at the WGS 84 corners the engine gives. Nothing here
// reprojects: between those corners the map stretches each block bilinearly in Web Mercator, and
// `cellAt` / `cellCorners` undo and redo that same stretch, so the pixel under the pointer is the
// pixel drawn there.

import { RAMP } from "./colors";
import { esc } from "./html";

/** What `/api/view` answers. */
export interface ViewAnswer {
  width: number;
  height: number;
  /** Pixels a side of each block; 0 for a points layer (`height` 1, one value per point). */
  step: number;
  /** `[lon, lat]` corners of the blocks, row by row from the top-left; a points layer's points. */
  lattice: [number, number][];
  times?: string[];
  /** One base64 string per time: `width * height` little-endian float32, NaN is nodata. */
  values: string[];
}

export interface Raster {
  width: number;
  height: number;
  step: number;
  lattice: [number, number][];
  times: (string | undefined)[];
  steps: Float32Array[];
}

export function decode(answer: ViewAnswer): Raster {
  const steps = answer.values.map((b64) => {
    const bytes = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
    const view = new DataView(bytes.buffer);
    const out = new Float32Array(bytes.length / 4);
    for (let i = 0; i < out.length; i++) out[i] = view.getFloat32(i * 4, true);
    return out;
  });
  const times = answer.times ?? [undefined];
  return { width: answer.width, height: answer.height, step: answer.step, lattice: answer.lattice, times, steps };
}

// --- colour -------------------------------------------------------------------------------

/**
 * How values become colours, the same for every time of a layer. A few whole numbers (a yes/no
 * map, classes, zones) get a colour each; anything else a ramp stretched over the 2nd to 98th
 * percentile, so a handful of extreme pixels does not wash out the rest.
 */
export type Scale =
  | { kind: "classes"; classes: number[]; stops?: string[]; labels?: Record<string, string> }
  | { kind: "ramp"; lo: number; hi: number; min: number; max: number; stops?: string[] }
  | { kind: "empty" };

const MAX_CLASSES = 8;

/** The scale of a layer's values, drawn with the colour `stops` of a palette (Viridis by default). */
export function scaleOf(steps: Float32Array[], stops?: string[], span?: [number, number]): Scale {
  let scale = bare(steps);
  // A palette with a fixed span (a compass) is a ramp over it, not over the values at hand.
  if (span && scale.kind !== "empty") {
    const [min, max] = scale.kind === "ramp" ? [scale.min, scale.max] : [Math.min(...scale.classes), Math.max(...scale.classes)];
    scale = { kind: "ramp", lo: span[0], hi: span[1], min, max };
  }
  return stops && scale.kind !== "empty" ? { ...scale, stops } : scale;
}

function bare(steps: Float32Array[]): Scale {
  const values: number[] = [];
  for (const s of steps) for (const v of s) if (Number.isFinite(v)) values.push(v);
  if (!values.length) return { kind: "empty" };
  const distinct = new Set<number>();
  for (const v of values) {
    if (!Number.isInteger(v) || distinct.size > MAX_CLASSES) break;
    distinct.add(v);
  }
  if (distinct.size <= MAX_CLASSES && values.every(Number.isInteger)) {
    return { kind: "classes", classes: [...distinct].sort((a, b) => a - b) };
  }
  values.sort((a, b) => a - b);
  const at = (q: number) => values[Math.min(values.length - 1, Math.max(0, Math.round(q * (values.length - 1))))];
  const [lo, hi] = [at(0.02), at(0.98)];
  const [min, max] = [values[0], values[values.length - 1]];
  return hi > lo ? { kind: "ramp", lo, hi, min, max } : { kind: "ramp", lo: min, hi: max > min ? max : min + 1, min, max };
}

const rgbCache = new Map<string[], number[][]>();

function rgbOf(stops: string[]): number[][] {
  let rgb = rgbCache.get(stops);
  if (!rgb) {
    rgb = stops.map((hex) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16)));
    rgbCache.set(stops, rgb);
  }
  return rgb;
}

/** The colour at `t` in [0, 1] of the ramp through `stops`. */
export function rampAt(t: number, stops: string[] = RAMP): [number, number, number] {
  const rgb = rgbOf(stops);
  const x = Math.min(1, Math.max(0, t)) * (rgb.length - 1);
  const i = Math.min(rgb.length - 2, Math.floor(x));
  const f = x - i;
  return [0, 1, 2].map((c) => Math.round(rgb[i][c] + (rgb[i + 1][c] - rgb[i][c]) * f)) as [number, number, number];
}

/** The colour of class `k` of `n`: spread over the ramp, the first and last at its ends. */
export function classColour(k: number, n: number, stops: string[] = RAMP): [number, number, number] {
  return rampAt(n > 1 ? k / (n - 1) : 1, stops);
}

export function colourOf(scale: Scale, v: number): [number, number, number] | undefined {
  if (!Number.isFinite(v)) return undefined;
  if (scale.kind === "classes") {
    const k = scale.classes.indexOf(v);
    return k < 0 ? undefined : classColour(k, scale.classes.length, scale.stops);
  }
  if (scale.kind === "ramp") return rampAt((v - scale.lo) / (scale.hi - scale.lo), scale.stops);
  return undefined;
}

export const hex = (c: [number, number, number]) => `#${c.map((x) => x.toString(16).padStart(2, "0")).join("")}`;

// --- blocks ---------------------------------------------------------------------------------

export interface Block {
  /** Its first pixel column and row, and its size in pixels. */
  x: number;
  y: number;
  width: number;
  height: number;
  /** `[lon, lat]` of its top-left, top-right, bottom-right and bottom-left corners. */
  corners: [number, number][];
}

export function blocks(r: Raster): Block[] {
  // A points layer has no pixels to pin.
  if (r.step === 0) return [];
  const cols = Math.ceil(r.width / r.step);
  const rows = Math.ceil(r.height / r.step);
  const at = (i: number, j: number) => r.lattice[j * (cols + 1) + i];
  const out: Block[] = [];
  for (let j = 0; j < rows; j++) {
    for (let i = 0; i < cols; i++) {
      const x = i * r.step;
      const y = j * r.step;
      out.push({
        x,
        y,
        width: Math.min(r.step, r.width - x),
        height: Math.min(r.step, r.height - y),
        corners: [at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)],
      });
    }
  }
  return out;
}

/** The RGBA pixels of `block` at step `k` of the raster; nodata is transparent. */
export function paint(r: Raster, k: number, block: Block, scale: Scale): Uint8ClampedArray<ArrayBuffer> {
  const data = new Uint8ClampedArray(block.width * block.height * 4);
  const values = r.steps[k];
  for (let row = 0; row < block.height; row++) {
    for (let col = 0; col < block.width; col++) {
      const c = colourOf(scale, values[(block.y + row) * r.width + block.x + col]);
      if (!c) continue;
      const o = (row * block.width + col) * 4;
      data[o] = c[0];
      data[o + 1] = c[1];
      data[o + 2] = c[2];
      data[o + 3] = 255;
    }
  }
  return data;
}

/** The bounds `[west, south, east, north]` of a raster. */
export function boundsOfRaster(r: Raster): [number, number, number, number] {
  const b: [number, number, number, number] = [Infinity, Infinity, -Infinity, -Infinity];
  for (const [x, y] of r.lattice) {
    b[0] = Math.min(b[0], x);
    b[1] = Math.min(b[1], y);
    b[2] = Math.max(b[2], x);
    b[3] = Math.max(b[3], y);
  }
  return b;
}

// --- where a pixel is -----------------------------------------------------------------------

type P = [number, number];

/** Web Mercator in [0, 1], as MapLibre places an image source. */
export function mercator([lon, lat]: P): P {
  const s = Math.sin((lat * Math.PI) / 180);
  return [(lon + 180) / 360, 0.5 - Math.log((1 + s) / (1 - s)) / (4 * Math.PI)];
}

export function lngLat([x, y]: P): P {
  const lat = (Math.atan(Math.sinh(Math.PI * (1 - 2 * y))) * 180) / Math.PI;
  return [x * 360 - 180, lat];
}

/** The point at `(u, v)` of the quad `[tl, tr, br, bl]`, stretched bilinearly. */
export function bilinear(q: P[], u: number, v: number): P {
  const [a, b, c, d] = q;
  return [0, 1].map((i) => (1 - u) * (1 - v) * a[i] + u * (1 - v) * b[i] + u * v * c[i] + (1 - u) * v * d[i]) as P;
}

/** `(u, v)` of `p` in the quad `[tl, tr, br, bl]` (the inverse of `bilinear`), if it is inside. */
export function unbilinear(q: P[], p: P): P | undefined {
  const [a, b, c, d] = q;
  const cross = (s: P, t: P) => s[0] * t[1] - s[1] * t[0];
  const e: P = [b[0] - a[0], b[1] - a[1]];
  const f: P = [d[0] - a[0], d[1] - a[1]];
  const g: P = [a[0] - b[0] + c[0] - d[0], a[1] - b[1] + c[1] - d[1]];
  const h: P = [p[0] - a[0], p[1] - a[1]];
  const k2 = cross(g, f);
  const k1 = cross(e, f) + cross(h, g);
  const k0 = cross(h, e);
  const vs: number[] = [];
  if (Math.abs(k2) < 1e-12 * Math.abs(k1)) vs.push(-k0 / k1);
  else {
    const disc = k1 * k1 - 4 * k0 * k2;
    if (disc < 0) return undefined;
    const w = Math.sqrt(disc);
    vs.push((-k1 - w) / (2 * k2), (-k1 + w) / (2 * k2));
  }
  const eps = 1e-9;
  for (const v of vs) {
    if (!(v >= -eps && v <= 1 + eps)) continue;
    const dx = e[0] + g[0] * v;
    const dy = e[1] + g[1] * v;
    const u = Math.abs(dx) > Math.abs(dy) ? (h[0] - f[0] * v) / dx : (h[1] - f[1] * v) / dy;
    if (u >= -eps && u <= 1 + eps) return [Math.min(1, Math.max(0, u)), Math.min(1, Math.max(0, v))];
  }
  return undefined;
}

function quad(block: Block): P[] {
  // Relative to the first corner: Mercator coordinates of a field differ in the 6th decimal.
  const m = block.corners.map(mercator);
  return m.map(([x, y]) => [x - m[0][0], y - m[0][1]]);
}

/** The pixel `[column, row]` of the raster at `[lon, lat]`, if there is one there. */
export function cellAt(blocksOf: Block[], at: P): [number, number] | undefined {
  const p = mercator(at);
  for (const b of blocksOf) {
    const origin = mercator(b.corners[0]);
    const uv = unbilinear(quad(b), [p[0] - origin[0], p[1] - origin[1]]);
    if (!uv) continue;
    const col = Math.min(b.width - 1, Math.floor(uv[0] * b.width));
    const row = Math.min(b.height - 1, Math.floor(uv[1] * b.height));
    return [b.x + col, b.y + row];
  }
  return undefined;
}

/** The `[lon, lat]` corners (top-left, top-right, bottom-right, bottom-left) of a pixel, as drawn. */
export function cellCorners(blocksOf: Block[], col: number, row: number): P[] | undefined {
  const b = blocksOf.find((b) => col >= b.x && col < b.x + b.width && row >= b.y && row < b.y + b.height);
  if (!b) return undefined;
  const origin = mercator(b.corners[0]);
  const q = quad(b);
  const [u0, u1] = [(col - b.x) / b.width, (col - b.x + 1) / b.width];
  const [v0, v1] = [(row - b.y) / b.height, (row - b.y + 1) / b.height];
  return (
    [
      [u0, v0],
      [u1, v0],
      [u1, v1],
      [u0, v1],
    ] as P[]
  ).map(([u, v]) => {
    const [x, y] = bilinear(q, u, v);
    return lngLat([x + origin[0], y + origin[1]]);
  });
}

/** A value as people read it: 3 to 4 significant digits, no float noise. */
export function valueText(v: number): string {
  if (!Number.isFinite(v)) return "no data";
  if (Number.isInteger(v)) return String(v);
  const a = Math.abs(v);
  if (a >= 1000) return v.toFixed(0);
  if (a >= 100) return v.toFixed(1);
  return String(Number(v.toPrecision(3)));
}

/** A value as a class is read: its name when it has one (`8 clay loam`), else the number. */
export function labelText(v: number, labels?: Record<string, string>): string {
  const name = labels?.[String(v)];
  return name ? `${valueText(v)} ${name}` : valueText(v);
}

/** A scale with the names of its classes, when it is a scale of classes. */
export function withLabels(scale: Scale, labels?: Record<string, string>): Scale {
  return labels && scale.kind === "classes" ? { ...scale, labels } : scale;
}

/** The legend: a swatch per class, or the ramp between the values it is stretched over. */
export function legendHtml(layer: string, scale: Scale, units: string): string {
  const name = `<b>${esc(layer)}</b>`;
  const u = units ? ` ${esc(units)}` : "";
  if (scale.kind === "empty") return `${name} <span>no values: every pixel is nodata</span>`;
  if (scale.kind === "classes") {
    const n = scale.classes.length;
    const items = scale.classes
      .map((c, k) => `<span class="class"><i style="background:${hex(classColour(k, n, scale.stops))}"></i>${esc(labelText(c, scale.labels))}</span>`)
      .join("");
    return `${name} ${items}${u ? `<span>${u}</span>` : ""}`;
  }
  const lo = `${scale.min < scale.lo ? "≤ " : ""}${valueText(scale.lo)}`;
  const hi = `${scale.max > scale.hi ? "≥ " : ""}${valueText(scale.hi)}`;
  const title = `values from ${valueText(scale.min)} to ${valueText(scale.max)}; the colours span the middle 96 %`;
  return `${name} <span>${esc(lo)}</span><i class="ramp" title="${esc(title)}" style="background:linear-gradient(90deg,${(scale.stops ?? RAMP).join(",")})"></i><span>${esc(hi)}${u}</span>`;
}

/** The range of a layer in a few words, as its colours span it: `0.15 – 0.63 mm`, `0 · 1`, `no data`. */
export function rangeText(scale: Scale, units: string): string {
  const u = units ? ` ${units}` : "";
  if (scale.kind === "empty") return "no data";
  if (scale.kind === "classes") return `${scale.classes.map(valueText).join(" · ")}${u}`;
  // The values the colours span, as the legend says them.
  return scale.min === scale.max ? `${valueText(scale.min)}${u}` : `${valueText(scale.lo)} – ${valueText(scale.hi)}${u}`;
}

/** The whole raster at step `k` as RGBA, for a thumbnail. */
export function paintAll(r: Raster, k: number, scale: Scale): Uint8ClampedArray<ArrayBuffer> {
  return paint(r, k, { x: 0, y: 0, width: r.width, height: r.height, corners: [] }, scale);
}
