// What the map reads from a layer the engine wrote: its values and the size of its cells.

export type Fc = {
  type: "FeatureCollection";
  features: { geometry: { type: string; coordinates: unknown }; properties: Record<string, unknown> }[];
};

/** Metres of a pixel of the layer (`10m`, `0.0001deg` near `lat`). */
export function metres(resolution: string | undefined, lat: number): number {
  const m = /^([0-9.]+)\s*(m|deg)$/.exec(resolution ?? "");
  if (!m) return 10;
  const v = Number(m[1]);
  return m[2] === "m" ? v : v * 111_320 * Math.cos((lat * Math.PI) / 180);
}

/** A circle radius in pixels at zoom 0 that covers a cell of `size` metres at `lat` (MapLibre's 512 px tiles). */
export function radiusAtZoom0(size: number, lat: number): number {
  return (size * 0.62) / (78_271.517 * Math.cos((lat * Math.PI) / 180));
}

/** The values of a collection, nodata (absent or null) left out. */
export function valuesOf(fc: Fc, property: string): number[] {
  return fc.features.map((f) => f.properties[property]).filter((v): v is number => typeof v === "number" && Number.isFinite(v));
}
