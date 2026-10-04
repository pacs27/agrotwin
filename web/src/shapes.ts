// Shapes (fields and parts of them) as the editor shows them: which ports take one, where a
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

function polygons(g: Geometry): number[][][][] {
  return g.type === "Polygon" ? [g.coordinates as number[][][]] : (g.coordinates as number[][][][]);
}

/** `[west, south, east, north]` of a geometry. */
export function boundsOf(g: Geometry): [number, number, number, number] {
  const b: [number, number, number, number] = [Infinity, Infinity, -Infinity, -Infinity];
  for (const p of polygons(g)) {
    for (const ring of p) {
      for (const [x, y] of ring) {
        b[0] = Math.min(b[0], x);
        b[1] = Math.min(b[1], y);
        b[2] = Math.max(b[2], x);
        b[3] = Math.max(b[3], y);
      }
    }
  }
  return b;
}

/** A shape in words: `a polygon of 4 corners`, `2 polygons`. */
export function shapeWords(g: Geometry): string {
  const ps = polygons(g);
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
