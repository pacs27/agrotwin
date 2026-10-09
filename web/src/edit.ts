// A shape param (a shape's `geometry`, a cut's `boundary`, drawn lines or points) edited on the
// map: a handle on each corner (or point), which moves it, and on a polygon or a line one halfway
// along each side, which becomes a new corner when dragged. The value keeps the form it was
// written in (a geometry, a Feature or a FeatureCollection of them); only its positions change.
// The engine reads it again on the change.

type Ring = number[][];

/** Where a corner is: geometry `g` of the value, part `p` of it (a polygon, a line, a point), path `r` (a ring), corner `i`. */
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

const TYPES = ["Polygon", "MultiPolygon", "LineString", "MultiLineString", "Point", "MultiPoint"];

/** The geometries in a value, in order; nothing when it is not one the map draws. */
function geometries(value: unknown): Geom[] {
  if (!value || typeof value !== "object") return [];
  const v = value as { type?: string; geometry?: unknown; features?: unknown[] };
  if (v.type && TYPES.includes(v.type)) return [v as Geom];
  if (v.type === "Feature") return geometries(v.geometry);
  if (v.type === "FeatureCollection" && Array.isArray(v.features)) return v.features.flatMap(geometries);
  return [];
}

/** One path of a geometry as the map edits it: its corners, whether it closes, and how to write it back. */
interface Path {
  corners: Ring;
  closed: boolean;
  /** The fewest corners it keeps. */
  min: number;
  set(cs: Ring): void;
}

const isRing = (r: unknown): r is Ring => Array.isArray(r) && r.every((p) => Array.isArray(p) && p.length >= 2);

/** The paths of a geometry as `[part][path]`; undefined when its coordinates are not as its type says. */
function pathsOf(g: Geom): Path[][] | undefined {
  const c = g.coordinates as unknown[];
  if (!Array.isArray(c)) return undefined;
  const ring = (r: Ring): Path => ({
    corners: r.slice(0, -1),
    closed: true,
    min: 3,
    set: (cs) => void r.splice(0, r.length, ...cs, [...cs[0]]),
  });
  const line = (l: Ring): Path => ({ corners: l, closed: false, min: 2, set: (cs) => void l.splice(0, l.length, ...cs) });
  const rings = (rs: unknown) => (Array.isArray(rs) && rs.every((r) => isRing(r) && r.length >= 4) ? (rs as Ring[]).map(ring) : undefined);
  const all = <T,>(xs: (T | undefined)[]) => (xs.every((x) => x !== undefined) ? (xs as T[]) : undefined);
  switch (g.type) {
    case "Polygon":
      return all([rings(c)]);
    case "MultiPolygon":
      return all(c.map(rings));
    case "LineString":
      return isRing(c) && c.length >= 2 ? [[line(c)]] : undefined;
    case "MultiLineString":
      return all(c.map((l) => (isRing(l) && l.length >= 2 ? [line(l)] : undefined)));
    case "Point":
      return c.length >= 2 ? [[{ corners: [c as number[]], closed: false, min: 1, set: (cs) => void (g.coordinates = cs[0]) }]] : undefined;
    case "MultiPoint":
      return isRing(c) && c.length > 0 ? c.map((p, k) => [{ corners: [p], closed: false, min: 1, set: (cs) => void (c[k] = cs[0]) }]) : undefined;
  }
  return undefined;
}

/** Whether the map can edit `value`: polygons, lines or points, each of them whole. */
export function editable(value: unknown): boolean {
  const gs = geometries(value);
  return gs.length > 0 && gs.every((g) => pathsOf(g) !== undefined);
}

/** The handles of a value: every corner, and the middle of every side of a polygon or a line. */
export function handles(value: unknown): Handle[] {
  const out: Handle[] = [];
  geometries(value).forEach((geom, g) =>
    (pathsOf(geom) ?? []).forEach((paths, p) =>
      paths.forEach(({ corners: cs, closed }, r) => {
        cs.forEach((c, i) => {
          out.push({ kind: "vertex", g, p, r, i, at: [c[0], c[1]] });
          const d = closed ? cs[(i + 1) % cs.length] : cs[i + 1];
          if (d) out.push({ kind: "mid", g, p, r, i, at: [(c[0] + d[0]) / 2, (c[1] + d[1]) / 2] });
        });
      }),
    ),
  );
  return out;
}

/** A copy of `value` with path `c` replaced by what `f` makes of its corners (a ring closed again here). */
function withPath(value: unknown, c: Corner, f: (cs: Ring, min: number) => Ring): unknown {
  const copy = structuredClone(value);
  const geom = geometries(copy)[c.g];
  const path = geom && pathsOf(geom)?.[c.p]?.[c.r];
  if (path) path.set(f(path.corners, path.min));
  return copy;
}

const round = (v: number) => Math.round(v * 1e6) / 1e6;
const point = (at: [number, number]) => [round(at[0]), round(at[1])];

/** Corner `c` moved to `at`. */
export function moveCorner(value: unknown, c: Corner, at: [number, number]): unknown {
  return withPath(value, c, (cs) => cs.map((x, i) => (i === c.i ? point(at) : x)));
}

/** A new corner at `at` on the side after corner `c`; it is corner `c.i + 1` then. */
export function insertCorner(value: unknown, c: Corner, at: [number, number]): unknown {
  return withPath(value, c, (cs) => [...cs.slice(0, c.i + 1), point(at), ...cs.slice(c.i + 1)]);
}

/** Corner `c` dropped; a ring keeps 3 corners, a line 2 and points 1, so then nothing changes. */
export function removeCorner(value: unknown, c: Corner): unknown {
  const geom = geometries(value)[c.g];
  if (geom?.type === "MultiPoint") {
    const copy = structuredClone(value);
    const pts = geometries(copy)[c.g].coordinates as Ring;
    if (pts.length > 1) pts.splice(c.p, 1);
    return copy;
  }
  return withPath(value, c, (cs, min) => (cs.length > min ? cs.filter((_, i) => i !== c.i) : cs));
}

/** The geometry to draw for a value: its geometries as one, of their kind. */
export function outline(value: unknown): Geom | undefined {
  const gs = geometries(value);
  if (!gs.length) return undefined;
  if (gs.length === 1) return gs[0];
  const of = (one: string, many: string) => gs.flatMap((g) => (g.type === one ? [g.coordinates] : g.type === many ? (g.coordinates as unknown[]) : []));
  if (gs.every((g) => g.type.endsWith("Polygon"))) return { type: "MultiPolygon", coordinates: of("Polygon", "MultiPolygon") };
  if (gs.every((g) => g.type.endsWith("LineString"))) return { type: "MultiLineString", coordinates: of("LineString", "MultiLineString") };
  if (gs.every((g) => g.type.endsWith("Point"))) return { type: "MultiPoint", coordinates: of("Point", "MultiPoint") };
  return { type: "GeometryCollection", coordinates: undefined, geometries: gs } as Geom;
}

/** The param of a node the map edits: its `geometry` (a shape), else its `boundary` (a cut, a source). */
export function editParam(node: { params?: Record<string, unknown> } | undefined): "geometry" | "boundary" | undefined {
  if (editable(node?.params?.geometry)) return "geometry";
  if (editable(node?.params?.boundary)) return "boundary";
  return undefined;
}
