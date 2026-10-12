import { describe, expect, it } from "vitest";
import type { OpDoc, PluginDoc } from "./api";
import { entries, matching, search } from "./pluginLibrary";

const plugin = (name: string, installed: boolean): PluginDoc => ({
  name,
  version: "0.1.0",
  description: `${name} things`,
  namespaces: [name],
  installed,
});
const op = (id: string, title: string, extra: Partial<OpDoc> = {}) => ({ op: id, title, summary: `${title}.`, ...extra }) as OpDoc;

const list = entries(
  [plugin("epanet", false), plugin("acme", true)],
  [op("acme/layout@1", "Lay a drip network", { tags: ["emitters"] }), op("acme/old@1", "Old", { replaced_by: "acme/layout@1" }), op("core/add@1", "Add")],
);

describe("plugin library", () => {
  it("lists the plugins on first and gives each the steps of its namespace", () => {
    expect(list.map((e) => e.plugin.name)).toEqual(["acme", "epanet"]);
    expect(list[0].ops.map((o) => o.op)).toEqual(["acme/layout@1"]);
  });
  it("searches names, steps and tags with every word", () => {
    expect(search(list, "drip", "all").map((e) => e.plugin.name)).toEqual(["acme"]);
    expect(search(list, "EMITTERS network", "all")).toHaveLength(1);
    expect(search(list, "nothing", "all")).toHaveLength(0);
  });
  it("filters by on and off", () => {
    expect(search(list, "", "off").map((e) => e.plugin.name)).toEqual(["epanet"]);
    expect(search(list, "", "on").map((e) => e.plugin.name)).toEqual(["acme"]);
  });
  it("points at the steps a query matches", () => {
    expect(matching(list[0], "lay")).toHaveLength(1);
    expect(matching(list[0], "zzz")).toHaveLength(0);
  });
});
