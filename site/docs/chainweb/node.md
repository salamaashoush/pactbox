---
title: "Chainweb Node & Operations"
description: "Operate pactbox-chainweb-node across mainnet01, testnet04, testnet06, development, recap-development, and Revolution EVM networks: RocksDB storage, SQLite snapshot import, hot backups, compaction, shadow verification, and Prometheus metrics."
---

# Chainweb Node & Operations

`pactbox-chainweb-node` is a full validating Chainweb node implemented in Rust. It follows the network cut over TLS P2P with peer-id pinning, validates block headers and payloads across all chains in parallel, executes Pact 5 transactions with byte-identical consensus parity against Haskell `chainweb-node` 3.2.1, coordinates mining, runs optional [Chainweb Revolution EVM](/chainweb/revolution-evm) payload providers, and can serve an embedded [GraphQL and REST indexer](/chainweb/indexer) in the same process.

:::tip Deploying to Production?
Follow the [Production Operator Runbook](/chainweb/operators) for hardened systemd units, TLS reverse-proxy setup, snapshot cutover checklists, automated hot backups, alerting rules, and incident recovery procedures.
:::

## System Dataflow

```mermaid
flowchart LR
  Peers["P2P Peers (TLS :1789)"] <-->|"Cut & Mempool Sync"| Node["pactbox-chainweb-node"]
  Node -->|"Headers & Payloads (13 CFs)"| BlocksDB[("RocksDB blocks/")]
  Node -->|"Per-Chain Pact State (3 CFs)"| ChainDB[("RocksDB chain-&lt;id&gt;/")]
  Node -->|"Engine API / Embedded reth"| EVM["EVM Providers (Chains 20-24)"]
  Miner["pactbox-chainweb-miner"] <-->|"Mining API (/mining/work, /mining/solved)"| Node
  Node -->|"Service API (HTTP :1848)"| Clients["Wallets, SDKs & dApps"]
  Node -.->|"--enable-indexer (In-Process)"| Indexer["GraphQL /graphql & REST /txs/*"]
  Node -->|"GET /metrics"| Prom["Prometheus / Grafana"]
```

## Subcommands

`pactbox-chainweb-node` exposes four subcommands, all accepting the same configuration overrides (`--config-file`, `--chainweb-version`, `--database-directory`, and `--print-config`).

| Subcommand | Purpose |
| --- | --- |
| `pactbox-chainweb-node run` | Full validating node: imports a snapshot or starts from genesis, follows peer cuts, executes every block on Pact 5 (and configured EVM/Minimal providers), and serves the Service, P2P, Mining, Backup, Metrics, and optional Indexer APIs. |
| `pactbox-chainweb-node follow` | Header- and payload-only follower. Syncs the network cut and stores headers and payloads into `blocks/` without running Pact execution. |
| `pactbox-chainweb-node shadow` | Runs a full validating node alongside a reference Haskell `chainweb-node`, comparing executed blocks, sampled `/poll` responses, `/local` queries, and refused blocks; exits non-zero on the first divergence. |
| `pactbox-chainweb-node compact` | Offline database maintenance for a stopped node: trims historical Pact rows (and optionally old payloads, headers outside the SPV window, and old transaction index entries) below a safe depth. |

### `run` Flags

In addition to all configuration overrides below, `run` (and `shadow`) accept launch flags:

| Flag | Default | Description |
| --- | --- | --- |
| `--snapshot <DIR>` | none | Directory containing Haskell `chainweb-node` Pact SQLite files (`pact-v1-chain-<id>.sqlite`) to import on first boot. |
| `--at <HEIGHT>` | auto (Revolution) / required (3.2.1) | Cut height at which every chain is imported from `--snapshot`. Required for `chainweb-node` 3.2.1 snapshots; defaults to the lowest consensus-final height for Revolution snapshots (`BlockHistory2` + `ConsensusState`). |
| `--history <N>` | `1000` | Number of historical block headers below the imported height fetched from peers to join each chain's branch for SPV proofs. |
| `--max-height <H>` | none | Stop following new cuts once every chain reaches height `H` (continues serving APIs; `shadow` exits once compared up to `H`). |
| `--http-peers` | `false` | Dial peers' service APIs over plain HTTP instead of their TLS P2P APIs (useful for local clusters). |

### `follow` Flags

| Flag | Default | Description |
| --- | --- | --- |
| `--from <HEIGHT>` | peers' tip | Start from the cut at `<HEIGHT>` on every chain when the store has no existing cut. |
| `--max-height <H>` | none | Stop once every chain reaches `<H>`. |
| `--http-peers` | `false` | Reach peers' service APIs over plain HTTP rather than TLS P2P. |

### `shadow` Flags

`shadow` accepts all `run` flags plus comparison parameters:

| Flag | Default | Description |
| --- | --- | --- |
| `--reference <URL>` | required | Reference `chainweb-node` service API base URL (for example `http://127.0.0.1:1848`). |
| `--polls <N>` | `4` | Request keys sampled per chain per round from newly compared blocks and checked via `/poll` on both nodes. |
| `--local <FILE>` | repeatable | Path to a command JSON (`.json`) or request YAML file executed through `/local` at the same block on both nodes every round. |
| `--every <SECONDS>` | `10` | Interval between comparison rounds. |

```bash
pactbox-chainweb-node shadow \
  --chainweb-version testnet06 \
  --database-directory /var/lib/kda-node/shadow \
  --snapshot /var/lib/chainweb-node/0/sqlite \
  --at 1250000 \
  --reference http://127.0.0.1:1848 \
  --polls 8 \
  --every 15
```

## Supported Networks

Use `-v` / `--chainweb-version` (or `chainweb.chainwebVersion` in YAML) to select any of the seven built-in Chainweb networks:

| Network | Version Code | Chains & Graph | Providers |
| --- | --- | --- | --- |
| `mainnet01` | `0x00000005` | 20 (`twenty`, upgraded from 10-chain `petersen`) | All Pact 5 |
| `testnet04` | `0x00000007` | 20 (`twenty`, upgraded from `petersen`) | All Pact 5 |
| `testnet06` | `0x00000008` | 20 (`twenty` from genesis) | All Pact 5 |
| `development` | `0x00000002` | 20 (`twenty`, PoW disabled) | All Pact 5 |
| `recap-development` | `0x00000001` | 20 (`twenty`, replays mainnet upgrade history in 710 blocks) | All Pact 5 |
| `evm-development` | `0x0000000b` | 98 (`d4k4`, PoW disabled) | 0–19 Pact, 20–24 EVM (`1789..1793`), 25–97 Minimal |
| `evm-testnet` | `0x0000000a` | 98 (`d4k4`, PoW disabled) | 0–19 Pact, 20–24 EVM (`5920..5924`), 25–97 Minimal |

See [Revolution EVM](/chainweb/revolution-evm) for configuring the 98-chain `evm-development` and `evm-testnet` networks.

## Configuration

`pactbox-chainweb-node` reads the same YAML/JSON configuration format as Haskell `chainweb-node` 3.2.1. Multiple `--config-file` arguments layer left-to-right (lists like `knownPeers`, `miners`, and `logFilterRules` append; scalar values replace), and CLI flags take highest precedence. Inspect the resolved configuration at any time with `--print-config`:

```bash
pactbox-chainweb-node run --config-file node.yaml --print-config
```

By default, the database directory resolves to `$XDG_DATA_HOME/chainweb-node/<version>` (or `~/.local/share/chainweb-node/<version>`).

### Complete YAML Example

```yaml
databaseDirectory: /var/lib/pactbox-chainweb-node/mainnet01

chainweb:
  chainwebVersion: mainnet01
  gasLimitOfBlock: 150000
  minGasPrice: 1.0e-8
  reintroTxs: true
  reorgLimit: 480
  headerStream: true
  enableLocalTimeout: true
  # PactBox extension: /local timeout in microseconds (default in 3.2.1 is fixed at 2s)
  localTimeout: 2000000

  cuts:
    pruneChainDatabase: none # none | headers | headers-checked | full

  serviceApi:
    interface: "0.0.0.0"
    port: 1848

  p2p:
    ignoreBootstrapNodes: false
    maxPeerCount: 50
    maxSessionCount: 10
    sessionTimeout: 240
    peer:
      hostaddress:
        hostname: node.example.com
        port: 1789
      interface: "*"
    peers: []

  mempoolP2p:
    enabled: true
    configuration:
      maxSessionCount: 6
      pollInterval: 30
      sessionTimeout: 300

  mining:
    coordination:
      enabled: false
      limit: 1200
      payloadRefreshDelay: 15000000
      updateStreamLimit: 2000
      updateStreamTimeout: 240
      targetForkOverride: false
      miners: []
    nodeMining:
      enabled: false
      miner:
        account: ""
        predicate: keys-all
        public-keys: []

  backup:
    api:
      enabled: true
    directory: /var/lib/pactbox-chainweb-node/backups

  # PactBox extension: in-process SQLite GraphQL + chainweb-data REST indexer
  indexer:
    enabled: true
    database: /var/lib/pactbox-chainweb-node/mainnet01/index.sqlite
    floor: null # null defaults to the network's pact5 fork height
    rest: true

  throttling:
    global: 50.0
    mempool: 20.0
    putPeer: 11

logging:
  backend:
    color: auto
    format: text # text | json
    handle: stdout # stdout | stderr | file:<path>
  logger:
    log_level: info # quiet | error | warn | info | debug
  filter:
    default: debug
    rules: []
```

:::info `GET /config` Compatibility
`GET /config` on the P2P API answers in `chainweb-node` 3.2.1's format and omits PactBox-only extensions (`chainweb.indexer`, `chainweb.localTimeout`, `chainweb.mining.nodeMining.*` policy timings, and default `payloadProviders`), while masking sensitive EVM fields (`engineJwtSecret`, `minerAddress`, and `default.redeemAccount`). Use `--print-config` locally to inspect all resolved fields.
:::

### Key CLI Override Flags

| Category | Flags |
| --- | --- |
| Core | `--config-file <FILE>`, `--print-config`, `-v` / `--chainweb-version <VER>`, `--database-directory <DIR>` |
| Service API | `--service-port <PORT>` (`1848`), `--service-interface <ADDR>`, `--header-stream` / `--no-header-stream`, `--enable-local-timeout True\|False`, `--local-timeout <MICROS>` |
| P2P | `--p2p-hostname <HOST>`, `--p2p-port <PORT>` (`1789`), `--p2p-interface <ADDR>`, `--p2p-max-peer-count <N>`, `--p2p-max-session-count <N>`, `--p2p-session-timeout <SEC>`, `--known-peer-info [<id>@]<host>:<port>`, `--enable-ignore-bootstrap-nodes` / `--disable-ignore-bootstrap-nodes` |
| Mempool & Execution | `--enable-mempool-p2p` / `--disable-mempool-p2p`, `--mempool-p2p-max-session-count <N>`, `--mempool-p2p-session-timeout <SEC>`, `--mempool-p2p-poll-interval <SEC>`, `--enable-tx-reintro` / `--disable-tx-reintro`, `--block-gas-limit <GAS>`, `--min-gas-price <DEC>`, `--reorg-limit <N>` |
| Mining | `--enable-mining-coordination` / `--disable-mining-coordination`, `--mining-public-key <HEX>` (repeatable), `--mining-request-limit <N>`, `--mining-update-stream-limit <N>`, `--mining-update-stream-timeout <SEC>`, `--mining-payload-refresh-delay <MICROS>`, `--mining-target-fork-override` |
| In-Node Mining | `--enable-node-mining` / `--disable-node-mining`, `--node-mining-public-key <HEX>`, `--node-mining-batch-period <MICROS>`, `--node-mining-confirmations <N>`, `--node-mining-confirmation-period <MICROS>`, `--node-mining-idle-period <MICROS>`, `--node-mining-cooldown <MICROS>` |
| Maintenance & Backups | `--prune-chain-database none\|headers\|headers-checked\|full`, `--enable-backup-api` / `--disable-backup-api`, `--backup-directory <DIR>` |
| Embedded Indexer | `--enable-indexer` / `--disable-indexer`, `--indexer-database <FILE>`, `--indexer-floor <HEIGHT>`, `--enable-indexer-rest` / `--disable-indexer-rest` |
| Logging | `--log-level quiet\|error\|warn\|info\|debug`, `--log-handle stdout\|stderr\|file:<path>`, `--log-format text\|json`, `--color auto\|true\|false`, `--log-filter-rule component:<name>:<level>`, `--log-filter-default <LEVEL>` |

## RocksDB Storage Layout

`pactbox-chainweb-store` replaces the legacy RocksDB + per-chain SQLite split with a unified RocksDB architecture sharing a single bounded memory budget (`RocksBudget`) across all databases in the store: **128 MiB** LRU block cache and **64 MiB** `WriteBufferManager` for file-backed nodes (16 MiB / 8 MiB for in-memory test stores), keeping memory strictly bounded even with 20 Pact chains running concurrently.

```text
<database-directory>/
├── blocks/          # Shared block store (13 column families)
├── chain-0/         # Per-chain RocksDB Pact state (3 column families)
├── chain-1/
├── ...
├── chain-19/
├── p2p/             # Node TLS certificate, key, and peer identity
├── backups/         # Hardlink Checkpoint backups (when backup API enabled)
└── index.sqlite     # Optional SQLite WAL indexer database
```

### Block Store (`blocks/` — 13 Column Families)

All block store column families use LZ4 compression with pinned L0 filter/index blocks; payload column families additionally enable Zstd bottommost compression, and point-lookup column families carry 10-bit bloom filters.

| Column Family | Purpose |
| --- | --- |
| `meta` | Store metadata and network version check. |
| `headers` | Block headers keyed by 32-byte `BlockHash` (10-bit bloom). |
| `headers_by_height` | Secondary index `[chain:4][height:8][hash:32]` for range/height scans. |
| `headers_by_payload` | Secondary index `[payload_hash:32][header_hash:32]`. |
| `payloads` | Block payload data with outputs keyed by `PayloadHash` (Zstd bottommost, 10-bit bloom). |
| `payload_data` | Raw payload transaction data without outputs (Zstd bottommost, 10-bit bloom). |
| `branch` | Canonical branch per chain `[chain:4][height:8] -> [hash:32][state:1][end_tx_id:8]`. |
| `branch_by_hash` | Reverse lookup `hash -> (chain, height)` on the canonical branch (10-bit bloom). |
| `cut` | Persisted latest network cut. |
| `transactions` | Transaction index `[chain:4][request_key:32] -> [height:8][position:8]` (10-bit bloom). |
| `tx_by_height` | Height-ordered transaction index `[chain:4][height:8][request_key:32]` for compaction and reorgs. |
| `refused` | Block hashes refused by Pact validation (10-bit bloom). |
| `provider_payloads` | Non-Pact payload provider blobs such as Revolution EVM/Minimal payloads (Zstd bottommost, 10-bit bloom). |

### Per-Chain Pact State (`chain-<id>/` — 3 Column Families)

Each Pact chain opens one `RocksDB` instance (`ChainDb`) shared lock-free between the chain's writer thread, concurrent `/local` snapshot readers (isolated from rare rewinds via `ReorgGate`), and non-blocking `Checkpoint` backups:

| Column Family | Key / Value Layout & Role |
| --- | --- |
| `rows` | Versioned Pact rows keyed by `[table_len:2][table_utf8][escaped_rowkey][0x00,0x00][!txid:8]`. Uses LZ4 + Zstd bottommost compression and a 10-bit **prefix bloom filter** over `[..len - 8]`, making point reads at any `txid` a single bloom-checked seek while preserving exact UTF-8 ascending order for `keys`. |
| `tx_index` | `[txid:8][row_prefix]` index enabling `O(rewound rows)` rewinds during reorgs and atomic `commit_scope` writes. |
| `tables` | `table_name_utf8 -> created_tx_id:8` user table creation metadata. |

## Importing a Haskell `chainweb-node` SQLite Snapshot

Because `mainnet01`, `testnet04`, and `testnet06` ran Pact 4 prior to their `pact5` forks, a node joins those networks by importing a snapshot of Haskell `chainweb-node`'s SQLite Pact databases (`<dir>/pact-v1-chain-<id>.sqlite`) at any height on or after the `pact5` fork.

`pactbox-chainweb-store` automatically detects both Haskell checkpointer schemas:
- **`chainweb-node` 3.2.1 (`BlockHistory`)**: Requires `--at <HEIGHT>` naming a block height present in every chain's `BlockHistory`.
- **Chainweb Revolution (`BlockHistory2` + `ConsensusState`)**: Reads `BlockHistory2` (validating payload hashes and parent context where present) and automatically picks the lowest consensus-final block height across all chains when `--at` is omitted.

The importer opens each SQLite database read-only inside a single read transaction—so the source Haskell node does not need to stop—streams all rows with `txid < endingtxid` directly into `chain-<id>/` in `WriteBatch` chunks (preserving raw legacy Pact 4 row bytes), verifies per-table row and distinct-key counts against the source, and decodes and rehashes every latest Pact 5 module.

```bash
pactbox-chainweb-node run \
  --chainweb-version mainnet01 \
  --database-directory /var/lib/pactbox-chainweb-node/mainnet01 \
  --snapshot /var/lib/chainweb-node/0/sqlite \
  --at 5700000 \
  --history 1000
```

:::tip Development Networks Start from Genesis
On networks whose genesis runs Pact 5 (`development`, `evm-development`, `evm-testnet`), omit `--snapshot` and `--at`. If mining is enabled with no peers configured, `pactbox-chainweb-node run` automatically enters standalone mining mode from genesis.
:::

## Hot Backups (Non-Blocking Hardlink Checkpoints)

Enable the backup API with `--enable-backup-api` (optionally `--backup-directory <DIR>`, defaulting to `<database-directory>/backups`). Backups run on Tokio's blocking pool using instant RocksDB `Checkpoint` hardlinks—live block validation, P2P sync, mining, and `/local` queries never pause.

```bash
# Trigger a full backup including per-chain Pact RocksDB state
BACKUP_ID=$(curl -sS -X POST "http://127.0.0.1:1848/chainweb/0.0/mainnet01/make-backup?backupPact")
echo "Started backup: $BACKUP_ID"

# Poll status: backup-in-progress | backup-done | backup-failed
curl -sS "http://127.0.0.1:1848/chainweb/0.0/mainnet01/check-backup/${BACKUP_ID}"
```

Omit `?backupPact` to checkpoint only `blocks/` (headers and payloads without Pact state). Each completed backup directory under `<backup-directory>/<BACKUP_ID>/` is a self-contained `pactbox-chainweb-node` database directory ready to boot directly.

## Offline Compaction & Fork Pruning

### Compaction (`compact`)

Stop the node and run `pactbox-chainweb-node compact` to drop historical state older than the network's safe retention depth (or `--depth <BLOCKS>` below the lowest chain head):

```bash
# Compact Pact historical rows only (default)
pactbox-chainweb-node compact \
  --chainweb-version mainnet01 \
  --database-directory /var/lib/pactbox-chainweb-node/mainnet01

# Compact Pact rows, old payloads/headers outside the SPV window, and old tx index entries
pactbox-chainweb-node compact \
  --chainweb-version mainnet01 \
  --database-directory /var/lib/pactbox-chainweb-node/mainnet01 \
  --compact-rocksdb \
  --compact-transaction-index \
  --depth 1000
```

| Flag | Description |
| --- | --- |
| `--no-compact-pact` | Keep per-chain Pact row history untouched. |
| `--compact-rocksdb` | Also drop old payloads and block headers outside the SPV validity window. |
| `--compact-transaction-index` | Also drop `transactions` / `tx_by_height` entries below the kept payloads and maximum TTL window. |
| `--depth <BLOCKS>` | Override the safe depth below the lowest chain head. |

### Startup Fork Pruning

Pass `--prune-chain-database` (or `chainweb.cuts.pruneChainDatabase`) to prune orphaned forks before opening the node's live services:
- `none` (default) — keep all fork headers and payloads.
- `headers` — drop unreachable fork headers.
- `headers-checked` — verify branch continuity before pruning fork headers.
- `full` — prune both stale fork headers and unreferenced payloads.

## Prometheus Metrics (`GET /metrics`)

The service API exposes Prometheus 0.0.4 text exposition metrics at `GET http://<service-interface>:<service-port>/metrics`. All durations are measured in whole integer microseconds.

| Metric Name | Type | Labels | Description |
| --- | --- | --- | --- |
| `chainweb_block_height` | `gauge` | `chain` | Height of the last block executed on each chain. |
| `chainweb_cut_height` | `gauge` | `chain` | Height of each chain's block in the cut currently followed. |
| `chainweb_blocks_refused_total` | `counter` | `chain` | Total blocks refused by Pact validation on each chain. |
| `chainweb_block_execution_microseconds` | `histogram` | `chain`, `le` | Block execution latency distribution in microseconds. Buckets: `1000`, `5000`, `10000`, `50000`, `100000`, `500000`, `1000000`, `5000000`, `+Inf` (plus `_sum` and `_count`). |
| `chainweb_mempool_pending` | `gauge` | `chain` | Number of transactions currently pending in each chain's mempool. |
| `chainweb_peers` | `gauge` | — | Number of peers known in the peer database. |
| `chainweb_peer_sessions` | `gauge` | — | Total active P2P sessions across all P2P networks. |
| `chainweb_http_requests_total` | `counter` | `api`, `status` | HTTP requests answered by the service and P2P APIs (`api="service"` or `"p2p"`, numeric HTTP `status`). |
| `chainweb_peer_requests_total` | `counter` | `result` | Outbound requests sent to peers (`result="sent"`) and refused by peers (`result="refused"`). |

Example PromQL alert for chain lag:

```text
(chainweb_cut_height - chainweb_block_height) > 5
```

## Related Guides

- [Production Operator Runbook](/chainweb/operators) — Hardened deployment, systemd, backups, monitoring alerts, and incident playbooks.
- [Revolution EVM (98 Chains & reth)](/chainweb/revolution-evm) — Run EVM chains 20–24 with embedded `reth` or external Engine API clients.
- [Chainweb Miner](/chainweb/miner) — Attach CPU, GPU, Stratum, or on-demand miners to `pactbox-chainweb-node`.
- [Chainweb Indexer](/chainweb/indexer) — Query your node via Kadena GraphQL and `chainweb-data` REST.
