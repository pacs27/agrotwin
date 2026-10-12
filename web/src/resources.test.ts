import { describe, expect, it } from "vitest";
import { gigabytes, memoryLabel, memoryWord } from "./resources";

describe("resources", () => {
  it("shows memory in gigabytes, megabytes under one", () => {
    expect(memoryLabel(9 * 2 ** 30)).toBe("9 GB");
    expect(memoryLabel(9.5 * 2 ** 30)).toBe("9.5 GB");
    expect(memoryLabel(512 * 2 ** 20)).toBe("512 MB");
  });

  it("rounds to whole gigabytes for the slider and sends the engine's word", () => {
    expect(gigabytes(17.9 * 2 ** 30)).toBe(18);
    expect(gigabytes(100)).toBe(1);
    expect(memoryWord(6)).toBe("6GB");
  });
});
