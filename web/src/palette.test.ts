import { describe, expect, it } from "vitest";
import type { Describe, OpDoc } from "./api";
import { sections } from "./palette";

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

  it("searches titles, groups and families, and drops what is left empty", () => {
    expect(sections(doc, "landsat").map((s) => s.sector.key)).toEqual(["sources"]);
    const weather = sections(doc, "weather")[0].groups;
    expect(weather.map((g) => g.group?.key)).toEqual(["weather"]);
    expect(sections(doc, "nothing like it")).toEqual([]);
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
