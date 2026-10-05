import { describe, expect, it } from "vitest";
import { editable, handles, insertCorner, moveCorner, outline, removeCorner } from "./edit";

const square = {
  type: "Polygon",
  coordinates: [
    [
      [0, 0],
      [1, 0],
      [1, 1],
      [0, 1],
      [0, 0],
    ],
  ],
};

const ring = (v: unknown) => (v as typeof square).coordinates[0];

describe("editing a polygon on the map", () => {
  it("has a handle on each corner and one halfway along each side", () => {
    const hs = handles(square);
    expect(hs.filter((h) => h.kind === "vertex").map((h) => h.at)).toEqual([[0, 0], [1, 0], [1, 1], [0, 1]]);
    expect(hs.filter((h) => h.kind === "mid").map((h) => h.at)).toEqual([[0.5, 0], [1, 0.5], [0.5, 1], [0, 0.5]]);
  });

  it("moves a corner, and the first one closes the ring again", () => {
    const moved = moveCorner(square, { g: 0, p: 0, r: 0, i: 0 }, [-0.1234567891, -0.5]);
    expect(ring(moved)[0]).toEqual([-0.123457, -0.5]);
    expect(ring(moved)[4]).toEqual([-0.123457, -0.5]);
    expect(ring(square)[0]).toEqual([0, 0]);
  });

  it("makes a new corner from the middle of a side", () => {
    const more = insertCorner(square, { g: 0, p: 0, r: 0, i: 1 }, [1.5, 0.5]);
    expect(ring(more)).toEqual([[0, 0], [1, 0], [1.5, 0.5], [1, 1], [0, 1], [0, 0]]);
  });

  it("drops a corner, but keeps three", () => {
    const fewer = removeCorner(square, { g: 0, p: 0, r: 0, i: 0 });
    expect(ring(fewer)).toEqual([[1, 0], [1, 1], [0, 1], [1, 0]]);
    expect(ring(removeCorner(fewer, { g: 0, p: 0, r: 0, i: 0 }))).toEqual(ring(fewer));
  });

  it("keeps the form it was written in", () => {
    const feature = { type: "Feature", properties: { name: "plot" }, geometry: square };
    const moved = moveCorner(feature, { g: 0, p: 0, r: 0, i: 2 }, [2, 2]) as typeof feature;
    expect(moved.type).toBe("Feature");
    expect(moved.properties.name).toBe("plot");
    expect(ring(moved.geometry)[2]).toEqual([2, 2]);
    const fc = { type: "FeatureCollection", features: [feature, feature] };
    expect(handles(fc).filter((h) => h.g === 1)).toHaveLength(8);
    expect(outline(fc)?.type).toBe("MultiPolygon");
  });

  it("edits only polygons", () => {
    expect(editable(square)).toBe(true);
    expect(editable({ type: "Point", coordinates: [0, 0] })).toBe(false);
    expect(editable("EPSG:4326")).toBe(false);
    expect(editable(undefined)).toBe(false);
  });
});
