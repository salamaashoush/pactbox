# Status, 2026-12-06 (Chainweb Revolution M6, M7, M8, and M9)

Hand-over note after landing Chainweb Revolution M6 (EVM payload provider
over external Engine API), M7 (embedded stock `reth v2.11.0` engine),
M8 (mining on `evm-*` versions), and M9 (EVM + Minimal chains in the
simulator, `pact devnet`, and browser playground).
Read `AGENTS.md` first, then `docs/plans/revolution.md`.

## Done this round

- **M6 (`kda-chainweb-evm` + node/store/sync/REST wiring)**:
  - Added `hmac_sha256` (RFC 2104, RFC 4231 vectors) to `kda-pact-crypto`.
  - Built `kda-chainweb-evm` (wasm-capable core; host `engine-client`
    feature): 21-field Prague `EvmHeader`, RLP header/payload/batch
    codecs, 21-leaf Chainweb SHA-512/256 Merkle `payload_hash`, exact
    chainweb-node JSON key order, attribute derivation (timestamp rule,
    `parentBeaconBlockRoot`, GStu reward withdrawal), `evm-genesis`
    chain-spec port (`evm-development` and `evm-testnet`), `0x420`
    SHA-512/256 precompile gas formula, `CrosschainInitialized` SPV
    decoding and `FakeEventProof` JSON formatting, `ExecutionEngine`
    trait + `HttpEngineClient`, and `EvmProvider` with Decision D4
    `ValidationPolicy::{Strict, UpstreamCompat}`.
  - Wired EVM payload storage (`EVM` and `EVM_CANDIDATE` tags in
    `kda-chainweb-store`), P2P/service payload fetching
    (`kda-chainweb-sync`), REST payload/batch/SPV routes
    (`kda-chainweb-rest`) using opaque bytes so Pact-only and wasm
    crates never link `alloy` or `reth`.
  - Added `chainweb.payloadProviders` YAML parsing, multi-file layering
    (`null` disables EVM chains), masking, and CLI overrides in
    `kda-chainweb-node`.
  - Verified against all recorded fixtures (all 758/758 answers in
    `kda-chainweb-node/tests/revolution.rs` now match with 0 skips; 770
    against a fresh live recording), live `kadena-reth:sha-efd0465`
    (`kda-chainweb-evm/tests/live.rs`), live `rev-node` + 5
    `kadena-reth` containers (exact 98-chain cut and all 50 live EVM
    service/P2P payload/batch/SPV responses), and live 3.2.1 devnet
    (`shadow`, 220 blocks, zero divergence).
- **M7 (`kda-chainweb-reth` + `evm` feature in `kda-chainweb-node`)**:
  - Built `kda-chainweb-reth` from scratch on stock `paradigmxyz/reth
    v2.11.0` (Decision D6; no `kadena-reth` code copied):
    `KadenaEvmFactory` over `evm2::Precompiles::base(spec)` + `0x420`
    SHA-512/256 via `kda_pact_crypto::sha512_256` (preserving Osaka+
    precompiles), `KadenaPayloadServiceBuilder` wrapping
    `BasicPayloadJob` with empty `extra_data`, 30M gas limit, 1 s
    rebuild interval, persistent `KeepPayloadJobAlive::Yes` and bounded
    16-job FIFO eviction, in-process `EngineApi` capture with
    `--disable-auth-server` and `ipcdisable: true`, shared
    `EmbeddedRethRuntime` with capped MDBX (64 GiB) and cross-block
    cache (256 MiB), and `NetworkMode::{Noop, DevP2p}`.
  - Aligned `kda-chainweb-store` to `rocksdb 0.24` so a single
    `librocksdb-sys` links in the workspace; added reasoned `deny.toml`
    skips (`just deps-check` passes).
  - Gated `kda-chainweb-reth` behind `kda-chainweb-node`'s `evm` feature
    (D10); verified Pact-only (`kda-pact-cli`, `kda-pact-repl`,
    `kda-pact-network`), wasm crates, and default `kda-chainweb-node`
    never link `reth`.
  - Fixed and pinned a `reth 1.8.1 -> 2.11.0` behavioral difference in
    `eth_getLogs` for heights past head (`RethEthBridge::logs` checks
    block existence first so SPV future-height 404 responses match
    `bad4d1ae` byte for byte).
  - Verified offline (5 `evm-development` + 5 `evm-testnet` chains in
    parallel in `kda-chainweb-reth/tests/embedded.rs`), differentially
    side by side against `kadena-reth:sha-efd0465`
    (`kda-chainweb-reth/tests/differential.rs`: genesis, empty block 1,
    and block 2 with real signed EIP-1559 transfer + contract deploy
    invoking `0x420` and emitting `CrosschainInitialized`, matching all
    21 header fields, roots, hashes, RLP bytes, cross-validation,
    `FakeEventProof` JSON, `eth_*` RPC including `eth_getProof`, and
    rewind FCU), and live end-to-end (`kda-chainweb-node --features evm`
    with 5 embedded `reth v2.11.0` chains following `rev-node` to the
    exact 98-chain cut and matching all 50 live EVM service/P2P/SPV
    responses byte for byte).

- **M8 (Mining on `evm-*` versions)**:
  - Fixed a live polling bug in `kda-chainweb-reth` (`LiveEngineApi`):
    `PayloadBuilderService::resolve` caches the first resolved payload per
    `PayloadId` in `cached_payload_rx` even with `KeepPayloadJobAlive::Yes`;
    reading `PayloadBuilderHandle::best_payload` lets repeated 1 s polls
    pick up newly arrived mempool transactions dynamically.
  - Added `Node::offer_provider_payload`, generalized `mining.rs` across
    Pact/Minimal/EVM with 98-chain genesis headers, bodyless
    `GET mining/work` (2 s timeout), `200 OK` empty `POST mining/solved`
    (verified against live `bad4d1ae`), 1 s EVM payload refresh, and
    keyless `--enable-mining-coordination` on Revolution (3.2.1 untouched).
  - Updated `kda-chainweb-miner` to detect Revolution from `/info`
    (`nodePayloadProviders`) and issue bodyless `GET mining/work`.
  - Verified offline (`crates/kda-chainweb-node/tests/mining_revolution.rs`,
    default and `--no-default-features`: Minimal + embedded `reth` EVM
    block 1 + dynamic 1 s txpool inclusion of signed EIP-1559 transfer &
    `0x420`/`CrosschainInitialized` deploy in block 2 + REST SPV proof),
    Live Check 2 (`rev-node` + 5 `kadena-reth:sha-efd0465` containers
    following `kda-chainweb-node` mining 5 embedded `reth v2.11.0` chains
    to EVM chain 20 height 2 with byte-identical cut/block hash/state
    root/miner balance), and Live Check 3 (mixed mining converging on the
    exact same 98-chain cut with 0 refused blocks on either side).

- **M9 (EVM & Minimal chains in simulator, `pact devnet`, and playground)**:
  - Added pure-Rust, wasm32-capable `kda-chainweb-evm::sim` (`sim` feature
    over `evm2::block::ethereum::EthBlockExecutor`, zero C libs): exact
    Ethereum MPT `state_root()`, shared `kadena_precompiles(spec)` with
    `0x420` SHA-512/256, Prague block sealing & replay, SPV `FakeEventProof`,
    and 19-method Ethereum JSON-RPC 2.0 dispatcher.
  - Wired Minimal chains (always on) and EVM chains (opt-in `evm` feature,
    OFF by default) into `kda-pact-network` (`NetworkConfig::evm_development`,
    snapshots/revert/fork/ReadView, REST payloads & SPV, on-demand mining).
  - Wired CORS-enabled `POST /evm/{chain}` and
    `POST /chainweb/0.0/{version}/chain/{chain}/eth` into `kda-pact-server`
    and `pact devnet start --evm` into `kda-pact-cli` (pure-Rust `evm2`,
    zero `reth` in `pact`).
  - Added isolated browser WASM crate `kda-pact-evm-wasm` (774,883 B
    gzipped, outside the 307,200 B runtime wasm budget, checked in
    `just wasm-check`) and `playground/src/pact/evm-client.ts` EIP-1193/viem
    lazy loader & HTTP client.
  - Verified: all 10 Revolution genesis pins & `eth.json` headers,
    byte-for-byte replay of `reth-rewind.json`, 98-chain `kda-pact-network`
    & HTTP `kda-pact-server` suites, `wasm-pack test --node
    crates/kda-pact-evm-wasm`, Live Check 7 (simulator blocks accepted as
    `VALID` by live `kadena-reth:sha-efd0465` with byte-identical `eth_*`
    answers), and playground `typecheck`/`test`/`check`/`build`.

## Next, in order

1. **M10 / M11**: M10 (replacing API/config changes) waits for an upstream
   Revolution release (D1); M11 (mainnet migration rehearsal) waits on the
   owner.
2. Remaining items from `docs/status/2026-12-06.md` (testnet06 live
   checks once healthy, compacted mainnet shadow, `upstream-2026-12.md`
   and `ROADMAP.md` leftovers).

## Decisions confirmed (2026-12-06)

- **Decision D4 (EVM validation)**: Keep `ValidationPolicy::Strict` as
  the default, with `--evm-validation compat` (and `validation: compat`
  in YAML) as the explicit opt-in escape hatch for shared Haskell
  networks.
- **Decision D10 (`evm` feature)**: `evm` is enabled by default on
  `kda-chainweb-node` (`default = ["evm"]`, opt-out via
  `--no-default-features`) and configured at runtime (`--enable-evm`,
  `--disable-evm`, `--evm-engine`, YAML `payloadProviders`). No library,
  Pact-only, or wasm crate depends on `kda-chainweb-node` or
  `kda-chainweb-reth`, so wasm and Pact builds never include `reth`.
- **Deferred**: No upstream issue filing for now; mainnet shadow mode
  later; `moonproof` stays on the sibling `../moonproof` checkout until
  released.

## Waiting on the owner

- Pushing, tagging, releasing, and publishing packages (`moonproof` not
  released yet).
- Mainnet shadow mode and upstream defect filing when ready.

## Working state

- All 10 merged worktrees (`../kadena-rs-{deps,js,m6,networks,parity,pq,pqsdk,revolution,tests,todo}`)
  and their merged feature branches have been removed; only the main
  checkout (`/Users/sashoush/Workspace/kadena-rs` on `main`) remains,
  along with `backup-*` branches.
- All Docker containers started during verification (`kda-revolution`
  compose stack, `cwup-node`, `cwup-miner`) are stopped.
- Reference checkouts: `~/Workspace/kadena-refs/chainweb-node-evm`
  (read-only, `bad4d1ae`), `~/Workspace/vendor/reth-v2.11.0` (shallow
  reference clone of stock `reth v2.11.0`).
