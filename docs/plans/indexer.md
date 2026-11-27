# Indexer

Explorers, wallets and dapps do not read Chainweb's service API for
history. They ask an indexer: "the transfers of this account", "every
`ADD_DEVICE` event naming this credential", "the blocks of the last four
heights with their transaction counts". Kadena's ecosystem has had two
such indexers, chainweb-data and the Kadena GraphQL indexer, each a
separate process with its own Postgres, each following a node over HTTP.
This document records what they do and who uses what, then designs one
native indexer: a crate that the node and `pact dev` run in process and
that also runs alone against a remote node, serving the Kadena GraphQL
API (and, if wanted, chainweb-data's REST endpoints) from SQLite.

References, cloned into `../kadena-refs`:

- `devnet` (kda-community), its `docker-compose.indexer.yaml` and
  `.env.indexer`.
- `indexer-kadena` (hack-a-chain-software/indexer-kadena at `90a4be1`,
  2025-10-09, version 1.1.1). There is no kda-community or kadena-io copy;
  devnet's `.env` names this repository as `INDEXER_REPO`.
- `chainweb-data` (kda-community at `3c86eb5`, 2026-07-09, version 2.4.0),
  and its API types in chainweb-api at the `cabal.project` pin `fa7af64`.
- `kadena.js` (kda-community at `ca2b5fb`): the explorer, the wallet SDK,
  the tools app, rwa-demo, proof-of-us, the e2e GraphQL tests, and
  `packages/apps/graph`, the first Kadena GraphQL server.
- Consumers outside kadena.js, shallow clones: kda-community/block-explorer,
  kda-community/chainweb-stream, kda-community/cabinet,
  kadena-community/spirekey, and the third-party repositories named in
  section 1.4.

## 1. Current state

### 1.1 Lineage

chainweb-data came first: a Haskell ETL that writes blocks, transactions,
events, signers and transfers into Postgres and serves a REST API
(`/txs/...`). Kadena's hosted instance answered at `estats.chainweb.com`.
The Kadena GraphQL API began as `kadena.js/packages/apps/graph`, a Pothos
and Prisma server over chainweb-data's Postgres (`package.json`: "This
project uses chainweb-data as the datasource"; `prisma/` holds the pulled
schema). Hack-a-chain's indexer then reimplemented that GraphQL schema
over a Postgres of its own, filled by its own ingestion. Its SDL is a
strict superset of kadena.js's `generated-schema.graphql` at type and
field level (section 1.3). Devnet runs that indexer.

### 1.2 Devnet's indexer stack

`devnet/docker-compose.indexer.yaml` runs a bootstrap chainweb-node with
`--header-stream` and `--allowReadsInLocal`, a constant-delay simulation
miner (10 s blocks), Postgres with a generated TLS certificate, and three
containers built from `INDEXER_REPO`
(`https://github.com/hack-a-chain-software/indexer-kadena.git#main`,
`.env` and `.env.indexer`): `indexer-migrations` (`yarn
create:database`), `indexer-kadenagraphql` (`yarn dev:graphql`, port
3000) and `indexer` (`yarn dev:streaming`, port 3001). The node is
reached at `http://bootstrap-node:1848`, `SYNC_MIN_HEIGHT=0`,
`SYNC_FETCH_INTERVAL_IN_BLOCKS=50`.

The compose file has drifted from the repository: at `90a4be1` there is
no `create:database` script (the root `package.json` has none,
`Dockerfile.development` copies `./indexer`, and
`indexer/package.json` offers `migrate:up`), so `indexer-migrations`
fails on a fresh build. That is one more reason a devnet that wants an
explorer is better served by an indexer that ships with the node.

### 1.3 The Kadena GraphQL indexer (indexer-kadena)

Paths are relative to `indexer-kadena/indexer/`.

Storage. Postgres, migrations in `migrations/*.js` (Sequelize; models in
`src/models/*.ts`), extensions `pg_trgm` and `btree_gin`, no triggers, no
views, no `LISTEN/NOTIFY`. Tables: `Blocks` (header fields, `minerData`,
the coinbase output as JSON, `canonical`, `transactionsCount`,
`totalGasUsed`), `Transactions` (block, request key, sender, result
JSON, `txid`, `num_events`), `TransactionDetails` (code, data,
continuation, gas fields, `pactid`, `step`, `proof`, sigs), `Signers`,
`Events` (module, name, params JSON, `orderIndex`), `Transfers` (fungible
and poly-fungible, `hasTokenId`, `tokenId`, about thirty indexes after the
2025 rewrites), `Balances` (a registry of (chain, account, module, token);
the `balance` column is never written), `Guards`, `Counters` (one row per
chain, seeded for chains 0 to 19), and seven DEX tables for one Sushi
fork (`Tokens`, `Pairs`, `LiquidityBalances`, `PoolCharts`, `PoolStats`,
`PoolTransactions`). There is no modules table (`Contracts` was dropped
in `20250801194746`) and no cross-chain table.

Derivation (`src/services/payload.ts`, `src/utils/transfers.ts`,
`src/services/coinbase.ts`): a transfer is any event named `TRANSFER`
with three parameters (string, string, amount), from any module; an NFT
transfer is a `marmalade` or `marmalade-v2` `RECONCILE` event with four.
The coinbase is stored as a transaction with sender `coinbase`.
Cross-chain transfers are paired at query time
(`transfer-db-repository.ts:233-277`): a transfer with an empty side is
matched to one whose transaction has the same `pactid`, the same amount
and the opposite empty side. Balances are read live through `/local`
`(<module>.details "<account>")` on every query (`src/utils/raw-query.ts`,
10 s timeout). Guards are deleted and rebuilt on every start by calling
`details` for every registered account, 50 at a time
(`src/services/guards.ts:51-143`).

Ingestion (`src/services/streaming.ts`, `src/services/missing.ts`). At
start it compares `/cut` with `MAX(height)` per chain, exits if any chain
is more than 25,200 blocks behind (telling the operator to run the Go
backfill in `backfill/`), and otherwise fetches `block/branch` in windows
of 50. It then reads the SSE stream `block/updates` (header and payload
with outputs together) and saves each block in one transaction. Reorgs
flip `Blocks.canonical` by walking back from the new tip
(`src/utils/canonical-tip.ts`); the `canonical` columns of transactions,
events and transfers are never updated, and the event and transfer
queries do not filter on the block's flag, so orphaned events and
transfers are served. Gaps are only detected at the tip at start; blocks
missed while the SSE connection was down are not fetched until a
restart. The Go backfill walks each chain down from the cut to
`SYNC_MIN_HEIGHT` over `POST block/branch`, four chains at a time.
Endpoints used: `block/updates`, `cut`, `block/branch`, `header/<hash>`
(for `powHash`), `pact/api/v1/local`, `/info`.

API (`src/kadena-server/config/schema.graphql`, 1,599 lines; Apollo
Server 4 on Express, `src/kadena-server/server.ts`). HTTP on `/graphql`,
graphql-ws on `/wss/graphql`, `GET /health`, introspection on, no
mutations. Limits: a static `@complexity` directive with a maximum of
4,000 (`server.ts:66`; fields without the directive cost nothing) and a
depth limit of 9 on HTTP only. Pagination is Relay connections (`edges {
cursor node }`, `pageInfo`, `totalCount`), default 20, no maximum,
cursors base64 of a backend key; `after` with `before` or `first` with
`last` is refused. Node ids are base64 of `Type:payload` (for example
`Block:<hash>`, `Transaction:["<blockHash>","<requestKey>"]`).
Subscriptions poll Postgres every 3 s per subscriber; `transaction`
busy-polls without sleeping (`transaction-subscription-resolver.ts:41-62`).

Queries (34): `balance`, `block`, `blocksFromDepth`, `blocksFromHeight`,
`completedBlockHeights`, `events`, `fungibleAccount`,
`fungibleAccountsByPublicKey`, `fungibleChainAccount`,
`fungibleChainAccounts`, `fungibleChainAccountsByPublicKey`,
`gasLimitEstimate`, `graphConfiguration`, `lastBlockHeight`,
`networkInfo`, `node`, `nodes`, `nonFungibleAccount`,
`nonFungibleChainAccount`, `pactQuery`, `transaction`, `transactions`,
`transactionsByPublicKey`, `transactionsByPactCode`, `transfers`,
`tokens`, and the DEX fields `pools`, `pool`, `poolTransactions`,
`liquidityPositions`, `dexMetrics`, `lastTokenPriceInKda`, `tokenPrice`,
`tokenPrices`. Subscriptions (5): `newBlocks`, `transaction`,
`transactions`, `events`, `newBlocksFromDepth`. Types: `Block`, `Event`,
`Transaction` (`cmd`, `result`, `sigs`, `orphanedTransactions`) with
`TransactionCommand`, `TransactionMeta`, the unions `TransactionPayload`
(`ExecutionPayload`, `ContinuationPayload`) and `TransactionInfo`
(`TransactionResult`, `TransactionMempoolInfo`), `Signer`,
`TransactionCapability`, `Transfer` (with `crossChainTransfer`),
`FungibleAccount`, `FungibleChainAccount`, `NonFungibleAccount`,
`NonFungibleChainAccount`, `NonFungibleTokenBalance`, `NonFungibleToken`,
the guards `IGuard`, `KeysetGuard`, `UserGuard`, `RawGuard`, `NetworkInfo`
with `CountersOfEachChain` and `GenesisHeight`, `GraphConfiguration`,
`PactQueryResponse`, `GasLimitEstimation`, `TransactionSummary`,
`BalanceNode`, `Token`, the DEX types, `PageInfo`, the scalars `BigInt`,
`DateTime`, `Decimal`, and a connection and edge type per list.

Against kadena.js's `generated-schema.graphql` the indexer adds the DEX
and token fields, `balance` and `transactionsByPactCode`; makes
`events(qualifiedEventName)` optional and adds `moduleName`; adds
`isCoinbase` to `transactions`, `isNFT` to `transfers`, `quantity` to
three subscriptions and the `transactions` subscription;
`Block.canonical`, `coinbase`, `totalGasUsedInKda`,
`Transaction.orphanedTransactions`, `Transfer.tokenId` and eight
`NetworkInfo` fields; and changes `TransactionMeta.gasPrice` from `Float!`
to `String!`. It accepts `events(parametersFilter)` and ignores it
(`events-query-resolver.ts:43-70`), where kadena.js passed it to Prisma
as a JSON filter (`packages/apps/graph/src/graph/subscription/events.ts:124`).

Defects worth not copying:

- Orphaned events and transfers are served.
- Gaps are repaired only at the tip, only at start.
- Guards are rebuilt on every start.
- Twenty chains are hard-coded.
- `minimumDepth` is computed from a count of canonical blocks, which is
  correct only for a database indexed from genesis.
- `TransactionPayload` resolves to `ContinuationPayload` only when `step
  === 1` (`resolvers/index.ts:372-377`), so steps 0 and 2 come back as
  executions.
- `parametersFilter` is ignored.
- `lastTokenPriceInKda` runs a `LIKE` scan over result JSON.
- Subscriptions poll and emit duplicates; pages have no size limit.

### 1.4 chainweb-data

Paths are relative to `chainweb-data/haskell-src/`.

Storage (`db-schema/init.sql`, migrations in `db-schema/migrations/`):
`blocks` (PK hash; no canonical flag), `transactions` (PK (block,
requestkey): a request key appears once per block that carries it, forks
included), `events` (PK (block, idx, requestkey), coinbase events under
requestkey `cb`), `signers` (keyed by request key only), `minerkeys`,
`transfers` (indexed by (from_acct, height desc) and (to_acct, height
desc)), `schema_migrations`.

Transfers come from events whose qualified name ends in `TRANSFER` and
that have three parameters, any module (`exec/Chainweb/Lookups.hs:214-260`),
from the `Pact4Coin3` fork on (mainnet01 1,722,500). Cross-chain pairs
are found at query time with a `LATERAL` subquery for `coin` only
(`lib/ChainwebDb/Queries.hs:297-340`): the source side's
`coin.TRANSFER_XCHAIN` at the preceding event index, the target side's
`pact.X_RESUME`. Continuations are linked through `transactions.pactid`
by a recursive CTE (`Queries.hs:113-138`).

Ingestion: `server` runs `listen` (the SSE `header/updates`, then
`payload/<hash>/outputs` per header, one header at a time, no catch-up
after a disconnect, reconnecting every 10 s) and a daily job;
`fill` (`gaps`) finds missing heights with a window function and fetches
them through `/block` in chunks of 120, chains in parallel. Every write is
`INSERT ... ON CONFLICT DO NOTHING`; nothing is deleted or marked
canonical (`invariants.md` counts orphans as expected rows). `richlist`
reads the node's Pact SQLite files directly, so it must run on the node's
host.

API (chainweb-api `lib/ChainwebData/Api.hs:30-100`, handlers in
`exec/Chainweb/Server.hs`): `/txs/recent`, `/txs/search` (`code LIKE
'%s%'`, or by `pactid`), `/txs/tx` (404 when a request key is in more
than one block), `/txs/txs`, `/txs/events` (`search`, `name`, `param`,
`modulename`, height bounds), `/txs/account/<account>` (`token`, `chain`,
height bounds), `/stats`, `/coins`, `/richlist.csv`, `/cwd-spec`.
Pagination is `limit` (default 10, capped at 250 scaled down under load)
with `offset` or the opaque `Chainweb-Next` header; the
`Chainweb-Execution-Strategy: Bounded` header caps rows scanned. Amounts
are Haskell `show` of a `Scientific` (`1.0e-2`).

Known pain, from kadena-io/chainweb-data's issues (kda-community has
issues disabled):

- `/txs/search` took about 60 s for a `k:` substring (#79, open; a
  trigram index was declined).
- `/txs/account` spilled an 860 MB sort to disk (#123).
- Memory and CPU grew until an OOM kill (#81, #91).
- `fill` timed out against a node on spinning disk (#167).
- The P2P API's page limit left silent gaps (PR #151).
- Transactions reintroduced in a fork broke `/txs/tx` (#70).
- There is no canonical tracking at all (#142, open).

The README states no database size or sync time.

### 1.5 Who consumes what

From the operations each consumer sends (file and line in each
repository):

- kadena.js explorer (`packages/apps/explorer/src`): `lastBlockHeight`;
  `completedBlockHeights(first: 80, completedHeights: false, heightCount:
  4, chainIds)` with each block's `transactions.totalCount`; the
  `newBlocks` subscription; `networkInfo`; `block(hash)` with `parent`,
  `neighbors`, `minerAccount { guard }`; `blocksFromHeight`;
  `fungibleAccount(accountName)` with `chainAccounts { balance guard }`;
  `node(id)` as `FungibleAccount.transactions`, `.transfers` and
  `Block.transactions`; `transaction(requestKey)` with events, transfers
  and `crossChainTransfer`; `events(qualifiedEventName, minHeight,
  maxHeight)`, aliased per chain. HTTP and graphql-ws both on
  `/graphql` (`src/constants/network.ts:23-24`,
  `src/context/networksContext.tsx:55-75`).
- wallet SDK (`packages/libs/wallet-sdk/src/services/graphql/transfer.query.ts`):
  `lastBlockHeight` with `fungibleAccount(...).transfers` or top-level
  `transfers(accountName, chainId, fungibleName)`, and `transfers(requestKey,
  accountName)` polled for cross-chain completion.
- tools app: `fungibleAccount(...).chainAccounts`,
  `completedBlockHeights(heightCount: 1)`, and REST `/txs/account`.
- rwa-demo: `events(qualifiedEventName, parametersFilter)` as query and
  subscription (about fifteen call sites), the `transaction` subscription,
  `networkInfo`.
- proof-of-us: `nonFungibleAccount`.
- SpireKey (kadena-community/spirekey): `events(qualifiedEventName,
  parametersFilter: '{"array_contains": [...]}', first: 1) { totalCount }`,
  twenty aliased `pactQuery`, and REST `/txs/account` and `/txs/events`.
- cabinet: `events(qualifiedEventName, first: 1000, after)` paged to the
  end, and REST `/txs/events`.
- e2e-graph tests: `fungibleAccount`, `transactions(accountName)`,
  `transactions(requestKey)`, the `transaction` subscription including
  `TransactionMempoolInfo`.
- block-explorer (Haskell, chainweb-data only): `/txs/recent`,
  `/txs/search`, `/txs/events`, `/txs/txs`, `/stats`, `/txs/account`,
  reading `Chainweb-Next`.
- chainweb-stream (SSE relay behind kadena.js's stream client):
  `/txs/events` and `/txs/account`.
- Third parties: ecko-dex-ui and ecko-stats-api (`/txs/events` with
  `Chainweb-Next`), enKrypt's Kadena provider and its forks
  (`/txs/account?minheight&limit=200&token=coin`), ZelCore's kda-txs
  (`/txs/account`, `/txs/txs`), dextools and kadena-agents (GraphQL
  `transfers`).

Counted, GraphQL: `events` has four production consumers and needs
`parametersFilter` (`array_contains`, `path` with `string_contains`);
`transfers` three; `fungibleAccount` three; `networkInfo`,
`lastBlockHeight` and `completedBlockHeights` two; `block`,
`blocksFromHeight`, `node`, `transaction`, the `newBlocks`, `events` and
`transaction` subscriptions, `nonFungibleAccount` and `pactQuery` one
each. Nobody found calls `balance`, `blocksFromDepth`,
`fungibleAccountsByPublicKey`, `fungibleChainAccount(s)`,
`fungibleChainAccountsByPublicKey`, `gasLimitEstimate`,
`graphConfiguration`, `nodes`, `nonFungibleChainAccount`,
`transactionsByPublicKey`, `transactionsByPactCode`, `tokens`, any DEX
field, or the `transactions` and `newBlocksFromDepth` subscriptions.
REST: `/txs/account` and `/txs/events` have seven consumers each;
`/txs/search`, `/txs/recent`, `/stats` and `/txs/txs` two; nobody uses
`/txs/tx`, `/coins` or `/richlist.csv`. The search is of public code, so
"nobody" means nobody public.

### 1.6 What kadena-rs has

Paths are relative to `crates/`.

- `kda-chainweb-store` (`src/lib.rs`): `blocks.sqlite` in WAL mode, with
  `headers` (every header, forks included), `payloads` (payloads with
  outputs as Chainweb JSON), `branch` (the executed canonical header at
  each height), the followed `cut`, and `transactions` (request key to
  (chain, height, position) on the branch). `Store::on_branch`,
  `Store::payload`, `Store::locate`, `Store::rewind` (which returns the
  headers that left the branch). `Store` holds an `Rc<Connection>` and is
  not `Send`. Compaction (`compact.rs`) can delete payloads more than
  2,000 below a target and the request-key index; a chain imported from a
  snapshot holds no payloads below the import height.
- `kda-chainweb-rest` (`src/backend.rs`): the `Backend` trait (`heads`,
  `on_branch`, `header`, `headers_from`, `payload`, `local`, `poll`,
  `mempool_lookup`, ...), installed thread-locally (`install`,
  `with_backend`) and reached synchronously; implemented by the node's
  `Served` and by `kda_pact_network::Network`. `routes::Service` carries
  an `Arc<Notify>` (`blocks`) woken whenever blocks are added; `/listen`
  and the SSE streams wait on it. The SSE stream does not announce blocks
  a reorganisation takes back (`updates.rs:3-4`). HTTP helpers
  (`http::logged`, CORS, `AccessLog`) are public.
- `kda-chainweb-node`: the node thread runs a current-thread runtime in a
  `LocalSet` and owns `Rc<RefCell<Node>>`; after each
  `Node::advance` it calls `blocks.notify_waiters()` (`serve.rs:199-242`).
  There is no reorganisation notification: `Advanced { executed, rewound
  }` counts blocks only. Extra routers are merged in `serve.rs:205-219`
  (mining, backup, metrics). Configuration is chainweb-node's YAML tree;
  the node's own keys are listed in `config::OWN` and kept out of `GET
  /config`; boolean flags come in `--enable-x` / `--disable-x` pairs.
- `kda-chainweb-sync`: `BlockSource` (`stream.rs:16-30`: `blocks(chain,
  after, limit)`, the current branch with payloads and outputs),
  `BlockStream`, `RestSource` over `NodeApi` (blocking, paced by
  `Pacer`), and `NodeApi::local`.
- `kda-chainweb-payload`: `PayloadWithOutputs::from_json` (base64url
  decoded, hashes checked). Transactions and outputs are raw bytes,
  typed through `kda_pact_api::Command::from_json`, `Payload::from_json`
  and `CommandResult::from_json`.
- `kda-pact-api` (`src/result.rs`): `CommandResult { req_key, tx_id,
  result, gas, logs, continuation, meta_data, events }`, `PactEvent {
  name, params, module, module_hash }`, `DefPactExec` with `Yield` and
  `Provenance`. The decoder reads what Pact 5 writes; a Pact 4 failure's
  `info` text that is not a Pact 5 `ErrorInfo` fails to decode
  (`error_info`, `result.rs:477`).
- `kda-pact-server`: `pact dev` runs `spawn_node`, which installs a
  `Network` as the backend on the server thread and serves
  `kda_chainweb_rest::router` with its own `blocks` notifier
  (`lib.rs:130-160`, `node.rs:80-95`). The router is private; nothing can
  be mounted beside it yet.
- Dependencies already in the lockfile: axum 0.8.9, tokio 1.54.1,
  rusqlite 0.43 with `bundled` (SQLite 3.54.1, compiled with FTS5 and
  JSON1, `libsqlite3-sys-0.40.0/build.rs:175-178`). No GraphQL crate, no
  Postgres driver.
- `kda-chainweb-data` is not only test data. Its `src/lib.rs` (130 lines)
  embeds each network's genesis payloads (1.4 MB) and fork upgrade
  transactions (480 KB), which the node reads at run time
  (`kda-chainweb-node/src/node.rs:17`, `follow.rs:39`, `mining.rs:50`);
  `fixtures/` (2.7 MB) holds recordings used by tests in node, store,
  rest, sync and pact-network. The name is used on 53 lines in 33 files.

## 2. Design

### 2.1 Shape

One crate, `kda-chainweb-indexer`, owns the index: its schema, ingestion,
the derived records (transfers, cross-chain pairs, accounts, modules),
and the APIs over it. It depends on `kda-chainweb-version`,
`-header`, `-payload`, `-sync` (`BlockSource`, `RestSource`, `NodeApi`),
`-rest` (`Backend`, HTTP helpers), `kda-pact-api` and `kda-pact-value`.
`kda-chainweb-node` and `kda-pact-server` depend on it; it depends on
neither, and not on `kda-chainweb-store`: it reads the node through the
`Backend` trait, the one interface both in-process hosts already
implement.

The index is a function of the canonical chain. Every row except the
cached balances is derived from headers and payloads with outputs, so an
index can always be dropped and rebuilt from any node, and two indexes of
the same chain are equal. That rules out ingestion that guesses (gap
heuristics, `ON CONFLICT DO NOTHING`) and makes the correctness test
simple: index, reorganise, compare with a fresh index of the new branch.

### 2.2 Ingestion

One path. A writer thread owns the index's write connection and runs one
loop per round over a `Source`:

```rust
pub trait Source: BlockSource {
  fn heads(&mut self) -> Result<Vec<BlockHeader>, Self::Error>;
  fn local(&mut self, chain: ChainId, command: &Command) -> Result<CommandResult, Self::Error>;
  fn changed(&mut self, timeout: Duration);
}
```

`BlockSource` is the existing trait; `heads` is the source's cut, `local`
is a read of chain state (balances, guards, token information), and
`changed` blocks until the source may have moved. Two implementations:

- `BackendSource`, for the node and `pact dev`. A small task spawned on
  the thread that owns the installed `Backend` (the node's thread, the
  pact server's thread) answers requests from the writer over a channel
  by calling `with_backend` (`heads`, `on_branch` and `payload` per
  height, `local`), and forwards each wake of the host's `blocks`
  notifier. Reads on the backend's thread are bounded (a page of blocks
  per request), so the service thread is never held for a backfill;
  decoding and SQL run on the writer thread.
- `RemoteSource`, for a standalone indexer: `RestSource` for blocks,
  `NodeApi::cut` for heads, `NodeApi::local`, and `changed` as a poll of
  `/cut` at the network's block delay divided by the chain count, paced
  by `Pacer` like every other request. An SSE client for
  `header/updates` would cut the latency but is a second way of learning
  of a block; it can be added later as the implementation of `changed`
  alone.

The loop, per chain, given the indexed head `(height, hash)` and the
source's head:

1. If the source's head is the indexed head, nothing to do.
2. Ask for the blocks above the indexed height (`blocks(chain, height,
   page)`). If the first one's parent is the indexed head, append the
   page (step 4).
3. Otherwise the chain reorganised. Walk down: for `h` from the indexed
   height, compare the source's canonical header at `h` (`blocks(chain, h
   - 1, 1)`) with the indexed hash at `h` until they agree. Reorgs on
   Chainweb are a few blocks deep (the node refuses deeper than
   `reorgLimit`, 480), so this costs a few requests. Delete everything
   above the fork point on that chain in one transaction (section 2.4),
   then continue at step 2.
4. Decode and insert a page in one transaction, update the chain's head
   row in the same transaction, commit, and broadcast `Indexed { chain,
   from, to }` to the API side.

Backfill is this loop from the floor: an empty chain's indexed head is
the block below its floor, so a fresh index and a running one take the
same path. Chains are read concurrently from the source and written in
turn. Because the writer only appends a child of the indexed head,
every chain's index is a contiguous, parent-linked run from its floor to
its head: there are no interior gaps to find, and no `fill`. A crash
leaves the last committed page; the next start resumes from the head row.
`verify --chain C --from H --to H` re-reads a range from the source and
compares header and payload hashes with the index, for operators who want
the check; a mismatch means rebuild.

The floor is a configuration value per index (2.7). Lowering it later
fills downward through the same insert, a page at a time, with the check
that the top of the new range is the parent of the old floor.

Pact 5 only. Outputs are read with `CommandResult::from_json`, the one
decoder, and payloads with `PayloadWithOutputs::from_json`. A block
before the network's `pact5` fork (mainnet01 5,555,698, testnet04
5,058,738, development at genesis) carries Pact 4 outputs, whose failure
`info` text the decoder refuses. The default floor is therefore the
`pact5` fork height, clamped to the first block the source can serve
(an in-process node holds payloads only from its snapshot import on,
and compaction removes old ones). Indexing earlier history is a decoding
change in `kda-pact-api`, not a second reader in the indexer (phase 6,
and a decision in section 4).

### 2.3 Decoding and derived records

Per block, on the writer thread:

- The header's binary encoding is stored once; every `Block` field the
  APIs serve is decoded from it with `kda-chainweb-header` rather than
  copied into columns. Only the fields queries filter or sort on are
  columns.
- Each transaction's command bytes and output bytes are stored as the
  payload holds them; the API decodes them with `Command::from_json`,
  `Payload::from_json` and `CommandResult::from_json` on read, so there
  is one model of a command and of a result. Columns hold what queries
  filter on: request key, sender, creation time, success, gas, the
  continuation's pact id and step.
- Events: one row per `PactEvent`, with the module, name, qualified name
  and the parameters as Pact JSON (`kda-pact-value`'s writer). The
  coinbase's events are rows with no transaction.
- Transfers: an event named `TRANSFER` with three parameters (string,
  string, decimal or integer) from any module is a fungible transfer;
  `RECONCILE` from `marmalade.ledger` or `marmalade-v2.ledger` with four
  is a poly-fungible one with its token id. Both references agree on the
  fungible rule; this is it, in one place.
- Cross-chain transfers are paired at ingest, not by query-time
  heuristics. The source step is a transaction whose continuation yields
  with a `Provenance` (target chain, module hash) and emits
  `TRANSFER_XCHAIN`; it opens a `crosschain` row keyed by pact id with
  sender, receiver, amount, source and target chain. The target step is
  a continuation transaction with that pact id on the target chain; it
  closes the row. This covers every module whose defpact yields across
  chains, not only `coin`, and `Transfer.crossChainTransfer` becomes a
  join on a key.
- Accounts: every (chain, module, account) seen in a transfer is
  registered. Balance and guard are read through `Source::local` as
  `(<module>.details "<account>")`, the same read both references make,
  cached with the height they were read at, and marked stale when a later
  block on that chain has a transfer naming the account. A query reads a
  stale or missing entry through the source and caches it. Keys of
  keyset guards go into `account_keys`, kept current as entries refresh,
  for `fungibleAccountsByPublicKey`. Non-fungible token information
  (`get-token-info`, policies) is read the same way and cached per token.
- Modules: a successful transaction whose code parses (with
  `kda-pact-syntax`, the one parser) to top-level `module` or `interface`
  forms registers each, qualified by a preceding `(namespace ...)` form in
  the same code, with its height; the hash comes from chain
  state, `describe-module` through `Source::local`, on first read. Neither reference API serves modules;
  the table backs `tokens` and later explorer pages, and is cheap.
- Counters per chain (blocks, transactions, gas) are updated in the same
  transaction as the rows, so `networkInfo` never counts.

### 2.4 Storage

SQLite by default, in one file. `pact dev` and the node need an embedded
store; the workload is one writer appending and many readers, which WAL
serves; search is FTS5 with the trigram tokenizer, which the bundled
SQLite has. Postgres would buy concurrent writers (there is one) and
several API servers sharing one database. Those servers can each hold an
index instead, since an index is rebuilt deterministically from any node,
or replicate the file. Postgres is therefore not part of this design; it
would come back only for a hosted service that needs one shared database,
behind the same query layer, as its own phase.

Schema (hashes as 32-byte blobs, heights and times as integers, decimals
as Pact decimal text):

```sql
CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
-- schema version, network name, floor per chain

CREATE TABLE chains (
  chain INTEGER PRIMARY KEY, floor INTEGER NOT NULL,
  head_height INTEGER, head_hash BLOB,
  blocks INTEGER NOT NULL, transactions INTEGER NOT NULL, gas TEXT NOT NULL);

CREATE TABLE blocks (
  id INTEGER PRIMARY KEY, chain INTEGER NOT NULL, height INTEGER NOT NULL,
  hash BLOB NOT NULL UNIQUE, creation_time INTEGER NOT NULL,
  header BLOB NOT NULL, miner TEXT NOT NULL, coinbase BLOB NOT NULL,
  transactions INTEGER NOT NULL, gas TEXT NOT NULL,
  UNIQUE (chain, height));
CREATE INDEX blocks_by_time ON blocks (creation_time);

CREATE TABLE transactions (
  id INTEGER PRIMARY KEY,
  block INTEGER NOT NULL REFERENCES blocks ON DELETE CASCADE,
  position INTEGER NOT NULL, request_key BLOB NOT NULL UNIQUE,
  sender TEXT NOT NULL, creation_time INTEGER NOT NULL,
  success INTEGER NOT NULL, gas INTEGER NOT NULL,
  pact_id BLOB, step INTEGER,
  command BLOB NOT NULL, output BLOB NOT NULL,
  UNIQUE (block, position));
CREATE INDEX transactions_by_sender ON transactions (sender, id);
CREATE INDEX transactions_by_pact ON transactions (pact_id) WHERE pact_id IS NOT NULL;
CREATE VIRTUAL TABLE transaction_code USING fts5 (
  code, content='', contentless_delete=1, tokenize='trigram');

CREATE TABLE signers (
  tx INTEGER NOT NULL REFERENCES transactions ON DELETE CASCADE,
  position INTEGER NOT NULL, pubkey TEXT NOT NULL,
  PRIMARY KEY (tx, position));
CREATE INDEX signers_by_key ON signers (pubkey, tx);

CREATE TABLE events (
  id INTEGER PRIMARY KEY,
  block INTEGER NOT NULL REFERENCES blocks ON DELETE CASCADE,
  tx INTEGER REFERENCES transactions ON DELETE CASCADE,
  position INTEGER NOT NULL, module TEXT NOT NULL, name TEXT NOT NULL,
  qualified TEXT NOT NULL, module_hash BLOB NOT NULL, params TEXT NOT NULL);
CREATE INDEX events_by_name ON events (qualified, id);
CREATE INDEX events_by_module ON events (module, id);

CREATE TABLE transfers (
  id INTEGER PRIMARY KEY,
  event INTEGER NOT NULL UNIQUE REFERENCES events ON DELETE CASCADE,
  chain INTEGER NOT NULL, module TEXT NOT NULL, token TEXT,
  sender TEXT NOT NULL, receiver TEXT NOT NULL, amount TEXT NOT NULL);
CREATE INDEX transfers_by_sender ON transfers (sender, module, id);
CREATE INDEX transfers_by_receiver ON transfers (receiver, module, id);

CREATE TABLE crosschain (
  pact_id BLOB PRIMARY KEY,
  source INTEGER NOT NULL REFERENCES transfers ON DELETE CASCADE,
  target INTEGER REFERENCES transfers ON DELETE SET NULL,
  target_chain INTEGER NOT NULL);

CREATE TABLE accounts (
  module TEXT NOT NULL, account TEXT NOT NULL, chain INTEGER NOT NULL,
  token TEXT NOT NULL DEFAULT '',
  balance TEXT, guard TEXT, read_at INTEGER, stale INTEGER NOT NULL,
  PRIMARY KEY (module, account, chain, token));
CREATE TABLE account_keys (
  pubkey TEXT NOT NULL, module TEXT NOT NULL, account TEXT NOT NULL,
  chain INTEGER NOT NULL, PRIMARY KEY (pubkey, module, account, chain));

CREATE TABLE modules (
  chain INTEGER NOT NULL, name TEXT NOT NULL,
  tx INTEGER NOT NULL REFERENCES transactions ON DELETE CASCADE,
  hash BLOB, PRIMARY KEY (chain, name, tx));
```

Row ids grow with (chain, height, position) within a chain because rows
are appended in that order, so `id` is the sort key for every "newest
first" list and keyset pagination is `id < ?` on an index that already
exists. Ordering across chains is by `creation_time` then `id`, as
indexer-kadena orders.

A reorganisation deletes the chain's `blocks` rows above the fork point;
the cascades remove their transactions, events, transfers, signers and
modules, `crosschain.target` reverts to null, the FTS rows go with an
explicit delete, accounts named by the removed transfers become stale,
and the counters are recomputed for the removed range. All of it is one
transaction with the head update, so a reader sees the old branch or the
new one. Orphans are not kept (section 4).

Size. Most mainnet blocks carry only a coinbase: about 320 bytes of
header, a few hundred bytes of coinbase output, one event and one
transfer with their index entries, so roughly 1.5 KB per block before
transactions. Twenty chains over the Pact 5 era (from 5,555,698, about 1.3
million heights by late 2026) are about 26 million blocks, so on the
order of 40 GB before transactions. This is an estimate from row sizes,
not a measurement; phase 4 measures it, and storing the coinbase output
compressed or dropping it (only `Block.coinbase` serves it, and no known
consumer reads that field) is the first lever.

### 2.5 GraphQL

The Kadena GraphQL API, compatible with indexer-kadena's schema at
`90a4be1` for every field kept, served on `/graphql` for HTTP (GET and
POST) and graphql-ws on the same path, which is what the explorer's
default networks configure (`wsGraphUrl` is
`https://graph.kadena.network/graphql`).

Library: async-graphql (with its axum integration), a new dependency. It
provides the executor, graphql-ws, introspection, Relay connection types,
per-field complexity and a depth limit; writing a GraphQL executor is a
project of its own and not this crate's concern. Resolvers are `Send`;
they read the index through a small pool of read-only rusqlite
connections on blocking threads, and reach chain state through the
source (the backend thread's channel in process, `NodeApi` standalone).
Names follow the reference schema exactly (`#[graphql(name = ...)]` where
Rust naming differs), and a test compares our exported SDL with
`schema.graphql` from indexer-kadena, with the omissions below as the only
allowed differences.

Behaviour kept from the reference, because clients see it, and pinned
by the differential test in phase 4:

- The node id format (base64 of `Type:payload`).
- The connection shapes, and which connections have `totalCount`.
- The default page of 20, and the refusal of `after` with `before` and of
  `first` with `last`.
- The complexity of each field, the 4,000 limit, and depth 9.
- The error shape (`message` and `extensions.code`).
- Each scalar's JSON form per field (`BigInt` and `Decimal` as
  indexer-kadena emits them).

Behaviour fixed rather than copied:

- `parametersFilter` is honoured, as kadena.js's server did and as
  rwa-demo and SpireKey assume. Prisma's JSON filter operators
  (`equals`, `path`, `string_contains`, `string_starts_with`,
  `string_ends_with`, `array_contains`, `array_starts_with`,
  `array_ends_with`) become SQLite JSON functions over `events.params`,
  applied after the `qualified` index narrows the rows.
- Continuation payloads are `ContinuationPayload` at every step.
- `minimumDepth` is measured from each chain's indexed head.
- Nothing assumes twenty chains; the version's graph at each height
  decides.
- Pages are capped at 1,000 (cabinet asks for 1,000), and `totalCount`
  is computed only when selected.

Subscriptions are driven by the writer's `Indexed` broadcast, not by
polling:

- `newBlocks(chainIds, quantity)` emits the blocks of each commit.
- `events(qualifiedEventName, chainId, minimumDepth, parametersFilter)`
  emits matching events once they are `minimumDepth` deep.
- `transaction(requestKey, chainId)` answers at once if the transaction
  is indexed. Otherwise it answers from the mempool when the host has one
  (`Backend::mempool_lookup`, as `TransactionMempoolInfo`), and completes
  when the transaction is indexed.
- `newBlocksFromDepth` and `transactions(quantity)` follow the same
  broadcast.

Resolved from the index: `block`, `blocksFromHeight`, `blocksFromDepth`,
`completedBlockHeights`, `lastBlockHeight`, `transaction`,
`transactions`, `transactionsByPublicKey`, `transactionsByPactCode` (FTS5
trigram), `events`, `transfers`, `tokens`, `graphConfiguration`,
`networkInfo` (counters, the version's graph, hash rate and difficulty
from recent headers' targets with `kda-chainweb-header`), `node`,
`nodes`. Through the source: account balances and guards (cached,
2.3), `nonFungibleAccount` and `nonFungibleChainAccount`, `pactQuery`
(`local` without signature verification, as both references do),
`gasLimitEstimate` (`local` with preflight), `Block.minerAccount`.
`Block.powHash` is computed from the stored header (Blake2s-256 through
`kda-pact-crypto`), without a request.

Deliberate omissions and differences:

- The DEX fields (`pools`, `pool`, `poolTransactions`,
  `liquidityPositions`, `dexMetrics`, `lastTokenPriceInKda`,
  `tokenPrice`, `tokenPrices`) and their types. No public consumer; they
  model one Sushi fork's events and need a third-party price feed (DIA,
  polled every five minutes). Deferred with their cost (section 3).
- `/wss/graphql`. graphql-ws is on `/graphql` only; one path per
  endpoint. A client configured for indexer-kadena's WebSocket path
  changes its `wsGraphUrl`.
- `Block.canonical` is always true and `Transaction.orphanedTransactions`
  always empty, because orphans are not indexed; `block(hash)` of an
  orphan is not found.
- `transactions` without `accountName` does not clamp the height range
  to twenty blocks, which indexer-kadena does to protect Postgres.
- `networkInfo.coinsInCirculation` is computed from the miner rewards
  (already in `kda-chainweb-pact`) and the genesis allocation schedule
  (chainweb-data's `data/token_payments.csv`), which is shipped bytes and
  goes beside the genesis payloads (2.8), rather than from
  indexer-kadena's CSV snapshots.
- `GET /health` is not added; the host's `/health-check` serves.

### 2.6 chainweb-data's REST API

`/txs/account/<account>` and `/txs/events` still have seven consumers
each, including wallets (enKrypt and its forks, ZelCore) that have no
GraphQL path. The crate serves the endpoints that have consumers, over
the same queries the GraphQL resolvers use:

- `/txs/account` (`token`, `chain`, `minheight`, `maxheight`, `limit`,
  `offset`, `next`).
- `/txs/events` (`search`, `name`, `param`, `modulename`, height bounds).
- `/txs/txs`, `/txs/search` (FTS5 trigram, or `pactid`), `/txs/recent`
  and `/stats`.

Responses keep chainweb-data's JSON shapes, its limit of 250 and its
`null` fields. `Chainweb-Next` is an opaque token of our own, since
clients pass it back unread. Amounts are rendered as chainweb-data
renders them, Haskell `show` of a `Scientific`, at the one place they are
written, in `kda-pact-value`, which owns rendering Haskell's `show`.
Omitted: `/txs/tx`,
`/coins`, `/richlist.csv` and `/cwd-spec`, which nobody calls, and the
`Chainweb-Execution-Strategy` header, which exists to protect Postgres.
The routes are mounted at chainweb-data's paths (`/txs/...`, `/stats`),
which do not collide with the service API's.

### 2.7 Turning it on

The node, in chainweb-node's configuration tree as keys of its own
(listed in `config::OWN`, so `GET /config` leaves them out), each with
one flag:

- `chainweb.indexer.enabled` (false), `--enable-indexer` /
  `--disable-indexer`, the node's usual pair.
- `chainweb.indexer.database` (`<database-directory>/index.sqlite`),
  `--indexer-database`.
- `chainweb.indexer.floor` (the `pact5` fork height), `--indexer-floor`.
- `chainweb.indexer.rest` (false), `--enable-indexer-rest` /
  `--disable-indexer-rest`, for the chainweb-data endpoints.

The GraphQL routes and, when enabled, the REST routes are merged into
the service API's router as mining, backup and metrics are
(`serve.rs:205-219`), on the service port. The indexer's metrics
(indexed height per chain, lag behind the executed head, commit time,
requests and their durations) go into the node's `Metrics`.

Standalone: `kda-chainweb-node index --chainweb-version <name>
--node <url> --indexer-database <file> --service-port <port>
[--indexer-floor <height>] [--enable-indexer-rest]`, a subcommand of the
node binary so it shares the configuration format, logging and metrics,
with `verify` as its sibling for the range check. A `RemoteSource` over
`<url>` feeds it.

`pact dev`: `[networks.local] indexer = true` in `pact.toml` (the
default; `false` turns it off), one key, kebab-case like the rest. The
network is ephemeral, so the index is `.pact/index.sqlite`, deleted and
recreated at each start, floor at genesis. GraphQL and REST are served on
the network's own port; `.pact/dev.json` gains `graphql`
(`http://127.0.0.1:<port>/graphql`). `pact server --chains` takes
`--indexer`. `kda-pact-server` grows the hook it lacks: `bind_node_logging`
merges the indexer's routers into its router and spawns the
`BackendSource` task on its server thread when the configuration asks.

### 2.8 Renaming `kda-chainweb-data`

The crate is not only fixtures: the node reads its genesis payloads and
upgrade transactions at run time. Renaming it `kda-chainweb-fixtures`
would mislabel what production depends on, and leaving it as
`kda-chainweb-data` collides with chainweb-data once this crate exists.
Split it by use:

- `kda-chainweb-genesis`: `src/lib.rs`, `genesis/`, `upgrades/`,
  `extract.py` and its `README.md`; the bytes Chainweb ships rather than
  computes (genesis payloads, the upgrade transactions applied at fork
  heights) and, later, the genesis allocation schedule the circulating
  supply needs. A normal dependency of the node.
- `kda-chainweb-fixtures`: `fixtures/` and a `path(name)` helper that
  replaces the fifteen hard-coded `../kda-chainweb-data/fixtures/...`
  strings in tests. A dev-dependency only, of node, store, rest, sync,
  pact-network and the indexer.

The change touches 53 lines in 33 files (two root `Cargo.toml` lines, six
crate manifests, four `use` lines, the test paths, CLAUDE.md's "Where
things live", `docs/architecture.md` and five places in
`docs/plans/chainweb.md`) and moves the directories with `git mv` so
history follows.

## 3. Phases

Costs are new code with tests, at this repository's density (about a
thousand lines a day, as in `project-and-deploy.md`).

1. The rename (2.8). About 150 changed lines, half a day. Done: `just
   ready` passes; no `kda-chainweb-data` remains outside the change log.
2. Crate, schema and ingestion. `kda-chainweb-indexer` with the schema,
   the writer loop, `Source`, `BackendSource` and `RemoteSource`, the
   decoding and derived records of 2.3 (balances through `local`),
   reorganisation and resume. About 2,800 lines, three days. Done: every
   block of a `pact dev` network is indexed within one commit of being
   sealed. An in-memory source that switches branch at depth 1, 5 and 50
   leaves an index equal to a fresh index of the new branch. A process
   killed mid-page resumes with the same result. The recorded mainnet
   blocks in the fixtures index with their transfers and cross-chain
   pairs.
3. GraphQL, what consumers use. async-graphql, the read pool, the schema
   for `block`, `blocksFromHeight`, `completedBlockHeights`,
   `lastBlockHeight`, `networkInfo`, `transaction`, `transactions`,
   `events` with `parametersFilter`, `transfers`, `fungibleAccount`,
   `nonFungibleAccount`, `pactQuery`, `node`, `nodes`, and the
   `newBlocks`, `events` and `transaction` subscriptions; the genesis
   allocation schedule for `coinsInCirculation`; mounting in the node and
   in `pact dev`, the configuration keys of 2.7. About 3,600 lines, four
   days. Done: every operation listed in 1.5, extracted from
   its repository into a test corpus, validates against our schema and
   returns data on a development network; the kadena.js explorer runs
   unchanged against `pact dev` (block list, block, transaction with a
   cross-chain transfer, account) and the wallet SDK's cross-chain poll
   completes.
4. The rest of the schema and the differential. The remaining queries
   and subscriptions, mempool info, the SDL comparison with the
   omissions listed, and a differential run against indexer-kadena on
   devnet's indexer compose (fixed to run `migrate:up`): the same chain
   indexed by both, every corpus operation sent to both, answers equal
   after normalising cursors. About 2,000 lines, three days. Done: no
   difference outside 2.5's list.
5. Standalone and mainnet. `kda-chainweb-node index` and `verify`,
   metrics, the Pact 5 era of mainnet indexed from a reference node.
   About 1,200 lines, three days, plus the backfill's wall-clock time,
   bounded by the reference node's payload throughput. Done: lag behind
   the executed head under one second at the tip in process; point
   lookups (`block`, `transaction`) under 5 ms and an account's first
   page of transfers under 20 ms at p99 on the mainnet index; the
   index's size measured and recorded here.
6. chainweb-data REST (2.6). About 1,200 lines, two days. Done:
   block-explorer's and enKrypt's requests answered with chainweb-data's
   shapes, checked against a chainweb-data instance over the same devnet
   node.
7. Pact 4 history, if chosen (section 4). Decoding Pact 4 outputs in
   `kda-pact-api` (the failure `info` text and any other envelope
   differences found by sampling mainnet blocks from every fork era).
   About 500 lines, two days. Done: a sample of a thousand blocks per fork era
   decodes and indexes; mainnet indexes from genesis.

Deferred: the DEX fields, about 3,000 lines (indexer-kadena's
`pair-service.ts` alone is 1,359) plus a price source, which an embedded
indexer should not poll from a third party; Postgres, as above; an SSE
client for `RemoteSource::changed`, about 200 lines.

Total for phases 1 to 6: about 11,000 lines, sixteen days.

## 4. Decisions for review

- The rename: `kda-chainweb-genesis` for the runtime bytes and
  `kda-chainweb-fixtures` for test recordings, rather than one crate
  renamed to `-fixtures`, which the node's run-time use rules out.
- Orphans: index the canonical branch only (proposed), making
  `Block.canonical` constant and `orphanedTransactions` empty; or keep
  orphaned blocks as rows flagged non-canonical, which costs a column on
  every table, a filter on every query, and the class of bugs both
  references have.
- History: the Pact 5 era by default (proposed), with phase 7 to reach
  genesis; or full history in the first release, which brings phase 7
  forward. Explorers showing an account's whole history need phase 7.
- chainweb-data REST (phase 6): include, since wallets without a GraphQL
  path use it; or GraphQL only.
- The DEX fields: omitted (proposed) unless a consumer is named.
- `pact dev` indexes by default (proposed), or only with `indexer = true`.
- async-graphql as a new dependency (proposed), against writing the
  executor.
- The standalone indexer as `kda-chainweb-node index` (proposed), or a
  binary of its own.

## Decisions (user, 2026-11-27)

- Split kda-chainweb-data into kda-chainweb-genesis (bytes the node reads
  at run time) and kda-chainweb-fixtures (test recordings, a
  dev-dependency only).
- Index the canonical branch only; a reorg deletes above the fork point.
- The first release indexes from the pact5 fork; phase 7 reaches genesis
  later by decoding Pact 4-era outputs (data only, no execution).
- Include the chainweb-data REST endpoints that have consumers.
- Omit the DEX fields.
- `pact dev` runs the indexer only when `[networks.local] indexer` asks.
- Use async-graphql.
- The standalone indexer is its own binary, `kda-chainweb-indexer`.

## Built (2026-11-27)

Phases 1 to 4 and the wiring of 5 and 6, in `kda-chainweb-indexer`:
the schema, the writer over `Source` (`BackendSource` in the node, `pact
dev` and `pact server --chains --indexer`; `RemoteSource` in the
`kda-chainweb-indexer` binary), reorganisation by deleting above the fork
point, backfill from the floor (clamped to the first block the source
holds), the queries, GraphQL and chainweb-data's endpoints. Where it
departs from the design above:

- A request key is unique per chain, not globally: the genesis payloads
  chains share carry the same commands.
- `crosschain` takes either side first, since the target chain may be
  indexed before the source chain; a row both of whose sides a
  reorganisation removes goes with them.
- Rows lists sort on carry `block_time` (the block's creation time) and
  sort by it and row id; the reference sorts by the transaction's own
  creation time, which its sender sets.
- Balances are cached by the writer, which reads stale ones once the
  index is caught up; a query reads an entry the writer has not
  refreshed through chain state without writing it, so the index keeps
  one writer.
- The depth limit is 12 fields with a selection (the depth library's
  default), not the reference's 9, which refuses the wallet SDK's
  `accountTransfers` (10) and kadena.js's e2e `getTransactions` (11).
- An account's transfers are read as two index scans (as sender, as
  receiver) each bounded to the page, which a single `OR` would read and
  sort in full: 2.4 s for an account with a million transfers before,
  0.3 ms after.

Differential against indexer-kadena (`90a4be1`, built from
`Dockerfile.development`), both following one chainweb-node 3.2.1
development node (fresh volume, removed afterwards) with 300 transfers
and a redeemed cross-chain transfer, mining stopped, both from height 1:
every corpus query sent to both. Equal after normalising cursors, JSON
text inside strings parsed (key order and number spelling differ:
jsonb's against the chain's) and list order (the sort key above), except:
the reference failing (`networkInfo`, `completedBlockHeights` and
`blocksFromHeight`'s `totalCount` on its node-info cache, the depth
limit, `transfers(accountName, requestKey)` with invalid SQL, account
transfers capped at 101 rows), and the fixes listed in 2.5 (a failed
continuation's `pactId` and `rollback`). Fixed in ours from the
differential: `difficulty` as an integer, `scheme` and absent payload
`data` as the reference writes them, and `{}` rather than `null` for a
union member the query selects nothing of (async-graphql 7.2 answers
`null`; `graphql::Selected` until the issue below is fixed in a stable
release). Of whole lists compared by node id, 101 of 101 transfers, 873 of
873 events and 195 of 196 transactions are equal; the one is the failed
continuation.

Measured on our node (development, 20 chains) mined by our CPU miner with
5 transfers a second for 300 s, the indexer in process: 707 blocks and
1,637 transactions, 9.2 MB. A block with only a coinbase costs about
1.9 KB with its event, transfer and index entries (header 286 B, coinbase
output 450 B, miner data 182 B); a transfer transaction about 3.2 KB.
Tip lag, the time from a block in the node's cut to the block in the
index, polled every 20 ms: p50 0.8 ms, p99 28 ms, max 31 ms over 415
blocks. Lookups over HTTP on one connection, 300 to 500 each: `block` p50
0.15 ms p99 0.33 ms, `transaction` p50 0.12 ms p99 0.24 ms, an account's
first 20 transfers p50 0.72 ms p99 0.95 ms (busy node), and with a
million transfers on one account p50 0.26 ms p99 0.33 ms.

Mainnet projection: the Pact 5 era is about 26 million blocks; at 1.9 KB
a block that is about 50 GB, and at the recorded blocks' 0.04
transactions a block and 3 to 5 KB a transaction, 3 to 5 GB more: about
55 GB. The coinbase output (450 B a block, 12 GB raw) and the miner data
the `miner` column already holds (182 B, 5 GB) are the first levers.

Not built: node metrics for the indexer, `verify`, lowering the floor
after the fact, reading chains concurrently during backfill, an SSE
`changed` for `RemoteSource`, three of `gasLimitEstimate`'s six input
types, and Pact 4 history (phase 7). Not run: the kadena.js explorer
against `pact dev`, a subscription differential, a mainnet backfill.

### Upstream issue draft (async-graphql, not posted)

Title: A union value whose member has no selected fields resolves to
`null`, not `{}`

async-graphql 7.2.1. When a query selects a union (or interface) field
only through fragments on members other than the one the value resolves
to, the field is answered `null`, even when its type is non-null.

```rust
use async_graphql::*;

#[derive(SimpleObject)]
struct A { a: i32 }

#[derive(SimpleObject)]
struct B { b: i32 }

#[derive(Union)]
enum U { A(A), B(B) }

struct Query;

#[Object]
impl Query {
  async fn u(&self) -> U { U::A(A { a: 1 }) }
}

let schema = Schema::new(Query, EmptyMutation, EmptySubscription);
let res = schema.execute("{ u { ... on B { b } } }").await;
// Actual:   {"data":{"u":null}}, no error.
// Expected: {"data":{"u":{}}}
```

Expected, by the GraphQL specification (October 2021), section 6.3
"Executing Selection Sets": `ExecuteSelectionSet` returns the ordered map
of the fields `CollectFields` collects, which for an object type that no
fragment's type condition matches is empty, so the value is `{}`.
Section 6.4.4 allows `null` for a non-null field only when a field error
propagates, and none is raised here. graphql-js answers `{}`.

Cause: `do_resolve_container` (`src/resolver_utils/container.rs`) returns
`Value::Null` when no field was resolved. 8.0.0-rc.5 builds the object in
`create_value_object` and answers `{}`, but it is a release candidate,
and with it a nullable variable that is declared and not sent is refused
(`Variable last is not defined.`), which breaks kadena.js's explorer, so
the indexer stays on 7.2.1.

