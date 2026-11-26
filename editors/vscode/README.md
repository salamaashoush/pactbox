# Pact for VS Code

Language support for Pact `.pact` and `.repl` files. The extension starts
the `pact lsp` language server, which provides diagnostics, semantic
highlighting, completion, hover, navigation, inlay hints and code lenses.
A TextMate grammar gives basic highlighting before the server answers.

## Install

1. Put the `pact` binary on `PATH`, from the repository root:

   ```sh
   cargo install --path crates/kda-pact-cli
   ```

2. Build and package the extension:

   ```sh
   cd editors/vscode
   npm install
   npm run compile
   npx @vscode/vsce package --allow-missing-repository --skip-license
   ```

3. Install the `.vsix` it produced:

   ```sh
   code --install-extension pact-0.1.0.vsix
   ```

   or run "Extensions: Install from VSIX..." from the command palette.

## Finding `pact`

`pact.server.path` names the binary, `pact` by default. A bare name is
looked up on `PATH` and then in Cargo's bin directory (`$CARGO_HOME/bin`,
else `~/.cargo/bin`), which an editor started from a desktop launcher often
lacks on its `PATH`. When neither has it, the extension offers to run
`cargo install` in a terminal and starts the server once that terminal
closes.

## Commands

All under "Pact:" in the command palette; the status bar item lists them
too.

- Run File, Run Transaction or Test at Cursor: the server's `pact.run`, the
  same as the "Run" code lenses; failures show as diagnostics.
- Verify Module: proves the `@model` properties of the module around the
  cursor with the server's `pact.verify`. Results, from here or from the
  "Verify" code lens, fill the Pact Verification view in the Testing side
  bar: one row per property or invariant, its verdict, the counterexample
  in the tooltip, and a click goes to it.
- Check Workspace: runs `pact check .` in each folder as a task; findings
  go to Problems through the `$pact` problem matcher.
- Open REPL, Send Selection or Form to REPL (Cmd/Ctrl+Alt+Enter), Load File
  in REPL: a `pact repl` terminal. Without a selection, the outermost form
  around the cursor is sent, found through the server's selection ranges.
- Restart Language Server, Show Language Server Output.

The `pact` task type runs `check`, `test`, `test --coverage` and
`fmt --check` on a folder ("Tasks: Run Task").

## Tests

Every `.repl` script's transactions and expectations appear in the Test
Explorer, listed with `pact test --list --format json`. Running one runs
`pact test FILE:LINE`: the forms before it run as setup, then the unit,
and the run stops there. "Run with Coverage" runs the scripts holding the
selected units whole with `pact test --coverage` and shows line, branch
and function coverage in the editor and the Test Coverage view.

## Highlighting

The server's semantic tokens drive highlighting. Pact's kinds of name are
modifiers (`capability`, `event`, `managed`, `table`, `keyset`), and
`semanticTokenScopes` maps them and the standard ones to TextMate scopes so
themes without semantic colours still distinguish them. Themes can target
them directly:

```json
"editor.semanticTokenColorCustomizations": {
  "rules": { "function.capability:pact": { "foreground": "#c586c0" } }
}
```

## Settings

- `pact.server.path`: the `pact` executable. Changing it restarts the
  server; after rebuilding `pact` in place, run "Pact: Restart Language
  Server".
- `pact.lints.*`, `pact.inlayHints.*`, `pact.codeLens.*`: forwarded to the
  server as the `pact` configuration section; changes apply without a
  restart.
- `pact.verify.solver` (`z3` or `cvc5`), `pact.verify.solverPath`,
  `pact.verify.timeout` (milliseconds per check): how Verify runs the
  solver.
- `pact.trace.server`: logs the LSP traffic to the "Pact Language Server"
  output channel.

## Developing

`npm test` compiles and runs the unit tests under `src/test/`. Run
`npm run watch` and start an Extension Development Host on this
directory:

```sh
code --extensionDevelopmentPath="$PWD"
```
