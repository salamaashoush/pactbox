---
title: "Browser Playground IDE"
description: "100% browser-native Pact 5 and Chainweb IDE with Monaco + Pact LSP, interactive REPL, multi-chain simulator, live React dApp preview, built-in Dev Wallet, and lazy ZK/EVM WASM modules."
---

# Browser Playground IDE

The **Pact Browser Playground** (`playground/`) is a full-featured, 100% client-side IDE for Pact 5, Chainweb, multi-target ZK/Midnight analysis, and full-stack TypeScript/React dApps. Because the compiler, LSP, REPL, multi-chain simulator, and development wallet all compile to WebAssembly, everything runs locally in your browser with zero backend server required.

:::tip Launch Now
**[Try the Browser Playground ↗](/playground/)** — Write, type-check, test, deploy, and preview full-stack Pact 5 dApps directly in your browser with zero installation.
:::

## Browser Worker Architecture

Heavy Rust WASM modules are isolated into dedicated Web Workers so editor typing stays responsive at 60 FPS and optional extensions incur zero startup cost when unused:

```mermaid
flowchart LR
  UI["Main UI\n(Monaco Editor, REPL, Modules, Deploy, Analysis)"]

  UI <-->|"JSON-RPC 2.0"| LSP["lsp.worker.ts\n(@pact-toolbox/toolchain-wasm LanguageServer)"]
  UI <-->|"RPC"| Session["session.worker.ts\n(@pact-toolbox/toolchain-wasm Playground)"]
  UI <-->|"Argon2id + Sign"| Wallet["Dev Wallet Worker\n(@pact-toolbox/dev-wallet/worker)"]
  UI -.->|"Lazy (kadena-zk / midnight)"| ZK["zk.worker.ts\n(kda-pact-zk-wasm)"]
  UI -.->|"Lazy (EVM chains 20-24)"| EVM["EvmSimulator\n(kda-pact-evm-wasm)"]
  UI <-->|"postMessage Bridge"| Preview["Sandboxed Preview iframe\n(esbuild-wasm + React dApp)"]
  Preview -.->|"RPC via Bridge"| Session
  Preview -.->|"EIP-6963 / kda_requestQuickSign"| Wallet
```

## Zero-Drift Starter Templates & Examples

Every project template in the Playground is generated live in the browser by calling `scaffoldWith` in `@pact-toolbox/toolchain-wasm`—the **exact same Rust generator** that powers `pact new` and `npx create-pact-toolbox-app`. Projects you build in the Playground export directly to your local machine with zero drift.

### Full-Stack App & Contract Templates

| Template | Stack | What You Can Test Live |
| --- | --- | --- |
| **Todo List** | React + Vite (also Rsbuild, Next.js, Vanilla TS, and Contracts Only variants) | Per-account capability-scoped writes, event filters, and Vitest/Rstest suites. |
| **Fungible Token (KIP-5)** | React + Vite | `fungible-v2` & `fungible-xchain-v1` mint, burn, transfer, and live cross-chain SPV. |
| **Marmalade v2 NFTs** | React + Vite | NFT collection studio and fixed-price KDA marketplace powered by real Marmalade v2 packages. |
| **Defpact Escrow** | React + Vite | Two-step Pact `defpact` KDA escrow with buyer release and time-locked rollback refund. |
| **Crowdfunding Vault** | React + Vite | Time-locked KDA pledges, creator goal claims, and expired backer refunds. |
| **Multisig Treasury** | React + Vite | M-of-N DAO treasury with proposals, approvals, revocations, and KDA payout execution. |
| **Constant-Product AMM** | React + Vite | Constant-product `x * y = k` DEX pool with 0.3% swap fees, quotes, and LP shares. |

### Focused Examples

- **Cross-chain transfer (`crosschain.repl`)** — Moves `coin` from chain 0 to chain 19 of a 20-chain Petersen graph using an SPV proof.
- **Shielded transfer (`shielded-transfer.pact`)** — Auto-selects the `kadena-zk` target for BN254 Groth16 Poseidon preimage proofs using `zk.witness`, `zk.disclose`, and `@model [(zk) (field-bits ...)]`.
- **Secret counter (`secret-counter.pact`)** — Auto-selects the `midnight` target for Moonproof IR v3 / ZKIR v3.2 with `Counter` ADT, `nullifier-table` `Set`, `zk.transient-hash`, `zk.commit`, and `zk.checkpoint`.

## Core IDE Features

### Monaco Editor, Pact LSP, Gas Profiling & Coverage

- **Full Pact Language Server (`lsp.worker.ts`)**: Real-time syntax, lowering, and type diagnostics, hover documentation from `builtinDoc`, completions, go-to-definition (including jumping straight into deployed on-chain module source), and formatting.
- **One-click Run & Gas Profiling**: Press `⌘↵` (`Ctrl+Enter`) to run the active `.repl` script or `⇧⌘G` to annotate Pact expressions inline with measured gas costs.
- **Test Discovery & Live Coverage**: Discovers `.repl` tests via `listTests`, runs individual test units or full suites, and highlights covered, partial, and uncovered lines directly in the editor gutter.

### Interactive Pact REPL

The docked `pact>` console connects to the in-browser `Playground` session with:

- Multi-line S-expression awareness (`isPactComplete` in `playground/src/pact/console.ts`), bracket auto-closing, and Tab completion.
- Built-in REPL commands (`:help`, `:load <file>`, `:reset`) and live context badge displaying the active target, chain ID, and loaded module count.

![Interactive Pact 5 REPL and Monaco editor with live diagnostics inside the Browser Playground](/screenshots/playground-pact-repl.png)

### Multi-Chain Network Simulator, Deployer & Module Explorer

- **Network Picker**: Switch seamlessly between the in-browser multi-chain Chainweb simulator, public Chainweb networks (`testnet06`, `mainnet01`), or a custom local/remote node URL—and switch across individual chains.
- **Deploy & Run View (`⇧⌘D`)**: Preview a dry-run deployment plan (`plan`), deploy contracts to the local simulator (`deploy`), or drive multi-chain remote deployments with persisted journals (`remoteDeployBegin` / `remoteDeployAnswer`).
- **Modules View (`⇧⌘M`) & Module Page**: Browse every deployed module on any chain, inspect its typed `Surface` (functions, capabilities, schemas, tables, defpacts, governance), browse live table rows on the local network, and invoke functions via auto-generated call forms (`CallForm`).
- **Transactions Log (`g t`)**: Records every local read, module call, and deploy step with gas usage, decoded events, and one-click rerun—plus GraphQL indexer refresh and explorer links on remote networks.

### Live React & TypeScript dApp Preview

When a workspace contains a frontend entrypoint (`src/main.tsx`, `src/index.tsx`, `src/App.tsx`, `src/app/page.tsx`, `src/main.ts`, or `src/index.ts` — note that `src/dapp/AppView.tsx` is opened as the initial editor tab, not a preview trigger), the Playground automatically:

1. Runs `codegen({ runtime: "wasm" })` to generate typed Pact bindings (`src/pact/*`).
2. Bundles the project live in the browser with `esbuild-wasm` using hosted `@pact-toolbox/*` packages.
3. Mounts the app inside a sandboxed preview iframe wired via `pactPreviewAdapter`, bridging `virtual:pact-toolbox/network`, Chainweb HTTP calls, `onDeployed` invalidation, and EIP-6963 wallet requests directly to the Playground's live local network and Dev Wallet.

![Live React and TypeScript dApp preview running side-by-side with Pact contracts in the Browser Playground](/screenshots/playground-preview.png)

### Built-In Dev Wallet & External Wallets

- **Wallet View (`⇧⌘K`)**: Embeds [`@pact-toolbox/wallet-ui/dev`](/sdk/wallets) over [`@pact-toolbox/dev-wallet`](/sdk/wallets) to manage pre-funded development accounts, create/import Argon2id-sealed Ed25519 or post-quantum SLH-DSA keys, fund accounts, send same-chain or cross-chain KDA transfers, and inspect balances across chains.
- **External Wallets**: On remote networks (`testnet06` / `mainnet01`), connect eckoWALLET or Chainweaver directly from the Wallet Picker. The Rust `mainnet01` gate guarantees the built-in Dev Wallet never signs for `mainnet01`.

![Built-in Dev Wallet view managing local accounts, multi-chain balances, and sealed keys in the Browser Playground](/screenshots/playground-wallet.png)

### Multi-Target Analysis & Lazy ZK / EVM Modules

The **Target Picker** stays independent from the active network so you can analyze contracts across compilation targets without interrupting deployed state:

| Target | Curve & Proof System | Storage Model | Browser WASM Behavior |
| --- | --- | --- | --- |
| **Kadena** (`kadena`, default) | Arbitrary precision (standard Pact 5.4.1) | Relational tables | Zero ZK/EVM bytes loaded; `zk.worker.ts` is never spawned. |
| **Kadena ZK** (`kadena-zk`) | BN254 (`254-bit Fr`) Groth16 | Tables + Shielded Pool | Lazily spawns `zk.worker.ts` (`LazyZkClient`) to inspect `@model` directives, `zk.*` intrinsics, circuits, and compile artifacts via optional `kda-pact-zk-wasm`. |
| **Midnight** (`midnight`) | BLS12-381 (`255-bit Fr`) PLONK / ZKIR v3.2 | Impact VM ADTs (`HistoricMerkleTree`, `Set`, `Counter`, `Map`) | Lazily compiles and audits privacy/taint rules (`zk-taint-leak`, `zk-unbounded`, `target-incompatible`) in `zk.worker.ts`. |

For **Chainweb Revolution EVM** (chains 20–24 on `evm-development` / `evm-testnet`, see [Revolution EVM](/chainweb/revolution-evm)), `playground/src/pact/evm-client.ts` lazily probes and loads the isolated `kda-pact-evm-wasm` bundle on demand (`createEvmWasmProvider`) or connects over JSON-RPC 2.0 to `pact devnet start --evm` (`createEvmHttpProvider`), exposing an EIP-1193 provider compatible with `viem`'s `custom(provider)` transport.

## Running the Playground Locally from Source

From the `kadena-rs` repository root:

```bash
# 1. Build @pact-toolbox/toolchain-wasm
just wasm

# 2. Install playground dependencies and start Vite dev server
cd playground
bun install --frozen-lockfile
bun run dev
```

For production builds and checks inside `playground/`:

```bash
bun run typecheck
bun run check
bun run test
bun run build
```
