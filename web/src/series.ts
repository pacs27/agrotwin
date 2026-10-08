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
 * The series as an SVG path in a `w` by `h` box: each line as `M…L…` (a gap where a value is
 * missing), y up, over the series' own extent. One path per line, in order.
 */
export function paths(s: Series, w: number, h: number): string[] {
  const span = extent(s);
  if (!span) return s.lines.map(() => "");
  const [lo, hi] = span;
  const n = s.times.length;
  const x = (i: number) => (n > 1 ? (i * w) / (n - 1) : w / 2);
  const y = (v: number) => (hi > lo ? h - ((v - lo) * h) / (hi - lo) : h / 2);
  return s.lines.map((l) => {
    let d = "";
    let pen = false;
    l.values.forEach((v, i) => {
      if (!Number.isFinite(v)) return void (pen = false);
      d += `${pen ? "L" : "M"}${x(i).toFixed(1)},${y(v).toFixed(1)}`;
      pen = true;
    });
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
