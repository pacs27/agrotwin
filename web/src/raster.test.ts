import { describe, expect, it } from "vitest";
import {
  bilinear,
  blocks,
  boundsOfRaster,
  cellAt,
  cellCorners,
  colourOf,
  decode,
  labelText,
  legendHtml,
  withLabels,
  lngLat,
  mercator,
  paint,
  rampAt,
  scaleOf,
  unbilinear,
  valueText,
  type Raster,
} from "./raster";
import { defaultPalette, PALETTES, spanOf, stopsOf } from "./colors";

function b64(values: number[]): string {
  const view = new DataView(new ArrayBuffer(values.length * 4));
  values.forEach((v, i) => view.setFloat32(i * 4, v, true));
  let text = "";
  for (const byte of new Uint8Array(view.buffer)) text += String.fromCharCode(byte);
  return btoa(text);
}

/** A 600 x 300 pixel grid, slightly rotated and sheared, as a projected grid is in WGS 84. */
function raster(): Raster {
  const [width, height, step] = [600, 300, 256];
  const corner = (c: number, r: number): [number, number] => [-3 + c * 1e-4 + r * 2e-6, 38 - r * 8e-5 + c * 1e-6];
  const cols = [0, 256, 512, 600];
  const rows = [0, 256, 300];
  const lattice = rows.flatMap((r) => cols.map((c) => corner(c, r)));
  const values = Array.from({ length: width * height }, (_, i) => i);
  return decode({ width, height, step, lattice, times: ["2026-09-01T00:00:00Z"], values: [b64(values)] });
}

describe("pixels", () => {
  it("decodes little-endian float32, NaN as nodata", () => {
    const r = decode({ width: 3, height: 1, step: 256, lattice: [], values: [b64([0.5, NaN, -2])] });
    expect([...r.steps[0]]).toEqual([0.5, NaN, -2]);
    expect(r.times).toEqual([undefined]);
  });

  it("cuts the grid into blocks pinned at the lattice", () => {
    const r = raster();
    const bs = blocks(r);
    expect(bs.map((b) => [b.x, b.y, b.width, b.height])).toEqual([
      [0, 0, 256, 256],
      [256, 0, 256, 256],
      [512, 0, 88, 256],
      [0, 256, 256, 44],
      [256, 256, 256, 44],
      [512, 256, 88, 44],
    ]);
    expect(bs[5].corners[2]).toEqual(r.lattice[11]);
    expect(bs[0].corners[3]).toEqual(r.lattice[4]);
    const [w, , e, n] = boundsOfRaster(r);
    expect(w).toBe(-3);
    expect(e).toBeCloseTo(-3 + 0.06 + 300 * 2e-6, 12);
    expect(n).toBeCloseTo(38 + 600 * 1e-6, 12);
  });

  it("finds the pixel under a point, the one drawn there", () => {
    const r = raster();
    const bs = blocks(r);
    for (const [col, row] of [
      [0, 0],
      [255, 255],
      [256, 0],
      [599, 299],
      [300, 270],
    ]) {
      const ring = cellCorners(bs, col, row)!;
      const centre = [0, 1].map((i) => ring.reduce((a, p) => a + p[i], 0) / 4) as [number, number];
      expect(cellAt(bs, centre)).toEqual([col, row]);
    }
    expect(cellAt(bs, [-3.01, 38])).toBeUndefined();
    expect(cellAt(bs, [-2.97, 37.95])).toBeUndefined();
  });

  it("undoes the bilinear stretch the map draws with", () => {
    const q: [number, number][] = [
      [0, 0],
      [10, 1],
      [11, 7],
      [-1, 6],
    ];
    for (const [u, v] of [
      [0.25, 0.75],
      [0, 0],
      [1, 1],
      [0.5, 0.1],
    ]) {
      const [a, b] = unbilinear(q, bilinear(q, u, v))!;
      expect(a).toBeCloseTo(u, 9);
      expect(b).toBeCloseTo(v, 9);
    }
    expect(unbilinear(q, [20, 20])).toBeUndefined();
    const [lon, lat] = lngLat(mercator([-4.34, 37.656]));
    expect(lon).toBeCloseTo(-4.34, 10);
    expect(lat).toBeCloseTo(37.656, 10);
  });
});

describe("colours", () => {
  it("gives a few whole numbers a colour each", () => {
    const s = scaleOf([new Float32Array([0, 1, NaN, 1])]);
    expect(s).toEqual({ kind: "classes", classes: [0, 1] });
    expect(colourOf(s, 0)).toEqual(rampAt(0));
    expect(colourOf(s, 1)).toEqual(rampAt(1));
    expect(colourOf(s, NaN)).toBeUndefined();
    const legend = legendHtml("above_04", s, "");
    expect(legend).toContain("#440154");
    expect(legend).toContain("#fde725");
  });

  it("names the classes of a map that has names", () => {
    const names = { "8": "clay loam", "12": "clay" };
    const s = withLabels(scaleOf([new Float32Array([8, 12, 8])]), names);
    expect(legendHtml("soil_texture", s, "")).toContain("8 clay loam");
    expect(legendHtml("soil_texture", s, "")).toContain("12 clay");
    expect(labelText(8, names)).toBe("8 clay loam");
    expect(labelText(3, names)).toBe("3");
    expect(labelText(8)).toBe("8");
    const ramp = withLabels(scaleOf([new Float32Array([0.1, 0.5, 0.9])]), names);
    expect(ramp.kind).toBe("ramp");
  });

  it("stretches a ramp over the middle of the values", () => {
    const values = Array.from({ length: 101 }, (_, i) => i / 100);
    values[100] = 50;
    const s = scaleOf([new Float32Array(values)]);
    expect(s.kind).toBe("ramp");
    if (s.kind !== "ramp") return;
    expect(s.lo).toBeCloseTo(0.02, 6);
    expect(s.hi).toBeCloseTo(0.98, 6);
    expect(s.max).toBe(50);
    expect(colourOf(s, 50)).toEqual(rampAt(1));
    expect(legendHtml("ndvi", s, "")).toContain("≥ 0.98");
    expect(scaleOf([new Float32Array([NaN])])).toEqual({ kind: "empty" });
    const flat = scaleOf([new Float32Array([0.3, 0.3])]);
    expect(flat.kind === "ramp" && flat.hi - flat.lo).toBe(1);
  });

  it("draws with the palette asked for, and picks one by what a layer measures", () => {
    const green = stopsOf("vegetation");
    const s = scaleOf([new Float32Array([0.1, 0.5, 0.9])], green);
    expect(colourOf(s, 0.9)).toEqual(rampAt(1, green));
    expect(colourOf(s, 0.1)).toEqual([0xa5, 0x00, 0x26]);
    expect(legendHtml("ndvi", s, "")).toContain(green[0]);
    expect(scaleOf([new Float32Array([NaN])], green)).toEqual({ kind: "empty" });
    expect(defaultPalette({ variable: "ndvi", units: "1" } as never)).toBe("vegetation");
    expect(defaultPalette({ variable: "rain", units: "mm" } as never)).toBe("water");
    expect(defaultPalette({ variable: "tmax", units: "Cel" } as never)).toBe("heat");
    expect(defaultPalette({ units: "1" } as never)).toBe("viridis");
    expect(stopsOf("nope")).toEqual(PALETTES.viridis.stops);
    // A compass spans 0 to 360 whatever the layer holds, so north is one colour.
    const aspect = scaleOf([new Float32Array([10, 20, 30])], stopsOf("compass"), spanOf("compass"));
    expect(aspect.kind === "ramp" && [aspect.lo, aspect.hi]).toEqual([0, 360]);
    expect(colourOf(aspect, 0)).toEqual(colourOf(aspect, 360));
    expect(defaultPalette({ variable: "aspect", units: "deg" } as never)).toBe("compass");
  });

  it("paints a block, nodata transparent", () => {
    const r = decode({ width: 2, height: 1, step: 256, lattice: [], values: [b64([0, NaN])] });
    const s = scaleOf(r.steps);
    const px = paint(r, 0, { x: 0, y: 0, width: 2, height: 1, corners: [] }, s);
    expect([...px]).toEqual([...rampAt(1), 255, 0, 0, 0, 0]);
  });

  it("writes values as people read them", () => {
    expect(valueText(0.40000000596)).toBe("0.4");
    expect(valueText(0.123456)).toBe("0.123");
    expect(valueText(1234.5)).toBe("1235");
    expect(valueText(3)).toBe("3");
    expect(valueText(NaN)).toBe("no data");
  });
});
