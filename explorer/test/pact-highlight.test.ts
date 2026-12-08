import { describe, expect, test } from "bun:test";

import { extractModuleOutline, tokenizeJson, tokenizePact } from "../src/lib/pact-highlight.ts";

describe("tokenizePact", () => {
  test("losslessly reconstructs source text and classifies Pact tokens", () => {
    const src = `; Transfer helper
(module free.vault GOVERNANCE
  (defcap GOVERNANCE () true)
  (defun deposit:decimal (acct:string amount:decimal)
    (enforce (> amount 0.0) "amount must be positive")
    (coin.transfer acct 'vault-pool amount)))`;

    const tokens = tokenizePact(src);
    expect(tokens.map((t) => t.text).join("")).toBe(src);

    expect(tokens.some((t) => t.kind === "comment" && t.text === "; Transfer helper")).toBe(true);
    expect(tokens.some((t) => t.kind === "keyword" && t.text === "module")).toBe(true);
    expect(tokens.some((t) => t.kind === "keyword" && t.text === "defun")).toBe(true);
    expect(tokens.some((t) => t.kind === "type" && t.text === "decimal")).toBe(true);
    expect(tokens.some((t) => t.kind === "type" && t.text === "string")).toBe(true);
    expect(tokens.some((t) => t.kind === "number" && t.text === "0.0")).toBe(true);
    expect(tokens.some((t) => t.kind === "string" && t.text === '"amount must be positive"')).toBe(true);
    expect(tokens.some((t) => t.kind === "symbol" && t.text === "'vault-pool")).toBe(true);
    expect(tokens.some((t) => t.kind === "builtin" && t.text === "coin.transfer")).toBe(true);
  });

  test("handles escaped quotes inside strings", () => {
    const src = `(format "hello \\"world\\"")`;
    const tokens = tokenizePact(src);
    expect(tokens.map((t) => t.text).join("")).toBe(src);
    const strTok = tokens.find((t) => t.kind === "string");
    expect(strTok?.text).toBe('"hello \\"world\\""');
  });
});

describe("extractModuleOutline", () => {
  test("extracts all top-level definition forms with 1-based line numbers", () => {
    const src = [
      "(module free.demo GOV",
      "  (defconst VERSION 1)",
      "  (defschema acct-schema balance:decimal)",
      "  (deftable accounts:{acct-schema})",
      "  (defcap TRANSFER:bool (from:string to:string amt:decimal)",
      "    @managed amt TRANSFER-mgr",
      "    true)",
      "  (defun get-balance:decimal (acct:string)",
      "    (at 'balance (read accounts acct)))",
      "  (defpact xchain (from:string to:string)",
      "    (step true)))",
    ].join("\n");

    const outline = extractModuleOutline(src);
    expect(outline.map((s) => ({ kind: s.kind, name: s.name, line: s.line }))).toEqual([
      { kind: "defconst", name: "VERSION", line: 2 },
      { kind: "defschema", name: "acct-schema", line: 3 },
      { kind: "deftable", name: "accounts", line: 4 },
      { kind: "defcap", name: "TRANSFER", line: 5 },
      { kind: "defun", name: "get-balance", line: 8 },
      { kind: "defpact", name: "xchain", line: 10 },
    ]);
  });
});

describe("tokenizeJson", () => {
  test("distinguishes object keys from string values losslessly", () => {
    const src = '{"gas": 420, "status": "success", "ok": true, "err": null}';
    const tokens = tokenizeJson(src);
    expect(tokens.map((t) => t.text).join("")).toBe(src);
    expect(tokens.filter((t) => t.kind === "key").map((t) => t.text)).toEqual([
      '"gas"',
      '"status"',
      '"ok"',
      '"err"',
    ]);
    expect(tokens.filter((t) => t.kind === "string").map((t) => t.text)).toEqual(['"success"']);
    expect(tokens.filter((t) => t.kind === "number").map((t) => t.text)).toEqual(["420"]);
    expect(tokens.filter((t) => t.kind === "keyword").map((t) => t.text)).toEqual(["true", "null"]);
  });
});
