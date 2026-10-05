import { describe, expect, it } from "vitest";
import {
  flowOf,
  signature,
  addNode,
  addScenario,
  connect,
  disconnect,
  emptyGraph,
  layers,
  newId,
  nodeAt,
  paramAt,
  pasteNode,
  readReplacement,
  removeNode,
  removeScenario,
  rename,
  scenarioAt,
  setParam,
  setReplacement,
  setTrigger,
  toIr,
  triggerAt,
  type Graph,
} from "./graph";

// ndvi → kc (a formula over ndvi), et0; etc = kc * et0.
function field(): Graph {
  return {
    ir: "agrotwin/1",
    catalog: "0.1.0",
    nodes: [
      { id: "etc", op: "core/mul@1", inputs: ["kc", "et0"] },
      { id: "kc", op: "core/expr@1", inputs: ["ndvi"], params: { expr: "1.44 * ndvi - 0.1" } },
      { id: "ndvi", op: "sentinel2/ndvi@1", inputs: [], params: { cloud_max: 20 } },
      { id: "et0", op: "openmeteo/et0@1", params: {} },
    ],
  };
}

describe("graph", () => {
  it("names a new node after its op, without taking an id", () => {
    const g = field();
    expect(newId(g, "core/mul@1")).toBe("mul");
    const [g2, id] = addNode(g, "core/mul@1");
    expect(id).toBe("mul");
    expect(newId(g2, "core/mul@1")).toBe("mul_2");
    expect(newId(g, "sentinel2/ndvi@1")).toBe("ndvi_2");
    expect(newId(emptyGraph(), "x/9lives@1")).toBe("n_9lives");
  });

  it("pastes a copy with the same params and no inputs", () => {
    const g = field();
    const etc = g.nodes.find((n) => n.id === "etc")!;
    const [g2, id] = pasteNode(g, etc);
    expect(id).toBe("etc_2");
    const copy = g2.nodes.find((n) => n.id === id)!;
    expect(copy).toEqual({ id: "etc_2", op: etc.op, inputs: [], params: etc.params ?? {} });
    expect(pasteNode(g2, copy)[1]).toBe("etc_3");
  });

  it("sends inputs before the nodes that read them, without empty fields", () => {
    const ir = toIr(field());
    expect(ir.nodes.map((n) => n.id)).toEqual(["ndvi", "kc", "et0", "etc"]);
    expect(ir.nodes.find((n) => n.id === "et0")).toEqual({ id: "et0", op: "openmeteo/et0@1" });
    expect(ir.catalog).toBe("0.1.0");
    for (const [i, n] of ir.nodes.entries()) {
      for (const input of n.inputs ?? []) expect(ir.nodes.findIndex((m) => m.id === input)).toBeLessThan(i);
    }
  });

  it("connects, refuses a cycle, and detaches", () => {
    let g = connect(field(), "etc", "kc", 1);
    expect(g).toMatch(/already depends on/);
    expect(connect(field(), "kc", "kc", 0)).toMatch(/its own output/);
    g = connect(field(), "ndvi", "etc", 1) as Graph;
    expect(g.nodes[0].inputs).toEqual(["kc", "ndvi"]);
    g = connect(g, "et0", "kc", 5) as Graph;
    expect(g.nodes[1].inputs).toEqual(["ndvi", "et0"]);
    g = disconnect(g, "kc", 0);
    expect(g.nodes[1].inputs).toEqual(["et0"]);
  });

  it("removes a node and its uses", () => {
    const g = removeNode(field(), "kc");
    expect(g.nodes.map((n) => n.id)).toEqual(["etc", "ndvi", "et0"]);
    expect(g.nodes[0].inputs).toEqual(["et0"]);
  });

  it("renames a node where it is read, formulas included", () => {
    const g = rename(field(), "ndvi", "ndvi_s2") as Graph;
    expect(g.nodes[1]).toMatchObject({ inputs: ["ndvi_s2"], params: { expr: "1.44 * ndvi_s2 - 0.1" } });
    expect(g.nodes[2].id).toBe("ndvi_s2");
    expect(rename(field(), "ndvi", "et0")).toMatch(/taken/);
    expect(rename(field(), "ndvi", "NDVI")).toMatch(/not an id/);
    // A longer name that starts with the id is another name.
    const h = setParam(field(), "kc", "expr", "ndvi_max - ndvi");
    expect((rename(h, "ndvi", "v") as Graph).nodes[1].params?.expr).toBe("ndvi_max - v");
  });

  it("sets and removes params", () => {
    let g = setParam(field(), "ndvi", "cloud_max", 30);
    expect(g.nodes[2].params).toEqual({ cloud_max: 30 });
    g = setParam(g, "ndvi", "cloud_max", undefined);
    expect(g.nodes[2].params).toEqual({});
  });

  it("finds the node and the param of an engine error", () => {
    const sent = toIr(field());
    expect(nodeAt(sent, "/nodes/0/params/freq")).toBe(sent.nodes[0].id);
    expect(nodeAt(sent, "/nodes/3")).toBe(sent.nodes[3].id);
    expect(nodeAt(sent, "/nodes/9/inputs")).toBeUndefined();
    expect(nodeAt(sent, null)).toBeUndefined();
    expect(paramAt("/nodes/0/params/freq")).toBe("freq");
    expect(paramAt("/nodes/0/inputs/1")).toBeUndefined();
  });

  it("lays nodes out in columns by their longest path from a source", () => {
    const at = layers(field());
    expect(at.get("ndvi")?.[0]).toBe(0);
    expect(at.get("et0")?.[0]).toBe(0);
    expect(at.get("kc")?.[0]).toBe(1);
    expect(at.get("etc")?.[0]).toBe(2);
    expect(new Set([at.get("ndvi")?.[1], at.get("et0")?.[1]])).toEqual(new Set([0, 1]));
    // A cycle the engine will refuse still gets a place.
    const cyclic: Graph = { ir: "agrotwin/1", nodes: [{ id: "a", op: "core/expr@1", inputs: ["a"] }] };
    expect(layers(cyclic).has("a")).toBe(true);
  });

  it("keeps triggers and scenarios, and sends them only when there are some", () => {
    let g = setTrigger(field(), 5, { every: "daily", layer: "etc", format: "geojson", uri: "out/" });
    g = setTrigger(g, 1, { on: "kc", format: "cog", uri: "kc.tif" });
    expect(g.triggers?.map((t) => t.on ?? t.every)).toEqual(["daily", "kc"]);
    g = addScenario(g, "dry") as Graph;
    expect(addScenario(g, "dry")).toMatch(/already/);
    expect(addScenario(g, "Dry")).toMatch(/not a name/);
    g = setReplacement(g, "dry", "et0", readReplacement(" 0 ")!);
    g = setReplacement(g, "dry", "kc", readReplacement("ndvi")!);
    expect(g.scenarios).toEqual({ dry: { et0: 0, kc: { layer: "ndvi" } } });
    expect(readReplacement("  ")).toBeUndefined();
    expect(toIr(g).scenarios).toEqual(g.scenarios);
    expect(toIr(g).triggers).toHaveLength(2);

    const empty = removeScenario(setTrigger(g, 0, undefined), "dry");
    expect(toIr(setTrigger(empty, 0, undefined))).not.toHaveProperty("triggers");
    expect(toIr(empty)).not.toHaveProperty("scenarios");
  });

  it("renames and removes a node in triggers and scenarios too", () => {
    let g = setTrigger(field(), 0, { on: "kc", layer: "kc", format: "cog", uri: "kc.tif" });
    g = setReplacement(addScenario(g, "dry") as Graph, "dry", "et0", { layer: "kc" });
    g = setReplacement(g, "dry", "kc", 0.5);
    const r = rename(g, "kc", "kc2") as Graph;
    expect(r.triggers).toEqual([{ on: "kc2", layer: "kc2", format: "cog", uri: "kc.tif" }]);
    expect(r.scenarios).toEqual({ dry: { et0: { layer: "kc2" }, kc2: 0.5 } });
    const d = removeNode(g, "kc");
    expect(d.scenarios).toEqual({ dry: {} });
    expect(d.triggers).toHaveLength(1);
  });

  it("finds the trigger and the scenario of an engine error", () => {
    expect(triggerAt("/triggers/1/every")).toEqual([1, "every"]);
    expect(triggerAt("/triggers/0")).toEqual([0, undefined]);
    expect(scenarioAt("/scenarios/dry/rain")).toEqual(["dry", "rain"]);
    expect(scenarioAt("/nodes/0")).toBeUndefined();
  });
});

describe("steps inside a flow node", () => {
  const g = {
    ir: "agrotwin/1",
    nodes: [
      { id: "plot", op: "core/shape@1", params: {} },
      { id: "trees", op: "agrotwin/count_trees@1", inputs: ["plot"], params: { darkest: 145 } },
    ],
  };

  it("belong to their node, and change when it does", () => {
    expect(flowOf(g, "trees__cover")).toBe("trees");
    expect(flowOf(g, "trees")).toBeUndefined();
    expect(flowOf(g, "other__cover")).toBeUndefined();
    const before = signature(g, "trees__cover");
    expect(before).not.toBe(signature(g, "trees__crown"));
    const darker = { ...g, nodes: [g.nodes[0], { ...g.nodes[1], params: { darkest: 150 } }] };
    expect(signature(darker, "trees__cover")).not.toBe(before);
  });
});
