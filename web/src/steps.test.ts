import { describe, expect, it } from "vitest";
import type { OpDoc } from "./api";
import { shapePath } from "./editor";
import { setParam, signature, sinks, upstream, type Graph } from "./graph";
import { addAfter, nextOps, slotOf, starting } from "./next";
import { rangeText, scaleOf } from "./raster";

const graph: Graph = {
  ir: "agrotwin/1",
  nodes: [
    { id: "plot", op: "core/shape@1", params: { geometry: {} } },
    { id: "ndvi", op: "sentinel2/ndvi@1", inputs: ["plot"] },
    { id: "rain", op: "openmeteo/rain@1", inputs: ["plot"] },
    { id: "above", op: "core/expr@1", inputs: ["ndvi"], params: { expr: "ndvi > 0.4" } },
  ],
  scenarios: { dry: { rain: 0 } },
};

function op(id: string, inputs: OpDoc["inputs"]): OpDoc {
  return { op: id, origin: "native", title: id, sector: "raster", help: "", summary: "", kinds: ["raster"], inputs, params: [] };
}

describe("steps of a twin", () => {
  it("lists a node and what it reads, inputs first", () => {
    expect(upstream(graph, "above")).toEqual(["plot", "ndvi", "above"]);
    expect(upstream(graph, "plot")).toEqual(["plot"]);
  });

  it("finds what no other node reads", () => {
    expect(sinks(graph)).toEqual(["rain", "above"]);
  });

  it("dates a result by what it depends on", () => {
    const before = signature(graph, "above");
    expect(signature(setParam(graph, "rain", "x", 1), "above")).toBe(before);
    expect(signature(setParam(graph, "ndvi", "cloud_max", 20), "above")).not.toBe(before);
    expect(signature(graph, "above", "dry")).not.toBe(before);
  });

  it("says a range as its colours span it", () => {
    const ramp = scaleOf([Float32Array.from({ length: 100 }, (_, i) => i / 100)]);
    expect(rangeText(ramp, "mm")).toBe("0.02 – 0.97 mm");
    expect(rangeText(scaleOf([new Float32Array([0, 1, 1])]), "")).toBe("0 · 1");
    expect(rangeText(scaleOf([new Float32Array([2.5, 2.5])]), "")).toBe("2.5");
    expect(rangeText(scaleOf([new Float32Array([NaN])]), "")).toBe("no data");
  });
});

describe("what next", () => {
  const connector = op("sentinel2/ndvi@1", { min: 0, max: 1, names: ["field"], shapes: ["field"] });
  const formula = op("core/expr@1", { min: 1, max: null, names: ["layer"] });
  const mask = op("core/mask@1", { min: 2, max: 2, names: ["layer", "shape"], shapes: ["shape"] });
  const constant = op("core/const@1", { min: 0, max: 0, names: [] });

  it("offers the ops whose first input fits", () => {
    expect(nextOps([connector, formula, mask, constant], true).map((o) => o.op)).toEqual(["sentinel2/ndvi@1"]);
    expect(nextOps([connector, formula, mask, constant], false).map((o) => o.op)).toEqual(["core/expr@1", "core/mask@1"]);
    expect(slotOf(mask, true)).toBe(1);
  });

  it("adds the step already reading the node", () => {
    const done = addAfter(graph, "above", formula, false);
    if (typeof done === "string") throw new Error(done);
    const [g, id] = done;
    expect(id).toBe("expr");
    expect(g.nodes.find((n) => n.id === id)?.inputs).toEqual(["above"]);
    expect(addAfter(graph, "plot", formula, true)).toMatch(/cannot read/);
  });
});

describe("a shape on its card", () => {
  it("fits the polygon in its box, north up", () => {
    const d = shapePath({ type: "Polygon", coordinates: [[[0, 0], [1, 0], [1, 1], [0, 1], [0, 0]]] }, 0, 0, 100, 50);
    expect(d.startsWith("M")).toBe(true);
    const ys = [...d.matchAll(/,(-?[\d.]+)/g)].map((m) => Number(m[1]));
    expect(Math.min(...ys)).toBeGreaterThanOrEqual(0);
    expect(Math.max(...ys)).toBeLessThanOrEqual(50);
    // The south-west corner is drawn at the bottom.
    expect(ys[0]).toBe(50);
  });
});

describe("a new step", () => {
  it("starts with the last 30 days when it needs a period", () => {
    const source = {
      ...op("openmeteo/rain@1", { min: 0, max: 1, names: ["field"], shapes: ["field"] }),
      params: [
        { name: "start", required: true, schema: { type: "string", format: "date-time" } },
        { name: "end", required: true, schema: { type: "string", format: "date-time" } },
        { name: "resolution", default: "10m", schema: { type: "string" } },
      ],
    };
    expect(starting(source, new Date("2026-10-04T12:00:00Z"))).toEqual({ start: "2026-09-04", end: "2026-10-04" });
    expect(starting(op("core/expr@1", { min: 1, max: null, names: ["layer"] }), new Date())).toEqual({});
    // A date that may also be written relative to now (`now-P30D`) is a date too.
    const either = { anyOf: [{ format: "date-time" }, { pattern: "^now(-P.+)?$" }], type: "string" };
    const relative = { ...source, params: source.params.map((p) => (p.name === "resolution" ? p : { ...p, schema: either })) };
    expect(starting(relative, new Date("2026-10-04T12:00:00Z"))).toEqual({ start: "2026-09-04", end: "2026-10-04" });
  });
});
