---
title: 7 Full-Stack Starters
description: Deep dive into all seven built-in starter templates (todo, token, nft, escrow, crowdfund, multisig, amm), framework/bundler/test-runner combinations, and the zero-drift architecture shared with the Browser Playground.
---

# 7 Full-Stack Starters

`kadena-rs` ships **seven production-shaped starter templates** covering the major smart-contract patterns on Kadena: CRUD with capabilities, fungible tokens with cross-chain SPV, Marmalade v2 NFTs, multi-step `defpact` escrows, time-locked DeFi vaults, M-of-N DAO treasuries, and constant-product AMMs.

Every starter includes:
- a commented, idiomatic **Pact 5 contract** (`pact/<name>.pact`),
- a **native `.repl` test suite** (`pact/<name>.repl`),
- a **TypeScript integration test suite** (`tests/<name>.test.ts`) using Vitest or Rstest,
- a **full React dApp UI** (`src/dapp/AppView.tsx`) wired to typed codegen and wallet adapters, and
- a ready-to-run **`pact.toml`** manifest.

## Starter Matrix

| Template (`--template`) | Title | Default Name | Pact Patterns Demonstrated | Extra Dependencies / Codegen |
| --- | --- | --- | --- | --- |
| `todo` | Todo List | `todos` | Principal validation (`validate-principal`), per-row `OWNER` capability, `@event` emissions, soft deletes, module upgrades | `coin` |
| `token` | Fungible Token (KIP-5) | `token` | `implements fungible-v2` & `fungible-xchain-v1`, `@managed` `TRANSFER` & `TRANSFER_XCHAIN`, `MINTER`, `BURN`, `ROTATE`, 2-step cross-chain `defpact` | `coin` |
| `nft` | Marmalade v2 NFTs | `nft_studio` | Real `marmalade-v2` package dependency, `kip.token-policy-v2`, collection & 1-of-1 NFT minting, capability-guarded escrow marketplace with secondary royalties | `marmalade-v2` git dep + `coin`, `marmalade-v2.ledger`, `policy-manager`, `collection-policy-v1`, `royalty-policy-v1` |
| `escrow` | Defpact Escrow | `escrow` | Two-step `defpact` with `step-with-rollback`, capability-guarded KDA vault (`create-capability-guard`), buyer release (step 1), time-locked refund rollback (step 0) | `coin` |
| `crowdfund` | Crowdfunding Vault | `crowdfund` | Time-locked KDA vault (`block-time` deadlines), cumulative pledges, goal-met creator claim, expired underfunded backer refunds | `coin` |
| `multisig` | Multisig Treasury | `treasury` | M-of-N DAO governance, per-vault deterministic `c:` capability-guard accounts, proposal submission, approvals, revocations, threshold execution | `coin` |
| `amm` | Constant-Product AMM | `dex_pool` | `x * y = k` DEX pool pairing real KDA (`coin`) with demo `PUSD` token, 0.3% LP fees, slippage checks, LP share mint/burn accounting | `coin` |

## Detailed Walkthrough of Each Starter

### 1. `todo` — Per-Account On-Chain Todo List
- **Best for**: First-time Pact developers learning modules, schemas, tables, guards, and frontend codegen.
- **Contract highlights**: Uses composite row keys (`owner:id`), enforces `(validate-principal guard owner)` so nobody can squat another account's namespace, and protects every mutation (`create-todo`, `toggle-todo`, `rename-todo`, `remove-todo`) behind `(with-capability (OWNER owner id) ...)`.
- **Unique shell option**: The only template that also ships a **Vanilla TypeScript** (`--framework vanilla`) frontend in addition to React and Next.js.

### 2. `token` — KIP-5 Fungible Token with Cross-Chain SPV
- **Best for**: Launching a KIP-5 compliant token across Chainweb's multi-chain topology.
- **Contract highlights**: Implements both `fungible-v2` and `fungible-xchain-v1` with 12-decimal precision, `TRANSFER-mgr` linear allowance management, `TRANSFER_XCHAIN-mgr` one-shot cross-chain caps, `MINTER` / `BURN` supply tracking, and a full `defpact transfer-crosschain` that burns on the source chain, calls `(yield ... target-chain)`, and resumes to mint on the target chain.
- **REPL test**: Boots `(env-chains 2 true)` to execute and verify an end-to-end cross-chain transfer from chain 0 to chain 1.

### 3. `nft` — Marmalade v2 NFT Studio & Marketplace
- **Best for**: Building real NFT collections and fixed-price marketplaces on Kadena's Marmalade v2 standard.
- **Package dependency**: Declares a real `[dependencies]` entry in `pact.toml`:
  ```toml
  [dependencies]
  marmalade-v2 = { git = "https://github.com/salamaashoush/marmalade", tag = "v2.0.0-pact.1", path = "pact" }
  ```
  When you run `pact new my-nfts --app --template nft`, the CLI automatically resolves and writes `pact.lock`, loads `marmalade-v2` into `[networks.local].packages`, and runs `pact codegen` for your contract plus `marmalade-v2.ledger`, `policy-manager`, `collection-policy-v1`, and `royalty-policy-v1`.
- **Contract highlights**: Applies concrete Marmalade v2 policies (`non-fungible-policy`, `collection-policy`, `non-updatable-uri-policy`), computes deterministic token and collection IDs, and escrows listed NFTs behind per-token `(create-capability-guard (MARKET_ESCROW token-id))` accounts with creator royalty payouts (capped at 25%).

### 4. `escrow` — Two-Step `defpact` KDA Escrow
- **Best for**: Understanding multi-step `defpact` state machines, `step-with-rollback`, and time-locked tests.
- **Contract highlights**: Step 0 locks buyer KDA in a module-controlled `c:` vault (`(create-principal (create-capability-guard (ESCROW_VAULT)))`). Step 1 lets the buyer release KDA to the seller (`continue-pact 1`). If the deadline passes without delivery, rolling back step 0 (`continue-pact 0 true`) refunds the buyer.
- **Testing highlights**: Both `pact/<name>.repl` and `tests/<name>.test.ts` demonstrate advancing chain time (`time.advance(120)` in Vitest/Rstest) to test pre-deadline rejection and post-deadline rollback.

### 5. `crowdfund` — Time-Locked Crowdfunding Vault
- **Best for**: DeFi protocols with deadline state machines and multi-user escrow accounting.
- **Contract highlights**: Holds real KDA in a single module capability-guarded vault (`VAULT`), tracks cumulative per-backer pledges in a composite-key table, allows the creator (`CREATOR_AUTH`) to claim once `raised >= goal`, and lets individual backers (`BACKER_AUTH`) reclaim full refunds if `block-time >= deadline` and the goal was missed.

### 6. `multisig` — M-of-N DAO Treasury
- **Best for**: Treasury management, protocol governance, and per-entity deterministic vaults.
- **Contract highlights**: Each treasury vault gets its own isolated KDA coin principal derived from `(create-capability-guard (TREASURY_VAULT vault-id))`. Owners authorize via `OWNER_AUTH` to propose payouts, approve, revoke approvals, and execute KDA transfers once `approvals >= threshold`.

### 7. `amm` — Constant-Product (`x * y = k`) DEX Pool
- **Best for**: DeFi AMMs, decimal precision accounting, and dual-asset custody.
- **Contract highlights**: Pairs native KDA (held in a `POOL_VAULT` capability-guarded account) with an integrated demo token (`PUSD`), enforces 12-decimal precision, charges a 0.3% swap fee (`997.0 / 1000.0`), guards against slippage, and tracks liquidity provider (`LP`) shares for adding and removing liquidity.

## Scaffolding Options & Compatibility Matrix

Every starter can be scaffolded via `pact new <name>` or `npx create-pact-toolbox-app <name>`:

```bash
# Full-stack React + Vite + Vitest (default for --app)
pact new my-dex --app --template amm --framework react --bundler vite --test vitest

# Full-stack React + Rsbuild + Rstest (Rstest becomes default when --bundler rsbuild is picked)
pact new my-token --app --template token --framework react --bundler rsbuild --test rstest

# Full-stack Next.js App Router + Vitest
pact new my-escrow --app --template escrow --framework next --test vitest

# Vanilla TypeScript + Vite (available for --template todo)
pact new my-todos --app --template todo --framework vanilla --bundler vite

# Contracts-only (pact.toml, pact/<name>.pact, pact/<name>.repl, .gitignore — no package.json)
pact new my-vault --contracts --template crowdfund
```

### Flag Reference

| Flag | Values | Notes |
| --- | --- | --- |
| `--app` / `--contracts` | boolean | `--app` layers a frontend shell, `[codegen]`, `[test]`, and `package.json`. `--contracts` writes contracts + `.repl` tests only. Passing `--framework`, `--bundler`, or `--test` implies `--app` and conflicts with `--contracts`. |
| `-t`, `--template` | `todo`, `token`, `nft`, `escrow`, `crowdfund`, `multisig`, `amm` | Defaults to `todo` in non-interactive mode. |
| `--framework` | `react`, `next`, `vanilla` | `vanilla` is supported for `--template todo` only. |
| `--bundler` | `vite`, `rsbuild` | Not valid with `--framework next` (Next.js brings its own bundler). `vanilla` supports `vite` only. |
| `--test` | `vitest`, `rstest`, `none` | Defaults to `rstest` when `--bundler rsbuild` is chosen, and `vitest` otherwise. |
| `--pm` | `npm`, `pnpm`, `yarn`, `bun` | Auto-detected from `npm_config_user_agent` or lockfiles when omitted. |
| `--no-install` / `--no-git` | boolean | Skip `<pm> install` or `git init`. |
| `--force` | boolean | Write missing files into an existing non-empty directory without overwriting existing files. |
| `-y`, `--yes` | boolean | Accept defaults for all unanswered prompts non-interactively. |

### Framework & Bundler Shells

Each shell wires the appropriate bundler plugin so `npm run dev` launches `pact dev`, syncs generated code, and provides `virtual:pact-toolbox/network`:

| Combination | Config File | Plugin Export |
| --- | --- | --- |
| React + Vite (or Vanilla + Vite) | `vite.config.ts` | `pactToolbox()` from `@pact-toolbox/unplugin/vite` |
| React + Rsbuild | `rsbuild.config.ts` | `pluginPactToolbox()` from `@pact-toolbox/unplugin/rsbuild` |
| Next.js | `next.config.ts` | `withPactToolbox()` from `@pact-toolbox/unplugin/next` |

## Zero-Drift Architecture: CLI and Browser Playground

Traditional ecosystems maintain one copy of starter apps for a web sandbox and a separate copy for a CLI scaffolding tool — which inevitably diverge.

In `kadena-rs`, all seven starters live in **one canonical directory** (`templates/starters/`) and are embedded at compile time into `kda-pact-project` (`scaffold_with`):

```mermaid
flowchart LR
  Src["templates/starters/*<br/>(Single Source of Truth)"] --> Crate["kda-pact-project::scaffold_with"]
  Crate --> CLI["pact new / create-pact-toolbox-app<br/>(Native CLI & Node Toolchain)"]
  Crate --> Bindings["kda-pact-bindings::toolchain<br/>(@pact-toolbox/toolchain-wasm)"]
  Bindings --> PG["Browser Playground IDE<br/>(Live Preview & Export Zip)"]
```

Because both `pact new` and the Playground call the exact same Rust `scaffold_with` function:
- Every contract, `.repl` test, React `AppView.tsx`, and `pact.toml` you experiment with in the Browser Playground is byte-for-byte identical to what `pact new` writes to disk.
- Switching templates or exporting a Playground project gives you a working local repository with zero manual migration.

:::tip Next Steps
Learn the Pact 5 language primitives that power all seven starters in [Language, Capabilities & Post-Quantum](/pact-guide/language-and-capabilities), or jump straight into [Browser Playground IDE](/sdk/playground).
:::
