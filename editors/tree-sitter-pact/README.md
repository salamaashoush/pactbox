# tree-sitter-pact

A tree-sitter grammar for Pact `.pact` and `.repl` files, written for editor
integration only: syntax highlighting, indentation, bracket matching and the
outline. It is not part of the compiler and is not consulted by it. The
compiler's parser, the one that defines what Pact accepts, is
`crates/kda-pact-syntax`.

The grammar is deliberately permissive. Every form is an s-expression; the
definitions (`module`, `interface`, `defun`, `defcap`, `defpact`, `defconst`,
`defschema`, `deftable`), binders, parameter lists and type annotations get
their own nodes so queries can name them. It also accepts a few Pact 4
spellings found in deployed code (`object:{schema}`, `object:*`, commas in
parameter lists) so older contracts highlight cleanly. Precise highlighting
comes from the language server's semantic tokens.

## Layout

- `grammar.js`: the grammar. `src/` is generated from it and committed, as
  tree-sitter grammars usually are.
- `queries/`: `highlights.scm`, `indents.scm`, `outline.scm` (Zed's outline
  captures), `brackets.scm`, `overrides.scm`.
- `test/corpus/`: tree-sitter tests.
- `scripts/check-corpus.sh`: parses the Pact corpus and the reference
  implementation's test files.

## Working on it

```sh
npm install
npx tree-sitter generate --abi 14
npx tree-sitter test
scripts/check-corpus.sh            # expects ../kadena-refs beside the repo
```

ABI 14 keeps the generated parser loadable by older tree-sitter runtimes in
editors.

`check-corpus.sh` fails on any file whose tree has an `ERROR` or `MISSING`
node, unless the compiler's parser rejects the file too. It uses `pact fmt`
as that oracle, taking `pact` from `PACT`, then `PATH`, then the repository's
`target/` directory.
