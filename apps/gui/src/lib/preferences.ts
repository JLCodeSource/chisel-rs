// Theme, density, motion and language on the document. With nothing set the page follows
// the OS (tokens.css); a choice is written as a data attribute on <html>.
import { THEMES, type ThemeName } from "./tokens/themes.ts";
import { direction } from "./i18n/index.ts";

export type Density = "comfortable" | "compact";
export type Motion = "full" | "reduce";

export interface Preferences {
  theme?: ThemeName;
  density?: Density;
  motion?: Motion;
}

const isTheme = (v: string | null): v is ThemeName => THEMES.includes(v as ThemeName);
const isDensity = (v: string | null): v is Density => v === "comfortable" || v === "compact";
const isMotion = (v: string | null): v is Motion => v === "full" || v === "reduce";

/** The preferences a URL asks for (`?theme=dark&density=compact&motion=reduce`); others are ignored. */
export function fromSearch(search: string): Preferences {
  const params = new URLSearchParams(search);
  const theme = params.get("theme");
  const density = params.get("density");
  const motion = params.get("motion");
  return {
    ...(isTheme(theme) ? { theme } : {}),
    ...(isDensity(density) ? { density } : {}),
    ...(isMotion(motion) ? { motion } : {}),
  };
}

/** Write `prefs` onto `root`; a missing one is removed, so the OS decides again. */
export function apply(prefs: Preferences, root: HTMLElement = document.documentElement) {
  const set = (name: string, value: string | undefined) =>
    value === undefined ? root.removeAttribute(name) : root.setAttribute(name, value);
  set("data-theme", prefs.theme);
  set("data-density", prefs.density);
  set("data-motion", prefs.motion === "reduce" ? "reduce" : undefined);
}

/** Set the document's language and writing direction. */
export function applyLocale(locale: string, root: HTMLElement = document.documentElement) {
  root.lang = locale;
  root.dir = direction(locale);
}
