---
title: "Manifest Schema (pact.toml)"
description: "Complete schema, validation rules, default values, and secret-key rejection guards for pact.toml project and package manifests."
---

# Manifest Schema (`pact.toml`)

`pact.toml` is the declarative manifest for Pact projects and reusable Pact packages, validated statically with exact line and column diagnostics by `kda-pact-project` (`crates/kda-pact-project/src/manifest.rs` and `decode.rs`).

A valid manifest MUST define `[project]`, `[package]`, or both. Unknown keys anywhere in the manifest are rejected immediately so typos never fail silently at deploy time.

:::warning Strict Secret-Key & Float Rejection Rules
`pact.toml` is designed to be committed to Git safely:
1. **No secrets**: Any unknown key—or any key inside `[target.<id>]`—whose lowercase name contains `secret`, `private`, `password`, `passphrase`, or `mnemonic` is rejected with: `pact.toml holds no secrets: give a signer { env = "VAR" } or { keystore = "NAME" }`.
2. **No raw public keys in `[keysets]`**: `[keysets.<name>].keys` must name logical signers (resolved per network under `[networks.<name>.signers]`), never raw Ed25519 or SLH-DSA public keys.
3. **No TOML floats for Pact decimals**: TOML floats lose decimal precision. Write `gas-price` as a decimal string (`"0.00000001"`) and write decimals inside inline `data` tables as `{ decimal = "1.5" }`.
4. **Confined relative paths**: Contract, test, codegen, and deploy file paths must be relative to `pact.toml`, use `/` separators, and cannot escape the project directory (`..`, leading `/`, or drive letters are rejected).
:::

## Top-Level Sections

| Section | Required | Purpose |
| --- | --- | --- |
| `[project]` | Required unless `[package]` is set | Project name, home namespace, contract/test paths, upgrade key, and compilation targets. |
| `[package]` | Required unless `[project]` is set | Publishable Pact package metadata, keyset roles, data bindings, and known deployments. |
| `[toolchain]` | Optional | Pin the `pact` toolchain version (read by `pactup`). |
| `[codegen]` | Optional | Output directory, extra dependency modules, and JS runtime target for `pact codegen`. |
| `[test]` | Optional | JS test runner integration (`vitest`, `rstest`, or `false`) and default test network/node. |
| `[language]` | Optional | Opt-in Pact language extensions (`extended-types`, `syntax-sugars`). |
| `[zk]` | Optional | Zero-knowledge proving system, verifier mode, and Merkle depth defaults. |
| `[target.<id>]` | Optional | Target-specific backend configuration table (converted to JSON for the target backend). |
| `[dependencies.<name>]` | Optional | Path, pinned Git, or on-chain module dependencies (locked in `pact.lock`). |
| `[keysets.<name>]` | Optional | Logical keyset definitions mapping signer roles and threshold predicates. |
| `[networks.<name>]` | Optional | Local devnets and remote Chainweb networks with namespace bindings, gas payers, and signers. |
| `[[deploy]]` | Optional | Ordered custom deployment transactions (install, upgrade, once, or always). |

---

## `[project]`

Defines an executable/deployable Pact project.

| Key | Type | Default | Description |
| --- | --- | --- | --- |
| `name` | string | **required** | Project identifier (letter followed by letters, digits, `-`, or `_`). |
| `namespace` | string | **required** for `kadena` / `kadena-zk` | Home namespace written in contracts and tests (no `.` or whitespace). Optional for non-Kadena targets such as `midnight`. |
| `contracts` | `string[]` | **required** | Relative paths to `.pact` contract files, deployed in dependency order. |
| `tests` | `string[]` | `[]` | Relative paths to `.repl` test files or directories. |
| `upgrade-key` | string | `"upgrade"` | Message data key set to `true` during module upgrade transactions. |
| `target` | string | `"kadena"` | Primary compilation target (`"kadena"`, `"kadena-zk"`, `"midnight"`, `"zk-circuit"`). |
| `targets` | `string[]` | `[]` | Additional targets for multi-target builds. |

```toml
[project]
name = "escrow"
namespace = "escrow"
contracts = ["contracts/escrow.pact"]
tests = ["tests/escrow.repl"]
upgrade-key = "upgrade"
target = "kadena"
```

---

## `[package]`

Defines a reusable Pact package that other projects can consume via `[dependencies]`.

| Key | Type | Default | Description |
| --- | --- | --- | --- |
| `name` | string | **required** | Package identifier. |
| `version` | string | **required** | Package version string (e.g. `"1.0.0"`). |
| `namespace` | string | **required** | Package's home namespace as written in its sources. |
| `contracts` | `string[]` | **required** | Relative paths to contract `.pact` files. |
| `tests` | `string[]` | `[]` | Relative paths to package tests. |
| `keysets` | `table<string, string>` | `{}` | Maps `<name>` (from `"<home>.<name>"`) to the logical keyset role a consumer supplies. |
| `data` | `table<string, DataSource>` | `{}` | Message data keys supplied at deploy time: `"namespace"`, `"keyset:<name>"`, or `{ value = ... }`. |
| `deploy` | `DeployStep[]` | `[]` | Package-level deployment steps (same schema as `[[deploy]]`). |
| `deployed.<network-id>` | `{ namespace, chains? }` | `{}` | Networks where the package is already deployed (e.g. `mainnet01`, `testnet06`). `chains` defaults to `"all"`. |
| `dependencies` | `table` | `{}` | Package dependencies (same schema as `[dependencies.<name>]`). |

```toml
[package]
name = "marmalade-v2"
version = "2.0.0"
namespace = "marmalade-v2"
contracts = ["contracts/ledger.pact"]

[package.keysets]
marmalade-admin = "admin"

[package.data]
ns = "namespace"
marmalade_ns_admin = "keyset:marmalade-admin"
init_flag = { value = true }

[package.deployed.mainnet01]
namespace = "marmalade-v2"
chains = "all"
```

---

## `[toolchain]`

Pins the expected `pact` version for `pactup use` and `pactup install`.

| Key | Type | Default | Description |
| --- | --- | --- | --- |
| `pact` | string | none | Semantic version string (e.g. `"0.1.0"`). |

```toml
[toolchain]
pact = "0.1.0"
```

---

## `[codegen]`

Controls `pact codegen` TypeScript descriptor output.

| Key | Type | Default | Description |
| --- | --- | --- | --- |
| `out` | string | `"src/pact"` | Output directory relative to `pact.toml`. |
| `modules` | `string[]` | `[]` | Additional dependency modules (`"module"` or `"namespace.module"`) to emit alongside the project's own modules. |
| `runtime` | `"wasm"` \| `"node"` | `"wasm"` | Runtime package imported by generated code (`@pact-toolbox/wasm` or `@pact-toolbox/node`). |

```toml
[codegen]
out = "src/pact"
modules = ["coin", "marmalade-v2.ledger"]
runtime = "wasm"
```

---

## `[test]`

Configures how `pact test` orchestrates JavaScript test suites alongside `.repl` tests.

| Key | Type | Default | Description |
| --- | --- | --- | --- |
| `js` | `"vitest"` \| `"rstest"` \| `false` | auto-detect from `package.json` | Select JS runner explicitly or disable JS tests with `false`. |
| `network` | string | first local network | Network name from `[networks]` used by JS tests (overridden by `pact test --network`). |
| `node` | string (`http://` or `https://`) | none | URL of a running devnet to attach to instead of spawning one (overridden by `pact test --node`). |

```toml
[test]
js = "vitest"
network = "local"
```

---

## `[language]`

Controls opt-in Pact language extensions. Standard `kadena` projects default both keys to `false` (strict Pact 5.4.1 syntax). Projects whose `target` or `targets` include `midnight` or `kadena-zk` automatically default both keys to `true` unless explicitly set to `false`.

| Key | Type | Default | Description |
| --- | --- | --- | --- |
| `extended-types` | boolean | `false` (`true` for `midnight` / `kadena-zk`) | Enable extended type annotations (e.g. `field`, private/witness types). |
| `syntax-sugars` | boolean | `false` (`true` for `midnight` / `kadena-zk`) | Enable multi-target syntax sugars. |

```toml
[language]
extended-types = true
syntax-sugars = true
```

---

## `[zk]` & `[target.<id>]`

### `[zk]`

| Key | Type | Values | Description |
| --- | --- | --- | --- |
| `system` | string | `"groth16-bn254"`, `"ultrahonk-bn254"`, `"midnight-plonk"` | Proving system for ZK compilation and proof generation. |
| `verifier-mode` | string | `"pure-pact"`, `"chainweb-plugin"` | How the on-chain Kadena verifier checks proofs. |
| `merkle-depth` | integer | `1..=64` | Default Merkle tree depth for membership circuits. |

### `[target.<id>]`

Any named target table (e.g. `[target.midnight]`, `[target.kadena-zk]`) passes structured configuration directly to the target backend as JSON. Nested tables, arrays, strings, integers, booleans, and finite floats are supported; secret-like keys are strictly rejected.

```toml
[zk]
system = "groth16-bn254"
verifier-mode = "pure-pact"
merkle-depth = 20

[target.midnight]
network = "undeployed"
proof-server = "http://127.0.0.1:6300"
```

---

## `[dependencies.<name>]`

Every dependency chooses **exactly one** source: `path`, `git`, or `chain`.

| Source Kind | Required Keys | Optional Keys | Notes |
| --- | --- | --- | --- |
| **Local path** | `path = "../lib"` | — | Local Pact package directory. |
| **Git repository** | `git = "https://..."`, and one of `rev = "<sha>"` or `tag = "<tag>"` | `path = "subdir"` | `rev` and `tag` are mutually exclusive; unpinned branches are rejected. |
| **On-chain modules** | `chain = "mainnet01"`, `modules = ["ns.mod", ...]` | — | Pinned by on-chain module hash in `pact.lock`. |

```toml
[dependencies]
local-lib = { path = "../shared-contracts" }
marmalade = { git = "https://github.com/kda-community/marmalade.git", tag = "v2.0.0", path = "pact" }
mainnet-coin = { chain = "mainnet01", modules = ["coin", "fungible-v2"] }
```

---

## `[keysets.<name>]`

Declares logical keysets referenced by contracts and deployment steps. Each network supplies concrete keys via `[networks.<name>.signers]`.

| Key | Type | Default | Description |
| --- | --- | --- | --- |
| `keys` | `string[]` (non-empty) | **required** | List of signer names (never raw hex public keys). |
| `pred` | string | `"keys-all"` | Built-in `"keys-all"`, `"keys-any"`, `"keys-2"`, or a qualified predicate function (`"ns.mod.pred"`). |

```toml
[keysets.admin]
keys = ["deployer", "ops"]
pred = "keys-all"
```

---

## `[networks.<name>]`

A network without `url` is a **local network** (spawned by `pact dev` / `pact devnet start --network`). A network with `url` (`http://` or `https://`) is a **remote network**.

### Shared Network Fields

| Key | Type | Required | Description |
| --- | --- | --- | --- |
| `namespace` | string or `{ principal = "<keyset>" }` | **required** | Target namespace name or principal namespace derived from a keyset in `[keysets]`. |
| `gas-payer` | `{ account = "...", signer = "..." }` | Required on remote | Account paying gas and the signer name from this network's `signers`. |
| `gas-price` | decimal string | Optional | Positive Pact decimal string (e.g. `"0.00000001"`). |
| `signers.<name>` | signer table | Required for every signer referenced by `[keysets]` or `[[deploy]]` | Maps each signer role to a signing source (see Signer Sources below). |
| `bind.<dep-ns>` | string or `{ principal = "<keyset>" }` | Optional | Binds a dependency's home namespace to a target namespace on this network. |

### Local-Only Network Fields (no `url`)

| Key | Type | Default | Description |
| --- | --- | --- | --- |
| `chains` | integer or string | **required** | `1`, `2`, `3`, `10`, `20`, or `"singleton"`, `"pair"`, `"triangle"`, `"petersen"`, `"twenty"`. |
| `genesis` | `"development"` | `"development"` | Chainweb genesis preset. |
| `port` | integer (`0..=65535`) | `1848` | Local service API TCP port. |
| `mining` | `"on-demand"` \| `"manual"` | `"on-demand"` | Automatic devnet block production vs explicit `POST /make-blocks`. |
| `accounts` | `(string \| { name, scheme })[]` | `[]` | Extra funded development accounts beyond `sender00`–`sender09`. Using an `SLH-DSA-*` scheme requires `post-quantum = true`. |
| `post-quantum` | boolean | `false` | Enable `Chainweb33` post-quantum signatures (`SLH-DSA`, `q:` accounts) from genesis. |
| `packages` | `string[]` | `[]` | Names from `[dependencies]` installed automatically after genesis. |
| `prelude` | boolean | `true` | Install mainnet prelude modules (`util`, `kip`) after genesis. |
| `indexer` | boolean | `false` | Run the embedded SQLite GraphQL (`/graphql`) and REST (`/txs/*`, `/stats`) indexer. |

### Remote-Only Network Fields (has `url`)

| Key | Type | Default | Description |
| --- | --- | --- | --- |
| `url` | string (`http://` or `https://`) | **required** | Base Service API URL of the Chainweb node. |
| `network-id` | string | **required** | Chainweb network ID carried in commands (`"testnet06"`, `"mainnet01"`, etc.). |
| `chains` | `"all"` or `integer[]` | `"all"` | Chains to deploy to (validated against known Chainweb versions). |

### Signer Sources (`[networks.<net>.signers.<name>]`)

Each signer table specifies **exactly one** source:

| Source | Syntax | Allowed Networks | Notes |
| --- | --- | --- | --- |
| **Keystore** | `{ keystore = "my-key" }` | Local & Remote | Reads sealed key from `pact key` keystore (`public` not allowed; rejected when `CI` env var is set). |
| **Environment var** | `{ env = "DEPLOYER_KEY", public = "..." }` | Local & Remote | Reads hex secret key from env var (`public` optional: 64-char Ed25519 hex or `q`-prefixed SLH-DSA key). |
| **External signer** | `{ external = "yubikey-sign", public = "..." }` | Local & Remote | Invokes external signer protocol binary (`public` is **required**). |
| **Dev account** | `{ dev = "sender00" }` | **Local only** | Uses a genesis account (`sender00`–`sender09`) or an account declared in this network's `accounts`. |

---

## `[[deploy]]`

Defines custom deployment transactions executed alongside contract installs/upgrades. Step names must be unique.

| Key | Type | Default | Description |
| --- | --- | --- | --- |
| `name` | string | **required** | Unique step identifier. |
| `code` / `code-file` | string | **one required** | Inline Pact expression or relative path to a `.pact` snippet (mutually exclusive). |
| `data` / `data-file` | inline table / string | optional | Inline JSON-compatible message data (mutually exclusive with relative `data-file`). Write decimals as `{ decimal = "1.5" }`. |
| `after` | `string[]` | `[]` | Contract file paths or step names that must finish before this step runs. |
| `when` | `"install"` \| `"upgrade"` \| `"once"` \| `"always"` | `"once"` | When the step runs (`install` or `upgrade` runs inside the followed contract's tx; `once` is journaled; `always` runs every deploy). |
| `chains` | `"all"` or `integer[]` | `"all"` | Subset of target chains. |
| `check` | string | none | Read-only Pact expression run via `/local` to skip the step if its effect is already on chain. |
| `signers` | `{ name, caps? }[]` | `[]` | Signer roles and optional Pact capability strings (e.g. `"(coin.GAS)"`). |

---

## Complete Example `pact.toml`

```toml
[project]
name = "treasury"
namespace = "treasury"
contracts = ["contracts/treasury.pact"]
tests = ["tests/treasury.repl"]
upgrade-key = "upgrade"
target = "kadena"

[toolchain]
pact = "0.1.0"

[codegen]
out = "src/pact"
modules = ["coin"]
runtime = "wasm"

[test]
js = "vitest"
network = "local"

[dependencies]
marmalade = { chain = "mainnet01", modules = ["marmalade-v2.ledger"] }

[keysets.admin]
keys = ["deployer"]
pred = "keys-all"

[networks.local]
chains = 20
genesis = "development"
port = 1848
mining = "on-demand"
indexer = true
prelude = true
post-quantum = true
accounts = ["alice", { name = "pq-admin", scheme = "SLH-DSA-SHA2-128s" }]
namespace = "free"
gas-payer = { account = "sender00", signer = "gas" }
gas-price = "0.00000001"

[networks.local.signers]
deployer = { dev = "alice" }
gas = { dev = "sender00" }

[networks.testnet]
url = "https://api.testnet.chainweb-community.org"
network-id = "testnet06"
chains = [0, 1]
namespace = { principal = "admin" }
gas-payer = { account = "k:...", signer = "gas" }
gas-price = "0.00000001"

[networks.testnet.signers]
deployer = { keystore = "treasury-admin" }
gas = { env = "TESTNET_GAS_SECRET" }

[[deploy]]
name = "init-treasury"
code = "(treasury.init (read-decimal 'min-deposit))"
data = { min-deposit = { decimal = "10.0" } }
after = ["contracts/treasury.pact"]
when = "once"
chains = [0]
check = "(treasury.is-initialized)"
signers = [{ name = "deployer", caps = ["(treasury.GOVERNANCE)"] }]
```

## Related Guides

- [CLI Reference](/reference/cli) — Commands that read `pact.toml` (`pact dev`, `pact deploy`, `pact codegen`, `pact test`).
- [Deployment, Keystore & Journals](/pact-guide/deployment) — Resumable deployment plans and offline multi-sig workflows.
- [Packages & Marmalade v2](/pact-guide/packages-and-marmalade) — Lockfiles, vendoring, and namespace bindings.
