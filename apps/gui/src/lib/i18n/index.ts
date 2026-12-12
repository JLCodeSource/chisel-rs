// Every user-visible string comes from a message file (decision 0010 section 10, "Words").
// Messages are plain text with `{name}` placeholders; a plural message has a form per CLDR
// plural category and is chosen by its `count` parameter.
import { en, type Message } from "./en.ts";

export type MessageKey = keyof typeof en;
export type Params = Record<string, string | number>;

const catalogues: Record<string, Record<MessageKey, Message>> = { en };
let locale = "en";

/** The locale messages come from; English until another catalogue exists. */
export function setLocale(next: string) {
  if (!catalogues[next]) throw new Error(`no messages for locale ${next}`);
  locale = next;
}

const RTL = new Set(["ar", "fa", "he", "ps", "ur", "yi", "dv", "ckb"]);

/** The writing direction of a locale, for `dir` on the document. */
export function direction(tag: string): "ltr" | "rtl" {
  return RTL.has(tag.toLowerCase().split(/[-_]/)[0]!) ? "rtl" : "ltr";
}

/** The message `key`, with its placeholders filled from `params`. */
export function t(key: MessageKey, params: Params = {}): string {
  const message = catalogues[locale]![key];
  let text: string;
  if (typeof message === "string") {
    text = message;
  } else {
    const count = params.count;
    if (typeof count !== "number") throw new Error(`message ${key} needs a numeric count`);
    const category = new Intl.PluralRules(locale).select(count) as keyof typeof message;
    text = message[category] ?? message.other;
  }
  const used = new Set<string>();
  const filled = text.replace(/\{(\w+)\}/g, (_, name: string) => {
    if (!(name in params)) throw new Error(`message ${key} needs the parameter ${name}`);
    used.add(name);
    return String(params[name]);
  });
  for (const name of Object.keys(params)) {
    if (!used.has(name) && !(name === "count" && typeof message !== "string")) {
      throw new Error(`message ${key} has no placeholder for the parameter ${name}`);
    }
  }
  return filled;
}
