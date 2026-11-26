# Multi-chain REPL sessions

A REPL session normally runs on one database, as the reference REPL does,
and a single-chain session behaves exactly as the reference's. A
multi-chain session runs on a network of chains instead
(`kda-pact-network`): each chain has its own database, block height, block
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
every chain with the development genesis: the `coin` contract and its
interfaces, the `ns` module with the `free`, `user`, `kadena` and `util`
namespaces, and the accounts `sender00` to `sender09`, funded and keyed
with the published development keys.

From a script, `(env-chains 10)`, `(env-chains "petersen")` or
`(env-chains "petersen" true)` (with genesis) starts the session over on a
new network, as `(load file true)` starts it over on a new database.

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
transaction is open anywhere.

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
defpact execution found`. `tests/chains` in `kda-pact-repl` exercises each.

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
pact server --chains twenty --genesis --mining interval:5000 --port 8080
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
  `signatureVerification` and `rewindDepth`.
- `POST chain/<id>/pact/spv`, body `{"requestKey": ..., "targetChainId":
  "<id>"}`, answers the proof's base64url text as a JSON string.
- `GET cut` (with `maxheight`), `GET chain/<id>/header` (paged by
  `limit`, `next`, `minheight` and `maxheight`), `GET
  chain/<id>/header/<hash>` and `POST chain/<id>/header/branch`, each
  header base64-encoded or, with `Accept:
  application/json;blockheader-encoding=object`, as an object
  (`/header/<hash>` also as `application/octet-stream`).
- `GET /info` and `GET /health-check` at the root, and the on-demand
  mining client's `POST /make-blocks` (`{"<chain>": n, ...}`).

Bodies, status codes and error texts are Chainweb's, and so is what
happens to a command. `/send` refuses a whole batch if any command fails
the mempool's checks, with Chainweb's text for each (`Transaction
"<key>" at index 0 failed with: Transaction time-to-live is expired`):
gas limit (150,000 a block) and price (at least 10^-8, at most twelve
places), creation time and TTL against the clock and against the block's
parent, chain and network id, hash and signatures, a request key already
seen, and a gas purchase that fails. An accepted command buys its gas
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

- `on-demand` (the default): a round for each `/send` batch, after an
  empty round if the heads are older than the block delay (30 seconds),
  so a command created now is never in its block parent's future; and
  whatever rounds a `/spv` proof's target chain still needs.
- `interval:MS`: a round every `MS` milliseconds.
- `manual`: only `POST /make-blocks`. Chains advance together, so the
  largest count asked for is the number of rounds.

Differences from a node: chains seal blocks together, so a cut's chains
are always at one height; the cut's `id` hashes the heads in chain order
(a node's follows its hash map); headers carry no proof of work (the
development target, nonce 0); and `/info` reports this build's version.

Not served yet:

- `rewindDepth` other than 0 is refused with a 400: the in-memory
  database keeps only each entry's latest value, so the chains cannot read
  as of an earlier block. SQLite keeps every version under its
  transaction id, so reads below a block's first id would serve it once
  the network records that id per block and serves its chains from
  SQLite; the in-memory backend would need a version history per entry.
- `/spv2`, event proofs and `/spv/eth`.
- The payload, block and mempool routes, and header update streams.
