# Architecture

PactBox implements Pact 5 and the Chainweb node in
Rust. The bar for consensus is observable equivalence with the reference:
transaction results, gas, events, database writes, module hashes, and
error text that reaches block outputs. That is a contract on behaviour,
not on design. No data structure, pass or algorithm is copied from the
Haskell code because it exists there; each is chosen for Rust and for
speed, and where the reference has an observable quirk, the quirk is
reproduced at the one place it becomes observable.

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
pactbox-syntax            lexer, parser, lossless tree, typed views, positions
pactbox-num               Integer and Decimal with the reference's arithmetic
pactbox-crypto            hashes, encodings, signatures, WebAuthn, SLH-DSA, Poseidon, pairing
pactbox-value             values, names, guards, types; rendering, JSON, CBOR codec
pactbox-ir                IR, lowering and name resolution, module hash, stored-module codec
pactbox-db                storage trait, in-memory backend, record codecs, tx-log hash
pactbox-db-sqlite         SQLite backend with the reference's schema
pactbox-vm                compiled evaluator, natives, gas, capabilities, defpacts
pactbox-typecheck         sound type checker (not the reference's)
pactbox-verify            formal verification: symbolic evaluation to SMT, replay
pactbox-api               commands, request YAML, HTTP bodies, command results
pactbox-server            the HTTP API server
pactbox-repl              REPL engine, REPL natives, test runner, static check
pactbox-fmt               formatter
pactbox-lsp               language server (lsp-server), per-file cached analyses
pactbox-cli               the `pact` binary
pactbox-network           in-process multi-chain network for local testing
pactbox-chainweb-version  network definitions: graphs, forks, upgrades, rules
pactbox-chainweb-payload  Merkle trees and block payloads
pactbox-chainweb-header   block headers, encodings, genesis headers, consensus, cuts
pactbox-chainweb-genesis  recorded genesis payloads and upgrade transactions
pactbox-chainweb-fixtures recordings of real nodes that tests replay
pactbox-chainweb-spv      SPV output proofs and their verification
pactbox-chainweb-pact     the Pact service: commands, coinbase, block validation, mining schedule
pactbox-chainweb-sync     block sources for replay and catch-up
pactbox-chainweb-store    header, payload and branch stores, per-chain Pact state, replay
pactbox-chainweb-provider payload providers: the seam, safe and final blocks, Minimal
pactbox-chainweb-evm      EVM payload provider, header/RLP/Merkle/SPV codecs, chain specs, external Engine API client, pure-Rust wasm-capable simulator (`sim`)
pactbox-chainweb-reth     embedded stock reth v2.12.1 execution engine (behind node's `evm` feature)
pactbox-chainweb-mempool  pending transactions: insert checks, block filling, reorgs, peer sync
pactbox-chainweb-rest     Chainweb's service API over a backend: a node or the simulator
pactbox-chainweb-node     the node: following peers, running blocks, reorgs, the binary
pactbox-chainweb-indexer  the index of the canonical chain: GraphQL and chainweb-data REST
pactbox-chainweb-miner    the mining client: CPU and GPU workers, Stratum, test workers
pactbox-bench             benchmarks against the reference
pactbox-conformance       differential tests against the reference binary
pactbox-toolchain-wasm    the toolchain for a browser, through wasm-bindgen
pactbox-evm-wasm          isolated lazy-loaded browser WASM EVM simulator and JSON-RPC 2.0
```

Chainweb ran Pact 4 before its Pact 5 fork. As in the reference's Pact 5
there is no Pact 4 evaluator: Pact 5 reads what Pact 4 stored (modules,
rows, keysets, defpacts) and runs it with Pact 5 semantics, and a node
starts from a snapshot of a chain's state at or after the fork instead of
executing the blocks before it.

A node runs each chain's blocks through its payload provider, the seam
the Chainweb Revolution branch draws between consensus and execution
(`pactbox-chainweb-provider`): when the cut moves, the node hands every
chain's provider the fork from the chain's branch to the cut's header,
each block with the context it runs in and the chain's safe and final
blocks (`pactbox-chainweb-node`, `fork`), and the heads they reach become the
node's cut only once every chain has synced, which is the cut it serves,
publishes and mines on. What runs each chain is resolved once at start:
the version's provider kind for the chain (every chain of a 3.2.1
network is Pact's) intersected with `chainweb.payloadProviders` and
`--disable-chain-<c>` (`pactbox-chainweb-node`, `provider`, `config`), and
every part of the node reads that map. Every chain that runs a provider
is a driver (`pactbox-chainweb-node`, `driver`): Pact (rewinding first
when a fork leaves its branch below the head), Minimal, or EVM (embedded
stock `reth` when built with `evm` and no `engineUri`, or an external
Engine API client when `engineUri` is given) behind one sync over the
seam, so syncing, refusing, keeping the blocks before a failure and the
reorg limit are one implementation. Drivers live on one thread per core
and a chain's jobs always run on its thread, in order, as Pact's state is
not `Send`; an EVM driver, which waits on its engine, has a thread of its
own. A chain with no provider is followed header-only: braiding and
proof of work still check it, and it has no driver, mempool, Pact
database or mempool sync. Mempool sync is one scheduler for every Pact
chain handing due chains to I/O workers, as many as a chain may hold
sessions at once and no more than the machine has cores.

Syntax, numbers, values, IR, the VM and the analysis crates do no I/O
and take no async runtime, and everything up to the REPL and the language
server builds for `wasm32-unknown-unknown` (`just wasm-check`).
`pactbox-toolchain-wasm` exposes REPL sessions over files the page supplies
(`pactbox-repl`'s `files::Files`), the check, the formatter, key
generation and the language server driven one message at a time
(`pactbox-lsp`'s `Session`, the same server the threaded `serve` runs, with
its requests run inline). `playground/` is the page.

**Deep nesting.** Every recursive walk over source or values goes through
`pactbox_syntax::stack::grow`. Natively it grows the stack on demand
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
rows are in the reference's formats. `pactbox-ir`'s `cbor` module encodes
a module, interface or stored module into those bytes and decodes a stored
one back; the hash pre-image is the same encoding with every location
`null` and the module's own hashes empty, the chain stores a location as
its start line and the REPL as its file and span. A module's source is
stored apart from it. The in-memory IR is never shaped to fit a wire
format.

**VM.** Each IR body compiles to a tree of nodes with locals in frame
slots on one value stack and saturated native calls made directly, so no
de Bruijn walk or per-expression allocation happens at run time
(`pactbox-vm`, `compile`; `docs/performance.md` gives the reasons for a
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
2^±2^30), which no binary64 libm covers. `pactbox-num`'s `float` module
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
SPV proofs (`pactbox-repl`, `chains`). Single-chain sessions are
unchanged. `pact server --chains` serves such a network as a Chainweb
node through the service API the node serves too (`pactbox-chainweb-rest`,
the network its backend), running commands as Chainweb's `applyCmd` does
(`pactbox-chainweb-pact`). `docs/multi-chain.md` describes
the natives, flags and routes; `docs/plans/chainweb.md` the Chainweb
crates the network is built on and the node they lead to.

## Unreleased upstream changes

Three changes pact-5 and chainweb-node have in open pull requests, not in
a release, are implemented behind the execution flags and the fork
upstream gives them, and off unless asked for. Their behaviour is the
branches'; where a branch is unsettled the choice made here is in one
place and named below.

- Post-quantum signatures (pact-5 #4, chainweb-node #43 and #44,
  KIP-0041, a draft). `pactbox-crypto` (`slh_dsa`) implements FIPS 205
  SLH-DSA over SHA-2 at the 128s, 192s and 256s parameter sets: key
  generation, hedged and deterministic signing, verification, and
  KIP-0041's command signature, HashSLH-DSA over the command's
  Blake2b-256 hash with the context `CHAINWEB` (a 64-byte hash takes the
  Blake2b-512 OID, as the branch does). It is its own code, held byte for
  byte to the NIST ACVP vectors, pact-5's Chainweb vectors and RustCrypto's
  `slh-dsa`, which tests use as an oracle. Keysets hold such a key as `q`
  and lower-case hex; `create-principal` gives `q:` for one under
  `keys-all` and `x:` for a keyset of them; commands name the schemes
  `SLH-DSA-SHA2-128s`, `-192s` and `-256s`, carry the key in hex and the
  signature in unpadded base64url, and sign as the `q` key
  (`Signer::msg_sig`). `Flag::DisableSlhDsaSignatures` turns all of the
  Pact side off. `pactbox-api`'s `SigSchemes` chooses how a command
  reads: Pact 5.4.1's request API or the branch's, which adds the schemes
  and reads a signature by its form. Chainweb's side is the fork
  `Chainweb33` (fork number 2 upstream), which sets
  `DisableSlhDsaSignatures` until it is in force, the version rule of
  allowed signature schemes per chain (`signature_schemes`), and the
  `post33` initial gas model (an SLH-DSA signature costs 816, 1,584 or
  3,992 gas; `post32` charges a scheme it has no price for the most gas
  there is). Every network here has `Chainweb33` at never.
  `ChainwebVersion::with_chainweb33` turns it on, and `--post-quantum` does
  for multi-chain REPL sessions, `pact server --chains` and
  `pact devnet start`.
- `read-keyset` checks its predicate (pact-5 #33) under
  `Flag::EnforcePredicatesFormats`: a built-in, or a qualified name of a
  module's `defun`, the module loaded as `getModuleMember` loads it.
- Times stay within half of the 64-bit microsecond range around the MJD
  epoch (pact-5 #12) unless `Flag::DisableSafeTime`: `time`, `parse-time`,
  `add-time` and `read-msg` fail with `Time overflow`.

The flags sit at upstream's positions in `Flag`. Upstream's opt-out
flags mean a session with no flags has the changes; here a REPL session,
a Pact server and a `TxEnv` start with `Flags::session()`, which sets
`DisableSafeTime` and `DisableSlhDsaSignatures`, so behaviour is Pact
5.4.1's. `env-exec-config` sets exactly the flags it lists, as the
reference's does, so a script that sets flags without those two turns
the changes on. On Chainweb `DisableSafeTime` is set on every path, as no
fork turns it off yet.

Where upstream's draft is unsettled or would change history, the choice
made here:

- A leading `q` is dropped from every key a keyset failure shows, an
  SLH-DSA key or not (pact-5's `renderPublicKeyText`), in the REPL's text
  and the on-chain one. Upstream does it whatever the flags, which would
  change the error text of old transactions; here it happens only with
  SLH-DSA on (`pactbox-vm`, `guards.rs`).
- An empty keyset's principal is `x:`, not `w:`, with SLH-DSA on: the
  branch asks whether every key is an SLH-DSA key, which no keys satisfy.
  Reproduced as the branch has it (`pactbox-value`, `principal.rs`).
- chainweb-node's branch guards only the payload and `/local` with
  `Chainweb33`, so before the fork gas purchase, coinbase and genesis
  code would see `q:` and `x:` principals; every path is guarded here
  (`pactbox-chainweb-pact`, `exec.rs`).
- Upstream reads a command's signatures by their form when it decodes
  the command, failing the request with `Invalid Signature`; Chainweb
  takes such commands only after its request parsing moves to Pact 5
  (chainweb-node #45, a draft). Here a network that schedules
  `Chainweb33` decodes payloads with the new schemes from genesis, and
  rereads each signature when it checks it, refusing that command alone
  (`UserSig::reread_post_quantum`, `validate::sig_schemes`).
- chainweb-node's draft puts `Chainweb33` at genesis on `development` and
  `recap-development`; here both stay chainweb-node 3.2.1's.
- `read-keyset`'s predicate check and the time checks are in pact-5's
  chain evaluator only, not its REPL's; there is one evaluator here.
- Ed448 (`kda-community/pact-5#34`, unreleased, RFC 8032 pure Ed448 with
  empty context over Curve448-Goldilocks, `Flag::DisableEd448Signatures`,
  `Chainweb33` scheme `"ED448"`, 57-byte keys in 114 hex digits,
  114-byte signatures in 228 hex digits): an Ed448 signer's 57-byte raw
  public key is hashed with Blake2b-256 (`ed448_keyset_key`) into a
  standard 64-hex Pact keyset key and `k:` principal, so existing
  keysets, `coin`, and `ns` principal namespaces work unchanged.
  Upstream PR #34's draft `Pact/Crypto/Ed448/PublicKey.hs` checks
  `BS.length raw == 114` after hex-decoding (confusing 114 hex digits
  with 57 raw bytes). A real Ed448 key decodes to 57 bytes, so upstream's
  `mkMsgSigs` drops every Ed448 signer and no keyset or capability an
  Ed448 key signs for is ever satisfied, while a 228-hex key, which no
  Ed448 signature verifies under, would be kept. That is a bug: here an
  Ed448 signer counts by its 57 decoded bytes and a key of any other
  length is dropped (`Signer::msg_sig`). We use a provisional `Post33`
  gas price of `145` per Ed448 signature (calibrated against
  `ED25519`'s `21` gas via benchmark ratio) until upstream settles the
  final gas constant.
- Ed448 verification accepts exactly what libdecaf (`crypton`'s
  `Crypto.PubKey.Ed448`, which Haskell nodes run) accepts, where that
  differs from RFC 8032. Its point decoder takes the inverse square root
  of `(1 - y^2)(1 - d*y^2)`, which fails at zero, so an encoding with
  `x = 0` (the identity, and the order-2 point `(0, -1)`) is refused as
  `A` or as `R` whatever its sign bit; RFC 8032 Section 5.2.3 accepts it
  with sign 0. The check is cofactored (`[4]` on both sides, libdecaf's
  equality up to the 4-torsion), so order-4 and mixed-order points
  libdecaf accepts are accepted. `pactbox-crypto`'s
  `tests/data/ed448-libdecaf.txt` pins those verdicts as libdecaf gives
  them; Wycheproof's `ed448_test.json` agrees with libdecaf on every
  case.

Clients sign and read post-quantum and Ed448 commands on any network and
leave refusing them to the node, whose own text a released network
answers with (`Invalid keyset format`,
`Reserved protocol guard violation: q`, `Unsupported PPKScheme`):

- A signing key is `pactbox-api`'s `SigningKey`, Ed25519, Ed448 or
  SLH-DSA; its signer, keyset key, `k:` or `q:` account and signature
  follow from it. Ed25519 and Ed448 signatures are deterministic (RFC
  8032). SLH-DSA signs with FIPS 205's hedged variant, its default,
  falling back to the deterministic one only when the operating system's
  random source fails; recorded test vectors sign deterministically so
  they stay fixed. A key record seals every scheme.
  An SLH-DSA secret read from text or a file has its `PK.root`
  recomputed from `SK.seed` and `PK.seed` and is refused if it differs,
  since such a key signs nothing that verifies (`from_secret_key`, a key
  generation's work: about 1 ms on every core); a key record's is taken
  as sealed (`from_authenticated_secret_key`), the seal authenticating it
  with the record's public key. A secret told by its length reads 64
  bytes as an Ed25519 seed then its public key (the form wallets export)
  when the second half is the first's public key, and otherwise as an
  SLH-DSA-SHA2-128s key, root checked; neither is refused naming both.
- A key that stands alone, without a scheme beside it, is written as a
  self-describing signer key (`Signer::for_keyset_key`): 64 hex digits
  for Ed25519, 114 hex digits for Ed448 (whose Pact keyset key is the
  64-hex Blake2b-256 digest of those 57 bytes), or `q` and hex for
  SLH-DSA, the parameter set the one its length is. The manifest's
  `public`, a deploy plan's signer keys, account flows' signer keys,
  `Transaction#signer` and wallets take that form; a command's signer
  and a quicksign request carry the bare hex.
- Client tools (signature data, quicksign, the request file's signers,
  wallets, the JS packages) decode a payload with every scheme
  (`Payload::from_client_json`) and check a command with an Ed448 or
  SLH-DSA signer as the branch does, every other as Pact 5.4.1 does
  (`Payload::client_schemes`), so classic commands keep their texts.
- SLH-DSA signing and key generation are behind `pactbox-api`'s
  `slh-dsa-signing`, which the crates that sign turn on. Verification
  needs no feature: `@pactbox/wasm` verifies SLH-DSA signatures and
  refuses SLH-DSA keys, which keeps about 14 KB gzipped of signing code
  out of it. Ed448 verification, signing, and key generation fit inside
  `@pactbox/wasm` under its 307,200-byte gzip budget via the compact
  Curve448/SHAKE256 path when `precomputed-tables` is off.
- The ns contract makes principal namespaces for `k:` and `w:` keysets
  only, so a project whose admin keyset holds a `q` key takes a named
  namespace until upstream's ns accepts `q:`.

## Indexer

`pactbox-chainweb-indexer` keeps an index of the canonical chain in SQLite,
filled by one writer from a `Source` (the host's `Backend` through a task
on the host's thread, or a node's REST API), and serves the Kadena GraphQL
API on `/graphql` and chainweb-data's endpoints over it, in the node
(`--enable-indexer`), in `pact dev` (`[networks.local] indexer = true`),
in `pact server --chains --indexer FILE`, and alone
(`pactbox-chainweb-indexer`). `docs/plans/indexer.md` has the design and what
was measured. What indexer-kadena's clients see and the index reproduces,
each at the one place it is written and pinned by `tests/index`:

- Node ids are base64 of `Type:payload` and `BigInt` and `Decimal` are a
  JSON number for some fields and a string for others, per field
  (`graphql::scalars`); `ExecutionPayload.code` is the code as a JSON
  string.
- `parametersFilter` is Prisma's JSON filter on Postgres, `LIKE` is
  Postgres's (case counts, `%` and `_` are wildcards), as SQLite
  functions (`filter`).
- chainweb-data's JSON has aeson 2's sorted keys, a `Scientific`'s and a
  `UTCTime`'s renderings (`pactbox-value`'s `show::scientific`,
  `json::number`, `json::utc_time`), and a coinbase's request key
  `<coinbase>` (`rest`).
- An object none of whose fields a query selects is `{}`, where
  async-graphql 7.2 answers `null` (`graphql::Selected`).

## Tests

`pact test` runs scripts as test files (`pactbox-repl`, `test_runner`):
transactions are suites and top-level expectations are tests, found
statically (`select`) and filled in as the script runs into one result
model (`report`) that every reporter, the language server and the
playground read. The REPL natives added for testing (`expect-emitted`)
are host natives the reference lacks: appended after the reference's
natives, outside the shadowing check, and yielding to a script's own
definition of the same name. `docs/testing.md` describes the model, the
reporters and why each native exists.

## Conformance

`pactbox-conformance` compares these crates with the reference `pact`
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

The reference's own test suites (`pact-5/pact-tests`) run as
`pactbox-conformance`'s tests on its data, found through `KADENA_REFS` or
`../kadena-refs` (`pactbox_conformance::pact_tests`); without the checkout
each says so on stderr and passes. They cover every top-level script on
the in-memory database and on SQLite with `ReplTests.hs`'s criteria
(`repl_tests`), the scripts below the top level against what the reference
binary prints once its own type checker's `typecheck` forms are removed
(`nested_scripts`), the gas goldens under the latest and the 5.0 flags
(`gas_goldens`), Pact 4 module rows written into a session before its
script runs (`legacy_serial_tests`, through the host API
`Repl::write_module_row`; the reference has no native for it), native
numbering against `CoreBuiltin.golden` and the on-chain error type of each
error family (`con_tag_goldens`), the continuation tests through the
server's execution path with a stub SPV (`pact_continuation`), the
signing round trip (`sign_scripts`), every static-error program with the
reference's printed output (`static_errors`), the type-checker suite's
scripts as programs (`typechecker`; its verdicts are the reference
checker's and not held to here), the builtin documentation (`docs`), a
native named alone in a script (`bare_names`), the
generated codec, persistence and dependency properties (`roundtrip`),
every row of the reference's Pact 4 chain 9 database when its fixture is
present (`legacy_db_regression`), and the 100,083 recorded transcendental
results (`transcendentals`). Suites with inline vectors live in their
crates: lexer spans and parser round trips (`pactbox-syntax`), name
render and parse and principals (`pactbox-value`), keccak, Poseidon and
pairing (`pactbox-crypto`), sizes (`pactbox-vm`, `sizeof`), signature
schemes (`pactbox-api`) and the language server's (`pactbox-lsp`).
The constructor order of the reference's error types is pinned by its
goldens but reaches no output, so it is not checked.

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
  it the same way (`pactbox-ir`, `cbor::encode_module_data`).
- `(and a b c)` and other non-binary uses of `and`, `or`, `enforce` lower to
  a call of a two-parameter lambda rather than an arity error.
- `map` eta-expands any application in function position.
- A module cannot refer to itself as `ns.self` while it is being defined.
- Value equality (`=`) never holds between table values, not even a table
  and itself, and module references compare by module name alone
  (`pactbox-value`, `compare.rs`).
- `sort`'s comparison is not a total order (non-literals compare equal to
  everything, `1.0` equals `1.00`), so the element order is that of
  vector-algorithms' introsort, reproduced in `pactbox-value`'s `sort`
  module. `sort` with field names compares the last field first.
- `add-time` and `diff-time` wrap at 64 bits of microseconds since
  1858-11-17 instead of failing, while `DisableSafeTime` is set (above).
- `shift` by a count of -2^63 (after wrapping the count to 64 bits)
  leaves an integer in the `i64` range unchanged and shifts a larger one
  right by 2^63 (`pactbox-num`, `Integer::shift`).
- Stable JSON writes a time with whole milliseconds as whole seconds; JSON
  decoding keeps the first of duplicate keys and reads any object with an
  `int` key as an integer.
- JSON is read as aeson 2.2's `eitherDecode` reads it, failures included
  (`pactbox-value`, `json::parse`): as bytes, with only string literals
  checked for UTF-8, so a stray byte is shown as Haskell shows a
  `ByteString` (`Unexpected "\255", expecting JSON value`) and a string
  that does not unescape reports `Data.Text`'s `Cannot decode input`; a
  control character is "Unespected"; a missing key after `,` shows the
  input from the comma; and text after the value is `Trailing garbage`
  only once the value has decoded, so `{} x` reports its missing key.
- A keyset name `ns.name` ignores anything after the whitespace that
  follows it (`"ns.ks extra"` names `ns.ks`), and principal names keep the
  whitespace after an identifier (`"w:<hash>:keys-all "` is a principal).
- In argument type errors a capability token's type is `closure`.
- `(expect-failure name msg expr)` is rewritten to suspend `expr` unless
  `msg`, not `expr`, is already a zero-argument lambda; then it is applied
  as written and fails on its argument count (`pactbox-repl`,
  `ReplNative::application`).
- A REPL error's stack frames abbreviate their arguments (`AbbrevPretty`):
  a string of 15 characters or more keeps its first 12 and `...`, a
  number keeps 12 digits (`pactbox-value`,
  `PactValue::render_stack_frame`; `pactbox-repl`, `render`).
- The REPL lays out an error message whose text ends in a list (missing
  imports, a recursion cycle, a keyset failure's keys, expected yield
  provenances) as prettyprinter does in 80 columns from the start of the
  message: a list that does not fit after the text breaks one item per
  line aligned under its bracket, and a single item is spaced inside its
  brackets, `[ x ]` (`pactbox-value`, `text_and_list`).
- The checks a defpact makes when it is applied (no defpact already
  running, its step, a nested defpact's step count, rollback and progress)
  are reported at the application, `(p)`, not at the defpact's name, as
  other errors in applying a function are (`pactbox-vm`, `defpact`).
- A REPL module's stored locations carry its file name, and loading the
  module back charges for its stored size, so the same script costs more
  gas run from a longer path; the gas goldens hold only under the names
  the reference's suite gives its scripts (`pactbox-repl`, `tests/repl.rs`,
  `session_milligas_spans_transactions_and_prices_module_loads_by_name`).
- A signer's capabilities are a set ordered by value, as the reference's
  `Map PublicKeyText (Set CapToken)`: a user-managed capability installs
  from the least signed token matching it (`(PAY "a" 3.0)` and
  `(PAY "a" 2.0)` install 2.0), across signers in key order, and a later
  signer with the same key replaces an earlier one; the payload's own order
  reaches only its hash (`pactbox-vm`, `caps::user_managed`;
  `pactbox-server`, `tests/signer_caps.rs`).
- An event capability whose argument is a module reference fails the
  transaction on the server (`Expected a Pact value, but got a closure or
  table reference.`), so no event and no `refInfo` reaches the result
  (`pactbox-conformance`, `tests/pact_continuation.rs`).
- A native named alone at the REPL's top level shows its documentation
  page instead of running, before the name resolves, so even where a
  `use`d module has a member of that name, and in a `.pact` file for a
  REPL native; a native filed on another's page (`begin-named-tx`) has
  none and fails as a name. The reference renders the page with pandoc's
  ANSI writer (styles, smart quotes, reflow at 72 columns); the page is
  printed as markdown here, as the reference's builds without pandoc print
  it, since the rendering reaches no file mode output and no API. `keys`
  is the Keysets page, which the reference's table keeps over Database's
  (`pactbox-repl`, `docs`, `host::bare_native_doc`).
- The REPL's native-shadowing notices spell a schema `defscema`, name an
  interface's schema as a member of `#repl`, and report a module, schema
  or table name over the whole definition (`pactbox-repl`, `shadow`).
- An unknown exception (a SQLite failure, an arithmetic overflow) reports
  no stack and no location (`<toplevel>:0`): the reference catches such
  Haskell exceptions only around the whole transaction (`pactbox-vm`,
  `Machine::error`).
- Chainweb's mempool visits transactions in the order of a Haskell
  `HashMap` keyed by transaction hash (hashable 1.5.1.0's hash of the
  hash's first eight bytes, then unordered-containers' five-bit groups
  from the lowest). It decides which of the transactions with one gas
  price fill a block, their order there (the reverse of the order taken
  within a round, later rounds first), and `getPending`'s order
  (`pactbox-chainweb-mempool`, `order`).
- Mining coordination marks a chain's work as mined when solved work
  extends the cut, before the header is validated, as Chainweb's
  `publish` does; a block the node then refuses (a creation time ahead of
  its clock, say) leaves the chain without work until its head moves,
  which on a node mining alone is never. Solved work for a payload
  already solved (two miners on the same work) is `404 No associated
  Payload`, its key deleted by the first. A chain id of the update stream
  that does not decode is warp's `500 Something went wrong`, Chainweb
  decoding it inside the stream (`pactbox-chainweb-node`, `mining`).
- chainweb-mining-client's Stratum server numbers jobs from -1, sent as
  `ffffffffffffffff`; writes numbers in hex without padding (the session's
  nonce prefix, `9e8`); answers `mining.authorize` with `[]`; keeps the
  dot in a share's worker name (`user.w1` is worker `.w1`); never sends the
  job current at subscription, only the ones after it; and ends a session
  on any request it does not know with a bare `[code, message, data]`.
  Its on-demand worker lets any chain's work through while any chain has
  blocks asked for, taking one off the work's own chain only
  (`pactbox-chainweb-miner`, `stratum`, `worker::on_demand`).
- A block may repeat a command: chainweb-node 3.2.1 checks each of a
  block's transactions against the chain before the block only, then runs
  every one, the repeat on the state the first run left. Blocks built here
  never repeat one, and `/poll` and SPV proofs find its first position
  (`pactbox-chainweb-pact`, `block`; `pactbox-chainweb-store`, `stage_transactions`).
- `/send` checks a batch keyed by transaction hash, so a command repeated
  in one batch has one result, at its last position, and joins the block
  once (`pactbox-chainweb-mempool`, `Mempool::insert_check`).
- `/local` without preflight reports as its `txId` the id the next
  transaction on the state it read would take, although a local
  transaction takes none (`pactbox-chainweb-pact`, `apply_local`); a command
  that fails reports none.
- Every transaction of one mempool insertion takes the same recent-log
  id, and a sync session looks up the group of missing hashes it
  collected even when it is empty (`pactbox-chainweb-mempool`, `sync`).
- Coverage (`pact run --coverage`) counts each term the reference's
  REPL evaluator evaluates, including terms it builds itself: a constant
  at the call's span after `compose-capability`, after `test-capability`
  of a managed or event capability, and after capability governance; the
  five terms of
  `(enforce-guard (keyset-ref-guard ksn))` at the module's span when a
  keyset-governed module is upgraded; and a call through a module
  reference twice. A file is reported under the path `load` was given but
  counts only code whose resolved path is that same text, so a file loaded
  relative to another directory is reported empty; loading a module again
  restarts its function counts. Its `DA`, `FN` and `BRDA` lines are
  zero-based, though lcov numbers lines from one (`pactbox-vm`,
  `Coverage`; `pactbox-repl`, `coverage`).
- Modules Pact 4 stored are read from its JSON with the reference's
  translation (`pactbox-ir`, `cbor::legacy`): its decoders for defpact and
  module guards read keys Pact 4 never wrote, so such guards read as
  objects in values and fail the row in code; a partially applied special
  form becomes a lambda whose parameter indices are the reference's, not
  the binders' (`(if c t)` refers to its missing branch as index 1).
  Before Chainweb's `chainweb228Pact` fork a stored module naming
  `hash-keccak256` or `hash-poseidon` does not decode
  (`pact5Serialiser`; `pactbox-ir`, `LegacyNatives`).
- SQLite storage: a read or write on a table that was never created fails
  inside SQLite and reports as "Unknown exception"; creating a table twice
  succeeds and logs it again; transaction ids restart at 0 whenever the
  database is reopened, so a later write can land under a lower id than an
  earlier one; module sources are looked up in the modules table, so
  `describe-module` returns empty code; and a source is stored as a CBOR
  byte string of its UTF-8, not as text. A user table we create has one
  index the reference's lacks, on `(rowkey, txid)`, so a read by key is a
  seek rather than a scan. Each user table is also recorded with the
  transaction that created it, in a `UserTableCreation` table the
  reference lacks, for reads as of an earlier transaction
  (`docs/multi-chain.md`). The reference reads such a database unchanged.
- A continuation whose SPV proof names another chain fails with
  Chainweb's `verifyCont: cannot redeem continuation proof on wrong
  targget chain`, misspelling included (`pactbox-network`, `spv`).
- The `pact -s` server (`pactbox-server`) records a result under the hash
  a command claims, `/local` results included, and runs a command whose
  key already has a result before refusing it with a 400, so a resent
  `/send` keeps its writes; `/poll` fails with 404 if any key is unknown,
  and `/listen` answers 404 at once rather than waiting.
- chainweb-node 3.2.1 reads a `/send` or `/local` payload with Pact 4's
  decoder, so a signature scheme it does not know is `Unsupported
  PPKScheme: "<name>"`, where Pact's own server says `Invalid PPKScheme`
  (`pactbox-api`, `SigSchemes::Pact4`).
- Chainweb's error texts show Haskell values: `/send`'s refusal quotes
  each transaction hash (`Transaction "<key>" at index 0 failed with:`),
  a gas purchase failure the request key, `/spv` the hash it cannot find,
  and a defpact id is shown quoted; a gas limit over the block's is
  `(ParsedInteger 150000)`; a transaction too big for its gas limit fails
  to "purchas" gas (`pactbox-network`, `validate`, `apply`).
- Initial gas adds a size penalty of `(cost / 512)^7` that is never
  zero, so a command of exactly a hundred bytes is charged two gas, not
  one (`pactbox-network`, `apply::initial_gas`).
- The gas `coin.buy-gas` itself uses counts toward the command's gas and
  its limit, before the initial gas and the payload's; a payload that
  runs out reports that shared total (`pactbox-network`, `apply`).
- The coinbase's request key is the text of the parent block's hash, 43
  bytes rather than a 32-byte hash, base64url-encoded again in its
  output (`pactbox-network`, `apply::coinbase_output`).
- Chainweb keeps a defpact under `PactId "<id>"`, Haskell's `show` of
  Pact 4's id, and names it so in the write's log, which enters the
  command's log hash; Pact's own databases use the bare id
  (`pactbox-chainweb-pact`, `PactState`; `pactbox-chainweb-store`,
  `tests/snapshot.rs`, against chainweb-node's outputs).
- A verifier plugin charges whole gas from the gas left rounded up, and
  only the difference in milligas is charged to the command. Plugins see
  Pact 4 values (a decimal loses its trailing zeros); the Hyperlane
  message plugin quotes Haskell's `show` of them in its errors, tries the
  Merkle metadata layout before the message id one even when the first
  runs out of gas, and ignores a signature tail shorter than 65 bytes;
  secp256k1 recovery reduces r and s modulo n and accepts high s
  (`pactbox-network`, `verifier`; `pactbox-crypto`, `secp256k1`).
- A genesis command's request key is not the hash of its payload text:
  Chainweb's `ea` built each from request YAML with Pact 4's `pact -a`,
  then set the payload's creation time to 0 and TTL to 172800 and encoded
  it again, keeping the first payload's hash. Pact 4 kept message data as
  JSON, objects in the legacy hash-map key order, so a keyset in the data
  keeps its keys' order where Pact 5 sorts them (`pactbox-network`,
  `genesis`; `pactbox-api`, `ApiRequest::legacy_signed_command`).
- `/header` pages report as their `limit` the number of items they hold,
  and a branch query over too many bounds answers 400 with its message as
  a JSON string and no content type (`pactbox-network`, `rest`;
  `pactbox-server`, `node`).
- Header validation reports every failure Chainweb's does, in its order,
  a kind repeated where Chainweb checks it more than once (fork votes,
  three ways). `IncorrectGenesisParent` is never reported: Chainweb's
  check reads `isGenesis ==> (hasGenesisParent && hasGenesisParent) ==>
  isGenesis` by operator precedence, which always holds, so a header at
  its chain's genesis height is its own parent whatever parent it names.
  An adjacent parent named by a chain's genesis parent hash is that
  chain's genesis header, which a header past genesis then fails as an
  `AdjacentParentChainMismatch`. A header's version is resolved from the
  code it carries, so a header claiming another network's code is judged
  by that network's rules; an unknown code or chain is an error, not a
  failure. A division by zero (a target of zero, an epoch of no duration
  under the legacy adjustment) rejects the header with the failures
  found before it, or with an arithmetic error if there were none, as
  Chainweb's lazy failure list does (`pactbox-chainweb-header`, `validation`).
- Targets, difficulties and weights are 256-bit words that wrap: an
  adjusted target is rounded up and reduced modulo 2^256, so the clamp to
  the largest target never applies and a negative epoch duration wraps;
  the legacy adjustment rounds the difficulty up before dividing, so a
  target rounded down in one epoch drifts harder in the next. The
  emergency adjustment before `slowEpoch` measures against the version's
  window, not the first epoch's, and leaves the epoch start where it was.
  Fork vote counts are summed in 32 bits and the decision rounds half to
  even (`pactbox-chainweb-header`, `difficulty`, `validation`).
- `/spv2` refuses every result proof: chainweb-node 3.2.1 checks that the
  stored payload's hash differs from its block's, so its own consistent
  payload fails as `SpvExceptionInconsistentPayloadData`; a Keccak-256
  result proof is refused first, quoting the whole request as Haskell
  shows it. Events proofs read every output of the block with Pact 4's
  decoders and fail the whole block for any parameter the encoding does
  not take (a boolean, a list, a guard, more than 18 decimal places, an
  integer past 256 bits, a module reference that names interfaces),
  quoting the first as Haskell shows the Pact 4 value (`pactbox-chainweb-spv`,
  `events`; `pactbox-value`, `show::legacy_pact_value`; `pactbox-chainweb-rest`,
  `proofs`).
- `/spv/eth` proves the receipt at index 28 whatever transaction it is
  asked about, so the proof shows that receipt or its absence; blocks
  after the transaction's are chained by the hashes they claim, then
  checked by the hashes of their headers (`pactbox-chainweb-spv`, `eth`).
- Chainweb writes `/info` and the update streams' events through aeson's
  `Value`, so with sorted keys, and lists chains and adjacent parents in
  `HashMap` order there and in a header's object encoding; a branch
  query's upper bounds are a `HashSet`, checked in its order, which
  for block hashes xors the salt into their first eight bytes, so the
  unknown bound reported is the first in that order, and a hash given
  twice counts once against the bound limit. A `next` cursor that does
  not parse is reported as the `show` of its `TextFormatException`; a
  payload asked for at a `height` is found only under the height of a
  block it belongs to (`pactbox-chainweb-rest`, `routes`, `headers`,
  `updates`).
- Chainweb's `checkBraidingOfCut`, used only in its tests, throws for a
  cut in the middle of a graph transition, where a new chain's header
  names an old chain's header that follows the old graph and does not
  name it back, though monotonic extension builds such cuts. Cut
  validity here follows extension: such a pair braids when the newer
  header names the other or its parent (`pactbox-chainweb-header`, `cut`).
- The backup API writes a failed backup's status to `<name>/0/status`
  and reads `<name>/status`, so a failed backup reads as
  `backup-in-progress` for good (`pactbox-chainweb-node`, `backup`).
- A command of a block being built that finishes after the transaction
  time limit counts as timed out even if the interrupt never stopped it,
  as Chainweb's `newTimeout` measures the whole call: it is undone,
  badlisted and ends the filling (`pactbox-chainweb-pact`, `create`).
- `--print-config` prints the throttles' `global` and `mempool` rates as
  `50.0` and `20.0` and `putPeer` as `11`, aeson's encodings of chainweb-node's
  values (`pactbox-chainweb-node`, `config`).
- `GET /config` writes the same rates as `50` and `20`, aeson's JSON
  encoding of the `Double`s the YAML shows as `50.0`, and answers a
  service port of `0` on interface `invalid`, no miners, the default
  node miner and backup settings, and no P2P certificate or key, which
  chainweb-node hides (`pactbox-chainweb-node`, `config`).
- Miner rewards are divided in GStu (10^-9 KDA), as the Chainweb
  Revolution branch divides them, not in chainweb-node 3.2.1's 10^-12
  KDA. On ten and twenty chains the two differ at one height,
  125,538,056 (0.001199967 KDA on twenty chains against 3.2.1's
  0.00119996665), about 119 years away at 30-second blocks; every other
  height agrees (`pactbox-chainweb-pact`, `miner`).
- Where `hashedAdjacentRecord` is in force (the evm-* networks; never on
  a 3.2.1 network), proof of work hashes the Revolution branch's 286-byte
  work, the adjacent record replaced by `f0 f0` and three copies of
  `(0, adjacents hash)`, and solved work is put back on the header it was
  issued for. On Revolution networks `GET mining/work` takes no JSON
  miner body (miner identities live in `payloadProviders`) and waits up
  to 2 s for a ready chain before returning 500 (`staleMiningStateDelay`),
  while `POST mining/solved` returns `200 OK` with an empty body (as
  `bad4d1ae`'s `Post '[JSON] NoContent` does on the wire), 400 on
  malformed/invalid work, and 404 on unknown payloads. The two error
  answers are a deliberate difference: `bad4d1ae`'s coordinator
  (`Coordinator.hs`, `updateForSolved`) logs a submission it cannot use
  and answers it with success all the same, so a miner never learns its
  work was stale or wrong; here it does
  (`solved_work_errors_are_answered`). Active EVM payload
  jobs are polled every 1 s so newly arrived mempool transactions enter
  primed work (`pactbox-chainweb-header`, `work`; `pactbox-chainweb-node`,
  `mining`; `pactbox-chainweb-miner`, `client`).
- The Chainweb Revolution branch's `evm-development` and `evm-testnet`
  are defined as it defines them, genesis payload hashes included: on
  their Pact chains, and on evm-development's Minimal chains (which it
  pinned before their version code changed), a genesis header commits to
  a hash that is not that of the payload the chain starts from, and the
  branch serves those payloads only under their own hashes. Its nodes
  write the chains of a cut, `/info` and a header's adjacent parents in
  the order of a `HashMap` keyed by the bare chain number (`0, 32, 64,
  96, 1, ...`), which a cut's id follows; 3.2.1 networks keep 3.2.1's
  order. Every fork is at genesis there, `migratePlatformShare`
  included, whose guard makes the branch's node exit at the first Pact
  block; here that migration runs only at a fork height, so it never runs
  on these networks and stops nothing (`pactbox-chainweb-version`,
  `versions`, `hash_map`; `pactbox-chainweb-genesis`).
- On the evm-* networks a chain serves the routes of its provider, as
  the Revolution branch does: a Minimal payload by height and hash, found
  only under its own height, and batches of at most 20 asked for as
  `[{"height","hash"}]`, refusing 3.2.1's `{"heights","hashes"}` body with
  aeson's text; `chain/<c>/peer` on the P2P API; no `/pact` routes where
  Pact does not run; 404 for the routes the branch removed (`block`,
  `block/branch`, `block/updates`, `pact/spv*`), for mempool P2P and for
  `GET /config`, which the branch defines and mounts nowhere. Its SPV
  event route answers an event on a chain with no provider with a 404
  saying so, and on a Pact or Minimal chain with a 500, the provider's
  `eventProof` being `error` there. 3.2.1 networks keep 3.2.1's routes
  (`pactbox-chainweb-rest`, `providers`).
- **Headers are served once their block is accepted.** chainweb-node,
  3.2.1 and the branch, stores a header only once its payload validated
  (`WebBlockHeaderStore.hs:176-187`). Here the follower keeps a fetched
  header as a candidate (`pactbox-chainweb-store`, `known_header`), and it
  joins the headers `header/<hash>` and header pages serve as it joins its
  chain's branch, after the chain's provider accepted its block; on a
  chain with no provider, after header validation alone. Upstream
  validates every header it fetches, so it also serves the headers of a
  lighter fork it never followed; this node validates the blocks its cut
  runs through, and serves a lighter fork's headers only if it once
  followed them. The follower is given the node's resolved providers when
  it starts. A follower with no node (`follow`) resolves the chains the
  configuration would run to a provider that accepts a block once its
  payload is fetched and checked against the hash its header commits to
  (the Merkle root for a Pact payload), keeping the payload without
  executing it; on evm-development that includes the Pact chains, which
  decision D1 runs. The node's cut, which `/cut`, the published cut and
  mining read, moves only once every chain has synced, as chainweb-node's
  does (`pactbox-chainweb-node`, `follow`, `driver`).
- **Choosing chains.** `chainweb.payloadProviders` takes both upstream
  shapes on every network: `bad4d1ae`'s `default` and `chain-<c>`, a
  later file's entry merged into an earlier one field by field, and PR
  #52's range keys (`'*'`, `0-19`, `20-`, `-19`, `0-11,13-`), each entry
  parsed against its provider's defaults, a later file replacing an
  earlier one's entries on the chains it names, and within one object
  the first matching key in key order winning, as #52 reads them (overlap
  only warns). `--disable-chain-<c>` exists for every chain of a known
  network and wins over the files. Differences: a `chain-<c>` entry wins
  over a range naming its chain; `null` leaves a chain of any kind
  without a provider (`bad4d1ae` drops only a Pact entry, #52 refuses
  `null`); and with no entry a chain runs what the version defines,
  except an EVM chain, which needs an engine, and a Pact chain with no
  genesis payload to start from (evm-testnet's), where #52's empty
  default runs nothing and `bad4d1ae`'s runs Minimal only. A Pact entry
  takes upstream's keys; the node acts on `reintroTxs`,
  `mempoolP2p.enabled`, `gasLimitOfBlock`, `minGasPrice` and
  `enableLocalTimeout`, a key left out taking the top-level `chainweb`
  key of the same name on every network, and refuses the others
  (`logGas`, `allowReadsInLocal`, `miner`, a per-chain
  `mempoolP2p.configuration`, ...) unless at upstream's default.
  `Node::open` with no configuration (`PayloadProviders::default`) runs
  every Pact chain the version defines too; tests replaying the recorded
  evm-development node, which ran no Pact provider, configure none
  (`pactbox-chainweb-node`, `provider`, `config`).
- **evm-development's Pact chains run.** As upstream's Pact provider
  does (`PayloadProvider/Pact/Genesis.hs`), chains 0 to 19 run the
  branch's own `Development0Payload` and `Development1to19Payload`
  (`1I4C...`, `jrfV...`) under genesis headers committing to the
  version's stale pins (`QzxV...`, `66JS...`), the payloads kept under
  their own hashes (`pactbox-chainweb-store`, `init_genesis_under`).
- **Bounded catch-up and the reorg limit.** Upstream hands a provider a
  catch-up in one trace (`_forkInfoChunkSize` is defined and unused,
  `ForkInfo.hs:71-72`) and plumbs `reorgLimit` without reading it. Here a
  driver runs an extension longer than 1000 blocks in parts, each kept
  before the next, and refuses a fork deeper than the reorg limit for
  every provider, as 3.2.1 does for Pact (`pactbox-chainweb-node`,
  `driver`).
- **EVM payload validation differences (Decision D4).** In `bad4d1ae`'s
  `Chainweb.PayloadProvider.EVM` (`EVM.hs:1609-1646`), `validatePayload`
  ignores the evaluation context and only hands the payload to
  `newPayload`, and `kadena-reth` checks none of the context either.
  Under `ValidationPolicy::Strict` (the default) `pactbox-chainweb-evm`
  checks it; `ValidationPolicy::UpstreamCompat` (`--evm-validation
  compat`) accepts exactly what upstream accepts and logs every check
  below except the first, for networks shared with Haskell nodes until
  the owner approves strict refusal there:
  1. **Payload identity, under both policies**: the 21-leaf Chainweb
     SHA-512/256 Merkle root of the EVM header must equal the header's
     `payloadHash`, and the body must be the one the EVM header commits
     to (`EvmPayload::verify_body`: transactions, withdrawals and
     requests roots, and blob hashes equal to the blob transactions').
     Bytes that fail this are a bad copy, never proof against the block.
  2. **Block number and parent hash**: the EVM block's number must be the
     Chainweb height and its parent the previous block's EVM hash.
  3. **Miner-reward withdrawal check**: a full EVM payload must contain
     exactly one withdrawal, with `index == block_height`,
     `validator_index == 0`, and `amount == block_reward_gstu`
     (`miner_reward(height, order)`); a header-only payload's
     `withdrawalsRoot` must be that of this one withdrawal.
  4. **Timestamp rule check**: `header.timestamp` must equal
     `max(parent_evm_timestamp + 1, ceil(parent_cw_creation_time_us / 1_000_000))`.
  5. **Parent beacon block root check**: `header.parent_beacon_block_root`
     must equal the raw 32-byte Chainweb parent `BlockHash`.
- **What a failed provider sync refuses.** Upstream's `resolveForkInfo`
  logs a failed `syncToBlock` and rethrows it, persisting nothing, so a
  peer cannot make a node give up a valid block, and a fork that fails
  never enters the cut. A provider's `SyncError` here carries a `Fault`.
  Only a block proven invalid (a failed context check of its committed
  payload, or the engine answering `INVALID` with a latest valid hash)
  is refused and persisted, and only that block. An unusable payload
  copy or a failing engine or store refuses nothing: the follower
  fetches the payload again or brings the chain to the cut again. A
  fork that leaves the branch replaces it whole or not at all, so a
  failed one leaves the chain and its engine on the branch they held, and
  the follower takes the cut back to that branch; the cut the node
  serves is the highest braided cut below its chains' heads. A provider
  that stops short of a fork's target (its base unknown) moves nothing,
  and the fork is resolved again from where the provider stands, as
  `resolveForkInfoForProviderState` does, for every kind of provider
  (`pactbox-chainweb-node`, `driver`, `follow`).
- **Payloads from peers are candidates.** A Minimal or EVM payload a peer
  sends is kept as a candidate, which the service API does not serve,
  until its provider validates it, as upstream serves only validated
  payloads. Upstream takes an EVM body as sent. Here an EVM body that is
  not the one its header commits to fails the request and counts against
  the peer. A payload without a body counts as missing for an engine
  that cannot fetch bodies itself (embedded `reth` without devp2p), where
  upstream would hand it to the engine and wait for a backfill that
  never comes (`pactbox-chainweb-node`, `follow`).
- **Engine API timing.** Upstream sleeps before its first `eth_syncing`
  poll after `forkchoiceUpdated` answers `SYNCING`, and fails if the
  update sent again answers `SYNCING` once more; here the poll starts at
  once and the update is sent again for as long as the budget lasts.
  Like upstream, a `VALID` without a latest valid hash is refused. Every
  embedded `reth` call is bounded by the HTTP client's budget for it (8 s
  for `forkchoiceUpdated` and `newPayload`, 1 s for `getPayload`), which
  upstream applies only over HTTP (`pactbox-chainweb-evm`, `provider`;
  `pactbox-chainweb-reth`, `node`).
- **A restarted EVM chain catches its engine up.** `reth` persists a
  block some time after accepting it, so after a crash its head can be
  below the store's branch. Upstream's `synchronizeProviders` resyncs
  every provider to the cut and, on failure, falls back a graph diameter
  below it. Here the node finds the highest branch block the engine
  holds and replays the stored blocks above it into the engine
  (`EvmProvider::replay`), or, if that fails, takes the branch back to
  that block (`pactbox-chainweb-node`, `driver`).
- **EVM configuration layering and embedded `reth` (`pactbox-chainweb-reth`).**
  Multi-file YAML layering lets `null` under `chainweb.payloadProviders.chain-<c>`
  disable an EVM chain (upstream `bad4d1ae` loses the disable on merge).
  In embedded mode (`pactbox-chainweb-node`, `evm` enabled by default), stock
  `paradigmxyz/reth v2.12.1` runs in-process with `--disable-auth-server`,
  Kadena's `0x420` SHA-512/256 precompile added on top of
  `evm2::Precompiles::base(spec)` (preserving Osaka+ precompiles instead
  of `kadena-reth`'s Prague-only set), and persistent keep-alive payload
  jobs wrapped around `BasicPayloadJob` whose live snapshots are read via
  `PayloadBuilderHandle::best_payload` (bypassing
  `PayloadBuilderService::resolve`'s `cached_payload_rx` sticky cache).
  Because `reth v2.12.1`'s
  `eth_getLogs` returns an error for block numbers past the head where
  `kadena-reth` (reth 1.8.1) returns `[]`, `pactbox-chainweb-reth`'s
  in-process `logs()` checks block existence first and returns `[]` for
  unproduced heights so Chainweb's SPV route matches `bad4d1ae`'s 404
  `InvalidTransactionIndex` response byte for byte.
