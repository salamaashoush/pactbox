---
title: "Production Operator Runbook"
description: "Authoritative production runbook for operating pactbox-chainweb-node, Revolution EVM (embedded reth v2.12.1 & external Engine API), pactbox-chainweb-miner, and pactbox-chainweb-indexer: sizing, systemd hardening, snapshot import, shadow cutover, hot backups, offline compaction, Prometheus alerts, and incident playbooks."
---

# Production Operator Runbook

This runbook is an end-to-end operational manual for deploying, hardening, monitoring, backing up, upgrading, and troubleshooting `pactbox-chainweb-node`, Revolution EVM (`reth v2.12.1`), `pactbox-chainweb-miner`, and `pactbox-chainweb-indexer` in production.

For protocol internals and full flag matrices, pair this runbook with the [Chainweb Node Architecture](/chainweb/node), [Revolution EVM](/chainweb/revolution-evm), [Chainweb Miner](/chainweb/miner), and [Chainweb Indexer](/chainweb/indexer) guides.

## 1. Deployment Topologies & Hardware Sizing

Production deployments split public peer-to-peer traffic from private service, mining, backup, and metrics interfaces. Never expose the raw Service API port (`1848`) or standalone indexer port (`3000`) directly to the public internet; terminate TLS at a reverse proxy that allow-lists only public client paths.

```mermaid
flowchart TB
  Internet["Public Internet<br/>(Wallets, dApps, SDKs)"] -->|"HTTPS :443<br/>(Allow-listed Pact / GraphQL paths)"| Proxy["Reverse Proxy<br/>(nginx / Caddy)<br/>Blocks /make-backup, /check-backup, /mining, /metrics"]
  Peers["Chainweb P2P Network"] <-->|"TLS :1789<br/>(Peer-ID Pinned, Public)"| Node["pactbox-chainweb-node<br/>(User: chainweb)"]
  Proxy -->|"HTTP 127.0.0.1:1848"| Node
  Proxy -.->|"HTTP 127.0.0.1:3000<br/>(Optional Public GraphQL/REST)"| Indexer["pactbox-chainweb-indexer<br/>(SQLite WAL + FTS5)"]

  subgraph Host["Internal Host / Private VPC"]
    Node -->|"13 CFs (LZ4 + Zstd)"| BlocksDB[("RocksDB 10.4.2<br/>&lt;db&gt;/blocks/")]
    Node -->|"3 CFs per Chain"| ChainDB[("RocksDB 10.4.2<br/>&lt;db&gt;/chain-&lt;id&gt;/")]
    Node -.->|"In-Process Engine API<br/>(or HTTP+JWT :8551)"| EVM[("Embedded reth v2.12.1<br/>&lt;db&gt;/evm/chain-20..24/")]
    Miner["pactbox-chainweb-miner<br/>(CPU / GPU / Stratum)"] <-->|"HTTP 127.0.0.1:1848<br/>/mining/{work,solved,updates}"| Node
    Indexer -->|"Polls 127.0.0.1:1848<br/>(or In-Node Backend)"| Node
    Prom["Prometheus + Alertmanager"] -->|"GET 127.0.0.1:1848/metrics"| Node
    Prom -->|"GET 127.0.0.1:3000/metrics"| Indexer
  end
```

### Storage Engine & Memory Footprint

`pactbox-chainweb-node` stores both the block database (`<db>/blocks/`, **13 column families**) and every chain's Pact 5 state (`<db>/chain-<id>/`, **3 column families**: `rows`, `tx_index`, `tables`) on **RocksDB 10.4.2** (`librocksdb-sys 0.17.3+10.4.2`).

- **Bounded shared RocksDB memory**: Every RocksDB instance in a `Store` (`blocks/` plus all `chain-<id>/` databases) shares a single **128 MiB** LRU block cache and a **64 MiB** `WriteBufferManager` (`RocksBudget`), with LZ4 on upper levels, Zstd on the bottommost level, and 10-bit prefix bloom filters on `rows`.
- **Revolution EVM embedded `reth v2.12.1`**: When running 98-chain Revolution networks (`evm-testnet` or `evm-development`) with embedded `reth` on EVM chains `20–24`, all five chains share a single `EmbeddedRethRuntime` (one Tokio runtime and shared Rayon pools). Per-chain MDBX virtual address space is capped at **64 GiB** (`DEFAULT_MDBX_MAX_SIZE`), the cross-block state cache is **256 MiB** per chain (`DEFAULT_CROSS_BLOCK_CACHE_MB`, ~1.25 GiB across 5 chains), and `eth_getProof` keeps a **1,024-block** window (`DEFAULT_ETH_PROOF_WINDOW`). Each chain's MDBX store lives under `<db>/evm/chain-<id>/`.
- **Native indexer SQLite**: `pactbox-chainweb-indexer` (or in-node `chainweb.indexer.enabled: true`) configures `journal_mode = WAL`, a **64 MiB** page cache (`cache_size = -64000`), and **256 MiB** memory-mapped I/O (`mmap_size = 268435456`).

### Recommended Production Hardware Sizing

| Deployment Profile | Networks & Chains | CPU (Dedicated Cores) | RAM | Disk (NVMe SSD) | Notes |
| --- | --- | --- | --- | --- | --- |
| **Testnet Validating Node** | `testnet06` (20 Pact chains) | 4+ vCPU | 8–16 GB | 150+ GB NVMe | Suitable for staging, CI, and dApp integration testing. |
| **Mainnet Validating Node** | `mainnet01` (20 Pact chains, post-Pact 5 snapshot) | 8+ vCPU | 32 GB | 800 GB–1 TB NVMe | Leaves ample OS page cache for hot RocksDB SSTs and concurrent `/local` traffic. |
| **Mainnet Node + Indexer** | `mainnet01` + in-node or standalone `pactbox-chainweb-indexer` | 8–16 vCPU | 32–64 GB | 1.5–2 TB NVMe | Separate NVMe volumes (or dedicated host) recommended if serving heavy public GraphQL/FTS5 queries. |
| **98-Chain Revolution EVM Node** | `evm-testnet` (20 Pact + 5 embedded `reth v2.12.1` + 73 Minimal) | 16+ vCPU | 32–64 GB | 1.5–2 TB NVMe | Accounts for 5 MDBX stores under `<db>/evm/chain-20..24/` plus 20 Pact chains and 98-chain cut sync. |
| **Header/Payload Follower** | `mainnet01` (`pactbox-chainweb-node follow`) | 2–4 vCPU | 4–8 GB | 300+ GB NVMe | Stores `blocks/` only; no Pact execution or `chain-<id>/` state. |

:::tip Provision Headroom for Hot Backups & Compaction
Keep at least **30% free disk space** on the NVMe volume hosting `databaseDirectory` and `backup.directory`. Live RocksDB `Checkpoint` backups use hardlinks initially (near-zero immediate overhead), but SST files diverge as live compactions run until old checkpoints are pruned.
:::

## 2. Installing & Building Production Binaries

### Option A: Prebuilt Release Binaries via One-Shot Installer or `pactup`

Install `pactup` and all four PactBox binaries (`pact`, `chainweb-node`, `pactbox-chainweb-miner`, and `pactbox-chainweb-indexer`) in one step with the non-interactive installer, or install individual tools with `pactup` (see [Installation & Editor Setup](/getting-started/installation) and [CLI Reference](/reference/cli)):

```bash
# Non-interactive one-shot install of all PactBox binaries
curl --proto '=https' --tlsv1.2 -sSf https://salamaashoush.github.io/pactbox/install.sh | sh -s -- -y

# Or install/upgrade specific Chainweb binaries with pactup
pactup install --all latest
pactup --tool chainweb-node install latest
pactup --tool pactbox-chainweb-miner install latest
pactup --tool pactbox-chainweb-indexer install latest
```

Copy or symlink the installed binaries to `/usr/local/bin/` so systemd units execute a pinned, root-owned path:

```bash
sudo install -m 0755 "$(pactup --tool chainweb-node which)" /usr/local/bin/pactbox-chainweb-node
sudo install -m 0755 "$(pactup --tool pactbox-chainweb-miner which)" /usr/local/bin/pactbox-chainweb-miner
sudo install -m 0755 "$(pactup --tool pactbox-chainweb-indexer which)" /usr/local/bin/pactbox-chainweb-indexer
```

### Option B: Build Optimized Production Binaries from Source

Use Cargo's `production` profile (fat LTO, `codegen-units = 1`, inheriting `release` optimizations) to build all three binaries—including standalone `pactbox-chainweb-indexer`:

```bash
cargo build --profile production \
  -p pactbox-chainweb-node \
  -p pactbox-chainweb-miner \
  -p pactbox-chainweb-indexer
```

Optimized binaries are emitted to `target/production/`:

```bash
sudo install -m 0755 target/production/pactbox-chainweb-node /usr/local/bin/pactbox-chainweb-node
sudo install -m 0755 target/production/pactbox-chainweb-miner /usr/local/bin/pactbox-chainweb-miner
sudo install -m 0755 target/production/pactbox-chainweb-indexer /usr/local/bin/pactbox-chainweb-indexer
```

:::info Pact-Only Node Build (Without Embedded `reth`)
`pactbox-chainweb-node` enables the `evm` Cargo feature by default (linking `pactbox-chainweb-reth` / stock `reth v2.12.1`). For a smaller Pact-only binary on `mainnet01` or `testnet06` that does not need embedded `reth`, compile with `--no-default-features`:

```bash
cargo build --profile production -p pactbox-chainweb-node --no-default-features
```
:::

## 3. OS Tuning & Systemd Service Units

### Create a Dedicated System User & Directories

Never run `pactbox-chainweb-node` or `pactbox-chainweb-indexer` as `root`. Create an unprivileged `chainweb` system account and lock down data, backup, and config directories:

```bash
sudo useradd --system --home-dir /var/lib/chainweb-node --shell /usr/sbin/nologin chainweb

sudo install -d -o chainweb -g chainweb -m 0700 /var/lib/chainweb-node
sudo install -d -o chainweb -g chainweb -m 0700 /var/lib/chainweb-node/mainnet01
sudo install -d -o chainweb -g chainweb -m 0700 /var/lib/chainweb-node/backups
sudo install -d -o chainweb -g chainweb -m 0700 /var/lib/chainweb-indexer
sudo install -d -o root -g chainweb -m 0750 /etc/chainweb
```

Place configuration files in `/etc/chainweb/` owned by `root:chainweb` with mode `0640` (essential whenever YAML contains `engineJwtSecret` or private miner details):

```bash
sudo chown root:chainweb /etc/chainweb/node.yaml
sudo chmod 0640 /etc/chainweb/node.yaml
```

### Linux Kernel & Virtual Memory Tuning

RocksDB SST files across 20 chains plus P2P/HTTP sockets require elevated file-descriptor limits, and Revolution nodes running 5 embedded `reth` MDBX databases benefit from a higher `vm.max_map_count` and minimal swapping.

Write `/etc/sysctl.d/99-chainweb.conf`:

```ini
# Keep RocksDB block cache and MDBX mmap pages in RAM rather than swapping
vm.swappiness = 1

# Headroom for RocksDB + 5 embedded reth MDBX memory maps
vm.max_map_count = 262144

# Network socket buffers for P2P cut/mempool sync under load
net.core.somaxconn = 4096
net.ipv4.tcp_max_syn_backlog = 4096
```

Apply immediately:

```bash
sudo sysctl --system
```

Ensure clock synchronization (`chronyd` or `systemd-timesyncd`) is active and healthy. Chainweb transaction timestamps enforce a **95-second** future creation-time slop (`LENIENT_SLOP = 95`), and external Engine API JWT tokens carry an `iat` Unix timestamp that execution clients reject if host clocks drift by more than 60 seconds.

### `chainweb-node.service` (Systemd Unit)

Create `/etc/systemd/system/chainweb-node.service`. Adjust `MemoryMax` to roughly 80–85% of host RAM (for example `26G` on a 32 GB host, or `52G` on a 64 GB Revolution host) so the kernel OOM killer never starves SSH or system daemons while still allowing OS page caching:

```ini
[Unit]
Description=Chainweb Validating Node (pactbox-chainweb-node)
Documentation=https://salamaashoush.github.io/pactbox/chainweb/operators
After=network-online.target time-sync.target
Wants=network-online.target

[Service]
Type=simple
User=chainweb
Group=chainweb
WorkingDirectory=/var/lib/chainweb-node

# Validate layered config before starting (fail fast on bad keys or syntax)
ExecStartPre=/usr/local/bin/pactbox-chainweb-node run \
  --config-file /etc/chainweb/node.yaml \
  --print-config
ExecStart=/usr/local/bin/pactbox-chainweb-node run \
  --config-file /etc/chainweb/node.yaml

# Graceful stop & crash resilience
KillSignal=SIGTERM
TimeoutStopSec=60
Restart=on-failure
RestartSec=5

# Resource limits (65,536 FDs covers 20+ RocksDB instances + P2P/HTTP sockets)
LimitNOFILE=65536
MemoryMax=26G
MemorySwapMax=0

# Filesystem & privilege hardening
NoNewPrivileges=true
PrivateTmp=true
ProtectSystem=strict
ProtectHome=true
ReadWritePaths=/var/lib/chainweb-node

StandardOutput=journal
StandardError=journal
SyslogIdentifier=chainweb-node

[Install]
WantedBy=multi-user.target
```

:::info Signal Handling & Crash Safety
RocksDB commits every block's state and branch updates in atomic `WriteBatch` operations backed by its write-ahead log (`WAL`), and `pactbox-chainweb-indexer` uses SQLite `WAL` mode. Sending `SIGTERM` (`systemctl stop chainweb-node`) cleanly terminates the process and releases RocksDB's `LOCK` files without corrupting committed state; always wait for `systemctl stop` to complete before running offline `compact` or filesystem restores.
:::

### `chainweb-indexer.service` (Standalone Indexer Systemd Unit)

If you run `pactbox-chainweb-indexer` as a dedicated process rather than enabling the in-node indexer (`chainweb.indexer.enabled: true`), create `/etc/systemd/system/chainweb-indexer.service`:

```ini
[Unit]
Description=Chainweb Native GraphQL & REST Indexer (pactbox-chainweb-indexer)
After=network-online.target chainweb-node.service
Wants=network-online.target

[Service]
Type=simple
User=chainweb
Group=chainweb
WorkingDirectory=/var/lib/chainweb-indexer

ExecStart=/usr/local/bin/pactbox-chainweb-indexer \
  --chainweb-version mainnet01 \
  --node http://127.0.0.1:1848 \
  --indexer-database /var/lib/chainweb-indexer/mainnet01.sqlite \
  --service-interface 127.0.0.1 \
  --service-port 3000 \
  --enable-indexer-rest

KillSignal=SIGTERM
TimeoutStopSec=30
Restart=on-failure
RestartSec=5

LimitNOFILE=65536
MemoryMax=8G

NoNewPrivileges=true
PrivateTmp=true
ProtectSystem=strict
ProtectHome=true
ReadWritePaths=/var/lib/chainweb-indexer

StandardOutput=journal
StandardError=journal
SyslogIdentifier=chainweb-indexer

[Install]
WantedBy=multi-user.target
```

Enable and reload systemd:

```bash
sudo systemctl daemon-reload
sudo systemctl enable chainweb-node.service
# Optional, if running standalone indexer:
sudo systemctl enable chainweb-indexer.service
```

## 4. Bootstrapping & Syncing Strategies

Choose the bootstrap path that matches your target network and starting artifacts.

### Strategy A: Haskell `chainweb-node` 3.2.1 SQLite Snapshot (`mainnet01` / `testnet06`)

Because `mainnet01`, `testnet04`, and `testnet06` ran Pact 4 prior to their `pact5` forks, `pactbox-chainweb-node` joins those networks from a post-`pact5` Haskell SQLite directory containing `pact-v1-chain-0.sqlite` through `pact-v1-chain-19.sqlite` (typically `<haskell-db>/0/sqlite/`).

The importer opens each SQLite file **read-only in a single read transaction**—so your existing Haskell `chainweb-node` does not need to stop—streams every row with `txid < endingtxid` into RocksDB 10.4.2 (`chain-<id>/`) preserving raw Pact 4 legacy bytes, verifies row and distinct-key counts per table, decodes and rehashes every latest Pact 5 module, and fetches `--history` headers (default `1000`) below `--at` from peers for SPV proof continuity.

Run the one-time import as the `chainweb` user (specify `--at` for 3.2.1 snapshots, choosing a block height every chain's `BlockHistory` has reached):

```bash
sudo -u chainweb /usr/local/bin/pactbox-chainweb-node run \
  --config-file /etc/chainweb/node.yaml \
  --snapshot /var/lib/haskell-chainweb/0/sqlite \
  --at 5700000 \
  --history 1000
```

Once the logs print `chain <id> imported at 5700000 ...` for all 20 chains and blocks begin advancing, stop the foreground command (`Ctrl-C`) and hand over to `sudo systemctl start chainweb-node`. Subsequent starts resume automatically from the RocksDB directory—never pass `--snapshot` again once imported.

### Strategy B: Revolution `BlockHistory2` + `ConsensusState` Import (`evm-testnet` / `evm-development`)

On Chainweb Revolution networks (`evm-testnet` and `evm-development`), Haskell nodes migrate from `BlockHistory` to `BlockHistory2` + `ConsensusState`. `pactbox-chainweb-store` detects `BlockHistory2` automatically, verifies recorded payload hashes and parent context (`ctxData`), and **automatically selects the lowest consensus-final height across all chains when `--at` is omitted**:

```bash
sudo -u chainweb /usr/local/bin/pactbox-chainweb-node run \
  --config-file /etc/chainweb/evm-testnet.yaml \
  --snapshot /var/lib/revolution-haskell/0/sqlite \
  --enable-evm
```

:::tip Starting Revolution or Devnets from Genesis
Because `development`, `evm-development`, and `evm-testnet` run Pact 5 from genesis, you can also start a fresh node directly from height `0` with no `--snapshot` and no `--at`. Pass `--enable-evm` (or configure `chainweb.payloadProviders` in YAML) to launch embedded `reth v2.12.1` on EVM chains `20–24`, or `--disable-evm` to follow EVM headers only.
:::

### Strategy C: Resuming an Existing RocksDB 10.4.2 Directory

When `databaseDirectory` already contains a populated `blocks/` store (13 column families) and per-chain `chain-<id>/` stores (3 column families each), `pactbox-chainweb-node` detects the stored cut and resumes automatically:

```bash
sudo systemctl start chainweb-node
journalctl -u chainweb-node -f
```

On startup you will see `following from cut at heights ... (Stored)` followed by per-round `executed N blocks, every outputs hash the block's`.

### Strategy D: Header/Payload-Only Follower (`follow`)

To mirror headers and payloads into `blocks/` without running Pact execution (useful for archival mirrors, block-header feeds, or pre-warming `blocks/` before a snapshot):

```bash
pactbox-chainweb-node follow \
  --chainweb-version mainnet01 \
  --database-directory /var/lib/chainweb-node/mainnet01-follow \
  --from 5700000
```

Omit `--from` to begin at the peers' current tip, or add `--max-height <H>` to exit cleanly once every chain reaches height `H`.

## 5. Zero-Risk Cutover with `shadow` Mode

Before routing live wallet, exchange, miner, or indexer traffic to `pactbox-chainweb-node`, prove bit-exact consensus and API parity against your existing Haskell `chainweb-node` 3.2.1 using the built-in `shadow` subcommand.

### What `shadow` Verifies on Every Round

1. **Confirmed block header & payload parity**: Waits **6 confirmations** below the reference node's head (avoiding false positives from tip reorgs) and compares up to **1,000 blocks per chain per round**, verifying identical header hashes, payload hashes, and outputs hashes (pinpointing either `the coinbase` or the exact failing transaction index and request key on mismatch).
2. **Sampled `/poll` parity**: Samples `--polls` request keys per chain per round (default `4`) from compared blocks and asserts identical HTTP status codes and JSON bodies from both nodes.
3. **`/local` execution parity**: Runs both an automatic `(coin.details ...)` query for a recently observed sender on each chain and every custom command file passed via `--local <FILE>` (`.json` command or request YAML) at the exact same block height using `rewindDepth`.
4. **Refusal parity**: Any block refused by `pactbox-chainweb-node`'s Pact service that exists on the reference node triggers an immediate divergence report showing the reference's outputs.
5. **Fail-fast exit**: Transient single-round races are retried once after 500 ms; any genuine divergence prints the exact JSON path (for example `.k.result.data[1]`) and exits non-zero.

### Running a Shadow Soak Test

Suppose your existing Haskell `chainweb-node` serves its Service API on `http://127.0.0.1:1849` and your new `pactbox-chainweb-node` binds its Service API to `127.0.0.1:1848` (and P2P to a distinct port such as `1790`):

```bash
sudo -u chainweb /usr/local/bin/pactbox-chainweb-node shadow \
  --config-file /etc/chainweb/node.yaml \
  --service-port 1848 \
  --p2p-port 1790 \
  --snapshot /var/lib/haskell-chainweb/0/sqlite \
  --at 5700000 \
  --reference http://127.0.0.1:1849 \
  --polls 8 \
  --local /etc/chainweb/shadow-queries/coin-supply.yaml \
  --every 15
```

Watch for steady confirmation logs:

```text
shadow: no divergence: 1420 blocks, 160 polled request keys, 80 local queries
```

### Production Cutover Checklist

1. **Soak in `shadow` mode** for at least 24 hours (or across a fixed target range with `--max-height <H>`). Confirm zero divergences and stable `chainweb_block_execution_microseconds` latency.
2. **Stop `shadow` cleanly** (`Ctrl-C` / `SIGTERM`), switch `node.yaml` to the production P2P port (`1789`), and start `chainweb-node.service` in normal `run` mode on `127.0.0.1:1848`.
3. **Verify health metrics** on `http://127.0.0.1:1848/metrics`: `chainweb_cut_height - chainweb_block_height == 0` across all chains and `chainweb_blocks_refused_total == 0`.
4. **Drain and switch upstreams**: Point your reverse proxy, `pactbox-chainweb-miner`, and `pactbox-chainweb-indexer` from `:1849` to `:1848`.
5. **Keep the Haskell node warm for 24–48 hours** as an instant rollback target before decommissioning it.

## 6. Layered Configuration & Hardening

### Layered Loading & Fail-Fast Validation

`pactbox-chainweb-node` builds its effective configuration in strict precedence order:

1. Built-in `chainweb-node` 3.2.1 defaults (`defaults.yaml`) plus PactBox extensions (`chainweb.localTimeout`, `chainweb.indexer`, `chainweb.payloadProviders`, in-node mining schedule).
2. Each `--config-file` argument, applied left-to-right (`--config-file base.yaml --config-file prod-overrides.yaml`). Scalar fields replace earlier values; `chainweb.p2p.peers`, `chainweb.mining.coordination.miners`, and `logging.filter.rules` **accumulate** across files; `chainweb.payloadProviders` merges per chain (`null` disables a chain).
3. CLI flags (highest precedence).

**Fail-fast safety rules**:
- Any `chainweb-node` 3.2.1 key that `pactbox-chainweb-node` does not act on **must remain at its default**—changing an unsupported key causes startup to fail immediately with `not supported other than at chainweb-node's default: <key>`, preventing silent misconfiguration.
- Completely unrecognized keys outside `chainweb-node`'s schema are logged as warnings and ignored.
- Always dry-validate changes before restarting production:

```bash
pactbox-chainweb-node run \
  --config-file /etc/chainweb/base.yaml \
  --config-file /etc/chainweb/mainnet01.yaml \
  --print-config
```

:::info Automatic Secret Masking on `GET /config`
The P2P API's `GET /config` endpoint automatically redacts sensitive fields before responding: `certificateChain`, `certificateChainFile`, `key`, `keyFile`, `mining.coordination.miners`, `mining.nodeMining.miner`, `backup`, `payloadProviders.default.redeemAccount`, and EVM `engineJwtSecret` (masked to 64 zeros) and `minerAddress` (`null`).
:::

### Complete Production `/etc/chainweb/node.yaml`

```yaml
databaseDirectory: /var/lib/chainweb-node/mainnet01

chainweb:
  chainwebVersion: mainnet01
  headerStream: true
  reintroTxs: true
  reorgLimit: 480
  gasLimitOfBlock: 150000
  minGasPrice: 1.0e-8

  # Protect service workers from pathological /local scripts (default 2,000,000 us = 2s)
  enableLocalTimeout: true
  localTimeout: 2000000

  cuts:
    # Options: none | headers | headers-checked | full
    pruneChainDatabase: none

  p2p:
    peer:
      hostaddress:
        hostname: node.example.com
        port: 1789
      interface: "0.0.0.0"
    maxPeerCount: 512
    maxSessionCount: 20
    sessionTimeout: 240
    ignoreBootstrapNodes: false
    peers: []

  mempoolP2p:
    enabled: true
    configuration:
      maxSessionCount: 6
      pollInterval: 30
      sessionTimeout: 300

  # Bind Service API strictly to loopback; terminate public TLS at nginx/Caddy
  serviceApi:
    interface: "127.0.0.1"
    port: 1848

  # Keep throttling active to bound abusive P2P peers
  throttling:
    global: 50
    mempool: 20
    putPeer: 11

  # Enable only when serviceApi is localhost-only or on a private management VLAN
  backup:
    api:
      enabled: true
    directory: /var/lib/chainweb-node/backups

  # Optional: enable in-node GraphQL + chainweb-data REST on :1848
  # Leave false if running standalone pactbox-chainweb-indexer on :3000
  indexer:
    enabled: false
    database: /var/lib/chainweb-node/index.sqlite
    rest: false

  # Optional: enable only on mining coordinator nodes (keep /mining/* private!)
  mining:
    coordination:
      enabled: false
      limit: 1200
      payloadRefreshDelay: 15000000
      updateStreamLimit: 2000
      updateStreamTimeout: 240
      miners: []

logging:
  backend:
    handle: stdout
    format: json
    color: false
  logger:
    log_level: info
  filter:
    default: info
    rules: []
```

:::info Haskell Boolean Flag Syntax for `--enable-local-timeout`
When setting `enableLocalTimeout` via the CLI rather than YAML, `pactbox-chainweb-node` mirrors Haskell `chainweb-node`'s `option auto` parser and requires capitalized `True` or `False`:

```bash
pactbox-chainweb-node run --config-file /etc/chainweb/node.yaml --enable-local-timeout True --local-timeout 2000000
```
:::

### Reverse-Proxy Hardening (nginx & Caddy)

With `serviceApi.interface: "127.0.0.1"`, expose only the public Pact API endpoints (`/chainweb/0.0/<ver>/chain/<id>/pact/api/v1/{local,send,poll,listen,spv}`)—and explicitly deny `/make-backup`, `/check-backup/*`, `/mining/*`, and `/metrics`.

#### nginx Example (`/etc/nginx/sites-available/chainweb.conf`)

```nginx
upstream chainweb_service {
    server 127.0.0.1:1848;
    keepalive 32;
}

server {
    listen 443 ssl http2;
    server_name api.chainweb.example.com;

    ssl_certificate     /etc/letsencrypt/live/api.chainweb.example.com/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/api.chainweb.example.com/privkey.pem;

    # Hard-block internal operational, mining, backup, and metrics routes
    location ~ ^/metrics$ { return 403; }
    location ~ ^/chainweb/0\.0/[^/]+/make-backup$ { return 403; }
    location ~ ^/chainweb/0\.0/[^/]+/check-backup/ { return 403; }
    location ~ ^/chainweb/0\.0/[^/]+/mining/ { return 403; }

    # Allow public Pact v1 API (local, send, poll, listen, spv)
    location ~ ^/chainweb/0\.0/mainnet01/chain/[0-9]+/pact/api/v1/(local|send|poll|listen|spv)$ {
        proxy_pass http://chainweb_service;
        proxy_http_version 1.1;
        proxy_set_header Connection "";
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_read_timeout 30s;
        client_max_body_size 2m;
    }

    # Optional: expose read-only /info and /cut
    location ~ ^/(info|chainweb/0\.0/mainnet01/cut)$ {
        proxy_pass http://chainweb_service;
        proxy_http_version 1.1;
        proxy_set_header Connection "";
    }

    # Deny everything else by default
    location / {
        return 404;
    }
}
```

#### Caddy Example (`/etc/caddy/Caddyfile`)

```text
api.chainweb.example.com {
    @forbidden {
        path /metrics
        path /chainweb/0.0/*/make-backup
        path /chainweb/0.0/*/check-backup/*
        path /chainweb/0.0/*/mining/*
    }
    respond @forbidden 403

    @pact_public {
        path_regexp ^/chainweb/0\.0/mainnet01/chain/[0-9]+/pact/api/v1/(local|send|poll|listen|spv)$
    }
    handle @pact_public {
        reverse_proxy 127.0.0.1:1848
    }

    @node_meta {
        path /info /chainweb/0.0/mainnet01/cut
    }
    handle @node_meta {
        reverse_proxy 127.0.0.1:1848
    }

    handle {
        respond 404
    }
}
```

## 7. Live Hot Backups, Restore Drills & Offline Compaction

### Live Hot Backups (RocksDB Hardlink Checkpoints)

When `chainweb.backup.api.enabled: true` is set, `POST /chainweb/0.0/<ver>/make-backup` creates a consistent point-in-time snapshot on Tokio's blocking pool using native RocksDB `Checkpoint` hardlinks—**without closing any database or pausing block execution, P2P sync, mining, or `/local` reads**.

1. **Trigger a full backup** (include `?backupPact` to checkpoint both `blocks/` and every running `chain-<id>/`; omit `?backupPact` to back up `blocks/` only):

```bash
BACKUP_ID=$(curl -sS -X POST "http://127.0.0.1:1848/chainweb/0.0/mainnet01/make-backup?backupPact")
echo "Backup ID: ${BACKUP_ID}"
# HTTP 202 Accepted -> microsecond epoch timestamp, e.g. 1764580000123456
```

If a backup is already running, a concurrent `POST` returns HTTP `202` with the in-progress backup's ID rather than starting a second overlapping job.

2. **Poll backup completion**:

```bash
while true; do
  STATUS=$(curl -sS "http://127.0.0.1:1848/chainweb/0.0/mainnet01/check-backup/${BACKUP_ID}")
  echo "$(date -u +%FT%TZ) status=${STATUS}"
  [ "${STATUS}" = "backup-done" ] && break
  [ "${STATUS}" = "backup-failed" ] && exit 1
  sleep 5
done
```

:::warning Backup Failure Status Parity Quirk
Matching Haskell `chainweb-node` 3.2.1's backup API behavior, a failed backup writes `backup-failed` to `<backup-dir>/<id>/0/status` rather than `<backup-dir>/<id>/status`, so `GET check-backup/<id>` can continue returning `backup-in-progress` after an error. In automated cron scripts, always enforce an upper timeout and inspect `journalctl -u chainweb-node` (target `backup`) or check for `<backup-dir>/<id>/0/status` if a backup runs unexpectedly long.
:::

3. **Ship off-host and prune local checkpoints**:

Because RocksDB checkpoints hardlink immutable SST files inside the same filesystem, copy the completed backup directory off-host and then delete old local checkpoint directories so RocksDB compaction can reclaim disk space:

```bash
# Replicate off-host (use --copy-links / normal rsync without -H across hosts)
rsync -a --delete \
  "/var/lib/chainweb-node/backups/${BACKUP_ID}/" \
  "backup-host:/srv/backups/chainweb-mainnet01/${BACKUP_ID}/"

# Remove local checkpoints older than 2 days after verifying off-host transfer
find /var/lib/chainweb-node/backups -mindepth 1 -maxdepth 1 -type d -mtime +2 -exec rm -rf {} +
```

### Restore Drill Procedure

Every completed `?backupPact` checkpoint directory (`<backup-dir>/<id>/`) is itself a valid, self-contained `pactbox-chainweb-node` `databaseDirectory` containing `blocks/` and `chain-0/` through `chain-19/`. Test restores regularly on a staging host:

```bash
# 1. Stop the target node cleanly
sudo systemctl stop chainweb-node

# 2. Move aside the old store (keep until restored node catches up)
sudo mv /var/lib/chainweb-node/mainnet01 /var/lib/chainweb-node/mainnet01.prev

# 3. Restore from the verified checkpoint (remove the backup status file)
sudo mkdir -p /var/lib/chainweb-node/mainnet01
sudo rsync -a --exclude='status' \
  /srv/backups/chainweb-mainnet01/1764580000123456/ \
  /var/lib/chainweb-node/mainnet01/

# 4. Fix ownership and permissions
sudo chown -R chainweb:chainweb /var/lib/chainweb-node/mainnet01
sudo chmod 0700 /var/lib/chainweb-node/mainnet01

# 5. Start the node and confirm cut progress
sudo systemctl start chainweb-node
journalctl -u chainweb-node -f
```

### Offline Compaction (`compact`) & Startup Fork Pruning

Over time, full historical Pact state and payloads accumulate on disk. Always **stop `chainweb-node.service`** before running offline compaction (RocksDB holds an exclusive `LOCK` file while running):

```bash
sudo systemctl stop chainweb-node

sudo -u chainweb /usr/local/bin/pactbox-chainweb-node compact \
  --config-file /etc/chainweb/node.yaml \
  --compact-rocksdb \
  --compact-transaction-index

sudo systemctl start chainweb-node
```

#### Compaction Retention Mechanics

| Flag | Default | What It Compacts / Retains |
| --- | --- | --- |
| *(default)* | enabled | Compacts per-chain Pact rows (`chain-<id>/`) below the target height, keeping only each key's latest value as of `target` so state at `target` and all higher blocks reads identically. Disable with `--no-compact-pact`. |
| `--depth <N>` | `max(reorgLimit, 1000)` on `mainnet01`/`testnet04`; `reorgLimit` (`480`) elsewhere | Sets `target = lowest_head - depth`. Never compacts within `reorgLimit` unless explicitly overridden, so the node can still rewind any legal fork. |
| `--compact-rocksdb` | off | Drops block payloads more than **2,000 blocks** below `target` (`keep = 2000`), and drops block headers outside the network's SPV proof validity window. |
| `--compact-transaction-index` | off | Drops `transactions` / `tx_by_height` entries below `target - max(2000, ttl_blocks)`. On 30-second Chainweb networks, `ttl_blocks` is **5,760 blocks** (the full 2-day `MAX_TTL` window). |

:::tip Why PactBox Keeps 5,760 Blocks in the Transaction Index (vs. Haskell's 2,000)
Duplicate transaction detection reads the transaction index across a transaction's entire maximum 2-day TTL (**5,760 blocks** at 30-second block delay). Haskell `chainweb-node` 3.2.1's `compact` tool cuts the transaction index at 2,000 blocks, which can cause a compacted node to accept a replayed command that peers refuse. `pactbox-chainweb-node compact --compact-transaction-index` automatically retains the full 5,760-block TTL window.
:::

#### Startup Fork Pruning

To remove orphaned stale fork headers (and optionally unreferenced payloads) on startup before services open, set `chainweb.cuts.pruneChainDatabase` in YAML or pass `--prune-chain-database`:

- `none` *(default)* — no fork pruning at startup.
- `headers` — deletes unreachable fork headers below three graph diameters of the head.
- `headers-checked` — additionally verifies every kept header and payload.
- `full` — deletes stale fork headers and all payloads no remaining header references.

## 8. Observability, Exact Prometheus Metrics & Alerting Rules

Both `pactbox-chainweb-node` (`GET http://127.0.0.1:1848/metrics`) and standalone `pactbox-chainweb-indexer` (`GET http://127.0.0.1:3000/metrics`) expose Prometheus 0.0.4 text metrics natively with zero sidecar exporters. All latencies are recorded in whole integer microseconds.

### Node Metrics (`pactbox-chainweb-node` — 9 Metric Families)

| Metric Name | Type | Labels | Meaning |
| --- | --- | --- | --- |
| `chainweb_block_height` | `gauge` | `chain` | Height of the last block executed on each chain. |
| `chainweb_cut_height` | `gauge` | `chain` | Height of each chain's block in the cut the node currently follows. |
| `chainweb_blocks_refused_total` | `counter` | `chain` | Total blocks refused by Pact validation, by chain. **Must stay 0 on healthy mainnet/testnet.** |
| `chainweb_block_execution_microseconds` | `histogram` | `chain`, `le` | Block execution duration in microseconds. Buckets: `1000`, `5000`, `10000`, `50000`, `100000`, `500000`, `1000000`, `5000000`, `+Inf` (plus `_sum` and `_count`). |
| `chainweb_mempool_pending` | `gauge` | `chain` | Transactions currently pending in each chain's mempool. |
| `chainweb_peers` | `gauge` | — | Total peers known in the P2P peer database. |
| `chainweb_peer_sessions` | `gauge` | — | Total active sessions open with peers across all P2P networks. |
| `chainweb_http_requests_total` | `counter` | `api`, `status` | Requests answered by the service and P2P APIs (`api="service"` or `api="p2p"`, numeric HTTP `status`). |
| `chainweb_peer_requests_total` | `counter` | `result` | Outbound requests sent to peers (`result="sent"`) and refused by peers (`result="refused"`). |

### Indexer Metrics (`pactbox-chainweb-indexer` — 9 Metric Families)

| Metric Name | Type | Labels | Meaning |
| --- | --- | --- | --- |
| `indexer_blocks_indexed_total` | `counter` | — | Total canonical blocks committed to SQLite. |
| `indexer_transactions_indexed_total` | `counter` | — | Total canonical transactions indexed. |
| `indexer_events_indexed_total` | `counter` | — | Total Pact events indexed. |
| `indexer_reorgs_total` | `counter` | — | Total chain reorganisations unwound via `ON DELETE CASCADE`. |
| `indexer_balance_refreshes_total` | `counter` | — | Total lazy account balance refreshes completed. |
| `indexer_errors_total` | `counter` | — | Total transient writer errors encountered. |
| `indexer_uptime_seconds` | `gauge` | — | Seconds elapsed since the indexer started. |
| `indexer_chain_head_height` | `gauge` | `chain` | Latest indexed block height per chain. |
| `indexer_chain_lag_blocks` | `gauge` | `chain` | Blocks behind the source node's head per chain. |

### Prometheus Scrape Configuration

```yaml
scrape_configs:
  - job_name: chainweb-node
    scrape_interval: 15s
    static_configs:
      - targets: ["127.0.0.1:1848"]
        labels:
          network: mainnet01

  - job_name: chainweb-indexer
    scrape_interval: 15s
    static_configs:
      - targets: ["127.0.0.1:3000"]
        labels:
          network: mainnet01
```

### Ready-to-Use Prometheus Alert Rules (`/etc/prometheus/rules/chainweb.yaml`)

```yaml
groups:
  - name: chainweb-node-alerts
    interval: 30s
    rules:
      - alert: ChainwebNodeDown
        expr: up{job="chainweb-node"} == 0
        for: 1m
        labels:
          severity: critical
        annotations:
          summary: "pactbox-chainweb-node scrape target is down ({{ $labels.instance }})"
          description: "Prometheus cannot scrape /metrics on {{ $labels.instance }} for > 1 minute."

      - alert: ChainwebBlockExecutionLag
        expr: (chainweb_cut_height - chainweb_block_height) > 20
        for: 5m
        labels:
          severity: warning
        annotations:
          summary: "Chain {{ $labels.chain }} execution lagging behind followed cut"
          description: "Chain {{ $labels.chain }} on {{ $labels.instance }} is {{ $value }} blocks behind its followed cut."

      - alert: ChainwebCutStalled
        expr: increase(chainweb_cut_height[10m]) == 0
        for: 5m
        labels:
          severity: critical
        annotations:
          summary: "Chain {{ $labels.chain }} cut height has not advanced"
          description: "No new cut height recorded on chain {{ $labels.chain }} for 15 minutes. Check P2P peering and disk health."

      - alert: ChainwebBlocksRefused
        expr: increase(chainweb_blocks_refused_total[15m]) > 0
        for: 0m
        labels:
          severity: critical
        annotations:
          summary: "Pact refused one or more blocks on chain {{ $labels.chain }}"
          description: "{{ $value }} block(s) refused on chain {{ $labels.chain }}. Investigate immediately for consensus mismatch or snapshot corruption."

      - alert: ChainwebLowPeerCount
        expr: chainweb_peers < 5 or chainweb_peer_sessions == 0
        for: 5m
        labels:
          severity: warning
        annotations:
          summary: "Low P2P connectivity on {{ $labels.instance }}"
          description: "Known peers={{ $value }} or zero active P2P sessions for 5 minutes."

      - alert: ChainwebHighPeerRefusalRatio
        expr: |
          rate(chainweb_peer_requests_total{result="refused"}[5m])
          / clamp_min(rate(chainweb_peer_requests_total{result="sent"}[5m]), 1) > 0.25
        for: 10m
        labels:
          severity: warning
        annotations:
          summary: "High outbound P2P request refusal ratio"
          description: "More than 25% of outbound peer requests are being refused; inspect throttling or firewall rules."

      - alert: ChainwebSlowBlockExecution
        expr: |
          histogram_quantile(
            0.99,
            sum by (le, chain, instance) (rate(chainweb_block_execution_microseconds_bucket[5m]))
          ) > 1000000
        for: 10m
        labels:
          severity: warning
        annotations:
          summary: "p99 block execution exceeds 1 second on chain {{ $labels.chain }}"
          description: "p99 block execution latency is {{ $value }} us. Check NVMe I/O saturation and CPU contention."

      - alert: ChainwebServiceApi5xxSpike
        expr: sum by (instance) (rate(chainweb_http_requests_total{api="service",status=~"5.."}[5m])) > 1
        for: 5m
        labels:
          severity: warning
        annotations:
          summary: "Elevated HTTP 5xx rate on Chainweb Service API"
          description: "Service API returning > 1 HTTP 5xx/sec on {{ $labels.instance }}."

  - name: chainweb-indexer-alerts
    interval: 30s
    rules:
      - alert: ChainwebIndexerLag
        expr: indexer_chain_lag_blocks > 50
        for: 5m
        labels:
          severity: warning
        annotations:
          summary: "Indexer lagging on chain {{ $labels.chain }}"
          description: "Indexer is {{ $value }} blocks behind source head on chain {{ $labels.chain }}."

      - alert: ChainwebIndexerWriterErrors
        expr: increase(indexer_errors_total[10m]) > 5
        for: 2m
        labels:
          severity: warning
        annotations:
          summary: "Indexer encountering repeated writer errors"
          description: "{{ $value }} writer errors in the last 10 minutes. Check node connectivity and SQLite disk space."
```

## 9. Production Troubleshooting Playbook

### Quick Triage Matrix

| Symptom / Alert | First Metric / Log Check | Likely Root Cause | Immediate Action |
| --- | --- | --- | --- |
| **Cut lag / slow sync** | `chainweb_cut_height - chainweb_block_height`, `chainweb_peers`, `chainweb_peer_sessions` | Blocked TCP `:1789`, stale bootstrap peers, or NVMe I/O bottleneck | Verify outbound/inbound TLS `:1789`, check `iostat -xz 1`, add healthy `chainweb.p2p.peers` |
| **`chainweb_blocks_refused_total > 0`** | `journalctl -u chainweb-node \| grep -i refused` | Corrupt/mismatched snapshot import, clock skew, or consensus bug | Isolate node from traffic, capture refused block hash & logs, verify against reference with `shadow` |
| **RocksDB `LOCK` contention** | `IO error: While lock file: .../LOCK: Resource temporarily unavailable` | Overlapping `pactbox-chainweb-node` or `compact` process | Run `sudo fuser -v /var/lib/chainweb-node/*/blocks/LOCK`; stop duplicate process |
| **`/local` returns `"Transaction timed out"`** | `chainweb_http_requests_total{api="service"}`, `localTimeout` | Heavy Pact script or deep `rewindDepth` exceeding 2s budget | Profile Pact query, optimize table scans, or raise `chainweb.localTimeout` on dedicated RPC nodes |
| **`/send` mempool rejections** | HTTP 400 response body (`InsertError`) | Expired TTL, clock skew (`> 95s`), low gas price, badlisted/duplicate tx | Inspect exact `InsertError` string below and fix caller/clock |
| **EVM Engine API / `reth` startup failure** | `journalctl -u chainweb-node` (`target="evm"`) | Binary built without `evm` feature, JWT hex mismatch (HTTP 401), clock drift, or MDBX lock | Verify `engineJwtSecret` (64 hex chars), NTP sync, `vm.max_map_count`, and single process ownership |
| **Indexer stalled or reorg errors** | `indexer_chain_lag_blocks`, `indexer_errors_total`, `indexer_reorgs_total` | Node unreachable, SQLite disk full, or deep reorg past compacted blocks | Check node health and disk space; if source pruned below fork, rebuild index SQLite cleanly |

---

### Playbook 1: Cut Lag or Slow Sync

1. Inspect peer health and refusal ratios:
   ```bash
   curl -sS http://127.0.0.1:1848/metrics | grep -E '^(chainweb_peers|chainweb_peer_sessions|chainweb_peer_requests_total|chainweb_cut_height|chainweb_block_height)'
   ```
2. If `chainweb_peers` is low or `chainweb_peer_sessions == 0`:
   - Confirm firewall rules allow outbound TCP `1789` (and inbound TCP `1789` if announcing a public `p2p.peer.hostaddress.hostname`).
   - Confirm `chainweb.p2p.ignoreBootstrapNodes` is `false` (unless you intentionally supply private `chainweb.p2p.peers`).
3. If `chainweb_cut_height` advances normally while `chainweb_block_height` lags behind:
   - Check `chainweb_block_execution_microseconds` and host NVMe latency (`iostat -xz 1`).
   - Verify no runaway `/local` traffic is saturating CPUs; ensure `chainweb.enableLocalTimeout: true` is active.
   - Check if a backup or off-host `rsync` is saturating disk bandwidth; throttle off-host transfers with `rsync --bwlimit=50000`.

### Playbook 2: `chainweb_blocks_refused_total > 0`

A Pact validation refusal on `mainnet01` or `testnet06` means the node computed a different outputs hash than the network's block header—`pactbox-chainweb-node` automatically rolls back its cut and removes the refused branch, so **never ignore this alert**.

1. **Pull the node out of public RPC / mining rotation** immediately.
2. **Capture the full log context** for the refused block:
   ```bash
   journalctl -u chainweb-node --since "30 minutes ago" | grep -E 'refused|OutputsMismatch|chainweb_blocks_refused'
   ```
3. **Check whether the refusal occurred right after a snapshot import**: verify the `--at` height matched a canonical block on all 20 chains and that the source SQLite snapshot was not modified mid-copy (the importer uses a single read transaction on live SQLite, but copying raw `.sqlite` without `-wal`/`-shm` beforehand produces a corrupted snapshot).
4. **Reproduce with `shadow` mode** against a known-good Haskell `chainweb-node` 3.2.1 to get the exact coinbase/transaction diff (`first difference at ...`). If confirmed on a clean snapshot, preserve the database directory and file a bug report with the block hash, chain ID, and `shadow` divergence output.

### Playbook 3: RocksDB `LOCK` Contention

Symptom on startup or during compaction:

```text
error: IO error: While lock file: /var/lib/chainweb-node/mainnet01/blocks/LOCK: Resource temporarily unavailable
```

1. Check which process holds the lock:
   ```bash
   sudo lsof /var/lib/chainweb-node/mainnet01/blocks/LOCK
   # or: sudo fuser -v /var/lib/chainweb-node/mainnet01/blocks/LOCK
   ```
2. If `chainweb-node.service` is still shutting down or another `compact`/`shadow` process is attached to the same `databaseDirectory`, stop it cleanly (`sudo systemctl stop chainweb-node`) and wait until `systemctl is-active chainweb-node` prints `inactive`.
3. **Never delete a `LOCK` file while a process is still alive**—doing so causes irreversible RocksDB corruption. Only after confirming zero processes hold the directory open may you restart `chainweb-node.service`.

### Playbook 4: `/local` Timeouts (`"Transaction timed out"`)

When `chainweb.enableLocalTimeout: true` is set, any `/local` execution exceeding `chainweb.localTimeout` microseconds (default `2000000`, i.e., 2 seconds) aborts cleanly with `"Transaction timed out"`.

- **Single abusive caller**: Inspect reverse-proxy access logs for high-gas `/local` payloads or full-table `keys`/`select` scans; enforce per-IP rate limits at nginx/Caddy.
- **Legitimate heavy read-only queries**: Dedicate a separate read-replica node (not serving mining or P2P-critical roles) with a higher `chainweb.localTimeout` (for example `5000000` for 5 seconds) and route analytics/indexer `/local` queries there.
- **Deep `rewindDepth` queries**: Rewinding hundreds of blocks on a compacted node fails or degrades performance; ensure `compact --depth` retains enough history for your application's `rewindDepth` needs.

### Playbook 5: Mempool Rejections (`InsertError`)

When `/send` rejects a transaction, `pactbox-chainweb-node` returns the exact Chainweb `InsertError` reason:

| Error Message | Cause & Remedy |
| --- | --- |
| `Transaction already exists on chain` | Duplicate request key already mined within the 5,760-block index window (or already in mempool). Poll `/poll` instead of resubmitting. |
| `Transaction time-to-live is expired` | `creationTime + ttl` is behind the chain's parent block time. Check caller clock and `ttl` (max 2 days / `172800` s). |
| `Transaction creation time too far in the future` | `creationTime` exceeds the parent block's time by more than `95` seconds (`LENIENT_SLOP`). Verify NTP sync on both caller and node. |
| `Transaction gas limit exceeds block gas limit` | Command `gasLimit` exceeds `chainweb.gasLimitOfBlock` (`150000` default). Lower caller `gasLimit`. |
| `Transaction gas price (...) is below minimum gas price (...)` | Command `gasPrice` is below `chainweb.minGasPrice` (`1.0e-8` default). Raise caller `gasPrice`. |
| `Transaction is badlisted because it previously failed to validate.` | The tx failed pre-insert validation (e.g., bad gas buy) and is cached in the mempool badlist. Fix the payload/nonce to produce a new request key. |
| `Attempt to buy gas failed with: ...` | Sender account has insufficient KDA balance or invalid gas-payer capability on that chain. |
| `Wrong chain, expected: ..., actual: ...` / `Transaction metadata ... conflicts` | Command `meta.chainId` or `networkId` does not match the URL's `/chain/<id>/` or node `chainwebVersion`. |
| `Invalid transaction sigs: ...` | Signature verification failed or signer scheme is disallowed before the `Chainweb33` post-quantum fork. |

### Playbook 6: Revolution EVM — Embedded `reth v2.12.1` vs. External Engine API

#### Embedded `reth v2.12.1` Failures

- **`built without --features evm`**: Occurs if `engineUri: null` (embedded mode) is configured on a binary compiled with `--no-default-features`. Rebuild with default features (`cargo build --profile production -p pactbox-chainweb-node`) or point `engineUri` at an external client.
- **MDBX map / lock errors under `<db>/evm/chain-<id>/`**: Verify `vm.max_map_count >= 262144` (5 chains × 64 GiB virtual address space), confirm no second node process is locking `mdbx.lck`, and ensure `LimitNOFILE=65536`.
- **Port collisions**: Each embedded chain with `httpRpc` or `devp2pPort` enabled must use a distinct port across chains `20–24` (for example `httpRpc` `8545..8549` and `devp2pPort` `30303..30307`).

#### External Engine API (`HttpEngineClient`) JWT & Timeout Errors

- **HTTP `401 Unauthorized`**: `chainweb.payloadProviders.chain-<c>.engineJwtSecret` (64 hex characters / 32 bytes, optional `0x` prefix) does not match the execution client's `--authrpc.jwtsecret` file—or host clock skew exceeds the execution client's `±60s` JWT `iat` validation window. Verify both sides share the exact same 32-byte hex secret and check `chronyc tracking` / `timedatectl status`.
- **Transport timeouts**: `HttpEngineClient` enforces upstream per-method timeouts: **8 seconds** for `engine_forkchoiceUpdatedV3` and `engine_newPayloadV4`, **1 second** for `engine_getPayloadV4`, and **30 seconds** for `eth_*` calls. Persistent timeouts indicate an overloaded external `reth`/`geth` node (disk I/O saturation or missing `--authrpc.addr 127.0.0.1` loopback locality).
- **Validation mismatches (`strict` vs `compat`)**: `validation: strict` (default) enforces full D4 payload validation rules; only switch to `compat` (`--evm-validation compat`) temporarily when diagnosing upstream testnet header quirks.

### Playbook 7: Indexer Reorg Recovery & SQLite WAL Maintenance

`pactbox-chainweb-indexer` handles routine Chainweb reorganisations automatically: when a chain's canonical hash at `head_height` no longer matches the source node, the writer walks down to the common ancestor, deletes orphaned blocks (cascading through `transactions`, `signers`, `events`, `transfers`, `crosschain`, and `modules` via `ON DELETE CASCADE`), increments `indexer_reorgs_total`, and re-indexes the new canonical branch.

- **Transient `indexer_errors_total` spikes**: Usually caused by a brief `pactbox-chainweb-node` restart or SQLite `busy_timeout` (5,000 ms) contention during massive GraphQL queries. The writer retries automatically; verify `indexer_chain_lag_blocks` returns to `0`.
- **Oversized `-wal` file**: Long-running read queries can pin SQLite WAL frames. If `mainnet01.sqlite-wal` grows unexpectedly large, check for slow GraphQL queries and run a passive checkpoint during quiet hours (or restart `chainweb-indexer.service`, which triggers an automatic WAL checkpoint on clean close).
- **Unrecoverable divergence after a source compaction/restore**: Because the indexer database is strictly derived state, recovery is clean and never touches `pactbox-chainweb-node`:
  ```bash
  sudo systemctl stop chainweb-indexer
  sudo rm -f /var/lib/chainweb-indexer/mainnet01.sqlite*
  sudo systemctl start chainweb-indexer
  ```
  Pass `--indexer-floor <HEIGHT>` if you want the rebuilt index to start at a recent height rather than the network's `pact5` fork (or `--from-genesis` for full archive indexing).

## Related Guides

- [Chainweb Node Architecture](/chainweb/node) — Subcommands, full YAML/CLI schema, and RocksDB column-family internals.
- [Revolution EVM (98 Chains & reth)](/chainweb/revolution-evm) — `d4k4` topology, `0x420` SHA-512/256 precompile, embedded `reth`, and EVM cross-chain SPV proofs.
- [Chainweb Miner (CPU, GPU & Stratum)](/chainweb/miner) — Multi-lane SIMD CPU, `wgpu` WGSL GPU, hybrid `cpu+gpu`, and Stratum ASIC mining.
- [Chainweb Indexer (GraphQL & REST)](/chainweb/indexer) — SQLite WAL + FTS5 schema, 26 GraphQL queries, 5 WebSocket subscriptions, and `chainweb-data` REST endpoints.
- [Architecture & Benchmarks](/reference/architecture) — Crate layout and end-to-end performance numbers.
