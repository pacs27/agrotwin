// Measuring on the map: a distance along the points clicked, or the area they close. Lengths and
// areas are on the sphere (the earth's mean radius), so they hold at any latitude and zoom.

import type { GeoJSONSource, Map as MapLibre } from "maplibre-gl";

/** The earth's mean radius in metres. */
const R = 6_371_008.8;
const rad = (d: number) => (d * Math.PI) / 180;

/** What is measured: the length of a path, or the area of the polygon it closes. */
export type MeasureKind = "distance" | "area";

/** What the points clicked so far measure; `area` only for an area of three points or more. */
export interface Measured {
  kind: MeasureKind;
  points: number;
  /** Metres along the path (for an area, around it). */
  length: number;
  /** Square metres. */
  area?: number;
}

/** The great-circle distance between two points (lng, lat) in metres. */
export function distance(a: number[], b: number[]): number {
  const dlat = rad(b[1] - a[1]);
  const dlng = rad(b[0] - a[0]);
  const h = Math.sin(dlat / 2) ** 2 + Math.cos(rad(a[1])) * Math.cos(rad(b[1])) * Math.sin(dlng / 2) ** 2;
  return 2 * R * Math.asin(Math.min(1, Math.sqrt(h)));
}

/** The length of a path in metres. */
export function lengthOf(points: number[][]): number {
  let total = 0;
  for (let i = 1; i < points.length; i++) total += distance(points[i - 1], points[i]);
  return total;
}

/** The area in square metres of the polygon a ring of points (lng, lat) closes, open or closed. */
export function areaOf(ring: number[][]): number {
  const n = ring.length;
  if (n < 3) return 0;
  let total = 0;
  for (let i = 0; i < n; i++) {
    const p = ring[i];
    const q = ring[(i + 1) % n];
    total += rad(q[0] - p[0]) * (2 + Math.sin(rad(p[1])) + Math.sin(rad(q[1])));
  }
  return Math.abs((total * R * R) / 2);
}

/** A length to read: centimetres to a metre, metres to a kilometre, then kilometres. */
export function lengthWords(m: number): string {
  if (m < 1) return `${Math.round(m * 100)} cm`;
  if (m < 1000) return `${m < 100 ? m.toFixed(1) : Math.round(m)} m`;
  return `${(m / 1000).toFixed(m < 10_000 ? 2 : 1)} km`;
}

/** An area to read: square metres under a hectare, hectares under 100 km², then km². */
export function areaWords(m2: number): string {
  if (m2 < 10_000) return `${Math.round(m2)} m²`;
  if (m2 < 1e8) return `${(m2 / 10_000).toFixed(m2 < 1e6 ? 2 : 1)} ha`;
  return `${(m2 / 1e6).toFixed(1)} km²`;
}

/** What `points` measure as `kind`. */
export function measure(kind: MeasureKind, points: number[][]): Measured {
  const closed = kind === "area" && points.length > 2;
  return {
    kind,
    points: points.length,
    length: lengthOf(closed ? [...points, points[0]] : points),
    area: closed ? areaOf(points) : undefined,
  };
}

const EMPTY = { type: "FeatureCollection", features: [] };
const COLOR = "#ffb703";

/**
 * The ruler on a map: on, each click adds a point and the pointer stretches the last side to it; a
 * double click (or Enter) ends the measure, and the next click starts another. Escape drops it.
 */
export class Ruler {
  private kind: MeasureKind = "distance";
  private points: number[][] = [];
  private pointer: number[] | undefined;
  private ended = false;
  private on = false;

  constructor(
    private map: MapLibre,
    private onMeasure: (m: Measured | undefined) => void,
  ) {}

  /** Its source and layers, over everything else (once the style is loaded). */
  mount(): void {
    this.map.addSource("ruler", { type: "geojson", data: EMPTY as never });
    this.map.addLayer({
      id: "ruler-fill",
      type: "fill",
      source: "ruler",
      filter: ["==", ["geometry-type"], "Polygon"],
      paint: { "fill-color": COLOR, "fill-opacity": 0.18 },
    });
    this.map.addLayer({
      id: "ruler-halo",
      type: "line",
      source: "ruler",
      filter: ["==", ["geometry-type"], "LineString"],
      paint: { "line-color": "#1b1b1b", "line-width": 4, "line-opacity": 0.5 },
    });
    this.map.addLayer({
      id: "ruler-line",
      type: "line",
      source: "ruler",
      filter: ["==", ["geometry-type"], "LineString"],
      paint: { "line-color": COLOR, "line-width": 2.5, "line-dasharray": [3, 1.5] },
    });
    this.map.addLayer({
      id: "ruler-points",
      type: "circle",
      source: "ruler",
      filter: ["==", ["geometry-type"], "Point"],
      paint: { "circle-radius": 4.5, "circle-color": "#fff", "circle-stroke-color": COLOR, "circle-stroke-width": 2.5 },
    });
  }

  get active(): boolean {
    return this.on;
  }

  /** Turns the ruler on (measuring `kind`) or off; off drops what was measured. */
  set(on: boolean, kind: MeasureKind = this.kind): void {
    this.on = on;
    if (kind !== this.kind) this.kind = kind;
    if (!on) this.points = [];
    this.pointer = undefined;
    this.map.getCanvas().style.cursor = on ? "crosshair" : "";
    if (on) this.map.doubleClickZoom.disable();
    else setTimeout(() => this.map.doubleClickZoom.enable(), 0);
    this.redraw();
  }

  /** Drops what was measured, staying on. */
  clear(): void {
    this.points = [];
    this.ended = false;
    this.redraw();
  }

  click(at: number[]): void {
    if (this.ended) {
      this.points = [];
      this.ended = false;
    }
    // A double click also clicked twice: the same place is one point.
    const last = this.points[this.points.length - 1];
    if (!last || last[0] !== at[0] || last[1] !== at[1]) this.points.push(at);
    this.redraw();
  }

  move(at: number[]): void {
    if (this.ended || !this.points.length) return;
    this.pointer = at;
    this.redraw();
  }

  /** Ends the measure under way: it stays on the map until the next click. */
  end(): void {
    if (!this.points.length) return;
    this.ended = true;
    this.pointer = undefined;
    this.redraw();
  }

  keys(e: KeyboardEvent): void {
    if (!this.on) return;
    if (e.key === "Enter") this.end();
    if (e.key === "Escape") this.clear();
  }

  private redraw(): void {
    const pts = this.pointer ? [...this.points, this.pointer] : this.points;
    const closed = this.kind === "area" && pts.length > 2;
    const features: unknown[] = this.points.map((p) => ({ type: "Feature", properties: {}, geometry: { type: "Point", coordinates: p } }));
    if (closed) features.push({ type: "Feature", properties: {}, geometry: { type: "Polygon", coordinates: [[...pts, pts[0]]] } });
    if (pts.length > 1) {
      features.push({ type: "Feature", properties: {}, geometry: { type: "LineString", coordinates: closed ? [...pts, pts[0]] : pts } });
    }
    (this.map.getSource("ruler") as GeoJSONSource | undefined)?.setData({ type: "FeatureCollection", features } as never);
    this.onMeasure(this.on && pts.length ? measure(this.kind, pts) : undefined);
  }
}
