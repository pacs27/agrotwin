import { describe, expect, it } from "vitest";
import { delta, pinKey, sharedSpan, type Pin } from "./compare";
import type { Raster } from "./raster";

const pin = (units: string, span?: [number, number]): Pin => ({
  key: "k",
  label: "k",
  layer: "ndvi",
  graph: { nodes: [] } as never,
  units,
  stops: ["#000000", "#ffffff"],
  span,
  marks: false,
  at: "2026-10-10T00:00:00Z",
});

const raster = (values: number[]): Raster => ({
  width: values.length,
  height: 1,
  step: 256,
  lattice: [],
  times: [undefined],
  steps: [Float32Array.from(values)],
});

describe("compare", () => {
  it("keys a pin by twin, layer and scenario", () => {
    expect(pinKey("field", "ndvi", undefined)).toBe("field|ndvi|");
    expect(pinKey("field", "ndvi", "dry")).not.toBe(pinKey("other", "ndvi", "dry"));
  });

  it("stretches both layers over one span when they are in the same units", () => {
    const span = sharedSpan(pin("mm"), raster([0.1, 0.2, 0.3]), pin("mm"), raster([0.5, 0.6, 0.7]));
    expect(span![0]).toBeCloseTo(0.1);
    expect(span![1]).toBeCloseTo(0.7);
  });

  it("keeps each layer's colours across units, and a palette's fixed span", () => {
    expect(sharedSpan(pin("mm"), raster([0.1, 0.5]), pin("K"), raster([280.5, 290.5]))).toBeUndefined();
    expect(sharedSpan(pin("deg", [0, 360]), raster([1.5, 2.5]), pin("deg"), raster([3.5, 4.5]))).toBeUndefined();
  });

  it("reads a difference only in the same units and where both have a value", () => {
    expect(delta(pin("mm"), 2, pin("mm"), 5)).toBe(3);
    expect(delta(pin("mm"), 2, pin("K"), 5)).toBeUndefined();
    expect(delta(pin("mm"), NaN, pin("mm"), 5)).toBeUndefined();
    expect(delta(pin("mm"), undefined, pin("mm"), 5)).toBeUndefined();
  });
});
