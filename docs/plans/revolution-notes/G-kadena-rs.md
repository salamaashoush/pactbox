# G. kadena-rs: where the Chainweb Revolution lands

Pinned: `~/Workspace/kadena-rs` at `ba76bec2d23beea62d406dd6ba19f52c33877b3d` (branch `main`, clean).
Read-only survey; nothing built or run. Paths below are relative to `~/Workspace/kadena-rs`.
Reference baseline the repo claims: chainweb-node `4a16005f` (3.2.1 + 3 commits) and Pact 5.4.1
(`docs/plans/chainweb.md:10-14`, `crates/kda-chainweb-genesis/README.md:3-5`).

Docs read: `CLAUDE.md`, `docs/architecture.md` (multi-chain 215-227, conformance 267+),
`docs/plans/chainweb.md` (all), `docs/multi-chain.md` (1-130), `docs/operator-guide.md` (20-200),
`docs/plans/upstream-2026-12.md` (all).

## 0. What the repo already says about the Revolution

- `docs/plans/upstream-2026-12.md:22-26`: Revolution = consensus layer + per-chain payload providers
  (Pact, EVM via kadena-reth, Minimal); "no date".
- `docs/plans/upstream-2026-12.md:149-170` (section 6, "track; take the cheap pieces as it nears merge"):
  - 6.1 (S each): `HashedAdjacentRecord` fork and its PoW input; snapshot import reading `BlockHistory2`
    (with #55's `ctxData`); new payload P2P routes; `/info` `nodePayloadProviders`; miner rewards in GStu;
    `digraph` graphs (d4k4 and the rest); `evm-*` versions; re-pin development genesis.
  - 6.2 (M): config schema (`payloadProviders` with #52 chain ranges, moved/removed keys); API removals
    (`/block*`, update-stream fields, Pact SPV routes replaced by `/spv/chain/...`).
  - 6.3 (M): "A Minimal payload provider, node and simulator."
  - 6.4 (L-XL), the EVM decision text, verbatim (lines 165-167): "An EVM payload provider (Engine API with
    JWT, Eth header Merkle payload hash, withdrawal rewards, reth orchestration) belongs in the node, not
    the browser simulator. L to XL."
  - 6.5: `/info` `ForkHeight` JSON and `nodeForkNumber` (#34), `/send` `/local` error texts (#45), padded
    base64url refused (#47).
- Section 5.2 (`upstream-2026-12.md:136-139`): `Chainweb33` at fork number 2 needs "generalise
  `Fork::by_fork_number`, which hard-codes `Chainweb32`".
- Simulator-vs-node decision (`docs/plans/chainweb.md:366-375`): replacing `kda-pact-network` with a node
  mode "was considered and rejected": REPL/playground run it in wasm, synchronously, no threads/disk/sockets,
  deterministic; "anything a node also needs lives in a Chainweb crate". Also `chainweb.md:225-227`
  (simulator sealing stays in `kda-pact-network`) and `chainweb.md:237-240` (`MiningSchedule` lives in
  `kda-chainweb-pact`, not the miner crate, because the simulator builds for the browser and the miner
  crate pulls wgpu/ureq/tokio).
- Grep for `evm`, `reth`, `engine api`, `payload provider`, `payloadProvider`, `GStu`, `BlockHistory2`,
  `HashedAdjacentRecord`, `d4k4`, `Minimal` across the repo (excluding target/node_modules): hits only in
  `docs/plans/upstream-2026-12.md` (lines 24-25, 155-166). No code exists for any of it.
- EVM-adjacent code that does exist: Ethereum receipt proofs `/spv/eth` (`crates/kda-chainweb-spv/src/eth.rs`,
  `receipt_proof` at :55; RLP, MPT, consensus headers) and the Keccak-256 Merkle variant
  (`crates/kda-chainweb-payload/src/merkle.rs:73-77`, `MerkleHash::Keccak256`).

## 1. Crate by crate: types and seams

### kda-chainweb-version (no deps, no I/O; carried into wasm, `src/lib.rs:7-8`)

- Fork enum: `crates/kda-chainweb-version/src/fork.rs:10-49`, 37 variants in Chainweb's order;
  `Fork::ALL: [Self; 37]` at :52-90; `name()` at :94-134 (config spelling).
  - Derives `Ord`; used only as a `BTreeMap` key in `Forks` (`fork.rs:217`). Nothing serializes the enum
    index: no `as u8/usize`, no `ALL.position`; `fork.name()` is only used in test messages
    (`versions.rs:714,731`). Fork state on the wire is the header's `fork_state` u64, not the enum
    (`header.rs` `fork_number`/`fork_votes`/`fork_state`, :303-319).
  - `by_fork_number()` (`fork.rs:139-141`) hard-codes `self == Self::Chainweb32`. `Forks::active`
    (:260-267) picks `ForkHeight::Number(fork_number)` vs `Height(height)` from it. A Revolution fork
    activated by vote (HashedAdjacentRecord, Chainweb33) must be added here.
  - `ForkHeight` (:148-153) `Genesis | Height(u64) | Number(u32) | Never`, Chainweb's ordering (:155-180);
    `reached` (:187-189) is what `Rule::at` uses.
  - Adding a variant: append to enum + `ALL` (array length 37 is in the type) + `name()`, then define it in
    every real network's table: test `real_networks_define_every_fork_on_every_chain`
    (`versions.rs:722-737`) fails otherwise; development sets every fork to `Genesis` except
    `MigratePlatformShare` (`versions.rs:280-286`), so a new fork is active at genesis on devnet by default.
- `ChainwebVersion` struct: `crates/kda-chainweb-version/src/version.rs:19-57`. Fields: `name`, `code`,
  `graph`, `earlier_graphs: Vec<(ChainGraph, u64)>`, `forks`, `fork_number`, `fork_vote_casting_length`,
  `block_delay`, `window`, `genesis` (`Genesis{time,target}: OnChains<..>` :191-196), `upgrades`,
  `max_block_gas_limit`, `spv_proof_root_valid_window`, `initial_gas_model`, `verifier_plugins`
  (all `Rule<T>` :257-282), `gas_fee_quirks`, `cheats`, `bootstrap_peers`, `peer_validation`.
  - Where a per-chain provider type would go: a new field `payload_providers: OnChains<Provider>`
    (`OnChains` at `fork.rs:200-213` already gives "all" or per-chain map), beside `genesis`. #52's chain
    ranges would map onto `OnChains::Each`.
  - Unused seam: `Cheats { disable_pow, fake_first_epoch_start, disable_pact }` (`version.rs:304-312`);
    `disable_pact` is set `false` in every version (`versions.rs:304,389,483,573,666`) and read nowhere
    in the workspace (grep). It is the closest existing knob to "this chain has no Pact".
  - Height helpers: `graph_at` (:62-68), `latest_behavior_height` (:74-88, feeds `/info`),
    `genesis_height` (:94-103), `effective_window`, fork-epoch helpers (:133-161, `votes_decide` 2/3 with
    half-even rounding), `upgrade_at` (:167-179).
- Networks (`crates/kda-chainweb-version/src/versions.rs`): `development()` :274-309 (code 2, twenty graph,
  fork_number 1, `disable_pow: true`), `development_with(graph)` :313-318, `mainnet01()` :322,
  `testnet04()` :398, `testnet06()` :494, `recap_development()` :583; `mainnet_forks()` :199 (Chainweb32 at
  `Number(1)`, :264). Registration points for `evm-*` versions: `by_code` :675-686, `by_name` :688-697,
  plus every name/code switch listed under "version registration" below.
- Graphs: `crates/kda-chainweb-version/src/graph.rs`. `ChainGraph { name, adjacency: Vec<Vec<ChainId>> }`
  (:12-16); chains are dense `0..order` (`contains` :224-226, `chains` :219). `ChainGraph::new` (:90-123)
  validates any adjacency (symmetric, connected). Built-ins: `singleton/pair/triangle/petersen/twenty`
  (:136-171); `known()` takes `&[[u32; 3]]` (:125-133), i.e. degree 3 only, so d4k4 (degree 4) cannot use
  `known` as written; `by_name` (:175-184), `of_order` (:188-197, 1/2/3/10/20 only), `parse` (:202-207)
  is what `--chains` takes. Diameter feeds fork pruning (`store/src/compact.rs:442`).
- Haskell `HashMap` order (`src/hash_map.rs`) is computed (hashable 1.5.1.0 + unordered-containers
  0.2.21, :1-11), not a table, so it extends to more chains.
- Other name-keyed helpers in this crate: `service_api` :42, `funding` :86 (testnet06 faucet being changed
  in flight, see 4), `xchain_gas_station` :107.

### kda-chainweb-payload

- Merkle tag constants (a `mod tag` of `u16` consts, not an enum): `crates/kda-chainweb-payload/src/merkle.rs:29-44`
  (CHAIN_ID 0x02, BLOCK_HEIGHT 0x03, BLOCK_WEIGHT 0x04, FORK_STATE 0x06, BLOCK_CREATION_TIME 0x07,
  CHAINWEB_VERSION 0x08, HASH_TARGET 0x11, TRANSACTION 0x13, TRANSACTION_OUTPUT 0x14, MINER_DATA 0x17,
  COINBASE_OUTPUT 0x18, EPOCH_START_TIME 0x19, BLOCK_NONCE 0x20, OUTPUT_EVENTS 0x30). New tags for
  Eth header fields / adjacent record go here. `tagged()` :48-54; `MerkleHash {Sha512t256, Keccak256}` :73-77.
- `PayloadHash(pub Digest)` (`src/payload.rs:16`), base64url text (:18-35). Today it is always the
  Pact payload root: `BlockPayload::new` (:101-111) = tree(transactionsHash, outputsHash). An EVM
  provider's "Eth header Merkle payload hash" needs a different constructor; `PayloadHash` itself is just
  32 bytes, so the type survives.
- Pact-shaped payload types: `BlockTransactions{miner_data, transactions}` :41-54,
  `BlockOutputs{coinbase, outputs}` :57-76, `BlockPayload` :93-120, `PayloadWithOutputs` :126 (JSON
  `from_json` :179, `to_json` :243, binary `encode` :291-309, `encode_data` :312-326), `PayloadData`
  :336 (`with_outputs` :431). Everything downstream (store, REST, follower, shadow, indexer) passes
  `PayloadWithOutputs`; there is no provider-neutral payload type.

### kda-chainweb-header

- Exports: `src/lib.rs:12-22`.
- `HeaderFields` (`src/header.rs:47-62`): fork_state, creation_time, parent, `adjacents: Vec<(ChainId,
  BlockHash)>`, target, payload_hash, chain, weight, height, version (code), epoch_start, nonce.
  `BlockHeader::new` sorts adjacents and hashes `items()` (:72-77, items :348-366: 11 tagged fields then
  one `Tree` node per adjacent parent). Positions `PARENT_POSITION=2`, `PAYLOAD_POSITION=4`,
  `HEADER_FIELDS=11` (:42-44), used by SPV.
- Binary encoding and PoW input are the same function: `encode_without_hash` (`header.rs:186-207`):
  fork_state, time, parent, `u16` count + `(u32 chain, hash)` per adjacent, target, payload hash, chain,
  weight, height, version, epoch_start, nonce. `encode` (:177-181) appends the hash; `decode_without_hash`
  (:227-266) is the inverse and is what a solved-work body is parsed with. `pow_hash` (:211-213) =
  `difficulty::pow_hash` = Blake2s-256 (`src/difficulty.rs:29-31`), `meets_target` :36.
  - HashedAdjacentRecord seam: the PoW input is not version- or fork-aware anywhere; it is the header
    bytes. A fork that hashes the adjacent record needs a "work bytes of a header at its fork" function
    and a reverse mapping from solved work back to a header (today `decode_without_hash`), and every
    caller below switched to it.
- Every site that builds or parses work bytes, or hashes PoW:
  - `src/work.rs`: `TIME_OFFSET = 8` (:19), `NONCE_LEN = 8` (:21, nonce = last 8 bytes), `MIN_WORK = 178`
    (:23, a header with zero adjacents), `Work::new` length check (:32-34), `Work::of` =
    `encode_without_hash` (:37-39), `nonce_offset` = len-8 (:53-55), `set_creation_time` (:73-75),
    `pow_hash`/`meets` (:79-87); `WorkHeader{chain,target,work}` encode = 4-byte LE chain + 32-byte target +
    work (:117-123), decode (:126-134); `encode_chain`/`decode_chain` (:139-146). Test pins 286-byte work
    and nonce offset 278 (:180-187).
  - Header validation PoW: `crates/kda-chainweb-header/src/validation.rs:465`
    (`genesis || v.cheats.disable_pow || meets_target(b.target(), &b.pow_hash())`).
  - Node mining: `crates/kda-chainweb-node/src/mining.rs:571` (`/mining/solved` body via
    `decode_without_hash`), :372 (in-node miner), :997 (`WorkHeader::of`), :1007 + :1141-1143 (PoW check).
  - REST update streams: `crates/kda-chainweb-rest/src/updates.rs:230` (`powHash` field from `header.pow_hash()`).
  - Indexer: `crates/kda-chainweb-indexer/src/graphql/block.rs:163-164` (powHash), `src/index.rs:158,378`
    and `src/query.rs:21` store headers as `encode_without_hash` bytes and decode them back.
  - Miner crate: CPU `crates/kda-chainweb-miner/src/worker/cpu.rs:110-118` (midstate over all 64-byte
    blocks before the last; `offset` only if nonce in final block), `:177` (`len - NONCE_LEN`), `:58`
    (creation time reset every second); doc says "usual 286-byte work" (:6). GPU
    `src/worker/gpu/mod.rs:252-282` (`Params::of`: errors "the nonce is not in the final block" :257-259,
    passes message length, word and bit offset of the nonce to the kernel), `:230` (creation time).
    WGSL kernel `src/worker/gpu/blake2s.wgsl:13-25,53-68` is length-generic (length and nonce word/bit
    offset are uniforms). Hard-coded 286 only in tuning `gpu/mod.rs:318`, tests `gpu/mod.rs:523` (lengths
    178..330), `:541`, `cpu.rs:209`, `benches/search.rs:14`, `examples/hashrate.rs:21`. Stratum: work is
    hex of the bytes, nonce = nonce1 (2 bytes) + nonce2 (6 bytes) composed into the last 8 bytes
    (`src/stratum/protocol.rs:26-29`, `server.rs:379-381`), time moved by `set_creation_time`
    (`server.rs:228`). No component assumes a fixed work length; all assume (a) nonce = last 8 bytes,
    (b) creation time at byte 8, (c) the nonce lies in the final Blake2s block. A shorter fixed-length work
    (hashed adjacent record) keeps all three; only `MIN_WORK` and the work/header round trip change.
- Validation entry points (`validation.rs`): `Versions` registry (:211-240, `known()` :222-230 lists the
  five networks), `Headers` trait (:244-250), `validate` (:281-290) = `resolve` (:299-335, parents and
  adjacent parents) + `validate_step` (:342-348: `intrinsic` :454, `chain_rules` :493, `web_rules` :540),
  `validate_intrinsic` (:356), `validate_chain_step` (:372). Adjacent-chain check against `graph_at`
  (:470-478). Fork-number rules (:486-489, :525-537).
  - `before()` (:426-428) calls `forks.active(fork, chain, height, 0)`: fork number hard-wired to 0, so a
    by-fork-number fork can never be "active" through `before`; a HashedAdjacentRecord guard in validation
    must pass the parent's fork number instead.
  - Miner-side header construction: `pow_target` :625, `epoch_start` :674, `next_fork_state` :699-722
    (votes while `number < target_fork`), `child_fields` :726-751 (the only place new headers' fields are
    made; used by node mining and the simulator).
- Cuts (`src/cut.rs`): `Cut::new` :128, `Cut::genesis` :152, `extension` :201 (Chainweb's
  `getCutExtension`, used by `/mining/work`), `join_into_heavier` :249, `extend` :321; all graph-aware via
  `graph_at` (:131,154,212,310,326).
- Genesis headers (`src/genesis.rs`): `genesis_parent_hash` :16-26, `genesis_fields` :30-53 (payload hash
  passed in), `genesis_header` :56.

### kda-chainweb-genesis

- Recorded payloads by version code: `crates/kda-chainweb-genesis/src/lib.rs:62-89`
  (`genesis_payload_json`, match on `version.code` :69-81), `genesis_payload` :91, `upgrade_text` :99.
- Provenance and refresh procedure: `crates/kda-chainweb-genesis/README.md:3-50` (`extract.py` over
  chainweb-node `src/Chainweb/BlockHeader/Genesis/*.hs`, golden hashes from `test/golden/`, testnet06
  hashes recorded from the `cw-node:3.2.1` container). Re-pinning the development genesis and adding
  `evm-*` genesis payloads goes through `extract.py` plus new arms here. An EVM chain's genesis payload is
  not a `PayloadWithOutputs`, so the return type is Pact-shaped today.
- Tests: `tests/genesis.rs` (payload hashes, golden header hashes), `tests/synthetic.rs` (development and
  testnet04 grown from genesis with `child_fields`).

### kda-chainweb-fixtures

- `src/lib.rs:10-12` `path(name)` = `CARGO_MANIFEST_DIR/fixtures/<name>`; dev-dependency only.
- Contents (2.7 MB): `mainnet01-headers.json`, `mainnet01-recent.json`, `development-snapshot/`
  (`chain-0.sqlite.zst`, `chain-1.sqlite.zst`, `blocks.json`, `service.json`, `requests/`),
  `development-service/` (`blocks.json`, `service.json`, `eth.json`, `header-updates.txt`,
  `block-updates.txt`, `stream-cut.json`, `config.json`, `requests/`). Provenance in
  `crates/kda-chainweb-fixtures/README.md` (see section 2).
- Tests here: `tests/consensus.rs` (mainnet header validation), `tests/recent.rs` (recent mainnet blocks,
  coinbase byte-for-byte incl. reward at :133).

### kda-chainweb-spv

- `crates/kda-chainweb-spv/src/lib.rs`: `OutputProof` :40 (JSON/base64), `HeaderOracle` :119,
  `verify_spv` :208, `verify_continuation` :246. Builder: `src/build.rs` `ProofSource` trait :16,
  `output_proof` :58 (implemented by the node and the simulator). `/spv2` events: `src/events.rs`
  `events_proof` :95 (SHA-512/256 or Keccak). Eth receipts: `src/eth.rs:55`.
- Proofs walk `PAYLOAD_POSITION`/`OUTPUTS_POSITION` through the Pact payload tree; a new
  `/spv/chain/...` route (replacing `pact/spv*`) and SPV for non-Pact chains need a provider-specific
  subject/tree.

### kda-chainweb-pact (the Pact service; where "payload provider = Pact" already effectively lives)

- `crates/kda-chainweb-pact/src/lib.rs:26-45` exports. `Engine` trait (`src/engine.rs:33-85`: `upgrade`,
  `coinbase(miner, reward)`, `command`, `genesis`), one impl `Pact5` (:95, :104).
- `Executor` (`src/block.rs:168-170`, holds `pact5: Pact5`):
  - `validate(state, version, parent, header, &PayloadWithOutputs, in_block)` :186-205 (run then compare
    outputs), `validate_data(.., PayloadData, ..)` :215-240 (run, attach outputs, check hash), private
    `run` :242-277 (NotAChild/PayloadMismatch checks, `executes` gate :269, `set_legacy_natives`,
    `begin_block`/`end_block`), `genesis` :289; free `validate_block` :402; `execute` :413-482 (miner from
    `miner_data`, `validate_parsed` per tx with intra-block `seen` set :444-445, upgrade, reward + coinbase
    :451-453, commands under the block gas limit).
  - `executes(version, chain, height)` :37-39 = `Fork::Pact5` active: the existing "does this chain run
    Pact here" gate, per chain and height. A provider check would sit next to it.
  - Block building for mining: `Executor::new_block` (`src/create.rs:99-147`) with `BlockLimits`
    (:48-66), `BlockFill` (:39), `NewBlock{payload, commands, gas_left, invalid, timed_out}` (:77-88);
    reward at `create.rs:199`.
- Miner rewards (`src/miner.rs`): table `rewards/miner_rewards.csv` parsed into stu (10^-12 KDA) with
  `round_to(12)` (:87-96). `block_reward(height, chains)` (:103-115): entry at or above height
  (`partition_point(h < height)`), `total_stu / chains` rounded `Rounding::HalfEven` to 0 places (integer
  stu), returned as `Decimal::new(12, stu).normalize()` (KDA). Out of table -> 0. `rewards_between`
  :120-135 (indexer supply). Callers pass `version.graph_at(height).order()`: `block.rs:452`,
  `create.rs:199`; simulator passes `self.chains.len()` (`kda-pact-network/src/network.rs:945`); tests
  `kda-chainweb-fixtures/tests/recent.rs:133`; supply `kda-chainweb-indexer/src/supply.rs:66`. Pinned
  values: `block_reward(1,20) = 1.1522615`, `(1,3) = 7.681743333333` (:143-148). GStu rewards change the
  unit/rounding here and in the CSV parse.
- `Miner{account, predicate, public_keys}` (:14-19), `Miner::none()` = `NoMiner`/`<` (:25-31),
  `to_json` (miner data) :45-54, `from_json` :59-73.
- Fork-guarded flags: `src/flags.rs` (`disabled_before` :8-16, `fork_flags` :23-35), fork sets in
  `src/exec.rs:28-37`.
- `MiningSchedule` (`src/schedule.rs`), `PactState` (`src/state.rs`), `validate` (mempool pre-insert,
  `/local` preflight).

### kda-chainweb-sync

- Block source + REST/P2P client. `RestSource`/`NodeApi` (`crates/kda-chainweb-sync/src/rest.rs`):
  `cut` :143, `put_cut` :157, `headers` :195, `branch` :206, `payloads` :278-288 (`POST
  chain/{c}/payload/outputs/batch` then `GET payload/<h>/outputs`), `parse_payload_batch` :406 (returns
  `PayloadWithOutputs`). P2P: `src/p2p.rs` (`sync_peers` :245, `detect_host` :132), TLS/peer id in
  `tls.rs`/`certificate.rs`, `PeerDb` in `peer.rs`, pacer `pacer.rs`. New payload P2P routes land in
  `rest.rs` `payloads` and the follower's fetch path.
- `Recorded` source (`src/recorded.rs:1-5` format: `{"version","chains":{"<id>":[{"header","payload"}]}}`)
  and the `record_blocks` example (`examples/record_blocks.rs:1-10`).

### kda-chainweb-mempool

- Pact-only: `Transaction::decode` parses a Pact `Command` + `Payload`
  (`crates/kda-chainweb-mempool/src/transaction.rs:71-75`); `Pool` sync protocol in `src/sync.rs`. An EVM
  chain has no Chainweb mempool (reth owns it); a Minimal chain has none either. Node creates one per
  worker unconditionally (`kda-chainweb-node/src/worker.rs:142-143`).

### kda-chainweb-store

- Layout: `blocks/` RocksDB with CFs `crates/kda-chainweb-store/src/db.rs:27-38` (`meta`, `headers`,
  `headers_by_height`, `headers_by_payload`, `payloads`, `payload_data`, `branch`, `branch_by_hash`, `cut`,
  `transactions`, `tx_by_height`, `refused`); one `chain-<id>/` RocksDB per chain for Pact state (`rows`,
  `tx_index`, `tables`; `docs/plans/chainweb.md:150-168`, `src/pact.rs`). Version code pinned in `meta`
  (`src/lib.rs:211-225`).
- Payload storage: `PayloadWithOutputs::to_json` into `payloads` (`lib.rs:880-883`), `PayloadData` JSON into
  `payload_data` until run (`lib.rs:277-289`). Format is Pact JSON.
- Pact-everywhere assumptions:
  - `branch` value = hash + optional ending Pact `TxId` (`db.rs:303-326`, 41 bytes; the option exists but
    `extend` always writes `Some`, `lib.rs:411-430`); `head()` returns `(BlockHeader, TxId)` (`lib.rs:325`).
  - `stage_transactions` parses every payload transaction as a Pact `Command` to index request keys
    (`lib.rs:950-968`), called from `extend` (:428).
  - `open_chain` opens `chain-<id>` Pact state for any chain in the graph (`lib.rs:704-716`);
    `local_snapshot` :725; `init_genesis` runs the Pact genesis (`lib.rs:745-769`).
- Snapshot import (`src/snapshot.rs`): requires all four checkpointer tables (`CHECKPOINTER` :42-47,
  check :202-206); `SELECT hash, endingtxid FROM BlockHistory WHERE blockheight = ?` (:207-213); `SELECT
  tablename FROM VersionedTableCreation WHERE createBlockheight > ?` (:226-229); per-table
  `count(*)/count(DISTINCT rowkey) ... WHERE txid < ?` (:236-240) and row copy `SELECT rowkey, txid, rowdata`
  (:307). `BlockHistory2` support = these queries + the table list. Node caller:
  `crates/kda-chainweb-node/src/node.rs:392-429` (`pact-v1-chain-<id>.sqlite`).
- Compaction retention (`src/compact.rs`): `Retention{depth, pact, blocks, keep, transaction_index}`
  (:42-55); `Retention::chainweb` (:61-73) matches `version.name` against `"mainnet01" | "testnet04"` for
  the 1,000-block safe depth (evm-* names would need adding), `keep: 2_000`; `compaction_target` :133;
  `compact_blocks` :214-250 (SPV window from the version rule); `prune_forks` :441 (3 x graph diameter).
  In-flight change: `fix/upstream-parity` "keep the transaction index for the longest TTL" (498577b).

### kda-chainweb-rest

- `Backend` trait (`crates/kda-chainweb-rest/src/backend.rs:59-221`): `version`, `heads`, `on_branch`,
  `header`, `headers_from`, `payload -> PayloadWithOutputs` (:102), `send`, `local`, `poll`, `locate`, `spv
  -> OutputProof` (:140), `make_blocks`, `produce`, `header_stream`, `config`, mempool methods. Pact
  surface is baked into the trait. Impls: node `crates/kda-chainweb-node/src/rest.rs:72` (payload :110,
  local :126, spv :151), simulator `crates/kda-pact-network/src/rest.rs:264`.
- Service routes, `endpoint()` (`src/routes.rs:147-197`): `/info` :152, `/health-check`, `/make-blocks`;
  under `/chainweb/0.0/<v>/`: `cut`, `header/updates` :157, `block/updates` :158, `chain/<c>/hash` :165,
  `hash/branch` :166, `block` :167, `block/branch` :168, `header`, `header/branch`, `header/<h>`,
  `pact/api/v1/{send,poll,listen,local}`, `pact/spv` :184, `pact/spv2` :185, `pact/spv/eth` :186,
  `payload/batch` :187, `payload/outputs/batch` :188, `payload/<h>` :189, `payload/<h>/outputs` :192.
  Revolution removals (`/block*`, `pact/spv*`) and the new `/spv/chain/...` route are edits here.
- `/info`: `info_json` (`routes.rs:404-475`), keys in order nodeApiVersion, nodeBlockDelay, nodeChains,
  nodeGenesisHeights, nodeGraphHistory, nodeHistoricalChains, nodeLatestBehaviorHeight,
  nodeNumberOfChains, nodePackageVersion, nodeVersion. `nodePayloadProviders`, `nodeForkNumber`,
  `ForkHeight` go here.
- P2P routes (`src/p2p.rs:227-266`, router :93): `config`, `cut`, `cut/peer`, `chain/<c>/header`,
  `header/branch`, `header/<h>`, `payload/batch`, `payload/outputs/batch`, `payload/<h>`,
  `payload/<h>/outputs`, `mempool/{peer,insert,member,lookup,getPending}`. New payload P2P routes go here.
- Update streams (`src/updates.rs`): `BlockHeader` event = header object, `payloadWithOutputs` (block
  stream), `powHash`, `target`, `txCount` (:214-238), `MAX_UPDATE_STREAMS = 2000` (:38). Update-stream
  field removals are edits to `event`.

### kda-chainweb-node

- Coupling of consensus and Pact (the split point for a payload-provider trait):
  - `Node` (`src/node.rs:154-161`) owns `chains: RwLock<BTreeMap<ChainId, ChainWorker>>`; `open_with`
    (:178-213) spawns a worker for every chain with a stored head; `start_from_genesis` (:332-383) only
    for chains where `executes` (:345); `import_snapshot` (:392-429); `advance(&Cut)` (:433-462) fans the
    cut out to each worker (`start_advance`) and collects per-chain results; `new_blocks_parallel` :693;
    `local` :579, `poll` :645, `spv_proof` :728.
  - `ChainWorker` (`src/worker.rs:103-166`) thread per chain owning `Executor`, `ChainState` (Pact) and
    `Mempool` (spawn :112-160). `ChainJob` enum (:51-100): Advance, Submit, NewBlock, Compact, mempool
    jobs. `Runner` (:271-278).
  - Validation of a cut's blocks: `Runner::advance` (:358-432) walks back to the branch, refuses
    known-bad, checks `reorg_limit`, then per block `begin_scope` -> `validate_in_scope` -> `commit_scope`
    -> `store.extend(header, end_txid)` (:397-410) and `mempool.mark_validated`.
    `validate_in_scope` (:513-571) chooses `Executor::validate` (payload with outputs) or
    `validate_data` (payload data, outputs computed) (:556-565), with the in-block duplicate lookup through
    the store.
  - Rewind/reorg: `Runner::reorg` (:434-511): `begin_scope_at(fork_end)` (Pact txid of the fork block),
    validate each new block on an overlay oracle, then `commit_scope` + `store.replace_branch`, orphaned
    transactions back to the mempool (`process_fork`). Rewind is entirely Pact-txid based.
  - Mining block construction: `Runner::new_block` (:628-664): `Executor::new_block` inside a discarded
    scope, mempool `get_block` fill, badlist on invalid.
  - Cut loop: `src/serve.rs:332-357` (`spawn_cut_loop` calls `node.advance`), `main.rs:417-500` (`run`),
    `main.rs:721` (`follow_cuts`), refusals fed back with `take_back` (:707-715 -> `Follower::refuse`).
  - So a provider trait would replace the `(Executor, ChainState, Mempool)` triple inside `Runner` with
    a per-chain provider object exposing validate(parent, header, payload), new_block(parent, miner),
    rewind/reorg to a block, and optional mempool/local/poll/spv; `store.extend`'s TxId and
    `stage_transactions` would become provider-defined.
- Follower (`src/follow.rs`, no Pact, lines 1-31 describe it): fetches headers via `header/branch`,
  payloads via `fetch_payloads`/`store_blocks` (:677-760) into the store as `PayloadWithOutputs` or
  `PayloadData` from a pushed cut (:614-615), `refuse` :268, `offered` :494 (P2P put cut).
- Mining coordination (`src/mining.rs`):
  - `MiningConfig` (:56-78: `miners: Vec<Miner>`, `request_limit`, update streams, `payload_refresh`,
    `target_fork_override`, `mined`, `in_node`).
  - Routes under `/chainweb/0.0/<v>/mining/{work,solved,updates}` (:388-422).
  - `/mining/work` (`work` :457-478): optional `?chain=` (:481-497), body required and parsed by
    `parse_miner` (:500-539: `account`, `public-keys`, `predicate`, aeson-shaped errors); identity check
    `self.config.miners.iter().position(|m| m == miner)` -> 403 "Unauthorized Miner" (:948-953); primed
    blocks keyed `(miner_idx, chain)` (:780-790, :968); issued work keyed by payload hash (:994-996). "Mining
    API without miner body" means dropping `parse_miner`, keying primed blocks by chain only, and making the
    payload's miner the node's configured one.
  - `refresh` (:765-833) builds one block per (miner, chain) via `node.new_blocks_parallel`; `work`
    (:940-998) uses `Cut::extension` + `child_fields(.., self.target_fork())` (:980-988); `solve`
    (:1002-1022) PoW check; `target_fork` (:1025-1031); `publish` (:1033-1074): `cut.extend`, `validate`,
    `insert_payload`, `insert_header`, `node.advance`.
  - Miner client side: `crates/kda-chainweb-miner/src/client.rs:127-134` sends the miner JSON as the
    GET body; built by `mine::miner_json` (`src/mine.rs:256-262`) from `--public-key`/`--account`
    (`src/lib.rs:45`). `info()` reads `nodeVersion`/`nodeNumberOfChains` (`client.rs:97-119`).
- Config (`src/config/mod.rs`): `defaults.yaml` = chainweb-node 3.2.1's `--print-config` (:38, 102 lines);
  `SUPPORTED` (:41-93) keys acted on; anything else must stay at default or is refused (`unsupported`
  :331-350); unknown keys reported (`merge` :304-327); `ACCUMULATED` lists (:96-100); `HIDDEN` for
  `GET /config` (:214-222); node-own keys `OWN` (:244-246). `payloadProviders` would be a new
  `defaults.yaml` subtree, `SUPPORTED` entries, and a `Config` field. In-flight: `fix/upstream-parity`
  worktree has uncommitted edits to `config/mod.rs`, `config/cli.rs` (localTimeout).
- Flags (`src/config/cli.rs`): `Overrides` (:18-) with ~50 flags (`--chainweb-version`,
  `--database-directory`, `--known-peer-info`, `--enable-mining-coordination`, `--mining-public-key`,
  `--mining-target-fork-override`, `--enable-node-mining`, `--node-mining-*`, `--header-stream`,
  `--block-gas-limit`, `--reorg-limit`, `--prune-chain-database`, backup, indexer, logging); `apply` :308.
  Subcommands `follow`, `run`, `shadow`, `compact` (`src/main.rs:52-109`); `version_of` = `by_name`
  (:163-165); `mining_config` (:312-347).

### kda-chainweb-miner

- See the work-bytes list above. Workers: cpu, gpu (wgpu), cpu+gpu, Stratum, external, on-demand,
  constant-delay, simulation (`src/worker/*`). Compatibility notes vs chainweb-mining-client 0.8:
  `crates/kda-chainweb-miner/README.md:70-79`.

### kda-chainweb-indexer

- Pact-only decode: `crates/kda-chainweb-indexer/src/decode.rs:110` (`block(header, &PayloadWithOutputs)`),
  :159-170 (`CommandResult`/`Command::from_json`), `src/source.rs:160` (payload fetch), `src/rest.rs:382`.
  EVM/Minimal chains would need skipping or a separate schema. Supply uses `rewards_between`
  (`src/supply.rs:66`), affected by GStu.

### Version registration points (for `evm-*` versions and new graphs)

`versions.rs:675-697` (`by_code`, `by_name`), `validation.rs:222-230` (`Versions::known`),
`genesis/src/lib.rs:69-81` (genesis payload by code), `store/src/compact.rs:61-66` (safe depth by name),
`versions.rs:42/86/107` (service API, funding, gas station by name), `graph.rs:175-207` (graph names for
`--chains`), `node/src/main.rs:163-165`.

## 2. Differential / shadow / interop harnesses

There is no chainweb harness in the `justfile` (only `ready` :8-11, Pact `conformance` :74-79,
`linux-bins` :111-112 which cross-builds `kda-chainweb-node`); no `scripts/` or `xtask/` directory exists.
No test reads an environment variable for a live reference node (only `KADENA_REFS` in
`kda-chainweb-indexer/tests/index/graphql.rs:484`). Every automated chainweb comparison replays recordings;
live comparisons are the `shadow` command and manual Docker sessions documented in READMEs/commits.

- Reference node image: `cw-node:3.2.1` = kda-community 3.2.1 ubuntu-22.04 release binary (revision
  `d89bb5307`) in `ubuntu:22.04` with listed libs, amd64 under emulation (Rosetta/colima)
  (`kda-chainweb-fixtures/README.md:75-80,134-136`; `docs/plans/chainweb.md:615-636`). No Dockerfile is
  committed; the image is local.
- Recording tool: `cargo run -p kda-chainweb-sync --example record_blocks -- <url> <version> <out> [n
  depth | headers <from>-<to>...]` (`crates/kda-chainweb-sync/examples/record_blocks.rs:1-10`), through
  `RestSource` and its pacer. Output format = `Recorded` source (`src/recorded.rs:1-5`). Fixture access =
  `kda_chainweb_fixtures::path(name)`.
- Recordings and their tests:
  - `mainnet01-recent.json`: 4 blocks per chain at 7,439,002-7,439,007 from a bootstrap node
    (`fixtures/README.md:6-31`); `tests/recent.rs` checks decode/hash/chain, Pact 5-era rules, coinbase
    byte-for-byte (reward), txid continuity. Cannot run blocks (no parent state).
  - `mainnet01-headers.json`: 1,033 headers in 15 windows (`README.md:33-68`); `tests/consensus.rs`
    validates each and triggers each failure kind; `kda-chainweb-header/tests/reference.rs` ports
    chainweb-node's `test/unit/Chainweb/Test/BlockHeader/Validation.hs` mutation cases.
  - `development-snapshot/`: chainweb-node 3.2.1 dev network with `--disable-pow
    --enable-mining-coordination`, mined on demand by chainweb-mining-client 0.8 (`/make-blocks`),
    requests built by `pact request` signed by `sender00`; Pact SQLite of chains 0/1 (`VACUUM INTO`,
    zstd), `blocks.json`, `service.json` (`/local` plain, preflight, `rewindDepth=12`; `/poll`)
    (`README.md:70-126`). Used by `kda-chainweb-store/tests/snapshot.rs` (import at 8, run to 20, outputs
    equal), `kda-chainweb-node/tests/node.rs` (import + 18 chains from genesis, in-process peers serve the
    recorded blocks, `/poll` `/local` byte-for-byte, reorg), `kda-chainweb-node/tests/p2p.rs` (two
    kadena-rs nodes over TLS: sync, gossip, mempool sync; both sides are kadena-rs).
  - `development-service/`: fresh `cw-node:3.2.1` dev node with `--header-stream`, requests formatted by
    `pact -a` (`README.md:128-180`): `blocks.json`, `service.json` (`/spv2`, `/hash*`, `/block*`,
    `/header/branch`, payload batches, `/info`, `/cut`, `/health-check`, unserved routes, `p2p` list),
    `eth.json` (`/spv/eth`), header/block update stream captures, `config.json` (unused). Used by
    `kda-chainweb-rest/tests/recorded.rs` (byte-for-byte bodies, status, content type, update events) and
    `kda-chainweb-node/tests/service.rs` (node follows in-process peer serving the recorded blocks, then
    every recorded request).
  - Genesis: `kda-chainweb-genesis/tests/genesis.rs` against chainweb-node's golden hashes
    (`tests/golden/`, testnet06 recorded from the container).
  - Miner: `kda-chainweb-miner/tests/stratum.rs` (fake ASIC); `kda-chainweb-node/tests/mining.rs` (node +
    CPU worker); Haskell compatibility checked manually in Docker (`miner/README.md:70-79`).
- `shadow` (live): `kda-chainweb-node shadow ... --reference URL [--local q.yaml] [--max-height M]`
  (`main.rs:76-85`, `docs/plans/chainweb.md:662-714`, `docs/operator-guide.md:70-78`). Code:
  `crates/kda-chainweb-node/src/shadow.rs`. Each round (`compare` :431-456): both `/cut`s; per chain
  blocks from `next` up to `min(ours, reference - CONFIRMATIONS=6)`, at most `ROUND_BLOCKS=1000` (:28-33);
  `blocks` (:461-517) compares header hashes on each `/header/branch` then payloads with outputs from
  `payload/outputs/batch` (`first_difference` names the output); samples request keys -> `/poll` on both
  (:541); `/local` at the highest compared block with each node's `rewindDepth` for every `--local`
  query and `coin.details` of a seen sender (:569-630); refused blocks are divergences (`refused` :380).
  `ask_both` (:522-540) retries a difference once after 500 ms. Exit 1 on first diverging round; `0` at
  `--max-height`. Commit 9754f09: "on a development node it caught both injected divergences".
- Live P2P interop (manual, not a committed test): commit 98d46b5 "A Haskell node synced from it and it
  from a Haskell node, with byte-identical cuts"; `docs/plans/chainweb.md:313-316` ("syncs a development
  network from it and the node syncs from it, cuts byte for byte equal, and a transaction sent to one is
  mined by the other"); commit e130cc7 "against a Haskell node it matched 242 blocks' outputs and every
  /local and /poll answer" (`chainweb.md:529-533`). The repeatable test (`tests/p2p.rs`) is kadena-rs to
  kadena-rs on recorded data.
- Extending to an evm/main reference node (the Revolution branch build):
  - Recordings: rerun `record_blocks` and the `service.json` capture against an evm-development
    chainweb-node + kadena-reth; needs `RestSource::payloads` (`sync/src/rest.rs:278`) and the
    `Recorded` format to carry provider-tagged payloads (EVM payloads are not `PayloadWithOutputs`), and
    `development-service` re-recorded since `/block*` and `pact/spv*` disappear.
  - Shadow: `Shadow::blocks` compares header hashes generically but payloads via
    `payload/outputs/batch` and `/poll`/`/local`/`coin.details` (Pact only). For EVM chains: compare
    headers only, plus (optionally) Engine/eth JSON-RPC `eth_getBlockByHash` on both nodes' reth; skip
    Pact sampling on non-Pact chains (provider from `/info nodePayloadProviders`).
  - Header/consensus: record headers across the HashedAdjacentRecord activation into a new
    `mainnet01-headers.json`-style window file; `tests/consensus.rs` then exercises the new PoW input.
  - Snapshot import: a fixture with `BlockHistory2` from the new node's SQLite (copy as
    `development-snapshot` was made).
  - Miner interop: rerun the manual Docker check of chainweb-mining-client (new release) against
    kadena-rs and vice versa once `/mining/work` drops the miner body.

## 3. kda-pact-network simulator

- Purpose and constraints: `crates/kda-pact-network/src/lib.rs:1-29`; non-dev deps are only Chainweb
  crates + Pact crates (no `kda-chainweb-genesis`, no node/store/sync; `rest` feature optional)
  (`Cargo.toml` features `sqlite`, `rest`). Builds for wasm (REPL, playground).
- Chains: `Network { version, settings, schedule, simulated, block_time, miner, limits,
  spv_proof_window, chains: Vec<Chain>, nonces, clock_offset_micros, snapshots }`
  (`src/network.rs:495-512`); chains indexed by `cid.index()` (`chain_or_err` :936-938). `Chain`
  (`src/chain.rs:116-145`) owns its `PactState`, blocks, header index, pending outputs, coinbase,
  `Mempool`; every chain is a Pact chain.
- Graph: from `NetworkConfig.version` (`network.rs:71-95`); `development_with(graph)`
  (`versions.rs:313-318`); `--chains` parse via `ChainGraph::parse`. Sealing uses `self.version.graph`
  (current graph only, `network.rs:1159-1165`), not `graph_at`; all chains always at one height.
- Genesis: development genesis built from request files (`src/genesis.rs`, `genesis::development()`;
  `build_chains` `network.rs:~388-470`), header from `genesis_fields` with payload hash; memory templates
  cached (`network.rs:526-550`); prelude installs (`src/install.rs`).
- Sealing: `mine_at` (`network.rs:1149-1199`): for each chain, adjacents = current heads of graph
  neighbours, `chain.build(miner_data)`, `child_fields(.., self.version.fork_number)` (nonce 0, no PoW
  since development `disable_pow`), then `seal` all, then `open_block` (coinbase with `reward()` =
  `block_reward(height, chains.len())`, :943-946). `produce` (:906) drives `MiningSchedule`.
- Adding Minimal chains: a chain kind whose block carries an empty/Minimal payload and no Pact state;
  `Chain` would need a variant (or `Option<PactState>`), `mine_at` would build the Minimal payload hash
  instead of `chain.build`, `open_block` and `reward()` skip it (or apply the provider's reward rule), the
  REST backend (`src/rest.rs:264-450`) answers Pact routes with Chainweb's "not a Pact chain" response,
  and `send`/`submit`/`local`/`spv_proof` refuse. Genesis payload for Minimal chains comes from the
  version (not from the request files). SPV across a Minimal chain still works (headers only).
- A non-Pact (EVM) chain: decided out of scope for the simulator (`docs/plans/upstream-2026-12.md:165-167`,
  plus the rejection rationale `docs/plans/chainweb.md:366-375`): needs reth over Engine API with JWT,
  async I/O and a process, none of which the wasm/synchronous simulator has.

## 4. In flight (as of 2026-12-05)

- `git log --since=2026-11-01 -- crates/kda-chainweb-* crates/kda-pact-network`: 46 commits; the
  chainweb build-out ran 2026-11-26..12-01 (ccc422a split, 818c5d6 follower, 3226a47 snapshot, e130cc7
  node, 98d46b5 P2P, d1ea487 miner, 8becbc8 REST, 3b48782 config/backups/compaction, 9754f09 shadow,
  fca447d mining schedule, 0af1a8a RocksDB, 3ec3455 parallel execution, 6507b6a hardening). Latest:
  b6b0786, fb3ae90 (network leases), 2578a3f (rest branch body), 646da38/3a7df1a/07cca49 (Groth16 plugin
  added then removed), 42f09f7 (moonproof from crates.io).
- Worktrees (`git worktree list`) touching these crates, uncommitted unless noted:
  - `~/Workspace/kadena-rs-parity` (`fix/upstream-parity`): committed 909ef5b "accept a block that repeats
    a command", 498577b "keep the transaction index for the longest TTL"; dirty: node `config/{cli,mod}.rs`,
    `main.rs`, `node.rs`, `worker.rs`, tests; pact `create.rs`, `lib.rs`, `local.rs`, new `timer.rs`;
    `rest/src/routes.rs`; indexer `source.rs` (localTimeout work, upstream plan 1.1-1.3).
  - `~/Workspace/kadena-rs-pq` (`feat/post-quantum`, same SHA as main): untracked
    `crates/kda-pact-crypto/src/slh_dsa/`. Chainweb33 / `by_fork_number` generalisation not started.
  - `~/Workspace/kadena-rs-networks` (`fix/testnet06-data`): committed e7ee7a0 (testnet06 faucet), dirty
    `kda-chainweb-version/src/{version,versions}.rs`.
  - `~/Workspace/kadena-rs-deps` (`chore/deps-latest`): e19df34 deps bump (rustls ring -> aws-lc-rs
    decision pending).
- Conflict surface for Revolution work: `version.rs`/`versions.rs` (networks worktree), `fork.rs`
  (future Chainweb33), node config/worker/node.rs and pact create.rs (parity worktree), rest routes.rs
  (parity worktree).
