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

  it("edits only geometries", () => {
    expect(editable(square)).toBe(true);
    expect(editable({ type: "Point", coordinates: [0, 0] })).toBe(true);
    expect(editable({ type: "LineString", coordinates: [[0, 0]] })).toBe(false);
    expect(editable("EPSG:4326")).toBe(false);
    expect(editable(undefined)).toBe(false);
  });
});

describe("editing lines and points on the map", () => {
  const hedge = { type: "LineString", coordinates: [[0, 0], [1, 0], [2, 1]] };
  const probes = { type: "MultiPoint", coordinates: [[0, 0], [3, 3]] };

  it("puts a handle halfway along each side of a line, not from its end back to its start", () => {
    const hs = handles(hedge);
    expect(hs.filter((h) => h.kind === "vertex")).toHaveLength(3);
    expect(hs.filter((h) => h.kind === "mid").map((h) => h.at)).toEqual([[0.5, 0], [1.5, 0.5]]);
  });

  it("moves, adds and drops the corners of a line, keeping two", () => {
    const line = (v: unknown) => (v as typeof hedge).coordinates;
    expect(line(moveCorner(hedge, { g: 0, p: 0, r: 0, i: 2 }, [2, 2]))).toEqual([[0, 0], [1, 0], [2, 2]]);
    expect(line(insertCorner(hedge, { g: 0, p: 0, r: 0, i: 0 }, [0.5, 1]))).toEqual([[0, 0], [0.5, 1], [1, 0], [2, 1]]);
    const two = removeCorner(hedge, { g: 0, p: 0, r: 0, i: 1 });
    expect(line(two)).toEqual([[0, 0], [2, 1]]);
    expect(line(removeCorner(two, { g: 0, p: 0, r: 0, i: 0 }))).toEqual([[0, 0], [2, 1]]);
  });

  it("moves and drops points, keeping one, with no sides to add to", () => {
    const pts = (v: unknown) => (v as typeof probes).coordinates;
    expect(handles(probes).every((h) => h.kind === "vertex")).toBe(true);
    expect(pts(moveCorner(probes, { g: 0, p: 1, r: 0, i: 0 }, [4, 4]))).toEqual([[0, 0], [4, 4]]);
    const one = removeCorner(probes, { g: 0, p: 0, r: 0, i: 0 });
    expect(pts(one)).toEqual([[3, 3]]);
    expect(pts(removeCorner(one, { g: 0, p: 0, r: 0, i: 0 }))).toEqual([[3, 3]]);
    const single = moveCorner({ type: "Point", coordinates: [0, 0] }, { g: 0, p: 0, r: 0, i: 0 }, [1, 2]);
    expect(single).toEqual({ type: "Point", coordinates: [1, 2] });
  });

  it("draws several lines as one MultiLineString", () => {
    const fc = { type: "FeatureCollection", features: [{ type: "Feature", geometry: hedge }, { type: "Feature", geometry: hedge }] };
    expect(outline(fc)?.type).toBe("MultiLineString");
  });
});
