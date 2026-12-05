# A. Consensus / payload-provider protocol, process model, minimal provider, payload P2P

Source: kda-community/chainweb-node evm/main @ bad4d1ae6289243048d5707739f2f1e4416eddf9
(worktree ~/Workspace/kadena-refs/chainweb-node-evm). All `path:line` refer to that commit unless
prefixed with a branch name. Baseline 3.2.1 = d89bb530.

Abbreviations: PP = payload provider. "Beacon" = the consensus side (CutDB, WebBlockHeaderStore,
mining coordinator).

## 0. Headline facts

- The seam is an in-process Haskell type class, not a wire protocol. `class (HasChainId p) => PayloadProvider p`
  at src/Chainweb/PayloadProvider.hs:788-870. None of the seam types (ForkInfo, EvaluationCtx,
  ConsensusState, SyncState, NewPayload, ConsensusPayload) has a FromJSON instance or a binary codec
  (grep finds no `FromJSON ForkInfo` etc.; only ToJSON for logging). The "Binary format" comments on
  EvaluationCtx (PayloadProvider.hs:283-284) and ForkInfo (PayloadProvider.hs:467-470, which even
  mentions a non-existent `forkInfoTraceHash`) describe an intended format with no implementation.
- The PROVIDER fetches payloads from peers, not the beacon. The beacon passes only `Maybe Hints`
  (= the origin `PeerInfo` of the cut) and optional inline `EncodedPayloadData` gossiped inside cuts.
  Each provider owns a `PayloadStore` (src/Chainweb/PayloadProvider/P2P.hs:92-129) with its own HTTP
  clients and task queue, and its own P2P node (src/Chainweb/Chainweb/ChainResources.hs:155-168).
- The beacon does not persist safe/final. It recomputes them from the header DB every time
  (src/Chainweb/Sync/WebBlockHeaderStore.hs:210-238): safe = height - 6*(diameter+1),
  final = height - 4*windowWidth (480 on mainnet). Only Pact persists them (SQLite `ConsensusState`
  table, src/Chainweb/Pact/Backend/Utils.hs:463-502).
- `reorgLimit` is dead config at bad4d1ae: plumbed into `PactServiceConfig._pactReorgLimit`
  (ChainResources.hs:363) but nothing reads it (3.2.1 enforced it at PactService.hs:1014-1039 of 3.2.1).
  `readOnlyReplay` makes the node `error` out (src/Chainweb/Chainweb.hs:411-414).

## 1. Chainweb.PayloadProvider: the interface and the seam types

### 1.1 The class (PayloadProvider.hs:788-870)

```haskell
class (HasChainId p) => PayloadProvider p where
    prefetchPayloads :: HasVersion => p -> Maybe Hints -> [Ranked ConsensusPayload] -> IO ()
    syncToBlock      :: HasVersion => p -> Maybe Hints -> ForkInfo -> IO ConsensusState
    latestPayloadSTM :: HasVersion => p -> STM NewPayload
    latestPayloadIO  :: HasVersion => p -> IO NewPayload
    latestPayloadIO = atomically . latestPayloadSTM
    -- FIXME FIXME FIXME
    eventProof :: HasVersion => p -> XEventId -> IO SpvProof
```

- `prefetchPayloads` (802-807): "Tell the PayloadProvider to fetch the block ... TODO: is this allowed
  to fail? Does it return or is it fire and forget?" (795-801). Minimal and Pact both block until fetched
  (Minimal.hs:419-433; Pact.hs:65-74).
- `syncToBlock` (831-838), contract in comments 809-830:
  - If the first ForkInfo entry is unknown to the PP, it is a no-op and returns current sync state (812-814).
  - PP may stop at a predecessor of the target (timeout, interruption, validation error) and must return
    the SyncState it reached (816-819).
  - PP may end up at a SUCCESSOR of the requested block if it cannot rewind (EVM); it still returns the
    SyncState for the requested block (821-824).
  - ACID: intermediate state unobservable; final state consistent and persistent (826-829).
- `latestPayloadSTM` (861): "Asynchronously yield new block payloads on top of the latest block" (840-860).
  Context fully determined by parent header = latest block of current consensus state. PPs should cache
  new payloads until integrated or abandoned (857-859).
- A commented-out `syncState :: p -> IO SyncState` (790-793): no way to query PP state except by calling
  syncToBlock.
- `eventProof` is unimplemented in Minimal (Minimal.hs:355 `error`) and Pact (Pact.hs:106-107 `error`).
- Helpers: `nextPayloadStm` retries until `latestPayloadSTM` differs from the given one (872-876);
  `nextPayload`, `waitForChangedPayload` (878-884); `payloadStream` (886-895). `payloadStream` has no
  caller in src/; the miner reads `latestPayloadSTM` directly (src/Chainweb/Miner/Coordinator.hs:585-590).
- `ConfiguredPayloadProvider` existential plus `DisabledPayloadProvider` (979-981).
- Exception type: `newtype PayloadProviderException = InvalidForkInfo T.Text` (135-138), thrown by
  `assertForkInfoInvariants` (560-568) when the trace is empty and base payload hash differs from the
  target latest payload hash.

### 1.2 SyncState (156-164)

```haskell
data SyncState = SyncState
    { _syncStateHeight :: !BlockHeight
    , _syncStateBlockHash :: !BlockHash
    , _syncStateBlockPayloadHash :: !BlockPayloadHash
    }
```

- TODO at 146-154: block hash kept only to accommodate Pact and EVM; safe/final "should be identified
  via the block payload hashes ... instead of the height".
- JSON keys `height`, `blockHash`, `payloadHash` (181-186).
- `syncStateOfBlockHeader` (166-171).

### 1.3 ConsensusState (197-216)

```haskell
data ConsensusState = ConsensusState
    { _consensusStateLatest :: !SyncState
    , _consensusStateSafe :: !SyncState
    , _consensusStateFinal :: !SyncState
    }
```

- Safe: "at least Graph-diameter many full layers on top of it ... For testing networks with
  low-diameter chain graphs the minimal required depth is at least 3" (199-205).
- Final: heuristic; "A block that is considered final can not be reorged automatically. Instead such a
  reorg would require manual intervention" (206-214). Nothing in bad4d1ae enforces this. Pact has
  `-- TODO PP: disallow rewinding final?` (src/Chainweb/Pact/PactService.hs:543, 555).
- JSON keys `latest`, `safe`, `final` (249-254).
- `genesisConsensusState` (226-235) and an identical `genesisState` (1016-1032) both set all three to
  the genesis header.

### 1.4 How safe/final are computed (beacon side)

src/Chainweb/Sync/WebBlockHeaderStore.hs:210-238, `consensusState wdb hdr`:
- Genesis header: all three = genesis (217-221).
- Otherwise ancestors of the PARENT header are looked up (`seekAncestor db phdr ...`, 224-226) at
  - `finalHeight = max genesisHeight (height - w*4)` with `WindowWidth w = _versionWindow` (233, 235);
    mainnet `WindowWidth 120` (src/Chainweb/Version/Mainnet.hs:154), so 480 blocks.
  - `safeHeight = max genesisHeight (height - 6*(diam+1))` with `diam = diameterAt height` (236, 238).
    For a diameter-3 graph that is 24 blocks; the comment says "6 times of the graph diameter block
    heights, ~ 9 min" (207), which is off by the `+1`.
- Header comment says "THIS IS NOT FINAL! ... should eventually become a consensus component on its
  own ... confirmation depth should approach infinite as the honest hash power degrades" (189-204).
- So "final" depends only on height arithmetic over the local header DB, not on weight, time, or peers.

### 1.5 EvaluationCtx (286-315)

```haskell
data EvaluationCtx p = EvaluationCtx
    { _evaluationCtxParentCreationTime :: !(Parent BlockCreationTime)
    , _evaluationCtxParentHash :: !(Parent BlockHash)
    , _evaluationCtxParentHeight :: !(Parent BlockHeight)
    , _evaluationCtxParentForkNumber :: !ForkNumber            -- #55: !(Parent ForkNumber)
    , _evaluationCtxMinerReward :: !MinerReward
    , _evaluationCtxPayload :: !p
    }
```

- PP "must validate that the context is correct" (270-281); timestamp and reward cannot be derived from
  the previous payload.
- Comment says reward is "provided in Stu and encoded as unsigned 64 bit integer value in little endian"
  (304-305). Contradiction: `MinerReward` wraps `GStu` (1e9 units), not Stu (1e18)
  (src/Chainweb/MinerReward.hs:260). Encoding is u64 LE of GStu (MinerReward.hs:299-305).
- Derived: current height = parent height + 1 (317-318); `_evaluationCtxRankedPayloadHash` (320-325);
  `_evaluationCtxRankedParentHash` (327-332).
- JSON keys `parentCreationTime`, `parentBlockHash`, `parentHeight`, `parentForkNumber`, `minerReward`,
  `payload` (341-349).
- Built by `blockHeaderToEvaluationCtx (Parent ph)` (384-398): parent creation time, parent hash,
  parent height, parent `blockForkNumber`, `blockMinerReward (parentHeight+1)`, payload `()`.

### 1.6 ConsensusPayload (414-433)

```haskell
data ConsensusPayload = ConsensusPayload
    { _consensusPayloadHash :: !BlockPayloadHash
    , _consensusPayloadData :: !(Maybe EncodedPayloadData)
    }
```

- Hash is a checksum; for the last trace entry it must equal the target sync state's payload hash (416-422).
- Data: optional inline payload, so consensus can gossip payloads with cuts (423-431).
- JSON `hash`, `data` (435-439). `EncodedPayloadData` is a `ByteString` newtype, JSON = base64url
  without padding (605-621). `EncodedPayloadOutputs` likewise (623-639).

### 1.7 NewBlockCtx (374-380)

```haskell
data NewBlockCtx = NewBlockCtx
    { _newBlockCtxMinerReward :: !MinerReward
    , _newBlockCtxParentCreationTime :: !(Parent BlockCreationTime)
    }                                         -- #55 adds _newBlockCtxParentForkNumber :: !(Parent ForkNumber)
```

- Reward recipient and fee mechanics are provider-specific; "the miner ... must trust its payload
  provider" (360-373). JSON `minerReward`, `parentCreationTime` (400-404); #55 does not add the fork
  number to JSON.
- Built by `forkInfoForHeader` with `blockMinerReward (height + 1)` and the TARGET header's creation
  time as parent creation time (WebBlockHeaderStore.hs:292-297).

### 1.8 ForkInfo (481-531)

```haskell
data ForkInfo = ForkInfo
    { _forkInfoTrace :: ![EvaluationCtx ConsensusPayload]
    , _forkInfoBasePayloadHash :: !(Parent BlockPayloadHash)
    , _forkInfoTargetState :: !ConsensusState
    , _forkInfoNewBlockCtx :: !(Maybe NewBlockCtx)
    }
```

- Trace: ascending contexts for a consecutive block sequence; first entry's parent is the fork point,
  which the PP must know (482-488). PP "is not obligated to replay all blocks as long as the final state
  is valid" (486-488). On failure PP may stay at a state consistent with a prefix (490-492). PP must
  validate contexts only for newly validated blocks (494-503). ACID per evaluated prefix (505-506).
- Base payload hash: payload hash of the parent of the first trace entry; if the trace is empty, the
  latest payload hash of the target (512-520).
- Target state carries the new latest/safe/final (521-525). Intermediate block hashes come from the
  trace entries' parent hashes.
- NewBlockCtx: if `Just` and mining enabled, PP creates a new payload on top of the target (526-529).
- Reorg/rewind is expressed implicitly: there is no "rewind" field. A trace whose first parent is
  below the PP's current head means "rewind to the fork point then replay". An empty trace with a target
  that is in the PP's history means "pure rewind" (Pact handles this at PactService.hs:548-560).
- Derived: `_forkInfoBaseHeight` = parent height of first entry, else target latest height (533-536);
  `_forkInfoTraceBlockHashes` shifts parent hashes by one and appends the target latest hash (546-558).
- JSON `trace`, `basePayloadHash`, `target`, `newBlockContext` (570-576).

### 1.9 Hints (587-600)

```haskell
newtype Hints = Hints { _hintsOrigin :: PeerInfo }
```

That is the whole hint: the peer the cut came from. JSON `origin`.

### 1.10 NewPayload (652-680)

```haskell
data NewPayload = NewPayload
    { _newPayloadChainId :: !ChainId
    , _newPayloadParentHeight :: !(Parent BlockHeight)
    , _newPayloadParentHash :: !(Parent BlockHash)
    , _newPayloadBlockPayloadHash :: !BlockPayloadHash
    , _newPayloadEncodedPayloadData :: !(Maybe EncodedPayloadData)
    , _newPayloadEncodedPayloadOutputs :: !(Maybe EncodedPayloadOutputs)
    , _newPayloadNumber :: !Int
    , _newPayloadTxCount :: !Natural
    , _newPayloadSize :: !Natural
    , _newPayloadOutputSize :: !Natural
    , _newPayloadFees :: !Stu
    }
```

- `_newPayloadNumber`: locally monotonic per parent; the miner prefers larger values (659-662).
- Eq/Ord compare payload hash, chain id, number, and presence of data/outputs (687-710). Hashable
  uses only the payload hash (719-722).
- JSON includes `revision` for `_newPayloadNumber` (728-741). "TODO: describe encoding" (650).

### 1.11 What crosses the seam, by direction

Beacon to PP:
- `syncToBlock p (Maybe Hints) ForkInfo`: trace of EvaluationCtx (parent creation time, parent hash,
  parent height, parent fork number, miner reward in GStu, payload hash, optional inline payload bytes),
  base payload hash, target ConsensusState (latest/safe/final as height + block hash + payload hash),
  optional NewBlockCtx (reward, parent creation time; #55 adds parent fork number).
- `prefetchPayloads p (Maybe Hints) [Ranked ConsensusPayload]`.

PP to beacon:
- `ConsensusState` returned from syncToBlock (its actual state, which the beacon compares for equality
  with the target, src/Chainweb/Sync/ForkInfo.hs:116).
- `NewPayload` through `latestPayloadSTM` (polled inside the miner's STM transaction).
- Exceptions from syncToBlock (validation failures, P2P TaskFailed).

Not crossing the seam: the miner account (configured inside each PP), the block header, adjacent
hashes, the chainweb version (implicit `HasVersion`), block weight/target, the current time.

## 2. Sync / catch-up algorithm (beacon side)

src/Chainweb/Sync/ForkInfo.hs.

- Plan in comment, steps 1-8 (55-66); "We do not include a new block context for chunked forkinfo
  resolutions" (68-69).
- `_forkInfoChunkSize = 1000` (71-72) is unused. Chunking "is not yet implemented" (133-134, 288-296).
- `resolveForkInfo` (85-127): call `syncToBlock`; if the result equals the target state, done (116-120);
  else `resolveForkInfoForProviderState` with the returned state (126).
- `resolveForkInfoForProviderState` (138-336):
  - If the PP latest equals the target: done unless NewBlockCtx is set, in which case it calls
    syncToBlock again solely to trigger payload production (152-163).
  - Look up the target header in the candidate CAS or header DB, else `InternalInvariantViolation`
    (168-176).
  - Locate the PP's state in the header DB trying latest, then safe, then final (187-195). Missing all
    three: `InternalInvariantViolation "Final payload provider block is missing"`.
  - If the PP block is a parent in the trace at index i: drop i entries and reset base hash (fast
    forward, no rewind) (204-219).
  - Else `branchDiff_ bhdb ppBlock hdr` computes the fork point and new branch (241-253);
    `headersToTrace` builds contexts with `ConsensusPayload hash Nothing` (341-352); `mergeTrace` keeps
    inline payload data from the original trace (267-269, 365-377). Full-length trace, unbounded
    ("FIXME: this stream can be very long", 223-239).
  - Call syncToBlock again (300-307). If the state changed, recurse (310-318). If not: throw
    `ForkInfoSyncFailure "unexpected result state ..."` (319-333).
- No timeout in this module. Timeouts come from the cut pipeline (`timeout _cutDbParamsFetchTimeout`,
  src/Chainweb/CutDB.hs:914; default `_cutFetchTimeout = 4_125_000` microseconds,
  src/Chainweb/Chainweb/Configuration.hs:369) and from P2P HTTP timeouts (section 4.5).

### 2.1 Who fetches payloads

- Beacon side: `getBlockHeaderInternal` calls `prefetchPayloads provider hints [hash]` only when an
  origin exists and no inline payload was attached (WebBlockHeaderStore.hs:442-471), concurrently with
  fetching parents (473-483). Then it builds a single-block ForkInfo (`createPayload = False`) and calls
  `resolveForkInfo` (529-543).
- PP side: Minimal `validatePayloads` runs `getPayloadForContext` per trace entry concurrently
  (Minimal.hs:522-548), which goes candidate table, then local DB, then origin peer, then P2P task
  queue (P2P.hs:227-313). Pact does the same in `getPayloadForContext` (PactService.hs:787-814) for
  each unknown payload in the fork chain (PactService.hs:587-601).
- Header prefetch for catch-up: `prefetchOriginBranch` asks the origin for up to 1000 headers per page
  above the local tip (`prefetchBranchLimit = Limit 1000`, WebBlockHeaderStore.hs:680-752). Headers
  only; payloads still come per block via the PP.

## 3. Process model

### 3.1 Composition

- One OS process. `withChainwebInternal` allocates `withChainResources` for every chain concurrently
  (src/Chainweb/Chainweb.hs:283-301), then `global` builds the WebBlockHeaderDb and the
  `ChainMap ConfiguredPayloadProvider` (360-363), then `withCutResources` (369), then mining
  coordination and miner resources (449-455).
- `withChainResources` (ChainResources.hs:485-522): header DB plus `withPayloadProviderResources`.
- `withPayloadProviderResources` (295-456) dispatches on `payloadProviderTypeForChain cid`:
  - Minimal (318-341): `newMinimalPayloadProvider`, P2P resources, service API with the new payload routes.
  - Pact (343-427): builds `PactServiceConfig` (362-374; `_pactReorgLimit = rewindLimit`,
    `_pactBlockRefreshInterval = Micros 5_000_000`), `withPactPayloadProvider`, in-memory mempool via
    `rec` (380-404), P2P resources serving both payload APIs (406-407), Pact REST server (410-420).
    No config for the chain: `DisabledPayloadProvider` (427).
  - EVM (429-452): `withEvmPayloadProvider`.
- Per-provider P2P node: `mkP2pNode False "payload" (session 10 queue)` run with `withAsyncR`
  (155-162). Peer sync disabled (`False`), network id `CutNetwork` (183), 10 attempts per task
  (`AttemptsCount`, src/P2P/TaskQueue.hs:152-159). The server side registers under `ChainNetwork cid`
  (`payloadP2pPeersToServe`, ChainResources.hs:547-554), using the shared node peerDb.
- `Resources` record (src/Chainweb/PayloadProvider/Initialization.hs:31-44) lists version, chain id,
  logger, mempool access, PayloadDb, miner info. "The mempool is owned completely by the payload
  provider" (36-38). Not used by the ChainResources path shown above.

### 3.2 Threads

- CutDB processor: one `asyncWithUnmask` running `processCuts` forever (CutDB.hs:444, 464-466).
- Per cut: chains fetched concurrently (`forConcurrently`, CutDB.hs:960-962); per header, prefetch,
  parent, and adjacent parents run concurrently and recursively (WebBlockHeaderStore.hs:473-483), so
  several `syncToBlock` calls on one PP can be in flight.
- Per provider: a P2P client node thread (ChainResources.hs:162). Pact adds a payload refresher thread
  restarted on every mining request (PactService.hs:661-668, 733-781).

### 3.3 When cut validation waits for payload validation

1. `processCuts` filters (very old, far ahead `farAheadThreshold = 20`, old, current;
   CutDB.hs:631-638, 232-233), then `cutHashesToBlockHeaderMap` under
   `timeout _cutDbParamsFetchTimeout` (914). Timeout or missing prerequisites drops the cut (915-929).
2. For each header, `getBlockHeaderInternal` runs `resolveForkInfo` (single block, no payload
   production) BEFORE the header is written: `memoInsert` inserts into the header CAS only after the
   action returns (WebBlockHeaderStore.hs:176-187, 352, 529-543). So no header enters the DB unless its
   PP accepted its payload.
3. After `joinIntoHeavier_` (CutDB.hs:653-654), for every chain whose head changed, the beacon calls
   `resolveForkInfo` with `forkInfoForHeader ... True` (payload production on) and waits
   (697-724). Failure throws `InternalInvariantViolation` ("This should never happen").
4. Only then `writeTVar cutVar resultCut` (736).

So a cut becomes current only after every changed chain's PP synced to the merged head.

### 3.4 Startup and initial cut

- `startCutDb` (CutDB.hs:424-459): `readInitialCut` (468-479) takes the highest loadable entry of the
  `CutHashes` RocksDB table, falling back to earlier cuts and finally genesis (542-563), optionally
  limited by `initialBlockHeightLimit`.
- `synchronizeProviders` (481-540) syncs every PP concurrently to its chain's head with
  `forkInfoForHeader wbh hdr Nothing Nothing True` (523) and `resolveForkInfo` (527). If any fails, it
  builds a recovery cut lowered by one graph diameter via `limitCut` and retries once, ignoring further
  failures (499-512).
- Cuts above the initial cut are deleted from the table unless read-only (428-432).
- If `initialBlockHeightLimit` or `initialCutFile` is set, CutDB is not started: `Left recoveryCut`
  (433-459) and the node exits with `RewoundToCut` (Chainweb.hs:369-372).
- `initialCutFile` contents are never read: the only uses are `isNothing` checks (CutDB.hs:434,
  Chainweb.hs:337) and the tx-failure log filter (node/src/ChainwebNode.hs:352).
- `syncChains` / `_configSyncPactChains` exists only in commented-out code (Chainweb.hs:404-409).

### 3.5 Persistence

- Cut: RocksDB table `["CutHashes"]`, key = cut height BE, block weight BE, cut id
  (CutDB.hs:238-244). Written when every chain advances past the last written height, on shutdown
  (587-592), and on exception exit (742-744). Pruned to 5000 average block heights (189-191, 372-387).
- Safe/final: not persisted by the beacon (section 1.4).
- Pact: SQLite `ConsensusState(blockheight, hash, payloadhash, safety TEXT UNIQUE ON CONFLICT REPLACE)`,
  rows `"final"` and `"safe"` (src/Chainweb/Pact/Backend/ChainwebPactDb.hs:782-790;
  Backend/Utils.hs:463-479). Latest comes from `BlockHistory2` (Utils.hs:482-492). Written in the same
  SQLite transaction as block execution (PactService.hs:534-643).
- Minimal: stateless, persists nothing but payloads. `minimalSyncToBlock` returns
  `_forkInfoTargetState` unconditionally (Minimal.hs:479).

### 3.6 Mining path

- Payload production is requested only by the beacon, via `NewBlockCtx` in syncToBlock: the
  merged-cut sync (CutDB.hs:707) and startup sync (523). Header validation sets it to `False`
  (WebBlockHeaderStore.hs:538).
- Miner: `awaitWorkReady` reads `latestPayloadSTM pp`, inserts into a per-chain cache, then waits for
  a payload matching the parent (Coordinator.hs:578-591). A disabled PP on a mined chain is an `error`
  (588-589). Cache policy notes: src/Chainweb/Miner/PayloadCache.hs:12-40.
- Solved work becomes `CutHashes` with the header and `EncodedPayloadData` attached
  (src/Chainweb/Cut/Create.hs:602-621), so peers get the payload inline
  (`_cutHashesPayloads`, src/Chainweb/Cut/CutHashes.hs:253-263, JSON key `payloads` 317-318, 349).
  `_cutHashesLocalPayload` (outputs) is used only for error reporting (264-266).

## 4. Minimal provider

### 4.1 Payload record (src/Chainweb/PayloadProvider/Minimal/Payload.hs:151-176)

```haskell
data Payload = Payload
    { _payloadChainwebVersion :: !ChainwebVersionCode
    , _payloadChainId :: !ChainId
    , _payloadBlockHeight :: !BlockHeight
    , _payloadMinerReward :: !MinerReward
    , _payloadRedeemChain :: !ChainId
    , _payloadRedeemAccount :: !Account
    , _payloadHash :: {- Lazy -} BlockPayloadHash   -- synthetic, not serialized
    }
newtype Account = Account BS.ShortByteString        -- max 512 bytes
```

### 4.2 Binary encoding (Payload.hs:290-309)

Concatenation, all little-endian:
- version code: u32 LE (`encodeChainwebVersionCode = putWord32le`, src/Chainweb/Version.hs:406-410)
- chain id: u32 LE (src/Chainweb/ChainId.hs:187-192)
- block height: u64 LE (src/Chainweb/BlockHeight.hs:75-76)
- miner reward: u64 LE, unit GStu (MinerReward.hs:299-305)
- redeem chain: u32 LE
- redeem account: u16 LE length, then bytes (Payload.hs:109-123)

Fixed prefix 4+4+8+8+4+2 = 30 bytes, plus 0..512 account bytes. Hash is not encoded; decode recomputes
it (299-309).

Limits: `maxAccountSize = 512` (77-79). `account` rejects > 512 with `AccountTooLarge` (103-107),
enforced on decode (118-123) and JSON/text (98, 125-129). `encodeAccount` only `error`s above 65535
(109-116). Text form of Account = base64url without padding (125-129).

### 4.3 Hash derivation

- `computeHash = BlockPayloadHash . MerkleLogHash . computeMerkleLogRoot` (207-209). MerkleLog: header
  `'[Payload]`, body `Void` (376-390). One leaf.
- Leaf input is `word16BE tag <> encodePayload` (src/Chainweb/Crypto/MerkleLog.hs:482-493). Tag
  `MinimalPayloadTag = 0x0035` (src/Chainweb/MerkleUniverse.hs:185).
- Hash algorithm `Sha2_512_256` (MerkleUniverse.hs:77). Leaf hash = H(0x00 || input) (merkle-log
  `merkleLeaf`, leafTag `[0]`, ~/Workspace/kadena-refs/merkle-log/src/Data/MerkleLog/Internal.hs:279-302).
  Single-leaf root is the leaf (`finalReduce _ [r] = return r`, MerkleLog/Root.hs:123).
- Result: payloadHash = SHA-512/256( 0x00 || 0x00 0x35 || 30..542 payload bytes ).

### 4.4 JSON (Payload.hs:248-281)

Keys `chainwebVersion`, `chainId`, `blockHeight`, `minerReward`, `redeemChain`, `redeemAccount`,
`hash`. FromJSON ignores `hash` and recomputes it (268-281). `MinerReward` JSON is a string via
`JsonTextRepresentation` (MinerReward.hs:260-263), although the comment above says it fits a JSON
number (256-258). `redeemAccount` is base64url text.

### 4.5 Reward

- `blockMinerReward h`: first table row with key >= h (`M.lookupGE`), divided by the chain count of
  the graph at h; 0 past the table (MinerReward.hs:283-291).
- `divideGStu s n = round $ s % fromIntegral n` (MinerReward.hs:192-193). Haskell `round` is
  round-half-to-even; a Rust port must match.
- Table: CSV embedded at compile time, KDA with up to 9 decimals converted to GStu, hash-checked
  (MinerReward.hs:312-360 region, `mkMinerRewards`).
- Genesis payload: reward 0, redeem chain = own chain, empty account (Payload.hs:313-338).

### 4.6 Validation against the context (src/Chainweb/PayloadProvider/Minimal.hs:303-336)

Checks, in order: chain id; height = parent height + 1; miner reward equal to the context's; payload
hash equal to the context's; if the context carries inline data, the re-encoded payload bytes equal it.
Not checked: chainweb version code (the `PayloadInvalidChainwebVersion` constructor at 277 is unused),
parent hash, creation time (297-301), redeem chain validity, account format beyond size.

### 4.7 syncToBlock, production, caching

- `minimalSyncToBlock` (456-481): validate every trace entry concurrently (`mapConcurrently_`, 542),
  insert into the payload DB (548), prune candidates, if NewBlockCtx write a new payload into a TMVar
  (470-478), return the target state unchanged (479). No reorg handling; the DB may hold payloads from
  non-canonical forks (437-454). Empty trace always succeeds.
- `makeNewPayload` (486-511): `_newPayloadNumber = 0`, tx count 0, size = encoded length, fees 0,
  inline data present, outputs `Nothing`. Before the first NewBlockCtx the TMVar is empty and
  `latestPayloadSTM` blocks (240, 550-554).
- Candidate table pruned below `latest - diameter` after every sync (573-582).
- Batch prefetch inside validatePayloads is disabled: "FIXME: seems to time out for some reason"
  (537-540).
- Config: `redeemChain` (default chain 0), `redeemAccount` (default empty, which "most likely ...
  burns the miner rewards") (128-175). CLI `--default-redeem-chain`, `--default-redeem-account`.
  The redeem chain must exist in the version (177-188).

### 4.8 DB layout (src/Chainweb/PayloadProvider/Minimal/PayloadDB.hs)

- One RocksDB table, namespace `["MinimalProvider", <chain id decimal text>, "payload"]` (173-179).
- Key bytes: `<rocksNs> "-" "MinimalProvider/<cid>/payload" "$"` then u64 BE height then 32-byte
  payload hash (`newTable`, libs/chainweb-storage/src/Chainweb/Storage/Table/RocksDB.hs:338-344;
  `namespaceFirst ns = ns <> "$"`, 630-631; `encodeRanked` BE height, src/Chainweb/Ranked.hs:74-78).
  The root namespace is empty (RocksDB.hs:238), so keys start with `-MinimalProvider/0/payload$`.
- Value: `encodePayload` bytes (126-132).
- Genesis payload inserted on init (166-170). Insert-if-absent (234-256), no parent check.

### 4.9 /info

`nodePayloadProviders :: ChainMap Value` (src/Chainweb/RestAPI/NodeInfo.hs:78). Minimal is
`{"type":"parked"}`, Pact `{"type":"pact"}`, EVM `{"type":"eth","ethChainId":n}` (103-113). Added in
18709e3a (2025-06-17).

## 5. Payload P2P routes

### 5.1 New payload API (src/Chainweb/PayloadProvider/P2P/RestAPI.hs)

Prefix `chainweb/<api version>/<network instance>/chain/<cid>/` (RestAPI/Utils.hs:250-253, 314).
- `GET .../height/<BlockHeight>/payload/<BlockPayloadHash>` with Accept JSON or
  `application/octet-stream` (195-208).
- `POST .../payload/batch`, ReqBody JSON `BatchBody`, response JSON or octet-stream (218-230). Results
  "any number (including none) ... in any order" (215-216).
- `BatchBody` = JSON array of `{"height": h, "hash": "<payload hash>"}` (141-143; `JsonRanked`,
  src/Chainweb/Ranked.hs:122-141).
- Minimal binary: single = `encodePayload`; batch = u32 LE count then payloads (285-302).
  EVM: RLP (317-341). Pact: `PayloadData` / `PayloadDataList` (309-313, "FIXME: fix this instance").
- Legacy `ServicePayloadGetApi`: `GET .../payload/<hash>?height=<h>` (170-185); defined but not part
  of `PayloadApi` (235-237).
- Batch limit: `min (p2pPayloadBatchLimit @p) batchLimit` truncates silently (Server.hs:104-108);
  `p2pPayloadBatchLimit = 20` for all three providers (RestAPI.hs:282, 312, 320). P2P server constructed
  with `PayloadBatchLimit 20` (ChainResources.hs:167, 217); service API with
  `_serviceApiPayloadBatchLimit` (261, 280). Limit 0 gives 404 "payload batch limit is 0" (Server.hs:103).
- Errors: GET miss is 404 with JSON `{"reason":"key not found","key":<hash>}` (Server.hs:83-88). Batch
  never 404s on missing items; it omits them.
- Server reads only the validated local DB (`ReadableTable tbl RankedBlockPayloadHash`); candidates are
  never served (P2P.hs:133-160).

### 5.2 Client and fetch order (src/Chainweb/PayloadProvider/P2P.hs)

- `getPayload` (227-313): candidate table, then local table, then memoized
  (`TaskMap RankedBlockPayloadHash`) origin pull with a 1 s timeout (68-69, 282-297), then a P2P task
  with a 500 ms per-request timeout (65-66, 301-313). Priority = negated height.
- `getPayloads` (320-428): batch lookups, then one origin batch request (no batch-size respect:
  "FIXME: respect maximum batch sizes", 391), then per-item tasks.
- Minimal maps batch responses back by recomputing the ranked hash (Minimal.hs:229-236).

### 5.3 Pact routes (legacy, still the Pact client)

- Pact's `PayloadStore` uses the LEGACY client: `GET .../payload/<hash>?height=<h>` and
  `POST .../payload/batch` with body `{"heights":[...],"hashes":[...]}` (`WithHeights`)
  (src/Chainweb/Pact/PactService.hs:142-147, 191-199; src/Chainweb/Pact/Payload/RestAPI.hs:116-172).
- Legacy BatchBody also accepts a bare array of hashes (Pact/Payload/RestAPI.hs:137-158). Also
  `.../payload/<hash>/outputs?height=` and `.../payload/outputs/batch` (185-215). Service default batch
  limit 1000 (92-93).
- Pact chains serve BOTH APIs: on P2P new then legacy (ChainResources.hs:216-220); on the service API
  legacy then new (274-277). Both define `POST .../payload/batch`.
- Inference, not runtime-verified: servant 0.20.3 (cabal.project.freeze:377-380) treats a ReqBody
  decode failure as fatal (400) rather than falling through. If so, on the P2P API the new route
  shadows the legacy batch, so Pact peers' `WithHeights` object bodies get 400. `pullOriginBatch` then
  returns all-Nothing and the client falls back to per-item GETs. On the service API the legacy route
  shadows the new one for Pact chains. Worth confirming before copying the dual-route setup.

## 6. Pact provider at the seam

- `PactPayloadProvider { logger, ServiceEnv }` (src/Chainweb/PayloadProvider/Pact.hs:54-57). Instance:
  prefetch = `getPayloadsForConsensusPayloads` (65-74); syncToBlock = `PactService.syncToFork` (77);
  latestPayloadSTM builds NewPayload from the block in progress (79-104), with `_newPayloadSize = 0`,
  `_newPayloadOutputSize = 0`, `_newPayloadFees = Stu 0` placeholders and both data and outputs inline.
- `syncToFork` (PactService.hs:524-671), all inside one SQLite transaction (534):
  - At target: just `setConsensusState` (540-546).
  - Target hash in `BlockHistory`: pure rewind via `Checkpointer.rewindTo`, then set state (548-560).
  - Else: walk the trace from the top down until a parent known to the checkpointer is found
    (`findForkChainAscending`, 679-711). None found: log "impossible to move" and return the current
    state unchanged, no exception (571-579). The beacon then raises `ForkInfoSyncFailure`.
  - Run each block with `blockCtxOfEvaluationCtx` (603), insert its payload into the payload DB right
    after execution (612-616, 625-629), then `restoreAndSave` from the first entry's parent (633-636).
    Execution error: log and return the old state (637-639).
  - Mempool update after the transaction: reintroduce rewound txs, mark validated (645).
  - Mining: only if `NewBlockCtx` is set, a miner is configured, Pact 5 is active at the height, and the
    new latest equals the target. Builds an empty block, cancels the old refresher, starts a new
    refresher every 5 s (646-670, ChainResources.hs:373).
- Context Pact gets: `BlockCtx` = parent creation time, parent hash, parent height, parent fork number,
  chain id, miner reward (src/Chainweb/Pact/Types.hs:357-364, 385-393). No current block's own
  creation time, no miner account (from `_psMiner`), no header.
- Bug at bad4d1ae: `Checkpointer.readFrom`, used for mining, /local, and pre-insert checks, hardcodes
  `_bctxParentForkNumber = pact4ForkNumber` (= 0) and takes the creation time from the caller
  (Checkpointer.hs:161-177; `pact4ForkNumber = 0`, src/Chainweb/ForkState.hs:137-139). /local and
  pre-insert use `mkFakeParentCreationTime` = current wall clock (Checkpointer.hs:105-106).
- `reorgLimit`: `defaultReorgLimit = RewindLimit 480` (Pact/Types.hs:274-275), config key `reorgLimit`
  (Configuration.hs:552, 621, 638). `_pactReorgLimit` and `_pactUnlimitedInitialRewind` are set
  (ChainResources.hs:363-366) but never read.
- `readOnlyReplay`: opens RocksDB read-only (node/src/ChainwebNode.hs:302-307), sets CutDB read-only
  (Chainweb.hs:329), then `error "...pact replay is not supported"` (411-414). `execReadOnlyReplay`
  exists (PactService.hs:337-371) and is used only by cwtools/pact-replay/PactReplay.hs:164.

### 6.1 #55 (evm/fix_fornumbers_spv_lookups, 5f90227d, draft PR "Fix SPV lookup + Execution Context", empty body)

- `_evaluationCtxParentForkNumber` becomes `Parent ForkNumber`; `blockHeaderToEvaluationCtx` wraps it
  (diff to PayloadProvider.hs ~291, ~391).
- `NewBlockCtx` gains `_newBlockCtxParentForkNumber :: Parent ForkNumber`; `forkInfoForHeader` fills it
  from the target header's `blockForkNumber` (diff to WebBlockHeaderStore.hs ~293).
- `BlockCtx._bctxParentForkNumber` becomes `Parent ForkNumber`; new `blockCtxOfNewBlockCtx`
  (Pact/Types.hs diff). Mining now builds the block ctx from NewBlockCtx plus the new latest ranked hash
  and calls `readFrom ... blockCtx` (PactService.hs diff ~650).
- `readFrom` takes a `BlockCtx`. `mkFakeParentCreationTime` is removed. `blockCtxFromHistory` recovers
  creation time and fork number from a new `BlockHistory2.ctxData` BLOB column
  (`encodeHistoryCtx forkNumber parentCreationTime`) (Checkpointer.hs diff;
  ChainwebPactDb.hs diff ~719-806; Backend/Utils.hs diff `lookupBlocEnvkWithHeight`).
  For n=0 it uses the tip's stored context, so the tip's own fork number and time stay unknown
  (comment in diff).
- SPV header oracle gains a minimum height `currentHeight - minimumBlockHeaderHistory`
  (ChainwebPactDb.hs diff ~261-268).
- Genesis ghost parent: parent height = genesis height, fork number 0 (Pact/Types.hs diff
  `genesisEvaluationCtx'`).
- Schema change to `BlockHistory2`, with migration changes in BlockHistoryMigration.hs (51 lines changed).

### 6.2 Other satellites, as they touch this area

- #52 evm/ranges (ff81c045): payload-provider config keyed by chain ranges; touches
  ChainResources.hs (54 lines changed) and Configuration.hs (275 lines changed). Not the protocol.
- #56 push-vwszunmkpuvq (ea2ad591): iterator-based `branchEntries` (faster `branchDiff`/prefetch); 4
  lines in Minimal/PayloadDB.hs and CutDB.hs.
- #57 evm/compaction (be71cdd4): builds on #55 plus Pact compaction; no seam change.

## 7. Churn (git log 3.2.1..origin/evm/main)

- PayloadProvider.hs: 23 commits, new since 3.2.1, last 2026-10-10.
- Sync/ForkInfo.hs: 21 commits, new, last 2026-11-07 (6b6b9877 "Reduce verbosity").
- Sync/WebBlockHeaderStore.hs: 40 commits, last 2026-10-19 (7078ed82 "Prefetch header branch during
  catchup", 1b6c4b70 "Only compute single-header ForkInfo if PP is...").
- CutDB.hs: 36, last 2026-10-19. Cut/Create.hs: 21, last 2026-10-19.
- Chainweb.hs: 39, last 2026-11-02. ChainResources.hs: 22, last 2026-11-02 (67722958 "Start PP payload
  clients with each PP").
- PayloadProvider/Pact.hs: 23, last 2026-11-07.
- Minimal.hs: 16, last 2026-10-19. Minimal/Payload.hs: 6, last 2025-10-05. Minimal/PayloadDB.hs: 2,
  last 2025-02-07.
- P2P.hs: 7, last 2026-10-10. P2P/RestAPI.hs: 8, last 2025-10-05. RestAPI/Server.hs and Client.hs:
  2 each, last 2025-09/10.
- Initialization.hs: 4. NodeInfo.hs: 7.

Reading: the Minimal payload format and the P2P route shapes have been stable for about 14 months.
The sync driver (ForkInfo.hs, WebBlockHeaderStore.hs, CutDB.hs) and the Pact adapter still change
monthly, and #55 changes the seam types (ForkNumber wrapping, NewBlockCtx field).
