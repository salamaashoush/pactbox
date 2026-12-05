# JS testing, bundler plugins and scaffolding

How a JavaScript or TypeScript project tests its contracts and its app,
runs a local network while it develops, and is created in the first
place: test runner packages for Vitest and Rstest, `pact test` as the one
command that runs every test, bundler plugins for Vite, Rsbuild, Rspack,
webpack and Next, and `pact new` with the app templates. It refines
section 8 of `js-layer.md` (bundler plugins), the `@pact-toolbox/test`
and `create-pact-toolbox-app` lines of its section 9.1, and section 5 of
`project-and-deploy.md`; where they disagree, this document is newer and
says so. Sections 3 to 6 are built; section 5.8 adds test targets and
section 5.9 the playground's preview, which this design did not foresee.

Decisions in force, from `js-layer.md` and `project-and-deploy.md`: the
runtime pair (`@pact-toolbox/node`, `@pact-toolbox/wasm`) is an app's
dependency and never depends on the toolchain; the toolchain pair
(`@pact-toolbox/toolchain`, `@pact-toolbox/toolchain-wasm`) carries the
compiler, codegen, the in-process network and the deploy engine, and is a
devDependency. Generated TypeScript is written to disk (`[codegen] out`)
against the runtime `[codegen] runtime` names. The dev wallet is injected
into development builds only. Development accounts are derived from the
project name and valid on the local network only. Rust does the work
once; TypeScript is glue.

## 1. Prior art

Paths for pact-toolbox are relative to `../kadena-refs/pact-toolbox`
(`823a06c`). Third-party sources were cloned shallow for this document
and read from disk, at these commits. Test runners and chain tools:
vitest `c08e4db` (5.1.2),
rstest `67b9d3f` (1.0.0-beta.1; latest stable 0.12.6), playwright
`a804c19` (1.66.0-next), hardhat `6163c66` (3.23.0, network-helpers
3.0.12), foundry `b1b637a` (1.10.2), anchor `0856c92` (1.2.2),
solana-bankrun `ec917cf`, litesvm `3cb552d`, viem `27bbb24`, prool
`2c4f686`, wagmi `516ed47` (@wagmi/cli 2.10.1), scaffold-eth-2 `ae54890`,
create-eth `9a848f2`. The bundler and scaffolder sources are listed in
1.4 and 1.5.

### 1.1 pact-toolbox

What it promised and what it did:

- `@pact-toolbox/test` is a library call, `createPactTestEnv`, that each
  test file makes in its own `beforeAll`, deploys with
  `env.client.deployContract("todos.pact")` and stops in `afterAll`
  (`examples/todo-mvc-vite/src/api/api.spec.ts:11-29`). There is no
  global setup, no fixture, no worker awareness and no snapshot or
  restore; the documentation describes `env.snapshot`, `env.restore` and
  a Vitest environment, none of which exist
  (`apps/docs/docs/packages/test.md:84-99,285-297,475-487`).
- Isolation was intended and lost: the environment asks for a stateless
  network (`packages/test/src/createTestEnv.ts:99-104`), but
  `PactToolboxNetwork` drops the option (`packages/network/src/network.ts:49-90`),
  so every test environment writes the same
  `.pact-toolbox/pact/pact-config.yaml` and persist directory
  (`packages/network/src/networks/pactServer.ts:70,90-94`), and `stop()`
  deletes the shared file under the others' feet (`:120-127`). State
  persists across runs, which breaks the example's `expect(todos).toEqual([])`
  on a second run.
- The network is `pact -s` spawned per file (a Pact binary on the path is
  required, `pactServer.ts:79-81`), or Docker for devnet; a port already
  answering is silently reused (`:73-76`).
- The test account is a freshly generated, unfunded keypair unless one is
  passed (`packages/wallet-adapters/src/providers/keypair/wallet.ts:48-64`),
  and every new client overwrites the global context holding the test
  wallet (`packages/transaction/src/network.ts:172-184`).
- `pact-toolbox test` runs every `.repl` with `pact -t`, calls
  `process.exit(1)` on the first failure so the JS tests never run
  (`packages/test/src/repl.ts:160-162`), then calls `startVitest` with a
  `testTimeout` that overrides the project's
  (`apps/cli/src/commands/test.ts:12-21,57-59`). There is no combined
  summary and no network.
- The Vite plugin's `configureServer` also runs under Vitest (whose
  command is `serve`), so a test run starts the configured default
  network in the Vitest main process, Docker devnet in the Vite example,
  on top of each file's own Pact server (`packages/unplugin/src/plugin/factory.ts:63-89,381`).
- Bundler adapters: Vite and Rsbuild guess dev from the mode name; the
  Rspack, webpack and esbuild paths always serialise the network config
  as development, so production bundles carry every network's secret
  keys, `sender00` to `sender09` included (`factory.ts:258,315`,
  `packages/config/src/utils.ts:184,197-199,257`). The webpack and
  Turbopack loader writes declaration files at the filesystem root and
  deploys during `next build` (`src/loader.ts:34-35,57`); the Next
  adapter starts the network without waiting for it, guarded by an
  environment flag that child processes inherit (`src/next.ts:46-60,114`).
  The Astro and Nuxt adapters are unedited starter templates
  (`src/astro.ts:5`, `src/nuxt.ts:15-16`), and the Jest transformer
  produces invalid CommonJS (`src/jest.ts:115-126`).
- `create-pact-toolbox-app` has one template, whose code imports a package
  that does not exist (`templates/default/src/api/api.ts:1`), no package
  manager handling (next steps hard-code pnpm, `src/index.ts:228-234`),
  and git initialisation that is off despite its default (`:80`).
  `@pact-toolbox/init` writes a config calling functions that exist
  nowhere (`packages/init/src/init.ts:20-62`).
- CI never ran a network: mocked unit tests of `packages/*` only
  (`.github/workflows/ci.yml:15-25`, `package.json:14`).

What carries over is the intent: a plugin that makes contracts, a local
network and the app's network config appear without setup, and one test
command. Every mechanism is replaced.

### 1.2 Test runners

Vitest 5 (all verified in source):

- `globalSetup` runs in the main process, loaded through Vite's module
  runner (`packages/vitest/src/node/globalSetup.ts:20`), receives the
  `TestProject` and may return a teardown (`node/project.ts:253-264`).
  It runs once; in watch mode it does not run again, and
  `project.onTestsRerun(cb)` is awaited before each rerun
  (`project.ts:222-225,267-269`, `node/core.ts:1036-1045`).
- `project.provide(key, value)` structured-clones the value
  (`project.ts:121-136`); workers read it with `inject(key)`
  (`integrations/inject.ts:8-11`), typed by augmenting
  `ProvidedContext`.
- Fixtures: `test.extend(name, { scope, auto, injected }, fn)` with
  scopes `test`, `file` and `worker` and an `onCleanup` callback
  (`runtime/runner/fixture.ts:40-41`, `runtime/runner/types.ts:921-965`).
  With the default `isolate: true` every file gets a fresh worker, so a
  worker-scoped fixture lives for one file unless isolation is off
  (`node/pools/pool.ts:166-174`, `docs/guide/test-context.md:598`).
- `aroundEach` and `aroundAll` wrap a test (its `beforeEach`, body and
  `afterEach`) or a suite; the documented recipe for a database
  transaction per test is exactly the shape this design needs
  (`docs/api/hooks.md:160-215,273`, `docs/guide/recipes/db-transaction.md`).
  Suite hooks do not set up unused test-scoped auto fixtures
  (`fixture.ts:463-468`), and the run loop calls `beforeEach` before the
  test body (`runtime/runner/run.ts:641-700`), so a snapshot taken by an
  auto fixture would most likely keep what `beforeEach` wrote (read, not
  run). A `beforeEach` returning a cleanup runs that cleanup after every
  `afterEach` (`run.ts:698-699`).
- Pools: `forks` is the default and the one the documentation recommends
  for native addons (`docs/config/pool.md:8-16`). `VITEST_POOL_ID` ranges
  over 1 to `maxWorkers` and is reused (`runtime/workers/init.ts:104-105`,
  `node/pools/poolRunner.ts:50`).
- A Vite plugin's `config()` can set `test.globalSetup` and
  `test.setupFiles` (`node/config/resolveConfig.ts:616-621,1166-1207`);
  `configureVitest` (3.1 and later) receives the Vitest instance and each
  project (`node/types/plugin.ts:6-11`, `core.ts:401-424`).
- Programmatic runs and results: `startVitest` and `createVitest` from
  `vitest/node`; the `json` reporter is Jest-shaped (`numPassedTests`,
  `numFailedTests`, `success`, `testResults`,
  `node/reporters/json.ts:33-74`); a failed run sets exit code 1
  (`node/test-run.ts:183-185`).

Rstest (verified in source):

- The named fixture form and scopes match Vitest's
  (`packages/core/src/runtime/runner/runtime.ts:803-817`), but worker and
  file fixtures cannot be `auto`, and the named form accepts only
  `scope`.
- `globalSetup` runs in a forked child process that stays alive until
  global teardown when a teardown is returned
  (`core/execution/globalSetup.ts:96-116,243-249`). `setup()` takes no
  arguments and there is no `provide` or `inject`: the only channel to
  workers is `process.env`, whose changes the child reports back
  (`runtime/worker/globalSetupWorker.ts:49-72`,
  `website/docs/en/config/test/global-setup.mdx:83-87`). No rerun hook.
- `beforeEach` may return a cleanup that runs after every `afterEach`
  (`website/docs/en/api/runtime-api/test-api/hooks.mdx:92-108`); there is
  no `aroundEach`.
- Plugins are Rsbuild plugins; `modifyRstestConfig` can add
  `setupFiles` and `globalSetup` but cannot set the pool or isolation,
  while a preset through `extends` can
  (`core/config/modifyRstestConfig.ts:66-110`,
  `website/docs/en/config/test/extends.mdx:88-101`).
- `RSTEST_WORKER_ID` ranges over 1 to `maxWorkers`
  (`pool/pool.ts:47-55`). The JSON reporter writes `{tool, status,
  summary: {tests, passedTests, failedTests, ...}}`
  (`reporter/json.ts:20-44`); the programmatic API is marked
  experimental until 1.0 (`api/createRstest.ts:320-327`).

Playwright: worker and test fixtures with `auto` and `option`
(`packages/playwright/src/common/fixtures.ts:26-29`), a worker restarted
after any failure so its fixtures are rebuilt
(`runner/dispatcher.ts:179-184`), `globalSetup` returning its teardown
(`runner/tasks.ts:230-246`), and `webServer` to start an app before the
tests (`plugins/webServerPlugin.ts:34-45`).

### 1.3 Chain toolkits

- Hardhat's `loadFixture` runs a fixture once, takes a snapshot and
  returns cached data on later calls, keyed by function identity, which
  is why anonymous fixtures are refused
  (`packages/hardhat-network-helpers/src/internal/network-helpers/helpers/load-fixture.ts:15-58`).
  `evm_revert` consumes the snapshot, so every restore re-takes it, two
  calls per restore (`take-snapshot.ts:22-43`); restoring one fixture
  drops every later snapshot (`load-fixture.ts:28-31`). `time.increase`
  sets the next block's timestamp and mines (`time/helpers/increase.ts:12-21`).
- Hardhat 3's `hardhat test` is the model for one command over two kinds
  of tests: runners are subtasks (Solidity, node:test, mocha), files are
  routed to the runner that claims them, compilation happens once,
  runners run in sequence with a failure index carried across, and one
  summary block and one exit code close the run
  (`packages/hardhat/src/internal/builtin-plugins/test/task-action.ts:68-127,177-272`).
  A runner that returns no summary falls back to its exit code (`:31-52`).
- Foundry runs `setUp()` once per test contract and each test against
  the post-setup state without persisting what it writes: the executor is
  borrowed and copied only when a test must mutate pre-test state
  (`crates/forge/src/runner.rs:981,1119-1120,1310-1313`,
  `crates/evm/evm/src/executors/mod.rs:651-655`). Its snapshot cheatcode
  keeps the snapshot on revert by default and restores the block
  environment (time) with the state (`crates/cheatcodes/src/evm.rs:1690-1712`).
- Anchor's `anchor test` starts a validator, loads programs at genesis,
  runs the `[scripts] test` command through `bash -c` and propagates only
  its exit code: no summary (`cli/src/lib.rs:5091-5219`). Its ecosystem
  moved from a validator to in-process engines (bankrun, now LiteSVM)
  for speed (`solana-bankrun/README.md:8,13-17`); LiteSVM's snapshot is
  whole-state serialisation (`toBytes`, `fromBytes`, `index.ts:111-148`).
- prool keeps one instance per Vitest worker keyed by `VITEST_POOL_ID`,
  started eagerly in `globalSetup` or lazily behind a proxy whose first
  path segment picks the instance (`src/vitest/Pool.ts:22-75`,
  `src/vitest/Server.ts:38,98-102`). Concurrent tests in one worker share
  it (`README.md:337`). viem's test client maps `snapshot`, `revert`,
  `mine` and `setNextBlockTimestamp` onto the node's RPC
  (`src/actions/test/*.ts`).
- wagmi-cli writes generated code to one file on disk and regenerates in
  watch mode, debounced by 100 ms (`packages/cli/src/commands/generate.ts:54,174-250,395-400`).
  scaffold-eth-2 commits a placeholder `deployedContracts.ts` that each
  deploy rewrites (`packages/nextjs/contracts/deployedContracts.ts:7`,
  `packages/hardhat/scripts/generateTsAbis.ts:101-154`) and tells users
  to run chain, deploy and app in three terminals (`README.md:49-65`);
  create-eth asks one question, the Solidity framework
  (`src/utils/prompt-for-missing-options.ts:33-41`).

Lessons taken: restore points that survive a restore (Foundry), with the
invalidation of later ones stated (Hardhat); time and height restored
with the state; one network per worker keyed by the pool id (prool); one
command, runners in sequence, one summary and exit code (Hardhat 3); no
three-terminal workflow (scaffold-eth); in-process engines win on speed
(Solana).

### 1.4 Bundler plugin APIs

Read at unplugin `5daf6e6` (3.7.0), vite `7d0c054` (8.4.0), rsbuild
`fbcd35c` (2.3.5), webpack `963b3718` (5.113.0), webpack-dev-server
`dc21a20` (6.1.0), next.js `83137dd9` (16.5.0-canary.70), and the Next
integrations of sentry-javascript `d799281`, next-intl `19675be` and
contentlayer `27bfc5a`.

- unplugin offers `buildStart`, `buildEnd`, `resolveId`, `load`,
  `transform`, `writeBundle` and `watchChange`, plus per-bundler escape
  hatches (`src/types.ts:112-161`). It has no dev or build flag and no
  HMR abstraction. Under webpack and Rspack, `buildStart` runs on every
  compilation (`src/webpack/index.ts:280-301`), so it cannot start
  anything once. Virtual modules work everywhere it supports, through
  `webpack-virtual-modules` or Rspack's own plugin
  (`src/webpack/index.ts:106-110`, `src/rspack/index.ts:109-114`). Its
  Rsbuild adapter runs the user's `rsbuild.setup(api)`, not the Rspack
  hatch (`src/rsbuild/index.ts:32-55`).
- Vite: `configureServer` runs before the server listens and before the
  client environment's `buildStart` (`src/node/server/index.ts:910-915,1112-1120`);
  `closeServer({reason})` says whether it is a restart, and on restart
  the new server is created before the old one closes
  (`index.ts:627-655,1479-1498`), so state that must outlive a restart
  belongs on `globalThis`. `server.hot.send(event, payload)` reaches
  `import.meta.hot.on` (`server/hmr.ts:163-190`); `transformIndexHtml`
  injects tags, with `ctx.server` only while serving (`plugins/html.ts:1186-1217`);
  `this.environment.mode` and `environment.config.consumer` (`client` or
  `server`) tell a build from a dev server and the browser from SSR
  (`config.ts:354`).
- Rsbuild: `onBeforeStartDevServer` is awaited before the first compile
  (`src/server/devServer.ts:605-620`), `onCloseDevServer` on close,
  `api.context.action` is `dev`, `build` or `preview`
  (`types/context.ts:12,54-60`), `modifyHTMLTags` injects tags, and
  `server.environments[name].hot.send` sends custom messages that
  `import.meta.webpackHot.on` receives (`devServer.ts:415-450`,
  `client/hmr.ts:370-380`). Environments target `web`, `node` or
  `web-worker`.
- webpack: `watchRun` fires only in watch mode, `shutdown` on close
  (`lib/Compiler.js:315,326,1991`); `compiler.options.mode` is the dev
  signal at `apply` time. Its HMR runtime has no custom-event channel
  (`lib/hmr/HotModuleReplacement.runtime.js:258-333`).
- Next: the config may be a function of the phase
  (`server/config-shared.ts:2675-2685`). `next dev` loads the config in a
  child it re-forks when the config changes or memory runs high
  (`cli/next-dev.ts:560-569,686`, `server/lib/start-server.ts:315-328,732-749`);
  `next build` loads it again in each compiler worker
  (`build/webpack-build/impl.ts:429`). Turbopack is the default for dev
  and build (`lib/bundler.ts:110-114`) and offers `turbopack.rules`
  (webpack loaders) and `resolveAlias`, with no plugin hooks and no
  virtual modules (`config-shared.ts:170-282`). `instrumentation.ts` runs
  in the server after compilation, too late for code the app imports.
  next-intl and Sentry guard one-time work with an environment flag,
  because "Next.js may evaluate its config in child processes"
  (next-intl's `packages/next-intl/src/plugin/utils.tsx:14-27`, Sentry's
  `packages/nextjs/src/config/withSentryConfig/getFinalConfigObjectBundlerUtils.ts:52-56`).

### 1.5 Scaffolders

Read at create-vite 9.4.0 (in vite `7d0c054`), create-rstack `0dfbb1a`
(`@rstackjs/create-toolkit` 2.2.11) with create-rsbuild 2.3.5,
create-next-app 16.5.0-canary.70, and create-t3-app `4709861` (7.40.0).

- All four take the package manager from `npm_config_user_agent`
  (`packages/create-vite/src/index.ts:498-500`, create-rstack's
  `src/index.ts:80-88`, `packages/create-next-app/helpers/get-pkg-manager.ts:5-21`,
  create-t3-app's `cli/src/utils/getUserPkgManager.ts:3-21`).
- Three of four use `@clack/prompts`; create-next-app uses `prompts` and
  remembers answers between runs.
- Non-interactive use: create-vite prompts only on a terminal
  (`index.ts:487`); create-next-app skips every prompt in CI, with
  `--yes`, or once any option flag is given (`index.ts:244,342-353`);
  create-rstack skips its tools prompt when the directory and template
  are given (`index.ts:321-324`).
- Layering: create-rstack copies `template-common`, then the chosen
  template, then one overlay per tool with a deep merge of
  `package.json`, which is how create-rsbuild adds Rstest
  (`create-rstack/src/index.ts:945-1145`, `create-rsbuild/src/index.ts:250-266`);
  create-t3-app copies a base and runs an installer per package;
  create-vite edits files in code for its optional tools.
- Git and install differ: create-next-app commits, create-t3-app adds
  without committing, create-rstack initialises git unless already inside
  a repository and never installs, create-vite does neither unless asked.

### 1.6 What exists here

- `kda-pact-network`: a `Network` of chains sealing blocks together, on
  the development genesis with the prelude, mined by `MiningSchedule` on
  demand or manually, with blocks on the wall clock or a simulated clock
  (`src/network.rs:47-100,315-364`). It is single-threaded (`Rc` inside
  each chain). It already serves Chainweb's service API through
  `kda-chainweb-rest` (`src/rest.rs`), which `pact server --chains` and
  `pact dev` run.
- Reads as of an earlier block exist: `Chain::as_of` opens
  `PactDb::begin_scope_at(at)`, which undoes newer writes from the
  history the in-memory database keeps and redoes them on
  `discard_scope` (`kda-pact-network/src/chain.rs:124-136`,
  `kda-pact-db/src/memory.rs:272-322`). `rewind_scope` drops
  transactions inside an open scope. There is no permanent rewind of the
  in-memory database and no rewind of a chain's blocks; SQLite has a
  destructive `rewind` (`kda-pact-db-sqlite/src/lib.rs:283`).
- `pact dev` starts `[networks.local]`, creates the project accounts,
  deploys through the engine, writes `.pact/dev.json` (endpoint, network
  id, chains, namespace, every development account with its keys,
  `kda-pact-cli/src/dev.rs:183-211`) and redeploys on change. The engine
  also runs against an in-process network (`deploy_in_process`,
  `kda-pact-project/src/inprocess.rs:52`).
- `pact test` runs `.repl` files with reporters and a JSON report whose
  `summary` holds files and test counts; exit codes 0, 1 and 2
  (`docs/testing.md`).
- `pact new NAME` writes `pact.toml`, a module, a `.repl` test and a
  `.gitignore` (`kda-pact-project/src/scaffold.rs`), with no options.
- `[codegen]` has `out`, `modules` and `runtime` (`wasm` by default, or
  `node`), the package generated code imports
  (`kda-pact-project/src/manifest.rs:39-72`). The accounts toolkit
  (`kda-pact-accounts`) and the runtime pair's bindings are in progress
  in the working tree; the runtime client already takes a `fetch` option
  (`packages/runtime/src/client.ts:43,114-116`).

Measured on this machine with the release `pact` of 2026-11-27:

- Genesis: `pact run --chains 20 --genesis` on a one-line script takes
  46 ms for the whole process (18 ms with one chain), the prelude
  included.
- A deploy: `pact dev` on the `pact new` scaffold (namespace, keyset, two
  funded accounts, one module) reports the deploy done 0.84 s after start
  on 10 chains and 1.54 s on 20, over loopback with the wall-clock mining
  schedule.
- Rewind: after 400 transfers on chain 0 of a 20-chain `pact server`
  (804 blocks, each with its coinbase), a `/local` with `rewindDepth`
  reaching back past every transfer takes a median of 0.36 ms against
  0.25 ms at depth 0, over loopback HTTP, 15 runs each. Undoing and
  redoing 400 transfers and 800 coinbases on a chain costs about 0.1 ms;
  a typical test writes a handful of transactions.

## 2. Shape

Packages, new or changed:

- `@pact-toolbox/test`: the runner-agnostic core. The worker side of the
  network host protocol (lease, snapshot, revert, time), the fixture
  values (client, accounts, time, bindings), the setup-file logic and
  the matchers' implementation. Depends on the runtime package only.
- `@pact-toolbox/vitest` and `@pact-toolbox/rstest`: thin adapters. Each
  exports the config entry (a Vite plugin for Vitest, an `extends` preset
  for Rstest), a `test` with the fixtures, and the matcher typings. Each
  is a few hundred lines over the core.
- `@pact-toolbox/unplugin`: one core with subpath adapters `./vite`,
  `./rsbuild`, `./rspack`, `./webpack` and `./next`.
- `@pact-toolbox/toolchain` (the native toolchain package) gains the
  network host (section 3) and the `pact` command itself (8.3). Its
  TypeScript glue is the only place the test packages' global setup and
  the bundler plugins reach Rust or start `pact dev`.
- `create-pact-toolbox-app`: a wrapper over `pact new` (section 8).

Rust, new or changed:

- `kda-pact-db`: a permanent rewind of the in-memory database to a
  transaction id, and its undone segment kept for replay (4.2).
- `kda-pact-network`: snapshots, revert, replay, fork and a clock offset
  (section 4).
- `kda-pact-server`: the host, several networks served on loopback with
  development control routes (section 3).
- `kda-pact-cli`: `pact test` launching the JS runner (section 6); `pact
  dev` writing generated code after each deploy and announcing its
  deploys and failures as events, with a lock and a parent process to
  follow (section 7); `pact new` with prompts and templates (section 8);
  and a library entry so the toolchain addon can run the CLI.
- `templates/`: every scaffold, in one directory of this repository.

One rule shapes the rest: the network for tests and for development is
the same object as `pact dev`'s, served the same way, so the client in a
test talks to it exactly as the app does to testnet, and every feature
the tests use (snapshots, time) is also a `pact dev` feature.

## 3. The network host

### 3.1 Where networks live

Global setup runs in the runner's main process (Vitest) or in a child it
keeps alive (Rstest), never in the workers, and a native network cannot
be shared between processes. Two topologies give one network per worker:

- Host: global setup builds the deployed network once, then forks one
  copy per worker on demand; each copy runs on its own thread in the
  host process and is served on its own loopback port. Workers talk HTTP
  to it through the runtime client and send snapshot, revert and time
  requests to its control routes.
- In-worker: each worker loads the toolchain addon and builds its own
  network, either deploying again or loading a state image global setup
  wrote (LiteSVM's `toBytes`, `fromBytes`).

This design takes the host. Its reasons:

- Deploy once, literally: the engine runs once per run; a fork copies
  memory, which is cheaper than a second deploy and needs no image
  format.
- Workers need no native toolchain: they load `@pact-toolbox/test` and
  the runtime package only, so every pool works (forks, threads, the vm
  pools, Rstest's), Vitest's default `isolate: true` can stay on (the
  host keeps the network per pool id across the files a worker runs), and
  napi's thread caveats do not arise in workers.
- The same surface as the app: tests reach the network through the
  client and HTTP, as the app and a Playwright run do; a Playwright
  `webServer` or a browser test can use the same port.
- One mechanism: the control routes are also `pact dev`'s, so a
  developer can reset a dev network to a snapshot from the dev wallet,
  and a Playwright suite can revert between tests.

The cost is a loopback round trip per request, a quarter of a
millisecond in the measurement above, against a test's own work of a few
milliseconds per transaction. The in-worker topology stays possible for
a later need (a single-process runner, or a browser test without a
server), since the network calls are the same functions either way.

### 3.2 The host

`kda-pact-server` gains a `Host`: a control endpoint on one loopback port
and any number of networks, each on its own thread (a `Network` is not
`Send`, so it is built and used on that thread) and its own port, serving
`kda-chainweb-rest`'s routes as `pact server --chains` does. The
toolchain addon exposes it to TypeScript:

```ts
const host = await startHost({ root, network: "local" });
// loads pact.toml, checks, codegens, starts the base network, deploys
host.handle; // JSON: { control: "http://127.0.0.1:PORT", networkId, chains, namespace, accounts }
await host.redeploy(); // after a contract change: upgrade the base, drop the forks
await host.close();
```

Control routes, on the host port:

- `POST /lease {worker}`: the network for this worker id, forked from the
  base on first lease and reverted to the base on every later one, so a
  worker starts each file from the deployed state. Answers the network's
  URL, network id, chains, namespace binding, the development accounts
  (names, accounts, public and secret keys, as `.pact/dev.json` has them),
  the base snapshot id and a generation number that changes on redeploy.

Per network, under its own port:

- `POST /dev/snapshot` answers `{id}`; `POST /dev/revert {id}`; `POST
  /dev/release {id}`.
- `POST /dev/time {advance: seconds} | {set: time}`: the clock offset of
  4.4, answering the network's new time.
- `POST /make-blocks`, which exists (`docs/multi-chain.md`, "Serving a
  network").
- `GET /dev/events`: server-sent events, `deployed {revision, modules}`,
  `failed {file, line, column, message}` and `reverted {id}`, which `pact
  dev` emits (section 7). A browser reads them with `EventSource`, a
  simple request Chainweb's CORS handling already admits.

The `/dev/*` routes exist only on networks the toolchain or `pact dev`
starts, never on `kda-chainweb-node`, and listen on 127.0.0.1 only, as
`pact server` does.

### 3.3 Base network and forks

The base is `[networks.local]` of `pact.toml` with two differences from
`pact dev`'s: mining is on demand with no batching delay (a command's
block is sealed when it arrives, so a `/send` followed by a poll answers
at once), and blocks are on the wall clock plus the offset of 4.4. The
base runs the development genesis, the project accounts, the packages
and the project's deploy with `pact dev`'s plan and engine, driven in
process (`deploy_in_process`) rather than over loopback. A failure (a compile error, a
refused upgrade) fails global setup with the file, line and column.

`Network::fork()` copies a network: blocks, each chain's database with
its history, mempool, located commands, header index (held behind an
`Rc`, so copied rather than shared) and clock. Caches are
rebuilt, not copied. Forks share nothing with the base after the copy.

After the deploy, the host runs codegen, writing `[codegen] out` only
where a file's content changed, so a watcher sees no spurious change.
Codegen comes after the deploy everywhere in this design (here, in `pact
dev`, on redeploy), so generated code never names a function the network
does not have yet.

## 4. Snapshots and time

### 4.1 Semantics

- A snapshot is a point in a network's history: every chain's height and
  database transaction id, the located commands and mempool state that
  go with them, the clock offset and the nonce counter. Taking one
  writes nothing.
- `revert(id)` returns every chain to the snapshot at once. Blocks above
  it are gone, the commands they held can be sent again (the mempool
  forgets them rather than reintroducing them, unlike a real
  reorganisation), `/poll` no longer knows them, and SPV proofs into them
  no longer verify. Listeners see a reorganisation: an indexer attached
  to a `pact dev` network rewinds as it does for a fork
  (`kda-chainweb-indexer/src/index.rs:209`), and pending `/listen` calls
  for dropped commands answer not found.
- A snapshot is not consumed by a revert to it (Foundry's default, not
  Hardhat's), so the per-test isolation of 5.3 reverts to one snapshot
  as often as it likes. Snapshots taken after it stay valid as replay
  points (4.3) until something is written at or below their base;
  `release(id)` forgets one.
- Snapshot and revert need a sealed state: a network with commands
  waiting for a block seals them first (on demand mining has none
  waiting between requests).
- Only the in-memory backend supports them; a network on SQLite refuses
  with an error naming the backend.

### 4.2 Rewinding a database

The in-memory database keeps, per transaction, the value each write
replaced (`with_history`), which is what `begin_scope_at` undoes. A
permanent rewind, `MemoryDb::rewind(at)`, applies those undos newest
first for every transaction from `at` on, truncates the history and sets
the next transaction id to `at`. It also returns the undone segment with
both directions (the old value to restore and the new value to replay),
which the network keeps for 4.3. The cost is proportional to the writes
undone, not to the size of the state: the measurement in 1.6 puts
undoing and redoing some thousands of writes at about 0.1 ms. The block cache of `PactState` is cleared, as
at any block boundary.

At the network level, `revert` truncates each chain's block list to the
snapshot's height, removes the dropped blocks from the header index and
the located-commands map, rewinds the database to the head's
`end_tx_id`, forgets the dropped commands in the mempool, and restores
the clock offset, the nonce counter and the mining schedule's state.
Twenty chains, each undoing a few transactions, stay well under a
millisecond.

### 4.3 Replay, for fixtures

Hardhat's `loadFixture` needs a snapshot that survives a revert to
something earlier: the fixture's state is built once, the test after it
reverts to the state before the fixture, and the next test that asks for
the fixture wants it back without running it again. A revert therefore
keeps the segment it undid (blocks, database segments, mempool and clock
state) as a branch rooted at the snapshot reverted to. `revert(id)` to a
snapshot inside a kept branch first reverts to the branch's root,
discarding what was written since, and replays the segment: a
fast-forward. A branch is usable while its root is on the current
history; reverting past its root, or a redeploy after a contract change,
discards it. Branches are held in memory, bounded by what the tests
wrote.

`loadFixture(fixture)` in the core is then a few lines: on first use, take a
snapshot, run the fixture, take another and remember both under its
name; on later uses, revert to the second. As in Hardhat, it should be called at the
start of a test, since the revert discards what the test wrote before
it. Hardhat keys fixtures by function identity and refuses anonymous
functions as a proxy for a stable reference. Here `defineFixture(name,
fn)` returns the fixture to pass, keyed by its name, so an inline
function cannot silently miss the cache.

### 4.4 Time

Tests need time to move (vesting, TTLs, defpact timeouts) and blocks
must stay valid Chainweb blocks. Each network gets a clock offset added
to the wall clock it builds blocks at. `time.advance(seconds)` raises
the offset and seals a round, so the next block, and every `/local` that
reads `(chain-data)`, sees the new time; `time.set(t)` sets it, refusing
a time before the heads' (block times never go backwards). The offset is
part of a snapshot, so a revert brings time back with the state.

Commands carry a creation time that Chainweb checks against the parent
block, and the client builds commands at the host's clock
(`buildCommand(spec, nowMicros)`, `js-layer.md` 4.1). The client a test
gets therefore uses the network's clock, the wall clock plus the offset
the fixture knows, so a test that advances a day still builds commands
the next block accepts. The runtime pair's `createClient` needs a
`clock` option for this, beside its `fetch` option; it is the only
change these packages ask of the runtime.

`mine(rounds)` is `/make-blocks`, for tests that count confirmations.

## 5. Runner integration

### 5.1 What the user writes

Vitest, in `vitest.config.ts`:

```ts
import { defineConfig } from "vitest/config";
import { pactToolbox } from "@pact-toolbox/vitest/plugin";

export default defineConfig({ plugins: [pactToolbox()] });
```

Rstest, in `rstest.config.ts`:

```ts
import { defineConfig } from "@rstest/core";
import { withPactToolbox } from "@pact-toolbox/rstest/preset";

export default defineConfig({ extends: withPactToolbox() });
```

A test:

```ts
import { test, expect } from "@pact-toolbox/vitest";
import { todos } from "../src/pact";

test("creates a todo", async ({ client, accounts }) => {
  const { alice } = accounts;
  const result = await client.submitAndPoll(
    todos.createTodo("t1", "Write tests").sign(alice).setMeta({ chainId: "0", senderAccount: alice.account }),
  );
  expect(result).toSucceed();
  expect(await client.read(todos.readTodos(), { chainId: "0" })).toEqual([
    { id: "t1", title: "Write tests", completed: false },
  ]);
});

test("a second test starts from the deployed state", async ({ client }) => {
  expect(await client.read(todos.readTodos(), { chainId: "0" })).toEqual([]);
});
```

The builder verbs follow the runtime's API as `js-layer.md` 4.4 and its
later decisions define it; the names here are illustrative. What matters
is what the user does not write: no network start, no deploy, no account
setup, no cleanup, no ports.

The config entries are subpaths of their own, because the package entry
a test imports loads the runner's runtime, which Vitest refuses to load
in a config file; the package entry is the test API alone, and loads in
a browser too (5.9).

### 5.2 Global setup

The plugin (Vitest) or preset (Rstest) adds one global setup file from
the adapter package. It calls the toolchain's `startHost` for the
project whose `pact.toml` is found by walking up from the runner's root,
and hands the host's JSON handle to workers: `project.provide("pactToolbox",
handle)` in Vitest, `process.env.PACT_TOOLBOX_HOST` in Rstest, whose
global setup child reports environment changes to the workers. The
teardown closes the host. Rstest keeps its global setup child alive only
for a file that exports `teardown`, and does not see the exports of one
under `node_modules`, so the preset writes `.pact/rstest/global-setup.mjs`
re-exporting the package's `setup` and `teardown`.

Options, all optional: `network` and `node` (the target, 5.8),
`isolation` (`"test"`, the default, `"file"` or `"none"`), `chains`
(overrides a local network's graph for tests). Plugin options reach
Rstest's setup child through an environment variable, since its
`setup()` takes no arguments.

The plugin sets neither the pool nor isolation: workers load no native
code, so any pool works, and the host keeps one network per pool id
across files whether or not the runner reuses the worker. The one
exception is a devnet target, one network every file shares: there the
plugin sets `fileParallelism: false` and the preset `pool.maxWorkers: 1`.

### 5.3 Setup file and isolation

The adapter adds one setup file, which every test file runs first:

- `beforeAll`: lease the worker's network (`POST /lease` with
  `VITEST_POOL_ID` or `RSTEST_WORKER_ID`), which reverts it to the
  deployed base; the lease is cached in the worker for the fixtures.
- With `isolation: "test"` on a network that takes snapshots, a root
  `beforeEach` that takes a snapshot
  and returns a cleanup reverting to it. Hooks from a setup file are
  registered first, so the snapshot is taken before the user's
  `beforeEach`, and the returned cleanup runs after every `afterEach`, in
  both runners (1.2). Each test therefore starts from the state after
  the file's `beforeAll` hooks, with what `beforeEach`, the test and
  `afterEach` wrote undone. Vitest could use `aroundEach`; the
  `beforeEach` form is chosen because Rstest has no `aroundEach`, so the
  core has one mechanism.
- With `isolation: "test"` on a remote network, which takes none, a root
  `beforeEach` that makes and funds the lease's `freshAccounts` again
  (5.8), so a test starts with accounts no earlier test touched.
- With `isolation: "file"`, only the lease's revert at the start of each
  file.
- `test.concurrent` in a file with `isolation: "test"` is refused with an
  error that names the option, since concurrent tests would revert each
  other's state; with `"file"` or `"none"` they share the network, as
  prool's instances are shared (1.3).

A `beforeAll` inside a nested `describe` writes state that later sibling
`describe` blocks in the same file also see; the lease revert at the next
file bounds it. Vitest's `aroundAll` could bound it per suite; that is
left for when someone asks.

### 5.4 Fixtures

All from the core, declared once and registered by each adapter in its
runner's fixture syntax. Worker scope where the value is per network,
test scope where it is cheap:

- `network` (worker): the leased network as the runtime describes one
  (`network(id, {url, bindings})`, `js-layer.md` 4.4), its home namespace
  binding included, so generated code resolves `home` to the deployed
  namespace.
- `client` (test): `createClient(network, {clock})` from the runtime
  package, with the network's clock (4.4).
- `accounts` (worker): every development account by name (`sender00` to
  `sender09`, and the project's `alice`, `bob` and others from `pact.toml`),
  each with its account name, public key and a keypair signer from the
  runtime package. `accounts.create(name, {fund})` makes a new funded
  account through the accounts toolkit (`kda-pact-accounts`'s `fund` on
  the local network: the operator pays), named from the test's name so
  two tests do not collide.
- `time` (test): `now()`, `advance(seconds)`, `set(time)`, `mine(rounds)`.
- `snapshot` (test): `take()`, `revert(id)`, for tests that want their
  own restore points, and `loadFixture(fixture)` of 4.3.

Typed contract bindings need no fixture: they are the generated modules
on disk, imported like any code, and bound to the network through
`setNetwork` or the client. In Node, the plugin aliases
`@pact-toolbox/wasm` to `@pact-toolbox/node` when `[codegen] runtime` is
`wasm` (the two export one API, `js-layer.md` decisions), so tests and
the generated code share the native runtime; in Vitest's browser mode
the alias is not applied.

App code under test that imports the configured network
(`virtual:pact-toolbox/network`, 7.3) gets the leased network: the
Vitest plugin resolves the virtual module to one that reads the lease,
and the Rstest preset does the same through an Rsbuild plugin. A
component test that renders the app and clicks a button therefore sends
to the worker's network with no mocking. The setup file also registers
the dev wallet's headless signer for the development accounts, so app
code that asks a wallet to sign is answered without a dialog.

### 5.5 Matchers

Three, implemented once in the core over the runtime's result types:
`toSucceed()`, `toFail(messageOrPattern?)`, and `toEmit(event, params?)`
for a generated event (`coin.event.TRANSFER`), the JS counterpart of
`expect-emitted` (`docs/testing.md`), with a failure that lists what was
emitted. Typings augment Vitest's `Matchers` and Rstest's `Assertion`.

### 5.6 Watch mode and contract changes

Global setup runs once per watch session, so the host lives for the
session. Each rerun starts each file from the base, which the lease
restores. A contract change:

- Vitest: the plugin's `configureVitest` adds the project's contract
  globs to the watcher; a change calls `host.redeploy()` (upgrade
  through the engine, as `pact dev` redeploys, then forks are dropped and
  leased again from the new base), then codegen. A changed generated
  file reruns the tests that import it through Vitest's own module graph;
  when no generated file changed (an implementation-only edit), the
  plugin asks Vitest to rerun every test that imports generated code.
  `project.onTestsRerun` waits for a redeploy in progress. A failed
  redeploy is reported as a failed run: the plugin provides its message
  to the workers, whose setup file fails every file's `beforeAll` with
  it, and asks Vitest to rerun the files so the failure shows, until a
  redeploy succeeds.
- Rstest does not redeploy in watch mode. The host lives in Rstest's
  global setup child, a process of its own, while the watcher and every
  hook a config can add run in the main process: Rstest 1.0 has no
  `onTestsRerun`, its reporters' `onTestRunStart` runs in the main process
  with no channel to the child, and `forceRerunTriggers` applies to
  `--changed` only, not to watch. A contract change in `rstest watch`
  therefore needs the run restarted; `pact test --watch` with Rstest has
  the same limit.

### 5.7 Other runners

The core holds everything that is not the runner's syntax, so another
runner (node:test, Playwright's test runner for end-to-end tests) is an
adapter of the same size. Playwright needs no adapter for the common
case: its `webServer` runs `vite dev`, whose plugin starts the network
(section 7), and `globalSetup` can lease a network through the host the
dev session runs. Neither is in the first release.

### 5.8 Targets

A test target is a network of `pact.toml`. The target is, in order:
`pact test --network NAME` (with `--node URL`), which `pact test` passes
the runner in `PACT_TOOLBOX_TEST_TARGET` as JSON; the plugin's or
preset's `network` and `node` options; `[test] network` and `[test]
node` in `pact.toml`, checked against `[networks]` when the manifest
loads; else the first local network. The plugin reads the target as its
config loads, through the toolchain's `testTarget`, since a devnet
target changes how files are scheduled. The same test file runs on every
kind, with the same fixtures:

- A local network: the host of 3.2, the project deployed in process
  once, a fork per worker reset for each file, a snapshot around each
  test. Every capability.
- A local network a running `pact devnet` serves (`node`): the host
  deploys the project to it over HTTP, keeping the journal in
  `.pact/test/deployments/<network>` apart from `pact dev`'s, snapshots
  the result through `/dev/snapshot`, and leases every worker that one
  network, reverting it to the deployed snapshot through `/dev/revert`
  for each file. Files run one at a time (5.2). Every capability; a
  devnet on SQLite (`--persist`) takes no snapshots and is refused. The
  devnet is attached by URL rather than found: a running devnet changing
  how tests run without being named would surprise.
- A remote network: each worker makes a key and funds `k:<key>` on every
  chain the deploy covers from the network's funding source (the
  development operator, testnet06's faucet). Where there is none, the
  network's `gas-payer` pays. The worker then deploys the project as
  `worker_manifest` rewrites it: every keyset guarded by the worker's
  key, and the home namespace a principal namespace of one of them. Two
  workers therefore never share contract state. The worker's accounts are made fresh under
  the names the local networks give theirs (`alice`, `bob`), plus
  `deployer`, and named in the lease's `freshAccounts`. No capability: a
  test that uses `time` or `snapshot` is skipped with the reason, and
  per-test isolation renews the fresh accounts (5.3).

The lease and the handle carry the capabilities as `{ snapshot, time,
mine }`. Making a worker's network goes through `kda_pact_network`'s
`Leases`, the one lease policy every host shares (made on a worker's
first lease, reset on later ones, dropped on a new base), through the
server host's `Workers`: `Forks` for a local network, the devnet and the
remote workers in `kda_pact_cli::test_host`. A slow make, a remote
deploy, runs outside the host's lock.

### 5.9 The playground's preview

The browser playground runs a project's TypeScript tests in its preview
with the real `@pact-toolbox/vitest` or `@pact-toolbox/rstest`, installed
as host packages. A test file therefore means the same there as under
`pact test`:

- The preview's runner (`@barqjs/arc-playground`) gives a test what
  Vitest does: the setup files, `inject` values and `process.env` an
  adapter declares; fixtures set up only when a test or hook destructures
  them; a `beforeEach`'s returned cleanup run after `afterEach`;
  `skip(note)`. `vitest` and `@rstest/core` imported by a package resolve
  to the runner as a test's own imports do.
- The adapter declares the runner's setup file (Vitest's or Rstest's, by
  `package.json`), provides the host handle, and answers the test host on
  the preview origin: `/test-host/lease`, and each worker's network
  below `/test-host/w/<worker>`.
- The networks are the Playground's (`testLease`, `testRequest`): the
  files' project deployed on a fresh network of its local network, as the
  playground's node starts, and a fork per worker through the same
  `Leases`, rebased when the manifest or a contract changes. A fork
  answers Chainweb's Pact API, `/make-blocks` and `/dev/*` from the same
  code the node's own routes use. A browser network's blocks run on a
  clock of their own, so a lease and `/dev/time` catch it up to the
  browser's.

The playground's node, its saved chain and its transaction log never see
a test. A file is its own worker in the preview, so `worker`-scoped
fixtures are file-scoped there. `virtual:pact-toolbox/network` is the
preview's module for pages and tests alike, so a component test that
renders the app reaches the dApp's network, not the test's lease.

## 6. `pact test`

### 6.1 One entry point

`pact test` runs the `.repl` tests as it does today, then, when the
project has a JS test runner configured, launches it, and closes with one
summary and one exit code. The JS runner's setup stays in its plugin, so
`vitest`, `vitest --watch`, `rstest`, an editor's test explorer and a CI
job that calls the runner directly all behave exactly as under `pact
test`. `pact test` starts no network for the JS tests; it passes the runner
only the target `--network` and `--node` name (5.8), in
`PACT_TOOLBOX_TEST_TARGET`.

### 6.2 Discovery

In order:

1. `[test] js` in `pact.toml`: `"vitest"`, `"rstest"` or `false`. A new
   table, parsed by `kda-pact-project`'s manifest with the usual located
   errors; absent means automatic.
2. Automatic: a `package.json` beside `pact.toml` (or in the nearest
   ancestor, for a monorepo whose JS package holds the contracts) whose
   dependencies or devDependencies include `@pact-toolbox/vitest` or
   `@pact-toolbox/rstest`. The plugin package, not the runner, is the
   signal: a project with Vitest for unrelated unit tests and no Pact
   integration is not run by surprise. Both present is an error asking
   for `[test] js`.
3. The runner's binary is resolved from `node_modules/.bin` up from the
   package directory; missing means exit code 2 with the install command
   for the detected package manager.

### 6.3 Running and reporting

- `.repl` files first: fast, no JS, and with `--fail-fast` a failure
  stops before the JS runner starts.
- The runner is started with inherited standard output and error, in its
  non-watch mode (`vitest run`, `rstest run`), with its default reporter
  for the terminal plus its JSON reporter written to
  `.pact/test/<runner>.json`. Rstest's command line names reporters
  without options, so `pact test` hands Rstest its `reporters` in
  `PACT_TOOLBOX_RSTEST_REPORTERS`, which the preset sets; a project
  config that sets `reporters` itself wins, and the run is then counted
  by its exit code. Arguments after `--` go to the runner
  unchanged. `pact test` maps the flags whose meaning is the same in
  every runner: `--fail-fast` (`--bail 1`), `--filter PATTERN` (the
  runner's file filter, as `pact test` filters `.repl` files by path) and
  `--reporter dot` where the runner has one.
- The combined summary is one block after both, as Hardhat 3 prints
  (1.3): the `.repl` counts from the report model, the runner's from its
  JSON report (Vitest's `numPassedTests`, `numFailedTests`; Rstest's
  `summary.passedTests`, `summary.failedTests`), and a total. With
  `--format json`, the report gains a `js` object holding the runner's
  name, its counts and the path of its JSON report; `--junit` writes the
  `.repl` suites and points to the runner's own JUnit output when
  configured.
- Exit code: 2 when either side could not run (arguments, a missing
  runner, a runner killed by a signal), else 1 when either reported a
  failure, else 0. A runner that wrote no JSON report counts by its exit
  code alone, as Hardhat falls back to `process.exitCode`.
- `--repl` or `--js` runs one side only.

### 6.4 Watch

`pact test --watch` with a JS runner hands the terminal to the runner's
watch mode, which reruns on contract changes (5.6), and runs the `.repl`
watcher beside it with the `summary` reporter, one line per changed file,
prefixed `repl`. Without a JS runner it is today's watcher. Whether the
`.repl` tests should instead appear inside the JS runner (section 10,
decision 6) changes this: with that integration, `pact test --watch` is
the runner's watch alone.

## 7. Bundler plugins

### 7.1 The development session is `pact dev`

`js-layer.md` section 8 had the plugin attach to a running `pact dev` or
start one; this design keeps that and makes `pact dev` the only
development session, for every bundler:

- Next re-forks the process that loads its config whenever the config
  changes or memory runs high (1.4), so a network inside that process
  would restart with it. A separate process survives; one implementation
  for every bundler is simpler than a separate process for Next and an
  in-process network for the rest.
- `pact dev` already starts the network, deploys and redeploys on save
  (`kda-pact-cli/src/dev.rs`). It gains three things: it writes generated
  code (`pact codegen`'s files) after each successful deploy, before it
  announces the deploy; it serves the `/dev/*` routes of 3.2, events
  included; and it takes `--parent-pid PID`, exiting when that process
  does, so a bundler that dies does not leave a network behind.
- A lock, `.pact/dev.lock` (process id, port, project root), written when
  the network listens and removed on exit, makes the start exactly once
  across processes: a plugin that finds a lock whose port answers
  `/health-check` for the same project attaches; a stale lock is
  removed.

The plugin's part lives in the core. It finds `pact.toml` from the
bundler's root, then attaches to a running session or spawns `pact dev
--parent-pid <bundler pid>` through the toolchain package's `pact` bin
(8.3), detached from the terminal, with its output prefixed `pact` in the
bundler's log. It waits for the first `deployed` event, so generated
code exists before the first compile, and subscribes to the events. On
close it stops the process if it started it. A developer who prefers the network in its own terminal runs `pact
dev` there, and the plugin attaches.

### 7.2 Contract changes

Saving a `.pact` file: `pact dev` redeploys (an upgrade through the
engine, governance included), writes the generated files whose content
changed, and emits `deployed` with the new revision and the changed
modules. The bundler's own watcher sees the generated TypeScript change
and hot-updates the modules that import it, as for any source file. The
runtime's development helper, `onDeployed(callback)`, listens to the same
event stream through `EventSource`, so an application refetches what it
reads from the chain; it works under every bundler because it does not
depend on one's HMR channel (webpack has none, 1.4).

A failed redeploy (a compile or type error, a refused upgrade) emits
`failed` with its location. The plugin forwards it to the bundler's
error overlay where one exists (Vite's `server.hot.send` with an `error`
payload, Rsbuild's dev server socket), the dev wallet shows it as a
banner in every bundler, and the terminal shows `pact dev`'s report. The
generated files are not touched, so the app keeps running against the
last good deploy.

### 7.3 Virtual modules

- `virtual:pact-toolbox/network`: the network the app talks to, as the
  runtime describes one (id, URL, bindings), plus `networks`, every
  network of the manifest the build may use. In development: the local
  network from `.pact/dev.json` (URL, namespace binding) and the public
  half of every development account. In a production build: the network
  named by the plugin's `network` option or `PACT_NETWORK`, its URL from
  the manifest or `kda-chainweb-version`, its bindings from the manifest
  and the committed deploy journal (`deployments/<network>/journal.jsonl`,
  which records the derived principal namespace), and no accounts. A
  production build with no network named is an error listing the
  manifest's networks; one naming the local network is refused unless
  `allowLocal` is set (for a preview build an end-to-end suite runs
  against `pact dev`).
- `virtual:pact-toolbox/dev-wallet`: in development, the dev wallet
  widget (`@pact-toolbox/dev-wallet`) mounted with the development
  accounts and keys read from `.pact/dev.json`; in a production build it
  resolves to an empty module, whatever imports it.

`load` decides from the bundler's own build signal (Vite's
`this.environment.mode`, Rsbuild's `api.context.action`, webpack's
`compiler.options.mode`, Next's phase), never from a mode name or
`NODE_ENV`, which is how pact-toolbox shipped development keys (1.1). As
a second line, a production build scans its output (`writeBundle` for
Vite, `processAssets` for Rsbuild, Rspack and webpack, Next's
`compiler.runAfterProductionCompile` over `.next`) for every development
secret key (the ten published keys and the project's derived ones) and
fails naming the file. A test per adapter forces a key into a build and
expects the failure.

### 7.4 The dev wallet in development builds only

- Vite: `transformIndexHtml` in a plugin with `apply: "serve"` adds
  `<script type="module" src="/@id/virtual:pact-toolbox/dev-wallet">`.
- Rsbuild: `modifyHTMLTags` when `api.context.action` is `dev`.
- webpack and Rspack without HTML plugins: the module is prepended to the
  entry in development mode.
- Next has no HTML hook. The template's root layout renders
  `<PactDevWallet />` from `@pact-toolbox/unplugin/next/dev-wallet`, and
  `withPactToolbox` aliases that module (`turbopack.resolveAlias` and
  webpack's `resolve.alias`) to the real widget only in the development
  phase and to an empty component otherwise.

### 7.5 SSR and server targets

Generated code imports `[codegen] runtime`, `@pact-toolbox/wasm` by
default. For server targets (Vite environments whose consumer is
`server`, Rsbuild environments targeting `node`, Next's server
compilers) the plugin aliases `@pact-toolbox/wasm` to `@pact-toolbox/node`,
which exports the same API natively; browser, worker and edge targets
keep the wasm package. Under Turbopack the alias is conditional on the
`browser` condition, which phase 5 verifies against Turbopack before the
adapter ships; if Turbopack cannot express it, Next server code uses the
wasm package, which also runs in Node.

### 7.6 Adapters

The core (unplugin) holds the virtual modules, the output scan and the
session client; lifecycles go through each bundler's own hooks, since
unplugin's `buildStart` runs on every webpack-like compilation (1.4).

- Vite, `@pact-toolbox/unplugin/vite`: `configureServer` awaits the
  session before the server listens; `closeServer` stops it when the
  reason is `close`, and the session handle lives on `globalThis` so a
  restart reuses it. Inert under Vitest (`process.env.VITEST`), where
  `@pact-toolbox/vitest` provides the virtual modules against the
  worker's network, so a shared `vite.config.ts` does not start a
  development network inside a test run, the pact-toolbox bug of 1.1.
- Rsbuild, `./rsbuild`: `onBeforeStartDevServer` (before the first
  compile) and `onCloseDevServer`, with a synchronous kill in `onExit`;
  the alias through `modifyEnvironmentConfig` for `node` environments.
- Rspack and webpack, `./rspack` and `./webpack`: `watchRun` once, in
  development mode only; `shutdown` and `watchClose` stop.
- Next, `./next`: `withPactToolbox(nextConfig, options)` returns Next's
  phase function and resolves a function-valued `nextConfig` itself. In
  `PHASE_DEVELOPMENT_SERVER` it ensures the session (the lock makes the
  re-forked child attach), writes `.pact/next/network.ts` and
  `.pact/next/dev-wallet.ts`, real files, since Turbopack has no virtual
  modules, and points `turbopack.resolveAlias` and webpack's
  `resolve.alias` at them. In the build phases it writes the production
  versions and registers the output scan; it never starts a network. An
  environment flag guards repeated work inside one process, as next-intl
  and Sentry do.

Each adapter is kept if its example test passes (`js-layer.md` section 8):
development with a contract edit reaching the page, and a production
build with the scan.

## 8. Scaffolding

### 8.1 `pact new`

`pact new NAME` keeps writing today's contracts-only project when it is
not on a terminal or is given no options. On a terminal it asks, in this
order, skipping what a flag answers and what an earlier answer decides:

1. Project kind: contracts only, or contracts and an app.
2. Framework (app only): React, Vue, Svelte, Solid, vanilla TypeScript,
   or Next.js.
3. Bundler (app, not Next): Vite or Rsbuild. Next brings its own.
4. Test runner (app): Vitest, Rstest, or none. The default follows the
   bundler, Vitest with Vite and Next, Rstest with Rsbuild, since each
   reuses its bundler's config and plugins; the other pairs are allowed.
5. Package manager: npm, pnpm, Yarn or Bun, defaulting to the one that
   launched it (`npm_config_user_agent`, which `npm create` and its
   peers set) or else to the lockfile in the parent directory, else npm.
6. Install dependencies now, and initialise git: yes by default.

Flags, for scripts and CI, one per question: `--app` or `--contracts`,
`--framework react|vue|svelte|solid|vanilla|next`, `--bundler
vite|rsbuild`, `--test vitest|rstest|none`, `--pm npm|pnpm|yarn|bun`,
`--no-install`, `--no-git`, and `--yes` to take every default. A flag
that contradicts another (`--framework next --bundler rsbuild`) is an
error naming both. A directory that exists and is not empty is refused
unless `--force`, which still never overwrites a file and lists what it
skipped.

Prompts are drawn in Rust by `kda-pact-cli` (a clack-style prompt crate,
so the look matches `create-vite`'s), from one question list that also
generates the flags, so the two cannot drift.

### 8.2 Templates

Templates live in one directory, `templates/` in this repository, and
are embedded into the `pact` binary at build time, so `pact new` needs
no network and a template always matches the `pact` that writes it.
They are layered, as `create-rstack` overlays its tool choices:

- `base/`: `pact.toml`, `pact/<name>.pact`, `pact/<name>.repl`,
  `.gitignore`. Today's scaffold, moved out of
  `kda-pact-project/src/scaffold.rs` into files.
- `app/<framework>-<bundler>/`: the app (entry, one page that reads and
  writes the project's module through generated code and a wallet
  connect button), `package.json`, `tsconfig.json`, the bundler config
  with the plugin, and an `index.html` where the bundler uses one.
- `test/vitest/`, `test/rstest/`: the runner config with the plugin or
  preset, and one test of the app's API and, for React, one component
  test.

Each layer has a small `layer.toml` with what it adds to `package.json`
(dependencies, devDependencies, scripts), merged in order; files are
copied with `{{name}}`, `{{namespace}}` and `{{version}}` substituted and
nothing else. The `@pact-toolbox/*` versions are the release's own.

An app project (React, Vite, Vitest) gets:

- `pact.toml` with `[codegen] out = "src/pact"` and `runtime = "wasm"`,
  and `[test] js = "vitest"`.
- `package.json` scripts: `dev` (`vite`), `build` (`vite build`),
  `test` (`pact test`), `codegen` (`pact codegen`); dependencies
  `@pact-toolbox/wasm`, `@pact-toolbox/wallet` and
  `@pact-toolbox/wallet-ecko`; devDependencies `@pact-toolbox/toolchain`,
  `@pact-toolbox/unplugin`, `@pact-toolbox/vitest`, `vite`, `vitest`,
  `typescript` and the framework's plugin.
- `vite.config.ts` with `pactToolbox()`, `vitest.config.ts` merging it
  with `pactToolbox()` from `@pact-toolbox/vitest`.
- `src/pact/`, generated once by `pact new` so the project type-checks
  before its first `dev`, and committed (decision 7).
- `.gitignore` adding `node_modules/`, `dist/` and `.pact/`.

On each release, CI generates, installs, type-checks and builds every
combination offered and runs its `pact test`, with the package manager
matrix on one combination. A combination that fails is not
offered.

### 8.3 `create-pact-toolbox-app`

`npm create pact-toolbox-app` (and `pnpm create`, `yarn create`, `bun
create`) must work on a machine without `pact` installed. The package is
a bin of a few lines that runs `pact new` with its arguments, through the
`pact` command the toolchain package provides: `@pact-toolbox/toolchain`
exposes the CLI as a library call of the native addon and ships a `pact`
bin over it (section 2). The wrapper therefore depends on the toolchain
and nothing else, and the prompts, flags and templates exist once, in
Rust.
The same bin gives every JS project `pact` through its own
devDependencies (`npx pact test`, the `test` script), with no pactup
step, at the version the project pins. `pactup` stays the way to install
`pact` outside a JS project.

## 9. Phases and migration

### 9.1 Phases

Costs are new code, tests included, at this repository's density; days
are one person's. Phases 1 and 4 need only Rust; the others need the
runtime pair's client (`js-layer.md` phase 2, with the `clock` option of
4.4) and the toolchain addon with project loading, codegen and the
in-process network and deploy.

1. Snapshots, time and the host (4 days, about 1,800 lines of Rust).
   `MemoryDb::rewind` with kept segments, `Network` snapshot, revert,
   replay, fork and clock offset, the host and its control routes in
   `kda-pact-server`, the routes on `pact dev`, and a benchmark. Done: a
   revert after a transfer on every chain of a 20-chain network takes
   under a millisecond. After a revert, every table on every chain equals
   its content at the snapshot (compared row by row against a network
   that never ran the reverted commands). A replayed segment gives the
   same state as running it, and two forks of one base diverge
   independently.
2. Test core and the Vitest adapter (4 days, about 300 lines of Rust in
   the addon and 1,200 of TypeScript). `startHost` in the toolchain glue,
   `@pact-toolbox/test`, `@pact-toolbox/vitest`, matchers, the virtual
   network module under test, watch handling. Done: the scaffold's app
   tests pass with four workers; the suite passes under
   `--sequence.shuffle` ten times in a row (isolation); a contract edit in
   watch mode redeploys and reruns; a component test sends through the
   app's own code.
3. Rstest adapter (2 days, about 400 lines of TypeScript). Done: the same
   suite passes under Rstest; the watch path of 5.6 is tested or the gap
   is documented in the package.
4. `pact test` orchestration (2 days, about 600 lines of Rust). `[test]`
   in the manifest, discovery, launching, the combined summary, JSON and
   exit codes, `--watch`. Done: a project with a failing `.repl` and a
   failing Vitest test exits 1 with both counted; a missing runner exits
   2; `pact test -- -t name` reaches Vitest.
5. Bundler plugins (5 days, about 1,500 lines of TypeScript and 500 of
   Rust). `pact dev`'s codegen after deploy, events, lock and
   `--parent-pid`; the unplugin core with the session client, virtual
   modules and output scan; the Vite, Rsbuild, Rspack, webpack and Next
   adapters; the dev wallet injection and the error overlay. Done: each
   adapter's example runs in development with a contract edit reaching
   the page without a reload of the network; a production build of each
   contains no development key (checked by scanning the output) and
   fails when one is forced in; Next works under Turbopack and webpack in
   development and builds without starting a network.
6. Scaffolding (4 days, about 900 lines of Rust and the templates). `pact
   new` prompts and flags, `templates/` with the layer merge, the CLI as
   an addon call and the toolchain's `pact` bin,
   `create-pact-toolbox-app`, the CI matrix. Done: every offered
   combination is created by `npm create pact-toolbox-app -- --yes` and
   by `pact new`, then installs, builds and passes `pact test`.
7. Migration (2 days, about 700 lines). Section 9.2. Done: the two
   pact-toolbox examples and its template migrate with the tools alone
   and pass `pact test`.

About 8,000 lines and 23 days. Phases 1 to 4 (12 days) give tested
contracts and apps from the command line without any bundler work.

### 9.2 Migration from pact-toolbox

- Configuration: `pact migrate` (`ecosystem-tools.md` phase 5) already
  turns `pact-toolbox.config.ts` into `pact.toml`; it also writes `[test]
  js` from the presence of Vitest and `[codegen]` from the unplugin
  options (`js-layer.md` 9.3).
- Tests: the codemod (`npx @pact-toolbox/unplugin migrate`, `js-layer.md`
  9.3) removes `createPactTestEnv`, `env.start`, `env.stop` and
  `env.client.deployContract` calls and their `beforeAll` and `afterAll`
  hooks, rewrites `env.client` to the `client` fixture and imports of
  `vitest`'s `test` in files that used the environment to
  `@pact-toolbox/vitest`'s. What it cannot rewrite (a test that deployed
  a contract the project does not list) it leaves with a comment naming
  the line.
- Commands: `pact-toolbox test` becomes `pact test`; `pact-toolbox
  start` becomes `pact dev`; `pact-toolbox prelude` has no replacement,
  since the local network installs the prelude itself.
- Plugins: `@pact-toolbox/unplugin/vite`, `/rsbuild`, `/rspack`,
  `/webpack` and `/next` keep their subpaths; the codemod rewrites the
  call where the signature changed (Next's curried
  `withPactToolbox()(nextConfig)` becomes `withPactToolbox(nextConfig)`).
  The `rollup`, `esbuild`, `farm`, `astro`, `nuxt`, `jest`, `loader` and
  `transform` subpaths go: they were starters, broken or replaced by
  generated files; their final release prints what replaces them.
- Packages: the final `@pact-toolbox/test` 0.x release prints that the
  package is now the runner core and to install `@pact-toolbox/vitest`;
  `pact-toolbox` (the CLI package) prints `pact`; `@pact-toolbox/init`
  prints `pact new`.

## 10. Decisions (approved)

All eleven decisions are locked in as follows:

1. **Test network topology:** Host process with one forked network per
   worker over loopback (deploy once, zero native code in workers, same
   HTTP transport as the app).
2. **Default isolation:** Per-test revert (`isolation: "test"`), with
   `"file"` and `"none"` opt-ins.
3. **Snapshot replay for `loadFixture`:** Built in Phase 1 (reverted
   segments kept as replayable branches rooted at the revert target).
4. **`pact` CLI binary:** Bundled inside `@pact-toolbox/toolchain` as a
   bin over the native addon so JS projects and `create-pact-toolbox-app`
   need no separate `pactup` install.
5. **Development network for bundlers:** Always attach to or spawn a
   `pact dev` child process (one uniform path across Vite, Rsbuild,
   Rspack, webpack and Next).
6. **`.repl` tests in JS runners:** Keep `.repl` tests in `pact test`
   only for the first release.
7. **Generated code (`src/pact/`):** Committed and verified in CI by
   `pact codegen --check`.
8. **`pact test` JS runner auto-discovery:** Auto-run only when
   `@pact-toolbox/vitest` or `@pact-toolbox/rstest` is present in
   `package.json` (unless overridden by `[test] js`).
9. **First-release templates:** React+Vite, React+Rsbuild, Next.js, and
   Vanilla TypeScript+Vite (Vue, Svelte, Solid follow once the matrix is
   green).
10. **Rstest adapter:** Included in the first release alongside Vitest.
11. **Plain webpack adapter:** Kept only if its example test passes.
