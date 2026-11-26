# Pact playground

The Pact toolchain in the browser: `kda-pact-wasm` runs REPL scripts, the
check, the formatter and the language server in Web Workers, and the page is
a barq app on `@barqjs/arc`.

```bash
just wasm          # from the repository root: builds src/wasm (needs wasm-pack)
bun install
bun run dev
bun run build      # into dist/
bun run check      # barq check
```

`src/wasm` is generated and not committed; `just wasm` writes it.

## Layout

- `src/worker/session.worker.ts`: a REPL session over the page's files
  (`runScript`, `runUnit`, `eval`, `check`, `format`, `listTests`, `keygen`,
  builtin docs). A call that traps (nesting past the browser's stack) answers
  `stopped` and the worker closes; `src/pact/session.ts` starts a new one
  and hands it the files again.
- `src/worker/lsp.worker.ts`: the language server, standard LSP JSON-RPC,
  one message per `postMessage` as a string each way, diagnostics once edits
  pause.
- `src/App.tsx`: arc's `Workbench` with a `FileExplorer` over a
  `virtualFs` (the workspace, which the session worker reads as its files),
  `EditorTabs` of `CodeEditor`s on `languageClient`, and a bottom panel with
  the `Repl`, `ProblemsPanel` and `TestResults`; `CommandMenu` binds the keys,
  `ShareDialog` puts the workspace in the link. The server's Run lenses run
  through the page's session and its reference counts open the references
  panel; Verify is switched off, since no solver runs in a browser.
- `src/pact/language.ts`: Pact for `defineLanguage`, highlighting before the
  server's semantic tokens arrive.
- `src/pact/workspace.ts`: paths and URIs, the examples as trees, the shared
  state's shape.
- `src/examples`: the example workspaces, each tested by its own `.repl`.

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
