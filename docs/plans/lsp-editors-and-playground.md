# High-Performance LSP, Mature Editors, and Monaco Web Playground

Design plan for bringing `kda-pact-lsp`, the VS Code and Zed extensions,
`tree-sitter-pact`, `@barqjs/arc/monaco`, and the Pact web playground to
`rust-analyzer` / `gopls` parity.

## 1. Goals & Invariants

- **Sub-millisecond hot paths in `kda-pact-lsp`**:
  - Zero double-parsing: `FileModel` parses once; `kda_pact_repl::check::analyze_parsed` reuses `&Parse`.
  - Early-cutoff invalidation: every `FileModel` hashes its exported interface (`interface_hash`: module/interface names, definition names & declared types, schemas, capabilities, `use`s, `load`s — never whitespace, comments, or function bodies). Editing a body or comment invalidates only the edited file, never downstream dependents.
  - Single-flight analysis: concurrent workers asking for the same `(FileId, FileModel)` wait on one computation instead of stampeding `analyze_parsed`.
  - O(1) inverted workspace indexes: symbol name -> files, keyset -> files, interface -> implementing modules, plus recycled `FileId` slots.
  - Zero workspace scans on cursor movement: `documentHighlight` stays strictly file-local; `didChange` rebuilds `Lines` once per batch; open files stay responsive immediately while background indexing runs; `semanticTokens/full/delta` serves minimal diffs.
- **One implementation per concern**:
  - VS Code, Zed, and the web playground all drive the exact same `kda-pact-lsp` protocol and custom requests (`pact/openModule`, `pact/runnables`, `pact/gasReport`, `pact/serverStatus`, `pact/syntaxTree`, `pact/reloadWorkspace`).
  - `@barqjs/arc/monaco` lives alongside `@barqjs/arc/code` (keeping lightweight CodeMirror 6 `CodeBlock`/`CodeDiff`/`CodeEditor` intact) and connects Monaco's native providers directly to the existing `LanguageServer` WASM worker.
- **Every feature tested and benchmarked**:
  - Criterion/std latency benchmarks in `crates/kda-pact-lsp` pinning keystroke, highlight, hover, completion, references, and early-cutoff re-analysis latency.
  - Protocol integration tests for every new LSP method and bug fix.
  - Automated tests for `tree-sitter-pact` queries + Zed sync check, VS Code extension logic, and `@barqjs/arc/monaco` + playground build/typecheck.

## 2. Track 1 — `kda-pact-lsp` Engine, Semantics & Protocol

### 2.1 Performance & Core Engine
1. **`analyze_parsed`** (`kda-pact-repl/src/check.rs`): factor `run_parsed(src, parsed, ...)` so `Analyses` reuses `f.model.parse`.
2. **Early-cutoff interface fingerprint** (`model.rs`, `analysis.rs`): compute `FileModel::interface_hash: u64`; `Dep::Module` checks `(file_id, interface_hash)` instead of `Arc::ptr_eq`.
3. **Single-flight `Analyses`** (`analysis.rs`): per-`(FileId, model_ptr)` `InFlight` waiter using `Mutex` + `Condvar` (native; direct compute on single-threaded WASM), eliminating redundant concurrent `analyze_parsed` runs.
4. **Inverted workspace indexes** (`workspace.rs`):
   - `name_files: Arc<BTreeMap<String, Vec<FileId>>>` (updated incrementally on `set`/`remove`).
   - `keyset_files: Arc<BTreeMap<String, Vec<FileId>>>`.
   - `impls: Arc<BTreeMap<String, Vec<(FileId, u32)>>>` (interface bare name -> implementing modules).
   - `free_ids: Vec<FileId>` slot reuse.
5. **Hot-path fixes**:
   - `navigation::highlight`: scan only `file` (no `ws.references` workspace scan).
   - `server::change`: apply all incremental changes, rebuild `Lines` once; `didSave` skips rebuild when text equals buffer.
   - Non-blocking indexing: serve document-local requests (`hover`, `completion`, `definition`, `highlight`, `semanticTokens`, `formatting`, `foldingRange`, `selectionRange`, `inlayHint`, `documentSymbol`, `signatureHelp`, `codeAction`, `linkedEditingRange`) immediately while background indexing runs; defer only workspace-wide queries (`workspace/symbol`, `workspace/diagnostic`).
   - Cancel-aware `references` / `rename` / `incomingCalls`; single `ws.references` pass in `rename`; single `Analyses::get` per file in `inlay::type_hints`; direct FNV-1a hash in `diagnostics::result_id` (no JSON serialization).
   - `textDocument/semanticTokens/full/delta`: cache `(result_id, Vec<SemanticToken>)` per URI and emit minimal `SemanticTokensEdit` deltas.

### 2.2 Pact 5 Semantics & Mature IDE Capabilities
1. **Packages (`@pkg/...`) & live manifest reload**:
   - Wire `WorkspaceHost::packages()` from `ws.packages`, resolve `@pkg/...` in `navigation::load_target` and `lens::{run, verify}`.
   - Watch `**/pact.toml` and `**/pact.lock` in `didChangeWatchedFiles` and refresh `ws.packages` live; clean up packages when workspace folders are removed; add `pact/reloadWorkspace`.
2. **Scoping & First-Class Schema Fields**:
   - Fix `let` (parallel) vs `let*` (sequential) scoping in `FileModel`; make `Convert to let` / `Convert to let*` check inter-binder dependencies.
   - Index schema fields (`FieldRef` / `Resolved::Field`) in object literals `{ 'f: v }`, binding forms `{ 'f := x }`, and `(at 'f obj)`: goto-def, hover with field type, references, highlight, rename, and `"Fill missing schema fields"` code action.
3. **`@model` Property Language Support**:
   - Walk `@model [...]` expressions in `FileModel` so references to params, tables, schemas, and `defcap`s participate in goto-def, hover, references, highlight, semantic tokens, and rename (preventing silent breakage).
4. **Inferred Local Types, Capabilities & Defpacts**:
   - Record inferred local binder types `(Span, String)` in `kda-pact-typecheck::Report` -> `AnalyzedModule` and surface them in both `hover` (on locals) and `inlay::type_hints` (`let`/`let*`/lambda/object-bind bindings).
   - Transitive capability/signer summary (`requires`, `composes`, `acquires`, `@managed`, `@event`) in hover + capability-usage lints.
   - Defpact step children (`step`, `step-with-rollback`) in `documentSymbol` + `step N` inlay hints.
5. **`.repl` Intelligence, Gas, Runnables & Standard LSP**:
   - `begin-tx` / `begin-named-tx` / `expect*` entries (including unnamed `(begin-tx)`) in `documentSymbol`.
   - In-memory buffer overlay for `pact.run` / `pact.verify` / `pact/gasReport` so unsaved edits run and verify directly.
   - Standard LSP: `textDocument/linkedEditingRange`, `workspace/willRenameFiles` (updates `(load "...")` paths), `workspace/diagnostic`, `source.organizeImports` & `source.fixAll`, client `FormattingOptions` (`tabSize`/`insertSpaces`), and `interface` `"N implementations"` CodeLens.
   - Custom LSP requests: `pact/runnables` (structured test discovery for VS Code/Playground Test Explorer), `pact/gasReport` (per-test and per-form gas via `kda-pact-repl`), `pact/serverStatus` (index/cache/version metrics), `pact/syntaxTree` (debug tree inspector), `pact/reloadWorkspace`.

## 3. Track 2 — Tree-Sitter Grammar & Zed Extension

- **`editors/tree-sitter-pact/`**:
  - Support unnamed `(begin-tx)` in `runnables.scm` and `outline.scm`.
  - Support `(defcap (model_annotation))` in `runnables.scm`.
  - Add `"unit"` to `highlights.scm` builtin types; add `injections.scm` for `@doc` Markdown.
  - Add automated query test fixtures + sync check ensuring `editors/zed/languages/pact/*.scm` stays identical to `editors/tree-sitter-pact/queries/`.
- **`editors/zed/`**:
  - Check `$CARGO_HOME/bin` / `~/.cargo/bin` before triggering GitHub downloads.
  - Implement `label_for_completion` and `label_for_symbol` for syntax-highlighted labels.
  - Expand `semantic_token_rules.json` (`event`, `managed`, `declaration`) and `tasks.json` (`gas-report`, `dev`, `deploy`, `codegen`, `fmt`).

## 4. Track 3 — VS Code Extension & Test Explorer

- **Test Explorer (`editors/vscode/src/tests.ts`)**:
  - Batch/parallel file execution instead of per-unit serial subprocess loops.
  - Structured human-readable output + `TestMessage` with exact `location` and `expectedOutput`/`actualOutput` inline diffs.
  - Propagate transaction failures to child expectations; debounced refresh with `busy` indicator.
  - Fix coverage CWD bug (copy/parse `lcov.info` cleanly without detaching from workspace root).
  - Add **Continuous (Watch)** run profile and **Gas Profile** run profile (inline gas decorations + report), plus JS test suite (`pact test`) integration.
- **IDE Capabilities (`editors/vscode/`)**:
  - Wire `pact/openModule` read-only `pact-chain:` virtual document provider, `pact/serverStatus` (status bar tooltip + command), `pact/reloadWorkspace`, `pact/syntaxTree`, `pact/gasReport` (inline gas decorations + CodeLens).
  - Add commands & tasks for `pact dev`, `pact deploy`, `pact codegen`, `pact new`, `pact migrate`; fix `resolveTask` bug; add problem matchers for `test`/`run`/`verify`.
  - Polish TextMate grammar (`defproperty`, special forms, docstrings, schema fields, Pact 4 types), semantic token scopes (`event`, `managed`, `interface`), `snippets/pact.json`, `onEnterRules`, and unit/integration test suite.

## 5. Track 4 — `@barqjs/arc/monaco` & Web Playground

- **`../barq/packages/arc` (`@barqjs/arc/monaco`)**:
  - New subpath `./monaco` alongside `./code` (zero breaking changes to CodeMirror consumers).
  - `<MonacoEditor>` Barq component: reactive theme synced to `--arc-*` CSS custom properties, ResizeObserver layout, multi-model & read-only support, diff editor `<MonacoDiffEditor>`, lightweight `editor.worker`-only setup.
  - `createMonacoLspBridge(monaco, client)`: full LSP provider wiring over `LanguageClient` / JSON-RPC transport (diagnostics + related info, hover, completion + resolve + snippets, signature help, definition/declaration/typeDefinition/implementation, references/peek, document highlight, rename/prepareRename, code actions/lightbulb, inlay hints, CodeLens, semantic tokens + delta, folding, document symbols/outline, formatting/range/onType, linked editing, document links).
- **`playground/`**:
  - Switch main editor (and read-only deployed module views) to `<MonacoEditor>` + Pact Monarch grammar + `createMonacoLspBridge` talking to `lsp.worker.ts`.
  - Surface new LSP features: Symbol Outline / Go to Symbol, inline gas report & enhanced Test Explorer diffs, Code Actions / Peek Definition / Peek References / Rename / Inlay Hints / CodeLens, and Server Status indicator.
