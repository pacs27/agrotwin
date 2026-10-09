// Shapes (fields and parts of them, lines, points) as the editor shows them: which ports take one, where a
// shape is, and what it is in words. The geometry is the engine's (`spec.shape`); this file only
// reads it back.

import type { Geometry, OpDoc, Spec } from "./api";

export function isShape(spec: Spec | undefined): boolean {
  return spec?.kind === "shape";
}

/** Whether input `name` of `op` takes a shape. */
export function takesShape(op: OpDoc | undefined, name: string): boolean {
  return !!op?.inputs.shapes?.includes(name);
}

/** Whether `op` always gives a shape. */
export function givesShape(op: OpDoc | undefined): boolean {
  return !!op && op.kinds.length === 1 && op.kinds[0] === "shape";
}

/** The param that holds a field as GeoJSON: a shape's `geometry`, a connector's `boundary`. */
export function geometryParam(op: OpDoc | undefined): string | undefined {
  return op?.params.find((p) => p.name === "geometry" || p.name === "boundary")?.name;
}

/** What a shape is made of: areas, lines or points. */
export type ShapeKind = "area" | "line" | "point";

export function shapeKind(g: Geometry): ShapeKind {
  if (g.type === "LineString" || g.type === "MultiLineString") return "line";
  if (g.type === "Point" || g.type === "MultiPoint") return "point";
  return "area";
}

/** The ops that draw a shape on the map, and what each draws. */
export const DRAWN: Record<string, ShapeKind> = {
  "core/shape@1": "area",
  "core/lines@1": "line",
  "core/points@1": "point",
};

/** Every path of a geometry: each ring of each polygon, each line, or each point as a path of one. */
export function pathsOf(g: Geometry): number[][][] {
  switch (g.type) {
    case "Polygon":
      return g.coordinates as number[][][];
    case "MultiPolygon":
      return (g.coordinates as number[][][][]).flat();
    case "LineString":
      return [g.coordinates as number[][]];
    case "MultiLineString":
      return g.coordinates as number[][][];
    case "Point":
      return [[g.coordinates as number[]]];
    case "MultiPoint":
      return (g.coordinates as number[][]).map((p) => [p]);
  }
  return [];
}

/** `[west, south, east, north]` of a geometry. */
export function boundsOf(g: Geometry): [number, number, number, number] {
  const b: [number, number, number, number] = [Infinity, Infinity, -Infinity, -Infinity];
  for (const path of pathsOf(g)) {
    for (const [x, y] of path) {
      b[0] = Math.min(b[0], x);
      b[1] = Math.min(b[1], y);
      b[2] = Math.max(b[2], x);
      b[3] = Math.max(b[3], y);
    }
  }
  return b;
}

const plural = (n: number, one: string) => `${n} ${one}${n === 1 ? "" : "s"}`;

/** A shape in words: `a polygon of 4 corners`, `2 polygons`, `a line of 3 corners`, `5 points`. */
export function shapeWords(g: Geometry): string {
  if (g.type === "Point") return "a point";
  if (g.type === "MultiPoint") return plural((g.coordinates as number[][]).length, "point");
  if (g.type === "LineString") return `a line of ${(g.coordinates as number[][]).length} corners`;
  if (g.type === "MultiLineString") return plural((g.coordinates as number[][][]).length, "line");
  const ps = g.type === "Polygon" ? [g.coordinates as number[][][]] : (g.coordinates as number[][][][]);
  if (ps.length !== 1) return `${ps.length} polygons`;
  const corners = ps[0][0].length - 1;
  const holes = ps[0].length - 1;
  return `a polygon of ${corners} corners${holes ? `, with ${holes} hole${holes === 1 ? "" : "s"}` : ""}`;
}

/**
 * The GeoJSON in a file's text, as the editor sends it (the engine reads a Feature or a
 * FeatureCollection as its geometry), or why it is not GeoJSON.
 */
export function readGeoJson(text: string): { value: unknown } | { why: string } {
  let value: unknown;
  try {
    value = JSON.parse(text);
  } catch {
    return { why: "the file is not JSON: export the field as GeoJSON" };
  }
  if (typeof value !== "object" || value === null || !("type" in value)) {
    return { why: "the file is not GeoJSON: it has no `type`" };
  }
  return { value };
}
