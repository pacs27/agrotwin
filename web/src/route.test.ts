import { describe, expect, it } from "vitest";
import { parseRoute, withRoute } from "./route";

describe("route", () => {
  it("reads the page from the address", () => {
    expect(parseRoute("?twin=ndvi&hub=mine&q=olive")).toEqual({ hub: "mine", q: "olive" });
    expect(parseRoute("?flow=abc&tab=community")).toEqual({ flow: "abc", tab: "community" });
    expect(parseRoute("?page=tutorial")).toEqual({ page: "tutorial" });
    expect(parseRoute("?page=other")).toEqual({});
    expect(parseRoute("?hub=nowhere")).toEqual({ hub: "explore" });
    expect(parseRoute("?q=%20%20")).toEqual({});
  });

  it("sets the page and keeps the twin", () => {
    const at = "http://127.0.0.1:8765/?twin=ndvi&hub=explore&q=old";
    expect(withRoute(at, { flow: "abc" })).toBe("http://127.0.0.1:8765/?twin=ndvi&flow=abc");
    expect(withRoute(at, {})).toBe("http://127.0.0.1:8765/?twin=ndvi");
  });

  it("goes round", () => {
    const route = { hub: "explore" as const, q: "water use", topic: "water", sort: "new" };
    expect(parseRoute(new URL(withRoute("http://h/", route)).search)).toEqual(route);
  });
});
