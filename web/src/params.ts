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

/** Whether a param is better edited over several lines (GeoJSON, long formulas). */
export function multiline(param: Param | undefined, value: unknown): boolean {
  return param?.schema?.type === "object" || (typeof value === "object" && value !== null && !Array.isArray(value));
}
