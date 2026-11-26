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

The extension runs `pact lsp` with `pact` from `PATH`; set
`pact.server.path` to use another binary. Lints, inlay hints and code
lenses are under `pact.lints.*`, `pact.inlayHints.*` and `pact.codeLens.*`.
Details in [vscode/README.md](vscode/README.md).

## Zed

Commit `editors/tree-sitter-pact`, set `rev` in `editors/zed/extension.toml`
to that commit, then run "zed: install dev extension" in Zed and pick
`editors/zed`. The extension runs `pact lsp` with `pact` from the worktree's
`PATH`; `lsp.pact.binary.path` in Zed's settings overrides it, and
`lsp.pact.settings` carries the server's settings. Details in
[zed/README.md](zed/README.md).

## Running tests

`pact test FILE:LINE` runs the transaction or expectation at that line of a
script, with every form before it as setup; `pact test FILE --name 'tx ->
label'` selects by name, and `pact test --list --format json` lists what
can be selected. Both editors build on these: VS Code shows a script's
transactions and expectations in the Test Explorer, Zed puts a run button
on each (`runnables.scm` and the task templates in
`zed/languages/pact/tasks.json`), and the language server's "Run" code
lenses do the same in any client.

## tree-sitter-pact

[tree-sitter-pact](tree-sitter-pact/README.md) is the grammar Zed uses for
highlighting, indentation and outline. It is editor integration only; the
compiler's parser is `crates/kda-pact-syntax`.
