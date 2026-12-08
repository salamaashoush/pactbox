---
title: "CLI Reference (pact & pactup)"
description: "Complete command and flag reference for all 30 pact CLI subcommands and all 13 pactup version-manager subcommands."
---

# CLI Reference (`pact` & `pactup`)

This reference documents every subcommand and flag implemented in `pact` (`crates/pactbox-cli`) and `pactup` (`crates/pactbox-up`). For Chainweb infrastructure binaries, see [Chainweb Node](/chainweb/node), [Chainweb Miner](/chainweb/miner), and [Chainweb Indexer](/chainweb/indexer).

## `pact` Overview (30 Subcommands)

| Group | Subcommands |
| --- | --- |
| **Execution & Testing** | `pact repl`, `pact run`, `pact test`, `pact check`, `pact fmt`, `pact verify`, `pact builtins`, `pact doc` |
| **Projects, Devnets & Build** | `pact new`, `pact dev`, `pact devnet`, `pact codegen`, `pact build`, `pact zk`, `pact deploy` |
| **Packages** | `pact add`, `pact remove`, `pact update`, `pact vendor` |
| **Network & Accounts** | `pact send`, `pact local`, `pact poll`, `pact account`, `pact server` |
| **Keys & Offline Signing** | `pact keygen`, `pact key`, `pact sign`, `pact combine-sigs`, `pact request` |
| **Editor Integration** | `pact lsp` |

### Shared Session Flags

`pact repl`, `pact run`, `pact test`, and `pact verify` all accept these shared session flags:

| Flag | Values / Default | Description |
| --- | --- | --- |
| `--gas-model <MODEL>` | `free` \| `table` | Select gas accounting model (`free` by default). |
| `--gas-limit <GAS>` | integer | Fail execution once gas exceeds this limit (unmetered when omitted). |
| `--chains <N\|GRAPH>` | `1`, `2`, `3`, `10`, `20` or `singleton`, `pair`, `triangle`, `petersen`, `twenty` | Run on an in-process multi-chain network with per-chain databases and real SPV proofs. |
| `--network-id <ID>` | string (requires `--chains`) | Network ID carried in commands. |
| `--genesis` | boolean (requires `--chains`) | Boot every chain with development genesis (`coin`, `ns`, `sender00`–`sender09`). |
| `--post-quantum` | boolean (requires `--chains`) | Enable `Chainweb33` post-quantum signatures (`SLH-DSA`, `q:` / `x:` principals, `post33` gas) from genesis. |
| `--target <TARGET>` | `kadena`, `kadena-zk`, `midnight`, `zk-circuit` | Compilation/execution target (defaults to `[project].target` in `pact.toml`, or `kadena`). |
| `--prove` | boolean | Generate and verify full BN254 Groth16 proofs during `kadena-zk` execution. |
| `--verify-zkir` | boolean | Verify live ZKIR v3.2 transcripts during `midnight` simulation. |
| `--privacy-audit <POLICY>` | `off` \| `report` \| `fail` | Automatic privacy/taint audit policy on module load. |

---

## Execution, Analysis & Testing

### `pact repl`

Start the interactive Pact 5 REPL with readline history, tab completion, multi-chain support, and inline builtin documentation.

```bash
pact repl [--gas-model free|table] [--gas-limit <GAS>] [--chains 20 --genesis] [--target <TARGET>]
```

Accepts all [Shared Session Flags](#shared-session-flags).

### `pact run`

Run one or more `.repl` or `.pact` files with REPL semantics, each in a fresh session.

```bash
pact run [OPTIONS] <FILES>...
```

| Flag | Description |
| --- | --- |
| `-t`, `--trace` | Print every top-level result prefixed with its file and line location. |
| `-c`, `--coverage` | Write line, branch, and function coverage to `coverage/lcov.info` in each file's directory. |
| *Shared session flags* | `--gas-model`, `--gas-limit`, `--chains`, `--network-id`, `--genesis`, `--post-quantum`, `--target`, `--prove`, `--verify-zkir`, `--privacy-audit`. |

### `pact test`

Discover and execute `.repl` test suites in parallel and optionally orchestrate the project's JS test runner (`vitest` or `rstest`).

```bash
pact test [OPTIONS] [PATHS]... [-- <RUNNER_ARGS>...]
```

| Flag | Default | Description |
| --- | --- | --- |
| `[PATHS]...` | `.` | Files or directories to scan (`FILE:LINE` runs only the test or transaction at that line). |
| `-n`, `--name <TEST>` | repeatable | Run only matching transaction name, `transaction -> label`, or expectation label. |
| `--list` | `false` | List discovered transactions and expectations without executing them. |
| `-f`, `--filter <PATTERN>` | none | Filter files by path substring and tests/transactions by name substring. |
| `-j`, `--jobs <N>` | CPU count | Parallel test workers. |
| `--format <FMT>` | `human` | Output format (`human`, `json`, `jsonl`, `tap`). |
| `--reporter <REP>` | `tree` | Human reporter layout (`tree`, `dot`, `summary`). |
| `--junit <PATH>` | none | Also write JUnit XML report to `<PATH>`. |
| `--fail-fast` | `false` | Stop on the first failing test. |
| `-w`, `--watch` | `false` | Re-run when any script or loaded contract file changes. |
| `-c`, `--coverage` | `false` | Aggregate coverage across all scripts into `coverage/lcov.info`. |
| `--gas-report` | `false` | Report per-test and per-form gas using the table gas model. |
| `--repl` / `--js` | both | Run only `.repl` tests or only the configured JS test runner. |
| `--network <NAME>` | `[test].network` | `pact.toml` network used by JS tests. |
| `--node <URL>` | `[test].node` | Attach JS tests to an already-running devnet URL. |
| `-- <RUNNER_ARGS>...` | none | Extra arguments forwarded verbatim to Vitest or Rstest. |

### `pact check`

Run static syntax checking, native shadowing checks, sound type checking, and target validation without executing code.

```bash
pact check [--target <ID>] [--format human|json] [PATHS]...
```

- `[PATHS]...` defaults to `.` (`.pact` files are checked as programs; other files as REPL scripts).
- `--target <ID>`: `kadena`, `kadena-zk`, `midnight`, or `zk-circuit` (opts into extended syntax when non-`kadena`).
- `--format`: `human` (default) or `json`.

### `pact fmt`

Format `.pact` and `.repl` files in place, or format stdin to stdout when no paths are passed.

```bash
pact fmt [--check] [--width <N>] [--repl] [PATHS]...
```

| Flag | Description |
| --- | --- |
| `--check` | Check formatting without modifying files; exit non-zero if any file differs. |
| `--width <N>` | Target line width column limit. |
| `--repl` | Parse stdin as a REPL script instead of a `.pact` program. |

### `pact verify`

Load files as `pact run` does and formally prove `@model` properties and schema invariants using an SMT solver (`z3` or `cvc5`), replaying every counterexample in the Pact VM.

```bash
pact verify [OPTIONS] <FILES>...
```

| Flag | Default | Description |
| --- | --- | --- |
| `-m`, `--module <NAME>` | all modules | Verify only the named module (repeatable). |
| `--solver <SOLVER>` | `z3` | SMT solver backend (`z3` or `cvc5`). |
| `--solver-path <PATH>` | from `PATH` | Explicit path to the solver binary. |
| `--timeout <MS>` | none | Per-property solver timeout in milliseconds. |
| `--smt-dir <DIR>` | none | Dump generated SMT-LIB2 queries to `<DIR>`. |
| `--no-replay` | `false` | Report solver counterexamples without VM replay verification. |
| `--format <FMT>` | `human` | Output format (`human` or `json`). |

### `pact builtins`

Print all Pact 5 builtin natives along with their arities.

```bash
pact builtins
```

### `pact doc`

Print the full markdown documentation page for any Pact 5 or REPL builtin (identical to the [Pact 5 Builtins Reference](/reference/pact-builtins/)).

```bash
pact doc <NATIVE>
```

---

## Projects, Devnets, Codegen, Multi-Target & ZK

### `pact new`

Scaffold a new Pact contracts or full-stack dApp project with `pact.toml`, contracts, tests, and optional frontend app.

```bash
pact new <NAME> [OPTIONS]
```

| Flag | Description |
| --- | --- |
| `--app` / `--contracts` | Scaffold contracts + web app, or contracts only. |
| `-t`, `--template <TPL>` | Starter template: `todo`, `token`, `nft`, `escrow`, `crowdfund`, `multisig`, or `amm`. |
| `--framework <FW>` | Frontend framework (implies `--app`): `react`, `vanilla`, or `next`. |
| `--bundler <BUNDLER>` | Bundler (implies `--app`; not valid with `next`): `vite` or `rsbuild`. |
| `--test <RUNNER>` | JS test runner for app projects: `vitest`, `rstest`, or `none`. |
| `--pm <PM>` | Package manager: `npm`, `pnpm`, `yarn`, or `bun`. |
| `--force` | Allow writing into an existing directory without overwriting existing files. |
| `--no-install` / `--no-git` | Skip package installation or `git init`. |
| `-y`, `--yes` | Accept defaults for all prompts non-interactively. |

### `pact dev`

Start the project's local Chainweb network from `pact.toml`, deploy contracts, regenerate TypeScript bindings, and watch for changes to redeploy automatically.

```bash
pact dev [--network <NAME>] [--port <PORT>] [--indexer | --no-indexer] [--logs] [--parent-pid <PID>]
```

### `pact devnet`

Manage standalone or detached local Chainweb devnet instances (20 chains, development genesis, mainnet prelude, and GraphQL/REST indexer enabled by default) as well as local Midnight Docker Compose stacks.

| Subcommand | Key Flags & Purpose |
| --- | --- |
| `pact devnet start` | `--name <INSTANCE>` (default `default`), `--network <NAME>`, `--chains <N\|GRAPH>`, `--network-id <ID>`, `--port <PORT>` (`1848`), `--mining on-demand\|manual`, `--post-quantum`, `--evm` (98-chain Revolution devnet with `/evm/<chain>`), `--indexer` / `--no-indexer`, `--no-prelude`, `--persist`, `--fresh`, `-d`/`--detach`, `-q`/`--quiet`. |
| `pact devnet stop` | `--name <INSTANCE>` or `--all`. Preserves saved config and persisted state. |
| `pact devnet restart` | `--name <INSTANCE>`. Restarts with saved configuration. |
| `pact devnet status` | `--name <INSTANCE>`, `--json`. Prints endpoints, live heights, and indexer status. |
| `pact devnet list` | Lists all configured devnet instances and running state. |
| `pact devnet logs` | `--name <INSTANCE>`, `-n`/`--lines <N>` (`50`), `-f`/`--follow`. |
| `pact devnet reset` | `--name <INSTANCE>`, `--start` (wipe persisted state, index, and logs, optionally restart detached). |
| `pact devnet accounts` | `--network <NAME>`. Prints funded genesis (`sender00`–`sender09`) and project dev accounts. |
| `pact devnet mine [COUNT]` | Mines `[COUNT]` (default `1`) lockstep block rounds via `POST /make-blocks` (`--chain`, `--name`, `--url`). |
| `pact devnet snapshot` | Takes an in-memory snapshot via `POST /dev/snapshot` (`--name`, `--url`). |
| `pact devnet revert <ID>` | Reverts the devnet to snapshot `<ID>` via `POST /dev/revert` (`--name`, `--url`). |
| `pact devnet time` | `--advance <SECONDS>` or `--set <MICROS>` via `POST /dev/time` (`--name`, `--url`). |
| `pact devnet midnight <SUB>` | Manage local Midnight Docker Compose stack: `start` (`--name`, `--node-port` `9944`, `--indexer-port` `8088`, `--proof-server-port` `6300`, `--node-image`, `--indexer-image`, `--proof-server-image`, `--foreground`), `stop`, `status` (`--json`), `logs` (`[SERVICE]`, `-n`, `-f`), `reset`. |

### `pact codegen`

Generate strictly typed TypeScript descriptors from the project's modules and `[codegen].modules`.

```bash
pact codegen [--out <DIR>] [--check] [--declared-only] [--runtime wasm|node]
```

### `pact build`

Compile a `.pact` file for a target (`kadena`, `kadena-zk`, `midnight`, or `zk-circuit`) and emit target artifacts.

```bash
pact build <FILE> [--target <TARGET>] [-o|--out <DIR>] [--json]
```

### `pact zk`

Compile, set up, prove, verify, and audit BN254 Groth16 zero-knowledge circuits defined with `@model [(zk)]` functions.

| Subcommand | Flags & Purpose |
| --- | --- |
| `pact zk compile <FILE>` | `[--fn <NAME>] [-o|--out <DIR>]` — Lower `@model [(zk)]` functions to `CircuitIr`, ACIR JSON, and R1CS stats. |
| `pact zk setup <FILE>` | `[--fn <NAME>] [-o|--out <DIR>]` (default `artifacts`) — Generate `.pk.bin`, `.vk.bin`, `.vk-hash`, and a hardened pure-Pact `-verifier.pact` module. |
| `pact zk prove <FILE>` | `--fn <NAME> --pk <PATH> --public <JSON> --witness <JSON> [-o|--out <PATH>]` — Generate a BN254 Groth16 proof JSON bundle. |
| `pact zk verify` | `--vk <PATH> --proof <PATH>` — Verify a compressed BN254 Groth16 proof against `.vk.bin`. |
| `pact zk audit <FILE>` | `[--fn <NAME>] [--solver auto|cvc5|z3] [--smtlib]` — Run compositional Picus SMT uniqueness auditing (`UNIQUE` / `UNDERCONSTRAINED` / `UNKNOWN`). |

### `pact deploy`

Deploy or upgrade the project on a network from `pact.toml` using a resumable journal.

```bash
pact deploy [--network <NAME>] [--dry-run] [--json] [PLAN_OPTIONS]
```

| Flag | Description |
| --- | --- |
| `--network <NAME>` | Target network in `pact.toml` (required if more than one network is defined). |
| `--dry-run` | Probe chain state and preflight every step without submitting transactions. |
| `--json` | Emit deployment report as JSON. |
| `--accept-namespace-change` | Allow redefining an existing principal namespace whose user guard differs. |
| `--rerun <STEP>` | Re-run a `when = "once"` deploy step even if previously recorded (repeatable). |
| `--accept-breaking <MODULE>` | Permit an upgrade that breaks existing callers (repeatable). |
| `--offline-sign` | Write unsigned signature data for missing keys into `deployments/<network>/pending/` for `pact sign`. |

---

## Packages

### `pact add`

Add a local path, pinned git repository, or on-chain module dependency to `pact.toml` and lock it in `pact.lock`.

```bash
pact add <NAME> --path <DIR>
pact add <NAME> --git <URL> (--rev <COMMIT> | --tag <TAG>) [--path <SUBDIR>]
pact add <NAME> --chain <NETWORK> --module <NS.MOD> [--module <NS.MOD>...]
```

### `pact remove`

Remove a dependency from `pact.toml` and `pact.lock`.

```bash
pact remove <NAME>
```

### `pact update`

Re-resolve dependencies from `pact.toml` and rewrite `pact.lock` (all dependencies if no names are given).

```bash
pact update [NAMES]...
```

### `pact vendor`

Copy all resolved dependencies into `vendor/`, which `pact` then reads offline without network access.

```bash
pact vendor
```

---

## Network Commands, Accounts & Server

### `pact send`

Build and submit a signed command from a request YAML file to a network or local devnet; prints its request key.

```bash
pact send <REQUEST_YAML> [--network <NAME>] [--devnet [INSTANCE]]
```

### `pact local`

Execute a command from a request YAML file against `/local` without committing state.

```bash
pact local <REQUEST_YAML> [--preflight] [--network <NAME>] [--devnet [INSTANCE]]
```

### `pact poll`

Poll a network or devnet for the results of one or more request keys on a chain.

```bash
pact poll --chain <CHAIN> [--network <NAME>] [--devnet [INSTANCE]] <KEYS>...
```

### `pact account`

Inspect balances, create accounts, transfer KDA (single-chain and cross-chain SPV with `--resume`), and fund testing accounts. All subcommands accept `--network <NAME>` (default `development`), `--devnet [INSTANCE]`, `--url <URL>`, and `--json`.

| Subcommand | Flags & Purpose |
| --- | --- |
| `pact account balance <ACCOUNT>` | `[--chains 0,1,...]` — Show balances and guards across chains. |
| `pact account create <ACCOUNT>` | `--chain <C> [--guard-key <KEY>...] [--payer <ACCT>] [--key <NAME> \| --secret-env <VAR>]` — Create an account on chain `<C>`. |
| `pact account transfer <FROM> <TO> <AMOUNT>` | `--chain <C> [--to-chain <D>] [--to-guard-key <KEY>...] [--resume <STATE>] [--key <NAME> \| --secret-env <VAR>]` — Transfer coin on one chain or across chains with automatic SPV completion. |
| `pact account fund <ACCOUNT> [AMOUNT]` | `--chain <C> [--guard-key <KEY>...] [--from <ACCT>] [--key <NAME> \| --secret-env <VAR>]` — Fund an account (default `100.0` KDA) from devnet genesis, testnet faucet, or `--from`. |

### `pact server`

Serve either a single-chain Pact HTTP API (`/send`, `/local`, `/poll`, `/listen`) from a YAML config file, or a full multi-chain Chainweb Service API with `--chains`.

```bash
# Single-chain Pact server (reference YAML config: port, persistDir, logDir, gasLimit)
pact server server.yaml

# Multi-chain Chainweb Service API
pact server --chains [N|GRAPH] [OPTIONS]
```

| Flag (with `--chains`) | Default | Description |
| --- | --- | --- |
| `--chains [N\|GRAPH]` | `20` | Chain count (`1`, `2`, `3`, `10`, `20`) or graph (`singleton`, `pair`, `triangle`, `petersen`, `twenty`). |
| `--network-id <ID>` | `development` | Network ID carried in routes and commands. |
| `--genesis` | `false` | Boot with development genesis (`coin`, `ns`, `sender00`–`sender09`). |
| `--post-quantum` | `false` | Enable `Chainweb33` post-quantum signatures from genesis. |
| `--mining <MODE>` | `on-demand` | `on-demand` (50 ms batch + 5 confirmations) or `manual` (`POST /make-blocks`). |
| `--port <PORT>` | `1848` | Listen port on `127.0.0.1`. |
| `--miner-account <ACCT>` | none | Coin rewards account (requires `--miner-key`). |
| `--miner-key <KEY>` | repeatable | Public key guarding `--miner-account`. |
| `--indexer <FILE>` | none | Embed SQLite indexer and serve `/graphql` + `chainweb-data` REST routes. |
| `--persist-dir <DIR>` | none | Persist each chain's Pact SQLite database (`chain-<id>.sqlite`). |
| `--no-header-stream` | `false` | Disable SSE `/header/updates` and `/block/updates` streams. |

---

## Keys, Offline Signing & LSP

### `pact keygen`

Generate a fresh keypair (Ed25519 or post-quantum SLH-DSA) in YAML or JSON.

```bash
pact keygen [--scheme ED25519|SLH-DSA-SHA2-128s|SLH-DSA-SHA2-192s|SLH-DSA-SHA2-256s] [--json]
```

### `pact key`

Manage keys sealed under a passphrase in the user's keystore (`$PACT_HOME` / OS config directory), with optional OS keychain integration.

| Subcommand | Description |
| --- | --- |
| `pact key new <NAME> [--scheme <SCHEME>]` | Generate a key (`ED25519`, `SLH-DSA-SHA2-128s`, `-192s`, or `-256s`) and seal it under a passphrase. |
| `pact key import <NAME> <FILE>` | Seal an existing `pact keygen` YAML key or `kadena-cli` plain Ed25519 key into the keystore. |
| `pact key list` | List keystore key names and their keyset public keys (`q` prefix for SLH-DSA). |
| `pact key export <NAME> [--secret]` | Print public key, or secret hex after verifying the passphrase. |
| `pact key remove <NAME>` | Delete a key from the keystore and forget any OS keychain entry. |
| `pact key unlock <NAME>` | Verify passphrase and cache it in the OS keychain for non-interactive deploys. |
| `pact key lock <NAME>` | Forget the key's cached passphrase from the OS keychain. |

### `pact request`

Build a signed command JSON (`/send` batch or `/local` single command) or unsigned offline-signing YAML from a request YAML file.

```bash
pact request <REQUEST_YAML> [-l|--local | -u|--unsigned]
```

### `pact sign`

Add signatures to unsigned signature-data YAML (from `pact request --unsigned` or `pact deploy --offline-sign`).

```bash
pact sign <FILE> [--key-file <FILE>...] [--keystore <NAME>...]
```

### `pact combine-sigs`

Merge multiple partially signed copies of the same command's signature-data YAML into one combined signed payload.

```bash
pact combine-sigs <FILES>...
```

### `pact lsp`

Run the Pact 5 Language Server Protocol daemon over stdin/stdout (diagnostics, hover docs, completions, go-to-definition, formatting, and workspace package resolution).

```bash
pact lsp
```

---

## `pactup` Reference (17 Subcommands)

`pactup` installs, SHA-256 verifies (`SHA256SUMS`), updates, and switches release versions of all four PactBox runtime binaries: `pact`, `chainweb-node`, `pactbox-chainweb-miner`, and `pactbox-chainweb-indexer` (plus self-management of `pactup` itself).

Install `pactup` and all binaries in one shot via the interactive wizard:

```bash
# macOS & Linux
curl --proto '=https' --tlsv1.2 -sSf https://salamaashoush.github.io/pactbox/install.sh | sh

# Windows (PowerShell)
irm https://salamaashoush.github.io/pactbox/install.ps1 | iex
```

### Global Flag

| Flag | Default | Description |
| --- | --- | --- |
| `--tool <TOOL>` | `pact` | Managed binary: `pact`, `chainweb-node` (`node`), `pactbox-chainweb-miner` (`miner`), `pactbox-chainweb-indexer` (`indexer`), or `all`. |

### All 17 `pactup` Subcommands

| Subcommand | Syntax | Description |
| --- | --- | --- |
| `init` (`setup`) | `pactup init [-y] [--profile complete\|minimal] [--tools <LIST>] [--version <VER>] [--no-modify-path] [--no-use-on-cd] [--shell <SHELL>]` | Run the interactive PactBox setup wizard (installs `pactup` into `~/.pactup/bin`, downloads & verifies selected binaries, writes `~/.pactup/env`, and configures shell profiles). |
| `install` | `pactup install [VERSION] [--all]` | Download, verify `SHA256SUMS`, and install a version (`0.1.0`, `latest`, or auto-discovered from `pact.toml` / `.pact-version` / `.pactrc` / `package.json`). Uses the unified `pactbox-<target>` bundle when installing multiple tools. |
| `update` (`upgrade`) | `pactup update [--all] [--no-self-update]` | Update all installed PactBox binaries (or all four with `--all`) and self-update `pactup` to the latest release. |
| `show` (`status`) | `pactup show` | Display host target, `pactup` version, store path, `PATH` status, discovered project pin, and installed/active versions of all four binaries. |
| `use` | `pactup use [VERSION] [--all] [--silent-if-unchanged]` | Activate an installed version or alias (or auto-discover from project files). |
| `default` | `pactup default <VERSION> [--all]` | Set the `default` alias to an installed version and activate it. |
| `alias` | `pactup alias <VERSION> <NAME>` | Create a named alias pointing to an installed version. |
| `unalias` | `pactup unalias <NAME>` | Remove a named alias. |
| `ls` | `pactup ls [--all]` | List locally installed versions, active marker (`*`), and aliases. |
| `ls-remote` | `pactup ls-remote` | List available GitHub releases. |
| `current` | `pactup current` | Print the currently active version (or `none`). |
| `which` | `pactup which` | Print the filesystem path to the active tool binary. |
| `exec` | `pactup exec [--using <VER>] [-- <ARGS>...]` | Run a specific installed version of the tool without changing the active symlink. |
| `env` | `pactup env [--shell <SHELL>] [--use-on-cd]` | Print shell `PATH` setup script and optional `cd` hook that auto-runs `pactup use --silent-if-unchanged`. |
| `uninstall` | `pactup uninstall <VERSION> [--all]` | Remove a locally installed version. |
| `self` | `pactup self update [VERSION]` / `pactup self uninstall [-y]` | Self-update `pactup` from GitHub Releases, or remove `~/.pactup` and clean managed shell profile blocks. |
| `completions` | `pactup completions <SHELL>` | Print shell completion definitions (`bash`, `zsh`, `fish`, `pwsh`). |

```bash
# Example: run the interactive wizard or update every PactBox binary in one command
pactup init
pactup show
pactup update
```

## Related Guides

- [Manifest Schema (`pact.toml`)](/reference/manifest) — Configure projects, networks, signers, and deploy steps.
- [Installation & Editor Setup](/getting-started/installation) — Install `pactup` and configure `pact lsp`.
- [Pact 5 Builtins Reference](/reference/pact-builtins/) — Browse all 199 Pact 5 and REPL builtins.
