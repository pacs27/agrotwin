import { describe, expect, it } from "vitest";
import { setParam, type Graph } from "./graph";
import { divert, keyOf, overlay, runKeys, shortValue } from "./runs";

const square = (x: number) => ({ type: "Polygon", coordinates: [[[x, 37], [x + 0.01, 37], [x + 0.01, 37.01], [x, 37]]] });

const twin = (): Graph => ({
  ir: "agrotwin/1",
  flow: { op: "acme/water@1", inputs: [], params: { stat: { set: ["peak.stat", "low.stat"] } }, output: "peak" },
  nodes: [
    { id: "sowing", op: "core/date@1", params: { value: "2026-03-01" } },
    { id: "plot", op: "core/shape@1", params: { geometry: square(-4.7) } },
    { id: "s2", op: "sentinel2/l2a@2", inputs: ["plot"], params: { cloud_max: 30, start: { from: "sowing" } } },
    { id: "peak", op: "core/composite@1", inputs: ["s2.nir"], params: { stat: "p90" } },
    { id: "low", op: "core/composite@1", inputs: ["s2.nir"], params: { stat: "p90" } },
  ],
});

describe("runs", () => {
  it("knows what a run sets by a name of its own, and where each value goes", () => {
    const keys = runKeys(twin());
    expect([...keys.keys()]).toEqual(["sowing", "plot", "stat"]);
    expect(keys.get("stat")).toEqual([
      { node: "peak", param: "stat" },
      { node: "low", param: "stat" },
    ]);
    expect(keyOf(twin(), {}, "plot", "geometry")).toBe("plot");
    expect(keyOf(twin(), {}, "s2", "cloud_max")).toBeUndefined();
    expect(keyOf(twin(), { "s2.cloud_max": 10 }, "s2", "cloud_max")).toBe("s2.cloud_max");
  });

  it("shows the twin with a run's values in place", () => {
    const g = overlay(twin(), { plot: square(-4.6), stat: "p50", "s2.cloud_max": 10 });
    const n = (id: string) => g.nodes.find((m) => m.id === id)!;
    expect(n("plot").params?.geometry).toEqual(square(-4.6));
    expect([n("peak").params?.stat, n("low").params?.stat]).toEqual(["p50", "p50"]);
    expect(n("s2").params?.cloud_max).toBe(10);
    expect(n("s2").params?.start).toEqual({ from: "sowing" });
  });

  it("sends an edit of a run's value to the run and keeps the twin as it was", () => {
    const before = twin();
    const { graph, set } = divert(before, setParam(before, "plot", "geometry", square(-4.5)), { sowing: "2026-04-01" });
    expect(set).toEqual({ sowing: "2026-04-01", plot: square(-4.5) });
    expect(graph).toEqual(before);
  });

  it("leaves to the twin its other params and its new nodes", () => {
    const before = twin();
    let next = setParam(before, "s2", "cloud_max", 10);
    next = { ...next, nodes: [...next.nodes, { id: "dose", op: "core/number@1", params: { value: 3 } }] };
    const { graph, set } = divert(before, next, {});
    expect(set).toBeUndefined();
    expect(graph).toEqual(next);
  });

  it("drops a value whose node is gone", () => {
    const before = twin();
    const next = { ...before, nodes: before.nodes.filter((n) => n.id !== "plot") };
    expect(divert(before, next, { plot: square(1), sowing: "2026-04-01" }).set).toEqual({ sowing: "2026-04-01" });
  });

  it("says a value in a few words", () => {
    expect(shortValue(square(1))).toBe("Polygon");
    expect(shortValue("2026-03-01T00:00:00Z")).toBe("2026-03-01");
    expect(shortValue(20)).toBe("20");
  });
});
