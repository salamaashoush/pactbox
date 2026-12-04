# Multi-target compilation

Pact source can be compiled for targets other than Kadena L1: BN254
Groth16 circuits that a Kadena chain verifies (`kadena-zk`), standalone
circuits (`zk-circuit`), and Midnight contracts (`midnight`, emitted as
Moonproof IR v3 for `../moonproof`). The same source can also carry an
opt-in extended language (fixed-width and compound types, `defcircuit`,
`defledger`, `definit`, `defenum`, `match`, threading and `when`/`unless`
sugar, punned objects) and, behind a separate switch, recursive `defun`s.

About 32k lines landed for this in one week (`e37d220` to `7481262`)
without a design, a roadmap entry or owners. This document records what
exists, what it duplicates, what has been fixed, and the shape it should
take. The rule it is held to is the repository's: one front end and one
IR shared with Pact 5, one implementation per concern, and Pact 5's own
behaviour untouched unless a session opts in.

## What exists

The new crates, by what they do today, are these.

- `kda-pact-target` (9.9k lines): target profiles (`TargetProfile`,
  `TargetRegistry`, the `TargetBackend` trait and `Artifact`), `@model`
  target metadata (`parse_module_meta` over the IR's `Prop` trees),
  target validation, a field-sensitive privacy taint analysis over the
  IR, the virtual `zk` standard library (Pact source served as module
  `zk`), and, behind the `emit-kadena` feature, the Kadena L1 emitter
  that rewrites extended source into Pact 5 text.
- `kda-pact-zk-ir` (5.5k): an SSA circuit IR lowered from the Pact IR,
  with an R1CS exporter and an ACIR JSON exporter.
- `kda-pact-target-midnight` (10.6k): lowers the Pact IR straight to
  Moonproof `MoonIr`, writes `.mpir` and the contract manifests.
- `kda-pact-zk-wasm` (1k): a separate browser module for proving and
  Midnight compilation, kept out of the toolchain bundle.
- `kda-pact-repl-targets` (2.8k): REPL runtimes per target, plugged into
  `kda-pact-repl` through `ReplTargetFactory`: `kadena` (rewrites
  extended loads through the L1 emitter), `kadena-zk` (circuits, Groth16
  proving), `midnight` (Moonproof simulator).
- `kda-pact-zk-kadena` (agent B): Groth16 setup, proving, the Pact
  verifier emitter and the audit; not covered here. Its verifiers are
  plain Pact over Pact 5's BN254 natives, so every network runs them
  with no verifier plugin. Groth16 proofs can be re-randomised: a
  contract keys nullifiers on public inputs, never on proof bytes, as the
  shielded pool template does, and the verifier refuses any public input
  outside `0 <= x < r`, so `x + r` cannot spend a nullifier twice.

Changes inside existing crates:

- `kda-pact-syntax`: `ParseOptions` (`extended_types`,
  `syntax_sugars`), with nine syntax kinds after `Error`.
- `kda-pact-ir`: `LowerOptions` (`allow_recursion` plus the two
  extensions), `lower/sugar.rs` desugaring the extended language to
  ordinary IR, and `ModuleExtended` beside the module, neither hashed nor
  in CBOR.
- `kda-pact-typecheck`: inference over recursive SCCs. `kda-pact-vm`: a
  recursion depth guard.
- `pact.toml`: `[language]`, `target` and `[zk]`. The LSP and
  `kda_pact_repl::check`: target-aware analysis. The CLI: `pact build`,
  `pact zk`, and `--target` on `pact check`, `pact run` and `pact test`.

## The pipeline

Every target shares the front: `kda_pact_syntax::parse_with` under the
session's `ParseOptions`, then `kda_pact_ir::lower_with` under
`LowerOptions`, then `kda-pact-typecheck`. Extended syntax is desugared
by lowering into ordinary IR (`Expr`, `Def`), so every back end sees the
Pact 5 IR plus `ModuleExtended`. Then, per target:

- `kadena` (`pact build --target kadena`, the `kadena` REPL runtime):
  the L1 emitter walks the syntax tree, not the IR, and prints Pact 5
  text, formats it with `kda-pact-fmt` and reparses it strictly. The
  REPL runtime loads that text in place of the file.
- `kadena-zk` and `zk-circuit`: `parse_module_meta`, then
  `validate_module_for_target` and `analyze_taint`, then
  `kda_pact_zk_ir::lower_zk_module`, R1CS and ACIR, then Groth16 in
  `kda-pact-zk-kadena`.
- `midnight`: the same metadata, validation and taint passes, then
  `kda_pact_target_midnight::lower_to_moon_ir`, which types expressions
  itself (`unify_types`, `coerce_expr`) instead of reading the type
  checker's results.

There is one parser, one lowering and one name resolver: the extended
language is a set of branches inside them, which is right. The
duplication is around them.

## Gating, as verified

- Parser: every extended branch is behind `ParseOptions`; the default
  path, its token kinds and its expected-token sets are unchanged.
  `just conformance` (lexer and parser fuzzing and the corpus against
  pact 5.4.1) and the 62 official pact-tests pass.
- Lowering: recursion and the extended language are behind
  `LowerOptions`, which defaults to off; `ModuleExtended` is outside the
  hash and CBOR, so module hashes are unchanged.
- Chain: nothing on the chain path (`kda-chainweb-pact`, `pact server`,
  `kda-pact-network`) calls `lower_with` or `parse_with`; the deploy
  engine refuses extended forms and `zk.*` for remote networks.
- Recursion: no built-in profile allows it and nothing in the shipped
  tools turns it on; it exists for library users only.

Found and fixed:

- The `kadena` REPL runtime is installed in every CLI session, with or
  without `--target`, and desugared any loaded `.pact` file that looked
  extended. A Pact 5 script whose module called an undefined `when`
  loaded successfully where pact 5.4.1 fails with `Cannot find module:
  when`. The runtime now reads the session's language
  (`TargetRuntimeOptions::language`, set by the host from
  `ReplConfig::parse_options`) and leaves a session that opted into
  nothing alone. Opting in is `--target`, a non-Kadena project target, or
  `[language]`. Tests pin both the REPL and the CLI.
- The L1 emitter and `validate_module_for_target` accepted a module
  lowered with `allow_recursion`. Both now refuse recursion unless the
  profile allows it (from `Module::recursive_defs` in `kda-pact-ir`).
- The L1 emitter turned a `(witness ...)` group into ordinary public
  parameters, a `private-tree` ledger into a plain table holding the
  values in the clear, `merkle-tree` and `historic-merkle-tree` ledgers
  into tables whose `ledger.read` reads a row that `ledger.commit!` never
  writes, and `field` and `jubjub-point` into unchecked integers and
  objects. `validate_module_for_target` now refuses all of them on a
  target without ZK support, wherever the type is written (lowering
  records `let`, lambda and `defconst` annotations in
  `ModuleExtended::binder_types` for this), and the emitter runs that
  validation before emitting, so `pact build --target kadena` and the
  `kadena` REPL runtime both refuse. `defcircuit` without witnesses still
  compiles to a public `defun`, which the dual-target tests rely on.
- `pact check` without any opt-in detected extended syntax and checked
  it as extended, with `--strict` to turn that off. It now takes the
  session's opt-in (`--target`, a non-Kadena project target or
  `[language]`, resolved once in the CLI for sessions and checks) and
  `--strict` is gone. `analyze_with_target` parsed strictly whatever
  `CheckOptions::lower` said; it now parses under those options.
- `pact build` without `--target` detected extended syntax and built it.
  It now resolves the language as `check`, `run` and `test` do
  (`check::resolve_language`); a module's `@model [(target ...)]` still
  picks the back end when nothing else does, but not the language.
- A library `Repl` given the extended options and no target factory ran
  witness parameters, Merkle ledgers and `field` straight on the VM. The
  VM is Kadena L1, so in a session that opted into the extended language
  every form now passes `check_target` under the session's target
  (Kadena without a runtime, recursion as the session allows) before it
  runs; a Pact 5 session skips the check.
- The L1 refusal read modules only, so an interface beside a module
  printed `field` signatures as `integer`. Lowering now keeps an
  interface's extended types (`Interface::extended`) and those of other
  top-level forms (`Lowered::extended`), `check_target` takes a
  `TargetItem` (module, interface or form), and `check`, the LSP and the
  REPL's VM path check all three; `check` also checks a Kadena module that
  carries extended types.

## Duplication

Fixed (commits on `main`):

- The static check pipeline existed three times: `kda_pact_repl::check`,
  a copy in `kda-pact-cli/src/extended_check.rs` (its own `LowerEnv`,
  load handling, typecheck, lowering-failure classification), and
  another in `kda-pact-lsp/src/analysis.rs` (`ExtendedEnv`). The copies
  existed because `check` could not take `LowerOptions`; `CheckOptions`
  now carries them and `load`ed files are parsed under the same
  extensions. Both copies are gone (about 600 lines); the LSP and CLI
  gain the shadowing checks and `load` following they had lost.
- The `@model` target directive list lived in `kda-pact-target` and
  again in `kda-pact-verify` (which the LSP used); it now lives once in
  `kda-pact-ir` (`TARGET_DIRECTIVE_HEADS`, `is_target_directive`) beside
  `Model`.
- `kda-pact-zk-ir` carried a byte-for-byte copy of
  `kda-pact-crypto`'s Poseidon constants file and its own parser and
  round counts. `kda-pact-crypto` now exposes `poseidon_parameters`;
  the R1CS emitter uses those, and a test pins them to the ones
  `poseidon` runs on.
- `is_zk_module` was defined five times; it is now
  `kda_pact_target::is_zk_module`.
- The REPL runtimes and the browser module each lowered sources with a
  `LowerEnv` of their own (`lower_util.rs` over a `Machine`,
  `MemoryLowerEnv` in `kda-pact-zk-wasm`) and skipped type checking, so
  both accepted modules `pact check` rejects. Both now go through
  `kda_pact_repl::check` (a `Host` over the `Machine`, or over nothing in
  the browser) and take the modules, `@model` metadata and target
  diagnostics it returns (`TargetAnalysis::lowered_modules`); the
  runtimes no longer run validation and taint themselves, and the CLI's
  `extended_check.rs` wrapper is gone. The test loaders in
  `kda-pact-target` and the crates below `kda-pact-repl` stay: those
  crates cannot depend on it.
- Validation and taint ran as two calls, repeated with different error
  filters in `check`, the LSP, both backends, `kda-pact-zk-wasm` and the
  runtimes (the `kadena-zk` runtime promoted taint warnings, which taint
  never emits). `kda_pact_target::check_target` is the one target check;
  `check`, the LSP, both backends' `compile` and the L1 emitter call it,
  and everything downstream of `check` reads its result (the Midnight
  runtime lowers with `lower_to_moon_ir_prevalidated`). `pact build`
  still runs it twice, in `check` and in the backend, because backends
  take modules from library callers too.
- Extended-syntax detection existed three times
  (`emit_kadena::parsed_uses_extended_syntax`, a partial copy in the
  deploy engine that missed `match` and the fixed-width types, and
  `module_uses_zk`, a hand-written byte scanner that was a second
  lexer), and Pact string literals were escaped by hand three times
  (one escaped `\r`, which Pact refuses). `Parse::extended_form` and
  `Tokens::references_module` in `kda-pact-syntax` now answer both
  questions, and `quote_string` beside `string_value` is the one quoter.
- Call graphs and SCCs existed four times: `lower/scc.rs` (the
  reference's order), `tarjan_sccs` in `taint.rs`, `cyclic_defun_scc` in
  the type checker and the graph in `validate.rs`. `Module::call_graph`
  in `kda-pact-ir` is now the one call graph (`CallGraph::callees`,
  `body_callees`, and `components` over `lower/scc.rs`, filtered to the
  definitions a pass cares about); recursion facts, type checking (cached
  per module), taint summaries and the unbounded-loop check read it.
- The deploy engine read `@model` targets and ZK directives from syntax
  text with a walker of its own. `kda_pact_ir::program_models` reads a
  source's models before it lowers, with the reader lowering uses, and
  `kda_pact_target::declared_meta` interprets them with the code
  `parse_module_meta` runs, so the engine has no reader of its own.

Remaining, with an estimate each:

- The L1 emitter reimplements `lower/sugar.rs` on the syntax tree, a
  second desugarer for the same constructs. The target design prints
  Pact 5 from the lowered IR, so the IR's desugaring is the only one.
  Three to four days, and it changes the emitted text; design review
  first. Until then the emitter checks the module it is given but
  prints the interfaces and top-level forms beside it from syntax:
  `pact build` and the `kadena` runtime refuse those through `check`, a
  library caller of `emit_kadena_module` does not. Printing from the IR
  closes that.
- `kda-pact-repl-targets/src/kadena_l1.rs` (`render_pact_literal`)
  prints values as Pact source to call `init`, where
  `Machine::apply_value_at` would call it with the values. Two hours.
- Types: `kda-pact-target-midnight` infers expression types itself
  (`unify_types`, `coerce_expr`, about 300 sites) rather than reading the
  type checker's per-expression results, and `ModuleExtended` carries
  extended types beside the IR instead of in it. Making the type
  checker the one source of types for back ends is the largest item: a
  typed IR view the checker produces and back ends consume. Five to
  eight days, design first.
- Artifacts: back ends return path-named `Artifact`s that
  `kda-pact-zk-wasm` serializes and parses back by suffix
  (`.circuit.json`, `.vk.bin`). Typed outputs per backend with
  `Artifact` only at the file boundary. One day.

## Target architecture

One front end and one IR, targets as back ends:

- `kda-pact-syntax`: the only parser, with `ParseOptions`; also owns
  "does this parse use the extended language" and Pact string quoting.
- `kda-pact-ir`: the only lowering and name resolution, desugaring the
  extended language; `LowerOptions`; `ModuleExtended`; `@model`
  directive heads and the models of a source read before it lowers;
  recursion facts and the call graph of a module.
- `kda-pact-typecheck`: the only type inference, including extended
  types, producing what back ends need to know about types.
- `kda_pact_repl::check`: the only static pipeline (sources, `load`,
  namespaces, hosts), used by the CLI, the LSP, the REPL runtimes and the
  browser.
- `kda-pact-target`: profiles, the `TargetBackend` trait, target
  metadata, the single target check step (validation and taint for
  modules, proof-only types for interfaces and other forms), the `zk`
  standard library. No parsing of its own.
- Back ends, each consuming checked IR and nothing else:
  `kda-pact-zk-ir` (circuits, R1CS, ACIR), `kda-pact-zk-kadena`
  (Groth16), `kda-pact-target-midnight` (`MoonIr`), and an L1 back end
  that prints Pact 5 from IR.
- Adapters with no pipeline of their own: `kda-pact-repl-targets` (REPL
  runtimes), `kda-pact-zk-wasm` (browser), the CLI commands.

Pact 5 stays the default everywhere: a session, a check or a build that
has not opted in parses, lowers and runs exactly as pact 5.4.1 does, and
the chain path never sees the options.

## Phases

1. Done: gates (REPL language, recursion on every target and the L1
   emitter), the check pipeline once, directives, Poseidon parameters,
   `is_zk_module`.
2. Dependencies: done.
   The target crates hash and encode through `kda-pact-crypto`, and
   `kda-pact-syntax` is a normal dependency of `kda-pact-target`.
3. Front-end consolidation: one lowering entry for runtimes and the
   browser, one target check step, detection in `kda-pact-syntax`,
   string quoting: done.
4. Done: one call graph for typecheck, taint and validation.
5. After the L1 decision: L1 as an IR printer, retiring the syntax-tree
   desugarer. Three to four days.
6. Design, then build: back ends read types from the type checker. Five
   to eight days.
7. Done: `kda-pact-zk-wasm` in `just wasm-check`, built and linted for
   wasm32, with a Node smoke test that compiles, proves and verifies.

## Decisions for the user

1. Decided and done: Kadena L1 takes only constructs with an exact
   Pact 5 meaning and refuses `(witness ...)` parameters, `private-tree`,
   `merkle-tree` and `historic-merkle-tree` ledgers, `field` and
   `jubjub-point`; `defcircuit` stays a public `defun`.
2. Decided and done: `pact check` takes the REPL's opt-in and has no
   `--strict`.
3. Decided: recursion stays, opt-in for off-chain targets. Nothing
   shipped enables it.
4. Decided and done: `pact build` takes the same opt-in, and the REPL's
   VM path applies the target check, because the VM is Kadena L1.
