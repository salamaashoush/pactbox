# Reference behaviour: lowering (desugar, name resolution, module hash)

Observable behaviour of Pact 5.4.1's desugarer, as a spec for
`kda-pact-ir` lowering. Paths are relative to
`kadena-refs/pact-5/pact/Pact/Core/`; `D` = `IR/Desugar.hs`,
`E` = `Errors.hs`, `C` = `Serialise/CBOR_V1.hs`. Library versions from the
5.4.1 binary: containers-0.7, text-2.1.3; cborg/serialise per
`cabal.project:50-61`.

## 0. Error rendering

- Desugar errors surface on chain as `EvalError`, message from
  `desugarErrorToBoundedText` (E:1703).
- Messages are built by `thsep`: pieces joined by single spaces, cut at 256
  characters (the piece crossing the limit is truncated, later pieces
  dropped) (E:1813, 1851). Name lists join as `a, b` (E:1837).
- The reported info is the start line of the span the error carries, so the
  span each error uses is observable.

## 1. Surface forms

Special forms apply only when the operator is a bare name
(`App (Var BN n)`, D:480), and are checked before natives (D:337). Arity
errors are `InvalidSyntax`, rendered `Desugar syntax failure: <msg>` at the
whole application's span, checked before any argument is lowered.

- `and` / `or` / `enforce` with 2 args become `And` / `Or` / `Enforce`. Any
  other count is not an error: it becomes an application of
  `lambda (#condArg1:bool #condArg2:bool) (form #condArg1 #condArg2)` to the
  arguments (D:317, 360-375), so `enforce`'s second argument is typed bool.
- `if`: exactly 3, else `if must take three arguments`.
- `do`: 1 or more, else `do form must have at least 1 expression`; a
  right-nested `Sequence`.
- `with-capability`: 2 or more, else
  `with-capability must take at least 2 expressions`;
  `WithCap(cap, Sequence(rest))`.
- `enforce-one`, `try`: exactly 2, else `enforce-one must take two arguments`
  / `try must take two arguments`.
- `create-user-guard`: exactly one argument that is syntactically an
  application, else
  `create-user-guard must take one argument, which must be an application`.
- `suspend` (hidden, reachable): 1 arg becomes `Nullary(e)`, else
  `suspend must take only 1 argument` (D:385).
- `error` / `pure`: exactly 1, else `error must take only 1 argument` /
  `pure must take only 1 argument`; special forms only when
  `FlagDisablePact53` is unset (D:308-314).
- `cond`: arguments processed reversed. The last is the default, lowered
  first; each remaining clause must be `(c b)` and becomes `If(c, b, acc)`,
  from the second-to-last back to the first. Result
  `App(Builtin cond, [Nullary(body)])`. Errors:
  `cond: expected list of conditions with a default case` (no args),
  `cond: expected application of conditions` (D:401-413).
- `map`: if the first argument is any application `(op a...)`, rewrite to
  `(lambda (:ijHO1) (op a... :ijHO1))` and lower again (D:353-358). No other
  higher-order builtin does this.

Native overloads by argument count when a bare native is in operator
position (D:153-185): `-` with 1 arg is `negate`; `enumerate` 3, `select` 3,
`read` 3, `sort` 2, `round`/`ceiling`/`floor` 2, `str-to-int` 2,
`read-msg` 0, `define-keyset` 1, `yield` 2 select their overloads;
`poseidon-hash-hack-a-chain` and `hash-poseidon` with any count become a
call with one list argument.

Other forms:

- `let` and `let*` are identical: nested sequential `Let`, each binding sees
  the earlier ones. The `Let` and its argument carry the whole let's span
  (D:445, 499).
- `lambda ()` becomes `Nullary`, otherwise `Lam(args, Sequence)`.
- Binding `{ 'a := x }` consumes every remaining argument of the enclosing
  application as its body (`LexUtils.hs:203`); pairs arrive in reverse
  source order. It becomes
  `Lam([#bindObject], Let a (at "a" #bindObject) ...)`, first pair in that
  list outermost (D:456-479). Empty body:
  `Bind expression lacks an accompanying body.`
- Object literals keep source order and duplicate keys. Lists become
  `ListLit`.
- `defun`: no args means the body is `Nullary`; otherwise the stored term is
  `Lam(args, body)` and the arg list is also kept on the definition
  (D:522-532). `defcap` and `defpact` bodies are not wrapped in `Lam`.
- `defpact`: a step with an entity is an execution error checked per step
  before lowering it: `Pact 5 does not support entity expressions in defpact m.p`.
  A rollback on the last step:
  `Rollbacks aren't allowed on the last step in: m.p` (D:539-556). Both use
  the unmangled module name.
- `defcap` meta: `@event`; `@managed` alone is auto-managed;
  `@managed arg mgr` requires `arg` to be a parameter (index of the first
  match stored), else `Invalid managed argument. No argument with the name: x`
  (D:575).
- `defschema`: field to type map; a duplicate field keeps the last.
- `deftable` holds the schema name; `defconst` holds the term.
- `bless` and import hashes must be unpadded base64url of 32 bytes, else
  `Invalid blessed hash, incorrect format: h` (D:662, 672; `Hash.hs:114`).
  Strictness of the base64 decoder unverified.
- `implements` names are collected as written.
- `use` at top level lowers the import, then loads it (D:691).

## 2. Name resolution

Bare name lookup order (D:428-440, 1385-1403):

1. Special form (operator position only).
2. Natives (`versionedNatives`; `FlagDisablePact51` removes `hash-poseidon`
   and `hash-keccak256`).
3. `constantly` becomes `lambda (#constantlyA1 #constantlyA2) #constantlyA1`;
   `CHARSET_ASCII` is 0, `CHARSET_LATIN1` is 1.

   Steps 2 and 3 precede scoping, so locals and module definitions never
   shadow natives. The native-shadowing check (`InvalidNativeShadowing`)
   exists only in the REPL and `--check-shadowing`
   (`pact-repl/.../Compile.hs:281-292`).
4. The scope map, later entries overriding earlier: the transaction's loaded
   top-level names (snapshot at start, D:1628); imports (a later `use`
   overrides an earlier one); module definitions already renamed; locals,
   innermost first. Duplicate lambda parameters: the last wins.
5. The live transaction top-level map.
6. A module reference: the current module if the names are equal (using its
   implemented interfaces); else a root-namespace module from the database;
   else `ns.name` under the active namespace. An interface here gives
   `Attempt to use an interface as a module reference failed: m`
   (D:974-1007).

Unbound: a bare name gives `Cannot find module:  x` (two spaces); with a
namespace active, the execution error `Cannot find module: ns.x` (one
space). `Unbound variable: x` only comes from dynamic `x::f`, where `x` must
be a local, else `Invalid dynamic call: x::f` (D:1364).

Qualified `a.b` (D:1419-1451), in order: definitions of the current module
already renamed, when `a` is the current mangled name; database module `a`
member `b` (for an interface only consts and schemas count); module
reference `a.b` in namespace `a` (an interface here is the execution error
`Expected module, found interface: a.b`); `ns.a` member `b`. All failing:
`Module a has no such member: b`. A three-part name `n.a.b` fails eagerly
after the second step.

A variable naming a schema: `Invalid definition in variable position: x`.

Types: a schema position given a non-schema:
`definition in defschema position: x is not a valid schema.` An unknown bare
schema name falls through to module lookup: `Cannot find module:  x`, or if
`x` is a module, `Unbound type variable: x`. Lambda parameter types are
renamed after the body, in the outer scope (D:1118).

`with-capability` anywhere inside a defcap:
`with-capability form not allowed within a defcap declaration.` (D:1142),
checked before the form's children are renamed.

Every lookup that reaches the store (module references, qualified names,
imports, `implements`, `module{}` types, governance) loads the module and
caches it in the loaded-module map for the rest of the transaction.

## 3. Locals and the module hash

Locals are de Bruijn indices. Binder levels count from 0 at each definition
or top-level term; a lambda with n params binds consecutive levels; `Let`
binds one level and its value resolves in the outer scope; `defcap` and
`defpact` params bind levels 0..n-1 with no lambda. Index =
depth - level - 1, so the last parameter is 0 (D:1112-1132, 1199-1207,
1366-1389).

Hash pre-image. After `ConstEval` (Compile.hs:212) defconsts hold evaluated
`PactValue`s. The hash is Blake2b-256 of the CBOR (ModuleHashing.hs:37-49,
123-135; C:743).

Encoding conventions: `L(x)`: empty `0x80`, non-empty `0x9f ... 0xff`
(indefinite), for every Haskell list or non-empty list. `Mb(x)`: Nothing
`[]`, Just `[x]`. Info is always `null` (`0xf6`): spans, docs, models and
source never enter the hash. Integers are minimal CBOR, tag 2/3 bignums
beyond 64 bits. Text is definite-length. Sets and maps are definite and
sorted by key: `Text` by UTF-8 bytes, `ModuleName` by name then namespace,
hashes by bytes.

- Module = `[MN, Gov, L(Def), Set(bytes) bless, L(Import), L(MN) implements, h'', h'', null]`
- Interface = `[MN, L(IfDef), L(Import), h'', h'', null]`
- MN = `[text, Mb(text)]`; QN = `[text, MN]`; FQN = `[MN, text, bytes]`
- Gov = `[0, [text, Mb(text)]]` | `[1, FQN]`
- Import = `[MN, Mb(bytes), Mb(L(text))]`, encoded as written
- Def = `[tag, x]`: 0 Defun `[Arg, L(Arg), Term, null]`; 1 Const
  `[Arg, [1, PV], null]`; 2 Cap `[Arg, L(Arg), Term, Meta, null]`; 3 Schema
  `[text, Map(text->Type), null]`; 4 Table `[text, [QN, Map], null]`; 5 Pact
  `[Arg, L(Arg), L(Step), null]`
- IfDef: 0 `[Arg, L(Arg), null]`; 1 Const; 2 `[Arg, L(Arg), Meta(text manager), null]`;
  3 Schema; 4 `[Arg, L(Arg), null]`
- Arg = `[text, Mb(Type), null]`
- Meta = `[0]` event | `[1, M]` managed | `[2]` unmanaged;
  M = `[0, [int index, text arg], FQN]` | `[1]` auto
- Step = `[0, T]` | `[1, T, T]`
- Type: `[0, prim]` (int 0, decimal 1, bool 2, string 3, guard 4 (`keyset`
  too), time 5, unit 6); `[1, T]` list; `[2]` any list; `[3, Set(MN)]`
  module ref; `[4, [QN, Map]]` object; `[5]` any object; `[6, [QN, Map]]`
  table; `[7]` cap token; `[8]` any
- Term: `[0, Name, null]` Var; `[1, L(Arg), T, null]` Lam;
  `[2, Arg, T, T, null]` Let; `[3, T, L(T), null]` App;
  `[4, T, T, null]` Sequence; `[5, T, null]` Nullary;
  `[6, Form, null]` special form; `[7, ordinal, null]` builtin (constructor
  index of `CoreBuiltin`, Builtin.hs:89-251); `[8, Lit, null]` constant;
  `[9, L(T), null]` list; `[10, L([text, T]), null]` object
- Form: and 0, or 1, if 2, enforce-one 3, enforce 4, with-capability 5,
  try 6, create-user-guard 7, error 8, pure 9 (C:365)
- Name = `[text, Kind]`; Kind = `[0, index]` | `[1, MN, hash]` |
  `[2, MN, L(MN)]` | `[3, [text, index]]`
- Lit = `[0, s]` | `[1, int]` | `[2, [places, mantissa]]` | `[3]` | `[4, bool]`
- PV: see C:1032; its lists are definite-length vectors.

Self-references use the hash `"#placeholder"` (`Hash.hs:152`); interfaces
use `"placeholder"` without `#` (D:687). Other modules' members carry their
real hashes. `implements` entries are encoded as resolved names. After
hashing, "replace" swaps the new hash into own-module top-level references,
the cap-governance FQN, the managed-cap FQN, and cap tokens and tables
inside constant values (ModuleHashing.hs:63-125). `hashModulePure` hashes
the same bytes without gas or replacement.

Definition order is strongly-connected-component order, not source order
(D:1463). Reproduce containers-0.7 `stronglyConnComp`: sort vertices stably
by name, each vertex's edges its dependencies in name order; build the
transpose by prepending (predecessor lists descending); DFS the transpose
over vertices 0..n-1 and take the postorder; DFS the original graph with
roots in reverse of that postorder, each tree one component listed
root-first in preorder.

Dependencies (D:712-936): lambda and let parameters remove names from
consideration; `defcap` and `defpact` parameters do not (spurious edges,
possibly spurious cycles). A qualified name counts only if its module
equals the mangled current name.

## 4. Gas

- `MOpLoadModule` = bytes/200 + 10 milligas on every successful store read
  of a module (chainweb `ChainwebPactDb.hs:362`).
- `MOpMergeDeps` = loaded * (new + deps) * 10 milligas, in
  `lookupModuleData` only; `lookupModule` for qualified module references
  skips it (`Persistence/Utils.hs:56-97`).
- `MOpDesugarModule` = sizeOf * 400 milligas after all renaming including
  `checkImplements` (D:1476, 1603).
- After desugar: constant evaluation, then `GHash` = sizeOf * 100 milligas
  (ModuleHashing.hs:44). `sizeOf` can itself exceed gas
  (`SizeOf.hs:123-144`).
- Top-level terms and `use` pay only for loads. Constants:
  `Gas/TableGasModel.hs:51-54, 390-403`.

## 5. Order of checks

1. Governance and namespace checks for upgrade or install, before desugar
   (`Compile.hs:140-190`); interfaces: `Interface cannot be upgraded:`.
2. The whole syntax pass: extension declarations in order, then definitions
   in source order. Every syntax error beats every resolution error.
3. Rename: mangle the name; governance (invalid keyset name, an execution
   error, or `Invalid governance. Must be a 0-argument defcap or a keyset. Found: m.g`);
   SCC (first cyclic component gives
   `Recursive cycle detected in module m in the following functions: a, b`
   at the first node's span); imports, each hash first
   (`Import error for module m . The module hash has not been blessed: <actual>`)
   then members
   (`Invalid imports. Module or interface m does not implement the following members: ...`);
   `implements`; definitions in SCC order, `Duplicate definition: m.f`
   (module span) before each.
4. Within a definition: defun arg types, return type, body; defcap meta,
   args, return type, body; lambda body then parameter types; let type,
   value, body.
5. `checkImplements` per interface member in stored order: meta, then args
   (names included) and return type, which must be equal annotations:
   `Module m does not correctly implement the function f from the interface: i`
   (the meta mismatch says `: defcap mismatch for f` in place of `f`);
   `Interface member not implemented. Module m does not implement interface i member: f`.
6. Gas, constant evaluation (SCC order), hash.

## 6. Quirks

- Natives cannot be shadowed; `let` behaves as `let*`; `suspend` is
  reachable.
- `map` eta-expands any application: `(map (f) xs)` becomes
  `(lambda (x) (f x))`.
- The module hash depends on SCC order and on evaluated constant values.
- Imports are encoded as written, implements as resolved.
- `use` inside a module updates the transaction's top-level map (D:966-969)
  and nothing appears to restore it; likely leaks into later top-level
  terms (unconfirmed).
- In namespaced module `ns.m`, a reference `m.f` creates no dependency edge
  and may resolve to a root module `m` or to the deployed `ns.m` with its
  old hash.
- `bind`'s field-access span differs under `FlagDisablePact53` (D:459).
- Unconfirmed: which vertex the graph sort picks among duplicate names,
  which decides the first error when duplicate definitions coexist with
  other errors.
