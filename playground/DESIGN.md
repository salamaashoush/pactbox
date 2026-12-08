# The playground as an editor

A design for the whole playground: one editor with a place for every
function, a module explorer over the network, and deploy and call flows that
fit inside it. Nothing here is built yet beyond the Deploy panel and its
flicker fix; the build phases are at the end.

Screenshots referred to below are under `.ferridriver/artifacts/` in the
workspace root: `review/` for the current screens, `deploy/` for the Deploy
panel and the flicker fix.

## 1. What other tools teach

Remix, Solana Playground, Suiscan and SuiVision, the Aptos explorer,
Chainweaver, Scaffold-ETH's Debug Contracts, Hardhat Ignition, Foundry and
Tenderly were read for how they deploy and how they let a person call what
was deployed. Chainweaver's source is in `../kadena-refs/chainweaver`
(`frontend/src/Frontend/UI/ModuleExplorer`, `UI/Dialogs/CallFunction.hs`,
`UI/DeploymentSettings.hs`).

Worth taking:

- One environment switch, a local in-browser network first, with funded
  accounts and no signing prompts (Remix's VM).
- Read and write as two different actions, told apart at a glance (Remix's
  colours, Foundry's `cast call` and `cast send`, Scaffold-ETH's two
  columns). A read is one press, never a signing wizard.
- A module catalogue per chain that also covers what was already on the
  network, with interfaces and used modules as links (Chainweaver's
  explorer, Aptos's Code, Run and View tabs).
- Inputs built from types, never hand-quoted strings: integer and decimal
  fields that validate, a true or false choice, a keyset builder, nested
  editors for objects and lists (Scaffold-ETH's tuple editors). Value
  sources for an argument: the current account, a dev account's key, a
  principal (Solana Playground's account generators).
- Zero-argument reads shown as live values that refresh after each write
  (Scaffold-ETH).
- Simulate before sending, and show gas, events and the result as a value
  (Aptos's Simulate, Tenderly).
- Capabilities chosen from the module's defcaps with typed arguments,
  `coin.GAS` filled in, a signer per capability, unrestricted signing an
  explicit choice (Chainweaver's Grant tab), and a summary of what a
  signature allows before signing (Chainweaver's quicksign impact summary).
- A transaction log that persists, each entry opening to its command,
  signers, capabilities, result, events and gas, with Re-run filling the
  form again (Remix's terminal, Tenderly's Re-Simulate).
- Deploy and upgrade on one control whose label follows the state (Solana
  Playground).

To avoid:

- Losing deployed instances on reload or on switching network (Remix).
- Reads that go through the signing flow, or kinds of definitions that
  cannot be called (Chainweaver cannot call a defcap or defpact; Suiscan
  only entry functions).
- Raw-text fallbacks for compound values and capabilities typed as free text
  (Chainweaver, Remix's nested arrays).
- Results that drop gas and events (Chainweaver's preview), or a trace
  behind a mode switch (Tenderly's Dev mode).
- Choices disabled without saying why (Chainweaver's unrestricted-key box).
- Saved forms that break when the module changes. Forms are derived from the
  module as it is now (Solana Playground's "Test component is outdated").
- Editing a config file to reach an existing module (Scaffold-ETH).

## 2. Information architecture

Modelled on VS Code and Zed. Every function has one home; the command
palette reaches all of them.

- Activity bar, a column of icons at the reading start: Explorer (files),
  Modules, Deploy and run, Tests, Search. One press shows that view in the
  side bar; pressing the active one folds the side bar.
- Primary side bar: the active view. Its header names it and holds that
  view's actions (New file, Refresh, Collapse), and nothing else.
- Editor area: tabs of files, and of read-only module pages and module
  sources (section 4). Per-editor actions (Run, Format) sit in the editor's
  title row at its end, as VS Code's editor actions do, and in the palette.
- Bottom panel: Console (the REPL), Problems, Output (logs of runs and
  deploys, one channel each), Transactions and Analysis. Panel actions
  (clear, maximise, close) and a panel's filter sit at the tab strip's end.
  Analysis is one `ResultTree` grouped by kind: the target's diagnostics,
  circuits and storage under a ZK target, `pact.verify`'s verdicts in the
  verifier's words, and the gas of the last profiled script, with the
  chosen row's detail beside it and Analyse again in its title bar. Test
  coverage is the Tests view's Coverage section and the gutter.
- Status bar: network (Local, 2 chains), chain (0), account (alice), then
  diagnostics, task progress, cursor and language. Network, chain and
  account are buttons that open their pickers; the language follows the
  file (TOML for `pact.toml`).
- Command palette: every action, grouped by view, with its key. Labels are
  imperative and without articles ("Run script", "Deploy project", "Open
  module"), the shape VS Code uses.
- The top bar shrinks to the title, the example picker as a menu ("Open
  example"), Share and the theme. Run, Run tests and Deploy leave it: each
  lives in its view and in the palette.

Keys: Mod+Enter runs the current script, Mod+Shift+T runs the tests,
Mod+Alt+D deploys, Mod+Shift+E, M, D, T and F show Explorer, Modules, Deploy
and run, Tests and Search, Mod+J toggles the bottom panel, Mod+K the
palette.

## 3. Deploy and run

One flow, top to bottom, in the Deploy and run view:

1. Network. A select over the manifest's networks: Local (in-browser) now;
   testnet, mainnet and custom networks once the engine's remote driver
   runs in the browser (`docs/plans/project-and-deploy.md` 2.9). A network
   that cannot be used yet is listed, disabled, with the reason.
2. Signers. Each signer the manifest names, mapped to a key source: a dev
   account on the local network, later a wallet adapter account. Missing
   keys are named before anything is planned.
3. Plan. A dry run (`pact deploy --dry-run`'s reads) lists the steps in plan
   order with what each would do on each chain: install, upgrade, skip,
   refuse with the reason, the gas estimate. Nothing is sent.
4. Deploy. One button, labelled Deploy or Upgrade from the plan. The plan's
   list fills in place as steps land: each row keeps its height, the status
   column has a fixed width, a step's chains open only when they disagree or
   one was refused or failed, the reader's own opening and closing is kept
   across deploys, and a busy indicator appears only once a run outlasts
   200 ms. Refusals and failures link to their source line.
5. Deployed. The project's modules, each a link into the Modules view.

Accounts live in this view too: the network's dev accounts as `pact dev`
prints them (name, account, public key, secret masked with copy).

Every command the playground sends (deploy steps and calls) is a row in the
Transactions panel: time, chain, request key, kind (local or send), the
code's first form, status, gas. A row opens to the command, signers and
their capabilities, the result as a Pact value, events, block height, and a
Re-run that fills the call form again. The log is kept in the session's
storage with the workspace, so a reload does not lose it.

## 4. Module explorer

The Modules view browses every module on the selected network and chain,
not only the workspace's: the prelude (`coin`, `ns`, `util.*`), packages, and
the project's own. It is a tree grouped by namespace, with a search over
module and definition names, and a scope switch between "this chain" and
"all chains" (a module missing on some chains says which).

Choosing a module opens a module page in the editor area:

- Header: qualified name, hash, governance (keyset name or capability, a
  link), interfaces implemented, used modules (links), and availability per
  chain with each chain's hash where they differ.
- Functions: each with its declared signature and, where a type is not
  declared, the type checker's inferred one marked as inferred; its docs;
  Call.
- Capabilities: managed or not, the manager function, arguments with types,
  docs. A capability can be scoped in a call from here.
- Pacts: steps and their rollbacks, with Call for the first step and
  Continue for a pending one.
- Tables: schema fields with types; rows a page at a time. Pact keeps a
  module's tables from code outside the module (`Module admin is
  necessary`), so `/local` cannot read them: the rows come from the
  chain's own database, as an explorer's indexer reads them, each value as
  `show` renders it.
- Schemas, constants, keysets the module names.
- Source: the code as the chain holds it (`describe-module`), read-only,
  with hover and go to definition from the language server.
- Compare: the chain's source against the workspace file that defines the
  module, in a diff, with the breaking-change check's findings beside it.
- Actions: Call, Open source, Copy qualified name, Compare.

Signatures come from the same lowering and type checking the language
server and the deploy's surface check use (`pactbox-project`'s `surface`,
`pactbox_repl::check::analyze`), run on the source the chain returns, so
the form a call shows is the one the compiler sees.

### Calling

A call form is generated from the signature, one field per argument:

- `string`, `integer`, `decimal` (held as text so no float touches it),
  `bool`, `time`; `keyset` and `guard` through a builder over dev account
  keys and a predicate; `object{schema}` as a nested group from the schema;
  `[T]` as a list editor; an untyped argument as a Pact expression field.
- Every field can switch to a Pact expression, for a value no form can say.
- Value sources beside a field: the current account, a dev account, a
  principal.

Two actions, always both visible and visually distinct:

- Read: `/local`, no signature, one press. The result appears under the
  form.
- Send: opens the send settings in place: sender and gas payer, signers,
  and for each signer the capabilities it scopes to (the module's defcaps
  with typed arguments, `coin.GAS` filled in), unrestricted signing as an
  explicit switch with what it allows. A simulation through `/local` with
  those signers runs first and shows gas (which fills the gas limit),
  events and the result; then Send. Progress reads sent, then in block N.

Results are Pact values drawn as the REPL draws them, with objects and lists
as a tree that folds; events as name and parameters; gas; the request key
with copy, opening the transaction in the Transactions panel.

Zero-argument functions marked as reads (a `defun` whose body only reads)
cannot be known statically, so the module page offers "Watch" on any
function: a watched read reruns after every send and shows its value at the
top of the page.

### Wallets

Signing is the engine's `Sign` request (`project-and-deploy.md` 2.9). In
the playground the dev wallet answers it with the dev accounts' keys, which
exist only on the local network. Wallet adapters (the JS tooling's, browser
extensions, WalletConnect) answer the same request later; the account
picker lists their accounts beside the dev ones, and a remote network
refuses dev accounts with the reason.

## 5. Visual system

- arc tokens only. One radius scale: the theme's `0.375rem`, arc's
  `rounded.sm` for rows and `rounded.md` for inputs and chips; no
  surface inside a panel draws its own card edge.
- One density: compact. Rows 24 px (tree, table, list), panel toolbars
  32 px with 4 px block and 8 px inline padding, 13 px interface text,
  12 px secondary text, the code font for values and keys.
- One status vocabulary: an icon in a tone plus a word, the same glyphs
  everywhere (passed and installed share the check, failed the cross,
  refused the warning triangle, skipped the dash, running a spinner). Counts
  are toggle chips in panel toolbars, never coloured pills beside them.
- Buttons: one primary action per view (Deploy in Deploy and run, Read and
  Send in a call form), everything else ghost or icon buttons with
  tooltips; outline only for secondary actions inside a form.
- Lucide icons throughout; one icon per concept (FileCode for a Pact file,
  Box for a module, KeyRound for a keyset, Zap for a capability, Table for a
  table, Rocket for deploy, Send for a transaction).
- Every view has an empty state (what fills it, and the action), a loading
  state that holds the final layout, and an error state with the reason and
  a way out.
- No layout shift during runs: fixed-width status and gas columns, content
  updated in place, busy indicators delayed.
- Keyboard: every tree and list is one Tab stop with arrows; Enter opens,
  Space selects; F6 moves between side bar, editor and panel.
- Dark and light from the same tokens, checked on every screen.

arc components to use: `Workbench`, `ResizablePanelGroup`, `FileExplorer`,
`TreeView`, `EditorTabs`, `CodeEditor`, `CodeDiff`, `ResponsiveTabs`,
`Repl`, `ProblemsPanel`, `TestResults`, `ConsoleLogView` (Output),
`DataTable` compact (Transactions, table rows, accounts), `DescriptionList`,
`Status`, `SegmentedControl`, `ToggleGroup` chips, `StatusBar` and
`StatusBarItem`, `CommandMenu`, `confirm()`, `MaskedValue`, `CopyButton`,
`EmptyState`, `InlineAlert`, the form fields (`TextField`, `SelectField`,
`SwitchField`, `RepeaterField`), `JsonSchemaFields` for a schema's shape,
`IconButton`, `ActionMenu`.

## 6. Review of the current playground

Screen by screen; each line is a fix for the build phase.

Top bar (`review/01-console.png`):

- Four button treatments in one row: Run filled, Run tests and Deploy
  outline, Format and Share ghost, the theme an icon.
- Run tests and Deploy repeat the Tests panel's Run all and the Deploy
  panel's Deploy; Format is an editor action.
- The example picker is a native select, styled unlike every other control.

Explorer:

- The header is uppercase tracked text ("WORKSPACE"), the bottom tabs
  sentence case; its actions show only on hover (UX-FINDINGS 5).
- `pact.toml` and `.gitignore` share the generic file icon.

Editor (`review/02-tests.png`):

- Underline tabs rather than editor tabs (UX-FINDINGS 5).
- A code lens line over nearly every form ("Run transaction", "Run test",
  "3 references") adds a 20 px gap per form; with parameter-name inlay
  hints on every call, the text is hard to scan. Lenses belong to
  transactions and the file; references and hints want a setting.
- `pact.toml` opened as Pact until this change, and the status bar still
  says "Pact" for it.

Bottom panel:

- No panel actions (clear, maximise, close) at the tab strip.
- Console: the REPL's own "Pact REPL" header repeats the tab
  (UX-FINDINGS 5); every trace line is the same blue, so results and prints
  look alike.
- Problems (`review/03-problems-empty.png`): its toolbar (filter chips and a
  full-width search) is taller than the Tests and Deploy toolbars; the empty
  state is a bare line.
- Tests (`review/02-tests.png`, `review/07-narrow-1024.png`): the suite is
  folded, so a run shows one row; the result pane drops below the tree under
  a wide container step, leaving most of the panel empty; Run all is
  outline, Rerun failed ghost.
- Deploy (`deploy/1-installed.png`, `deploy/5-accounts.png`): one toolbar
  mixes an outline button, a segmented control and toned pills, three chip
  shapes; outcome detail rows are 40 px (`DescriptionList`) beside 24 px tree
  rows; the accounts table's rows are 36 px; a plan error swaps the panel
  for a `ProblemsPanel` with a toolbar of its own.

Across screens:

- Three status vocabularies: TestResults' circle icons, `Status` dots, and
  toggle chips with counts.
- Three toolbar paddings: TestResults' 8 px all round, ProblemsPanel's, and
  the Deploy panel's 12 by 6.
- Empty states: bare text (Tests, Problems) and `EmptyState` (Deploy).
- Palette labels mix "Run the script" with "New file".
- The status bar has no network, chain or account.

Flicker, fixed in this change (`deploy/flicker-before-*.png` against
`deploy/flicker-after-*.png`). Measured in headless Chrome with a mutation
observer and a per-frame recorder through a redeploy after opening two
steps:

- Before: each deploy remounted the step tree (a keyed `Show`). The
  reader's open steps closed (9 rows to 5), and 105 nodes were removed for
  10 added. The button read "Deploying" and the status bar showed a task
  for one frame, since a deploy of two chains takes about 17 ms, and the
  label's width shifted the toolbar.
- After: the tree stays mounted (same element), open steps stay open, a
  deploy that changes nothing removes 9 nodes and adds 7 (text only), the
  button keeps its label and width, and the task shows only after 200 ms.
  One frame state from start to end.
- Left: aria's tree builds new row nodes whenever its items change, so a
  deploy that does change an outcome redraws every row (finding 2 below).

## 7. arc findings

What the design needs that arc lacks or gets in the way of; none changed in
barq yet.

1. No activity bar or side bar view container: `Workbench` has `bar` and
   `status` only. Proposed: `activity` items and a `sidebar` slot whose view
   follows the active item, remembered per workspace.
2. `@barqjs/aria`'s tree keys rows by node object, and the collection is
   rebuilt when items change (`aria/src/tree.tsx`, `TreeRows` and
   `buildCollection`), so every row redraws on any change. It hits
   TestResults and ProblemsPanel too. Proposed: reuse nodes by key.
3. `TreeView` either selects on press or runs `onAction` on press; there is
   no "press selects, Enter or double press opens", which an explorer
   needs.
4. `DescriptionList` has no compact density (12 px block padding per pair).
5. No value inspector: a structured value as a folding tree with types
   (`ConsoleLogView` opens a JSON line in place only).
6. No editable schema form: `JsonSchemaFields` reads a schema but does not
   edit a value. Proposed: a schema-driven form over arc's fields, which the
   call forms would drive from Pact types.
7. `StatusBar` tasks have no show-after delay, so quick tasks flash.
8. No shared compact panel toolbar: TestResults, ProblemsPanel and
   CheckResults each draw their own, and `PanelToolbar` is page scale (a
   heading, 32 px minimum, 16 px gaps).
9. Two outcome glyph systems, TestResults' icons and `Status`' dot. One
   tone-and-icon primitive would serve both.
10. The bottom tab strip (`ResponsiveTabs`) has no end slot for panel
    actions.
11. Carried over from UX-FINDINGS: editor tabs variant, the REPL's
    repeated title, the dev diagnostics pill over the status bar.

## 8. What the wasm API needs

The in-browser network already runs `/local`, `/send` and `/poll`
(`pactbox-network`, `Network::local`). The page needs them through
`pactbox-toolchain-wasm`, each returning JSON as `pact` prints it:

- `local(chain, code, data, signers)` and `send(...)` with `poll(keys)`,
  results with events, gas, block height and continuation.
- `modules(chain)` (`list-modules`), `describe(chain, name)` (code, hash,
  interfaces, governance), and `surface(chain, name)`: definitions with
  declared and inferred types, docs, capabilities with managers, tables
  with schemas.
- `plan()`: the dry run, and `resetNetwork()`.
- The language server reading on-chain sources as read-only documents under
  their own URI scheme, so a module's source tab has hover and go to
  definition.

This change added two smaller ones: `scaffold(name)` and
`Playground.devAccounts()`.

## 9. Build phases

Costs are working days for one person, arc work included where named.

1. Shell (4 to 5): activity bar and side bar views, the bottom panel
   reorganised, status bar items, every action in one place and the
   palette, and every item in section 6. arc findings 1, 3, 4, 7, 8 and 10
   (2 of the days).
2. Network API (3 to 4): section 8's wasm additions with native and Node
   tests, and the language server's on-chain documents.
3. Module explorer (4 to 5): the tree over the network, module pages,
   source, tables with paged rows, compare. arc finding 2.
4. Calls and transactions (5 to 6): generated forms, Read and Send with
   simulation, capability scoping, results as values, events, the
   Transactions panel and its persistence, Watch. arc findings 5 and 6
   (2 to 3 of the days).
5. Deploy and run (2 to 3): network and signer choice, the dry-run plan,
   steady progress, deployed modules linking to the explorer.
6. Wallets and remote networks (3 to 5, after the engine's remote driver
   lands): wallet adapters answering `Sign`, testnet and custom networks
   through the browser's fetch, paced by the node's own limits.
