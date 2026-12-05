# D. Storage, migrations, compaction, pruning, standalone tools

Scope: kda-community/chainweb-node PR #49 (`evm/main`) and satellites #55, #57, #56, #54, against 3.2.1, mapped onto kadena-rs.

Reference prefixes used below:

- `evm:` = detached worktree `~/Workspace/kadena-refs/chainweb-node-evm` at `bad4d1ae` (evm/main).
- `3.2.1:` = `git show 3.2.1:<path>` in `~/Workspace/kadena-refs/chainweb-node`.
- `#55:` = `origin/evm/fix_fornumbers_spv_lookups` at `5f90227d`.
- `#57:` = `origin/evm/compaction` at `be71cdd4` (branched from #55, so it contains #55).
- `#56:` = `origin/push-vwszunmkpuvq` at `ea2ad591`.
- `kr:` = `~/Workspace/kadena-rs` at `ba76bec`.

Nothing here was executed; every behavioural claim is read from code. Claims marked "inferred" follow from code paths, not from a run.

## 1. Pact SQLite checkpointer schema

### File and location (unchanged)

- File name is still `pact-v1-chain-<cid>.sqlite` (`evm:src/Chainweb/Pact/Backend/Utils.hs:238-242`), directory `<db>/0/sqlite` (`evm:node/src/ChainwebNode.hs:166`). New per-chain override `--pact-database-directory` per chain (`evm:src/Chainweb/PayloadProvider/Pact/Configuration.hs:173`).
- Opened read-write with `SQLITE_OPEN_CREATE` (`evm:src/Chainweb/Pact/Backend/Utils.hs:233`).

### 3.2.1 BlockHistory (baseline)

`3.2.1:src/Chainweb/Pact5/Backend/ChainwebPactDb.hs:843-850`:

```sql
CREATE TABLE IF NOT EXISTS BlockHistory
(blockheight UNSIGNED BIGINT NOT NULL,
 hash BLOB NOT NULL,
 endingtxid UNSIGNED BIGINT NOT NULL,
 CONSTRAINT blockHashConstraint UNIQUE (blockheight));
```

In 3.2.1 `initSchema` runs inside a savepoint (`3.2.1:src/Chainweb/Pact5/Backend/ChainwebPactDb.hs:827-829`).

### evm/main: BlockHistory2 and ConsensusState

`initSchema` (`evm:src/Chainweb/Pact/Backend/ChainwebPactDb.hs:766-777`) creates, in order: ConsensusState, BlockHistory2, VersionedTableCreation, VersionedTableMutation, TransactionIndex, then the five `SYS:*` versioned tables. It no longer wraps itself in a savepoint; callers wrap it in `withTransaction` (`evm:src/Chainweb/Pact/PactService.hs:155-156`) or call it bare (`evm:src/Chainweb/PayloadProvider/Pact.hs:136`).

BlockHistory2, `evm:src/Chainweb/Pact/Backend/ChainwebPactDb.hs:796-802` (exact):

```sql
CREATE TABLE IF NOT EXISTS BlockHistory2
(blockheight UNSIGNED BIGINT NOT NULL,
 endingtxid UNSIGNED BIGINT NOT NULL,
 hash BLOB NOT NULL,
 payloadhash BLOB NOT NULL,
 CONSTRAINT blockHeightConstraint UNIQUE (blockheight),
 CONSTRAINT hashConstraint UNIQUE (hash));
```

- Differences from 3.2.1: table renamed; column order changed (endingtxid before hash); new `payloadhash BLOB NOT NULL`; new `UNIQUE (hash)` (3.2.1 had only `UNIQUE (blockheight)`, and named it `blockHashConstraint`).
- The comment at `evm:...ChainwebPactDb.hs:803` ("payload hash should really be NOT NULL but there may exist old databases without it") is stale: the DDL already says NOT NULL.
- `hash` = 32-byte block hash (`encodeBlockHash` = `encodeMerkleLogHash`, `evm:src/Chainweb/BlockHash.hs:149-150`).
- `payloadhash` = 32-byte `BlockPayloadHash` exactly as in the block header (`encodeBlockPayloadHash` = `encodeMerkleLogHash`, `evm:src/Chainweb/BlockPayloadHash.hs:93-94`). For a Pact chain this is the Pact payload hash from the header; the migration takes it from the RocksDB header (`evm:src/Chainweb/PayloadProvider/Pact/BlockHistoryMigration.hs:103-104`); normal block commit writes the payload hash it executed (`evm:...ChainwebPactDb.hs:715-721`).
- Writers (evm/main): Pact 5 commit `INSERT INTO BlockHistory2 ('blockheight', 'hash', 'payloadhash', 'endingtxid') VALUES (?,?,?,?);` (`evm:src/Chainweb/Pact/Backend/ChainwebPactDb.hs:721`); Pact 4 commit, same columns (`evm:src/Chainweb/Pact4/Backend/ChainwebPactDb.hs:858`). Pact 4 is still compiled (`evm:chainweb.cabal:396`) and still used for pre-`pact5` blocks (`evm:src/Chainweb/Pact/PactService.hs:245-249` genesis; `#55:src/Chainweb/Pact/PactService/Checkpointer.hs:307-336`).

ConsensusState (new), `evm:src/Chainweb/Pact/Backend/ChainwebPactDb.hs:782-791` (exact):

```sql
CREATE TABLE IF NOT EXISTS ConsensusState
(blockheight UNSIGNED BIGINT NOT NULL,
 hash BLOB NOT NULL,
 payloadhash BLOB NOT NULL,
 safety TEXT NOT NULL,
 CONSTRAINT safetyConstraint UNIQUE (safety)
 ON CONFLICT REPLACE);
```

- Holds exactly two rows, `safety = 'final'` and `safety = 'safe'`; inserts are upserts through `ON CONFLICT REPLACE` (`evm:src/Chainweb/Pact/Backend/Utils.hs:463-479`).
- "latest" is never stored: it is `SELECT blockheight, hash, payloadhash FROM BlockHistory2 ORDER BY blockheight DESC LIMIT 1` (`evm:src/Chainweb/Pact/Backend/Utils.hs:531-538`, reader `getConsensusState` at `:482-492`). Commit `ea3f0434` ("Stop maintaining a 'latest' in ConsensusState table").
- `getConsensusState` errors unless the table has exactly the two rows (`evm:...Utils.hs:485-492`); an empty table is fatal. Commit `41cb354b` once fell back to BlockHistory on an empty table; the migration now writes the rows instead (below).
- What "final"/"safe" mean is set by consensus: final = 4 * window width below the header (480 blocks with a 120-block window), safe = 6 * (diameter + 1) below (`evm:src/Chainweb/Sync/WebBlockHeaderStore.hs:205-237`); Pact stores what `syncToFork` is given (`evm:src/Chainweb/Pact/PactService.hs:535-559`, `:642`).

Unchanged tables (DDL byte-identical except error type): VersionedTableCreation (`evm:...ChainwebPactDb.hs:806-812` vs `3.2.1:src/Chainweb/Pact5/Backend/ChainwebPactDb.hs:852-858`), VersionedTableMutation (`:814-820` vs `:860-866`), TransactionIndex + `transactionIndexByBH` (`:822-831` vs `:868-877`), user/`SYS:*` versioned tables `(rowkey TEXT, txid UNSIGNED BIGINT NOT NULL, rowdata BLOB NOT NULL, UNIQUE (rowkey, txid))` + `<t>_ix ON (txid DESC)` (`:749-762` vs `:809-822`).

Query changes on unchanged tables: `doLookupSuccessful` now joins `BlockHistory2` and also returns `payloadhash` (`evm:src/Chainweb/Pact/Backend/Utils.hs:287-322`; 3.2.1 joined `BlockHistory`, `3.2.1:src/Chainweb/Pact/Backend/Utils.hs:341-342`). Rewind logic is the same with the table renamed (`evm:...Utils.hs:344-459`).

`docs/CheckpointerSchema.md` is not updated: still documents `CREATE TABLE BlockHistory` (`evm:docs/CheckpointerSchema.md:51-66`); `git diff 3.2.1 origin/evm/main -- docs` is empty.

### Migration algorithm (evm/main)

`evm:src/Chainweb/PayloadProvider/Pact/BlockHistoryMigration.hs`:

- When: at Pact provider start, `withPactPayloadProvider` runs `initSchema` (creating an empty BlockHistory2 and ConsensusState next to the old table), opens the chain's BlockHeaderDb from RocksDB, then `migrateBlockHistoryTable ... True` if `tableNeedsMigration` (`evm:src/Chainweb/PayloadProvider/Pact.hs:134-146`). RocksDB is a hard dependency of the migration (`Pact.hs:123-124`, "Temporary requirement").
- Trigger: `SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'BlockHistory';` (`BlockHistoryMigration.hs:155-165`). Presence of the old table is the only state flag.
- Restart/idempotence: counts both tables; if `count(BlockHistory2) <= count(BlockHistory)` it logs "Partial migration detected" and runs `DELETE FROM BlockHistory2` (outside any transaction) (`:66-71`). So every interrupted run restarts from scratch. (On a first run the condition is also true and deletes nothing.)
- Read: `SELECT blockheight, endingtxid, hash from BlockHistory ORDER BY blockheight,endingtxid ASC` streamed (`:73-78`).
- Chunking: `S.chunksOf 10_000`, each chunk in one `withTransaction` (`:80-86`); progress log per chunk (`:83-85`).
- Per row: decode hash, `lookupRanked bhdb height hash` in RocksDB (`:88-91`). Missing header: Warn "BlockHeader Entry missing ..." and the row is skipped, not inserted (`:92-101`, TODO "stop when there's a missing header? error if there's a gap?"). Present: `INSERT INTO BlockHistory2 (blockheight, endingtxid, hash, payloadhash) VALUES (?, ?, ?, ?)` with the header's payload hash (`:102-109`).
- Finish (`:119-140`): the final block is the last header actually migrated, or `genesisBlockHeader cid` if none (`:123-128`). With `cleanup = True`, in one transaction: `rewindDbTo cid sdb (Parent finalBlock)` (drops Pact state written after the highest migrated row, handling "Pact ahead of consensus", commit `e31a7739`), writes ConsensusState final = safe = (latest =) final block, and `DROP TABLE BlockHistory` (`:132-138`). Rewind/consensus/drop are atomic; the copy is not (but restarts are safe because the old table survives until that transaction commits).
- Genesis with an empty source: `rewindDbTo` on the genesis parent goes to `rewindDbToGenesis` (`evm:...Utils.hs:353-356`, `:370-387`), which wipes all Pact state. Harmless on a fresh database.
- `pact-replay` calls `withPactPayloadProvider` (`evm:cwtools/pact-replay/PactReplay.hs:136-140`), so pointing it at a 3.2.1 database migrates that database in place.
- `NOTE: THIS Module can be deleted after migration !!!` (`BlockHistoryMigration.hs:50`).

### #55 changes (ctxData)

- DDL (`#55:src/Chainweb/Pact/Backend/ChainwebPactDb.hs:799-807`), exact:

  ```sql
  CREATE TABLE IF NOT EXISTS BlockHistory2
  (blockheight UNSIGNED BIGINT NOT NULL,
   endingtxid UNSIGNED BIGINT NOT NULL,
   hash BLOB NOT NULL,
   payloadhash BLOB NOT NULL,
   ctxData BLOBL NOT NULL,
   CONSTRAINT blockHeightConstraint UNIQUE (blockheight),
   CONSTRAINT hashConstraint UNIQUE (hash));
  ```

  `BLOBL` is a typo; SQLite's affinity rules give any declared type containing "BLOB" BLOB affinity, so it behaves as BLOB. **Not nullable** (`NOT NULL`, no default).
- Encoding (`#55:src/Chainweb/Pact/Backend/Utils.hs:617-624`): `encodeHistoryCtx fn ct = putWord32le (_getForkNumber fn) >> encodeBlockCreationTime ct`. `encodeBlockCreationTime` = `encodeTime` = `putWord64le` of microseconds since the POSIX epoch (`evm:src/Chainweb/BlockCreationTime.hs:62-63`, `evm:src/Chainweb/Time.hs:139-140`, `:244-245`; decode reads it back as signed `Int64`, `Time.hs:147-148`). `ForkNumber` is `Word32` (`evm:src/Chainweb/ForkState.hs:119`). Total: **12 bytes** = u32 LE parent fork number ‖ i64 LE parent creation time (µs).
- Meaning: the row for height h stores the **parent's** fork number and creation time, i.e. the context block h was executed in. Commit writes `ctx ^. bctxParentForkNumber`, `ctx ^. bctxParentCreationTime` (`#55:...ChainwebPactDb.hs:722-725`). Migration reads the parent header from RocksDB (`#55:src/Chainweb/PayloadProvider/Pact/BlockHistoryMigration.hs:100-102`).
- Genesis (commit `8fcf01c0`): genesis row gets the genesis header's own fork number and the version's `genesisTime` for the chain (`#55:...BlockHistoryMigration.hs:96-98`). `genesisRankedParentBlockHash` now documents the ghost parent of genesis as having genesis height (`#55:src/Chainweb/BlockHeader/Internal.hs:667`).
- Missing parent (commit `cdf5ef73`): if the parent header is not in RocksDB the row is skipped with the same Warn as a missing header (`#55:...BlockHistoryMigration.hs:100`, helper `withLookupRanked` at `:146-157`); no crash.
- Readers: `lookupBlocEnvkWithHeight` = `SELECT hash, ctxData FROM BlockHistory2 WHERE blockheight = ?;` and `latestBlocEnv` = `SELECT blockheight, hash, ctxData FROM BlockHistory2 ORDER BY blockheight DESC LIMIT 1;` (`#55:src/Chainweb/Pact/Backend/Utils.hs:570-592`); used by `blockCtxFromHistory` for read-only rewinds (`/local` etc.) (`#55:src/Chainweb/Pact/PactService/Checkpointer.hs:100-131`).
- SPV header-oracle window: `rootHeight < currentHeight && rootHeight >= currentHeight - minBlockHistory` (`#55:...ChainwebPactDb.hs:264-268`).
- Defects in #55 as it stands (inferred, not run):
  - Pact 4 still inserts without `ctxData` (`#55:src/Chainweb/Pact4/Backend/ChainwebPactDb.hs:858`, called from `#55:src/Chainweb/Pact/PactService/Checkpointer.hs:333`). With `ctxData NOT NULL` that fails with a NOT NULL constraint error for every pre-`pact5` block, including mainnet/testnet genesis and any Pact 4 replay.
  - No ALTER/upgrade: a database already migrated by evm/main has a BlockHistory2 without `ctxData`; `CREATE TABLE IF NOT EXISTS` leaves it as is, and every new insert names `ctxData` (`:725`) and fails. Only a database still holding the 3.2.1 `BlockHistory` table migrates cleanly to the #55 shape.
  - #55's compaction still creates BlockHistory2 without `ctxData` and inserts without it (`#55:src/Chainweb/Pact/Backend/Compaction.hs:248`, `:510-516`); fixed in #57. #55 adds `CREATE UNIQUE INDEX IF NOT EXISTS BlockHistory_hash_unique_ix ON BlockHistory2 (hash)` to compaction's indexes.

### Other schema facts

- No other new SQLite tables. `PactState.excludedTables` (the list of non-user tables) on evm/main is `["BlockHistory2", "VersionedTableCreation", "VersionedTableMutation", "TransactionIndex"]` plus `CompactGrandHash`, `CompactActiveRow` (`evm:src/Chainweb/Pact/Backend/PactState.hs:93-97`); it omits `ConsensusState`, fixed in #57 (`#57:src/Chainweb/Pact/Backend/PactState.hs:96`). Consequence on evm/main (inferred): `compact` and `pact-diff` treat `ConsensusState` as a Pact user table (`PactState.hs:183`, `:296`) and run `SELECT rowkey, txid, rowdata FROM [ConsensusState] ...`, which fails.

## 2. RocksDB layout

Key format is unchanged: `<root ns>-<namespace components joined by '/'>$<key bytes>`, upper bound `...%` (`evm:libs/chainweb-storage/src/Chainweb/Storage/Table/RocksDB.hs:338-344`, `:620-634`). RocksDB directory `<db>/0/rocksDb` (`evm:node/src/ChainwebNode.hs:163`).

Unchanged namespaces and codecs (a 3.2.1 RocksDB is opened as is; there is no RocksDB migration code):

- Headers: `BlockHeader/<cid>/header`, key = ranked block hash (u64 BE height ‖ 32-byte hash), value = ranked header; `BlockHeader/<cid>/rank`, key = hash, value = u64 LE height (`evm:src/Chainweb/BlockHeaderDB/Internal.hs:284-297` vs `3.2.1:src/Chainweb/BlockHeaderDB/Internal.hs:226-236`). Only the Haskell API changed (`RankedBlockHeaderDb`, `withBlockHeaderDb` now `ResourceT`), not bytes.
- Pact payloads: module moved to `Chainweb.Pact.Payload.PayloadStore.RocksDB`, diff is the module name and imports only (`git diff -M 3.2.1:src/Chainweb/Payload/PayloadStore/RocksDB.hs origin/evm/main:src/Chainweb/Pact/Payload/PayloadStore/RocksDB.hs`). Namespaces `BlockPayloadIndex`, `BlockPayload2`, `BlockTransactions2`, `BlockPayload`, `BlockTransactions`, `BlockOutputs`, `BlockOutputs2`, `TransactionTree`, `TransactionTree2`, `OutputTree`, `OutputTree2` (`evm:src/Chainweb/Pact/Payload/PayloadStore/RocksDB.hs:41-124`). Nothing removed: block transactions and outputs are still stored for Pact chains. They are shared across chains (no chain id in the namespace), as in 3.2.1. `initializePayloadDb` (genesis payloads for all chains) is deleted from `PayloadStore.hs`; the Pact provider adds its own genesis payload when it runs genesis (`evm:src/Chainweb/Pact/PactService.hs:254-257`).
- Cuts: `CutHashes`, key = cut height BE ‖ block weight BE ‖ cut id, value = JSON (`evm:src/Chainweb/CutDB.hs:238-244`, identical to `3.2.1:src/Chainweb/CutDB.hs:237-243`). The JSON now holds `RankedBlockHash` (`height`/`hash`, same field names), `payloads` as `EncodedPayloadData`, and parsing rejects an `instance` other than the node's version (`git diff 3.2.1 origin/evm/main -- src/Chainweb/Cut/CutHashes.hs`). Cut pruning in the running node (`pruneCuts`, `_cutDbParamsAvgBlockHeightPruningDepth = 5000`) existed in 3.2.1 (`3.2.1:src/Chainweb/CutDB.hs:197`, `:376-384`); evm/main only adds an in-memory `CutPruningState` throttling when cuts are written/pruned (`evm:src/Chainweb/CutDB.hs:197-204`, `:438`).

New namespaces (all ranked keys use `encodeRanked` = u64 **BE** height ‖ item, `evm:src/Chainweb/Ranked.hs:74-77`):

- `BlockHeader/prune-job`: key empty, value = u64 LE resumption height ‖ u64 LE started-from height (`evm:src/Chainweb/WebBlockHeaderDB.hs:139-144`; `encodeBlockHeight` = `putWord64le`, `evm:src/Chainweb/BlockHeight.hs:75-76`).
- `BlockHeader/highest-pruned`: key empty, value = u64 LE height (`evm:src/Chainweb/WebBlockHeaderDB.hs:146-150`).
- `EvmHeader/<cid>/header`: key = ranked payload hash (u64 BE height ‖ 32 bytes), value = RLP Ethereum header (`evm:src/Chainweb/PayloadProvider/EVM/HeaderDB.hs:154-160`, `:191-203`).
- `EvmPayload/<cid>/payload`: key = ranked payload hash, value = RLP payload (`evm:src/Chainweb/PayloadProvider/EVM/PayloadDB.hs:153-159`, `:190-202`).
- `MinimalProvider/<cid>/payload`: key = ranked payload hash, value = `encodePayload` (binary) (`evm:src/Chainweb/PayloadProvider/Minimal/PayloadDB.hs:126-132`, `:166-179`).
- Each new DB inserts its genesis entry on init (`dbAddChecked`), so these tables appear in any database a Revolution node opens for a version with EVM/Minimal chains.
- The "consensus state"/"sync state" of the Pact provider lives in SQLite (`ConsensusState`), not RocksDB. EVM/Minimal providers keep consensus state in memory (`evm:src/Chainweb/PayloadProvider/EVM.hs:1416`); candidate payload caches are in-memory and pruned after each sync (`evm:src/Chainweb/PayloadProvider/Minimal.hs:556-577`, `evm:src/Chainweb/PayloadProvider/EVM.hs:1480-1510`).

## 3. Compaction and pruning

### Compaction on evm/main (`evm:src/Chainweb/Pact/Backend/Compaction.hs`)

- CLI (`:182-202`): `--chainweb-version` (default `mainnet01`), `--from`, `--to` (must not exist, `:363-368`), `--parallel`, `--log-dir` (required), `--compact-rocksdb` (off), `--no-compact-pact` (Pact on by default), `--compact-transaction-index` (off). Executable `compact` (`evm:cwtools/compact/Main.hs`).
- Target: `locateLatestSafeTarget` = min over chains of `MAX(blockheight) FROM BlockHistory2`, minus 1,000 on `mainnet`/`testnet04`, 0 otherwise (`:639-667`; queries `evm:src/Chainweb/Pact/Backend/PactState.hs:102`, `:109`). Same as 3.2.1.
- BlockHistory2: copies exactly the target row (`getBlockHistoryRowAt`, `SELECT blockheight, hash, payloadhash, endingtxid FROM BlockHistory2 WHERE blockheight = ?1`, `:600-614`; insert `:248`). Target table created without UNIQUE constraints and without ConsensusState (`:505-546`); indexes added afterwards (`:549-569`).
- TransactionIndex: all rows, or `blockheight >= target - 2000` with `--compact-transaction-index` (`:282-306`; `blockHeightKeepDepth = 2_000`, `:343-344`).
- User tables: latest row per key with `txid < endingtxid(target)` (`:408-498`).
- RocksDB (`:713-844`): copies all `CutHashes`; headers from `target - 2000 - minimumBlockHeaderHistory` (or from the first if the version has no SPV window) to the tip; payloads only for `height >= target - 2000`, via the Pact payload DB for every chain (`:742-743`, `:828-838`).
- Broken on evm/main (inferred): ConsensusState missing from `excludedTables` (section 1) makes user-table compaction hit `ConsensusState`; the compacted SQLite has no ConsensusState rows, so the node's `getConsensusState` errors (`evm:...Utils.hs:485-492`); `--compact-rocksdb` on a version with EVM/Minimal chains looks up a Pact payload for their headers and exits "Missing payload" (`:834-836`).

### #57 (`#57:src/Chainweb/Pact/Backend/Compaction.hs`), PR body "WIP", "Unit tests DON'T compile and Pass"

- Per-chain targets from the source's ConsensusState final height (`getFinalHeight`, `:261-262`); chains whose SQLite has no readable consensus state are dropped from the whole run (`:283-305`).
- Heights (`CompactionTarget`, `:244-250`; `getChainTarget`, `:283-300`), with F = final:
  - Pact user tables and VersionedTableMutation: F (`:367`, `:432-440`).
  - Headers and payloads (RocksDB): `F - 2000` (`finalHeightToCompactionHeight`, `:264-265`); every header from there to the tip is copied, and its Pact payload (`:848-888`). The old `minimumBlockHeaderHistory` back-off on headers is gone.
  - TransactionIndex (only with `--compact-transaction-index`): `F - ttlInBlocks`, `ttlInBlocks = 1_000_000 * defaultMaxTTLSeconds quot blockDelay(µs)` (`:267-273`), `defaultMaxTTLSeconds = 2 * 24 * 60 * 60` (`evm:src/Chainweb/Pact/Validations.hs:240-241`). With 30 s blocks: 172,800 / 30 = 5,760 blocks. Uses the version's single `_versionBlockDelay`, not per height. Without the flag the whole index is copied (`:397-401`).
  - BlockHistory2: from `F - minimumBlockHeaderHistory(parentForkNumber(F), F - 1)`, floored at genesis; genesis if the window is unlimited (`:275-300`). The window comes from `_versionSpvProofRootValidWindow` via `minimumBlockHeaderHistory` (`evm:src/Chainweb/Version/Guards.hs:359-368`) and the fork number from F's `ctxData`, so #57 depends on #55's column.
  - Cut DB: copied whole (`:810-824`), "No compaction (automatically done by the node at runtime)".
- BlockHistory2 copy: `SELECT blockheight, hash, payloadhash, endingtxid, ctxData FROM  BlockHistory2 WHERE blockheight>=?` in 10,000-row transactions (`:347-359`). No upper bound: rows above F (up to the tip) are copied.
- ConsensusState rebuild: target gets `CREATE TABLE IF NOT EXISTS ConsensusState` (same DDL, `:641-650`), then `updateConsensusState` sets final = safe = latest = `getLatestBlock` (highest BlockHistory2 row) (`:308-313`, `:361`).
- Inferred defect: BlockHistory2 keeps rows up to the tip and ConsensusState says the tip is final, but user tables hold state only up to `endingtxid(F)` (`:432-440`). A node restarted on the result believes it is at the tip with state from F, i.e. missing the writes of the last ~480 blocks. Unless the source was stopped with final = latest, the output is inconsistent.
- Inferred gap: EVM/Minimal chains have no Pact SQLite; `withChainDb` opens with CREATE (`#57:src/Chainweb/Pact/Backend/PactState.hs:154-157`), so the tool creates an empty `pact-v1-chain-<cid>.sqlite` in the **source** directory, gets no consensus state, and skips the chain, so its headers and payloads (EvmHeader/EvmPayload/MinimalProvider, and `BlockHeader/<cid>/*`) are not copied to the compacted RocksDB at all.
- Other: progress logging for user tables (`:564-619`); `--log-dir` optional, stderr otherwise (`:116-151`, `:214`); `ConsensusState` added to `excludedTables`.

### kadena-rs mapping

- `kr:crates/kda-chainweb-store/src/compact.rs:39-74`: `Retention { depth, pact, blocks, keep: 2_000, transaction_index: false }` mirrors 3.2.1. `compact_blocks` (`:214-243`) keeps headers for the SPV window (`:217`) and, with `transaction_index`, cuts the index at `target - keep`. #57's rule is `final - TTL blocks` (5,760 at 30 s). The cut must be `max(TTL window, keep)` below the target, not `keep`.

### Fork pruning

- 3.2.1 startup GC `cuts.pruneChainDatabase` / `--prune-chain-database` (`none|headers|headers-checked|full`, `3.2.1:src/Chainweb/Chainweb/Configuration.hs:207-243`, module `3.2.1:src/Chainweb/Chainweb/PruneChainDatabase.hs`) is deleted on evm/main (commit `b3b68204` "Remove database GC"). Payload GC (`full`) and the payload/header consistency checks are gone with it.
- Replacement: incremental header fork pruning (commit `a49fcd88`), `evm:src/Chainweb/BlockHeaderDB/PruneForks.hs`:
  - Scheduled hourly on the background scheduler (`pruneForksJob`, `:117-130`), started after cut resources come up with depth `safeDepth = 10000` (`:90-91`; `evm:src/Chainweb/Chainweb.hs:374-380`).
  - Window: top = `cutMinHeight - depth` (`:158-159`); bottom = persisted `highest-pruned` (`:167-171`). Resumes an interrupted job from `prune-job` (`:161-163`). Walks all chains' headers downward from top merged by (height desc, chain) (`:284-285`, `:431-438`), keeping a live set seeded by the parents and adjacent parents of the blocks at the top height (`:256-260`); a header not in the live set is deleted from `BlockHeader/<cid>/header` and `.../rank` in batches of 1,000 (`:296-303`, `:311`), with a checkpoint every 1,000 deletes or 1,000 heights (`:318-328`); stops early at the lower bound (`:362-367`). Live headers are `validateIntrinsicM`-checked (`:376`). On success writes `highest-pruned = startedFrom` and deletes the job (`:202-203`).
  - Payloads are never pruned (only headers).
  - Modes `DoPrune = Prune | ForcePrune | PruneDryRun` (text `prune`, `force-prune`, `prune-dry-run`) (`:100-115`). `ForcePrune` ignores the stored job and lower bound (restart from genesis); `PruneDryRun` deletes nothing but records progress as if it had.
  - Config: `chainweb.pruning.command` (default `prune`), CLI `--pruning-command` (`evm:src/Chainweb/Chainweb/Configuration.hs:516-539`, key `"pruning"` at `:644`, `:665`).
- `cwtools/standalone-pruner` (commit `12bacf56`): `--chainweb-version/-v`, `--rocksdb-path`, `--verbose|--quiet`, `--force|--dry-run`; opens RocksDB read-write, builds the cut from `readHighestCutHeaders`, runs one `pruneForks` with `safeDepth` (`evm:cwtools/standalone-pruner/Main.hs:31-46`).

## 4. Tools

- `pact-replay` (#54, merged 2026-11-07, commit `5c6d7ea9`; body: "Tested a while ago, needs a re-test on a current db"): `evm:cwtools/pact-replay/PactReplay.hs`. Flags `--chainweb-version/-v`, `--database-directory`, `--start`, `--end`, `--chains` (JSON, default every Pact chain), logging (`:85-103`). Opens RocksDB read-write (comment: `initBlockHeaderDb` writes, `:105-108`), builds a full Pact provider per chain through `withPactPayloadProvider` (so it runs the BlockHistory migration, `:136-140`), walks `branchEntries` downward from the upper bound and calls `PactService.execReadOnlyReplay` per block with its parent's evaluation context (`:153-166`); exits 1 if any block failed (`:211-214`). Later commits: `e4941d9d` division by zero fix; `d15c8a0b` IIR rate estimator `r' = 0.9 r + 0.1 rate` over 500-block chunks plus ETA (`:174-205`, `:216-238`); `d3e98b39` "lenient" mode: no `limitCut`, each chain's upper bound is its own highest header or its ancestor at `--end` via `seekAncestor` (`:120-129`).
- `compact`: thin wrapper over `Chainweb.Pact.Backend.Compaction.main` (`evm:cwtools/compact/Main.hs`); see section 3.
- `db-checksum`: still queries the old `BlockHistory` table (`evm:cwtools/db-checksum/Main.hs:83-165`) and is `buildable: False` (`evm:cwtools/cwtools.cabal:128-131`, commit `40ab7ab5` "fix/disable builds for cwtools").
- `header-dump`: import rename to `Chainweb.Pact.Payload*` and `withVersion` only (diff of `cwtools/header-dump/Main.hs`), also `buildable: False` (same commit).
- `known-graphs`: `fromText` to `fromTextM` only.
- `evm-genesis` (new, 476 lines): for `mainnet`/`testnet` (chains 20-24) or `evm-testnet`/`evm-development` writes chain-spec files, genesis EVM headers (RLP, base64url) and their hashes for pinning in the version code (`evm:cwtools/evm-genesis/Main.hs:42-87`). Covered by another note.
- `pact-diff`: uses `PactState.excludedTables` and hits `ConsensusState` on evm/main (section 1); `#57:src/Chainweb/Pact/Backend/PactState/Diff.hs:87` only adapts to the optional log dir.

## 5. #56 BlockHeaderDB

- No on-disk change. The diff adds a `_codecUnsafeIter :: Bool` field to the in-memory `Codec` (`#56:libs/chainweb-storage/src/Chainweb/Storage/Table/RocksDB.hs`) selecting rocksdb-haskell's zero-copy `unsafeIterKey/unsafeIterValue`; every `newTable` call gains a `True`/`False` argument with the same namespaces and encode/decode functions (`git diff origin/evm/main...origin/push-vwszunmkpuvq -- src/Chainweb/BlockHeaderDB/Internal.hs src/Chainweb/Pact/Payload/PayloadStore/RocksDB.hs src/Chainweb/CutDB.hs src/Chainweb/WebBlockHeaderDB.hs src/Chainweb/PayloadProvider/*/*DB.hs`). EVM header values use `False` (RLP decode may alias). Bumps the rocksdb-haskell pin in `cabal.project`.
- Iterator-based `branchEntries` in `src/Chainweb/BlockHeaderDB/Internal.hs` and `src/Chainweb/TreeDB.hs`; benchmark in the PR body (`branchEntries` page 2.09 ms to 1.39 ms).
- Review: five inline comments by CryptoPascal31, no approval (`Internal.hs:370`, `:375`, `:529`, `TreeDB.hs:567` twice), questioning redundant empty-bounds checks and an unhandled `Nothing` in `TreeDB.hs`.

## 6. What a kadena-rs snapshot import must read differently

Current code: `kr:crates/kda-chainweb-store/src/snapshot.rs:42-47` requires the four 3.2.1 checkpointer tables by name (`NotChainweb("no BlockHistory table")` otherwise, `:203-207`), reads `SELECT hash, endingtxid FROM BlockHistory WHERE blockheight = ?` (`:206-212`), and treats every other non-`sqlite_` table, minus tables created after the block, as a Pact user table (`:219-245`, streamed at `:295-327`). The plan text repeats the 3.2.1 shape (`kr:docs/plans/chainweb.md:569-580`, `:604-605`, `:680`).

On a Revolution database:

1. Table detection. Three shapes exist:
   - 3.2.1: `BlockHistory` only.
   - Revolution, migration interrupted or not yet run but `initSchema` done: `BlockHistory` **and** an empty or partial `BlockHistory2` **and** `ConsensusState`. The Haskell node treats the presence of `BlockHistory` as "not migrated" and discards BlockHistory2 (`BlockHistoryMigration.hs:66-71`, `:155-165`); the import must do the same, read `BlockHistory`, and ignore the other two.
   - Revolution, migrated: `BlockHistory2` + `ConsensusState`, no `BlockHistory`.
   `CHECKPOINTER` must contain `BlockHistory`, `BlockHistory2`, `ConsensusState`, `VersionedTableCreation`, `VersionedTableMutation`, `TransactionIndex` as excluded names (otherwise `BlockHistory2`/`ConsensusState` are taken as user tables and `SELECT count(*), count(DISTINCT rowkey) FROM [BlockHistory2] WHERE txid < ?` fails), and require exactly one of the two history tables to be authoritative.
2. Block lookup on a migrated database, same columns:
   `SELECT hash, endingtxid FROM BlockHistory2 WHERE blockheight = ?`
   Optional cross-check of the payload against the fetched header (`payloadhash` = the header's 32-byte `BlockPayloadHash`):
   `SELECT hash, endingtxid, payloadhash FROM BlockHistory2 WHERE blockheight = ?`
3. `ctxData` (only on #55/#57 databases; detect with `SELECT 1 FROM pragma_table_info('BlockHistory2') WHERE name = 'ctxData'`):
   `SELECT ctxData FROM BlockHistory2 WHERE blockheight = ?`, 12 bytes = u32 LE parent fork number ‖ i64 LE parent creation time in µs. kadena-rs takes both from the parent header (`kr:crates/kda-chainweb-pact/src/block.rs`, per the prior survey), so it is a consistency check at most.
4. Choosing the height (plan step 2 at `kr:docs/plans/chainweb.md:680`): `SELECT max(blockheight) FROM BlockHistory2`. Safer: at or below the final row, `SELECT blockheight, hash FROM ConsensusState WHERE safety = 'final'`, because Pact may run ahead of consensus (commit `e31a7739`) and blocks above final can still be rewound.
5. Gaps: migration skips rows whose header (or, on #55, parent header) was missing from RocksDB (`BlockHistoryMigration.hs:92-101`), so `NotInHistory` can occur below the max height on a migrated database where 3.2.1 had a row.
6. Compacted databases: 3.2.1 and evm/main `compact` keep only the target row (the plan's assumption, `kr:docs/plans/chainweb.md:604-605`). #57 keeps BlockHistory2 rows from `F - SPV window` to the tip while Pact state is only at F (section 3). Importing such a database at any height other than F produces wrong state that still passes `check_rows`, because the counts are taken from the same truncated source (`kr:crates/kda-chainweb-store/src/snapshot.rs:230-244`). F is recorded nowhere after #57 compaction (ConsensusState says final = tip). Until #57 is fixed, the importer should refuse #57-compacted databases or require the height explicitly.
7. User tables are unchanged in layout (`rowkey`, `txid`, `rowdata`), so the streaming copy and module checks need no change. `TransactionIndex` is still not read.

Upgrade/downgrade:

- 3.2.1 to Revolution: RocksDB used as is; SQLite migrated in place on first Pact provider start (or by running `pact-replay`), rewinding Pact state to the highest row whose header RocksDB has, then dropping `BlockHistory`. One-way.
- Revolution to 3.2.1 (inferred): 3.2.1's `initSchema` recreates an empty `BlockHistory` (`3.2.1:src/Chainweb/Pact5/Backend/ChainwebPactDb.hs:843-850`), `getLatestBlock` returns nothing, `initializeCoinContract` logs "Starting from genesis" and validates genesis (`3.2.1:src/Chainweb/Pact/PactService.hs:264-277`), whose restore path rewinds with no parent to `rewindDbToGenesis` (`3.2.1:src/Chainweb/Pact/Backend/Utils.hs:393-396`, `:411-420`): deletes `SYS:*` rows and drops every user table in `VersionedTableCreation`. Pact state is destroyed. No downgrade tool exists. A manual one is possible before starting 3.2.1: recreate `BlockHistory` with the 3.2.1 DDL and `INSERT INTO BlockHistory (blockheight, hash, endingtxid) SELECT blockheight, hash, endingtxid FROM BlockHistory2`. The RocksDB side is readable by 3.2.1 (same namespaces; extra namespaces ignored), with headers pruned by the incremental pruner but payloads intact.

## 7. Churn (3.2.1..origin/evm/main)

- `src/Chainweb/PayloadProvider/Pact/BlockHistoryMigration.hs`: 4 commits; added `0676353e` (2025-08-28, Robert Söldner), last `e31a7739` (2025-10-20, Edmund Noble, "resilience to consensus out of sync with Pact", upstream kadena-io PR 2261). #55 adds two more (`8fcf01c0`, `cdf5ef73`).
- `src/Chainweb/Pact/Backend/Utils.hs`: 19 commits, last `ea3f0434` (2025-10-20, "BlockHistory changes", kadena-io PR 2260).
- `src/Chainweb/Pact/Backend/ChainwebPactDb.hs`: 19 commits, last `b31ead0f` (2026-11-02); includes `41cb354b` (2025-09-23, BlockHistory fallback for empty ConsensusState, later superseded).
- `src/Chainweb/Pact/Backend/Compaction.hs`: 12 commits, last `cad18f53` (2026-10-10, "Fix tests"); #57 adds 4 (`82952324`, `7decda37`, `77a36912`, `be71cdd4`).
- `src/Chainweb/BlockHeaderDB/PruneForks.hs`: 6 commits, `a49fcd88` (2025-09-05, incremental pruning), last `ab8c9fb5` (2026-10-19).
- `src/Chainweb/WebBlockHeaderDB.hs`: 6 commits, last `a49fcd88`.
- `cwtools/standalone-pruner/Main.hs`: 1 commit `12bacf56` (2025-09-10).
- `cwtools/pact-replay/PactReplay.hs`: 4 commits, 2026-11-07 to 2026-11-16 (`5c6d7ea9`, `e4941d9d`, `d15c8a0b`, `d3e98b39`).
- `src/Chainweb/BlockHeaderDB/Internal.hs`: 11 commits, last `5c6d7ea9` (2026-11-07).
- `src/Chainweb/CutDB.hs`: 36 commits, last `4502efec` (2026-10-19).
- Pattern: the schema and migration code settled in Oct 2025 upstream (kadena-io), merged into the community fork in Nov 2025; 2026 activity is tooling (replay, compaction) and #55's schema change, which is still a draft with no review.

## Corrections to the prior survey (`upstream/chainweb-node.md`)

- #49 storage bullet: BlockHistory2's column order is `(blockheight, endingtxid, hash, payloadhash)` (the survey's order matches); it omits the new `ConsensusState` table and the new `UNIQUE (hash)` constraint. Also omitted: RocksDB gains `BlockHeader/prune-job`, `BlockHeader/highest-pruned`, `EvmHeader/<cid>/header`, `EvmPayload/<cid>/payload`, `MinimalProvider/<cid>/payload`; nothing is removed from RocksDB.
- #49 tools bullet: "incremental header/payload pruning" is header-only; payload pruning and the 3.2.1 payload GC (`pruneChainDatabase full`) were removed, not replaced.
- #55: ctxData is `NOT NULL` (declared `BLOBL`), 12 bytes, parent creation time as i64 LE µs. #55 as written breaks Pact 4 block commits (no ctxData) and has no upgrade for evm/main-migrated databases; "restores 3.2.1 behaviour" holds only for Pact 5 blocks.
- #57: "rebuilds a missing consensus-state table" is accurate, but the rebuilt state marks the tip as final while Pact state is at F, and BlockHistory2 is copied to the tip, not just the SPV window below F. EVM/Minimal chains are skipped entirely by both the SQLite and the RocksDB passes. Headers are kept from `F - 2000` only (the SPV-window back-off for headers is removed). The TTL in blocks is derived from the version's block delay (5,760 at 30 s), consistent with the survey's "about 5,760".
- kadena-rs consequence not in the survey: `snapshot.rs` would also mis-classify `BlockHistory2` and `ConsensusState` as user tables, and #57-compacted databases cannot be imported safely at any height but F.
