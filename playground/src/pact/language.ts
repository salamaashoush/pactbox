import * as monaco from "monaco-editor";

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
  "value",
  "unit",
];

let registered = false;
let cachedBuiltins: readonly string[] | null = null;
let builtinsPromise: Promise<readonly string[]> | null = null;
let pactTokensDisposable: monaco.IDisposable | undefined;

/**
 * Registers the Pact 5 language (and a lightweight TOML highlighter for
 * `pact.toml`) with Monaco: Monarch fallback highlighting for instant paint
 * plus full bracket/comment/word configuration. Live semantic tokens from the
 * WASM Pact LSP layer on top automatically.
 */
export function registerPact(builtins: () => Promise<readonly string[]>): void {
  const setTokens = (builtinList: readonly string[]) => {
    pactTokensDisposable?.dispose();
    pactTokensDisposable = monaco.languages.setMonarchTokensProvider("pact", {
      keywords: KEYWORDS,
      typeKeywords: TYPES,
      builtins: [...builtinList],
      constants: ["true", "false"],
      tokenizer: {
        root: [
          [/;.*$/, "comment"],
          [/@(?:doc|model|event|managed)(?![A-Za-z0-9%#+\-_&$@<>=^?*!|/~])/, "decorator"],
          [/"/, { token: "string", bracket: "@open", next: "@string" }],
          [/'[A-Za-z][A-Za-z0-9\-_]*/, "string.keyset"],
          [/-?\d+\.\d+/, "number"],
          [/-?\d+/, "number"],
          [/:=/, "operator"],
          [/::|\./, "delimiter"],
          [/[()[\]{},:]/, "delimiter"],
          [
            /[A-Za-z%#+\-_&$@<>=^?*!|/~][A-Za-z0-9%#+\-_&$@<>=^?*!|/~]*/,
            {
              cases: {
                "@keywords": "keyword",
                "@typeKeywords": "type",
                "@constants": "constant",
                "@builtins": "function.defaultLibrary",
                "@default": "identifier",
              },
            },
          ],
          [/\s+/, "white"],
        ],
        string: [
          [/[^\\"]+/, "string"],
          [/\\[nt\\"']/, "string.escape"],
          [/\\\s*$/, "string.escape"],
          [/\\./, "string.escape.invalid"],
          [/"/, { token: "string", bracket: "@close", next: "@pop" }],
        ],
      },
    });
  };

  if (!registered) {
    registered = true;

    monaco.languages.register({
      id: "pact",
      extensions: [".pact", ".repl"],
      aliases: ["Pact", "pact"],
    });

    monaco.languages.setLanguageConfiguration("pact", {
      comments: { lineComment: ";" },
      brackets: [
        ["(", ")"],
        ["[", "]"],
        ["{", "}"],
      ],
      autoClosingPairs: [
        { open: "(", close: ")" },
        { open: "[", close: "]" },
        { open: "{", close: "}" },
        { open: '"', close: '"', notIn: ["string", "comment"] },
      ],
      surroundingPairs: [
        { open: "(", close: ")" },
        { open: "[", close: "]" },
        { open: "{", close: "}" },
        { open: '"', close: '"' },
      ],
      wordPattern: /-?\d+(?:\.\d+)?|[A-Za-z%#+\-_&$@<>=^?*!|/~][A-Za-z0-9%#+\-_&$@<>=^?*!|/~]*/,
    });

    setTokens([]);

    // Register lightweight TOML syntax highlighting for `pact.toml`.
    if (!monaco.languages.getLanguages().some((l) => l.id === "toml")) {
      monaco.languages.register({ id: "toml", extensions: [".toml"], aliases: ["TOML", "toml"] });
      monaco.languages.setLanguageConfiguration("toml", {
        comments: { lineComment: "#" },
        brackets: [
          ["[", "]"],
          ["{", "}"],
        ],
        autoClosingPairs: [
          { open: "[", close: "]" },
          { open: "{", close: "}" },
          { open: '"', close: '"' },
          { open: "'", close: "'" },
        ],
      });
      monaco.languages.setMonarchTokensProvider("toml", {
        tokenizer: {
          root: [
            [/#.*$/, "comment"],
            [/^\s*\[\[[^\]]+\]\]/, "type"],
            [/^\s*\[[^\]]+\]/, "type"],
            [/"/, { token: "string", bracket: "@open", next: "@tomlString" }],
            [/'[^']*'/, "string"],
            [/\b(?:true|false)\b/, "constant"],
            [/-?\d+(?:\.\d+)?/, "number"],
            [/[A-Za-z0-9_-]+(?=\s*=)/, "property"],
            [/[=,.[\]{}]/, "delimiter"],
          ],
          tomlString: [
            [/[^\\"]+/, "string"],
            [/\\./, "string.escape"],
            [/"/, { token: "string", bracket: "@close", next: "@pop" }],
          ],
        },
      });
    }
  }

  if (cachedBuiltins !== null) {
    setTokens(cachedBuiltins);
  } else {
    builtinsPromise ??= builtins()
      .then((list) => {
        if (list.length > 0) cachedBuiltins = list;
        else builtinsPromise = null;
        return list;
      })
      .catch(() => {
        builtinsPromise = null;
        return [] as readonly string[];
      });
    void builtinsPromise.then((list) => {
      if (list.length > 0) setTokens(list);
    });
  }
}
