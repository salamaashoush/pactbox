# Pact for Zed

A Zed extension for Pact `.pact` and `.repl` files: the tree-sitter grammar
in `editors/tree-sitter-pact` for highlighting, indentation and outline, and
the `pact lsp` language server for everything else.

## Install

1. Put `pact` on `PATH`, from the repository root:

   ```sh
   cargo install --path crates/kda-pact-cli
   ```

2. Commit `editors/tree-sitter-pact` and set `rev` in `extension.toml` to
   that commit (see below).

3. In Zed, run "zed: install dev extension" and pick `editors/zed`. Zed
   builds the extension for `wasm32-wasip2` with rustup and compiles the
   grammar itself.

## The grammar source

Zed fetches a grammar with `git fetch --depth 1 origin <rev>` from
`repository` and builds it from the `path` subdirectory. For local
development `repository` is a `file://` URL to this checkout; it still goes
through git, so `rev` must be a commit that contains
`editors/tree-sitter-pact`, and uncommitted grammar changes are not seen.

To publish, point it at the hosted repository and pin a commit:

```toml
[grammars.pact]
repository = "https://github.com/<owner>/kadena-rs"
rev = "<commit sha>"
path = "editors/tree-sitter-pact"
```

The query files in `languages/pact/` are copies of
`editors/tree-sitter-pact/queries/`; copy them again after changing those.

## How the server is found

The extension runs `pact lsp`, taking `pact` from the worktree's `PATH`.
Override the binary, its arguments or environment in Zed's settings, and
pass the server's settings (the `pact` section) the same way:

```json
{
  "lsp": {
    "pact": {
      "binary": { "path": "/path/to/pact" },
      "settings": {
        "lints": { "missingDocs": true },
        "inlayHints": { "types": false }
      }
    }
  }
}
```

## Building

```sh
cargo build --target wasm32-wasip2
```

The crate has its own `[workspace]` so it stays out of the compiler's.

## Running tests

`languages/pact/runnables.scm` puts a run button on each `begin-tx` and on
each `expect`, `expect-failure`, `expect-that`, `typecheck` and `verify` of a script.
The templates in `languages/pact/tasks.json` run it with
`pact test $ZED_FILE:$ZED_ROW`, which runs that unit after the forms before
it; a third template runs the whole file.
