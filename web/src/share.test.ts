import { describe, expect, it } from "vitest";
import { isTwinText, shareMessage, shareName, twinFromText, whatsappLink } from "./share";

const YAML = "twin: 1\nnodes:\n  - id: ndvi\n    op: core/ndvi@1\n";

describe("share", () => {
  it("names the file after the twin", () => {
    expect(shareName(undefined)).toBe("field.twin.yaml");
    expect(shareName("ndvi.twin.yaml")).toBe("ndvi.twin.yaml");
    expect(shareName("dir/olives.yml")).toBe("olives.twin.yaml");
  });

  it("reads back the twin a message carries", () => {
    const message = shareMessage("ndvi.twin.yaml", YAML);
    expect(message).toContain("Open ▸ From the clipboard");
    expect(twinFromText(message)).toBe(YAML.trim());
  });

  it("takes plain YAML as it is", () => {
    expect(twinFromText(`\n${YAML}\n`)).toBe(YAML.trim());
  });

  it("takes fences with a language and no closing fence", () => {
    expect(twinFromText("look:\n```yaml\ntwin: 1\n```\nbye")).toBe("twin: 1");
    expect(twinFromText("```\ntwin: 1")).toBe("twin: 1");
  });

  it("tells a twin in the clipboard from other text", () => {
    const twin = "ir: agrotwin/1\nnodes: []\n";
    expect(isTwinText(twin)).toBe(true);
    expect(isTwinText(shareMessage("ndvi.twin.yaml", twin))).toBe(true);
    expect(isTwinText(YAML)).toBe(false);
    expect(isTwinText('[{"id": "ndvi", "op": "core/ndvi@1"}]')).toBe(false);
  });

  it("writes the message into the WhatsApp link", () => {
    expect(whatsappLink("a b&c")).toBe("https://wa.me/?text=a%20b%26c");
  });
});
