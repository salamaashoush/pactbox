# Packages

Pact sources this repository ships as packages. Local networks install
`kip` and `util` right after genesis (the prelude, `kda_pact_network::prelude`),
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
cmp <(cat packages/util/guards.pact; echo) \
  ../kadena-refs/pact-corpus/0/latest/util.guards-526026.pact
```

`util.guards1` is governed by the root keyset `util-ns-admin`, which no
transaction can create once `RequireKeysetNs` is in force. A local network
writes that keyset into state before installing it, with the development
operator key, so local upgrades remain possible.

## The faucet

`faucet/coin-faucet.pact` is the module form of kadena.js's faucet deploy
source, `packages/libs/client-utils/src/scripts/deploy-faucet/testnet-faucet.pact`
at `ca2b5fb3582c3f029a6a6542fc39f8a63a9b6b2c`, lines 3 to 172: what a
deploy of that file stores as the module's code. testnet06 has it as
`n_d8cbb935f9cd9d2399a5886bb08caed71f9bad49.coin-faucet`; a local network
installs it in the same namespace (registered for the development operator,
since a principal namespace's keyset is not ours to make), with
`n_d8cbb935f9cd9d2399a5886bb08caed71f9bad49.admin-keyset` held by the
operator as its governance, so its account is testnet06's too:
`c:Ecwy85aCW3eogZUnIQxknH8tG8uXHM5QiC__jeI0nWA`. That account is written
into the genesis state with 1,000,000 KDA on every chain, guarded by the
module's gas-payer guard as its `init` would leave it.

Whether testnet06 stores exactly this text is not yet checked against the
chain: compare `(at 'code (describe-module "n_d8cbb935f9cd9d2399a5886bb08caed71f9bad49.coin-faucet"))`
on testnet06 with this file once a testnet06 service node answers.
