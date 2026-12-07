---
title: Packages & Marmalade v2
description: Manage Pact 5 dependencies from local paths, pinned Git repositories, and live Chainweb networks with deterministic lockfiles, namespace binding, vendoring, and Marmalade v2.
---

# Packages & Marmalade v2

Smart contracts rarely live in isolation. Production Pact applications depend on shared interfaces (`kip.*`), utility libraries (`util.*`), internal monorepo packages, and full protocol suites such as **Marmalade v2** (`marmalade-v2.*`).

The `pact` toolchain includes a deterministic package manager (`kda-pact-packages`) built directly into `pact.toml` and `pact.lock`. It resolves transitive dependency graphs in topological deploy order, verifies cryptographic checksums without ever executing arbitrary code or Git hooks, binds package home namespaces cleanly to per-network target namespaces, and supports full offline vendoring.

## Package vs. Project Manifests

A `pact.toml` file can declare a `[project]` (an application deployed to networks), a `[package]` (a reusable library of Pact modules), or both in the same manifest.

A reusable package declares its identity, home namespace, contract globs, optional keyset roles, deploy-time message data, and known on-chain deployments:

```toml
[package]
name = "util"
version = "1.0.0"
namespace = "util"
contracts = ["*.pact"]

[package.deployed.mainnet01]
namespace = "util"
chains = [0, 2, 3, 4, 5, 6, 7, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18]

[package.deployed.testnet06]
namespace = "util"
chains = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19]

[package.dependencies]
kip = { path = "../kip" }
```

### `[package]` Fields

| Field | Required | Description |
| :--- | :---: | :--- |
| `name` | Yes | Package identifier (starts with a letter; ASCII letters, digits, `-`, or `_`). Consumers must use this exact key in `[dependencies]`. |
| `version` | Yes | Semantic version string (recorded in `pact.lock`). |
| `namespace` | Yes | Home namespace that the package's `.pact` sources are written against. |
| `contracts` | Yes | Relative glob patterns matching contract files inside the package root (cannot escape the package directory). |
| `tests` | No | Relative glob patterns matching `.repl` test files. |
| `[package.keysets]` | No | Maps keyset names within the package's home namespace to abstract consumer keyset roles (e.g., `admin = "admin"`). |
| `[package.data]` | No | Deploy-time message data keys the package's files expect: `"namespace"`, `"keyset:<name>"`, or `{ value = ... }`. |
| `[[package.deploy]]` | No | Post-install initialization steps run when the package is deployed. |
| `[package.deployed.<network-id>]` | No | Declares where the package is already live on a public Chainweb network (`namespace` and `chains`). |
| `[package.dependencies]` | No | Transitive dependencies of the package itself. |

For example, the built-in `faucet` package uses `[package.data]` to inject its bound namespace into deploy-time message data automatically:

```toml
[package]
name = "faucet"
version = "1.0.0"
namespace = "faucet"
contracts = ["*.pact"]

[package.data]
coin-faucet-namespace = "namespace"

[package.deployed.testnet06]
namespace = "faucet"
chains = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19]
```

## The Three Dependency Sources

Dependencies live under `[dependencies]` (or `[package.dependencies]`). Each entry uses exactly one of three sources: a local **path**, a pinned **Git** repository, or live **on-chain** modules.

```mermaid
flowchart LR
  Manifest["pact.toml [dependencies]"] --> Path["path: local directory"]
  Manifest --> Git["git: url + rev|tag (+ optional path)"]
  Manifest --> Chain["chain: network-id + modules"]

  Path --> Resolve["Topological Resolver & Checksum Verification"]
  Git --> Cache["Isolated Cache ($PACT_HOME/cache or vendor/)"]
  Chain --> Cache
  Cache --> Resolve

  Resolve --> Lock["pact.lock (version = 1)"]
  Resolve --> REPL["REPL / LSP (@name/...)"]
  Resolve --> Bind["Per-Network Namespace Binding & Deploy Units"]
```

### 1. Local Path Dependencies

Use `path` for sibling packages inside a monorepo or local development:

```toml
[dependencies]
shared-math = { path = "../packages/shared-math" }
```

Path dependencies of a Git package are validated so they can never escape their repository checkout.

### 2. Git Dependencies

Git dependencies **must** be explicitly pinned with either `rev` (a commit hash or prefix) or `tag`. Floating branches are intentionally disallowed so resolution is reproducible. When a repository hosts the package in a subdirectory, pass `path`:

```toml
[dependencies]
marmalade-v2 = { git = "https://github.com/salamaashoush/marmalade", tag = "v2.0.0-pact.1", path = "pact" }
vault-lib = { git = "https://github.com/example/vault-lib", rev = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b" }
```

:::info Security of Git Checkouts
`pact` fetches Git repositories using an isolated bare clone (`gix`) and writes each commit's tree blob-by-blob into `$PACT_HOME/cache` (or your OS cache directory under `pact/`). **No Git hooks, smudge/clean filters, credential helpers, submodules, or symbolic links are ever executed or followed.**
:::

### 3. On-Chain Dependencies

When you want to compile, typecheck, test, or generate TypeScript against modules already deployed on a live Chainweb network without maintaining a separate source repository, declare a `chain` dependency naming the network ID (configured under `[networks]`) and the qualified modules to fetch:

```toml
[dependencies]
kadena-guards = { chain = "mainnet01", modules = ["util.guards", "util.guards1"] }
```

`pact` queries the node for each module's live code and `describe-module` hash across chains, caches the fetched source under `chain/<network>/<module>/<hash>.pact`, and pins every module's on-chain hash and content checksum in `pact.lock`. If the on-chain module is later upgraded to a different hash, resolution fails with a clear mismatch error until you explicitly accept the update with `pact update <name>`.

## Managing Dependencies from the CLI

Use the CLI commands to edit `pact.toml` and update `pact.lock` atomically (neither file is modified if resolution fails):

```bash
# Add a local path dependency
pact add shared-math --path ../packages/shared-math

# Add a Git dependency pinned to a tag (with a monorepo subdirectory)
pact add marmalade-v2 \
  --git https://github.com/salamaashoush/marmalade \
  --tag v2.0.0-pact.1 \
  --path pact

# Add a Git dependency pinned to a commit
pact add vault-lib --git https://github.com/example/vault-lib --rev 9f86d081

# Add an on-chain dependency (repeat --module for multiple modules)
pact add kadena-guards --chain mainnet01 --module util.guards --module util.guards1

# Re-resolve one or all dependencies and rewrite pact.lock
pact update marmalade-v2
pact update

# Remove a dependency from pact.toml and pact.lock
pact remove shared-math
```

## Deterministic Lockfile (`pact.lock`)

`pact.lock` is a canonically ordered TOML file (`version = 1`) written beside `pact.toml`. Always commit `pact.lock` to version control.

- **Path and Git packages** record `source` (`path+...` or `git+<url>#<40-char-commit>`), optional `tag` and `member`, a cryptographic tree `checksum`, and sorted transitive `dependencies`.
- **On-chain packages** record `source = "chain+<network>"` and one `[[package.module]]` table per module with its `name`, on-chain `hash`, `code` checksum, and `chains` (`"all"` or a list of chain IDs).
- **Per-network sections** (`[[network]]`) record active namespace `bind` mappings and `existing` module hashes.

```toml
# Written by pact; edit pact.toml instead.
version = 1

[[package]]
name = "marmalade-kip"
version = "2.0.0"
source = "git+https://github.com/salamaashoush/marmalade#0123456789abcdef0123456789abcdef01234567"
tag = "v2.0.0-pact.1"
member = "pact/kip"
checksum = "blake2b256:..."

[[package]]
name = "marmalade-v2"
version = "2.0.0"
source = "git+https://github.com/salamaashoush/marmalade#0123456789abcdef0123456789abcdef01234567"
tag = "v2.0.0-pact.1"
member = "pact"
checksum = "blake2b256:..."
dependencies = ["marmalade-kip"]
```

During resolution, `pact` detects dependency cycles, conflicting sources for the same package name, duplicate module/interface declarations in the same namespace, and tampered checkouts whose files no longer match their locked checksum.

## Built-In Prelude Packages (`kip`, `util`, `faucet`)

Every local development network (`[networks.local]`) automatically installs Chainweb's development genesis (`coin`, `ns`, funded `sender00`..`sender09`) followed by the **built-in prelude** unless `prelude = false` is configured:

| Namespace | Modules Installed | Purpose |
| :--- | :--- | :--- |
| `kip` | `kip.account-protocols-v1` | Standard KIP account protocol interface (`mainnet01` / `testnet06` parity). |
| `util` | `util.fungible-util`, `util.guards`, `util.guards1` | Standard Kadena fungible helpers and guard combinators (`enforce-and`, `before-date`, `at-after-date`, etc.). |
| `faucet` | `faucet.coin-faucet-v1` | Funded local equivalent of `testnet06`'s coin faucet (seeded with 90,000 KDA) so `pact account fund` works identically locally and on testnet. |

To opt out of the prelude on a local network (for example, to test a bare genesis state):

```toml
[networks.local]
chains = "pair"
genesis = "development"
prelude = false
namespace = "free"
```

## Namespace Binding & Local vs. Remote Networks

Pact modules hardcode references to namespaces in `(namespace ...)`, `(use ...)`, and qualified calls. Rather than forcing you to fork a dependency just to deploy a private copy under your own principal namespace, `pact` separates a package's **home namespace** from its **network target namespace**:

1. **Local networks (`[networks.local]`)** — List dependencies you want pre-installed on startup in `packages = [...]`. `pact` installs each listed package and its transitive dependencies at their home namespaces automatically (after genesis and the prelude), skipping any module already present in the prelude.
2. **Remote networks (`[networks.<name>]`)** —
   - If a dependency already declares `[package.deployed.<network-id>]` (as `kip`, `util`, `faucet`, and Marmalade v2 do on `testnet06` and `mainnet01`), `pact deploy` treats those modules as already on-chain at their deployed namespace and validates your contracts against them without re-deploying the dependency.
   - If you want to deploy a fresh copy of a dependency into a different namespace on that network, bind its home namespace under `[networks.<name>.bind]`:

```toml
[networks.staging]
url = "https://api.testnet.chainweb-community.org"
network-id = "testnet06"
namespace = { principal = "admin" }
gas-payer = { account = "k:<public-key>", signer = "deployer" }

[networks.staging.bind]
shared-math = { principal = "admin" }
```

When binding a namespace, the compiler rewrites module declarations, `(use ...)` imports, qualified references, and string literals naming the package's declared keysets and modules, then verifies via `bind_file` that the rewritten source lowers cleanly with the expected module hash.

## Offline & Reproducible Builds with `pact vendor`

For air-gapped environments, audited release branches, or CI pipelines that must not touch external Git servers or RPC endpoints, vendor every fetched dependency into the project:

```bash
pact vendor
```

`pact vendor` copies every Git checkout and fetched on-chain module referenced by `pact.lock` into `vendor/` using the exact same cache directory layout as `$PACT_HOME/cache`. Once `vendor/` exists in the project root, every `pact` command (`pact test`, `pact check`, `pact deploy`, `pact codegen`, `pact lsp`) automatically reads dependencies from `vendor/` instead of the user cache and makes zero network requests for packages.

:::tip Using Locked Packages in `.repl` Tests and the LSP
Any project with a `pact.lock` automatically exposes every file-backed dependency in `.repl` scripts via the `@<package-name>/...` load prefix—for example, `(load "@marmalade-v2/ledger/ledger.pact")`. The language server (`pact lsp`) reads the same lockfile to provide go-to-definition, hover types, and completion across all dependencies.
:::

## Walkthrough: Building an NFT Marketplace on Marmalade v2

The built-in `nft` starter template (`pact new my-studio --template nft`) demonstrates a complete production setup built on real **Marmalade v2** contracts.

### 1. Declare the Marmalade v2 Dependency

In `pact.toml`, pin `marmalade-v2` to a Git tag pointing at the `pact/` subdirectory, and pre-install it on your local devnet with `packages = ["marmalade-v2"]`:

```toml
[project]
name = "studio"
namespace = "free"
contracts = ["pact/**/*.pact"]
tests = ["pact/**/*.repl"]

[dependencies]
marmalade-v2 = { git = "https://github.com/salamaashoush/marmalade", tag = "v2.0.0-pact.1", path = "pact" }

[keysets.admin]
keys = ["deployer"]

[networks.local]
chains = "pair"
genesis = "development"
accounts = ["alice", "bob"]
packages = ["marmalade-v2"]
namespace = "free"

[networks.local.signers]
deployer = { dev = "alice" }

# On testnet06 and mainnet01, Marmalade v2 is already deployed on-chain:
# [networks.testnet]
# url = "https://api.testnet.chainweb-community.org"
# network-id = "testnet06"
# namespace = { principal = "admin" }
# gas-payer = { account = "k:<public-key>", signer = "deployer" }
#
# [networks.testnet.signers]
# deployer = { env = "DEPLOYER_SECRET_KEY", public = "<public-key>" }
```

Notice how clean the transition from local to remote is:
- Locally (`pact dev` or `pact test`), `packages = ["marmalade-v2"]` installs `marmalade-v2` (and its transitive `marmalade-kip` interfaces) onto your local Chainweb devnet automatically.
- On `testnet06` and `mainnet01`, `marmalade-v2` is already live, so your contract links directly against the canonical on-chain `marmalade-v2.ledger` and policy modules.

### 2. Compose Marmalade v2 Policies in Your Contract

Your contract imports Marmalade v2 types (`marmalade-v2.util-v1.concrete-policy-bool`, `module{kip.token-policy-v2}`), builds deterministic token/collection IDs, and uses a **capability guard** (`create-capability-guard`) to escrow listed NFTs directly on `marmalade-v2.ledger`:

```pact
(namespace "free")

(module studio GOVERNANCE
  (defcap GOVERNANCE ()
    (enforce-keyset "free.admin"))

  ;; Configure 1-of-1 non-fungible, collection-bound, immutable-URI policies
  (defconst NFT-POLICIES:object{marmalade-v2.util-v1.concrete-policy-bool}
    { 'non-fungible-policy: true
    , 'royalty-policy: false
    , 'collection-policy: true
    , 'guard-policy: false
    , 'non-updatable-uri-policy: true })

  (defcap MARKET_ESCROW:bool (token-id:string)
    @doc "Internal capability guarding the marketplace escrow account for TOKEN-ID."
    true)

  (defun nft-policies:[module{kip.token-policy-v2}] ()
    (sort (marmalade-v2.util-v1.create-policies NFT-POLICIES)))

  (defun preview-token-id:string (uri:string creator-guard:guard)
    (marmalade-v2.ledger.create-token-id
      { 'uri: uri
      , 'precision: 0
      , 'policies: (nft-policies) }
      creator-guard))

  (defun escrow-guard:guard (token-id:string)
    (create-capability-guard (MARKET_ESCROW token-id)))

  (defun escrow-account:string (token-id:string)
    (create-principal (escrow-guard token-id)))

  (defun mint-nft:string
    ( collection-id:string
      uri:string
      creator:string
      creator-guard:guard )
    (let* ( (policies:[module{kip.token-policy-v2}] (nft-policies))
            (token-id:string (preview-token-id uri creator-guard)) )
      (marmalade-v2.ledger.create-token token-id 0 uri policies creator-guard)
      (marmalade-v2.ledger.mint token-id creator creator-guard 1.0)
      token-id))
)
```

### 3. Load Package Files in `.repl` Tests with `@package/`

In unit tests (`pact/studio.repl`), start a multi-chain REPL session with `(env-chains 2 true)` and load the locked Marmalade KIP interfaces and v2 modules straight from `@marmalade-kip/...` and `@marmalade-v2/...`:

```pact
(env-chains 2 true)

(begin-tx "Install Marmalade KIP interfaces")
(env-keys ["368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca"])
(env-data { "ns": "kip", "upgrade": false })
(load "@marmalade-kip/token-policy-v2.pact")
(load "@marmalade-kip/updatable-uri-policy-v1.pact")
(load "@marmalade-kip/poly-fungible-v3.pact")
(commit-tx)

(begin-tx "Install Marmalade v2 contracts")
(env-keys ["368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca"])
(env-data
  { "ns": "marmalade-v2"
  , "upgrade": false
  , "operator": { "keys": ["368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca"], "pred": "keys-all" } })
(ns.write-registry "marmalade-v2" (read-keyset "operator") true)
(define-namespace "marmalade-v2" (read-keyset "operator") (read-keyset "operator"))
(namespace "marmalade-v2")
(define-keyset "marmalade-v2.marmalade-contract-admin" (read-keyset "operator"))
(load "@marmalade-v2/ledger/ledger.interface.pact")
(load "@marmalade-v2/ledger/ledger-v2.interface.pact")
(load "@marmalade-v2/policy-manager/sale.interface.pact")
(load "@marmalade-v2/policy-manager/policy-manager.pact")
(load "@marmalade-v2/ledger/ledger.pact")
(load "@marmalade-v2/marmalade-util/util-v1.pact")
(load "@marmalade-v2/concrete-policies/non-fungible-policy/non-fungible-policy-v1.pact")
(load "@marmalade-v2/concrete-policies/royalty-policy/royalty-policy-v1.pact")
(load "@marmalade-v2/concrete-policies/collection-policy/collection-policy-v1.pact")
(load "@marmalade-v2/concrete-policies/guard-policy/guard-policy-v1.pact")
(load "@marmalade-v2/concrete-policies/non-updatable-uri-policy/non-updatable-uri-policy-v1.pact")
(load "@marmalade-v2/policy-manager/manager-init.pact")
(commit-tx)
```

Run `pact test` to verify all `.repl` assertions against the locked Marmalade v2 modules, or `pact dev` to boot a live local devnet with Marmalade v2 pre-installed and hot-reloading active.

## Next Steps

- Learn how to promote contracts and dependencies safely to `testnet06` and `mainnet01` in [Production Deployment](/pact-guide/deployment).
- Explore the full starter templates in [Project Templates](/getting-started/templates) and the complete `pact.toml` schema in [Manifest Reference](/reference/manifest).
