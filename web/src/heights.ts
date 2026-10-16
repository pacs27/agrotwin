// A layer as the ground's relief: its values become elevation tiles (Terrarium encoding) made in
// the browser from the pixels the engine sent, so that any layer can give the heights on which
// another one is coloured (a DEM under an NDVI, a slope standing as a surface). Nothing is
// computed but the drawing: the values are the layer's own, interpolated between pixel centres.
// Heights in metres are elevations: around the layer, and where it has no value, the ground is
// the global relief, so the layer lies in the land around it.

import { addProtocol } from "maplibre-gl";
import { blocks, boundsOfRaster, mercator, unbilinear, type Raster } from "./raster";

/** A layer to stand the ground on. */
export interface Heights {
  raster: Raster;
  /** Its units: in metres a value is a height; anything else is stretched (see `metresOf`). */
  units: string;
}

const PROTOCOL = "agrotwin-heights";
const SIZE = 256;

/** The global relief, where a layer in metres has no value (the 3D map's own, `map.ts`). */
const GROUND = "https://s3.amazonaws.com/elevation-tiles-prod/terrarium";
/** Its last zoom: elevations in metres are drawn up to it, and stretched beyond. */
const GROUND_ZOOM = 15;

interface Sampler {
  at: (x: number, y: number) => number | undefined;
  /** Elevations, on the global relief; otherwise heights over a flat ground. */
  ground: boolean;
}

/** The heights of each set registered, by the id in their tiles' address. */
const registered = new Map<string, Sampler>();
let made = 0;
let added = false;

/**
 * The address of elevation tiles for `h` (each map's terrain source reads them). Heights are the
 * values above the lowest one, so the layer stands where the ground around it lies (at 0); values
 * not in metres are stretched so the highest stands a quarter of the layer's width.
 */
export function heightTiles(h: Heights): { tiles: string[]; maxzoom: number; bounds?: [number, number, number, number] } {
  if (!added) {
    addProtocol(PROTOCOL, async (params, abort) => {
      const [, id, z, x, y] = params.url.replace(`${PROTOCOL}://`, "/").split("/");
      const sample = registered.get(id);
      if (!sample) throw new Error(`no heights ${id}`);
      return { data: await tile(sample, Number(z), Number(x), Number(y), abort.signal) };
    });
    added = true;
  }
  const id = String(++made);
  const ground = h.units === "m";
  registered.set(id, { at: metresOf(h), ground });
  const tiles = [`${PROTOCOL}://${id}/{z}/{x}/{y}`];
  return ground ? { tiles, maxzoom: GROUND_ZOOM } : { tiles, maxzoom: 17, bounds: boundsOfRaster(h.raster) };
}

/**
 * The height in metres at a point (Web Mercator in [0, 1]); `undefined` off the layer or on nodata.
 * In metres it is the value itself; otherwise the value above the lowest one, stretched.
 */
function metresOf({ raster, units }: Heights): (x: number, y: number) => number | undefined {
  const values = raster.steps[0];
  let lo = Infinity;
  let hi = -Infinity;
  for (const v of values) {
    if (!Number.isFinite(v)) continue;
    lo = Math.min(lo, v);
    hi = Math.max(hi, v);
  }
  const [w, s, e, n] = boundsOfRaster(raster);
  const across = (e - w) * 111_320 * Math.cos((((s + n) / 2) * Math.PI) / 180);
  const per = units === "m" ? 1 : hi > lo ? across / 4 / (hi - lo) : 0;
  // Each block's corners in Mercator, relative to its first one, and the box around them.
  const quads = blocks(raster).map((b) => {
    const m = b.corners.map(mercator);
    const xs = m.map((p) => p[0]);
    const ys = m.map((p) => p[1]);
    return {
      b,
      origin: m[0],
      quad: m.map(([x, y]) => [x - m[0][0], y - m[0][1]] as [number, number]),
      box: [Math.min(...xs), Math.min(...ys), Math.max(...xs), Math.max(...ys)],
    };
  });
  const at = (col: number, row: number) => {
    const c = Math.min(raster.width - 1, Math.max(0, col));
    const r = Math.min(raster.height - 1, Math.max(0, row));
    return values[r * raster.width + c];
  };
  return (x, y) => {
    for (const { b, origin, quad, box } of quads) {
      if (x < box[0] || x > box[2] || y < box[1] || y > box[3]) continue;
      const uv = unbilinear(quad, [x - origin[0], y - origin[1]]);
      if (!uv) continue;
      // Between the four pixel centres around the point; nodata ones left out.
      const fx = b.x + uv[0] * b.width - 0.5;
      const fy = b.y + uv[1] * b.height - 0.5;
      const c0 = Math.floor(fx);
      const r0 = Math.floor(fy);
      const tx = fx - c0;
      const ty = fy - r0;
      let sum = 0;
      let weight = 0;
      for (const [dc, dr, wt] of [
        [0, 0, (1 - tx) * (1 - ty)],
        [1, 0, tx * (1 - ty)],
        [0, 1, (1 - tx) * ty],
        [1, 1, tx * ty],
      ]) {
        const v = at(c0 + dc, r0 + dr);
        if (!Number.isFinite(v) || wt === 0) continue;
        sum += v * wt;
        weight += wt;
      }
      if (weight === 0) return undefined;
      return units === "m" ? sum / weight : (sum / weight - lo) * per;
    }
    return undefined;
  };
}

/** Tile `z/x/y` as a Terrarium PNG: height + 32768 = R·256 + G + B/256. */
async function tile({ at, ground }: Sampler, z: number, x: number, y: number, signal?: AbortSignal): Promise<ArrayBuffer> {
  const n = 2 ** z;
  const canvas = new OffscreenCanvas(SIZE, SIZE);
  const ctx = canvas.getContext("2d", { willReadFrequently: true })!;
  // Elevations lie in the global relief: its tile first, the layer's values over it.
  let under = false;
  if (ground) {
    try {
      const res = await fetch(`${GROUND}/${z}/${x}/${y}.png`, { signal });
      if (res.ok) {
        const image = await createImageBitmap(await res.blob());
        ctx.drawImage(image, 0, 0, SIZE, SIZE);
        under = true;
      }
    } catch (e) {
      if (signal?.aborted) throw e;
      // No global relief (offline): the ground around the layer is at sea level.
    }
  }
  const pixels = under ? ctx.getImageData(0, 0, SIZE, SIZE) : new ImageData(SIZE, SIZE);
  const d = pixels.data;
  for (let row = 0; row < SIZE; row++) {
    const my = (y + (row + 0.5) / SIZE) / n;
    for (let col = 0; col < SIZE; col++) {
      const v = at((x + (col + 0.5) / SIZE) / n, my);
      const o = (row * SIZE + col) * 4;
      if (v === undefined && under) continue;
      const h = (v ?? 0) + 32768;
      d[o] = Math.floor(h / 256);
      d[o + 1] = Math.floor(h) % 256;
      d[o + 2] = Math.floor((h % 1) * 256);
      d[o + 3] = 255;
    }
  }
  ctx.putImageData(pixels, 0, 0);
  return (await canvas.convertToBlob({ type: "image/png" })).arrayBuffer();
}
