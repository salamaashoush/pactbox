# Pact playground

The Pact toolchain in the browser: `@pact-toolbox/toolchain-wasm` runs REPL
scripts, the check, the formatter and the language server in Web Workers, and
the page is a barq app on `@barqjs/arc`.

```bash
just wasm          # from the repository root: builds @pact-toolbox/toolchain-wasm (needs wasm-pack)
bun install
bun run dev
bun run build      # into dist/
bun run check      # barq check
```

`packages/toolchain/dist` is generated and not committed; `just wasm` writes it.

## Layout

- `src/worker/session.worker.ts`: a REPL session over the page's files
  (`runScript`, `runUnit`, `eval`, `check`, `format`, `listTests`, `keygen`,
  builtin docs). It also holds the in-browser network, which lives as long
  as the worker. `deploy` and `plan` send the files' `pact.toml` project
  through `pact deploy`'s engine, or dry-run it. `local`, `send` and `poll`
  take a request as `pact -a` reads it, a send signed with development
  keys. `surface` is a module's outline as the language server reads it,
  with the checker's inferred types, beside `modules` and `describe`.
  `devAccounts`, `resetNetwork` and `scaffold` (`pact new`'s files) close
  the list. The worker serves its API with barq's `serveSession`, whose
  type (`SessionApi` in `src/pact/protocol.ts`) is the contract with the
  page. A call that traps (nesting past the browser's stack) stops the
  worker; `src/pact/session.ts`, a `workerSession`, starts a new one and
  hands it the files again.
- `src/worker/lsp.worker.ts`: the language server, served by
  `serveWasmLanguageServer`: standard LSP JSON-RPC, one message per
  `postMessage` as a string each way, diagnostics once edits pause, and a
  new server after a trap.
- `src/App.tsx`: the editor, laid out as `DESIGN.md` section 2 has it,
  as the configuration of `@barqjs/arc-playground`'s `createPlayground`,
  which owns the workspace, the documents, the language client and its
  sync, the projects (kept in IndexedDB with their binary files and their
  chain state, made from `pact new`'s templates, opened, renamed,
  duplicated, deleted, carried as ZIPs and shared as links), the tests, the
  preview and the standard commands. Its views (Explorer, Search and Tests,
  with the app's Modules, Deploy and run and Wallet; Settings is an editor
  tab from the gear) and panels are data, and the workbench draws the activity bar, the side bar,
  the panel's maximise and close, the title bar and the palette, keeps the
  layout under `pact-playground`, and registers the View commands with F6
  between parts. `src/pact/domain.tsx` is the Pact side it is configured
  with: the session, the networks and wallets, deploys, module pages and
  the REPL's commands. The editor area is a `DocumentArea`: workspace files
  go to the composition's `MonacoEditor`, with Run and Profile gas at the
  tab row's end, module sources to a read-only one, and module pages to
  `ModulePage`. The Tests view runs `.repl` scripts in the session and
  TypeScript tests (`*.test.ts`) in a worker of the preview origin, where
  `@pact-toolbox/vitest` gives them the local network, a client, the
  development accounts and Pact's matchers. Each test starts on the
  network as the last deploy left it, and the network returns to where it
  was when the test ends, as `pact test` isolates tests. A
  file pressed once in the Explorer, or a search result, opens as a preview
  tab until it is edited or its tab pressed twice; a problem or a test
  opens its file at its line. `syncDocuments` keeps every Pact file open in
  the language server, `workspaceProblems` lists its diagnostics, and the
  status bar shows the server starting or stopped and its work. The
  editor's commands (Format document on Shift+Alt+F, Rename, Go to
  definition, Peek references, Go to symbol) are `editorCommands`; Mod+S
  saves the project. The preview is the workbench's aside: barq's
  `PreviewFrame` on an origin of its own (`src/preview/`). The dev server
  starts that origin beside itself; a build takes it from
  `PLAYGROUND_PREVIEW_ORIGIN`, where `@barqjs/arc-playground/origin`'s files
  are served. The app runs the `@pact-toolbox/*` packages as built in this
  repository (`host-packages/`, `npm.packages`) and npm's for the rest; its
  local network is the preview origin, whose `/chainweb/` the page's session
  worker answers and whose `/dev/events` streams deploys as `pact dev` does;
  `virtual:pact-toolbox/network` is the network the title bar has chosen;
  and the dev wallet is a provider on the page whose requests the playground
  answers, its connection and signing approvals drawn here. The bottom panel
  holds the preview's Console, the REPL (arc-workbench's `Repl` with the playground's `:commands`,
  completion from the Pact language server through `languageCompletion`
  plus a deployed module's members, starters and a context strip), the
  `ProblemsPanel`, an Output `ConsoleLogView` and the Transactions log (a
  `RunLog`), each with its own actions. The title bar's network and chain,
  wallet and compilation target are arc's `ContextPicker`s, the same groups
  the palette's `quickPick`s (Choose network, chain, account, Open example,
  Open module) list; the `StatusBar` names the network in its tone and the
  signer, each opening its pick. Every action is in the palette with its keys;
  F6 moves between the side bar, the editor and the panel. The Modules
  view lists every module on the chosen chain, or all chains, by
  namespace, found by its name or a member's. A module opens as a page
  (`src/views/ModulePage.tsx`) on its code, read-only beside its outline,
  then its facts, members with declared and inferred types, table rows, and
  a comparison with the workspace's copy beside the deploy's dry run of it.
  The code is the document the language server reads through
  `pact/openModule`, in its namespace, with the modules it implements and
  uses registered the same way; a member, a search result or a definition in
  another module selects its definition there. Only `.pact`
  and `.repl` files reach the language server, whose lenses and hints, with
  the compilation target, are `defineSettings` settings: the Settings view
  and the palette turn them on and off, and they are kept between visits. Run lenses run through the page's session;
  Verify is off, since no solver runs in a browser.
- `src/views/CallForm.tsx`: a function's call, one field per parameter by
  its declared type (or the checker's inferred one). Read runs it through
  `/local` unsigned. Send opens the sender, gas, signers and the
  capabilities each scopes to (or an unrestricted signature, off until
  switched on, with a warning), and simulates signed as the send will be (the
  gas filling the limit), then sends. An object or list argument is built
  field by field with arc's `SchemaValueField` from the JSON Schema the
  engine gives its type; any argument can be written as Pact instead. The
  engine's `call` reads each argument by its type, so no value is
  converted here, and results and events are drawn by arc's
  `ValueInspector` from the values the engine describes. Every call and every
  command a deploy sends is kept in the Transactions panel, arc-workbench's
  `RunLog` over `runLogStore` (IndexedDB, per project), with the Pact detail
  of `TransactionDetail.tsx` and its events as a `TraceView`; Re-run fills
  the form again, and a watched read reruns after each send.
- `src/views`: the side bar's views besides arc's `FileExplorer` and
  `TestResults`. Search is arc-workbench's `WorkspaceSearch`, with
  replace. Deploy and run (`DeployView.tsx`) shows the manifest's networks,
  a remote one listed with why it waits, and each signer with the key it
  gives, a missing one named before anything is planned. The dry run's
  steps follow in plan order as a `TreeView` with each chain's outcome and
  gas, filled in place as a deploy's steps land. Then come the deployed
  modules, each opening its page, and the network's development accounts.
  Without a `pact.toml`, Deploy offers `pact new`'s files.
  `src/pact/deploy.ts` reads the report.
- `src/wallet`, `src/views/WalletView.tsx` and `src/worker/wallet.worker.ts`:
  the development wallet. Its own keys are the keystore's records, kept in
  IndexedDB as they are and sealed and opened in Rust inside a worker of
  their own; locking ends the worker. It holds the local network's
  development accounts too. Every call and deploy is signed through it by
  quicksign: the session builds the command unsigned, the wallet answers,
  and the session verifies each signature in Rust before anything is sent
  (`src/pact/signing.ts`). The gate is in Rust, on the payload: mainnet
  never, testnet only once turned on with a warning, a development key on
  the local network only. A development account signing on the local
  network asks nothing; every other signature opens the approval dialog
  (`Approval.tsx`). `wallet.html` mounts the same wallet in a shadow root,
  as a page of any framework would.
  Fund opens one dialog for any account, key, chain and amount, and asks
  testnet06's coin faucet for it; the local network has the
  same faucet module at the same principal (`packages/faucet`), so it
  funds the same way locally, run by `kda-pact-accounts`' funding flow
  with its node requests answered by the in-browser network.
- The status bar's network picks where the playground reads and calls: the
  local network, testnet06, mainnet01 (from `kda-chainweb-version`) or a
  node by its URL. A real network is read through the shared Rust client's
  fetch transport, which the playground does not have yet; until then a
  real network shows what it waits for.
- `src/pact/wasm.ts`: the one module the workers reach the wasm through.
- `src/shell.ts`: the few classes arc has no pattern for (the activity
  bar, a view that fills the side bar) and the delay before a quick run
  shows as a task.
- `src/pact/language.ts`: Pact as a `LanguageDefinition` for
  `defineMonacoLanguage`, highlighting before the server's semantic tokens
  arrive; TOML comes with arc-monaco.
- `vite.config.ts`: barq's `linked` option for the barq checkout beside this
  repository, and its `boot`, which puts the colour scheme and a skeleton of
  the workbench, at the sizes it was left at, into `index.html`.
- `src/pact/workspace.ts`: paths and URIs, the examples as trees, the shared
  state's shape.
- `src/examples`: the example workspaces, each tested by its own `.repl`;
  the token example is also a project (`pact.toml`) that Deploy sends.

## Before publishing

Every `@barqjs/*` dependency is linked from a barq checkout beside this
repository (`link:../../barq/packages/...` in `package.json`). The published
`0.2.0-next.3` packages are older than the arc this page uses: arc needs
aria's `overflow` and `action-group` entries, the compiler it needs emits
`readAttr` from core, and `@barqjs/arc` and `@barqjs/ui` are not on npm at
all. Once barq publishes a release with all of them, replace each `link:`
with that version:

- `@barqjs/arc`, `@barqjs/ui` (unpublished)
- `@barqjs/aria`, `@barqjs/core`, `@barqjs/css`, `@barqjs/lucide`,
  `@barqjs/primitives`, `@barqjs/router`, `@barqjs/server`, `@barqjs/web`,
  `@barqjs/vite`, `@barqjs/cli` (published, but too old for arc)
