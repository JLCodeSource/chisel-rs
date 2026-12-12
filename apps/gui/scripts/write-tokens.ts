// Writes src/lib/styles/tokens.css from the tokens. The token test fails when it is stale.
import { writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { renderCss } from "../src/lib/tokens/css.ts";

const out = resolve(import.meta.dirname, "../src/lib/styles/tokens.css");
writeFileSync(out, renderCss());
console.log(`wrote ${out}`);
