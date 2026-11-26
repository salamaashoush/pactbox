# Notes on prior work

Two earlier projects by the same author, cloned read-only into
`../kadena-refs`, read for what could inform this repository later. Neither
was built or run for these notes; the facts come from their code, docs and
git history.

## pact-playground

`../kadena-refs/pact-playground`, one commit (2025-07-06).

- Not a browser engine. An Axum WebSocket server (`crates/pact-playground`,
  about 22k lines of Rust) runs the Haskell `pact` binary as a child
  process, in a Docker container, or as `pact -s`. Modes: REPL, module,
  check, format, an interactive PTY REPL and piped input.
- Most of the server is operations code: JWT and API-key auth with
  Postgres, mTLS, a circuit breaker, caches, pools, Prometheus and nginx
  configuration.
- The UI is a React 19 component library (`packages/playground`) with
  Monaco, xterm.js, zustand and resizable panels, plus a Vite demo app
  (Playwright specs) and an admin dashboard. It has a file explorer for
  `.pact`/`.repl`/`.json` files persisted in local storage, a REPL terminal,
  an output panel, a command palette, themes and settings.
- Missing: transaction signing ("Wallet integration coming soon!" in
  `components/TransactionBuilder.tsx`), sharing and permalinks, deploying
  to a real chain, an example gallery, and a gas display (the result type
  has a `gas` field nothing renders).
- Highlighting is a hand-written Monarch tokenizer and a static completion
  list (`src/monaco/pact-language.ts`); there is no language server.

For a playground built on these crates compiled to `wasm32`, with
`kda-pact-repl` and `kda-pact-vm` in a Web Worker and `kda-pact-lsp` behind
Monaco, the reusable parts are the UI components
(`components/{FileExplorer,Terminal,VSCodeLayout,CommandPalette}.tsx`,
`store/files.ts`) and the message envelope in
`crates/pact-playground/src/types.rs` (`{id, msg_type, session_id, data}`
with execute requests and a mode enum) as the worker protocol. The server
and its operations stack are not needed once evaluation runs in the
browser.

## pact-rs

`../kadena-refs/pact-rs`, a fork of pact-5 at 5.3 (last commit 2025-07-06)
with an unfinished Rust port in `rust-migration/crates/` and additions to
the Haskell side.

- Crates: `pact-syntax` (logos lexer, hand-written parser, an index arena
  for the AST), `pact-core` (values, errors, capabilities, a gas meter),
  `pact-ir`, `pact-cek` (CEK machine and builtins), `pact-compiler`
  (pipeline, module hashing), `pact-db` (SQLite), `pact-crypto`,
  `pact-schema` (type inference), `pact-eval`, `pact-lsp` (tower-lsp),
  `pact-server` (Axum), `pact-cli`, `pact-repl`, `pact-modules`. About 630
  tests and 150 `todo!`/TODO markers.
- Its own status file puts the CEK machine at about 60% and builtins at
  116 of 137, and records the evaluator crate not compiling. No
  formatter, no typechecker equivalent to Pact's, no wasm target, no
  fuzzing, no conformance harness against the reference binary.

What could inform the crates here:

- `kda-pact-syntax`: the property tests in
  `pact-syntax/src/{lexer,parser}/property_tests.rs` and the benchmark
  layout in `pact-syntax/benches/syntax_benches.rs` (lexer, parser and
  pipeline over simple, complex and module inputs; no numbers recorded).
- `kda-pact-lsp` and `kda-pact-fmt`: the fork's Haskell language server
  features (`pact-lsp/Pact/Core/LanguageServer/*.hs`) and formatter
  (`pact/Pact/Core/Formatter.hs`) as checklists.
- `kda-pact-conformance` and examples: `pactlings/` (exercises run against
  `pact`), `pactzombies/`, and `getting-started-with-pact/chapters/` (22
  chapters with sizeable NFT, DEX and DAO contracts) are extra corpora.

Not worth taking: the evaluator monad in `pact-cek/src/monad.rs` (boxed
closures per bind, no trampoline), the gas meter's invented constant costs
and flat per-step charge, `Decimal` as an unbounded rational
(`pact-core/src/values/numeric.rs`), which does not match Pact's decimal
semantics, and the duplicated error and value types across crates.
