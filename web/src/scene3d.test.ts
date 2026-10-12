import { describe, expect, it } from "vitest";
import { densify, distance, merge, metres, offset, PLAIN, pointsOf, Sampler, seconds, thingsOf, type Layer } from "./scene3d";
import { scaleOf, type Raster } from "./raster";
import { removeNode, rename, setSceneEntry, type Graph } from "./graph";

/** A 2 x 2 grid of 10 m pixels near Córdoba: one tree top (5 m tall) and a gap. */
function grid(values: number[], step = 2): Raster {
  const lattice: [number, number][] = [offset([-4.8, 37.9], 0, 0), offset([-4.8, 37.9], 20, 0), offset([-4.8, 37.9], 0, -20), offset([-4.8, 37.9], 20, -20)];
  return { width: 2, height: 2, step, lattice, times: [undefined], steps: [Float32Array.from(values)] };
}

/** A points layer: three drippers 1 m apart along a lateral. */
function drippers(flows: number[]): Raster {
  const lattice = flows.map((_, i) => offset([-4.8, 37.9], i, 0));
  return { width: flows.length, height: 1, step: 0, lattice, times: [undefined], steps: [Float32Array.from(flows)] };
}

describe("words the engine wrote", () => {
  it("reads lengths in metres and durations in seconds", () => {
    expect(metres("4m")).toBe(4);
    expect(metres("0.2m")).toBe(0.2);
    expect(metres(undefined)).toBeUndefined();
    expect(seconds("PT20H")).toBe(72_000);
    expect(seconds("P1D")).toBe(86_400);
    expect(seconds("PT1H30M")).toBe(5400);
    expect(seconds("20h")).toBeUndefined();
  });
});

describe("where things stand", () => {
  it("puts a thing on each pixel that is neither 0 nor nodata", () => {
    const pts = pointsOf({ raster: grid([5, 0, NaN, 0]) });
    expect(pts).toHaveLength(1);
    expect(pts[0].value).toBe(5);
    expect(distance(pts[0].at, offset([-4.8, 37.9], 5, -5))).toBeLessThan(0.5);
  });

  it("puts a thing on every point of a points layer, and of a shape of points", () => {
    expect(pointsOf({ raster: drippers([2.2, 2.1, NaN]) })).toHaveLength(2);
    expect(pointsOf({ shape: { type: "MultiPoint", coordinates: [[0, 0], [1, 1]] } })).toHaveLength(2);
  });

  it("makes trees as tall as a canopy height in metres, else 4 m", () => {
    const tall = thingsOf({ node: "tops", as: "tree" }, { raster: grid([5, 0, 0, 0]), units: "m" });
    expect(tall.trees[0].height).toBe(5);
    expect(tall.trees[0].crown).toBeCloseTo(5.5);
    const counted = thingsOf({ node: "tops", as: "tree" }, { raster: grid([1, 0, 0, 0]), units: "1" });
    expect(counted.trees[0].height).toBe(4);
    const given = thingsOf({ node: "tops", as: "tree", height: "3m", size: "2.5m" }, { raster: grid([1, 0, 0, 0]) });
    expect(given.trees[0]).toMatchObject({ height: 3, crown: 2.5 });
  });

  it("colours each tree by the layer under it", () => {
    const ndvi: Layer = { name: "ndvi", raster: grid([0.8, 0.8, 0.2, 0.2]) };
    ndvi.scale = scaleOf(ndvi.raster!.steps, ["#ff0000", "#00ff00"]);
    const [tree] = thingsOf({ node: "tops", as: "tree", colour: "ndvi" }, { raster: grid([1, 0, 0, 0]) }, ndvi).trees;
    expect(tree.about).toBe("ndvi 0.8");
    expect(tree.colour[1]).toBeGreaterThan(tree.colour[0]);
    // Off the colour layer, a tree keeps its plain green.
    const [far] = thingsOf({ node: "s", as: "tree", colour: "ndvi" }, { shape: { type: "Point", coordinates: [10, 10] } }, ndvi).trees;
    expect(far.colour).toEqual(PLAIN.tree);
  });

  it("colours drippers by their own values, or by the nearest point of another points layer", () => {
    const own: Layer = { raster: drippers([1, 2, 3]) };
    own.scale = scaleOf(own.raster!.steps, ["#000000", "#ffffff"]);
    const d = thingsOf({ node: "flow", as: "dripper" }, own).drippers;
    expect(d.map((x) => x.colour[0])).toEqual([...d.map((x) => x.colour[0])].sort((a, b) => a - b));
    expect(new Sampler(own).value(offset([-4.8, 37.9], 1.9, 0.1))).toBe(3);
  });

  it("reads a pivot's centre and radius from its circle, and its lap", () => {
    const ring = Array.from({ length: 33 }, (_, k) => offset([-4.8, 37.9], 300 * Math.sin((k * Math.PI) / 16), 300 * Math.cos((k * Math.PI) / 16)));
    const [p] = thingsOf({ node: "field", as: "pivot", turn: "PT12H" }, { shape: { type: "Polygon", coordinates: [ring] } }).pivots;
    expect(distance(p.centre, [-4.8, 37.9])).toBeLessThan(5);
    expect(p.radius).toBeCloseTo(300, -1);
    expect(p.lap).toBe(43_200);
  });

  it("stands buildings and lays pipes from shapes", () => {
    const square = [[[0, 0], [0.001, 0], [0.001, 0.001], [0, 0.001], [0, 0]]];
    const t = merge([
      thingsOf({ node: "barn", as: "block", height: "7m" }, { shape: { type: "Polygon", coordinates: square } }),
      thingsOf({ node: "net", as: "tube" }, { shape: { type: "MultiLineString", coordinates: [[[0, 0], [0.001, 0]]] } }),
    ]);
    expect(t.buildings[0].height).toBe(7);
    expect(t.tubes[0].width).toBe(0.2);
  });

  it("follows the ground along a long pipe", () => {
    const path = densify([offset([0, 0], 0, 0), offset([0, 0], 100, 0)], 8);
    expect(path.length).toBeGreaterThan(10);
    expect(distance(path[0], path[1])).toBeLessThanOrEqual(8.5);
  });
});

describe("the scene in the graph", () => {
  const g: Graph = {
    ir: "agrotwin/1",
    nodes: [
      { id: "tops", op: "core/input@1" },
      { id: "ndvi", op: "core/input@1" },
    ],
    scene: [{ node: "tops", as: "tree", colour: "ndvi" }],
  };

  it("sets, replaces and drops a node's entry", () => {
    expect(setSceneEntry(g, "tops", { node: "tops", as: "dripper" }).scene).toEqual([{ node: "tops", as: "dripper" }]);
    expect(setSceneEntry(g, "tops", undefined).scene).toBeUndefined();
  });

  it("follows a rename and a removal", () => {
    expect((rename(g, "ndvi", "vigour") as Graph).scene).toEqual([{ node: "tops", as: "tree", colour: "vigour" }]);
    expect(removeNode(g, "ndvi").scene).toEqual([{ node: "tops", as: "tree" }]);
    expect(removeNode(g, "tops").scene).toEqual([]);
  });
});

describe("machines and their water", () => {
  const ring = (pts: [number, number][]): [number, number][] => [...pts, pts[0]];
  const from = offset([-2.15, 39.02], 0, 0);
  const to = offset(from, 400, 300);
  const across = offset(from, -120, 160);

  it("lays a lateral move from its shape: its cart's way and its spans' towers", () => {
    const shape = {
      type: "Polygon" as const,
      coordinates: [ring([from, to, offset(to, -120, 160), across])],
      machine: { kind: "linear@1", params: { spans: ["64m", "64m", "64m"], overhang: "8m" } },
    };
    const t = thingsOf({ node: "machine", as: "machine", turn: "PT10H" }, { shape });
    expect(t.linears).toHaveLength(1);
    expect(t.pivots).toHaveLength(0);
    const l = t.linears[0];
    expect([l.node, l.pass, l.towers]).toEqual(["machine", 36_000, [64, 128, 192]]);
    expect(distance(l.from, from) + distance(l.to, to) + distance(l.across, across)).toBeLessThan(0.01);
  });

  it("lays a pivot at its centre with its towers where its spans end", () => {
    const centre = offset([-1.73, 39.07], 0, 0);
    const circle = Array.from({ length: 36 }, (_, k) => offset(centre, 100 * Math.sin((k * Math.PI) / 18), 100 * Math.cos((k * Math.PI) / 18)));
    const shape = { type: "Polygon" as const, coordinates: [ring(circle)], machine: { kind: "pivot@1", params: { centre, spans: ["54m", "40m"] } } };
    const [p] = thingsOf({ node: "pivot", as: "machine" }, { shape }).pivots;
    expect(p.towers).toEqual([54, 94]);
    expect(p.radius).toBeCloseTo(100, 0);
  });

  it("draws a pond and a pump", () => {
    const pond = thingsOf({ node: "pond", as: "water" }, { shape: { type: "Polygon", coordinates: [ring([from, to, across])] } });
    expect(pond.waters).toHaveLength(1);
    expect(pond.waters[0].colour).toEqual(PLAIN.water);
    const pump = thingsOf({ node: "pump", as: "pump", size: "4m" }, { shape: { type: "Point", coordinates: from } });
    expect(pump.pumps.map((p) => [p.node, p.size])).toEqual([["pump", 4]]);
  });
});
