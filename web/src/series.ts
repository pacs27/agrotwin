// A step's values through time, as a chart draws them: one line per zone of a summary, or the
// field's mean of a map with the 10th to 90th percentile of its pixels around it. Nothing here
// computes a result: the engine gave every time (`/api/view`, `/api/run`), this only reads them.

import type { Raster } from "./raster";

export interface Line {
  name: string;
  values: number[];
}

export interface Series {
  times: string[];
  lines: Line[];
  /** The 10th and 90th percentile of a map's pixels at each time, around its mean. */
  band?: { lo: number[]; hi: number[] };
}

/** The value below which a share `p` (0..1) of `sorted` lies, between its two nearest values. */
function quantile(sorted: number[], p: number): number {
  if (!sorted.length) return NaN;
  const at = p * (sorted.length - 1);
  const i = Math.floor(at);
  return i + 1 < sorted.length ? sorted[i] + (sorted[i + 1] - sorted[i]) * (at - i) : sorted[i];
}

/** A map through time as its mean and its 10th–90th percentile band; none for a map of one time. */
export function ofRaster(raster: Raster): Series | undefined {
  const times = raster.times;
  if (raster.steps.length < 2 || times.some((t) => !t)) return undefined;
  const mean: number[] = [];
  const lo: number[] = [];
  const hi: number[] = [];
  for (const step of raster.steps) {
    const values = Array.from(step).filter(Number.isFinite).sort((a, b) => a - b);
    mean.push(values.length ? values.reduce((a, b) => a + b, 0) / values.length : NaN);
    lo.push(quantile(values, 0.1));
    hi.push(quantile(values, 0.9));
  }
  const name = raster.step === 0 ? "mean of the points" : "mean of the field";
  return { times: times as string[], lines: [{ name, values: mean }], band: { lo, hi } };
}

/**
 * A summary through time (`/api/run`: `width` values per time, one per zone, time after time) as
 * one line per zone, named by `names` (`zone 1`...); none for a summary of one time.
 */
export function ofZones(width: number, times: string[], values: (number | null)[], names: string[]): Series | undefined {
  if (times.length < 2 || !width || values.length !== width * times.length) return undefined;
  const lines = Array.from({ length: width }, (_, z) => ({
    name: names[z] ?? `zone ${z + 1}`,
    values: times.map((_, t) => values[t * width + z] ?? NaN),
  }));
  return { times, lines };
}

/** The lowest and highest value of a series, its band included; none when it has no number. */
export function extent(s: Series): [number, number] | undefined {
  let lo = Infinity;
  let hi = -Infinity;
  const all = [...s.lines.map((l) => l.values), ...(s.band ? [s.band.lo, s.band.hi] : [])];
  for (const values of all) {
    for (const v of values) {
      if (!Number.isFinite(v)) continue;
      lo = Math.min(lo, v);
      hi = Math.max(hi, v);
    }
  }
  return lo <= hi ? [lo, hi] : undefined;
}

/** The index of the time of `times` nearest to `at` (ISO 8601); none when `at` is not one. */
export function nearest(times: (string | undefined)[], at: string | undefined): number | undefined {
  const t = at ? Date.parse(at) : NaN;
  if (!Number.isFinite(t)) return undefined;
  let best: number | undefined;
  let gap = Infinity;
  times.forEach((s, i) => {
    const d = s ? Math.abs(Date.parse(s) - t) : Infinity;
    if (d < gap) [best, gap] = [i, d];
  });
  return best;
}

/**
 * How a series is drawn: a line for a state (soil water, NDVI, a temperature), bars for an amount
 * over each time (the rain of a day, its irrigation), an area for a quantity piling up (water so far).
 */
export type Kind = "line" | "bars" | "area";

/**
 * How a variable is drawn unless the user chose: bars when the catalog adds it up over time (CF
 * `cell_methods` `time: sum`: rain, ET, irrigation), else a line.
 */
export function kindFor(time: string | undefined): Kind {
  return time === "sum" ? "bars" : "line";
}

/** The values an axis spans: the series' extent, from 0 for bars and areas (they stand on it). */
export function span(s: Series, kind: Kind = "line"): [number, number] | undefined {
  const e = extent(s);
  if (!e || kind === "line") return e;
  return [Math.min(e[0], 0), Math.max(e[1], 0)];
}

/** Where time `i` of `n` is across a box `w` wide: a line runs edge to edge, a bar sits in its slot. */
export function xAt(kind: Kind, i: number, n: number, w: number): number {
  if (kind === "bars") return ((i + 0.5) * w) / Math.max(1, n);
  return n > 1 ? (i * w) / (n - 1) : w / 2;
}

/** The time of `n` drawn at `px` across a box `w` wide (the inverse of `xAt`, clamped). */
export function indexAt(kind: Kind, px: number, n: number, w: number): number {
  const k = kind === "bars" ? Math.floor((px / w) * n) : Math.round((px / w) * (n - 1));
  return Math.min(n - 1, Math.max(0, k));
}

/**
 * The series as SVG paths in a `w` by `h` box, y up over `lo`..`hi` (by default its `span`), one
 * per line in order. A line is `M…L…` with a gap where a value is missing; an area the same
 * closed down to 0; bars a rectangle a time from 0, the lines' bars side by side in each slot.
 */
export function paths(s: Series, w: number, h: number, kind: Kind = "line", range = span(s, kind)): string[] {
  if (!range) return s.lines.map(() => "");
  const [lo, hi] = range;
  const n = s.times.length;
  const f = (v: number) => v.toFixed(1);
  const x = (i: number) => xAt(kind, i, n, w);
  const y = (v: number) => (hi > lo ? h - ((v - lo) * h) / (hi - lo) : h / 2);
  const y0 = y(Math.min(hi, Math.max(lo, 0)));
  if (kind === "bars") {
    const slot = w / Math.max(1, n);
    const inner = slot >= 3 ? slot * 0.8 : slot;
    const bw = inner / s.lines.length;
    return s.lines.map((l, z) =>
      l.values
        .map((v, i) => {
          if (!Number.isFinite(v) || v === 0) return "";
          const left = i * slot + (slot - inner) / 2 + z * bw;
          return `M${f(left)},${f(y0)}V${f(y(v))}H${f(left + bw)}V${f(y0)}Z`;
        })
        .join(""),
    );
  }
  return s.lines.map((l) => {
    let d = "";
    let run: number[] = [];
    const close = () => {
      if (run.length && kind === "area") d += `L${f(x(run[run.length - 1]))},${f(y0)}L${f(x(run[0]))},${f(y0)}Z`;
      run = [];
    };
    l.values.forEach((v, i) => {
      if (!Number.isFinite(v)) return close();
      d += `${run.length ? "L" : "M"}${f(x(i))},${f(y(v))}`;
      run.push(i);
    });
    close();
    return d;
  });
}

/** About `n` round values from `lo` to `hi` for an axis (1, 2, 2.5 or 5 times a power of ten apart). */
export function ticks(lo: number, hi: number, n = 4): number[] {
  if (!(hi > lo)) return Number.isFinite(lo) ? [lo] : [];
  const raw = (hi - lo) / n;
  const pow = 10 ** Math.floor(Math.log10(raw));
  const step = [1, 2, 2.5, 5, 10].map((k) => k * pow).find((s) => s >= raw) ?? 10 * pow;
  const out: number[] = [];
  for (let v = Math.ceil(lo / step) * step; v <= hi + step * 1e-9; v += step) out.push(Number(v.toPrecision(12)));
  return out;
}

/** The first time of each month among `times` (by UTC), as its index and its month's short name. */
export function months(times: string[]): { index: number; label: string }[] {
  const names = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
  const out: { index: number; label: string }[] = [];
  let last = "";
  times.forEach((t, index) => {
    const month = t.slice(0, 7);
    if (month === last) return;
    last = month;
    const m = Number(t.slice(5, 7));
    out.push({ index, label: m === 1 || !out.length ? `${names[m - 1]} ${t.slice(0, 4)}` : names[m - 1] });
  });
  return out;
}
