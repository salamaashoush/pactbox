# kadena-rs

[![Rust 2024](https://img.shields.io/badge/Rust-2024-059669?logo=rust)](./Cargo.toml)
[![MSRV 1.97.0](https://img.shields.io/badge/MSRV-1.97.0-059669?logo=rust)](./rust-toolchain.toml)
[![Workspace](https://img.shields.io/badge/crates-54-059669)](./Cargo.toml)
[![Pact 5 + Chainweb](https://img.shields.io/badge/Pact%205-Chainweb%20%2B%20EVM-059669)](./docs/architecture.md)
[![License](https://img.shields.io/badge/license-BSD--3--Clause-059669)](./Cargo.toml)

Complete Rust-native reimplementation of **Pact 5** and **Chainweb** — compiler, VM, formal verifier, multi-target BN254 Groth16 & Midnight ZK toolchain, TypeScript/React/Wallet SDKs, bundler plugins, browser Playground IDE, and a full Chainweb + Revolution EVM node, miner, and indexer stack.

## Highlights

- **Consensus-Equivalent Pact 5 Engine (7.7×–23.7× faster):** Byte-oriented lexer, error-tolerant recursive-descent parser, arena HIR, compiled evaluator, MPFR-exact decimal math in integer arithmetic, post-quantum SLH-DSA (`q:` accounts) & WebAuthn signatures, differential conformance fuzzing against `pact 5.4.1`, and byte-identical `mainnet01` / `testnet04` / `testnet06` / `development` execution.
- **Single-Binary Developer CLI (`pact`) & Toolchain Manager (`pactup`):** Project scaffolding (`pact new`), declarative manifest (`pact.toml`), local/remote package manager (`pact add` / `pact update` / `pact vendor`), in-process multi-chain `.repl` & JS test runner (`pact test`), live hot-redeploy dev loop (`pact dev`), resumable journaled deployments (`pact deploy`), typed TypeScript codegen (`pact codegen`), formatter (`pact fmt`), language server (`pact lsp`), and local multi-chain devnets (`pact devnet`).
- **Formal Verification & Multi-Target ZK Compilation:** Built-in `@model` symbolic evaluator & SMT verification (`pact verify`) with counterexample replay, plus multi-target compilation (`pact build` / `pact zk`) to BN254 Groth16 circuits (with generated Pact L1 verifier modules) and Midnight `MoonIr`.
- **TypeScript, React, Wallet & Test Ecosystem (18 npm packages):** 297 KB gzipped browser runtime (`@pact-toolbox/wasm`, `297,356` bytes with SIMD128, under the 307,200 B budget), native Node/Bun addon (`@pact-toolbox/node`), programmatic toolchain (`@pact-toolbox/toolchain` & `@pact-toolbox/toolchain-wasm`), headless wallet registry + 5 adapters + Shadow DOM UI (`@pact-toolbox/wallet*`), declarative React hooks (`@pact-toolbox/react`), Vitest & Rstest plugins (`@pact-toolbox/vitest`, `@pact-toolbox/rstest`), and Vite / Rsbuild / Rspack / webpack / Next.js integration (`@pact-toolbox/unplugin`) with automated production secret scanning.
- **Full Chainweb + Revolution EVM Infrastructure:** Native `kda-chainweb-node` (RocksDB storage, P2P TLS cut sync, mempool, SPV proofs, service & P2P REST APIs, and Revolution EVM chains backed by embedded stock `reth v2.11.0` or external Engine API), CPU/GPU/Stratum `kda-chainweb-miner`, and SQLite GraphQL + `chainweb-data` REST `kda-chainweb-indexer`.
- **Zero-Install Browser Playground & Explorer:** WebAssembly-powered browser IDE (`playground/`) with live Pact LSP, multi-chain simulation, ZK proving, isolated EVM simulator, and local block explorer (`explorer/`).

## 60-Second Quickstart

```bash
# 1. Build the `pact` CLI from source (Rust 1.97.0+, edition 2024)
cargo install --path crates/kda-pact-cli

# 2. Scaffold a full-stack dApp + contracts project (or use `npx create-pact-toolbox-app my-app`)
pact new my-app --app --template todo --framework react --bundler vite --test vitest
cd my-app

# 3. Run .repl contract tests and JS integration tests on an isolated local fork
pact test

# 4. Run formal verification (@model properties via SMT)
pact verify pact/todos.pact

# 5. Start the live dev loop (local multi-chain network, hot redeploy, codegen, explorer)
pact dev

# 6. Optional: spin up a local Chainweb + Revolution EVM devnet
pact devnet start --evm
```

## 7 Full-Stack Starters

Every starter scaffolds Pact 5 contracts, `.repl` unit tests, typed TypeScript bindings, JS integration tests (Vitest or Rstest), and a complete frontend shell (`react` + `vite` / `rsbuild`, `next`, or `vanilla` + `vite`):

| Template | Title | What It Demonstrates | Default Name |
|---|---|---|---|
| `todo` | **Todo List** | Per-account on-chain todo list with capability-scoped writes, filters, and events | `todos` |
| `token` | **Fungible Token (KIP-5)** | `fungible-v2` & `fungible-xchain-v1` token with mint, burn, transfer, and cross-chain SPV | `token` |
| `nft` | **Marmalade v2 NFTs** | NFT studio & fixed-price marketplace powered by the real Marmalade v2 package | `nft_studio` |
| `escrow` | **Defpact Escrow** | Two-step Pact `defpact` KDA escrow with buyer release and time-locked rollback refund | `escrow` |
| `crowdfund` | **Crowdfunding Vault** | Time-locked crowdfunding vault with KDA pledges, goal claim, and expired backer refunds | `crowdfund` |
| `multisig` | **Multisig Treasury** | M-of-N DAO treasury with owner proposals, approvals, revocations, and KDA execution | `treasury` |
| `amm` | **Constant-Product AMM** | Constant-product `x*y=k` DEX pool pairing KDA and a demo token with 0.3% fees and LP shares | `dex_pool` |

Scaffold any starter via the Rust CLI or `create-pact-toolbox-app`:

```bash
pact new my-dex --app --template amm --framework react --bundler rsbuild --test rstest
# or via npm / bun:
npx create-pact-toolbox-app my-dex --template amm --framework react --bundler vite --test vitest
```

## Performance Benchmarks

Profile-guided optimized (`just pgo`) `kadena-rs` vs. the Haskell reference binary (`pact 5.4.1`) on Apple M5 Max (`kda-pact-bench`, against clean first-round reference figures per [`docs/performance.md`](./docs/performance.md)):

| Workload | `kadena-rs` (PGO) | Pact 5.4.1 (Haskell) | Speedup |
|---|---:|---:|---:|
| `coin-transfer` | **58.2 µs** | 447.4 µs | **7.7×** |
| `coin-balance` | **23.6 µs** | 384.8 µs | **16.3×** |
| `marmalade-mint` | **68.1 µs** | 1,610.6 µs | **23.7×** |
| `marmalade-transfer` | **75.4 µs** | 1,660.5 µs | **22.0×** |
| `deploy-coin` | **352.3 µs** | 2,946.4 µs | **8.4×** |

See [`docs/performance.md`](./docs/performance.md) for methodology, gas-table runs, and server benchmarks.

## TypeScript, React, Wallet & Bundler Packages

18 npm packages across 16 directories under `packages/` (plus 3 Pact source packages — `kip`, `util`, and `faucet` — documented in [`packages/README.md`](./packages/README.md)):

| Directory | npm Package(s) | Purpose |
|---|---|---|
| [`packages/runtime`](./packages/runtime/README.md) | `@pact-toolbox/wasm`, `@pact-toolbox/node` | Pact command builder, signing, account flows & Chainweb client (297 KB / `297,356` B gzipped WASM with SIMD128, under the 307,200 B budget, for browsers/workers/Deno; native NAPI addon for Node/Bun with SLH-DSA signing) |
| [`packages/toolchain`](./packages/toolchain/README.md) | `@pact-toolbox/toolchain`, `@pact-toolbox/toolchain-wasm` | Programmatic Pact compiler, type checker, REPL, LSP, formatter, codegen, in-process network, test host & bundled `pact` CLI |
| [`packages/react`](./packages/react/README.md) | `@pact-toolbox/react` | Declarative `<PactProvider>`, hooks (`useAccount`, `useBalance`, `useLocalRead`, `useSendTransaction`, `useCrossChainTransfer`), and `<ConnectButton>` / `<ConnectModal>` |
| [`packages/wallet`](./packages/wallet/README.md) | `@pact-toolbox/wallet` | Wallet-agnostic Kadena signing interface, `WalletRegistry`, EIP-6963-style provider discovery, `keypairWallet`, and Rust signature verification |
| [`packages/wallet-ecko`](./packages/wallet-ecko/README.md) | `@pact-toolbox/wallet-ecko` | eckoWALLET browser extension adapter (`window.kadena`, KIP-15 quicksign) |
| [`packages/wallet-chainweaver`](./packages/wallet-chainweaver/README.md) | `@pact-toolbox/wallet-chainweaver` | Chainweaver desktop local signing server adapter (`127.0.0.1:9467/v1/quicksign`) |
| [`packages/wallet-walletconnect`](./packages/wallet-walletconnect/README.md) | `@pact-toolbox/wallet-walletconnect` | WalletConnect v2 Kadena adapter (`kadena_quicksign_v1`, KIP-38 `kadena_getAccounts_v2`) |
| [`packages/wallet-magic`](./packages/wallet-magic/README.md) | `@pact-toolbox/wallet-magic` | Magic + SpireKey Kadena wallet adapter (`magic-sdk` & `@magic-ext/kadena`) |
| [`packages/wallet-dev`](./packages/wallet-dev/README.md) | `@pact-toolbox/wallet-dev` | `@pact-toolbox/wallet` adapter and `window.kadena` provider wrapper around `@pact-toolbox/dev-wallet` |
| [`packages/dev-wallet`](./packages/dev-wallet/README.md) | `@pact-toolbox/dev-wallet` | Standalone zero-compiler development wallet: Rust keystore records in IndexedDB, Web Worker Argon2id unlock, and Rust-enforced network gate |
| [`packages/wallet-ui`](./packages/wallet-ui/README.md) | `@pact-toolbox/wallet-ui` | Shadow DOM isolated connect dialog, wallet button, account menu, 6 theme presets, custom elements, and `./dev` development wallet panel |
| [`packages/unplugin`](./packages/unplugin/README.md) | `@pact-toolbox/unplugin` | Bundler plugins for Vite, Rsbuild, Rspack, webpack & Next.js: `pact dev` lifecycle, `virtual:pact-toolbox/network`, dev-wallet injection, and production secret scanning |
| [`packages/test`](./packages/test/README.md) | `@pact-toolbox/test` | Runner-agnostic contract & dApp test core: per-worker forks, snapshots, time travel, fixtures, and Pact result matchers |
| [`packages/vitest`](./packages/vitest/README.md) | `@pact-toolbox/vitest` | Vitest plugin, isolated worker fixtures, watch-mode contract redeploy, and `toSucceed` / `toFail` / `toEmit` matchers |
| [`packages/rstest`](./packages/rstest/README.md) | `@pact-toolbox/rstest` | Rstest config preset (`withPactToolbox`), isolated worker fixtures, virtual module aliasing, and Pact matchers |
| [`packages/create-pact-toolbox-app`](./packages/create-pact-toolbox-app/README.md) | `create-pact-toolbox-app` | Interactive project scaffolder (`npx create-pact-toolbox-app <name>`) delegating directly to `pact new` |

## Rust Workspace Architecture

The Cargo workspace contains **54 crates** (Rust edition 2024, MSRV `1.97.0`, `#![deny(unsafe_code)]`, `#![deny(clippy::float_arithmetic)]`) and builds **5 binaries**:

### Binaries

| Binary | Crate | Description |
|---|---|---|
| `pact` | `kda-pact-cli` | Pact 5 CLI: REPL, `new`, `test`, `dev`, `deploy`, `verify`, `check`, `fmt`, `codegen`, `lsp`, `build`, `zk`, `devnet`, `account`, `key`, `add`, `remove`, `update`, `vendor` |
| `pactup` | `kda-pactup` | Toolchain installer and version manager for `pact` and Chainweb binaries |
| `kda-chainweb-node` | `kda-chainweb-node` | Full Chainweb consensus + execution node (Pact 5 chains and optional Revolution EVM chains with embedded `reth`) |
| `kda-chainweb-miner` | `kda-chainweb-miner` | Proof-of-work mining client with CPU, GPU (WGSL), Stratum, and test workers |
| `kda-chainweb-indexer` | `kda-chainweb-indexer` | Canonical chain SQLite indexer serving the Kadena GraphQL API and `chainweb-data` REST endpoints |

### Workspace Crates (54)

| Layer | Crates |
|---|---|
| **Pact 5 Language, VM & Verification (13)** | `kda-pact-syntax`, `kda-pact-num`, `kda-pact-crypto`, `kda-pact-value`, `kda-pact-ir`, `kda-pact-db`, `kda-pact-db-sqlite`, `kda-pact-vm`, `kda-pact-typecheck`, `kda-pact-verify`, `kda-pact-fmt`, `kda-pact-lsp`, `kda-pact-repl` |
| **Multi-Target ZK & Midnight (5)** | `kda-pact-target`, `kda-pact-zk-ir`, `kda-pact-zk-kadena`, `kda-pact-target-midnight`, `kda-pact-repl-targets` |
| **Developer Platform, CLI & QA (11)** | `kda-pact-cli`, `kda-pactup`, `kda-pact-api`, `kda-pact-server`, `kda-pact-network`, `kda-pact-project`, `kda-pact-packages`, `kda-pact-accounts`, `kda-pact-codegen`, `kda-pact-bench`, `kda-pact-conformance` |
| **JS, NAPI & WebAssembly Bindings (8)** | `kda-pact-bindings`, `kda-pact-runtime-node`, `kda-pact-runtime-wasm`, `kda-pact-toolchain-node`, `kda-pact-toolchain-wasm`, `kda-pact-dev-wallet-wasm`, `kda-pact-zk-wasm`, `kda-pact-evm-wasm` |
| **Chainweb, Revolution EVM, Miner & Indexer (17)** | `kda-chainweb-version`, `kda-chainweb-payload`, `kda-chainweb-header`, `kda-chainweb-genesis`, `kda-chainweb-fixtures`, `kda-chainweb-spv`, `kda-chainweb-provider`, `kda-chainweb-evm`, `kda-chainweb-reth`, `kda-chainweb-pact`, `kda-chainweb-sync`, `kda-chainweb-mempool`, `kda-chainweb-store`, `kda-chainweb-rest`, `kda-chainweb-node`, `kda-chainweb-miner`, `kda-chainweb-indexer` |

Read [`docs/architecture.md`](./docs/architecture.md) for the full compiler pipeline, consensus invariants, and Chainweb payload provider design.

## Documentation Site & Development Gates

### Documentation Site (`site/`)

The Rspress developer documentation site lives in [`site/`](./site/) and auto-generates the full Pact 5 Builtins Reference directly from `kda-pact-repl`, alongside **End-to-End Tutorials** (`site/docs/tutorials/`), a **Production Operator Runbook** (`site/docs/chainweb/operators.md`), and full CLI, SDK, and Chainweb guides:

```bash
just docs-dev        # Start local documentation dev server
just docs-build      # Production static build (site/doc_build)
just docs-bundle     # Production docs + Browser Playground co-deployed at /playground/
just docs-check      # Generate builtins reference, typecheck, validate links/anchors, and build
```

### Verification Gates

All repository workflows are defined in [`justfile`](./justfile):

| Command | Purpose |
|---|---|
| `just ready` | Primary CI gate: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace` |
| `just conformance` | Differential lexer, parser, corpus, and numeric fuzzing against reference `pact 5.4.1` |
| `just runtime-check` | Builds `@pact-toolbox/wasm` & `@pact-toolbox/node`, enforces the 307,200-byte gzip WASM budget, verifies zero toolchain dependencies, and runs contract tests |
| `just toolchain-check` | Builds `@pact-toolbox/toolchain` & `@pact-toolbox/toolchain-wasm` and runs the shared contract suite against both |
| `just wallets-check` | Builds and tests `@pact-toolbox/dev-wallet` (verifying zero compiler crates), `@pact-toolbox/wallet*`, `@pact-toolbox/wallet-ui`, and `@pact-toolbox/react` |
| `just test-packages-check` | Builds and tests `@pact-toolbox/test`, `@pact-toolbox/vitest`, and `@pact-toolbox/rstest` |
| `just unplugin-check` | Builds and tests `@pact-toolbox/unplugin` (Vite, Rsbuild, Rspack, webpack, Next.js) and `create-pact-toolbox-app` |
| `just secrets-check` | Verifies no development secret key bytes or hex leak into built outputs |
| `just templates-check` | Scaffolds every app template with `pact new`, builds each for production with its bundler, and scans outputs for dev secrets |
| `just wasm-check` | Compiles, lints, and runs `wasm-pack test --node` for all `wasm32` toolchain, dev-wallet, ZK, and EVM crates |
| `just deps-check` | Enforces dependency resolution and `cargo-deny` bans (`deny.toml`) |
| `just pgo` | Builds a profile-guided optimized `pact` binary and benchmark runner |

## Contributing & License

- **Architecture & Conventions:** Read [`AGENTS.md`](./AGENTS.md) and [`docs/architecture.md`](./docs/architecture.md) before opening a change.
- **License:** Licensed under the **BSD-3-Clause** License across all Rust crates and npm packages (see [`Cargo.toml`](./Cargo.toml)).
