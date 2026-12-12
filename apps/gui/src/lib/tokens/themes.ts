// Colour roles and the four themes that give them values (decision 0010 section 10).
//
// Components name a role, never a hue. Light and dark are both first-class and follow the OS
// by default; each has a high-contrast variant that raises borders and text. The contrast test
// (tests/unit/contrast.test.ts) holds every value to the WCAG AA rules: change a value here
// freely, but only with that test green.

export const ROLES = [
  "surface", // the window
  "surface-raised", // cards, the inspector, menus
  "surface-sunken", // wells, the map's ground, code
  "border", // dividers, card edges
  "border-strong", // the outline of a control: 3:1 on every surface
  "text", // primary text
  "text-muted", // secondary text, ages, units
  "accent", // the one primary action, selection, the focus ring, links
  "accent-hover",
  "accent-tint", // a selected row or item
  "on-accent", // text on an accent fill
  "ok", // up, applied, allowed
  "ok-tint",
  "warn", // degraded, drifted, pending attention
  "warn-tint",
  "danger", // down, refused, destructive
  "danger-hover",
  "danger-tint",
  "on-danger", // text on a danger fill
  "info", // in progress, neutral notices
  "info-tint",
  "unknown", // no report, off
  "diff-add", // draft and plan diffs, on the map and in text
  "diff-change",
  "diff-remove",
] as const;

export type Role = (typeof ROLES)[number];

export const THEMES = ["light", "dark", "light-hc", "dark-hc"] as const;

export type ThemeName = (typeof THEMES)[number];

export interface Theme {
  scheme: "light" | "dark";
  roles: Record<Role, string>;
  /** Shadows for the two raised depths; flat has none. Depth says what is on top, nothing else. */
  depth: { raised: string; overlay: string };
}

type Base = Omit<Record<Role, string>, "diff-add" | "diff-change" | "diff-remove">;

/** Diffs are tints of ok, info and danger, so a diff and a status never disagree. */
const withDiffs = (roles: Base): Record<Role, string> => ({
  ...roles,
  "diff-add": roles["ok-tint"],
  "diff-change": roles["info-tint"],
  "diff-remove": roles["danger-tint"],
});

const lightSurfaces = { surface: "#FFFFFF", "surface-raised": "#F6F7F9", "surface-sunken": "#EEF0F3" };
const darkSurfaces = { surface: "#14161A", "surface-raised": "#1C1F25", "surface-sunken": "#0F1114" };
const darkTints = {
  "ok-tint": "#15301F",
  "warn-tint": "#352A12",
  "danger-tint": "#3B1A18",
  "info-tint": "#132E38",
  "accent-tint": "#1E2A47",
};

const lightDepth = {
  raised: "0 1px 2px rgb(16 24 40 / 0.06), 0 1px 3px rgb(16 24 40 / 0.08)",
  overlay: "0 4px 8px rgb(16 24 40 / 0.08), 0 12px 32px rgb(16 24 40 / 0.14)",
};
const darkDepth = {
  raised: "0 1px 2px rgb(0 0 0 / 0.4), 0 1px 3px rgb(0 0 0 / 0.3)",
  overlay: "0 4px 8px rgb(0 0 0 / 0.4), 0 12px 32px rgb(0 0 0 / 0.5)",
};

export const themes: Record<ThemeName, Theme> = {
  light: {
    scheme: "light",
    depth: lightDepth,
    roles: withDiffs({
      ...lightSurfaces,
      border: "#C9CED6",
      "border-strong": "#7A828F",
      text: "#1A1D23",
      "text-muted": "#566070",
      accent: "#2B59C3",
      "accent-hover": "#2249A3",
      "accent-tint": "#E3EAFA",
      "on-accent": "#FFFFFF",
      ok: "#1B7447",
      "ok-tint": "#E3F2E9",
      warn: "#8A5A00",
      "warn-tint": "#FBF0DA",
      danger: "#B3261E",
      "danger-hover": "#921E18",
      "danger-tint": "#FBE6E4",
      "on-danger": "#FFFFFF",
      info: "#1C6C87",
      "info-tint": "#E1F0F5",
      unknown: "#606875",
    }),
  },
  dark: {
    scheme: "dark",
    depth: darkDepth,
    roles: withDiffs({
      ...darkSurfaces,
      ...darkTints,
      border: "#3A404B",
      "border-strong": "#6B7380",
      text: "#E8EAEE",
      "text-muted": "#A3ABB8",
      accent: "#8FAAF5",
      "accent-hover": "#A9BEF8",
      "on-accent": "#14161A",
      ok: "#62C08C",
      warn: "#E0B255",
      danger: "#F08C82",
      "danger-hover": "#F4A59D",
      "on-danger": "#14161A",
      info: "#6FC2DC",
      unknown: "#8A93A0",
    }),
  },
  "light-hc": {
    scheme: "light",
    depth: lightDepth,
    roles: withDiffs({
      ...lightSurfaces,
      border: "#7A828F",
      "border-strong": "#3D4451",
      text: "#0B0D10",
      "text-muted": "#2F3640",
      accent: "#1D4398",
      "accent-hover": "#163577",
      "accent-tint": "#DCE5F8",
      "on-accent": "#FFFFFF",
      ok: "#125C37",
      "ok-tint": "#DDEFE4",
      warn: "#6B4500",
      "warn-tint": "#F8EBD0",
      danger: "#8F1D17",
      "danger-hover": "#731612",
      "danger-tint": "#F9DFDC",
      "on-danger": "#FFFFFF",
      info: "#0F5670",
      "info-tint": "#DAEBF2",
      unknown: "#474E59",
    }),
  },
  "dark-hc": {
    scheme: "dark",
    depth: darkDepth,
    roles: withDiffs({
      ...darkSurfaces,
      ...darkTints,
      border: "#6B7380",
      "border-strong": "#A3ABB8",
      text: "#FFFFFF",
      "text-muted": "#D0D5DD",
      accent: "#B4C6FA",
      "accent-hover": "#CAD7FB",
      "on-accent": "#0F1114",
      ok: "#8ED6AD",
      warn: "#F0CB80",
      danger: "#F7B1A9",
      "danger-hover": "#FAC7C1",
      "on-danger": "#0F1114",
      info: "#9AD6E9",
      unknown: "#B4BBC6",
    }),
  },
};
