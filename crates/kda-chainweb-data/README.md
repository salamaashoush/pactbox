# Recorded chain data

Copied from chainweb-node (`kda-community/chainweb-node`) at revision
`4a16005f8eb9f11cbbfe19bda5e67aa958931aa4` (tag `3.2.1` plus three
commits) by `extract.py`, which takes the base64url text of chainweb-node's
generated modules unchanged:

- `genesis/<Module>.json` from `src/Chainweb/BlockHeader/Genesis/<Module>.hs`:
  `payloadHash` is the module's `expectedHash`, then `minerData`,
  `coinbase` and `transactions` (each `[transaction, output]`), the JSON
  shape of Chainweb's `/payload/<hash>/outputs`. Modules:
  `Mainnet0Payload` to `Mainnet9Payload`, `Mainnet10to19Payload`,
  `Testnet040Payload`, `Testnet041to19Payload`,
  `RecapDevelopment0Payload`, `RecapDevelopment1to9Payload`,
  `RecapDevelopment10to19Payload`, `Development0Payload`,
  `Development1to19Payload`.
- `upgrades/<Module>.txt` from `src/Chainweb/Pact/Transactions/<Module>.hs`:
  one command per line, the unpadded base64url of its JSON, in the
  module's order. Modules: `Mainnet0Transactions` to
  `Mainnet9Transactions` (coin v2 per chain, mainnet01 and testnet04),
  `RecapDevelopmentTransactions` (coin v2, recap-development),
  `CoinV3Transactions`, `CoinV4Transactions` (fungible-xchain-v1 and coin
  v4), `CoinV5Transactions`, `CoinV6Transactions` and
  `MainnetKADTransactions` (the remediation at the twenty-chain fork).
  `FungibleV2Transactions` and `OtherTransactions` belong to testnet06,
  which is not defined here.
- `tests/golden/<version>-block-hashes-expected.txt` from
  `test/golden/`: each chain's genesis header hash, padded base64url, in
  chain order, for mainnet01, testnet04 and recap-development (the
  versions chainweb-node's `Chainweb.Test.BlockHeader.Genesis` checks;
  its development file is stale and not copied).

Which payload a chain starts from and which upgrade runs at which fork are
`kda-chainweb-version`'s definitions (`src/versions.rs`), transcribed from
`src/Chainweb/Version/{Mainnet,Testnet04,RecapDevelopment,Development}.hs`
at the same revision.

`tests/genesis.rs` checks that every payload hashes to its recorded hash,
that the genesis headers built over them hash to the golden hashes, and
that every upgrade command decodes.

To move to another revision: run `python3 -I extract.py <chainweb-node>`
from this directory, copy the golden files, update the revision here, and
check the version definitions against that revision's `Version/*.hs`.

## Recent mainnet blocks

`fixtures/mainnet01-recent.json` holds four consecutive blocks of each of
mainnet01's twenty chains, heights 7,439,002 to 7,439,007, ten blocks
below the heads, recorded on 2026-11-26 (POSIX time 1795714285, in the
file) from `https://fr-1.chainweb-community.org`, the first of
chainweb-node's `mainnetBootstrapHosts` (`src/P2P/BootstrapNodes.hs`), by

```
cargo run -p kda-chainweb-sync --example record_blocks -- \
  https://fr-1.chainweb-community.org mainnet01 \
  crates/kda-chainweb-data/fixtures/mainnet01-recent.json 4 10
```

through `RestSource` and its pacer: one cut, then per chain one branch
page of headers and each payload with its outputs. Headers are the binary
encoding in base64url; payloads are as the node served them, hashes
included, and both are checked against their hashes when read.
`tests/recent.rs` uses them without the network.

They are not enough to run the blocks: that needs each block's parent
Pact state, which a bootstrap node's P2P API does not serve. What the
blocks touch is coin's module (stored in Pact 4's format, so its load gas
depends on those bytes), the miner's and senders' `coin-table` rows, and
the parent's ending transaction id; the first two need a service API
(`/local` at the parent) or a snapshot of a node's Pact database.

## Mainnet headers

`fixtures/mainnet01-headers.json` holds every header
`https://fr-1.chainweb-community.org` had, on every chain that existed
there, at the heights of these windows: 0 to 13, 238 to 241, 452,758 to
452,761, 452,878 to 452,881, 530,498 to 530,501, 771,358 to 771,361,
771,412 to 771,416, 771,478 to 771,481, 852,052 to 852,057, 852,118 to
852,121, 7,156,798 to 7,156,801, 7,430,279 to 7,430,281, 7,430,398 to
7,430,401, 7,439,001 to 7,439,006 and 7,439,038 to 7,439,041. 1,033
headers, one of them an orphan, recorded on 2026-11-26 (POSIX time
1795718588, in the file) by

```
cargo run -p kda-chainweb-sync --example record_blocks -- \
  https://fr-1.chainweb-community.org mainnet01 \
  crates/kda-chainweb-data/fixtures/mainnet01-headers.json headers \
  0-13 238-241 452758-452761 452878-452881 530498-530501 771358-771361 \
  771412-771416 771478-771481 852052-852057 852118-852121 \
  7156798-7156801 7430279-7430281 7430398-7430401 7439001-7439006 \
  7439038-7439041
```

through `RestSource::headers` (`GET header?minheight&maxheight`, paged at
the node's 20 entries, paced by its pacer). The windows cross the first
epochs' twelve-block adjustments, the first full-window one, the last
epochs before and after `oldTargetGuard`, `skipFeatureFlagValidation`, the
last legacy and first averaged adjustment around `oldDAGuard`, the
twenty-chain transition with the new chains' genesis and first epoch, the
fork number's rise to 1 at 7,156,800, a fork epoch's vote counting and
reset, and a recent epoch boundary; 7,439,001 to 7,439,006 are the parents
and adjacent parents of the recent blocks above. A header validates
against the headers below it in its window, so the lowest height of each
window is recorded only as their parents. `tests/consensus.rs` uses them
without the network; testnet04 has no bootstrap node and development no
public network, so `tests/synthetic.rs` grows those from their genesis.

## Development snapshot

`fixtures/development-snapshot` holds chainweb-node's Pact databases of
the development network's chains 0 and 1 and the blocks it made, for
importing a chain's state at a block and running the blocks after it
(`kda-chainweb-store`, `tests/snapshot.rs`). Recorded on 2026-11-26 from
chainweb-node 3.2.1 (kda-community release `3.2.1`, the
`ubuntu-22.04` binary, revision `d89bb5307`) and chainweb-mining-client
0.8 (`ubuntu-22.04`), both run as x86_64 binaries under emulation in a
Docker container (`ubuntu:22.04` with `ca-certificates libmpfr6 libgmp10
libssl3 libsnappy1v5 zlib1g liblz4-1 libbz2-1.0 libgflags2.2 zstd`):

```
chainweb-node --chainweb-version=development --database-directory=/db \
  --disable-pow --enable-mining-coordination --mining-public-key=<sender00> \
  --service-port=1848 --service-interface=0.0.0.0 --enable-private
chainweb-mining-client --node=127.0.0.1:1848 --no-tls --worker=on-demand \
  '--on-demand-interface="0.0.0.0"' --on-demand-port=1790 \
  --public-key=<sender00>
```

Blocks were mined on demand (`POST /make-blocks`) and the commands in
`requests/` sent to `/send`, built by `pact request` and signed with
`sender00`, the development network's public test key. On chain 0: at
height 7 a module `free.snap-test` with a table and a row (`a1`) and a
transfer (`a2`); at 10 a transfer (`b1`) and a call that runs out of gas
in `keys` (`b2`); at 11 a second module `free.snap-two` whose deployment
creates a table and writes to the first one's (`b3`), a cross-chain
transfer to chain 1 (`b4`) and a failing `enforce` (`b5`); at 17 a read
and a write of the first table (`b6`) and its `keys` (`b7`). On chain 1,
at 18, the transfer's continuation (`c1`), proved with the node's
`/spv` proof. Both chains end at height 20.

`chain-<id>.sqlite.zst` is the node's `0/sqlite/pact-v1-chain-<id>.sqlite`
after it stopped, as `VACUUM INTO` copies it (the node's own backup copies
it so), compressed with `zstd -19`: 22 KB and 20 KB, from 250 KB and
217 KB. `blocks.json` holds every chain's blocks from height 1 to the
node's cut (heights 19 to 21; chains 0 and 1 end at 20) in the format of
the recordings above, recorded through `RestSource` from the node, run
again later with its database unchanged, by

```
cargo run -p kda-chainweb-sync --example record_blocks -- \
  http://localhost:1848 development <file> 30 0
```

The genesis blocks are the recorded development payloads above.

`service.json` holds the node's answers to the service API: `/local` for
the commands `requests/l1.yaml` to `l4.yaml` build (`pact request -l`),
plain on chain 0, with `preflight=true` on chains 0 and 1, and with
`rewindDepth=12` (the state at height 8) on chain 0; and `/poll` for the
request keys of `a1` to `b7` on chain 0 and `c1` on chain 1. Each entry
has the command or keys sent, the status and the body as the node sent
it. `kda-chainweb-node`'s `tests/node.rs` replays them against its own
node.

## Development service

`fixtures/development-service` holds chainweb-node 3.2.1's answers to
its service API over a development network of its own, for the routes
that read blocks and build proofs (`kda-chainweb-rest`,
`tests/recorded.rs`, and `kda-chainweb-node`, `tests/service.rs`).
Recorded on 2026-11-26 from the `cw-node:3.2.1` image (the binaries of
the development snapshot above) in a fresh container on its own volume,
removed afterwards:

```
chainweb-node --chainweb-version=development --database-directory=/db \
  --disable-pow --enable-mining-coordination --mining-public-key=<sender00> \
  --service-port=1848 --service-interface=0.0.0.0 --p2p-port=1789 \
  --enable-private --log-level=warn --disable-telemetry-logger --header-stream
chainweb-mining-client --node=127.0.0.1:1848 --no-tls --worker=on-demand \
  '--on-demand-interface="0.0.0.0"' --on-demand-port=1790 \
  --public-key=<sender00>
```

Blocks were mined on demand and the commands in `requests/` sent to
`/send`, formatted by pact 5.4.1's `pact -a` and signed with `sender00`.
On chain 0: at height 7 a module `free.ev-test` whose capabilities are
events of a string, an integer and a decimal (`NOTE`), a boolean (`FLAG`)
and a module reference (`REF`) (`e1`); at 8 a transfer (`e2`), a `NOTE`
event (`e3`) and a failing `enforce` (`e4`); then one block each for a
`FLAG` event (`f1`, 10), a `REF` event (`g1`, 11), a decimal of 19 places
(`h1`, 12), an integer of 2^256 (`i1`, 13), and a cross-chain transfer to
chain 1 (`x1`, 14). On chain 1, a continuation of it without a proof,
which fails (`c1`, 18), and with the node's `/spv` proof (`c2`, 19). The
node's cut was at heights 25 to 27 when the answers were recorded.

- `blocks.json`: every chain's blocks from height 1 to that cut, by
  `record_blocks` (see above) with `40 0`.
- `service.json`: each request (`method`, `path`, `body`, `contentType`,
  `accept`) with the node's `status`, `Content-Type` (`responseType`, absent
  when the node sent none) and body: `/spv2` events and result proofs over
  SHA-512/256 and Keccak-256 for every command above and their refusals
  and decoding errors; `/hash`, `/hash/branch`, `/block`, `/block/branch`
  and `/header/branch` pages, cursors and bound limits; payloads and
  batches by height; `/info`, `/cut`, `/health-check`; and routes the
  service API does not serve (mempool, `/config`, backups, the SPV API);
  `p2p` lists routes the P2P API does not serve.
- `eth.json`: Ethereum mainnet block 6,008,149 and its 80 receipts as
  JSON-RPC returns them, from kadena-ethereum-bridge's tests
  (`test/Test/Ethereum/Receipt.hs` at `96bff6b3`, the revision
  chainweb-node pins), and the node's answers to `/spv/eth` requests built
  from them; `tests/recorded.rs` builds the same requests by name.
- `header-updates.txt` and `block-updates.txt`: the first 40 and 10
  events of `/header/updates` and `/block/updates`, opened at the cut in
  `stream-cut.json` (every chain's genesis) before any block was mined.
- `config.json`: the P2P API's `GET /config`, for the node's
  configuration, which no test reads yet.
