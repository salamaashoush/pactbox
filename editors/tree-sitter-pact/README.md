# tree-sitter-pact

A tree-sitter grammar for Pact `.pact` and `.repl` files, written for editor
integration only: syntax highlighting, indentation, bracket matching and the
outline. It is not part of the compiler and is not consulted by it. The
compiler's parser, the one that defines what Pact accepts, is
`crates/kda-pact-syntax`.

The grammar is deliberately permissive. Every form is an s-expression; the
definitions (`module`, `interface`, `defun`, `defcap`, `defpact`, `defconst`,
`defschema`, `deftable`, and `defproperty` inside `@model`), binders,
parameter lists, object fields and type annotations get their own nodes so
queries can name them. It also accepts a few Pact 4
spellings found in deployed code (`object:{schema}`, `object:*`, commas in
parameter lists) so older contracts highlight cleanly. Precise highlighting
comes from the language server's semantic tokens.

## Layout

- `grammar.js`: the grammar. `src/` is generated from it and committed, as
  tree-sitter grammars usually are.
- `queries/`: `highlights.scm`, `indents.scm`, `brackets.scm`, and in Zed's
  capture names `outline.scm`, `overrides.scm`, `runnables.scm` and
  `textobjects.scm` (Helix uses the same names); `tags.scm`, `locals.scm`
  and `folds.scm` serve other tree-sitter hosts. Highlight patterns that
  could match the same node are kept disjoint with predicates, because
  editors disagree on whether the first or last match wins.
- `test/corpus/`: parse tests; `test/highlight/` and `test/tags/`: query
  tests, asserted in comments under the code.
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
node, unless the compiler's parser rejects the file too. It builds the
parser into a temporary directory rather than the tree-sitter CLI's cache,
which is shared by every grammar named `pact` on the machine. It uses `pact fmt`
as that oracle, taking `pact` from `PACT`, then `PATH`, then the repository's
`target/` directory.
