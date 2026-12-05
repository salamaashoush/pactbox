# B. EVM payload provider and kadena-reth (chainweb-node evm/main)

Pinned sources

- chainweb-node evm/main worktree: `~/Workspace/kadena-refs/chainweb-node-evm` at `bad4d1ae6289243048d5707739f2f1e4416eddf9`. Unprefixed `src/...` paths below are relative to it.
- merkle-log: cabal.project:105-108 pins `kda-community/merkle-log` at `864f21c366afe2004c1b70f1a2e781b0ffa18e53` (read through `git show 864f21c:...` in `~/Workspace/kadena-refs/merkle-log`).
- ethereum (RLP, Ethereum.Misc): cabal.project:122-126 pins `kda-community/kadena-ethereum-bridge` at `96bff6b35b2a2b6bf63f9d19b536f0c61102be36` (`~/Workspace/kadena-refs/kadena-ethereum-bridge`, HEAD is that commit).
- kadena-reth: `~/Workspace/vendor/kadena-reth` (kda-community fork; the kadena-io upstream has identical refs). `main` = `efd0465` (2025-10-02, "Merge pull request #11 from kadena-io/jose/reth-1.8.1").
- kadena-evm-sandbox: `~/Workspace/vendor/kadena-evm-sandbox`, `origin/main` = `5e64e73` and `origin/evm/lars/update-development-version` = `66b5383` (2025-10-15).

Scope note: kadena-reth internals (precompile gas, NodeBuilder structure, licence, build, wasm) belong to another agent. Section 6 covers only the chainweb-facing interface.

---

## 1. Engine API client

### Methods called, all over one JWT-authenticated HTTP context (the authrpc port)

- `engine_forkchoiceUpdatedV3`: EVM.hs:693. Request type `ForkchoiceUpdatedV3Request`, sent as the 2-element JSON array `[forkchoiceState, payloadAttributes|null]` (EngineAPI.hs:1059-1075).
- `engine_newPayloadV4`: EVM.hs:861. Sent as the 4-element array `[executionPayloadV3, expectedBlobVersionedHashes, parentBeaconBlockRoot, executionRequests]` (EngineAPI.hs:694-727).
- `engine_getPayloadV4`: EVM.hs:1141. Params are `[payloadId]` (EngineAPI.hs:1231-1240).
- `eth_chainId`: EVM.hs:595, checked once at startup.
- `eth_getBlockByNumber`: `(0x0, false)` for genesis at EVM.hs:604. `("latest", false)` after a sync at EVM.hs:806. Attic helpers use it at EVM.hs:1774 and :1815.
- `eth_syncing`: EVM.hs:801, polled while FCU reports SYNCING.
- `eth_getLogs`: EVM.hs:1692-1698 with `[{fromBlock: n, toBlock: n}]`. Used for SPV only.
- `eth_getBlockByHash` (EVM.hs:1793) appears only in the unused attic.
- Defined but never called by the provider: `engine_forkchoiceUpdatedV2` (EngineAPI.hs:944), `engine_getPayloadV2`/`V3` (EngineAPI.hs:1097, :1157), `eth_blockNumber`, `eth_call`, `eth_getBlockReceipts` (EthRpcAPI.hs:63, :162, :174).
- `engine_exchangeCapabilities` is never defined or called (grep finds nothing under `src/`).
- All calls, `eth_*` included, go through `_evmEngineCtx`, which is built by `mkEngineCtx` (EVM.hs:522 into EngineAPI.hs:1389-1396). They therefore all hit the authrpc endpoint with a bearer JWT. No separate public `eth` RPC URL is configured.

### Exact FCU request

- `forkchoiceState` (`ForkchoiceStateV1`, EngineAPI.hs:184-192) has the JSON keys `headBlockHash`, `safeBlockHash` and `finalizedBlockHash`. They are filled from the stored EVM headers of the latest, safe and final `RankedBlockPayloadHash` in the Chainweb `ConsensusState` (EVM.hs:365-382, using `EVM._hdrHash . _payloadHeader`).
- Where safe and final come from (Sync/WebBlockHeaderStore.hs:216-238):
  - safe = the ancestor at `height - 6*(diameter+1)`;
  - final = the ancestor at `height - 4*window` (window is `WindowWidth 120` for EvmDevelopment, EvmDevelopment.hs:65);
  - both are clamped at genesis.
- `payloadAttributes` (`PayloadAttributesV3`) is built by `mkPayloadAttributes` (EVM.hs:1026-1062). It is sent only when a miner address is configured and consensus supplied a `NewBlockCtx` (EVM.hs:1010-1012). Fields:
  - `timestamp` = `EVM.timestamp parentEvmTimestamp parentChainwebCreationTime` (EVM.hs:1062).
    - Definition: `Timestamp $ max (e + 1) cwTimestamp` with `cwTimestamp = ceiling (t % 1_000_000)` (Header.hs:163-172).
    - In words: the smallest whole second that is at least the Chainweb parent's creation time (µs, rounded up) and strictly greater than the EVM parent's timestamp.
    - The EVM parent timestamp is read from the stored payload header of the latest consensus block (EVM.hs:1017-1024).
    - `_newBlockCtxParentCreationTime = Parent $ view blockCreationTime hdr`, where hdr is the current Chainweb head (WebBlockHeaderStore.hs:295).
  - `prevRandao` = `Utils.Randao (Ethereum.encodeLeN 0)`, i.e. 32 zero bytes (EVM.hs:1058-1060).
  - `suggestedFeeRecipient` = the configured `minerAddress` (EVM.hs:1044).
  - `withdrawals` = exactly one `WithdrawalV1` carrying the miner reward (EVM.hs:1041, :1051-1056; details in section 4).
  - `parentBeaconBlockRoot` = `EVM.chainwebBlockHashToBeaconBlockRoot phash`, where `phash = _latestBlockHash state` is the Chainweb block hash of the parent of the block being built (EVM.hs:1010, :1039).
    - Encoding (Header.hs:216-218): `ParentBeaconBlockRoot (unsafeBytesN $ SBS.toShort $ Chainweb.runPutS (Chainweb.encodeBlockHash bh))`. That is the raw 32-byte Chainweb block hash, a SHA-512/256 Merkle root (BlockHash.hs:149-150, MerkleLogHash.hs:106-107), with no byte reversal.
    - JSON form is 0x-hex of the 32 bytes (Header.hs:213).
  - JSON key order is `timestamp, prevRandao, suggestedFeeRecipient, withdrawals, parentBeaconBlockRoot` (EngineAPI.hs:769-773, :811-814, :850-853).
- Quantities are hex `0x…` QUANTITY (`HexQuantity`). Withdrawals serialise as `{index, validatorIndex, address, amount}`, all hex QUANTITY except `address` (EngineAPI.hs:310-324).

### Exact newPayloadV4 request

- Built from a stored `Payload` (header plus optional `ExecutionPayloadData`) by `payloadToNewPayloadV4Request` (ExecutionPayload.hs:261-294).
  - Every ExecutionPayloadV3 field comes from the EVM header.
  - `blockHash = _hdrHash`.
  - transactions, withdrawals, blob hashes and requests come from `ExecutionPayloadData`.
  - `parentBeaconBlockRoot = _hdrParentBeaconBlockRoot hdr`.
- Returns `Nothing` when the payload has no data (header only). In that case newPayload is skipped (EVM.hs:1641-1644).

### getPayloadV4 response handling (EVM.hs:1138-1224)

- Throws `BlobsNotSupported` if the blobs bundle is non-empty (EVM.hs:1179-1180).
- Throws `InvalidNewPayloadHeight` unless the block number equals latest Chainweb height + 1 (EVM.hs:1183-1184).
- Rebuilds the EVM header locally with `executionPayloadV3ToHeader` (ExecutionPayload.hs:317-353) and requires `computeBlockHash == executionPayload.blockHash` (EVM.hs:1200-1204).
  - transactionsRoot and withdrawalsRoot are recomputed as tries (ExecutionPayload.hs:334, :346; EngineAPI.hs:349-354).
  - requestsHash = `sha256(concat(sha256(r_i)))` (Header.hs:259-265).
  - `parentBeaconBlockRoot` is taken from the provider state, not from the response (EVM.hs:1171-1172).
- The fee/blockValue consistency check is commented out (EVM.hs:1186-1196). Its helper `fees` assumes "GasUsed is denominated in Gwei" (EVM.hs:1119-1126), which is wrong: gasUsed counts gas units. It is unused for validation, but `_newPayloadFees` (EVM.hs:1220) still carries this value.
- On success it writes a `NewPayload` into `_evmPayloadVar` (EVM.hs:1211-1224). The encoded payload data is RLP of `Payload` (EVM.hs:1222; RLP shape at ExecutionPayload.hs:218-238 is `[0, hdr]` or `[1, hdr, data]`).
- `_newPayloadNumber` increments when the same payload id yields a new EVM block hash (EVM.hs:1176). A duplicate hash is ignored (EVM.hs:1156-1159).

### JWT (EngineAPI.hs:1339-1396)

- HS256. Header is the literal `{"alg":"HS256","typ":"JWT"}`. The only claim is `{"iat":<round posix seconds>}`. Both are base64url without padding, and the HMAC-SHA256 key is the 32 raw secret bytes (EngineAPI.hs:1360-1371).
- A fresh token is minted per request (`getJwtToken` runs in `_jsonRpcHttpCtxMakeBearerToken`, JsonRPC.hs:346-348).
- Secret format: `JwtSecret (BytesN 32)`. Its text form is 64 hex characters without `0x`; `fromText` prepends `0x` before parsing (EngineAPI.hs:1343-1349).
- The secret is given inline as config or CLI text, not as a file path:
  - `engineJwtSecret` in YAML (EVM.hs:198, :205);
  - `--chain-<cid>-evm-jwt-secret` on the CLI (EVM.hs:139-142, flag prefix from ChainId.hs:335-338).
  - kadena-reth reads the same hex from a file (`--authrpc.jwtsecret=/run/secrets/jwtsecret`, sandbox compose.py:775; written at compose.py:161, :172-181).
- The default secret is all zeros. Config validation only warns about it (EVM.hs:168-186).
- Other config:
  - `engineUri` / `--chain-<cid>-evm-uri`, default `http://localhost:8551` (EVM.hs:154-157, :170);
  - `minerAddress` / `--chain-<cid>-evm-miner-address`; Nothing disables payload production (EVM.hs:144-147, :187-190, :643-646).
  - The YAML key is `chainweb.payloadProviders.chain-<cid>: {type: evm, engineUri, engineJwtSecret, minerAddress}` (Chainweb/Configuration.hs:225-245; sandbox compose.py:192-207).

### Transport, timeouts and retries

- `callMethodHttp` (JsonRPC.hs:337-377) POSTs JSON-RPC 2.0 with a random id, `Content-Type`/`Accept: application/json` and the bearer token.
  - A non-2xx status throws `HttpExceptionRequest`.
  - A JSON decode failure throws `DecodeException` with the body.
  - A JSON-RPC error is thrown as `RPC.Error`.
  - The HTTP manager is `defaultManagerSettings`, so plain HTTP with no TLS (EngineAPI.hs:1391).
- Per-method HTTP response timeouts (`responseTimeoutMs`):
  - FCUv3 8000 ms (EngineAPI.hs:1045);
  - newPayloadV4 8000 ms (EngineAPI.hs:1330);
  - getPayloadV4 1000 ms (EngineAPI.hs:1236);
  - every `eth_*` call `Nothing`, which means http-client's default (EthRpcAPI.hs:68, :78, :93, :103, :118, :167, :179, :192).
- FCU outer budget `forkchoiceUpdatedTimeout = 3_000_000` µs (EVM.hs:1234-1235):
  - On `SYNCING`, the client polls `eth_syncing` every 100 ms (EVM.hs:789, :801-821).
  - When syncing stops it compares `eth_getBlockByNumber latest` with the requested head. If they match, it re-issues FCU to obtain a payload id, but only when attributes were given (EVM.hs:806-813). Otherwise it throws `ForkchoiceSyncFailedException` (EVM.hs:817).
  - Budget exhaustion throws `ForkchoiceUpdatedTimeoutException` (EVM.hs:791-793).
- newPayload outer budget `newPayloadTimeout = 30_000_000` µs (EVM.hs:1601-1602). It retries every 500 ms while the status is `SYNCING` (EVM.hs:841, :909-913) and then throws `NewPayloadTimeoutException` (EVM.hs:843-854).
- Status handling:
  - FCU: `VALID` with latestValidHash and no error is success (EVM.hs:724-726). `INVALID` with a hash throws `InvalidPayloadException` (EVM.hs:732-733). `INVALID` with no hash, or anything else, throws `UnexpectedForkchoiceUpdatedResponseException` (EVM.hs:749-755).
  - FCU error `-38003 InvalidPayloadAttributes` is logged as Error, assumed to be a non-increasing timestamp, and returns `Nothing` (no payload id) without failing (EVM.hs:764-783).
  - newPayload: `VALID` and `ACCEPTED` are success (EVM.hs:884-898). `INVALID` throws (EVM.hs:924-933). -38003 is logged only (EVM.hs:938-946).
  - Engine error codes are mapped at EngineAPI.hs:904-933.
- Payload listener, enabled only when a miner address is set:
  - `runForeverThrottled` with burst 4 and rate 1_000_000 (EVM.hs:618-624, :647). Each iteration sleeps 10 ms (EVM.hs:629, :652).
  - `awaitNewPayload` blocks on `_evmPayloadId` for at most 30 s (`getPayloadTimeout`, EVM.hs:637-638, :1130-1135) and logs an Error on timeout without recovering (EVM.hs:1087-1111).
  - `getPayloadV4` errors such as unknown payload propagate out of the throttled loop. The FIXME at EVM.hs:1144-1146 admits that mining can stall.

## 2. Provider state machine (EVM.hs)

### State (EVM.hs:232-297)

- `_evmState :: TVar (T2 ConsensusState (Maybe NewBlockCtx))` holds the current consensus state.
- `_evmPayloadId :: TMVar PayloadId`.
- `_evmPayloadVar :: TMVar (T2 EVM.BlockHash NewPayload)` holds the latest built payload; it is exposed as `latestPayloadSTM` (EVM.hs:1654).
- `_evmPayloadStore` is a RocksDB table of validated payloads (header plus optional data) keyed by `RankedBlockPayloadHash`, under the namespace `["EvmPayload", cid, "payload"]` (EVM/PayloadDB.hs:188-203).
- `_evmCandidatePayloads` is an in-memory map of fetched but not yet EVM-validated payloads (EVM.hs:264-267).
- `_evmLock :: MVar ()` serialises `syncToBlock` (EVM.hs:291, :1291).
- The module doc lists the intended EL checks: "1. The miner reward in coinbase is correct 2. The payload hash is the Merkle root of the EL header. 3. EL time = CL parent time" (EVM.hs:225-231). Section 4 shows that none of these is enforced.

### Startup (`withEvmPayloadProvider`, EVM.hs:506-561; `checkExecutionClient`, EVM.hs:584-613)

- Calls `eth_chainId` and must get exactly the version's `EvmProvider n` value, otherwise `EvmChainIdMismatch` (EVM.hs:595-603). A connection failure is fatal: `error "Error connecting to EVM"` (EVM.hs:596-600).
- Fetches `eth_getBlockByNumber(0)` and requires `_hdrPayloadHash` (the Chainweb Merkle root of the EVM genesis header) to equal `genesisBlockPayloadHash cid` from the version table, otherwise `EvmInvalidGenesisHeader` (EVM.hs:604-613).
- Seeds the payload DB with `Payload genesisHdr Nothing` (PayloadDB.hs:188-190).
- Sets the state to `genesisState` (EVM.hs:538).
- There is no Engine API capability negotiation and no check of the EVM's current head against chainweb's state at startup.

### `evmSyncToBlock` (EVM.hs:1284-1487); input is `ForkInfo{trace, basePayloadHash, targetState, newBlockCtx}`

- Target equals current: call `updateEvm` again with the new-block context so a payload id can be requested (EVM.hs:1294-1303).
- Otherwise look up the fork-info base in the local DB only. If the base is unknown, log and return the unchanged state (EVM.hs:1313-1319).
- Empty trace: `updateEvm target` (EVM.hs:1329-1331).
- Non-empty trace (EVM.hs:1333-1478):
  - Split the trace into a prefix already in the DB and an unknown suffix. Unknowns before knowns is a corrupt-DB `error` (EVM.hs:1346-1351).
  - Catch-up guard: if the EVM's current latest height is below the parent of the first unknown, call `updateEvm` without attributes to move the EVM to that last-known block. Safe and final keep their current values (EVM.hs:1385-1419).
  - More than one unknown: batch-fetch them into the candidate store via `getPayloadsForConsensusPayloads` (EVM.hs:1430-1432).
  - Then, sequentially for each unknown, run `getPayloadForContext` (EVM.hs:1532-1547). It first inserts any `EncodedPayloadData` carried in the evaluation context, then candidate store, then local DB, then the origin peer, then the P2P task queue (P2P.hs:240-313). After that it runs `validatePayload` (EVM.hs:1434-1468).
  - Finally `updateEvm target ctx plds` (EVM.hs:1472).
- `pruneCandidates` drops candidates below `latest - diameter` (EVM.hs:1481, :1506-1515).

### `updateEvm` (EVM.hs:960-1024)

- Maps the ConsensusState to an FCU state (EVM.hs:976-982).
- Empties `_evmPayloadId` before the call (EVM.hs:984).
- Calls FCUv3 with attributes when mining (EVM.hs:985).
- Only after FCU succeeds does it insert the new payloads into the validated DB (EVM.hs:990-991). It then writes the state and the new payload id atomically (EVM.hs:1003-1007).

### Catch-up model: hybrid

- Chainweb fetches each EVM `Payload` (header plus transactions/withdrawals/requests) over its own payload-provider P2P REST (`Rest.payloadClient` / `payloadBatchClient`, EVM.hs:527-528, :565-574), or decodes it from the evaluation context.
- When the payload has data, chainweb pushes it to reth with `engine_newPayloadV4` (EVM.hs:1641-1644). When it has only a header, no newPayload is sent, and the FCU makes reth fetch the block over devp2p. This is documented at EVM.hs:1264-1267 and :1460-1465; the FCU `SYNCING` branch polls `eth_syncing` (EVM.hs:700, :790-821).
- The sandbox runs reth with devp2p peers and bootnodes (compose.py:772-773, :790-793, :883-893), so both paths exist.

### Payload production

- Payload building is started by FCUv3 with attributes.
- The builder is reth's basic payload job. kadena-reth configures it with `keep_payload_jobs_alive()` and `nodeadline()` (section 6), so the job keeps rebuilding.
- The chainweb listener polls `engine_getPayloadV4` with the same payload id, throttled to about 1/s with bursts of 4 (EVM.hs:618-653). Each improved block is published as a new `NewPayload` with an incremented `_newPayloadNumber`.

### Rewinds and reorgs

- Chainweb never calls a "rewind" API. A reorg is just an FCU to the new head; the EVM headers for the target state come from the local DB (EVM.hs:240-263 explains why EVM headers are stored redundantly).
- Rewinding to an ancestor of reth's canonical head depends on reth flags (section 6).
- With the sandbox flags, an FCU to an ancestor without attributes returns VALID but leaves reth's head unchanged. This can happen on the catch-up path at EVM.hs:1418, or when mining is disabled.

### Validation gaps (observed)

- `validatePayload` ignores the evaluation context (`validatePayload p pld _ctx`, EVM.hs:1609-1646). It only calls newPayload. Nothing checks the following against the Chainweb context:
  - the miner-reward withdrawal (amount, address, index);
  - the timestamp rule;
  - `parentBeaconBlockRoot == parent Chainweb hash`;
  - that the fetched header's Merkle root equals the requested `BlockPayloadHash`.
- The single-payload fetch path keys the payload by the requested hash without recomputing it:
  - `getPayloadForContext` inserts candidates under `rh` (EVM.hs:1546, :1552);
  - `getPayload` returns whatever the peer served (P2P.hs:240-313);
  - `PayloadDb.tableInsert` stores under the caller's key (PayloadDB.hs:179-181).
- Only the batch path (`mkPayloadBatchClient`) re-keys by the computed `_pldRankedBlockPayloadHash` (EVM.hs:571-574).
- `EVM/HeaderDB.hs` is dead code: no module imports it (grep), so the per-header DB from the original design is unused.

## 3. EVM BlockPayloadHash derivation

### What is hashed

- `computeBlockPayloadHash h = BlockPayloadHash $ MerkleLogHash $ computeMerkleLogRoot h` (Header.hs:405-406).
- The `HasMerkleLog ChainwebMerkleHashAlgorithm ChainwebHashTag Header` instance (Header.hs:684-790) has 21 header entries and an empty body (`MerkleLogBody Header = Void`, Header.hs:710).

### Leaf encoding

- Every entry derives via `RlpMerkleLogEntry tag` (Header.hs:621-679; ReceiptsRoot at Receipt.hs:480-481).
- `toMerkleNode = InputNode . putRlpByteString` (Utils.hs:308-319): the leaf input is the RLP encoding of the field.
- `toMerkleNodeTagged` prepends the tag as a 2-byte big-endian word: `buildByteString $ BB.word16BE tag <> BB.byteString bs` (Crypto/MerkleLog.hs:482-493).
- merkle-log hashes a leaf as `H(0x00 || input)` and an inner node as `H(0x01 || left || right)`. `leafTag = [0]`, `nodeTag = [1]` (merkle-log@864f21c src/Data/MerkleLog/Internal.hs:279-285, :287-316).
- H is SHA-512/256 (`type ChainwebMerkleHashAlgorithm = Sha2_512_256`, MerkleUniverse.hs:77; 3.2.1 spelled it `SHA512t_256`, the same algorithm).
- So each leaf is `SHA512_256(0x00 || tag_u16_be || RLP(field))`.

### Tree shape

- Built by `merkleRoot` (Root.hs:46-131 at 864f21c): a stack fold that merges equal-size subtrees, then a final right-to-left reduce where `finalReduce (h0:h1:t) = merkleNode h1 h0`.
- For 21 leaves (16+4+1) the root is `node(T16(l0..l15), node(T4(l16..l19), l20))`. Each T is a perfect binary tree in leaf order.
- The root is not tagged: there is no MerkleRootTag hash over it (Crypto/MerkleLog.hs:597-598).

### Leaf order and RLP encoding of each field

- Order is from Header.hs:687-735. Tags are from MerkleUniverse.hs:188-209. RLP rules are from kadena-ethereum-bridge@96bff6b:
  - a scalar is the minimal big-endian byte string, and 0 is `0x80` (RLP.hs:189-199, :439-468);
  - `BytesN n` is an RLP byte string of exactly n bytes (Misc.hs:241-245);
  - `Timestamp` is `Word64` (Misc.hs:420-422).

| # | Field | Tag | RLP leaf payload |
|---|---|---|---|
| 0 | ParentHash | EthParentHashTag 0x0040 | `0xa0 ‖ 32 B` |
| 1 | OmmersHash | EthOmmersHashTag 0x0041 | `0xa0 ‖ 32 B`; constant `keccak(rlp([]))` (Header.hs:446-447) |
| 2 | Beneficiary | EthBeneficiaryTag 0x0042 | `0x94 ‖ 20 B` (Address = BytesN 20, Misc.hs:364-372) |
| 3 | StateRoot | EthStateRootTag 0x0043 | `0xa0 ‖ 32 B` |
| 4 | TransactionsRoot | EthTransactionsRootTag 0x0044 | `0xa0 ‖ 32 B` |
| 5 | ReceiptsRoot | EthReceiptsRootTag 0x0045 | `0xa0 ‖ 32 B`; instance lives in Receipt.hs:480-481 |
| 6 | Bloom | EthBloomTag 0x0046 | `0xb9 0x01 0x00 ‖ 256 B` (Misc.hs:516-518) |
| 7 | Difficulty | EthDifficultyTag 0x0047 | Natural, always 0, so `0x80` (Header.hs:454-455) |
| 8 | BlockNumber | EthBlockNumberTag 0x0048 | Natural |
| 9 | GasLimit | EthGasLimitTag 0x0049 | Natural |
| 10 | GasUsed | EthGasUsedTag 0x004a | Natural |
| 11 | Timestamp | EthTimestampTag 0x004b | Word64 scalar |
| 12 | ExtraData | EthExtraDataTag 0x004c | RLP byte string (≤ 32 B) |
| 13 | PrevRandao (Randao) | EthRandaoTag 0x004d | `0xa0 ‖ 32 B` (Utils.hs:238-240) |
| 14 | Nonce | EthNonceTag 0x004e | `0x88 ‖ 8 B`, all zero (Header.hs:462-463; Misc.hs:375-377) |
| 15 | BaseFeePerGas | EthBaseFeePerGasTag 0x004f | Natural (Header.hs:184-186) |
| 16 | WithdrawalsRoot | EthWithdrawalsRootTag 0x0050 | `0xa0 ‖ 32 B` |
| 17 | BlobGasUsed | EthBlobGasUsedTag 0x0051 | Natural |
| 18 | ExcessBlobGas | EthExcessBlobGasTag 0x0052 | Natural |
| 19 | ParentBeaconBlockRoot | EthParentBeaconBlockRootTag 0x0053 | `0xa0 ‖ 32 B`, the Chainweb parent block hash |
| 20 | RequestsHash | EthRequestsHashTag 0x0055 | `0xa0 ‖ 32 B` |

- Optional and post-fork fields: none are optional. The header type always carries the Cancun and Prague fields (Header.hs:351-357), the RLP decoder requires all 21 (Header.hs:580-606), and JSON parsing requires all of them (Header.hs:510-531).
- Consequently pre-Cancun or pre-Prague EVM headers cannot be represented. The chain specs therefore set `shanghaiTime`/`cancunTime`/`pragueTime = 0` (evm-genesis Main.hs:232-234).
- The EVM block hash is a separate value: `keccak256(RLP(list of the 21 fields))` (Header.hs:399-400, :551-578).
- Merkle header proofs per field: `headerProof @Field hdr` / `runHeaderProof` (Header.hs:422-437).

### Tags added in MerkleUniverse.hs relative to 3.2.1 (`git diff 3.2.1...origin/evm/main -- src/Chainweb/MerkleUniverse.hs`, +474 −9)

- `MinimalPayloadTag = 0x0035` (MerkleUniverse.hs:129, :185), for the Minimal payload provider.
- 22 Ethereum tags (MerkleUniverse.hs:132-153 for the constructors, :188-209 for the values):
  - EthParentHashTag 0x0040, EthOmmersHashTag 0x0041, EthBeneficiaryTag 0x0042, EthStateRootTag 0x0043, EthTransactionsRootTag 0x0044, EthReceiptsRootTag 0x0045, EthBloomTag 0x0046, EthDifficultyTag 0x0047, EthBlockNumberTag 0x0048, EthGasLimitTag 0x0049, EthGasUsedTag 0x004a, EthTimestampTag 0x004b, EthExtraDataTag 0x004c, EthRandaoTag 0x004d, EthNonceTag 0x004e, EthBaseFeePerGasTag 0x004f, EthWithdrawalsRootTag 0x0050, EthBlobGasUsedTag 0x0051, EthExcessBlobGasTag 0x0052, EthParentBeaconBlockRootTag 0x0053, **EthReceiptTag 0x0054**, EthRequestsHashTag 0x0055.
  - EthReceiptTag is not a header leaf. It tags an Ethereum `Receipt` (EIP-2718 encoding) as a Merkle universe member for SPV claims (Receipt.hs:483-484). So 22 tags but only 21 header leaves.
- No pre-existing tag value changed. Other changes in the diff:
  - `deriving (Show, Eq, Bounded, Enum)` (MerkleUniverse.hs:154);
  - a `Sing` singleton family and `fromTagVal`/`sTagVal` helpers;
  - the hash algorithm renamed from `SHA512t_256` (cryptonite) to `Sha2_512_256` (hashes package).

## 4. Miner reward through a withdrawal

- Construction (EVM.hs:1049-1056):
  - `_withdrawalValidatorIndex = 0`;
  - `_withdrawalIndex = int pheight + 1`, where `pheight = _latestHeight state` is the Chainweb height of the parent, so the index equals the new block's height and EVM block number (EVM.hs:1010);
  - `_withdrawalAmount = int reward`;
  - `_withdrawalAddress = addr`, the configured `minerAddress`, which is also `suggestedFeeRecipient`.
  - It was changed to "block height" in commit eb18ecd0 (2025-06-05).
- Reward value:
  - `_newBlockCtxMinerReward = blockMinerReward (height + 1)`, where height is the current head's height, i.e. the new block's height (Sync/WebBlockHeaderStore.hs:292-297).
  - `blockMinerReward h = MinerReward $ divideGStu s n`, with `s` the total-across-chains table value for the first table key ≥ h and `n = order (chainGraphAt h)` (MinerReward.hs:283-291).
  - Division uses banker's rounding: `round $ s % n` (MinerReward.hs:188-193). Heights past the table give `GStu 0` (MinerReward.hs:288).
- Units: `MinerReward { _minerReward :: GStu }` (MinerReward.hs:260). GStu is "1 KDA == 1e9 gstu … used to represent gas and withdrawals in the EVM" (MinerReward.hs:166-176).
  - The EL credits withdrawal `amount` in gwei, i.e. amount × 1e9 wei. So 1 GStu = 1 gwei = 1e9 Stu, since Stu is 1e-18 KDA (MinerReward.hs:99).
  - The amount is a `Word64` QUANTITY (EngineAPI.hs:305). The maximum reward 23045230000 fits (MinerReward.hs:257, :293-300).
  - The table-hash check is at MinerReward.hs:340-349. The precision rework is commit f8a6cf98 (2025-06-26, "Fix mining rewards for EVM provider and be more clear about precisions").
- Validation:
  - No check exists on received blocks. `validatePayload` discards the context (EVM.hs:1615).
  - `_evaluationCtxMinerReward` is computed (PayloadProvider.hs:393) but never read in EVM.hs (grep finds no use).
  - kadena-reth adds no consensus checks (section 6), so a peer-mined EVM block with an arbitrary withdrawal is accepted.
  - On the producer side, getPayload checks only blobs, height and block hash (EVM.hs:1179-1204).

## 5. EVM chain ids, chain specs, genesis

### Ethereum chain id = `EvmProvider n` in `_versionPayloadProviderTypes`

- evm-development (code 0x0000_000b): chains 20..24 map to `1789 - 20 + cid`, giving 1789..1793 (EvmDevelopment.hs:55-56, :197-200). Graph d4k4. Pact on 0..19, Minimal on 25..97.
- evm-testnet (0x0000_000a): chains 20..24 map to 5920..5924 (EvmTestnet.hs:56-57, :198-201).
- evm-development-pair (0x0001_000b): chain 1 is 1789, chain 0 is Pact (EvmDevelopmentSingleton.hs:61-62, :106-108).
- evm-development-singleton (0x0001_000c): chain 0 is 1789 (EvmDevelopmentSingleton.hs:114-115, :153-154).
- The tool also has bases for mainnet (5900) and testnet (5910), each with offset 20, so cid 20..24 maps to 5900..5904 and 5910..5914 (evm-genesis Main.hs:451, :472). Their allocations are `error "... TBD"` (Main.hs:452-454, :473-475), and no mainnet or testnet04 version declares an EvmProvider (grep).

### Pinned genesis block payload hashes

- They live in each version's `_genesisBlockPayload`.
- evm-development (EvmDevelopment.hs:97-102):
  - 20 `ylbiSj9QqDiV6uxvruCxKVWIpQ0RryJJWSfAhsoVl34`
  - 21 `TgyW8yFzZ0MXHlru39gg8vK3BuEBzbREvkMcogyUk10`
  - 22 `ZWV82vuXA_PPPK6j9uwzkX3rMbUy1xAjq33zbw-JKXI`
  - 23 `ba9y4BtyQJPNeQzbEyyIvD7ZYR0qMpRIFmjSD2hKmFc`
  - 24 `__mJBSF-n1SRgtp52X-kRTNzzzpXgSkd8WLhPdBjsSM`
- evm-testnet (EvmTestnet.hs:98-103):
  - 20 `WaNoJ17itOufUCumv0lj6OXC9PUFxITPlgHNc9wfPjk`
  - 21 `OLCBUaUhSJPIgzrZOUVLWRF2fcHR-GF3mLXrIyp-BL4`
  - 22 `uO7Z-HX0miQj9byBZmsGHRl1uzyp_pxcz3RWZrJH-Xw`
  - 23 `QwDXwhfUmv-H0ZY_V_GHxqaMc2m3gp0VBquH66SUZxg`
  - 24 `HMkFs_GR7Zrrgk56obxtVnR8B7UQwCffTvZ58RLtFgQ`
- pair chain 1: `Mpz2KloCngRUW3Q--WeNWOz_xSBGK_uVaFnqWVv4IwA` (EvmDevelopmentSingleton.hs:85).
- singleton chain 0: `j58y6G5KXAqWPPl-mG3nHiKh9vhd_xCqybC6cXjLnS4` (EvmDevelopmentSingleton.hs:133).
- These are what `checkExecutionClient` compares against (EVM.hs:613).
- The sandbox `devnet/chain-specs/payloads.json` on `evm/lars/update-development-version` lists exactly the five evm-development hashes above.

### Genesis creation time for EVM chains

- `BlockCreationTime (Time (secondsToTimeSpan 0x684c5d2a))`, which is 2025-06-13T17:17:30Z (EvmDevelopment.hs:73; EvmTestnet.hs:74).
- It equals the chain-spec `timestamp` (Main.hs:331, :410). Pact and Minimal chains use 2025-01-01.

### `EVM/Genesis.hs`

- Embeds base64url RLP genesis headers per version and chain (Genesis.hs:76-119).
- The only reference is a commented-out test (test/unit/Test/Chainweb/SPV/Argument.hs:101), so it is dead in production. The pinned hashes in Version are authoritative.
- Its doc comment shows an older header (timestamp 0x6490fdd2) (Genesis.hs:27-61).

### `cwtools/evm-genesis` (Main.hs)

- Usage: `evm-genesis <mainnet|testnet|evm-testnet|evm-development|evm-development-singleton|evm-development-pair>` (Main.hs:52-72).
- Writes `./chain-specs/<name>/chain-spec-<cid>.json` (Main.hs:74-78).
- Starts `docker run --rm -t -p <8545+cid> --volume=<spec>:/spec.json ghcr.io/kadena-io/kadena-reth:latest -q node --chain=/spec.json --http --http.addr=0.0.0.0 --http.port=<8545+cid> --http.api=eth,rpc`, retrying 20 times every 500 ms (Main.hs:104-136).
- Fetches block 0 (Main.hs:96-99, :142-147) and writes `payloads.json` with `{chainId, blockPayloadHash, blockPayload (b64url RLP header), evmPayloadHeader}` (Main.hs:82-91).
- Genesis hashes therefore depend on reth's genesis-state computation; the chain spec alone does not determine them without an EL.
- `baseSpecFile` (Main.hs:198-262):
  - `config.chainId = netId + cid - offset`;
  - all legacy forks at block 0, merge at 0, `terminalTotalDifficulty 0`;
  - `shanghaiTime`/`cancunTime`/`pragueTime = 0`;
  - `blobSchedule` with target and max 0 for both cancun and prague (so blobs are disabled);
  - `gasLimit 0x1c9c380` (30M), `extraData 0x`, zero mixHash, coinbase, nonce and difficulty.
  - System allocations in every spec:
    - chainweb-chain-id contract `0x9b02c3e2df42533e0fd166798b5a616f59dbd2cc` with code `0x5f545f526004601cf3` and slot 0 = cid (Main.hs:271-275);
    - the EIP-4788 beacon-root contract (Main.hs:284-287);
    - the EIP-2935 history contract (Main.hs:290-293).
  - EIP-7002 and EIP-7251 contracts are intentionally absent (Main.hs:295-299).
- evm-development allocations (Main.hs:325-388):
  - 20 dev accounts;
  - the X-chan redeem contract at `0x49eed2ac…85b6` with maximum balance. Its bytecode calls the chain-id contract and the EIP-4788 contract `0x0f3df6…beac02`, i.e. it reads the Chainweb parent hash stored by parentBeaconBlockRoot, and verifies a redeem-key signature;
  - the Create2 factory `0x4e59b448…956c` (added 2025-10-12, commit 5fdd76b5).
- evm-testnet allocations: three funded accounts plus the redeem contract (Main.hs:406-429).
- `chain-specs/evm-development-singleton/chain-spec-20.json` in the repo is stale: chainId 1789, timestamp `0x6490fdd2`, 21 allocs, no create2. The sandbox chain-spec-25.json has the same stale shape, unlike chain-spec-20..24 on that branch, which have `0x684c5d2a` and 25 allocs including create2.

## 6. kadena-reth: chainweb-facing interface only

### Pairing with evm/main bad4d1ae

- kadena-reth `main` @ `efd0465`, published as `ghcr.io/kadena-io/kadena-reth:sha-efd0465`.
  - The sandbox pins this tag on `main` and on `evm/lars/update-development-version` (compose.py:37 on both; devnet/docker-compose.yaml:188 on the evm branch).
  - evm-genesis uses `:latest` (Main.hs:123).
  - Checked anonymously against the ghcr registry API on 2026-12-05: `kadena-io/kadena-reth:latest` and `:sha-efd0465` both exist with the same digest `sha256:c905e645064b50f2d3c92275ba54a1d2a2823a4159cd3a18ec8ad392b9969b73`. The repo has 64 tags.
  - `ghcr.io/kda-community/kadena-reth` returns 403 (no public package). `kadena-io/evm-chainweb-node:latest` and `kadena-io/evm-devnet-chainweb-node:latest` exist (200). The `evm-chainweb-node:sandbox` tag that the evm sandbox branch references returns 404.
- Branch landscape (tips):
  - `jose/payload-provider` ddfdc0e (2025-09-09) and `jose/reth-1.8.1` e307593 (2025-10-02) are both ancestors of main.
  - `lars/update-reth-1.8.1` ae9d7f3 is the unmerged PR #10.
  - `edmund/persistent-payload-jobs` 1fdb8a0 (2025-06-10) holds the original custom payload builder (f999856 on main).
  - `lars/non-monotonic-updates` 2839343 / `lars/kadena-chains*` (2025-07-03) pin a patched reth 1.4.4, now superseded.
- reth dependency on main: `kadena-io/reth` rev `415e044` (Cargo.toml). `gh api compare paradigmxyz/reth v1.8.1...kadena-io:reth-payload-fork-1.8.1` shows 3 commits ahead and 0 behind, all payload-job changes:
  - 6c8f7e2b "Make deadlines for payload jobs optional";
  - f4136bfb "Allow configuring payload job keep-alive";
  - 415e044f "Use a fixed size circular buffer to implement max_payload_jobs".
  - Files touched: crates/payload/basic, crates/payload/builder, crates/node/builder/components/payload.rs.
  - No engine-tree or consensus patches. kadena-io/reth is archived.
  - The old FCU hack (kadena-io/reth 28a0e80d "force non-monotonic updates", `if true {` around payload-attribute handling on canonical ancestors) is not in the main pairing. reth 1.8.1 provides the flag instead.
- Payload-builder hookup (`src/custom_evm.rs:105-130` at main): `BasicPayloadJobGeneratorConfig::default().interval(conf.interval()).keep_payload_jobs_alive().nodeadline()`. Payload jobs never expire, which matches chainweb's repeated `getPayloadV4` polling of one payload id.

### CLI that chainweb deployments use (sandbox `devnet/compose.py:755-797` at main and the evm branch)

- `/app/kadena-reth node --datadir=/root/ethereum --chain=/config/chain-spec.json`
- `--engine.always-process-payload-attributes-on-canonical-head`
- `--authrpc.jwtsecret=/run/secrets/jwtsecret --authrpc.addr=0.0.0.0 --authrpc.port=8551`
- `--http --http.port=8545`, `--ws --ws.port=8546`, `--rpc.eth-proof-window=1024`
- p2p and discovery: `--port=30303+cid --discovery.port=30303+cid --disable-nat --nat=none --disable-dns-discovery`, plus `--bootnodes`/`--p2p-secret-key` for bootnodes
- `--engine.persistence-threshold=0 --engine.memory-block-buffer-target=0`
- `--metrics=0.0.0.0:9001`
- Not passed: `--engine.allow-unwind-canonical-header`.
- Chainweb is pointed at `http://<node>-evm-<cid>:8551/` (compose.py:197) with the same hex secret (compose.py:161, :198).

### Engine API coverage at reth v1.8.1

- The authrpc engine namespace includes `newPayloadV4`, `forkchoiceUpdatedV3` and `getPayloadV4`. The trait also has `getPayloadV5`, `getBlobsV1/V2` and `exchangeCapabilities` (upstream `crates/rpc/rpc-api/src/engine.rs@v1.8.1`, lines 67/109/162).
- The authrpc eth subset is `syncing`, `chainId`, `blockNumber`, `call`, `getCode`, `getBlockByHash`, `getBlockByNumber`, `getBlockReceipts`, `sendRawTransaction`, `getTransactionReceipt`, `getLogs` and `getProof` (same file, lines 254-305; implementation `crates/rpc/rpc/src/engine.rs@v1.8.1`:56-138). Every eth_* call chainweb makes over the engine context is served.
- Payload attributes:
  - PayloadAttributesV3 with withdrawals and parentBeaconBlockRoot is standard Cancun/Prague. Any 32-byte root is accepted and written to the EIP-4788 contract.
  - Withdrawals are credited as amount × 1 gwei.
  - prevRandao = 0 is accepted.
  - A timestamp that is not greater than the parent's is rejected with -38003, which chainweb logs (EVM.hs:764-783). Chainweb's `max(parent+1, ceil(cwParentTime))` satisfies the check by construction.
- FCU to a block that is already canonical but is not the head (upstream `crates/engine/tree/src/tree/mod.rs@v1.8.1`:1059-1095):
  - With `always_process_payload_attributes_on_canonical_head`, a request with attributes starts a payload build on that ancestor (lines 1065-1073). This is what chainweb needs to mine on a non-tip parent.
  - Without attributes, reth returns VALID and keeps its canonical head unless `--engine.allow-unwind-canonical-header` is set (lines 1081-1083). The sandbox does not set it.
  - So `updateEvm` with `Nothing` attributes on an ancestor (the catch-up path at EVM.hs:1418, or non-mining nodes) does not move reth's head back. A real rewind only happens when the next FCU targets a sibling branch.
- Unknown head: reth returns `SYNCING` and downloads the block over devp2p (mod.rs@v1.8.1:1117-1140). Chainweb handles that by polling `eth_syncing` (EVM.hs:790-821).
- kadena-reth adds no Chainweb-specific validation: no withdrawal or reward check, no timestamp-versus-Chainweb-time check, no beacon-root semantics. The chain spec is consumed as a standard reth genesis JSON through `EthereumChainSpecParser` (src/main.rs:9, :25).

## 7. EVM SPV

- Served endpoint: `GET .../chain/<target>/spv/chain/<srcChain>/height/<h>/transaction/<txIdx>/event/<eventIdx>`, returning `FakeEventProof` JSON (SPV/RestAPI.hs:71-81; handler SPV/RestAPI/Server.hs:84-135).
- Response body (`fakeEventProofProperties`, SPV.hs:190-222): `{"chain": <targetChain>, "object": base64url("SNAKEOIL"), "subject": <json>, "algorithm": "SHA512t_256"}`. There is no cryptographic proof: the "object" is a constant placeholder.
- The subject comes from the EVM provider's `getSpvProof` (EVM.hs:1717-1742):
  - it calls `eth_getLogs` for exactly block h (EVM.hs:1687-1698);
  - filters on `transactionIndex == txIdx` and takes the `eventIdx`-th log of that transaction (EVM.hs:1700-1715);
  - parses it as `CrosschainInitialized(uint32 indexed targetChainId, address indexed targetContractAddress, uint64 indexed crosschainOperationName, bytes crosschainData)` (EVM/SPV.hs:89-96).
  - topic0 must equal `0x9d2528c24edd576da7816ca2bdaa28765177c54b32fb18e2ca18567fbc2a9550` (EVM/SPV.hs:117-121, :135-136);
  - targetChain = last 4 bytes of topic1 as big-endian uint32; operation name = last 8 bytes of topic3 as big-endian uint64; targetContract = topic2 as Address32; sender = log address left-padded to 32 bytes; message = raw log data (EVM/SPV.hs:138-147; `toAddress32` Utils.hs:222-225).
  - Output JSON: `{origin:{chainId, contract, height, transactionIdx, eventIdx}, targetChainId, targetContract, operationName, data}` (EVM.hs:1728-1740).
  - Pact's `eventProof` is `error "not figured out yet"` (PayloadProvider/Pact.hs:106-107).
- Proof format defined but not served: `Chainweb.SPV.Argument` (and a near-duplicate `Chainweb.PayloadProvider.SPV`, both listed in chainweb.cabal:258, :270). A GADT of composable arguments, RLP-encoded as `[argTag u8, claimTag u16, rootTag u16, proof]`, with `ComposeArgument` as `[8, arg0, arg1]` (PayloadProvider/SPV.hs:368-459). The EVM-relevant pieces:
  - `EthReceiptArgument :: E.Proof -> Argument Receipt ReceiptsRoot`, tag 7. It is an Ethereum MPT proof whose key is `RLP(txIndex)` and whose value is the EIP-2718 receipt encoding (Receipt.hs:582-597; verified by `validateTrieProof`, PayloadProvider/SPV.hs:562-572).
  - `EthHeaderArgument :: MerkleProof -> Argument ReceiptsRoot root`, tag 6: a Chainweb Merkle proof from the ReceiptsRoot leaf (0x0045) to the BlockPayloadHash or BlockHash (PayloadProvider/SPV.hs:227-233, :419-425).
  - It composes with `BlockPayloadHashArgument` (tag 4) and `HeaderArgument` (tag 2) up to a Chainweb BlockHash (compose rules PayloadProvider/SPV.hs:471-499).
  - Merkle proofs are RLP `[claim(MerkleNodeType), trace(Natural), evidence]` (PayloadProvider/SPV.hs:342-353).
  - Only the unit test exercises this (test/unit/Test/Chainweb/SPV/Argument.hs:252-301). `eth_getBlockByReceipts`/`rpcReceiptTrieProof` are not wired into any endpoint.
- Receipt-root quirk: `fromRpcReceipt` uses `cumulativeGasUsed` for the receipt payload gas field, which is needed to reproduce receiptsRoot (Receipt.hs:522-534). TxStatus RLP is `0x01` for success and empty for failure (Receipt.hs:222-230).

## 8. Churn (`git log 3.2.1..origin/evm/main -- 'src/Chainweb/PayloadProvider/EVM*'`)

- 77 commits: Lars Kuhtz 56, Edmund Noble 21. Totals are +7151 lines across 12 new files.
- By month: 2024-11: 1, 2024-12: 4, 2025-01: 9, 2025-02: 3, 2025-03: 7, 2025-04: 7, 2025-05: 13, 2025-06: 17, 2025-07: 1, 2025-09: 5, 2025-10: 9, 2026-10: 1 (ab8c9fb5 "Fix warnings").
- Milestones:
  - d50a7252 2024-11-19 Cancun EL header;
  - a09e66df 2024-12-23 provider module;
  - 1af85c09 2025-01-28 mocked SPV for EVM events;
  - 2c974c67 2025-04-18 SPV arguments;
  - 86d43872 2025-04-29 Pectra header (requestsHash);
  - 843ceb8b/45bb7d0d 2025-05-30 newPayloadV4;
  - 49e69e83 2025-05-31 store execution payloads in consensus;
  - eb18ecd0 2025-06-05 withdrawalIndex = block height;
  - e673635e 2025-06-20 poll eth_syncing instead of FCU;
  - 9d81b831 2025-06-23 stop comparing and fetching safe;
  - f8a6cf98 2025-06-26 GStu miner rewards;
  - af4579f4 2025-06-26 fee consistency check disabled again;
  - 47561c68 2025-06-26 evm-development and evm-testnet genesis update;
  - 081a833e 2025-09-30 forkinfo sync refactor;
  - 727781ca/16dfe717 2025-10-05 batch prefetch from origins;
  - 5fdd76b5 2025-10-12 create2 factory in genesis.
- The full list is in a scratch file of the research run (regenerate with `git log` over the pinned range).

## Corrections to the prior claim

- Methods: correct (FCUv3, newPayloadV4, getPayloadV4, JWT HS256 with `iat` only). The provider also calls `eth_chainId`, `eth_getBlockByNumber`, `eth_syncing` and `eth_getLogs`, all on the JWT authrpc port. No `exchangeCapabilities`.
- parentBeaconBlockRoot: it is the raw 32-byte Chainweb parent block hash (SHA-512/256 Merkle root), not a beacon-chain value.
- Withdrawal index: `withdrawalIndex = parentHeight + 1`, i.e. the new block's height. validatorIndex is 0. The amount is the per-chain GStu reward `round_banker(total(h)/order(graph))` with h = new height. The reward is never validated on receipt.
- Tags: there are 22 Eth tags (0x0040..0x0055), but the header Merkle log has 21 leaves. EthReceiptTag 0x0054 is not a header leaf; it tags receipts for SPV. RequestsHash is the 21st leaf with tag 0x0055.
- Leaf encoding: each leaf is `SHA512_256(0x00 ‖ tag_u16_be ‖ RLP(field))`, the root over the leaves is untagged, and the tree shape is 16+4+1.
- Also new: MinimalPayloadTag 0x0035.
