# Projects, deploys and keys

How a Pact project is described (`pact.toml`), deployed to a local
network, a real network or the playground, and signed for. It refines
sections 2 and 4 of `ecosystem-tools.md` and the deploying part of section
3 of `packages-and-genesis.md`; where they disagree, this document is
newer and says so.

Decisions in force: Pact 5 only; `pact.toml` is the only project config;
`@pact-toolbox/*` and `pactup` keep their names; no registry; one Chainweb
HTTP client (`kda-chainweb-sync`'s `NodeApi`), commands built and signed
by `kda-pact-api`, the local network is `kda-pact-network` mined by
`MiningSchedule`. Nothing here sends to testnet or mainnet during
development of the tool itself.

## 1. Prior art

Paths are relative to `../kadena-refs`: pact-toolbox at `823a06c`,
kadena-cli 1.4.6 in `kadena.js` (kda-community, `ca2b5fb`, `cli/` below
meaning `packages/tools/kadena-cli/src/`), marmalade, marmalade-ng and
chainweb-node as cloned there.

### 1.1 pact-toolbox

Right: a typed config with per-environment overlays. A local network the
tools start themselves. Batching in the mining trigger (sent transactions
taken together, then confirmations), which our `MiningSchedule` already
reproduces. A dependency sort of prelude files
(`packages/prelude/src/processor.ts:372-419`). Env-var signers for CI.

Wrong, and what it teaches:

- Nothing is pinned. Preludes download branch heads (`main`,
  `chainweb-node#master`, `marmalade#main`: `prelude/src/utils.ts:29`,
  `preludes/kadena/chainweb/index.ts:145-148`); the content hash is stored
  and never compared (`downloadPrelude.ts:197-206`); images are
  `:latest` (`network/src/config/constants.ts:10-14`). The prelude does
  not even build: `processor.ts:15` imports a `patch-processor` that was
  never committed.
- Existence is a yes or no on module names, never a hash
  (`processor.ts:120-165`, `runtime/src/runtime.ts:536-562`), and every
  error, a network error included, reads as "not deployed". There is no
  upgrade path (`script/src/deployment.ts:136` skips), no resume, and a
  half-finished deploy runs every file again.
- Deploy data is missing: function builders skip `prepareTransaction`, so
  no `ns`, `upgrade` or chain id reaches the transaction
  (`runtime.ts:333-337`), while every marmalade module reads `'ns`.
  `deployContracts` runs `Promise.all` with no order (`runtime.ts:418-426`).
  Its marmalade prelude loads the wrong ledger interface, deploys
  `core-ledger` before the `policy-manager` it uses and omits
  `sale-init.pact` (`prelude/src/preludes/kadena/marmalade/index.ts:69-92`).
- Signing: one signer, always scoped to `coin.GAS`
  (`runtime.ts:354-358`), which cannot satisfy a keyset outside that
  capability; a missing account silently falls back to the first key pair
  (`script/src/wallet-manager.ts:217-223`); with no wallet it submits
  unsigned (`deployment.ts:428-432`); gas is fixed at 100,000 and
  0.00001 (`deployment.ts:412-413`).
- Secrets: key pairs sit in the config in plaintext; the browser config
  carries every network's `keyPairs` whenever `isDev`, which defaults to
  true (`config/src/utils.ts:197-199,257`), and the Rspack path passes no
  options, so production Rspack builds embed them
  (`unplugin/src/plugin/factory.ts:258`). The dev wallet keeps private keys
  unencrypted in IndexedDB (`dev-wallet/src/storage.ts:15-28`).
- Redeploy on save is fire and forget (`factory.ts:174-177`): a failed
  deploy is a log line, not an error the developer sees.

### 1.2 kadena-cli

Right: wallet files hold an encrypted BIP-39 seed and public keys only,
secret keys derived when signing
(`cli/services/wallet/wallet.schemas.ts:6-18`,
`wallet.service.ts:138-154`). The KDF's iteration count is stored in each
blob so its cost can rise
(`packages/libs/hd-wallet/src/utils/crypto.ts:19-81`: PBKDF2-HMAC-SHA256,
310,000 iterations, AES-256-GCM). Passwords from a file or stdin, never
the command line. A project-local `.kadena` found by walking up,
overridable by `KADENA_DIR`
(`cli/services/config/config.service.ts:104-139`). `tx send` preflights
through `/local` and refuses a network id that does not match
(`cli/commands/tx/utils/txHelpers.ts:770-788`). Partial signatures across
files, compatible with Chainweaver.

Wrong:

- No deploy command at all; the faucet deploy is the only existence
  check, and any `describeModule` error counts as absent
  (`cli/commands/account/utils/fundHelpers.ts:150`).
- The offline signer signs the file's `hash` field without recomputing it
  over `cmd` (`cli/prompts/tx.ts:31`, `txHelpers.ts:199,213`), so a signer
  can be shown one command and sign another. `kda-pact-api`'s `SigData`
  recomputes and refuses a mismatch (`sig_data.rs`, `Hash mismatch`).
- Plain keys are plaintext YAML in the working directory with default
  permissions (`config.service.ts:174-191`); `-k` takes secret keys on the
  command line; debug logging prints `secretKey`
  (`cli/commands/tx/utils/txSignWithKeypair.ts:92-95`).
- Templates default `networkId` to `mainnet01` and the nonce to an empty
  string (`templates/mapper.ts:85-86`), so two equal transactions in one
  second share a hash; there is no `cont` payload, so no cross-chain step.
- A network records no chains; 20 is a constant (`cli/constants/config.ts:45`).

### 1.3 marmalade and marmalade-ng

marmalade v2 deploys through `kda gen`, `sign` and `send` over 19 YAML
templates in the order of a hand-numbered README
(`pact/yaml/README.md:44-79`, `poly-fungible-v3` listed twice), on chains
0 to 19, about 380 transactions; namespaces are assumed and `kip` is
hard-coded in the contracts. Its devnet script (`deploy.json`, 27 steps on
20 chains) keeps sender00's secret in `signers.json`, "encrypts" it with
an unsalted SHA-256 of a password (`utils/deploy.ts:175-188`), never
checks a polled result for failure (`:110-111`) and hard-codes `upgrade:
false`, so a second run fails on `create-table`. Right: `ns` and `upgrade`
as message data, which the contracts read, so one source serves several
namespaces.

marmalade-ng runs m4 over namespace-free sources with the namespace and an
`__INIT__` switch that wraps `create-table` (`deployment/Makefile:58-59`,
`templates/core-ledger.m4`), 23 transactions sent in globbed stages with a
manual `kda poll` between them, to one chain. Right: the gas payer is a
separate account scoped to `coin.GAS`, with unscoped admin keys only where
governance needs them. This design keeps the split and goes further (4.5):
since Pact 5.2 even governance keys can sign scoped. Wrong: `INIT` is on
in the Makefile although the README says to enable it only for a first
deploy (`Makefile:18`, `README.md:28`), the kind of switch a hash
comparison removes.

Both need the namespace binding of `packages-and-genesis.md` section 3,
and both show that init versus upgrade must be decided by the deployer
from the chain, not by a flag someone remembers to flip.

### 1.4 Chainweb's development genesis

`cwtools/ea/Ea/Genesis.hs:204-218` installs coin v6, the gas payer
interface, ns v2 with `ns-admin-keyset` and `ns-operate-keyset` both
sender00's key (`pact/genesis/ns-v2.yaml:3-7`), and funds sender00 to
sender09 (`pact/genesis/devnet/grants0.yaml`), whose secret keys are
published (`pact/genesis/devnet/keys.yaml:1-30`) and copied into
pact-toolbox, marmalade and the devnet repository. `kda-pact-network`
reproduces it payload for payload. Since sender00 administers `ns`, a
local deploy can define any namespace, which a real network cannot: the
deployer must not assume that power anywhere but a local network.
`gas-payer-v1` (`pact/gas-payer/gas-payer-v1.pact:1-32`) is the gas
station interface; nothing in pact-toolbox's deploy path uses one.

### 1.5 Foundry, Hardhat Ignition, Anchor and Cargo

Read from shallow clones in `../kadena-refs/prior-art/` (foundry
`4be7c86`, foundry-core `e0be709`, eth-keystore-rs `85ea8cd`, hardhat
`6163c66`, anchor `0856c92`, cargo `1c15dee`).

Foundry (`forge script --broadcast`). Right: every run writes a
committable log per script and chain,
`broadcast/<script>/<chain>/<sig>-latest.json`, with transactions,
receipts, reverted and pending hashes and the git commit, and keeps the
RPC URLs (which carry API keys) in a separate `cache/` copy
(`crates/script-sequence/src/sequence.rs:46-69,233-266`). Its newer
recovery code persists each signed payload before sending, fingerprints
each operation, writes snapshots atomically with mode 0600 and an fsync,
and takes a lock so two runs cannot collide
(`crates/script/src/recovery.rs:73-94,979-991,1262-1281,664-682`).
`--broadcast` refuses to overwrite an unfinished run. Wrong: the plan is
an imperative script with no stable step identity, so resume works by
transaction index and account nonce, and a changed script cannot be
reconciled with what is on chain. Its keystore is Ethereum's v3 format,
scrypt at 2^13 with AES-128-CTR (`eth-keystore-rs/src/lib.rs:34-40`),
cheap by today's standards, and its signers are a closed enum (Local,
Ledger, Trezor, AWS, GCP, Turnkey) behind cargo features
(`foundry-core/crates/wallets/src/signer.rs:40-50`).

Hardhat Ignition. Right: a declarative graph of futures with stable ids
(`Module#Name`), dependencies from arguments or `after`
(`ignition-core/src/internal/module-builder.ts:206,303,504`). A journal,
`ignition/deployments/chain-<id>/journal.jsonl`, appended with
`O_APPEND|O_DSYNC` before anything else happens
(`internal/journal/file-journal.ts:26-28,50-63`), which records the
transaction it is about to send before sending it
(`network-interaction-execution.ts:214-220`). Resume replays the journal
and reconciles each started future against the current module, refusing a
changed argument (`reconciliation/reconciler.ts:30-68`). A local chain
whose instance id changed wipes its deployment
(`hardhat-ignition/src/internal/tasks/deploy.ts:110-133`). Hardhat 3's
keystore uses scrypt at 2^17 with NFKC-normalised passwords and
AES-256-GCM-SIV, and lets an environment variable win outright, so CI
never opens it
(`hardhat-keystore/src/internal/keystores/encryption.ts:11-68`,
`hook-handlers/configuration-variables.ts:29-85`). Wrong: a future that
succeeded is not deployed again when its bytecode changes, silently
(`reconciliation/helpers/reconcile-artifacts.ts:32-54`). A failed future
blocks the run until a manual `wipe`. `visualize` draws the module, not a
diff against the chain. The keystore holds strings, not keys that sign.

Anchor. Right: per-cluster program ids in `Anchor.toml`
(`cli/src/config.rs:460`); deploy or upgrade decided from whether the
program account exists (`cli/src/program.rs:1056-1060`), so a second
deploy is safe; `anchor test` seeds a local validator from genesis entries
and accounts cloned from a live cluster (`cli/src/lib.rs:5713-5752`).
Wrong: wallets and program keypairs are plaintext JSON byte arrays, the
program keypair is generated silently into `target/deploy`, which is
usually ignored, so losing a build directory loses the program address
(`config.rs:1825-1843`); multi-step deploys have no journal; localnet is
detected by a `localhost` substring (`program.rs:1289-1306`).

Cargo. Right: the manifest has no field that can hold a credential. Tokens
come from `credentials.toml`, a per-registry environment variable
(`CARGO_REGISTRY_TOKEN`), or a credential provider: built in for the macOS
Keychain, Windows Credential Manager and libsecret, or an external program
speaking a versioned JSON-lines protocol whose request names the operation
being authorised, crate, version and checksum included
(`credential/cargo-credential/src/lib.rs:60,110-176,222`,
`doc/book/src/reference/credential-provider-protocol.md`). Declared
dependencies and the resolved lock are separate files. Gap: providers hand
out bearer tokens, they do not sign.

What this design takes: Ignition's journal discipline and reconciliation,
but with chain state rather than the journal as the authority on modules
(Anchor's deploy-or-upgrade check, here by hash); Foundry's write-ahead of
signed commands, atomic files, run lock and secret-free committed log;
Cargo's manifest without secrets, environment variables per signer and
out-of-process providers, extended from tokens to signatures. A modern KDF
with its parameters in the file. What it avoids: steps without identity
(Foundry), silently skipping a changed step (Ignition), plaintext keys
(Anchor, pact-toolbox, kadena-cli plain keys), and a signer that trusts a
hash it did not compute (kadena-cli).

## 2. The deployment model

### 2.0 The manifest

```toml
[project]
name = "todos"
contracts = ["pact/**/*.pact"]
tests = ["pact/**/*.repl"]
namespace = "app"

[toolchain]
pact = "0.4"

[dependencies]
marmalade = { git = "https://github.com/kda-community/marmalade", rev = "0404eb7" }
mylib = { path = "../mylib" }
guards = { chain = "mainnet01", modules = ["util.guards"] }

[keysets.admin]
keys = ["deployer"]
pred = "keys-all"

[networks.local]
chains = "petersen"
genesis = "development"
port = 8080
mining = "on-demand"
accounts = ["alice", "bob"]
packages = ["marmalade"]
namespace = { principal = "admin" }

[networks.local.signers]
deployer = { dev = "alice" }

[networks.testnet]
url = "https://api.testnet.chainweb.com"
network-id = "testnet04"
chains = [0, 1]
namespace = { principal = "admin" }
gas-payer = { account = "k:5b4c...", signer = "deployer" }

[networks.testnet.signers]
deployer = { keystore = "testnet-deployer" }

[networks.testnet.bind]
marmalade-v2 = { principal = "admin" }

[[deploy]]
name = "seed"
code-file = "deploy/seed.pact"
data-file = "deploy/seed.yaml"
after = ["todos"]
when = "once"
check = "(app.todos.seeded)"
signers = [{ name = "deployer" }]
```

- `[project]`: the contract and test globs; `namespace`, the project's
  home namespace, the one its sources and `.repl` tests are written
  against (`(namespace 'app)`, `"app.admin"`), exactly as a package's
  `[package] namespace` is; and `upgrade-key`, the message data key the
  deployer sets to whether a step is an upgrade (default `upgrade`, 2.3).
  Every contract file defines a module or an interface: a contract is
  redeployed by its module hash, so a file with none is refused when the
  plan is built, and code that runs once is a `[[deploy]]` step.
- `[toolchain]`: pactup's (`ecosystem-tools.md` section 3).
- `[dependencies]` and `[package]`: `packages-design.md` sections 3 and
  4; this crate parses them into typed data and the packages work resolves
  them. A dependency is `{ path }`, `{ git, rev | tag, path? }` or `{ chain,
  modules }`; a `[package.data]` entry is `"namespace"`,
  `"keyset:<name>"` or a literal `{ value = ... }`.
- `[keysets.<name>]`: keysets the project defines in its namespace
  (`"<ns>.<name>"`), their keys named by signer, so each network fills in
  its own keys and the same manifest serves every network (`pred`
  defaults to `keys-all`). They are also the roles a package's
  `[package.keysets]` map to (3). A key written as a public key is an
  error: keys are named, and every network's `signers` must name a key for
  each.
- `[networks.<name>]`: a local network has `chains` (a count or graph
  name), `genesis` (`development`, the default), `port` (1848, `pact server
  --chains`'s), `mining` (`on-demand`, the default, or `manual`), `accounts`
  and `packages`; a remote network has `url`, `network-id`, the chains it
  deploys to (`"all"`, the default, or a list checked against the
  network's graph when Chainweb defines it) and a required `gas-payer`.
  Both have `namespace` (required: where the home namespace
  goes on this network, 2.10), `gas-payer`, `gas-price`, `signers` and
  `bind`. A network with both `url` and a chain graph is an error. A local
  network's signers may also be `{ dev = "<account>" }`, a development
  account's key (`sender00` to `sender09` or the project's own), which a
  remote network refuses.
- `[[deploy]]`: transactions besides modules (2.3, 2.5): `code` or
  `code-file`, `data` or `data-file`, `after`, `when` (`install`,
  `upgrade`, `once`, the default, or `always`), `chains`, `check` and
  `signers`. Inline `data` is TOML turned into message data; a TOML float
  is refused, since it cannot carry a Pact decimal, and a decimal is
  written as Pact's JSON writes it, `{ decimal = "1.5" }`. A signer's
  `caps` are capabilities written as Pact source, `(coin.TRANSFER "a" "b"
  1.0)`, literal arguments only, checked when the manifest is read.

Every key has one spelling, kebab-case as in Cargo. An unknown key, a
wrong type, or a value out of range is an error with the file, line,
column and key path (`pact.toml:14:10: networks.testnet.chains[1]:
expected a chain id of testnet04, 0 to 19`), and all of a manifest's
errors are reported at once, in source order. A key that names a secret
(`secret`, `private`, `password`, `passphrase`, `mnemonic`) is refused
with the signer forms that replace it (4.2). The types are
`kda-pact-project`'s `manifest.rs`.

### 2.1 Units and steps

A deploy turns the manifest and the dependency graph into a plan: an
ordered list of steps, each run on each of its target chains. The unit of
deployment is a source file, because a file is what a real deploy sends as
one transaction and what a developer edits. A step is one of:

- `namespace`: define the project's namespace if it is absent.
- `keyset`: define or rotate a keyset the manifest declares.
- `install`: a file whose modules and interfaces are all absent.
- `upgrade`: a file whose modules exist with a different hash.
- `transaction`: a manifest `[[deploy]]` entry (an init or a migration
  that is not part of a module's own transaction).

Every step carries its code, its data, the signers it needs with their
capabilities, and the chains it runs on. The plan is data, printed by
`--dry-run`, serialised for the JS layer, and the input to the journal.

### 2.2 Targets

A network in the manifest is either local (a chain graph and a genesis,
started by `pact dev`) or remote (a URL, a network id). Every step names
its chains; the default is every chain of the network, because Kadena
deploys a module to each chain separately and an application that calls
`coin.transfer-crosschain` expects its own modules on both ends. Chains
are independent: a plan runs the same steps on each chain, chains progress
in parallel, and one chain failing does not roll back another (Chainweb
has no cross-chain atomicity), which is what the journal is for.

### 2.3 Order

Order is derived, never written by hand (as `packages-and-genesis.md`
section 3 already decided):

1. The project namespace, if the plan defines it.
2. Keysets, which modules name as governance and which `define-keyset`
   needs the namespace for (Chainweb sets `FlagRequireKeysetNs`).
3. Files in the topological order of the modules and interfaces they
   define, from the `deps` lowering already records for every module
   (`kda_pact_ir::Lowered::deps`), with dependencies resolved through the
   packages graph first. A cycle between files is an error naming the
   cycle.
4. `[[deploy]]` transactions, each after the modules it names in `after`
   (by default after every module).

Tables are created where Pact creates them: inside the install transaction
of their module. A manifest `[[deploy]]` entry with `when = "install"` is
appended to the install transaction of the file it follows, and one with
`when = "upgrade"` to the upgrade transaction, so a module never exists on
chain without its tables or migration, whatever happens to the process
between two transactions. The usual `(if (read-msg 'upgrade) ...)` idiom
still works: the deployer sets the data key `upgrade-key` names to whether
the step is an upgrade, and `ns` to the bound namespace.

### 2.4 Idempotency by module hash

A file is sent only if one of its modules would change. For each module
and interface of the file, on each chain:

1. `describe-module` through `/local` gives the hash on chain, or absent.
   Absent means the VM's `Cannot find module` error and nothing else; any
   other failure, a network error included, stops the plan (pact-toolbox
   and kadena-cli both read every error as "not deployed").
2. The hash it would have comes from a `/local` of the step's exact code
   and data, with the step's real signers listed
   (`signatureVerification=false`, so public keys suffice and governance
   is still checked against them), followed by one more top-level form,
   `[(describe-module "<m1>") ...]` over the file's modules and
   interfaces. A `/local` without preflight runs in local mode
   (chainweb-node `src/Chainweb/Pact5/TransactionExec.hs:273`, `runPayload
   Local`), where `describe-module` is allowed; a preflight runs as a
   transaction (`:381`) with `FlagDisableHistoryInTransactionalMode`
   (`:355`), where it is not. The result lists every hash the file
   produces, where the bare transaction would report only its last form.
3. Equal: skip. Absent: install. Different: upgrade.
4. A file that will be sent gets one preflight `/local` of the exact
   command, whose gas used is the step's gas estimate (2.7) and which
   checks the gas purchase the real send will make.

The hash comes from the target rather than from compiling locally because
a module hash is not a function of its source alone. The VM hashes a
module after evaluating its constants (`kda-pact-vm/src/interpret.rs`,
`install_module`: `eval_module_consts` then `hash_module`), and every
reference to another module carries that module's hash as stored on the
target, which for anything deployed before the Pact 5 fork is Pact 4's
hash (coin v6 is `wOTjNC3g...` on mainnet, `3iIBQdJn...` when Pact 5
compiles the same source). Computing it locally would need the target's
whole dependency closure, fetched with `describe-module`, compiled, pinned
to the target's hashes and evaluated in a local VM: a replica of the
target's state for every plan. The node already holds that replica: a
`/local` of the real transaction runs on it, exact by construction, and it
also checks governance, namespace policy, gas and the code itself before
anything is sent. Lowering through `kda-pact-ir` is still what finds the
modules in a file, their names after `(namespace ...)`, the dependency
order, and the interface comparison (2.6); it needs no target.

A file whose dependency in the same plan is absent or changing cannot be
probed until that dependency lands; it is planned as "after X" and probed
just before it is sent. A changed dependency makes every module that
references it change too (its references carry the new hash), so upgrades
cascade to dependents, which is what Pact needs: an installed module keeps
the dependency snapshot it was installed with.

A file that redefines an interface already on chain cannot be sent at all
(`Interface cannot be upgraded`, `interpret.rs` `module_governance`), so a
file mixing an existing interface with a changed module is refused with
advice to split it.

Costs per chain: one `describe-module` per module, one probe per file, and
one preflight per file that will be sent; for 10 files on 20 chains, about
400 to 600 `/local` requests, paced by `NodeApi`'s pacer, and batched per
chain where Chainweb allows (it does not batch `/local`).

### 2.5 Journal, partial failure and resume

Hashes make module steps idempotent, but not `[[deploy]]` transactions,
and a process can die between `/send` and the result. Each network keeps a
journal, `deployments/<network>/journal.jsonl`, committed with the project
for real networks and kept under `.pact/` for local ones. It is append
only, one JSON object a line:

- `network`: the network id and the hash of chain 0's genesis header,
  written first. A journal whose genesis does not match the target (a
  restarted local network, a reset devnet) is set aside, not trusted.
- `plan`: the plan's steps, each with a digest of its code, data and
  signer set.
- `prepared`: step, chain, request key, the signed command and its TTL,
  written and flushed to disk before the command is sent, as Ignition and
  Foundry do, so a crash after `/send` leaves a key to poll rather than a
  transaction nobody knows about.
- `sent`: the node accepted it.
- `result`: the command result as `/poll` returns it, with block height
  and hash.
- `refused` and `failed`: with the node's text.

A lock file beside the journal stops two deploys to one network from
interleaving. The journal records the network by id and genesis, never by
URL, since node URLs often carry API keys.

The journal holds signed commands and results, both public on chain, and
never a secret key.

`pact deploy` reads the journal first. A `prepared` without a `result` is
polled; found, it is recorded; not found and still inside its TTL, the
same signed command is sent again (same request key, so the mempool and
the chain deduplicate it); expired, the step is planned again. A step
whose digest changed since it ran is reported, never skipped in silence
(Ignition's flaw): a module step simply plans again, since the chain's
hash decides; a `[[deploy]]` transaction that ran with other code or data
stops the deploy until it is run again with `--rerun NAME` or restored. A
`[[deploy]]` transaction that ran is not run again unless it declares
`check`, an expression run through `/local` that returns whether the
step's effect is already there; with `check`, the journal is an
optimisation rather than the source of truth, and a lost journal is
harmless.

### 2.6 Upgrades and breaking changes

An upgrade is a transaction like any other and satisfies the module's
governance on chain: a keyset-governed module needs its keyset's keys, a
capability-governed module whatever its `GOV` capability enforces. Nothing
in the deployer bypasses governance, locally included.

Before any transaction is sent, every file is checked on every chain
against the code on chain: both are lowered in their namespace by
`kda-pact-ir` (through `kda_pact_repl::check::analyze`) and compared by
their declared signatures (`kda-pact-project`'s `surface`). The upgrade is
refused if it removes a definition or changes its kind, gives a `defun`,
`defcap` or `defpact` another arity, types an argument differently, makes
a callable return another declared type, types a `defconst` differently,
changes a schema's fields or a table's schema, drops an `implements`, or
changes governance. Adding definitions and dropping a type annotation
break no caller. Interfaces are refused on any change, since Pact cannot
upgrade them. `--accept-breaking MODULE` (full or bare name) names a module
whose break is intended. Declared types, not inferred ones, are what
callers can rely on, so the comparison uses them; whether existing table
rows still read is Pact's own business at run time.

### 2.7 Gas

Every network names a gas payer: an account and a signer, signing with a
capability list scoped to `(coin.GAS)`, separate from governance signers
so a deploy key never signs unscoped for gas. A gas station is a payer
with a module: the signer is scoped to the station's `GAS_PAYER`
capability, as the local network already supports (`docs/multi-chain.md`,
"Serving a network"). Each step's gas limit is the preflight's gas used
plus a margin (a tenth), at most the block limit of 150,000; the gas price
is the network's (the minimum, 10^-8, by default). On the local network
`sender00` pays unless the manifest says otherwise.

### 2.8 Dry run

`pact deploy --dry-run` runs the plan's reads (`describe-module`, keyset
and namespace reads, preflights) and prints, per network and chain, each
step with its action (skip, install, upgrade, run, refuse), the hash
before and after, the gas estimate and fee, and the public keys that would
sign. It needs public keys, not secrets, so it runs in CI without them. It
writes nothing to the journal. `--json` prints the plan for tools.

### 2.9 One engine for `pact dev`, `pact deploy` and the playground

The engine is a state machine without I/O in `kda-pact-project`: given the
plan and the journal it yields actions (`Local`, `Send`, `Poll`, `Sign`)
and is fed their answers. Drivers run it:

- Native: `NodeApi` for reads and sends, against any node, `pact dev`'s
  own included (over loopback), and signers from 4.
- The playground (wasm): the in-process `Network` for chain actions, and
  the browser's wallet or in-page dev keys for `Sign`.
- JS tooling: the same state machine through the native addon or wasm,
  with `@pact-toolbox/client`'s transport and the app's wallet adapters.

Signing is an action rather than a callback so a browser wallet can take
its time, and an offline signer can take days (4.6). `pact dev` is the
native driver run against the network it started, and again on every
change.

### 2.10 Namespaces and principal namespaces

The project's sources are written against its home namespace
(`[project] namespace`), and each network says where that home goes with
a required `namespace`, so there is no default and nothing to type twice:

- `namespace = "free"`: an existing namespace by name. On a real network
  it must exist (a registered name needs `ns-operate-keyset`, which no
  user holds); on a local network an absent one is registered
  (`ns.write-registry`, signed by `sender00` scoped to `(ns.OPERATE)`) and
  defined with `sender00`'s keyset as both guards, so entering it is
  signed by `sender00` scoped to `(pact.NAMESPACE "<name>")`. `pact new`
  writes its local network this way, with the home namespace's own name,
  which needs no binding.
- `namespace = { principal = "admin" }`: the principal namespace of the
  declared keyset `admin` as this network's signers fill it in. This is
  how a user gets a namespace on Kadena without asking anyone.

The home namespace is bound to the target through the compiler's
namespace binding (`packages-design.md` section 5), the same mechanism a
dependency uses, so `(namespace 'app)`, `"app.admin"` and `app.todos`
reach the chain as the target's names, and the hash check guards the
emitted text. The engine binds once it knows every target: before
anything else it names each principal namespace through the target's
`ns`, then binds the dependencies' files and the project's, and the
`[[deploy]]` code, through `kda_pact_repl::check::bind_file`, the one
binding path the packages work uses too, each file after those defining
what it uses. A file that does not bind stops the deploy before anything
is sent.

The rules, from chainweb-node `4a16005f` `pact/namespaces/ns.pact` (ns v2,
byte for byte what our development genesis installs, and what mainnet and
testnet run):

- `ns.create-principal-namespace g` is `"n_"` followed by the first 40
  characters of the base-16 rendering of `(str-to-int 64 (hash g))`, and
  only for a guard whose `create-principal` is `k:` or `w:`; anything else
  fails with `Unsupported guard protocol`. `create-principal` gives `k:`
  for a `keys-all` keyset of one Ed25519 key and `w:<hash>:<pred>` for any
  other keyset (`kda-pact-value/src/principal.rs`, `for_guard`); a keyset
  reference is `r:` and is refused, so the namespace's guards are the
  keyset itself, never `(keyset-ref-guard ...)`.
- `ns.validate` admits a new namespace when its name equals the principal
  namespace of the admin guard given to `define-namespace`; any other name
  needs an active registry row with that admin guard.
- `define-namespace` on an absent name calls the namespace manager
  (`ns.validate`) and nothing else: defining a principal namespace needs
  no signature from its keyset. On a name that exists it enforces the
  existing admin guard inside `(pact.DEFINE_NAMESPACE "<name>")` and does
  not call the manager again (`kda-pact-vm/src/natives/namespace.rs`,
  `define_namespace`).
- Defining a keyset or installing a module in a namespace enforces the
  namespace's user guard inside `(pact.NAMESPACE "<name>")`
  (`guards.rs`, `interpret.rs`); `(namespace "<name>")` itself enforces
  nothing.

How the planner derives and checks it, on each chain:

1. The keyset comes from `[keysets.<role>]` with the network's signers'
   public keys. Its name is asked of the target, `/local` of
   `(ns.create-principal-namespace (read-keyset "ks"))` with the keyset as
   data, so the rule is the target's own `ns` and nothing reimplements its
   hex rendering (which drops leading zeros before taking 40 characters).
2. `describe-namespace` through `/local` reads the namespace:
   - Absent: a `namespace` step,
     `(define-namespace "<n>" (read-keyset "ks") (read-keyset "ks"))`, the
     keyset as both user and admin guard. Its only signer is the gas payer.
   - Present with both guards equal to the keyset: skip.
   - Present with the keyset as admin but another user guard: anyone could
     have defined it first with our admin guard and their own user guard,
     since creation checks only the admin guard. The plan shows a
     `namespace` step that redefines it with our user guard, signed by the
     keyset scoped to `(pact.DEFINE_NAMESPACE "<n>")`, and the deploy
     sends it only with `--accept-namespace-change`.
   - Present with another admin guard: refused. Its admin rotated it away
     (a redefinition does not consult `ns.validate`), so only that admin can
     act on it.
3. The journal records the derived name per network. Since the name is a
   function of the keys, changing `[keysets.admin]`'s keys would quietly
   point the deploy at a new, empty namespace; the planner refuses when the
   derived name differs from the journal's, and says to pin the old name
   (`namespace = "n_..."`) and rotate the keyset with a `keyset` step.

The flow is the same on every network; only key material differs:

- Local: the role's signers are development accounts (`{ dev = "alice" }`),
  so the name is the principal namespace of a key derived from the project
  name, the same on every start, and a fresh network always takes the
  absent branch. The name differs from testnet's and mainnet's because
  the keys do; `.pact/dev.json` and the JS layer read it from the run,
  never from the manifest.
- Testnet and mainnet: the same `ns` v2, so one keyset yields the same
  `n_...` on both, and on both the first deploy defines it with a
  gas-only transaction per chain. A principal namespace exists per chain
  like everything else, so it is planned and defined on each target chain.

Packages bind into a principal namespace with the same form,
`[networks.testnet.bind] marmalade-v2 = { principal = "admin" }`, which
satisfies the decision that deploying a dependency to a real network
needs a binding to a namespace the project controls. Several home
namespaces may bind into one target only when the names they declare there
(modules, interfaces, keysets, from the packages' manifests and lowering)
do not collide; a collision is refused naming both packages. The package's
keyset roles are filled from the consumer's `[keysets.<role>]`, and its
keysets are defined in the bound namespace as `"<n>.<name>"`.

Signer scoping for these steps: defining an absent principal namespace,
gas only, scoped to `(coin.GAS)`; redefining one, the keyset scoped to
`(pact.DEFINE_NAMESPACE "<n>")`; defining the project's keysets and
installing its modules there, the keyset scoped to `(pact.NAMESPACE
"<n>")` (plus `(pact.DEFINE_KEYSET "<n>.<name>")` when rotating, and
`(pact.MODULE_KEYSET "<module>")` for keyset-governed modules, 4.5).

## 3. Dependencies

What the project deploys and what must already be there:

- The project's own files: planned as above.
- Packages from path or git: the packages agent's resolution and
  `pact.lock`. Each package arrives as files emitted for the target with
  its namespace bound (`LowerEnv` namespace binding, lossless-tree
  rewrite, the hash check of `packages-and-genesis.md` section 3), plus its
  declared keysets and data keys. They join the same graph and are planned,
  probed and journalled exactly as the project's own files; the binding
  decides only their text and namespace.
- Packages declared `deployed` on the target (`[package.deployed.<network>]`)
  and on-chain dependencies (`{ chain = "mainnet01", modules = [...] }`):
  never deployed. The plan's first read checks each against the hash in
  `pact.lock`; a different or missing hash stops the plan before anything is
  sent, naming the module, the expected and the found hash.
- What genesis installs (`coin`, `ns`, the fungible interfaces, the gas
  payer) is assumed present on every network and checked like an on-chain
  dependency.

The boundary with the packages work, as `packages-design.md` sections 3
and 6 also state it:

- `kda-pact-project` owns `pact.toml`, parses `[package]` and
  `[dependencies]` into typed data, and defines what the planner takes
  besides the project, `PlanInput`: the target's modules
  (`TargetModules`) and the dependency files (`DependencyUnit`).
  `kda-pact-packages` depends on it for those types and fills them
  (`plan_input`); `kda-pact-project` does not depend on
  `kda-pact-packages`, and the CLI composes the two.
- Per network, the packages side hands over the target's modules
  (Chainweb's genesis, the prelude, on-chain dependencies' code, and on a
  local network what its install puts there) and, unbound, every file of
  each package the network's `bind` moves, with its home namespace, data
  keys, keysets and roles, and declared names.
- The planner owns everything after: binding (above), the order the
  files go in, the probes against the chain, plans, journals, signing,
  key material, gas and sending. A dependency's keysets are defined in its
  bound namespace with the keys of their roles, and its declared data is
  filled with its bound namespace and keyset names. A
  package's keyset roles are filled from the consumer's `[keysets.<name>]`
  and the network's signers, the mechanism the project uses for its own.
- On a real network a package is deployed only under an explicit `bind`
  of its home namespace; binding is the consent to deploy someone else's
  code. On a local network everything not in genesis is deployed, on-chain
  sources included from their fetched code.

The hook in `pact dev` (`[networks.local] packages`) runs the same planner
in the first blocks after genesis.

## 4. Accounts and keys

### 4.1 Development accounts

The development genesis already funds `sender00` to `sender09` with
Kadena's published keys (`kda-pact-network/src/genesis.rs`, `ACCOUNTS`),
and `ns-admin-keyset` holds `sender00`'s key, so the local network can
define any namespace. On top, `[networks.local] accounts = ["alice",
"bob"]` creates per-project `k:` accounts at `pact dev` start, funded by
`sender00` with `coin.transfer-create` in the first round after genesis.
Their keys are derived from the project name and the account name (Blake2b
of both, as an Ed25519 seed), so they are the same on every start, in
every test and in the dev wallet, and are as public as `sender00`'s: they
exist only on a local network, and a remote network refuses to plan with
them. `pact dev` writes the endpoint, the chains, and every development
account with its keys and scheme to `.pact/dev.json`, which `pact new`'s
`.gitignore` ignores.

A local network with `post-quantum = true` runs Chainweb's post-quantum
fork from genesis, as `--post-quantum` does, and its accounts may name a
scheme besides their name:

```toml
[networks.local]
chains = "petersen"
post-quantum = true
accounts = ["alice", { name = "carol", scheme = "SLH-DSA-SHA2-128s" }]

[networks.local.signers]
deployer = { dev = "carol" }
```

`carol` is a `q:` account whose SLH-DSA key's three seeds are Blake2b of
`pact dev account`, the scheme, the project and the account names and the
seed's number; an account of any scheme but Ed25519 needs
`post-quantum = true`. `pact dev`, `pact devnet start --network`, the test
host and the playground start such a network with the fork. The ns
contract gives principal namespaces to `k:` and `w:` keysets only, so a
project whose deployer is a `q:` account takes a named namespace.

### 4.2 Signers in the manifest

The manifest names signers and where each one's key comes from per
network; it has no field that can hold a secret, so a secret in
`pact.toml` is a parse error rather than a lint:

```toml
[networks.testnet.signers]
deployer = { keystore = "testnet-deployer" }
ci = { env = "DEPLOYER_SECRET_KEY", public = "5b4c..." }
ledger = { external = "pact-signer-ledger", public = "9d1e..." }
```

`public` lets a dry run and the journal name the key without the secret;
when the secret is present the two must agree. It is the key as a keyset
holds it: 64 hex digits for Ed25519, `q` and hex for SLH-DSA, the
parameter set the one its length is. An environment variable's secret
names its scheme by its length (32 bytes Ed25519; 64, 96 or 128 bytes the
SLH-DSA secret key of 128s, 192s or 256s), and an external signer is
asked with the key in the same form and answers with the signature as a
command carries it (hex, or unpadded base64url for SLH-DSA). A deploy
step signs its chains' commands side by side.

### 4.3 The keystore

Keys live outside the project, one file per key in the user's config
directory (`dirs::config_dir()/pact/keys/<name>.json`), never in the
repository:

```json
{
  "version": 1,
  "name": "testnet-deployer",
  "scheme": "ED25519",
  "public": "5b4c...",
  "kdf": { "name": "argon2id", "m": 65536, "t": 3, "p": 4, "salt": "<base64url>" },
  "cipher": { "name": "xchacha20-poly1305", "nonce": "<base64url>" },
  "ciphertext": "<base64url>"
}
```

The KDF is Argon2id with RFC 9106's second recommended setting (64 MiB,
three passes). It is chosen over scrypt or PBKDF2 because it is the
current memory-hard standard and a deploy key is unlocked rarely;
XChaCha20-Poly1305 because its random 192-bit nonce makes a collision
negligible and it
authenticates the ciphertext and, as associated data, the name, scheme and
public key, so a file cannot be edited to claim another key. Passphrases
are NFKC-normalised before the KDF, so a passphrase entered in composed
or decomposed Unicode opens the same file, and files are written atomically with mode
0600. The public key is in clear so plans and signer matching never need
the password. The passphrase comes from a prompt, or once per session from
the OS keychain (macOS Keychain, Windows Credential Manager, the Secret
Service on Linux), which stores the passphrase, not the key. The
primitives go in `kda-pact-crypto`, which owns every hash, signature and
cipher; the keystore format and the keychain in `kda-pact-project`.

The keystore directory is `$PACT_HOME/keys` when `PACT_HOME` is set (the
packages cache uses the same root), else `pact/keys` in the platform's
config directory. A passphrase is read from the terminal without echo, or
from standard input's first line when that is not a terminal, for scripts.
The keychain is opt-in: `pact key unlock NAME` checks the passphrase and has
the keychain remember it, `pact key lock NAME` forgets it; a deploy asks
the keychain first, then for the passphrase.

Commands: `pact key new NAME [--scheme SCHEME]`, `pact key import NAME`
(a `pact keygen` key file or a kadena-cli plain key; HD wallets are
deferred, 7), `pact key list`, `pact key export NAME` (the public key as
a keyset holds it, or with `--secret` the secret key after the
passphrase), `pact key remove NAME`. `--scheme` is `ED25519` (the
default) or `SLH-DSA-SHA2-128s`, `-192s` or `-256s`, whose key's record
names its scheme and seals FIPS 205's secret key encoding. `pact keygen`
stays the reference's `pact -g`; `pact keygen --scheme` adds a `scheme`
line to the key file it prints, which `pact key import` and `pact sign
--key-file` read.

### 4.4 CI

CI has no keychain and no prompt: a signer `{ env = "NAME" }` reads a hex
secret from the environment, and nothing else does. The env name is
explicit per signer, so a missing variable is reported by name before any
read is made, and no ambient `PACT_*` variable can sign by accident. With
`CI` set, `pact` never prompts and never opens the keystore or keychain.

### 4.5 Which signer signs what

Every signature a deploy makes is scoped to the capabilities its step
needs, so a key signing a deploy authorises that deploy and nothing else.
Pact 5.2 grants a magic capability around each built-in authorisation. A
signature scoped to it passes the keyset check (`kda-pact-vm/src/caps.rs`
`with_magic_cap`, `guards.rs` `enforce_keyset`): `(pact.MODULE_KEYSET
"<module>")` for installing or upgrading a keyset-governed module,
`(pact.DEFINE_KEYSET "<name>")` for defining or rotating a keyset,
`(pact.NAMESPACE "<ns>")` for entering a namespace whose user guard is a
keyset, and `(pact.DEFINE_NAMESPACE "<ns>")` for defining one. So a step
needs:

- the gas payer, scoped to `(coin.GAS)` or a station's `GAS_PAYER`;
- for each module it installs or upgrades, the governance keys scoped to
  that module's `MODULE_KEYSET`, or, for a capability-governed module, to
  its `GOV` capability;
- for each keyset or namespace it defines or enters, the keys scoped to
  the matching magic capability;
- whatever a `[[deploy]]` entry declares, with its capabilities
  (`signers = [{ name = "deployer", caps = ["(coin.TRANSFER \"a\" \"b\" 1.0)"] }]`).

The deployer never makes an unscoped signature for the steps it derives:
one would let the transaction use the key for anything, a `coin.transfer`
from the deployer's account hidden in the step's code included. A
`[[deploy]]` signer without `caps` is unscoped, and the plan marks it. For
a keyset the engine reads its predicate and picks enough of the configured
signers to satisfy it (`keys-all`, `keys-any`, `keys-2`, or a custom
predicate, where it asks for all). The plan prints which keys will sign
each step.

### 4.6 Pluggable and offline signers

A signer is anything that turns a payload hash into a `UserSig`:

- Plain keys (environment, development accounts) and the keystore, in
  process.
- External signers: an executable named in the manifest, started with
  the argument `--pact-signer` and spoken to over standard input and
  output in JSON lines, as Cargo speaks to credential providers. It writes
  a hello, `{"v":[1]}`; reads one request, `{"v":1,"op":"sign",
  "public":..,"hash":..,"payload":..}`, which carries the whole payload so
  the signer recomputes the hash, shows what it signs and can refuse; and
  answers `{"ok":{"sig":..}}` or `{"err":{"message":..}}`. The deployer
  verifies the signature before using it. `kda-pact-project::external`
  holds both sides; `pact-keyfile-signer` is a reference signer over a key
  file, used by the tests. Hardware
  wallets (Ledger's Kadena app), cloud KMS and remote signing services are
  separate programs, so their dependencies stay out of `pact`.
- WebAuthn: browser only, through the wallet adapters; `kda-pact-api`
  already verifies WebAuthn signatures and builds them for tests.
- Offline: `pact deploy --offline-sign` accepts signers known only by
  their public key, signs what it holds, writes the signature data (the
  format `pact request --unsigned` writes) to
  `<journal dir>/pending/<step>-<chain>.yaml`, records the command as
  `awaiting` in the journal and reports the step as waiting, which stops
  the steps after it and exits non-zero. Signers sign their copy with
  `pact sign FILE --key-file KEY` or `--keystore NAME` (`add_sigs`) and
  the copies are merged with `pact combine-sigs` (`combine_sigs`); once the
  pending file holds every signature, or the command they print, the next
  `pact deploy` sends exactly that command. Commands built for offline
  signing carry Chainweb's longest TTL, two days; an expired one is
  planned again.

## 5. Playground and the JS toolbox

- The playground already runs the REPL in wasm over `kda-pact-repl`, which
  depends on `kda-pact-network`, so the in-process network runs in the
  browser. `Playground.deploy()` (in `kda-pact-wasm`) runs the engine
  against an in-browser network of the manifest's local chains with the
  prelude, through `kda-pact-project`'s in-process driver
  (`deploy_in_process`), the development accounts signing; commands are
  created at the network's own clock, since a browser has no wall clock
  the network can use. It returns the same report JSON as `pact deploy
  --json`.
- `@pact-toolbox/unplugin` spawns `pact dev` and reads `.pact/dev.json`;
  the dev wallet takes its accounts from there instead of the bundle.
- `@pact-toolbox/client` exposes the engine (plan, run, journal) through
  the native addon in Node and wasm in the browser, with its fetch
  transport and the app's wallet as the driver. Deploy scripts that need
  imperative logic are plain Node over that API, replacing pact-toolbox's
  `createScript` runner.

## 6. What exists, and what this keeps or changes

Reused as is:

- `kda-pact-api`: `ApiRequest` builds and signs commands (`signed_command`),
  offline signing (`unsigned_sig_data`, `add_sigs`, `combine_sigs`,
  `sign_hash`, `KeyFile`), WebAuthn, wire types and `CommandResult`.
- `kda-chainweb-sync`'s `NodeApi`: paced requests (`Pacer` reads
  `RateLimit-*`, `X-RateLimit-*`, `Retry-After` and measures otherwise),
  `call` for any route. It gains typed `send`, `local`, `poll` methods over
  `kda-pact-api`'s types, which makes `kda-pact-api` a dependency of the
  sync crate.
- `kda-pact-server`'s `Server::bind_node` and `NodeConfig`: `pact dev`
  starts exactly `pact server --chains`, with `MiningPolicy::devnet()`.
- `kda-pact-network`: the development genesis and its funded accounts;
  `Network` as the playground's target.
- `kda-pact-ir` lowering and `kda_pact_repl::check::analyze`: modules per
  file, namespaces, dependency order, signatures for the breaking check.
- `pact test --watch`'s polling watcher for `pact dev`'s redeploy.
- `pact keygen` and `pact request`, unchanged.

Built (phases 1 to 6 and the Rust side of 8 of section 7):

- `kda-pact-project`: the manifest (2.0), `pact new`'s scaffold, project
  loading from disk or memory, key material (development, `env`,
  keystore, external signers), the plan (2.1 to 2.3, 2.10), the I/O-free
  engine (2.4 to 2.8: probes, the interface and breaking-change check
  before anything is sent, preflight gas, scoped signing including
  `[[deploy]]` signers' `caps`, polling, dry runs, resume, offline
  signatures), the journal (2.5), the keystore (4.3) and the external
  signer protocol (4.6); behind the default `node` feature the native
  driver over `NodeApi` and the OS keychain; without it, the in-process
  driver the playground uses.
- `kda-pact-crypto`: `argon2id`, `seal`/`open` (XChaCha20-Poly1305) and
  `random_bytes`, pinned to OpenSSL's Argon2id and the XChaCha draft's
  vector. `kda-pact-api`: `SigCapability::parse` for capabilities written
  as Pact source.
- CLI: `pact new`, `pact dev`, `pact deploy [--network] [--dry-run]
  [--json] [--accept-namespace-change] [--rerun STEP] [--accept-breaking
  MODULE] [--offline-sign]`, `pact send`, `pact local [--preflight]`,
  `pact poll`, `pact key new|import|list|export|remove|unlock|lock`, `pact
  sign`, `pact combine-sigs`.
- `kda-pact-wasm`: `Playground.deploy()`.

Phase 7 is in: projects bind into any namespace, principal ones
included, and dependencies bound by `bind` deploy with them, tested end
to end through `pact dev` with a package bound into the project's
principal namespace. A dependency bound to a principal namespace other
than the project's is refused at plan time.

Not yet: the playground's user interface for deploying and the native
addon of phase 8.

Changes to the earlier plans:

- No `kda-pact-client`: Chainweb HTTP stays in `NodeApi`
  (`ecosystem-tools.md` sections 2 and 4 named a new client crate).
- `[[deploy]]` means a transaction the deploy runs besides modules, as
  `packages-and-genesis.md` uses it; contracts are found by the
  `[project] contracts` globs and ordered by the graph, not listed.
- Idempotency compares the hash the target's own `/local` probe reports with its stored
  hash, rather than a locally compiled hash.

## 7. Phases

Costs are new code, tests included, at this repository's density.

1. Manifest and scaffold. `kda-pact-project` with the `pact.toml` types and
   a parser with located errors (`toml_edit`, already in the lockfile);
   `pact new`. About 1,200 lines, a day. Done: every manifest error names
   the file, line, column and key path; a scaffold passes `pact test`.
2. Plan and engine. `NodeApi` `send`/`local`/`poll`; the planner (graph,
   describe, preflight, skip/install/upgrade, interface refusal), the
   state machine and native driver, gas payer, env and dev signers;
   `pact deploy [--network] [--dry-run] [--json]`; `pact send`, `pact
   local`, `pact poll`. About 3,000 lines, three days. Done: on the
   in-process network over loopback, install, upgrade, skip-unchanged and
   a cascade to dependents, with a second run sending nothing.
3. Journal and resume. About 700 lines, a day. Done: a deploy killed
   between `/send` and `/poll` resumes without sending twice; a changed
   step is reported as a conflict; a lost journal with `check` steps is
   harmless.
4. `pact dev`. Network start from `[networks.local]`, project accounts,
   `.pact/dev.json`, watch and redeploy through governance. About 600
   lines, a day. Done: edit, save, upgraded module on every chain within a
   second on `--chains 20`.
5. Breaking-change check. About 600 lines, a day. Done: each refused
   change pinned by a test, `--accept-breaking` lets one through.
6. Keystore and signers. Argon2id and XChaCha20-Poly1305 in
   `kda-pact-crypto` (RustCrypto `argon2`, `chacha20poly1305`), the keystore
   and keychain (`keyring`), `pact key`, the external signer protocol,
   `pact sign`, `pact combine-sigs`, `--offline-sign`. About 1,500 lines,
   two days. Done: a deploy signed by a keystore key, by an external
   signer test program, and offline by two parties.
7. Packages in the plan, with the packages agent's resolver. About 400
   lines here, after their phase 3. Done: marmalade-v2 installs on `pact
   dev --chains 20` from one line, and a second deploy sends nothing.
8. Engine in wasm and the native addon; playground deploy. About 800 lines
   of Rust plus the TypeScript drivers, two days. Done: the playground
   deploys a project to its in-browser network and shows the journal.

Deferred, with their cost: importing kadena-cli and Chainweaver HD wallets
(BIP-39, SLIP-10 at `m/44'/626'/i'`, kadena-cli's PBKDF2 and AES-256-GCM
envelope, Chainweaver's BIP32-Ed25519 for legacy wallets; about 700
lines); a Ledger signer program
(hidapi and the Kadena app's APDU protocol, about 800 lines); cross-chain
continuation steps in a plan (SPV proof fetching and `cont` steps, about
500 lines).

## 8. Questions for review

- Should the journal for real networks be committed (Ignition, Foundry)
  or kept local? This design commits it, as the record of what is
  deployed where.
- Is deriving project dev accounts from the project name acceptable, or
  should they be random and stored in `.pact/`?
- Default namespace on real networks: the deployer keyset's principal
  namespace (`n_<hash>`, needs no registry entry and is the same on every
  network for one keyset), or require `namespace` explicitly?

## Decisions (user, 2026-11-27)

- Deploy journals for real networks are committed; local-network
  journals stay ignored.
- Local development accounts are derived from the project name, valid on
  the local network only.
- Real networks require an explicit `namespace`; there is no default.
