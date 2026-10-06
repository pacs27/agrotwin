import { describe, expect, it } from "vitest";
import { completions, inputNames, starter } from "./code";

describe("a Python node's names", () => {
  it("lists a layer by its id and a shape with its mask and GeoJSON", () => {
    const names = inputNames([
      { id: "dem", shape: false },
      { id: "plot", shape: true },
    ]).map((n) => n.label);
    expect(names).toEqual(["dem", "plot", "plot.mask", "plot.geojson"]);
  });

  it("completes the inputs, the grid and the libraries, each once", () => {
    const labels = completions([{ id: "ndvi", shape: false }]).map((n) => n.label);
    expect(labels).toContain("ndvi");
    expect(labels).toContain("grid.resolution");
    expect(labels).toContain("ndimage.uniform_filter");
    expect(new Set(labels).size).toBe(labels.length);
  });

  it("starts from the inputs it has", () => {
    expect(starter([{ id: "dem", shape: false }, { id: "plot", shape: true }])).toContain("np.where(plot.mask, dem, np.nan)");
    expect(starter([])).toContain("Connect");
  });
});
