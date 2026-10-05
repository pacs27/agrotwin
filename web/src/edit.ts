// A polygon param (a shape's `geometry`, a cut's `boundary`) edited on the map: a handle on each
// corner, which moves it, and one halfway along each side, which becomes a new corner when dragged.
// The value keeps the form it was written in (a Polygon, a MultiPolygon, a Feature or a
// FeatureCollection of them); only its corners change. The engine reads it again on the change.

type Ring = number[][];

/** Where a corner is: geometry `g` of the value, polygon `p` of it, ring `r`, corner `i`. */
export interface Corner {
  g: number;
  p: number;
  r: number;
  i: number;
}

/** A handle on the map: a corner, or the middle of the side from corner `i` to the next. */
export interface Handle extends Corner {
  kind: "vertex" | "mid";
  at: [number, number];
}

type Geom = { type: string; coordinates: unknown };

/** The (Multi)Polygon geometries in a value, in order; nothing when it is not one. */
function geometries(value: unknown): Geom[] {
  if (!value || typeof value !== "object") return [];
  const v = value as { type?: string; geometry?: unknown; features?: unknown[] };
  if (v.type === "Polygon" || v.type === "MultiPolygon") return [v as Geom];
  if (v.type === "Feature") return geometries(v.geometry);
  if (v.type === "FeatureCollection" && Array.isArray(v.features)) return v.features.flatMap(geometries);
  return [];
}

function polygonsOf(g: Geom): Ring[][] {
  return (g.type === "Polygon" ? [g.coordinates] : g.coordinates) as Ring[][];
}

/** Whether the map can edit `value`: a polygon or several, every ring closed and of 3 corners or more. */
export function editable(value: unknown): boolean {
  const gs = geometries(value);
  return (
    gs.length > 0 &&
    gs.every((g) => {
      const ps = polygonsOf(g);
      return Array.isArray(ps) && ps.every((rs) => Array.isArray(rs) && rs.every((r) => Array.isArray(r) && r.length >= 4));
    })
  );
}

/** The corners of a closed ring, without the closing one. */
function corners(ring: Ring): Ring {
  return ring.slice(0, -1);
}

/** The handles of a value: every corner, and the middle of every side. */
export function handles(value: unknown): Handle[] {
  const out: Handle[] = [];
  geometries(value).forEach((geom, g) =>
    polygonsOf(geom).forEach((rings, p) =>
      rings.forEach((ring, r) => {
        const cs = corners(ring);
        cs.forEach((c, i) => {
          const d = cs[(i + 1) % cs.length];
          out.push({ kind: "vertex", g, p, r, i, at: [c[0], c[1]] });
          out.push({ kind: "mid", g, p, r, i, at: [(c[0] + d[0]) / 2, (c[1] + d[1]) / 2] });
        });
      }),
    ),
  );
  return out;
}

/** A copy of `value` with ring `c` replaced by what `f` makes of its corners (closed again here). */
function withRing(value: unknown, c: Corner, f: (cs: Ring) => Ring): unknown {
  const copy = structuredClone(value);
  const geom = geometries(copy)[c.g];
  if (!geom) return copy;
  const ring = polygonsOf(geom)[c.p]?.[c.r];
  if (!ring) return copy;
  const cs = f(corners(ring));
  ring.splice(0, ring.length, ...cs, [...cs[0]]);
  return copy;
}

const round = (v: number) => Math.round(v * 1e6) / 1e6;
const point = (at: [number, number]) => [round(at[0]), round(at[1])];

/** Corner `c` moved to `at`. */
export function moveCorner(value: unknown, c: Corner, at: [number, number]): unknown {
  return withRing(value, c, (cs) => cs.map((x, i) => (i === c.i ? point(at) : x)));
}

/** A new corner at `at` on the side after corner `c`; it is corner `c.i + 1` then. */
export function insertCorner(value: unknown, c: Corner, at: [number, number]): unknown {
  return withRing(value, c, (cs) => [...cs.slice(0, c.i + 1), point(at), ...cs.slice(c.i + 1)]);
}

/** Corner `c` dropped; a ring keeps 3 corners at least, so then nothing changes. */
export function removeCorner(value: unknown, c: Corner): unknown {
  return withRing(value, c, (cs) => (cs.length > 3 ? cs.filter((_, i) => i !== c.i) : cs));
}

/** The geometry to draw for a value: its (Multi)Polygons as one. */
export function outline(value: unknown): Geom | undefined {
  const gs = geometries(value);
  if (!gs.length) return undefined;
  if (gs.length === 1) return gs[0];
  return { type: "MultiPolygon", coordinates: gs.flatMap(polygonsOf) };
}

/** The param of a node the map edits: its `geometry` (a shape), else its `boundary` (a cut, a source). */
export function editParam(node: { params?: Record<string, unknown> } | undefined): "geometry" | "boundary" | undefined {
  if (editable(node?.params?.geometry)) return "geometry";
  if (editable(node?.params?.boundary)) return "boundary";
  return undefined;
}
