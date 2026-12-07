---
title: "SDK Overview & Package Matrix"
description: "Complete guide to the @pact-toolbox/* TypeScript, React, Wallet, Bundler, Testing, and Toolchain SDKs built over kadena-rs."
---

# SDK Overview & Package Matrix

The `@pact-toolbox/*` ecosystem brings the Rust-native Pact 5 compiler, cryptographic primitives, Chainweb client, and local multi-chain network directly into TypeScript, React, Node.js, Bun, Deno, and browsers. Every package is thin, strictly typed, and delegates protocol logic—command encoding, Blake2b-256 hashing, Ed25519/WebAuthn/SLH-DSA signature verification, Chainweb pacing, and contract execution—to a single Rust core (`kda-pact-bindings`).

## Architecture & Layering

```mermaid
flowchart TB
  subgraph Rust["Rust Core (Single Source of Truth)"]
    Crypto["kda-pact-crypto & kda-pact-api\n(Commands, Hashing, Signing, Accounts)"]
    Sync["kda-chainweb-sync\n(Call State Machine & Pacing)"]
    Compiler["kda-pact-vm, typecheck, lsp, codegen, network\n(Toolchain & In-Process Chainweb)"]
  end

  subgraph Bindings["Native & WASM Adapters"]
    RuntimeNode["@pact-toolbox/node\n(N-API native addon)"]
    RuntimeWasm["@pact-toolbox/wasm\n(<= 307,200 B gz, zero compiler)"]
    DevWalletWasm["@pact-toolbox/dev-wallet\n(Zero-compiler keystore WASM + Worker)"]
    ToolNode["@pact-toolbox/toolchain\n(Node native addon + pact bin)"]
    ToolWasm["@pact-toolbox/toolchain-wasm\n(Browser Playground & LSP WASM)"]
  end

  subgraph Higher["Application, Wallet & DX Layers"]
    WalletCore["@pact-toolbox/wallet\n(WalletRegistry, EIP-6963, keypairWallet)"]
    Adapters["wallet-ecko · wallet-chainweaver\nwallet-walletconnect · wallet-magic · wallet-dev"]
    WalletUI["@pact-toolbox/wallet-ui\n(Shadow DOM Connect UI & ./dev Panel)"]
    ReactSDK["@pact-toolbox/react\n(PactProvider, 10 Hooks, Components)"]
    Bundlers["@pact-toolbox/unplugin\n(Vite, Rsbuild, Rspack, webpack, Next.js)"]
    Testing["@pact-toolbox/test\n(@pact-toolbox/vitest & @pact-toolbox/rstest)"]
  end

  Crypto --> RuntimeNode
  Crypto --> RuntimeWasm
  Crypto --> DevWalletWasm
  Sync --> RuntimeNode
  Sync --> RuntimeWasm
  Compiler --> ToolNode
  Compiler --> ToolWasm

  RuntimeNode --> WalletCore
  RuntimeWasm --> WalletCore
  DevWalletWasm --> Adapters
  WalletCore --> Adapters
  WalletCore --> WalletUI
  WalletUI --> ReactSDK
  RuntimeWasm --> ReactSDK
  ToolNode --> Bundlers
  ToolNode --> Testing
  RuntimeNode --> Testing
```

## Complete Package Matrix

### Core Runtime Pair

| Package | Environment | Purpose | Docs |
| --- | --- | --- | --- |
| `@pact-toolbox/wasm` | Browser, Web Workers, Deno, Node | Pact commands, Ed25519 signing, Ed25519/WebAuthn/SLH-DSA verification, Chainweb client, and resumable account flows over WASM (zero compiler, under 300 KiB gzipped). | [Runtime](/sdk/runtime) |
| `@pact-toolbox/node` | Node.js, Bun | Identical TypeScript API backed by a native Rust N-API addon, adding full post-quantum SLH-DSA key generation and signing. | [Runtime](/sdk/runtime) |

### React & Wallet Stack

| Package | Environment | Purpose | Docs |
| --- | --- | --- | --- |
| `@pact-toolbox/react` | React 18 & 19 | Declarative `PactProvider`, 10 hooks (`usePact`, `useAccount`, `useWallets`, `useConnect`, `useSign`, `useBalance`, `useBalances`, `useLocalRead`, `useSendTransaction`, `useCrossChainTransfer`), and `ConnectButton`, `ConnectModal`, `AccountAvatar`. | [React SDK](/sdk/react) |
| `@pact-toolbox/wallet` | Browser, Node | Wallet-agnostic `Wallet` interface, `WalletRegistry`, EIP-6963-style `kadena:announceProvider` discovery, `keypairWallet`, and Rust signature verification. | [Wallets](/sdk/wallets) |
| `@pact-toolbox/wallet-ecko` | Browser | eckoWALLET extension adapter over `window.kadena` (`kda_requestQuickSign`, KIP-15). | [Wallets](/sdk/wallets) |
| `@pact-toolbox/wallet-chainweaver` | Browser, Node | Chainweaver desktop adapter over local HTTP (`http://127.0.0.1:9467/v1/quicksign`, `cmdSigDatas`). | [Wallets](/sdk/wallets) |
| `@pact-toolbox/wallet-walletconnect` | Browser | WalletConnect v2 adapter for the `kadena` CAIP-10 namespace (`kadena_quicksign_v1`, KIP-38). | [Wallets](/sdk/wallets) |
| `@pact-toolbox/wallet-magic` | Browser | Magic SDK + `@magic-ext/kadena` SpireKey adapter with Rust verification. | [Wallets](/sdk/wallets) |
| `@pact-toolbox/wallet-dev` | Browser | Bridges `@pact-toolbox/dev-wallet` to `WalletRegistry` (`devWalletAdapter`) or `window.kadena` / EIP-6963 (`createDevWalletProvider`, `injectDevWalletProvider`). | [Wallets](/sdk/wallets) |
| `@pact-toolbox/dev-wallet` | Browser, Worker, Node | Standalone zero-compiler WASM development wallet with IndexedDB keystore records, worker-isolated Argon2id unlock, and a Rust-enforced `mainnet01` refusal gate. | [Wallets](/sdk/wallets) |
| `@pact-toolbox/wallet-ui` | Any Framework | Shadow DOM isolated connect button, connect modal, `<pact-connect-button>` / `<pact-connect-dialog>` custom elements, 6 theme presets, and `./dev` management panel. | [Wallets](/sdk/wallets) |

### Bundlers, Testing & Tooling

| Package | Environment | Purpose | Docs |
| --- | --- | --- | --- |
| `@pact-toolbox/unplugin` | Vite, Rsbuild, Rspack, webpack, Next.js | Manages `pact dev`, injects `virtual:pact-toolbox/network` and `virtual:pact-toolbox/dev-wallet`, aliases server runtime to Node, and blocks production bundles containing leaked dev secrets. | [Bundlers](/sdk/bundlers) |
| `create-pact-toolbox-app` | CLI (`npx` / `bunx`) | Scaffolds full-stack Pact 5 apps and contract projects by delegating directly to `pact new`. | [Templates](/getting-started/templates) |
| `@pact-toolbox/test` | Node, Browser | Runner-agnostic test core: worker network leases, snapshots, `defineFixture`, time travel, block mining, and Pact assertion matchers (`toSucceed`, `toFail`, `toEmit`). | [Testing SDK](/sdk/testing-sdk) |
| `@pact-toolbox/vitest` | Vitest >= 3.1.0 | Vitest plugin (`@pact-toolbox/vitest/plugin`), extended `test` fixtures, matchers, and `.pact` watch-mode auto-redeploy. | [Testing SDK](/sdk/testing-sdk) |
| `@pact-toolbox/rstest` | Rstest >= 0.12.0 | Rstest config preset (`@pact-toolbox/rstest/preset`), extended `test` fixtures, and matchers. | [Testing SDK](/sdk/testing-sdk) |
| `@pact-toolbox/toolchain` | Node.js, Bun | Programmatic compiler, static checker, REPL, LSP, formatter, TypeScript codegen, in-process Chainweb network, multi-worker `startHost`, `projectInfo`, and bundled `pact` CLI binary. | [Toolchain API](/sdk/toolchain-api) |
| `@pact-toolbox/toolchain-wasm` | Browser, Web Workers, Deno | Identical `Playground`, `LanguageServer`, formatter, scaffolding, and builtin docs API compiled to WebAssembly—powering the Browser Playground IDE. | [Toolchain API](/sdk/toolchain-api) |

## Which Packages Should You Install?

### React dApp (Vite, Rsbuild, or Next.js)

Start with `npx create-pact-toolbox-app my-app` (see [7 Full-Stack Starters](/getting-started/templates)), or install manually:

```bash
# Runtime & React SDK
npm install @pact-toolbox/wasm @pact-toolbox/react @pact-toolbox/wallet-ecko @pact-toolbox/wallet-chainweaver

# Dev tooling, bundler plugin & test runner
npm install -D @pact-toolbox/node @pact-toolbox/toolchain @pact-toolbox/unplugin @pact-toolbox/vitest
```

### Vanilla TypeScript or Non-React Frameworks (Vue, Svelte, Solid)

```bash
npm install @pact-toolbox/wasm @pact-toolbox/wallet @pact-toolbox/wallet-ui @pact-toolbox/wallet-ecko
```

Use `mountConnectButton` or `registerWalletElements()` from `@pact-toolbox/wallet-ui` to render Shadow DOM wallet controls without pulling in React.

### Node.js / Bun Backend Scripts, Indexers, or Bots

```bash
npm install @pact-toolbox/node @pact-toolbox/wallet
```

Use `@pact-toolbox/node` directly for zero-overhead native crypto (including post-quantum SLH-DSA signing) and `keypairWallet` for headless signing.

### Browser IDEs, Docs Sandboxes, and Custom Tooling

```bash
npm install @pact-toolbox/toolchain-wasm @pact-toolbox/dev-wallet
```

Use `Playground` and `LanguageServer` inside a Web Worker for an entirely client-side Pact compiler, REPL, LSP, and multi-chain simulator.

## Shared Design Guarantees

:::info Zero Compiler in Browser Runtime & Dev Wallet
Neither `@pact-toolbox/wasm` nor `@pact-toolbox/dev-wallet` links `kda-pact-vm`, `kda-pact-typecheck`, `kda-pact-codegen`, or any compiler crate. This separation is enforced continuously in CI (`just runtime-check` and `just wallets-check`), keeping the browser runtime WASM strictly under **307,200 bytes (300 KiB) gzipped**.
:::

- **Automatic Server/SSR Runtime Swap:** Every bundler plugin (`@pact-toolbox/unplugin`) and test adapter (`@pact-toolbox/vitest`, `@pact-toolbox/rstest`) automatically aliases `@pact-toolbox/wasm` to `@pact-toolbox/node` in server/Node environments when `@pact-toolbox/node` is installed. Your generated contract code (`src/pact/*`) imports one package and runs natively on the server and via WASM in the browser.
- **WebAssembly SIMD128:** All `wasm32-unknown-unknown` builds in `kadena-rs` compile with SIMD128 enabled for fast Blake2b/Ed25519/SLH-DSA verification and VM execution. All modern browsers (Chrome 91+, Firefox 89+, Safari 16.4+), Node 16+, Bun, and Deno support WebAssembly SIMD out of the box.
- **Rust-Verified Signatures Everywhere:** Every wallet adapter verifies returned signatures and command payloads in Rust (`quicksignResponse` / `addSignatures`) before handing a signed command back to application code. A compromised or buggy wallet extension cannot silently mutate command payloads or return invalid signatures.
- **Zero Production Secret Leaks:** `@pact-toolbox/unplugin` refuses to build production bundles against local networks (unless explicitly overridden for E2E previews) and scans every emitted asset for leaked Ed25519 and SLH-DSA development secret keys in hex, raw bytes, and base64/base64url forms.

## Next Steps

- Dive into the core client, transaction builder, and signing primitives in [Runtime (@pact-toolbox/wasm & node)](/sdk/runtime).
- Build reactive frontends with [React (@pact-toolbox/react)](/sdk/react) and [Wallets, Adapters & Shadow DOM UI](/sdk/wallets).
- Wire local dev networks into your bundler with [Bundler Plugins (@pact-toolbox/unplugin)](/sdk/bundlers).
- Try everything live without installing anything in the [Browser Playground IDE](/sdk/playground).
