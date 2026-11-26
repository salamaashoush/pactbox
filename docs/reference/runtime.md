# Reference behaviour: runtime (evaluation, capabilities, defpacts, database, gas)

Observable runtime semantics of Pact 5.4.1 as executed by Chainweb, as a spec
for `kda-pact-vm`. Desugaring, name resolution and module hashing are in
`lowering.md`; per-native gas and behaviour are catalogued separately. This
file covers what happens once a desugared term is evaluated.

Paths are relative to `kadena-refs/pact-5/pact/Pact/Core/`:

| tag | file |
| --- | --- |
| Ev | `IR/Eval/CEK/Evaluator.hs` |
| T | `IR/Eval/CEK/Types.hs` |
| CU | `IR/Eval/CEK/Utils.hs` |
| RU | `IR/Eval/Runtime/Utils.hs` |
| B | `IR/Eval/CEK/CoreBuiltin.hs` |
| E | `Errors.hs` |
| G | `Gas/TableGasModel.hs` |
| GT / GU | `Gas/Types.hs` / `Gas/Utils.hs` |
| ET / EU | `Environment/Types.hs` / `Environment/Utils.hs` |
| PT / PU | `Persistence/Types.hs` / `Persistence/Utils.hs` |
| SQ | `Persistence/SQLite.hs` |
| Cmp | `Compile.hs` |
| Evl | `Evaluate.hs` |
| Cap | `Capabilities.hs` |
| CW | `kadena-refs/chainweb-node/src/Chainweb/Pact5/TransactionExec.hs` |
| CWDB | `kadena-refs/chainweb-node/src/Chainweb/Pact5/Backend/ChainwebPactDb.hs` |

Statements marked **(probed)** were confirmed against the 5.4.1 binary's
HTTP server (`pact -s`, `/api/v1/local` and `/send`), which runs the CEK
evaluator through `evalExec`. Statements marked **(uncertain)** are from code
reading only and should be pinned by a test before relying on them.

## 0. Which evaluator is the reference

Chainweb and the `pact -s` server run the CEK machine in `Ev` via
`Evl:evalExec` / `Evl:evalContinuation`. **The `pact` REPL does not**: it runs
a second evaluator, `pact-repl/Pact/Core/IR/Eval/Direct/Evaluator.hs`
(`pact-repl/Pact/Core/Repl/Compile.hs:131,193`). The two differ observably,
for example `(enforce-one "msg" [])` fails with `msg` in the REPL and with
`internal CEnforceOne error` on the CEK path **(probed)**; the REPL also does
not reset the call stack after an error, so later top-level calls report
spurious recursion. Conformance tests for runtime behaviour must go through
the server API (or a chainweb harness), not `.repl` files. The server runs
with the free gas model and no execution flags, so gas and flag-dependent
behaviour (return-type checks, see 3.4) still need a chainweb-configured
harness.

## 1. Machine state

Per transaction (`ET:256-340`):

- **Read-only environment** (`EvalEnv`): signers as `Map PublicKeyText (Set
  CapToken)`, verifiers as `Map VerifierName (Set CapToken)`, the database,
  message data (`PactValue`), tx hash, public/chain data, the defpact step
  for a continuation, execution mode (Transactional/Local), execution flags,
  natives, namespace policy, gas env.
- **Mutable state** (`EvalState`): capability state, call stack
  (`[StackFrame]`, head = innermost), events (prepended, reversed at the end),
  loaded modules/symbol table, the current `DefPactExec`, a recursion-check
  stack (non-empty list of sets of qualified names).
- **Capability state** (`Cap:83-91`): `slots` (stack of `CapSlot {cap,
  composed: [cap]}`), `managed` (set of `ManagedCap`, compared by the token
  with the managed argument removed, `Cap:131-135`), `moduleAdmin` (set of
  module names), `autonomous` (caps installed by `install-capability`),
  `capsBeingEvaluated` (caps whose defcap body is currently running).
- **Per-frame environment** (`T:140-147`): locals, the database handle (whose
  purity can be narrowed, section 5), the defpact step, the `reentrant`
  module set, and an `inCap` flag set while a defcap body runs.

A stack frame is `{name: FQN, args: [PactValue], kind: defun|defcap|defpact,
info}` (`StackFrame.hs:37-42`). Only defuns, defcaps and defpacts push
frames; lambdas and natives do not.

## 2. Values

A runtime value is either a `PactValue` (literal, list, object, guard,
modref, capability token, time, table) or a closure (`T:232-252`):

| closure | origin | arity rule |
| --- | --- | --- |
| defun closure | `Var` resolving to a defun (`Ev:129`) | declared args; nullary allowed |
| lambda closure | `Lam` / `Nullary` term (`Ev:185-202`) | declared args |
| partial closure | under-application of a defun or lambda | remaining args; remembers the defun's frame (`T:197-207`) |
| native | `Builtin` term (`Ev:206-209`) | `builtinArity`; captures the current frame env |
| partial native | under-application of a native | remaining arity, applied args |
| defpact closure | `Var` resolving to a defpact (`Ev:142`) | declared args, exact |
| cap-token closure | `Var` resolving to a defcap (`Ev:150-153`) | declared args, exact |

Other `Var` resolutions (`Ev:119-169`):

- Locals by de Bruijn index; a missing one is an invariant failure.
- Top-level names look up the fully qualified name (module, name, **module
  hash**) in the per-tx loaded-definitions map. They never touch the
  database: the module must already have been loaded by name resolution
  (`lowering.md`). Missing gives `InvariantUnboundFreeVariable`.
- A defconst yields its pre-evaluated value; an unevaluated defconst is an
  invariant failure (constants are evaluated at load in sys-only mode,
  `IR/ConstEval.hs:42,67`).
- A deftable yields a table value `{TableName(table, module), module hash
  from the reference's FQN, schema}`.
- A modref name yields `PModRef {module, implemented interfaces}`.
- A dynamic reference `mr::f` (`Ev:160-169`): the local must be a modref, else
  `DynNameIsNotModRef`. The module is fetched with `getModule` (loaded from
  the database if needed, so dynamic calls see the **current** module hash),
  the calling module (head of the call stack, if any) is added to the
  frame's `reentrant` set, and `f` is resolved at that hash.

Because FQNs carry the hash, static calls into a dependency always run the
definition at the hash the caller was compiled against (the dependency's
definitions are stored with the dependent module); only dynamic calls and
`getModule` lookups see upgrades.

## 3. Application

### 3.1 Order

`(f a1 .. an)` (`Ev:179-181, 997-1026`):

1. Evaluate `f`.
2. Check it is applicable: a partial closure or partial native in operator
   position fails with `CannotApplyPartialClosure`; a `PactValue` fails with
   `CannotApplyValueToNonClosure` **(probed)**. This happens before any
   argument is evaluated.
3. Evaluate arguments left to right.
4. Apply (`applyLam`, `Ev:1351-1508`).

Partial closures can therefore only be consumed by natives that apply
closures (`map`, `fold`, `filter`, `zip`, `select`, ...). Most source-level
partial applications passed to such natives are eta-expanded by the
desugarer, so they become full applications (`lowering.md`).

### 3.2 Rules per closure kind

Let `n` = supplied args, `k` = arity. Over-application is always
`ClosureAppliedToTooManyArgs`.

- **Defun, `n == k`, `k > 0`** (`Ev:1360-1366`): charge `GAApplyLam n`; each
  argument must be a `PactValue` (else `ExpectedPactValue`, so a lambda
  cannot be passed to a defun); type-check each against its annotation; push
  a frame (recursion check, reentrancy check, section 3.5); evaluate the body;
  on return pop the frame and check the return value (3.4).
- **Defun, nullary, `n == 0`** (`Ev:1367-1369`): same, but **no gas charge**.
- **Defun, `0 < n < k`** (`Ev:1372-1392`): charge `GAApplyLam n`, enforce and
  type-check the supplied arguments, return a partial closure carrying a
  frame `{fqn, args = [], defun}`.
- **Defun, `n == 0 < k`**: returns the closure itself, no charge.
- **Lambda, `n == k`, `k > 0`** (`Ev:1397-1404`): charge `GAApplyLam n`; push
  the arguments **without** `PactValue` enforcement or type checking
  **(probed: `((lambda (x:integer) x) "a")` returns `"a"`)**; evaluate the
  body; the result must be a `PactValue`.
- **Lambda, nullary, `n == 0`**: evaluate the body, no charge.
- **Lambda, `n < k`** (including `n == 0`, `Ev:1410-1426`): charge
  `GAApplyLam n`, enforce and type-check each supplied argument, return a
  partial closure with no frame.
- **Partial closure** (`Ev:1430-1449`): charge `GAApplyLam n` (new args only);
  enforce and type-check each new argument; if saturated, evaluate with the
  stored frame (defun origin) or with a `PactValue` check (lambda origin);
  otherwise return a new partial closure.
- **Native, `n == k`** (`Ev:1451-1454`): charge the native's flat cost, run
  it. `n == 0 < k` returns the native; `0 < n < k` returns a partial native
  without charging.
- **Partial native** (`Ev:1466-1477`): saturated: charge the flat cost and run
  with previously applied args followed by the new ones. Not saturated: a new
  partial native holding **only the new args** (the earlier ones are
  dropped) **(uncertain: code reading, not reachable from most sources)**.
- **Defpact** (`Ev:1479-1496`): requires `n == k` exactly; under-application
  also reports `ClosureAppliedToTooManyArgs`. Charge `GAApplyLam n` (also for
  nullary, cost 50), enforce and type-check args, then start the defpact
  (section 8).
- **Cap token** (`Ev:1499-1506`): requires `n == k`; charge `GAApplyLam n`;
  enforce and type-check args; produce `PCapToken {fqn, args}`. Constructing a
  token grants nothing.

### 3.3 Runtime type checks

`typecheckArgument` (`RU:214-321`) checks a `PactValue` against an
annotation; no annotation means no check. Failure is
`RunTimeTypecheckFailure` with the value's kind and the expected kind.

- `any` accepts everything. Literals compare their primitive type exactly.
  Guards match `guard`, times `time`, cap tokens only the cap-token type.
- Modref against `module{i1,..}`: required interfaces must be a subset of the
  modref's. If the modref lists 10 or more interfaces, charge `25 *
  count` milligas first.
- List against `[t]`: charge `25 * length`, then check every element; `list`
  (any list) is free. Object against `object{s}`: sizes must be equal (else
  false, no charge), then charge `25 * size`, then fields pairwise in key
  order. `object` (any object) is free. Table against `table{s}`: field counts
  equal, charge `25 * fields`, compare types structurally.

Checked: defun args (full and partial), lambda args only on partial
application, partial-closure args, defpact args, defcap args (token
construction), `let` bindings with an annotation when the bound value is a
`PactValue` (`Ev:1030-1035`, **probed**), write/insert/update rows against the
table schema (section 9).

The argument kind is rendered from the value: a cap token renders as
`closure` (`RU:324-333`). The expected kind renders `any` as `object`
(`E:449-460`).

### 3.4 Return values

On every frame pop (`Ev:1285-1291`) the value must be a `PactValue`
(`ExpectedPactValue`). The declared return type is checked only when
`FlagDisableRuntimeRTC` is absent. Chainweb sets that flag for every
transaction (`CW:353`, also local, buy-gas, redeem-gas, coinbase), so **return
types are never checked on chain**. The `pact -s` server sets no flags, so it
does check them **(probed)**. Defcap and defpact frames carry no return type.

### 3.5 Recursion and reentrancy

`pushStackFrame` (`Ev:626-641`): if the frame's qualified name (hash
ignored) is in the current recursion set, fail with
`RuntimeRecursionDetected`; otherwise push the frame and a new set (current
plus this name). Popping a frame restores the previous set. Defcap and
defpact frames take part, so a capability body that calls a function already
on the stack is recursion.

`evalWithStackFrame` (`Ev:606-623`): if the callee's module is in the
frame's `reentrant` set (and `FlagDisableReentrancyCheck` is absent), the
body runs with a read-only database. With section 2's dynamic-call rule, a
modref call that re-enters the caller's module cannot write.

## 4. Term evaluation

All forms evaluate left to right. Continuation frames correspond to the
`Cont` constructors in `T:431-480`.

- **Constant, lambda, nullary, builtin, inline value**: produce a value, no
  gas (`Ev:173-209, 307`).
- **`let x = e1 in e2`**: evaluate `e1`, type-check if annotated (3.3), bind,
  evaluate `e2`.
- **Sequence `e1; e2`**: evaluate `e1`; if it is a partial closure or partial
  native, fail with `InvalidNumArgs` (expected = arity + applied, actual =
  applied); other values are discarded; evaluate `e2` (`Ev:1039-1041`,
  `CU:123-132`, **probed**). Unapplied full closures pass silently.
- **List literal**: charge `ListConcat n` before evaluating elements; each
  element must be a `PactValue` (`Ev:291-295, 1258-1264`).
- **Object literal**: charge `ObjConcat n` first; fields in source order;
  values must be `PactValue`s; duplicates resolve by `Map.fromList` (last
  wins) (`Ev:299-305, 1266-1274`).
- **`and` / `or`**: left operand must be a bool (`ExpectedBoolValue`, or
  `ExpectedPactValue` for a closure); short-circuit; the right operand must
  also be a bool (`Ev:1054-1062, 1332-1335`).
- **`if`**: condition must be a bool; evaluate one branch.
- **`enforce cond msg`** (`Ev:231-235, 1066-1070`): `cond` and `msg` run with
  a read-only database (sys-only when `FlagDisablePact53` is set). True
  returns `true`; false evaluates `msg`, which must be a string
  (`ExpectedStringValue` otherwise), and raises the recoverable
  `UserEnforceError msg`. A non-bool `cond` is `ExpectedBoolValue`
  (not recoverable, **probed**).
- **`error msg`** (`CError`, `Ev:282-284`): evaluate `msg`, raise recoverable
  `UserEnforceError`.
- **`pure e`**: evaluate `e` with a read-only database.
- **`with-capability`**: section 6.3.
- **`create-user-guard (f a..)`** (`Ev:246-256, 902-922`): the argument must
  syntactically be an application of a top-level name, else
  `NativeExecutionError create-user-guard "create-user-guard: expected
  function application of a top-level function"`. Arguments are evaluated
  left to right and must be `PactValue`s; `f` is not called. If `f` is not a
  defun, `UserGuardMustBeADefun`. No arity or type check.
- **`try default body`** and **`enforce-one msg [c..]`**: section 5.
- **Builtin forms** `map`, `filter`, `fold`, `zip`, `select`, `fold-db` drive
  closures through continuation frames and charge one uncons (100 mg) per
  element taken from the input (`B:634-663`, `Ev:1071-1078, 1126-1148`).

A top-level term is evaluated with an empty frame, the full database, no
defpact step unless the transaction is a continuation, and an empty
reentrant set (`Ev:1608-1625`). A non-`PactValue` result is `EvalError
"Evaluation did not reduce to a value"` (`(+ 1)` at top level, **probed**).

## 5. Errors and recovery

### 5.1 Two error classes

- **Recoverable** (`UserRecoverableError`, `E:1001-1019`): enforce/enforce-one
  failures, `error`, one-shot cap reuse, `require-capability` failure, missing
  row on `read`, keyset/capability/pact-guard failures, `read-*` failures,
  `enforce-verifier` failures. They are returned as a value through the
  continuation (`returnCEKError`, `Ev:792-801`), carrying the stack at the
  point of failure. The rest of the continuation up to the nearest handler is
  discarded, including pending frame pops and capability pops.
- **Fatal** (`EvalError`, `PEExecutionError`): everything else, including
  type errors, `ExpectedBoolValue`, database errors (`OpDisallowed`, row
  exists, schema mismatch), invariant failures and **gas exhaustion**. These
  bypass every handler and abort the transaction (**probed**:
  `(try 2 (enforce 1 "x"))` fails).

### 5.2 `try`

`(try default body)` (`Ev:260-265, 931-939`): charge 100 mg; save the
capability state, call stack and recursion stack; evaluate `body` with a
read-only database. On success, return its value. On a recoverable error,
restore the saved state and evaluate `default` in the **original**
(read-write) environment. `default` is lazy.

Not restored: **events** (an event emitted by a `with-capability` inside a
failing `try` body is kept, **probed**), gas, loaded modules, the defpact
exec state, and the current namespace.

### 5.3 `enforce-one`

`(enforce-one msg [c1 .. cn])` (`Ev:266-278, 958-970, 1079-1083`). The list
must be a literal list, else `NativeExecutionError enforce-one
"enforce-one: expected a list of conditions"`.

- Empty list: fails with recoverable `UserEnforceError "internal CEnforceOne
  error"`; `msg` is not evaluated **(probed)**.
- Otherwise charge 100 mg once, save state as for `try`, evaluate `c1` in a
  read-only environment. `true` returns `true`. `false` or a recoverable
  error restores the state and tries the next condition. A non-bool result
  is fatal `ExpectedBoolValue`. After the last fails, restore state and
  evaluate `msg` (read-only) to a string: `UserEnforceError msg`.

### 5.4 Top level

At the top of evaluation, a recoverable error becomes
`PEUserRecoverableError err stack info`, a fatal one `PEExecutionError err
stack info` (`Ev:1618-1620`, `EU:90-101`). Any synchronous Haskell exception
becomes `UnknownException` with an empty stack and default info (`Evl:367-371`).
The database transaction is then rolled back (section 10).

## 6. Database purity

Three modes (`PT:200-207`, `CU:62-107`):

- **Impure**: everything.
- **Read-only**: reads allowed; writes, keys, table creation and tx control
  fail with `DbOpFailure OpDisallowed`. Used for `try` bodies, `enforce`,
  `enforce-one` conditions, `pure`, user-guard functions, and reentrant
  modref calls.
- **Sys-only**: also refuses user-table reads. Used for defconst evaluation,
  and for `enforce` and user guards when `FlagDisablePact53` is set.

Narrowing is sticky: a narrower environment never widens inside nested
calls, because closures created there capture the narrowed environment.
Natives capture the environment at the point the native was referenced.

## 7. Capabilities

### 7.1 Membership

The granted set is every slot's cap plus its composed caps
(`EU:115-120`). Membership compares the qualified name (no hash) and
arguments.

### 7.2 Managed capabilities

A defcap is unmanaged, `@event`, auto-managed (`@managed` with no argument),
or user-managed (`@managed param mgr`, with the parameter's index).

`install-capability token` (`B:1205-1211`, `Ev:861-899`): illegal inside a
defcap body (`FormIllegalWithinDefcap "install-capability"`); unmanaged or
`@event` caps fail with `InvalidManagedCap`. User-managed: the managed entry
is `{token without the managed argument, the original token, manager FQN,
managed value, index}`; if one with the same filtered token exists,
`CapAlreadyInstalled`; insert; if any signer lists a cap with the same name
and filtered arguments, `CapAlreadyInstalled`; record in `autonomous`.
Auto-managed: entry `{token, used = false}`; duplicate is
`CapAlreadyInstalled`; record in `autonomous`. Returns `"Installed
capability"`. No module-admin check.

Signer capabilities install lazily: when `with-capability` needs a managed
cap that is not installed, it searches all signers' caps (union) for a match
(user-managed: same name, same arguments with the managed index removed;
auto-managed: identical token), and installs the **signed** token as
non-autonomous. No match: `CapNotInstalled`.

### 7.3 `with-capability`

`(with-capability cap body..)` (`Ev:238-242, 659-790, 1095-1102, 1228-1256`):

1. Inside a defcap body: `FormIllegalWithinDefcap "with-capability"`.
2. Evaluate `cap`; it must be a cap token (`ExpectedCapToken` /
   `ExpectedPactValue`).
3. Module guard: the calling module (innermost frame) must be the cap's
   module, or that module must be in `moduleAdmin`; otherwise
   `ModuleAdminNotAcquired`. At top level this means module admin is needed
   **(probed)**.
4. If the token is already granted, evaluate `body` with no further effect:
   no event, no slot, no manager call.
5. Otherwise branch on the defcap kind. In every case the defcap body runs
   with its arguments bound, `inCap = true`, a defcap frame pushed, the token
   pushed as a new slot and added to `capsBeingEvaluated` **before** the body
   runs (so the body can require itself and keysets scoped to it match). The
   defcap body's value is discarded but must be a `PactValue`.
   - **Unmanaged**: body runs via `evalWithStackFrame` (reentrancy check
     applies). No event.
   - **`@event`**: frame pushed without the reentrancy check. Event emitted.
   - **Auto-managed**: find the installed entry (or install from sigs). If
     already used: recoverable `OneShotCapAlreadyUsed`. Mark used, then run
     the defcap body. Event emitted.
   - **User-managed**: find the entry by filtered token (or install from
     sigs). Push a slot holding the entry's **original installed token**,
     not the requested one, and run the defcap body with the requested
     arguments. After the defcap frame pops, apply the manager defun to
     `(current managed value, requested value)` in the outer environment; its
     result must be a `PactValue` and replaces the managed value (no further
     check; the manager enforces). Event emitted.
6. Restore `capsBeingEvaluated` to its prior value. If an event is due, emit
   it. For user-managed caps, replace the head slot's cap with the requested
   token. Evaluate `body`.
7. Pop the slot (`safeTail`) and return the body's value.

The event is `{name, args, module, module hash}` taken from the token's FQN,
so the hash is the one the calling code was compiled against. With
`FlagEnableLegacyEventHashes` the hash is replaced by the module's current
hash (`RU:128-139`). `FlagDisablePactEvents` suppresses all events.

### 7.4 `compose-capability`, `require-capability`, `emit-event`

- `compose-capability token` (`B:1198-1203`, `Ev:836-850`): the innermost
  frame must be a defcap, else `NativeExecutionError compose-capability
  "native must be called within a defcap body"` **(probed)**. If granted,
  return `true`. Otherwise (unless `FlagDisablePact54Fix`) apply the module
  guard of 7.3 step 3, then run 7.3 step 5 with body `true`. On completion
  the composed cap's slot is popped and its cap and composed list are
  appended to the composed list of the slot below (the composing cap's), so
  it lives as long as the outer `with-capability`.
- `require-capability token` (`B:1188-1195`, `Ev:812-823`): charge
  `100 * (number of slot and composed caps)` milligas; granted returns `true`,
  else recoverable `CapabilityNotGranted`.
- `emit-event token` (`B:1213-1228`, `RU:110-119`): module guard as 7.3 step 3;
  unmanaged defcap is `InvalidEventCap`; the calling module must equal the
  token's module, else `EventDoesNotMatchModule` (with no caller, the
  token's module is reported). Returns `true`.

### 7.5 Magic capabilities

Some system checks push a temporary slot with token `pact.<NAME> [param]`
(`Cap:158-180`): `MODULE_KEYSET <module>` while enforcing module keyset
governance, `NAMESPACE <ns>` while enforcing a namespace user guard,
`DEFINE_KEYSET <name>` when redefining a keyset, `DEFINE_NAMESPACE <ns>` when
redefining a namespace. Signers can scope signatures to them. If already
granted: `EvalError "magic cap already acquired: <NAME>"`. Disabled (no slot
pushed) under `FlagDisablePact52` (`Ev:825-834`, `Cmp:104-118`).

## 8. Guards, keysets and signatures

`enforce-guard` dispatch (`Ev:1544-1564`):

- **Keyset** (`Ev:1691-1735`): take signers whose key is in the keyset, then
  keep those that pass signature scoping (`EU:123-139`): a signer with no
  caps counts only if `autonomous` is empty; a signer with caps counts if
  any of them is in the *granted* set, which is `capsBeingEvaluated` when
  non-empty, otherwise all slot caps. Let `m` = matched count, `c` = keyset
  size. `keys-all`: `m >= c`; `keys-any`: `m >= 1`; `keys-2`: `m >= 2`. A
  custom predicate names a defun (called with `(c m)`) or a native; it must
  return a bool. Failure is recoverable `KeysetPredicateFailure`.
- **Keyset reference**: read the keyset from the database
  (`NoSuchKeySet`), then as above.
- **User guard** (`Ev:1588-1605`): load the function by qualified name (the
  current module version); must be a defun (`UserGuardMustBeADefun`); argument
  count must equal parameter count, else `CannotApplyPartialClosure`; apply
  with a read-only database; the result is ignored and the guard returns
  `true`.
- **Capability guard** (`Ev:1566-1585`): if it carries a defpact id, it must
  equal the current one (`CapabilityPactGuardInvalidPactId`); then the cap
  must be granted (`CapabilityGuardNotAcquired`).
- **Module guard**: records a warning; passes if the module is anywhere on
  the call stack, otherwise acquires module admin (governance runs).
- **Defpact guard**: the current defpact id must match.

Signers map their public key (the `addr` field instead, under
`FlagDisablePact54Fix`) to their cap set; duplicate keys keep the last signer
(`Evl:191-196`). Verifier caps with the same name are unioned.

`enforce-verifier name` (`B:1965-1979`): innermost frame must be a defcap;
the verifier must be in the transaction (recoverable `VerifierFailure name
"not in transaction"`) and one of its caps must be in `capsBeingEvaluated`
(else `"not in scope"`).

## 9. Defpacts

State (`DefPacts/Types.hs:65-103`): `DefPactExec {stepCount, yield, step,
id, continuation {name, args}, stepHasRollback, nested: Map id
NestedDefPactExec}` and the step request `DefPactStep {step, rollback, id,
resume yield}`.

### 9.1 Starting

Applying a defpact closure with no defpact step in the frame (`Ev:345-352`):
step 0, id = the transaction hash as text. If a `DefPactExec` already exists
in this transaction, `MultipleOrNestedDefPactExecFound` (**probed**: two
defpact calls in one transaction fail). Otherwise (`Ev:373-412`) look up the
defpact, take step 0 (or `InvalidDefPactStepSupplied`), set the exec state,
and run the step body under a defpact frame `{fqn, args}`.

Step kinds: a step with rollback is `step-with-rollback`; legacy entity steps
fail with `EntityNotAllowedInDefPact`. Requesting a rollback for a step
without one is `DefPactStepHasNoRollback`.

After the step body (`Ev:1297-1314`): every nested defpact must be at the
same step (`NestedDefpactsNotAdvanced`); charge `GWrite sizeOf(exec)`; write
`SYS:Pacts[id]` = `Nothing` if this was a rollback or the last step, else the
exec; emit cross-chain events; return the step's value. The exec state stays
in the transaction (and is returned as the continuation).

### 9.2 `yield` and `resume`

- `yield obj` (`B:715-736`): needs an exec state (`YieldOutsideDefPact`). Sets
  `yield = {obj, no provenance, no source}`. `yield obj chain`: in a step
  with rollback, `EvalError "Cross-chain yield not allowed in step with
  rollback"`; otherwise provenance = `{target chain, calling module's current
  hash}` (`EvalError "no module call in stack"` at top level), source = this
  chain. Returns `obj`.
- `resume (lambda (obj) ..)` (`B:758-768`): uses the frame's defpact step
  resume value (`NoActiveDefPactExec`, `NoYieldInDefPactStep`). If the yield
  has provenance, it must equal `{this chain, calling module's hash}` or
  `{this chain, a blessed hash}`, else `YieldProvenanceDoesNotMatch`.
- `pact-id`: current exec id, else `NotInDefPactExecution`.

### 9.3 Continuing

A continuation transaction (`Evl:227-251`, `Ev:507-577`) carries `{id, step,
rollback, proof?}`. With a proof, SPV verification yields the source chain's
exec (`ContinuationError` on failure, empty stack, default info) and the
step's resume value is that exec's yield. Then read `SYS:Pacts[id]`:

| db | cross-chain exec | result |
| --- | --- | --- |
| `Just Nothing` (completed) | any | `DefPactAlreadyCompleted` |
| absent | none | `NoPreviousDefPactExecutionFound` |
| absent | present | resume from cross-chain exec |
| active | none | resume from db exec |
| active | present | require cc step > db step + 1, same continuation, same step count, else `CCDefPactContinuationError`; resume from cc exec |

Resume checks: id equal (`DefPactIdMismatch`); `0 <= step < stepCount`
(`InvalidDefPactStepSupplied`); rollback requires `step == exec.step`
(`DefPactRollbackMismatch`), otherwise `step == exec.step + 1`
(`DefPactStepMismatch`). The resume value is the request's if present, else
the stored exec's yield. The continuation's args are bound as locals, the
stored nested map is carried over, and the step runs as in 9.1 with a fresh
exec (`yield` reset to none).

Cross-chain events (`Ev:414-434`), emitted after the step's database write
with module `pact` and the provenance's module hash: `X_RESUME [source
chain, defpact name, [args]]` if the resume value has provenance and a source
chain; `X_YIELD [target chain, defpact name, [args]]` if the new yield has
provenance.

### 9.4 Nested defpacts

Calling a defpact while a defpact step is active (`Ev:353-358, 436-504`):
child id = Blake2b hash (as text) of `utf8(parent id) <> ":" <>
encodeStable(continuation)`; step and rollback copied from the parent. The
child must have the parent's step count
(`NestedDefPactParentStepCountMismatch`) and the same has-rollback flag for
this step (`NestedDefPactParentRollbackMismatch`). Child state comes from
the parent's nested map: absent at step 0 starts fresh, absent at a later
step is `NestedDefPactDoubleExecution`; present is reused as-is when the
step has a rollback and the stored step equals the requested one, advanced
by one when the stored step is the previous one, otherwise
`NestedDefPactNeverStarted` **(uncertain: the first case tests the step's
has-rollback flag, not the request's rollback flag; pin with a test)**. After
the child step, its state is stored into the parent's nested map and the
parent exec is restored; nested state is persisted only inside the parent's
record.

## 10. Modules, governance and namespaces

### 10.1 Loading

Modules are loaded during name resolution (`lowering.md`) and by
`getModule` at run time (dynamic calls, user guards, governance, table
guards). Loading reads `SYS:Modules[name]`, charges `MOpLoadModule` in the
database layer (`SQ:404-412`, `CWDB:355-366`), and merges the module's
definitions and stored dependency definitions into the per-tx map
(`PU:58-99`). `lookupModuleData` (name resolution) also charges
`MOpMergeDeps(already loaded, new + deps)`; `lookupModule` (`getModule`) does
not. An interface where a module is expected is `ExpectedModule`; absent is
`ModuleDoesNotExist`. Loaded modules are cached for the rest of the
transaction.

### 10.2 Deploy and upgrade

For a `module` top-level (`Cmp:140-182, 218-270`), before desugaring:

- Name is qualified with the current namespace if it has none.
- **Existing module** (an upgrade): keyset governance runs `(enforce-guard
  (keyset-ref-guard "<ks>"))` under the magic cap `MODULE_KEYSET`;
  capability governance, unless module admin is already held, runs
  `with-capability (GOV)` with body `()` and grants module admin. The loaded
  symbol table is then reset to its state before governance.
- **New module**: if a namespace is set, enforce its user guard under the
  magic cap `NAMESPACE`; otherwise the namespace policy decides: simple
  policy allows root, Chainweb's `SmartNamespacePolicy False ns.validate`
  (`CW:1011-1014`) rejects with `RootNamespaceInstallError`.
- Interfaces: an existing one is `CannotUpgradeInterface`; a new one gets the
  namespace check.

After desugaring, constant evaluation and hashing: a keyset-governed module
enforces its keyset ref guard again under `MODULE_KEYSET` (also on first
install). Capability governance is not tested on install. Then charge
`GWrite sizeOf(ModuleData)`, write `SYS:Modules[name]`, write
`SYS:ModuleSources[name{hash}]` with the source slice (not charged), add the
definitions to the loaded state, and grant module admin for the rest of the
transaction. The result is `LoadedModule name hash` (`"Loaded module <ns.name>,
hash <hash>"` as the tx result string).

### 10.3 Module admin

`guardForModuleCall m` (`RU:524-537`) passes if the innermost frame is in
`m` or `m` is in `moduleAdmin`, else `ModuleAdminNotAcquired m`. It gates
`with-capability`, `compose-capability`, `emit-event`, and table access (11.2).
`acquireModuleAdmin` (`Ev:584-603`, native `acquire-module-admin`) runs the
module's governance and records admin on success.

### 10.4 Namespaces and keysets

- `namespace ""` resets to root. `namespace n` (top level only,
  `NativeIsTopLevelOnly` otherwise): charge `GRead len(n)`, read, charge
  `GRead sizeOf(ns)`, set; missing is `NamespaceNotFound` (`B:1673-1692`).
- `define-namespace n user admin` (top level only, `B:1695-1738`): name must
  start with a Latin-1 letter, rest Latin-1 alphanumeric or
  `%#+-_&$@<>=^?*!|/~` (`NativeExecutionError ... "invalid namespace format"`).
  Charge `GRead len(n)`. Existing: charge `GRead sizeOf(old)`, enforce the old
  admin guard under `DEFINE_NAMESPACE`, then write. New: simple policy
  writes; smart policy calls the manager defun `(n admin)`, which must return
  a bool (`"Namespace manager function returned an invalid value"`; false is
  `"Namespace definition not permitted"`). Writes charge `GWrite sizeOf(ns)`
  and return `"Namespace defined: <n>"`.
- `define-keyset name ks` (top level only, `B:1135-1186`): name format
  (`InvalidKeysetNameFormat`). Existing keyset: enforce the old keyset under
  `DEFINE_KEYSET`, then write. New: with `FlagRequireKeysetNs` (set on
  chain) a namespace must be active (`CannotDefineKeysetOutsideNamespace`),
  the keyset name's namespace must equal it (`MismatchingKeysetNamespace`),
  and the namespace user guard is enforced under `NAMESPACE`. Write charges
  `GWrite sizeOf(ks)`, returns `"Keyset write success"`.

## 11. Database

### 11.1 Domains

| domain | table name (`PT:300-310`) | key |
| --- | --- | --- |
| user table | `<ns.>module_table` | row key |
| keysets | `SYS:KeySets` | `ns.name` or `name` |
| modules | `SYS:Modules` | `ns.module` |
| module source | `SYS:ModuleSources` | `ns.module{hash}` |
| defpacts | `SYS:Pacts` | defpact id; value `null` = completed |
| namespaces | `SYS:Namespaces` | namespace |

### 11.2 Table access guard

Every user-table native first runs `guardTable` (`RU:176-195`): the module
guard of 10.3 for the table's module, then the table value's module hash
must be the module's current hash or one of its blessed hashes
(`HashNotBlessed`). Under `FlagAllowReadInLocal` (set for `/local` only),
reads, selects and keys skip the guard; writes and table creation never do.

### 11.3 Operations

- `create-table` (`B:1001-1008`): top level only; guard; Chainweb fails with
  `TableAlreadyExists` if the table exists or is pending; records TxLog
  `("SYS:usertables", <table name without module>, encodeStable
  {module})` (`CWDB:642-662`). Returns `"TableCreated"`.
- `read` (`B:1051-1078`): guard, read; found: charge `GRead sizeOf(row)`,
  return the row (restricted to the requested fields if given); missing:
  recoverable `NoSuchObjectInDb`. `with-read` is `read` then apply the
  closure; `with-default-read` applies the closure to the default object
  without charging when the row is missing.
- `write` / `insert` / `update` (`B:1101-1124`): guard; schema check (exact
  field set and types for write/insert; for update, charge `25 * size`, then
  every field must exist in the schema and type-check); failure is
  `WriteValueDidNotMatchSchema` (message says "Insert" for all three,
  **probed**). Charge `GWrite sizeOf(supplied object)`. The backend then
  reads the existing row: insert over an existing row is `RowFoundError`,
  update of a missing row is `NoRowFound`. When a row exists, the stored row
  is the supplied fields merged over the old row (`CWDB:531-548`). A TxLog
  `(table, key, encoded stored row)` is appended. Returns `"Write
  succeeded"`.
- `keys` (`B:1126-1133`): guard; keys sorted ascending by text, duplicates
  removed from the chainweb 2.30 fork on (`CWDB:566-604`).
- `select` / `fold-db`: guard, `keys`, then read each row in key order and
  apply the closures; rows are not charged per read (only the natives' flat
  costs). Each filter result must be a bool.

Every system write (`keyset`, `namespace`, `defpact`, `module`, `module
source`) appends a TxLog `(domain, key, encoded value)` (`CWDB:494-511`).
Logs are returned in write order at commit.

### 11.4 Transactions

`evalWithinTx'` (`Evl:354-376`): begin (Chainweb fails with `TxAlreadyBegun`
if one is open), run every top-level form, commit and return the logs. On
any error: roll back (pending writes and logs discarded) and rethrow.
Transactional commit increments the tx id; Local mode always rolls back and
returns no logs (`CWDB:671-686`).

## 12. Gas

### 12.1 Units and limit

Gas is accounted in milligas, a saturating unsigned 64-bit integer
(`SatWord.hs`). Reported gas is `ceil(milligas / 1000)` (`GT:194-198`). Each
charge computes `new = used + cost`, **stores `new` even if it exceeds the
limit**, and fails when `new > limit` with fatal `GasExceeded (limit in gas)
(new in gas)` at the charging site's info and stack (`GU:29-49`). The free
model has no limit.

`sizeOf` (`SizeOf.hs:122-145`) counts bytes up to `(limit - used) / 5`; past
that it charges `bytesCounted * 5` milligas, which fails.

### 12.2 Table model constants (`G:28-58`)

`nativeBasicWork 100`, `functionArgumentCost 25`, `machineTickCost 25`,
`unconsWork 100`, `readPenalty 2500`, `writePenalty 25000`,
`metadataTxPenalty 100000`, `selectPenalty 40000000`, `concatFactor 100`,
`perByteWriteCost 200`, `perByteReadCost 100`, `sortBytePenaltyReduction
1000`, `moduleLoadSlope 200`, `moduleLoadIntercept 10`, `desugarBytePenalty
400`, `mHashBytePenalty 100`, `sizeOfBytePenalty 5`.

### 12.3 Charge points outside natives

| site | cost (milligas) | where |
| --- | --- | --- |
| function application (`GAApplyLam n`) | `25n + 50` | 3.2; `G:349` |
| native call at saturation | native table | `Ev:1453,1468` |
| list literal of n | `100n`, before elements | `Ev:292`, `G:337-347` |
| object literal of n fields | `100n`, before fields | `Ev:300` |
| `try` | 100 | `Ev:261` |
| `enforce-one` (non-empty) | 100 once | `Ev:273` |
| HOF element (`map`/`filter`/`fold`/`zip`) | 100 per element | `B:634-663`, `Ev:1075,1130-1145` |
| runtime type check | 25 per list element, object field, table field; modref with >= 10 interfaces | 3.3 |
| `require-capability` | `100 * granted caps` | `B:1191-1193`, `G:463` |
| user-table write | `200 * sizeOf(object)` | `B:1116-1117` |
| row read (`read`, `with-read`, `with-default-read` hit) | `100 * sizeOf(row)` | `B:1058-1059` |
| defpact step state | `200 * sizeOf(exec)` (even when writing completion) | `Ev:1309-1310` |
| keyset / namespace write | `200 * sizeOf(value)` | `Ev:1171-1181`, `B:1144-1146` |
| namespace read | `100 * len(name)` then `100 * sizeOf(ns)` | `B:1683-1687` |
| module install | `200 * sizeOf(ModuleData)`; source write free | `Cmp:257-261` |
| module load (`SYS:Modules` read) | `bytes / 200 + 10` | `G:391-397` |
| dependency merge (name resolution loads) | `10 * loaded * (new + deps)` | `PU:86-87`, `G:398-400` |
| equality on values | per `GComparison` | `RU:456-516` |

Module deploy also charges desugaring, hashing and transitive-dependency
work (`IR/Desugar.hs:1477,1604`, `IR/ModuleHashing.hs:46,61`,
`TransitiveDependencies.hs:241`); see `lowering.md`. Variable lookup,
`let`, `if`, `and`, `or`, `enforce`, sequencing and constants are free.

The order of a charge relative to other failures is observable (which error
wins). Each table row above names the exact point; for application the order
is: charge, then argument checks, then recursion check.

## 13. Transaction flow

### 13.1 Pact entry points (`Evl:202-264`)

- **Exec**: environment from the message, fresh state with the supplied cap
  slots, `interpret` evaluates each top-level form in order: module,
  interface, `use`, or term. The outputs are `CompileValue`s; the tx result
  is the last one, rendered as the value, or `"Loaded module <m>, hash <h>"`,
  `"Loaded interface <m>, hash <h>"`, `"Loaded imports from <m>"`.
- **Continuation**: as 9.3, one output.
- `EvalResult`: outputs, TxLogs, final `DefPactExec` (the continuation), gas
  (ceil), loaded modules, tx id, events (emission order).

### 13.2 Chainweb `applyCmd` (`CW:333-454`)

1. Flags: `DisableRuntimeRTC`, `DisableHistoryInTransactionalMode`,
   `EnforceKeyFormats`, `RequireKeysetNs`, plus fork-gated
   `DisablePact51/52/53/54/54Fix`, `DisableReentrancyCheck`
   (`CW:1048-1065`). Gas model: table, limit = gas limit * 1000.
2. If the initial (size) gas exceeds the gas limit, the tx is rejected
   (`PurchaseGasTxTooBigForGasLimit`) and not included.
3. **Buy gas**: `coin.buy-gas` (or `fund-tx` before 2.24, or under a single
   `GAS_PAYER` signer cap) in its own Pact transaction with limit 1500 gas, a
   `coin.GAS` slot, and `coin.DEBIT sender` added to signers that signed for
   `coin.GAS`. It reuses the command's gas counter, so its consumption counts
   toward the command's gas **(uncertain: the gas environment is copied with
   a new limit but shares the counter reference, `CW:800`)**. A failure here
   rejects the tx.
4. **Paid-for part**: charge the initial gas, run verifier plugins (their
   consumption is charged as a constant; plugin failure is
   `PEVerifierError`), then evaluate the payload as its own transaction with
   `managedNamespacePolicy`.
5. **Redeem gas** in a free-gas transaction (`coin.redeem-gas`, or step 1 of
   the `fund-tx` defpact before 2.24).
6. Result. Success: payload's last value, gas = used gas, logs and events =
   buy ++ payload ++ redeem, continuation = payload's exec, tx id. Failure:
   the error, gas = **the full gas limit**, logs and events = buy ++ redeem
   only, no continuation, no tx id.

`applyLocal` (`CW:252-330`) uses `Local` mode, adds `AllowReadInLocal`,
omits `DisableHistoryInTransactionalMode`, skips buy/redeem, and reports the
full limit on failure.

### 13.3 Environment data

- `read-msg k` looks up the message data object (charge `ObjOpLookup`);
  missing key or non-object data is recoverable `EnvReadFunctionFailure`;
  `read-msg` with no argument returns the whole data (`B:909-925`).
- `chain-data` (`B:1759-1772`): `{chain-id, block-height, block-time,
  prev-block-hash, sender, gas-limit, gas-price}`. On chain, block height is
  the parent's height + 1 and time/hash are the parent's (`CW:463-475`).
- `tx-hash` is the command hash; buy and redeem gas run with
  `<hash>-buygas` / `<hash>-redeemgas`.

### 13.4 Error to on-chain output (`E:1901-1940`)

`{"callStack": [], "type": T, "message": M, "info": "<origin>:<line>"}`:

- `T`: lexer/parse errors `SyntaxError`; execution, desugar and verifier
  errors `EvalError`; recoverable errors `TxFailure`.
- `M`: the bounded rendering of section 15, at most 256 characters.
- origin: the innermost stack frame's FQN rendered `ns.mod.name.{hash}`, or
  `<toplevel>` when the stack is empty (`E:1161-1166`). For recoverable
  errors the stack is the one captured when the error was raised.
- line: the start line (0-based) of the info attached to the error
  **(probed: single-line code reports `:0`)**.

## 14. Limits

- No call-depth limit. Recursion is rejected statically (desugar) and
  dynamically (3.5); everything else is bounded by gas.
- Error messages: 256 characters (code points), see 15.
- Buy-gas sub-transaction: 1500 gas.
- Warnings are capped at 100 but never reach chain output.

## 15. Error messages

Rendering rules (`E:1255-1297, 1812-1868`): `thsep` joins pieces with one
space and stops at 256 characters; the result is cut to 256 again. Pieces
already ending or starting with a space produce double spaces (marked `··`
below, meaning two spaces). `abbrevN(x)` = `x` if at most N characters, else
its first N characters plus `...`. `{id}` = `abbrev20(defpact id)`, `{key}`
= `abbrev10(row key)`. `{qn}` = `ns.module.name` (no hash). `{mn}` =
`ns.module`. `{tbl}` = `ns.module_table`. `{kind}` renders a value's kind:
`integer decimal bool string guard time unit list object table closure
modref cap-token` (a cap token value renders as `closure`). Bools render
`True`/`False`. Gas values are whole gas.

### 15.1 `EvalError` (`E:1412-1665`)

| constructor | message |
| --- | --- |
| ArrayOutOfBoundsException len ix | `Array index out of bounds. Length: {len}, Index: {ix}` |
| ArithmeticException t | `Arithmetic exception: {t}` |
| EnumerationError t | `Enumeration error: {t}` |
| DecodeError t | `Decoding error: {t}` |
| FloatingPointError t | `Floating point error: {t}` |
| GasExceeded lim used | `Gas limit "{lim}"exceeded: {used}` (no space after the quote) |
| InvariantFailure e | `Execution Invariant error, please report this to the Pact team @kadena: {15.4}` |
| NativeArgumentsError n tys | `Type error: failed to call native function {n}, with argument(s) of type(s): {k1}, {k2}` |
| EvalError t | `Program encountered an unhandled error: {t}` |
| YieldOutsideDefPact | `Failed to yield a value outside of a running defpact execution.` |
| NoActiveDefPactExec | `No active defpact execution found in the environment.` |
| NoYieldInDefPactStep ps | `No yield value found from the previous defpact step. Current step: {step} defpact id: {full id}` |
| InvalidDefPactStepSupplied ps n | `Step does not match defpact properties: Requested: {step} Step count: {n}` |
| DefPactIdMismatch req env | `Requested defpact id: {req} does not match context defpact id: {env}` |
| CCDefPactContinuationError ps _ _ | `Cross-chain defpact continuation error: defpact id: {id}` |
| NestedDefPactParentRollbackMismatch id r pr | `Nested defpact execution failed for defpact id: {id} Parameter mismatch. Rollback: {r} Parent rollback: {pr}` |
| NestedDefPactParentStepCountMismatch id n pn | `Nested defpact execution failed for defpact id: {id} Parameter mismatch. Step count: {n} Parent step count: {pn}` |
| NoPreviousDefPactExecutionFound ps | `No previous defpact execution found for defpact id:··{id}` |
| DefPactAlreadyCompleted ps | `Requested defpact execution already completed for defpact id: {id}` |
| NestedDefPactNeverStarted ps | `Requested nested defpact execution never started for defpact id: {id}` |
| NestedDefPactDoubleExecution ps | `Requested nested defpact double execution failed for defpact id: {id}` |
| MultipleOrNestedDefPactExecFound pe | `Another defpact execution context is already running in the environment for defpact id: {id}` |
| DefPactStepHasNoRollback ps | `Step has no rollback in defpact id: {id}` |
| DefPactStepNotInEnvironment | `No defpact step found in the environment.` |
| NoDefPactIdAndExecEnvSupplied | `No defpact id or execution environment supplied.` |
| DefPactRollbackMismatch ps pe | `Rollback mismatch in defpact step and defpact execution environment for defpact id: {id} Step rollback: {ps.rollback} Execution environment rollback: {pe.stepHasRollback}` |
| DefPactStepMismatch ps pe | `Step mismatch in DefPactStep and defpact execution environment for defpact id: {id} Step: {ps.step} Execution environment step: {pe.step + 1}` |
| EnforcePactVersionFailure min max | `Enforcement of Pact version failed. Current version: {pact version} Minimum version: {min} Maximum version: {max}` (with no max, a trailing space) |
| EnforcePactVersionParseFailure s | `Enforcement of Pact version failed: Could not parse {s} , expect a list of dot-separated integers.` |
| InvalidManagedCap fqn | `Install capability failed. Capability is not declared as a managed capability and cannot be installed. {qn}` |
| CapNotInstalled ct | `Managed capability {qn} was not installed. Check the sigs field or the arguments to verify that the capability is specified correctly.` |
| CapAlreadyInstalled ct | `Capability {qn} already installed.` |
| ModuleMemberDoesNotExist fqn | `Module member does not exist: {qn}` |
| NoSuchKeySet ksn | `Cannot find keyset in the database: {ksn}` |
| CannotUpgradeInterface mn | `Interface cannot be upgraded: {mn}` |
| DbOpFailure e | `Error during database operation: {15.3}` |
| DynNameIsNotModRef n | `Attempt to use {abbrev25(n)} as a dynamic name failed because it is not a valid modref.` |
| ModuleDoesNotExist mn | `Cannot find module: {mn}` |
| ExpectedModule mn | `Expected module, found interface: {mn}` |
| HashNotBlessed mn h | `Execution aborted, hash not blessed for module: {mn} with hash {h}` |
| CannotApplyPartialClosure | `Failed to apply a partial closure outside of the native callsite.` |
| ClosureAppliedToTooManyArgs | `Failed to apply a function or closure because there were too many arguments.` |
| FormIllegalWithinDefcap f | `Form not allowed within a defcap declaration. {f}` |
| RunTimeTypecheckFailure k ty | `Type check failed. The argument is··{k} but the expected type is··{kind of ty}` |
| NativeIsTopLevelOnly n | `Top-level call used in module: {n}` |
| EventDoesNotMatchModule mn | `Emitted event does not match module: {mn}` |
| InvalidEventCap fqn | `Invalid event capability: {qn}` |
| NestedDefpactsNotAdvanced id | `Nested defpact execution failed to advanced for defpact id: {id}` |
| ExpectedPactValue | `Expected a Pact value, but got a closure or table reference.` |
| NotInDefPactExecution | `Attempt to fetch defpact data failed because there's no defpact currently being executed.` |
| RootNamespaceInstallError | `Namespace installation failed. Cannot install modules in the root namespace.` |
| PointNotOnCurve | `Point lies outside of the elliptic curve.` |
| YieldProvenanceDoesNotMatch p ps | `Yield provenance does not match, received: {P(p)} , expected: {P(p1)} {P(p2)}..` where `P` = `Provenance {abbrev10(chain)} {abbrev20(hash)}` |
| MismatchingKeysetNamespace ns | `Defining keyset failed because of a namespace mismatch. Expected namespace: {abbrev10(ns)}` |
| RuntimeRecursionDetected qn | `Recursion detected by the runtime in function: {qn}` |
| SPVVerificationFailure e | `SPV verification failure: {e}` |
| ContinuationError e | `Continuation error: {e}` |
| UserGuardMustBeADefun qn dk | `User guard closure {qn} must be in a defun declaration, but got: {dk}` |
| ExpectedBoolValue v | `Expected Boolean value, but got: {kind}` |
| ExpectedStringValue v | `Expected string value, but got: {kind}` |
| ExpectedCapToken v | `Expected capability token value, but got: {kind}` |
| WriteValueDidNotMatchSchema s _ | `Insert failed because of a schema mismatch with {schema qn}` |
| ObjectIsMissingField f _ | `Key {abbrev10(f)} not found in object.` |
| InvalidKeysetFormat _ | `Invalid keyset format. Check that keys have the right length and signature scheme.` |
| InvalidKeysetNameFormat n | `Invalid keyset name format: {abbrev20(n)}` |
| CannotDefineKeysetOutsideNamespace | `Cannot define keyset outside of a namespace.` |
| NamespaceNotFound ns | `Namespace not found: {abbrev10(ns)}` |
| NativeExecutionError n m | `Native execution failed for {n} with the message: {m}` |
| OperationIsLocalOnly n | `Operation only permitted in local execution mode: {n}` |
| CannotApplyValueToNonClosure | `Cannot apply value to a non-closure.` |
| InvalidCustomKeysetPredicate t | `Invalid custom predicate for keyset: {abbrev20(t)}` (t is `expected defun` or `expected native`) |
| HyperlaneError e | `Hyperlane native error: {E:1378-1396}` |
| HyperlaneDecodeError e | `Hyperlane decode error: {E:1398-1410}` |
| ModuleAdminNotAcquired mn | `Module admin is necessary for operation but has not been acquired: {mn}` |
| UnknownException _ | `Unknown exception` |
| InvalidNumArgs c exp act | `Incorrect number of arguments ({act}) for {c} supplied; expected {exp}`, `c` = `lambda`, `user function {qn}`, or `native function {n}` |
| EntityNotAllowedInDefPact qn | `Pact 5 does not support entity expressions in defpact {qn}.··Please ensure your defpact steps have the correct number of expressions` |
| Keccak256Error _ | `Keccak256 Hashing failure: Base64URL decode failed` |
| TypecheckingFailure mn t | `static typechecking failed for {mn} \n{t}` |

`EnforcePactVersionFailure` embeds the reference binary's own version
string; reproduce `5.4.1` **(uncertain: check `Pact.Core.Version` output)**.

### 15.2 `UserRecoverableError` (`E:1669-1701`), type `TxFailure`

| constructor | message |
| --- | --- |
| UserEnforceError t | `{t}` |
| OneShotCapAlreadyUsed | `Managed capabilities can only be used once.` |
| CapabilityNotGranted ct | `The required capability has not been granted: {qn}` |
| NoSuchObjectInDb tbl k | `No value found in table {tbl} for key: {key}` |
| KeysetPredicateFailure p keys | `Keyset failure ( {pred} ):··{abbrev10(k1)}, {abbrev10(k2)}` (pieces `Keyset failure (`, pred, `): ` joined by spaces; keys in set order) |
| CapabilityPactGuardInvalidPactId cur want | `Pact guard failed because of an invalid pact id. Expected: {want}, but got: {cur}` |
| EnvReadFunctionFailure n | `{n} failed. Invalid format or missing key.` |
| VerifierFailure v m | `Verifier {v} failed with the message: {m}` |
| CapabilityGuardNotAcquired cg | `Capability not acquired: {qn}` |

### 15.3 `DbOpError` (`E:1299-1328`)

| constructor | message |
| --- | --- |
| WriteError | `Database error: Writing failed because of an error.` |
| RowReadDecodeFailure k | `Deserialization failed for the value at key: {abbrev10(k)}` |
| RowFoundError tbl k | `Insert failed because the value already exists in the table: {tbl} at key "{key}"` |
| NoRowFound tbl k | `Update failed because no row was found in table: {tbl} at key "{key}"` |
| NoSuchTable tbl | `Table access failed because table {tbl} was not found.` |
| TableAlreadyExists tbl | `Creation of user table {tbl} failed because the table already exists.` |
| TxAlreadyBegun _ | `Starting a new transaction failed because a transaction has already been initiated.` |
| NotInTx c | `Cannot execute {c} because no transaction is currently in progress.` |
| OpDisallowed | `Operation is not allowed in read-only or system-only mode.` |
| MultipleRowsReturnedFromSingleWrite | `Multiple rows were returned from a single write.` |

### 15.4 `InvariantError` (`E:1332-1376`)

`{fqnh}` = `ns.mod.name.{hash}`.

| constructor | message |
| --- | --- |
| InvariantInvalidDefKind dk t | `Invalid def kind, received {dk} {t}` |
| InvariantDefConstNotEvaluated f | `Defconst was not evaluated prior to execution: {fqnh}` |
| InvariantExpectedDefCap f | `Expected a defcap for free variable {fqnh}` |
| InvariantExpectedDefun f | `Expected a defun for free variable {fqnh}` |
| InvariantExpectedDefPact f | `Expected a defpact for free variable {fqnh}` |
| InvariantUnboundFreeVariable f | `Unbound free variable {fqnh}` |
| InvariantInvalidBoundVariable v | `Invalid bound or free variable: {v}` |
| InvariantMalformedDefun f | `Malformed defun: Body is not a lambda {fqnh}` |
| InvariantPactExecNotInEnv _ | `No pact exec found in env` |
| InvariantPactStepNotInEnv _ | `No pact step found in env` |
| InvariantInvalidManagedCapIndex i f | `Invalid managed cap argument index {i} for function {qn}` |
| InvariantArgLengthMismatch f e g | `Argument length mismatch for {fqnh} , expected {e}, got {g}` |
| InvariantInvalidManagedCapKind m | `Invalid managed cap kind {m}` |
| InvariantNoSuchKeyInTable tbl k | `No such key {k} in table {tbl}` |
| InvariantEmptyCapStackFailure | `Attempted to pop or manipulate the capstack, but it was found to be empty` |

## 16. Quirks to pin with tests

Each is observable and should be reproduced at the one place it surfaces:

1. Full lambda application skips argument type checks (3.2, probed).
2. Nullary defun and nullary lambda calls charge no application gas;
   nullary defpacts charge 50 (3.2).
3. `try` keeps events emitted inside a failed body (5.2, probed).
4. `try` and `enforce-one` catch only recoverable errors (5.1, probed).
5. `(enforce-one msg [])` fails with `internal CEnforceOne error`
   (5.3, probed; the REPL differs).
6. Return types are unchecked on chain (3.4).
7. `GasExceeded` text has no space before `exceeded:`; type-check text has
   double spaces (15.1).
8. Defpact under-application reports "too many arguments" (3.2).
9. Write schema mismatch says "Insert" for write and update (11.3, probed).
10. The gas counter keeps the overshooting total after `GasExceeded`
    (12.1); chainweb then reports the full limit anyway.
11. Re-partial application of a partial native drops earlier arguments
    (3.2, uncertain).
12. Nested defpact reuse test uses the step's has-rollback flag (9.4,
    uncertain).
13. Buy-gas consumption shares the command's gas counter (13.2, uncertain).
14. The REPL (a separate evaluator) reports an error in applying a function
    (arity, argument and return types, recursion, the application charge)
    at the call site; the chain reports it at the function. `PactError`
    keeps both (`span`, `call_site`); stack frames and gas-log entries use
    the call site. A native applied away from where it was written logs its
    charges at its call site.
15. With a gas limit but the free model the reference still charges, with
    its free cost configuration (every constant 1, natives 0):
    `(map (+ 1) [1 2])` costs 166 milligas.
16. Warnings are only observable in the REPL, so their text is the REPL
    evaluator's (`Module guards have been deprecated`; the chain evaluator's
    copy reads `deprecate`). At most 100 are kept between two reads.
17. A user-managed capability installed from signatures takes the least
    matching signed token in value order, across all signers (the
    reference searches the union of the signers' capability sets).
