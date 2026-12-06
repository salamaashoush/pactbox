# kadena-rs

Rust reimplementation of Pact, and later Chainweb. Read
`docs/architecture.md` first.

- Parity is about observable behaviour, never about structure. Design each
  stage the way a Rust compiler would; do not port the Haskell data
  structures or passes. Where the reference has an observable quirk,
  reproduce it at the one place it surfaces, pin it with a test, and list it
  in `docs/architecture.md`.
- One implementation per concern. No second parser, no parse tables, no
  shadow implementation kept to produce reference output: a stage carries
  the reference's observable details itself (the parser's failure sites
  carry the reference's expected-token sets), and the conformance tool
  checks them against the reference binary.
- Reference sources live in `../kadena-refs` (pact-5, pact, chainweb-node,
  happy, pact-corpus). Clone Kadena repositories from `kda-community`: the
  `kadena-io` originals are archived. Only repositories with no
  `kda-community` copy (pact-corpus, pact-fv) come from `kadena-io`.
  The reference binary is
  `../kadena-refs/bin/pact-5.4.1/pact` (needs `brew install mpfr`).
- The moonproof crates come from a sibling `../moonproof` checkout
  (branch `ledger9-only`) until moonproof 0.3.0 is published;
  `just deps-check` allows exactly those outside paths.
- `just ready` is the gate. `just conformance` runs the differential tests
  against the reference binary.
- No `HashMap` iteration, floats, or platform-sized integers on a consensus
  path.

## Where things live

Each concern has one home. Search here before writing a helper; extend the
owner rather than adding a copy.

- Hashing (Blake2b-256, `PactHash` text form, Blake2s-256 with its
  midstate and multi-lane final block for proof of work), base64/base64url,
  base16, signatures, keccak, poseidon, pairing, WebAuthn:
  `kda-pact-crypto`. No
  other crate depends on `blake2`, `base64`, `sha*` or `ed25519` directly.
- Integers, decimals, rounding: `kda-pact-num`.
- Values, names, guards, types; their equality, ordering, rendering
  (REPL/`show`/`format`, and Haskell's `show` of reference types for error
  text), JSON, time, principals, keyset helpers, and the CBOR storage codec
  (`cbor` module: encode and decode together): `kda-pact-value`.
- Lexing, parsing, syntax tree, syntax errors, GHC's `Data.Char`
  predicates (`chars`: `is_space`, `is_letter`, `is_alpha_num`), which
  differ from Rust's `char` methods, extended-syntax detection
  (`Parse::extended_form`, `Tokens::references_module`) and Pact string
  quoting (`quote_string`): `kda-pact-syntax`.
- IR, lowering, name resolution, module hash, desugar errors, the one
  call graph of a module (`Module::call_graph`), and the 256-character
  bounded error text helper every error type uses: `kda-pact-ir`.
- Storage trait, in-memory backend, stored-record codecs and the tx-log
  hash: `kda-pact-db`; SQLite: `kda-pact-db-sqlite`.
- Commands, request YAML, request-API bodies, command results, quicksign
  codecs, and sealed keystore records (`KeyRecord`): `kda-pact-api`.
- Type checking, and the one model of a module's public surface
  (`ModuleInterface`: members, declared and inferred types, capabilities,
  defpacts, constants): `kda-pact-typecheck`. Formatting: `kda-pact-fmt`.
- TypeScript code generation from `ModuleInterface` and `pact codegen`'s
  output: `kda-pact-codegen`. Building a call's code and message data from
  a generated descriptor: `kda-pact-api` (`descriptor`).
- Projects (`pact.toml`, `pact new`, `pact dev`, the deploy plan, engine,
  journal, keystore and signers): `kda-pact-project`. Packages (namespace
  binding use, resolver, `pact.lock`, sources, local installs):
  `kda-pact-packages`. Account operations (balance, transfers, cross-chain
  completion, funding) as resumable flows: `kda-pact-accounts`.
- The JS runtime and toolchain APIs, defined once (`Js` values,
  functions, generated `.d.ts`): `kda-pact-bindings` (`toolchain` feature
  for the toolchain surface, off by default so the runtime never depends
  on it). Runtime adapters with no logic of their own:
  `kda-pact-runtime-node`, `kda-pact-runtime-wasm`, TypeScript glue in
  `packages/runtime` (`@pact-toolbox/node`, `@pact-toolbox/wasm`).
  Toolchain adapters with no logic of their own:
  `kda-pact-toolchain-node`, `kda-pact-toolchain-wasm`, TypeScript glue in
  `packages/toolchain` (`@pact-toolbox/toolchain`,
  `@pact-toolbox/toolchain-wasm`).
  Development wallet bindings (`kda-pact-bindings::wallet`), zero-compiler
  wasm adapter `kda-pact-dev-wallet-wasm`, standalone widget package
  `packages/dev-wallet` (`@pact-toolbox/dev-wallet`). Wallet core,
  adapters and shadow-root UI: `packages/wallet` (`@pact-toolbox/wallet`),
  `packages/wallet-{ecko,chainweaver,walletconnect,magic,dev}` and
  `packages/wallet-ui` (`@pact-toolbox/wallet-ui`).
- Formal verification (`@model` properties, SMT encoding, solver
  processes, counterexample replay): `kda-pact-verify`.
- Multi-target compilation (`docs/plans/multi-target.md`): the opt-in
  extended language and recursion are branches of the one parser
  (`ParseOptions`), lowering (`LowerOptions`, `ModuleExtended`) and type
  checker; `@model` target directive heads and the models of a source
  read before it lowers (`program_models`): `kda-pact-ir`. Target
  profiles, the `TargetBackend` trait, target metadata (`parse_module_meta`,
  `declared_meta`), the one target check (`check_target`: validation and
  taint for modules, proof-only types for interfaces and other top-level
  forms, run by `check`, the back ends, the L1 emitter and the REPL's VM
  path), the virtual `zk` standard library and the Kadena L1 emitter
  (`emit-kadena`): `kda-pact-target`. Circuit IR, R1CS and ACIR:
  `kda-pact-zk-ir`. Groth16 and the Pact verifier: `kda-pact-zk-kadena`.
  Midnight `MoonIr`: `kda-pact-target-midnight`. REPL runtimes per
  target: `kda-pact-repl-targets`. The browser ZK module:
  `kda-pact-zk-wasm`. Static checks under a target or the extended
  language go through `kda_pact_repl::check` (`CheckOptions`), never a
  copy of it.
- Evaluation, natives, gas, capabilities, defpacts, runtime errors:
  `kda-pact-vm`. REPL-only natives are host natives in the REPL crate.
- The builtin documentation pages the REPL shows for a bare native name,
  and the LSP, `pact doc` and the bindings read: `kda-pact-repl` (`docs`).
- Chainweb (`docs/plans/chainweb.md` has the layout): network
  definitions, chain graphs, the fork table, upgrade schedule and height
  rules: `kda-chainweb-version`. Merkle trees, their tags and block
  payloads: `kda-chainweb-payload`. Block headers, their encodings and
  genesis headers, cut extension, and the mining API's work and solution
  wire format (`work`): `kda-chainweb-header`. Recorded genesis payloads and
  upgrade transactions: `kda-chainweb-genesis`. Recordings of real nodes
  for tests (`path(name)`), a dev-dependency only:
  `kda-chainweb-fixtures`. SPV proofs:
  `kda-chainweb-spv`. The seam between consensus and a chain's execution
  (`ForkInfo`, `ConsensusState`, `NewPayload`) and the Minimal provider:
  `kda-chainweb-provider`. Running commands, coinbase and genesis transactions
  as Chainweb does, fork-guarded flags, rewards, the `Engine` trait and
  the block `Executor` (validating blocks and building them to mine), a
  chain's `PactState`, the development mining schedule
  (`MiningSchedule`): `kda-chainweb-pact`. Block
  sources, the node REST client (the `Call` state machine with its
  transports, and service routes), peers and the peer database, TLS with
  peer-id pinning, and request pacing: `kda-chainweb-sync`.
  Transaction validation before a command runs and `InsertError`:
  `kda-chainweb-pact` (`validate`). A chain's pending transactions, the
  mempool's own checks, badlist, block filling, reorganisations and the
  peer sync protocol: `kda-chainweb-mempool`.
  Header, payload and branch stores, per-chain Pact state on RocksDB
  (`blocks/` and `chain-<id>/`, with Haskell SQLite snapshot import),
  replay into them, compaction and hardlink `Checkpoint` backups:
  `kda-chainweb-store`. Chainweb's
  service and P2P APIs (P2P over TLS with throttling) over a `Backend`
  trait, and the HTTP pieces both servers share (content negotiation,
  CORS, access log): `kda-chainweb-rest`. Haskell `HashMap` iteration
  order, which Chainweb's wire formats expose: `kda-chainweb-version`
  (`hash_map`). The node: following the network's cut from peers,
  executing blocks, reorganisations, its mempool and REST service, mining
  coordination (`mining`), chainweb-node's config file format
  (`config`), backups, metrics and logging, and the `kda-chainweb-node`
  binary. YAML reading and writing: `kda-pact-api`. The mining client (CPU
  and GPU workers, the WGSL kernel, Stratum, test workers) and the
  `kda-chainweb-miner` binary: `kda-chainweb-miner`.
- The index of the canonical chain (SQLite schema and migrations, the
  writer over a `Source`: a host's `Backend` in process or a node's REST
  API), its queries, the Kadena GraphQL API (async-graphql) and
  chainweb-data's REST endpoints over it, the circulating supply, and the
  `kda-chainweb-indexer` binary: `kda-chainweb-indexer`. Genesis
  allocation releases ship in `kda-chainweb-genesis`; miner rewards are
  `kda-chainweb-pact`'s.
- The in-process multi-chain network the REPL and `pact server --chains`
  run (chains sealing blocks together, the development genesis, its REST
  views): `kda-pact-network`, built on the Chainweb crates.
- Differential tests against the reference binary: `kda-pact-conformance`.
