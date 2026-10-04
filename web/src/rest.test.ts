import { describe, expect, it } from "vitest";
import { timeOf, type OpDoc, type Spec } from "./api";
import { portColor, portKey, rampStops, SHAPE_COLOR } from "./colors";
import { slots } from "./editor";
import { freqWords, newest, nodeTip, specWords, unitsWords } from "./explain";
import { placeholder, read, show } from "./params";
import { boundsOf, geometryParam, givesShape, isShape, readGeoJson, shapeWords, takesShape } from "./shapes";
import { metres, radiusAtZoom0, valuesOf } from "./values";

const op = (inputs: OpDoc["inputs"]): OpDoc => ({ op: "core/x@1", origin: "builtin", title: "X", sector: "calculate", help: "", summary: "", kinds: [], inputs, params: [] });

describe("params", () => {
  const str = { name: "freq", schema: { type: "string" } };
  const num = { name: "cloud_max", schema: { type: "number" } };
  it("sends what the box holds, for the engine to read", () => {
    expect(read("  ", str)).toBeUndefined();
    expect(read("2026", str)).toBe("2026");
    expect(read("20", num)).toBe(20);
    expect(read("20%", num)).toBe("20%");
    expect(read("[0, 0, 30, 20]", { name: "bbox" })).toEqual([0, 0, 30, 20]);
    expect(read("0, 0, 30, 20", { name: "bbox" })).toBe("0, 0, 30, 20");
    expect(read('{"type": "Polygon", "coordinates": []}', undefined)).toEqual({ type: "Polygon", coordinates: [] });
  });
  it("shows values and hints", () => {
    expect(show("P1D")).toBe("P1D");
    expect(show([0, 1])).toBe("[0,1]");
    expect(show(undefined)).toBe("");
    expect(placeholder({ name: "r", default: "10m" })).toBe("10m (default)");
    expect(placeholder({ name: "f", schema: { examples: ["PT12M"] } })).toBe("e.g. PT12M");
  });
});

describe("ports", () => {
  it("colours a port by its variable, else its units, grey with no spec", () => {
    expect(portKey({ kind: "source", units: "1", variable: "ndvi" })).toBe("variable ndvi");
    expect(portKey({ kind: "source", units: "mm" })).toBe("units mm");
    expect(portColor({ kind: "pointwise", units: "mm" })).toBe(portColor({ kind: "source", units: "mm" }));
    expect(portColor({ kind: "source", units: "mm" })).not.toBe(portColor({ kind: "source", units: "1" }));
    expect(portColor(undefined)).toBe("#8a8f98");
  });
  it("shows a slot per port, and one more for an open-ended op", () => {
    expect(slots({ id: "m", op: "core/mul@1" }, op({ min: 2, max: 2, names: ["a", "b"] }))).toEqual(["a", "b"]);
    expect(slots({ id: "e", op: "core/expr@1", inputs: ["ndvi"] }, op({ min: 1, max: null, names: ["layer"] }))).toEqual([
      "ndvi",
      "+",
    ]);
    expect(slots({ id: "e", op: "core/expr@1" }, op({ min: 1, max: null, names: ["layer"] }))).toEqual(["+"]);
    expect(slots({ id: "s", op: "core/const@1" }, op({ min: 0, max: 0, names: [] }))).toEqual([]);
    expect(slots({ id: "u", op: "x/y@1", inputs: ["a"] }, undefined)).toEqual(["in 1", "in 2"]);
  });
});

describe("map", () => {
  it("reads the time of a file of a series", () => {
    expect(timeOf("/files/kc-3489a57f46ea/kc-20260901T000000Z.geojson")).toBe("2026-09-01T00:00:00Z");
    expect(timeOf("/files/kc-3489a57f46ea.geojson")).toBeUndefined();
  });
  it("sizes cells and scales colours", () => {
    expect(metres("10m", 40)).toBe(10);
    expect(metres("0.0001deg", 0)).toBeCloseTo(11.132);
    expect(radiusAtZoom0(10, 0) * 2 ** 20).toBeCloseTo((10 * 0.62) / (78_271.517 / 2 ** 20), 6);
    expect(rampStops(0, 1)).toEqual([0, "#440154", 0.25, "#3b528b", 0.5, "#21918c", 0.75, "#5ec962", 1, "#fde725"]);
    expect(rampStops(2, 2)[8]).toBe(3);
    const fc = {
      type: "FeatureCollection" as const,
      features: [0.5, null, undefined, 0].map((v) => ({ geometry: { type: "Point", coordinates: [0, 0] }, properties: { kc: v } })),
    };
    expect(valuesOf(fc, "kc")).toEqual([0.5, 0]);
  });
});

describe("plain words", () => {
  it("says frequencies and units in words", () => {
    expect(freqWords("P1D")).toBe("every day");
    expect(freqWords("PT12M")).toBe("every 12 minutes");
    expect(freqWords("P1M")).toBe("every month");
    expect(freqWords("P2W")).toBe("every 2 weeks");
    expect(unitsWords("1")).toBe("no units");
    expect(unitsWords("Cel")).toBe("°C");
    expect(unitsWords("mm/d")).toBe("mm per day");
    expect(specWords({ kind: "pointwise", units: "mm", freq: "P1D" })).toBe("mm, every day");
  });
  it("lists the newest version of each op", () => {
    const at = (id: string) => ({ ...op({ min: 1, max: 1, names: ["layer"] }), op: id });
    expect(newest([at("core/on@1"), at("core/a@1"), at("core/on@2")]).map((o) => o.op)).toEqual(["core/a@1", "core/on@2"]);
  });
  it("says what a node does here, what it reads and what it gives", () => {
    const expr = { ...op({ min: 1, max: null, names: ["layer"] }), title: "Formula", help: "Your own formula." };
    const html = nodeTip({
      node: { id: "kc", op: "core/expr@1", inputs: ["ndvi"], params: { expr: "1.44 * ndvi - 0.1" } },
      op: expr,
      spec: { kind: "pointwise", units: "1", freq: "P1D" },
      failed: false,
    });
    expect(html).toContain("Formula");
    expect(html).toContain("<code>1.44 * ndvi - 0.1</code>");
    expect(html).toContain("<dt>Reads</dt><dd>ndvi</dd>");
    expect(html).toContain("no units, every day");
  });
});

describe("shapes", () => {
  const square = { type: "Polygon" as const, coordinates: [[[-4.345, 37.655], [-4.34, 37.655], [-4.34, 37.658], [-4.345, 37.658], [-4.345, 37.655]]] };
  const shape: Spec = { kind: "shape", units: "1", crs: "EPSG:4326", shape: square };
  it("are read back from the engine's geometry", () => {
    expect(isShape(shape)).toBe(true);
    expect(boundsOf(square)).toEqual([-4.345, 37.655, -4.34, 37.658]);
    expect(shapeWords(square)).toBe("a polygon of 4 corners");
    expect(shapeWords({ type: "MultiPolygon", coordinates: [square.coordinates, square.coordinates] })).toBe("2 polygons");
    expect(specWords(shape)).toBe("a shape: where, with no values");
    expect(portKey(shape)).toBe("shape");
    expect(portColor(shape)).toBe(SHAPE_COLOR);
  });
  it("go into the ports the engine says take one", () => {
    const ndvi = { ...op({ min: 0, max: 1, names: ["field"], shapes: ["field"] }), params: [{ name: "boundary" }] };
    expect(takesShape(ndvi, "field")).toBe(true);
    expect(takesShape(op({ min: 1, max: 1, names: ["layer"] }), "layer")).toBe(false);
    expect(geometryParam(ndvi)).toBe("boundary");
    expect(givesShape({ ...op({ min: 0, max: 0, names: [] }), kinds: ["shape"] })).toBe(true);
  });
  it("say where a node is drawn", () => {
    const tip = nodeTip({ node: { id: "plot", op: "core/shape@1", params: { geometry: square } }, op: undefined, spec: shape, failed: false });
    expect(tip).toContain("a polygon of 4 corners, drawn on the map");
    expect(tip).toContain("a shape: where, with no values");
  });
  it("are read from a GeoJSON file, or say why not", () => {
    expect(readGeoJson(JSON.stringify(square))).toEqual({ value: square });
    expect(readGeoJson("not json")).toEqual({ why: "the file is not JSON: export the field as GeoJSON" });
    expect("why" in readGeoJson("[1, 2]")).toBe(true);
  });
});
