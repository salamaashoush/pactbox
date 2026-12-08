# Multi-chain REPL sessions

A REPL session normally runs on one database, as the reference REPL does,
and a single-chain session behaves exactly as the reference's. A
multi-chain session runs on a network of chains instead
(`pactbox-network`): each chain has its own database, block height, block
time and block history, chains seal blocks together as a Chainweb cut
does, and a defpact crosses chains with Chainweb's SPV proofs. It answers
[pact#1179](https://github.com/kadena-io/pact/issues/1179): tables written
on one chain are not seen on another.

## Starting one

```
pact repl --chains petersen
pact run  --chains 20 --genesis transfer.repl
pact test --chains 3 tests/
```

`--chains` takes a number of chains (1, 2, 3, 10 or 20) or a graph name
(`singleton`, `pair`, `triangle`, `petersen`, `twenty`), the graphs
Chainweb braids its chains with. `--network-id` names the network the
session's commands carry (`development` by default). `--genesis` starts
every chain with Chainweb's `development` genesis, payload for payload
(`pactbox-network/genesis/development` names the chainweb-node revision
it is copied from):

- `fungible-v1`, `fungible-xchain-v1`, `fungible-v2`, `coin` (v6) and
  `gas-payer-v1`, at the root.
- The `ns` module (v2) with the `kadena`, `user` and `free` namespaces;
  `ns-admin-keyset` and `ns-operate-keyset` hold `sender00`'s key.
- The accounts `sender00` to `sender09`, funded with 100,000,000 to
  190,000,000 and keyed with the published development keys; `multi-00-01`
  (101,000,000, both `sender00`'s and `sender01`'s keys);
  `multi-02-03-04-any` (123,400,000, any of `sender02`, `sender03` and
  `sender04`'s keys); and `e7f7634e...11805` (150), on every chain.
- The allocations `allocation00` to `allocation02`, `allocation-test01`
  and `allocation-test02`, each with an account guarded by the keyset of
  its name; on chain 0, `allocation00` to `allocation02` also hold
  100,000 to pay for releasing them.

The first block after genesis then installs the prelude, the well-known
modules mainnet has beyond its genesis, from their mainnet code
(`packages/README.md` gives the provenance): `kip.account-protocols-v1`,
`util.fungible-util`, `util.guards` and `util.guards1`. The `kip` and
`util` namespaces are guarded by `sender00`'s key, which pays for the
installs. `util.guards1` is governed by the root keyset `util-ns-admin`,
which no transaction can create under `RequireKeysetNs`, so the network
writes it into the genesis state holding `sender00`'s key; that is the
only state a local network has that no transaction made. With wall-clock
blocks (`pact server`), the prelude is in the second block.

From a script, `(env-chains 10)`, `(env-chains "petersen")` or
`(env-chains "petersen" true)` (with genesis) starts the session over on a
new network, as `(load file true)` starts it over on a new database.

## Forks

A network's version carries Chainweb's fork table: where each of its 38
forks activates on each chain, by height or by fork number. `development`
has every fork at genesis except `migratePlatformShare` and `Chainweb33`,
which never activate, and schedules no upgrade transactions, so a network
runs chainweb-node 3.2.1's rules from its first block. `--post-quantum`
(on `pact repl`, `run` and `test` with `--chains`, `pact server
--chains` and `pact devnet start`), or `post-quantum = true` on a
`pact.toml` local network (for `pact dev`, `pact devnet start --network`,
the JS test host and the playground, whose network menu offers it), puts
`Chainweb33` at genesis: SLH-DSA keys and signatures, `q:` and `x:`
principals and the `post33` gas model, which no network has yet (`docs/architecture.md`, "Unreleased upstream
changes").

Five forks change what the VM does, through the execution flags Chainweb
sets before them (`guardDisablePact*Flags`); the network takes them from
the table for each command, the gas purchase and redemption, the coinbase
and the genesis transactions, and under `development` sets only
`Chainweb33`'s, with `DisableSafeTime`, which no fork turns off:

- `chainweb228Pact` (Pact 5.1): `DisablePact51`.
- `chainweb230Pact` (Pact 5.2 and 5.3): `DisablePact52`, `DisablePact53`
  and `DisableReentrancyCheck`.
- `chainweb231Pact` (Pact 5.4): `DisablePact54`.
- `Chainweb32` (Pact 5.4.1), by fork number: `DisablePact54Fix`.
- `Chainweb33` (post-quantum signatures), by fork number:
  `DisableSlhDsaSignatures`.

Everything else a fork changes exists only in its post-fork form, which
is all `development` needs:

- Forks before `pact5` select Pact 4 behaviour, and the VM is Pact 5 only.
- Outside the VM, `chainweb228Pact` also selects the module serialiser,
  `chainweb230Pact` removes duplicates from `keys`, `chainweb231Pact`
  bounds an SPV proof's root and changes its error text, and `Chainweb31`
  starts fork numbering and changes the initial gas model (`development`
  uses `post32GasModel` throughout, `post33GasModel` with `Chainweb33`).
  `Chainweb33` also allows the SLH-DSA signature schemes.
  `migratePlatformShare` rewrites keysets at its height.
- Upgrade transactions: every version that has them (mainnet01,
  testnet04, testnet06, recap-development) schedules Pact 4 commands
  before the Pact 5 fork, and a Pact 5 node refuses to run them. Replaying
  them waits for a Pact 4 evaluator.

## Chains

Until a chain is selected, each top-level form runs on every chain in
turn, chain 0 first, as a deployment to every chain does; a value every
chain agrees on is traced once, and otherwise each chain's is traced as
`chain N: value`. A file such a form loads runs on the chain the form is
on, and may not select a chain itself.

`(env-chain-data { "chain-id": "1" })` selects chain 1: later forms run on
its database, and `chain-data` reports its block being built (height,
time and parent hash). `sender`, `gas-limit` and `gas-price` stay the
session's; `block-height`, `block-time` and `prev-block-hash` are the
chain's own and cannot be set. Chains cannot be switched while a
transaction is open.

Message data, signers, verifiers, gas settings, flags and the REPL's own
top-level definitions belong to the session and follow every chain. Loaded
modules, granted capabilities, events and the defpact in context belong to
the chain they arose on.

## Transactions and blocks

A transaction from `begin-tx` to `commit-tx` is a command on its chain:
its hash, which `tx-hash` returns, is its request key, built from the
session's message data, signers and chain data with a fresh nonce, so
`env-hash` is refused while a transaction is open. Its result (the value of
its last top-level form, with its events, write log and defpact state)
becomes an output of the chain's next block. `rollback-tx` leaves nothing
in the block.

By default each `commit-tx` seals a block on every chain once no
transaction is open anywhere: the mining schedule `pact server --chains`
and the node use (below), with no batch period and no confirmations, on
a clock that moves only for it.

- `(env-auto-mine false)` stops that; `(env-auto-mine true)` restores it.
- `(env-mine)` seals one block on every chain and `(env-mine n)` seals
  `n`; both return `Mined to height H`.

## Cross-chain defpacts

A step that yields to another chain (`(yield obj "1")`, as
`coin.transfer-crosschain` does) is recorded with the command that ran it.
On the target chain, `continue-pact` for that defpact builds the proof
from the network, mining the blocks the target needs to reach the proof's
root as a client waits for them, and redeems it as Chainweb does: the
proof is verified against the chain's own headers and the step resumes the
defpact state it carries. With no defpact in context and no id given,
`(continue-pact 1)` continues the defpact that last yielded to the current
chain.

```
(env-chain-data { "chain-id": "0" })
(begin-tx)
(defconst TRANSFER (tx-hash))
(env-data { "ks": ["6be2f485a7af75fedb4b7f153a903f7e6000ca4aa501179c91a2450b777bd2a7"] })
(env-sigs [{ "key": "368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca",
             "caps": [(coin.TRANSFER_XCHAIN "sender00" "sender01" 1.0 "1")] }])
(coin.transfer-crosschain "sender00" "sender01" (read-keyset "ks") "1" 1.0)
(commit-tx)

(env-chain-data { "chain-id": "1" })
(begin-tx)
(continue-pact 1)
(commit-tx)
```

Proofs can also be fetched and redeemed by hand:

- `(spv-proof id target)` is Chainweb's `/spv`: the proof of the output of
  the command that last yielded the defpact `id` across chains, or else of
  the command whose request key is `id`, for redemption on the chain
  `target`. It returns the object `verify-spv "TXOUT"` takes.
- `(continue-pact-with-proof step proof)` continues a defpact on the
  current chain from `proof`, that object or `/spv`'s base64 text.

Failures are Chainweb's: a proof for another chain fails with `verifyCont:
cannot redeem continuation proof on wrong targget chain`, a proof whose
target is not the yield's with `Yield provenance does not match`, a second
redemption with `Requested defpact already completed`, and a continuation
without a proof on a chain the defpact never yielded to with `No previous
defpact execution found`. `tests/chains` in `pactbox-repl` exercises each.

The natives other than `env-chains` exist only in multi-chain sessions,
and none of them takes part in the REPL's native-shadowing check, so a
single-chain script that binds one of their names behaves as it does in
the reference; `env-chains` is the one name every session resolves.

## Serving a network

`pact server --chains` serves a network of chains as a Chainweb node, so
tooling written for a node (wallets, SDK clients, deployment scripts)
runs against it unchanged:

```
pact server --chains 3 --genesis
pact server --chains twenty --genesis --port 8080
pact server --chains 10 --genesis --mining manual --miner-account miner-1 --miner-key <public key>
```

`--chains`, `--network-id` and `--genesis` are the REPL's. `--port`
(1848 by default, Chainweb's service port) listens on `127.0.0.1`. With
no `--chains`, `pact server CONFIG` is the reference's single-database
`pact -s` server, unchanged.

The routes are Chainweb's, under `/chainweb/0.0/<network-id>`:

- `POST chain/<id>/pact/api/v1/send`, `poll`, `listen` and `local`.
  `/poll` answers only for the keys it knows and takes
  `confirmationDepth`; `/listen` waits for the command's block, for up
  to three minutes (then 504). `/local` takes `preflight`,
  `signatureVerification` and `rewindDepth` (below).
- `POST chain/<id>/pact/spv`, body `{"requestKey": ..., "targetChainId":
  "<id>"}`, answers the proof's base64url text as a JSON string.
- `GET cut` (with `maxheight`), `GET chain/<id>/header` (paged by
  `limit`, `next`, `minheight` and `maxheight`), `GET
  chain/<id>/header/<hash>` and `POST chain/<id>/header/branch`, each
  header base64-encoded or, with `Accept:
  application/json;blockheader-encoding=object`, as an object
  (`/header/<hash>` also as `application/octet-stream`).
- `GET chain/<id>/payload/<hash>/outputs` and `POST
  chain/<id>/payload/outputs/batch` (a list of payload hashes, or
  `{"heights": [...], "hashes": [...]}`, up to 1,000).
- `GET /info` and `GET /health-check` at the root, and the on-demand
  mining client's `POST /make-blocks` (`{"<chain>": n, ...}`).

The routes are `pactbox-chainweb-rest`'s, which the node (`pactbox-chainweb-node`)
serves too; the network is one backend of them (`pactbox-network`'s
`rest` feature).

Bodies, status codes and error texts are Chainweb's, and so is what
happens to a command. `/send` refuses a whole batch if any command fails
the mempool's checks, with Chainweb's text for each (`Transaction
"<key>" at index 0 failed with: Transaction time-to-live is expired`):
gas limit (150,000 a block) and price (at least 10^-8, at most twelve
places), creation time and TTL against the clock and against the block's
parent, chain and network id, hash and signatures, a request key already
seen or badlisted, a gas purchase that fails, and a continuation of a
defpact that has completed (`pactbox-chainweb-mempool` and the Pact service's
pre-insert check). A command repeated in one batch has one result, at its
last position, and runs once. An accepted command buys its gas
limit's worth from the sender through `coin.buy-gas` (inside a gas
station's `GAS_PAYER` capability when a signer is scoped to one), is charged the
initial gas for its size and signatures, has its verifier plugins
(`allow`, `signed_list`, `hyperlane_v3_message`) checked, runs, and redeems the rest to the miner with `coin.redeem-gas`,
so the sender's balance falls by the gas it used times its price and
the result carries the fee's `TRANSFER` event. Every block opens with
the miner's coinbase, Chainweb's reward table divided among the
network's chains. A command that can no longer pay when its block is
built is dropped and badlisted, as `/poll` then reports. Without
`--genesis` there is no `coin`: commands run with Chainweb's flags but
the simple namespace policy and no fees.

Blocks are created at the system clock's time (the network seals a
first round at start, so its heads are current) and mined:

- `on-demand` (the default): as devnet's mining trigger mines, from the
  transactions `/send` takes in rather than through a proxy
  (`pactbox_chainweb_pact::MiningSchedule`). Two rounds at start; commands
  arriving within 50 ms of the first are taken together, then sealed by
  two rounds 50 ms apart (the first takes them in) and a round a second
  until they have five confirmations; after ten seconds without
  commands or rounds, a round. A `/send` answers before its block is
  sealed, so `/listen` (or `/poll` once it is) gives the result, and
  `/spv` answers once the target chain has reached the proof's root.
- `manual`: only `POST /make-blocks`. Chains advance together, so the
  largest count asked for is the number of rounds.

`/local` runs a command as the first of a new block on the chain's head,
as Chainweb's `readFromNthParent` does, so the block being built (the
commands sent since the last round, and the miner's next coinbase) is not part of what it sees. With
`rewindDepth=n` the new block's parent is the block `n` below the head:
the command reads the database as that block left it, with that block's
modules and tables, and runs with the chain data, forks and SPV headers
of its child, so `metaData.blockHeight` is the parent's height plus one.
A depth past the genesis block runs on the genesis block, as Chainweb's
does; Chainweb sets no other limit, and the chains keep their whole
history, so no depth is refused. With `preflight=true` the gas purchase,
payload and redemption run on that block too. Nothing a `/local` writes
is kept.

Differences from a node: chains seal blocks together, so a cut's chains
are always at one height; the cut's `id` hashes the heads in chain order
(a node's follows its hash map); headers carry no proof of work (the
development target, nonce 0); and `/info` reports this build's version.

Not served yet:

- `/spv2`, event proofs and `/spv/eth`.
- `/payload/<hash>` without outputs, the block and mempool routes, and
  header update streams.

## Reads as of an earlier block

Each sealed block records the ids of the transactions it holds (`Block`'s
`first_tx_id` and `end_tx_id`, Chainweb's `endingtxid`). `Chain::as_of`
runs code on the chain as a block's child would see it, and the database
side is `PactDb::begin_scope_at(end_tx_id)`: a scope, as a preflight's
discarded block is, opened over the database as it stood before that
transaction, and undone by `discard_scope`. Inside it every read and
write takes the ordinary path, so a rewound `/local` cannot behave
differently from one at the head except in what it finds.

- In memory, a chain's database is opened with history
  (`MemoryDb::with_history`): each committed write also appends the value
  it replaced to a journal under its transaction id. Opening the scope
  undoes the journal's entries from the bound on, newest first, recording
  each replaced value in the scope so that discarding it redoes them.
  The REPL's database keeps no journal and stays a map of latest values:
  the only cost there is a branch on commit and on a write outside a
  transaction, and a scope can open only at the current id. Versioning
  every entry instead (a list of values per key, read by binary search)
  would make every read at the head pay for the history, the case that
  runs on every command and REPL form, to speed up a rewind that touches
  only the writes since the bound.
- On SQLite every row is already kept under its transaction id. The
  scope is a savepoint in which the user tables created from the bound on
  are dropped and every row written from the bound on is deleted;
  discarding rolls the savepoint back. When each table was created comes
  from `UserTableCreation`, which the backend fills as it creates a table
  (the reference's schema has no such record, and ignores the table).
  The module cache is emptied when the scope opens and when it closes.
  Bounding every read by the transaction id instead (`txid < bound`, as
  Chainweb's checkpointer does) would need a second read path for rows,
  keys and table existence, and somewhere for the scope's own writes that
  rows from after the bound do not shadow.

Either way the cost of a rewind is the number of writes since the bound,
paid once per `/local`, and the head pays nothing.
