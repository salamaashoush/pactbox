---
title: "Revolution EVM (98 Chains & reth)"
description: "Run Chainweb Revolution's 98-chain d4k4 topology (evm-development and evm-testnet) with embedded stock reth v2.11.0, external HTTP+JWT Engine API clients, the pure-Rust evm2 simulator, 0x420 SHA-512/256 precompile, and EVM cross-chain SPV proofs."
---

# Chainweb Revolution EVM

Chainweb Revolution decouples Chainweb consensus from execution behind a pluggable payload provider seam (`pactbox-chainweb-provider`). On the 98-chain `d4k4` Revolution networks (`evm-development` and `evm-testnet`), Pact 5 chains, Ethereum Prague EVM chains, and lightweight Minimal chains share one braided Proof-of-Work cut.

PactBox supports three EVM execution backends sharing the same 21-field Prague header/RLP/Merkle codecs and Kadena precompile rules:

1. **Embedded stock `reth v2.11.0`** (`pactbox-chainweb-reth`) — runs directly inside `pactbox-chainweb-node` with zero sidecar processes.
2. **External HTTP+JWT Engine API** (`pactbox-chainweb-evm`, `engine-client` feature) — connects `pactbox-chainweb-node` to any external Engine API client (`reth`, `geth`, etc.).
3. **Pure-Rust `evm2` simulator** (`pactbox-chainweb-evm` `sim` feature & `pactbox-evm-wasm`) — powers instant local `pact devnet start --evm` and the lazy-loaded browser Playground EVM simulator with standard Ethereum JSON-RPC 2.0.

## All 7 Chainweb Networks

| Network | Header Code | Graph | Total Chains | Chain Provider Split | EVM Chain IDs |
| --- | --- | --- | ---: | --- | --- |
| `mainnet01` | `0x00000005` | `twenty` | 20 | `0–19` Pact | — |
| `testnet04` | `0x00000007` | `twenty` | 20 | `0–19` Pact | — |
| `testnet06` | `0x00000008` | `twenty` | 20 | `0–19` Pact | — |
| `development` | `0x00000002` | `twenty` | 20 | `0–19` Pact | — |
| `recap-development` | `0x00000001` | `twenty` | 20 | `0–19` Pact | — |
| `evm-development` | `0x0000000b` | `d4k4` | 98 | `0–19` Pact, `20–24` EVM, `25–97` Minimal | `1789..1793` |
| `evm-testnet` | `0x0000000a` | `d4k4` | 98 | `0–19` Pact, `20–24` EVM, `25–97` Minimal | `5920..5924` |

## 98-Chain `d4k4` Topology

```mermaid
flowchart TB
  Cut["Chainweb Revolution Cut (98-Chain d4k4 Graph · Fork #1)"]
  Cut --> Pact["Chains 0–19: Pact 5 Provider<br/>(20 Chains · RocksDB chain-&lt;id&gt;/)"]
  Cut --> EVM["Chains 20–24: EVM Provider (5 Chains)<br/>evm-development: 1789..1793 · evm-testnet: 5920..5924"]
  Cut --> Minimal["Chains 25–97: Minimal Provider<br/>(73 Lightweight Chains · Redeem Target)"]

  EVM --> Embedded["Embedded stock reth v2.11.0<br/>(pactbox-chainweb-reth · Default)"]
  EVM --> External["External Engine API (HTTP + HS256 JWT)<br/>(pactbox-chainweb-evm :: HttpEngineClient)"]
  EVM --> Sim["Pure-Rust evm2 Simulator<br/>(pact devnet --evm &amp; pactbox-evm-wasm)"]
```

### EVM Chain ID Mapping

| Chainweb Chain | `evm-development` `eth_chainId` | `evm-testnet` `eth_chainId` |
| ---: | ---: | ---: |
| `20` | `1789` (`0x6fd`) | `5920` (`0x1720`) |
| `21` | `1790` (`0x6fe`) | `5921` (`0x1721`) |
| `22` | `1791` (`0x6ff`) | `5922` (`0x1722`) |
| `23` | `1792` (`0x700`) | `5923` (`0x1723`) |
| `24` | `1793` (`0x701`) | `5924` (`0x1724`) |

Every EVM chain starts at genesis timestamp `2025-06-13T17:17:30Z` (`0x684c5d2a`) with Prague activated from block `0` and a block gas limit of `30,000,000` (`0x1c9c380`). On `evm-development`, 20 pre-funded accounts start with `1,000,000 KDA` each; on `evm-testnet`, 3 pre-funded accounts start with `5,000,000 KDA` each.

## Kadena `0x420` Precompile & System Contracts

All three EVM execution engines (`pactbox-chainweb-reth`, external Kadena-patched clients, and the pure-Rust `sim` / `evm2` simulator) install the full Prague base precompile set plus Kadena's custom SHA-512/256 precompile:

| Constant | Address | Details |
| --- | --- | --- |
| `SHA512_256_PRECOMPILE_ADDRESS` | `0x0000000000000000000000000000000000000420` | Computes `SHA-512/256` (Chainweb's Merkle tree hash) via `pactbox_crypto::sha512_256`. Gas formula: `60 + 12 * ceil(input_len / 32)`. |
| `CHAIN_ID_CONTRACT` | `0x9b02c3e2df42533e0fd166798b5a616f59dbd2cc` | Stores the Chainweb `ChainId` (`20..24`) in slot `0` (`keccak256("/Chainweb/Chain/Id/")`). |
| `EIP4788_CONTRACT` | `0x000F3df6D732807Ef1319fB7B8bB8522d0Beac02` | Beacon block roots system contract (stores Chainweb parent roots). |
| `EIP2935_CONTRACT` | `0x0000F90827F1C53a10cb7A02335B175320002935` | Historical block hashes system contract. |
| `XCHAN_REDEEM_CONTRACT` | `0x49eed2ac33f09e931bd660f0168417b9614485b6` | Native cross-chain coinbase/X-Chan redeem contract (`keccak256("/Chainweb/XChan/Redeem/")`), pre-funded with `U256::MAX`. |
| `CREATE2_FACTORY_CONTRACT` | `0x4e59b44847b379578588920ca78fbf26c0b4956c` | Deterministic `CREATE2` deployment proxy (`evm-development`). |

## Running with Embedded `reth v2.11.0`

`pactbox-chainweb-node` compiles with the `evm` Cargo feature enabled by default, linking `pactbox-chainweb-reth` (stock `paradigmxyz/reth v2.11.0` with `KadenaExecutorBuilder` injecting the `0x420` precompile). Pass `--no-default-features` if you want a smaller Pact-only node binary without `reth`.

Multiple embedded EVM chains inside one `pactbox-chainweb-node` process share a single `EmbeddedRethRuntime` (one Tokio runtime and one set of Rayon pools), with tuned per-chain defaults so all five EVM chains fit comfortably in one process:
- Per-chain MDBX virtual address-space cap: **64 GiB** (`DEFAULT_MDBX_MAX_SIZE`, down from reth's 8 TiB default)
- Per-chain cross-block state cache: **256 MiB** (`DEFAULT_CROSS_BLOCK_CACHE_MB`, ~1.25 GiB total across 5 chains)
- `eth_getProof` block window: **1024** blocks (`DEFAULT_ETH_PROOF_WINDOW`)

### Quick Launch (All 5 Embedded EVM Chains)

```bash
pactbox-chainweb-node run \
  --chainweb-version evm-development \
  --database-directory ./data/evm-dev \
  --enable-evm \
  --enable-mining-coordination \
  --enable-node-mining \
  --evm-miner-address 0x8849BAbdDcfC1327Ad199877861B577cEBd8A7b6 \
  --evm-http-rpc 20=127.0.0.1:8545 \
  --evm-http-rpc 21=127.0.0.1:8546
```

Use `--disable-evm` to follow EVM chain headers without executing EVM payloads.

## Connecting External Engine API Clients (HTTP + JWT)

To drive external execution clients instead of embedded `reth`, supply `engineUri` and a 64-character hex `engineJwtSecret` per chain. `HttpEngineClient` mints standard HS256 JWT tokens (`iat` claim) via `pactbox-crypto`'s `hmac_sha256` and drives `engine_newPayloadV4`, `engine_forkchoiceUpdatedV3`, `engine_getPayloadV4`, `eth_chainId`, `eth_getBlockByNumber`, `eth_syncing`, and `eth_getLogs`.

### YAML Configuration (`chainweb.payloadProviders`)

```yaml
chainweb:
  chainwebVersion: evm-testnet
  payloadProviders:
    default:
      redeemChain: 20
      redeemAccount: "iE26vd28E56" # base64url redeem target for Minimal chains 25–97
    chain-20:
      type: evm
      engineUri: null # null selects embedded reth
      minerAddress: "0x9440d8ff19D278F401f49080BEfdDEFbE54F0eF2"
      validation: strict # strict | compat
      httpRpc: "127.0.0.1:8545"
      devp2pPort: 30303
      bootnodes:
        - "enode://...@127.0.0.1:30304"
    chain-21:
      type: evm
      engineUri: "http://127.0.0.1:8551" # external Engine API client
      engineJwtSecret: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
      minerAddress: "0x9440d8ff19D278F401f49080BEfdDEFbE54F0eF2"
      validation: strict
```

### EVM & Minimal Provider CLI Flags

| Flag | Format | Description |
| --- | --- | --- |
| `--enable-evm` / `--disable-evm` | boolean | Enable embedded `reth` on all EVM chains (`20–24`) or disable EVM execution entirely (headers only). |
| `--evm-engine` | `<chain>=<uri>` | External Engine API URI for `<chain>` (repeatable; empty URI selects embedded `reth`). |
| `--evm-jwt-secret` | `<hex>` or `<chain>=<hex>` | 32-byte hex JWT secret applied to all EVM chains or a specific chain. |
| `--evm-miner-address` | `<0xaddr>` or `<chain>=<0xaddr>` | Fee recipient / coinbase withdrawal address for mined EVM blocks. |
| `--evm-validation` | `strict` \| `compat` | D4 validation policy (`strict` by default; `compat` matches upstream quirks). |
| `--evm-http-rpc` | `<chain>=<ip:port>` | Bind an HTTP JSON-RPC server on an embedded `reth` chain (repeatable). |
| `--evm-devp2p-port` | `<chain>=<port>` | Configure the devp2p listening port for an embedded `reth` chain (repeatable). |
| `--evm-bootnode` | `<chain>=<enode>` | Add a devp2p bootnode enode for an embedded `reth` chain (repeatable). |
| `--default-redeem-chain` | `<chain>` | Default redeem chain ID for Minimal payload provider chains (`25–97`). |
| `--default-redeem-account` | `<base64url>` | Default base64url redeem account for Minimal payload provider chains. |

:::warning Sensitive Field Masking on `GET /config`
When `GET /config` is served on the P2P API, `pactbox-chainweb-node` automatically masks `payloadProviders.default.redeemAccount` (empty string), every EVM chain's `engineJwtSecret` (64 zeros), and `minerAddress` (`null`).
:::

## Pure-Rust `evm2` Simulator & Local Devnet (`pact devnet --evm`)

For fast local testing and browser execution without MDBX or `reth` disk overhead, `pactbox-chainweb-evm`'s `sim` feature implements an in-memory Prague EVM executor (`SimEvmChain`) over `evm2::block::ethereum::EthBlockExecutor`. It also compiles to WebAssembly in the isolated `pactbox-evm-wasm` crate (`EvmSimulator`), keeping `evm2` and `alloy` completely out of the Pact-only browser bundles (`@pactbox/wasm` stays under 307,200 bytes gzipped).

Launch a full 98-chain local Revolution devnet in one command:

```bash
pact devnet start --evm
```

This starts 20 Pact chains (`0–19`), 5 pure-Rust EVM chains (`20–24`) serving Ethereum JSON-RPC 2.0 at `http://127.0.0.1:1848/evm/<chain>` (for example `/evm/20` through `/evm/24`), and 73 Minimal chains (`25–97`).

### Supported JSON-RPC 2.0 Methods (`SimEvmChain`)

The pure-Rust simulator handles single requests and JSON-RPC batch arrays for all 19 standard methods required by `viem`, `ethers`, Foundry, and EIP-1193 wallets:

| Category | Methods |
| --- | --- |
| Network & Client | `eth_chainId`, `net_version`, `web3_clientVersion` |
| Blocks & Gas | `eth_blockNumber`, `eth_gasPrice`, `eth_maxPriorityFeePerGas`, `eth_feeHistory`, `eth_getBlockByNumber`, `eth_getBlockByHash` |
| State & Calls | `eth_getBalance`, `eth_getTransactionCount`, `eth_getCode`, `eth_getStorageAt`, `eth_call`, `eth_estimateGas` |
| Transactions & Logs | `eth_sendRawTransaction`, `eth_getTransactionByHash`, `eth_getTransactionReceipt`, `eth_getLogs` |

Example query against local EVM chain 20:

```bash
curl -sS -X POST http://127.0.0.1:1848/evm/20 \
  -H 'content-type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"eth_chainId","params":[]}'
# {"jsonrpc":"2.0","id":1,"result":"0x6fd"}
```

## Cross-Chain EVM SPV Event Proofs

Chainweb Revolution bridges EVM chains via `CrosschainInitialized` event logs decoded by `pactbox_chainweb_evm::spv`:

- **Event signature**: `CrosschainInitialized(uint32,address,uint64,bytes)`
- **Topic 0 (`CROSSCHAIN_INITIALIZED_TOPIC`)**: `0x9d2528c24edd576da7816ca2bdaa28765177c54b32fb18e2ca18567fbc2a9550`
- **Indexed topics**:
  - `topic[1]`: `targetChainId` (`uint32`, validated against the active `d4k4` chain graph)
  - `topic[2]`: `targetContract` (32-byte left-padded `Address32`)
  - `topic[3]`: `operationName` (`uint64`)
- **Log data**: ABI-encoded cross-chain `message` payload.

The SPV endpoint returns Chainweb's `FakeEventProof` JSON envelope (preserving exact field ordering: `chain`, `object`, `subject`, `algorithm`):

```json
{
  "chain": 21,
  "object": "U05BS0VPSUw",
  "subject": {
    "data": "0x...",
    "operationName": 1,
    "origin": {
      "chainId": 20,
      "contract": "0x000000000000000000000000...",
      "eventIdx": 0,
      "height": 42,
      "transactionIdx": 0
    },
    "targetChainId": 21,
    "targetContract": "0x000000000000000000000000..."
  },
  "algorithm": "SHA512t_256"
}
```

Error responses match `chainweb-node`'s exact HTTP status mapping:
- **`404`**: Block height not yet produced, transaction index out of range, event index out of range, or proof not yet reachable on the target chain (`ProofPending`).
- **`422`**: Unsupported event topic (`UnsupportedEventType`) or malformed log/target chain (`InvalidEvent`).
- **`500`**: Underlying EVM engine transport or RPC error.

## Related Guides

- [Chainweb Node & Operations](/chainweb/node) — Configure P2P, storage, compaction, backups, and metrics.
- [CLI Reference](/reference/cli) — Full `pact devnet start --evm` command documentation.
- [Browser Playground IDE](/sdk/playground) — Run Pact and Revolution EVM together in the browser.
