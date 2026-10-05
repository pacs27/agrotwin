import { describe, expect, it } from "vitest";
import { removeNode, rename, toIr, type Graph } from "./graph";
import { complete, isSide, outputWord, removeSide, respell, sideNodes, unwireSide, wireSide, type LooseSide } from "./sides";

const base = (): Graph => ({
  ir: "agrotwin/1",
  nodes: [
    { id: "probes", op: "http/webhook@1", params: { units: "m3/m3", value: "/moisture" } },
    { id: "ndvi", op: "core/input@1", params: { units: "1" } },
    { id: "dry", op: "core/expr@1", inputs: ["probes"], params: { expr: "where(probes < 0.2, 1, 0)" } },
  ],
});

/** A twin with one of each block, as a file would bring it. */
const twin = (): Graph => ({
  ...base(),
  debug: [{ node: "ndvi", as: "stats" }],
  inject: [{ node: "probes", message: { moisture: 0.12 } }],
  triggers: [
    { every: "daily", layer: "ndvi", format: "geojson", uri: "file:///tmp/ndvi/" },
    { on: "dry", notify: [{ to: "me@example.com" }] },
    { every: "daily", on_new: "probes", layer: "dry", format: "cog", uri: "file:///tmp/dry.tif" },
  ],
});

/** Wires `from` onto `to` and fails the test on a refusal. */
function wired(g: Graph, loose: LooseSide[], from: string, to: string, port?: number) {
  const done = wireSide(g, loose, from, to, port);
  if (typeof done === "string") throw new Error(done);
  return done;
}

describe("side nodes", () => {
  it("are drawn from the twin's blocks, a schedule per spelling of every", () => {
    const sides = sideNodes(twin());
    expect(sides.map((s) => s.id)).toEqual(["debug:0", "inject:0", "out:0", "out:1", "out:2", "every:0"]);
    expect(sides.find((s) => s.id === "every:0")).toMatchObject({ every: "daily", fires: ["out:0", "out:2"] });
    expect(sides.find((s) => s.id === "out:1")).toMatchObject({ wired: "dry", when: "dry" });
    expect(sides.find((s) => s.id === "out:2")).toMatchObject({ wired: "dry", when: "probes", every: "every:0" });
    expect(isSide("out:1") && !isSide("ndvi")).toBe(true);
    expect(outputWord(twin().triggers![1])).toBe("notify");
    expect(outputWord({ uri: "modbus://plc:502" })).toBe("modbus");
  });

  it("leave a twin as it was: drawing it changes no entry", () => {
    const g = twin();
    const ir = toIr(g);
    expect(ir.debug).toEqual(g.debug);
    expect(ir.inject).toEqual(g.inject);
    expect(ir.triggers).toEqual(g.triggers);
  });

  it("save a debug when a step is wired into it, and an inject when it is wired into a live input", () => {
    let loose: LooseSide[] = [{ id: "debug:new:1", kind: "debug" }, { id: "inject:new:1", kind: "inject" }];
    let done = wired(base(), loose, "ndvi", "debug:new:1");
    expect(done.graph.debug).toEqual([{ node: "ndvi" }]);
    expect(done.id).toBe("debug:0");
    loose = done.loose;
    expect(wireSide(done.graph, loose, "inject:new:1", "ndvi", undefined)).toMatch(/live input/);
    done = wired(done.graph, loose, "inject:new:1", "probes");
    expect(done.graph.inject).toEqual([{ node: "probes", message: { moisture: 0.31 } }]);
    expect(done.loose).toEqual([]);
  });

  it("keep an output loose, and unsaved, until it writes something and something fires it", () => {
    let loose: LooseSide[] = [{ id: "out:new:1", kind: "output", trigger: { format: "geojson" } }];
    let done = wired(base(), loose, "ndvi", "out:new:1", 0);
    expect(done.graph.triggers).toBeUndefined();
    expect(done.loose[0].trigger).toEqual({ format: "geojson", layer: "ndvi" });
    loose = done.loose.map((l) => ({ ...l, trigger: { ...l.trigger, uri: "file:///tmp/ndvi/" } }));
    done = wired(done.graph, loose, "probes", "out:new:1", 1);
    expect(done.graph.triggers).toEqual([{ format: "geojson", layer: "ndvi", uri: "file:///tmp/ndvi/", on_new: "probes" }]);
    expect(done.id).toBe("out:0");
    expect(toIr(done.graph).triggers).toHaveLength(1);
    expect(complete({ layer: "ndvi", uri: "file:///x/" })).toBe(false);
  });

  it("let one schedule fire two outputs, written as two triggers with the same every", () => {
    const outs = (k: number): LooseSide => ({ id: `out:new:${k}`, kind: "output", trigger: { layer: "ndvi", format: "geojson", uri: `file:///tmp/${k}/` } });
    let g = base();
    let loose: LooseSide[] = [{ id: "every:new:1", kind: "schedule", every: "monday 07:00" }, outs(1), outs(2)];
    let done = wired(g, loose, "every:new:1", "out:new:1");
    expect(done.graph.triggers).toEqual([{ layer: "ndvi", format: "geojson", uri: "file:///tmp/1/", every: "monday 07:00" }]);
    // The loose schedule is now the schedule of that spelling, drawn from the twin.
    expect(done.loose.map((l) => l.id)).toEqual(["out:new:2"]);
    [g, loose] = [done.graph, done.loose];
    done = wired(g, loose, "every:0", "out:new:2");
    expect(done.graph.triggers!.map((t) => t.every)).toEqual(["monday 07:00", "monday 07:00"]);
    expect(sideNodes(done.graph).filter((s) => s.kind === "schedule")).toHaveLength(1);
    // Respelled once, both fire at the new time.
    const later = respell(done.graph, "monday 07:00", "daily");
    expect(later.triggers!.map((t) => t.every)).toEqual(["daily", "daily"]);
  });

  it("go back to loose when a wire they need is taken out, and keep what they had", () => {
    const done = unwireSide(twin(), [], "out:0", 1, "every:0");
    expect(done.graph.triggers).toHaveLength(2);
    expect(done.loose[0].trigger).toEqual({ layer: "ndvi", format: "geojson", uri: "file:///tmp/ndvi/" });
    const debug = unwireSide(twin(), [], "debug:0", 0);
    expect(debug.graph.debug).toBeUndefined();
    expect(debug.loose[0].kind).toBe("debug");
  });

  it("are removed with their entry; a schedule removed leaves its outputs without it", () => {
    const g = removeSide(twin(), [], "every:0").graph;
    expect(g.triggers![0].every).toBeUndefined();
    expect(g.triggers![2]).toEqual({ on_new: "probes", layer: "dry", format: "cog", uri: "file:///tmp/dry.tif" });
    expect(removeSide(twin(), [], "inject:0").graph.inject).toBeUndefined();
  });

  it("follow a node renamed, and go with a node removed", () => {
    const renamed = rename(twin(), "probes", "soil") as Graph;
    expect(renamed.inject).toEqual([{ node: "soil", message: { moisture: 0.12 } }]);
    expect(renamed.triggers![2].on_new).toBe("soil");
    const gone = removeNode(twin(), "ndvi");
    expect(gone.debug).toBeUndefined();
  });
});
