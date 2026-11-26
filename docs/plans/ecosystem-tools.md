# Ecosystem tools: pactup and pact-toolbox on the Rust core

pactup (Rust, a fork of fnm's design) installs and switches Haskell Pact
binaries. pact-toolbox (TypeScript, 26 packages, two Rust crates) drives
Haskell `pact -s` or a Docker chainweb-node stack for local work, generates
TypeScript from contracts with tree-sitter, and ships a transaction builder
and wallets. Both now move into this repository. Legacy Haskell Pact is not
supported anywhere: the version manager handles our `pact`, plus the Haskell
`chainweb-node` and `chainweb-mining-client` until Chainweb is rewritten
here.

## 1. Inventory

pactup (one crate): `install`, `use`, `ls`, `ls-remote`, `default`, `alias`,
`exec`, `which`, `env --use-on-cd`, `completions`; reads `.pact-version`,
`.pactrc`, `package.json` `engines.pact`; lists releases of
the now archived `kadena-io/pact` and `kadena-io/pact-5` through an `ungh` proxy and matches
assets with a regex over a dozen naming schemes. Pact developers and CI.

pact-toolbox, toolchain side (Pact developers, CI):

- `pact-toolbox` CLI: `init`, `start`, `test`, `run`, `generate`, `doctor`,
  `prelude`. `start --tunnel` exits without tunnelling.
- `config`: `pact-toolbox.config.ts` via c12, `$development`/`$test`
  overlays, network kinds `pact-server`, `chainweb-devnet`, `chainweb`.
- `network`, `docker`, `mining-trigger` crate: Docker chainweb-node, mining
  client, mining trigger and nginx; waits for height 20 before use.
- `prelude`: downloads coin/ns/marmalade from GitHub, patches `coin` so a
  `pact -s` server can fund `sender00..09`, deploys them.
- `test`: runs `pact -t` per `.repl` file through a shell, plus Vitest.
- `script`, `runtime`: `createScript` deploy scripts loaded with jiti;
  `PactToolboxClient` with deploy and describe helpers.
- `fabricator`, `init`, `create-pact-toolbox-app`: templates.
- `node-utils`, `utils`, `tooling/*`: helpers and shared configs.

pact-toolbox, app side (JS app developers):

- `pact-transformer` (napi, tree-sitter): `.pact` to JS and `.d.ts`; maps
  `integer` and `decimal` to `number` and builds calls by
  `JSON.stringify` interpolation.
- `unplugin`: Vite, webpack, Next, Nuxt, Rollup, esbuild, Rspack, Rsbuild,
  Farm, Astro, Jest; transforms imports, redeploys on change, injects
  `globalThis.__PACT_TOOLBOX_NETWORKS__` (secret keys included in dev).
- `chainweb-client`: fetch client (send, local, poll, listen, cut); its
  factories end in `/pact/api/v1` and `buildApiUrl` appends `/api/v1` again.
- `transaction`: fluent builder and dispatcher; `createTransaction`
  overwrites the nonce, so `withNonce` does nothing.
- `crypto`, `signers`, `types`: Ed25519, blakejs, stable JSON (three
  slightly different serialisations), command types.
- `kda`: coin, marmalade and namespace helpers built by unescaped string
  interpolation; cross-chain stops after step 0.
- `wallet-core`, `wallet-adapters` (Ecko, Chainweaver, Zelcore, Magic,
  WalletConnect, keypair), `dev-wallet` (Lit, IndexedDB, plaintext keys, two
  half-merged UIs), `wallet-ui`, `ui-shared`.
- `apps/docs`, two examples (Vite, Next).

## 2. Decisions

Superseded by what exists here:

- `test` REPL runs: `pact test` (parallel, per-test selection, coverage).
- `pact-server` network, `mining-trigger`, height-20 wait: `kda-pact-network`
  through `pact server --chains`, mining in process.
- `prelude` for coin and ns, and the dev-funded `sender00..09`: the
  network's genesis (`--genesis`), with no patched `coin`.
- `doctor` Pact check: pactup. `generate` keypair: `pact keygen`.

Rewrite in Rust, extending existing owners:

- Command building, canonical JSON, hashing, signing, request YAML:
  `kda-pact-api` and `kda-pact-crypto` (already there). New CLI surface:
  `pact request`, `pact send`, `pact local`, `pact poll` in `kda-pact-cli`.
- Chainweb HTTP client (send, local with flags, poll, listen, spv, cut),
  pacing off `x-ratelimit-*` and `Retry-After`: new `kda-pact-client`, wire
  types from `kda-pact-api`.
- Project config, contract discovery, dependency fetch and lock, deploy
  planning (dependency order, namespaces, keysets, init versus upgrade by
  module hash, fan-out to chains, cross-chain continuations): new
  `kda-pact-project`. CLI: `pact new`, `pact dev`, `pact deploy`.
- Codegen from IR plus `kda-pact-typecheck` types: new `kda-pact-codegen`
  (replaces tree-sitter `pact-transformer`). Integers to `bigint`, decimals
  to a string-backed `PactDecimal`, schemas to interfaces, guards and
  capabilities typed; calls pass arguments as message data, never source
  interpolation. CLI: `pact codegen`.
- Version management: `pactup`, section 3.
- Templates (`fabricator`, `init`, app template): `pact new` with embedded
  templates; `kda` coin and namespace helpers become codegen output of the
  real `coin` and `ns` interfaces.

Stay TypeScript, as thin clients:

- `@pact-toolbox/unplugin`: one plugin, adapters for Vite, webpack/Next,
  Rspack/Rsbuild, esbuild/Rollup. Transform calls the napi addon's
  `codegen`; dev mode spawns `pact dev` and reads its endpoint.
- `transaction`, `chainweb-client`, `signers`, `crypto` merge into one
  `@pact-toolbox/client`: builder facade and fetch transport in JS; hashing,
  canonical JSON and signing from `kda-pact-wasm`; TS types generated from
  `kda-pact-api`'s wire types.
- `wallet-core`, `wallet-adapters`, `wallet-ui`, `dev-wallet`: browser-bound,
  stay JS. Dev wallet keeps one UI, takes dev keys from `pact dev` instead
  of the bundle, signs through wasm.
- `@pact-toolbox/test`: Vitest helper starting `pact dev --ephemeral
  --port 0`. `create-pact-toolbox-app`: wrapper over `pact new`.

Drop:

- Haskell paths: `pactBin`, `execConfig` flags (`DisablePact44` ...),
  `pact -s` YAML generation, the `coin` patches, pactup's 4.x/5.x repos.
- `docker`, `network` Docker presets, `mining-trigger`: replaced in process.
- `script`/jiti runner: replaced by declarative deploys plus request YAML;
  imperative scripts are plain Node using `@pact-toolbox/client`.
- `--tunnel` (never worked), `node-utils`, `utils`, `ui-shared` (fold into
  `wallet-ui`), Farm, Astro, Nuxt and Jest adapters (open question 4).

## 3. Version management

A separate small binary, `pactup` (crate `kda-pactup`), not `pact`
subcommands: the selector must not be one of the versions it switches, and
shell hooks must keep working when the active `pact` changes. `pact` gains
no toolchain commands; `pact --version` names the pactup-selected version.

The existing pactup CLI and version-file reading carry over. What changes:

- Tools come from a registry compiled into pactup: name, source, asset name
  per target, binary path in the archive. Entries: `pact` (this repo),
  `chainweb-node`, `chainweb-mining-client`. When Chainweb is rewritten
  here, its entry's source changes to this repo's release assets; the
  install, select and run path stays the same.
- `kda-community/chainweb-node` (3.2.1) publishes only
  `chainweb-<v>.ghc-<v>.ubuntu-22.04.<sha>.tar.gz`, and
  `kda-community/chainweb-mining-client` (0.8) publishes Ubuntu 22.04 and
  24.04 archives. Elsewhere the entry falls back to a container image.
- Every source is a `kda-community` repository; the `kadena-io`
  originals are archived.
- Version files: `.pact-version`, `.pactrc`, `engines.pact`, and
  `[toolchain]` in `pact.toml`. A 4.x or Haskell 5.x request fails with a
  message pointing to the old pactup.
- Listing goes to the GitHub releases API directly (no proxy), conditional
  on ETag, honouring `GITHUB_TOKEN` and pacing off `x-ratelimit-remaining`
  and `x-ratelimit-reset`; assets are checked against `SHA256SUMS`.

Release assets follow editors/README.md exactly: `pact-<target>.tar.gz`
(`.zip` on Windows) with the binary at the root, for the five listed
targets. pactup ships in the same release as `pactup-<target>.<ext>`, plus
`SHA256SUMS`. Separate pactup releases would become "latest" and break the
Zed download, so versions move in lockstep. The wasm build is not a pactup
tool: it ships on npm (`@pact-toolbox/pact-wasm`) at the release's version.

## 4. Architecture

New crates and binaries:

- `kda-pact-client`: async HTTP client. Depends on `kda-pact-api`.
- `kda-pact-project`: config, lock, deploy. Depends on `kda-pact-api`,
  `kda-pact-client`, `kda-pact-network`, `kda-pact-ir`. A deploy targets a
  trait implemented by the in-process network and by the HTTP client.
- `kda-pact-codegen`: TypeScript emitter. Depends on `kda-pact-ir`,
  `kda-pact-typecheck`.
- `kda-pact-node` (napi-rs): `codegen`, `loadProject`, `sign`, `hash` for
  the bundler plugin and tests.
- `kda-pact-wasm` (roadmap item 9): adds a client surface (canonical JSON,
  hash, sign, verify). Needs a `kda-pact-api` feature exposing wire types
  without `kda-pact-vm`, since the VM pulls MPFR.
- `kda-pactup`: the `pactup` binary.

`pact dev` is `pact server --chains` (`kda-pact-server`) plus
`kda-pact-project`: it starts the configured chain graph with genesis
(milliseconds, not the Docker stack's minutes), deploys contracts and
dependencies, serves Chainweb routes, writes its endpoint and dev accounts
to `.pact/dev.json`, and redeploys on change. Vite, Vitest, the dev wallet
and scripts share that one process.

One config, `pact.toml`:

```toml
[project]
contracts = ["pact/**/*.pact"]
tests = ["pact/**/*.repl"]

[toolchain]
pact = "0.4"

[dependencies]
marmalade = { git = "https://github.com/kda-community/marmalade", rev = "...", path = "pact" }

[networks.local]
chains = "petersen"
genesis = true
port = 8080

[networks.node]
chainweb-node = "2.32"

[networks.testnet]
url = "https://api.testnet.chainweb.com"
network-id = "testnet04"
signer = { env = "DEPLOYER_SECRET_KEY" }

[[deploy]]
contract = "pact/todos.pact"
namespace = "free"
chains = "all"
data = "deploy/todos-data.yaml"
```

Secret keys never sit in the file or the bundle; only the local network's
published genesis keys reach the browser, from `pact dev`.

## 5. Phases

0. Prerequisites from the roadmap: multi-chain server (item 13) for
   phases 2 and 3; wasm build (item 9) for phase 4; a public
   `salamaashoush/kadena-rs` with a release workflow (the repository does
   not resolve on GitHub today). Verifier completion (item 11) blocks
   nothing here.
1. pactup in the monorepo and the release pipeline. Done: on all five
   targets, `pactup install <v> && pact --version` prints `<v>`, `cd`
   switching follows `.pact-version`, Zed downloads from the same release,
   and `pactup install chainweb-node 2.32` runs on Linux x86_64.
2. `kda-pact-project`, `kda-pact-client`, `pact dev`, `pact deploy`, `pact
   new`. Done: the todo example deploys from one `pact.toml` to `pact dev
   --chains 20` and to testnet; time to first deployed contract measured
   against the Docker stack.
3. `kda-pact-codegen`, `kda-pact-node`, slim unplugin. Done: both examples
   run with redeploy on save, generated `.d.ts` passes `tsc --strict`,
   integer and decimal round-trip tests pass beyond 2^53.
4. `@pact-toolbox/client` over wasm, dev wallet rework. Done: no JS
   hashing or signing remains; signatures match `kda-pact-api` on shared
   vectors; bundle size reported.
5. Migration. `npx pact-toolbox migrate` evaluates the old TS config and
   writes `pact.toml`; final releases of the old packages and the old
   pactup print the replacement. Done: both examples and the app template
   migrate with the tool alone.

## 6. Settled questions

- Names stay: `@pact-toolbox/*` on npm and `pactup` as the binary and
  crates.io name. pactup releases from kadena-rs from now on, and
  `kadena-community/pactup` is retired with a pointer to it.
- A real chainweb-node runs natively where Chainweb publishes a binary
  and in a container elsewhere (macOS, arm64). Docker is needed for that
  mode only, until the Rust Chainweb replaces it.
- `pact.toml` is the only project config. `pact migrate` converts
  `pact-toolbox.config.ts` once, and the JS layer reads `pact.toml`
  through the native addon.
- Vite and Next.js adapters stay, Magic becomes an optional package, and
  every other bundler adapter and wallet is tested during phase 3 and
  kept only if it still works.
