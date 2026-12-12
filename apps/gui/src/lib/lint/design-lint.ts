// The design lint (decision 0010 section 10). Outside the token sources, a stylesheet or a
// component may not use a raw colour, size or duration, a media query may only use a
// breakpoint token's width, and markup may not carry a user-visible string: every string
// comes from the message files (src/lib/i18n).
import { readdirSync, readFileSync } from "node:fs";
import { dirname, extname, join, relative, sep } from "node:path";
import { breakpoints } from "../tokens/scale.ts";

export type Rule = "raw-colour" | "raw-size" | "raw-duration" | "raw-string" | "media-breakpoint";

export interface Finding {
  file: string;
  line: number;
  rule: Rule;
  text: string;
}

/** The token sources and the stylesheet generated from them are where raw values live. */
const EXEMPT = [/(^|\/)src\/lib\/tokens\//, /(^|\/)src\/lib\/styles\/tokens\.css$/];

const COLOUR = /#[0-9a-f]{3,8}\b|\b(?:rgba?|hsla?|hwb|lab|lch|oklab|oklch|color)\(/gi;
const SIZE = /(?<![\w.-])-?(?:\d+\.?\d*|\.\d+)(?:px|rem|em|vh|vw|vmin|vmax|ch|ex)\b/g;
const DURATION = /(?<![\w.-])(?:\d+\.?\d*|\.\d+)m?s\b/g;
const MEDIA_WIDTH = /\((?:min|max)-width:\s*([\d.]+)([a-z]+)\)/g;
const LABELLING = /\b(aria-label|aria-description|aria-placeholder|aria-roledescription|aria-valuetext|title|placeholder|alt)="([^"]*)"/g;
const LETTER = /\p{L}/u;
const ZERO = /^-?0*\.?0+[a-z]*$/;

/** Blank out a match, keeping its newlines so line numbers survive. */
const blank = (s: string) => s.replace(/[^\n]/g, " ");

const lineOf = (text: string, index: number) => text.slice(0, index).split("\n").length;

function checkCss(file: string, text: string, findings: Finding[]) {
  const css = text.replace(/\/\*[\s\S]*?\*\//g, blank);
  let offset = 0;
  for (const row of css.split("\n")) {
    const at = (i: number) => lineOf(css, offset + i);
    if (row.includes("@media")) {
      for (const m of row.matchAll(MEDIA_WIDTH)) {
        const named = m[2] === "rem" && Object.values(breakpoints).includes(Number(m[1]) as never);
        if (!named) findings.push({ file, line: at(m.index), rule: "media-breakpoint", text: m[0] });
      }
    } else {
      for (const m of row.matchAll(COLOUR)) findings.push({ file, line: at(m.index), rule: "raw-colour", text: m[0] });
      for (const m of row.matchAll(SIZE)) {
        if (!ZERO.test(m[0])) findings.push({ file, line: at(m.index), rule: "raw-size", text: m[0] });
      }
      for (const m of row.matchAll(DURATION)) {
        if (!ZERO.test(m[0])) findings.push({ file, line: at(m.index), rule: "raw-duration", text: m[0] });
      }
    }
    offset += row.length + 1;
  }
}

/** Blank every `{...}` expression or block tag, minding strings and nested braces. */
function blankExpressions(markup: string): string {
  let out = "";
  let depth = 0;
  let quote: string | null = null;
  for (let i = 0; i < markup.length; i++) {
    const c = markup[i]!;
    if (depth === 0) {
      if (c === "{") {
        depth = 1;
        out += " ";
      } else out += c;
      continue;
    }
    if (quote) {
      if (c === "\\") {
        out += blank(markup.slice(i, i + 2));
        i++;
        continue;
      }
      if (c === quote) quote = null;
    } else if (c === '"' || c === "'" || c === "`") quote = c;
    else if (c === "{") depth++;
    else if (c === "}") depth--;
    out += c === "\n" ? "\n" : " ";
  }
  return out;
}

function checkMarkup(file: string, markup: string, findings: Finding[]) {
  const plain = blankExpressions(markup);
  for (const m of plain.matchAll(/\sstyle="([^"]*)"/g)) {
    checkCss(file, blank(plain.slice(0, m.index)) + m[1], findings);
  }
  for (const m of plain.matchAll(LABELLING)) {
    if (LETTER.test(m[2]!)) findings.push({ file, line: lineOf(plain, m.index), rule: "raw-string", text: m[0] });
  }
  const text = plain.replace(/<[^>]*>/g, blank).replace(/&[a-z]+;|&#\d+;/gi, blank);
  for (const m of text.matchAll(/[^\s]+(?:[ \t]+[^\s]+)*/g)) {
    if (LETTER.test(m[0])) findings.push({ file, line: lineOf(text, m.index), rule: "raw-string", text: m[0] });
  }
}

/** Lint one file's source. `file` is its path, as reported and as matched against EXEMPT. */
export function lintSource(file: string, source: string): Finding[] {
  const name = file.split(sep).join("/");
  if (EXEMPT.some((re) => re.test(name))) return [];
  const findings: Finding[] = [];
  if (name.endsWith(".css")) {
    checkCss(file, source, findings);
  } else if (name.endsWith(".svelte")) {
    const noScript = source.replace(/<script\b[^>]*>[\s\S]*?<\/script>/g, blank);
    let markup = noScript;
    for (const m of noScript.matchAll(/(<style\b[^>]*>)([\s\S]*?)<\/style>/g)) {
      const before = blank(noScript.slice(0, m.index + m[1]!.length));
      checkCss(file, before + m[2], findings);
      markup = markup.slice(0, m.index) + blank(m[0]) + markup.slice(m.index + m[0].length);
    }
    checkMarkup(file, markup.replace(/<!--[\s\S]*?-->/g, blank), findings);
  }
  return findings.sort((a, b) => a.line - b.line);
}

function walk(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) return walk(path);
    return [".svelte", ".css"].includes(extname(entry.name)) ? [path] : [];
  });
}

/** Lint every component and stylesheet under `srcDir`, paths reported from its parent. */
export function lintTree(srcDir: string): Finding[] {
  const root = dirname(srcDir);
  return walk(srcDir).flatMap((path) =>
    lintSource(relative(root, path).split(sep).join("/"), readFileSync(path, "utf8")),
  );
}
