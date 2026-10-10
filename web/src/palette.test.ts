import { describe, expect, it } from "vitest";
import type { Describe, OpDoc } from "./api";
import { hidden, sections, starred, topTags } from "./palette";

function op(id: string, sector: string, more: Partial<OpDoc> = {}): OpDoc {
  return {
    op: id,
    origin: "native",
    title: id.split("/")[1].split("@")[0],
    sector,
    help: "",
    summary: "",
    kinds: ["raster"],
    inputs: { min: 0, max: 0, names: [] },
    params: [],
    ...more,
  };
}

const sector = (key: string) => ({ key, title: key, summary: "" });

const doc: Describe = {
  format: "agrotwin/describe/1",
  engine: "0",
  catalog: "0",
  sectors: [sector("sources"), sector("time"), sector("zones")],
  groups: [
    { key: "satellite", sector: "sources", title: "Satellite", summary: "" },
    { key: "weather", sector: "sources", title: "Weather", summary: "" },
  ],
  ops: [
    op("core/input@1", "sources"),
    op("openmeteo/rain@1", "sources", { group: "weather", family: "Open-Meteo" }),
    op("sentinel2/ndvi@1", "sources", { group: "satellite", family: "Sentinel-2" }),
    op("landsat/ndvi@1", "sources", { group: "satellite", family: "Landsat" }),
    op("sentinel2/rgb@1", "sources", { group: "satellite", family: "Sentinel-2" }),
    op("core/aggregate@1", "zones", { also: ["time"] }),
    op("core/aggregate@2", "zones", { also: ["time"] }),
  ],
  variables: [],
  triggers: { when: [], schedule: { summary: "", spellings: [] }, formats: [], uri: "" },
};

describe("palette", () => {
  it("lists sector > group > family > op, loose ops first", () => {
    const [sources] = sections(doc);
    expect(sources.groups.map((g) => g.group?.key)).toEqual([undefined, "satellite", "weather"]);
    const satellite = sources.groups[1].families;
    expect(satellite.map((f) => f.family)).toEqual(["Sentinel-2", "Landsat"]);
    expect(satellite[0].ops.map((o) => o.op)).toEqual(["sentinel2/ndvi@1", "sentinel2/rgb@1"]);
  });

  it("lists an op in the sectors it names in `also`, newest version only", () => {
    const keys = sections(doc).map((s) => [s.sector.key, s.groups.flatMap((g) => g.families.flatMap((f) => f.ops.map((o) => o.op)))]);
    expect(keys).toContainEqual(["time", ["core/aggregate@2"]]);
    expect(keys).toContainEqual(["zones", ["core/aggregate@2"]]);
  });

  it("leaves out an op another replaced", () => {
    const old = op("sentinel2/ndvi@1", "sources", { group: "satellite", family: "Sentinel-2", replaced_by: "sentinel2/l2a@1" });
    const now = op("sentinel2/l2a@1", "sources", { group: "satellite", family: "Sentinel-2" });
    const listed = sections({ ...doc, ops: [old, now] }).flatMap((s) => s.groups.flatMap((g) => g.families.flatMap((f) => f.ops.map((o) => o.op))));
    expect(listed).toEqual(["sentinel2/l2a@1"]);
  });

  it("leaves out an op the engine hides, even when searched for", () => {
    const flow = op("agrotwin/count_trees@1", "zones", { title: "Count trees", hidden: true });
    const step = op("core/peaks@1", "zones", { title: "Local maxima", tags: ["trees"] });
    const listed = (q: string) => sections({ ...doc, ops: [flow, step] }, q).flatMap((s) => s.groups.flatMap((g) => g.families.flatMap((f) => f.ops.map((o) => o.op))));
    expect(listed("")).toEqual(["core/peaks@1"]);
    expect(listed("trees")).toEqual(["core/peaks@1"]);
  });

  it("searches titles, groups and families, and drops what is left empty", () => {
    expect(sections(doc, "landsat").map((s) => s.sector.key)).toEqual(["sources"]);
    const weather = sections(doc, "weather")[0].groups;
    expect(weather.map((g) => g.group?.key)).toEqual(["weather"]);
    expect(sections(doc, "nothing like it")).toEqual([]);
  });

  it("lists a search-only op only while searching, or when starred", () => {
    const fill = op("terrain/fill_depressions@1", "zones", { title: "Fill depressions", search_only: true, tags: ["sinks", "water"] });
    const all = { ...doc, ops: [...doc.ops, fill] };
    const ids = (q?: string, favs: string[] = []) =>
      sections(all, q, favs).flatMap((s) => s.groups.flatMap((g) => g.families.flatMap((f) => f.ops.map((o) => o.op))));
    expect(ids()).not.toContain("terrain/fill_depressions@1");
    expect(ids("fill dep")).toEqual(["terrain/fill_depressions@1"]);
    expect(ids(undefined, ["terrain/fill_depressions"])).toContain("terrain/fill_depressions@1");
    expect(hidden(all)).toBe(1);
  });

  it("searches tags, and every word of a query in any order", () => {
    const wet = op("terrain/wetness@1", "zones", { title: "Wetness index", tags: ["waterlogging", "TWI"] });
    const all = { ...doc, ops: [...doc.ops, wet] };
    const ids = (q: string) => sections(all, q).flatMap((s) => s.groups.flatMap((g) => g.families.flatMap((f) => f.ops.map((o) => o.op))));
    expect(ids("waterlogging")).toEqual(["terrain/wetness@1"]);
    expect(ids("twi wetness")).toEqual(["terrain/wetness@1"]);
    expect(ids("twi rain")).toEqual([]);
  });

  it("lists favourites in the order starred, newest version, and the most shared tags", () => {
    const a = op("terrain/ponding@1", "zones", { tags: ["water", "sinks"] });
    const b = op("terrain/wetness@1", "zones", { tags: ["water", "TWI"] });
    const b2 = op("terrain/wetness@2", "zones", { tags: ["water", "TWI"] });
    const all = { ...doc, ops: [...doc.ops, a, b, b2] };
    expect(starred(all, ["terrain/wetness", "terrain/ponding", "gone/op"]).map((o) => o.op)).toEqual(["terrain/wetness@2", "terrain/ponding@1"]);
    expect(topTags(all)).toEqual(["water"]);
  });

  it("finds an op by the name of its QGIS algorithm", () => {
    const zonal = op("core/aggregate@3", "zones", { title: "Summarise", qgis: "Zonal statistics" });
    const found = sections({ ...doc, ops: [...doc.ops, zonal] }, "zonal statistics");
    expect(found.flatMap((s) => s.groups.flatMap((g) => g.families.flatMap((f) => f.ops.map((o) => o.op))))).toEqual(["core/aggregate@3"]);
  });

  it("reads a describe without groups or families", () => {
    const plain = { ...doc, groups: undefined, ops: doc.ops.map(({ group: _g, family: _f, ...o }) => o) };
    const [sources] = sections(plain);
    expect(sources.groups).toHaveLength(1);
    expect(sources.groups[0].families).toHaveLength(1);
  });
});
