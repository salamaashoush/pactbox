# Packages

Pact sources this repository ships as packages. Local networks install
`kip` and `util` right after genesis (the prelude, `pactbox_network::prelude`),
so a local network has the well-known modules mainnet has, and testnet06's
coin faucet (`faucet`), so funding an account works locally as it does on
testnet06. Real networks already have them and never receive them from
here.

## Provenance

Each file is the `code` mainnet01 stores for the module on chain 0, as
`pact-corpus` (`kadena-io/pact-corpus` at
`1cf55500de27416e89c26ec158581343f0658045`) extracted it from the
`SYS:Modules` table, without the newline its `jq -r` adds:

- `kip/account-protocols-v1.pact`: `0/latest/kip.account-protocols-v1-10648595.pact`
- `util/fungible-util.pact`: `0/latest/util.fungible-util-10650267.pact`
- `util/guards.pact`: `0/latest/util.guards-526026.pact`
- `util/guards1.pact`: `0/latest/util.guards1-42206818.pact`

The number in each name is the transaction id that wrote the row. The
same code is on every chain the corpus covers, except `util.guards`, whose
copy on chains 10 to 18 differs from chain 0's only in blank lines and a
trailing `;; guards1.pact` comment, which do not enter a Pact 5 module
hash. To check a file against the corpus:

```sh
cmp <(cat crates/pactbox-network/packages/util/guards.pact; echo) \
  ../kadena-refs/pact-corpus/0/latest/util.guards-526026.pact
```

`util.guards1` is governed by the root keyset `util-ns-admin`, which no
transaction can create once `RequireKeysetNs` is in force. A local network
writes that keyset into state before installing it, with the development
operator key, so local upgrades remain possible.

testnet06 has `kip` and `util` on all twenty chains, from its bootstrap
transactions (`kda-community/testnet06` at
`5fc45517f03c79f872663fbe46a6efeee0a21309`, `transactions/3-deploy-kip.yaml`
and `4-deploy-util.yaml`). `kip.account-protocols-v1` is these files' code
and `util.guards` differs only in whitespace, so both hash alike. testnet06's
`util.guards1` is governed by an `AUTONOMOUS` capability and its
`util.fungible-util` by `user.util-admin`, where these files name
`util-ns-admin`: the same functions, under other module hashes.

## The faucet

`faucet/coin-faucet-v1.pact` is the module form of testnet06's faucet
bootstrap (`kda-community/testnet06` at
`5fc45517f03c79f872663fbe46a6efeee0a21309`,
`transactions/8-deploy-faucet.yaml`), byte for byte: what that transaction
stores as the module's code, so it hashes as testnet06's does over the same
`coin` and `gas-payer-v1`. testnet06 has it
as `faucet.coin-faucet-v1` on all twenty chains, governed by
`user.faucet-admin`, which also guards the namespace; it reads its own
namespace from `coin-faucet-namespace` in the message data. Its account is
the principal of its gas-payer guard,
`c:qMjAt3qVzls1RV3Ecbfs_H41UsOo-6Lj1jUjyuadxSo`, which testnet06's bootstrap
funds with 90,000 KDA on each chain.

A local network installs it the same way: `user.faucet-admin` held by the
development operator, the namespace `faucet` guarded by it, the module, its
history table and `init`, then 90,000 KDA from `sender00` to the faucet's
account on every chain.

Whether testnet06 stores exactly this text is not yet checked against the
chain: compare `(at 'code (describe-module "faucet.coin-faucet-v1"))` on
testnet06 with this file once a testnet06 service node answers.

---

PactBox is an independent open-source project and is not affiliated with
Kadena LLC. It targets the community-maintained Pact and Chainweb ecosystem
(`kda-community`).
