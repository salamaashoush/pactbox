---
title: Installation & Editor Setup
description: Install pact and Chainweb binaries with pactup, scaffold via npx create-pactbox-app, build from source with Cargo, configure Z3/cvc5 for formal verification, and set up VS Code or Zed with pact lsp.
---

# Installation & Editor Setup

You can adopt PactBox through four installation paths depending on your workflow:

1. **Homebrew** — `brew install salamaashoush/tap/pactbox` (installs `pact`, `pactup`, `chainweb-node`, `pactbox-chainweb-miner`, and `pactbox-chainweb-indexer` on macOS and Linux).
2. **`pactup`** — the Rust version manager for `pact`, `chainweb-node`, and `pactbox-chainweb-miner` (side-by-side versions and per-project pinning).
3. **`npx create-pactbox-app`** — zero-global-install scaffolding for JavaScript and TypeScript teams (bundles the native toolchain via `@pactbox/toolchain`).
4. **Cargo / crates.io** — `cargo install pactbox-cli` or from source for contributors and custom feature flags such as embedded `reth` EVM execution.

## Homebrew (macOS & Linux)

Install all five PactBox binaries (`pact`, `pactup`, `chainweb-node`, `pactbox-chainweb-miner`, and `pactbox-chainweb-indexer`) in one step from the tap:

```bash
brew install salamaashoush/tap/pactbox
pact --version
```

## Option 1: Install with `pactup` (Version Manager)

`pactup` downloads prebuilt release archives from GitHub (`salamaashoush/pactbox`), verifies every download against `SHA256SUMS`, and manages side-by-side versions for three tools via `--tool`:

- `pact` (default)
- `chainweb-node`
- `pactbox-chainweb-miner` (alias: `chainweb-miner`)

Prebuilt binaries are published for five targets:

| OS | Architecture | Target Triple |
| --- | --- | --- |
| macOS | Apple Silicon | `aarch64-apple-darwin` |
| macOS | Intel | `x86_64-apple-darwin` |
| Linux | x86_64 (glibc) | `x86_64-unknown-linux-gnu` |
| Linux | ARM64 (glibc) | `aarch64-unknown-linux-gnu` |
| Windows | x86_64 (MSVC) | `x86_64-pc-windows-msvc` |

### Install `pactup` and `pact`

Once `pactup` is on your `PATH` (either from a GitHub release archive or built via `cargo install --path crates/pactbox-up`), install the latest `pact` release and wire your shell environment:

```bash
# Install the latest stable pact release (sets it as default on first install)
pactup install latest

# Verify the installation
pact --version
```

Add `pactup`'s shim directory to your shell profile — and optionally enable automatic version switching whenever you `cd` into a project:

```bash
# Bash (~/.bashrc)
eval "$(pactup env --shell bash --use-on-cd)"

# Zsh (~/.zshrc)
eval "$(pactup env --shell zsh --use-on-cd)"

# Fish (~/.config/fish/config.fish)
pactup env --shell fish --use-on-cd | source

# PowerShell ($PROFILE)
pactup env --shell pwsh --use-on-cd | Invoke-Expression
```

You can also generate shell tab-completions with `pactup completions <bash|zsh|fish|pwsh>`.

### Common `pactup` Commands

| Command | Description |
| --- | --- |
| `pactup install [version]` | Download, SHA-256 verify, and install a version (`0.1.0`, `latest`, or auto-discovered from the current project). |
| `pactup use [version]` | Activate an installed version or alias (reads project version files if omitted). |
| `pactup default <version>` | Set the `default` alias and activate it. |
| `pactup alias <version> <name>` | Create a named alias pointing to an installed version (`unalias <name>` removes it). |
| `pactup ls` / `pactup ls-remote` | List locally installed versions and aliases, or available GitHub releases. |
| `pactup current` / `pactup which` | Print the active version or its resolved binary path. |
| `pactup exec [--using <ver>] -- <args>` | Run a specific version without changing the global active version. |
| `pactup --tool chainweb-node install latest` | Manage `chainweb-node` or `pactbox-chainweb-miner` with the same subcommands. |
| `pactup uninstall <version>` | Remove an installed version from the local store. |

### Project Version Pinning & Discovery Order

When you run `pactup install`, `pactup use`, `pactup exec`, or `cd` into a directory with `--use-on-cd`, `pactup` walks up the directory tree and stops at the first pin it finds in this exact priority order:

1. **`pact.toml`** — `[toolchain]` table, `pact` key:
   ```toml
   [toolchain]
   pact = "0.1.0"
   ```
2. **`.pact-version`** — first non-empty, non-`#` comment line (for example, `0.1.0`).
3. **`.pactrc`** — first non-empty, non-`#` comment line.
4. **`package.json`** — `engines.pact` string field:
   ```json
   {
     "engines": {
       "pact": "0.1.0"
     }
   }
   ```

:::warning Rust Toolchain Versions Only (No Legacy Haskell Pact 4.x / 5.x)
`pactup` intentionally rejects major versions `4` and `5` (such as `4.13.0` or `5.4.1`) with an explicit error. Those version numbers belong to legacy Haskell Pact binaries; PactBox uses its own semantic version line (starting at `0.1.0`, while targeting Pact 5 semantics). If you specifically need archived Haskell binaries, use the archived `kadena-community/pactup`.
:::

## Option 2: Zero-Install JS/TS Scaffolding

If you already have Node.js (or Bun/pnpm/Yarn) and want to create a full-stack dApp immediately without installing global binaries, run:

```bash
npx create-pactbox-app my-todo
# or with Bun / pnpm:
bunx create-pactbox-app my-todo
pnpm dlx create-pactbox-app my-todo
```

`create-pactbox-app` delegates directly to `pact new` inside `@pactbox/toolchain` (which ships native Node bindings for the Rust CLI) and defaults to `--app`. It accepts every `pact new` flag (`--template`, `--framework`, `--bundler`, `--test`, `--pm`, `--contracts`, `--no-install`, `--no-git`, `--force`, `-y`/`--yes`).

## Option 3: Build from Source with Cargo

Building from source requires **Rust 1.97.0 or newer** (`rust-version = "1.97.0"`, Rust 2024 edition).

```bash
git clone https://github.com/salamaashoush/pactbox.git
cd pactbox

# Install the `pact` CLI (includes REPL, test runner, formatter, verifier, devnet, LSP)
cargo install --path crates/pactbox-cli

# Optionally install pactup, the Chainweb node, miner, and indexer
cargo install --path crates/pactbox-up
cargo install --path crates/pactbox-chainweb-node
cargo install --path crates/pactbox-chainweb-miner
cargo install --path crates/pactbox-chainweb-indexer
```

:::tip Browser WASM Packages Require WebAssembly SIMD128
Every `wasm32` build in PactBox enables `simd128` (configured in `.cargo/config.toml`), which halves SHA-256 cost for post-quantum SLH-DSA in the browser. All evergreen browsers (Chrome, Firefox, Edge, Safari 16.4+) support WebAssembly SIMD.
:::

## Optional: SMT Solvers for Formal Verification (`pact verify`)

`pact verify` proves `@model` properties and schema invariants by translating Pact 5 IR to SMT-LIB2 and invoking an external solver — **Z3** (default) or **cvc5** — then replaying any counterexample directly in the Rust VM.

Install Z3 (recommended) or cvc5 so it is available on `PATH`:

```bash
# macOS (Homebrew)
brew install z3
# Optional alternative solver:
brew install cvc5

# Ubuntu / Debian
sudo apt-get install z3

# Verify that pact can find Z3
pact verify --help
```

If a solver is installed outside `PATH`, pass `--solver z3 --solver-path /path/to/z3` (or `--solver cvc5`). See [Formal Verification (@model)](/pact-guide/formal-verification) for details.

## Formatting with `pact fmt`

`pact fmt` formats `.pact` programs and `.repl` scripts in place, or formats `stdin` to `stdout` when given no paths:

```bash
# Format every .pact and .repl file under the project
pact fmt .

# CI check mode: list unformatted files and exit non-zero without editing
pact fmt --check .

# Customize target line width or format a REPL snippet from stdin
pact fmt --width 100 pact/my-todo.pact
cat script.repl | pact fmt --repl
```

## Editor Setup (`pact lsp`)

`pact lsp` implements the Language Server Protocol over `stdin`/`stdout` using the exact same lossless parser, lowering pass, and sound type checker as `pact check`. It delivers real-time diagnostics, semantic highlighting (distinguishing capabilities, `@event`/`@managed` modifiers, tables, keysets, natives, and docstrings), completion, hover docs, go-to-definition, formatting, inlay hints, and runnable code lenses.

### Visual Studio Code

The VS Code extension lives in `editors/vscode/` and automatically discovers `pact` on `PATH` or in `~/.cargo/bin`:

```bash
cd editors/vscode
npm install
npm run compile
npx @vscode/vsce package --allow-missing-repository --skip-license
code --install-extension pact-0.1.0.vsix
```

Beyond the core LSP features, the VS Code extension adds:

- **Test Explorer** integration backed by `pact test FILE:LINE` and `pact test --list --format json`, with inline coverage gutter markers.
- **Verification view** for running `pact verify` on modules with `@model` specs.
- **Interactive REPL terminal** fed directly from editor selections.
- Workspace settings under `pact.server.path`, `pact.lints.*`, `pact.inlayHints.*`, `pact.codeLens.*`, and `pact.verify.*`.

### Zed

The Zed extension lives in `editors/zed/` and pairs `pact lsp` with the dedicated `editors/tree-sitter-pact` grammar (providing instant syntax highlighting, indentation, code outlines, text objects, and runnable gutter buttons for `.repl` transactions and expectations).

1. Open Zed and run **zed: install dev extension**, selecting the `editors/zed` directory.
2. Zed resolves `pact` in order: `lsp.pact.binary.path` in Zed settings, then `pact` on `PATH`, or downloads the latest release automatically.
3. Configure server options in Zed's `settings.json`:

```json
{
  "lsp": {
    "pact": {
      "binary": {
        "path": "pact",
        "arguments": ["lsp"]
      }
    }
  }
}
```

### Other Editors (Neovim, Helix, Emacs)

Any LSP-capable editor can launch `pact lsp` directly for `.pact` and `.repl` files over stdio, with zero extra flags required.

## Next Steps

Ready to build? Follow the [60-Second Quickstart](/getting-started/quickstart) to scaffold, test, run, and deploy a full-stack Pact 5 application.
