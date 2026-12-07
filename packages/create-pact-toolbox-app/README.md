# `create-pact-toolbox-app`

Interactive project scaffolder for Kadena Pact 5 smart contracts and full-stack dApps. Delegates directly to `@pact-toolbox/toolchain`'s bundled `pact new` command so npm/bun users get the exact same starters, codegen, and dependency locking as the Rust CLI.

## Usage

```bash
# Interactive prompt (defaults to `--app` full-stack scaffold)
npm create pact-toolbox-app my-app
# or
npx create-pact-toolbox-app my-app
# or
bun create pact-toolbox-app my-app
# or
pnpm create pact-toolbox-app my-app
```

Non-interactive example:

```bash
npx create-pact-toolbox-app my-dex \
  --template amm \
  --framework react \
  --bundler vite \
  --test vitest \
  --pm bun \
  --yes
```

## CLI Options

| Flag | Values | Description |
|---|---|---|
| `--app` | — | Scaffold contracts and a web app (default) |
| `--contracts` | — | Scaffold contracts only (no `package.json` or bundler) |
| `-t, --template <name>` | `todo`, `token`, `nft`, `escrow`, `crowdfund`, `multisig`, `amm` | Built-in starter template |
| `--framework <fw>` | `react`, `vanilla`, `next` | Frontend framework |
| `--bundler <bundler>` | `vite`, `rsbuild` | App bundler (not valid with `--framework next`) |
| `--test <runner>` | `vitest`, `rstest`, `none` | JavaScript integration test runner |
| `--pm <pm>` | `npm`, `pnpm`, `yarn`, `bun` | Package manager used for dependency installation |
| `--no-install` | — | Skip running `<pm> install` |
| `--no-git` | — | Skip running `git init` |
| `--force` | — | Add missing files in an existing directory without overwriting existing ones |
| `-y, --yes` | — | Accept defaults for unanswered prompts |

## Related Packages & Docs

- **Root README:** [`../../README.md`](../../README.md)
- **Starters Guide:** [`../../site/docs/getting-started/templates.md`](../../site/docs/getting-started/templates.md)
- **Related:** [`@pact-toolbox/toolchain`](../toolchain/README.md), [`@pact-toolbox/unplugin`](../unplugin/README.md)
- **License:** `BSD-3-Clause`
