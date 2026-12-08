---
title: "Architecture & Benchmarks"
description: "Inside the 54-crate Rust workspace, 5 shipping binaries, compiler and compiled-tree VM pipeline, consensus determinism guarantees, differential conformance fuzzing, and verified Apple M5 Max PGO benchmarks against Pact 5.4.1."
---

# Architecture & Benchmarks

PactBox is a clean-room Rust reimplementation of Pact 5, its developer toolchain, TypeScript/WebAssembly SDKs, multi-target ZK/Midnight compilers, and the full Chainweb + Chainweb Revolution EVM infrastructure.

Its core design principle is **observable consensus parity, never structural porting**: every on-chain transaction result, gas charge, event, database write, module hash, SPV proof, and error message matches Haskell Pact 5.4.1 and `chainweb-node` 3.2.1 byte-for-byte, while every internal data structure and pass is engineered for Rust performance and ergonomics.

## Compiler, VM & Infrastructure Pipeline

```mermaid
flowchart TB
  subgraph Frontend["Front End & Static Analysis (No I/O · WASM-Ready)"]
    Src["Pact Source Text"] --> Lex["pactbox-syntax<br/>Byte Lexer &amp; Lossless Preorder CST"]
    Lex --> IR["pactbox-ir<br/>Arena HIR · Interned Symbols · Module Hash"]
    IR --> TC["pactbox-typecheck<br/>Sound Row/Object Checker"]
    IR --> Verify["pactbox-verify<br/>Symbolic SMT (z3 / cvc5) + VM Replay"]
    IR --> Target["pactbox-target<br/>kadena-zk (Groth16) &amp; Midnight MoonIr"]
  end

  subgraph Runtime["Execution Engine (Deterministic · Zero Floats on Consensus)"]
    IR --> VM["pactbox-vm<br/>Compiled Node-Tree Evaluator · Frame Slots · Gas Meter"]
    VM <--> DB["pactbox-db / pactbox-db-sqlite / RocksDB chain-&lt;id&gt;/"]
    VM <--> Crypto["pactbox-crypto &amp; pactbox-num<br/>Ed25519 · SLH-DSA · BN254 · 53-bit Exact Float"]
  end

  subgraph Delivery["Tooling, SDKs & Chainweb Infrastructure"]
    VM --> CLI["pact CLI · pact lsp · pact devnet"]
    VM --> Bindings["pactbox-bindings -> Node N-API &amp; Browser WASM"]
    VM --> Node["pactbox-chainweb-node (RocksDB · P2P · Embedded reth · Indexer)"]
    Node <--> Miner["pactbox-chainweb-miner (CPU · WGSL GPU · Stratum)"]
    Node --> Indexer["pactbox-chainweb-indexer (SQLite WAL + FTS5 · GraphQL · REST)"]
  end
```

## Key Engineering Guarantees

- **Zero consensus non-determinism**: Workspace lints deny `unsafe_code`, `float_arithmetic`, `todo`, and `dbg_macro`; consensus paths never iterate `HashMap`, never use platform-sized integers, and never rely on host libm floats.
- **Exact MPFR-equivalent math in pure Rust**: `pactbox-num`'s `float` module reproduces Haskell's 53-bit MPFR transcendental arithmetic (`^`, `log`, `ln`, `exp`, `sqrt`) using pure integer interval arithmetic with Ziv's strategy—verified against **110,166** recorded Pact 5.4.1 results and **2,000,000** random MPFR test cases.
- **Lossless single-allocation syntax tree**: `pactbox-syntax` stores tokens in two flat arrays (`kinds`, `starts`) and syntax nodes in one preorder `Vec` with `Copy` typed views; the same error-tolerant parser serves `pactbox-chainweb-node` (first error matches happy LALR expected-token sets) and `pact lsp` (full recovery diagnostics).
- **Compiled node-tree VM**: `pactbox-vm` compiles IR definitions once into resolved arenas with frame-slot local indexing, direct saturated native calls, shared copy-on-write merged definition maps, and decoded-module caching.
- **WebAssembly SIMD128 & strict bundle budget**: Every `wasm32` build compiles with `simd128` (`[profile.wasm]` with `opt-level = "z"`, fat LTO, `wasm-opt -Oz`). `@pactbox/wasm` verifies SLH-DSA signatures while omitting SLH-DSA signing (`slh-dsa-signing` off) and isolating EVM simulation into `pactbox-evm-wasm`, keeping the runtime at **297,356 bytes gzipped** (strict budget: **307,200 bytes**).

## Complete 54-Crate Workspace Map

Every concern has one owner across the 54 workspace crates defined in `Cargo.toml`:

### 1. Core Pact Language & Execution (10 Crates)

| Crate | Responsibility |
| --- | --- |
| `pactbox-syntax` | Byte lexer, error-tolerant recursive-descent parser, lossless syntax tree, GHC `Data.Char` predicates, extended-syntax detection. |
| `pactbox-num` | `Integer` (`i64` fast path + bigint), `Decimal` (`Data.Decimal` scale/rounding), exact 53-bit MPFR-matching `float` module. |
| `pactbox-crypto` | Blake2b-256, Blake2s-256 (midstate + multi-lane), SHA-512/256, HMAC-SHA256, Base16/64/64url, Ed25519, WebAuthn, hardware-accelerated SLH-DSA, Keccak, Poseidon, BN254 pairing. |
| `pactbox-value` | `PactValue`, names, guards, types, equality/ordering, Haskell/REPL rendering, aeson-compatible JSON, time, principals, CBOR storage codec. |
| `pactbox-ir` | Arena HIR, lowering, name resolution, canonical module hash, CBOR + legacy Pact 4 stored-module codecs, call graph, `@model` directive extraction. |
| `pactbox-db` | `PactDb` storage trait, in-memory backend, stored-record codecs, tx-log hashing. |
| `pactbox-db-sqlite` | SQLite storage backend with reference schema plus `(rowkey, txid)` read index and decoded-module cache. |
| `pactbox-vm` | Compiled node-tree evaluator, natives, metered gas tables, capabilities, defpacts, runtime errors, coverage tracking. |
| `pactbox-typecheck` | Sound static type checker with object/row types and `ModuleInterface` public-surface model. |
| `pactbox-verify` | Formal verification: symbolic IR evaluation to SMT-LIB2 (`z3` / `cvc5`), VM counterexample replay, and finite-field Picus SMT uniqueness auditor (`ff_audit`). |

### 2. Developer Tooling, APIs & Multi-Target ZK (15 Crates)

| Crate | Responsibility |
| --- | --- |
| `pactbox-api` | Commands, request YAML, HTTP API bodies, command results, quicksign codecs, `KeyRecord`, `SigningKey` (Ed25519 + gated `slh-dsa-signing`), descriptors. |
| `pactbox-server` | Single-threaded HTTP server for Pact API (`/send`, `/local`, `/poll`, `/listen`) and local Chainweb devnet serving. |
| `pactbox-repl` | REPL engine, 31 standard + 23 extension REPL natives, parallel test runner, static checker, LCOV coverage, embedded 199-page builtin docs. |
| `pactbox-repl-targets` | Pluggable REPL execution runtimes for multi-target (`kadena-zk`, `midnight`, `zk-circuit`) sessions. |
| `pactbox-fmt` | Opinionated Pact `.pact` and `.repl` code formatter over the lossless CST. |
| `pactbox-lsp` | Language Server Protocol engine (`lsp-server` over stdio and inline `Session` for WASM Playground). |
| `pactbox-codegen` | TypeScript client descriptor generator driven from `ModuleInterface`. |
| `pactbox-packages` | Package resolver, namespace binding rewrites, `pact.lock`, Git/chain/path fetching, and `vendor/`. |
| `pactbox-project` | `pact.toml` manifest parser/validator, `pact new` scaffolding, `pact dev`, deploy planner/engine/journal, encrypted keystore, OS keychain. |
| `pactbox-accounts` | Resumable account workflows: balance queries, creation, single- and cross-chain SPV transfers, funding. |
| `pactbox-network` | In-process multi-chain Chainweb simulator powering `pact repl --chains`, `pact server --chains`, and `pact devnet`. |
| `pactbox-target` | Multi-target profiles, `TargetBackend` trait, privacy/taint checker (`check_target`), virtual `zk` stdlib, Kadena L1 emitter. |
| `pactbox-target-midnight` | Midnight `MoonIr` compiler and ZKIR v3.2 transcript backend. |
| `pactbox-zk-ir` | Circuit IR, R1CS constraint system lowering, and ACIR JSON export. |
| `pactbox-zk-kadena` | BN254 Groth16 setup/proving/verification, hardened pure-Pact verifier generator, and compositional Picus SMT uniqueness audit bridge (`audit`). |

### 3. JavaScript Bindings, WASM & Node Adapters (8 Crates)

| Crate | Responsibility |
| --- | --- |
| `pactbox-bindings` | Single source of truth for JS runtime & toolchain APIs (`toolchain` feature) and generated `.d.ts` definitions. |
| `pactbox-runtime-node` | Zero-logic Node/Bun N-API runtime adapter (`@pactbox/node`). |
| `pactbox-runtime-wasm` | Zero-logic browser WASM runtime adapter (`@pactbox/wasm`, `< 307,200` bytes gzipped). |
| `pactbox-toolchain-node` | Zero-logic Node/Bun N-API toolchain adapter (`@pactbox/toolchain`). |
| `pactbox-toolchain-wasm` | Zero-logic browser WASM toolchain adapter (`@pactbox/toolchain-wasm`). |
| `pactbox-dev-wallet-wasm` | Zero-compiler browser WASM dev wallet with Ed25519 + SLH-DSA signing (`@pactbox/dev-wallet`). |
| `pactbox-zk-wasm` | Browser WebAssembly BN254 Groth16 proving/verification module. |
| `pactbox-evm-wasm` | Isolated lazy-loaded browser WASM Revolution EVM simulator (`EvmSimulator`) keeping `evm2`/`alloy` out of Pact bundles. |

### 4. Chainweb Consensus, Execution & Infrastructure (17 Crates)

| Crate | Responsibility |
| --- | --- |
| `pactbox-chainweb-version` | All 7 networks, chain graphs (`singleton`..`twenty`, `d4k4`), fork tables, upgrade schedules, Haskell `HashMap` ordering. |
| `pactbox-chainweb-payload` | Chainweb SHA-512/256 Merkle trees, tags, and block payload codecs. |
| `pactbox-chainweb-header` | Block headers, binary/JSON codecs, genesis headers, validation, difficulty adjustment, cuts, mining work format. |
| `pactbox-chainweb-genesis` | Recorded genesis payloads, upgrade transactions, and circulating-supply allocation release schedules. |
| `pactbox-chainweb-spv` | Cross-chain SPV output proof generation and verification. |
| `pactbox-chainweb-provider` | Consensus-to-execution payload provider seam (`ForkInfo`, `ConsensusState`, `NewPayload`) and Minimal provider. |
| `pactbox-chainweb-evm` | Revolution EVM provider, 21-field Prague header/RLP/Merkle/SPV codecs, chain specs, HTTP+JWT `HttpEngineClient`, and pure-Rust `sim` (`evm2`) + JSON-RPC 2.0. |
| `pactbox-chainweb-reth` | Embedded stock `reth v2.11.0` execution engine with Kadena `0x420` precompile (optional `evm` feature on node). |
| `pactbox-chainweb-pact` | Chainweb Pact service: `applyCmd`, coinbase, genesis, fork-guarded flags, miner rewards, `Executor`, mempool pre-validation, `MiningSchedule`. |
| `pactbox-chainweb-sync` | Block sources, node REST client (`Call` state machine), peer database, TLS with peer-id pinning, request pacing. |
| `pactbox-chainweb-mempool` | Per-chain pending transactions, badlist, block filling, reorgs, and P2P mempool sync protocol. |
| `pactbox-chainweb-store` | Unified RocksDB `blocks/` (13 CFs) and `chain-<id>/` (3 CFs), Haskell SQLite snapshot import, compaction, hardlink `Checkpoint` backups. |
| `pactbox-chainweb-rest` | Chainweb Service and P2P HTTP APIs over `Backend` trait, content negotiation, CORS, access logging. |
| `pactbox-chainweb-node` | Full validating Chainweb node: cut follower, parallel chain execution, mining coordinator, shadow verifier, metrics, binary. |
| `pactbox-chainweb-miner` | Mining client with all 8 workers (SIMD CPU, `wgpu`/WGSL GPU, `cpu+gpu`, Stratum, external, simulation, constant-delay, on-demand). |
| `pactbox-chainweb-indexer` | SQLite WAL + FTS5 canonical chain indexer serving Kadena GraphQL, opt-in `chainweb-data` REST, circulating supply, and metrics. |
| `pactbox-chainweb-fixtures` | Dev-only recorded real-node fixtures for deterministic Chainweb replay tests. |

### 5. Binaries, Benchmarking & Conformance (4 Crates)

| Crate | Responsibility |
| --- | --- |
| `pactbox-cli` | The `pact` CLI binary (30 subcommands). |
| `pactbox-up` | The `pactup` release & version manager binary (13 subcommands). |
| `pactbox-bench` | Criterion and end-to-end HTTP/in-process/REPL benchmark harness against Haskell Pact 5.4.1. |
| `pactbox-conformance` | Differential fuzzers and official `pact-tests` conformance runner against the reference `pact` 5.4.1 binary. |

### The 5 Shipping Binaries

1. `pact` (`pactbox-cli`) — All-in-one Pact 5 developer CLI, REPL, test runner, formal verifier, ZK toolkit, LSP, and local devnet manager.
2. `pactup` (`pactbox-up`) — Version manager for `pact`, `chainweb-node`, and `pactbox-chainweb-miner`.
3. `pactbox-chainweb-node` (`pactbox-chainweb-node`) — Validating Chainweb & Revolution EVM node.
4. `pactbox-chainweb-miner` (`pactbox-chainweb-miner`) — Multi-backend Proof-of-Work mining client.
5. `pactbox-chainweb-indexer` (`pactbox-chainweb-indexer`) — Standalone SQLite GraphQL & REST indexer.

*(Plus two internal verification binaries: `pactbox-bench` and `pactbox-conformance`.)*

---

## Differential Conformance & Fuzzing

`pactbox-conformance` tests PactBox directly against the reference Haskell `pact` 5.4.1 binary (`just conformance`):

- **`lex-fuzz`**: Character soup aimed at lexer edge cases and GHC `Data.Char` low-byte class boundaries.
- **`parse-fuzz`**: Random grammar derivations with token-level mutations verifying exact LALR expected-token failure messages.
- **`corpus`**: Parses and checks every module ever deployed to Kadena mainnet (**17,125** files from `pact-corpus`).
- **`num-fuzz`**: Differential integer and decimal arithmetic fuzzing (**20,000+** cases, zero mismatches).
- **Official `pact-tests`**: All **62 / 62** top-level scripts (**1,387** expectations) on both in-memory and SQLite backends, gas goldens, static-error goldens, continuation tests, legacy Pact 4 chain 9 DB regression, and **100,083** recorded transcendental results.
- **Live node shadowing**: `pactbox-chainweb-node shadow` continuously verifies live blocks, `/poll` outputs, and `/local` responses against a running Haskell `chainweb-node` 3.2.1 instance.

---

## Verified Benchmarks (Apple M5 Max vs Pact 5.4.1)

Measured via `pactbox-bench` on an **Apple M5 Max** (18 cores, 48 GiB RAM, macOS, `rustc 1.100.0`) against the arm64 Haskell **Pact 5.4.1** binary. `just pgo` builds with `--profile production` (fat LTO, `codegen-units = 1`), `mimalloc`, and profile-guided optimization trained on the benchmark workloads.

### HTTP Server Path (p50 Latency in µs & Throughput)

Both servers decode JSON, verify Ed25519 signatures, parse, execute through the chain evaluator over in-memory SQLite, record history, and encode command results over the exact same HTTP/1.1 keep-alive client.

| Workload | PactBox PGO (µs) | PactBox Release (µs) | Pact 5.4.1 Clean Ref (µs) | Speedup (vs Clean Ref) | PactBox In-Process PGO (µs) | PactBox Batched (ops/s) | Pact 5.4.1 Batched (ops/s) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `unit` (`/local` fixed cost) | `23.8` | `27.7` | `42.2` | **1.8×** | `2.3` | — | — |
| `coin-transfer` | `58.2` | `66.8` | `447.4` | **7.7×** | `32.2` | **29,224** | `2,670` |
| `coin-balance` | `23.6` | `29.7` | `384.8` | **16.3×** | `3.7` | — | — |
| `deploy-coin` | `352.3` | `437.1` | `2,946.4` | **8.4×** | `315.0` | — | — |
| `marmalade-mint` | `68.1` | `77.7` | `1,610.6` | **23.7×** | `40.5` | **23,575** | `579` |
| `marmalade-transfer` | `75.4` | `86.9` | `1,660.5` | **22.0×** | `47.0` | **20,698** | `552` |
| `deploy-corpus` (mean) | `192.6` | `216.5` | `900.9` | **4.7×** | `109.7` | — | — |
| `defpact` (3 commands) | `90.7` | `98.8` | `365.3` | **4.0×** | `14.0` | — | — |
| `keyset` (5-of-5 Ed25519) | `113.2` | `127.3` | `179.1` | **1.6×** | `89.3` | — | — |
| `loop-list` (10,000 items) | `849.5` | `1,376.2` | `6,138.5` | **7.2×** | `843.6` | — | — |
| `loop-string` (2,000 ops) | `370.4` | `609.7` | `3,013.4` | **8.1×** | `348.4` | — | — |
| `loop-decimal` (5,000 ops) | `3,141.3` | `3,950.7` | `115,693.4` | **36.8×** | `3,053.5` | — | — |
| `loop-object` (5,000 ops) | `601.2` | `868.9` | `3,442.5` | **5.7×** | `523.2` | — | — |
| `loop-defun` (5,000 calls) | `656.2` | `998.5` | `4,316.9` | **6.6×** | `577.0` | — | — |

*Latency speedups compare PactBox PGO against the clean first-round Pact 5.4.1 reference baseline (`unit` 42.2 µs), avoiding inflation from the noisier third-round host rerun (`unit` 83.3 µs). Batched `/send` throughput columns reflect the third-round 100-command batch run (`docs/performance.md`).*

:::info Batch Throughput & Memory Footprint
- **Batched `/send` (100 commands/request)**: **11× to 41×** higher committed transactions/second (`29,224 ops/s` for `coin-transfer`, `23,575 ops/s` for `marmalade-mint`, `20,698 ops/s` for `marmalade-transfer`).
- **REPL startup & RSS**: `pact` boots and executes the full 28-transaction Marmalade v2 setup in **12 ms** (vs **129–142 ms** for Haskell Pact 5.4.1), with peak resident memory of **6–32 MiB** (vs **73–339 MiB**).
- **Front-end throughput**: Parses all **17,125** mainnet corpus files (**203 MiB**) in **820 ms** (**247 MiB/s**, **20,900 files/s**); parses, lowers, and type-checks the **291** latest chain-0 modules in **36.8 ms** (**7,900 modules/s**).
:::

### Post-Quantum SLH-DSA Benchmarks (`pactbox-crypto`)

Hardware-accelerated SHA-2 (`SHA256H` / `SHA512H` on aarch64, SHA-NI on x86, 4-lane interleaved compressions, seeded `PK.seed` state, and multi-threaded `std::thread::scope` tree construction) measured on Apple M5 Max:

| Parameter Set | Keygen (1-thread / All-core) | Sign (1-thread / All-core) | Verify (Native) | WASM `simd128` Sign / Verify |
| --- | ---: | ---: | ---: | ---: |
| `SLH-DSA-SHA2-128s` | `5.95 ms` / `0.60 ms` | `45.2 ms` / `3.15 ms` | `49 µs` | `247 ms` / `0.42 ms` |
| `SLH-DSA-SHA2-192s` | `8.82 ms` / `0.82 ms` | `95.4 ms` / `9.18 ms` | `95 µs` | `458 ms` / `0.41 ms` |
| `SLH-DSA-SHA2-256s` | `5.99 ms` / `0.64 ms` | `90.7 ms` / `6.81 ms` | `125 µs` | `421 ms` / `0.60 ms` |

## Related Guides

- [Chainweb Node & Operations](/chainweb/node) — RocksDB storage architecture and shadow mode.
- [Revolution EVM](/chainweb/revolution-evm) — Pluggable payload providers and embedded `reth v2.11.0`.
- [CLI Reference](/reference/cli) — All 30 `pact` and 13 `pactup` subcommands.
