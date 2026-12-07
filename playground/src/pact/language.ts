import type { LanguageDefinition } from "@barqjs/arc-code";
import { defineMonacoLanguage } from "@barqjs/arc-monaco";
import type * as monaco from "monaco-editor";

/** Pact 5 and its REPL scripts, before the language server's semantic tokens draw over it. */
const PACT: LanguageDefinition = {
  name: "pact",
  label: "Pact",
  extensions: [".pact", ".repl"],
  keywords: [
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
    "and",
    "or",
    "enforce",
    "enforce-one",
    "try",
    "error",
    "with-capability",
    "do",
    "suspend",
    "resume",
    "yield",
    "use",
    "implements",
    "bless",
    "namespace",
    "@doc",
    "@model",
    "@event",
    "@managed",
  ],
  types: [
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
    "value",
    "unit",
  ],
  constants: ["true", "false"],
  operators: [":=", "::"],
  strings: [{ open: '"' }],
  comments: { line: ";" },
  numbers: /^-?\d+(?:\.\d+)?/,
  identifiers: /^[A-Za-z%#+\-_&$@<>=^?*!|/~][A-Za-z0-9%#+\-_&$@<>=^?*!|/~]*/,
};

/** TOML manifest highlighting for `pact.toml` and `pact.lock`. */
const TOML: LanguageDefinition = {
  name: "toml",
  label: "TOML",
  extensions: [".toml", ".lock"],
  keywords: [],
  types: [],
  constants: ["true", "false"],
  operators: ["=", "."],
  strings: [{ open: '"' }, { open: "'" }],
  comments: { line: "#" },
  numbers: /^-?\d+(?:[._]\d+)*/,
  identifiers: /^[A-Za-z_][A-Za-z0-9_-]*/,
};

let builtins: Promise<readonly string[]> | undefined;

/**
 * Registers Pact and TOML with Monaco, then Pact again with the builtins the
 * session lists once it has started, so they highlight as functions.
 */
export function registerPact(m: typeof monaco, listBuiltins: () => Promise<readonly string[]>): void {
  defineMonacoLanguage(m, PACT);
  defineMonacoLanguage(m, TOML);
  builtins ??= listBuiltins().catch(() => {
    builtins = undefined;
    return [];
  });
  void builtins.then((names) => {
    if (names.length > 0) defineMonacoLanguage(m, { ...PACT, builtins: names });
  });
}
