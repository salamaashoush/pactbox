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

## Tests

Every `.repl` script's transactions and expectations appear in the Test
Explorer, listed with `pact test --list --format json`. Running one runs
`pact test FILE:LINE`: the forms before it run as setup, then the unit,
and the run stops there.

## Settings

- `pact.server.path`: the `pact` executable, `pact` by default (looked up on
  `PATH`). Changing it restarts the server; after rebuilding `pact` in place,
  run "Pact: Restart Language Server".
- `pact.lints.*`, `pact.inlayHints.*`, `pact.codeLens.*`: forwarded to the
  server as the `pact` configuration section; changes apply without a
  restart.
- `pact.trace.server`: logs the LSP traffic to the "Pact Language Server"
  output channel.

## Developing

Run `npm run watch` and start an Extension Development Host on this
directory:

```sh
code --extensionDevelopmentPath="$PWD"
```
