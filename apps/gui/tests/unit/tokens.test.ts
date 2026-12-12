// The token schema (decision 0010 section 10): every theme names every role, sizes are in rem
// so they follow the OS text size, spacing sits on the 4-pixel base, durations stay in the
// bands the decision gives, and the committed stylesheet is exactly what the tokens render.
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { renderCss } from "../../src/lib/tokens/css.ts";
import {
  breakpoints,
  categorical,
  density,
  font,
  motion,
  radius,
  space,
  target,
} from "../../src/lib/tokens/scale.ts";
import { ROLES, THEMES, themes } from "../../src/lib/tokens/themes.ts";

const HEX = /^#[0-9A-F]{6}$/;
const REM = /^\d+(\.\d+)?rem$/;
const rem = (v: string) => Number.parseFloat(v) * 16;

describe("themes", () => {
  it("are light and dark, each with a high-contrast variant", () => {
    expect([...THEMES]).toEqual(["light", "dark", "light-hc", "dark-hc"]);
  });

  it.each(THEMES)("%s maps every role to an upper-case hex value", (name) => {
    const theme = themes[name];
    expect(Object.keys(theme.roles).sort()).toEqual([...ROLES].sort());
    for (const role of ROLES) expect(theme.roles[role], role).toMatch(HEX);
    expect(theme.scheme).toBe(name.startsWith("dark") ? "dark" : "light");
  });

  it("raises borders and muted text in the high-contrast variants", () => {
    for (const base of ["light", "dark"] as const) {
      const normal = themes[base].roles;
      const high = themes[`${base}-hc`].roles;
      expect(high["border-strong"]).not.toBe(normal["border-strong"]);
      expect(high["text-muted"]).not.toBe(normal["text-muted"]);
      expect(high.surface).toBe(normal.surface);
    }
  });

  it("has one categorical set of eight, per theme", () => {
    for (const name of THEMES) {
      const set = categorical[name];
      expect(set).toHaveLength(8);
      for (const value of set) expect(value).toMatch(HEX);
      expect(new Set(set).size).toBe(8);
    }
  });
});

describe("type", () => {
  it("is one rem scale from caption to hero, at a ratio near 1.2", () => {
    const sizes = Object.values(font.size).map(rem);
    expect(Object.keys(font.size)).toEqual(["caption", "body", "emphasis", "section", "screen", "hero"]);
    expect(sizes).toEqual([12, 14, 16, 20, 24, 32]);
    for (const v of Object.values(font.size)) expect(v).toMatch(REM);
    for (let i = 1; i < sizes.length; i++) {
      const ratio = sizes[i]! / sizes[i - 1]!;
      expect(ratio).toBeGreaterThan(1.1);
      expect(ratio).toBeLessThan(1.4);
    }
  });

  it("has three weights and two line heights", () => {
    expect(font.weight).toEqual({ regular: 400, medium: 500, semibold: 600 });
    expect(font.leading).toEqual({ prose: 1.5, tight: 1.3 });
  });

  it("uses the platform's own families, with no bundled font", () => {
    expect(font.family.sans).toMatch(/^system-ui,/);
    expect(font.family.mono).toMatch(/^ui-monospace,/);
    expect(font.family.sans + font.family.mono).not.toMatch(/url\(/);
  });
});

describe("space, shape and targets", () => {
  it("puts every space step on the 4-pixel base", () => {
    expect(Object.values(space).map(rem)).toEqual([4, 8, 12, 16, 24, 32, 48, 64]);
    for (const v of Object.values(space)) expect(v).toMatch(REM);
  });

  it("has two densities that change spacing tokens only", () => {
    expect(Object.keys(density)).toEqual(["comfortable", "compact"]);
    const keys = Object.keys(density.comfortable);
    expect(Object.keys(density.compact)).toEqual(keys);
    for (const key of keys) expect(key).toMatch(/^(space|size)-/);
    expect(rem(density.compact["size-row"])).toBe(32);
  });

  it("keeps targets at 44 on touch and 24 with a pointer", () => {
    expect(rem(target.touch)).toBe(44);
    expect(rem(target.pointer)).toBe(24);
  });

  it("has a control radius of 4 and a card radius of 8", () => {
    expect(radius).toEqual({ control: "0.25rem", card: "0.5rem" });
  });

  it("has the three breakpoints, phone, tablet and desktop", () => {
    expect(Object.keys(breakpoints)).toEqual(["tablet", "desktop"]);
    expect(breakpoints.tablet).toBeLessThan(breakpoints.desktop);
  });
});

describe("motion", () => {
  it("keeps durations in the bands of feedback, state change and view change", () => {
    const ms = (v: string) => Number.parseInt(v, 10);
    expect(ms(motion.duration.feedback)).toBeGreaterThanOrEqual(100);
    expect(ms(motion.duration.feedback)).toBeLessThanOrEqual(150);
    expect(ms(motion.duration.state)).toBeGreaterThanOrEqual(200);
    expect(ms(motion.duration.state)).toBeLessThanOrEqual(300);
    expect(ms(motion.duration.view)).toBeLessThanOrEqual(400);
  });

  it("eases out when entering and in when leaving", () => {
    expect(motion.easing.enter).toMatch(/^cubic-bezier\(0, 0,/);
    expect(motion.easing.exit).toMatch(/, 1, 1\)$/);
  });
});

describe("the stylesheet", () => {
  const css = renderCss();

  it("is the committed tokens.css, byte for byte (run `npm run tokens` after a change)", () => {
    const committed = readFileSync(resolve(import.meta.dirname, "../../src/lib/styles/tokens.css"), "utf8");
    expect(committed).toBe(css);
  });

  it("follows the OS theme and contrast by default, and a data-theme attribute when set", () => {
    expect(css).toContain("@media (prefers-color-scheme: dark)");
    expect(css).toContain("@media (prefers-contrast: more)");
    for (const name of THEMES) expect(css).toContain(`[data-theme="${name}"]`);
  });

  it("drops every duration to zero under reduced motion", () => {
    const block = css.slice(css.indexOf("@media (prefers-reduced-motion: reduce)"));
    for (const key of Object.keys(motion.duration)) expect(block).toContain(`--duration-${key}: 0ms;`);
    expect(css).toContain('[data-motion="reduce"]');
  });

  it("switches density by attribute", () => {
    expect(css).toContain('[data-density="compact"]');
  });
});
