# Roadmap

Vision: a complete, faster, better-designed Rust replacement for the
Kadena stack, all in this repository. That means Pact 5 (compiler, VM,
REPL, type checker, formal verifier, LSP, formatter), a Chainweb node and
miner that can replace Haskell chainweb-node in production, and an
indexer. Around them sits the developer tooling: projects, packages,
deploys, accounts, codegen, the JS runtime and toolchain packages,
wallets, test and bundler integration, editors, a browser playground and
pactup. Observable parity with the Haskell reference is the bar; its
structure is not.

The single place to see what is done, what is in flight and what comes
next. Each area's design lives in its own plan in this directory; this
file points at them and records order and status.

Ground rules that apply to all of it are in `CLAUDE.md` (one
implementation per concern, no aliases or compatibility shims, design
before build, fix the cause, commit only on a green tree).

## Done

Pact 5, complete and proven against the reference:

- Lexer, parser, IR, VM, gas, storage (memory and SQLite), Pact 4
  stored-data reading; the reference's own suites, the 62 official
  pact-tests and gas goldens pass.
- REPL and test runner with per-test reporting (`b0482aa`), formatter,
  sound type checker with module references (`04c288e`), formal verifier
  with z3 and cvc5 (`67031e9`), LSP, HTTP server, `pact request`.
- 2.5 to 24 times faster than the reference (`docs/performance.md`);
  per-test selection (pact-5#137); multi-chain REPL and server
  (pact#1179) with one development mining schedule.
- Editors: VS Code and Zed extensions and a tree-sitter grammar driven by
  the LSP (`editors/`, plan in `lsp-editors-and-playground.md`); incremental
  LSP engine with early-cutoff caching, O(1) inverted indexes, semantic token
  deltas, Pact 5 semantics (`let` local type inference, `@model` navigation,
  transitive capabilities, `pact/gasReport`, `pact/runnables`,
  `pact/serverStatus`, `pact/syntaxTree`), overhauled VS Code Test Explorer
  with parallel runs/diffs/watch/gas profiling, Zed completion/symbol labels
  and query sync checks, and the browser playground switched to Monaco via
  `@barqjs/arc/monaco`. The whole toolchain builds for WebAssembly.
- Pact 4 execution was deliberately dropped: nodes bootstrap from a
  post-fork snapshot, as Haskell Pact 5 nodes can.

Chainweb node (Pact 5 only), plan in `chainweb.md`:

- Versions and forks (mainnet01, testnet04, testnet06, development),
  headers with consensus validation, payloads, SPV including `/spv2` and
  `/spv/eth`, the block executor, mempool, stores, snapshot import.
- P2P follow and serve with gossip, interop with Haskell 3.2.1 both ways
  (`818c5d6`, `98d46b5`).
- Validating node with one REST service shared with `pact server
  --chains` (`e130cc7`, `8becbc8`), config files, backups, compaction,
  metrics, bad-block rollback (`3b48782`), shadow mode (`9754f09`).
- Parallel per-chain `ChainWorker` architecture and Pact 5 parity
  (`3ec3455`), followed by moving both the block store (`blocks/`) and
  per-chain Pact state (`chain-<id>/`) to RocksDB 11.8 (`0af1a8a`):
  shared bounded LRU cache and `WriteBufferManager`, LZ4 + Zstd
  bottommost compression, prefix-bloom versioned Pact rows, lock-free
  `/local` reads over shared `Arc<ChainDb>` with a shared module cache,
  direct Haskell SQLite snapshot import into RocksDB, and 2 ms hardlink
  `Checkpoint` backups.
- Mining API and the `kda-chainweb-miner` CPU, GPU and Stratum miner
  (`d1ea487`); one development mining schedule (`fca447d`).
- Native indexer with Kadena GraphQL and chainweb-data REST (`e1e36ae`),
  plan in `indexer.md`.

Tooling, plans in `project-and-deploy.md`, `packages-design.md`:

- `pact.toml`, `pact new`, `pact dev`, `pact deploy` with plans, journal,
  scoped signatures, keystore, external and offline signers,
  breaking-change refusal, principal namespaces (`20a90c7`, `eced889`,
  `aff57fe`).
- Packages: namespace binding in the compiler, resolver, `pact.lock`,
  path, git and on-chain sources, `pact add/remove/update/vendor`, local
  util/kip prelude (`edd2db9`, `81bc42a`, `c4458a3`).
- `ModuleInterface`, the `Call` client state machine, `pact codegen`
  (`0081e60`).
- Playground phases 1 to 5 (`6e6dfa1`, `c8269cf`, `8db9d7a`), design in
  `../../playground/DESIGN.md`.

## Last round (2026-11-27), committed

- JS runtime pair `@pact-toolbox/node` and `@pact-toolbox/wasm`
  (`kda-pact-bindings`, `kda-pact-runtime-wasm`, `kda-pact-runtime-node`,
  `packages/runtime`): one API, 277.6 KB gzip wasm, contract suite 15/15
  on both packages, `just runtime-check`.
- JS toolchain pair `@pact-toolbox/toolchain` and
  `@pact-toolbox/toolchain-wasm` (`ce6acce`, `kda-pact-bindings`'s
  `toolchain` feature, `kda-pact-toolchain-node`,
  `kda-pact-toolchain-wasm`, `packages/toolchain`): replaces
  `kda-pact-wasm` with one API (REPL, checker, LSP, formatter, codegen,
  in-process network, deploy engine), generated `.d.ts`, contract suite
  5/5 on both packages (`just toolchain-check`), and the playground wired
  through `playground/src/pact/wasm.ts`.
- Typed module refs in bound namespaces (`c1d7467`): lazy `BoundModRef<I>`
  for bound-namespace modules resolved by Rust at `.build(network)` and
  explicit `resolveRef(ref, network)` (`just runtime-check` 16/16 on both
  packages, 278.5 KB gzip wasm).
- Batched per-step deploy signing (`b5a4208`): `Request::Sign` carries all
  chains of a deploy step at once so multi-chain deploys ask for one
  wallet approval per step.
- Standalone zero-compiler `@pact-toolbox/dev-wallet` (`5210856`):
  `KeyRecord` moved to `kda-pact-api` (shared with `kda-pact-project`),
  `DevWallet` moved out of toolchain into `kda-pact-bindings::wallet` and
  `kda-pact-dev-wallet-wasm` (229.8 KB gzip, zero compiler), worker
  isolation and IndexedDB storage, keeping `@pact-toolbox/wasm` under its
  300 KB gzip budget.
- Wallet core, adapters and shadow-root UI (`ba36ad1`):
  `@pact-toolbox/wallet` (KIP-37/39 interface, `WalletRegistry`,
  `keypairWallet`, Rust signature verification), separate adapter packages
  (`wallet-ecko`, `wallet-chainweaver`, `wallet-walletconnect`,
  `wallet-magic`, `wallet-dev`; `just wallets-check` passing on both
  runtimes), `@pact-toolbox/wallet-ui` (barq + arc in a shadow root:
  connect dialog, account picker, batch approval, dev wallet panel), and
  the playground switched to import `@pact-toolbox/dev-wallet` and
  `@pact-toolbox/wallet-ui` directly.
- Accounts toolkit `kda-pact-accounts` and `pact account
  balance|create|transfer|fund`: cross-chain transfers with automatic SPV
  continuation through `kadena-xchain-gas`, resumable; fund from the
  development operator or testnet06's faucet.
- Playground phase 6 for the local network (network selector, dev wallet
  with the Rust keystore, wallet signing), the redesigned call form and
  wallet, and testnet06's faucet in the local prelude with a Fund action.
- Design `js-testing-and-bundlers.md` (11 open decisions in its last
  section).

Known leftovers from that round:
- Fund in the wallet asks for no approval: the faucet flow signs with its
  own one-off key. The amount is shown on the button and in the toast.
- The faucet's code and chain list are from kadena.js `ca2b5fb`
  (deploy-faucet); check them against testnet06 once its API answers.
- `sender00`'s public keys live in both `kda-chainweb-version` and
  `kda-pact-network` (a test pins them equal); fold into one table.
- barq compiler bug: JSX in a ternary passed as a prop is built once and
  never updates; the playground wraps it in a fragment until barq fixes
  the compiler. `barq/packages/aria/src/tree.tsx:320` fails `tsc`.
- Playground Fund and calls on real networks wait for wiring the runtime
  package's `accounts(...)` and client (step 2 below).
- Wallet adapters (`wallet-ecko`, `wallet-chainweaver`,
  `wallet-walletconnect`, `wallet-magic`) are verified against protocol
  mocks and real Rust signature verification (`just wallets-check`); manual
  testnet06 smoke-tests with real wallets wait on live testnet06 access.

- Testing, bundlers, scaffolding, and migration (`js-testing-and-bundlers.md`, all 7 phases):
  - Snapshots, replayable fixture branches, clock offset, `Host`, and `/dev/*` routes (`kda-pact-db`, `kda-pact-network`, `kda-pact-server`, `pact dev`; 21.75 us 20-chain revert in release).
  - `@pact-toolbox/test`, `@pact-toolbox/vitest`, `@pact-toolbox/rstest`, and `startHost` in `@pact-toolbox/toolchain` (`just test-packages-check`).
  - `[test] js` in `pact.toml` and `pact test` JS runner orchestration (`--repl`, `--js`, trailing `-- <args>`, combined summary and JSON).
  - `pact dev` codegen-after-deploy, `.pact/dev.lock`, and `--parent-pid`; `kda-pact-cli` library entry + `@pact-toolbox/toolchain` `pact` bin; runtime `onDeployed`; `@pact-toolbox/unplugin` with Vite, Rsbuild, Rspack, webpack, and Next.js adapters, virtual modules, and production secret-key output scanning (`just unplugin-check`).
  - Embedded `templates/` (`base`, `react-vite`, `react-rsbuild`, `next`, `vanilla-vite`, `vitest`, `rstest`), interactive/flag-driven `pact new`, and `create-pact-toolbox-app`.
  - `pact migrate` and `@pact-toolbox/unplugin` migration codemod for legacy `pact-toolbox` projects.

## Next, in order

1. Playground: real networks once the runtime's fetch transport is in
   (read testnet06/mainnet01, deploy to testnet with wallet signing,
   journal in IndexedDB); the remaining `DESIGN.md` phase.
2. pactup (`ecosystem-tools.md`): a Rust binary managing `pact`,
   `chainweb-node` and `kda-chainweb-miner`; needs a public repo and a
   release workflow (your decision).
3. Leftover gaps: indexer (history from genesis, metrics, faster
   backfill), verifier (24 unsupported folds with effects).
4. Chainweb in production, the end goal for the node: mainnet shadow
   mode against a Haskell node from a real snapshot (needs about 600 GB
   or a published snapshot; your decision), a long soak on testnet06 as a
   real peer, a security review of the P2P and REST surfaces, and an
   operator guide. Until then the node is proven on the development
   network and follows mainnet without executing it.
5. Release preparation: `python3 ~/.claude/mylint.py --private --history`,
   remove the throwaway ed25519 keys hard-coded in
   `crates/kda-pact-conformance/oracle/oracle.py`, decide when to
   publish this repo and barq; then the release workflow builds `pact`,
   the node, the miner, the napi prebuilds and the npm packages at one
   version, and the VS Code and Zed extensions are published.
6. Last: gas-transparent functional optimizations (in-place updates of
   uniquely owned values, map/filter fusion, partial-application loops,
   inlining with replayed charges, constant folding, persistent
   structures, superinstructions).

## Waiting on you

- Review and commit the uncommitted changes in `../barq` (including the new
  `@barqjs/arc/monaco` subpath alongside `@barqjs/arc/code`, plus arc and ui:
  EditorTabs, StatusIcon, ValueInspector, SchemaValueField, tree row
  reuse, StatusBar taskDelay, palette cursor fix, nested tabs fix,
  resizable panel clipping, `mirrorDocumentStyles`, and smaller ones);
  `playground/UX-FINDINGS.md` lists the rest.
- Mainnet execution testing is stopped by your decision (595 GB state);
  the node follows and validates mainnet headers and payloads live.
- A public repository and release workflow, before pactup and npm
  publishing.

## Where decisions are recorded

Each plan ends with a "Decisions" section in your words: `chainweb.md`,
`indexer.md`, `project-and-deploy.md`, `packages-design.md`,
`packages-and-genesis.md`, `js-layer.md`, `ecosystem-tools.md`, and
`../../playground/DESIGN.md`.
