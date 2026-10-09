import { describe, expect, it } from "vitest";
import { extent, indexAt, kindFor, months, nearest, ofRaster, ofZones, paths, span, ticks, xAt } from "./series";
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

  it("draws what adds up over time as bars, anything else as a line", () => {
    expect(kindFor("sum")).toBe("bars");
    expect(kindFor("point")).toBe("line");
    expect(kindFor(undefined)).toBe("line");
  });

  it("draws bars side by side in each time's slot, from 0, none for 0 or no value", () => {
    const s = ofZones(2, ["2026-04-01T00:00:00Z", "2026-04-02T00:00:00Z"], [10, 0, NaN, 5], ["a", "b"])!;
    expect(span(s, "bars")).toEqual([0, 10]);
    expect(paths(s, 20, 10, "bars")).toEqual(["M1.0,10.0V0.0H5.0V10.0Z", "M15.0,10.0V5.0H19.0V10.0Z"]);
  });

  it("closes an area down to 0, run by run", () => {
    const s = ofZones(1, [...DAYS, "2026-04-04T00:00:00Z"], [5, 10, NaN, 5], ["a"])!;
    expect(paths(s, 30, 10, "area")).toEqual(["M0.0,5.0L10.0,0.0L10.0,10.0L0.0,10.0ZM30.0,5.0L30.0,10.0L30.0,10.0Z"]);
  });

  it("finds the time under the pointer the way it is drawn", () => {
    expect(xAt("bars", 0, 4, 100)).toBe(12.5);
    expect(indexAt("bars", 24, 4, 100)).toBe(0);
    expect(indexAt("bars", 26, 4, 100)).toBe(1);
    expect(indexAt("line", 26, 4, 100)).toBe(1);
    expect(indexAt("line", 900, 4, 100)).toBe(3);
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
