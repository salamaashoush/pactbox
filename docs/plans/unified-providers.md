# One provider architecture for every chain

The node has the Revolution's split between consensus and payload
providers, but only half of the node uses it. This plan makes every
chain on every network, Pact included, run through one provider
architecture, and makes that architecture scale to 98 and 212 chains on
one machine and to nodes that run only some of them.

Read `revolution.md` first (sections 2 and 6, and its Decisions), and
`revolution-notes/A-provider-protocol.md` and `E-api-config.md` for
upstream's process model and config.

## 1. Where the node stands

Two execution paths and two ways of deciding what a chain is:

- `ChainProvider::of_with` (`pactbox-chainweb-node/src/provider.rs:42`)
  answers Pact for every chain of a 3.2.1 version without asking the
  version or the config, and on a Revolution version maps Pact chains to
  `Disabled`: `evm-development`'s chains 0 to 19 are followed but never
  executed, and a `"type": "pact"` entry in `payloadProviders` is parsed
  and dropped (`config/providers.rs:107`).
- Pact runs on a worker thread per chain behind a channel
  (`worker.rs:114`); Minimal and EVM sit in `Node.others` behind a
  `Mutex` each and run one after another on whichever thread called
  `advance` (`node.rs:706`). Minimal does not go through its own
  `sync_to` (`node.rs:799`).
- The follower and the REST payload routes read the version's static
  provider map, not the node's (`follow.rs:708`, `rest/providers.rs:177`).
- A header enters the store before its payload is validated; a failed
  fork can no longer move the node, but `header/<hash>` can serve a
  header whose payload nobody checked.
- Fixed costs per chain whatever it runs: a `mempool-sync` thread waking
  every second (`p2p/mod.rs:355`), a `branch_locks` mutex, and for Pact an
  OS thread, an executor, a mempool and a whole RocksDB instance
  (`store/pact.rs:163`) with its WAL, files and background jobs.
- Sequential per-chain work on every cut: `fork_info` reads, the
  Minimal/EVM sync loop, provider offers while mining, metrics scrapes.

## 2. Target

- One resolution. A chain's provider is the version's provider kind for
  that chain (every chain of a 3.2.1 version is Pact) intersected with
  this node's configuration. Resolved once at start into a
  `ChainMap<Configured>`; the follower, REST, P2P, mining, SPV and
  metrics read that map and nothing else. `is_revolution()` stops
  deciding execution; it only selects wire formats and routes, which D1
  of `revolution.md` keeps.
- One driver. Every chain that runs a provider is a `ChainDriver`: a
  mailbox and the provider state it owns alone (Pact's executor, mempool
  and state; Minimal's store; EVM's engine handle). Messages are the
  seam's: `Sync(ForkInfo)`, `NewBlock(NewBlockCtx)`, payload queries,
  mempool and local calls for Pact. Pact, Minimal and EVM implement the
  same `PayloadProvider` and nothing above the driver knows which it is.
  `Other` and the separate `sync_minimal`/`sync_evm` paths go.
- Concurrency that does not grow with the chain count. Drivers are tasks
  on one bounded executor pool sized to the machine, scheduled when they
  have mail, not an OS thread each. Blocking work (RocksDB writes, Pact
  evaluation, Engine API calls) runs on that pool with a per-chain bound
  of one in flight, so a chain's work stays ordered while chains run in
  parallel. `advance` builds every chain's `ForkInfo` and dispatches all
  of them at once, then braids.
- Validate before insert. A header is written only after its chain's
  provider accepted its payload, as upstream does
  (`WebBlockHeaderStore.hs:176-187`); a chain with no provider is
  header-only and its headers go in after header validation alone.
- Choosing chains. `payloadProviders` keyed by chain ranges (`'*'`,
  `0-19`, `20`), entries `{"type": "pact"|"evm"|"minimal", ...}` with
  upstream's keys, and `--disable-chain-<c>`, as in upstream PR #52.
  A disabled chain is followed header-only: braiding and PoW still check
  every chain, so security does not depend on which chains a node runs.
  It gets no driver, no mempool, no P2P payload session and no Pact
  database. Mining coordination offers work only for chains this node
  runs.
- Per-chain cost close to zero when idle. One mempool P2P scheduler for
  all Pact chains instead of a thread each; providers poll nothing on a
  timer they do not need; metrics read counters instead of round-trips.

## 3. Upstream defects not carried over

- Traces are unbounded (`ForkInfo.hs:223-239`, chunking "not yet
  implemented"); here a deep catch-up is fed in bounded chunks.
- `reorgLimit` is plumbed but read by nothing; here it is enforced for
  every provider, as it already is for Pact.
- A `null` entry disables a Pact entry but not an EVM one
  (`Configuration.hs:230`); here `null` disables any chain.
- With PR #52, an empty `payloadProviders` disables every chain, even
  Minimal ones. Here the default runs every chain the version defines,
  except EVM chains, which need an engine (D10 of `revolution.md`).

## 4. Milestones

Each one lands on main with `just ready` green and the recorded 3.2.1
suites byte-identical.

- U1. Resolution. `Configured` per chain from version and config;
  Pact entries parsed with upstream's keys, the 3.2.1 top-level Pact keys
  (`gasLimitOfBlock`, `minGasPrice`, ...) as their defaults on 3.2.1
  versions; ranges and `--disable-chain-<c>`. Every reader switched to
  the map. evm-development's Pact chains execute.
- U2. One driver. `ChainDriver` over the trait for all three kinds;
  Minimal through `sync_to`; `advance` dispatches to every driver in
  parallel; `Other` removed.
- U3. Validate before insert, with bounded trace chunks and the reorg
  limit on every provider.
- U4. Scale. Pooled drivers; one mempool P2P scheduler; parallel
  `fork_info`; offers and refreshes in parallel; counters for metrics.
  Pact state storage as decided in P3.
- U5. Measure. A benchmark following a recorded or generated chain at
  20, 98 and 212 chains: threads, resident memory, open files, time per
  cut, time to catch up; before and after each of U2 to U4, numbers in
  `docs/performance.md`.

## 5. Verification

- The recorded development, mainnet and testnet suites and `shadow`
  stay byte-identical; nothing in this plan changes a wire format.
- A node running all chains and a node running a subset follow the same
  network to the same cut; the subset node serves headers for every
  chain and payloads, Pact and mining only for its own.
- evm-development: Pact chains 0 to 19 execute their genesis (the
  payload pins `revolution.md` section 3.9 records) and the recorded
  blocks, and answer `/pact` as the recorded upstream node does.
- Every provider kind behind the driver passes the same seam tests
  (transient error, proven-invalid block, unknown base, reorg, restart).

## 6. Proposals for the owner

- P1. Config: adopt PR #52's range-keyed `payloadProviders` and
  `--disable-chain-<c>` now, on every version, additively: 3.2.1 keys
  keep working, and a mainnet node with no `payloadProviders` runs every
  chain as today.
- P2. Concurrency: drivers as tasks on one bounded pool, one in flight
  per chain, instead of a thread per chain.
- P3. Pact state storage: keep one RocksDB per Pact chain but share one
  environment (background threads, cache, write buffer) across them, or
  move every chain into one database with a column family per chain.
  The second scales better in file handles and background work; the
  first keeps per-chain backup, compaction and deletion simple.
- P4. Order: U1 to U3 first (correctness and the vision's Pact-on-
  Revolution), then U4 and U5.

## 7. Decisions

Recorded 2026-12-11. The owner's framing: "the new architecture should
handle all chains including pact ... even if we can improve the
revolution we need to be highly scalable and highly efficient".

- D1. Config: PR #52's range-keyed `payloadProviders` and
  `--disable-chain-<c>`, adopted now on every version, additively (P1 as
  proposed).
- D2. Concurrency: the owner asked for whichever is "more scalable and
  high performance and highly parallel". That is the bounded pool:
  parallelism is capped by cores either way, and a thread per chain adds
  only switching and memory at 212 chains. Drivers run CPU and storage
  work on one pool sized to the machine, one job in flight per chain;
  waits on I/O (Engine API over HTTP, the embedded reth runtime) do not
  hold a pool slot.
- D3. Pact state: one RocksDB per Pact chain, sharing one environment,
  cache and write buffer (P3, first option).
- D4. Order: "all at once", U1 to U5 on one branch, committed piece by
  piece.

## 8. Status

Implemented on `plan/unified-providers` (2026-12-11), U1 to U5 in
order; numbers in `docs/performance.md`, differences from upstream in
`docs/architecture.md`.

- U1. `Resolved` (`pactbox-chainweb-node`, `provider`) is the one map;
  the follower, REST, mining, P2P mempool sync and the banner read it.
  Pact entries, PR #52 ranges, `--disable-chain-<c>`, top-level Pact keys
  as defaults. evm-development's Pact chains run the branch's genesis
  payloads under the pinned headers.
- U2. `driver`: one sync over the seam for Pact, Minimal and EVM, drivers
  on per-core shards (Pact state is not `Send`, so a chain stays on its
  shard), EVM drivers on a thread each; `Other`, `sync_minimal` and
  `sync_evm` are gone.
- U3. Candidate headers in the store, served once their chain's branch
  takes them; catch-up in parts of 1000 blocks; the reorg limit for every
  provider. The follower takes the node's resolved map at start; the
  `follow` command, with no node, resolves `Verified` chains, whose
  payloads are checked against their headers and kept, not executed.
  `is_revolution()` no longer decides execution anywhere: the library
  default follows D1 too.
- U4. One mempool sync scheduler, its I/O workers sized as D6 says;
  payload offers and refreshes in parallel; metrics read counters; one
  RocksDB environment, 16 open table files per chain database.
- U5. `benches/scale.rs`.
- D5. Confirmed 2026-12-11: the provider summary test in `present.rs`
  expects D1's default (Pact 0 to 19 on evm-development); a Pact chain
  with no genesis payload and no entry of its own (evm-testnet's) runs
  header-only rather than failing at start; chainweb-node 3.2.1's
  top-level Pact keys are the Pact defaults on every network; each chain
  is pinned to one per-core shard, since Pact state cannot move between
  threads.
- D6. The mempool sync scheduler sizes its I/O workers from the
  configured session count, at most one per core, with no config key of
  its own.
