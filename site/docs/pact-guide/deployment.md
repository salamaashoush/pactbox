---
title: Production Deployment
description: Deploy and upgrade Pact 5 contracts across multi-chain Chainweb networks with principal namespaces, encrypted keystores, offline multisig signing, dry-run preflighting, and crash-safe deployment journals.
---

# Production Deployment

Deploying smart contracts across a multi-chain Chainweb network is unforgiving: a contract may need to land on 20 chains in dependency order, define a principal namespace before any keyset or module, avoid breaking downstream callers on upgrades, and recover cleanly if a network outage interrupts a run halfway through.

`pact deploy` replaces ad-hoc shell scripts with a deterministic, crash-resumable **deploy engine** (`kda-pact-project`). Every run probes live chain state via `/local`, validates gas and upgrade safety before sending a single transaction, records every prepared command in an append-only journal before broadcast, and skips anything already in place.

## How the Deploy Engine Works

Each `pact deploy` invocation builds a deterministic **Plan** from `pact.toml`, `pact.lock`, and your contract files, then drives the plan step-by-step across all target chains:

```mermaid
flowchart TD
  Manifest["pact.toml + pact.lock + .pact files"] --> Plan["1. Build Plan (Topological Order)"]
  Plan --> Journal["2. Load Journal (deployments/<net>/journal.jsonl)"]
  Journal --> Probe["3. Probe Live Chain State via /local (no secrets needed)"]
  Probe --> Decide{"Already in place?"}
  Decide -- Yes --> Skip["Status: Skipped"]
  Decide -- No --> Safety["4. Safety Checks (breaking upgrades, principal ns, gas preflight)"]
  Safety -- Violation --> Refuse["Status: Refused (nothing sent)"]
  Safety -- Pass --> DryRun{"--dry-run?"}
  DryRun -- Yes --> Planned["Status: Planned / Deferred"]
  DryRun -- No --> Sign["5. Batch Sign (lazy keystore unlock / env / external / offline)"]
  Sign --> Prepare["6. Write 'prepared' Record to Journal"]
  Prepare --> Send["7. Broadcast via /send & Write 'sent' Record"]
  Send --> Poll["8. Poll via /poll & Write 'result' Record"]
  Poll --> Done["Status: Done (next step begins)"]
```

All chains for step *N* complete before step *N + 1* begins, guaranteeing that namespaces, keysets, dependency modules, and initialization steps are always on-chain before anything that references them.

## Keysets & Principal Namespaces

Hardcoding public keys or namespace names in `.pact` source files breaks portability across local, testnet, and mainnet environments. Instead, write your contracts against a **home namespace** (declared in `[project].namespace`) and abstract **keyset roles** (declared in `[keysets.<role>]`):

```toml
[project]
name = "treasury"
namespace = "free"
contracts = ["pact/**/*.pact"]
tests = ["pact/**/*.repl"]

[keysets.admin]
keys = ["ops-1", "ops-2", "ops-3"]
pred = "keys-2"

[keysets.pauser]
keys = ["security"]
pred = "keys-all"
```

- `keys` lists **signer names**, never raw public keys (the manifest validator rejects raw hex keys inside `[keysets]` so every network must bind each signer cleanly).
- `pred` defaults to `"keys-all"` and accepts `"keys-all"`, `"keys-any"`, `"keys-2"`, or a qualified custom predicate function such as `"util.guards.my-pred"`.

### Principal Namespaces

On public Chainweb networks (`testnet06`, `mainnet01`), deploying into a **principal namespace** (`n_<hash>`) guarantees that only holders of your admin keyset can define or govern the namespace. Configure it per network with `{ principal = "<keyset-role>" }`:

```toml
[networks.testnet]
url = "https://api.testnet.chainweb-community.org"
network-id = "testnet06"
chains = [0, 1]
namespace = { principal = "admin" }
gas-payer = { account = "k:<deployer-pubkey>", signer = "gas" }
gas-price = "0.00000001"
```

At deploy time, `pact deploy` computes `ns.create-principal-namespace` from the resolved `admin` keyset, defines the namespace on every target chain, and automatically rewrites all references from your home namespace (`free`) to the derived `n_...` namespace before verifying module hashes.

:::warning Guarding Against Namespace Drift
If an existing principal namespace on-chain has a different user guard than your project's keyset, `pact deploy` refuses to redefine it unless you explicitly pass `--accept-namespace-change`. Similarly, if a module upgrade changes signatures in a way that breaks existing callers, `pact deploy` refuses unless you pass `--accept-breaking <MODULE>`.
:::

## Custom Deploy Steps (`[[deploy]]`)

By default, `pact deploy` orders steps automatically:

1. Namespace definition
2. Keyset definitions (and local dev account funding on local networks)
3. Bound dependency contract files (in topological dependency order)
4. Your project's contract files (ordered by inter-module imports)
5. Custom `[[deploy]]` transactions

Use `[[deploy]]` in `pact.toml` to run initialization calls, seed configuration tables, or execute post-upgrade migrations:

```toml
[[deploy]]
name = "init-fees"
code = "(free.treasury.init-config 0.003)"
after = ["pact/treasury.pact"]
when = "install"
chains = "all"
signers = [
  { name = "ops-1", caps = ["(coin.GAS)", "(free.treasury.ADMIN)"] },
  { name = "ops-2", caps = ["(free.treasury.ADMIN)"] },
]

[[deploy]]
name = "seed-registry"
code-file = "scripts/seed.pact"
data-file = "scripts/seed-data.yaml"
after = ["init-fees"]
when = "once"
check = "(free.treasury.is-seeded)"
chains = [0]
```

### `[[deploy]]` Fields

| Field | Required | Description |
| :--- | :---: | :--- |
| `name` | Yes | Unique step identifier (used in `after`, journals, and `--rerun`). |
| `code` / `code-file` | One of | Inline Pact expression or relative path to a `.pact` script inside the project. |
| `data` / `data-file` | No | Inline TOML object (write Pact decimals as `{ decimal = "1.5" }` so TOML floats never lose precision) or relative YAML/JSON file path. |
| `after` | No | List of contract file paths or earlier `[[deploy]]` step names this step depends on. |
| `when` | No | `"once"` (default), `"install"` (appended to the initial install transaction of its file), `"upgrade"` (appended on upgrades), or `"always"` (run on every deploy). |
| `chains` | No | `"all"` (default) or an explicit array of chain IDs, e.g., `[0, 1]`. |
| `check` | No | Read-only Pact expression run via `/local`; if it returns truthy, the step is skipped as already applied. |
| `signers` | No | Array of `{ name = "<signer>", caps = ["(...)"] }` entries scoping each signer's capabilities. |

:::tip Re-running a `once` Step
Every `[[deploy]]` step is fingerprinted by a digest of its code and data. If a `when = "once"` step already succeeded in the journal and you later modify its code or data, `pact deploy` refuses to silently re-execute it—pass `--rerun <STEP>` to authorize re-running that specific step.
:::

## Zero-Secret `pact.toml` & the Encrypted Keystore

`pact.toml` is designed to be committed to Git and **never holds secret material**. The manifest parser enforces a built-in secret guardrail: any key containing `secret`, `private`, `password`, `passphrase`, or `mnemonic` is immediately rejected at parse time with an error directing you to `{ env = "VAR" }` or `{ keystore = "NAME" }`.

### Sealed Local Keystore (`pact key`)

Developer keys live outside any project directory in `$PACT_HOME/keys/` (or your platform config directory under `pact/keys/`), one JSON file per key with `0600` Unix permissions.

- Secrets are encrypted at rest with **XChaCha20-Poly1305** using a 32-byte key derived from your passphrase via **Argon2id** (RFC 9106 recommended cost).
- Public keys and signature schemes are stored in cleartext so `pact deploy --dry-run`, planning, and no-op deploys **never prompt for a passphrase**. Keystore keys unlock lazily only when the engine reaches a `Sign` request that actually needs them.

Create and manage keys with `pact key`:

```bash
# Generate an Ed25519 key (default)
pact key new ops-1

# Generate a post-quantum SLH-DSA key (for Chainweb33 / q: accounts)
# Supported schemes: ED25519, SLH-DSA-SHA2-128s, SLH-DSA-SHA2-192s, SLH-DSA-SHA2-256s
pact key new pq-deployer --scheme SLH-DSA-SHA2-128s

# Import an existing `pact keygen` YAML file or kadena-cli plain key
pact key import legacy-admin ./admin.key

# List keys with their keyset-formatted public keys
pact key list

# Export a public key (or secret hex with --secret after passphrase prompt)
pact key export ops-1
pact key export ops-1 --secret

# Cache the passphrase in the OS keychain so interactive deploys do not prompt
pact key unlock ops-1

# Forget the passphrase from the OS keychain
pact key lock ops-1

# Permanently delete a key from the keystore and keychain
pact key remove legacy-admin
```

:::info CI Guardrail
When the `CI` environment variable is set, `pact deploy` refuses to open the interactive keystore and tells you to configure `{ env = "VAR" }` for CI signers.
:::

## The Four Signer Modes

Every network maps each signer name under `[networks.<name>.signers]` to exactly one of four sources:

| Mode | Syntax in `pact.toml` | Where Allowed | Best For |
| :--- | :--- | :--- | :--- |
| **Dev** | `deployer = { dev = "alice" }` | Local networks only | `sender00`–`sender09` or accounts declared in `[networks.local].accounts`. |
| **Keystore** | `ops-1 = { keystore = "ops-1" }` | Local & remote | Interactive developer deploys sealed with Argon2id + XChaCha20-Poly1305. |
| **Env** | `gas = { env = "GAS_SECRET_KEY", public = "<pubkey>" }` | Local & remote | CI/CD pipelines (`public` is optional when the env var is present, and enables `--dry-run` without the secret). |
| **External** | `hsm = { external = "pact-kms-signer", public = "<pubkey>" }` | Local & remote | Hardware wallets, cloud KMS, HSMs, and remote signing daemons. |

### External Signer Protocol

An `external` signer is any executable invoked as `<program> --pact-signer` that speaks newline-delimited JSON (version 1) over stdin/stdout:

1. The signer writes a version hello to stdout: `{"v":[1]}`
2. `pact` writes one request to stdin: `{"v":1,"op":"sign","public":"<key>","hash":"<base64url>","payload":"<command JSON>"}`
3. The signer recomputes and verifies the command hash from `payload`, signs it, and replies `{"ok":{"sig":"<signature>"}}` (hex for Ed25519, unpadded base64url for SLH-DSA) or `{"err":{"message":"..."}}`. `pact` cryptographically verifies the returned signature before accepting it.

## Offline Multisig Signing (`--offline-sign`, `pact sign`, `pact combine-sigs`)

For high-value mainnet deployments guarded by a `keys-2` or *M*-of-*N* multisig where no single machine holds all private keys, use the offline signing workflow:

1. **Generate unsigned signature bundles** (with a 48-hour Chainweb maximum TTL, `172800` seconds):

```bash
pact deploy --network mainnet --offline-sign
```

For any step requiring keys not held by the current process, `pact deploy` writes unsigned YAML signature files to `deployments/mainnet/pending/`, records an `awaiting` entry in the journal, and reports `waiting`.

2. **Distribute and sign independently** on each signer's air-gapped or local workstation:

```bash
# Signer 1 signs with their keystore key
pact sign deployments/mainnet/pending/treasury-chain-0.yaml --keystore ops-1 > ops1-signed.yaml

# Signer 2 signs with a key file (or their own keystore key)
pact sign deployments/mainnet/pending/treasury-chain-0.yaml --key-file ops2.key > ops2-signed.yaml
```

3. **Combine signatures** into the completed command file:

```bash
pact combine-sigs ops1-signed.yaml ops2-signed.yaml \
  > deployments/mainnet/pending/treasury-chain-0.yaml
```

Both `pact sign` and `pact combine-sigs` output YAML signature data while signatures are still missing, and switch to the complete signed command once every required signer has signed.

4. **Resume and broadcast**:

```bash
pact deploy --network mainnet --offline-sign
```

`pact deploy` validates the collected signatures against the pending command hash, broadcasts the transactions, polls for block inclusion, and advances to the next step.

## Dry-Run Planning & Resumable Journals

Always preview a production rollout with `--dry-run` before sending transactions:

```bash
pact deploy --network testnet --dry-run
# Machine-readable JSON output for CI review comments
pact deploy --network testnet --dry-run --json
```

`--dry-run` probes every chain via `/local` with signature verification disabled, checks for breaking module upgrades, estimates gas via preflight, and reports every step's outcome (`skip`, `would install`, `would upgrade`, `checked after earlier steps land`, or `refused`) without writing to the journal or prompting for passphrases.

### Crash Recovery via the Append-Only Journal

Every live deploy writes an append-only JSON-lines log:
- **Remote networks:** `deployments/<network>/journal.jsonl` (safe to commit to Git—it contains only public request keys, hashes, signed commands, and results, never secrets).
- **Local networks:** `.pact/deployments/<network>/journal.jsonl` (ignored by Git).

Each line records a state transition (`network`, `namespaces`, `plan`, `prepared`, `awaiting`, `sent`, `result`, `refused`). Crucially, `prepared` is flushed to disk **before** `/send` is called. If your laptop loses power or a node times out mid-deploy:

- Re-running `pact deploy --network <name>` reads the journal, sees the in-flight request key, and **polls the network for that exact transaction** rather than submitting a duplicate command.
- If the transaction already landed in a block, the engine records its `result` and continues seamlessly to the remaining steps.
- Only if a command's TTL (`expires`) has passed without ever entering a block will the engine prepare and send a replacement.

## Promoting from Local Devnet to Testnet and Mainnet

A clean promotion pipeline uses the exact same `.pact` files across all three environments in `pact.toml`:

```toml
[networks.local]
chains = "pair"
genesis = "development"
accounts = ["alice", "bob"]
namespace = "free"

[networks.local.signers]
ops-1 = { dev = "alice" }
ops-2 = { dev = "bob" }
ops-3 = { dev = "sender01" }
gas = { dev = "sender00" }

[networks.testnet]
url = "https://api.testnet.chainweb-community.org"
network-id = "testnet06"
chains = [0, 1]
namespace = { principal = "admin" }
gas-payer = { account = "k:<testnet-gas-pub>", signer = "gas" }
gas-price = "0.00000001"

[networks.testnet.signers]
ops-1 = { keystore = "testnet-ops-1" }
ops-2 = { keystore = "testnet-ops-2" }
ops-3 = { keystore = "testnet-ops-3" }
gas = { env = "TESTNET_GAS_KEY", public = "<testnet-gas-pub>" }

[networks.mainnet]
url = "https://api.chainweb-community.org"
network-id = "mainnet01"
chains = "all"
namespace = { principal = "admin" }
gas-payer = { account = "k:<mainnet-gas-pub>", signer = "gas" }
gas-price = "0.00000001"

[networks.mainnet.signers]
ops-1 = { external = "pact-hsm-signer", public = "<mainnet-ops-1-pub>" }
ops-2 = { external = "pact-hsm-signer", public = "<mainnet-ops-2-pub>" }
ops-3 = { keystore = "mainnet-ops-3" }
gas = { env = "MAINNET_GAS_KEY", public = "<mainnet-gas-pub>" }
```

### Recommended Release Checklist

1. **Verify locally:** Run `pact test`, `pact check`, and (if using `@model`) `pact verify`.
2. **Dry-run testnet:** `pact deploy --network testnet --dry-run` to inspect planned installs, upgrades, and gas estimates.
3. **Deploy testnet:** `pact deploy --network testnet` and run end-to-end smoke checks with `pact local` / `pact send`.
4. **Dry-run mainnet:** `pact deploy --network mainnet --dry-run --json` and review the plan artifact.
5. **Deploy mainnet:** `pact deploy --network mainnet --offline-sign`, collect multisig approvals with `pact sign` and `pact combine-sigs`, resume `pact deploy --network mainnet --offline-sign`, and commit `deployments/mainnet/journal.jsonl` to Git.

## Next Steps

- Prove mathematical invariants about your contracts before deployment in [Formal Verification](/pact-guide/formal-verification).
- See every CLI flag for `deploy`, `key`, `sign`, `combine-sigs`, `send`, `local`, and `poll` in [CLI Reference](/reference/cli).
