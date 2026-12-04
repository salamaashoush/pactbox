# Chainweb

The order is agreed: finish Pact by replaying mainnet, which needs the
first Chainweb pieces (network definitions, headers, payloads, the Pact
service and a block source), then build the full node on the same crates.
This document lays out the crates for the whole node, what each owns, the
one-way dependencies between them, what has moved out of
`kda-pact-network`, and the phases with their done criteria.

The reference is chainweb-node at `4a16005f` (tag `3.2.1` plus three
commits, `kda-community/chainweb-node`). As with Pact, parity is observable
behaviour: header and payload hashes, the binary and JSON encodings, block
outputs byte for byte, REST bodies and error texts. Nothing here mirrors
the Haskell module tree.

## Shape

Chainweb-node grew two parallel trees, `Chainweb.Pact4.*` and
`Chainweb.Pact5.*`, each with its own transaction execution, block
execution, validation, SPV support and types, joined by a fork check at
the top of the Pact service. A node built that way carries two copies of
everything around the evaluator, and every rule outside the evaluator
(transaction validation, the block gas limit, gas fee quirks, output
assembly) has to be kept the same in both.

Here there is one block executor and one evaluator. The executor
validates transactions, runs the coinbase and any migration, runs each
command, assembles the outputs and hashes them, once, for every height
from the `pact5` fork on. The evaluator is always Pact 5: the `Engine`
trait (`upgrade`, `coinbase`, `command`, `genesis`) is implemented by
`Pact5` over `kda-pact-vm`, which reads and writes the chain's state
(`PactState`) through the one `kda-pact-db` trait and reads what Pact 4
stored there as Chainweb's Pact 5 does.

There is no Pact 4 evaluator, as in the reference's Pact 5. Blocks before
a network's `pact5` fork are not executed: `executes` says which heights
run, and the executor refuses an earlier block or genesis with
`BlockError::PreFork`. A node bootstraps from a snapshot of each chain's
Pact state at or after the fork and replays from there.

The same holds for every other rule that changes with height: the version
definition says where it changes (forks, upgrades, graphs, gas models,
plugin sets, SPV windows) and the code asks the version, rather than a
second code path existing for older blocks.

## Crates

From the bottom up. Each depends only on crates above it in this list (and
on the Pact crates), so the graph is acyclic by construction.

`kda-chainweb-version` (exists). Chain ids, the chain graphs and the
graph history (`graph_at`, genesis heights of chains a later graph added).
The fork table (`Fork`, `ForkHeight`, `Forks`, `OnChains`) and the upgrade
schedule (`ScheduledUpgrade`, `Upgrade`, `upgrade_at`). Difficulty and
genesis settings: block delay, window, genesis time and target per chain.
The rules that change at fork points (`Rule`: block gas limit, SPV root
window, initial gas model, verifier plugins), the gas fee quirks, and the
cheats a test network takes. The networks are data here:
`development`, `mainnet01`, `testnet04`, `testnet06` and
`recap-development`, and `development-zk`, which Chainweb does not have
(below). No
dependencies, no I/O, no payload bytes: the REPL and the browser build
carry it.

`kda-chainweb-payload` (exists). Chainweb's Merkle trees (the merkle-log
construction, its tags, inclusion proofs and their object encoding) and
block payloads: transactions, outputs, the payload hashes, and
`PayloadWithOutputs` with its JSON, which is both what a node's
`/payload/<hash>/outputs` serves and what the recorded genesis payloads
are stored as.

`kda-chainweb-header` (exists). Block headers: fields, Merkle hash, the
binary and object JSON encodings, and genesis headers built from the
version (`genesis_header`), including the chains that start at the
twenty-chain fork. Consensus lives here because it is a function of a
header, its parent, its adjacent parents and the version, with no
storage: `validate` looks the parents up through the `Headers` trait (a
store implements it) and reports Chainweb's `ValidationFailureType`s
(`Failure`) in Chainweb's order. Proof of work is Blake2s-256 over the
header bytes without the hash against the target; the difficulty
adjustment (`pow_target`, `epoch_start`, the `difficulty` module) covers
the first epochs' twelve-block window, the emergency adjustment before
`slowEpoch`, the epoch measured to the new block before `oldTargetGuard`,
the legacy adjustment before `oldDAGuard` and the averaged one after it,
and new chains' first epochs, all in exact 256-bit arithmetic. Then
weight, height, creation time against the parent, the adjacent parents
and a clock, the adjacent chains of the graph in force, versions, and the
fork state (votes cast, counted and reset, the fork number raised when
they decide it). `child_fields` makes a new header's fields as a miner
does. `Cut` checks a set of headers is a cut (the graph's chains at its
lowest height, adjacent headers a block apart at most and braided) and
extends one header by header as Chainweb's monotonic extension does,
adding new chains' genesis headers when the graph changes.

`kda-chainweb-genesis` (exists). The bytes Chainweb ships rather than
computes: each network's recorded genesis payloads and the upgrade
transactions of its forks, extracted unchanged from chainweb-node's
generated modules (`README.md` names the revision and the modules). Kept
apart from the version so that only builds that need a real network carry
1.9 MB of payloads. The recordings tests replay (mainnet headers and
blocks, a development node's databases and answers) are
`kda-chainweb-fixtures`, a dev-dependency only.

`kda-chainweb-spv` (exists). Transaction output proofs: their JSON and
base64 forms, `verify-spv "TXOUT"` and continuation proof verification
against a `HeaderOracle`, and building one (`output_proof`) over a
`ProofSource` (the blocks on each chain's branch), which the in-process
network and the node both implement: the proof is a function of the
source block, the target header and the header path between them.
`/spv2`'s events proofs (`events_proof`): a command's Pact events in a
tree of the block's, over SHA-512/256 or Keccak-256, the events read as
Pact 4 reads them. Ethereum receipt proofs (`eth`, `/spv/eth`): RLP, the
Merkle Patricia trie, consensus headers and the JSON-RPC blocks and
receipts a request carries. Pact 5 redeems only output proofs; the
others are for contracts elsewhere.

`kda-chainweb-pact` (exists). The Pact service. It runs commands as
Chainweb's Pact 5 `applyCmd` does: gas bought and redeemed through `coin`,
initial gas on the version's model, the verifier plugins the block allows.
It runs the coinbase, upgrades and migrations and genesis transactions,
with the fork-guarded execution flags, the miner and the reward table. It
holds the chain's `PactState` (its database as Chainweb's block handle
presents it), the `Engine` trait with the `Pact5` engine, and the
`Executor`, which validates genesis and blocks from the `pact5` fork on:
every transaction in an incoming block runs through `validate_parsed`
(parse, prior-block and intra-block duplicates, hash, chain, signatures,
time and TTL against the parent, by the block's forks) before upgrades,
coinbase and execution run on the parent's state under the block gas
limit, and its outputs hash is compared. Local execution sets
`AllowReadInLocal` and leaves `metaData` unset when preflight gas
purchase fails. It also builds blocks to mine (`Executor::new_block`,
Chainweb's `newBlock` and `continueBlock`): the upgrades and the miner's
coinbase on the parent's state, then the mempool's transactions in
rounds under the node's block gas limit, each command's limit lowered to
what the block has left, a command that cannot buy its gas left out for
the badlist; a refill runs the block's commands again first and adds to
them.

`kda-chainweb-store` (exists). Persistence for the node, in a directory,
backed by RocksDB 11.8 (`rocksdb` 0.25 with `bindgen-runtime`, LZ4 on
upper levels and Zstd on bottommost levels). Measured on Apple M5 Max
(128 MiB cache, 20 chains, 5.5 KB JSON payloads, 8 txs/block), RocksDB
outperforms both SQLite WAL (22.7x concurrent 20-chain commits, 10.2x
bulk sync, 12.5-14.1x 16-thread reads, 3.8x smaller block store, 232x
faster online backup at 2 ms hardlink checkpoint; 3.8x faster Pact
writes, 21.7x faster 16-thread `/local` reads, 7.2x smaller Pact state)
and pure-Rust Fjall 3.1 (2.2-2.4x concurrent writes, 25x lower p99
commit latency, 2.3-7x smaller disk footprint, 521x faster online
backup).

All RocksDB instances in a store (`blocks/` plus one `chain-<id>/` per
running chain) share a single bounded LRU `Cache` and
`WriteBufferManager` so total memory across 21 databases stays capped.
`blocks/` holds column families `meta`, `headers`, `headers_by_height`,
`headers_by_payload`, `payloads`, `payload_data`, `branch`,
`branch_by_hash`, `cut`, `transactions`, `tx_by_height` and `refused`,
with per-chain branch locks for atomic `extend`/`rewind`/`replace_branch`
and lock-free concurrent writes/reads across all 20 chains. Each chain's
Pact state lives in `chain-<id>/` (`RocksPactDb` and `RocksPactSnapshot`
sharing one `Arc<ChainDb>`): column families `rows` (keys encoded as
`[table_len:2][table][escaped_rowkey][0x00,0x00][!txid:8]` with a
10-bit prefix bloom filter over `[..len - 8]` so point reads seek once
and `keys()` scans in exact UTF-8 ascending order), `tx_index`
(`[txid:8][prefix]` for O(rewound rows) `reset_to` and atomic
`commit_scope`), and `tables` (user table creation txids). Transactions
and scopes buffer writes in memory (zero disk writes during mining
priming, `/local` preflight, or failed reorgs) and commit atomically in
one `WriteBatch`; `/local` reads lock-free against the shared `Arc<DB>`
bounded by `txid < base_tx_id` with a shared decoded-module cache.
`Store::import_snapshot` streams Haskell's `pact-v1-chain-<id>.sqlite`
directly into `chain-<id>/` via `WriteBatch`es and verifies row/key
counts and module hashes. Backups use RocksDB `Checkpoint` (2 ms
hardlink snapshot of `blocks/` and each live `chain-<id>/` without
pausing traffic); online compaction (`PactDb::compact_before`) and
offline compaction (`compact_chain`, `compact_blocks`, `prune_forks`)
drop superseded rows and run `compact_range_cf`. Payloads a pushed cut
attaches come without outputs (`insert_payload_data`) until their block
runs.

`kda-chainweb-mempool` (exists). The pending transactions of each chain,
as Chainweb's in-memory mempool keeps them: its own insert checks (gas
limit and price, TTL and creation time against the node's clock, chain
and network id, transactions already in blocks, the badlist), then the
Pact service's pre-insert check on the latest state
(`kda-chainweb-pact`'s `pre_insert_check`: parse, hash, signatures, times
against the parent, the gas purchase, completed defpacts), which the host
supplies. Block filling (`get_block`) in Chainweb's order with the Pact
service's check per transaction, the recent log and `getPending`,
`member` and `lookup`, reorganisations (`process_fork`: orphaned
transactions back, mined ones out) and expiry. The mempool sync protocol
between peers (`sync`) is here without a transport: a `Peer` trait for
the remote's P2P API, and the steps for a transport that drives the
exchange itself. No clock is read: every operation that depends on the
time takes the node's.

`kda-chainweb-sync` (exists as the block source; `record_blocks` records
test data through it). Getting headers, payloads
and transactions from elsewhere. Today: the `BlockSource` trait, the
`BlockStream` that pages a source into a checked chain of blocks, and
`RestSource`, a node's REST API as a source, paced by what its responses
say about its rate limit (chainweb-node publishes no quota headers, so the
pacer honours `Retry-After` and `RateLimit-*` when a gateway sends them and
otherwise measures from refusals). Peers: the peer database (`PeerDb`,
`P2P.Node.PeerDB`'s merge of announced entries, networks, pruning of peers
failing for twelve hours, written to disk and read back), the exchange of
peers that starts every session (`sync_peers`, with Chainweb's check that
a new peer answers as a node of at least 3.0), the node's own TLS identity
(`Identity`: Chainweb's self-signed Ed25519 certificate, kept beside the
data, its fingerprint the peer id) and the client of every P2P endpoint
the node uses (`NodeApi`: cut, peers, headers, payloads, `PUT cut`,
`PUT peer`, and the mempool endpoints through `call`).

Mining (exists). The node's side is `kda-chainweb-node`'s `mining`
module, chainweb-node's mining coordination: a block primed per chain on
its executed head by the `Executor` and refilled every fifteen seconds,
`/mining/work` on a random chain the cut lets through
(`Cut::extension`, Chainweb's `getCutExtension`) with the header from
`child_fields`, `/mining/solved` (proof of work, monotonic extension of
the cut, header validation, store, run) and `/mining/updates` (`New Cut`,
`Refreshed Block`), with chainweb-node's codes, texts and content types.
`run --enable-mining-coordination --mining-public-key K` mines alone
without peers, or hands mined cuts to the follower to join. The wire format
(`WorkHeader`, solved work, chain bytes) is `kda-chainweb-header`'s
`work`. `kda-chainweb-miner` is the mining client, chainweb-mining-client
0.8's workers, flags and Stratum protocol: CPU (midstate, SIMD lanes, all
cores), GPU (wgpu: Metal, Vulkan, DX12), CPU and GPU together, Stratum
for ASICs, external, on demand, constant delay and simulation. The
simulator's in-process sealing stays in `kda-pact-network`.

When a development network produces blocks is decided once, by
`kda-chainweb-pact`'s `MiningSchedule`: devnet's mining trigger (batch
period, confirmation count and period, the cooldown between a round's
blocks, a flush block after new transactions, two blocks on every chain
at start, a block height after the idle period) as a state machine fed
the mempool's inserts and the cuts the network moves to, with the time
passed in. The trigger asks for one block every 0.616 idle periods, which
chainweb-mining-client's on-demand worker turns into about a height; the
producers here make the height themselves. It lives beside the `Executor` rather than in
`kda-chainweb-miner` because both producers depend on that crate and the
simulator builds for the browser, which the mining client (wgpu, ureq,
tokio) does not. The node uses it for chainweb-node's in-node mining
(`--enable-node-mining`, `--node-mining-public-key`, with mining
coordination on): blocks for that miner through the coordinator's own
work and solved paths, mining the lowest chains the cut lets through
until the chain the schedule named can take a block; the work goes back
unsolved without proof of work and through the mining client's CPU
worker, off the node's thread, with it. The schedule's knobs are keys of
the node's own under `chainweb.mining.nodeMining` (`batchPeriod`,
`confirmations`, `confirmationPeriod`, `idlePeriod`, `cooldown`, periods
in microseconds) and `--node-mining-*` flags; `GET /config` leaves them
out. `kda-pact-network` seals a round for each block the schedule wants,
on the system clock for `pact server --chains` and on a simulated one in
the REPL, where a commit asks for one block and nothing else.

`kda-chainweb-rest` (exists). Chainweb's service API over a backend
trait (`Backend`): the Pact endpoints (`send`, `poll`, `listen`, `local`
with `preflight`, `signatureVerification` and `rewindDepth`, `spv`), the
cut, headers (`/header`, `/header/<hash>`, `/header/branch`), payload
outputs (one and batched), `/info`, `/health-check`, and `/make-blocks`
for a backend that mines, with Chainweb's bodies, status codes and error
texts. `Backend` is `Send + Sync`, shared through `Arc<dyn Backend>` on
a multi-threaded Tokio runtime with heavy endpoints (`/send`, `/local`,
`/spv`, mining block construction, P2P mempool insert) offloaded via
`spawn_blocking` and no thread-local globals. It answers for its chains'
headers (by hash, on its branch by height, and in (height, hash) order
for paging, which the crate does itself, with branch queries walking
parents), payloads, Pact service and mempool. The servant semantics the
single-chain `pact -s` server shares (content negotiation, the CORS
policy, the access log, response helpers) live here too. Two backends:
`kda-pact-network::NetworkBackend` (feature `rest`, running the
in-process `Network` on one dedicated thread) and the node. The P2P API (`p2p`) is
served over TLS from the same backend through the same cut, header and
payload handlers within its limits (pages of 20 headers, 4 branch bounds,
no payload batches), with the peer endpoints of the cut and mempool
networks, `PUT cut`, the mempool routes, Chainweb's three throttles
(`Throttles`) and its 2 MB request limit; its answers are byte for byte
chainweb-node's. Block hashes and blocks (pages and branches, `/hash`,
`/block`), payloads in Chainweb's binary encoding and by height, the
header and block update streams for a backend that serves them
(`--header-stream`), `/spv2`, `/spv/eth`, and the P2P API's `GET /config`
for a backend with a configuration; all checked against chainweb-node
3.2.1's own answers (`kda-chainweb-fixtures`, `fixtures/development-service`).
The node turns the update streams on with `headerStream`
(`--header-stream`) and answers `GET /config` with its configuration as
chainweb-node renders it (`config::Loaded::published`), hiding what
chainweb-node hides.

`kda-chainweb-node` (exists). Following the cut from peers (`Follower`),
the validating `Node` (each running chain owned by a dedicated
`ChainWorker` OS thread with its own `!Send` WAL `PactState`, `Executor`
and `Mempool`, executing genesis, `advance`, mining block construction
and live online compaction in parallel across all chains; concurrent
`/local` reads served lock-free through pooled read-only WAL snapshots;
reorganisations validated end-to-end inside a rewound Pact scope before
committing atomically with `commit_scope` and `replace_branch`, leaving
the original branch untouched if any candidate block fails; each chain's
mempool fed from `/send` against the executed head and given back what a
reorganisation orphans), its service API (`Served`, an `Arc<dyn Backend>`)
on a multi-threaded Tokio runtime (`Running`), and the binary:
`kda-chainweb-node run --chainweb-version <name> --database-directory
<dir> [--snapshot <dir> --at <height>]` (plus `--known-peer-info
[<id>@]host:port`, `--http-peers` to reach peers' service APIs over plain
HTTP, `--service-port`, `--service-interface`, `--history`,
`--max-height`) and `follow`. A chain starts from a chainweb-node Pact
database at the cut's block (`pact-v1-chain-<id>.sqlite` in the snapshot
directory), from its genesis block where Pact 5 runs it, or from what the
store already holds; the follower then runs on its own store connection
and hands each joined cut to the node's thread. On the P2P network
(`p2p`) the node serves the P2P API on its own thread, keeps sessions on
the cut network (exchanging peers, announcing itself with
`--p2p-hostname`, putting every cut it moves to) and on each chain's
mempool network (the mempool's sync protocol), and hands the cuts peers
put to the follower (`Follower::offered`); `--p2p-port`,
`--p2p-max-peer-count`. Against chainweb-node 3.2.1 it syncs a
development network from it and the node syncs from it, cuts byte for
byte equal, and a
transaction sent to one is mined by the other. The node reads
chainweb-node's configuration (`config`: its YAML files and flags,
`--print-config` byte for byte its layout, unsupported keys refused
unless at their defaults, unknown ones reported), logs through `tracing`
with Chainweb's components as targets, and serves `/metrics` in
Prometheus's text format and the backup API (`--enable-backup-api`). A
block Pact refuses is persisted in `blocks.sqlite`'s `refused` table,
takes the followed cut back to its parent and the branch out
(`Follower::refuse`), and stays refused across restarts; blocks being
built get Chainweb's transaction time limit (the VM's interrupt) and a
command that cannot pay for or redeem its gas, or runs out of time, is
undone alone. New P2P sessions pick peers as `findNextPeer` does
(`PeerDb::next_peer`), each chain's mempool syncs on a thread of its
own talking directly to `Arc<Node>`, a node without a hostname takes the
one its peers see (`X-Peer-Addr`), and a pushed cut's attached headers
and payloads are used. `Node::compact` compacts a live node online in
parallel across all chains, and `compact` also compacts a stopped node's
store. `shadow` runs the node
as `run` does beside a reference chainweb-node (`--reference URL`) and
compares the two over their service APIs (`shadow`, see Mainnet below).

### Replay

Replay (`Store::replay`) composes the crates without the source or the
Pact service knowing the store. A `BlockStream` over a `BlockSource`
(sync) starts at the chain's head, at first its genesis header, built
locally from the version and checked against chainweb-node's golden
hashes. Each block it yields is stored, run by the `Executor` (pact) on
the chain's Pact state, and joins the branch with its ending transaction
id once its outputs match, so a restart resumes from the store's head. A Haskell node's REST API is the first
source; its RocksDB, read directly, can be a second without changing
anything downstream. Tests use an in-memory source over the development
network's own blocks and make no requests.

### `kda-pact-network`

It stays, as the in-process multi-chain simulator, built on these crates
and owning only what a simulation needs: chains that seal blocks together
in one process at a clock it controls, an in-memory store, the
development genesis built from its request files as `ea` builds it, and a
`Tx` builder for tests. Every Chainweb concern in it is delegated: version
and graphs, headers, payloads, SPV verification and every command,
coinbase and genesis transaction already go through the Chainweb crates,
and so do the mempool's checks, duplicates and badlist (each chain holds a
`Mempool`; `/send` runs its `insert_check` with the Pact service's
pre-insert check on the block being built, and a sealed block's commands
are marked validated). The simulator runs accepted commands at once, in
the order sent, rather than filling blocks from the pool. The REST views
follow when their crate exists.

Replacing it with a node mode was considered and rejected. The REPL's
multi-chain sessions and the browser playground run it inside
WebAssembly, synchronously, with no threads, disk or sockets, and tests
rely on its determinism (blocks at fixed intervals, every chain at one
height). A node is asynchronous, persistent and networked. Forcing one to
be the other would either put an async runtime and storage into the
browser build or make the node carry a synchronous mode. Two thin
compositions of the same crates are cheaper than one compromised one, as
long as neither grows a second implementation of a concern: the rule is
that anything a node also needs lives in a Chainweb crate.

## What moved

In the first refactor, with no change in behaviour (every network, server
and REPL multi-chain test, and the development genesis payload tests, pass
unchanged):

- `graph.rs` and the version and fork table (`version.rs`) to
  `kda-chainweb-version`, which gained the mainnet01, testnet04 and
  recap-development definitions, the graph history, the upgrade schedule
  and the height rules. The development genesis recipe moved next to its
  files in `kda-pact-network`'s `genesis.rs`; the fork-to-flags mapping
  moved to `kda-chainweb-pact` (`flags`), since flags are the Pact
  service's concern.
- `merkle.rs` and `payload.rs` to `kda-chainweb-payload`, the Merkle tags
  with them; payload hashes became their own type (`PayloadHash`).
- `header.rs` to `kda-chainweb-header`, with genesis headers built from the
  version (the network now takes its genesis time and target from the
  version rather than its own constants).
- `spv.rs` to `kda-chainweb-spv`.
- `apply.rs`, `verifier.rs`, `miner.rs` (with the reward table) and the
  command, coinbase and genesis execution that was in `chain.rs` to
  `kda-chainweb-pact`; `Chain` now asks the Pact service to run each
  command on its block (`BlockEnv`).

`kda-pact-network` re-exports the types its own API takes (`ChainId`,
`ChainGraph`, `ChainwebVersion`, `ExecSettings`, `Fees`, `Miner`,
`OutputProof`, `ProofError`), so the REPL needed no change.

Then the mempool: `kda-pact-network`'s `validate` split along Chainweb's
own line. The pool's checks (gas, price, TTL against the clock, chain,
network, signature count), duplicates and the badlist went to
`kda-chainweb-mempool`, with `Limits`; the transaction checks (parse,
hash, signatures, times against the parent), the gas purchase and defpact
check of the pre-insert check, and `/local`'s preflight checks to
`kda-chainweb-pact` (`validate`), with `InsertError`, which both report
and a block's validation will. The network and
server tests pass unchanged. Two observable changes, both toward
Chainweb: a time-to-live over two days is capped as Chainweb's mempool
caps it (refused as expired at the pool's own check rather than at the
parent's), and a command repeated in one `/send` batch has one result
and runs once.

## The Pact 5 era, by height

Everything that changed in Pact 5 execution between the `pact5` fork
(mainnet 5,555,698) and today, from chainweb-node's guards on its Pact 5
paths (`Chainweb.Version.Guards` and its callers) and pact-5's
`ExecutionFlag` checks at `72f42760`. Chainweb runs one pact commit, so
every Pact change is behind a flag the fork table sets.

- Execution flags (`guardDisablePact*Flags`): `DisablePact51` before
  `chainweb228Pact`; `DisablePact52`, `DisablePact53` and
  `DisableReentrancyCheck` before `chainweb230Pact`; `DisablePact54` before
  `chainweb231Pact`; `DisablePact54Fix` before `Chainweb32`, by the
  parent's fork number. Payloads take all four, gas purchase, redemption
  and the coinbase the 230 guard, genesis the 230 and 231 guards
  (`kda-chainweb-pact`, `flags`, existing). pact-5 checks them at these sites.
  5.1: the natives `hash-poseidon` and `hash-keccak256`, a managed
  capability's manager kind, and the pre-5.1 transitive dependencies.
  5.2: magic capabilities and capability composition. 5.3: `error` and
  `pure` as special forms, the binding desugaring and guard purity. 5.4:
  `hash-keccak256`'s input check. The 5.4 fix: module-admin guarding of a
  capability's module, and a signer with an address signing as the
  address. The VM implements every site;
  the signer is the Pact service's (`apply::signer`).
- Initial gas: `pre31GasModel` (the payload without its continuation
  proof), `post31GasModel` (the whole payload) and `post32GasModel` (payload
  and signatures, plus each signature's scheme), chosen at the parent's
  height and fork number (`initialGasOf` is called with the parent's).
- Verifier plugins: the set the version allows at the block
  (`verifiersAt`); a verifier outside it does not exist.
- SPV: the proof window (`minimumBlockHeaderHistory`, 20,000 blocks from
  `chainweb231Pact`, unbounded from `Chainweb31`, 525,600 from
  `Chainweb32`) at the parent, and before `chainweb231Pact` the shorter
  text of a root out of bounds.
- `keys` before `chainweb230Pact`: Chainweb's block cache returned the keys
  stored before the block followed by every key the block had read or
  written, sorted with duplicates (`PactState`, `BlockDb`).
- `migratePlatformShare`: sixteen keysets rewritten to the platform
  share's, outside any transaction and before the coinbase, at its height.
- The block gas limit: each command's gas limit lowered to what the block
  has left, and a block refused when a command fails with a limit above it.
- Each command commits three Pact transactions (gas purchase, payload,
  redemption) and a failed payload none, which recent mainnet blocks
  confirm through their transaction ids.
- The module serialiser before `chainweb228Pact` (`serialisePact_lineinfo_pact50`)
  differs only in decoding modules Pact 4 stored: `hash-poseidon` and
  `hash-keccak256` are left out of the natives a legacy module can name
  (`LegacyKeccakPatchEnabled`). The legacy decoder takes the setting
  (`kda-pact-ir`, `LegacyNatives`) and the executor sets it on the
  database before each block (`set_legacy_natives`).
- Not Pact: `Chainweb31` starts fork numbers and votes in headers
  (consensus, phase 4). Gas fee quirks are consulted on the Pact 5 path
  too, but every mainnet and testnet04 entry is below the `pact5` fork.

## Verified

- Genesis headers: every chain of mainnet01, testnet04 and
  recap-development hashes to chainweb-node's golden genesis block hashes
  (`test/golden/<version>-block-hashes-expected.txt`), including chains 10
  to 19, which start at the twenty-chain fork with their own targets.
  Every chain of testnet06, for which chainweb-node has no golden file,
  hashes to the genesis headers chainweb-node 3.2.1 serves for it.
- Genesis payloads: every recorded payload of those versions, and of
  development, hashes to the `expectedHash` chainweb-node recorded with
  it; the development network's genesis blocks are byte for byte the
  recorded development payloads.
- Upgrade transactions: every command of every upgrade decodes and its
  payload parses.
- Block validation: every block of a development network with transfers,
  a failing command, a module deployment and a cross-chain transfer
  redeemed with an SPV proof validates on its parent's state, also when
  streamed through a `BlockSource`. A block with an altered output is
  refused, naming the first differing output. A block gas limit lowers
  command limits and refuses a command that fails above it.
- Store: the development network replays into a store from its genesis
  (chainweb-node's recorded development payloads, executed and matched),
  with a cross-chain transfer proved against the store's own branch, each
  head's ending transaction id equal to the network's; it resumes after
  reopening, and a block that fails part way is undone when its chain
  reopens.
- Consensus: chainweb-node's own header validation cases (real mainnet
  headers mutated field by field, with the failure lists it expects)
  give the same failures. 839 recorded mainnet headers validate against
  their recorded parents (`kda-chainweb-fixtures`, `fixtures/mainnet01-headers.json`):
  all twenty genesis headers, the first epochs and the first full-window
  boundary, both sides of `oldTargetGuard`, `skipFeatureFlagValidation`
  and `oldDAGuard`, the twenty-chain transition with the new chains'
  first blocks and epoch, the fork number's rise to 1, a fork epoch's
  vote count and reset, ten epoch boundaries in all, and the 80 recent
  blocks. Cuts at those heights braid and extend across the transition.
  testnet04 (from genesis and across its transition) and development
  are grown from their genesis headers and validate block by block.
- Snapshot import: chainweb-node 3.2.1's own development databases
  (`kda-chainweb-fixtures`, `fixtures/development-snapshot`) import at height
  8 on chains 0 and 1, trimmed from height 20 with a table created later
  dropped, every row and module checked; the next twelve blocks of each
  run on the imported state with every outputs hash equal to the node's:
  transfers, calls into a module and table from before the block, a
  module deployed after it, a failure, a payload out of gas in `keys`, a
  cross-chain transfer and its continuation, proved against a header
  imported below the block. Through `RestSource` against the running node
  as well.
- The node: over chainweb-node 3.2.1's development network
  (`fixtures/development-snapshot`), chains 0 and 1 imported at height 8
  and the other eighteen started from genesis follow in-process peers
  serving the node's recorded blocks to its cut (heights 19 to 21), every
  block run with the node's outputs hash, and the service API answers
  the recorded `/local` (plain, preflight, `rewindDepth`) and `/poll`
  requests with chainweb-node's bodies byte for byte. A reorganisation
  rewinds both chains to where the branches part, runs the heavier one,
  moves `/poll` with it and returns the orphaned command to the mempool,
  and back again. Against the running chainweb-node itself (its service
  API as the peer): all twenty chains imported from its databases at
  height 8, 242 blocks run to its cut with every outputs hash its own,
  the same cut, and the same `/local`, `/poll`, `/send` (a mined and a
  fresh command), header, branch and payload answers.
- Recent mainnet: 80 blocks, four per chain at heights near 7,439,000
  (`kda-chainweb-fixtures/fixtures`), decode, hash and chain; today's rules
  hold at their heights; every coinbase output is byte for byte the one
  the Pact service writes, given the transaction id, log hash and coin
  module hash recorded with it; and the transaction ids follow the three
  commits a command makes.

chainweb-node's own development golden file predates its current
development genesis (its test leaves development out), so development
headers are not checked against it.

## Before the Pact 5 fork

Everything before each network's `pact5` fork ran on Pact 4, which is not
implemented: `validate_block` and `Executor::genesis` refuse such a block
with `PreFork`, so the genesis payloads of mainnet01, testnet04 and
recap-development are hashed and their headers checked, but not executed.
Upgrade transactions (coin v2 to v6, the twenty-chain remediation) all
run below the fork; their recorded commands are kept and decoded as
reference data.

A node starts a chain from a snapshot of its Pact state at a height at or
after the fork, with the branch's headers and the parent's ending
transaction id, and replays from there. What Pact 5 then needs of the
snapshot is what Chainweb's Pact 5 reads from the same database: the
modules, user tables, keysets, namespaces and defpacts Pact 4 stored, in
Pact 4's JSON, which `kda-pact-db` decodes as the reference's legacy
decoders do, and the stored bytes of each module, whose length prices
every load.

The snapshot is a chainweb-node's own Pact database of the chain,
`<database>/0/sqlite/pact-v1-chain-<id>.sqlite`, and the import
(`Store::import_snapshot`) adopts it rather than converting it. Its Pact
tables already have the layout the store's chain databases use (a row per
key and transaction id, `rowkey`, `txid`, `rowdata`, under the same table
names), so the import copies the file (`VACUUM INTO`, as the node's own
backup does, one read transaction, so the node may be running), drops the
checkpointer's bookkeeping (`BlockHistory`, `VersionedTableCreation`,
`VersionedTableMutation`, `TransactionIndex`) and the user tables created
after the block, and rewinds the copy to the block's ending transaction
id with the store's own `reset_to`. Every row keeps its bytes; Pact 4's
rows are read through the legacy decoding on every read, as before. The
block's hash must be the one the node's `BlockHistory` holds at its
height; its header and the headers below it (SPV's window) come from a
`BlockSource` and start the branch. The copy is checked against the node's
file: each table's rows and distinct keys as of the block, every module
decoding, and every module Pact 5 stored hashing again to its own hash
(`kda-pact-ir`, `rehash`); Pact 4's module hashes are of source text the
stored module no longer has. Converting into a fresh database would
instead rewrite every row (on mainnet, the whole Pact state) to get the
same rows under the same names, and leave two layouts to keep apart; the
only difference adoption keeps is that tables the node created have its
`UNIQUE (rowkey, txid)` index where ours declare `(rowkey, txid)`, which
serve the same reads. Chainweb's defpact rows are keyed `PactId "<id>"`
(Pact 4's key, which Pact 5 kept and logs), which `PactState` uses for
every chain, so outputs match whichever wrote the row. The node's own
`TransactionIndex` is not read: the store indexes the request keys of
the blocks it imports and runs, so `/poll` and duplicate checks reach as
far back as the imported history.

An operator starting mainnet needs a chainweb-node database whose Pact
state is at or after the block to start from: their own node's (stop it,
or ask a running one for a copy with `--enable-backup-api
--backup-directory <dir>` and `POST /chainweb/0.0/mainnet01/make-backup?backupPact`,
then `GET .../check-backup/<name>`), or a copy someone publishes (the
chainweb-node docker image's `initialize-db.sh` initialises its database
from a download; whether that includes the Pact databases, and their
size, have not been checked here).
Only `0/sqlite/pact-v1-chain-<id>.sqlite` of each chain is read (twenty
files); the RocksDB directory is not. A database compacted with
chainweb-node's `compact` keeps only its target block in `BlockHistory`,
so it imports at exactly that height. The headers and payloads come from
any node's REST API (`RestSource`), the block and its SPV window (525,600
headers on mainnet since `Chainweb32`, fewer if proofs are known to be
recent). The `import_snapshot` example of `kda-chainweb-store` does both
steps and replays from the node.

## Mainnet

### The reference node

A Haskell chainweb-node 3.2.1 (`cw-node:3.2.1`, the kda-community release
binary on Ubuntu 22.04, amd64 under Rosetta in colima), syncing mainnet01
from chainweb-node's default bootstrap peers, private (it talks only to
them and serves no inbound P2P), with the backup API on:

```
docker volume create cw-mainnet-db
docker run -d --name cw-mainnet --restart unless-stopped --platform linux/amd64 \
  --ulimit nofile=65536:65536 --stop-signal SIGINT --stop-timeout 120 \
  -v cw-mainnet-db:/db -p 127.0.0.1:1948:1848 \
  cw-node:3.2.1 /cw/chainweb-node \
  --chainweb-version=mainnet01 --database-directory=/db \
  --service-port=1848 --service-interface=0.0.0.0 \
  --p2p-port=1789 --enable-private --bootstrap-reachability=0 \
  --enable-backup-api --backup-directory=/db/backups \
  --log-level=info --disable-telemetry-logger
```

The service API is `http://127.0.0.1:1948/chainweb/0.0/mainnet01`.
chainweb-node wants `SIGINT`, which closes its SQLite write-ahead logs;
the backup directory sits on the database's volume so that the RocksDB
checkpoint is hard links.

A node that peers cannot reach does not sync from the bootstrap peers.
Without `--enable-private` it puts its own peer info to each peer, which
tries to reach it back, and every peer sync ends in `ResponseTimeout`; no
cut session starts. With it, each cut session puts the node's cuts to the
peer (`syncSession` races sending against pulling), the peer answers 401
`Unknown peer` (`cutPutHandler` accepts cuts only from peers in its
database), and the session ends and restarts at once: about 270 sessions a
second against the six bootstrap nodes, which slowed and then refused
them; the cut reached height 150 on every chain and stayed there.
Syncing therefore needs a P2P port the bootstrap peers can reach
(`--p2p-hostname` and a forwarded `--p2p-port`), or a peer that already
knows the node.

Sizes: the kda-community full Pact database snapshot of 2026-08-09
(`kda-community/pact-db-snapshot`, release `dbdump-2026-08-09`) is 71.2 GB
compressed and 595 GB of SQLite (read from each file's xz index): chain 0
469 GB, chain 19 30 GB, chains 1, 2 and 8 10 to 16 GB, the others 3.4 to
4.8 GB. A full node adds its RocksDB (headers and payloads) on top, and
`fullHistoricPactState` is on by default. A backup with `backupPact`
copies the Pact databases again (`VACUUM INTO`), and importing them into
this node's store copies them once more, so taking a mainnet node from
backup to shadow needs about three times the Pact databases' size on the
same machine unless the import reads the node's own files.

### From a running reference node to a shadow

1. Back up its Pact state while it runs:

   ```
   NAME=$(curl -s -X POST 'http://127.0.0.1:1948/chainweb/0.0/mainnet01/make-backup?backupPact')
   curl -s http://127.0.0.1:1948/chainweb/0.0/mainnet01/check-backup/$NAME   # until backup-done
   docker cp cw-mainnet:/db/backups/$NAME/0/sqlite/. ./backup/
   ```

   Each chain's `pact-v1-chain-<id>.sqlite` is one consistent copy; the
   chains are copied concurrently, so their heads differ.

2. Pick the block to import at: a height every chain's copy has reached,
   at or after the `pact5` fork.

   ```
   for f in backup/pact-v1-chain-*.sqlite; do
     sqlite3 "$f" 'select max(blockheight) from BlockHistory'; done | sort -n | head -1
   ```

3. Import at that height and shadow the reference, which is also the
   node's only peer:

   ```
   kda-chainweb-node shadow --chainweb-version mainnet01 \
     --database-directory ./ours --snapshot ./backup --at H \
     --known-peer-info 127.0.0.1:1948 --http-peers --enable-ignore-bootstrap-nodes \
     --reference http://127.0.0.1:1948 [--local query.yaml ...] [--max-height M]
   ```

   The headers below the block (`--history`, 1000 by default; SPV proofs
   on mainnet reach back 525,600) and the blocks after it come from the
   reference's service API. A restart with the same database directory
   resumes from the store; `--snapshot` and `--at` are then ignored.
   `run` takes the same flags without the shadow's.

What the shadow compares, every `--every` seconds (10): both cuts; on
each chain every block both have since the import, up to six below the
reference's head, by header hash and by payload with outputs (the first
differing output named with `first_difference`); up to `--polls` (4)
request keys sampled from those blocks, `/poll`ed on both; and at the
highest of those blocks, through `/local` with each node's own
`rewindDepth`, every `--local` query on that chain (a command's JSON, or a
request YAML file signed with its key pairs) and `coin.details` of an
account seen sending there. Every block the node's Pact service refuses is
a divergence too, reported with the reference's block, the request key at
the first differing output and the reference's output. Bodies must be
equal byte for byte, failures included; a difference is asked again once
before it counts, as either node may move between the two answers. The
first round with a divergence prints each in full (both bodies and the
JSON path where they first differ) and exits with status 1; with
`--max-height` the shadow exits 0 once every chain is compared up to it.

## The `development-zk` network

`development` is Chainweb's development network byte for byte: a Haskell
development node joins ours and accepts its blocks. The Groth16 BN254
verifier plugin `zk_groth16_bn254_v1` is not Chainweb's, so a network
that has it is a different network, with its own name and header code.

How Chainweb adds a plugin: the plugins are one global map
(`allVerifierPlugins`), and a version enables them by name through
`_versionVerifierPluginNames`, a rule over fork heights. Hyperlane's
message plugin came in that way (mainnet01 from 4,577,530, testnet06 from
600, development from genesis), with no `Fork` constructor of its own.
Chainweb has 37 forks; the `chainwebZkVerifiers` fork this repository had
added, active on `development` from genesis, is gone.

`ChainwebVersion::development_zk()` is `development` with the name
`development-zk`, the code `0x4000_0001` (outside Chainweb's network codes
and its test versions' range from `0x8000_0000`), and the plugin enabled
from genesis beside Chainweb's three. Forks, genesis payloads and every
other rule are development's; the genesis headers differ by their code,
so no Chainweb node peers with it. It runs in process only:
`kda-chainweb-genesis` has no recorded payload under its code, so
`kda-chainweb-node` does not start it.

Selection is by network id, one name: `ChainwebVersion::local(id, graph)`
is `development-zk` for that id and `development` under any other.
`pact repl|run|test --chains ... --network-id development-zk` and `pact
server --chains ... --network-id development-zk` ask for it; every default
is `development`. `pact dev` always runs `development`.

The plugin's proof is an object with exactly the fields `vk` and `proof`,
each the unpadded base64url of `kda_pact_crypto::zk_verify`'s compressed
encoding (the key at most 64 KiB, the proof 128 bytes). It grants one
capability of the shape `(vk-hash:string inputs:[integer])`, any name: the
capability's own body must pin the key it trusts, as
`kda-pact-network/tests/zk.rs`'s `PROVEN` does with `enforce` and
`enforce-verifier`. It charges 2,500 gas before decoding anything, then
100 a public input, then checks sizes and encodings, the key's hash
(Blake2b-256 of its bytes, a Pact hash), the input count against the key,
each input in `0 <= x < r`, and the pairing.

The gas is calibrated on Pact 5's table, where one gas is 2.5 us: a
verification measured 1.4 ms plus 55 us an input on an Apple M-series
machine, charged at about four times that. The other anchors do not fit.
Hyperlane's 16,250 gas for one secp256k1 recovery (70 us here) would put
a two-input verification at 320,000 gas, past the mempool's 150,000 limit
on a command; EIP-1108's prices are EVM gas. Pact 5's own BN254 natives
are far cheaper than their time (`pairing-check` charges 3.76 gas a pair
plus 11.6, and four pairs take 3.7 to 4.5 ms here), so the pure-Pact
verifier `kda-pact-zk-kadena` emits costs 779 gas for two inputs where the
plugin costs 2,700. That is the reference's table and stays as it is.

The audit of 2026-12-04 found, besides the gating:

- Several encodings of one proof: a JSON string or an object, base64url or
  the standard alphabet, padded or not, inputs as JSON numbers, strings or
  `{"int": ...}` and repeated in the proof beside the capability. Now one:
  the object above, inputs only in the capability.
- arkworks checks that a compressed point is on the curve, in the
  prime-order subgroup (G1's cofactor is 1), has `x < p` and not both flag
  bits, but reads the point at infinity from its flag whatever the x bytes
  beside it. Every point must now be the bytes it compresses to, so a key
  has one encoding and one hash. Points at infinity are refused except in
  the key's input terms.
- The per-input charge (50 gas) left half the base charge's margin over
  the measured cost; it is 100 now. A per-kilobyte charge on the key is
  gone: a key's length follows from its input count, which is checked
  before any point is decompressed. Inputs above 254 bits are refused
  before conversion.
- Groth16 proofs can be re-randomised, so a contract must key nullifiers
  on public inputs, never on proof bytes.
- Determinism: exact field arithmetic, verifiers grouped in a `BTreeMap`,
  gas in saturating `u64`.

Not done here, and open:

- Whether to keep the plugin and `development-zk` at all: the pure-Pact
  verifiers `kda-pact-zk-kadena` emits verify the same proofs on every
  real network, for less gas. That crate emits no plugin call, so nothing
  it produces is refused on `development`.
- `pact dev` on `development-zk` needs `network-id` on a local network in
  `pact.toml`, which `project-and-deploy.md` reserves for remote networks
  (`kda-pact-project/tests/manifest.rs` asserts the refusal).
- `ZK_COMMITMENT` SPV (`kda-chainweb-spv`) is reachable only through an
  oracle whose `zk_spv_enabled` is true, and no oracle's is, so no
  network accepts it: wire it to `development-zk` or remove it.

## Phases

1. Definitions and the first crates (done). Done: the crates above marked
   as existing, `kda-pact-network` built on them with its tests unchanged;
   mainnet01, testnet04 and recap-development defined; their genesis
   headers equal chainweb-node's golden hashes and their genesis payloads
   their recorded hashes; development blocks validate through
   `validate_block` and through a `BlockStream`.
2. One block executor on Pact 5. The `Engine` trait, the Pact 5 engine
   over `kda-pact-vm`, and the block executor (done); blocks before the
   `pact5` fork refused as pre-fork.
3. Store, snapshot bootstrap and mainnet replay. `kda-chainweb-store`
   (started: stores, branches, Pact state, replay, resume, snapshot
   import), and the node's `replay` command over `RestSource`. Done: a
   mainnet chain starts from a snapshot at or after the `pact5` fork and
   replays to a recent height on all twenty chains with every block's
   outputs hash equal to the node's, and resumes from its store after a
   restart. The Pact 5-era rules above are in, the legacy keccak patch
   included.
4. Consensus. Header and cut validation in `kda-chainweb-header`
   (implemented; the recorded windows above validate). Done: every
   mainnet header from genesis validates (proof of work, targets across
   the difficulty forks, epochs, weight, braiding), and tampering with
   any field is refused.
5. The node. Mempool, sync from peers, mining API, REST, the binary. Done:
   a node syncs mainnet from peers and follows the tip; its service API
   answers wallets and the SDK as chainweb-node's does (bodies, codes,
   errors); it mines a development network through the mining API; and
   `pact server --chains` serves the simulator through the same REST
   crate.
