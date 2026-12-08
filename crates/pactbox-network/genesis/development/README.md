# Development genesis

Copied unchanged from chainweb-node at revision
`4a16005f8eb9f11cbbfe19bda5e67aa958931aa4`, keeping its paths under `pact/`
so that each request's `codeFile` resolves as it does there:

- `pact/coin-contract/v1/load-fungible-asset.yaml`, `fungible-v1.pact`
- `pact/coin-contract/v4/load-fungible-xchain-v1.yaml`, `fungible-xchain-v1.pact`
- `pact/coin-contract/v2/load-fungible-asset-v2.yaml`, `fungible-v2.pact`
- `pact/coin-contract/install-coin-contract.yaml`, `coin-install.pact` (coin v6)
- `pact/gas-payer/load-gas-payer.yaml`, `gas-payer-v1.pact`
- `pact/genesis/ns-v2.yaml`, with `pact/namespaces/ns-install.pact`
- `pact/genesis/devnet/keysets.yaml`, `allocations.yaml`, `grants0.yaml`
  (chain 0) and `grantsN.yaml` (chains 1 to 19)

The order and the chains each file goes to are `fastDevelopment0` and
`fastDevelopmentN` in `cwtools/ea/Ea/Genesis.hs`, recorded in
`DEVELOPMENT_REQUESTS` (`src/genesis.rs`). At that revision the
payloads they produce hash to the `expectedHash` of
`src/Chainweb/BlockHeader/Genesis/Development0Payload.hs`
(`GB8YsdVgd50IaJ_shYGN3pnzOohPi-gE3YaP2pvhw0w`) and
`Development1to19Payload.hs` (`tL8Um8Zql3uKtYX5yo9-YoW_cKGf_BFBONzVD5JDd5k`),
which `tests/genesis.rs` checks, with each genesis block byte for byte
against the payloads `pactbox-chainweb-genesis` records from the same revision.

To move to another revision (together with `pactbox-chainweb-genesis`), copy the
same files from it, update the revision above and the expected hashes in
`tests/genesis.rs` from its `Development*Payload.hs`, and check the recipe
in `Ea/Genesis.hs` still lists these files in this order.
