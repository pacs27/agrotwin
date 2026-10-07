import { describe, expect, it } from "vitest";
import { counts, cuts, flip, moveCut, nice, pixelHectares, readTable, sortedValues, tableOf, totalUnits, wholeValues } from "./classes";

const ndvi = sortedValues([Float32Array.from([0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, NaN, 0.9])]);

describe("classes", () => {
  it("cuts a map into classes of the same area or of equal steps", () => {
    expect(cuts(ndvi, 2, "area")).toEqual([0.6]);
    expect(cuts(ndvi, 3, "steps")).toEqual([0.43, 0.67]);
    expect(nice(0.4333, 0.7)).toBe(0.43);
    expect(nice(123.4, 600)).toBe(120);
  });

  it("gives zones one class each", () => {
    const zones = sortedValues([Float32Array.from([1, 3, 2, 2, 1])]);
    expect(wholeValues(zones)).toEqual([1, 2, 3]);
    expect(cuts(zones, 3, "each")).toEqual([1.5, 2.5]);
    expect(wholeValues(ndvi)).toBeUndefined();
  });

  it("writes a table open at both ends, and edits it", () => {
    const rows = tableOf([0.4, 0.6], [120, 90, 60]);
    expect(rows).toEqual([[null, 0.4, 120], [0.4, 0.6, 90], [0.6, null, 60]]);
    expect(moveCut(rows, 0, 0.45)).toEqual([[null, 0.45, 120], [0.45, 0.6, 90], [0.6, null, 60]]);
    expect(flip(rows).map((r) => r[2])).toEqual([60, 90, 120]);
    expect(readTable([{ max: 0.4, value: 1 }, { min: 0.4, value: 2 }])).toEqual([[null, 0.4, 1], [0.4, null, 2]]);
    expect(tableOf([1.5], [])).toEqual([[null, 1.5, 1], [1.5, null, 2]]);
  });

  it("counts the pixels of each class and says what a total is in", () => {
    expect(counts(ndvi, tableOf([0.4, 0.6], []))).toEqual([2, 2, 4]);
    expect(pixelHectares("10m")).toBe(0.01);
    expect(pixelHectares("0.0001deg")).toBeUndefined();
    expect(totalUnits("kg/ha")).toBe("kg");
    expect(totalUnits("{seed}/ha")).toBe("{seed}");
    expect(totalUnits("1")).toBeUndefined();
  });
});
