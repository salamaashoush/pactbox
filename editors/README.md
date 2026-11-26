# Editor support

Both integrations run the same language server, `pact lsp`, which provides
diagnostics, semantic highlighting, completion, hover, navigation,
formatting, inlay hints and code lenses. Install it first, from the
repository root:

```sh
cargo install --path crates/kda-pact-cli
```

## VS Code

```sh
cd editors/vscode
npm install
npm run compile
npx @vscode/vsce package --allow-missing-repository --skip-license
code --install-extension pact-0.1.0.vsix
```

The extension runs `pact lsp` with `pact` from `PATH` or Cargo's bin
directory, and offers to install it when neither has one; set
`pact.server.path` to use another binary. Beyond the server's features it
adds commands (run a script or the unit at the cursor, verify a module,
check the workspace, a `pact repl` terminal fed from the editor), a
verification view, Test Explorer runs with coverage, `pact` tasks and a
status bar item. Settings are `pact.lints.*`, `pact.inlayHints.*`,
`pact.codeLens.*` and `pact.verify.*`. Details in
[vscode/README.md](vscode/README.md).

## Zed

Commit `editors/tree-sitter-pact`, set `rev` in `editors/zed/extension.toml`
to that commit, then run "zed: install dev extension" in Zed and pick
`editors/zed`. The extension runs `pact lsp` with `lsp.pact.binary.path`
from Zed's settings, else `pact` from the worktree's `PATH`, else one it
downloads (see Release assets); `lsp.pact.settings` carries the server's
settings. Details in [zed/README.md](zed/README.md).

## Running tests

`pact test FILE:LINE` runs the transaction or expectation at that line of a
script, with every form before it as setup; `pact test FILE --name 'tx ->
label'` selects by name, and `pact test --list --format json` lists what
can be selected. Both editors build on these: VS Code shows a script's
transactions and expectations in the Test Explorer, Zed puts a run button
on each (`runnables.scm` and the task templates in
`zed/languages/pact/tasks.json`), and the language server's "Run" code
lenses do the same in any client.

## Highlighting

The language server's semantic tokens are the primary highlighting: names
are classified by what they resolve to, with Pact's kinds as modifiers on
standard token types (`capability` and `event`/`managed` on functions,
`table` on variables, `keyset` on strings, `defaultLibrary` on natives,
`documentation` on docstrings, `declaration` on definitions). VS Code maps
them to TextMate scopes (`semanticTokenScopes`), Zed through
`zed/languages/pact/semantic_token_rules.json`. The TextMate grammar and the
tree-sitter grammar only cover what is there before the server answers.

## tree-sitter-pact

[tree-sitter-pact](tree-sitter-pact/README.md) is the grammar Zed uses for
highlighting, indentation, outline, text objects and run buttons. It is
editor integration only; the compiler's parser is `crates/kda-pact-syntax`.

## Release assets

The Zed extension downloads `pact` from the latest non-prerelease GitHub
release of `salamaashoush/kadena-rs` when it is neither configured nor on
`PATH`. A release must carry one archive per platform, named
`pact-<target>.<ext>`, with the binary at the archive's root:

- `pact-aarch64-apple-darwin.tar.gz`, `pact-x86_64-apple-darwin.tar.gz`
- `pact-x86_64-unknown-linux-gnu.tar.gz`, `pact-aarch64-unknown-linux-gnu.tar.gz`
- `pact-x86_64-pc-windows-msvc.zip`, holding `pact.exe`

## The earlier editor repositories

`salamaashoush/tree-sitter-pact` and `salamaashoush/pact-zed` came before
these. Measured over the same 17,546 files (all of `pact-corpus` and every
`.pact`/`.repl` file in pact-5), the old grammar leaves ERROR or MISSING
nodes in 1,623 files: 106 of 4,299 in `pact-corpus/*/latest`, 6 of 121 in
`pact-tests/pact-tests`, 22 of 372 `.repl` scripts. This one does in 45,
none outside the old grammar's failures, and the compiler's parser rejects
all 45. The old grammar models each special form (`if`, `with-read`,
`cond`, ...) with fixed arity and children, so any form it did not
anticipate is an error; this one names only the forms queries need and
reads the rest as lists. The old node names (`s_expression_head`,
`def_identifier`, `module_governance`) were more specific; the queries here
recover the same distinctions with fields and anchors.

Ported from the old repositories: `textobjects.scm` (in Zed's capture
names), `tags.scm`, `locals.scm` and `folds.scm` for other tree-sitter
hosts, `defproperty` nodes and object `pair` nodes, highlighting for
special forms by category, builtin types, schema fields, object keys,
`use`/`implements` targets and module governance, outline entries for
`defproperty`, REPL transactions and expectations and a table's schema,
and downloading `pact` when it is missing. Not ported: the old hardcoded
list of natives (the server marks natives with `defaultLibrary` from the
real native table), `ALL_CAPS` names as constants (in Pact they are
usually capabilities), an empty `injections.scm`, Zed slash commands
(removed from Zed in favour of MCP servers), and the node, Go, Python,
Swift and Rust bindings, which no editor here loads.
