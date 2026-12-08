# Contributing to PactBox

Thank you for your interest in contributing to **PactBox**.

## Development Environment

- **Rust**: 1.97.0+ (pinned in `rust-toolchain.toml`, Rust 2024 edition)
- **Just**: command runner (`just --list`)
- **Bun / Node.js 22+**: for the documentation site (`site/`), Playground (`playground/`), and `@pactbox/*` JS packages
- **Optional tools**:
  - `wasm-pack` for browser/WASM targets
  - `cargo-deny` for `just deps-check`
  - `z3` (or `cvc5`) for `pactbox-verify` tests

## Verification Gates

Run the relevant checks locally before opening a pull request:

```bash
# Core Rust gate: formatting, clippy (-D warnings), and full workspace tests
just ready

# Documentation site: regenerate 199 Pact 5 builtins, typecheck, link/parity check, and build
just docs-check

# Dependency source and duplicate license/version checks
just deps-check
```

Additional targeted gates when modifying specific subsystems:

- **Pact 5 compiler/VM behavior**: `just conformance` (requires the Pact 5.4.1 reference binary)
- **Runtime WASM/Node SDK**: `just runtime-check` (keeps `@pactbox/wasm` under the 307,200-byte gzipped budget)
- **Toolchain WASM/Node SDK**: `just toolchain-check`
- **Wallets & React UI**: `just wallets-check`
- **Test runners & Bundler plugins**: `just test-packages-check`, `just unplugin-check`, `just secrets-check`
- **Starter templates**: `just templates-check`
- **WASM targets**: `just wasm-check`

## Architecture & Design Principles

- Read [docs/architecture.md](docs/architecture.md) for the crate layout and design invariants.
- **Parity is observable behavior**: match Pact 5 and Chainweb wire formats, gas, errors, and state transitions without copying Haskell internal data structures.
- **Determinism on consensus paths**: never iterate a `HashMap`, use floating-point math, or depend on platform-sized integers (`usize`/`isize`) on any consensus or VM execution path.
- **Generated files**: regenerate `.d.ts` files (`UPDATE_SNAPSHOTS=1 cargo test -p pactbox-bindings --features toolchain --test dts`) and builtin reference docs (`just docs-generate`) from their generators rather than editing generated output by hand.

## Pull Request Guidelines

- Keep pull requests focused and small with clear, conventional commit messages (`feat(...)`, `fix(...)`, `docs(...)`, `refactor(...)`, `test(...)`).
- Add regression tests for every bug fix and new feature.
- Update documentation in `site/docs/` when adding or changing CLI flags, `pact.toml` fields, SDK exports, or Chainweb metrics/config.
- All contributions are licensed under the repository's `BSD-3-Clause` license.

## Independence & Trademarks

PactBox is an independent open-source project and is not affiliated with, endorsed by, or sponsored by Kadena LLC. "Kadena", "Chainweb", and "Pact" are trademarks of their respective owners and are used strictly to describe language, protocol, and network compatibility.
