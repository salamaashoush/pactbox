/**
 * Zero-dependency Pact & JSON syntax tokenizers + Pact module outline extractor.
 * Designed for the always-dark Forged Terminal code surfaces.
 */

export type TokenKind =
  | "comment"
  | "string"
  | "keyword"
  | "builtin"
  | "type"
  | "number"
  | "symbol"
  | "punct"
  | "key"
  | "plain";

export interface HighlightToken {
  readonly kind: TokenKind;
  readonly text: string;
}

export type OutlineKind = "defun" | "defcap" | "defschema" | "deftable" | "defconst" | "defpact";

export interface ModuleSymbol {
  readonly kind: OutlineKind;
  readonly name: string;
  readonly line: number;
  readonly signature: string;
}

const PACT_KEYWORDS = new Set([
  "module",
  "interface",
  "defun",
  "defcap",
  "defpact",
  "defschema",
  "deftable",
  "defconst",
  "use",
  "implements",
  "bless",
  "let",
  "let*",
  "step",
  "step-with-rollback",
  "if",
  "cond",
  "and",
  "or",
  "not",
  "true",
  "false",
  "lambda",
  "with-capability",
  "require-capability",
  "compose-capability",
  "install-capability",
  "emit-event",
  "enforce",
  "enforce-one",
  "enforce-guard",
  "enforce-keyset",
  "with-read",
  "with-default-read",
  "bind",
  "resume",
  "yield",
  "try",
]);

const PACT_BUILTINS = new Set([
  "read",
  "write",
  "insert",
  "update",
  "keys",
  "select",
  "fold",
  "map",
  "filter",
  "zip",
  "at",
  "length",
  "take",
  "drop",
  "concat",
  "format",
  "hash",
  "tx-hash",
  "chain-data",
  "read-msg",
  "read-keyset",
  "read-decimal",
  "read-integer",
  "read-string",
  "define-namespace",
  "namespace",
  "define-keyset",
  "create-table",
  "create-principal",
  "create-capability-guard",
  "create-user-guard",
  "create-module-guard",
  "describe-module",
  "list-modules",
  "round",
  "floor",
  "ceiling",
  "abs",
  "mod",
  "shift",
  "time",
  "parse-time",
  "add-time",
  "diff-time",
  "contains",
  "distinct",
  "sort",
  "reverse",
  "make-list",
  "enumerate",
]);

const PACT_TYPES = new Set([
  "string",
  "integer",
  "decimal",
  "bool",
  "time",
  "keyset",
  "guard",
  "object",
  "list",
  "module",
  "table",
]);

const WORD_CHAR = /[A-Za-z0-9_!?*+\-/=<>%.@$~]/;

export function tokenizePact(source: string): HighlightToken[] {
  const out: HighlightToken[] = [];
  const len = source.length;
  let i = 0;

  while (i < len) {
    const ch = source[i]!;

    // Whitespace
    if (ch === " " || ch === "\t" || ch === "\n" || ch === "\r") {
      const start = i;
      while (i < len && (source[i] === " " || source[i] === "\t" || source[i] === "\n" || source[i] === "\r")) {
        i++;
      }
      out.push({ kind: "plain", text: source.slice(start, i) });
      continue;
    }

    // Line comment
    if (ch === ";") {
      const start = i;
      while (i < len && source[i] !== "\n") i++;
      out.push({ kind: "comment", text: source.slice(start, i) });
      continue;
    }

    // String literal
    if (ch === '"') {
      const start = i;
      i++;
      while (i < len) {
        if (source[i] === "\\" && i + 1 < len) {
          i += 2;
          continue;
        }
        if (source[i] === '"') {
          i++;
          break;
        }
        i++;
      }
      out.push({ kind: "string", text: source.slice(start, i) });
      continue;
    }

    // Symbol literal `'foo`
    if (ch === "'") {
      const start = i;
      i++;
      while (i < len && WORD_CHAR.test(source[i]!)) i++;
      out.push({ kind: "symbol", text: source.slice(start, i) });
      continue;
    }

    // Punctuation & delimiters
    if (ch === "(" || ch === ")" || ch === "[" || ch === "]" || ch === "{" || ch === "}" || ch === "," || ch === ":") {
      // Type annotation `:type` when followed immediately by a type name
      if (ch === ":" && i + 1 < len && /[a-zA-Z]/.test(source[i + 1]!)) {
        const start = i;
        i++;
        while (i < len && /[a-zA-Z0-9_{}-]/.test(source[i]!)) i++;
        const word = source.slice(start + 1, i);
        out.push({ kind: "punct", text: ":" });
        out.push({ kind: PACT_TYPES.has(word) ? "type" : "plain", text: word });
        continue;
      }
      out.push({ kind: "punct", text: ch });
      i++;
      continue;
    }

    // Numbers
    if (
      (ch >= "0" && ch <= "9") ||
      (ch === "-" && i + 1 < len && source[i + 1]! >= "0" && source[i + 1]! <= "9")
    ) {
      const start = i;
      if (ch === "-") i++;
      while (i < len && /[0-9._]/.test(source[i]!)) i++;
      out.push({ kind: "number", text: source.slice(start, i) });
      continue;
    }

    // Identifiers, metadata annotations (`@doc`, `@managed`, `@event`), keywords, builtins
    if (WORD_CHAR.test(ch)) {
      const start = i;
      while (i < len && WORD_CHAR.test(source[i]!)) i++;
      const word = source.slice(start, i);
      if (word.startsWith("@")) {
        out.push({ kind: "type", text: word });
      } else if (PACT_KEYWORDS.has(word)) {
        out.push({ kind: "keyword", text: word });
      } else if (PACT_BUILTINS.has(word)) {
        out.push({ kind: "builtin", text: word });
      } else if (word.includes(".")) {
        out.push({ kind: "builtin", text: word });
      } else {
        out.push({ kind: "plain", text: word });
      }
      continue;
    }

    out.push({ kind: "plain", text: ch });
    i++;
  }

  return out;
}

const OUTLINE_RE = /^\s*\((defun|defcap|defschema|deftable|defconst|defpact)\s+([^\s():]+)(.*)$/;

export function extractModuleOutline(source: string): ModuleSymbol[] {
  const lines = source.split(/\r?\n/);
  const symbols: ModuleSymbol[] = [];
  for (let idx = 0; idx < lines.length; idx++) {
    const line = lines[idx]!;
    const match = OUTLINE_RE.exec(line);
    if (!match) continue;
    const kind = match[1] as OutlineKind;
    const rawName = match[2]!;
    const name = rawName.split(":")[0]!;
    const rest = `${rawName.slice(name.length)}${match[3] ?? ""}`.trim();
    symbols.push({
      kind,
      name,
      line: idx + 1,
      signature: rest.slice(0, 72),
    });
  }
  return symbols;
}

export function tokenizeJson(source: string): HighlightToken[] {
  const out: HighlightToken[] = [];
  const len = source.length;
  let i = 0;

  while (i < len) {
    const ch = source[i]!;
    if (ch === " " || ch === "\t" || ch === "\n" || ch === "\r") {
      const start = i;
      while (i < len && (source[i] === " " || source[i] === "\t" || source[i] === "\n" || source[i] === "\r")) i++;
      out.push({ kind: "plain", text: source.slice(start, i) });
      continue;
    }
    if (ch === '"') {
      const start = i;
      i++;
      while (i < len) {
        if (source[i] === "\\" && i + 1 < len) {
          i += 2;
          continue;
        }
        if (source[i] === '"') {
          i++;
          break;
        }
        i++;
      }
      const text = source.slice(start, i);
      let j = i;
      while (j < len && (source[j] === " " || source[j] === "\t")) j++;
      out.push({ kind: source[j] === ":" ? "key" : "string", text });
      continue;
    }
    if ((ch >= "0" && ch <= "9") || ch === "-") {
      const start = i;
      i++;
      while (i < len && /[0-9.eE+-]/.test(source[i]!)) i++;
      out.push({ kind: "number", text: source.slice(start, i) });
      continue;
    }
    if (ch === "{" || ch === "}" || ch === "[" || ch === "]" || ch === ":" || ch === ",") {
      out.push({ kind: "punct", text: ch });
      i++;
      continue;
    }
    if (source.startsWith("true", i) || source.startsWith("false", i) || source.startsWith("null", i)) {
      const word = source.startsWith("false", i) ? "false" : source.startsWith("true", i) ? "true" : "null";
      out.push({ kind: "keyword", text: word });
      i += word.length;
      continue;
    }
    out.push({ kind: "plain", text: ch });
    i++;
  }

  return out;
}
