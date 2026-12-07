---
title: Overview
description: What kadena-rs is, the four pillars of the Rust-native Pact 5 and Chainweb ecosystem, and how to choose your starting path.
---

# Overview

**kadena-rs** is a complete, Rust-native reimplementation of **Pact 5**, **Chainweb**, and the developer platform around them. Every stage — from the lossless lexer and compiled Pact 5 evaluator to the multi-chain local devnet, TypeScript SDK, browser Playground, and full Chainweb node — is built from one shared Rust compiler and execution core.

Where traditional blockchain toolchains glue together separate binaries, ad-hoc JavaScript mocks, and hand-maintained ABI wrappers, `kadena-rs` treats the **Rust core as the single source of truth**. The same parser, type checker, VM, and scaffolding engine power:

- the native `pact` CLI and language server (`pact lsp`),
- the Node.js (`@pact-toolbox/node`) and WebAssembly (`@pact-toolbox/wasm`) runtimes,
- the in-browser Playground IDE, and
- the full `kda-chainweb-node` consensus and execution engine.

:::info Observable Equivalence, Rust Engineering
Consensus parity with the Haskell reference (`pact 5.4.1` and `chainweb-node 3.2.1`) is verified by differential conformance suites over transaction results, gas, events, database writes, module hashes, and error messages. Underneath, the pipeline follows a modern Rust compiler architecture — lossless flat syntax trees, arena-allocated HIR, a compiled node-tree VM, and zero floating-point or `HashMap`-order non-determinism on any consensus path. Measured against the reference server over HTTP, the profile-guided Rust server runs **7.7× to 24× faster** on contract transactions (`coin`, `marmalade`, module deploys) and starts REPL scripts in **4–12 ms** using **6–32 MiB** peak RSS.
:::

## The Four Pillars

```mermaid
flowchart TB
  Core["Shared Rust Core<br/>kda-pact-syntax · kda-pact-ir · kda-pact-vm · kda-pact-typecheck · kda-pact-crypto"]

  subgraph P1["1. Pact 5 Toolchain"]
    CLI["pact CLI & pactup<br/>repl · test · check · fmt · verify · deploy · lsp"]
    MT["Multi-Target Compiler<br/>Kadena L1 · BN254 Groth16 ZK · Midnight"]
  end

  subgraph P2["2. TypeScript & Wallet SDKs"]
    RT["Runtimes & Codegen<br/>@pact-toolbox/wasm · @pact-toolbox/node · @pact-toolbox/react"]
    WL["Wallets & Bundlers<br/>@pact-toolbox/wallet-* · @pact-toolbox/unplugin · Vitest & Rstest"]
  end

  subgraph P3["3. Zero-Drift Playground"]
    PG["Browser IDE (WASM)<br/>Shared starters · Live LSP · Dev Wallet · Multi-chain & EVM sim"]
  end

  subgraph P4["4. Chainweb & Revolution EVM"]
    CW["Chainweb Infrastructure<br/>kda-chainweb-node · kda-chainweb-miner · kda-chainweb-indexer"]
    EVM["Revolution EVM (98 Chains)<br/>20 Pact · 5 EVM (reth / sim) · 73 Minimal"]
  end

  Core --> P1
  Core --> P2
  Core --> P3
  Core --> P4
```

### 1. Pact 5 Toolchain (`pact` & `pactup`)

A single static binary (`pact`) replaces a sprawling set of legacy scripts with an integrated smart-contract engineering workflow:

- **Compiler, static checker, and formatter**: `pact check` runs a sound type checker with full source spans (even across real mainnet modules like Marmalade v2), while `pact fmt` formats `.pact` and `.repl` files cleanly.
- **Parallel `.repl` & JS testing**: `pact test` discovers `.repl` suites, executes them in parallel with watch mode, LCOV coverage, gas reports, and JUnit/TAP/JSON output, and orchestrates Vitest or Rstest suites.
- **Formal verification**: `pact verify` symbolically encodes `@model` properties and schema invariants into SMT-LIB2 for Z3 or cvc5 and replays every counterexample in the real VM.
- **Project, package, and deployment engine**: `pact.toml`, `pact.lock`, `pact add`/`update`/`vendor`, deterministic deploy journals, offline multisig signing (`pact sign` / `pact combine-sigs`), and an encrypted keystore (`pact key`).
- **Multi-target ZK & Midnight**: Opt-in compilation from Pact to BN254 Groth16 circuits (`kadena-zk`, `zk-circuit`) and Midnight `MoonIr` (`midnight`).
- **Post-quantum ready**: Built-in FIPS 205 SLH-DSA (`SLH-DSA-SHA2-128s`, `-192s`, `-256s`) keygen, signing, and verification behind Chainweb's `Chainweb33` fork (`--post-quantum`).

### 2. TypeScript, React & Wallet SDKs

Everything a web or Node.js application needs to talk to Pact smart contracts without hand-writing S-expressions or duplicating cryptographic code:

- **Typed codegen**: `pact codegen` reads your project's `ModuleInterface` and emits fully typed TypeScript call builders, capability helpers, and event matchers.
- **Thin Rust-backed runtimes**: `@pact-toolbox/wasm` (under 300 KB gzipped with WebAssembly SIMD128) and `@pact-toolbox/node` expose command building, hashing, verification, and Chainweb REST clients directly from the Rust crates.
- **React & wallets**: `@pact-toolbox/react` provides `PactProvider`, `useLocalRead`, `useSendTransaction`, and `useAccount`, backed by modular wallet adapters (`wallet-ecko`, `wallet-chainweaver`, `wallet-walletconnect`, `wallet-magic`, `wallet-dev`) and a Shadow DOM widget (`@pact-toolbox/wallet-ui`).
- **First-class bundlers & test runners**: `@pact-toolbox/unplugin` integrates `pact dev` with Vite, Rsbuild, and Next.js, while `@pact-toolbox/vitest` and `@pact-toolbox/rstest` run integration tests against forked in-process Chainweb networks with instant snapshots and time travel.

### 3. Zero-Drift Browser Playground

The browser Playground compiles the same Rust compiler, LSP, VM, scaffolding templates, and Dev Wallet to WebAssembly (`@pact-toolbox/toolchain-wasm`, `@pact-toolbox/dev-wallet`, and lazy-loaded ZK and EVM WASM modules). Every one of the **7 starter templates** lives once in `templates/starters/` and compiles directly into both `pact new` and the Playground — so an app you prototype in the browser exports to disk with zero drift.

### 4. Chainweb Node, Revolution EVM, Miner & Indexer

Beyond developer tooling, `kadena-rs` ships a full Rust Chainweb infrastructure stack:

- **`kda-chainweb-node`**: Syncs, validates, mines, and serves `mainnet01`, `testnet04`, `testnet06`, and `development` byte-identically to `chainweb-node 3.2.1`, with RocksDB storage and Haskell SQLite snapshot import.
- **Chainweb Revolution EVM**: Implements the payload-provider architecture for 98-chain Revolution networks (20 Pact chains, 5 EVM chains powered by embedded stock `reth v2.11.0` or an external Engine API client, plus a pure-Rust wasm-capable EVM simulator for `pact devnet start --evm`, and 73 Minimal chains).
- **`kda-chainweb-miner`**: Multi-threaded CPU, WGSL GPU, and Stratum mining client.
- **`kda-chainweb-indexer`**: SQLite canonical-chain indexer serving the Kadena GraphQL API (`/graphql`) and `chainweb-data` REST endpoints — embedded directly into `pact dev`, `pact devnet`, and `kda-chainweb-node`.

## Choose Your Path

| Goal | Start Here |
| --- | --- |
| Install `pact`, `pactup`, editor LSP, and optional SMT solvers | [Installation & Editor Setup](/getting-started/installation) |
| Scaffold, test, run, and deploy your first full-stack Pact 5 dApp in 60 seconds | [60-Second Quickstart](/getting-started/quickstart) |
| Explore all 7 full-stack starter templates (`todo`, `token`, `nft`, `escrow`, `crowdfund`, `multisig`, `amm`) | [7 Full-Stack Starters](/getting-started/templates) |
| Learn Pact 5's capability model, guards, principals, and SLH-DSA post-quantum keys | [Language, Capabilities & Post-Quantum](/pact-guide/language-and-capabilities) |
| Build multi-step `defpact` workflows and cross-chain SPV transfers | [Defpacts & Cross-Chain SPV](/pact-guide/defpacts-and-crosschain) |
| Write fast `.repl` tests and Vitest / Rstest integration suites | [Testing Contracts (.repl & JS)](/pact-guide/testing) |
| Build a React or TypeScript dApp with typed codegen and wallets | [SDK Overview & Package Matrix](/sdk/overview) |
| Operate a Chainweb node, Revolution EVM devnet, miner, or GraphQL indexer | [Chainweb Node & Operations](/chainweb/node) |
| Browse every Pact 5 builtin and `kadena-rs` REPL extension | [Pact 5 Builtins Reference](/reference/pact-builtins/) |
