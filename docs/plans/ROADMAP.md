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

Ground rules that apply to all of it are in `AGENTS.md` (one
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
- Mining API and the `pactbox-chainweb-miner` CPU, GPU and Stratum miner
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

Cleanup (2026-12-04), plans in `multi-target.md` and
`js-audit-2026-12.md`:

- Multi-target audit and cleanup round one (`a77db39` to `34011e5`):
  Poseidon parameters from `pactbox-crypto`, one static check, one home
  for target directives, recursion refused on every target, Pact 5
  sessions left alone, and the plan with its owners in `AGENTS.md`.
- The Groth16 verifier plugin hardened and moved off `development`
  (`88c857b`, `3a7df1a`), then removed with `development-zk` and
  `ZK_COMMITMENT` SPV (`646da38`): ZK verification is the plain-Pact
  verifier over Pact 5's BN254 natives (`chainweb.md`, "Decisions").
- Dependency hygiene: moonproof from crates.io and fewer duplicates
  (`42f09f7`), `just deps-check` (`f22ed34`) run in CI (`11cef10`), and
  the target crates hashing and encoding through `pactbox-crypto`
  (`480e788`).
- JS layer audit (`9f86600` to `5a5a6e7`): its high findings fixed but
  one, quicksign and balances read through Rust, aliases gone, and the
  react and wallet-ui suites in `just wallets-check` (`11cef10`).

## Last round (2026-11-27), committed

- JS runtime pair `@pactbox/node` and `@pactbox/wasm`
  (`pactbox-bindings`, `pactbox-runtime-wasm`, `pactbox-runtime-node`,
  `packages/runtime`): one API, 277.6 KB gzip wasm, contract suite 15/15
  on both packages, `just runtime-check`.
- JS toolchain pair `@pactbox/toolchain` and
  `@pactbox/toolchain-wasm` (`ce6acce`, `pactbox-bindings`'s
  `toolchain` feature, `pactbox-toolchain-node`,
  `pactbox-toolchain-wasm`, `packages/toolchain`): replaces the legacy
  single wasm crate with one API (REPL, checker, LSP, formatter, codegen,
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
- Standalone zero-compiler `@pactbox/dev-wallet` (`5210856`):
  `KeyRecord` moved to `pactbox-api` (shared with `pactbox-project`),
  `DevWallet` moved out of toolchain into `pactbox-bindings::wallet` and
  `pactbox-dev-wallet-wasm` (229.8 KB gzip, zero compiler), worker
  isolation and IndexedDB storage, keeping `@pactbox/wasm` under its
  300 KB gzip budget.
- Wallet core, adapters and shadow-root UI (`ba36ad1`):
  `@pactbox/wallet` (KIP-37/39 interface, `WalletRegistry`,
  `keypairWallet`, Rust signature verification), separate adapter packages
  (`wallet-ecko`, `wallet-chainweaver`, `wallet-walletconnect`,
  `wallet-magic`, `wallet-dev`; `just wallets-check` passing on both
  runtimes), `@pactbox/wallet-ui` (barq + arc in a shadow root:
  connect dialog, account picker, batch approval, dev wallet panel), and
  the playground switched to import `@pactbox/dev-wallet` and
  `@pactbox/wallet-ui` directly.
- Accounts toolkit `pactbox-accounts` and `pact account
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
- The faucet (`faucet.coin-faucet-v1`, its code, governance, funding and
  chain list) is matched to testnet06's bootstrap transactions
  (`kda-community/testnet06`, `8-deploy-faucet.yaml`); the live check
  against testnet06 is pending, since testnet06 is down.
- barq compiler bug: JSX in a ternary passed as a prop is built once and
  never updates; the playground wraps it in a fragment until barq fixes
  the compiler. `barq/packages/aria/src/tree.tsx:320` fails `tsc`.
- Wallet adapters (`wallet-ecko`, `wallet-chainweaver`,
  `wallet-walletconnect`, `wallet-magic`) are verified against protocol
  mocks and real Rust signature verification (`just wallets-check`); manual
  testnet06 smoke-tests with real wallets wait on live testnet06 access.

- Testing, bundlers, and scaffolding (`js-testing-and-bundlers.md`):
  - Snapshots, replayable fixture branches, clock offset, `Host`, and `/dev/*` routes (`pactbox-db`, `pactbox-network`, `pactbox-server`, `pact dev`; 21.75 us 20-chain revert in release).
  - `@pactbox/test`, `@pactbox/vitest`, `@pactbox/rstest`, and `startHost` in `@pactbox/toolchain` (`just test-packages-check`).
  - `[test] js` in `pact.toml` and `pact test` JS runner orchestration (`--repl`, `--js`, trailing `-- <args>`, combined summary and JSON).
  - `pact dev` codegen-after-deploy, `.pact/dev.lock`, and `--parent-pid`; `pactbox-cli` library entry + `@pactbox/toolchain` `pact` bin; runtime `onDeployed`; `@pactbox/unplugin` with Vite, Rsbuild, Rspack, webpack, and Next.js adapters, virtual modules, and production secret-key output scanning (`just unplugin-check`).
  - Embedded `templates/` (`base`, `react-vite`, `react-rsbuild`, `next`, `vanilla-vite`, `vitest`, `rstest`), interactive/flag-driven `pact new`, and `create-pactbox-app`.

## Current round (2026-12-01), committed

- **Playground real networks & IndexedDB deploy journal** (`db99a30`, `bf79e35`):
  - Workbench skeleton shimmer during Wasm/Monaco boot.
  - Sans-I/O remote deploy stepping (`remoteDeployBegin`/`remoteDeployAnswer`), `setSignerKeys`, `surfaceFromSource`, `buildRemoteCall`, `shownResult`, and `verifyQuicksign` across `pactbox-bindings`, `@pactbox/toolchain`, and `@pactbox/toolchain-wasm`.
  - Wired `testnet06`, `mainnet01`, and custom `/info`-discovered nodes via `@pactbox/wasm`'s client/accounts layer (`playground/src/pact/remote.ts`), with append-only JSONL deploy journal persistence in IndexedDB (`playground/src/pact/journal.ts`).
- **`pactbox-up` version manager binary** (`5544fc4`):
  - `crates/pactbox-up` (`pactup` CLI) managing `pact`, `chainweb-node`, and `pactbox-chainweb-miner` across all five release targets, resolving `pact.toml` > `.pact-version` > `.pactrc` > `package.json`, verifying `SHA256SUMS`, ETag/304 GitHub Releases caching, atomic installs/aliases, and shell hooks/completions (`bash`, `zsh`, `fish`, `pwsh`).
- **Indexer gaps & `sender00` deduplication** (`4ff2f8f`):
  - Unified `DEV_OPERATOR` (`sender00`) table in `pactbox-chainweb-version`, reused by `pactbox-network`.
  - Genesis/Pact 4 resilient decoding (`NO_COINBASE`, `NO_MINER`, legacy Pact 4 JSON fallback) with `--from-genesis` / `Config::from_genesis`.
  - Prometheus `/metrics` endpoint (counters and per-chain head/lag gauges) and tuned SQLite/page backfill (`BACKEND_PAGE = 250`, `pages_per_round = 8`, 64 MB cache, 256 MB mmap).
- **Formal verifier effectful folds over unknown-length lists** (`6737907`):
  - `pactbox-verify` threads `(val, err)` and `(val, err, inv, table_arrays...)` through Z3 `Sort::Rec` + `seq.foldl` for `map`/`filter`/`fold` bodies containing failures, table reads/writes, `enforce-guard`, `enforce-keyset`, and `require-capability`, with direct sequence invariant checks for stateless loop goals (172/172 `analyze_spec`, `coin_v5`, 17/17 `semantics` in 0.42 s).
- **Chainweb P2P/REST security hardening & production operator guide** (`6507b6a`):
  - Enforced 4 MiB service POST body limit and 2 MiB P2P branch body limit (including chunked encoding), bounded TLS handshakes (256), concurrent `PUT <network>/peer` probes (32 with 5 s queue timeout), concurrent SSE update streams (2000), tracked throttle IPs (16,384), `/poll` keys (1000), `/make-blocks` rounds (1000), outbound response bodies (16 MiB), and pagination cursors.
  - Added strict hostname/IPv6-reserved peer validation and alphanumeric `check-backup` name validation with regression tests, plus `docs/operator-guide.md`.
- **Release workflows & privacy cleanup** (`c5d9ff2`):
  - Removed hardcoded Ed25519 keys from `crates/pactbox-conformance/oracle/oracle.py` (ephemeral `pact -g` or `PACT_ORACLE_KEYS`) and replaced live public IPs in `pactbox-chainweb-sync` test fixtures with RFC 5737 documentation addresses.
  - Added `.github/workflows/ci.yml` and tag-driven `.github/workflows/release.yml` building all five target archives, `SHA256SUMS`, separate N-API prebuilds, npm packages, and the VS Code `.vsix`.
- **Gas-transparent VM & numeric optimizations** (`698b9b8`):
  - Single-pass `BigUint / u32` division and zero-clone decimal alignment (`pactbox-num`), pre-sorted `Object` literals and linear left-biased merge (`pactbox-value`), call-site cached `Defun` `Code`, leaf-builtin zero-`Span::clone` dispatch, inline unary/binary native superinstructions, specialized `map`/`filter`/`fold`/`zip` loops, and in-place `sort`/`reverse` on uniquely owned lists (`pactbox-vm`).
  - Zero gas/semantic drift across all conformance and gas golden suites; 1.46x to 1.94x faster under Table gas (1.52x to 2.32x under Free gas) across loop workloads (`loop-list`: 1568 -> 809 us, `loop-decimal`: 3949 -> 2443 us, `loop-object`: 910 -> 561 us, `loop-string`: 618 -> 424 us, `loop-defun`: 1030 -> 705 us).

## Multi-target compilation

Plan and findings in `multi-target.md`; owners in `AGENTS.md`.

Done:

- Targets `kadena`, `kadena-zk`, `zk-circuit` and `midnight` over the one
  parser, lowering and type checker (`e37d220` to `7481262`): target
  profiles and `@model` metadata, privacy taint, the virtual `zk`
  standard library, circuit IR with R1CS and ACIR, Groth16, Midnight
  `MoonIr`, `pact build`, `pact zk`, `--target` on `check`, `run` and
  `test`, REPL runtimes per target, the browser ZK module.
- The opt-in extended language and recursion, off by default: the
  parser's default path and expected-token sets unchanged
  (`just conformance`), module hashes unchanged, pact-tests 62/62.
- Cleanup round one: a Pact 5 REPL session no longer desugars extended
  syntax (it loaded a `when` pact 5.4.1 rejects); every target and the L1
  emitter refuse recursion; one static check pipeline instead of three;
  `@model` directive heads, Poseidon parameters and `is_zk_module` each
  in one place.
- Decisions: Kadena L1 refuses witness parameters, Merkle and
  private-tree ledgers, `field` and `jubjub-point` at validation, which
  the emitter runs; `pact check` takes the session's opt-in and has no
  `--strict`; recursion stays opt-in.
- REPL runtimes and `pactbox-zk-wasm` check sources through
  `pactbox_repl::check`, so both now type check; one target check
  (`check_target`) replaces the validation and taint pairs;
  extended-syntax detection, the `zk` reference scan and Pact string
  quoting live once in `pactbox-syntax`; one call graph
  (`Module::call_graph`) serves type checking, taint and validation.
- `pact build` takes the same opt-in as `check`, `run` and `test`; the
  REPL's VM path runs the target check in an extended session, so a
  library `Repl` without a target runtime refuses witnesses and `field`
  as L1; the check covers interfaces and other top-level forms; the
  deploy engine reads `@model` directives through `program_models` and
  `declared_meta`; `pactbox-zk-wasm` is in `just wasm-check`.

Next (estimates in `multi-target.md`):

1. L1 as a printer of the lowered IR, retiring the syntax-tree
   desugarer (three to four days, design review first).
2. Back ends read types from the type checker (design, then five to
   eight days).
3. Smaller items: `deploy-contract` through `Machine::apply_value_at`
   instead of rendering values as Pact source, typed back end outputs.

## JS layer audit (2026-12-04 to 07)

`js-audit-2026-12.md` audits the JS layer. All five high findings, all
local medium findings (split `wallet-ui` entries, `createClient` in the
playground, Rust quicksign/signing, folded dev-wallet transport,
deduplicated wallet types/errors, arc migration of explorer and
`wallet-ui`, `just templates-check`), and the JS/template low items
(message-data Pact reads, exact decimal formatting, Rust default fund
amount, structured N-API toolchain metadata, honest provider keyset and
Magic disconnected network, shared React template `App.tsx`) are fixed.
Only barq-hosted bundle/CI publishing items remain externally gated
until `../barq` is published without `link:`.

## Upstream catch-up (2026-12-05 to 06), committed

`upstream-2026-12.md` surveys kda-community since Pact 5.4.1 and
chainweb-node 3.2.1 and sets the order; each of its sections has a
status line. Done: the three consensus divergences from 3.2.1, the Pact
gaps, the testnet06 faucet and network data, the test framework and
playground fixes found running against Haskell chainweb-node 3.2.1,
post-quantum signatures behind the `Chainweb33` fork (off everywhere,
`--post-quantum` locally) through every SDK layer, and dependencies at
their latest releases. Open: live testnet06 checks, mainnet shadow mode,
ecosystem tools. `../status/2026-12-06.md` is the hand-over note.

## Chainweb Revolution (2026-12-06)

`revolution.md` designs Chainweb Revolution support against chainweb-node
evm/main `bad4d1ae` and kadena-reth `efd0465`, with the user's decisions
in its section 11; section 13 tracks the milestones and the reference's
defects found running it. M0 to M9 are done and verified against the
running reference (consensus primitives, `evm-*` versions, provider seam,
Minimal provider, BlockHistory2 import, external EVM provider, embedded
stock `reth v2.12.1`, Revolution mining, 98-chain `pact devnet --evm`,
and isolated browser `pactbox-evm-wasm`); M10 (replacing API/config
changes) waits for an upstream release (D1), and M11 (mainnet migration
rehearsal) is deferred by owner decision.

`unified-providers.md` (2026-12-11) makes every chain on every network,
Pact included, run through the one provider architecture: one
resolution from version and config, one driver per chain on a bounded
pool, validation before insert, chain selection with PR #52's
`payloadProviders`, and per-chain costs that stay flat at 212 chains.

## Remaining (external / operator-gated)

1. Mainnet shadow mode against a Haskell node from a real snapshot (your decision; the community's compacted Pact snapshot is 57.3 GB, compacted at height 6,424,368) and a live soak on `testnet06` as a real peer (down on 2026-12-05).
2. Publishing this repository, `../barq`, the first tagged GitHub Release (to enable `pactup`, Zed downloads, and npm publishing), and the VS Code / Zed extensions.
3. Manual live-wallet smoke tests on `testnet06` (`wallet-ecko`, `wallet-chainweaver`, `wallet-walletconnect`, `wallet-magic`) and checking the `testnet06` faucet, matched to its bootstrap transactions, against the live endpoint.
4. Publishing moonproof 0.3.0. Until then the workspace takes the moonproof crates from the sibling `../moonproof` checkout (`ledger9-only`), which `just deps-check` allows by name; afterwards the entries go back to crates.io and the exception goes.

## Waiting on you

- Review and commit the uncommitted changes in `../barq` (including the new
  `@barqjs/arc/monaco` subpath alongside `@barqjs/arc/code`, plus arc and ui:
  EditorTabs, StatusIcon, ValueInspector, SchemaValueField, tree row
  reuse, StatusBar taskDelay, palette cursor fix, nested tabs fix,
  resizable panel clipping, `mirrorDocumentStyles`, and smaller ones);
  `playground/UX-FINDINGS.md` lists the rest.
- Mainnet execution testing is stopped by your decision (~600 GB state);
  the node follows and validates mainnet headers and payloads live.
- Publishing the public repositories and cutting the first `v*` release tag.

## Where decisions are recorded

Each plan ends with a "Decisions" section in your words: `chainweb.md`,
`unified-providers.md`,
`indexer.md`, `project-and-deploy.md`, `packages-design.md`,
`packages-and-genesis.md`, `js-layer.md`, `ecosystem-tools.md`, and
`../../playground/DESIGN.md`.
