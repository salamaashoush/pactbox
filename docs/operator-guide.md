# Chainweb Node Operator Guide

This guide covers building, bootstrapping, operating, monitoring, backing up, and hardening `pactbox-chainweb-node`, `pactbox-chainweb-miner`, and `pactbox-chainweb-indexer`.

## 1. Building or Installing

Install prebuilt release binaries with the installer or `pactup`:

```sh
curl -fsSL https://salamaashoush.github.io/pactbox/install.sh | sh -s -- -y
# or install/upgrade individual binaries:
pactup install --all latest
pactup --tool chainweb-node install latest
pactup --tool pactbox-chainweb-miner install latest
pactup --tool pactbox-chainweb-indexer install latest
```

Or build from source using the `production` profile (fat LTO, single codegen unit):

```sh
cargo build --profile production -p pactbox-chainweb-node -p pactbox-chainweb-miner -p pactbox-chainweb-indexer
```

Binaries are written to `target/production/`.

## 2. Storage Architecture & Hardware Sizing

Both block storage (`<db>/blocks/`) and per-chain Pact 5 state (`<db>/chain-<id>/`) run on RocksDB 11.8 with:

- Shared bounded LRU block cache and shared `WriteBufferManager` across all chains.
- LZ4 compression on upper levels and Zstd on the bottommost level.
- Prefix-bloom versioned Pact rows and lock-free `/local` reads over shared `Arc<ChainDb>`.
- Direct hardlink `Checkpoint` backups (completing in milliseconds without pausing block execution or serving).

Recommended sizing for 20-chain networks (`mainnet01`, `testnet06`):

| Role | CPU | RAM | Disk (NVMe SSD) |
| --- | --- | --- | --- |
| `testnet06` validating node | 4+ cores | 8–16 GB | 100+ GB |
| `mainnet01` validating node (post-Pact5 snapshot) | 8+ cores | 32 GB | 800+ GB |
| Validating node + in-node indexer | 8+ cores | 32–64 GB | 1+ TB |

## 3. Bootstrapping & Starting a Node

`pactbox-chainweb-node` executes Pact 5 blocks only (post-`pact5` fork). On networks with Pact 4 history (`mainnet01`, `testnet04`, `testnet06`), bootstrap from a post-fork Haskell SQLite snapshot or an existing RocksDB directory:

### Bootstrap from a Haskell SQLite snapshot

```sh
pactbox-chainweb-node run \
  --chainweb-version mainnet01 \
  --database-directory /var/lib/chainweb-node/mainnet01 \
  --snapshot /path/to/0/sqlite \
  --at 7507873 \
  --config-file /etc/chainweb/node.yaml
```

The node imports each chain's SQLite state directly into RocksDB (`chain-<id>/`), validates the cut against peers, and resumes executing blocks from `--at`.

Keep the node's `rocksDb` directory beside its `sqlite` directory, as in chainweb-node's own `0/` layout. Mainnet accepts cross-chain proofs up to 525,600 blocks old, and the import takes the headers they lead to from there, checking each by its hash. Without them, a block holding an older proof stops its chain with `history is too short`; the block is not refused, and importing again with the directory in place clears it.

The community's [compacted snapshots](https://snapshots.chainweb-community.org/) hold both directories (62 GB in December 2026). `--at` takes any height from the snapshot's SQLite compaction height to its last block; use the RocksDB compaction height the page lists, or later, so the whole proof window is there.

### Resume an existing RocksDB directory

```sh
pactbox-chainweb-node run --config-file /etc/chainweb/node.yaml
```

### Header/Payload Follower (no Pact execution)

```sh
pactbox-chainweb-node follow \
  --chainweb-version mainnet01 \
  --database-directory /var/lib/chainweb-node/mainnet01-follow
```

### Shadow Mode (parity verification beside a Haskell node)

Run side-by-side against a reference Haskell `chainweb-node` to verify block outputs, sampled `/poll` and `/local` responses, and refusal parity. Exits non-zero on the first diverging round:

```sh
pactbox-chainweb-node shadow \
  --config-file /etc/chainweb/node.yaml \
  --reference http://127.0.0.1:1849
```

## 4. Configuration

`pactbox-chainweb-node` reads Chainweb 3.2.1 YAML/JSON config files layered in order (`--config-file a.yaml --config-file b.yaml`), followed by CLI flags. Unknown or unsupported non-default keys are rejected at startup so no silent misconfiguration can occur.

Inspect the effective resolved configuration without starting the node:

```sh
pactbox-chainweb-node run --config-file /etc/chainweb/node.yaml --print-config
```

Minimal production YAML example (`/etc/chainweb/node.yaml`):

```yaml
chainweb:
  chainwebVersion: testnet06
  headerStream: true
  reintroTxs: true
  reorgLimit: 480
  gasLimitOfBlock: 150000
  minGasPrice: 1.0e-8
  p2p:
    peer:
      hostaddress:
        hostname: node.example.com
        port: 1789
      interface: 0.0.0.0
    maxPeerCount: 512
    maxSessionCount: 20
    sessionTimeout: 240
  serviceApi:
    interface: 127.0.0.1
    port: 1848
  throttling:
    global: 50
    mempool: 20
    putPeer: 11
  backup:
    api:
      enabled: false
    directory: /var/lib/chainweb-node/backups
  indexer:
    enabled: false
    database: /var/lib/chainweb-node/indexer.sqlite
    rest: false
databaseDirectory: /var/lib/chainweb-node/testnet06
logging:
  logger:
    log_level: info
```

`enableLocalTimeout: true` (`--enable-local-timeout True`) stops a `/local` call that runs longer than `localTimeout` microseconds (`--local-timeout`, default 2000000, two seconds as in chainweb-node 3.2.1); it answers `"Transaction timed out"`.

## 5. Mining

Enable mining coordination on the node:

```yaml
chainweb:
  mining:
    coordination:
      enabled: true
      limit: 1200
      miners:
        - account: "k:<your-ed25519-public-key>"
          public-keys: ["<your-ed25519-public-key>"]
          predicate: "keys-all"
```

Run `pactbox-chainweb-miner` against the node's service API (CPU, GPU, or Stratum):

```sh
pactbox-chainweb-miner \
  --node 127.0.0.1:1848 \
  --public-key <your-ed25519-public-key> \
  --worker cpu \
  --thread-count 8
```

Use `pactbox-chainweb-miner --generate-key` to create a fresh Ed25519 miner keypair.

## 6. Backups & Compaction

### Live Hot Backups (RocksDB Checkpoints)

Enable `chainweb.backup.api.enabled: true` only when the service API is bound to localhost or behind authenticated internal networking.

Start a non-blocking backup:

```sh
curl -X POST http://127.0.0.1:1848/chainweb/0.0/testnet06/make-backup
# Returns HTTP 202 with backup timestamp ID, e.g. 1764580000123456
```

Poll backup status:

```sh
curl http://127.0.0.1:1848/chainweb/0.0/testnet06/check-backup/1764580000123456
# backup-in-progress | backup-done | backup-failed
```

### Offline Compaction

Stop the node cleanly before compacting historical Pact state or pruning old payloads:

```sh
pactbox-chainweb-node compact \
  --config-file /etc/chainweb/node.yaml \
  --compact-rocksdb \
  --compact-transaction-index
```

Pass `--depth N` to control how many blocks below the lowest head remain uncompacted (defaults to the network's safe reorg depth).
`--compact-transaction-index` keeps the index for the two days a command's TTL can reach (5,760 blocks at 30-second blocks), since duplicate detection reads it; chainweb-node 3.2.1's tool cuts it at 2,000 blocks.

## 7. Native Indexer

Either enable the in-node indexer (`chainweb.indexer.enabled: true`) or run `pactbox-chainweb-indexer` standalone against any node's service API:

```sh
pactbox-chainweb-indexer \
  --chainweb-version testnet06 \
  --node http://127.0.0.1:1848 \
  --indexer-database /var/lib/chainweb-indexer/testnet06.sqlite \
  --service-interface 127.0.0.1 \
  --service-port 3000 \
  --enable-indexer-rest
```

- Pass `--from-genesis` to index pre-Pact 5 historical blocks starting at each chain's genesis height.
- Endpoints served:
  - `POST /graphql` & `GET /graphql` (Kadena GraphQL HTTP + `graphql-ws` subscriptions)
  - `GET /txs/...`, `/stats`, `/coins` (chainweb-data REST, when `--enable-indexer-rest` is set)
  - `GET /metrics` (Prometheus metrics)

## 8. Monitoring & Prometheus Alerting

Scrape `GET /metrics` on both the node (`:1848/metrics`) and standalone indexer (`:3000/metrics`).

Key node metrics:

- `chainweb_block_height{chain}` — last executed block height per chain
- `chainweb_cut_height{chain}` — latest followed cut height per chain
- `chainweb_blocks_refused_total{chain}` — Pact block validation refusals (alert on any increase on mainnet)
- `chainweb_block_execution_microseconds_bucket{chain,le}` — block execution latency histogram
- `chainweb_mempool_pending{chain}` — pending transactions per chain
- `chainweb_peers_known` / `chainweb_peers_active` — P2P peer table health

Key indexer metrics:

- `indexer_chain_head_height{chain}` and `indexer_chain_lag_blocks{chain}`
- `indexer_blocks_indexed_total`, `indexer_transactions_indexed_total`, `indexer_events_indexed_total`
- `indexer_reorgs_total`, `indexer_errors_total`

Recommended alerts:

- `chainweb_cut_height - chainweb_block_height > 20` for > 5m (node falling behind consensus)
- `increase(chainweb_blocks_refused_total[15m]) > 0` (consensus/execution mismatch)
- `indexer_chain_lag_blocks > 50` for > 5m (indexer stalled)

## 9. Network Security & Hardening

1. **Separate P2P and Service interfaces**:
   - Expose P2P (`chainweb.p2p.peer.hostaddress.port`, default `1789`, TLS) publicly.
   - Bind the Service API (`1848`) to `127.0.0.1` behind a TLS-terminating reverse proxy (nginx/Caddy/Envoy) if serving public `/local`/`/send` traffic.
   - **Never** expose `make-backup`, `check-backup`, `/mining/*`, or `/metrics` to the public internet.
2. **Keep throttling enabled**:
   - Leave `chainweb.throttling.global`, `mempool`, and `putPeer` configured to bound abusive peers and clients.
3. **Run as an unprivileged user**:
   - Use a dedicated `chainweb` system user with `0700` permissions on `databaseDirectory` and `backup.directory`.
4. **File descriptor limits**:
   - Set `LimitNOFILE=65536` in systemd units to accommodate RocksDB SST files across 20 chains plus P2P/HTTP sockets.
