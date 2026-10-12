// A param as the inspector shows it in a text box, and the text read back as the engine reads it.
// The engine normalizes every spelling (`daily`, `0, 0, 40, 20`); the editor only sends the value.

import type { Param } from "./api";

/** The text a box shows for a value. */
export function show(value: unknown): string {
  if (value === undefined || value === null) return "";
  if (typeof value === "string") return value;
  return JSON.stringify(value);
}

/**
 * What a box's text sends: nothing when empty, the text itself for a string param, and otherwise
 * JSON when it parses (`3`, `[0, 0, 30, 20]`, a GeoJSON object) or the text as written for the
 * engine to read (`0, 0, 30, 20`).
 */
export function read(text: string, param: Param | undefined): unknown {
  const t = text.trim();
  if (!t) return undefined;
  if (param?.schema?.type === "string") return t;
  try {
    return JSON.parse(t);
  } catch {
    return t;
  }
}

/** A short hint for an empty box: an example, or the default. */
export function placeholder(param: Param | undefined): string {
  if (!param) return "";
  if (param.default !== undefined) return `${show(param.default)} (default)`;
  const example = param.schema?.examples?.[0] ?? param.schema?.enum?.[0];
  return example === undefined ? "" : `e.g. ${show(example)}`;
}

/** Whether a param is better edited over several lines (GeoJSON, long formulas, a Data setting's
 * record or table, whose schema type is `["object", "array"]`). */
export function multiline(param: Param | undefined, value: unknown): boolean {
  return String(param?.schema?.type ?? "").includes("object") || (typeof value === "object" && value !== null && !Array.isArray(value));
}

/**
 * The control a param is edited with, from its schema: a list for words and examples, a slider for
 * a number between two bounds, metres as a number, a time as a choice before the run or a date,
 * rows for a table. A text box only when nothing better fits.
 */
export type Widget =
  | { kind: "choice"; options: Option[] }
  | { kind: "slider"; min: number; max: number; step: number }
  | { kind: "number"; min?: number; max?: number; integer: boolean }
  | { kind: "length"; unit: "m" | "m2"; negative: boolean; options: Option[] }
  | { kind: "time"; options: Option[] }
  | { kind: "units"; from?: string }
  | { kind: "variable" }
  | { kind: "numbers" }
  | { kind: "table" }
  | { kind: "text" };

export interface Option {
  value: string;
  label: string;
}

export function widgetOf(p: Param): Widget {
  const s = p.schema ?? {};
  const examples = (s.examples ?? []).filter((e): e is string => typeof e === "string");
  if (s.enum?.length) return { kind: "choice", options: s.enum.map((v) => ({ value: String(v), label: choiceWords(p.name, String(v)) })) };
  if (p.name === "variable" && s.type === "string") return { kind: "variable" };
  if (s.format === "ucum") {
    const from = s["x-convertible-from"];
    return { kind: "units", from: typeof from === "string" ? from : undefined };
  }
  if (Array.isArray(s.anyOf) && examples.includes("now")) {
    return { kind: "time", options: examples.filter((e) => e.startsWith("now")).map((e) => ({ value: e, label: timeWords(e) })) };
  }
  const pattern = typeof s.pattern === "string" ? s.pattern : "";
  const length = /^\^(-\?)?\[0-9\.\]\+(m2?)\$$/.exec(pattern);
  if (length) {
    const unit = length[2] as "m" | "m2";
    return { kind: "length", unit, negative: !!length[1], options: examples.map((e) => ({ value: e, label: choiceWords(p.name, e) })) };
  }
  if (s.type === "number" || s.type === "integer") {
    const min = num(s.minimum) ?? num(s.exclusiveMinimum);
    const max = num(s.maximum);
    const integer = s.type === "integer";
    if (min !== undefined && max !== undefined) {
      const step = integer || max - min >= 20 ? 1 : (max - min) / 100;
      return { kind: "slider", min, max, step };
    }
    return { kind: "number", min, max, integer };
  }
  if (s.type === "array") {
    const items = (s.items ?? {}) as { type?: string };
    if (items.type === "number") return { kind: "numbers" };
    if (items.type === "array") return { kind: "table" };
  }
  if (s.type === "string" && examples.length) {
    return { kind: "choice", options: examples.map((e) => ({ value: e, label: choiceWords(p.name, e) })) };
  }
  return { kind: "text" };
}

function num(v: unknown): number | undefined {
  return typeof v === "number" ? v : undefined;
}

const DURATION_WORDS: Record<string, [string, string]> = {
  Y: ["year", "years"],
  M: ["month", "months"],
  W: ["week", "weeks"],
  D: ["day", "days"],
  TH: ["hour", "hours"],
  TM: ["minute", "minutes"],
  TS: ["second", "seconds"],
};

/** `P1D` → `1 day`, `PT12M` → `12 minutes`; anything else as written. */
export function durationWords(d: string): string {
  const m = /^P(T?)(\d+)([YMWDHS])$/.exec(d);
  const words = m && DURATION_WORDS[`${m[1]}${m[3]}`];
  if (!m || !words) return d;
  return `${m[2]} ${m[2] === "1" ? words[0] : words[1]}`;
}

/** `now` → `When it runs`, `now-P30D` → `30 days before it runs`; a date as written. */
export function timeWords(t: string): string {
  if (t === "now") return "When it runs (now)";
  const m = /^now-(P.+)$/.exec(t);
  return m ? `${durationWords(m[1])} before it runs` : t;
}

const CRS_WORDS: Record<string, string> = {
  "EPSG:4326": "WGS 84, longitude / latitude",
  "EPSG:3857": "Web Mercator",
  "EPSG:25829": "ETRS89 / UTM zone 29N",
  "EPSG:25830": "ETRS89 / UTM zone 30N",
  "EPSG:25831": "ETRS89 / UTM zone 31N",
  "EPSG:32630": "WGS 84 / UTM zone 30N",
};

const WORDS: Record<string, string> = {
  // How values are filled or resampled.
  ffill: "Keep the last value",
  linear: "Linear between values",
  uniform: "Spread evenly",
  constant: "The same value",
  nearest: "Nearest",
  bilinear: "Smooth (bilinear)",
  idw: "Inverse distance (IDW)",
  kriging: "Kriging",
  // Statistics.
  mean: "Mean",
  sum: "Sum",
  min: "Minimum",
  max: "Maximum",
  count: "Count",
  median: "Median",
  std: "Standard deviation",
  range: "Range (max − min)",
  last: "Last reading",
  // Other words.
  space: "Over the area (one value per zone)",
  time: "Over time (one value per period)",
  zones: "Per zone",
  iqr: "Remove outliers (IQR)",
  none: "None",
  clouds: "Hide clouds",
  both: "Both",
  any: "Any",
  ascending: "Ascending orbit",
  descending: "Descending orbit",
  landsat: "Landsat",
  sentinel2: "Sentinel-2",
  // Bands and products.
  nir: "Near infrared (NIR)",
  nir08: "Near infrared, narrow (NIR 0.8 µm)",
  swir16: "Shortwave infrared 1.6 µm",
  swir22: "Shortwave infrared 2.2 µm",
  rededge1: "Red edge 1",
  rededge2: "Red edge 2",
  rededge3: "Red edge 3",
  vh_vv: "VH / VV ratio",
  rvi: "Radar vegetation index (RVI)",
  tmax: "Maximum temperature",
  tmin: "Minimum temperature",
  rain: "Rain",
  surface: "Surface height (DSM)",
};

/** Indices and bands written in capitals. */
const ACRONYMS = new Set(["ndvi", "ndmi", "ndwi", "gndvi", "evi", "savi", "vv", "vh", "ndre"]);

/** A value of a list in plain words: `P1D` → `1 day`, `ffill` → `Keep the last value`, `ndvi` → `NDVI`. */
export function choiceWords(name: string, value: string): string {
  if (name === "freq") return capital(freqWordsOf(value));
  if (/^P(T?)\d+[YMWDHS]$/.test(value)) return durationWords(value);
  if (CRS_WORDS[value]) return `${CRS_WORDS[value]} (${value})`;
  if (WORDS[value]) return WORDS[value];
  const pct = /^p(\d{1,2})$/.exec(value);
  if (pct) return pct[1] === "50" ? "Median (p50)" : `${pct[1]}th percentile (p${pct[1]})`;
  const length = /^(-?[0-9.]+)(m2|m|deg)$/.exec(value);
  if (length) return length[2] === "deg" ? `${length[1]}°` : `${length[1]} ${length[2] === "m2" ? "m²" : "m"}`;
  if (value === "1") return "No units";
  if (value === "Cel") return "°C";
  if (ACRONYMS.has(value)) return value.toUpperCase();
  return capital(value.replace(/_/g, " "));
}

function freqWordsOf(d: string): string {
  const w = durationWords(d);
  return w === d ? d : w.startsWith("1 ") ? `every ${w.slice(2)}` : `every ${w}`;
}

function capital(s: string): string {
  return s.charAt(0).toUpperCase() + s.slice(1);
}

/** The number in `10m`, `-5m` or `500m2`, or undefined. */
export function lengthNumber(value: unknown): number | undefined {
  if (typeof value === "number") return value;
  if (typeof value !== "string") return undefined;
  const m = /^(-?[0-9.]+)m2?$/.exec(value.trim());
  return m ? Number(m[1]) : undefined;
}
