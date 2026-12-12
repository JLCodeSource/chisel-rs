// The contrast rules of decision 0010 sections 10 and 11, computed from the tokens: text at
// least 4.5:1 on whatever it sits on, and control outlines, status marks and map marks at
// least 3:1, in every theme. A palette change that misses one fails the build.
import { contrastRatio, PAIRS } from "../../src/lib/tokens/contrast.ts";
import { categorical } from "../../src/lib/tokens/scale.ts";
import { THEMES, themes } from "../../src/lib/tokens/themes.ts";

describe("contrastRatio", () => {
  it("is 21 for black on white and 1 for a colour on itself", () => {
    expect(contrastRatio("#000000", "#FFFFFF")).toBeCloseTo(21, 5);
    expect(contrastRatio("#FFFFFF", "#000000")).toBeCloseTo(21, 5);
    expect(contrastRatio("#2B59C3", "#2B59C3")).toBe(1);
  });

  it("matches the WCAG relative-luminance formula", () => {
    // #767676 on white is the classic 4.54:1 grey.
    expect(contrastRatio("#767676", "#FFFFFF")).toBeCloseTo(4.54, 2);
  });
});

describe("the pairs under test", () => {
  it("cover every text role on every surface, and every mark", () => {
    const text = PAIRS.filter((p) => p.min === 4.5);
    const marks = PAIRS.filter((p) => p.min === 3);
    for (const fg of ["text", "text-muted", "accent", "ok", "warn", "danger", "info", "unknown"]) {
      for (const bg of ["surface", "surface-raised", "surface-sunken"]) {
        expect(text).toContainEqual(expect.objectContaining({ fg, bg }));
      }
    }
    expect(text).toContainEqual(expect.objectContaining({ fg: "on-accent", bg: "accent" }));
    expect(text).toContainEqual(expect.objectContaining({ fg: "on-danger", bg: "danger" }));
    expect(marks).toContainEqual(expect.objectContaining({ fg: "border-strong", bg: "surface" }));
    expect(marks).toContainEqual(expect.objectContaining({ fg: "accent", bg: "surface-raised" }));
  });
});

describe.each(THEMES)("%s", (name) => {
  const roles = themes[name].roles;

  it.each(PAIRS.map((p) => [`${p.fg} on ${p.bg}`, p] as const))("%s", (_label, pair) => {
    const ratio = contrastRatio(roles[pair.fg], roles[pair.bg]);
    expect(ratio, `${pair.fg} ${roles[pair.fg]} on ${pair.bg} ${roles[pair.bg]}: ${pair.why}`).toBeGreaterThanOrEqual(
      pair.min,
    );
  });

  it("keeps the high-contrast variant at 7:1 for body text", () => {
    if (!name.endsWith("-hc")) return;
    for (const bg of ["surface", "surface-raised", "surface-sunken"] as const) {
      expect(contrastRatio(roles.text, roles[bg])).toBeGreaterThanOrEqual(7);
      expect(contrastRatio(roles["text-muted"], roles[bg])).toBeGreaterThanOrEqual(7);
    }
  });

  it("draws every categorical map colour at 3:1 on the map's ground", () => {
    for (const colour of categorical[name]) {
      expect(contrastRatio(colour, roles["surface-sunken"]), colour).toBeGreaterThanOrEqual(3);
    }
  });
});
