# `@pact-toolbox/toolchain` & `@pact-toolbox/toolchain-wasm`

Programmatic Pact 5 compiler, type checker, REPL, language server (LSP), formatter, TypeScript codegen, scaffolding engine, and in-process multi-chain network — shipped as both a Node native addon and a browser WebAssembly package.

- **`@pact-toolbox/toolchain`** — Native NAPI-RS addon for Node.js and Bun, plus the bundled `pact` CLI binary (`bin.pact`), `projectInfo`, `startHost`, and `runCli`.
- **`@pact-toolbox/toolchain-wasm`** — Browser / Worker / Node WebAssembly build of `Playground`, `LanguageServer`, `format`, `outline`, `listTests`, `scaffoldWith`, `templates`, and `builtinDoc`.

## Installation

```bash
# Node.js / Bun (native addon + `pact` CLI binary)
npm install -D @pact-toolbox/toolchain
# or: bun add -D @pact-toolbox/toolchain  |  pnpm add -D @pact-toolbox/toolchain

# Browser / WebAssembly
npm install @pact-toolbox/toolchain-wasm
# or: bun add @pact-toolbox/toolchain-wasm  |  pnpm add @pact-toolbox/toolchain-wasm
```

## Quick Start

```ts
import { Playground, format } from "@pact-toolbox/toolchain"; // or "@pact-toolbox/toolchain-wasm"

using pg = new Playground();

const source = `(module hello admin
  (defcap admin () true)
  (defun greet:string (name:string) (format "Hello, {}" [name]))
)`;

pg.setFile("contracts/hello.pact", source);
const diagnostics = pg.check("contracts/hello.pact", source);
console.log("Diagnostics:", diagnostics);

const formatted = format(source, false, 80);
if ("text" in formatted) {
  console.log(formatted.text);
}

pg.eval('(load "contracts/hello.pact")');
const evalResult = pg.eval('(hello.greet "Kadena")');
console.log(evalResult);

// Node-only: invoke the bundled `pact` CLI or spin up a multi-worker test host
// import { runCli, startHost, projectInfo } from "@pact-toolbox/toolchain";
```

## Key Exports

| Export | Target | Purpose |
|---|---|---|
| `Playground` | Node & WASM | In-memory project workspace with `check`, `eval`, `runScript`, `runUnit`, `deploy`, `plan`, `codegen`, `local`, `sendRaw`, `spvRaw`, `modules`, `rows`, `setPostQuantum`, `exportChainState`, `importChainState` |
| `LanguageServer` | Node & WASM | Pact 5 LSP driven one JSON-RPC message at a time (`handle`, `idle`) |
| `format`, `outline`, `listTests`, `isIncomplete` | Node & WASM | Formatter, module outline, `.repl` test discovery, and REPL input completeness |
| `scaffold`, `scaffoldWith`, `templates`, `networks` | Node & WASM | Embedded starter scaffolding and public network metadata |
| `builtinDoc`, `builtinPages`, `keygen`, `sumDecimals`, `version` | Node & WASM | Builtin documentation pages, key generation, exact decimal summing, and version |
| `startHost`, `projectInfo`, `runCli`, `testTarget`, `testTimeouts` | Node only | Multi-worker test network host, `pact.toml` metadata loader, and embedded `pact` CLI runner |

## Related Packages & Docs

- **Root README:** [`../../README.md`](../../README.md)
- **SDK Docs:** [`../../site/docs/sdk/toolchain-api.md`](../../site/docs/sdk/toolchain-api.md)
- **Related:** [`@pact-toolbox/wasm` & `@pact-toolbox/node`](../runtime/README.md), [`@pact-toolbox/unplugin`](../unplugin/README.md), [`@pact-toolbox/vitest`](../vitest/README.md)
- **License:** `BSD-3-Clause`
