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

The query files in `languages/pact/` are copies of the files of the same
name in `editors/tree-sitter-pact/queries/` (Zed reads no `tags.scm`,
`locals.scm` or `folds.scm`); copy them again after changing those:

```sh
for q in languages/pact/*.scm; do cp ../tree-sitter-pact/queries/"${q##*/}" "$q"; done
```

## How the server is found

The extension runs `pact lsp` with, in order: `lsp.pact.binary.path` from
Zed's settings; `pact` on the worktree's `PATH`; a `pact` it downloaded
earlier; the latest release of `salamaashoush/kadena-rs`, downloaded into
the extension's working directory (the asset names are listed in
`editors/README.md`). Override the binary's arguments or environment the
same way, and pass the server's settings (the `pact` section):

```json
{
  "lsp": {
    "pact": {
      "binary": { "path": "/path/to/pact" },
      "settings": {
        "lints": { "missingDocs": true },
        "inlayHints": { "types": false },
        "verify": { "solver": "z3", "timeout": 20000 }
      }
    }
  }
}
```

## Highlighting

Zed applies the server's semantic tokens only when asked to; with them on,
capabilities, tables, keysets, natives and docstrings are told apart by
the rules in `languages/pact/semantic_token_rules.json`, and tree-sitter
fills in the rest:

```json
{ "languages": { "Pact": { "semantic_tokens": "combined" } } }
```

## Building

```sh
cargo build --target wasm32-wasip2
cargo test
```

The crate has its own `[workspace]` so it stays out of the compiler's.

## Running tests and other tasks

`languages/pact/runnables.scm` puts a run button on each `begin-tx` and on
each `expect`, `expect-failure`, `expect-that`, `typecheck` and `verify` of
a script, which runs `pact test $ZED_FILE:$ZED_ROW`: that unit after the
forms before it. A module with `@model` properties gets a button that runs
`pact verify FILE --module NAME`. `languages/pact/tasks.json` adds tasks
for the whole file or worktree: `pact test` (with and without
`--coverage`), `pact run` (and `--trace`), `pact verify`, `pact check`,
`pact fmt --check` and a `pact repl` terminal.

In Vim mode, `af`/`if` select a definition and its body, `ac`/`ic`
a module, interface or schema (`textobjects.scm`).
