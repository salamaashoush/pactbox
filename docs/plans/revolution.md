# Chainweb Revolution in kadena-rs: design and differential verification

Research date 2026-12-05. Implementation status and the results of checking the design against the running reference are in section 13.

## 0. Pins, conventions, sources

### Pinned upstream

- chainweb-node `evm/main` (PR #49 "Chainweb Revolution"): `bad4d1ae6289243048d5707739f2f1e4416eddf9` (2026-11-18, "Fix flags management in Pact service"). 470 commits over 3.2.1, +37,987/-33,104 in 341 files.
- Baseline 3.2.1: `d89bb5307fc1d4a5bc2db61b42cb81816abcd4a4` (merge base of 3.2.1 and evm/main); master `4a16005f8eb9f11cbbfe19bda5e67aa958931aa4` (kadena-rs's current reference).
- Satellites:
  - #55 `evm/fix_fornumbers_spv_lookups` `5f90227d2b6e06129c05f6f4495e813a14e937bf` (draft; evm/main plus 9 commits).
  - #57 `evm/compaction` `be71cdd472c00b37e2bffeda3d11a8345f2bef2c` (WIP, based on #55).
  - #52 `evm/ranges` `ff81c045b02928704dc640e6e15ba90105c65017`.
  - #53 `evm/base64` `58ca69405d480d74362d7b75fb50051a94fe14be` (based on #50 `evm/ghc_9_14` `ae6848c5335f18d2812a7a0bae63d10afe7ef128`).
  - #56 `push-vwszunmkpuvq` `ea2ad59100e9020ff7cc7759ae7f0eb86e255dac`.
  - #54 pact-replay: merged into evm/main as `5c6d7ea9` (head was `015b6385`).
- Libraries the branch pins: merkle-log `864f21c366afe2004c1b70f1a2e781b0ffa18e53` (cabal.project:105-108), kadena-ethereum-bridge (RLP) `96bff6b35b2a2b6bf63f9d19b536f0c61102be36` (cabal.project:122-126), digraph 0.3.2 (`61fe4a7`, cabal.project.freeze:155), pact-5 `72f4276`.
- kadena-reth: `efd0465996742b51337f173acfa1db8bfa939a9e` (main, 2025-10-02); its reth is `kadena-io/reth@415e044fdda16b8f983d4c6f32854cfcc24b9c39` = reth v1.8.1 plus 3 payload-job commits; alloy-chains patch `kadena-io/alloy-rs-chains@12961b42`.
- kadena-evm-sandbox: branch `evm/lars/update-development-version` `66b5383` (the only branch whose EVM genesis matches bad4d1ae).
- Runnable artifacts:
  - `ghcr.io/kda-community/chainweb-node:sha-bad4d1a-frozen@sha256:72af17c7c42c84ac0c5033a6fd49e62050f8fb2c305568f85db136121574168d` (amd64 only, GHC 9.10.3, ubuntu-22.04, labels carry the full revision).
  - `ghcr.io/kadena-io/kadena-reth:sha-efd0465@sha256:c905e645064b50f2d3c92275ba54a1d2a2823a4159cd3a18ec8ad392b9969b73` (arm64 and amd64; same digest as `:latest`).
  - GitHub artifact `chainweb-applications.true.9.10.3.ubuntu-22.04` of run 44391914584 (627,740,764 B, all tools incl. `evm-genesis`, `pact-replay`; expires 2027-02-16).
- kadena-rs read at `ba76bec2d23beea62d406dd6ba19f52c33877b3d`.

### Path prefixes

- `evm:` = chainweb-node at bad4d1ae (worktree `~/Workspace/kadena-refs/chainweb-node-evm`).
- `321:` = chainweb-node at 3.2.1.
- `#55:`, `#57:`, `#52:`, `#53:` = the satellite heads above.
- `kreth:` = kadena-reth at efd0465; `reth:` = paradigmxyz/reth v1.8.1 (`~/Workspace/vendor/reth`).
- `kr:` = kadena-rs at ba76bec2.

### Research notes this document is built from

Under `docs/plans/revolution-notes/`: `A-provider-protocol.md`, `B-evm.md`, `C-formats.md`, `D-storage.md`, `E-api-config.md`, `F-build-run.md`, `G-kadena-rs.md`, `H-reth-embedding.md`. They carry more line references than are repeated here. The 2026-12-05 survey (summarised in `upstream-2026-12.md`) was checked claim by claim; its corrections are in section 12.

### What "parity" means here

kadena-rs's rule is observable behaviour, never structure (kr:AGENTS.md). The Revolution changes structure a great deal (a beacon plus providers, a reth process), and most of that structure is invisible to peers. This design copies what crosses a wire or lands in a hash: header and payload hashes, the proof-of-work input, the P2P and REST bodies, the Engine API attributes that decide EVM block contents, and the on-disk formats kadena-rs imports. It does not copy the Haskell type class, the thread layout, or the process boundary to reth.

## 1. Where upstream stands

- Nothing is released. `chainweb.cabal` still says 3.2.1 on every branch. PR #49 has no human review; the maintainers merge their own work. The PR body says the EVM provider "will require more testing and updating to bring to mainnet".
- The code is older than the PR. Commits by month: Lars Kuhtz and Edmund Noble wrote it from 2024-11 to 2025-11, in the kadena-io era (about 440 commits). It was dormant from 2025-11 to 2026-10, and revived by the community from 2026-10 (16 Noble, 9 KadenaFriend/Pascal commits). The 2026 work is fixes, tooling (pact-replay, compaction) and CI.
- The community post "Chainweb Revolution => End-Game for Kadena" (Medium, 2026-11-27) says test nodes run on mainnet, a "non-forking" release is coming, and the next hard fork (post-quantum signatures) will ship on the Revolution. It gives no EVM date. No KIP covers EVM, payload providers or the Revolution (F-build-run.md section 6).
- The LLC-era EVM testnet (chains 20-24, eth chain ids 5920-5924, announced at EthCC 2025) is gone: `evmTestnetBootstrapHosts = []` (evm:src/P2P/BootstrapNodes.hs:79-80), and the kadena-io repositories are archived.
- CI on evm/main: Ubuntu builds and tests pass at bad4d1ae; the run shows "cancelled" only because no macOS arm64 runner was assigned (job 135367286688). Images were pushed, the S3 tarball was not (publish is skipped). macos.yaml has failed on every push since 2026-11-02 on a stale target `exe:calculate-release` (macos.yaml:148). Tests disabled on evm branches: compaction, multi-node ("100 chains probably overwhelms the runners"), benchmarks, blockhistory-migration (applications.yml). `test/unit/Chainweb/Test/Mining.hs` has its only test commented out on the branch.

## 2. Architecture as upstream has it

### 2.1 The seam

The seam is an in-process Haskell type class, not a wire protocol (evm:src/Chainweb/PayloadProvider.hs:788-870):

```haskell
class (HasChainId p) => PayloadProvider p where
    prefetchPayloads :: HasVersion => p -> Maybe Hints -> [Ranked ConsensusPayload] -> IO ()
    syncToBlock      :: HasVersion => p -> Maybe Hints -> ForkInfo -> IO ConsensusState
    latestPayloadSTM :: HasVersion => p -> STM NewPayload
    eventProof       :: HasVersion => p -> XEventId -> IO SpvProof
```

None of the seam types has a binary codec or `FromJSON`. The "Binary format" comments on `EvaluationCtx` (PayloadProvider.hs:283-284) and `ForkInfo` (:467-470) describe a format that was never built. kadena-rs therefore has nothing to match at the seam itself, only its semantics.

Types that cross it:

- `SyncState {height, blockHash, payloadHash}` (PayloadProvider.hs:156-164).
- `ConsensusState {latest, safe, final :: SyncState}` (:197-216).
- `EvaluationCtx p {parentCreationTime, parentHash, parentHeight, parentForkNumber, minerReward, payload}` (:286-315). The reward is a `MinerReward` in GStu; the comment that says Stu (:304-305) is wrong (MinerReward.hs:260). #55 wraps the fork number as `Parent ForkNumber`.
- `ConsensusPayload {hash :: BlockPayloadHash, data :: Maybe EncodedPayloadData}` (:414-433). Payload bytes can be gossiped inline with a cut.
- `NewBlockCtx {minerReward, parentCreationTime}` (:374-380); #55 adds `parentForkNumber`.
- `ForkInfo {trace :: [EvaluationCtx ConsensusPayload], basePayloadHash :: Parent BlockPayloadHash, targetState :: ConsensusState, newBlockCtx :: Maybe NewBlockCtx}` (:481-531).
- `Hints {origin :: PeerInfo}` (:587-600): the whole hint is the peer a cut came from.
- `NewPayload {chainId, parentHeight, parentHash, blockPayloadHash, data, outputs, number, txCount, size, outputSize, fees}` (:652-680). `number` is a per-parent revision the miner prefers higher (:659-662).

Contract of `syncToBlock` (comments :809-830):

- If the first trace entry's parent is unknown to the provider, it is a no-op and returns its current state.
- The provider may stop at a predecessor (timeout, invalid block) and returns where it got to.
- It may end at a successor if it cannot rewind (EVM), but still reports the requested state.
- It is ACID: intermediate states are unobservable.

Reorgs have no field of their own. A trace whose first parent lies below the provider's head means "rewind to that fork point, then replay"; an empty trace with a target in the provider's history means "pure rewind" (Pact handles it at evm:src/Chainweb/Pact/PactService.hs:548-560).

### 2.2 Safe and final

The beacon never stores them. It recomputes both from header heights on every sync (evm:src/Chainweb/Sync/WebBlockHeaderStore.hs:210-238), looking up ancestors of the parent header:

- final = `max genesisHeight (height - 4 * window)`: 480 blocks with mainnet's `WindowWidth 120` (evm:src/Chainweb/Version/Mainnet.hs:154).
- safe = `max genesisHeight (height - 6 * (diameter + 1))`: 24 blocks for diameter 3, 30 for d4k4 (diameter 4).

They matter for parity in two places: the Pact provider persists them (SQLite `ConsensusState`, section 4.1), and the EVM provider passes them to reth as `safeBlockHash` and `finalizedBlockHash` (evm:src/Chainweb/PayloadProvider/EVM.hs:365-382). The second is visible to anyone calling `eth_getBlockByNumber("finalized")` on the EVM node.

### 2.3 Sync and catch-up

- Driver: evm:src/Chainweb/Sync/ForkInfo.hs. `resolveForkInfo` (:85-127) calls `syncToBlock` and, if the provider's returned state is not the target, recomputes a trace from the provider's state with `branchDiff_` (:241-253) and retries. A state that does not move throws `ForkInfoSyncFailure` (:319-333). Chunking is not implemented (`_forkInfoChunkSize = 1000` is unused, :71-72, :133-134).
- The provider fetches payloads, not the beacon. The beacon passes only `Hints` and any inline payload bytes. Each provider owns a `PayloadStore` with its own HTTP clients, a P2P client node (`mkP2pNode False "payload"`, evm:src/Chainweb/Chainweb/ChainResources.hs:155-168), and a task queue with 10 attempts (evm:src/P2P/TaskQueue.hs:152-159).
- Fetch order for one payload (evm:src/Chainweb/PayloadProvider/P2P.hs:227-313): candidate table, local DB, the origin peer (1 s timeout, memoised), then the P2P task queue (500 ms per request). Batch fetches go to the origin first (:320-428).
- Header catch-up: `prefetchOriginBranch` pages up to 1,000 headers from the origin above the local tip (WebBlockHeaderStore.hs:680-752).
- When a cut is accepted (evm:src/Chainweb/CutDB.hs:631-736):
  - Each new header is validated and its single-block ForkInfo resolved (no payload production) before it is written (WebBlockHeaderStore.hs:176-187, :529-543). No header enters the header DB until its provider accepted the payload.
  - After `joinIntoHeavier_`, every chain whose head changed is synced with payload production on, and the beacon waits (CutDB.hs:697-724).
  - Only then is the cut made current (:736).
- Startup: `synchronizeProviders` syncs every provider to its chain's head; on failure it retries once from a cut lowered by one graph diameter (CutDB.hs:481-540).

### 2.4 Provider kinds

`_versionPayloadProviderTypes :: ChainMap PayloadProviderType` with `PayloadProviderType = MinimalProvider | PactProvider | EvmProvider Natural` (evm:src/Chainweb/Version.hs:476-482, :577). The natural is the Ethereum chain id.

- Pact: today's Pact service behind the seam (evm:src/Chainweb/PayloadProvider/Pact.hs:54-107). `syncToBlock` is `PactService.syncToFork` (PactService.hs:524-671): one SQLite transaction, rewind or replay the trace, persist `ConsensusState`, then build a block to mine only if `NewBlockCtx` is set, a miner is configured, Pact 5 is active, and the new latest equals the target. The block in progress is refreshed every 5 s (`_pactBlockRefreshInterval = Micros 5_000_000`, ChainResources.hs:373).
- Minimal: a chain that only records a miner-reward claim. It is stateless apart from payloads; `syncToBlock` validates the trace and returns the target unchanged (evm:src/Chainweb/PayloadProvider/Minimal.hs:456-481). The PR body explains it: expander graphs come in fixed orders (38, 41, 72, 98, 212), so a network wanting 25 working chains on d4k4 parks the rest.
- EVM: drives an Ethereum execution client (kadena-reth) over the Engine API (section 2.6).
- Disabled: a chain with no configured provider gets `DisabledPayloadProvider` (ChainResources.hs:427, :452); its headers still sync, payloads do not.

### 2.5 Process model

- One OS process for consensus and every Pact and Minimal provider (`withChainwebInternal`, evm:src/Chainweb/Chainweb.hs:283-301, :360-369, :449-455).
- One separate execution-client process per EVM chain (kadena-reth), reached over HTTP on the authrpc port with a JWT.
- Mining: the coordinator reads `latestPayloadSTM` of a chain's provider on demand, caches it by parent (evm:src/Chainweb/Miner/Coordinator.hs:578-591; evm:src/Chainweb/Miner/PayloadCache.hs:12-40), and builds work from the parent headers. A solved block becomes a `CutHashes` with the header and its `EncodedPayloadData` attached (evm:src/Chainweb/Cut/Create.hs:602-621), so peers receive the payload inline.

### 2.6 The EVM provider

- Calls (all on one JWT-authenticated authrpc endpoint, evm:src/Chainweb/PayloadProvider/EVM.hs:522, EngineAPI.hs:1389-1396):
  - `engine_forkchoiceUpdatedV3` (EVM.hs:693), `engine_newPayloadV4` (EVM.hs:861), `engine_getPayloadV4` (EVM.hs:1141).
  - `eth_chainId` (startup check), `eth_getBlockByNumber` (genesis and post-sync), `eth_syncing` (polled while FCU answers SYNCING), `eth_getLogs` (SPV only).
  - No `engine_exchangeCapabilities`.
- JWT: HS256, header literally `{"alg":"HS256","typ":"JWT"}`, one claim `{"iat": <round posix seconds>}`, a fresh token per request, key = 32 raw secret bytes. The secret is 64 hex characters given inline in config or CLI, not a file (EngineAPI.hs:1339-1396). The default secret is all zeros and only warns (EVM.hs:168-186).
- Timeouts: FCU HTTP 8,000 ms, newPayload 8,000 ms, getPayload 1,000 ms (EngineAPI.hs:1045, :1330, :1236); FCU budget 3 s with `eth_syncing` polled every 100 ms (EVM.hs:789-821, :1234-1235); newPayload budget 30 s retrying every 500 ms while SYNCING (EVM.hs:841-913, :1601-1602).
- Startup (EVM.hs:584-613): `eth_chainId` must equal the version's `EvmProvider n`; block 0's Chainweb payload hash must equal the version's pinned genesis payload hash (`EvmInvalidGenesisHeader`).
- `evmSyncToBlock` (EVM.hs:1284-1487): serialised by a lock; unknown base means no-op; the trace is split into known and unknown blocks; unknown payloads are fetched (batch, then one by one), each passed to `newPayloadV4` when it carries data, then one FCU to the target (`updateEvm`, EVM.hs:960-1024). Payloads with only a header are left for reth to fetch over devp2p after the FCU (EVM.hs:1264-1267, :1460-1465).
- Payload production: FCU with `PayloadAttributesV3` when a miner address is set and the beacon supplied a `NewBlockCtx` (EVM.hs:1010-1062). A listener polls `getPayloadV4` with the same payload id, throttled to about once a second with bursts of 4 (EVM.hs:618-653), and publishes each improved block as a `NewPayload` with an incremented `number` (EVM.hs:1176, :1211-1224).
- Payload attributes, exactly (EVM.hs:1026-1062; Header.hs:163-218):
  - `timestamp = max (parentEvmTimestamp + 1) (ceiling (chainwebParentCreationTimeMicros / 1_000_000))`.
  - `prevRandao` = 32 zero bytes.
  - `suggestedFeeRecipient` = configured `minerAddress`.
  - `withdrawals` = exactly one `{index = parentHeight + 1, validatorIndex = 0, address = minerAddress, amount = blockMinerReward(height) in GStu}`.
  - `parentBeaconBlockRoot` = the raw 32 bytes of the Chainweb parent block hash (no byte reversal).
  - JSON key order `timestamp, prevRandao, suggestedFeeRecipient, withdrawals, parentBeaconBlockRoot`; quantities are hex QUANTITY.
- getPayload checks (EVM.hs:1138-1224): no blobs; block number = latest Chainweb height + 1; the header rebuilt locally must hash to the returned `blockHash`. The fee check is commented out (EVM.hs:1186-1196).
- Reorgs are just FCUs. reth is run with `--engine.always-process-payload-attributes-on-canonical-head` (build on a canonical ancestor) but without `--engine.allow-unwind-canonical-header`, so an FCU to an ancestor without attributes returns VALID and leaves reth's head where it was (reth:crates/engine/tree/src/tree/mod.rs:1059-1095).
- What it does not check on received blocks: `validatePayload` ignores the evaluation context (EVM.hs:1609-1646). Not checked: the reward withdrawal, the timestamp rule, `parentBeaconBlockRoot == parent Chainweb hash`, and, on the single-fetch path, that the fetched header hashes to the requested payload hash (EVM.hs:1546, :1552; only the batch path re-keys by the computed hash, :571-574). kadena-reth adds no such check either.
- Dead code: `EVM/HeaderDB.hs` is imported nowhere; `EVM/Genesis.hs` is referenced only from a commented-out test.

### 2.7 What kadena-reth is

- A 296-line binary on reth's `NodeBuilder`, not a fork: stock `EthereumNode` with a custom executor factory and payload builder (kreth:src/main.rs:24-36, src/custom_evm.rs).
- It adds one precompile: SHA-512/256 at `0x0000000000000000000000000000000000000420`, gas `60 + 12 * ceil(len/32)` (kreth:src/kadena_precompiles/sha512_precompile.rs:6-25). It installs `Precompiles::prague()` plus that one regardless of the spec id (custom_evm.rs:47-52), so a later Osaka schedule would silently miss Osaka's precompiles. The earlier SPV precompile verified nothing and was removed in `d8ea005`. A mint precompile exists only on the unmerged `jose/native-mint-reloaded`.
- Payload builder: stock `EthereumPayloadBuilder` with `EthereumBuilderConfig::new()` (desired gas limit 30M), rebuild interval `--builder.interval` (1 s), jobs that never expire and survive `getPayload` (custom_evm.rs:105-130). The 3 reth fork commits exist only to make that possible: `6c8f7e2` optional deadline, `f4136bf` keep-alive, `415e044` bounded job queue.
- It never sets `extra_data`, so blocks it builds have empty extra data; stock reth writes `reth/v1.8.1/<os>` (reth:crates/ethereum/node/src/node.rs:430). An embedded engine must leave it empty too.
- Chain specs and genesis are produced by chainweb's `cwtools/evm-genesis` (evm:cwtools/evm-genesis/Main.hs), section 3.6.
- Licence: no LICENSE file and no `license` field; the Dockerfile labels say MIT (kreth:Dockerfile:16, :115).

## 3. Observable and consensus-relevant formats

### 3.1 The new fork and the Fork order

- `HashedAdjacentRecord` is inserted between `Chainweb228Pact` and `Chainweb230Pact` (evm:src/Chainweb/Version.hs:242). Branch order is 38 forks: ... 30 Pact5Fork, 31 Chainweb228Pact, 32 HashedAdjacentRecord, 33 Chainweb230Pact, 34 Chainweb231Pact, 35 Chainweb31, 36 Chainweb32, 37 MigratePlatformShare (Version.hs:208-250). The source comment "always add new forks at the end" (:224, :248) is violated.
- The index is never serialised; JSON uses names (Version.hs:332-339). Order matters only through derived `Ord`: `--fork-upper-bound` (evm:src/Chainweb/Chainweb/Configuration.hs:712) and `validateVersion` (evm:src/Chainweb/Version/Registry.hs:83).
- Text names: `"hashedAdjacentRecord"` (Version.hs:285, :324); `Chainweb31`/`Chainweb32` now `"chainweb31"`/`"chainweb32"` (Version.hs:288-289, :327-328; 3.2.1 capitalised, 321:Version.hs:279-280). Old spellings no longer parse. Visible in logs, fork-upper-bound values and version JSON.
- The guard is height-gated: `hashedAdjacentRecord = checkFork atOrAfter HashedAdjacentRecord` (evm:src/Chainweb/Version/Guards.hs:382-383), not `checkFork'` with a fork number. Scheduling it on mainnet by vote would need a code change upstream.
- Where it is active:
  - Never on mainnet01 (Mainnet.hs:149), testnet04 (Testnet04.hs:136), testnet06 (Testnet06.hs:85).
  - At genesis on development (Development.hs:35-37: every fork at genesis except MigratePlatformShare). The prior survey missed this.
  - At height 40 on recap-development (RecapDevelopment.hs:79-85).
  - At genesis on every evm-* version.
- `_versionForkNumber`, `ForkHeight`, `newForkState` and `ForkState.hs` are unchanged (Version.hs:341, :578-579).

### 3.2 Proof-of-work input under HashedAdjacentRecord

- `encodeAsMiningWork` (evm:src/Chainweb/BlockHeader/Internal.hs:851-874; introduced by a28c3f4c, 2025-05-02) writes the header without its hash, except that the adjacent record is replaced when the fork is active at the header's chain and height:

  ```haskell
  if hashedAdjacentRecord (_chainId b) (_blockHeight b)
    then do encodeWordLe @Word16 0xf0f0
            replicateM_ 3 $ do encodeWordLe @Word32 0
                               encodeAdjacentsHash (adjacentsHash $ _blockAdjacentHashes b)
    else encodeBlockHashRecord (_blockAdjacentHashes b)
  ```

- `adjacentsHash` = plain SHA-512/256 (FIPS 180-4, no Merkle prefix, no tag, no length) over the concatenated 32-byte adjacent parent hashes, ordered by ascending numeric chain id (evm:src/Chainweb/BlockHash.hs:262-263, :287-316). Test vector: one zero hash gives `rxPASJkSJKXkxmREa2iKr0j7VFbbNilgGwDsFgx05VQ` (evm:test/unit/Chainweb/Test/Misc.hs:92-99; reproduced with Python's `sha512_256`).
- Work size is fixed at 286 bytes regardless of degree: `_versionHeaderBaseSizeBytes + 36*3 + 2 - 32` with base size 208 on every version (Internal.hs:1323-1330). The legacy layout is 208 + 36·degree + 2 - 32: 286 for degree 3, 322 for d4k4.
- Layout (offsets inclusive, little-endian unless noted):
  - [0..7] fork state Word64; [8..15] creation time Int64 µs; [16..47] parent hash
  - [48..49] `f0 f0` (where the legacy record has its Word16 count, `03 00` for degree 3)
  - [50..53] zero Word32, [54..85] adjacents hash
  - [86..89] zero Word32, [90..121] adjacents hash
  - [122..125] zero Word32, [126..157] adjacents hash
  - [158..189] target; [190..221] payload hash; [222..225] chain id Word32
  - [226..257] weight; [258..265] height Word64; [266..269] version code Word32
  - [270..277] epoch start Int64; [278..285] nonce Word64
- `/mining/work` body = chain id Word32 LE + target (32) + work (286) = 322 bytes (evm:src/Chainweb/Cut/Create.hs:325-340).
- PoW hash = Blake2s-256 of these bytes (`_blockPow`, Internal.hs:990-992); the check is unchanged (`prop_block_pow`, evm:src/Chainweb/BlockHeader/Validation.hs:712-717; also `extendCut`, Create.hs:636-637). The block hash and the binary and JSON header encodings do not change: the golden files for mainnet01, testnet04 and recap-development are byte-identical to 3.2.1's.
- `/mining/solved` no longer decodes a header. It reads fixed offsets: time [8..15], parent [16..47], "third adjacent hash" [126..157], payload hash [190..221], chain [222..225], nonce [278..285] (Create.hs:524-575). The header is rebuilt from the coordinator's stored parents (Create.hs:498-511). The solution is matched to its work by `(parent hash, adjacentsHash of the work's adjacent parents)` (Coordinator.hs:104-116, :303-304).
- Upstream defect, from reading the code (to confirm at runtime, section 8.2): where the fork is not active, bytes [126..157] hold the raw third adjacent parent hash, but `parentsId` always hashes all three, so every solution is rejected as "orphaned" and logged, and `/mining/solved` still answers 204 (section 5.3). That covers mainnet01, testnet04, testnet06, and recap-development below height 40. No satellite fixes it.

### 3.3 Merkle tags and payload hashes

- New tags only; no existing tag value changed (evm:src/Chainweb/MerkleUniverse.hs:156-209):
  - `MinimalPayloadTag = 0x0035` (:185).
  - 22 Ethereum tags 0x0040..0x0055 (:188-209): EthParentHashTag 0x40, EthOmmersHashTag 0x41, EthBeneficiaryTag 0x42, EthStateRootTag 0x43, EthTransactionsRootTag 0x44, EthReceiptsRootTag 0x45, EthBloomTag 0x46, EthDifficultyTag 0x47, EthBlockNumberTag 0x48, EthGasLimitTag 0x49, EthGasUsedTag 0x4a, EthTimestampTag 0x4b, EthExtraDataTag 0x4c, EthRandaoTag 0x4d, EthNonceTag 0x4e, EthBaseFeePerGasTag 0x4f, EthWithdrawalsRootTag 0x50, EthBlobGasUsedTag 0x51, EthExcessBlobGasTag 0x52, EthParentBeaconBlockRootTag 0x53, EthReceiptTag 0x54, EthRequestsHashTag 0x55.
- Leaf and node hashing are unchanged: leaf = SHA-512/256(0x00 ‖ tag u16 BE ‖ bytes), node = SHA-512/256(0x01 ‖ left ‖ right) (merkle-log@864f21c src/Data/MerkleLog/Internal.hs:279-316; tag prefix evm:src/Chainweb/Crypto/MerkleLog.hs:482-493). The root of a payload log is not tagged again (MerkleLog.hs:597-598).
- The version now holds only pinned genesis payload hashes: `_genesisBlockPayload :: ChainMap BlockPayloadHash` (Version.hs:680), not `PayloadWithOutputs`.

### 3.4 Minimal payload

- Fields (evm:src/Chainweb/PayloadProvider/Minimal/Payload.hs:151-176): version code, chain id, block height, miner reward, redeem chain, redeem account (`ShortByteString`, at most 512 bytes, :77-79, :103-107).
- Binary encoding (Payload.hs:290-309), all little-endian, 30 bytes plus the account:
  - version code u32 (evm:src/Chainweb/Version.hs:406-410)
  - chain id u32
  - height u64
  - miner reward u64, unit GStu (evm:src/Chainweb/MinerReward.hs:299-305)
  - redeem chain u32
  - redeem account: u16 length, then the bytes
- Hash: a Merkle log with a single entry, so payload hash = SHA-512/256(0x00 ‖ 0x00 0x35 ‖ encoding) (Payload.hs:207-209, :365-390).
- JSON (Payload.hs:248-281): keys `chainwebVersion`, `chainId`, `blockHeight`, `minerReward` (a string, `JsonTextRepresentation`), `redeemChain`, `redeemAccount` (unpadded base64url), `hash`; parsing ignores `hash` and recomputes it.
- Validation against the context (Minimal.hs:303-336), in order: chain id; height = parent height + 1; reward = the context's; hash = the context's; inline bytes re-encode equal. Not checked: version code (`PayloadInvalidChainwebVersion` is never raised, :277), parent hash, creation time, redeem chain, account contents.
- Production (Minimal.hs:486-511): `number = 0`, tx count 0, fees 0, inline data. Before the first `NewBlockCtx` the provider has no payload and `latestPayloadSTM` blocks.
- Genesis payload: reward 0, redeem chain = own chain, empty account (Payload.hs:313-338).
- Config: `redeemChain` (default 0), `redeemAccount` (default empty, which "most likely ... burns the miner rewards") (Minimal.hs:128-175).
- `/info` calls it `"parked"` (evm:src/Chainweb/RestAPI/NodeInfo.hs:111-113).

### 3.5 EVM block payload hash

- Chainweb payload hash of an EVM block = Merkle root over 21 header fields, each leaf `SHA-512/256(0x00 ‖ tag u16 BE ‖ RLP(field))`, root untagged (evm:src/Chainweb/PayloadProvider/EVM/Header.hs:405-406, :684-790; RLP via `putRlpByteString`, EVM/Utils.hs:308-319).
- Leaf order and RLP (Header.hs:687-735; RLP rules kadena-ethereum-bridge@96bff6b RLP.hs:189-199, :439-468: minimal big-endian scalars, 0 is `0x80`):
  - 0 parentHash 0x40 `a0‖32B`
  - 1 ommersHash 0x41 `a0‖32B` (constant keccak(rlp([])))
  - 2 beneficiary 0x42 `94‖20B`
  - 3 stateRoot 0x43, 4 transactionsRoot 0x44, 5 receiptsRoot 0x45 (each `a0‖32B`)
  - 6 logsBloom 0x46 `b9 01 00‖256B`
  - 7 difficulty 0x47 (always 0, `80`)
  - 8 number 0x48, 9 gasLimit 0x49, 10 gasUsed 0x4a, 11 timestamp 0x4b (scalars)
  - 12 extraData 0x4c (byte string, at most 32 B)
  - 13 prevRandao 0x4d `a0‖32B`
  - 14 nonce 0x4e `88‖8 zero bytes`
  - 15 baseFeePerGas 0x4f, 16 withdrawalsRoot 0x50 `a0‖32B`, 17 blobGasUsed 0x51, 18 excessBlobGas 0x52
  - 19 parentBeaconBlockRoot 0x53 `a0‖32B` (the Chainweb parent block hash)
  - 20 requestsHash 0x55 `a0‖32B`
- `EthReceiptTag 0x54` is not a header leaf; it tags receipts for SPV (Receipt.hs:483-484). So 22 tags, 21 leaves.
- Tree shape for 21 leaves: `node(T16(l0..l15), node(T4(l16..l19), l20))` (merkle-log Root.hs:46-131, `finalReduce (h0:h1:t) = merkleNode h1 h0`).
- No field is optional: the header type always carries Cancun and Prague fields (Header.hs:351-357, :580-606), so every Kadena EVM chain runs Prague from genesis.
- EVM block hash (separate value) = keccak256(RLP(list of the 21 fields)) (Header.hs:399-400, :551-578).
- P2P encoding of an EVM payload: RLP `[0, header]` or `[1, header, data]` where data carries transactions, withdrawals, blob hashes and requests (evm:src/Chainweb/PayloadProvider/EVM/ExecutionPayload.hs:218-238).
- `requestsHash = sha256(concat(sha256(r_i)))` (Header.hs:259-265); with EIP-7002 and EIP-7251 contracts absent the requests are empty.

### 3.6 EVM genesis and chain specs

- Pinned EVM genesis payload hashes:
  - evm-development (EvmDevelopment.hs:97-102): 20 `ylbiSj9QqDiV6uxvruCxKVWIpQ0RryJJWSfAhsoVl34`, 21 `TgyW8yFzZ0MXHlru39gg8vK3BuEBzbREvkMcogyUk10`, 22 `ZWV82vuXA_PPPK6j9uwzkX3rMbUy1xAjq33zbw-JKXI`, 23 `ba9y4BtyQJPNeQzbEyyIvD7ZYR0qMpRIFmjSD2hKmFc`, 24 `__mJBSF-n1SRgtp52X-kRTNzzzpXgSkd8WLhPdBjsSM`.
  - evm-testnet (EvmTestnet.hs:98-103): 20 `WaNoJ17itOufUCumv0lj6OXC9PUFxITPlgHNc9wfPjk`, 21 `OLCBUaUhSJPIgzrZOUVLWRF2fcHR-GF3mLXrIyp-BL4`, 22 `uO7Z-HX0miQj9byBZmsGHRl1uzyp_pxcz3RWZrJH-Xw`, 23 `QwDXwhfUmv-H0ZY_V_GHxqaMc2m3gp0VBquH66SUZxg`, 24 `HMkFs_GR7Zrrgk56obxtVnR8B7UQwCffTvZ58RLtFgQ`.
- EVM genesis creation time `0x684c5d2a` = 2025-06-13T17:17:30Z (EvmDevelopment.hs:73), equal to the chain-spec timestamp; Pact and Minimal chains use 2025-01-01.
- The hashes come from running kadena-reth on the generated chain spec and reading block 0 (evm-genesis Main.hs:96-147), so the genesis depends on reth's genesis-state computation.
- `baseSpecFile` (Main.hs:198-299): chain id = net id + cid - 20; every fork through Prague at 0; TTD 0; blob schedule target and max 0; gas limit `0x1c9c380` (30M); empty extra data; zero mix hash, coinbase, nonce, difficulty.
- System allocations on every chain:
  - chain-id contract `0x9b02c3e2df42533e0fd166798b5a616f59dbd2cc` (keccak256("/Chainweb/Chain/Id/")), code `0x5f545f526004601cf3`, slot 0 = chainweb chain id (Main.hs:271-275)
  - EIP-4788 beacon-roots contract (Main.hs:284-287) and EIP-2935 history contract (:290-293)
  - EIP-7002 and EIP-7251 deliberately absent (:295-299)
- evm-development also allocates 20 dev accounts (1,000,000 KDA each), the X-chan redeem contract `0x49eed2ac33f09e931bd660f0168417b9614485b6` (keccak256("/Chainweb/XChan/Redeem/"), maximum balance, reads the Chainweb parent hash from the EIP-4788 contract and checks a redeem-key signature), and the CREATE2 factory `0x4e59b448...956c` (Main.hs:325-388).
- The committed `chain-specs/evm-development-singleton/chain-spec-20.json` is stale (old timestamp `0x6490fdd2`, no CREATE2).

### 3.7 Miner reward in GStu

- Units on the branch: Stu = 1e-18 KDA, MStu = 1e-12, GStu = 1e-9 (evm:src/Chainweb/MinerReward.hs:99-193). 3.2.1's "Stu" was 1e-12.
- `blockMinerReward h = MinerReward (divideGStu s n)` with `s` the table total for the first key ≥ h (`M.lookupGE`), `n` = order of the graph at h, `divideGStu s n = round (s % n)` (round half to even), 0 past the table (MinerReward.hs:188-193, :283-291). Not fork-gated.
- 3.2.1 divided in 1e-12 units (321:MinerReward.hs:178-186). Differences (exact-fraction computation, C-formats.md section 5):
  - 10 or 20 chains: one row differs, height 125,538,056 (20 chains: 0.00119996665 vs 0.001199967 KDA). At 30 s blocks that height is about 119 years away.
  - 98 chains (d4k4): 1,414 of 1,436 rows differ (e.g. ≤87,600: 0.235155408163 vs 0.235155408).
- Pact coinbase converts with `minerRewardKda` (evm:src/Chainweb/Pact/TransactionExec.hs:445-447); Minimal stores the GStu value; EVM pays it as a withdrawal amount in gwei (1 GStu = 1 gwei = 1e9 wei).
- The CSV is unchanged (1,436 rows, raw SHA-512 check `903d10b0...`, MinerReward.hs:398-399); only the parsed-table hash changes with the unit (MinerReward.hs:395-396).

### 3.8 Versions

- Record: one new field `_versionPayloadProviderTypes` (Version.hs:577); `_genesisBlockPayload` holds hashes; `ChainMap` is now a newtype over a HashMap (evm:src/Chainweb/ChainId.hs:271); the global version registry is replaced by an implicit `HasVersion` (Version.hs:603-607).
- Registered versions (Registry.hs:113-124): mainnet01, testnet04, testnet06, evm-testnet, development, evm-development, recap-development. evm-development-pair and evm-development-singleton are commented out and cannot be selected by name.
- mainnet01 (code 0x05), testnet04 (0x07), testnet06 (0x08): unchanged apart from `HashedAdjacentRecord -> ForkNever`, all chains Pact, genesis payload hashes now pinned with the same values as 3.2.1.
- development (0x02): forks at genesis (HashedAdjacentRecord included), verifiers `hyperlane_v3_message, allow, signed_list`, `disablePow`, `fakeFirstEpochStart`, all Pact. Genesis pins: see 3.9.
- recap-development (0x01): fork table rewritten (everything up to Pact5Fork at genesis, Chainweb228Pact 10, Chainweb230Pact 30, Chainweb231Pact 35, HashedAdjacentRecord 40, Chainweb31 710, Chainweb32 genesis, MigratePlatformShare 700). Side effect: CoinV2 to V5 upgrades no longer run, because `indexByForkHeights` only indexes height forks (Version.hs:884). Genesis hashes pinned to 3.2.1's values, so its golden file is unchanged.
- evm-testnet (0x0a) and evm-development (0x0b) (EvmTestnet.hs, EvmDevelopment.hs):
  - graph d4k4 (98 chains); every fork at genesis; fork number 1; vote casting length 20
  - block delay 30 s; window 120; target maxBound/100000
  - providers: Pact 0-19; EVM 20-24 (5920..5924 for testnet, 1789..1793 for development); Minimal 25-97
  - post32 gas model; verifiers `hyperlane_v3_message`, `allow`; no SPV window; no block gas limit; `disablePow`, `fakeFirstEpochStart`
- evm-development-pair (0x0001000b; pair graph, chain 0 Pact, chain 1 EVM 1789) and evm-development-singleton (0x0001000c; chain 0 EVM 1789): defined, not registered.

### 3.9 Genesis inconsistencies on the branch

All four are unresolved at bad4d1ae and on every satellite (C-formats.md section 8).

- development, the survey's finding, confirmed and explained:
  - Development.hs:47-68 pins chain 0 `QzxVHFZ5go4PYd3QeAZhxP61hsVnICPw4BB9h-T3PDM` and chains 1-19 `66JSEmDIl6AqWTKN29LprukaeUmK0OOd4RufVO8e6-4`. These are the pre-Pact-5 development payload hashes, copied in 8f4972b7 (2025-01-14) six days before devnet moved to Pact 5, and never updated.
  - The payload modules the Pact provider actually executes self-check to `1I4CRQ2BGFZEFr7_X_U1hMPPZI4YMbfxEr6cyrRYlsA` (chain 0) and `jrfVQ_AVbtnWRVXeUhyNurrz1XXl37sofUfEBh7EBG0` (chains 1-19), set by ad80af7c "Regenerate genesis payloads" (2025-04-30) (Development0Payload.hs:24, Development1to19Payload.hs:24).
  - 3.2.1 computed the hashes from its modules: `GB8YsdVgd50IaJ_shYGN3pnzOohPi-gE3YaP2pvhw0w` and `tL8Um8Zql3uKtYX5yo9-YoW_cKGf_BFBONzVD5JDd5k`.
  - Effect: the branch's development genesis headers commit to `QzxV`/`66JS` and differ from 3.2.1's, while the provider executes and stores the `1I4C`/`jrfV` payloads. Nothing compares the two for Pact (only EVM checks its genesis, EVM.hs:605-613).
  - CI cannot catch it: the "verify consistency of genesis headers" step diffs only the regenerated payload modules (applications.yml:424-430), and the golden test skips development (evm:test/unit/Chainweb/Test/BlockHeader/Genesis.hs:45-53).
  - The survey's explanation (`load-fungible-asset.yaml` gaining `type: exec`) was not confirmed; the change is ad80af7c.
- The same stale `QzxV`/`66JS` pins sit on the Pact chains 0-19 of evm-testnet (EvmTestnet.hs:78-97), evm-development (EvmDevelopment.hs:77-96) and evm-development-pair chain 0.
- evm-development's Minimal pins (chains 25-97, EvmDevelopment.hs:104-176) are byte-identical to evm-testnet's and hash version code 0x0a. The code moved to 0x0b in 3e66780ae (2025-10-11) without regenerating them. The correct chain-25 value under 0x0b would be `vRp1MoYsk84VgFC9sCx0LfvcMYO5UfP_cUC5MrpAqwQ`. Nothing compares the Minimal DB's genesis with the pin.
- The Pact provider's genesis table (evm:src/Chainweb/PayloadProvider/Pact/Genesis.hs:43-90) has no entry for testnet06, evm-testnet or evm-development-pair. A fresh node on those versions errors "genesis needs to be run, but the genesis payload is missing!" (PactService.hs:231-233) unless `genesisPayload` is configured.

### 3.10 Graphs

- d3k4 (38 chains, degree 3, diameter 4), d4k3 (41, 4, 3), d4k4 (98, 4, 4), d5k3 (72, 5, 3), d5k4 (212, 5, 4) come from digraph 0.3.2 (`~/Workspace/kadena-refs/digraph/src/Data/DiGraph.hs:663-940+`). They already existed in 3.2.1's `Chainweb.Graph`; the branch only exports them (evm:src/Chainweb/Graph.hs:83-87, commit e75781f2e). Vertex i is chain i (`toChainGraph`, Graph.hs:414-425).
- Only d4k4 is used (evm-testnet, evm-development). Its full adjacency is listed in C-formats.md section 7, checked symmetric, 4-regular, diameter 4. d3k4 is algorithmic (5 copies of a 7-vertex cluster plus fixed connectors); the others are tables.

## 4. Storage

### 4.1 Pact SQLite

- The file name and directory are unchanged: `<db>/0/sqlite/pact-v1-chain-<cid>.sqlite`. There is a new per-chain override, `--chain-<c>-pact-database-directory`.
- `BlockHistory` is replaced (evm:src/Chainweb/Pact/Backend/ChainwebPactDb.hs:796-802):

  ```sql
  CREATE TABLE IF NOT EXISTS BlockHistory2
  (blockheight UNSIGNED BIGINT NOT NULL,
   endingtxid UNSIGNED BIGINT NOT NULL,
   hash BLOB NOT NULL,
   payloadhash BLOB NOT NULL,
   CONSTRAINT blockHeightConstraint UNIQUE (blockheight),
   CONSTRAINT hashConstraint UNIQUE (hash));
  ```

  `payloadhash` is the header's 32-byte payload hash. The comment at :803 about old databases without it is stale.
- New table `ConsensusState` (ChainwebPactDb.hs:782-791):

  ```sql
  CREATE TABLE IF NOT EXISTS ConsensusState
  (blockheight UNSIGNED BIGINT NOT NULL, hash BLOB NOT NULL,
   payloadhash BLOB NOT NULL, safety TEXT NOT NULL,
   CONSTRAINT safetyConstraint UNIQUE (safety) ON CONFLICT REPLACE);
  ```

  - It holds exactly two rows, `'final'` and `'safe'`.
  - "Latest" is never stored. It is the highest BlockHistory2 row (evm:src/Chainweb/Pact/Backend/Utils.hs:482-492, :531-538).
  - Fewer than two rows is fatal.
- Unchanged: VersionedTableCreation, VersionedTableMutation, TransactionIndex and the user tables (byte-identical DDL). `docs/CheckpointerSchema.md` was not updated.
- Migration (evm:src/Chainweb/PayloadProvider/Pact/BlockHistoryMigration.hs):
  - When it runs:
    - at Pact provider start, if a `BlockHistory` table exists (:155-165), with RocksDB headers required (evm:src/Chainweb/PayloadProvider/Pact.hs:123-146);
    - also when `pact-replay` opens a 3.2.1 database.
  - Restarts: if `count(BlockHistory2) <= count(BlockHistory)` it deletes BlockHistory2 and starts over (:66-71).
  - Copy:
    - rows are streamed in height order, 10,000 per transaction (:73-86);
    - each row takes its payload hash from the RocksDB header;
    - a row whose header is missing is skipped with a warning (:88-109).
  - Finish, in one transaction (:119-140):
    - rewind Pact state to the last migrated block;
    - write final = safe = that block;
    - `DROP TABLE BlockHistory`.
  - It is one-way.
- #55 adds a column `ctxData BLOBL NOT NULL` (#55:...ChainwebPactDb.hs:799-807). The typo still gets BLOB affinity.
  - It holds 12 bytes: the parent fork number as u32 LE, then the parent creation time as i64 LE microseconds (#55:src/Chainweb/Pact/Backend/Utils.hs:617-624).
  - The row at height h stores the context block h ran in.
  - Genesis stores its own fork number and the version's genesis time. A missing parent skips the row.
  - Defects:
    - Pact 4 block commits still omit the column, so pre-`pact5` blocks fail the NOT NULL constraint (#55:src/Chainweb/Pact4/Backend/ChainwebPactDb.hs:858).
    - Databases already migrated by evm/main have no `ctxData` and no upgrade path.
    - #55's own compaction still writes BlockHistory2 without it (fixed in #57).
- evm/main `PactState.excludedTables` omits `ConsensusState` (evm:src/Chainweb/Pact/Backend/PactState.hs:93-97), so `compact` and `pact-diff` treat it as a user table and fail. Fixed in #57.

### 4.2 RocksDB

- The key format and every 3.2.1 namespace are unchanged. A 3.2.1 RocksDB is opened as is; nothing is migrated or removed. That covers `BlockHeader/<cid>/header` and `/rank`, the Pact payload stores (shared across chains, as before) and `CutHashes` (D-storage.md section 2).
- New namespaces (ranked keys are u64 BE height ‖ 32-byte hash, evm:src/Chainweb/Ranked.hs:74-77):
  - `BlockHeader/prune-job` and `BlockHeader/highest-pruned` (evm:src/Chainweb/WebBlockHeaderDB.hs:139-150).
  - `EvmPayload/<cid>/payload`: RLP payload (evm:src/Chainweb/PayloadProvider/EVM/PayloadDB.hs:153-159, :190-202).
  - `EvmHeader/<cid>/header` (HeaderDB.hs, dead code).
  - `MinimalProvider/<cid>/payload`: `encodePayload` bytes (Minimal/PayloadDB.hs:126-132, :166-179).
- The cut JSON stored in `CutHashes` changed (section 5.1): `payloads` values are now base64url provider bytes.
- EVM and Minimal providers keep their consensus state in memory only. The EVM state lives in reth's own datadir (MDBX plus static files).

### 4.3 Pruning and compaction

- 3.2.1's startup GC `cuts.pruneChainDatabase` (`none|headers|headers-checked|full`) is deleted (b3b68204). It is replaced by incremental header fork pruning, run hourly with `safeDepth = 10000` (evm:src/Chainweb/BlockHeaderDB/PruneForks.hs:90-130, :158-367).
  - It keeps a live set seeded by the parents and adjacent parents of the top layer.
  - It deletes headers outside that set in batches of 1,000, checkpointing to `prune-job`.
  - Modes are `prune`, `force-prune` and `prune-dry-run`; config `chainweb.pruning.command`, CLI `--pruning-command`.
  - Payloads are never pruned.
- `cwtools/standalone-pruner` runs one pass offline (`--chainweb-version`, `--rocksdb-path`, `--force|--dry-run`).
- `compact` on evm/main: same rules as 3.2.1 with the table renamed (target = minimum head minus 1,000 on mainnet/testnet04; the TransactionIndex cut at 2,000 blocks with `--compact-transaction-index`). It is broken by the `ConsensusState` omission, and `--compact-rocksdb` fails on EVM and Minimal chains (evm:src/Chainweb/Pact/Backend/Compaction.hs:639-844).
- #57 (WIP, "Unit tests DON'T compile and Pass"):
  - Per-chain targets come from `ConsensusState` final F.
  - Pact tables are kept at F.
  - Headers and payloads are kept from F - 2,000; the SPV-window back-off for headers is gone.
  - TransactionIndex is kept from F - TTL blocks, where TTL blocks = 2 days / block delay = 5,760 at 30 s.
  - BlockHistory2 is kept from F minus the SPV window at F, which needs `ctxData`.
  - Defects:
    - BlockHistory2 is copied up to the tip and ConsensusState marks the tip as final, while Pact state sits at F. A restarted node would believe it is about 480 blocks ahead of its state.
    - EVM and Minimal chains are skipped entirely, and empty SQLite files are created for them in the source directory.

### 4.4 Tools

- `pact-replay` (#54 plus an IIR rate estimator and a "lenient" mode): replays Pact blocks read-only from a node database, and migrates BlockHistory on the way.
- `evm-genesis`: section 3.6.
- `db-checksum` (still queries `BlockHistory`) and `header-dump` are `buildable: False`.
- The image contains only `chainweb-node`, `b64` and `compact`; the other tools come from the GitHub artifact.

## 5. APIs and configuration

### 5.1 P2P API

- Payload routes (evm:src/Chainweb/PayloadProvider/P2P/RestAPI.hs), prefix `/chainweb/0.0/<v>/chain/<c>/`:
  - `GET height/<h>/payload/<payloadHash>`, Accept JSON or `application/octet-stream` (:195-208).
  - `POST payload/batch`, body JSON only: `[{"height":h,"hash":"<b64url>"}, ...]` (:141-143, :218-230). The response is JSON or octet-stream, in any order and any subset.
  - Binary forms:
    - Minimal: single = `encodePayload`; batch = u32 LE count, then the payloads.
    - EVM: RLP `[0,hdr]`/`[1,hdr,data]`; batch is an RLP list.
    - Pact: `PayloadData`/`PayloadDataList` (:279-341).
  - Batch limit `min 20 configured`. Missing entries are dropped silently. A limit of 0 gives 404 `"payload batch limit is 0"`.
  - A GET miss is 404 `{"key":"<hash>","reason":"key not found"}` (evm:src/Chainweb/PayloadProvider/P2P/RestAPI/Server.hs:83-108).
  - Only validated payloads are served; candidates never are (P2P.hs:133-160).
- Pact chains serve both payload APIs.
  - On P2P: new first, then the 3.2.1 Pact API (`GET payload/<hash>[?height=]`, `.../outputs`, `POST payload/batch`, `POST payload/outputs/batch`).
  - On the service API: old first, then new (ChainResources.hs:216-220, :263-280).
  - Pact's own client still uses the old API: `GET payload/<hash>?height=h`, and batch `{"heights":[..],"hashes":[..]}` (evm:src/Chainweb/Pact/PactService.hs:142-199).
  - Both APIs define `POST chain/<c>/payload/batch` with a JSON body. From servant 0.20.3's rules (inferred, not run): on P2P, old-form bodies get 400 and Pact peers fall back to single GETs; on the service API, new-form bodies get 400 for Pact chains.
- Mempool P2P is gone. The servers are empty (`mempoolsToServe = mempty`, evm:src/Chainweb/Chainweb.hs:640-651), and the sync client is a stub that errors (evm:src/Chainweb/Chainweb/MempoolSyncClient.hs:60-61). `chain/<c>/mempool/*` and `chain/<c>/mempool/peer` return 404.
- New per-chain peer routes: `GET/PUT /chainweb/0.0/<v>/chain/<c>/peer` for every chain with a configured provider (ChainResources.hs:547-554; Chainweb.hs:692-695).
- Cut API: routes unchanged.
  - `CutHashes` parsing rejects a foreign `instance` with `"incorrect version: expected <v>, but got <w>"` (evm:src/Chainweb/Cut/CutHashes.hs:336-343).
  - The `payloads` map values changed from PayloadData JSON objects to unpadded base64url strings of provider bytes (CutHashes.hs:253). Cuts a miner publishes carry them.
  - Cut catch-up asks `GET cut?maxheight=` in steps of 500, up from 100 (evm:src/Chainweb/CutDB/Sync.hs:88).
- Header JSON parsing now rejects a foreign `chainwebVersion`: `"invalid chainwebversion. expected <v>, got <w>"` (Internal.hs:1086-1093).
- `GET /config` masks Minimal `redeemAccount`, Pact `miner`, EVM `minerAddress`, and EVM `engineJwtSecret` (as 64 zeros) (evm:src/Chainweb/RestAPI/Config.hs:59-63).

### 5.2 Service API

- Removed: `GET chain/<c>/block`, `POST chain/<c>/block/branch`, `GET block/updates` (evm:src/Chainweb/BlockHeaderDB/RestAPI.hs:471-521).
- `GET header/updates` (SSE, event `BlockHeader`, keys sorted): `{"header":{...},"powHash":"<hex BE>","target":"<hex>"}`. `txCount` is gone (RestAPI.hs:488-514; Server.hs:330-339).
  - `powHash` is now the Blake2s of `encodeAsMiningWork`, so it is a direct oracle for section 3.2.
  - The gate moved to `serviceApi.headerStream`.
- `/pact/api/v1/*` and the payload routes exist only for chains with a configured provider. A default config enables no Pact provider, so it serves no `/pact` routes (evm:src/Chainweb/Chainweb/Configuration.hs:150-155; ChainResources.hs:410-427).
- SPV:
  - `POST chain/<c>/pact/spv`, `pact/spv2` and `pact/spv/eth` are commented out and return 404 (evm:src/Chainweb/Pact/RestAPI.hs:203-208).
  - New route: `GET chain/<target>/spv/chain/<source>/height/<h>/transaction/<i>/event/<j>` (evm:src/Chainweb/SPV/RestAPI.hs:72-94).
    - Response: `{"chain":<target>,"object":"U05BS0VPSUw","subject":<subject>,"algorithm":"SHA512t_256"}` in declaration order. The `object` is base64 of "SNAKEOIL", a placeholder with no Merkle evidence (evm:src/Chainweb/SPV.hs:190-222).
    - The EVM subject, keys sorted: `{"data":"0x..","operationName":n,"origin":{"chainId","contract","eventIdx","height","transactionIdx"},"targetChainId":n,"targetContract":"0x.."}`. It comes from `eth_getLogs` for block h, filtered by transaction index, and must be a `CrosschainInitialized(uint32,address,uint64,bytes)` event with topic0 `0x9d2528c24edd576da7816ca2bdaa28765177c54b32fb18e2ca18567fbc2a9550` (EVM.hs:1687-1742; EVM/SPV.hs:89-153).
    - Errors are plain-text 404 or 422 (evm:src/Chainweb/SPV/RestAPI/Server.hs:103-126).
    - On Pact and Minimal chains `eventProof` is `error`, so a request there is a 500.
  - The real proof format (`Chainweb.SPV.Argument` / `PayloadProvider.SPV`: RLP arguments composing an Ethereum receipt MPT proof with Chainweb Merkle proofs) is defined and unit-tested but not wired to any route.
- `/info` gains `nodePayloadProviders`, taken from the version, not from config (NodeInfo.hs:78, :103-113):
  - Per chain: `{"type":"pact"}`, `{"ethChainId":n,"type":"eth"}` or `{"type":"parked"}`.
  - Chain keys are sorted as text (`"0","1","10",...`).
  - It sits between `nodePackageVersion` and `nodeVersion`.
- `/send` parses every command's Pact code first. On any failure the whole batch is refused with 400 text `One or more transactions has invalid Pact code: Transaction at index <i> has invalid Pact code: <msg>[, ...]` (evm:src/Chainweb/Pact/RestAPI/Server.hs:240-256). The 3.2.1 "reading JSON for transaction failed" branch is gone.
- `/local`: a parse error is now 400 `application/json` `{"callStack":[],"type":"SyntaxError","message":..,"info":..}`. In 3.2.1 it was 200 with the error in the result. `PactException` is no longer caught (500). A rewind beyond history is 500 `"No block exists at the given rewind depth"` (Server.hs:332-380).
- `/poll` metadata is `{"blockHash","blockHeight","blockPayloadHash"}`; `blockTime` and `prevBlockHash` are gone. A badlisted result's type changed from `TxFailure` to `EvalError`. A NoHistory lookup is a 500 (Server.hs:560-660).
- `/listen` polls every 1 s up to 180 s, then 504 (Server.hs:295-327).

### 5.3 Mining API

- `GET mining/work` takes no `?chain=` and no body (evm:src/Chainweb/Miner/RestAPI.hs:44-52). The 503 "Too many work requests" and 403 "Unauthorized Miner" responses are gone.
  - Chain choice: a random start index, then the first chain in index order that has a parent state, is not solved, and has a cached payload (Coordinator.hs:548-646).
  - If no chain is ready within 2 s: `error "...randomWork: timeout while waiting for work to become ready..."`, which becomes a 500 (Coordinator.hs:631-683).
  - A disabled provider on a mined chain is also a 500 (:586-590).
- Miner identity lives in each provider: Pact `miner`, EVM `minerAddress`, Minimal `redeemChain`/`redeemAccount`. Pact `Miner` JSON also accepts `{"account","guard"}`.
- `POST mining/solved`:
  - It decodes by fixed offsets (section 3.2).
  - Every decodable submission returns 204. Failures (orphaned, already solved, missing payload, invalid PoW) are only logged; the 404 and 400 branches are unreachable (Coordinator.hs:289-355).
- `GET mining/updates`:
  - Same events (`New Cut`, `Refreshed Block`).
  - The stream limit and its 503 are gone.
  - Events fire on parent-state or payload changes (evm:src/Chainweb/Miner/RestAPI/Server.hs:143-267).
- The 15 s payload refresh setting is gone; Pact refreshes every 5 s, hard-coded.

### 5.4 Configuration at bad4d1ae

- Removed from `chainweb`: `headerStream` (now `serviceApi.headerStream`), `pactQueueSize`, `moduleCacheLimit`, `onlySyncPact`, `syncPactChains` (renamed `syncChains`, parsed but never read), `cuts.pruneChainDatabase`, `cuts.fastForwardBlockHeightLimit`, `mining.coordination.{limit,miners,updateStreamLimit,payloadRefreshDelay}`, `mining.nodeMining.miner`, node-level `resetChainDatabases`.
- Moved into each Pact provider: `reintroTxs`, `mempoolP2p`, `gasLimitOfBlock`, `logGas`, `minGasPrice`, `preInsertCheckTimeout`, `allowReadsInLocal`, `fullHistoricPactState`, `enableLocalTimeout`; new `miner`, `databaseDirectory`, `genesisPayload` (evm:src/Chainweb/PayloadProvider/Pact/Configuration.hs:97-142).
- Added: `payloadProviders`, `pruning.command`, `backgroundJobsPoolSize`, `cuts.initialCutFile` (never read), `serviceApi.headerStream`. `cuts.fetchTimeout` default 3,000,000 → 4,125,000 µs. `readOnlyReplay: true` aborts. `reorgLimit` is parsed and passed on, but nothing reads it.
- `payloadProviders` at bad4d1ae (Configuration.hs:138-245):
  - Shape: `{"default": <minimal>, "chain-<c>": {"type":"pact"|"evm", ...}}`.
  - Entries merge into the existing entry or the default.
  - `null` disables only a Pact entry (an EVM entry survives `null`, a bug, :230).
  - A type mismatch with the version fails with `"Wrong payload provider type configuration for chain <cid>. ..."`.
- EVM entry: `engineUri` (default `http://localhost:8551`), `engineJwtSecret` (64 hex characters), `minerAddress`.
- CLI flags:
  - `--enable/disable-chain-<c>-{pact,evm}`, the per-chain `--chain-<c>-pact-*`, `--chain-<c>-mempool-p2p-*` and `--chain-<c>-evm-{uri,jwt-secret,miner-address}`.
  - `--default-redeem-{chain,account}`, `--service-header-stream`, `--sync-chains`, `--initial-cut-file`, `--pruning-command`, `--background-jobs-pool-size`.
  - Removed: the 3.2.1 Pact, mempool and mining flags listed in E-api-config.md section 4.5.
- #52 (`evm/ranges`):
  - Keys are chain-range sets in `Data.Range.Parser` syntax (`*`, `a`, `a-b`, `a-`, `-b`, comma unions).
  - Values are `{"type":"minimal"|"pact"|"evm", ...}` parsed against the provider's default, so they replace rather than merge.
  - The default config is empty, so even Minimal chains are disabled unless configured. `default` and `null` are gone.
  - Overlaps: within one object the lexicographically first key wins (`*` beats `0-19`), with only a warning. Across layers the later layer wins per chain.
  - CLI: every per-chain flag is replaced by `--disable-chain-<c>` and `--providers-config '<json>'`.
  - YAML trap: an unquoted `*:` is an alias.
- #53 (base64 2.1): padded base64url is now rejected (`"Base64-encoded bytestring has invalid padding"`), and decode error texts change. It also introduces a bug: a double `BS.reverse` makes `/header/updates` `powHash` little-endian (#53:src/Chainweb/BlockHeaderDB/RestAPI/Server.hs:333).

## 6. Mapping onto kadena-rs

### 6.1 Principles

- Additive first. HashedAdjacentRecord, the Merkle tags, graphs, evm-* versions, the Minimal and EVM providers and BlockHistory2 import change nothing on mainnet01, testnet04 or testnet06 (the fork is `Never` there). They can land on main and be verified against the branch now.
- Replacing later. Route removals, the config schema, the mining API without a miner body, the `/send` `/local` `/poll` changes, mempool P2P removal and the header-stream field removal would change what kadena-rs answers on mainnet today, against a reference that has not shipped. Some are plainly unfinished: mempool P2P is stubbed out and Pact SPV creation is disabled. They wait for an upstream release (decision D1).
- One implementation per concern, as kadena-rs's AGENTS.md asks. The provider seam replaces the hard-wired `(Executor, ChainState, Mempool)` triple; it does not sit beside it.

### 6.2 Must stay exactly as today (mainnet01, testnet04, testnet06, development, recap-development)

- Header bytes, header hash, and the PoW input on mainnet01, testnet04 and testnet06: HashedAdjacentRecord is `Never` there, so `encode_without_hash` stays the work.
- Every REST and P2P body pinned by `kda-chainweb-fixtures/development-service` and `development-snapshot`, the `shadow` comparisons, `/mining/*` codes and texts, config keys, and `--print-config`, until D1 switches the reference.
- Snapshot import of 3.2.1 databases (`BlockHistory`).
- development genesis: keep 3.2.1's computed hashes (`GB8Y...`/`tL8U...`). The branch's pins are a bug (3.9, D2).
  - The branch also turns HashedAdjacentRecord on at genesis for development. That changes the work bytes kadena-rs's development node serves to miners, but not the header hash (development has `disablePow`).
  - Follow the branch only when the reference switches, and only together with corrected genesis pins.
- recap-development: keep the 3.2.1 fork table until the reference switches. The branch's rewrite drops the coin upgrades (3.8).
- Rewards: the GStu switch changes 10- and 20-chain results only at height 125,538,056. Adopt it with M1 and record the difference in docs/architecture.md (D9).

### 6.3 Crate by crate

kda-chainweb-version (no deps, wasm):

- Today:
  - `Fork` has 37 variants (kr:crates/kda-chainweb-version/src/fork.rs:10-90); only `Ord` is used, and nothing serialises an index.
  - `by_fork_number` hard-codes `Chainweb32` (:139-141).
  - Validation's `before()` passes fork number 0 (kr:crates/kda-chainweb-header/src/validation.rs:426-428).
- Change:
  - Insert `HashedAdjacentRecord` after `Chainweb228Pact` in `Fork` and `ALL`, named `hashedAdjacentRecord`. Set it to `Never` in the mainnet01, testnet04 and testnet06 tables.
  - The test `real_networks_define_every_fork_on_every_chain` (kr:versions.rs:722-737) forces every table to name it.
  - Keep `"Chainweb31"`/`"Chainweb32"` until D1; the lowercase rename is a replacing change.
- New field: `payload_providers: OnChains<Provider>` with `Provider::{Pact, Evm { chain_id: u64 }, Minimal}` on `ChainwebVersion` (kr:version.rs:19-57). It replaces the unused `Cheats.disable_pact` (version.rs:304-312, read nowhere).
- New versions: `evm-development` (0x0b) and `evm-testnet` (0x0a), registered in `by_code`/`by_name` (versions.rs:675-697) and the other registration points (G-kadena-rs.md, "Version registration points"). Add `evm-development-pair` and `evm-development-singleton` as kadena-rs-only conveniences only if D8 says so, since upstream does not register them.
- Graphs:
  - Add d3k4, d4k3, d4k4, d5k3 and d5k4 as data. `known()` takes `&[[u32; 3]]` (graph.rs:125-133), so it must become degree-generic.
  - `of_order` (graph.rs:188-197) learns 38, 41, 72, 98 and 212.
  - `hash_map.rs` (Haskell HashMap order) is computed, so it extends to 98 chains, but needs a test at 98 because `/info` and cut JSON expose that order.

kda-chainweb-payload (wasm):

- Tags: `MINIMAL_PAYLOAD = 0x35` and the 22 Eth tags in `mod tag` (kr:crates/kda-chainweb-payload/src/merkle.rs:29-44).
- The Minimal payload (encode, decode, hash, JSON) lives here. It is a block payload, and this crate owns block payloads.
- `PayloadHash` stays 32 bytes. Pact's payload types stay. A provider-neutral `EncodedPayload` (bytes plus provider kind) becomes what the store, the cut `payloads` field and P2P carry. Today everything downstream passes `PayloadWithOutputs` (G-kadena-rs.md, kda-chainweb-payload).

kda-chainweb-header (wasm):

- One function, `mining_work(header, version)`, replaces `Work::of = encode_without_hash` (kr:work.rs:37-39). It chooses the hashed layout when the fork is active at the header's chain and height. The adjacents hash comes from `kda-pact-crypto` (SHA-512/256 is already there for Merkle).
- `pow_hash` uses it (header.rs:211-213); validation (validation.rs:465) and the cut-extension PoW check follow automatically.
- Solved-work decoding (`decode_without_hash` today, used at kr:crates/kda-chainweb-node/src/mining.rs:571):
  - Under the hashed layout the work no longer contains the adjacent record, so the node rebuilds the header from the work it issued. It keys issued work by `(parent, adjacents hash)`, as upstream does.
  - Under the legacy layout it keeps decoding the full header. This deliberately does not reproduce upstream's offset bug (3.2, D4).
- `MIN_WORK` (work.rs:23) becomes "286 or the legacy size". Nonce-last, time-at-8 and nonce-in-final-Blake2s-block all still hold, so the CPU, GPU/WGSL and Stratum workers in kda-chainweb-miner need no change. Only tests that pin 286 and the 178..330 range move (G-kadena-rs.md, miner crate).
- The update stream's `powHash` (kr:crates/kda-chainweb-rest/src/updates.rs:230) and the indexer's `powHash` (kr:crates/kda-chainweb-indexer/src/graphql/block.rs:163-164) follow `pow_hash`. The indexer's stored header bytes (`encode_without_hash`, index.rs:158, :378) stay header bytes, since they are not work.

kda-chainweb-pact:

- `block_reward` (kr:crates/kda-chainweb-pact/src/miner.rs:87-115) moves to GStu: rows converted with `kdaToGStu` (9 decimals) and divided half-even at 1e9.
  - It returns a `MinerReward(u64 GStu)` that Minimal, EVM and the Pact coinbase share. Pact converts to a KDA decimal, as `minerRewardKda` does.
  - `rewards_between` (indexer supply) follows.
- The Pact provider adapter (section 6.4) lives where the Executor lives today: here for the pure parts, the node for persistence.

kda-chainweb-spv:

- `eth.rs` stays as it is. Its pre-London, pre-typed encodings are deliberate for the legacy `/pact/spv/eth` (H-reth-embedding.md section 5).
- The new `spv/chain/.../event/...` subject decoding (`CrosschainInitialized`) belongs to the EVM crate. The route handler belongs to kda-chainweb-rest.

kda-chainweb-store:

- Snapshot import (kr:crates/kda-chainweb-store/src/snapshot.rs:42-47, :202-245):
  - Recognise three shapes:
    - `BlockHistory` alone (3.2.1);
    - `BlockHistory` plus BlockHistory2 and ConsensusState (migration unfinished: read `BlockHistory`, as the Haskell node treats it);
    - BlockHistory2 plus ConsensusState (migrated).
  - Exclude `BlockHistory2` and `ConsensusState` from user tables.
  - Query `SELECT hash, endingtxid, payloadhash FROM BlockHistory2 WHERE blockheight = ?` and cross-check `payloadhash` against the fetched header.
  - Read `ctxData` when present (detect it via `pragma_table_info`) as a consistency check.
  - Default the height to the `final` row, since Pact may run ahead of consensus.
  - Refuse #57-compacted databases unless the height is explicit, because F is recorded nowhere after #57.
  - Rows can be missing below the maximum where the migration skipped them.
- Layout:
  - The `blocks/` column families stay. Payloads become provider-tagged: Pact JSON as today; Minimal bytes; EVM RLP.
  - `branch` keeps its optional Pact `TxId` (kr:db.rs:303-326, already optional) and writes `None` for non-Pact chains.
  - `stage_transactions` (kr:lib.rs:950-968), `open_chain` (:704-716) and `init_genesis` (:745-769) run only on Pact chains.
  - The EVM chain's execution state lives in reth's datadir under `<database-directory>/evm/chain-<c>/`, not in RocksDB.
- Compaction (kr:compact.rs:42-73) already keeps the transaction index for the longest TTL on the parity branch (498577b). #57's other rules (per-chain final target) arrive with the provider seam. `Retention::chainweb` gains the evm-* names (compact.rs:61-66).

kda-chainweb-sync:

- The node client learns the new payload routes (`height/<h>/payload/<hash>`, the new batch body) and keeps the old Pact ones. Haskell Pact providers fetch with the old ones.
- `Recorded` (kr:src/recorded.rs) carries provider-tagged payloads.
- `NodeApi::put_cut` and the cut parser handle base64url `payloads` strings and the `instance` check.

kda-chainweb-mempool: unchanged. EVM chains have reth's pool; Minimal chains have none. The node creates a mempool only for Pact chains (kr:crates/kda-chainweb-node/src/worker.rs:142-143 today creates one for every chain).

kda-chainweb-rest:

- Additive now:
  - the new P2P and service payload routes;
  - `chain/<c>/peer`;
  - `/info nodePayloadProviders` (kr:routes.rs:404-475);
  - the new SPV route on EVM chains;
  - Pact routes answering only on Pact chains, with chainweb-node's answer for other chains.
- Replacing, after D1: removing `/block`, `/block/branch` and `/block/updates` (routes.rs:157-168); removing `pact/spv*` (:184-186); removing `txCount` and `payloadWithOutputs` from the header stream (updates.rs:214-238); the `/send`, `/local`, `/poll` and `/listen` changes of 5.2; mempool P2P removal (p2p.rs:230-259).
- The `Backend` trait (kr:backend.rs:59-221) loses its Pact-only shape. Payload methods take a provider-tagged payload, and Pact methods return "not a Pact chain" for other chains.

kda-chainweb-node:

- The provider seam, section 6.4.
- Mining (kr:mining.rs):
  - Work comes from the cut and each chain's provider `latest_payload`.
  - On evm-* versions, `/mining/work` drops the miner body and the miner comes from the provider config.
  - On 3.2.1 versions, the body and the 403/503 behaviour stay until D1.
- Config (kr:config/mod.rs:41-100, defaults.yaml):
  - Additive now: the `chainweb.payloadProviders` subtree in bad4d1ae's shape (`default`, `chain-<c>`), which the pinned sandbox uses.
  - #52's range syntax when it merges.
  - Moving the Pact keys out of `chainweb.*` is replacing.
- Snapshot bootstrap (kr:node.rs:392-429) uses the new import.

kda-chainweb-miner:

- No protocol change for work bytes.
- The client sends a miner body (kr:crates/kda-chainweb-miner/src/client.rs:127-134). Branch nodes ignore it, so it can keep sending.

kda-chainweb-genesis:

- New recorded genesis data for evm-development and evm-testnet:
  - the pinned hashes, verbatim, including the stale Pact and Minimal pins (3.9), since peers' genesis headers commit to them;
  - the EVM genesis headers (RLP);
  - the chain specs.
- The pinned Pact pins point at the `1I4C`/`jrfV` payloads the provider runs. How the Haskell node stores and serves the genesis payload under a mismatched key must be recorded from the reference (M0) before it is reproduced.

kda-pact-network (simulator): section 7.4.

New crates:

- `kda-chainweb-provider` (no I/O, wasm): the seam types and the `PayloadProvider` trait, the Minimal provider over a payload-store trait, and safe/final arithmetic.
- `kda-chainweb-evm` (wasm-capable core, host feature for the client):
  - EVM header and payload types (alloy), the payload hash, RLP payload encoding, and payload attributes (timestamp, withdrawal, beacon root, randao, fee recipient).
  - Chain spec and genesis generation (the evm-genesis port), the Kadena precompile set, and SPV event decoding.
  - The `ExecutionEngine` trait and the EVM provider state machine over it.
  - The external Engine API client (feature `engine-client`).
- `kda-chainweb-reth` (host only): the embedded reth engine.

### 6.4 The provider seam in kadena-rs

- Today a `ChainWorker` thread per chain owns `Executor`, `ChainState` (Pact) and `Mempool` (kr:crates/kda-chainweb-node/src/worker.rs:103-166).
  - `Runner::advance` validates a cut's blocks in a Pact scope and commits with `store.extend(header, end_txid)` (worker.rs:358-432).
  - Reorgs rewind by Pact transaction id (worker.rs:434-511).
  - Mining builds blocks through `Executor::new_block` (worker.rs:628-664).
- The trait, synchronous, so the same one serves the node's worker threads and the simulator:

  ```rust
  pub trait PayloadProvider {
      fn prefetch(&mut self, hints: Option<&Hints>, payloads: &[Ranked<ConsensusPayload>]);
      fn sync_to(&mut self, hints: Option<&Hints>, fork: &ForkInfo) -> Result<ConsensusState, ProviderError>;
      fn latest_payload(&self) -> Option<NewPayload>;
      fn event_proof(&self, event: &XEventId) -> Result<SpvSubject, SpvError>;
  }
  ```

  `ForkInfo`, `EvaluationCtx`, `ConsensusState`, `NewBlockCtx` and `NewPayload` mirror upstream's fields and semantics (2.1). That includes the parent fork number, which 3.2.1 parity already needs, and #55 makes explicit.
- Pact provider: the existing `Runner` behind the trait. A trace becomes `advance` or `reorg`, the target state is persisted, and `NewBlockCtx` triggers `new_block`. Mainnet behaviour cannot change; the existing node, service and P2P tests and `shadow` are the proof.
- Minimal provider: validate (2.4) and store; `NewBlockCtx` makes the next payload.
- EVM provider: section 7.
- The cut loop (kr:serve.rs:332-357, follow.rs) builds the ForkInfo from the store's headers (branch diff, safe/final arithmetic) and does not make a cut current until every changed chain's provider has synced. That is upstream's order (2.3), and observable: a node does not serve a header whose payload it has not accepted.
- Reorg limit: kadena-rs enforces `reorg_limit` today (worker.rs:358-432), as 3.2.1 does. Upstream bad4d1ae plumbs it and never reads it. Keep enforcing it until D1, then follow whatever the release does.

## 7. kadena-reth first-class: EVM chains through reth in-process

kadena-reth is a thin layer on reth, and reth is Rust. kadena-rs can therefore run the very same execution code in process, driven by its own consensus layer through the provider seam, instead of a second process reached over HTTP with a JWT. That does not break the parity rule: the process boundary is structure, and what peers and users observe is the same set of bytes (7.3). An external Engine API mode stays for operators who run kadena-reth themselves, and for interop testing against upstream's exact pairing.

### 7.1 What kadena-reth adds over reth, exactly

- Built on `NodeBuilder`: stock `EthereumNode` components with a custom `executor` (an EVM factory installing Prague precompiles plus SHA-512/256 at `0x420`) and a custom `payload` builder (H-reth-embedding.md section 1).
- Payload jobs never expire and survive `getPayload`, through 3 patches to reth v1.8.1 (`6c8f7e2`, `f4136bf`, `415e044`, touching `crates/payload/basic`, `crates/payload/builder/src/service.rs`, `crates/node/builder/src/components/payload.rs`). They exist because chainweb asks for a payload on a parent and may mine it much later, while stock jobs die at the 12 s slot deadline.
- Empty block `extra_data` (it never calls `with_extra_data`).
- Named chain ids (an alloy-chains fork): mainnet 5900-5904, testnet 5910-5914, EVM testnet 5920-5924. The dev ids 1789-1793 come only from genesis files. Nothing consensus-relevant depends on this.
- Nothing else:
  - no custom RPC namespace;
  - no Chainweb-specific validation (rewards, timestamps and the beacon root are unchecked);
  - no Hyperlane precompile and no header-oracle precompile;
  - no calls out to chainweb-node.
- Chainweb data reaches the EVM only through payload attributes: the parent hash as beacon root (readable through EIP-4788), the reward as a withdrawal, and the chain id through a genesis-allocated contract.
- Cross-chain value moves through the redeem contract's bytecode (ecrecover over a redeem key), not a precompile.
- Versions: reth 1.8.1, alloy-primitives 1.3.1, alloy-consensus 1.0.37, alloy-evm 0.21.2, alloy-trie 0.9.1, revm 29.0.1, revm-precompile 27.0.0 (kreth Cargo.lock). reth's MSRV is 1.88 and its licence MIT OR Apache-2.0. kadena-reth has no licence file.
- Build: about 930 crates in the lock (706 host normal dependencies, 109 `reth-*`); "around 10 minutes" per reth's docs; the published binary is 94,383,808 B uncompressed (amd64).

### 7.2 Design

- `ExecutionEngine` trait in `kda-chainweb-evm`, the Engine API surface the provider uses and nothing more:
  - `forkchoice_updated_v3(state, attributes) -> ForkchoiceUpdated`
  - `new_payload_v4(payload, versioned_hashes, beacon_root, requests) -> PayloadStatus`
  - `get_payload_v4(id) -> ExecutionPayloadEnvelopeV4`
  - `chain_id()`, `block_by_number(n | latest)`, `syncing()`, `logs(block)`

  Types are alloy's (`alloy-rpc-types-engine`, `alloy-consensus::Header`), since they must match reth bit for bit.
- One EVM provider state machine over that trait. It is upstream's `evmSyncToBlock`, `updateEvm` and payload listener (2.6), with the same attribute derivation, the same safe/final hashes, the same payload store keyed by ranked payload hash, and the same RLP payload encoding for P2P.
- Two engines:
  - Embedded (`kda-chainweb-reth`, default for kadena-rs nodes, D5):
    - reth launched with `NodeBuilder::new(NodeConfig)`, `.with_database`, `.with_launch_context(TaskExecutor)`, `.with_types::<EthereumNode>().with_components(...)`, `.launch()` (reth:crates/node/builder/src/builder/mod.rs:160-686).
    - The engine is driven through reth's own `EngineApi` value captured with `EngineApiExt` (reth:examples/engine-api-access). The typed `fork_choice_updated_v3`, `new_payload_v4` and `get_payload_v4` methods are called in process.
    - That keeps the Engine API's version and fork checks, so embedded and external differ only in transport. Calling `ConsensusEngineHandle` directly would skip those checks; do not.
    - `--disable-auth-server`: no JWT port.
  - External (`kda-chainweb-evm`, feature `engine-client`):
    - JSON-RPC 2.0 over HTTP to an operator's kadena-reth, with the same JWT as upstream: HS256, `iat` only, fresh per request, 64-hex secret inline.
    - HMAC-SHA256 lives in `kda-pact-crypto`.
    - Config keys are upstream's (`engineUri`, `engineJwtSecret`, `minerAddress`), so a chainweb-node config works unchanged.
- What the embedded engine must reproduce from kadena-rs's side, since it does not take kadena-reth's code (its licence is missing, D6):
  - The Kadena EVM factory: Prague precompiles plus SHA-512/256 at `0x420` with the same gas formula. It calls `kda-pact-crypto` for the hash and lives in `kda-chainweb-evm`, so the wasm executor (7.4) shares it.
  - A payload job generator with optional deadline, keep-alive and a bounded queue (reth's `PayloadJobGenerator` trait is public). This uses stock crates.io reth, not the archived fork.
  - Empty `extra_data`, `EthereumBuilderConfig::new()` (30M desired gas limit), rebuild interval 1 s.
  - Engine flags: `always_process_payload_attributes_on_canonical_head = true`, no unwind of the canonical header. This keeps upstream's rewind behaviour, which is observable through reth's `latest` block. `persistence_threshold = 0` and `memory_block_buffer_target = 0`, as the sandbox runs.
  - Chain spec from the evm-genesis port in `kda-chainweb-evm`, checked at startup against the version's pinned genesis payload hash (upstream's `EvmInvalidGenesisHeader`).
- Several EVM chains in one process (the e2e utilities in `reth:crates/e2e-test-utils/src/lib.rs:49-108` do this):
  - One `TaskManager` for all of them; `GLOBAL_EXECUTOR` is first-wins.
  - The global rayon pool and the Prometheus recorder are process-wide. reth metrics lose per-chain labels, so put kadena-rs's own per-chain metrics in front.
  - Each chain gets its own datadir with a capped MDBX `max_size` (the default reserves 8 TB of address space each) and an explicit `cross_block_cache_size` (default 4 GiB each).
  - Each chain gets distinct devp2p, discovery and RPC ports.
  - The host's tracing subscriber wins (`try_init`); use a span per chain.
  - About 3 OS threads per chain plus a payload-processor pool.
- devp2p: keep reth's network on in embedded mode. Upstream sends header-only payloads to reth by FCU and lets reth fetch the block over devp2p (2.6). A kadena-rs node peering with Haskell+kadena-reth nodes must join that devp2p network (bootnodes, secret key and ports per chain). `NoopNetwork` is an option only for isolated devnets.
- eth JSON-RPC for users: embedded mode serves reth's own RPC server per chain (`--http` port, the same namespaces the sandbox enables). Answers are byte-identical to kadena-reth's when the reth version matches (D6).
- What kadena-rs must not add: checks upstream does not make (reward, timestamp, beacon root). A kadena-rs node that refused a block Haskell accepts would split from the network. Log violations instead, and propose the checks upstream behind a fork (D4).

### 7.3 Observables that must match the Haskell + kadena-reth pair

- For the same parent and attributes: EVM block hash, the full header (every one of the 21 fields), state root, receipts root, logs bloom, withdrawals root, requests hash, base fee, and gas limit.
- Chainweb payload hash of every EVM block, and the Chainweb header hash that commits to it.
- Payload attributes derived from a Chainweb context: timestamp, prevRandao, fee recipient, the withdrawal (index, validator index, address, amount) and the beacon root.
- EVM genesis block per chain: hash, payload hash, state (allocations), chain spec.
- P2P: the RLP payload bytes served on `height/<h>/payload/<hash>` and `payload/batch`; the base64url payload carried inline in a published cut.
- Rewards: the withdrawal amount per height (GStu), and the balance increment in wei.
- Safe and finalized block hashes as reth reports them (`eth_getBlockByNumber("safe" | "finalized")`).
- SPV event route: the full JSON body, including the placeholder `object`, and the error texts.
- `/info` `nodePayloadProviders`; `GET /config` masking of `engineJwtSecret` and `minerAddress`.
- eth JSON-RPC answers for a fixed request set: `eth_chainId`, `eth_getBlockByNumber`, `eth_getBalance`, `eth_call`, `eth_getTransactionReceipt`, `eth_getLogs`, and `eth_getProof` within `--rpc.eth-proof-window=1024`.
- Not observable, so free to differ: process count, transport, JWT (embedded), threads, the payload polling cadence (it affects which improved payload a miner gets, not validity), and reth's datadir layout.

### 7.4 Devnet and playground: EVM chains without reth

- The existing Decision (kr:docs/plans/chainweb.md:366-375; kr:docs/plans/upstream-2026-12.md:165-167) keeps EVM out of the wasm simulator. Its reason was reth's process, async I/O and sockets. That reason holds for reth, and the simulator should never link reth.
- It does not hold for an executor, which has been measured (H-reth-embedding.md section 3):
  - revm 29.0.1 with default features off builds for `wasm32-unknown-unknown`: 508 KB raw, 194 KB gzip. Adding alloy-trie's `HashBuilder` brings it to 535 KB raw, 203 KB gzip.
  - reth's own no_std block validator (`reth-stateless`, `reth-evm-ethereum`, `reth-chainspec` at v1.8.1) builds too: 898 KB raw, 341 KB gzip, 230 crates, no C. It needs `getrandom` with `wasm_js` and a `critical-section` implementation.
  - With default features revm fails on `secp256k1-sys`, a C library. Every precompile has a pure-Rust fallback (k256, arkworks bn254 and BLS12-381, kzg-rs, aurora modexp, p256).
  - The Kadena precompile (SHA-512/256) is pure Rust.
- Recommendation: revisit the Decision narrowly (D7). EVM chains in the simulator use reth's own no_std block executor and assembler (`EthBlockExecutor`, `EthBlockAssembler` from `reth-evm-ethereum`). They add an in-memory state with an alloy-trie state root, the shared Kadena EVM factory, and the same attribute derivation and payload hash code as the node (`kda-chainweb-evm`).
  - Block contents are then reth's by construction. Only the state store and trie-root plumbing are kadena-rs's own, and the differential harness checks them against kadena-reth.
  - The simulator stays synchronous, deterministic, diskless and socketless.
  - Behind a `evm` feature of `kda-pact-network`, so the default REPL and playground bundles stay as they are (+~340 KB gzip when on).
- `pact devnet` is the simulator in a native process (`kda-pact-cli/src/devnet.rs` over `kda_pact_network` and `kda_pact_server`). It takes the same executor, not embedded reth, so devnet and playground behave identically. Embedded reth stays the node's.
- What this costs:
  - An eth JSON-RPC subset for dApp tooling in the simulator's REST layer: `eth_chainId`, `eth_blockNumber`, `eth_getBalance`, `eth_getTransactionCount`, `eth_getCode`, `eth_call`, `eth_estimateGas`, `eth_gasPrice`/`eth_feeHistory`, `eth_sendRawTransaction`, `eth_getTransactionReceipt`, `eth_getLogs`, `eth_getBlockByNumber`.
  - That is kadena-rs's only eth RPC implementation (the node serves reth's), and it is differential-tested against kadena-reth's answers.
  - Transaction signature recovery uses k256 in wasm.
  - Minimal chains in the simulator come first, since they are cheap.
- Determinism: block timestamps follow the Chainweb parent time through the same rule (`max(parent+1, ceil(cw parent time))`), so a simulated clock gives reproducible EVM blocks.

### 7.5 Dependencies and kadena-rs's rules

- Confinement:
  - Only `kda-chainweb-reth` depends on `reth-*`. It is reached only through the node's `evm` feature, and is never in the wasm graph or in Pact-only builds (REPL, pact CLI, LSP, toolchain packages).
  - `kda-chainweb-evm` depends on alloy and revm with default features off, which builds for wasm.
  - No other crate imports alloy or revm.
- One crypto home (kr:AGENTS.md, "Where things live"):
  - kadena-rs code keeps calling `kda-pact-crypto` for every hash it computes itself: SHA-512/256 Merkle leaves including the Eth ones, the adjacents hash, the `0x420` precompile body, and the JWT HMAC.
  - Hashing inside alloy, reth and revm types (keccak of headers, trie nodes, ecrecover) is theirs. That matches how kadena-rs already treats rocksdb's and rustls's internals.
  - Turn on alloy-primitives' `sha3-keccak` feature. It depends on `sha3 0.10.8`, the crate `kda-pact-crypto` already uses, so the graph and the wasm bundle carry one keccak.
  - secp256k1 (C, via reth) stays inside reth's graph. In wasm it is k256, which `kda-pact-crypto` already has.
- `just deps-check` (kr:justfile:22-62) and kr:deny.toml (`multiple-versions = "deny"`, curated skips with reasons, no licence section):
  - Expect 30-40 new skip entries: secp256k1 0.30/0.31 against kadena-rs's 0.33, secp256k1-sys 0.10/0.11, dashmap 5, lru, strum, icu_* 1, rustix 0.38, regex-automata 0.1, unicode-width, bindgen 0.70 against 0.72, itertools 0.10, hashbrown 0.13, darling 0.21.
  - A fresh resolve will collapse some of these.
  - No licence class new to kadena-rs reaches the host graph. LGPL `rug` and MPL `fastrlp` are optional features, left off.
- MSRV: reth and revm need 1.88; kadena-rs is at 1.97, which is stricter. No conflict.
- Native code added: libmdbx (`reth-mdbx-sys`, bindgen at build time), `secp256k1-sys`, `c-kzg` + `blst` (through `alloy-consensus`'s `kzg`; turn it off if nothing needs blobs, since blobs are disabled on Kadena). Not jemalloc: that comes only with reth's binary.
- Cost:
  - The node binary grows by roughly the kadena-reth binary's size (94 MB, less what tokio, hyper and rustls share).
  - A cold build adds roughly 10 minutes.
  - Fat LTO in kadena-rs's `production` profile would lengthen every release link.
  - Hence the feature gate. D10 covers whether the release node ships with `evm` on.
- Version pin:
  - Pin stock reth `=1.8.1` (and the alloy/revm versions of 7.1) while the differential harness is built, so EVM answers can be compared byte for byte with kadena-reth efd0465.
  - Moving to a newer reth is its own milestone, gated by the same harness. A newer reth can change RPC answers, defaults and hardfork handling. That gate also stops a future Osaka schedule from silently missing precompiles, the way kadena-reth's factory would.

### 7.6 One implementation per concern

- Ethereum RLP, header, receipt and trie code for current forks: alloy's, used through `kda-chainweb-evm`.
- `kda-chainweb-spv/src/eth.rs` keeps its own RLP and pre-London header for the legacy bridge format, which alloy cannot produce. It is a different format, not a second copy, and its header comment says so (kr:eth.rs:9-12).
- Merkle trees, tags and leaf hashing: `kda-chainweb-payload` only. The EVM crate hands it RLP-encoded leaves.
- Rewards: `kda-chainweb-pact` (`MinerReward` in GStu), used by all three providers.
- Engine API driving: one provider state machine over `ExecutionEngine`. The embedded and external engines are transports.
- EVM block execution: reth's executor everywhere (inside embedded reth, and in the simulator through reth's no_std crates). kadena-rs owns only the simulator's in-memory state and trie plumbing.
- eth JSON-RPC: reth's in the node; one small subset in the simulator.

## 8. Verification against the branch

### 8.1 Getting a runnable reference

- Use the images. Do not build. Nothing faster or closer to the commit exists:
  - `docker pull --platform linux/amd64 ghcr.io/kda-community/chainweb-node:sha-bad4d1a-frozen@sha256:72af17c7c42c84ac0c5033a6fd49e62050f8fb2c305568f85db136121574168d`. The image is 134 MB and amd64 only, so it runs under Rosetta in colima, like the existing `cw-node:3.2.1`. The `evm-main` tag moves; pin the digest.
  - `docker pull ghcr.io/kadena-io/kadena-reth:sha-efd0465`, which runs natively on arm64.
  - Tools not in the image (`evm-genesis`, `pact-replay`, the test binaries): `gh run download 44391914584 -R kda-community/chainweb-node -n chainweb-applications.true.9.10.3.ubuntu-22.04`, run inside an ubuntu-22.04 amd64 container.
  - For #55: `ghcr.io/kda-community/chainweb-node:sha-5f90227-frozen` and the artifacts of run 44392109634.
- Orchestration: kadena-evm-sandbox `evm/lars/update-development-version` (66b5383), in its own worktree under `~/Workspace/vendor`:
  - It is the only branch whose EVM genesis matches bad4d1ae, and its `payloadProviders` uses bad4d1ae's `chain-<c>` schema. #52's ranges would not parse it.
  - Generate the compose file with `uv run python ./compose.py > docker-compose.yaml`. The committed compose file still pins `kadena-reth:sha-eff370d` on nine services.
  - Start with `CHAINWEB_NODE_IMAGE=<pinned digest> RETH_IMAGE=ghcr.io/kadena-io/kadena-reth:sha-efd0465`.
  - Node command: `chainweb-node --config-file=config/consensus.yaml --config-file=config/payload-providers.yaml --database-directory=/chainweb/db --disable-pow [--enable-mining-coordination]`.
  - reth flags as in 2.6. JWT hex `10b45e89...d352` (compose.py:161) in a file for reth and inline for chainweb.
- Risks:
  - evm-development has 98 chains (20 Pact, 5 EVM, 73 Minimal) under Rosetta. CI disabled multi-node tests for this reason.
  - The mining-client and allocations images are kadena-io `:latest` and may no longer pull. kadena-rs's own `kda-chainweb-miner` (constant-delay worker) replaces the mining client.
  - The pair and singleton versions are not selectable without a code change.
- Building from source, only for a native binary or a patched run:
  - Native arm64 cabal (`brew install gflags snappy`, GHC 9.10.3 with the freeze file, cabal ≥ 3.14): about 35-50 minutes cold on the M5 Max.
  - A Linux arm64 container: 50-80 minutes.
  - amd64 under Rosetta: 2.5-4 hours, not recommended.
  - No Nix cache exists for evm (nix.yml is disabled; nixcache.chainweb.com does not answer).
  - CI's warm-cache Ubuntu build is 9-15 minutes and its macOS arm64 build 38 minutes, but the S3 cabal cache needs credentials.
  - The default Dockerfile target references an undefined stage; use `--target chainweb-node`.
  - Build in a copy, never in the read-only worktree.

### 8.2 M0: confirm the inferred upstream behaviour first

Several findings come from reading code. Each is settled against the running reference before kadena-rs decides whether to reproduce it (results of the 2026-12-06 runs, `kda-chainweb-fixtures/revolution/record.py`; section 13 has the defects found on the way):

- `/mining/solved` on a version where HashedAdjacentRecord is off. Run recap-development below height 40, or development with the fork bounded by `--fork-upper-bound chainweb228Pact`. Expected: every solution is logged "orphaned" and the cut does not advance.
  - Not reachable at runtime on the pinned image, so neither confirmed nor refuted; the code reading stands. development bounded at `chainweb228Pact` exits at genesis (`applyCmdInBlock.unsafeApplyCmdInBlock: Genesis failed` on the coin module), recap-development exits at genesis (`genesis block invalid: BlockInvalidDueToOutputMismatch`), and an isolated mainnet01 node answers every `GET mining/work` with 500, because the Pact provider builds blocks only where Pact 5 is active (evm:src/Chainweb/Pact/PactService.hs:646-649). kadena-rs keeps decoding the whole header where the fork is off, so the question does not arise there.
- The Pact `POST payload/batch` collision on both APIs: which body shape gets 400.
  - Confirmed as inferred (`fixtures/development/batches.json`). Service API: the new body `[{"height","hash"}]` gets 400 `Error in $: parsing MerkleLogHash failed, expected String, but encountered Object`, the 3.2.1 body is answered. P2P API: the new body is answered (JSON and octet-stream), the 3.2.1 body gets 400 `Error in $: parsing [] failed, expected Array, but encountered Object`.
- The development, evm-development Pact and evm-development Minimal genesis pins: the genesis headers the reference serves on `/chain/<c>/header?minheight=0&maxheight=0`, and what it answers for `height/0/payload/<pinned hash>`.
  - development: confirmed. The genesis headers commit to the stale `QzxV`/`66JS` pins; the payloads are stored and served only under the hashes the node runs (`1I4C`/`jrfV`), on both APIs and both payload routes; the pinned hashes answer 404 `{"key":"<pin>","reason":"key not found"}`.
  - evm-development Pact: the node cannot run them at all (section 13, defect R1).
  - evm-development Minimal: confirmed. Genesis headers commit to the pins computed with version code 0x0a; the provider stores each genesis payload under its 0x0b hash (chain 25 `vRp1MoYsk84VgFC9sCx0LfvcMYO5UfP_cUC5MrpAqwQ`) and serves it there; the pinned hash answers 404 (`fixtures/evm-development/payloads.json`, `minimal-genesis.json`).
- The Pact provider's `EncodedPayloadData` bytes inside a published cut (the `payloads` map of a `PUT cut` from a mining reference node).
  - Not recorded: a capturing peer could not complete chainweb-node's TLS handshake. The encoding stays from code reading (CutHashes.hs:253) until a kadena-rs node receives one in M4's live check.
- Whether `/pact/*` is served with the sandbox config (it configures Pact on 0-19).
  - Confirmed for what can run: on development every chain serves `/pact/api/v1/*`; on evm-development with no Pact provider configured, `/pact/*` is a 404 with no body on every chain (`fixtures/evm-development/service.json`). The sandbox config itself cannot run (R1).
- reth's head after an FCU to an ancestor without attributes, and the effect on `eth_getBlockByNumber("latest")`.
  - Confirmed: kadena-reth answers `VALID` with `latestValidHash` the ancestor and `payloadId` null, and `latest` stays at the old head (block 2 after a forkchoice update to block 1; `fixtures/evm-development/reth-rewind.json`). The blocks were built through the Engine API by the recorder, since the provider builds none (R2).

### 8.3 The harness

Built from what kadena-rs already has (G-kadena-rs.md section 2): `record_blocks` and the `Recorded` source, `kda-chainweb-fixtures`, the recorded-REST tests, `shadow`, and the manual Haskell interop runs (commits 98d46b5, e130cc7). Nothing runs live in `just ready`. Add one opt-in `just` recipe that brings the pinned stack up and runs the live comparisons, plus recorded fixtures that `just ready` replays.

Recorded fixtures, re-recorded from the pinned reference whenever the pin moves:

- `evm-development-headers.json`: every chain's headers from genesis to height N, through `header/branch`. It covers Pact, EVM and Minimal chains, and HashedAdjacentRecord active from genesis.
- `evm-development-header-updates.txt`: a `header/updates` capture. Its `powHash` is Blake2s of `encodeAsMiningWork`, so it is the oracle for the 286-byte work encoding on 98 chains of degree 4.
- `evm-development-payloads/`: for each block, the octet-stream and JSON answers of `height/<h>/payload/<hash>` and one `payload/batch` per chain kind.
- `evm-development-service.json`: `/info`, `/cut`, `GET /config`, the SPV event route (success and each error), `/send`/`/local`/`/poll` on a Pact chain, and the removed routes' 404s. The same shape as `development-service`.
- `evm-development-eth.json`: for EVM chains, `eth_getBlockByNumber(full)` for every block, receipts, `eth_getProof` samples, and `eth_getBlockByNumber("safe"/"finalized")` at a few heights.
- `recap-development` across height 40 (once 8.2 says whether the reference can reach it): headers with real PoW across the HashedAdjacentRecord activation.
- `blockhistory2-snapshot/`: the 3.2.1 `development-snapshot` SQLite files after migration by the reference (`pact-replay` from the CI artifact, over a 3.2.1 RocksDB copy), and the same after #55's migration (`ctxData`).

Offline checks against those fixtures (part of `just ready`):

- Headers: decode, hash, validate chain by chain; the payload hash in each header equals our Minimal or EVM payload hash recomputed from the recorded payload bytes.
- Work: for every recorded header, `mining_work(header)` hashed with Blake2s equals the recorded `powHash`. Byte layout tests from 3.2 (offsets, `f0 f0`, triple hash) and the SHA-512/256 test vector.
- Minimal: every payload re-encodes to the recorded bytes, and its `minerReward` equals our GStu `block_reward(h, 98)`. That gives 98-chain reward parity with no 3.2.1 reference.
- EVM: every recorded header rebuilt from `eth_getBlockByNumber` JSON hashes (keccak) to its `hash` and Merkle-roots to the Chainweb payload hash. The withdrawal equals our derivation from the Chainweb context. The timestamp equals the rule.
- REST: kadena-rs's backends answer every recorded request with the recorded status, content type and body, byte for byte (the existing `kda-chainweb-rest/tests/recorded.rs` pattern).
- Snapshot: importing the migrated BlockHistory2 databases at the final height gives the same rows, keys and modules as importing the 3.2.1 originals at that height. The next blocks run with equal outputs hashes.

Live checks (opt-in recipe, the pinned stack plus kadena-rs nodes):

1. kadena-rs follows the reference. A kadena-rs node with `--known-peer-info` pointing at the reference syncs evm-development over P2P: cuts, headers, Minimal payloads, Pact payloads (old and new routes) and EVM payloads.
   - It runs once with external engines (one kadena-reth container per EVM chain, JWT) and once embedded.
   - Every block must be accepted and the cut must equal the reference's.
   - `shadow` is extended per provider kind. It compares header hashes on every chain, Pact outputs, `/poll` and `/local` on Pact chains, payload bytes on Minimal chains, and full EVM blocks (`eth_getBlockByNumber` on both reths) on EVM chains. It reads the kind from `/info nodePayloadProviders`.
2. The reference follows kadena-rs. The reference is started with kadena-rs as its only peer, and kadena-rs mines (constant-delay CPU worker against kadena-rs's `/mining/work`; `--disable-pow` on evm-development). The reference must accept every block on all 98 chains, including EVM blocks built by the embedded reth. EVM payloads reach the reference's reth by `newPayloadV4` from the RLP kadena-rs serves.
3. Mixed mining. Both nodes mine. Equal cuts after N rounds, no refused blocks in either log, and both reths at the same head hash.
4. The same inputs to both engines. For a fixed set of EVM transactions (transfers, a contract deployment, a CREATE2 deployment, a call to `0x420`, a `CrosschainInitialized` emitter, a redeem through the X-chan contract), submitted to both nodes' EVM RPC before the same parent, the blocks each side builds with an empty versus a full mempool are compared field by field. Build-side comparisons need the same mempool content, so `eth_sendRawTransaction` goes to both first. Validation-side comparisons (one side's block replayed into the other) need nothing else.
5. SPV event route: for each emitted `CrosschainInitialized`, kadena-rs's and the reference's route bodies are equal byte for byte, including error cases (bad height, index, event type, a Pact source chain giving 500).
6. Embedded against external: the same kadena-rs node run twice over a recorded cut sequence, once per engine. Equal reth heads, equal `eth_*` answers for the fixed request set, equal safe and finalized hashes.
7. Simulator against kadena-reth (with M9): the simulator's EVM chain fed the recorded EVM payloads produces the same state roots and receipts roots. Blocks it builds for the fixed transaction set replay valid on kadena-reth via `newPayloadV4`.

Snapshot migration on a real 3.2.1 database:

- Development: the existing `development-snapshot` sqlite files plus a RocksDB from a 3.2.1 development node at the same cut.
- Mainnet:
  - Take a 3.2.1 mainnet backup (already documented in kr:docs/plans/chainweb.md "From a running reference node to a shadow").
  - Copy it. Let the Revolution image start on the copy with every chain Pact-configured, or run `pact-replay` from the artifact, so the migration runs.
  - Then import the migrated SQLite into kadena-rs at ConsensusState `final` and replay from the reference's service API with `shadow`. On mainnet the Revolution's Pact provider runs the same blocks as 3.2.1, so outputs must match the 3.2.1-imported run.
  - Size: chain 0 alone is 469 GB of SQLite in the 2026-08-09 community snapshot.
- Order: development first, mainnet once development passes.
- This also tests that our importer handles an unfinished migration (BlockHistory and BlockHistory2 together). Interrupt the reference mid-migration to produce one.

Determinism notes:

- `--disable-pow` versions accept any nonce, and work creation time is the node clock. Compare after the fact per block, never in lockstep.
- Random chain choice in `/mining/work` means a node's chains advance in a different order run to run. Compare cuts at equal heights, not at equal times.
- EVM payloads improve every second while the mempool fills, so which revision a miner gets is timing. For build-side comparisons submit transactions before the parent and use a fixed mining delay.

## 9. Phasing

Sizes: S up to a day, M a few days, L a week or more, XL several weeks. Each milestone is verifiable against the pinned branch on its own.

- M0, reference stack and fixtures (M):
  - Steps: pull and pin the images; bring up the sandbox; confirm 8.2; record the fixtures of 8.3; write `docs/plans/revolution.md` in kadena-rs (pins, quirks, decisions).
  - Risk: the 98-chain stack under Rosetta may be too slow to record comfortably. Fallback: record from a native arm64 build (35-50 minutes once).
- M1, consensus primitives (S-M):
  - Steps: HashedAdjacentRecord in the fork table (`Never` on real networks); `mining_work` and the adjacents hash; solved-work handling per layout; GStu `MinerReward`; Merkle tags 0x35 and 0x40-0x55; d3k4..d5k4 with a degree-generic `known`; Haskell HashMap order at 98 chains.
  - Verified by the work, powHash and reward checks over the evm-development fixtures, and by every existing mainnet, testnet04 and recap header test passing unchanged.
  - Risk: low.
- M2, versions and Minimal payloads (M):
  - Steps: evm-development and evm-testnet definitions with their pinned genesis (stale pins verbatim); Minimal payload type; genesis headers for all 98 chains.
  - Verified: every recorded genesis header hash equal; every Minimal payload round-trips.
  - Risk: the stale pins (3.9) need M0's answers on how the reference serves genesis payloads.
- M3, the provider seam in the node (L):
  - Steps: `kda-chainweb-provider`; the Pact provider over the existing worker; ForkInfo construction and safe/final arithmetic in the cut loop; cuts made current only after providers sync.
  - Verified: no observable change. Every node, service, p2p and mining test passes, and a `shadow` run against 3.2.1 mainnet stays clean.
  - Risk: the conflict surface with in-flight worktrees (parity, networks, post-quantum touch `worker.rs`, `node.rs`, `version.rs`, `routes.rs`). Land after them.
- M4, Minimal provider and the new payload routes (M):
  - Steps: Minimal in the node; new P2P and service payload routes for every kind; `chain/<c>/peer`; `/info nodePayloadProviders`; provider-tagged payloads in store, sync and cut `payloads`; Minimal chains in the simulator.
  - Verified: live check 1 on Minimal and Pact chains, with EVM chains disabled in kadena-rs's config, as upstream allows; the REST fixtures.
- M5, BlockHistory2 import (S):
  - Verified: the snapshot fixtures of 8.3, development first; mainnet migration as a follow-up run.
- M6, EVM provider with external engines (L):
  - Steps: `kda-chainweb-evm` (types, payload hash, attributes, genesis port, provider state machine, Engine API client with JWT, SPV event route).
  - Verified: live checks 1 to 5 with kadena-reth containers.
  - Risks: reth's rewind semantics; header-only payloads relying on devp2p (needs reth peers configured exactly as the sandbox does); upstream's unchecked context (D4).
- M7, embedded reth (L):
  - Steps: `kda-chainweb-reth` (NodeBuilder launch, `EngineApi` in process, the Kadena EVM factory, the payload job generator, five chains per process, per-chain resource caps, devp2p config); the `evm` feature; `deny.toml` skips.
  - Verified: live check 6 (embedded equals external), then checks 1 to 5 again embedded.
  - Risks: reth's process-global state (metrics, rayon, executor); memory with five chains; build time and binary size.
- M8, mining on evm-* versions (M):
  - Steps: `/mining/work` without the miner body on evm-* versions; miner identity from provider config; EVM payload production through attributes.
  - Verified: live checks 2 and 3 (the reference follows kadena-rs; mixed mining).
- M9, EVM chains in the simulator and `pact devnet` (L-XL):
  - Steps: reth no_std executor in `kda-pact-network` behind `evm`; the eth RPC subset; playground wiring (viem against the wasm network).
  - Verified: live check 7, plus wasm size budget checks.
  - Risk: wasm toolchain cfgs (`getrandom` `wasm_js`, `critical-section`), and the RPC subset's breadth.
- M10, replacing changes (M-L), held for D1:
  - Steps: config schema (#52 if merged); route removals; `/send` `/local` `/poll` `/listen` changes; mining API texts; header stream fields; mempool P2P as the release has it; fork name casing; development genesis as the release fixes it; recap-development table; compaction per #57 once it stops being WIP; incremental pruning and `pruning.command`.
  - Verified: re-record `development-service` and `development-snapshot` from the release, and rerun every recorded test.
  - Risk: the branch's API is visibly unfinished (stubbed mempool P2P, fake SPV proofs, Pact SPV creation disabled). Expect churn before release.
- M11, mainnet migration rehearsal (M): 8.3's mainnet run, after M5 and M3.

Order: M0, M1, M2, M5 (independent and cheap), then M3 → M4 → M6 → M7 → M8, with M9 after M6, M10 at upstream release, and M11 after M3 and M5.

## 10. Keeping up while upstream changes

- Stable, unchanged for 12 months or more and safe to implement now:
  - Minimal payload format (Minimal/Payload.hs, last change 2025-10-05).
  - P2P payload route shapes (P2P/RestAPI.hs, 2025-10-05).
  - EVM header Merkle layout and tags (2025-04-29 Pectra tags).
  - HashedAdjacentRecord encoding (2025-05-02).
  - GStu rewards (2025-06-26).
  - evm-* version definitions (2025-10-12).
  - Graphs (2025-04-21).
  - Withdrawal reward and attributes (2025-06).
- Churning, so implement against the pin and expect rework:
  - The sync driver (ForkInfo.hs 2026-11-07, WebBlockHeaderStore.hs and CutDB.hs 2026-10-19).
  - The Pact adapter and #55's seam types (`Parent ForkNumber`, `NewBlockCtx.parentForkNumber`).
  - BlockHistory2's `ctxData`, compaction (#57 WIP), config (#52).
  - Mining API texts, mempool P2P (stubbed), and SPV proofs (placeholder).
- Pinning: `docs/plans/revolution.md` in kadena-rs records the SHAs of section 0 and the image digests. Fixtures record the SHA and digest they came from (as `kda-chainweb-fixtures/README.md` does for 3.2.1).
- Re-sync procedure, weekly or when PRs move:
  1. `git -C ~/Workspace/kadena-refs/chainweb-node fetch`; compare `origin/evm/main` and the satellite heads with the pins.
  2. `git diff <pin>..origin/evm/main --stat -- src/Chainweb/BlockHeader src/Chainweb/BlockHash.hs src/Chainweb/MerkleUniverse.hs src/Chainweb/MinerReward.hs src/Chainweb/Version src/Chainweb/PayloadProvider src/Chainweb/Cut/Create.hs src/Chainweb/Miner src/Chainweb/RestAPI* src/Chainweb/SPV* src/Chainweb/Pact/Backend cwtools/evm-genesis`. Any change to a stable path is a consensus or format change: read it, re-record the affected fixture, update the pin.
  3. `gh pr view 49 52 55 57 -R kda-community/chainweb-node --comments` for reviews and merges. A merge of #49 into master, or a release tag, triggers D1 and M10.
  4. Check `ghcr.io/kda-community/chainweb-node` for a new `evm-main` digest and a release tag; check kadena-reth for commits beyond efd0465.
- What triggers re-pinning at once: a change to `encodeAsMiningWork`, `adjacentsHash`, MerkleUniverse values, Minimal `encodePayload`, EVM `Header` Merkle entries, `blockMinerReward`, `mkPayloadAttributes`, any `_genesisBlockPayload`, or the fork list.

## 11. Decisions

Recorded 2026-12-05. The options and reasoning behind each are in the
research notes; what was decided:

- D1. Build M0 to M5 now, on main. mainnet01, testnet04, testnet06,
  development and recap-development stay byte-identical to 3.2.1; the
  additive pieces are inert on them. Every replacing change (M10) waits
  for an upstream Revolution release.
- D2. development keeps 3.2.1's genesis and fork table. evm-development
  and evm-testnet reproduce upstream's genesis pins verbatim, stale ones
  included, because a peer's genesis headers commit to them.
- D3. Upstream defects are documented here (section 8.2 lists how each is
  confirmed in M0), not filed. Issues and follow-up with upstream wait
  until the user asks for them.
- D4. kadena-rs implements the fixed behaviour for the defects it finds,
  in the user's words: "document them and implement our fixed ones".
  Where a fix makes kadena-rs refuse something the Haskell node accepts
  (the EVM provider's missing reward, timestamp and beacon-root checks),
  the fix is consensus-relevant: it lands with the EVM provider (M6),
  documented in docs/architecture.md as a deliberate difference, and is
  raised with the user before it ships on any network a Haskell node
  also runs. Data peers commit to (genesis pins) is reproduced, not
  fixed.
- D5. reth embedded in the node by default; the external Engine API is a
  supported mode with upstream's config keys. One provider state machine
  serves both, and they are differential-tested against each other.
- D6. kadena-rs writes its own EVM node on stock reth, kept current with
  reth releases rather than pinned at kadena-reth's 1.8.1, and optimised
  beyond it, in the user's words: "implement our own and have it up to
  date with reth and well optimized better than the old one". No
  kadena-reth code is copied (it has no licence). Observable parity with
  kadena-reth efd0465 is established by the differential harness at
  each reth upgrade.
- D7. EVM chains run in the simulator and the browser playground too,
  through reth's no_std executor behind `kda-pact-network`'s `evm`
  feature, in its own wasm package outside the runtime's budget. This
  amends the Decision in `chainweb.md` that kept EVM out of the
  simulator.
- D8. The pair and singleton versions are not registered.
- D9. `block_reward` moves to GStu in M1. Its one 3.2.1 difference (height
  125,538,056) is pinned by a test and listed in docs/architecture.md.
- D10. An `evm` feature, off for every library crate, on for the released
  node binary once M7 passes.
- D11. The live harness is one opt-in `just` recipe; its recorded
  fixtures are replayed by `just ready`.
- D12. Confirmed 2026-12-11: EVM payload validation stays Strict by
  default on every `evm-*` network, evm-testnet included; `compat` stays
  the explicit opt-in.

## 12. Corrections to the 2026-12-05 survey

- The beacon does not fetch payloads; each provider does, with the cut's origin as a hint (2.3).
- Payload routes carry the `/chainweb/0.0/<v>/chain/<c>/` prefix. The batch body is JSON only, capped at 20 items, and silently truncated.
- Pact chains serve both payload APIs, and the batch routes probably collide (inferred).
- Minimal payload: every field is little-endian, and the account carries a u16 length. The version code is never validated, and the reward uses Haskell `round` (half-even).
- EVM: 22 tags but 21 header leaves (0x54 tags receipts). `parentBeaconBlockRoot` is the raw Chainweb parent hash. The withdrawal index is the new block's height. Validator index is 0. The reward is never validated on receipt. There is no `exchangeCapabilities`, but there are four `eth_*` calls.
- HashedAdjacentRecord is active at genesis on development, not only on evm-*. The adjacents hash has no domain prefix. `/mining/solved` decodes fixed offsets, which looks broken where the fork is off.
- d3k4..d5k4 already existed in 3.2.1; only the export is new.
- The development genesis pins are the pre-Pact-5 hashes (8f4972b7). `1I4C` comes from ad80af7c. The same stale pins are in evm-testnet, evm-development and the pair version. The evm-development Minimal pins are stale too.
- Storage:
  - There is a new `ConsensusState` table and a `UNIQUE (hash)` on BlockHistory2.
  - #55's `ctxData` is NOT NULL, 12 bytes, and breaks Pact 4 commits.
  - Five new RocksDB namespaces; nothing is removed.
  - Payload pruning was removed, not made incremental.
  - #57 marks the tip final over state at F, and skips EVM and Minimal chains.
- API:
  - `/mining/solved` and `/mining/updates` also changed. 404/400/503 are gone, and every decodable submission returns 204.
  - `/local` parse errors went from 200-with-error-result to 400 JSON, not from text.
  - `/poll` gains `blockPayloadHash` and loses `blockTime` and `prevBlockHash`.
  - The `CutHashes` `payloads` values became base64url strings.
  - Mempool P2P routes are gone.
  - `pactQueueSize`, `moduleCacheLimit` and `onlySyncPact` were dropped, not moved. `syncPactChains` became `syncChains`, which is never read.
- #52 adds a `minimal` type, drops `default`, defaults to empty, and replaces entries rather than merging them. `*` beats `0-19`. Its "new" keys (`initialBlockHeightLimit`, `readOnlyReplay`, `reorgLimit`, `payloadBatchLimit`) already exist at bad4d1ae.
- #53 also byte-reverses `powHash` in `/header/updates`.

## 13. Status

### 13.1 Milestones

- M0, reference stack and fixtures: done (2026-12-06).
  - `kda-chainweb-fixtures/revolution/` runs the pinned images (`compose.yaml` for evm-development; single containers for development, mainnet01 and recap-development) and records them with `record.py`; `just revolution-record` re-records, `just revolution-live` records into a scratch directory and replays the tests against it. Provenance in `kda-chainweb-fixtures/README.md`.
  - Recorded: `evm-development/` (173 headers on 98 chains of which 75 mined, their 75 work bodies and update stream events, every payload on both APIs in both encodings, batches, Minimal genesis, service and P2P answers, EVM genesis blocks, the reth rewind), `development/` (branch development network, 107 mined blocks on 20 chains to heights 4-6, hashed work on degree 3), `revolution-defects/defects.json`, and `development-3.2.1/` from the 3.2.1 devnet at 127.0.0.1:18490.
  - What the reference cannot give: Pact or EVM blocks on evm-development (R1, R2), a cut published with payloads (8.2), recap-development across height 40 (it does not start, 8.2).

- M1, consensus primitives: done (2026-12-06).
  - `Fork::HashedAdjacentRecord` after `Chainweb228Pact`, `Never` on mainnet01, testnet04, testnet06, recap-development and development (D2: development keeps 3.2.1's table, so its work and `powHash` stay the header bytes).
  - `Work::of(header, version)` is the one work encoding (`encodeAsMiningWork`), `BlockHeader::pow_hash(version)` hashes it, and validation, the node's mining API, the update streams and the indexer all go through it. Solved work in the hashed layout is put back on the issued header (`Work::solve`); legacy work is decoded as before, so 3.2.1 networks answer `/mining/solved` byte for byte as they did.
  - Merkle tags `0x35` and `0x40`-`0x55`; d3k4, d4k3, d4k4, d5k3, d5k4 from digraph 0.3.2 (`known` is degree-generic); `MinerReward` in GStu with `block_reward` on top (D9: the 125,538,056 difference is pinned by `rewards_in_gstu_differ_from_3_2_1_at_one_height` and listed in docs/architecture.md).
  - Verified: every `powHash` of the branch's development update stream and every work body it issued equal ours (107 blocks, `tests/revolution.rs`); the 3.2.1 devnet's genesis headers, 40 streamed `powHash`es and every recorded header whose parents were recorded (validated) are unchanged; the existing header, conformance, recorded-REST and node suites pass unchanged except the development fork-table test, which now pins `hashedAdjacentRecord` at `Never` (D2), and the 3-chain reward pin, which D9 moves to GStu.
  - The 98-chain `HashMap` order moved to M2: the branch hashes chain ids differently (R3).

- M2, versions and Minimal payloads: done (2026-12-06).
  - `ChainwebVersion::evm_development()` (0x0b) and `evm_testnet()` (0x0a), registered by name and code and in `Versions::known`; `payload_providers: OnChains<ProviderKind>` (`Pact`, `Evm { chain_id }`, `Minimal`) replaces the unused `Cheats::disable_pact`. Not the pair or singleton (D8).
  - Genesis pins verbatim (D2) in `kda-chainweb-genesis` (`genesis/EvmDevelopmentPins.txt`, `EvmTestnetPins.txt`, copied by `extract.py` from bad4d1ae), read through `genesis_payload_hash`.
  - `MinimalPayload` in `kda-chainweb-payload`: binary codec, tagged single-leaf hash, JSON, genesis payload.
  - The chain order of R3 per network (`hash_map::chain_order_on`): `/info`, cut JSON and ids, object-encoded headers and update-stream merging follow it.
  - Verified (`tests/revolution.rs`): all 98 recorded genesis headers equal ours; every recorded evm-development block validates, its 286-byte work is the work the reference issued and its `powHash` the stream's (degree 4, where the header bytes are 322); every Minimal payload the reference served (both APIs, JSON and binary) re-encodes byte for byte, hashes to its header's payload hash and pays `miner_reward(h, 98)`; the stored Minimal genesis payloads are ours under version code 0x0b, and both versions' Minimal pins are our 0x0a genesis hashes (correct for evm-testnet, stale for evm-development, 73 chains each); `/info`'s chain list, the cut's JSON and id, and the object-encoded headers equal the reference's byte for byte.

- M5, BlockHistory2 import: done (2026-12-06).
  - `kda-chainweb-store` reads whichever block history a database keeps: 3.2.1's `BlockHistory` (also beside an unfinished migration's new tables), or `BlockHistory2` with `ConsensusState`; the new tables are not user tables. A migrated database's payload hash, and #55's `ctxData` (parent fork number u32 LE, parent creation time i64 LE, confirmed on the recorded databases), are checked against the fetched headers. `consensus_final` reads the `final` row; `kda-chainweb-node run --snapshot` without `--at` starts at the lowest final block of the databases.
  - Verified (`kda-chainweb-store/tests/blockhistory2.rs`, fixture `blockhistory2-snapshot/`): 3.2.1 development databases of chains 0 and 1, and the same after evm/main's and #55's migrations (each run by the reference image on a copy of the 3.2.1 node's directory), import at height 8 with equal ending transaction ids, tables, rows, keys and modules, and the blocks after it run with equal outputs to equal heads; altered payload hashes and contexts are refused; a final block of genesis on these short chains (the branch counts four windows back); the existing 3.2.1 snapshot suites pass unchanged.
  - Not handled: #57-compacted databases (WIP upstream; their `final` row marks the tip while Pact state sits at F, 4.3), and the mainnet migration rehearsal (M11).

- M3, the provider seam: done (2026-12-06).
  - `kda-chainweb-provider` (no I/O): the seam types (`SyncState`, `ConsensusState`, `EvaluationCtx`, `ConsensusPayload`, `NewBlockCtx`, `ForkInfo`, `NewPayload`), the `PayloadProvider` trait, safe and final heights (4 windows, 6 x (diameter + 1), from the block's height, never below genesis), and the Minimal provider over a `MinimalStore`, with Chainweb's checks in its order. Verified (`tests/minimal.rs`): every Minimal block the reference mined is accepted with its payload sent along or kept, the payload the provider makes for each block's parent is byte for byte the one the reference made, and each check refuses a block that fails it.
  - The Pact provider is the chain's worker thread (`kda-chainweb-node`, `worker`): `sync_to` runs a fork's trace on the branch's head or, when the fork leaves the branch lower, rewinds to it and runs the trace atomically; a base it does not hold is a no-op that answers its own state; the reorg limit is still enforced (6.4). Blocks to mine are still built by the mining coordinator for the miner it asks for (D1), so it offers no payload.
  - The cut loop builds each chain's `ForkInfo` from the store (`fork::fork_info`): the blocks above the last one the branch and the cut's header share, each with its parent's context and the block's reward in GStu, the target's safe and final blocks, and a `NewBlockCtx` on the target, as the branch's merged-cut sync asks.
  - `Node::cut` is the node's cut: it moves only after every chain of a cut has synced, and the service and P2P APIs, the published cut and the mining coordinator read it. Before, they read the branches' heads as each block joined them, so a reader could see a cut part way through a sync on some chains (`the_cut_moves_only_once_every_chain_has_synced` saw 31 such cuts in one sync before the change).
  - Verified: every node, service, P2P, mining, robustness, store, REST and fixture test passes unchanged; `fork.rs`'s tests pin the trace, base, safe and final blocks of a fork and of a rewind; a release node shadowing the chainweb-node 3.2.1 development devnet at 127.0.0.1:18490 from genesis compared 6,020 blocks to height 300 (headers, outputs, `/poll`, `/local`) with no divergence.
  - Found on the way, a 3.2.1 parity bug older than the seam: a chain started from its genesis block left the genesis transactions out of the transaction index, so `/poll` answered `{}` for them where chainweb-node answers their results (the shadow's first round diverged on every chain, with main's binary too). Fixed in `Store::init_genesis`; `--compact-transaction-index` now drops them below the TTL window as it drops any block's.
  - Not done: a header is still stored before its provider accepted its payload, so `GET header/<hash>` can answer a header ahead of the node's cut or one Pact refused, where chainweb-node (3.2.1 and the branch) validates a header's payload before storing it. The target `ConsensusState` is not persisted, since nothing reads it yet.
- M4, the Minimal provider in the node and the new payload routes: done for Minimal and disabled chains (2026-12-06); EVM chains follow M6.
  - Providers per chain (`kda-chainweb-node`, `provider`): every chain of a 3.2.1 network is Pact's. On evm-development and evm-testnet the node runs what chainweb-node runs with no `payloadProviders` configuration: Minimal on the version's Minimal chains, and no provider on the Pact and EVM chains, whose headers it follows without payloads (upstream's `DisabledPayloadProvider`). The `payloadProviders` configuration subtree is not read yet, so Pact cannot be turned on there (the branch cannot run it either, R1).
  - Store: a branch entry is history, Pact state, or synced (a block a provider other than Pact accepted, or one of a chain with no provider); `start_synced` and `replace_synced` move such branches; Minimal payloads are kept by hash in `provider_payloads`, tagged by provider. A Minimal chain starts at its genesis header, which commits to the version's pin, with its genesis payload kept under its own hash, as the branch keeps it.
  - Node: each Minimal block is accepted on its own by the provider (`MinimalProvider::accept`, Chainweb validating a header's payload before the merged-cut sync), the branch moves over the blocks accepted, and a refused one is refused as a Pact block is; with the merged cut's `NewBlockCtx` the provider makes the payload to mine (`offer`), which mining reads in M8.
  - Follower and client: genesis headers from `genesis_payload_hash`, so the pins; Minimal payloads fetched with the branch's batch body (`[{"height","hash"}]`, 20 a page) or by height and hash; a pushed cut's `payloads` read as the branch writes them (base64url provider bytes) beside 3.2.1's objects.
  - REST, on the evm-* networks only (D1): `height/<h>/payload/<hash>` and the new `payload/batch` on both APIs, JSON or binary, a payload found only under its own height; the legacy body refused with aeson's text; `chain/<c>/peer` on the P2P API for chains with a provider; `/info` `nodePayloadProviders`; the SPV event route's answers for chains with no provider (404 `disabled payload provider on chain`) and Pact or Minimal ones (500); 404 for the routes the branch removed, mempool P2P, `GET /config` (mounted nowhere on the branch), and `/pact` on chains Pact does not run.
  - Verified against the reference: `tests/revolution.rs` (node) follows an in-process peer serving the recorded evm-development headers and Minimal payloads to the recorded cut, then its service and P2P APIs answer 726 recorded requests byte for byte (status, content type, body); the 32 answers of the reference's EVM provider are skipped. Live (`record.py evm-development --keep` into a scratch directory): a release node following the running reference over its service API, and another over its P2P API with TLS and the reference's peer id, reached the reference's cut (0 to 2) byte for byte within seconds, accepted all 75 Minimal blocks, and answered the fresh recording's 726 requests byte for byte on both APIs; the replay tests pass against the fresh recording too (`KDA_CHAINWEB_FIXTURES`). 3.2.1 is unchanged: every recorded REST and node suite passes, and a release node shadowing the 3.2.1 devnet compared 8,020 blocks to height 400 with no divergence.
  - Not done: Pact's new payload routes on evm-* Pact chains (no Pact chain runs there); the `payloadProviders` configuration; Minimal chains in the simulator; the reference following kadena-rs, which the plan puts in M8 with mining. A header is still stored before its provider accepted it (M3).

- M6, EVM provider over external Engine API: done (2026-12-06).
  - `kda-pact-crypto` adds RFC 2104 `hmac_sha256` (RFC 4231 vectors) for HS256 JWT minting.
  - `kda-chainweb-evm` (wasm-capable core; `engine-client` host feature): 21-field Prague `EvmHeader`, RLP header/payload/batch codecs (`[0, hdr]` / `[1, hdr, data]`), 21-leaf Chainweb SHA-512/256 Merkle `payload_hash` (tags `0x40..0x53`, `0x55`), exact chainweb-node JSON key order, payload attribute derivation (timestamp rule, raw Chainweb parent hash as `parentBeaconBlockRoot`, GStu reward withdrawal), `cwtools/evm-genesis` chain-spec port (`evm-development` and `evm-testnet`), `0x420` SHA-512/256 precompile gas formula, `CrosschainInitialized` SPV log decoding and `FakeEventProof` formatting (exact key order and 404/422 error texts), `ExecutionEngine` trait + `HttpEngineClient` (HS256 JWT per request, upstream timeouts), and `EvmProvider` state machine with Decision D4 `ValidationPolicy::{Strict, UpstreamCompat}` (documented in `docs/architecture.md`).
  - `kda-chainweb-store`, `kda-chainweb-sync`, and `kda-chainweb-rest` handle EVM payloads and candidates as opaque bytes without depending on `alloy` or `reth`, keeping Pact-only and wasm builds isolated (D10).
  - `kda-chainweb-node` wires `ChainProvider::Evm`, `chainweb.payloadProviders` YAML parsing/merging/masking (`null` disables EVM too), CLI flags (`--evm-engine`, `--evm-jwt-secret`, `--evm-miner-address`, `--evm-validation`), candidate payload fetching in `Follower`, and EVM payload/batch/SPV serving.
  - Verified: `kda-chainweb-evm` tests pass against all recorded `evm-development` fixtures (`eth.json`, `payloads.json`, `batches.json`, `reth-rewind.json`, `service.json`, `chain-specs/chain-spec-2{0..4}.json`) and `wasm32-unknown-unknown` builds cleanly; `kda-chainweb-node/tests/revolution.rs` now replays all 758/758 recorded answers (0 skipped, Minimal + EVM) byte for byte, plus 770/770 against a fresh `record.py` recording; live `kda-chainweb-evm/tests/live.rs` passed full FCU/getPayloadV4/newPayloadV4/Strict D4/reward/EIP-4788/chain-id/`0x420`/SPV against `kadena-reth:sha-efd0465`; live release `kda-chainweb-node` following `rev-node` + 5 live `kadena-reth` containers reached the exact 98-chain cut and matched `/info`, `/cut`, and all 50 live EVM service + P2P payload/batch/SPV responses byte for byte; 3.2.1 devnet shadowed 220 blocks with zero divergence.

- M7, embedded stock `reth` engine: done (2026-12-06).
  - `kda-chainweb-reth` (host only, zero `kadena-reth` code copied per D6) built on stock `paradigmxyz/reth v2.11.0`: `KadenaEvmFactory` over `evm2::Precompiles::base(spec)` + `0x420` SHA-512/256 precompile via `kda_pact_crypto::sha512_256` (preserving Osaka+ precompiles), `KadenaPayloadServiceBuilder` wrapping `BasicPayloadJob` with empty `extra_data`, 30M gas limit, 1 s rebuild cadence, persistent `KeepPayloadJobAlive::Yes` and bounded 16-job FIFO eviction, `CapturingEngineApiBuilder` driving reth's own `EngineApi` in-process with `--disable-auth-server` and `ipcdisable: true`, shared `EmbeddedRethRuntime` across all chains with capped MDBX (64 GiB) and cross-block cache (256 MiB), and `NetworkMode::{Noop, DevP2p}`. `kda-chainweb-store` aligned to `rocksdb 0.24` to link one `librocksdb-sys`; `deny.toml` updated with reasoned skips.
  - `kda-chainweb-node` enables `evm` by default (`default = ["evm"]`, opt-out via `--no-default-features`) and configures EVM chains at runtime (`--enable-evm`, `--disable-evm`, `--evm-engine`, YAML `payloadProviders`) while Pact-only and wasm crates never depend on `kda-chainweb-node` or `kda-chainweb-reth` (D10). When `evm` is compiled in, EVM chains omitting `engineUri` launch embedded `reth` under `<db>/evm/chain-<c>` (D5), while explicit `engineUri` keeps external mode.
  - Caught and pinned during live verification: `reth v2.11.0`'s `eth_getLogs` errors on block numbers past head where `kadena-reth` (1.8.1) returns `[]`; `RethEthBridge::logs` checks block existence first and returns `[]` so SPV future-height 404 responses stay byte-identical.
  - Verified: `kda-chainweb-reth/tests/embedded.rs` launches 5 `evm-development` chains (20..24) and 5 `evm-testnet` chains (20..24) in parallel on shared runtimes, matching every genesis hash and pinned Chainweb payload hash, persistent keep-alive across repeated `getPayloadV4`, D4 strict sync, HTTP JSON-RPC (`0x420`, EIP-4788, chain-id, reward balance), SPV 404, and rewind FCU; live `kda-chainweb-reth/tests/differential.rs` compared `EmbeddedReth` side by side against `kadena-reth:sha-efd0465` across genesis, empty block 1, and block 2 with real signed EIP-1559 transactions (ETH transfer + contract deploy calling `0x420`, writing slot 0, and emitting `CrosschainInitialized`), matching all 21 header fields, state/receipts roots, block/payload hashes, RLP bytes, cross-validation via `newPayloadV4`, byte-identical SPV `FakeEventProof` JSON, `eth_*` RPC (`eth_getProof` included), and rewind FCU; live `kda-chainweb-node --features evm` running 5 embedded `reth v2.11.0` engines followed `rev-node` to the exact 98-chain cut and matched all 50 live EVM service + P2P payload/batch/SPV responses byte for byte.

- M8, mining on `evm-*` versions: done (2026-12-06).
  - `kda-chainweb-evm` (`EvmProvider`): exposes `has_miner` / `active_parent` and clears `active_payload_id` if `getPayloadV4` fails so stalled or evicted jobs restart cleanly.
  - `kda-chainweb-reth` (`LiveEngineApi`): reads live payload snapshots from `PayloadBuilderHandle::best_payload(id)` instead of `EngineApi::get_payload_v4` — stock `reth v2.11.0`'s `PayloadBuilderService::resolve` caches the first resolved payload per `PayloadId` in `cached_payload_rx` even with `KeepPayloadJobAlive::Yes`, which otherwise kept returning the initial empty block on repeated Chainweb polls.
  - `kda-chainweb-node`: `Node::offer_provider_payload` produces Minimal and EVM payloads for mining; `mining` builds 98-chain genesis headers via `genesis_payload_hash`, generalizes `Ready`/`Issued`/`publish` across Pact, Minimal and EVM (`insert_minimal_payload` / `insert_evm_candidate` -> `advance` -> `EvmProvider::sync_to`), serves bodyless `GET mining/work` with a 2 s readiness timeout (`staleMiningStateDelay`) and `200 OK` empty `POST mining/solved` (matching `bad4d1ae`'s `Post '[JSON] NoContent` on the wire) on Revolution networks while keeping 3.2.1 byte-identical, polls active EVM payload jobs every 1 s (`refresh_evm`), and allows `--enable-mining-coordination` / `--enable-node-mining` on Revolution without `--mining-public-key`.
  - `kda-chainweb-miner`: `Client::info` detects Revolution networks via `nodePayloadProviders` and sends bodyless `GET mining/work` automatically.
  - Verified: offline `kda-chainweb-node/tests/mining_revolution.rs` (both default and `--no-default-features`) mines Minimal chains via bodyless `mining/work`, `kda-chainweb-miner::Client`, and `mining/updates` SSE, plus embedded-`reth` EVM block 1 (funding miner via EIP-4895 withdrawal), 4 Minimal neighbors, dynamic 1 s txpool inclusion of signed EIP-1559 transfer + `0x420` SHA-512/256 + `CrosschainInitialized` contract deploy into EVM block 2, REST payload serving, and SPV `FakeEventProof` JSON; existing 3.2.1 `tests/mining.rs` passes unchanged. Live Check 2 (pinned `chainweb-node evm/main` `bad4d1ae` + 5 `kadena-reth:sha-efd0465` containers following `kda-chainweb-node` mining 5 embedded `reth v2.11.0` EVM chains + Minimal neighbors to EVM chain 20 height 2): exact 98-chain cut convergence, all 5 `kadena-reth` containers accepted embedded-`reth` blocks with byte-identical EVM block hash, state root, and miner balance. Live Check 3 (mixed mining with both `rev-node` and `kda-chainweb-node` mining while peered): exact 98-chain cut convergence (chains 20 & 21 at height 2, `rev-node`'s 5 Minimal blocks synced, 0 refused blocks on either side).

- M9, EVM and Minimal chains in the simulator, `pact devnet`, and browser playground: done (2026-12-06).
  - `kda-chainweb-evm` (`sim` feature, pure Rust, wasm32-capable, zero C dependencies): `SimState` (`BTreeMap`-backed world state + `alloy-trie::HashBuilder` exact Ethereum MPT `state_root()`), shared `kadena_precompiles(spec)` (`Precompiles::base(spec)` + `0x420` SHA-512/256 via `kda_pact_crypto::sha512_256`), `SimEvmChain` over `evm2::block::ethereum::EthBlockExecutor` (Prague EIP-4788, EIP-2935, EIP-4895 reward withdrawals, EIP-7685 requests, EIP-2718 + pure-Rust `k256` signature recovery, `seal_block`, `replay_payload`, `call`, `estimate_gas`, SPV `FakeEventProof`), and a 19-method Ethereum JSON-RPC 2.0 dispatcher (`eth_chainId`, `net_version`, `web3_clientVersion`, `eth_blockNumber`, `eth_gasPrice`, `eth_maxPriorityFeePerGas`, `eth_getBalance`, `eth_getTransactionCount`, `eth_getCode`, `eth_getStorageAt`, `eth_call`, `eth_estimateGas`, `eth_feeHistory`, `eth_sendRawTransaction`, `eth_getTransactionByHash`, `eth_getTransactionReceipt`, `eth_getLogs`, `eth_getBlockByNumber`, `eth_getBlockByHash`).
  - `kda-pact-network`: Minimal chains work unconditionally (genesis + per-round `MinimalPayload` with `miner_reward(h, order)` + `Backend::minimal_payload`); EVM chains work behind the opt-in `evm` feature (OFF by default so Pact-only and runtime/toolchain wasm crates never link `evm2` or `alloy`): `NetworkConfig::evm_development()`, `Network::{evm_chain, evm_rpc, evm_event_proof}`, `NetworkBackend::evm_rpc`, `Backend::{provider, evm_payload, evm_payload_batch, event_proof}`, full snapshot/revert/fork/ReadView support across Pact, EVM, and Minimal chains, and automatic on-demand mining after `eth_sendRawTransaction`.
  - `kda-pact-server` + `kda-pact-cli`: pure-Rust `evm2` simulator (never `reth` or `libmdbx`) behind `kda-pact-server`'s `evm` feature; mounts CORS-enabled `POST /evm/{chain}` and `POST /chainweb/0.0/{version}/chain/{chain}/eth` plus Chainweb SPV `FakeEventProof` routes; `pact devnet start --evm` boots a 98-chain `evm-development` devnet and prints the EVM JSON-RPC endpoints and pre-funded `alloc0` account (`0x8849BAbdDcfC1327Ad199877861B577cEBd8A7b6`).
  - `kda-pact-evm-wasm` + playground: isolated lazy-loaded browser WASM crate (`EvmSimulator` + `evmNetworksJson`, 2.6 MiB raw / 774,883 B gzipped, outside the 307,200 B runtime wasm budget, checked in `just wasm-check` and guarded out of `runtime-check`/`wallets-check`) plus `playground/src/pact/evm-client.ts` EIP-1193/viem lazy loader & HTTP provider.
  - Verified: `kda-chainweb-evm/tests/sim.rs` matches all 10 Revolution genesis pins (`evm-development` and `evm-testnet` 20..24) and recorded `kadena-reth:sha-efd0465` headers (`eth.json`) field for field, replays both recorded `reth-rewind.json` blocks byte for byte, and tests all 19 JSON-RPC methods + SPV proof; `kda-pact-network/tests/revolution_evm.rs` verifies 98-chain Pact + EVM + Minimal execution, snapshots/revert/fork, and REST `NetworkBackend` in `OnDemand` mode; `kda-pact-server/tests/evm.rs` verifies HTTP JSON-RPC, CORS preflight, and SPV `FakeEventProof`; `wasm-pack test --node crates/kda-pact-evm-wasm` passes on wasm32; Live Check 7 (`live_check_7_sim_blocks_accepted_by_kadena_reth_and_rpc_parity`) pushed simulator blocks (block 1 reward withdrawal + block 2 signed EIP-1559 transfer + `0x420` + `CrosschainInitialized` deploy) to live `kadena-reth:sha-efd0465` via `engine_newPayloadV4` -> `VALID` with byte-identical `eth_*` answers; playground `typecheck`/`test`/`check`/`build` pass.

### 13.2 Defects found running the reference

Beyond the inferred ones of 8.2 and 3.9, confirmed on the pinned images:

- R1. evm-development and evm-testnet cannot run a Pact chain. Every fork is at genesis (EvmDevelopment.hs:57, EvmTestnet.hs:58), MigratePlatformShare included, and its guard `checkFork atNotGenesis` errors on `ForkAtGenesis` (Guards.hs:120-122, :337). The node exits at the Pact genesis with `fork cannot be at genesis` (`defects.json`, `evmDevelopmentWithPact`). Unfixed on #55, #57, #52. kadena-rs keeps the table verbatim (D2) and runs the migration only at a fork height, so the guard stops nothing here (docs/architecture.md); since the branch cannot run these chains at all, no network shares a Pact block on which the two could disagree.
- R2. The EVM provider cannot decode kadena-reth efd0465's `engine_getPayloadV4` answer: the payload listener fails with `DecodeException "Error in $: key \"error\" not found"` on a well-formed result (logged with the body in the node's output), restarts, and never publishes a payload, so the EVM chains never get past genesis. The decoder that fails sits behind the JSON-RPC `result`/`error` alternative, which hides it; not narrowed further (M6).
- R3. A cut's 98 chains, and `/info`'s, are listed in the order of a `HashMap` whose `ChainId` hashes as its bare `Word32` (`deriving newtype Hashable`, evm:src/Chainweb/ChainId.hs:129), not 3.2.1's generic `Hashable` (`deriving anyclass`): `0, 32, 64, 96, 1, 33, ...`. The branch writes every version's cuts this way, so the order of mainnet's cut JSON changes with it; kadena-rs follows it only on the evm-* versions until the reference switches (D1); M2 does that.
- R4. development bounded below HashedAdjacentRecord with `--fork-upper-bound` and recap-development both exit at genesis (8.2); development's fork bound is therefore unusable for testing earlier forks.
