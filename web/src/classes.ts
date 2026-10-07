// Classes and rates (`core/reclassify@2`): where to cut a map into a few classes, and how much
// of the field and of the product each class takes. Only suggestions and figures for the panel;
// what the engine runs is the table the panel writes.

/** A row of `core/reclassify@2`: `[from (included), to (not included), value]`, `null` for open. */
export type Row = [number | null, number | null, number | null];

/** How to cut: classes of the same area, of equal steps of value, or one per value (zones). */
export type Split = "area" | "steps" | "each";

/** The finite values of a layer's last step, sorted. */
export function sortedValues(steps: Float32Array[]): Float64Array {
  const last = steps[steps.length - 1] ?? new Float32Array();
  const out: number[] = [];
  for (const v of last) if (Number.isFinite(v)) out.push(v);
  return Float64Array.from(out).sort();
}

/** The distinct values when there are only a few whole numbers (zones, classes), else undefined. */
export function wholeValues(sorted: Float64Array, most = 12): number[] | undefined {
  const out: number[] = [];
  for (const v of sorted) {
    if (!Number.isInteger(v)) return undefined;
    if (out[out.length - 1] !== v) out.push(v);
    if (out.length > most) return undefined;
  }
  return out.length ? out : undefined;
}

/** `x` rounded to a step that suits a span (0.03 for an NDVI, 5 for a yield in hundreds). */
export function nice(x: number, span: number): number {
  if (!(span > 0)) return x;
  const step = 10 ** Math.floor(Math.log10(span / 50));
  return Number((Math.round(x / step) * step).toFixed(Math.max(0, -Math.floor(Math.log10(step)))));
}

/** The `n - 1` cut points between `n` classes. */
export function cuts(sorted: Float64Array, n: number, split: Split): number[] {
  if (!sorted.length || n < 2) return [];
  const lo = sorted[0];
  const hi = sorted[sorted.length - 1];
  if (split === "each") {
    const whole = wholeValues(sorted) ?? [];
    return whole.slice(1).map((v, i) => (v + whole[i]) / 2);
  }
  const out: number[] = [];
  for (let k = 1; k < n; k++) {
    const raw = split === "steps" ? lo + ((hi - lo) * k) / n : sorted[Math.min(sorted.length - 1, Math.floor((sorted.length * k) / n))];
    const c = nice(raw, hi - lo);
    if (!out.length || c > out[out.length - 1]) out.push(c);
  }
  return out;
}

/** The table for `cuts` (open at both ends, so every value falls in a class) and the values. */
export function tableOf(cutPoints: number[], values: (number | null)[]): Row[] {
  const n = cutPoints.length + 1;
  return Array.from({ length: n }, (_, k) => [k === 0 ? null : cutPoints[k - 1], k === n - 1 ? null : cutPoints[k], values[k] ?? k + 1] as Row);
}

/** A table as the panel edits it: its rows read from `[min, max, value]` lists or objects. */
export function readTable(value: unknown): Row[] {
  if (!Array.isArray(value)) return [];
  return value.map((r) => {
    if (Array.isArray(r)) return [r[0] ?? null, r[1] ?? null, r[2] ?? null] as Row;
    const o = (r ?? {}) as { min?: number | null; max?: number | null; value?: number | null };
    return [o.min ?? null, o.max ?? null, o.value ?? null] as Row;
  });
}

/** The same table with the cut between row `k` and row `k + 1` moved to `to`. */
export function moveCut(rows: Row[], k: number, to: number): Row[] {
  return rows.map((r, i) => (i === k ? [r[0], to, r[2]] : i === k + 1 ? [to, r[1], r[2]] : r));
}

/** The same table with its values in reverse order: more where it was less. */
export function flip(rows: Row[]): Row[] {
  const values = rows.map((r) => r[2]).reverse();
  return rows.map((r, i) => [r[0], r[1], values[i]]);
}

/** How many pixels fall in each row (`[min, max)`). */
export function counts(sorted: Float64Array, rows: Row[]): number[] {
  return rows.map(([lo, hi]) => {
    let c = 0;
    for (const v of sorted) if ((lo === null || v >= lo) && (hi === null || v < hi)) c++;
    return c;
  });
}

/** The area of a pixel in hectares, from a resolution in metres (`10m`); undefined in degrees. */
export function pixelHectares(resolution: string | undefined): number | undefined {
  const m = /^\s*([0-9.]+)\s*m\s*$/.exec(resolution ?? "");
  return m ? (Number(m[1]) ** 2) / 10000 : undefined;
}

/** What a total of a rate in `units` over hectares is in: `kg/ha` gives `kg`; undefined otherwise. */
export function totalUnits(units: string | undefined): string | undefined {
  const m = /^(.+)\/ha$/.exec((units ?? "").trim());
  return m ? m[1] : undefined;
}
