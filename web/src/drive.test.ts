import { describe, expect, it } from "vitest";
import { folderOf, isRaster } from "./drive";

describe("drive", () => {
  it("reads the folder a Drive link names", () => {
    expect(folderOf("https://drive.google.com/drive/folders/1AbC-x_9?usp=sharing")).toBe("1AbC-x_9");
    expect(folderOf("https://drive.google.com/drive/u/1/folders/1AbC")).toBe("1AbC");
    expect(folderOf("https://drive.google.com/file/d/1AbC/view")).toBeUndefined();
  });
  it("knows a GeoTIFF by its name or type", () => {
    expect(isRaster({ id: "a", name: "Flight.TIF", mimeType: "application/octet-stream" })).toBe(true);
    expect(isRaster({ id: "b", name: "notes.pdf", mimeType: "application/pdf" })).toBe(false);
  });
});
