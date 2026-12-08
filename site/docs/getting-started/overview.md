---
title: Overview
description: What PactBox is, the four pillars of the Rust-native Pact 5 and Chainweb developer platform, its history alongside Kadena and kda-community, and how to choose your starting path.
---

# Overview

**PactBox** is an independent, Rust-native reimplementation of **Pact 5**, **Chainweb**, and the developer platform around them. Every stage — from the lossless lexer and compiled Pact 5 evaluator to the multi-chain local devnet, TypeScript SDK, browser Playground, and full Chainweb node — is built from one shared Rust compiler and execution core.

Where traditional blockchain toolchains glue together separate binaries, ad-hoc JavaScript mocks, and hand-maintained ABI wrappers, **PactBox** treats the **Rust core as the single source of truth**. The same parser, type checker, VM, and scaffolding engine power:

- the native `pact` CLI and language server (`pact lsp`),
- the Node.js (`@pactbox/node`) and WebAssembly (`@pactbox/wasm`) runtimes,
- the in-browser Playground IDE, and
- the full `pactbox-chainweb-node` consensus and execution engine.

:::info Observable Equivalence, Rust Engineering
Consensus parity with the Haskell reference (`pact 5.4.1` and `chainweb-node 3.2.1`) is verified by differential conformance suites over transaction results, gas, events, database writes, module hashes, and error messages. Underneath, the pipeline follows a modern Rust compiler architecture — lossless flat syntax trees, arena-allocated HIR, a compiled node-tree VM, and zero floating-point or `HashMap`-order non-determinism on any consensus path. Measured against the reference server over HTTP, the profile-guided Rust server runs **7.7× to 24× faster** on contract transactions (`coin`, `marmalade`, module deploys) and starts REPL scripts in **4–12 ms** using **6–32 MiB** peak RSS.
:::

## The Four Pillars

```mermaid
flowchart TB
  Core["Shared Rust Core<br/>pactbox-syntax · pactbox-ir · pactbox-vm · pactbox-typecheck · pactbox-crypto"]

  subgraph P1["1. Pact 5 Toolchain"]
    CLI["pact CLI & pactup<br/>repl · test · check · fmt · verify · deploy · lsp"]
    MT["Multi-Target Compiler<br/>Kadena L1 · BN254 Groth16 ZK · Midnight"]
  end

  subgraph P2["2. TypeScript & Wallet SDKs"]
    RT["Runtimes & Codegen<br/>@pactbox/wasm · @pactbox/node · @pactbox/react"]
    WL["Wallets & Bundlers<br/>@pactbox/wallet-* · @pactbox/unplugin · Vitest & Rstest"]
  end

  subgraph P3["3. Zero-Drift Playground"]
    PG["Browser IDE (WASM)<br/>Shared starters · Live LSP · Dev Wallet · Multi-chain & EVM sim"]
  end

  subgraph P4["4. Chainweb & Revolution EVM"]
    CW["Chainweb Infrastructure<br/>pactbox-chainweb-node · pactbox-chainweb-miner · pactbox-chainweb-indexer"]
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
- **Thin Rust-backed runtimes**: `@pactbox/wasm` (under 300 KB gzipped with WebAssembly SIMD128) and `@pactbox/node` expose command building, hashing, verification, and Chainweb REST clients directly from the Rust crates.
- **React & wallets**: `@pactbox/react` provides `PactProvider`, `useLocalRead`, `useSendTransaction`, and `useAccount`, backed by modular wallet adapters (`wallet-ecko`, `wallet-chainweaver`, `wallet-walletconnect`, `wallet-magic`, `wallet-dev`) and a Shadow DOM widget (`@pactbox/wallet-ui`).
- **First-class bundlers & test runners**: `@pactbox/unplugin` integrates `pact dev` with Vite, Rsbuild, and Next.js, while `@pactbox/vitest` and `@pactbox/rstest` run integration tests against forked in-process Chainweb networks with instant snapshots and time travel.

### 3. Zero-Drift Browser Playground

The browser Playground compiles the same Rust compiler, LSP, VM, scaffolding templates, and Dev Wallet to WebAssembly (`@pactbox/toolchain-wasm`, `@pactbox/dev-wallet`, and lazy-loaded ZK and EVM WASM modules). Every one of the **7 starter templates** lives once in `templates/starters/` and compiles directly into both `pact new` and the Playground — so an app you prototype in the browser exports to disk with zero drift.

### 4. Chainweb Node, Revolution EVM, Miner & Indexer

Beyond developer tooling, **PactBox** ships a full Rust Chainweb infrastructure stack:

- **`pactbox-chainweb-node`**: Syncs, validates, mines, and serves `mainnet01`, `testnet04`, `testnet06`, and `development` byte-identically to `chainweb-node 3.2.1`, with RocksDB storage and Haskell SQLite snapshot import.
- **Chainweb Revolution EVM**: Implements the payload-provider architecture for 98-chain Revolution networks (20 Pact chains, 5 EVM chains powered by embedded stock `reth v2.12.1` or an external Engine API client, plus a pure-Rust wasm-capable EVM simulator for `pact devnet start --evm`, and 73 Minimal chains).
- **`pactbox-chainweb-miner`**: Multi-threaded CPU, WGSL GPU, and Stratum mining client.
- **`pactbox-chainweb-indexer`**: SQLite canonical-chain indexer serving the Kadena GraphQL API (`/graphql`) and `chainweb-data` REST endpoints — embedded directly into `pact dev`, `pact devnet`, and `pactbox-chainweb-node`.

## History, Community & Independence

**PactBox** is an independent Rust reimplementation of Pact 5 and Chainweb built for developers, researchers, and node operators who rely on the protocol.

- **Honoring the original engineering**: Pact's capability-based security model, formal verification foundations, and Chainweb's braided multi-chain Proof-of-Work architecture were originally created and engineered by Kadena LLC. PactBox preserves strict observable compatibility with that work — verified continuously against `pact 5.4.1` and `chainweb-node 3.2.1` — while bringing a unified Rust engine, modern developer tooling, and multi-target ZK capabilities to the ecosystem.
- **Building alongside `kda-community`**: After the original `kadena-io` GitHub repositories were archived, open-source maintainers under [`kda-community`](https://github.com/kda-community) stepped up to steward the Kadena protocol, reference implementations, and community-operated networks (`mainnet01`, `testnet04`, `testnet06`). PactBox tracks upstream `kda-community` releases and protocol upgrades (`Chainweb33` post-quantum SLH-DSA, Revolution EVM) so builders have a fast, interoperable alternative client and SDK stack.

:::note Non-Affiliation & Trademark Notice
PactBox is an independent open-source project released under BSD-3-Clause. It is **not affiliated with, endorsed by, or sponsored by Kadena LLC**. **Kadena**, **Chainweb**, and **Pact** are trademarks of their respective owners and are used descriptively throughout this documentation to denote protocol and language compatibility.
:::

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
| Browse every Pact 5 builtin and PactBox REPL extension | [Pact 5 Builtins Reference](/reference/pact-builtins/) |
