import { describe, expect, it } from "vitest";
import {
  addRequestParam,
  removeRequestParam,
  requestParams,
  bboxOf,
  cardEndpoint,
  httpCards,
  isCard,
  isPage,
  outFits,
  outName,
  pair,
  unpair,
  endpointAt,
  shapesOf,
  freePath,
  setEndpoint,
  urlPath,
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
  pasteNodes,
  GROUP,
  opKey,
  readReplacement,
  removeNode,
  removeScenario,
  rename,
  scenarioAt,
  setNote,
  setParam,
  setReplacement,
  setTrigger,
  toIr,
  triggerAt,
  type Graph,
  sinks,
  dependsOn,
  lanes,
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

  it("pastes several nodes wired among them, without the inputs left out", () => {
    const g = field();
    const kc = g.nodes.find((n) => n.id === "kc")!;
    const etc = g.nodes.find((n) => n.id === "etc")!;
    const [g2, ids] = pasteNodes(g, [kc, etc]);
    expect(ids).toEqual(["kc_2", "etc_2"]);
    const copy = g2.nodes.find((n) => n.id === "etc_2")!;
    expect(copy.inputs).toEqual((etc.inputs ?? []).filter((i) => i === "kc").map(() => "kc_2"));
    expect(g2.nodes).toHaveLength(g.nodes.length + 2);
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
    expect(at.get("kc")?.[0]).toBe(1);
    expect(at.get("etc")?.[0]).toBe(2);
    // A source read only later sits just before the step that reads it, below the others there.
    expect(at.get("et0")).toEqual([1, 1]);
    // A chain stays on one row; a step with two inputs goes between them.
    expect(at.get("ndvi")?.[1]).toBe(0);
    expect(at.get("kc")?.[1]).toBe(0);
    expect(at.get("etc")?.[1]).toBe(0.5);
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

  it("keeps a node's note trimmed, and takes a blank one away", () => {
    const g = setNote(field(), "kc", "  Crop coefficient from NDVI (FAO-56 fit).\n");
    expect(g.nodes.find((n) => n.id === "kc")?.note).toBe("Crop coefficient from NDVI (FAO-56 fit).");
    expect(toIr(g).nodes.find((n) => n.id === "kc")?.note).toBe("Crop coefficient from NDVI (FAO-56 fit).");
    const blank = setNote(g, "kc", "  ");
    expect(blank.nodes.find((n) => n.id === "kc")).not.toHaveProperty("note");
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

describe("the signature of a group", () => {
  const twin = (reference: string) => ({
    ir: "agrotwin/1",
    nodes: [
      { id: "plots", op: "core/group@1", inputs: [], params: {}, steps: { nodes: [{ id: "a", op: "sigpac/recinto@1", params: { reference } }] } },
      { id: "photo", op: "core/group@1", inputs: ["plots.a"], params: {}, steps: { nodes: [] } },
    ],
  });

  it("changes with the group's steps, so two twins with groups of one name do not share results", () => {
    expect(signature(twin("14:900:0:0:68:122:2"), "photo")).not.toBe(signature(twin("14:42:0:0:30:157:1"), "photo"));
    expect(signature(twin("14:42:0:0:30:157:1"), "photo")).toBe(signature(twin("14:42:0:0:30:157:1"), "photo"));
  });
});

describe("HTTP in and out", () => {
  const g = {
    ir: "agrotwin/1",
    nodes: [
      { id: "gauge", op: "http/webhook@1", params: { path: "/Rain/" } },
      { id: "ndvi", op: "core/const@1", params: { value: 1 } },
    ],
  };

  it("give each URL its own path, as the engine writes it", () => {
    expect(urlPath(" /NDVI/Latest/ ")).toBe("ndvi/latest");
    expect(freePath(g, "rain")).toBe("rain_2");
    const served = setEndpoint(g, 0, { path: "ndvi", layer: "ndvi", format: "png" });
    expect(freePath(served, "ndvi")).toBe("ndvi_2");
    expect(toIr(served).endpoints).toHaveLength(1);
    expect(toIr(setEndpoint(served, 0, undefined)).endpoints).toBeUndefined();
  });

  it("follow the layer they answer with", () => {
    const served = setEndpoint(g, 0, { path: "ndvi", layer: "ndvi", format: "png" });
    expect((rename(served, "ndvi", "vigour") as typeof served).endpoints?.[0].layer).toBe("vigour");
    expect(removeNode(served, "ndvi").endpoints).toEqual([]);
    expect(endpointAt("/endpoints/0/path")).toEqual([0, "path"]);
    expect(endpointAt("/triggers/0")).toBeUndefined();
  });

  it("let a request set settings, each a port of the HTTP in", () => {
    const served = setEndpoint(g, 0, { path: "ndvi", layer: "ndvi", format: "png" });
    const [one, dose] = addRequestParam(served, 0, "core/number@1", 0, "dose");
    const [two, at] = addRequestParam(one, 0, "core/date@1", "2026-04-01", "at");
    expect([dose, at]).toEqual(["dose", "date"]);
    expect(two.endpoints?.[0].params).toEqual(["dose", "date"]);
    expect(requestParams(two, [{ id: "http:loose:1", kind: "in", params: ["rate"] }])).toEqual(
      new Map([["dose", "http:in:0"], ["date", "http:in:0"], ["rate", "http:loose:1"]]),
    );
    const wired = setParam(two, "ndvi", "value", { from: "dose" });
    const renamed = rename(wired, "dose", "rate") as typeof wired;
    expect(renamed.endpoints?.[0].params).toEqual(["rate", "date"]);
    const gone = removeRequestParam(renamed, 0, "rate");
    expect(gone.endpoints?.[0].params).toEqual(["date"]);
    expect(gone.nodes.find((n) => n.id === "ndvi")?.params?.value).toBe(0);
    expect(removeNode(gone, "date").endpoints?.[0].params).toBeUndefined();
  });
});

describe("a plot the request brings", () => {
  const g = {
    ir: "agrotwin/1",
    nodes: [
      { id: "plot", op: "core/shape@1", params: { geometry: { type: "Polygon", coordinates: [[[-4.345, 37.655], [-4.34, 37.655], [-4.34, 37.658], [-4.345, 37.655]]] } } },
      { id: "other", op: "core/shape@1", params: {} },
      { id: "ndvi", op: "sentinel2/ndvi@1", inputs: ["plot"] },
    ],
    endpoints: [{ path: "ndvi", layer: "ndvi", format: "png", shape: "plot" }],
  };

  it("is a drawn shape the layer is computed from, and follows it", () => {
    expect(shapesOf(g, "ndvi")).toEqual(["plot"]);
    expect(bboxOf(g.nodes[0].params?.geometry)).toBe("-4.345,37.655,-4.34,37.658");
    expect(bboxOf({ type: "Feature", geometry: g.nodes[0].params?.geometry })).toBe("-4.345,37.655,-4.34,37.658");
    expect((rename(g, "plot", "field") as Graph).endpoints?.[0].shape).toBe("field");
    expect(removeNode(g, "plot").endpoints).toEqual([{ path: "ndvi", layer: "ndvi", format: "png" }]);
  });
});

describe("HTTP cards on the canvas", () => {
  const g: Graph = {
    ir: "agrotwin/1",
    nodes: [
      { id: "plot", op: "core/shape@1", params: {} },
      { id: "field", op: "core/shape@1", params: {} },
      { id: "et0", op: "openmeteo/et0@1" },
      { id: "ndvi", op: "sentinel2/ndvi@1", inputs: ["plot"] },
    ],
    endpoints: [{ path: "ndvi", layer: "ndvi", format: "png", shape: "plot" }],
  };

  it("are an HTTP in and an HTTP out per URL, then the loose ones", () => {
    expect(httpCards(g, [{ id: "http:loose:1", kind: "in" }]).map((c) => [c.id, c.wired, c.endpoint])).toEqual([
      ["http:in:0", "plot", 0],
      ["http:out:0", "ndvi", 0],
      ["http:loose:1", undefined, undefined],
    ]);
    expect(cardEndpoint("http:out:0")).toBe(0);
    expect(cardEndpoint("http:loose:1")).toBeUndefined();
    expect(isCard("plot")).toBe(false);
  });

  it("an out card answering with a page is an HTML out", () => {
    const h: Graph = { ...g, endpoints: [...g.endpoints!, { path: "ndvi/map", layer: "ndvi", format: "map", shape: "plot" }] };
    const outs = httpCards(h, [{ id: "http:loose:1", kind: "out", format: "map" }]).filter((c) => c.kind === "out");
    expect(outs.map((c) => [c.id, isPage(c.format)])).toEqual([
      ["http:out:0", false],
      ["http:out:1", true],
      ["http:loose:1", true],
    ]);
    expect(isPage(" Map ")).toBe(true);
    expect(isPage(undefined)).toBe(false);
  });

  it("are named by the one format each answers in, and take only what that format holds", () => {
    expect(["png", "cog", "geojson", "json", "csv", "map", undefined].map(outName)).toEqual([
      "Image out", "GeoTIFF out", "GeoJSON out", "JSON out", "CSV out", "HTML out", "HTTP out",
    ]);
    const grid = { kind: "pointwise", resolution: "10m" };
    const zones = { kind: "reduce", resolution: "10m" };
    const points = { kind: "source", points: [[0, 0]] };
    expect(["png", "map", "csv"].map((f) => outFits(f, grid))).toEqual([true, true, true]);
    expect(["png", "map", "csv"].map((f) => outFits(f, zones))).toEqual([false, false, true]);
    expect(["cog", "map", "geojson"].map((f) => outFits(f, points))).toEqual([false, true, true]);
    expect(outFits("csv", { kind: "shape" })).toBe(false);
  });

  it("pair an HTTP in wired into an HTTP out, with its route, plot and params", () => {
    expect(pair(g, { path: "/Vigour/", shape: "plot" }, "ndvi", { format: "png" })).toEqual({ path: "/Vigour/", layer: "ndvi", format: "png", shape: "plot" });
    expect(pair(g, { shape: "plot" }, "ndvi", { format: "json" })).toMatchObject({ path: "ndvi_2", format: "json" });
    // No plot: a route that answers what the twin computes; the flow need not start at the HTTP in.
    expect(pair(g, {}, "et0", { format: "json" })).toEqual({ path: "et0", layer: "et0", format: "json" });
    expect(pair(g, { params: ["dose"] }, "et0", { format: "json" })).toMatchObject({ params: ["dose"] });
    expect(pair(g, { shape: "field" }, "ndvi", { format: "png" })).toMatch(/not computed from field/);
  });

  it("come apart into two loose cards, wired as they were", () => {
    const [h, loose] = unpair(g, 0, ["http:loose:1", "http:loose:2"]);
    expect(h.endpoints).toEqual([]);
    expect(loose).toEqual([
      { id: "http:loose:1", kind: "in", wired: "plot", path: "ndvi" },
      { id: "http:loose:2", kind: "out", wired: "ndvi", request: "http:loose:1", format: "png", options: undefined },
    ]);
    expect(httpCards(h, loose).map((c) => c.request)).toEqual([undefined, "http:loose:1"]);
  });
});

describe("groups", () => {
  const g: Graph = {
    ir: "agrotwin/1",
    nodes: [
      { id: "a", op: "core/input@1", params: { units: "1" } },
      {
        id: "doubled",
        op: GROUP,
        inputs: ["a"],
        steps: { inputs: ["x"], output: "out", nodes: [{ id: "out", op: "core/expr@1", inputs: ["x"], params: { expr: "x * 2" } }] },
      },
    ],
  };

  it("are sent with their steps, and described under their own key", () => {
    expect(toIr(g).nodes[1].steps).toEqual(g.nodes[1].steps);
    expect(opKey(g.nodes[1])).toBe("group:doubled");
    expect(opKey(g.nodes[0])).toBe("core/input@1");
  });

  it("are copied whole, and each copy is its own", () => {
    const [out, id] = pasteNode(g, g.nodes[1]);
    const copy = out.nodes.find((n) => n.id === id)!;
    expect(id).toBe("doubled_2");
    expect(copy.steps).toEqual(g.nodes[1].steps);
    (copy.steps!.nodes as { params: { expr: string } }[])[0].params.expr = "x * 3";
    expect((g.nodes[1].steps!.nodes as { params: { expr: string } }[])[0].params.expr).toBe("x * 2");
  });
});

describe("an output of a node of several", () => {
  const g = {
    ...emptyGraph(),
    nodes: [
      { id: "weather", op: "openmeteo/daily@1", inputs: [] },
      { id: "kc", op: "core/const@1", inputs: [] },
      { id: "loss", op: "core/expr@1", inputs: ["weather.et0", "kc"], params: { expr: "weather.et0 * kc" } },
    ],
  };

  it("is read from its node", () => {
    expect(sinks(g)).toEqual(["loss"]);
    expect(dependsOn(g, "loss", "weather")).toBe(true);
    expect(layers(g).get("loss")![0]).toBeGreaterThan(layers(g).get("weather")![0]);
  });

  it("is renamed and removed with its node", () => {
    const renamed = rename(g, "weather", "meteo");
    expect(typeof renamed !== "string" && renamed.nodes[2]).toMatchObject({
      inputs: ["meteo.et0", "kc"],
      params: { expr: "meteo.et0 * kc" },
    });
    expect(removeNode(g, "weather").nodes.find((n) => n.id === "loss")!.inputs).toEqual(["kc"]);
  });
});

describe("lanes", () => {
  const g: Graph = {
    ir: "agrotwin/1",
    nodes: [
      { id: "plot", op: "core/shape@1", inputs: [] },
      { id: "s2_a", op: "sentinel2/l2a@2", inputs: ["plot"] },
      { id: "ndvi_a", op: "core/spectral_index@1", inputs: ["s2_a"] },
      { id: "rank_a", op: "core/percent_rank@1", inputs: ["ndvi_a"] },
      { id: "s2_b", op: "sentinel2/l2a@2", inputs: ["plot"] },
      { id: "ndvi_b", op: "core/spectral_index@1", inputs: ["s2_b"] },
      { id: "dem", op: "pnoa/lidar@1", inputs: ["plot"] },
      { id: "slope", op: "core/slope@2", inputs: ["dem"] },
      { id: "both", op: "core/expr@1", inputs: ["slope", "ndvi_b"] },
    ],
  };
  const shape = (id: string) => id === "plot";

  it("runs ends with nothing in common side by side, past the shapes they share", () => {
    expect(lanes(g, ["rank_a", "ndvi_b", "slope"], shape)).toEqual([["rank_a"], ["ndvi_b"], ["slope"]]);
  });

  it("keeps ends that read a common step in one lane, joining lanes as needed", () => {
    expect(lanes(g, ["rank_a", "ndvi_a"], shape)).toEqual([["rank_a", "ndvi_a"]]);
    expect(lanes(g, ["ndvi_b", "rank_a", "slope", "both"], shape)).toEqual([["ndvi_b", "slope", "both"], ["rank_a"]]);
    expect(lanes(g, ["rank_a", "ndvi_b"])).toEqual([["rank_a", "ndvi_b"]]);
  });
});
