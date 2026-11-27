# Packages

Pact sources this repository ships as packages. Local networks install
`kip` and `util` right after genesis (the prelude, `kda_pact_network::prelude`),
so a local network has the well-known modules mainnet has. Real networks
already have them and never receive them from here.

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
