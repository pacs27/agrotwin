import { describe, expect, it } from "vitest";
import { extent, months, nearest, ofRaster, ofZones, paths, ticks } from "./series";
import type { Raster } from "./raster";

const DAYS = ["2026-04-01T00:00:00Z", "2026-04-02T00:00:00Z", "2026-04-03T00:00:00Z"];

function raster(steps: number[][], times: (string | undefined)[] = DAYS): Raster {
  return { width: steps[0].length, height: 1, step: 256, lattice: [], times, steps: steps.map((s) => Float32Array.from(s)) };
}

describe("series", () => {
  it("reads a map through time as its mean and the 10th to 90th percentile", () => {
    const s = ofRaster(raster([[0, 10, NaN], [10, 20, 30], [NaN, NaN, NaN]]))!;
    expect(s.times).toEqual(DAYS);
    expect(s.lines[0].values.slice(0, 2)).toEqual([5, 20]);
    expect(Number.isNaN(s.lines[0].values[2])).toBe(true);
    expect(s.band!.lo[1]).toBeCloseTo(12);
    expect(s.band!.hi[1]).toBeCloseTo(28);
  });

  it("has no series for a map of one time", () => {
    expect(ofRaster(raster([[1, 2]], [DAYS[0]]))).toBeUndefined();
    expect(ofRaster(raster([[1], [2]], [undefined, undefined]))).toBeUndefined();
  });

  it("reads a summary as one line per zone, time after time", () => {
    const s = ofZones(2, DAYS, [1, 10, 2, 20, null, 30], ["zone 1", "zone 2"])!;
    expect(s.lines.map((l) => l.name)).toEqual(["zone 1", "zone 2"]);
    expect(s.lines[1].values).toEqual([10, 20, 30]);
    expect(Number.isNaN(s.lines[0].values[2])).toBe(true);
    expect(extent(s)).toEqual([1, 30]);
    expect(ofZones(2, DAYS, [1, 2], [])).toBeUndefined();
  });

  it("finds the time nearest to a date", () => {
    expect(nearest(DAYS, "2026-04-02T10:00:00Z")).toBe(1);
    expect(nearest(DAYS, "2027-01-01T00:00:00Z")).toBe(2);
    expect(nearest(DAYS, undefined)).toBeUndefined();
  });

  it("draws a line with a gap where a value is missing", () => {
    const s = ofZones(1, [...DAYS, "2026-04-04T00:00:00Z"], [0, 10, NaN, 5], ["a"])!;
    expect(paths(s, 30, 10)).toEqual(["M0.0,10.0L10.0,0.0M30.0,5.0"]);
  });

  it("puts round values on an axis", () => {
    expect(ticks(0, 25)).toEqual([0, 10, 20]);
    expect(ticks(0.117, 0.97)).toEqual([0.25, 0.5, 0.75]);
    expect(ticks(3, 3)).toEqual([3]);
  });

  it("names the months a series covers", () => {
    const times = ["2025-12-30T00:00:00Z", "2025-12-31T00:00:00Z", "2026-01-01T00:00:00Z", "2026-02-01T00:00:00Z"];
    expect(months(times)).toEqual([
      { index: 0, label: "Dec 2025" },
      { index: 2, label: "Jan 2026" },
      { index: 3, label: "Feb" },
    ]);
  });
});
