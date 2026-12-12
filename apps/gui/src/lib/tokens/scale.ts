// Type, space, shape, depth, motion and layout tokens (decision 0010 section 10). Sizes are in
// rem, so everything follows the OS text size; the stylesheet never sets the root font size.
import type { ThemeName } from "./themes.ts";

const rem = (px: number) => `${px / 16}rem`;

export const font = {
  /** The platform's own faces: nothing is bundled or downloaded. */
  family: {
    sans: 'system-ui, -apple-system, "Segoe UI", Roboto, Ubuntu, Cantarell, "Noto Sans", sans-serif',
    mono: 'ui-monospace, "SF Mono", "Cascadia Mono", "Segoe UI Mono", "Ubuntu Mono", Menlo, Consolas, monospace',
  },
  /** One scale at a ratio of about 1.2, from a 14-pixel body: a dense tool. */
  size: {
    caption: rem(12),
    body: rem(14),
    emphasis: rem(16),
    section: rem(20),
    screen: rem(24),
    hero: rem(32),
  },
  /** Regular for text, medium for labels and titles, semibold for the one thing a screen is about. */
  weight: { regular: 400, medium: 500, semibold: 600 },
  leading: { prose: 1.5, tight: 1.3 },
  /** Prose stops near 75 characters. */
  measure: "75ch",
} as const;

/** The 4-pixel base. Related things sit closer than unrelated ones: the gap is the grouping. */
export const space = {
  1: rem(4),
  2: rem(8),
  3: rem(12),
  4: rem(16),
  5: rem(24),
  6: rem(32),
  7: rem(48),
  8: rem(64),
} as const;

/** Densities change spacing tokens only. Touch is always comfortable. */
export const density = {
  comfortable: {
    "size-control": rem(36),
    "size-row": rem(40),
    "space-control-x": rem(12),
    "space-cell-x": rem(12),
    "space-cell-y": rem(8),
    "space-stack": rem(16),
  },
  compact: {
    "size-control": rem(28),
    "size-row": rem(32),
    "space-control-x": rem(8),
    "space-cell-x": rem(8),
    "space-cell-y": rem(4),
    "space-stack": rem(12),
  },
} as const;

/** The smallest hit area, whatever the mark's drawn size. */
export const target = { pointer: rem(24), touch: rem(44) } as const;

export const radius = { control: rem(4), card: rem(8) } as const;

/** Hairlines stay one device pixel; the focus ring is the accent at 2 pixels, never removed. */
export const line = { hairline: "1px", focus: "2px", "focus-offset": "2px", mark: "1.5px" } as const;

/** What sits on top of what. */
export const layer = { raised: 1, sticky: 10, overlay: 100, toast: 200 } as const;

/** Widths in rem where the layout changes: below tablet is a phone (one column, a bottom bar). */
export const breakpoints = { tablet: 48, desktop: 75 } as const;

export const motion = {
  duration: {
    feedback: "120ms", // a control answering
    state: "240ms", // a state change, the inspector
    view: "360ms", // a move between views, a regrouping of the map
  },
  easing: {
    enter: "cubic-bezier(0, 0, 0.2, 1)", // ease out: arriving
    exit: "cubic-bezier(0.4, 0, 1, 1)", // ease in: leaving
    move: "cubic-bezier(0.2, 0, 0, 1)",
  },
} as const;

/**
 * Categorical colours for groups and networks on the map: one colour-blind-safe set of eight
 * per scheme, always shown with a label and never the only way to tell two things apart.
 */
const lightCategorical = ["#0B6FB0", "#B35900", "#00805F", "#8C7400", "#2E5C9E", "#C2410C", "#A34A86", "#5F6670"];
const darkCategorical = ["#E69F00", "#56B4E9", "#009E73", "#F0E442", "#5C8FE0", "#E8743A", "#CC79A7", "#BBBBBB"];

export const categorical: Record<ThemeName, readonly string[]> = {
  light: lightCategorical,
  dark: darkCategorical,
  "light-hc": lightCategorical,
  "dark-hc": darkCategorical,
};
