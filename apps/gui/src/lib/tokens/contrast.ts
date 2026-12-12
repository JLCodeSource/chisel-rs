// WCAG 2.2 contrast, and the role pairs the design system promises to keep readable.
import type { Role } from "./themes.ts";

function channel(byte: number): number {
  const c = byte / 255;
  return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
}

/** Relative luminance of a `#RRGGBB` colour. */
export function luminance(hex: string): number {
  const m = /^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i.exec(hex);
  if (!m) throw new Error(`not a #RRGGBB colour: ${hex}`);
  const [r, g, b] = [m[1], m[2], m[3]].map((h) => channel(Number.parseInt(h!, 16)));
  return 0.2126 * r! + 0.7152 * g! + 0.0722 * b!;
}

/** The contrast ratio of two colours, from 1 to 21, in either order. */
export function contrastRatio(a: string, b: string): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi! + 0.05) / (lo! + 0.05);
}

export interface Pair {
  fg: Role;
  bg: Role;
  /** 4.5 for text, 3 for control outlines, status marks and large text. */
  min: 4.5 | 3;
  why: string;
}

const SURFACES: Role[] = ["surface", "surface-raised", "surface-sunken"];
const TEXT: Role[] = ["text", "text-muted", "accent", "ok", "warn", "danger", "info", "unknown"];
const MARKS: Role[] = ["border-strong", "accent", "ok", "warn", "danger", "info", "unknown"];

/** Every pair a component may draw. A component that puts a role on another adds it here. */
export const PAIRS: Pair[] = [
  ...SURFACES.flatMap((bg) => TEXT.map((fg): Pair => ({ fg, bg, min: 4.5, why: "text on a surface" }))),
  ...SURFACES.flatMap((bg) =>
    MARKS.map((fg): Pair => ({ fg, bg, min: 3, why: "a control outline, a status mark or the focus ring" })),
  ),
  { fg: "on-accent", bg: "accent", min: 4.5, why: "a primary button's label" },
  { fg: "on-accent", bg: "accent-hover", min: 4.5, why: "a hovered primary button's label" },
  { fg: "on-danger", bg: "danger", min: 4.5, why: "a destructive button's label" },
  { fg: "on-danger", bg: "danger-hover", min: 4.5, why: "a hovered destructive button's label" },
  { fg: "text", bg: "accent-tint", min: 4.5, why: "a selected row" },
  { fg: "text-muted", bg: "accent-tint", min: 4.5, why: "secondary text in a selected row" },
  { fg: "accent", bg: "accent-tint", min: 4.5, why: "a link in a selected row" },
  ...(["ok", "warn", "danger", "info"] as const).flatMap((s): Pair[] => [
    { fg: s, bg: `${s}-tint`, min: 4.5, why: "a toast's status word on its tint" },
    { fg: "text", bg: `${s}-tint`, min: 4.5, why: "a toast's message on its tint" },
  ]),
  ...(["diff-add", "diff-change", "diff-remove"] as const).map(
    (bg): Pair => ({ fg: "text", bg, min: 4.5, why: "a diff line" }),
  ),
];
