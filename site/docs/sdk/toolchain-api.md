---
title: "Programmatic Toolchain API (@pact-toolbox/toolchain)"
description: "Embed the Rust Pact 5 compiler, static checker, REPL, LSP server, formatter, TypeScript codegen, in-process multi-chain network, and multi-worker test host in Node or WebAssembly."
---

# Programmatic Toolchain API (`@pact-toolbox/toolchain` & `@pact-toolbox/toolchain-wasm`)

While [`@pact-toolbox/wasm` and `@pact-toolbox/node`](/sdk/runtime) stay lean and compiler-free for end-user dApps, **`@pact-toolbox/toolchain`** (Node/Bun native addon) and **`@pact-toolbox/toolchain-wasm`** (Browser/Worker/Deno WASM) expose the full Rust Pact 5 compiler, static type checker, REPL with coverage, JSON-RPC Language Server, formatter, TypeScript codegen, scaffolding engine, and in-process multi-chain Chainweb simulator.

| Capability | `@pact-toolbox/toolchain` (Node/Bun) | `@pact-toolbox/toolchain-wasm` (Browser/Worker/Deno) |
| --- | --- | --- |
| `Playground` (in-memory FS, REPL, checker, codegen, deploy, local network) | Yes | Yes |
| `LanguageServer` (JSON-RPC 2.0 LSP) | Yes | Yes |
| `format`, `listTests`, `outline`, `scaffold`, `scaffoldWith`, `templates` | Yes | Yes |
| `networks`, `sumDecimals`, `isIncomplete`, `builtinDoc`, `builtinPages`, `keygen`, `version` | Yes | Yes |
| `startHost` (multi-worker HTTP test host over `pact.toml`) | **Node only** | Throws `ToolchainError` |
| `projectInfo`, `testTarget`, `testTimeouts` | **Node only** | Throws `ToolchainError` |
| `runCli` & bundled `pact` binary | **Node only** | Throws `ToolchainError` |

## Installation

```bash
# Node.js / Bun tooling, custom CLIs, codegen scripts, and test hosts
npm install -D @pact-toolbox/toolchain

# Browser IDEs, docs sandboxes, Web Workers, and Deno
npm install @pact-toolbox/toolchain-wasm
```

## `Playground`: In-Memory Workspace, REPL, Checker, Codegen & Network

`Playground` holds an isolated virtual filesystem, Pact 5 REPL, static type checker, TypeScript code generator, deployment engine, and in-process multi-chain Chainweb network. Call `pg.free()` (or use `using pg = new Playground()` with `Symbol.dispose`) to release native/WASM memory when finished.

```ts
import { Playground, format } from "@pact-toolbox/toolchain";
// Identical code works with "@pact-toolbox/toolchain-wasm"

using pg = new Playground();

pg.setFile(
  "pact.toml",
  `
[project]
name = "counter"
namespace = "n_dev"
contracts = ["contracts/*.pact"]

[networks.local]
chains = 2
namespace = "free"
`,
);

const source = `
(module counter GOVERNANCE
  (defcap GOVERNANCE () true)
  (defschema row count:integer)
  (deftable counts:{row})
  (defun init () (insert counts "main" { 'count: 0 }))
  (defun inc:integer ()
    (with-read counts "main" { 'count := c }
      (update counts "main" { 'count: (+ c 1) })
      (+ c 1)))
  (defun get:integer ()
    (at 'count (read counts "main"))))
`;

pg.setFile("contracts/counter.pact", source);

// 1. Static syntax, lowering, and type checking
const diagnostics = pg.check("contracts/counter.pact", source);
// Diagnostic: { severity: "error" | "warning", kind: "syntax" | "shadowing" | "lowering" | "not-checked" | "type", message, span }

// 2. TypeScript code generation
const gen = pg.codegen({ runtime: "wasm", declaredOnly: false });
// gen.files: Record<string, string>, gen.errors: readonly CodegenIssue[]

// 3. Deploy to the in-process multi-chain network
const report = pg.deploy("local");
console.log("Deployed:", report.ok, report.namespace);

// 4. Inspect on-chain modules, surfaces, and table rows
const mods = pg.modules(0);
const surface = pg.surface(0, `${report.namespace}.counter`);
const rows = pg.rows(0, `${report.namespace}.counter`, "counts", 0, 50);

// 5. Execute a typed call or REPL script with coverage
const callRes = pg.call({
  chain: 0,
  module: `${report.namespace}.counter`,
  function: "get",
  args: [],
  mode: "read",
});

const replRes = pg.eval("(+ 40 2)");
// RunResult: { ok, output, error, errorSpan, tests, coverage }
```

### Complete `Playground` Method Reference

| Group | Methods |
| --- | --- |
| **Virtual Files** | `setFile(path, text)`, `removeFile(path)`, `files()`, `projectMeta()`, `reset()`, `free()`, `[Symbol.dispose]()` |
| **REPL & Checking** | `check(path, text)`, `eval(code)`, `runScript(path)`, `runUnit(path, line)` (returns `RunResult` with `output`, `tests`, and per-file `coverage` line/function/branch stats) |
| **Codegen** | `codegen(options?: { declaredOnly?: boolean; runtime?: "wasm" \| "node" })` |
| **Local Deploy & Network** | `deploy(network?)`, `deployBegin(network?)`, `deployAnswer(answer)`, `deploySetup()`, `plan(network?)`, `setSignerKeys(keys)`, `setPostQuantum(on)`, `postQuantum()`, `devAccounts()`, `resetNetwork()`, `exportChainState()`, `importChainState(stateJson)` |
| **Transactions & Chain Queries** | `call(request)`, `submit(command, signed)`, `fund(chain, account, publicKey, amount)`, `local(request, preflight?)`, `localRaw(chain, body, preflight?, skipSignatures?)`, `sendRaw(chain, body)`, `poll(chain, keys)`, `spvRaw(chain, body)`, `verifySigned(command, signed)`, `shownResult(resultJson)` |
| **Module & Table Inspection** | `modules(chain)`, `describe(chain, name)`, `surface(chain, name)`, `surfaceFromSource(name, hash, code, deps?)`, `buildRemoteCall(request, code, networkId, nowMs?, deps?)`, `rows(chain, module, table, offset, limit)` |
| **Sans-I/O Remote Deploy** | `remoteDeployBegin(request)`, `remoteDeployAnswer(answer, nowMs?)` — drives multi-chain remote deployments with resumable journal records over any browser/Node transport |
| **In-Browser Test Host** | `testLease(worker, nowMs)`, `testRequest(worker, method, path, body, nowMs)` — powers isolated worker leases without opening TCP ports |

## `LanguageServer`: In-Process Pact LSP

`LanguageServer` runs the full Rust Pact 5 Language Server (`kda-pact-lsp`) one JSON-RPC 2.0 message at a time—providing diagnostics, hover docs, completions, go-to-definition, document symbols, code lenses, and formatting inside a browser Web Worker or editor host.

```ts
import { LanguageServer } from "@pact-toolbox/toolchain-wasm";

using lsp = new LanguageServer();

const responses = lsp.handle({
  jsonrpc: "2.0",
  id: 1,
  method: "initialize",
  params: { rootUri: "file:///workspace", capabilities: {} },
});

// Flush deferred background notifications (e.g. debounced diagnostics)
const notifications = lsp.idle();
```

## Pure Top-Level Functions (Node & WASM)

All of these functions work identically in `@pact-toolbox/toolchain` and `@pact-toolbox/toolchain-wasm`:

```ts
import {
  format,
  listTests,
  outline,
  scaffold,
  scaffoldWith,
  templates,
  networks,
  sumDecimals,
  isIncomplete,
  builtinDoc,
  builtinPages,
  keygen,
  takePanic,
  version,
} from "@pact-toolbox/toolchain";

// Format Pact or .repl source (width defaults to 80)
const formatted = format("(defun f (x) (+ x 1))", false, 80);
if ("text" in formatted) console.log(formatted.text);

// Parse structural outline of modules, interfaces, and definitions
const mods = outline(pactSource);

// Discover selectable `expect` assertions and transactions in a .repl file
const units = listTests("tests/counter.repl", replSource);

// Inspect all 7 built-in starter templates & scaffold projects in memory
const starters = templates();
const files = scaffoldWith("my-dapp", {
  kind: "app",
  template: "token", // "todo" | "token" | "nft" | "escrow" | "crowdfund" | "multisig" | "amm"
  framework: "react", // "react" | "vanilla" | "next"
  bundler: "vite", // "vite" | "rsbuild"
  testRunner: "vitest", // "vitest" | "rstest" | "none"
});

// Query embedded Pact 5 builtin documentation (same source as `pact doc` & LSP hover)
const allPages = builtinPages(); // [name, category][]
const mapDoc = builtinDoc("map"); // Markdown string or null

// REPL multi-line input check & exact decimal summation
isIncomplete("(defun add (a b)"); // true
sumDecimals(["10.25", "0.75", "100.0"]); // "111.0"

// Public network definitions, fresh keypairs, panic diagnostics, and version
const publicNets = networks();
const kp = keygen("ED25519");
console.log("Toolchain version:", version());
```

## Node-Only Host, Project & CLI APIs (`@pact-toolbox/toolchain`)

These functions access the filesystem, loopback networking, or external processes and are available only in `@pact-toolbox/toolchain` on Node/Bun:

```ts
import {
  startHost,
  projectInfo,
  runCli,
  testTarget,
  testTimeouts,
  TEST_TARGET_ENV,
} from "@pact-toolbox/toolchain";

// 1. Read resolved pact.toml metadata, networks, contracts, and dev secret keys
const info = projectInfo(process.cwd());
console.log(info.name, info.codegenOut, Object.keys(info.networks));

// 2. Start a multi-worker test network host (used internally by @pact-toolbox/vitest & @pact-toolbox/rstest)
const host = await startHost({
  root: process.cwd(),
  // network: "local",
  // node: "http://127.0.0.1:1848",
  // chains: "2",
});
console.log("Control server:", host.handle.control);
await host.redeploy();
await host.close();

// 3. Run any `pact` CLI subcommand programmatically (returns exit code)
const exitCode = runCli(["pact", "check"]);
```

:::info Formal Verification (`@model`)
Pact `@model` formal verification invokes an external SMT solver (Z3 or CVC5) over OS pipes and therefore runs natively rather than inside browser WASM. From Node scripts, invoke it via `runCli(["pact", "verify", "contracts/vault.pact"])` or directly from the terminal with [`pact verify`](/pact-guide/formal-verification).
:::

## Error Classes

`@pact-toolbox/toolchain` and `@pact-toolbox/toolchain-wasm` translate Rust error tags into structured subclasses of `PactToolboxError`:

- `ToolchainError` — project manifest, deploy, local network, codegen, or Node-only API failure.
- `SignatureError` — signature verification failure (includes `publicKey`).
- `WalletError` — signing refusal or wallet protocol error.
- `ValueError` — invalid argument value.
