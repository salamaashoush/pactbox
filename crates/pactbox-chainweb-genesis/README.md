# Genesis payloads and upgrade transactions

Copied from chainweb-node (`kda-community/chainweb-node`) at revision
`4a16005f8eb9f11cbbfe19bda5e67aa958931aa4` (tag `3.2.1` plus three
commits) by `extract.py`, which takes the base64url text of chainweb-node's
generated modules unchanged:

- `genesis/<Module>.json` from `src/Chainweb/BlockHeader/Genesis/<Module>.hs`:
  `payloadHash` is the module's `expectedHash`, then `minerData`,
  `coinbase` and `transactions` (each `[transaction, output]`), the JSON
  shape of Chainweb's `/payload/<hash>/outputs`. Modules:
  `Mainnet0Payload` to `Mainnet9Payload`, `Mainnet10to19Payload`,
  `Testnet040Payload`, `Testnet041to19Payload`, `Testnet060Payload`,
  `Testnet061to19Payload`, `RecapDevelopment0Payload`,
  `RecapDevelopment1to9Payload`, `RecapDevelopment10to19Payload`,
  `Development0Payload`, `Development1to19Payload`.
- `upgrades/<Module>.txt` from `src/Chainweb/Pact/Transactions/<Module>.hs`:
  one command per line, the unpadded base64url of its JSON, in the
  module's order. Modules: `Mainnet0Transactions` to
  `Mainnet9Transactions` (coin v2 per chain, mainnet01 and testnet04),
  `RecapDevelopmentTransactions` (coin v2, recap-development),
  `OtherTransactions` (coin v2 without remediations, testnet06),
  `CoinV3Transactions`, `CoinV4Transactions` (fungible-xchain-v1 and coin
  v4), `CoinV5Transactions`, `CoinV6Transactions` and
  `MainnetKADTransactions` (the remediation at the twenty-chain fork).
  `FungibleV2Transactions` is used by no version.
- `tests/golden/<version>-block-hashes-expected.txt` from
  `test/golden/`: each chain's genesis header hash, padded base64url, in
  chain order, for mainnet01, testnet04 and recap-development (the
  versions chainweb-node's `Chainweb.Test.BlockHeader.Genesis` checks;
  its development file is stale and not copied).
- `tests/golden/testnet06-block-hashes-expected.txt`, in the same format:
  chainweb-node has no golden file for testnet06, so these are the
  genesis headers chainweb-node 3.2.1 (the `ubuntu-22.04` release binary,
  revision `d89bb5307`, the `cw-node:3.2.1` image of
  `pactbox-chainweb-fixtures`' README) served for its own testnet06 genesis,
  started on 2026-11-27 in a fresh container with
  `--chainweb-version=testnet06 --enable-ignore-bootstrap-nodes
  --bootstrap-reachability=0 --enable-private` and read from
  `GET /chainweb/0.0/testnet06/chain/<c>/header?minheight=0&maxheight=0`.
  The binary embeds the same payload hashes as this revision's
  `Testnet060Payload` and `Testnet061to19Payload`.

`genesis/EvmDevelopment0Payload.json` and
`genesis/EvmDevelopment1to19Payload.json` are that revision's own
`Development0Payload` and `Development1to19Payload`, which its Pact
provider runs at genesis on evm-development's chains 0 to 19
(`src/Chainweb/PayloadProvider/Pact/Genesis.hs`); they were regenerated
on the branch and differ from 3.2.1's development payloads. The branch
has no Pact genesis payload for evm-testnet.

`genesis/EvmDevelopmentPins.txt` and `genesis/EvmTestnetPins.txt` are
the genesis payload hashes the Chainweb Revolution branch's
`evm-development` and `evm-testnet` pin in their version definitions
(`_genesisBlockPayload` in `src/Chainweb/Version/EvmDevelopment.hs` and
`EvmTestnet.hs` at evm/main `bad4d1ae6289243048d5707739f2f1e4416eddf9`),
one line per chain in chain order, copied by `extract.py` from a checkout
of that revision given as its second argument. Several are stale on the
branch (`docs/plans/revolution.md`, 3.9); they are copied as they are,
since peers' genesis headers commit to them.

Which payload a chain starts from and which upgrade runs at which fork are
`pactbox-chainweb-version`'s definitions (`src/versions.rs`), transcribed from
`src/Chainweb/Version/{Mainnet,Testnet04,Testnet06,RecapDevelopment,Development}.hs`
at the same revision.

`tests/genesis.rs` checks that every payload hashes to its recorded hash,
that the genesis headers built over them hash to the golden hashes, and
that every upgrade command decodes.

To move to another revision: run `python3 -I extract.py <chainweb-node>
[<chainweb-node at the Revolution revision>]` from this directory, copy the golden files (record testnet06's again as
above), update the revision here, and check the version definitions
against that revision's `Version/*.hs`.

`allocations/mainnet01.csv` is chainweb-data's `data/token_payments.csv`
(kda-community/chainweb-data at `3c86eb5`, unchanged): mainnet's genesis
allocations as they are released, one row per release (name, release
time, account, amount, chain). `releases` reads it for the circulating
supply the indexer reports.
