---
title: "Chainweb Miner (CPU, GPU & Stratum)"
description: "Run pactbox-chainweb-miner across all 8 worker modes: multi-lane SIMD CPU, wgpu/WGSL GPU (Metal/Vulkan/DX12), hybrid cpu+gpu, Kadena Stratum ASIC server, external worker, simulation, constant-delay, and on-demand."
---

# Chainweb Miner

`pactbox-chainweb-miner` is a Rust mining client for `pactbox-chainweb-node` and Haskell `chainweb-node`. It is a drop-in replacement for `chainweb-mining-client` with identical camelCase YAML/JSON configuration keys and CLI flags, plus native multi-lane SIMD CPU hashing, a cross-platform `wgpu`/WGSL GPU compute miner (Metal, Vulkan, and DX12), and hybrid `cpu+gpu` racing.

## Mining Coordination Flow

```mermaid
sequenceDiagram
  participant Node as pactbox-chainweb-node (:1848)
  participant Miner as pactbox-chainweb-miner
  participant Worker as Worker (CPU / GPU / Stratum / On-Demand)

  Miner->>Node: GET /mining/work?chain=<c> (with miner account & keys)
  Node-->>Miner: 286-byte work header + 256-bit target
  Miner->>Node: GET /mining/updates (SSE stale-work stream)
  Miner->>Worker: Dispatch Job (midstate + nonce range)
  Note over Worker: Searches nonces; aborts immediately if SSE marks job stale
  Worker-->>Miner: Solved Work (Blake2s-256 <= target)
  Miner->>Node: POST /mining/solved (solved header)
  Node-->>Miner: 204 No Content (extends cut & broadcasts to P2P)
```

## All 8 Worker Modes

Select the worker with `-w` / `--worker` or `worker:` in YAML (default: `stratum`):

| Mode | Proof of Work | Description |
| --- | --- | --- |
| `cpu` | Real Blake2s-256 | Precomputes the 4-block Blake2s-256 midstate once per second (refreshing header creation time) and hashes `BLAKE2S_LANES` nonces at once per SIMD iteration across `--threads` CPU threads (defaults to one per core). |
| `gpu` | Real Blake2s-256 | Cross-platform `wgpu` compute backend (**Metal**, **Vulkan**, **DX12**) running an unrolled WGSL `blake2s.wgsl` final-block kernel. Auto-tunes workgroup size (`64`, `128`, `256`) and nonces per invocation (`8`, `32`, `128`) at startup, then dynamically adjusts grid size to hit a ~40 ms dispatch target so stale jobs preempt promptly. |
| `cpu+gpu` | Real Blake2s-256 | Races the `cpu` worker and every selected `gpu` adapter in parallel over disjoint nonce ranges; the first solution cancels the remaining workers immediately. |
| `stratum` | External ASICs | Runs Kadena's Stratum TCP server (default `*:1917`) for ASIC miners. Supports dynamic block difficulty (`"block"`) or fixed logarithmic share difficulty (`0` to `256`). |
| `external` | External binary | Invokes `--external-worker-cmd` with the little-endian hex target appended as the final CLI argument, passes work bytes on stdin, reads an 8-byte big-endian hex nonce from stdout, and kills the child process if the job goes stale. |
| `simulation` | None (synthetic) | Sleeps for a solve duration drawn from an exponential distribution calibrated to `--hash-rate` (accepts SI and binary suffixes: `100K`, `2.5G`, `1Mi`, `3da`, etc.) and returns the work. |
| `constant-delay` | None (fixed timer) | Waits `--constant-delay-block-time` seconds (default `30`) before returning each block. Designed for predictable test networks with PoW disabled. |
| `on-demand` | None (HTTP trigger) | Starts an HTTP server (default `*:1917`) exposing `POST /make-blocks` accepting `{"<chain>": n, ...}`. Mining threads block until at least one chain has a non-zero goal, then emit blocks on demand. |

## Quick Examples

### 1. Enable Mining Coordination on the Node

First, configure `pactbox-chainweb-node` to serve the mining API for your miner public key:

```bash
# Generate an Ed25519 mining keypair
pactbox-chainweb-miner --generate-key

# Start the node with mining coordination enabled
pactbox-chainweb-node run \
  --chainweb-version development \
  --database-directory ./data/dev \
  --enable-mining-coordination \
  --mining-public-key <64-CHAR-HEX-PUBLIC-KEY>
```

### 2. Mine on GPU (or Hybrid CPU + GPU)

```bash
# Mine across all detected Metal / Vulkan / DX12 GPUs
pactbox-chainweb-miner \
  --worker gpu \
  --node 127.0.0.1:1848 \
  --public-key <64-CHAR-HEX-PUBLIC-KEY>

# Pin specific GPU adapter indices (logged at startup) and race with CPU
pactbox-chainweb-miner \
  --worker cpu+gpu \
  --gpu-device 0 \
  --gpu-device 1 \
  --threads 8 \
  --node 127.0.0.1:1848 \
  --public-key <64-CHAR-HEX-PUBLIC-KEY>
```

### 3. Run a Stratum Server for ASICs

```bash
pactbox-chainweb-miner \
  --worker stratum \
  --node mining-node.example.com:1848 \
  --tls \
  --public-key <64-CHAR-HEX-PUBLIC-KEY> \
  --account k:<64-CHAR-HEX-PUBLIC-KEY> \
  --stratum-interface '*' \
  --stratum-port 1917 \
  --stratum-difficulty block \
  --stratum-rate 1000
```

:::info Stratum Wire Compatibility
`pactbox-chainweb-miner`'s Stratum server reproduces `chainweb-mining-client`'s exact protocol conventions for existing ASIC firmware: jobs number from `-1` (`ffffffffffffffff`), numeric hex values omit leading zeros, `mining.authorize` returns `[]`, and worker names retain the dot separator (`user.w1` -> `.w1`).
:::

### 4. On-Demand Mining for Automated Testing

```bash
# Start on-demand miner
pactbox-chainweb-miner \
  --worker on-demand \
  --node 127.0.0.1:1848 \
  --public-key <64-CHAR-HEX-PUBLIC-KEY> \
  --on-demand-interface 127.0.0.1 \
  --on-demand-port 1917

# Trigger 2 blocks on chain 0 and 1 block on chain 3
curl -sS -X POST http://127.0.0.1:1917/make-blocks \
  -H 'content-type: application/json' \
  -d '{"0": 2, "3": 1}'
```

## CLI Flags & YAML Configuration Reference

Configuration loads in order: built-in defaults -> each `--config-file` (YAML or JSON, camelCase keys) -> CLI flags. Run `--print-config` to print the resolved YAML and exit.

| CLI Flag | YAML Key | Default | Description |
| --- | --- | --- | --- |
| `--config-file <FILE>` | — | none | YAML or JSON configuration file (repeatable; later files override earlier ones). |
| `--print-config` | — | `false` | Print resolved configuration as YAML and exit. |
| `--generate-key` / `--no-generate-key` | `generateKey` | `false` | Generate a fresh Ed25519 keypair and exit. |
| `-n`, `--node <HOST:PORT>` | `node` | `localhost:1848` | Target Chainweb node service/mining endpoint. |
| `-t`, `--tls` / `--no-tls` | `useTls` | `false` | Connect to the node over HTTPS/TLS. |
| `-x`, `--insecure` / `--no-insecure` | `insecure` | `false` | Accept self-signed TLS certificates when connecting to the node. |
| `-k`, `--public-key <HEX>` | `publicKey` | `""` | Miner Ed25519 public key (64 hex chars). |
| `-a`, `--account <ACCOUNT>` | `account` | `null` (`k:<publicKey>`) | Mining rewards account name (defaults to `k:` prefixed public key). |
| `-w`, `--worker <KIND>` | `worker` | `stratum` | Worker type: `cpu`, `gpu`, `cpu+gpu`, `stratum`, `external`, `simulation`, `constant-delay`, or `on-demand`. |
| `-c`, `--thread-count <N>` | `threadCount` | `2` | Number of concurrent mining threads, each polling and solving its own work item. |
| `--threads <N>` | `threads` | `null` (1 per core) | CPU hashing threads shared across mining threads for the `cpu` / `cpu+gpu` worker. |
| `--gpu-device <IDX>` | `gpuDevices` | `[]` (all GPUs) | GPU adapter index to mine on (repeatable). |
| `-r`, `--hash-rate <RATE>` | `hashRate` | `1000000` | Simulated hashes/second for `simulation` worker (supports `da`, `h`, `K`/`k`, `M`, `G`, `T`, `P`, `E`, `Z`, `Y`, `Ki`, `Mi`, `Gi`, `Ti`, `Pi`, `Ei`, `Zi`, `Yi`). |
| `--external-worker-cmd <CMD>` | `externalWorkerCommand` | failing placeholder | Shell command invoked by the `external` worker. |
| `--stratum-interface <IFACE>` | `stratumInterface` | `*` | Bind interface for Stratum (`*`, `*4`, `!4`, `*6`, `!6`, IP, or hostname). |
| `--stratum-port <PORT>` | `stratumPort` | `1917` | TCP port for Stratum server. |
| `--stratum-difficulty <DIFF>` | `stratumDifficulty` | `"block"` | `"block"` (use current job target) or integer `0..=256` (leading zero bits). |
| `-s`, `--stratum-rate <MS>` | `stratumRate` | `1000` | Interval in milliseconds at which Stratum emits refreshed jobs. |
| `--constant-delay-block-time <SEC>` | `constantDelayBlockTime` | `30` | Delay in seconds between emitted blocks for `constant-delay`. |
| `--on-demand-interface <IFACE>` | `onDemandInterface` | `*` | Bind interface for the `on-demand` HTTP server. |
| `--on-demand-port <PORT>` | `onDemandPort` | `1917` | HTTP port for `POST /make-blocks`. |
| `--default-http-timeout <MICROS>` | `defaultHTTPTimeout` | `1000000` | HTTP request timeout to the node in microseconds (default 1 second). |
| `-l`, `--log-level <LEVEL>` | `logLevel` | `info` | Console log level: `error`, `warn`, `info`, or `debug`. |

### Example `miner.yaml`

```yaml
node: "127.0.0.1:1848"
useTls: false
insecure: false
publicKey: "368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca"
account: null
worker: cpu+gpu
threadCount: 2
threads: 8
gpuDevices: [0]
logLevel: info
defaultHTTPTimeout: 1000000
```

```bash
pactbox-chainweb-miner --config-file miner.yaml
```

## Related Guides

- [Chainweb Node & Operations](/chainweb/node) — Configure mining coordination and in-node mining policies.
- [Revolution EVM](/chainweb/revolution-evm) — Set EVM `minerAddress` fee recipients when mining 98-chain Revolution networks.
