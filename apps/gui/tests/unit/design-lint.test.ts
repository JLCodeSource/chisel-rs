// The design lint (decision 0010 section 10): no raw colour, size or duration outside the
// tokens, no user-visible string outside the message files, and no media query on a width the
// breakpoint tokens do not name. `npm run lint` runs it over src/ and fails the build.
import { resolve } from "node:path";
import { lintSource, lintTree } from "../../src/lib/lint/design-lint.ts";

const rules = (file: string, source: string) => lintSource(file, source).map((f) => f.rule);

describe("lintSource", () => {
  it("flags a raw colour in a stylesheet or a component's style", () => {
    expect(rules("a.css", ".x { color: #fff; }")).toEqual(["raw-colour"]);
    expect(rules("a.css", ".x { background: rgb(0 0 0 / 50%); }")).toEqual(["raw-colour"]);
    expect(rules("a.css", ".x { background: oklch(70% 0.1 200); }")).toEqual(["raw-colour"]);
    expect(rules("A.svelte", "<style>.x { border-color: #1a1d23 }</style>")).toEqual(["raw-colour"]);
  });

  it("flags a raw size and a raw duration", () => {
    expect(rules("a.css", ".x { padding: 12px; }")).toEqual(["raw-size"]);
    expect(rules("a.css", ".x { margin: 0.5rem; }")).toEqual(["raw-size"]);
    expect(rules("a.css", ".x { transition: opacity 150ms; }")).toEqual(["raw-duration"]);
    expect(rules("a.css", ".x { animation-duration: .2s; }")).toEqual(["raw-duration"]);
  });

  it("accepts tokens, zero, unitless numbers, percentages and keywords", () => {
    const css = `.x {
      color: var(--color-text); padding: var(--space-2) 0; margin: 0;
      transition: opacity var(--duration-feedback) var(--easing-enter);
      width: 100%; flex: 1 1 auto; line-height: var(--leading-prose); opacity: 0.5;
      border: var(--border-hairline) solid transparent; color: currentColor; z-index: 2;
      inset: calc(-1 * var(--space-1));
    }`;
    expect(rules("a.css", css)).toEqual([]);
  });

  it("checks inline style attributes in markup", () => {
    expect(rules("A.svelte", '<div style="gap: 8px"></div>')).toEqual(["raw-size"]);
    expect(rules("A.svelte", '<div style="gap: var(--space-2)"></div>')).toEqual([]);
  });

  it("flags text in markup and in labelling attributes, but not expressions or glyphs", () => {
    expect(rules("A.svelte", "<p>Connect</p>")).toEqual(["raw-string"]);
    expect(rules("A.svelte", '<button aria-label="Close"></button>')).toEqual(["raw-string"]);
    expect(rules("A.svelte", '<input placeholder="Search" />')).toEqual(["raw-string"]);
    expect(rules("A.svelte", '<img alt="logo" src="x.svg" />')).toEqual(["raw-string"]);
    expect(rules("A.svelte", '<p>{t("link.connect")}</p><span aria-hidden="true">●</span>')).toEqual([]);
    expect(rules("A.svelte", '<button aria-label={t("action.close")}>×</button>')).toEqual([]);
    expect(rules("A.svelte", "<!-- a comment is not shown --><p>{label}</p>")).toEqual([]);
  });

  it("does not read script blocks as markup", () => {
    const source = '<script lang="ts">const x = "<p>Hello</p>"; const c = "#fff";</script><p>{x}</p>';
    expect(rules("A.svelte", source)).toEqual([]);
  });

  it("allows a media query on a breakpoint token's width only", () => {
    expect(rules("a.css", "@media (min-width: 48rem) { .x { display: none } }")).toEqual([]);
    expect(rules("a.css", "@media (min-width: 37rem) { .x { display: none } }")).toEqual(["media-breakpoint"]);
  });

  it("reports the line of each finding", () => {
    const [finding] = lintSource("a.css", ".x {\n  color: var(--color-text);\n  padding: 3px;\n}");
    expect(finding).toMatchObject({ file: "a.css", line: 3, rule: "raw-size", text: "3px" });
  });

  it("leaves the token sources and the generated stylesheet alone", () => {
    expect(rules("src/lib/tokens/themes.ts", 'const a = "#FFFFFF";')).toEqual([]);
    expect(rules("src/lib/styles/tokens.css", ":root { --space-1: 0.25rem; }")).toEqual([]);
  });
});

describe("the source tree", () => {
  it("is clean", () => {
    const findings = lintTree(resolve(import.meta.dirname, "../../src"));
    expect(findings.map((f) => `${f.file}:${f.line} ${f.rule} ${f.text}`)).toEqual([]);
  });
});
