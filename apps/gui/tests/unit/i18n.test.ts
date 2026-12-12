// Strings are externalised from the start (decision 0010 section 10, "Words").
import { en } from "../../src/lib/i18n/en.ts";
import { direction, t } from "../../src/lib/i18n/index.ts";

describe("t", () => {
  it("looks a message up by key", () => {
    expect(t("status.up")).toBe("Up");
  });

  it("fills named parameters", () => {
    expect(t("chip.remove", { label: "region: eu" })).toBe("Remove region: eu");
  });

  it("picks the plural form from the count", () => {
    expect(t("statusbar.links", { count: 1 })).toBe("1 link up");
    expect(t("statusbar.links", { count: 3 })).toBe("3 links up");
  });

  it("refuses a parameter the message does not fill", () => {
    expect(() => t("status.up", { extra: 1 })).toThrow(/extra/);
  });

  it("refuses a message that leaves a placeholder unfilled", () => {
    expect(() => t("chip.remove")).toThrow(/label/);
  });
});

describe("the English messages", () => {
  it("never say OK on a button", () => {
    for (const [key, value] of Object.entries(en)) {
      const forms = typeof value === "string" ? [value] : Object.values(value);
      for (const form of forms) expect(form, key).not.toMatch(/^OK$/i);
    }
  });

  it("name every status with a word", () => {
    for (const status of ["up", "degraded", "down", "off", "unknown", "pending"]) {
      expect(en).toHaveProperty(`status.${status}`);
    }
  });
});

describe("direction", () => {
  it("is left to right for English and right to left for Arabic and Hebrew", () => {
    expect(direction("en")).toBe("ltr");
    expect(direction("ar")).toBe("rtl");
    expect(direction("he-IL")).toBe("rtl");
  });
});
