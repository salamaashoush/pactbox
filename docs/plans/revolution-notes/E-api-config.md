# E. REST/P2P APIs, mining API, config schema and CLI flags (Revolution, PR #49 + #52/#53/#55)

Source prefixes used below:

- `EVM:` = `~/Workspace/kadena-refs/chainweb-node-evm` (detached at bad4d1ae, origin/evm/main)
- `321:` = `git -C ~/Workspace/kadena-refs/chainweb-node show 3.2.1:<path>`
- `R52:` = `show origin/evm/ranges:<path>` (ff81c045, PR #52)
- `B53:` = `show origin/evm/base64:<path>` (58ca6940, PR #53, based on evm/ghc_9_14)
- `RS:` = `~/Workspace/kadena-rs/crates`
- All JSON produced via aeson `Value` has sorted keys (aeson is built `+ordered-keymap`, R52:cabal.project.freeze:19). `toEncoding`/`pairs` instances keep declaration order. Noted per item.

## 1. Route inventory

### 1.1 Service API composition

- 3.2.1 service API = health + backup + `/info` + Pact service API (all chains) + mining + cut GET + payload servers + header DB servers (`hash`, `header`, `block`, `*/branch`) + `block/updates`+`header/updates` stream; SPV API commented out ("AFAIK currently not used"). 321:src/Chainweb/RestAPI.hs:370-386 (SPV comment at :376, Pact at :374).
- EVM service API: health + backup + `/info` + mining + **SPV API now mounted** + cut GET + `fold payloads` (per-provider servers, which now also carry the Pact `/pact/api/v1/*` server) + header DB servers + `header/updates` only. EVM:src/Chainweb/RestAPI.hs:353-368 (SPV at :358). The `PayloadBatchLimit` argument is accepted but unused (`_pbl`, :353); the limit is applied inside each provider's server instead.
- Pact service API is no longer a separate argument; it is built per chain in the Pact provider branch of `withPayloadProviderResources` and concatenated into the chain's service server: EVM:src/Chainweb/Chainweb/ChainResources.hs:410-424. Consequence: `/pact/api/v1/*` and all payload routes exist only for chains whose provider is configured. On evm/main the default config enables no Pact or EVM provider (EVM:src/Chainweb/Chainweb/Configuration.hs:150-155), so a default-config node serves no `/pact` routes and no Pact payload routes at all; disabled chains get `ProviderResources DisabledPayloadProvider Nothing Nothing` (ChainResources.hs:427, :452).
- Header DB service routes are now served for every chain in the version (`ifoldMap` over `ChainMap BlockHeaderDb`), not only the intersection with payload DBs as in 3.2.1 (321:src/Chainweb/BlockHeaderDB/RestAPI/Server.hs:386; EVM:src/Chainweb/BlockHeaderDB/RestAPI/Server.hs, `someBlockHeaderDbServers`).
- Middleware unchanged (timestamp, node version header, CORS on service). EVM:src/Chainweb/RestAPI.hs:163-195.

### 1.2 P2P API composition

- 3.2.1 P2P: cut + payload (old Pact API, batch limit `p2pPayloadBatchLimit = 0`, 321:src/Chainweb/Payload/RestAPI.hs:89-90) + P2P header DB + mempool servers (all chains) + peer servers for `cut` and every `chain/<c>/mempool` network + `GET /config`. 321:src/Chainweb/RestAPI.hs:218-232; 321:src/Chainweb/Chainweb.hs:777-783, :839.
- EVM P2P: cut + `fold payloads` (per-provider P2P servers) + P2P header DB + mempool servers + peers + `/config`. EVM:src/Chainweb/RestAPI.hs:206-219. But:
  - `mempoolsToServe = mempty` (EVM:src/Chainweb/Chainweb.hs:640-642) and `memP2pPeersToServe = []` (:649-651). **All mempool P2P routes are gone**: `POST chain/<c>/mempool/{insert,member,lookup,getPending}` and `GET/PUT chain/<c>/mempool/peer`. The sync client is a stub that errors: `"Chainweb.Chainweb.MempoolSyncClient.mempoolSyncClient: only supported for pact service which is currently disabled"` (EVM:src/Chainweb/Chainweb/MempoolSyncClient.hs:60-61), and nothing calls it.
  - New per-chain peer routes `GET/PUT /chainweb/0.0/<v>/chain/<c>/peer` (network id `ChainNetwork c`) for every chain with a configured provider: `payloadP2pPeersToServe` (EVM:src/Chainweb/Chainweb/ChainResources.hs:547-554) appended at EVM:src/Chainweb/Chainweb.hs:692-695. The peer DB behind them is the node's single peer DB (Chainweb.hs:318, passed at :287-300). The payload P2P client node itself still uses `CutNetwork` (ChainResources.hs:183, :236). Path shape from EVM:src/Chainweb/RestAPI/Utils.hs:318-320.
  - Peer PUT/GET handlers unchanged in behaviour (`"Invalid hostaddress: "` 400), EVM:src/P2P/Node/RestAPI/Server.hs (diff only drops the version argument).

### 1.3 Block / header routes

- Removed from service API: `GET chain/<c>/block` (paged `BlockPage`, `{"header":<object header>,"payloadWithOutputs":...}` items) and `POST chain/<c>/block/branch`. 321:src/Chainweb/BlockHeaderDB/RestAPI.hs:471-501 (types), :504-512 (`BlockHeaderDbApi`); EVM:src/Chainweb/BlockHeaderDB/RestAPI.hs:471-476 (`BlockHeaderDbApi` = hash, headers, header, hash/branch, header/branch). Handlers deleted (321:src/Chainweb/BlockHeaderDB/RestAPI/Server.hs `blocksHandler`, `branchBlocksHandler`). After removal, a GET to `.../block` falls through to servant 404.
- Removed stream: `GET /chainweb/0.0/<v>/block/updates`. EVM:src/Chainweb/BlockHeaderDB/RestAPI.hs:516-521 (commented with "FIXME: the block API endpoint should be part of the payload provider. Consensus has no access to the payload data"). 3.2.1 had both (321:...RestAPI.hs:558-560; server `blockStreamHandler cdb True :<|> blockStreamHandler cdb False`, 321:...Server.hs:403).
- `/header/updates` event (SSE, event name `BlockHeader`, data `encode (toJSON hu)` so keys sorted): EVM:src/Chainweb/BlockHeaderDB/RestAPI/Server.hs:330-339.
  - 3.2.1 data: `{"header":{...object header...},"powHash":"<hex>","target":"<hex>","txCount":<n>}` (and `/block/updates` additionally `"payloadWithOutputs"`), 321:src/Chainweb/BlockHeaderDB/RestAPI.hs:523-541.
  - EVM data: `{"header":{...},"powHash":"<hex>","target":"<hex>"}`; `txCount` and `payloadWithOutputs` removed from the type, and `FromJSON` no longer reads them. EVM:src/Chainweb/BlockHeaderDB/RestAPI.hs:488-514.
  - `powHash` = big-endian hex (`BS.reverse`), unchanged on evm/main (EVM:...Server.hs:333). See #53 below: double reverse there.
  - Config gate moved: `chainweb.headerStream` → `chainweb.serviceApi.headerStream` (section 4).
- Object-encoded header parsing now rejects a foreign `chainwebVersion`: `"invalid chainwebversion. expected <v>, got <w>"` (EVM:src/Chainweb/BlockHeader/Internal.hs:1086-1093). 3.2.1 accepted any known name via `lookupVersionByName`. JSON shape of headers unchanged (`chainwebVersion` now from `implicitVersion`).
- 404 body for unknown header key unchanged in content: `{"key":...,"reason":"key not found"}` (built with `object`, sorted). EVM:...BlockHeaderDB/RestAPI/Server.hs `checkKey`/`headerHandler`.

### 1.4 Payload routes

Per provider, both APIs (EVM:src/Chainweb/Chainweb/ChainResources.hs):

- Minimal: P2P = new API, limit 20 (:155-168); service = new API, limit `serviceApi.payloadBatchLimit` (:248-261, :335-336).
- Pact: P2P = new API **then** old Pact API, both limit 20 (:216-220); service = old Pact API **then** new API, limit `serviceApi.payloadBatchLimit` (:263-280). Comment: "we keep around the old payload server too for Pact to avoid breaking consumers" (:263).
- EVM: P2P and service = new API only (:438-450).

New API (EVM:src/Chainweb/PayloadProvider/P2P/RestAPI.hs):

- `GET /chainweb/0.0/<v>/chain/<c>/height/<h>/payload/<BlockPayloadHash>` → `'[JSON, OctetStream]` `PayloadType p` (:195-203).
- `POST /chainweb/0.0/<v>/chain/<c>/payload/batch`, request body **JSON only** (`ReqBody '[JSON] BatchBody`), response `'[JSON, OctetStream]` `PayloadBatchType p` (:218-225). Body = `[{"height":<h>,"hash":"<b64url payload hash>"}, ...]` via `JsonRanked "hash"` (:141-143; EVM:src/Chainweb/Ranked.hs:122-141, parse error label `Ranked BlockPayloadHash`). "The query may return any number (including none) of the requested payload data. Results are returned in any order." (:213-217).
- `ServicePayloadGetApi` (`payload/<hash>?height=`) is defined (:170-185) but not served by any server.
- Types/encodings (:279-341): Minimal → `Minimal.Payload`, batch `[Minimal.Payload]`, octet batch = word32le count + encoded payloads; Pact → `Pact.PayloadData`, batch `Pact.PayloadDataList` (same JSON as old `payload/batch`); EVM → `EVM.Payload` (execution header), batch `PayloadList`, octet = RLP. `p2pPayloadBatchLimit = 20 -- FIXME` for all three.
- Handlers (EVM:src/Chainweb/PayloadProvider/P2P/RestAPI/Server.hs): GET miss → 404 JSON `{"key":"<hash>","reason":"key not found"}` (:83-88); batch with limit 0 → 404 JSON string `"payload batch limit is 0"` (:103); effective batch limit `min (p2pPayloadBatchLimit @p) batchLimit` i.e. at most 20 even on the service API (:104-108); missing entries silently dropped (`catMaybes`).

Old Pact API (moved to EVM:src/Chainweb/Pact/Payload/RestAPI.hs, unchanged apart from module path): `GET payload/<hash>[?height=]`, `GET payload/<hash>/outputs[?height=]`, `POST payload/batch`, `POST payload/outputs/batch`, body either `["hash",...]` or `{"heights":[...],"hashes":[...]}` (:137-151), `"Invalid payload batch body"` otherwise (:151).

Route collision (inference from servant-server 0.20.3 semantics, EVM:cabal.project.freeze:377-380; not run): both Pact servers define `POST chain/<c>/payload/batch` with `ReqBody '[JSON]`. `SomeServer <>` is `:<|>` in argument order (EVM:src/Chainweb/RestAPI/Utils.hs:460-462). A JSON body that the first alternative cannot decode fails with a fatal 400 rather than falling through. Therefore:
- Service API, Pact chains: old handler first; the new `[{"height","hash"}]` body is rejected 400 by the old parser (it expects an array of hashes). The new batch route is unreachable for Pact on the service API.
- P2P API, Pact chains: new handler first; old bodies `["hash",...]` and `{"heights","hashes"}` are rejected 400. The old batch route is unreachable on P2P (it was limited to 0 in 3.2.1 anyway, which returned 404 `"payload batch limit is 0"`; that 404 no longer happens).
- The GET routes do not collide (`payload/<hash>` vs `height/<h>/payload/<hash>`).

### 1.5 Cut API

- Routes unchanged: `GET /chainweb/0.0/<v>/cut[?maxheight=]`, `PUT /chainweb/0.0/<v>/cut` (P2P), GET also on service. EVM:src/Chainweb/CutDB/RestAPI/Server.hs (diff is signature-only). PUT without origin still `"Cut is missing an origin entry"` 400.
- `CutHashes` JSON (EVM:src/Chainweb/Cut/CutHashes.hs):
  - `hashes` entries now `RankedBlockHash`, rendered `{"height":..,"hash":..}` exactly like the removed `BlockHashWithHeight` (EVM:src/Chainweb/BlockHash.hs:334-351). Unchanged on the wire.
  - `instance` is checked on parse: `"incorrect version: expected <v>, but got <w>"` (CutHashes.hs:336-343). 3.2.1 used `fabricateVersionWithName` and accepted anything (321:...CutHashes.hs:352).
  - **`payloads` value type changed**: 3.2.1 `HashMap BlockPayloadHash PayloadData` (JSON objects `{"transactions","minerData","transactionsHash","outputsHash","payloadHash"}`, 321:...CutHashes.hs:273, 321:src/Chainweb/Payload.hs:1192-1218); EVM `HashMap BlockPayloadHash EncodedPayloadData` = unpadded base64url string of provider bytes (CutHashes.hs:253; EVM:src/Chainweb/PayloadProvider.hs:605-621). The local `_cutHashesLocalPayload` is `EncodedPayloadOutputs` (CutHashes.hs:264) but never serialised. Cut sync sends `cutToCutHashes (Just p)` without payloads (EVM:src/Chainweb/CutDB/Sync.hs, `syncSession`), so this matters only for peers that attach payloads.
- Cut catch-up step size used by the client `GET cut?maxheight=` raised 100 → 500 (321:src/Chainweb/CutDB/Sync.hs:84 → EVM:src/Chainweb/CutDB/Sync.hs:88, with "FIXME ... does not work on current mainet").

### 1.6 SPV

- Pact service SPV routes commented out of `PactServiceApi`: `POST chain/<c>/pact/spv`, `POST chain/<c>/pact/spv2`, `POST chain/<c>/pact/spv/eth` (EVM:src/Chainweb/Pact/RestAPI.hs:203-208; handlers commented at EVM:src/Chainweb/Pact/RestAPI/Server.hs:150-162 and the `spvHandler`/`spv2Handler`/`ethSpvHandler` bodies). They now 404. 3.2.1: 321:src/Chainweb/Pact/RestAPI.hs:222-226. `validateRequestKey` (`"Request Key ... has incorrect hash of length ..."`) is deleted with them.
- SPV API mounted on the service API for every chain (EVM:src/Chainweb/RestAPI.hs:358; servers EVM:src/Chainweb/SPV/RestAPI/Server.hs:183-190). Only one route is in `SpvApi` (EVM:src/Chainweb/SPV/RestAPI.hs:91-94):
  - `GET /chainweb/0.0/<v>/chain/<target>/spv/chain/<source>/height/<h>/transaction/<txIdx>/event/<eventIdx>` → `'[JSON] FakeEventProof` (:72-81).
  - The 3.2.1 test-only routes `spv/chain/<src>/height/<h>/transaction/<i>` and `.../output/<i>` are gone or commented (:54-59 output route defined but not in `SpvApi`).
- Response JSON (`pairs`, declaration order) EVM:src/Chainweb/SPV.hs:190-221:
  `{"chain":<target chain id number>,"object":"U05BS0VPSUw","subject":<provider value>,"algorithm":"SHA512t_256"}`. `"object"` is `encodeB64UrlNoPaddingText "SNAKEOIL"`: the "proof" carries no Merkle evidence.
- Only the EVM provider implements it (`eventProof = getSpvProof`, EVM:src/Chainweb/PayloadProvider/EVM.hs:1655). Pact: `eventProof = error "not figured out yet"` (EVM:src/Chainweb/PayloadProvider/Pact.hs:107); Minimal: `error "Chainweb.PayloadProvider.Minimal.eventProof: not implemented"` (EVM:src/Chainweb/PayloadProvider/Minimal.hs:355). The handler only catches `PayloadSpvException`, so these `error`s escape to warp's default 500. A source chain outside the version hits `providers ^?! atChain scid` (partial, 500).
- EVM `subject` (EVM:src/Chainweb/PayloadProvider/EVM.hs:1717-1740), built with `object` so keys sorted when encoded:
  `{"data":"0x<hex message>","operationName":<uint64>,"origin":{"chainId":<source>,"contract":"0x<32-byte left-padded sender>","eventIdx":<j>,"height":<h>,"transactionIdx":<i>},"targetChainId":<n>,"targetContract":"0x<32 bytes>"}`. Logs come from `eth_getLogs` for the single block `h` (EVM.hs:1687-1698), filtered by transaction index; event index is within the transaction (EVM.hs:1700-1715). Topic 0 must be `0x9d2528c24edd576da7816ca2bdaa28765177c54b32fb18e2ca18567fbc2a9550` (`CrosschainInitialized(uint32,address,uint64,bytes)`), else `UnsupportedEventType` (EVM:src/Chainweb/PayloadProvider/EVM/SPV.hs:118, :136); fewer than 4 topics → `InvalidEvent ... "expected at least four topics but got N"` (:153). Target chain decoded from topic 1 via `mkChainId` at the source height.
- Error mapping (EVM:src/Chainweb/SPV/RestAPI/Server.hs:103-126), body = plain text `renderPayloadSpvException` (EVM:src/Chainweb/PayloadProvider.hs:918-943), each followed by `encodeToText XEventId` = `{"eventIndex":j,"height":h,"transactionIndex":i}` (sorted, :963-969):
  - `InvalidBlockHeight` 404 `"The chain has not yet produced a block a the requested height. ..."`
  - `InvalidTransactionIndex` 404 `"A transaction with that index can not be found in the block. ..."`
  - `InvalidEventIndex` 404 `"An event with that index can not be found in the transaction. ..."`
  - `UnsupportedEventType` 422 `"The event type is not supported by the protocol. ..."`
  - `InvalidEvent` 422 `"The event is invalid. <xevent>. <msg>"`
  - `ProofPending` 404 `"The proof is not yet available on the target chain. <xevent>. Current target chain height: <h>"` (never raised: the target-header check is commented out, Server.hs:120-122)
  - Disabled provider on source chain: 404 `"disabled payload provider on chain"` (Server.hs:125-126).
  No status/content-type header is set for these text bodies beyond servant defaults (`err404 { errBody = msg }`).
- `Chainweb.PayloadProvider.SPV` (700 lines, `Argument`/`runArg`/`compose`) and `Chainweb.SPV.Argument` are not imported by any `src/` module, only by `test/unit/Test/Chainweb/SPV/Argument.hs`; they are a proof-argument library, not wired to any route.

### 1.7 `/info`

- New field `nodePayloadProviders :: ChainMap Value` (EVM:src/Chainweb/RestAPI/NodeInfo.hs:78, :103-113), derived from the **version** (`_versionPayloadProviderTypes`), not from config, so disabled chains are still listed:
  - Pact: `{"type":"pact"}`
  - EVM: `{"ethChainId":<n>,"type":"eth"}` (sorted)
  - Minimal: `{"type":"parked"}`
- `NodeInfo` uses `deriving anyclass ToJSON`, so encoding goes through `Value`: top-level keys sorted, `nodePayloadProviders` lands between `nodePackageVersion` and `nodeVersion`; its object keys are chain ids as text sorted lexicographically (`"0","1","10",...`) (`ChainMap` ToJSON = HashMap via ToJSONKey, EVM:src/Chainweb/ChainId.hs:307-308).
- Production versions: Mainnet/Testnet04/Testnet06/Development/RecapDevelopment all `onAllChains PactProvider` (EVM:src/Chainweb/Version/Mainnet.hs:248, Development.hs:88, RecapDevelopment.hs:154, Testnet04.hs:228, Testnet06.hs:132); evm-* versions use `onChains` (EvmDevelopment.hs:197, EvmDevelopmentSingleton.hs:106/:153, EvmTestnet.hs:198).

### 1.8 `GET /config` (P2P)

Same endpoint, new masking (EVM:src/Chainweb/RestAPI/Config.hs:59-63): Minimal `redeemAccount` → `""`, every Pact `miner` → `null`, every EVM `minerAddress` → `null`, every EVM `engineJwtSecret` → 64 zeros. 3.2.1 cleared `mining.coordination.miners` and `mining.nodeMining.miner`. Output follows the new config schema (section 4). R52 adapts the lenses to `traversed . _MinimalConfig/_PactConfig/_EvmConfig` (R52:src/Chainweb/RestAPI/Config.hs, +6/-4).

### 1.9 Unchanged

`/health-check` (no diff to RestAPI/Health.hs), backup API (`make-backup`, `check-backup/<name>`, signature-only diff, EVM:src/Chainweb/RestAPI/Backup.hs), header/hash paging and branch routes and their error texts.

## 2. Pact service API

Types (EVM:src/Chainweb/Pact/RestAPI.hs:77-125): `send` (pact-core `SendRequest`/`SendResponse`, :113), `poll?confirmationDepth=` (:107-111), `listen` (:115), `local?preflight=&signatureVerification=&rewindDepth=` (:117-123). Wire shapes of `send` are unchanged: pact-core `SendRequest` wraps `SubmitBatch {"cmds": NonEmpty}` and `SendResponse` wraps `RequestKeys` (pact-5 @72f42760 `pact-request-api/Pact/Core/Command/Server.hs:167-186`, `Client.hs:296-302`).

### /send (EVM:src/Chainweb/Pact/RestAPI/Server.hs:217-270)

- Every command is now parsed with `Pact.parseCommand` before mempool validation (:240-256). On any failure the whole batch is refused, 400 `text/plain`:
  `One or more transactions has invalid Pact code: Transaction at index <i> has invalid Pact code: <msg>[, Transaction at index <j> ...]` where `<msg>` is the on-chain error message (`_peMsg . pactErrorToOnChainError`), e.g. `ParseError: Expected: [')']` (test pin EVM:test/unit/Chainweb/Test/Pact/RemotePactTest.hs:424, :498, :608).
- 3.2.1: payload JSON decode failure gave `"reading JSON for transaction failed: <aeson err>"` (321:src/Chainweb/Pact/RestAPI/Server.hs:273); Pact parse failure surfaced from mempool validation as `InsertErrorPactParseError` inside `"One or more transactions were invalid: Transaction <hash> at index <i> failed with: <InsertError show>"` (:293). The "reading JSON" branch is gone (payload decode errors now also come back through the parse path).
- Validation failure text unchanged: `"One or more transactions were invalid: Transaction <hash> at index <i> failed with: <err>"` (EVM:...Server.hs:262-270).

### /poll (EVM:...Server.hs:276-290, internalPoll :560-660)

- Result metadata changed (`enrichCR`, :650-656): 3.2.1 `{"blockHash","blockHeight","blockTime","prevBlockHash"}` (321:...Server.hs:702-708); EVM `{"blockHash","blockHeight","blockPayloadHash"}` (test pin RemotePactTest.hs:1156-1163). `blockTime` and `prevBlockHash` gone.
- Badlisted tx result `PactOnChainError` type `"TxFailure"` → `"EvalError"`, message unchanged `"Transaction is badlisted because it previously failed to validate."` (:644-645; 321 :695).
- Lookup uses `throwIfNoHistory`, which is `error "missing history"` (EVM:src/Chainweb/Pact/Backend/Types.hs:158-160): a NoHistory lookup is a 500.

### /listen (EVM:...Server.hs:295-327)

- No longer waits on the cut DB for new blocks; it polls every 1 s (`threadDelay 1_000_000`, :316) until found or until the 180 s timer (`defaultTimeout = 180 * 1000000`, :326) → 504 (:315). 3.2.1 also returned 504 immediately if the chain was absent from the cut (321:...Server.hs:342, :349, :366).

### /local (EVM:...Server.hs:332-380)

- Code is parsed up front with `Pact.parseCommand` (both with and without `signatureVerification=none`). Parse failure: **400 `application/json;charset=utf-8`** body = `PactOnChainError` encoded `{"callStack":[],"type":"SyntaxError","message":"<msg>","info":<info>}` (field order of pact-5 @72f42760 `pact/Pact/Core/Errors.hs:1918-1926`, type mapping :1942-1948; `setErrJSONPact`, EVM:src/Chainweb/RestAPI/Utils.hs:174-178; `mkParseError`, Server.hs:361).
- 3.2.1: payload JSON decode errors were 400 text `"Validation failed: <err>"` (321:...Server.hs:392); Pact parse errors were **200** with a `CommandResult` whose result is the parse error (321:src/Chainweb/Pact/PactService.hs:864-885). So the change is 200-with-error-result → 400-JSON-error, not text → JSON.
- `try` on `PactException` with 400 `"Execution failed: ..."` (321 :397) removed; exceptions now escape (500).
- New: rewind depth beyond history → 500 text `"No block exists at the given rewind depth"` (:357). `"Metadata validation failed: ..."` 400 unchanged (:354).
- `LocalResult` encodings keep keys `preflightResult`, `preflightWarnings`, `preflightValidationFailures`, `"Transaction timed out"` (EVM:src/Chainweb/Pact/Types.hs:306-346). `/local` metadata (`blockHeight`, `blockTime`, `prevBlockHash`, `publicMeta`) unchanged (test pin RemotePactTest.hs:911-925).

### Mempool P2P

API types unchanged (moved to `Chainweb.Pact.Mempool.*`), but not served at all (section 1.2). Config moved into each Pact provider (`mempoolP2p`, section 4).

## 3. Mining API

### Routes (EVM:src/Chainweb/Miner/RestAPI.hs:44-52)

- `GET /chainweb/0.0/<v>/mining/work` — no query parameter, no body (3.2.1 `?chain=<cid>` and `ReqBody '[PactJson] Miner`, 321:src/Chainweb/Miner/RestAPI.hs:47-51). Clients still sending them are ignored by servant.
- `POST mining/solved` (`application/octet-stream` body, `'[JSON] NoContent`) and `GET mining/updates` (octet-stream 4-byte chain id body, SSE `Raw`) unchanged in shape.

### /mining/work (EVM:src/Chainweb/Miner/RestAPI/Server.hs:64-71; EVM:src/Chainweb/Miner/Coordinator.hs:548-693)

- Response: `encodeMiningWork` = chain id (word32le) + hash target (32 bytes) + `_miningWorkBytes` (EVM:src/Chainweb/Cut/Create.hs:325-340). Work bytes are `workSizeBytes` = header size − 32 on non-hashed-adjacent versions and `baseSize + 36*3 + 2 − 32` (286 bytes) under `hashedAdjacentRecord` (EVM:src/Chainweb/BlockHeader/Internal.hs:1323-1330). Layout details belong to the header notes.
- Removed checks: 503 `"Too many work requests"` (coordination `limit`) and 403 `"Unauthorized Miner: <id>"` (miner not in `coordination.miners`) (321:src/Chainweb/Miner/RestAPI/Server.hs:81-92). Any client gets work.
- Chain choice (`randomWork`, Coordinator.hs:548-646): pick a random start index `randomRIO (0, n)`, walk chains in index order from there; take the first chain whose parent state exists, is not already solved, and has a payload in the cache for that parent (`awaitWorkReady`, :578-591). Creation time = node clock at selection. No client chain preference anymore (3.2.1 `ChainChoice` `Suggestion`, coord321 `work`).
- If no chain is ready: wait up to `staleMiningStateDelay = 2_000_000` µs (:682-683) for any chain, then `error "Chainweb.Miner.Coordinator.randomWork: timeout while waiting for work to become ready. {\"blocked\":[...],\"cut\":...,\"stale\":[...]}"` (:631-633, :662, :677-680) → HTTP 500 from warp's default handler. 3.2.1 blocked indefinitely (`newWorkForCut` retry loop with stall logs every 10 s/60 s).
- A chain whose provider is disabled raises `error "payload provider disabled on chain <cid>, which is illegal for miners"` when reached in the walk (:586-590) → 500. With the evm/main default config (no Pact/EVM providers) every non-Minimal chain is disabled.
- Miner identity: no longer per request. Rewards go to the provider's configured identity: Pact `miner` (`--chain-<c>-pact-mining-public-key`, k: account, EVM:src/Chainweb/PayloadProvider/Pact/Configuration.hs:60-69, :89, :108); EVM `minerAddress` (`--chain-<c>-evm-miner-address`, EVM:src/Chainweb/PayloadProvider/EVM.hs:144-147, :162); Minimal `redeemChain`/`redeemAccount` (EVM:src/Chainweb/PayloadProvider/Minimal.hs:128-175). Pact with `miner: null` (the default) produces no payloads (EVM:src/Chainweb/Pact/PactService.hs:262, :648); EVM without `minerAddress` warns "payload production is disabled" (EVM.hs:187-190).
- Pact `Miner` JSON gains an alternative form `{"account":..,"guard":<pact-core guard>}` beside `{"account","predicate","public-keys"}` (EVM:src/Chainweb/Miner/Pact.hs, diff).
- Target fork: `_coordTargetFork` = `pred (max 1 forkNumber)` when `targetForkOverride`, else the version's fork number (Coordinator.hs:396-399).

### Payload cache and refresh

- Per-chain `PayloadCache` keyed by `(Parent RankedBlockHash, hash)`, depth = graph diameter at `maxBound` height (Coordinator.hs:121-129; EVM:src/Chainweb/Miner/PayloadCache.hs:15-40 rationale, :90). Payloads are inserted on demand from `latestPayloadSTM` when work is requested (Coordinator.hs:586-588; commit 2f6c1d90a "Insert payloads on-demand instead of from the stream").
- Consensus decides when providers produce payloads (`syncToBlock` with a new-block context), not the coordinator (PayloadCache.hs:15-19).
- Refresh: the 3.2.1 `mining.coordination.payloadRefreshDelay` (default 15 s, 321:src/Chainweb/Miner/Config.hs:224) is gone; the Pact provider refreshes its block in progress every `_pactBlockRefreshInterval = Micros 5_000_000` hard-coded (EVM:src/Chainweb/Chainweb/ChainResources.hs:373; loop at EVM:src/Chainweb/Pact/PactService.hs:780).
- Coordination event loop re-reads the cut at least every 1 s (Coordinator.hs:485).

### /mining/solved (Server.hs:76-98; Coordinator.hs:289-355, :736-750)

- Decode errors unchanged: 400 `"Decoding error: <e>"`, 400 `"Unexpected encoding exception"`.
- `decodeSolvedWork` now reads fixed offsets (time 8-15, parent 16-47, adjacents hash 126-157, payload hash 190-221, chain 222-225, nonce 278-285) instead of decoding a full header (EVM:src/Chainweb/Cut/Create.hs:542-570; 321:src/Chainweb/Cut/Create.hs:387-388).
- **Behaviour change**: `solve` → `updateForSolved` catches every failure (orphaned/older parent set, already solved, missing payload in cache, `InvalidSolvedHeader "Invalid POW hash"`) and only logs it (Coordinator.hs:299-355; :336 catches `InvalidSolvedHeader`). Nothing throws `NoAsscociatedPayload` any more (defined :701, never thrown). So the server's 404 `"No associated Payload"` and 400 `"Invalid solved work: <msg>"` branches (Server.hs:90-95) are unreachable: every decodable submission returns 204. 3.2.1 returned 404 for an unknown payload hash and 400 for an invalid solved header (coord321 `solve` :435-441, `publish` :310-313).

### /mining/updates (Server.hs:143-267)

- Same event names: `New Cut` (work outdated) and `Refreshed Block` (newer payload for same parents), plus close after `updateStreamTimeout` × jitter 0.9-1.1 (default 240 s, EVM:src/Chainweb/Miner/Config.hs:178).
- Removed the concurrent stream limit and its 503 `"No more update streams available currently. Retry later."` (321:...Server.hs:277-283, default 2000). Removed `WorkRegressed`.
- New trigger semantics: an event fires when the chain's parent state is vacated/populated/changed (`New Cut`) or when a different latest payload appears for the same parents (`Refreshed Block`) (Server.hs:158-201). 3.2.1 compared primed blocks per miner (tx count, parent header).

## 4. Configuration and CLI

### 4.1 Top-level `chainweb.*` keys

3.2.1 order (ToJSON, 321:src/Chainweb/Chainweb/Configuration.hs:472-497) vs EVM (EVM:src/Chainweb/Chainweb/Configuration.hs:631-646). `--print-config` output is YAML from aeson `Value`, so keys print alphabetically either way (example in PR #52 body); ToJSON order does not show.

Removed from `chainweb`: `headerStream`, `reintroTxs`, `mempoolP2p`, `gasLimitOfBlock`, `logGas`, `minGasPrice`, `pactQueueSize`, `preInsertCheckTimeout`, `allowReadsInLocal`, `fullHistoricPactState`, `onlySyncPact`, `syncPactChains`, `moduleCacheLimit`, `enableLocalTimeout` (321 :476-496).
- Moved into each Pact provider entry: `reintroTxs`, `mempoolP2p`, `gasLimitOfBlock`, `logGas`, `minGasPrice`, `preInsertCheckTimeout`, `allowReadsInLocal`, `fullHistoricPactState`, `enableLocalTimeout` (EVM:src/Chainweb/PayloadProvider/Pact/Configuration.hs:97-142).
- Dropped outright: `pactQueueSize` (no Pact queue), `moduleCacheLimit`, `onlySyncPact`.
- Renamed: `syncPactChains` → `syncChains` (Configuration.hs:564, :641) — parsed, printed, and **never read** (the only consumer is commented out at EVM:src/Chainweb/Chainweb.hs:402-409).
- `headerStream` → `serviceApi.headerStream` (Configuration.hs:407, :420, :429, :438).

Added to `chainweb`: `payloadProviders` (4.3), `pruning: {command: prune|force-prune|prune-dry-run}` default `prune` (Configuration.hs:518-541; values EVM:src/Chainweb/BlockHeaderDB/PruneForks.hs:103-115, error `"HasTextRepresentation DoPrune: invalid DoPrune value ..."`; runs hourly with `safeDepth`, EVM:src/Chainweb/Chainweb.hs:374-380), `backgroundJobsPoolSize: null` (Natural ≥ 1, `"background jobs pool size must be at least 1"`, default `max 1 (capabilities div 2)`, Configuration.hs:568, :586-590, :628; EVM:node/src/ChainwebNode.hs:330-332).

Kept: `chainwebVersion`, `cuts`, `mining`, `p2p` (no diff to P2P/Node/Configuration.hs), `throttling`, `reorgLimit`, `serviceApi`, `readOnlyReplay`, `backup`.

`cuts` (Configuration.hs:346-385):
- removed `pruneChainDatabase` (`none|headers|headers-checked|full`, legacy bool) and `fastForwardBlockHeightLimit` (321 :217, :225, :241, :255);
- added `initialCutFile: null`;
- `fetchTimeout` default 3_000_000 → **4_125_000** µs (321 :233 → EVM :369, commit ad9fa17a0);
- `initialBlockHeightLimit` kept, but behaviour changed: with it set (or `initialCutFile` set) `startCutDb` rewinds and returns `Left`, and the node stops after syncing providers (`RewoundToCut`, EVM:src/Chainweb/CutDB.hs:433-459; EVM:src/Chainweb/Chainweb.hs:369-372; EVM:node/src/ChainwebNode.hs:314). 3.2.1 continued running from the limited cut. Both also enable unlimited initial rewind (Chainweb.hs:335-337).
- `initialCutFile` is **never read**: its only uses are the `isNothing`/`isJust` checks (CutDB.hs:434; Chainweb.hs:330, :337; ChainwebNode.hs:352). The help text ("use the cut in the given file as the initial cut", Configuration.hs:384-385) is not implemented.

`readOnlyReplay: true` now aborts: `error "Chainweb.Chainweb.withChainwebInternal: pact replay is not supported"` (EVM:src/Chainweb/Chainweb.hs:411-414). `reorgLimit` unchanged (default `defaultReorgLimit`, passed to providers as `RewindLimit`, Chainweb.hs:298).

`serviceApi` (Configuration.hs:391-454): `port` 1848, `interface` `*`, `validateSpec` false, `payloadBatchLimit` 1000 (`defaultServicePayloadBatchLimit`, now effectively capped at 20 for the new payload routes, 1.4), `headerStream` false (new).

`mining` (EVM:src/Chainweb/Miner/Config.hs): `coordination` keeps `enabled` (false), `updateStreamTimeout` (240), `targetForkOverride` (false) (:141-192); removed `limit` (1200), `miners` ([]), `updateStreamLimit` (2000), `payloadRefreshDelay` (15000000) (321 :200-224). `nodeMining` keeps `enabled`; removed `miner` (321 :286). The validation `"In-node Mining is enabled but no miner id is configured"` is gone.

Node level (`ChainwebNodeConfiguration`): removed `resetChainDatabases` / `--reset-chain-databases` (321:node/src/ChainwebNode.hs:143, :151, :161). Logging options now under a "Logging" option group (EVM:node/src/ChainwebNode.hs:157). Telemetry backends `MiningStats`, `ReintroducedTxsLog`, `PactQueueStats` dropped, `PruneStats` added (ChainwebNode.hs diff). Tx-failure logs dropped when `initialCutFile`/`initialBlockHeightLimit`/`readOnlyReplay` is set (ChainwebNode.hs:352-356).

Version validation now also allows `evm-development`, `evm-development-singleton`, `evm-development-pair` as development versions (Configuration.hs:592-604).

### 4.2 Provider sub-configs

Pact (`type: pact`), EVM:src/Chainweb/PayloadProvider/Pact/Configuration.hs:97-142: `reintroTxs` true, `mempoolP2p` `{enabled: true, configuration: {maxSessionCount, sessionTimeout, pollInterval}}` (defaults 6 / 300 / 30 per the PR #52 example), `gasLimitOfBlock` 150000 (StableEncoding), `logGas` false, `minGasPrice` 1e-8, `preInsertCheckTimeout` default, `allowReadsInLocal` false, `fullHistoricPactState` true, `enableLocalTimeout` false, **new** `miner` null, `databaseDirectory` null (falls back to the node's pact dir, ChainResources.hs:377-379), `genesisPayload` null (used only if the version has none, ChainResources.hs:392). A configured gas limit above the version maximum is clamped with a warning (ChainResources.hs:351-367).

EVM (`type: evm`), EVM:src/Chainweb/PayloadProvider/EVM.hs:159-218: `engineUri` `http://localhost:8551`, `engineJwtSecret` 64 hex zeros (JSON text without `0x`, EVM/EngineAPI.hs:1343-1348), `minerAddress` null. Validation only warns (default URI, default secret, no miner address) (EVM.hs:175-193). The full `FromJSON EvmProviderConfig` requires all three keys (EVM.hs:202-206); the update parser makes them optional (:208-212).

Minimal (evm/main key `default`; R52 `type: minimal`), EVM:src/Chainweb/PayloadProvider/Minimal.hs:128-160: `redeemChain` 0, `redeemAccount` `""` (`invalidAccount`, Minimal/Payload.hs:136-137).

### 4.3 `payloadProviders` at bad4d1ae

Type `PayloadProviderConfig {minimal, pact :: ChainMap, evm :: ChainMap}` (Configuration.hs:138-155). Default: Minimal default config, no Pact, no EVM.

JSON (Configuration.hs:181-245):
- Output: `{"default": <minimal>, "chain-<c>": {<provider fields>, "type": "pact"|"evm"}, ...}` (`tag` inserts `"type"`).
- Input keys: `default` updates the Minimal config; every other key must be `chain-<decimal>`, errors `"failed to parse chain key: \"<k>\""`, `"failed to parse chain value: <e>"`, `"trailng garabage when parsing chain value: \"<x>\""` (sic, :216-222). Value `null` disables the chain's **Pact** entry only; an EVM entry survives `null` (bug, :230). Object needs `"type"`; `"pact"`/`"evm"` updates the existing entry or the default (merge), other → `"unknown payload provider type: \"<x>\""` (:232-245).
- Validation: a provider type that does not match the version's type for the chain fails with `"Wrong payload provider type configuration for chain <cid>. Expected <T> but found Pact|EVM"` (:157-179).

CLI (Configuration.hs:257-305), for chain ids 0..100 (hidden except chain 0):
- `--enable-chain-<c>-pact`, `--disable-chain-<c>-pact`, `--enable-chain-<c>-evm`, `--disable-chain-<c>-evm` (disable wins).
- Per-chain Pact options (`prefixLongCid` = `--chain-<c>-...`, EVM:src/Chainweb/ChainId.hs:335-359): `--{enable,disable}-chain-<c>-pact-tx-reintro`, `--{enable,disable}-chain-<c>-pact-mempool-p2p`, `--chain-<c>-mempool-p2p-max-session-count`, `--chain-<c>-mempool-p2p-session-timeout`, `--chain-<c>-mempool-p2p-poll-interval` (EVM:src/Chainweb/Pact/Mempool/P2pConfig.hs), `--chain-<c>-pact-block-gas-limit`, `--[no-]chain-<c>-pact-log-gas`, `--chain-<c>-pact-min-gas-price`, `--chain-<c>-pact-pre-insert-check-timeout`, `--[no-]chain-<c>-pact-allowReadsInLocal`, `--[no-]chain-<c>-pact-full-historic-pact-state`, `--chain-<c>-pact-enable-local-timeout <Bool>`, `--chain-<c>-pact-mining-public-key`, `--chain-<c>-pact-database-directory` (Pact/Configuration.hs:144-174). The `enable-`/`disable-` and `no-` forms are configuration-tools' `enableDisableFlag`/`boolOption_` conventions (assumed, not re-read here).
- Per-chain EVM options: `--chain-<c>-evm-uri`, `--chain-<c>-evm-jwt-secret`, `--chain-<c>-evm-miner-address` (EVM.hs:139-157).
- Minimal: `--default-redeem-chain`, `--default-redeem-account` (Minimal.hs:162-175).
- The EVM and Pact option groups for one chain are combined with `<|>` (Configuration.hs:265-271), i.e. alternatives.

### 4.4 `payloadProviders` at #52 (R52, PR body)

- `type PayloadProviderConfig = ChainRangesMap GenericProviderConfig`, `GenericProviderConfig = MinimalConfig | PactConfig | EvmConfig` (R52:src/Chainweb/Chainweb/Configuration.hs:133-140). JSON value `{"type":"minimal"|"pact"|"evm", ...}`; each entry is parsed against the provider's **default** (`parseJSON (Object o) <*> pure default`), so entries replace rather than merge (:176-182). Unknown type: `"Unknown provider type"`. `null` is not accepted (withObject).
- **Default is empty** (`mempty`, :144-146): with no `payloadProviders`, even Minimal chains are disabled (R52:src/Chainweb/Chainweb/ChainResources.hs, Minimal branch now `rangesLookup configs cid` with `_ -> DisabledPayloadProvider`). Helpers `defaultPayloadProviderConfigWithMinimal`/`WithPact` = `*` → that provider (:148-154); `genconf` asks "Would you like to enable automatic Pact providers (default: yes)?" (R52:cwtools/genconf/Main.hs). The `default` key of evm/main no longer exists (it would be parsed as a range and fail).
- Keys: chain-id range sets parsed by `Data.Range.Parser.parseRanges` from `range-1.0.0.0` (R52:src/Chainweb/ChainId.hs:472-480; R52:cabal.project.freeze:341). Syntax per PR #52 / Hackage docs: `*`, `a`, `a-b`, `a-`, `-b`, comma unions `0-11,13-`. Parse errors surface as `fail (show err)`. `ChainId` gained derived `Read`/`Enum` for this (ChainId.hs `deriving newtype (Show, Read, Enum, ...)`; note `Show` is now newtype-derived, so `sshow cid` in messages prints `0` rather than `ChainId' 0`).
- Output keys (ToJSON, ChainId.hs:461-470): ranges normalised to inclusive bounds and printed `a`, `a-b`, `a-`, `-b`, `*`, joined by `,`; disabling chain 12 from `*` prints `0-11,13-` (PR example).
- Precedence:
  - Within one JSON object the entries are kept in `KM.toList` order, i.e. lexicographic key order; lookup (`rangesLookup`, :456-458) and flattening (`toChainMap`, :447-451, `ChainMap <>` = left-biased `unionWith const`, ChainId.hs:293-294) take the **first** matching entry. So with `{"*": A, "0-19": B}` chains 0-19 get A (`*` sorts before digits). Overlap only warns: `"Overlapping Payload providers ranges: not fatal. Check config again though"` (Configuration.hs:200-202).
  - Across layers (defaults → config files → `--providers-config`), `FromJSON (ChainRangesMap a -> ChainRangesMap a)` is `new <> old`, and `<>` keeps all of `new` and subtracts `new`'s total range from `old` (ChainId.hs:388-392, :482-483). Later layer wins per chain, whole entry.
  - CLI: `pPayloadProviderDisable <*< pPayloadProviderConfig` (Configuration.hs:609): `--providers-config '<json>'` applied first, then `--disable-chain-<c>` removes chain c (`rangesMapRemove`), so disable wins (:184-197).
- Validation: per flattened chain over `lowestChainId..highestChainId` of the version, mismatched type → `"Wrong payload provider type configuration for chain <cid>. Expected <T> but found Minimal|Pact|EVM"` (:199-223); Pact validation is a no-op (R52:src/Chainweb/PayloadProvider/Pact/Configuration.hs `validatePactProviderConfig _ _ = pure ()`).
- CLI removed by #52: all per-chain provider flags of 4.3 (`--enable/disable-chain-<c>-{pact,evm}`, `--chain-<c>-pact-*`, `--chain-<c>-evm-*`, `--chain-<c>-mempool-p2p-*`, `--default-redeem-*`). Added: `--disable-chain-<c>` for `c` in `knownLowestChainId..knownHighestChainId` across all known versions (R52:src/Chainweb/Version/Registry.hs, `knownHighestChainId`), help `"disabled the payload provider for this chain"`, hidden except chain 0; `--providers-config <JSON>` (`"JSON config of providers"`).
- YAML pitfall: an unquoted `*:` key (as in the PR body example) is a YAML alias, not a string; it must be written `'*':`. Keys like `5` or `-5` are YAML numbers and become text keys after conversion.
- `cuts.initialBlockHeightLimit`, `readOnlyReplay`, `reorgLimit`, `serviceApi.payloadBatchLimit` in the PR's printed config are not new in #52; they exist at bad4d1ae (4.1).

### 4.5 CLI flag delta, 3.2.1 → bad4d1ae

Removed: `--header-stream` (→ `--[no-]service-header-stream`, Configuration.hs:453-455), `--[enable|disable]-tx-reintro`, `--[enable|disable]-mempool-p2p` and `--mempool-p2p-*`, `--block-gas-limit`, `--[no-]log-gas`, `--min-gas-price`, `--pact-queue-size`, `--pre-insert-check-timeout`, `--[no-]allowReadsInLocal`, `--[no-]full-historic-pact-state`, `--[no-]only-sync-pact`, `--sync-pact-chains` (→ `--sync-chains`, Configuration.hs:683-686), `--module-cache-limit`, `--enable-local-timeout`, `--prune-chain-database`, `--fast-forward-block-height-limit`, `--mining-public-key`, `--node-mining-public-key`, `--mining-request-limit`, `--mining-update-stream-limit`, `--mining-payload-refresh-delay`, `--reset-chain-databases` (321:src/Chainweb/Chainweb/Configuration.hs:532-590, :241, :255; 321:src/Chainweb/Miner/Config.hs:235-257; 321:node/src/ChainwebNode.hs:161).

Added: `--service-header-stream`, `--sync-chains`, `--initial-cut-file`, `--pruning-command`, `--background-jobs-pool-size` (Configuration.hs:692-694), the per-chain provider flags of 4.3, `--default-redeem-chain`, `--default-redeem-account`. Kept: `--chainweb-version/-v`, `--fork-upper-bound`, `--block-delay`, `--disable-pow` (dev only, :696-728), `--reorg-limit`, `--cut-fetch-timeout`, `--initial-block-height-limit`, `--[no-]read-only-replay`, mining `--[enable|disable]-mining-coordination`, `--mining-update-stream-timeout`, `--mining-target-fork-override`, `--[enable|disable]-node-mining`, P2P, backup, service, logging, `--database-directory`. `--help` now groups options ("P2P", "Cut Processing", "Service API", "Mining Coordination", "Backup", "Minimal Payload Provider", "EVM [only options for chain 0 are shown]", "Pact [only for chain 0 are shown]", "Pruning", "Logging").

## 5. PR #53 (base64/base16 libraries) user-observable changes

Packages: `base64-bytestring-kadena 0.1` → `base64 2.1 +simd`, `base16-bytestring` → `base16 2.0 +simd` (B53:cabal.project.freeze:50-55; B53:chainweb.cabal).

- `decodeB64UrlNoPaddingText` (every unpadded-b64url value: block hashes, payload hashes, cut ids, `EncodedPayloadData`, paging cursors, etc.) changes from pad-then-lenient-decode (321:src/Chainweb/Utils.hs:697-705) to `B64U.decodeBase64UnpaddedUntyped` (B53:src/Chainweb/Utils.hs:742-745). **Padded input is now rejected**: a trailing `=` gives `"Base64-encoded bytestring has invalid padding"` (base64-2.1 `src/Data/ByteString/Base64/URL.hs:245-260`, `Internal.hs:50`; vendored at `~/Workspace/vendor/base64`, tag 2.1). 3.2.1 accepted `"<43 chars>="` for a 32-byte hash (URL `decode` is `Don'tCare` padding in base64-bytestring 1.2, `~/Workspace/vendor/base64-bytestring/Data/ByteString/Base64/Internal.hs:147-151`; the kadena fork is assumed to match).
- Error texts change inside `Base64DecodeException`: `"invalid character at offset: N"` → `"invalid base64 encoding near offset: N"`, `"invalid padding at offset: N"` → `"invalid padding near offset: N"`; `"non-canonical encoding detected at offset: N"` and `"Base64-encoded bytestring has invalid size"` unchanged (base64-2.1 `Internal/W16/Loop.hs:99-109`; base64-bytestring-1.2.1.0 `Internal.hs:145-192`). The SIMD path defers errors to the scalar loop (`Internal/SIMD.hs:13`), so texts are the same with `+simd`.
- Bug: `/header/updates` `powHash` becomes `... . BS.reverse . BS.reverse . ...` (B53:src/Chainweb/BlockHeaderDB/RestAPI/Server.hs:333): the two reverses cancel, so `powHash` is emitted little-endian (byte-reversed) compared with 3.2.1 and evm/main.
- Encoders produce identical output (lowercase hex, unpadded b64url). `encodeB64Url` (padded) added; INLINE pragmas swapped between `encodeB64Url`/`encodeB64UrlText` (harmless) (B53:src/Chainweb/Utils.hs:728-736).
- Hex decode error text for EVM `HexBytes` JSON changes to base16's message (B53:src/Chainweb/PayloadProvider/EVM/Utils.hs:120-123); Hyperlane `decodeHex` now `"Base16 Decoding Error"`.
- Pact 4 SPV legacy error shims adjusted (B53:src/Chainweb/Pact4/SPV.hs:209-245); Pact 4 SPV routes are not served on the branch anyway.

## 6. PR #55

No REST, config or CLI changes (diffstat: Pact backend, checkpointer, BlockHistory migration, `PayloadProvider.hs` `Parent ForkNumber` fields; `git diff origin/evm/main...origin/evm/fix_fornumbers_spv_lookups --stat`). Its test edits only shift block heights in RemotePactTest.

## 7. Churn (3.2.1..origin/evm/main, commit counts)

- src/Chainweb/Miner/Coordinator.hs 33 (2025-01-18 .. 2026-10-10 cad18f538 "Fix tests"); src/Chainweb/Chainweb/Configuration.hs 24 (last 2026-10-18 ad9fa17a0 "Increase cut fetch timeout to 4.125s"); src/Chainweb/Chainweb/ChainResources.hs 22 (last 2026-11-02 677229585 "Start PP payload clients with each PP"); node/src/ChainwebNode.hs 22 (last 2026-10-19 4502efec9 "Merge master"); src/Chainweb/RestAPI.hs 12 (last 2026-10-19 ab8c9fb51 "Fix warnings").
- REST modules mostly settled in 2025: BlockHeaderDB/RestAPI/Server.hs 9 (last 2025-10-03), PayloadProvider/P2P/RestAPI.hs 8 (last 2025-10-05 727781ca0 "Prefetch payloads in batches from origins"), Pact/RestAPI/Server.hs 8 (last 2025-09-14), Miner/RestAPI/Server.hs 8 (last 2025-02-07), SPV/RestAPI/Server.hs 7 (last 2025-10-03; SPV route itself from 2025-01-28 1af85c09b "WIP on mocked up SPV for EVM Events"), NodeInfo.hs 7 (last 2026-10-19), Miner/PayloadCache.hs 5, Miner/Config.hs 6, Pact/Configuration.hs 6, RestAPI/Config.hs 4, CutHashes.hs 3, Miner/RestAPI.hs 1 (2024-12-23 9b314ff16).
- Recent 2026 commits touching this area: 7a0f68b91 "Use Chainweb.Scheduler for some background jobs" (2026-10-18), ad9fa17a0 (fetch timeout), cad18f538, 4502efec9, ab8c9fb51, 677229585.
- #52: 7 commits 752cc60ac..ff81c045b ("Use ranges for payload providers config", "Fix properly Exclusive bounds", "Better management of default configuration providers"). #53: 7 commits b11d892e6..beadf074e.

## 8. kadena-rs touch points (3.2.1 parity today)

- Service routes: RS:kda-chainweb-rest/src/routes.rs:150-195 (`block`, `block/branch`, `block/updates`, `pact/spv`, `pact/spv2`, `pact/spv/eth`, old payload routes; no `height/<h>/payload/<hash>`, no `spv/chain/...`), dispatch :260-357. `/info` without `nodePayloadProviders`: :404-476.
- P2P routes: RS:kda-chainweb-rest/src/p2p.rs:230-259 (mempool P2P routes and `chain/<c>/mempool/peer`, which the branch drops; no `chain/<c>/peer`; old payload batch limit 0 at :311-312).
- Header stream: RS:kda-chainweb-rest/src/updates.rs:215-237 emits `payloadWithOutputs`/`txCount`.
- Mining: RS:kda-chainweb-node/src/mining.rs:457 (`work`, `?chain=` at :485), :566 (`solved`), :586 (`updates`, 503 text :616), :940-1009 (503/403/404/400 texts the branch removes or makes unreachable).
- Config: RS:kda-chainweb-node/src/config/mod.rs:41-93 (`SUPPORTED` lists `chainweb.cuts.pruneChainDatabase`, `chainweb.headerStream`, `chainweb.mining.coordination.{limit,miners,payloadRefreshDelay,updateStreamLimit}`, `chainweb.mining.nodeMining.miner`, `chainweb.reintroTxs`, `chainweb.mempoolP2p.*`, `chainweb.gasLimitOfBlock`, `chainweb.minGasPrice`), :96-100 (miners accumulate across files; branch Pact `miner` is a single value per provider entry); defaults RS:kda-chainweb-node/src/config/defaults.yaml:11-102 (`fetchTimeout: 3000000`, `resetChainDatabases`, etc.); CLI RS:kda-chainweb-node/src/config/cli.rs:94-211 (`--mining-public-key`, `--mining-request-limit`, `--mining-update-stream-limit`, `--mining-payload-refresh-delay`, `--node-mining-public-key`, `--header-stream`, `--tx-reintro`, `--mempool-p2p*`, `--block-gas-limit`, `--min-gas-price`, `--prune-chain-database`).
