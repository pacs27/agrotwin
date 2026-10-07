import { describe, expect, it } from "vitest";
import { choiceWords, lengthNumber, timeWords, widgetOf } from "./params";

describe("widgetOf", () => {
  it("lists the words of an enum in plain words", () => {
    const w = widgetOf({ name: "method", schema: { type: "string", enum: ["linear", "ffill"] } });
    expect(w).toEqual({
      kind: "choice",
      options: [
        { value: "linear", label: "Linear between values" },
        { value: "ffill", label: "Keep the last value" },
      ],
    });
  });

  it("gives a slider to a number between two bounds", () => {
    expect(widgetOf({ name: "cloud_max", schema: { type: "number", minimum: 0, maximum: 100 } })).toEqual({ kind: "slider", min: 0, max: 100, step: 1 });
    expect(widgetOf({ name: "power", schema: { type: "number", exclusiveMinimum: 0, maximum: 10 } })).toMatchObject({ kind: "slider", step: 0.1 });
  });

  it("types a number with no bounds", () => {
    expect(widgetOf({ name: "set", schema: { type: "number" } })).toEqual({ kind: "number", integer: false });
  });

  it("reads metres and square metres as numbers", () => {
    expect(widgetOf({ name: "distance", schema: { type: "string", pattern: "^-?[0-9.]+m$", examples: ["10m"] } })).toMatchObject({ kind: "length", unit: "m", negative: true });
    expect(widgetOf({ name: "min_area", schema: { type: "string", pattern: "^[0-9.]+m2$" } })).toMatchObject({ kind: "length", unit: "m2", negative: false });
  });

  it("gives a time before the run or a date", () => {
    const w = widgetOf({ name: "start", schema: { type: "string", anyOf: [{ format: "date-time" }], examples: ["now", "now-P30D", "2026-09-01T00:00:00Z"] } });
    expect(w).toEqual({
      kind: "time",
      options: [
        { value: "now", label: "When it runs (now)" },
        { value: "now-P30D", label: "30 days before it runs" },
      ],
    });
  });

  it("offers examples to pick, catalog variables, numbers and tables", () => {
    expect(widgetOf({ name: "freq", schema: { type: "string", examples: ["P1D"] } })).toEqual({ kind: "choice", options: [{ value: "P1D", label: "Every day" }] });
    expect(widgetOf({ name: "variable", schema: { type: "string" } })).toEqual({ kind: "variable" });
    expect(widgetOf({ name: "units", schema: { type: "string", format: "ucum", examples: ["kg/ha"] } })).toEqual({ kind: "units", from: undefined });
    expect(widgetOf({ name: "to", schema: { type: "string", format: "ucum", "x-convertible-from": "layer" } })).toEqual({ kind: "units", from: "layer" });
    expect(widgetOf({ name: "rates", schema: { type: "array", items: { type: "number" } } })).toEqual({ kind: "numbers" });
    expect(widgetOf({ name: "table", schema: { type: "array", items: { type: "array" } } })).toEqual({ kind: "table" });
    expect(widgetOf({ name: "expr", schema: { type: "string" } })).toEqual({ kind: "text" });
  });
});

describe("words", () => {
  it("says values as a farmer reads them", () => {
    expect(choiceWords("to", "P1M")).toBe("1 month");
    expect(choiceWords("stat", "p50")).toBe("Median (p50)");
    expect(choiceWords("stat", "p90")).toBe("90th percentile (p90)");
    expect(choiceWords("crs", "EPSG:25830")).toBe("ETRS89 / UTM zone 30N (EPSG:25830)");
    expect(choiceWords("resolution", "0.0001deg")).toBe("0.0001°");
    expect(choiceWords("product", "ndvi")).toBe("NDVI");
    expect(choiceWords("product", "vegetation_height")).toBe("Vegetation height");
    expect(choiceWords("units", "1")).toBe("No units");
    expect(timeWords("now-P1Y")).toBe("1 year before it runs");
    expect(lengthNumber("-5m")).toBe(-5);
    expect(lengthNumber("500m2")).toBe(500);
  });
});
