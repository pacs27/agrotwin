import { describe, expect, it } from "vitest";
import { areaOf, areaWords, distance, lengthWords, measure } from "./measure";

describe("measure", () => {
  it("measures a degree of latitude", () => {
    expect(distance([0, 0], [0, 1])).toBeCloseTo(111_195, -1);
  });

  it("measures the area of a square of about 100 m at 38° N", () => {
    const dlat = 100 / 111_195;
    const dlng = dlat / Math.cos((38 * Math.PI) / 180);
    const ring = [
      [-4.8, 38],
      [-4.8 + dlng, 38],
      [-4.8 + dlng, 38 + dlat],
      [-4.8, 38 + dlat],
    ];
    expect(areaOf(ring)).toBeGreaterThan(9_950);
    expect(areaOf(ring)).toBeLessThan(10_050);
    const m = measure("area", ring);
    expect(m.length).toBeGreaterThan(399);
    expect(m.length).toBeLessThan(401);
    expect(measure("distance", ring).area).toBeUndefined();
  });

  it("reads lengths and areas in their unit", () => {
    expect(lengthWords(0.42)).toBe("42 cm");
    expect(lengthWords(12.34)).toBe("12.3 m");
    expect(lengthWords(1234)).toBe("1.23 km");
    expect(areaWords(450)).toBe("450 m²");
    expect(areaWords(45_000)).toBe("4.50 ha");
    expect(areaWords(3e8)).toBe("300.0 km²");
  });
});
