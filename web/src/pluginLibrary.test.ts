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
);

describe("plugin library", () => {
  it("lists the plugins on first and gives each the steps of its namespace", () => {
  });
  it("searches names, steps and tags with every word", () => {
    expect(search(list, "EMITTERS network", "all")).toHaveLength(1);
    expect(search(list, "nothing", "all")).toHaveLength(0);
  });
  it("filters by on and off", () => {
    expect(search(list, "", "off").map((e) => e.plugin.name)).toEqual(["epanet"]);
  });
  it("points at the steps a query matches", () => {
    expect(matching(list[0], "lay")).toHaveLength(1);
    expect(matching(list[0], "zzz")).toHaveLength(0);
  });
});
