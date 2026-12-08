---
title: "Chainweb Indexer (GraphQL & REST)"
description: "Index canonical Chainweb blocks into SQLite WAL + FTS5 and serve the Kadena GraphQL API (queries and real-time subscriptions), opt-in chainweb-data REST endpoints, exact circulating supply, and Prometheus metrics."
---

# Chainweb Indexer

`pactbox-chainweb-indexer` indexes the canonical Chainweb blockchain into a single embedded SQLite database (WAL mode + FTS5 trigram full-text search) with zero external database dependencies like Postgres. It serves the **Kadena GraphQL API** (queries and commit-driven WebSocket subscriptions on `/graphql`) and optionally **chainweb-data REST endpoints** (`/txs/...`, `/stats`), plus Prometheus metrics on `/metrics`.

## Deployment Modes

Run the exact same indexer engine in four ways:

| Mode | Command / Config | Source |
| --- | --- | --- |
| **Standalone binary** | `pactbox-chainweb-indexer --chainweb-version mainnet01 --node http://127.0.0.1:1848 --indexer-database index.sqlite` | Polls a remote node's Service REST API (`RemoteSource`). |
| **Embedded in `pactbox-chainweb-node`** | `pactbox-chainweb-node run --enable-indexer --enable-indexer-rest` (or `chainweb.indexer.enabled: true`) | Reads the node's in-process `Backend` directly with zero HTTP hops (`BackendSource`). |
| **Local devnet (`pact devnet`)** | `pact devnet start` (enabled by default; disable with `--no-indexer`) | In-process `BackendSource` served alongside the devnet REST API on port `1848`. |
| **Project dev loop / `pact server`** | `[networks.local] indexer = true` in `pact.toml`, or `pact server --chains --indexer index.sqlite` | In-process `BackendSource` served on the same port. |

## Architecture & SQLite Schema

```mermaid
flowchart LR
  Source["Source (In-Process Backend or Remote Node REST)"] --> Writer["Single Indexer Writer Thread"]
  Writer -->|"WAL Transactions"| SQLite[("SQLite WAL + FTS5<br/>(64 MiB Cache · 256 MiB mmap)")]
  Writer -->|"Broadcast Commits"| Subs["GraphQL Subscriptions<br/>(WebSocket /graphql)"]
  SQLite -->|"Concurrent Readers"| GQL["GraphQL Queries<br/>(/graphql)"]
  SQLite -->|"Concurrent Readers"| REST["Opt-In chainweb-data REST<br/>(/txs/*, /stats)"]
  Writer --> Metrics["Prometheus (/metrics)"]
```

Every connection configures `PRAGMA foreign_keys = ON` and `PRAGMA busy_timeout = 5000`; migrations configure `PRAGMA journal_mode = WAL`, `PRAGMA synchronous = NORMAL`, `PRAGMA temp_store = MEMORY`, `PRAGMA cache_size = -64000` (64 MiB), and `PRAGMA mmap_size = 268435456` (256 MiB). Reorgs cascade cleanly via `ON DELETE CASCADE` foreign keys and update `indexer_reorgs_total`.

| Table | Purpose & Key Indexes |
| --- | --- |
| `meta` | Key-value metadata including applied `schema` version. |
| `chains` | Per-chain floor height, indexed head `(head_height, head_hash)`, block/tx counts, and cumulative gas. |
| `blocks` | Canonical block headers, coinbase output, miner data, creation time (`blocks_by_time`, `blocks_by_height`). |
| `transactions` | Canonical transactions (`transactions_by_time`, `transactions_by_sender`, partial index `transactions_by_pact`). |
| `transaction_code` | SQLite **FTS5** contentless virtual table (`tokenize='trigram'`) for fast substring code search (`transactionsByPactCode` and `/txs/search`). |
| `signers` | Per-transaction signer public keys (`signers_by_key`). |
| `events` | Emitted Pact events with qualified name, module hash, and JSON params (`events_by_name`, `events_by_module`, `events_by_block`, `events_by_tx`). |
| `transfers` | Decoded fungible and Marmalade token transfers (`transfers_by_time`, `transfers_by_sender`, `transfers_by_receiver`). |
| `crosschain` | Links source and target cross-chain transfer rows by `pact_id`. |
| `accounts` & `account_keys` | Cached account balances and guards refreshed lazily (`accounts_stale` partial index) and reverse key-to-account lookups. |
| `modules` | Deployed module history by `(chain, name, tx)`. |

## Standalone CLI Flags

```bash
pactbox-chainweb-indexer \
  --chainweb-version mainnet01 \
  --node http://127.0.0.1:1848 \
  --indexer-database /var/lib/kda-indexer/mainnet01.sqlite \
  --service-interface 0.0.0.0 \
  --service-port 3000 \
  --enable-indexer-rest
```

| Flag | Default | Description |
| --- | --- | --- |
| `--chainweb-version <VER>` | required | Network name (`mainnet01`, `testnet04`, `testnet06`, `development`, `recap-development`, `evm-development`, `evm-testnet`). |
| `--node <URL>` | required | Target Chainweb node Service API URL (for example `http://localhost:1848`). |
| `--indexer-database <FILE>` | required | Path to the SQLite index file (created and migrated automatically). |
| `--service-port <PORT>` | `3000` | HTTP port serving `/graphql`, `/metrics`, and optional REST routes. |
| `--service-interface <ADDR>` | `127.0.0.1` | Listen IP address. |
| `--indexer-floor <HEIGHT>` | network `pact5` fork | Lowest block height to index. |
| `--from-genesis` | `false` | Index full history starting from each chain's genesis height instead of the `pact5` fork. |
| `--enable-indexer-rest` | `false` | Also mount the 6 `chainweb-data` REST endpoints (`/txs/...`, `/stats`). |

## Kadena GraphQL API (`/graphql`)

The GraphQL schema implements Kadena's Relay-compatible node interface (`Node`, base64 `Type:payload` global IDs), cursor pagination (`first`, `last`, `after`, `before`), Prisma-compatible `parametersFilter` JSON filtering, and complexity bounds.

### Root Queries (26)

| Category | Queries |
| --- | --- |
| Blocks & Network | `block`, `blocksFromDepth`, `blocksFromHeight`, `completedBlockHeights`, `graphConfiguration`, `lastBlockHeight`, `networkInfo` |
| Transactions | `transaction`, `transactions`, `transactionsByPublicKey`, `transactionsByPactCode` |
| Events & Transfers | `events`, `transfers` |
| Accounts & Balances | `balance`, `fungibleAccount`, `fungibleAccountsByPublicKey`, `fungibleChainAccount`, `fungibleChainAccounts`, `fungibleChainAccountsByPublicKey`, `nonFungibleAccount`, `nonFungibleChainAccount`, `tokens` |
| Live Node Queries | `pactQuery` (executes read-only Pact via `/local`), `gasLimitEstimate` |
| Relay Global Lookup | `node`, `nodes` |

### Real-Time Subscriptions (5)

Subscriptions push directly from the writer's Tokio broadcast channel on every SQLite commit rather than polling the database:

| Subscription | Arguments | Behaviour |
| --- | --- | --- |
| `newBlocks` | `chainIds`, `quantity` (default `20`, max `100`) | Emits the latest blocks immediately, then pushes newly committed blocks newest-first. |
| `newBlocksFromDepth` | `chainIds`, `minimumDepth`, `quantity` | Emits blocks once they reach `minimumDepth` confirmations. |
| `transaction` | `chainId`, `requestKey` | Emits immediately if indexed; otherwise checks the node's mempool if available and emits once committed. |
| `transactions` | `quantity` (default `20`, max `100`) | Emits latest transactions immediately, then streams each commit's transactions. |
| `events` | `qualifiedEventName`, `chainId`, `minimumDepth`, `parametersFilter`, `quantity` | Streams matching events once they reach `minimumDepth`. |

### Example GraphQL Query

```graphql
query RecentTransfers {
  networkInfo {
    networkId
    coinsInCirculation
    transactionCount
  }
  transfers(fungibleName: "coin", first: 10) {
    edges {
      node {
        chainId
        senderAccount
        receiverAccount
        amount
        block {
          height
          creationTime
        }
      }
    }
  }
}
```

## Opt-In `chainweb-data` REST Endpoints

Pass `--enable-indexer-rest` (standalone or in `pactbox-chainweb-node`) to mount the six `chainweb-data` REST endpoints over the same SQLite index:

| Endpoint | Query Parameters | Purpose |
| --- | --- | --- |
| `GET /txs/account/{account}` | `token` (default `coin`), `chain`, `minheight`, `maxheight`, `limit`, `offset`, `next` | Account transfer history. |
| `GET /txs/events` | `search`, `name`, `param`, `modulename`, `chain`, `minheight`, `maxheight`, `limit`, `offset`, `next` | Filtered Pact event search. |
| `GET /txs/txs` | `requestkey` (required) | All occurrences of a transaction by request key. |
| `GET /txs/search` | `search` (FTS5 trigram code search) or `pactid` (up to 50 steps), `limit`, `offset`, `next` | Search transactions by Pact code substring or continuation `pactId`. |
| `GET /txs/recent` | — | Most recent canonical transactions. |
| `GET /stats` | — | Network statistics including `transactionCount` and exact `coinsInCirculation`. |

Responses match `chainweb-data`'s JSON conventions: aeson-sorted keys, `<coinbase>` as the request key for coinbase entries, default page size `10` (maximum `250`), `offset` or opaque `Chainweb-Next` cursor header (exposed via `Access-Control-Expose-Headers`), and plain-text error responses.

:::info FTS5 Trigram Search Difference
`/txs/search?search=...` uses SQLite FTS5 trigram matching, which is case-insensitive and treats `%` and `_` literally, whereas legacy Postgres `chainweb-data` used case-sensitive `LIKE` wildcards.
:::

## Circulating Supply Calculation

Both GraphQL `networkInfo.coinsInCirculation` and REST `GET /stats` compute circulating KDA deterministically in exact `pactbox-num` decimal arithmetic:

1. **Miner rewards**: For every indexed chain from `genesis_height + 1` to its indexed head, sums exact per-height miner rewards across all historical chain-graph transitions (for example the 10-chain to 20-chain transition on `mainnet01` and `testnet04`) using `pactbox_chainweb_pact::rewards_between`.
2. **Genesis allocations**: Adds all genesis allocation releases from `pactbox-chainweb-genesis` whose release timestamp is at or before the latest indexed block time (or sums indexed genesis mints for networks without a release schedule).

## Prometheus Metrics (`GET /metrics`)

Standalone `pactbox-chainweb-indexer` serves Prometheus 0.0.4 metrics on `GET http://<service-interface>:<service-port>/metrics`:

| Metric Name | Type | Labels | Description |
| --- | --- | --- | --- |
| `indexer_blocks_indexed_total` | `counter` | — | Total canonical blocks indexed. |
| `indexer_transactions_indexed_total` | `counter` | — | Total transactions indexed. |
| `indexer_events_indexed_total` | `counter` | — | Total events indexed. |
| `indexer_reorgs_total` | `counter` | — | Total chain reorganisations handled. |
| `indexer_balance_refreshes_total` | `counter` | — | Total account balance refreshes completed. |
| `indexer_errors_total` | `counter` | — | Total transient writer errors encountered. |
| `indexer_uptime_seconds` | `gauge` | — | Seconds elapsed since the indexer started. |
| `indexer_chain_head_height` | `gauge` | `chain` | Latest indexed block height per chain. |
| `indexer_chain_lag_blocks` | `gauge` | `chain` | Blocks behind the source node's head per chain. |

## Related Guides

- [Chainweb Node & Operations](/chainweb/node) — Enable `--enable-indexer` directly inside `pactbox-chainweb-node`.
- [Manifest Schema (`pact.toml`)](/reference/manifest) — Enable `indexer = true` on local project networks.
- [CLI Reference](/reference/cli) — Use `pact devnet start` and `pact server --chains --indexer`.
