import { describe, expect, it } from "vitest";
import type { OpDoc } from "./api";
import { layers, ordered, removeNode, rename, signature, sinks, upstream, type Graph } from "./graph";
import { choicesOf, paramsFor, settingKindOf, settingText, unwire, wire, wiredFrom, wires } from "./settings";

const weather: OpDoc = {
  op: "openmeteo/et0@1",
  origin: "connector",
  title: "ET0",
  sector: "sources",
  help: "",
  summary: "",
  kinds: ["source"],
  inputs: { min: 0, max: 1, names: ["field"] },
  params: [
    { name: "start", schema: { type: "string", anyOf: [{ format: "date-time" }], examples: ["now", "now-P7D"] } },
    { name: "end", schema: { type: "string", anyOf: [{ format: "date-time" }], examples: ["now"] } },
    { name: "resolution", schema: { type: "string", examples: ["10m"] } },
  ],
};
const model: OpDoc = {
  ...weather,
  op: "aquacrop/season@2",
  params: [
    { name: "irrigation", schema: { type: "string", enum: ["rainfed", "refill", "top_up"] } },
    { name: "threshold", schema: { type: "number", minimum: 0, maximum: 100 } },
  ],
};
const ops = new Map([
  [weather.op, weather],
  [model.op, model],
]);

function twin(): Graph {
  return {
    ir: "agrotwin/1",
    nodes: [
      { id: "et0", op: weather.op, params: { start: { from: "sowing" }, end: "2026-09-30T00:00:00Z" } },
      { id: "water", op: model.op, inputs: ["et0"], params: { irrigation: { from: "method" } } },
      { id: "sowing", op: "core/date@1", params: { value: "2026-04-01T00:00:00Z" } },
      { id: "method", op: "core/choice@1", params: { value: "refill" } },
      { id: "refill", op: "core/number@1", params: { value: 60 } },
    ],
  };
}

describe("settings", () => {
  it("reads a wire as from and an id, and nothing else", () => {
    expect(wiredFrom({ from: " sowing " })).toBe("sowing");
    expect(wiredFrom("2026-04-01")).toBeUndefined();
    expect(wiredFrom({ from: "a", to: "b" })).toBeUndefined();
    expect(wires(twin())).toEqual([
      { to: "et0", param: "start", from: "sowing" },
      { to: "water", param: "irrigation", from: "method" },
    ]);
  });

  it("offers the params of the setting's kind, the free ones first", () => {
    const g = twin();
    expect(paramsFor(g, ops, "sowing", "et0").map((p) => p.name)).toEqual(["end", "start"]);
    expect(paramsFor(g, ops, "refill", "water").map((p) => p.name)).toEqual(["threshold"]);
    expect(paramsFor(g, ops, "method", "et0").map((p) => p.name)).toEqual(["resolution"]);
    expect(settingKindOf(model.params[1])).toBe("number");
  });

  it("wires, and unwiring keeps the value in the box", () => {
    let g = wire(twin(), "water", "threshold", "refill");
    expect(g.nodes[1].params?.threshold).toEqual({ from: "refill" });
    g = unwire(g, "water", "threshold");
    expect(g.nodes[1].params?.threshold).toBe(60);
  });

  it("follows a setting renamed or removed", () => {
    const renamed = rename(twin(), "sowing", "planted") as Graph;
    expect(renamed.nodes[0].params?.start).toEqual({ from: "planted" });
    expect(renamed.nodes.some((n) => n.id === "planted")).toBe(true);
    const removed = removeNode(twin(), "sowing");
    expect(removed.nodes[0].params?.start).toBe("2026-04-01T00:00:00Z");
  });

  it("puts settings before the nodes wired from them", () => {
    const ids = ordered(twin()).nodes.map((n) => n.id);
    expect(ids.indexOf("sowing")).toBeLessThan(ids.indexOf("et0"));
    expect(ids.indexOf("method")).toBeLessThan(ids.indexOf("water"));
    const grid = layers(twin());
    expect(grid.get("sowing")![0]).toBeLessThan(grid.get("et0")![0] + 1);
  });

  it("gives a choice the words of the params it is wired into, and a date in words", () => {
    expect(choicesOf(twin(), ops, "method").map((o) => o.value)).toEqual(["rainfed", "refill", "top_up"]);
    expect(choicesOf(twin(), ops, "refill")).toEqual([]);
    expect(settingText("2026-04-01T00:00:00Z")).toBe("1 Apr 2026");
    expect(settingText(60)).toBe("60");
  });

  it("never computes a setting, and a result changes with the settings it reads", () => {
    expect(sinks(twin())).toEqual(["water"]);
    expect(upstream(twin(), "water")).toEqual(["sowing", "et0", "method", "water"]);
    const later = { ...twin(), nodes: twin().nodes.map((n) => (n.id === "sowing" ? { ...n, params: { value: "2026-04-15T00:00:00Z" } } : n)) };
    expect(signature(later, "water")).not.toBe(signature(twin(), "water"));
  });
});

describe("data settings", () => {
  const aquacrop: OpDoc = {
    ...weather,
    op: "aquacrop/model@1",
    params: [
      { name: "crop", schema: { type: "string", enum: ["wheat", "maize"], "x-data": true } },
      { name: "schedule", schema: { type: ["object", "array"] as unknown as string, "x-data": true } },
      { name: "threshold", schema: { type: "number", minimum: 0, maximum: 100 } },
    ],
  };
  const graph: Graph = {
    ir: "agrotwin/1",
    nodes: [
      { id: "crop", op: aquacrop.op, params: {} },
      { id: "my_maize", op: "core/data@1", params: { value: { preset: "maize", CCx: 0.9 } } },
      { id: "word", op: "core/choice@1", params: { value: "maize" } },
    ],
  };
  const known = new Map([[aquacrop.op, aquacrop]]);

  it("goes into the params that take a record or a table, and a word still into a list", () => {
    expect(paramsFor(graph, known, "my_maize", "crop").map((p) => p.name)).toEqual(["crop", "schedule"]);
    expect(paramsFor(graph, known, "word", "crop").map((p) => p.name)).toEqual(["crop"]);
  });

  it("shows a record or a table in a few words", () => {
    expect(settingText({ preset: "maize_gdd", CCx: 0.9, Maturity: 1700 })).toBe("maize_gdd + 2");
    expect(settingText({ preset: "loam" })).toBe("loam");
    expect(settingText({ mulch: 30 })).toBe("1 field");
    expect(settingText([{ date: "2026-05-01", depth: 30 }, { date: "2026-05-15", depth: 25 }])).toBe("2 rows");
  });
});
