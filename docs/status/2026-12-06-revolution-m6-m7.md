# Status, 2026-12-06 (Chainweb Revolution M6 and M7)

Hand-over note after landing Chainweb Revolution M6 (EVM payload provider
over external Engine API) and M7 (embedded stock `reth v2.11.0` engine).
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

## Next, in order

1. **Chainweb Revolution M8** (`docs/plans/revolution.md` section 9):
   mining on `evm-*` versions (`/mining/work` without miner body, miner
   identity from `payloadProviders`, EVM payload production through
   attributes, reference following `kda-chainweb-node`, mixed mining).
2. **Chainweb Revolution M9**: EVM chains in `kda-pact-network`
   simulator and `pact devnet` (no_std executor behind `evm` feature,
   eth JSON-RPC subset, playground wiring, D7), plus Minimal chains in
   the simulator.
3. **M10 / M11**: M10 waits for an upstream Revolution release (D1); M11
   mainnet migration rehearsal waits on the owner.
4. Remaining items from `docs/status/2026-12-06.md` (testnet06 live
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
