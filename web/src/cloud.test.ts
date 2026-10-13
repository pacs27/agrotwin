import { describe, expect, it } from "vitest";
import { aboutOf, ago, flowName, freeName, hueOf, modulesOf, sha256, topicOf, syncRows, type Card } from "./cloud";

const card = (name: string, sha: string): Card => ({
  id: name,
  owner: "me",
  name,
  about: "",
  tags: [],
  visibility: "private",
  sha256: sha,
  created_at: "2026-10-01T00:00:00Z",
  updated_at: "2026-10-01T00:00:00Z",
  owner_name: "Ana",
  owner_avatar: null,
  stars: 0,
  ratings: 0,
  comments: 0,
  my_stars: null,
  version: 1,
});

describe("cloud", () => {
  it("names a flow after its file", () => {
    expect(flowName("olive grove.twin.yaml")).toBe("olive grove");
    expect(flowName("ndvi.twin.yml")).toBe("ndvi");
  });

  it("tells the twins of the folder from their copies in the cloud", () => {
    const rows = syncRows(
      { "ndvi.twin.yaml": "a", "olives.twin.yaml": "b", "vines.twin.yaml": "c" },
      [card("olives", "b"), card("vines", "x"), card("wheat", "d")],
    );
    expect(rows.map((r) => [r.name, r.state, r.file, r.card?.id])).toEqual([
      ["ndvi", "here", "ndvi.twin.yaml", undefined],
      ["olives", "same", "olives.twin.yaml", "olives"],
      ["vines", "changed", "vines.twin.yaml", "vines"],
      ["wheat", "cloud", undefined, "wheat"],
    ]);
  });

  it("hashes text as the database does (UTF-8, hex)", async () => {
    expect(await sha256("")).toBe("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    expect(await sha256("ñ")).toHaveLength(64);
  });

  it("reads what a twin is about", () => {
    expect(aboutOf("ir: agrotwin/1\nabout: 'NDVI of a plot'\nnodes: []\n")).toBe("NDVI of a plot");
    expect(aboutOf("nodes: []\n")).toBe("");
    expect(aboutOf("# The NDVI of a plot. Asked from a\n# browser.\n#\nir: agrotwin/1\n")).toBe("The NDVI of a plot.");
    expect(aboutOf("flow:\n  title: Count trees\n")).toBe("Count trees");
  });

  it("finds a name no twin of the folder has", () => {
    expect(freeName("ndvi", ["olives.twin.yaml"])).toBe("ndvi");
    expect(freeName("NDVI", ["ndvi.twin.yaml", "ndvi 2.twin.yaml"])).toBe("NDVI 3");
  });

  it("tells what a flow is about, tags first", () => {
    expect(topicOf({ tags: ["tutorial", "ndvi"], name: "x", about: "" })).toBe("tutorial");
    expect(topicOf({ tags: [], name: "olive water stress", about: "irrigation of a grove" })).toBe("water");
    expect(topicOf({ tags: ["vine", "prescription"], name: "zones", about: "" })).toBe("trees");
    expect(topicOf({ tags: [], name: "vigour", about: "from NDVI" })).toBe("satellite");
    expect(topicOf({ tags: [], name: "my twin", about: "" })).toBe("other");
  });

  it("gives a name always the same colour", () => {
    expect(hueOf("ndvi")).toBe(hueOf("ndvi"));
    expect(hueOf("ndvi")).toBeGreaterThanOrEqual(0);
    expect(hueOf("ndvi")).toBeLessThan(360);
  });

  it("says when in a few words", () => {
    const now = Date.parse("2026-10-09T12:00:00Z");
    expect(ago("2026-10-09T11:59:50Z", now)).toBe("just now");
    expect(ago("2026-10-09T11:00:00Z", now)).toBe("1 hour ago");
    expect(ago("2026-10-06T12:00:00Z", now)).toBe("3 days ago");
    expect(ago("2024-10-09T12:00:00Z", now)).toBe("2 years ago");
  });
});

describe("modulesOf", () => {
  const sha = `sha256:${"ab".repeat(32)}`;
  it("reads the modules block the engine writes", () => {
    const yaml = `ir: agrotwin/1\n\nmodules:\n  basics: "${sha}"\n  more: ${sha}\n\nnodes:\n  - { id: a, op: basics/linear@1 }\n`;
    expect(modulesOf(yaml)).toEqual({ basics: sha, more: sha });
  });
  it("is empty for a twin with none", () => {
    expect(modulesOf("ir: agrotwin/1\nnodes: []\n")).toEqual({});
  });
});
