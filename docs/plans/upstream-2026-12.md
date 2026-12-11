# Upstream catch-up and what comes next (2026-12-05)

Where kda-community's pact-5, chainweb-node and the rest of the
organisation stand against kadena-rs, what that asks of us, and the order
to do it in. Baselines: Pact 5.4.1 and chainweb-node 3.2.1, which
kadena-rs matches. The full research notes behind this plan are the three
reports summarised in "Sources" at the end.

## Where upstream is

- Nothing is released past Pact 5.4.1 or chainweb-node 3.2.1. pact-5
  master carries build and dependency work only (GHC 9.14, crypton,
  base16/base64 packages, special-form docs); chainweb-node master has a
  comment and a compiler bump. Every consensus change is in an open PR,
  mostly without reviews; the maintainers merge their own work.
- Forks are voted, not dated. Since 3.1 a fork activates when 2/3 of an
  epoch's blocks (14,400 blocks, 120 of them counting) vote for it. Live
  mainnet on 2026-12-05: every chain near height 7,465,411, fork number 1
  (the 3.2 fork), zero votes. The earliest fork 2 can activate is height
  7,488,000 (around 2026-12-13), and only if a release voting for it ships
  before the epoch at 7,473,600; none exists.
- The next hard fork announced is post-quantum signatures, to ship on
  "Chainweb Revolution" (community post, 2026-11-27): the node split into
  a consensus layer and per-chain payload providers (Pact, EVM through
  kadena-reth, or Minimal). It has no date, and KIP-0041 (SLH-DSA) is
  still a draft.
- testnet06 is down (API 502, bootstrap nodes refuse connections), so no
  live check against it is possible today.

## Checked against upstream today

The todo template ran against Haskell chainweb-node 3.2.1 in development
mode (Docker, chainweb-mining-client 0.8 at constant delay):

- `pact deploy` to it: namespace, keyset, two fundings and the module on
  20 chains, the same gas per step as on our devnet (251, 135, 230,
  5,841); a second deploy sends nothing.
- `pact test --node <haskell>` and a remote network pointing at it: 27
  `.repl` and 5 vitest tests pass. That needed two fixes, committed:
  a node without `/dev/*` routes is now the remote network its `/info`
  describes (`2c6eb3d`), and remote targets get timeouts measured in
  blocks (`c0f4f19`).
- The playground, through "A node by its URL": deploy (50 transactions),
  then the dApp preview adds a todo signed by the dev wallet; the row
  reads back from the Haskell node's own `/local`.

## Order of work

Sizes: S is up to a day, M a few days, L a week or more.

### 1. Consensus divergences from 3.2.1 (now)

Status: done; each checked against a live chainweb-node 3.2.1.

1. Intra-block duplicate commands. `crates/kda-chainweb-pact/src/block.rs`
   refuses a block that repeats a command (`seen` beside `in_block`).
   3.2.1's `execExistingBlock` checks every transaction against the state
   before the block (`blockHandlePreCoinbase`) and runs a repeat twice. A
   miner publishing such a block would split kadena-rs nodes off. Drop the
   check from incoming-block validation, keep it for block building and
   the mempool, pin it with a test. S.
2. `--compact-transaction-index` cuts the index at the 2,000-block keep
   depth, below the two-day TTL window duplicate detection reads
   (upstream #57 found the same in Haskell). Floor the cut at the TTL
   window. S.
3. `enableLocalTimeout` is refused as an unknown config key; support it
   and #48's `localTimeout` (default 2 s) through the VM interrupt the
   block time limit already uses. S.

### 2. Pact 5.4.1 gaps found while checking (now)

Status: items 1 and 2 done (the bare-name page prints as plain markdown,
not 5.4.1's pandoc rendering; `docs/architecture.md`). Item 3 waits for
the reference clone to move past 5.4.1.

1. A bare native name. In 5.4.1 the REPL prints the native's
   documentation (`keys-2`) and a file holding one loads successfully;
   kadena-rs fails both with `Cannot find module:  keys-2`, against its own
   `docs/reference/repl-and-values.md`. S-M.
2. `EvalError::Keccak256` drops the detail 5.4.1 prints
   (`: Base64-encoded bytestring has invalid size`). S.
3. Copy `error.md` and `pure.md` (pact-5 #21) when the reference clone
   moves past 5.4.1, or the docs conformance test fails then. S.

### 3. Networks and tooling that are wrong today

Status: done. The local faucet keeps its funds in genesis state, so the
development accounts keep Chainweb's genesis balances.

1. testnet06's faucet is `coin-faucet-v1` in namespace `faucet`
   (`kda-community/testnet06`, `transactions/8-deploy-faucet.yaml`),
   governed by `user.faucet-admin`, gas-payer account
   `c:qMjAt3qVzls1RV3Ecbfs_H41UsOo-6Lj1jUjyuadxSo`. kadena-rs uses
   testnet04's `n_d8cbb935f9cd9d2399a5886bb08caed71f9bad49.coin-faucet`
   in `kda-chainweb-version` (`versions.rs`), `kda-pact-network`
   (`install.rs`), `packages/faucet` and two tests. Make the local
   prelude byte-match testnet06 and point funding at it; confirm with a
   live `/local` once testnet06 answers. M.
2. `packages/kip` and `packages/util` record mainnet01 deployments only;
   testnet06 has both on all 20 chains (`3-deploy-kip.yaml`,
   `4-deploy-util.yaml`). S.
3. `packages/wallet-magic` points mainnet at the dead `api.chainweb.com`.
   S.
4. Cross-chain resume should refuse a transfer past the 525,600-block
   SPV window, after which it is burnt, instead of failing at the node.
   S.
5. Test framework leftovers: `pact test`'s summary has no rstest counts;
   component tests in the playground share the dApp's network module;
   `@pact-toolbox/unplugin` sets a server alias Vite 6 ignores
   (`environments.ssr.resolve.alias`), so a scaffold's `vite.config.ts`
   fails its type check. S each.
6. Playground, from today's run against a custom node: the Deploy pane
   labels every target "local"; the in-browser network and a custom
   development node are both shown as "development"; a custom node took
   50 transactions for 5 steps, so check it deploys to every chain the
   node serves. S each.
7. Land `chore/deps-latest` (`~/Workspace/kadena-rs-deps`): rebase on
   main, then decide on its one design change (rustls moves from `ring`,
   which rustls deprecated, to `aws-lc-rs`, reversing a documented
   choice), and on the Next template building with `--webpack` until the
   Next adapter supports Turbopack. moonproof's `indexer-client` has the
   same rustls deprecation. M.

### 4. Live verification (waits on testnet06)

Status: open; testnet06 answered 502 on 2026-12-05.

1. One round on testnet06: fund a key from the faucet, deploy the todo
   project, use it from the playground's dApp, run `pact test` with a
   remote target, smoke-test the four wallet adapters. M.
2. Mainnet shadow mode no longer needs ~600 GB: the community snapshot
   server publishes a daily compacted Pact SQLite set (57.3 GB, compacted
   at height 6,424,368) with the file names the importer reads. Test the
   importer on a compacted database, and fix the operator guide's
   `--at 5600000` example, which is below the compaction height. M.

### 5. Post-quantum, the next fork (prepare now, gate when it lands)

Upstream order is #43 (signature schemes as a version rule), then #45
(Pact 5 request parsing), then #44 (post-quantum) with pact-5 #4.

Status: items 1, 2 and 4's #33 and #12 are implemented on `main`, with
SLH-DSA signing through the CLI, keystore, JS packages, wallets and
playground (`docs/performance.md` has the numbers), off on every network and in every session unless
asked for (`Chainweb33` at never, `DisableSlhDsaSignatures` and
`DisableSafeTime` set by default, `EnforcePredicatesFormats` unset;
`--post-quantum` turns the fork on locally). `docs/architecture.md`,
"Unreleased upstream changes", lists what is implemented and where the
choice made here departs from the drafts, including item 3's two
issues. The network-id and duplicate-command rules (#42) wait for a fork.

1. Pact side, behind a flag: SLH-DSA SHA2 128s/192s/256s verification
   (FIPS 205, KIP-0041 HashSLH-DSA with context `CHAINWEB`), `q`-format
   keys, `q:` and `x:` principals, `FlagDisableSlhDsaSignatures`. Read
   pact-5's `post_quantum` branch and pick a vetted SLH-DSA crate first.
   L (M with a crate).
2. Chain side: `Chainweb33` at fork number 2 (generalise
   `Fork::by_fork_number`, which hard-codes `Chainweb32`), the allowed
   schemes as a version rule, `post33GasModel` (per signature: ED25519
   21, WebAuthn 526, SLH-DSA 816, 1,584, 3,992). M.
3. Two upstream issues to raise before it freezes: a leading `q` is
   stripped from every key in keyset-failure error text with no flag,
   which changes on-chain error text; an empty keyset becomes `x:`
   instead of `w:`.
4. Smaller flagged changes to add when their PRs merge: `read-keyset`
   enforcing the predicate format (pact-5 #33), the time overflow fix
   (#12, #9), network-id and duplicate-command block rules (chainweb-node
   #42, which needs its own fork). S each.

### 6. Chainweb Revolution (designed in `revolution.md`)

Status: M0 to M5 done; `revolution.md` section 13 tracks the rest.

Not close: no reviews, Pact SPV proof creation disabled on the branch,
development genesis hashes inconsistent. For mainnet and the testnets it
changes architecture, storage and API, not consensus.

1. When it nears merge, S each: the `HashedAdjacentRecord` fork and its
   proof-of-work input; snapshot import reading `BlockHistory2` (with
   #55's `ctxData`); the new payload P2P routes; `/info`
   `nodePayloadProviders`; miner rewards in GStu; the `digraph` graphs
   (d4k4 and the rest); the `evm-*` versions; re-pinning the development
   genesis once upstream settles it.
2. The config schema (`payloadProviders` with #52's chain ranges, moved
   and removed keys) and the API removals (`/block*`, update-stream
   fields, Pact SPV routes replaced by `/spv/chain/...`). M.
3. A Minimal payload provider, node and simulator. M.
4. An EVM payload provider (Engine API with JWT, Eth header Merkle
   payload hash, withdrawal rewards, reth orchestration) belongs in the
   node, not the browser simulator. L to XL.
5. With it or after: `/info`'s `ForkHeight` JSON and `nodeForkNumber`
   (#34), `/send` and `/local` error texts (#45), padded base64url
   refused (#47). S each.

### 7. Ecosystem tools

Status: open.

- kda-tool: mnemonic key import (1.2) M; `hash` and polling unsigned
  YAML (1.3) S each.
- APT `.deb` packaging, which the community now publishes: M, waits on
  the publishing decision below.
- kadena-replay, pact-db-snapshot: track (no assets yet beyond the
  snapshot server).

### 8. Already planned, unchanged

From `ROADMAP.md`: the L1 emitter as a printer of the lowered IR, back
ends reading the type checker's types, the JS audit's open medium items,
and the external steps (publishing this repository and `../barq`, the
first release tag, moonproof 0.3.0).

## Decisions

Decided: `aws-lc-rs` for TLS (taken with the dependency upgrade);
post-quantum implemented ahead of upstream, off on every network; the
Revolution built on main as `revolution.md`'s section 11 records.
Upstream defects are documented, and filing them waits for the owner.

Decided on 2026-12-11:

- Ed448 stays in `Chainweb33` beside SLH-DSA, one post-quantum and
  post-AI fork as the community roadmap (2026-12-09) presents it, though
  chainweb-node's `post_quantum_2` does not list `ED448` yet.
- Signature parsing follows pact-5's `post_quantum` branch head (padding
  refused, signatures read by form), not the older pact-5 commit
  chainweb-node's `post_quantum_2` pins.
- SLH-DSA signs hedged by default, as FIPS 205 makes it; in the owner's
  words, "lean into the industry standard and the experience from other
  ecosystems". Deterministic signing stays for recorded vectors.

Asked on 2026-12-05:

- Whether to take `aws-lc-rs` for TLS (section 3.7).
- Whether kadena-rs should implement post-quantum ahead of a merged KIP
  (section 5), and whether to raise the two issues upstream in your name.
- Whether to run mainnet shadow mode from the 57.3 GB community snapshot
  (section 4.2).

## Keeping up

Re-run this survey when a release or a fork vote appears: `gh pr list
--state all` on pact-5 and chainweb-node, the live fork state in mainnet
headers (low 32 bits of the first header word: fork number; high 32 bits:
votes times 1,000), and the community blog.

## Sources

Read on 2026-12-05: kda-community/pact-5 (5.4.1..master, PRs #1-#33,
issues #8, #9), kda-community/chainweb-node (3.2.1..master, PRs #12-#57,
issues #21, #27, #39-#41), KIPs, DAO-Proposals, testnet06, kda-tool,
chainweb-mining-client, kadena.js, chainweb-data, the snapshot server
and the community blog. Claims in sections 1.1, 2.1 and 3.1 were checked
against the upstream source and the reference binary, not only read.
