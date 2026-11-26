# Architecture

kadena-rs implements Pact, and later the Chainweb node, in Rust. The bar
for consensus is observable equivalence with the reference: transaction
results, gas, events, database writes, module hashes, and error text that
reaches block outputs. That is a contract on behaviour, not on design. No
data structure, pass or algorithm is copied from the Haskell code because
it exists there; each is chosen for Rust and for speed, and where the
reference has an observable quirk, the quirk is reproduced at the one place
it becomes observable.

The design follows the established Rust compiler shape (rustc,
rust-analyzer, oxc, ruff): a byte-oriented lexer, one hand-written parser
into a lossless syntax tree, lowering into an arena-allocated IR with
interned names, then compilation to a compact executable form. The node and
the editor share every stage up to the IR.

## Pipeline

```
source text
  -> lexer           tokens as two flat arrays (kind, start offset)
  -> parser          one recursive-descent parser, error-tolerant
  -> syntax tree     lossless, flat, one allocation; typed views over it
  -> lowering        name resolution and desugaring into HIR
  -> HIR             arenas, typed indices, interned symbols
  -> compiler        HIR to bytecode with resolved slots and call targets
  -> VM              explicit frame stack, gas meter, capability and
                     defpact state, database through a trait
```

The IDE stops at HIR (plus type inference) and wraps the same functions in
an incremental query database. The node runs every stage, caching compiled
modules by module hash.

## Crates

The crates, from the bottom of the dependency graph up:

```
kda-pact-syntax       lexer, parser, lossless tree, typed views, positions
kda-pact-num          Integer and Decimal with the reference's arithmetic
kda-pact-crypto       hashes, encodings, signatures, WebAuthn, Poseidon, pairing
kda-pact-value        values, names, guards, types; rendering, JSON, CBOR codec
kda-pact-ir           IR, lowering and name resolution, module hash, stored-module codec
kda-pact-db           storage trait, in-memory backend, record codecs, tx-log hash
kda-pact-db-sqlite    SQLite backend with the reference's schema
kda-pact-vm           compiled evaluator, natives, gas, capabilities, defpacts
kda-pact-typecheck    sound type checker (not the reference's)
kda-pact-verify       formal verification: symbolic evaluation to SMT, replay
kda-pact-api          commands, request YAML, HTTP bodies, command results
kda-pact-server       the HTTP API server
kda-pact-repl         REPL engine, REPL natives, test runner, static check
kda-pact-fmt          formatter
kda-pact-lsp          language server (lsp-server), per-file cached analyses
kda-pact-cli          the `pact` binary
kda-pact-network       in-process multi-chain network for local testing
kda-pact-bench        benchmarks against the reference
kda-pact-conformance  differential tests against the reference binary
kda-pact-wasm         the toolchain for a browser, through wasm-bindgen
```

Syntax, numbers, values, IR, the VM and the analysis crates do no I/O
and take no async runtime, and everything up to the REPL and the language
server builds for `wasm32-unknown-unknown` (`just wasm-check`).
`kda-pact-wasm` exposes REPL sessions over files the page supplies
(`kda-pact-repl`'s `files::Files`), the check, the formatter, key
generation and the language server driven one message at a time
(`kda-pact-lsp`'s `Session`, the same server the threaded `serve` runs, with
its requests run inline). `playground/` is the page.

**Deep nesting.** Every recursive walk over source or values goes through
`kda_pact_syntax::stack::grow`. Natively it grows the stack on demand
(`stacker`), so no depth overflows. A browser cannot switch stacks and caps
its engine's call stack, so a WebAssembly build stops past 256 levels with
a panic naming the limit; the trap leaves the instance unusable, and the
playground starts a new worker.

## Front end

**Lexer.** Produces `kinds: Vec<SyntaxKind>` and `starts: Vec<u32>`; a
token's end is the next token's start. Trivia (whitespace, comments) are
tokens, so the tree is lossless. Character classes come from a 256-entry
table indexed by the low byte of the code point, which is both the fast path
and the reference's behaviour. No line or column is computed while lexing.

**Parser.** One recursive-descent parser writes straight into the tree
builder. It never stops: on an error it records a diagnostic, wraps what it
skips in an error node, and resynchronises at the enclosing parenthesis.
The node uses the first diagnostic and the editor uses all of them.

Every place the parser can fail names the set of tokens it expected there.
Those sets are the reference's expected-token lists (happy's LALR states
after default reductions), so the first diagnostic renders to the exact
on-chain message without a second parser or any parse tables. The
conformance fuzzers check every site against the reference binary.

**Syntax tree.** Nodes live in one `Vec` in preorder, each holding its kind,
its token range, and the index one past its last descendant, so a child walk
is index arithmetic. Typed views (`Module`, `Defun`, `App`, ...) are
`Copy` wrappers of a node index. Pact files are small enough that a full
reparse per keystroke costs microseconds, so the tree has no structural
sharing.

**Positions.** Tokens and syntax nodes store byte offsets (`u32`). A line
index converts them to the reference's zero-based line and code-point
column, and to UTF-16 for LSP. Lowering converts once: every IR `Span`
carries the name of its source (the file path in the REPL, empty for
transaction code) and its start and end positions, the reference's
`SpanInfo`. Errors, stack frames and gas log entries render from the span
alone, so code defined in one file and run from another reports its own
file. A module read from chain storage keeps only its start lines.

## IR and execution

**HIR.** Lowering resolves names to definitions and locals, desugars special
forms, and allocates expressions in per-definition arenas with `u32`
indices. Names are interned symbols; anything ordered by name in the
reference (object fields, keys) is ordered by the symbol's text, never its
number.

**Reference formats are codecs.** Module hashes are Blake2b over the
reference's CBOR encoding of its desugared module, and stored modules and
rows are in the reference's formats. `kda-pact-ir`'s `cbor` module encodes
a module, interface or stored module into those bytes and decodes a stored
one back; the hash pre-image is the same encoding with every location
`null` and the module's own hashes empty, the chain stores a location as
its start line and the REPL as its file and span. A module's source is
stored apart from it. The in-memory IR is never shaped to fit a wire
format.

**VM.** Each IR body compiles to a tree of nodes with locals in frame
slots on one value stack and saturated native calls made directly, so no
de Bruijn walk or per-expression allocation happens at run time
(`kda-pact-vm`, `compile`; `docs/performance.md` gives the reasons for a
node tree rather than bytecode). Compiled definitions are immutable and
kept across transactions, keyed by the decoded definition they came from;
the SQLite backend keeps decoded modules, so that is once per module
version. A compiled body remembers what its top-level names resolved to in
the merged definitions map, which transactions loading the same modules
share; the lookup stays the reference's, the merged map's entry, since two
loaded copies of one definition can differ in their stored locations.
Planned: an explicit frame stack, which would make depth limits
deterministic and let defpact steps and capability scopes suspend and
resume without native recursion. Per-transaction state lives apart from
compiled code.

**Gas.** The reference charges at function application, native calls, data
construction and concatenation, comparisons, and database reads and writes,
not per evaluation step. The VM charges at exactly those points, in the same
order relative to anything else that can fail, and is otherwise free to
optimise.

**Values and numbers.** Integers take an `i64` fast path and overflow into a
big integer; decimals are a scale and such an integer, with `Data.Decimal`'s
scale and rounding rules (`*` and `/` exact to 255 places, half-even beyond,
then normalised). The reference computes `^` on decimals, `log`, `ln`, `exp`
and `sqrt` with MPFR at 53 bits over MPFR's exponent range (about
2^±2^30), which no binary64 libm covers. `kda-pact-num`'s `float` module
computes the same correctly rounded results in integer arithmetic: the
algebraic operations round their exact result, and `exp`, `ln` and `pow`
round both ends of a fixed-point interval with a proven error bound,
doubling the precision until they agree (Ziv's strategy), after answering
the exactly representable cases (`pow`'s exact powers) exactly. It matches
110,166 results recorded from the reference and 2,000,000 random cases
against MPFR; gas formulas' `Double` arithmetic uses the same module.
Strings, lists and objects are reference-counted and immutable; small
objects are sorted vectors, not trees. A transaction runs on one thread,
so values use `Rc`; parallelism is across chains and blocks.

**Determinism.** No hash-map iteration, floating point, or platform-sized
integer on a consensus path.

## Type checking

Type checking never runs on chain, so it is not held to the reference. The
reference's checker is experimental and rejects valid deployed code (every
marmalade module); ours is a sound checker over the IR, with object and row
types for schemas, module references, capabilities and native type schemes,
that reports every error with a span. One engine serves `pact check`, the
language server and the REPL `typecheck` native.

## Formal verification

Pact 5 parses `@model` properties but never checks them; Pact 4's checker
does, with shortcuts that make it unsound (constant stand-ins for
unsupported natives, list operations that look at ten elements, defpact
steps that lose earlier writes). Ours keeps Pact 4's property language and
messages but follows Pact 5 semantics soundly: what it cannot model it
reports as unsupported. Code is evaluated symbolically from the IR into
SMT-LIB2 for an external solver process (z3, or cvc5), and every
counterexample is replayed in the VM, so an encoding bug cannot pass as a
finding. See `docs/reference/verification.md`.

## Multi-chain sessions

The REPL can run a session on a network of chains (`pact repl --chains
N`, `(env-chains N)`) instead of one database: one evaluator whose
database is the selected chain's, with each transaction a command in that
chain's next block and cross-chain defpacts redeemed with the network's
SPV proofs (`kda-pact-repl`, `chains`). Single-chain sessions are
unchanged. `pact server --chains` serves such a network as a Chainweb
node (`kda-pact-server`, `node`), running commands as Chainweb's
`applyCmd` does (`kda-pact-network`, `apply`). `docs/multi-chain.md`
describes the natives, flags and routes.

## Conformance

`kda-pact-conformance` compares these crates with the reference `pact`
binary on character soup aimed at the lexer (`lex-fuzz`), random
derivations of the grammar with token-level mutations aimed at the parser's
error sites (`parse-fuzz`), every module ever deployed to mainnet
(`corpus`, from `kadena-io/pact-corpus`), and integer and decimal
arithmetic through the interactive REPL (`num-fuzz`). Point it at the binary with
`PACT_ORACLE` or `--oracle`.

The reference REPL runs a separate evaluator from the chain's, and the two
differ in places (`(enforce-one "m" [])` among them). There is one
evaluator here, with the chain's semantics; runtime conformance is checked
against the reference's server mode (`pact -s`), which runs the chain
evaluator. Detailed reference behaviour lives in `docs/reference/`:
`lowering.md`, `runtime.md`, `builtins.md`, `repl-and-values.md`.

Observable reference behaviours, reproduced where they surface (runtime
quirks are listed in `docs/reference/runtime.md`, section 16):

- Lexer character classes use the low byte of each code point: `lťt` lexes
  as `let`, U+0120 is whitespace, U+0122 opens a string (which closes only
  on `"`).
- Every string-literal error is reported just after the opening quote.
- A decimal literal is three tokens, so `1 . 5` is the decimal 1.5.
- A number whose characters only truncate to digits (U+0130), or a decimal
  with a negative fraction (`1.-5`), parses; the reference aborts in
  `Char.digitToInt` only when the literal is forced. Its terms are strict
  in every field but lists, so it aborts during lowering, wherever the
  reference first inspects a term reaching the literal (an applied head,
  a defpact's last step, the governance search, the dependency scan, name
  resolution), never at run time: `(if true 1 1İ)` aborts, `[(foo) 1İ]`
  reports `foo`. A transaction records it as `Unknown exception` with no
  position; the REPL prints the abort itself.
- Binding pairs (`{ 'a := x, 'b := y }`) bind in reverse source order.
- A single-tick symbol renders with two quotes (`''abc`) in a
  remaining-token list.
- An expected-token list names only what the failing position accepts after
  every optional construct before it has been ruled out, so `(defun f ())`
  expects an expression, not a docstring.
- Module definitions are stored in dependency (SCC) order, which puts
  independent definitions in reverse name order; the module hash depends on
  it.
- A stored module's outer array declares two items and holds three (the
  tag, the module, then the dependency map); the reference's decoder reads
  it the same way (`kda-pact-ir`, `cbor::encode_module_data`).
- `(and a b c)` and other non-binary uses of `and`, `or`, `enforce` lower to
  a call of a two-parameter lambda rather than an arity error.
- `map` eta-expands any application in function position.
- A module cannot refer to itself as `ns.self` while it is being defined.
- Value equality (`=`) never holds between table values, not even a table
  and itself, and module references compare by module name alone
  (`kda-pact-value`, `compare.rs`).
- `sort`'s comparison is not a total order (non-literals compare equal to
  everything, `1.0` equals `1.00`), so the element order is that of
  vector-algorithms' introsort, reproduced in `kda-pact-value`'s `sort`
  module. `sort` with field names compares the last field first.
- `add-time` and `diff-time` wrap at 64 bits of microseconds since
  1858-11-17 instead of failing.
- `shift` by a count of -2^63 (after wrapping the count to 64 bits)
  leaves an integer in the `i64` range unchanged and shifts a larger one
  right by 2^63 (`kda-pact-num`, `Integer::shift`).
- Stable JSON writes a time with whole milliseconds as whole seconds; JSON
  decoding keeps the first of duplicate keys and reads any object with an
  `int` key as an integer.
- A keyset name `ns.name` ignores anything after the whitespace that
  follows it (`"ns.ks extra"` names `ns.ks`), and principal names keep the
  whitespace after an identifier (`"w:<hash>:keys-all "` is a principal).
- In argument type errors a capability token's type is `closure`.
- `(expect-failure name msg expr)` is rewritten to suspend `expr` unless
  `msg`, not `expr`, is already a zero-argument lambda; then it is applied
  as written and fails on its argument count (`kda-pact-repl`,
  `ReplNative::application`).
- The REPL's native-shadowing notices spell a schema `defscema`, name an
  interface's schema as a member of `#repl`, and report a module, schema
  or table name over the whole definition (`kda-pact-repl`, `shadow`).
- An unknown exception (a SQLite failure, an arithmetic overflow) reports
  no stack and no location (`<toplevel>:0`): the reference catches such
  Haskell exceptions only around the whole transaction (`kda-pact-vm`,
  `Machine::error`).
- Coverage (`pact -c`) counts each term the reference's REPL evaluator
  evaluates, including terms it builds itself: a constant at the call's
  span after `compose-capability`, after `test-capability` of a managed or
  event capability, and after capability governance; the five terms of
  `(enforce-guard (keyset-ref-guard ksn))` at the module's span when a
  keyset-governed module is upgraded; and a call through a module
  reference twice. A file is reported under the path `load` was given but
  counts only code whose resolved path is that same text, so a file loaded
  relative to another directory is reported empty; loading a module again
  restarts its function counts. Its `DA`, `FN` and `BRDA` lines are
  zero-based, though lcov numbers lines from one (`kda-pact-vm`,
  `Coverage`; `kda-pact-repl`, `coverage`).
- Modules Pact 4 stored are read from its JSON with the reference's
  translation (`kda-pact-ir`, `cbor::legacy`): its decoders for defpact and
  module guards read keys Pact 4 never wrote, so such guards read as
  objects in values and fail the row in code; a partially applied special
  form becomes a lambda whose parameter indices are the reference's, not
  the binders' (`(if c t)` refers to its missing branch as index 1).
- SQLite storage: a read or write on a table that was never created fails
  inside SQLite and reports as "Unknown exception"; creating a table twice
  succeeds and logs it again; transaction ids restart at 0 whenever the
  database is reopened, so a later write can land under a lower id than an
  earlier one; module sources are looked up in the modules table, so
  `describe-module` returns empty code; and a source is stored as a CBOR
  byte string of its UTF-8, not as text. A user table we create has one
  index the reference's lacks, on `(rowkey, txid)`, so a read by key is a
  seek rather than a scan; the reference reads such a database unchanged.
- A continuation whose SPV proof names another chain fails with
  Chainweb's `verifyCont: cannot redeem continuation proof on wrong
  targget chain`, misspelling included (`kda-pact-network`, `spv`).
- The `pact -s` server (`kda-pact-server`) records a result under the hash
  a command claims, `/local` results included, and runs a command whose
  key already has a result before refusing it with a 400, so a resent
  `/send` keeps its writes; `/poll` fails with 404 if any key is unknown,
  and `/listen` answers 404 at once rather than waiting.
- Chainweb's error texts show Haskell values: `/send`'s refusal quotes
  each transaction hash (`Transaction "<key>" at index 0 failed with:`),
  a gas purchase failure the request key, `/spv` the hash it cannot find,
  and a defpact id is shown quoted; a gas limit over the block's is
  `(ParsedInteger 150000)`; a transaction too big for its gas limit fails
  to "purchas" gas (`kda-pact-network`, `validate`, `apply`).
- Initial gas adds a size penalty of `(cost / 512)^7` that is never
  zero, so a command of exactly a hundred bytes is charged two gas, not
  one (`kda-pact-network`, `apply::initial_gas`).
- The gas `coin.buy-gas` itself uses counts toward the command's gas and
  its limit, before the initial gas and the payload's; a payload that
  runs out reports that shared total (`kda-pact-network`, `apply`).
- The coinbase's request key is the text of the parent block's hash, 43
  bytes rather than a 32-byte hash, base64url-encoded again in its
  output (`kda-pact-network`, `apply::coinbase_output`).
- A verifier plugin charges whole gas from the gas left rounded up, and
  only the difference in milligas is charged to the command. Plugins see
  Pact 4 values (a decimal loses its trailing zeros); the Hyperlane
  message plugin quotes Haskell's `show` of them in its errors, tries the
  Merkle metadata layout before the message id one even when the first
  runs out of gas, and ignores a signature tail shorter than 65 bytes;
  secp256k1 recovery reduces r and s modulo n and accepts high s
  (`kda-pact-network`, `verifier`; `kda-pact-crypto`, `secp256k1`).
- `/header` pages report as their `limit` the number of items they hold,
  and a branch query over too many bounds answers 400 with its message as
  a JSON string and no content type (`kda-pact-network`, `rest`;
  `kda-pact-server`, `node`).
