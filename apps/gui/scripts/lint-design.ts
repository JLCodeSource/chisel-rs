// The design lint over src/ (decision 0010 section 10): exits 1 on any raw colour, size,
// duration, user-visible string or unnamed breakpoint outside the tokens and message files.
import { resolve } from "node:path";
import { lintTree } from "../src/lib/lint/design-lint.ts";

const findings = lintTree(resolve(import.meta.dirname, "../src"));
for (const f of findings) console.error(`${f.file}:${f.line}: ${f.rule}: ${f.text}`);
if (findings.length > 0) {
  console.error(`design lint: ${findings.length} finding(s); use a token or a message instead`);
  process.exit(1);
}
console.log("design lint: clean");
