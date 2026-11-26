import { defineLanguage, registerLanguage } from "@barqjs/arc/code";

const KEYWORDS = [
  "module",
  "interface",
  "defun",
  "defcap",
  "defconst",
  "defschema",
  "deftable",
  "defpact",
  "defproperty",
  "step",
  "step-with-rollback",
  "let",
  "let*",
  "lambda",
  "if",
  "cond",
  "use",
  "implements",
  "bless",
  "namespace",
];

const TYPES = [
  "integer",
  "decimal",
  "string",
  "bool",
  "time",
  "keyset",
  "guard",
  "list",
  "object",
  "table",
  "module",
  "unit",
];

/**
 * Registers `pact` (and `.repl` scripts) with the editor; `builtins` names
 * the natives, which the session worker reads from the builtin docs.
 */
export function registerPact(builtins: () => Promise<readonly string[]>): void {
  registerLanguage(
    "pact",
    async () =>
      defineLanguage({
        name: "pact",
        keywords: KEYWORDS,
        types: TYPES,
        constants: ["true", "false"],
        builtins: await builtins(),
        strings: [{ open: '"', multiline: true }],
        comments: { line: ";" },
        identifiers: /^[A-Za-z%#+\-_&$@<>=^?*!|/~][\w%#+\-&$@<>=^?*!|/~.]*/,
        numbers: /^-?\d+(?:\.\d+)?/,
      }),
    ["repl"],
  );
}
