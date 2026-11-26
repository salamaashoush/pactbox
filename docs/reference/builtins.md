# Pact 5 native functions

A catalogue of every native function in the reference Pact 5 interpreter:
names, overloads, semantics, error text, gas, and the desugarer and evaluator
special cases. It describes the reference at `../kadena-refs/pact-5`
(`5.4.1-14-g8e8841fc`) and the binary `../kadena-refs/bin/pact-5.4.1/pact`.
Every `path:line` citation is relative to the pact-5 checkout. Behaviour
marked "verified" was run on the binary; everything else is read from source.

## Conventions

### Two evaluators

The node evaluates with the CEK machine (`pact/Pact/Core/IR/Eval/CEK/`,
selected in `pact/Pact/Core/Evaluate.hs:64-65`). The `pact` REPL, both
interactive and when loading `.repl` files, evaluates with the direct-style
interpreter in `pact-repl/Pact/Core/IR/Eval/Direct/`
(`pact-repl/Pact/Core/Repl/Compile.hs:131`, `pact-repl/Pact/Core/Repl.hs:118`).
The two share the desugarer, gas model, errors and most helpers, but each has
its own copy of every native (`.../CEK/CoreBuiltin.hs`,
`pact-repl/.../Direct/CoreBuiltin.hs`). Consensus behaviour is the CEK one.
Where an entry has a "CEK vs Direct" line, the REPL (and so any conformance
test run through the REPL) does not show the on-chain behaviour.

The interactive REPL does not reset the call stack or recursion-check state
after an uncaught error, so later lines in the same session can fail with
spurious `Recursion detected by the runtime` errors, print stale frames, or
pass module-admin checks they should fail (observed by several probes). Probe
each error case in a fresh session, or inside `expect-failure` in a file.

### Names and arity overloads

Each native has one constructor in `CoreBuiltin` (`pact/Pact/Core/Builtin.hs:89`)
and one fixed arity (`builtinArity`, `pact/Pact/Core/Builtin.hs:585`). Natives
with several arities are several constructors. The eleven extra constructors in
`coreBuiltinOverloads` (`pact/Pact/Core/Builtin.hs:256`) are absent from the
name map, so their internal names (`round-prec`, `enumerate-step`,
`select-with-fields`, ...) cannot be written in source: `(round-prec 1.5 1)`
fails with `Cannot find module:  round-prec` (two spaces; verified).

The desugarer picks an overload only when the native is the head of a
syntactic application with that exact argument count
(`desugarCoreBuiltinArity`, `pact/Pact/Core/IR/Desugar.hs:147-185`):

- `(- x)` becomes `negate`.
- `(enumerate a b c)` becomes `enumerate-step`.
- `(select t fields where)` becomes `select-with-fields`.
- `(sort fields objs)` becomes `sort-object`.
- `(round x p)`, `(ceiling x p)`, `(floor x p)` become the `-prec` variants.
- `(str-to-int base s)` becomes `str-to-int-base`.
- `(read-msg)` becomes `read-msg-default`.
- `(define-keyset name)` becomes `define-read-keyset`.
- `(yield obj chain)` becomes `yield-to-chain`.
- `(read t k fields)` becomes `read-with-fields`.
- `(poseidon-hash-hack-a-chain a b ...)` and `(hash-poseidon a b ...)` take any
  number of arguments, which the desugarer wraps into one list literal.

An indirect application uses the base constructor's arity, so
`(let ((f round)) (f 1.5 2))` fails with `Attempted to apply a closure to too
many arguments` (verified). Error messages name the internal constructor:
`(round 1.5 "a")` reports `Type error: failed to call native function
round-prec with argument(s) of type(s): decimal, string` (verified).

Applying a native to fewer arguments than its arity builds a partial native
that charges nothing until saturated; applying it to more fails with
`Attempted to apply a closure to too many arguments`
(`pact/Pact/Core/IR/Eval/CEK/Evaluator.hs:1451-1477`). A partial native as a
top-level result fails with `Program encountered an unhandled raised error:
Evaluation did not reduce to a value` (verified with `(+ 1)`).

Natives are resolved before local variables: the desugarer looks a bare name
up in `eeNatives` before anything else
(`pact/Pact/Core/IR/Desugar.hs:428-431`), so on chain a `let` binding named
like a native is ignored at its use sites. The REPL rejects such code instead,
with `Variable length shadows native with the same name`
(`pact-repl/Pact/Core/Repl/Compile.hs:283-292`; verified).

### Special forms

These names are syntax, handled by `desugarSpecial`
(`pact/Pact/Core/IR/Desugar.hs:331-410`), and most have no `CoreBuiltin`
constructor: `and`, `or`, `if`, `enforce`, `enforce-one`, `with-capability`,
`create-user-guard`, `try`, `error`, `pure`, `do`, `suspend`, `map`, `cond`.
`map` and `cond` are also natives: `map` is eta-expanded and then applied as
the `map` native, and `cond` desugars into nested `if` wrapped in a nullary
closure passed to the `cond` native. `error` and `pure` are special forms only
when `FlagDisablePact53` is unset (`forkedToSpecialForm`,
`pact/Pact/Core/IR/Desugar.hs:308-315`). Three more names are rewritten by the
desugarer: `constantly` (a two-argument lambda returning its first argument),
`CHARSET_ASCII` (the integer 0) and `CHARSET_LATIN1` (the integer 1)
(`pact/Pact/Core/IR/Desugar.hs:433-440`).

### Version gating

`FlagDisablePact51` removes `hash-poseidon` and `hash-keccak256` from the name
map (`pact/Pact/Core/Environment/Utils.hs:142-157`). No other native is gated
by name. Behaviour inside natives that changed at a fork is gated by the
`FlagDisablePact5x` flags and is noted per entry.

### Errors

Errors render as the message after the `file:line:col: ` prefix. A wrong
argument shape always gives
`Type error: failed to call native function NAME with argument(s) of type(s): T1, T2`
(`argsError`, `pact/Pact/Core/IR/Eval/CEK/Utils.hs:35-55`), with NAME from
`coreBuiltinToText` and each type rendered as its primitive name, or `list`,
`object`, `table`, `closure`, `modref`. Capability tokens render as `closure`
(`toArgTypeError`, line 53). Messages raised with `throwNativeExecutionError`
render as `native execution failure, NAME failed with message: MSG`
(`pact/Pact/Core/Errors.hs:916`).

Errors come in two kinds. Recoverable errors (`UserRecoverableError`,
`pact/Pact/Core/Errors.hs:1001-1044`) are what `enforce`, `enforce-one`,
`error`, failed `read-*`, missing rows, keyset and capability failures raise;
`try` and `enforce-one` catch these and nothing else. Every other error
(`EvalError`, rendered by `pact/Pact/Core/Errors.hs:756`) is unrecoverable: it aborts
the transaction, and `try` does not catch it (`(try 1 (/ 1 0))` still fails;
verified). Entries mark each message (recoverable) or (unrecoverable).

The messages in the entries are the REPL rendering (the `Pretty` instances).
Transaction results on chain carry a different, bounded rendering
(`pactErrorToBoundedText`, `pact/Pact/Core/Errors.hs:1870`, built from
`evalErrorToBoundedText` at line 1412 and `userRecoverableErrorToBoundedText`
at line 1669): reworded in places, user-controlled text abbreviated, and the
whole message cut to 256 characters (`ensureBound`, line 1293). For example an
out-of-bounds `at` prints `Array index out of bounds. Length (2), Index (5)`
in the REPL but records `Array index out of bounds. Length: 2, Index: 5` on
chain. The appendix at the end lists the on-chain text for every error.

### Gas

All amounts are milligas (1 gas = 1000 milligas; `milliGasToGas` rounds up,
`pact/Pact/Core/Gas/Types.hs:187-198`). The figures are the on-chain table
model (`tableGasModel`, `pact/Pact/Core/Gas/TableGasModel.hs:61`) with the
constants in `tableGasCostConfig` (lines 28-58): native basic work 100,
function argument 25, machine tick 25, uncons 100, read penalty 2,500, write
penalty 25,000, metadata penalty 100,000, select penalty 40,000,000, concat
factor 100, per byte written 200, per byte read 100, sort reduction 1,000,
module load slope 200 and intercept 10, desugar 400 per byte, Blake2b 100 per
byte, sizeOf 5 per byte, Keccak 146 per 100 bytes and 2,120 per chunk,
Poseidon 50,000 quadratic and 38,000 linear.

A native charges in two parts. The flat cost from `coreBuiltinGasCost`
(`pact/Pact/Core/Gas/TableGasModel.hs:489-735`, listed in the enumeration
table below) is charged when the native is applied to its full arity, before
its body runs (`pact/Pact/Core/IR/Eval/CEK/Evaluator.hs:1453,1468`). The body
then makes dynamic charges through `chargeGasArgs`, priced by `runTableModel`
(`pact/Pact/Core/Gas/TableGasModel.hs:324-481`). Every charge adds to the
running total first and then compares it with the limit, so the transaction
fails at the first charge that crosses it
(`pact/Pact/Core/Gas/Utils.hs:29-58`) with `Gas limit "L"exceeded: N` (no space
before `exceeded`; L is the limit and N the new total, both in gas; verified).
Gas accumulates across REPL lines; a failed line keeps what it charged. The
relative order of charges and of checks that can fail is therefore
observable, and entries state it.

Shared dynamic charges:

- Closure application (user function or lambda with arguments, as applied by
  `map`, `fold`, `filter`, `zip`, `select`, `with-read`, ...):
  `GAApplyLam` = 25 * argument count + 50
  (`pact/Pact/Core/Gas/TableGasModel.hs:349`). A native passed as the function
  charges its own flat cost instead.
- Uncons: 100 per list element taken by `map`, `filter`, `fold`, `zip` and
  per extra `enforce-one` condition (`chargeUnconsWork`,
  `pact/Pact/Core/IR/Eval/Runtime/Utils.hs:236`).
- List and object literals: 100 per element or field at construction
  (`pact/Pact/Core/IR/Eval/CEK/Evaluator.hs:292,300`).
- Comparisons (`litCmpGassed`, `valEqGassed`,
  `pact/Pact/Core/IR/Eval/Runtime/Utils.hs:456-516`): integers
  100 + max bit size (a small integer counts as 64 bits); decimals
  100 + max mantissa bits + the division cost of the two mantissas; strings
  100 + length of the left operand in code points; booleans, unit and times
  free; lists, objects, capability tokens and user or capability guard
  arguments 100 per element, charged once per level before the elements are
  compared, and only when the lengths match.
- Runtime type checks of arguments and return values: 25 per list element or
  object field checked (`gassedRuntimeTypecheck`,
  `pact/Pact/Core/IR/Eval/Runtime/Utils.hs:242-318`).

`sizeOf` (`pact/Pact/Core/SizeOf.hs:123-145`) estimates a value's serialised
size in bytes for read, write, hash and `make-list` charges. It charges
nothing itself unless the count passes what the remaining gas could pay for at
5 milligas per byte, in which case it charges that and so exhausts gas.
Sizes: string UTF-8 bytes + 4; integer max(64, bits) / 8 (at least 8); array or
map 5 + elements (a map as a list of pairs, each pair 1 + key + value);
boolean 1; `Int` 5; `Word64` and `Int64` 9; time 8; constructors add a 1 or 2
byte tag (`makeSizeOf`).

The REPL starts with `freeGasModel` and no limit
(`pact/Pact/Core/Gas/Types.hs:475-482`). With no limit `chargeGasArgsM`
records nothing at all (`pact/Pact/Core/Gas/Utils.hs:49`), so to observe table
gas in the REPL run `(env-gasmodel "table")`, `(env-gaslimit N)` and
`(env-gaslog)`. REPL-only natives charge no flat gas (`builtinChargesGas`,
`pact/Pact/Core/Builtin.hs:806`).

## Enumeration order and serialisation

Stored modules encode a native as a CBOR `Word16` equal to the constructor's
position in the `CoreBuiltin` declaration (`fromEnum` of the derived `Enum`
instance; `pact/Pact/Core/Serialise/CBOR_V1.hs:895-905`), and decoding rejects
any value above the last index. The order is pinned by
`pact-tests/constructor-tag-goldens/CoreBuiltin.golden` (indices in hex) and is
consensus-critical: module hashes are computed over this encoding. Text names
from `coreBuiltinToText` (`pact/Pact/Core/Builtin.hs:276`) are used in error
messages and must not change either (comment at lines 270-275).

The REPL builtin type `ReplBuiltin CoreBuiltin` numbers the 138 core
constructors 0 to 137 and then the `ReplOnlyBuiltin` constructors from 138
(`pact/Pact/Core/Builtin.hs:877-892`), also encoded as `Word16`
(`pact/Pact/Core/Serialise/CBOR_V1.hs:917-925`). Only modules loaded in the
REPL can contain these.

`pact -b` prints the 161 names a program can use: the 127 core natives that
are not overloads followed by the 34 REPL natives that are not overloads.

### Core natives

| Index | Constructor | Name (`coreBuiltinToText`) | Source name | Arity | Flat gas (mg) |
| ---: | --- | --- | --- | ---: | ---: |
| 0 | `CoreAdd` | `+` | `+` | 2 | 100 |
| 1 | `CoreSub` | `-` | `-` | 2 | 100 |
| 2 | `CoreMultiply` | `*` | `*` | 2 | 100 |
| 3 | `CoreDivide` | `/` | `/` | 2 | 100 |
| 4 | `CoreNegate` | `negate` | `negate` | 1 | 100 |
| 5 | `CoreAbs` | `abs` | `abs` | 1 | 100 |
| 6 | `CorePow` | `^` | `^` | 2 | 100 |
| 7 | `CoreNot` | `not` | `not` | 1 | 100 |
| 8 | `CoreEq` | `=` | `=` | 2 | 100 |
| 9 | `CoreNeq` | `!=` | `!=` | 2 | 100 |
| 10 | `CoreGT` | `>` | `>` | 2 | 100 |
| 11 | `CoreGEQ` | `>=` | `>=` | 2 | 100 |
| 12 | `CoreLT` | `<` | `<` | 2 | 100 |
| 13 | `CoreLEQ` | `<=` | `<=` | 2 | 100 |
| 14 | `CoreBitwiseAnd` | `&` | `&` | 2 | 250 |
| 15 | `CoreBitwiseOr` | `|` | `|` | 2 | 250 |
| 16 | `CoreBitwiseXor` | `xor` | `xor` | 2 | 250 |
| 17 | `CoreBitwiseFlip` | `~` | `~` | 1 | 250 |
| 18 | `CoreBitShift` | `shift` | `shift` | 2 | 100 |
| 19 | `CoreRound` | `round` | `round` | 1 | 100 |
| 20 | `CoreCeiling` | `ceiling` | `ceiling` | 1 | 100 |
| 21 | `CoreFloor` | `floor` | `floor` | 1 | 100 |
| 22 | `CoreRoundPrec` | `round-prec` | `round` (overload) | 2 | 100 |
| 23 | `CoreCeilingPrec` | `ceiling-prec` | `ceiling` (overload) | 2 | 100 |
| 24 | `CoreFloorPrec` | `floor-prec` | `floor` (overload) | 2 | 100 |
| 25 | `CoreExp` | `exp` | `exp` | 1 | 2_000 |
| 26 | `CoreLn` | `ln` | `ln` | 1 | 1_000 |
| 27 | `CoreSqrt` | `sqrt` | `sqrt` | 1 | 1_000 |
| 28 | `CoreLogBase` | `log` | `log` | 2 | 1_000 |
| 29 | `CoreLength` | `length` | `length` | 1 | 100 |
| 30 | `CoreTake` | `take` | `take` | 2 | 100 |
| 31 | `CoreDrop` | `drop` | `drop` | 2 | 100 |
| 32 | `CoreConcat` | `concat` | `concat` | 1 | 100 |
| 33 | `CoreReverse` | `reverse` | `reverse` | 1 | 100 |
| 34 | `CoreContains` | `contains` | `contains` | 2 | 100 |
| 35 | `CoreSort` | `sort` | `sort` | 1 | 100 |
| 36 | `CoreSortObject` | `sort-object` | `sort` (overload) | 2 | 100 |
| 37 | `CoreRemove` | `remove` | `remove` | 2 | 100 |
| 38 | `CoreMod` | `mod` | `mod` | 2 | 100 |
| 39 | `CoreMap` | `map` | `map` | 2 | 100 |
| 40 | `CoreFilter` | `filter` | `filter` | 2 | 100 |
| 41 | `CoreZip` | `zip` | `zip` | 3 | 100 |
| 42 | `CoreIntToStr` | `int-to-str` | `int-to-str` | 2 | 100 |
| 43 | `CoreStrToInt` | `str-to-int` | `str-to-int` | 1 | 100 |
| 44 | `CoreStrToIntBase` | `str-to-int-base` | `str-to-int` (overload) | 2 | 100 |
| 45 | `CoreFold` | `fold` | `fold` | 3 | 100 |
| 46 | `CoreDistinct` | `distinct` | `distinct` | 1 | 100 |
| 47 | `CoreFormat` | `format` | `format` | 2 | 100 |
| 48 | `CoreEnumerate` | `enumerate` | `enumerate` | 2 | 100 |
| 49 | `CoreEnumerateStepN` | `enumerate-step` | `enumerate` (overload) | 3 | 100 |
| 50 | `CoreShow` | `show` | `show` | 1 | 100 |
| 51 | `CoreReadMsg` | `read-msg` | `read-msg` | 1 | 200 |
| 52 | `CoreReadMsgDefault` | `read-msg-default` | `read-msg` (overload) | 0 | 200 |
| 53 | `CoreReadInteger` | `read-integer` | `read-integer` | 1 | 200 |
| 54 | `CoreReadDecimal` | `read-decimal` | `read-decimal` | 1 | 200 |
| 55 | `CoreReadString` | `read-string` | `read-string` | 1 | 200 |
| 56 | `CoreReadKeyset` | `read-keyset` | `read-keyset` | 1 | 200 |
| 57 | `CoreEnforceGuard` | `enforce-guard` | `enforce-guard` | 1 | 2_000 |
| 58 | `CoreEnforceKeyset` | `enforce-keyset` | `enforce-keyset` | 1 | 2_000 |
| 59 | `CoreKeysetRefGuard` | `keyset-ref-guard` | `keyset-ref-guard` | 1 | 2_000 |
| 60 | `CoreAt` | `at` | `at` | 2 | 100 |
| 61 | `CoreMakeList` | `make-list` | `make-list` | 2 | 100 |
| 62 | `CoreB64Encode` | `base64-encode` | `base64-encode` | 1 | 250 |
| 63 | `CoreB64Decode` | `base64-decode` | `base64-decode` | 1 | 250 |
| 64 | `CoreStrToList` | `str-to-list` | `str-to-list` | 1 | 250 |
| 65 | `CoreYield` | `yield` | `yield` | 1 | 100 |
| 66 | `CoreYieldToChain` | `yield-to-chain` | `yield` (overload) | 2 | 100 |
| 67 | `CoreResume` | `resume` | `resume` | 1 | 500 |
| 68 | `CoreBind` | `bind` | `bind` | 2 | 100 |
| 69 | `CoreRequireCapability` | `require-capability` | `require-capability` | 1 | 500 |
| 70 | `CoreComposeCapability` | `compose-capability` | `compose-capability` | 1 | 500 |
| 71 | `CoreInstallCapability` | `install-capability` | `install-capability` | 1 | 500 |
| 72 | `CoreEmitEvent` | `emit-event` | `emit-event` | 1 | 1_000 |
| 73 | `CoreCreateCapabilityGuard` | `create-capability-guard` | `create-capability-guard` | 1 | 100 |
| 74 | `CoreCreateCapabilityPactGuard` | `create-capability-pact-guard` | `create-capability-pact-guard` | 1 | 100 |
| 75 | `CoreCreateModuleGuard` | `create-module-guard` | `create-module-guard` | 1 | 200 |
| 76 | `CoreCreateDefPactGuard` | `create-pact-guard` | `create-pact-guard` | 1 | 200 |
| 77 | `CoreCreateTable` | `create-table` | `create-table` | 1 | 250_000 |
| 78 | `CoreDescribeKeyset` | `describe-keyset` | `describe-keyset` | 1 | 100_000 |
| 79 | `CoreDescribeModule` | `describe-module` | `describe-module` | 1 | 100_000 |
| 80 | `CoreDescribeTable` | `describe-table` | `describe-table` | 1 | 100_000 |
| 81 | `CoreDefineKeySet` | `define-keyset` | `define-keyset` | 2 | 5_000 |
| 82 | `CoreDefineKeysetData` | `define-read-keyset` | `define-keyset` (overload) | 1 | 5_000 |
| 83 | `CoreFoldDb` | `fold-db` | `fold-db` | 3 | 40_000_000 |
| 84 | `CoreInsert` | `insert` | `insert` | 3 | 25_000 |
| 85 | `CoreKeys` | `keys` | `keys` | 1 | 40_000_000 |
| 86 | `CoreRead` | `read` | `read` | 2 | 2_500 |
| 87 | `CoreSelect` | `select` | `select` | 2 | 40_000_000 |
| 88 | `CoreSelectWithFields` | `select-with-fields` | `select` (overload) | 3 | 40_000_000 |
| 89 | `CoreUpdate` | `update` | `update` | 3 | 25_000 |
| 90 | `CoreWithDefaultRead` | `with-default-read` | `with-default-read` | 4 | 2_500 |
| 91 | `CoreWithRead` | `with-read` | `with-read` | 3 | 2_500 |
| 92 | `CoreWrite` | `write` | `write` | 3 | 25_000 |
| 93 | `CoreTxHash` | `tx-hash` | `tx-hash` | 0 | 100 |
| 94 | `CoreAndQ` | `and?` | `and?` | 3 | 100 |
| 95 | `CoreOrQ` | `or?` | `or?` | 3 | 100 |
| 96 | `CoreWhere` | `where` | `where` | 3 | 100 |
| 97 | `CoreNotQ` | `not?` | `not?` | 2 | 100 |
| 98 | `CoreHash` | `hash` | `hash` | 1 | 100 |
| 99 | `CoreContinue` | `continue` | `continue` | 1 | 100 |
| 100 | `CoreParseTime` | `parse-time` | `parse-time` | 2 | 500 |
| 101 | `CoreFormatTime` | `format-time` | `format-time` | 2 | 500 |
| 102 | `CoreTime` | `time` | `time` | 1 | 500 |
| 103 | `CoreAddTime` | `add-time` | `add-time` | 2 | 250 |
| 104 | `CoreDiffTime` | `diff-time` | `diff-time` | 2 | 250 |
| 105 | `CoreHours` | `hours` | `hours` | 1 | 250 |
| 106 | `CoreMinutes` | `minutes` | `minutes` | 1 | 250 |
| 107 | `CoreDays` | `days` | `days` | 1 | 250 |
| 108 | `CoreCompose` | `compose` | `compose` | 3 | 100 |
| 109 | `CoreCreatePrincipal` | `create-principal` | `create-principal` | 1 | 100 |
| 110 | `CoreIsPrincipal` | `is-principal` | `is-principal` | 1 | 100 |
| 111 | `CoreTypeOfPrincipal` | `typeof-principal` | `typeof-principal` | 1 | 100 |
| 112 | `CoreValidatePrincipal` | `validate-principal` | `validate-principal` | 2 | 250 |
| 113 | `CoreNamespace` | `namespace` | `namespace` | 1 | 100 |
| 114 | `CoreDefineNamespace` | `define-namespace` | `define-namespace` | 3 | 25_000 |
| 115 | `CoreDescribeNamespace` | `describe-namespace` | `describe-namespace` | 1 | 100_000 |
| 116 | `CoreChainData` | `chain-data` | `chain-data` | 0 | 500 |
| 117 | `CoreIsCharset` | `is-charset` | `is-charset` | 2 | 500 |
| 118 | `CorePactId` | `pact-id` | `pact-id` | 0 | 100 |
| 119 | `CoreZkPairingCheck` | `pairing-check` | `pairing-check` | 2 | 100 |
| 120 | `CoreZKScalarMult` | `scalar-mult` | `scalar-mult` | 3 | 100 |
| 121 | `CoreZkPointAdd` | `point-add` | `point-add` | 3 | 100 |
| 122 | `CorePoseidonHashHackachain` | `poseidon-hash-hack-a-chain` | `poseidon-hash-hack-a-chain` | 1 | 124_000 |
| 123 | `CoreTypeOf` | `typeof` | `typeof` | 1 | 100 |
| 124 | `CoreDec` | `dec` | `dec` | 1 | 100 |
| 125 | `CoreCond` | `cond` | `cond` | 1 | 100 |
| 126 | `CoreIdentity` | `identity` | `identity` | 1 | 100 |
| 127 | `CoreVerifySPV` | `verify-spv` | `verify-spv` | 2 | 100_000 |
| 128 | `CoreEnforceVerifier` | `enforce-verifier` | `enforce-verifier` | 1 | 10_000 |
| 129 | `CoreAcquireModuleAdmin` | `acquire-module-admin` | `acquire-module-admin` | 1 | 20_000 |
| 130 | `CoreHyperlaneMessageId` | `hyperlane-message-id` | `hyperlane-message-id` | 1 | 2_000 |
| 131 | `CoreHyperlaneDecodeMessage` | `hyperlane-decode-token-message` | `hyperlane-decode-token-message` | 1 | 2_000 |
| 132 | `CoreHyperlaneEncodeMessage` | `hyperlane-encode-token-message` | `hyperlane-encode-token-message` | 1 | 2_000 |
| 133 | `CoreReadWithFields` | `read-with-fields` | `read` (overload) | 3 | 2_500 |
| 134 | `CoreListModules` | `list-modules` | `list-modules` | 0 | 100_000 |
| 135 | `CoreStaticRedeploy` | `static-redeploy` | `static-redeploy` | 1 | 100 |
| 136 | `CoreHashKeccak256` | `hash-keccak256` | `hash-keccak256` | 1 | 1_000 |
| 137 | `CoreHashPoseidon` | `hash-poseidon` | `hash-poseidon` | 1 | 124_000 |

### REPL-only natives

Index is the `Word16` written for `ReplBuiltin CoreBuiltin`; ordinal is the
position in `ReplOnlyBuiltin` (`pact/Pact/Core/Builtin.hs:753`). Overloads
are selected by argument count in `pact/Pact/Core/IR/Desugar.hs:187-218`.

| Index | Ordinal | Constructor | Name | Source name | Arity |
| ---: | ---: | --- | --- | --- | ---: |
| 138 | 0 | `RExpect` | `expect` | `expect` | 3 |
| 139 | 1 | `RExpectFailure` | `expect-failure` | `expect-failure` | 2 |
| 140 | 2 | `RExpectFailureMatch` | `expect-failure-match` | `expect-failure` (overload) | 3 |
| 141 | 3 | `RExpectThat` | `expect-that` | `expect-that` | 3 |
| 142 | 4 | `RPrint` | `print` | `print` | 1 |
| 143 | 5 | `REnvStackFrame` | `env-stackframe` | `env-stackframe` | 0 |
| 144 | 6 | `REnvChainData` | `env-chain-data` | `env-chain-data` | 1 |
| 145 | 7 | `REnvData` | `env-data` | `env-data` | 1 |
| 146 | 8 | `REnvEvents` | `env-events` | `env-events` | 1 |
| 147 | 9 | `REnvHash` | `env-hash` | `env-hash` | 1 |
| 148 | 10 | `REnvKeys` | `env-keys` | `env-keys` | 1 |
| 149 | 11 | `REnvSigs` | `env-sigs` | `env-sigs` | 1 |
| 150 | 12 | `RBeginTx` | `begin-tx` | `begin-tx` | 0 |
| 151 | 13 | `RBeginNamedTx` | `begin-named-tx` | `begin-tx` (overload) | 1 |
| 152 | 14 | `RCommitTx` | `commit-tx` | `commit-tx` | 0 |
| 153 | 15 | `RRollbackTx` | `rollback-tx` | `rollback-tx` | 0 |
| 154 | 16 | `RSigKeyset` | `sig-keyset` | `sig-keyset` | 0 |
| 155 | 17 | `RTestCapability` | `test-capability` | `test-capability` | 1 |
| 156 | 18 | `REnvExecConfig` | `env-exec-config` | `env-exec-config` | 1 |
| 157 | 19 | `REnvNamespacePolicy` | `env-namespace-policy` | `env-namespace-policy` | 2 |
| 158 | 20 | `REnvGas` | `env-gas` | `env-gas` | 0 |
| 159 | 21 | `REnvGasSet` | `env-set-gas` | `env-gas` (overload) | 1 |
| 160 | 22 | `REnvMilliGas` | `env-milligas` | `env-milligas` | 0 |
| 161 | 23 | `REnvSetMilliGas` | `env-set-milligas` | `env-set-milligas` | 1 |
| 162 | 24 | `REnvGasLimit` | `env-gaslimit` | `env-gaslimit` | 1 |
| 163 | 25 | `REnvGasLog` | `env-gaslog` | `env-gaslog` | 0 |
| 164 | 26 | `REnvGasModel` | `env-gasmodel` | `env-gasmodel` | 1 |
| 165 | 27 | `REnvAskGasModel` | `env-ask-gasmodel` | `env-gasmodel` (overload) | 0 |
| 166 | 28 | `RContinuePact` | `continue-pact` | `continue-pact` | 1 |
| 167 | 29 | `RContinuePactRollback` | `continue-pact-with-rollback` | `continue-pact` (overload) | 2 |
| 168 | 30 | `RContinuePactRollbackYield` | `continue-pact-rollback-yield` | `continue-pact` (overload) | 3 |
| 169 | 31 | `RContinuePactRollbackYieldObj` | `continue-pact-rollback-yield-object` | `continue-pact` (overload) | 4 |
| 170 | 32 | `RPactState` | `pact-state` | `pact-state` | 0 |
| 171 | 33 | `RResetPactState` | `reset-pact-state` | `pact-state` (overload) | 1 |
| 172 | 34 | `RPactVersion` | `pact-version` | `pact-version` | 0 |
| 173 | 35 | `REnforcePactVersionMin` | `enforce-pact-version` | `enforce-pact-version` | 1 |
| 174 | 36 | `REnforcePactVersionRange` | `enforce-pact-version-range` | `enforce-pact-version` (overload) | 2 |
| 175 | 37 | `REnvEnableReplNatives` | `env-enable-repl-natives` | `env-enable-repl-natives` | 1 |
| 176 | 38 | `REnvModuleAdmin` | `env-module-admin` | `env-module-admin` | 1 |
| 177 | 39 | `REnvVerifiers` | `env-verifiers` | `env-verifiers` | 1 |
| 178 | 40 | `REnvSetDebugFlag` | `env-set-debug-flag` | `env-set-debug-flag` | 1 |
| 179 | 41 | `RLoad` | `load` | `load` | 1 |
| 180 | 42 | `RLoadWithEnv` | `load-with-env` | `load` (overload) | 2 |
| 181 | 43 | `RTypecheck` | `typecheck` | `typecheck` | 1 |

## Arithmetic

Integers are unbounded (`Integer`). Decimals are `Data.Decimal` values: a `Word8` scale (0 to 255 places) and an unbounded mantissa (`../haskell-decimal/src/Data/Decimal.hs`). Wherever an overload mixes an integer and a decimal, the integer is converted to scale 0 (`Decimal 0 i`) and the decimal case runs. The decimal operations differ in how they pick the result scale:

- `+` and `-`: if one operand's mantissa is 0, the other operand is returned unchanged (so `(+ 1.50 0.0)` keeps scale 2, and `(- 0.0 1.50)` is `Decimal 2 -150`); otherwise both are brought to the larger scale and added exactly, with no normalisation (`Decimal.hs:229-235`). `(+ 1.50 1.5)` has scale 2.
- `*`: a zero operand gives `0` at scale 0; otherwise the exact rational product is rounded half-even to 255 places and normalised (trailing zeros stripped) (`Decimal.hs:238-240`). `(* 1.50 2)` has scale 0.
- `/`: exact rational quotient, rounded half-even to 255 places, normalised (`Decimal.hs:248-254`). `(/ 1.0 3.0)` is `0.` followed by 255 threes.
- Transcendentals (`^` on decimals, `exp`, `ln`, `log`, `sqrt`) go through MPFR (`pact/Pact/Core/Trans/MPFR.hs`). Inputs are converted exactly (via `mpq`) and rounded to an MPFR value with the default precision, 53 bits, round-to-nearest-even (`MPFR.hs:99-117`, no `mpfr_set_default_prec` anywhere in the tree). The 53-bit result is read back as an exact rational (`mpfr_get_q`) and converted with `fromRational`, i.e. rounded half-even to 255 places and normalised (`MPFR.hs:217-238`). Results are therefore the exact decimal expansion of a binary64 value: `(exp 1)` is `2.718281828459045090795598298427648842334747314453125`, `(^ 1.1 2)` is `1.2100000000000001865174681370262987911701202392578125`. NaN and infinities become an error; MPFR underflow becomes `0` (`MPFR.hs:253-266`). MPFR's exponent range is large, so `(exp 1000000)` returns a 434,295-digit integral decimal rather than failing.

Scale is observable: `show`, hashes and stored values see it. The REPL's value printer hides it for integral decimals (`roundTo 0 d == d` prints as `<int>.0`, else the full scale), so `(+ 1.50 1.5)` prints `3.0` while `(show (+ 1.50 1.5))` is `"3.00"` (`pact/Pact/Core/Literal.hs:46-54`).

Integer-op gas (`pact/Pact/Core/Gas/TableGasModel.hs:139-322`). Let `bits(x) = floor(log2 |x|) + 1` (`bits(0) = 0`). The binary costs pick ONE operand: the larger by signed value (`lop > rop`), not by magnitude, so `(* -10^300 2)` is charged for `2`. All arithmetic on `SatWord` saturates at 0 and 2^64-1.

- `intAdditionCost`: `n = bits(chosen)`; 30 if `n <= 664`, else `n*n quot 6400` (`:155-167`).
- `intMultCost`, `intDivCost`: `n <= 664` gives `3n quot 20 + 26`, else `n*n quot 6400` (`:171-197`).
- `intPowCost base p`: `L = bits(p)`, `n0 = bits(base)`, `T = 2L - 2` (saturating, so 0 for `L <= 1`), `avg = n0 * ceiling(2 ** ((L-1)/2))`, cost `T * ceiling(avg ** 2)` (`:283-322`). `(^ 2 10)`: 216; `(^ 10 100)`: 12288.
- `intShiftCost i n`: `n > 0` gives `intPowCost 2 n + (3 * max(bits(i), n)) quot 20 + 26`; `n <= 0` gives 0 (`:245-249`). `(shift 1 64)`: 3107; `(shift 1 1000)`: 38264.
- `transExpCost p`: as `intPowCost` with `n0 = bits(3) = 2` and exponent 2.5 instead of 2 (`:199-238`). `p = 2`: 64; `25`: 1456; `100`: 12288.
- `cost_ln p`: `n = bits(p)`, `n * ceiling((ln n)^2) * ceiling(ln (ln n))`; 0 for `n <= 2` (`:457-461`). `TransLogBase b x = cost_ln b + cost_ln x`.
- `TransSqrt p`: `p > 0` gives `n * ceiling(ln n) * ceiling(ln (ln n))` with `n = bits(p)`, else 0 (`:450-455`).

For decimal operands the cost functions receive mantissas (`decimalMantissa`), not values: `(- 7.0 2)` is charged as `PrimOpSub 70 2`.

### `+`

- Index: 0 (`CoreAdd`).
- Overloads:
  - `(+ x:integer y:integer) -> integer`
  - `(+ x:decimal y:decimal) -> decimal`, `(+ x:integer y:decimal) -> decimal`, `(+ x:decimal y:integer) -> decimal`
  - `(+ x:string y:string) -> string`
  - `(+ x:[a] y:[b]) -> list` (no homogeneity check)
  - `(+ x:object y:object) -> object`
- Semantics: numeric addition (decimal scale rules above), string concatenation, list concatenation, or object union. Object union is left-biased: on a duplicate key the left value wins (`M.union`), so `(+ {"a":1} {"a":2,"b":3})` is `{"a":1,"b":3}`.
- Errors: `Type error: failed to call native function + with argument(s) of type(s): T1, T2` for any other pair (unrecoverable).
- Gas: flat 100. Then by overload (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:139-166`): integers `intAdditionCost i j`; decimals `intAdditionCost` on the two mantissas; strings `100 * (length x + length y)` in code points; lists `100 * (length x + length y)`; objects `100 * (size x + size y)`, sizes before the union (so `{"a"}+{"a","b"}` charges 300).
- Special-casing: none.

### `-`

- Index: 1 (`CoreSub`). One-argument applications are rewritten to `negate` (index 4) by the desugarer.
- Overloads:
  - `(- x:integer y:integer) -> integer`
  - `(- x:decimal y:decimal) -> decimal`, mixed integer/decimal -> decimal
  - `(- x:integer) -> integer`, `(- x:decimal) -> decimal` (see `negate`)
- Semantics: exact subtraction; decimal scale rules above.
- Errors: `Type error: failed to call native function - with argument(s) of type(s): T1, T2` (unrecoverable).
- Gas: flat 100, then `intAdditionCost` on the integers or mantissas (`CoreBuiltin.hs:168-186`).
- Special-casing: `(- e)` in head position desugars to `(negate e)` (`pact/Pact/Core/IR/Desugar.hs:153`). Only syntactic: `-` passed as a value is the arity-2 `CoreSub`, so `(map (-) ...)` style uses never negate.

### `*`

- Index: 2 (`CoreMultiply`).
- Overloads: `(* x:integer y:integer) -> integer`; `(* x:decimal y:decimal) -> decimal`; mixed integer/decimal -> decimal.
- Semantics: exact integer product; decimal product rounded half-even to 255 places and normalised.
- Errors: `Type error: failed to call native function * with argument(s) of type(s): T1, T2` (unrecoverable).
- Gas: flat 100, then `intMultCost` on the integers or mantissas (`CoreBuiltin.hs:188-205`). `(* 1.5 2)`: `PrimOpMul 15 2`, 26.
- Special-casing: none.

### `/`

- Index: 3 (`CoreDivide`).
- Overloads: `(/ x:integer y:integer) -> integer`; `(/ x:decimal y:decimal) -> decimal`; mixed integer/decimal -> decimal.
- Semantics: integer division is Haskell `div`, rounding toward negative infinity: `(/ -7 2)` and `(/ 7 -2)` are `-4`. Decimal division is the exact quotient rounded half-even to 255 places, normalised: `(/ 10 4.0)` is `2.5`, `(/ 2.0 1)` is `2.0` at scale 0.
- Errors: integer divisor 0: `Arithmetic exception: div by zero`; decimal (or mixed) divisor equal to zero (any scale): `Arithmetic exception: div by zero, decimal`. Both unrecoverable. Type error `Type error: failed to call native function / with argument(s) of type(s): T1, T2`.
- Gas: flat 100. The zero check runs BEFORE the dynamic charge, so a division by zero costs only the flat 100. Then `intDivCost` on the integers or mantissas (`CoreBuiltin.hs:260-279`). `(/ 7.0 2)`: `PrimOpDiv 70 2`, 27.
- Special-casing: none.

### `negate`

- Index: 4 (`CoreNegate`).
- Overloads: `(negate x:integer) -> integer`; `(negate x:decimal) -> decimal`.
- Semantics: arithmetic negation; a decimal keeps its scale.
- Errors: `Type error: failed to call native function negate with argument(s) of type(s): T` (unrecoverable).
- Gas: flat 100, no dynamic charge (`CoreBuiltin.hs:282-288`).
- Special-casing: target of `(- x)` (see `-`).

### `abs`

- Index: 5 (`CoreAbs`).
- Overloads: `(abs x:integer) -> integer`; `(abs x:decimal) -> decimal`.
- Semantics: absolute value; a decimal keeps its scale (`(abs -1.50)` is `1.50`).
- Errors: `Type error: failed to call native function abs with argument(s) of type(s): T` (unrecoverable).
- Gas: flat 100, no dynamic charge (`CoreBuiltin.hs:348-354`).
- Special-casing: none.

### `^`

- Index: 6 (`CorePow`).
- Overloads: `(^ x:integer y:integer) -> integer`; `(^ x:decimal y:decimal) -> decimal`; mixed integer/decimal -> decimal.
- Semantics: integer case is exact `x ^ y` with `(^ 0 0) = 1`. Any decimal operand uses MPFR `mpfr_pow` at 53 bits (see above), even for integral exponents: `(^ 2.0 10)` is `1024.0`, `(^ 2 0.5)` is `1.4142135623730951454746218587388284504413604736328125`, `(^ 10.0 400.0)` is the binary64 approximation of 10^400 written out in full. A negative base with a non-integral exponent gives NaN, hence an error.
- Errors (all unrecoverable):
  - `Arithmetic exception: negative exponent in integer power` (integer case, `y < 0`).
  - `Floating point error: zero to a negative power is undefined` (decimal case, base `== 0` and exponent `< 0`).
  - `Floating point error: Floating operation resulted in Infinity or NaN` (`CoreBuiltin.hs:491-494`).
  - `Type error: failed to call native function ^ with argument(s) of type(s): T1, T2`.
- Gas: flat 100. Integer case: `intPowCost x y` is charged BEFORE the negative-exponent check, so `(^ 2 -1)` costs 100 + `intPowCost 2 -1` (0) and then fails. Decimal case: the zero-to-negative check runs first, then `intPowCost (ceiling x) (ceiling y)` (`CoreBuiltin.hs:207-228`): `(^ 2.5 0.5)` is charged as `PrimOpPow 3 1`, i.e. 0.
- Special-casing: none.

### `mod`

- Index: 38 (`CoreMod`).
- Overloads: `(mod x:integer y:integer) -> integer`.
- Semantics: Haskell `mod`: the result takes the sign of the divisor. `(mod -7 2)` is `1`, `(mod 7 -2)` is `-1`, `(mod -7 -2)` is `-1`.
- Errors: `Type error: failed to call native function mod with argument(s) of type(s): T1, T2`. A zero divisor is not checked: Haskell raises `divide by zero` as an exception (`CoreBuiltin.hs:297`, `binaryIntFn` at `:100-106`). The REPL prints a bare `divide by zero` with no position; on chain it is caught by `evalWithinTx'` and reported as `Unknown exception: divide by zero` with an empty stack and default info (`pact/Pact/Core/Evaluate.hs:368-370`). Not catchable by `try`.
- Gas: flat 100, no dynamic charge.
- Special-casing: none.

### `round`, `ceiling`, `floor`

- Index: `round` 19 (`CoreRound`), `ceiling` 20 (`CoreCeiling`), `floor` 21 (`CoreFloor`). Two-argument applications are rewritten to `round-prec` 22 (`CoreRoundPrec`), `ceiling-prec` 23 (`CoreCeilingPrec`), `floor-prec` 24 (`CoreFloorPrec`) (`Desugar.hs:162-167`).
- Overloads:
  - `(round x:decimal) -> integer`, same for `ceiling`, `floor`
  - `(round x:decimal prec:integer) -> decimal`, same for `ceiling`, `floor`
- Semantics: `round` is Haskell `round`, half-even (banker's): `(round 2.5)` is `2`, `(round 3.5)` is `4`, `(round -2.5)` is `-2`, `(round 1.245 2)` is `1.24`, `(round 1.255 2)` is `1.26`. `floor` rounds toward negative infinity, `ceiling` toward positive infinity (`(floor -1.5)` is `-2`, `(ceiling -1.5)` is `-1`). With a precision the result is a decimal with scale exactly `prec`, not normalised: `(round 2.00 5)` shows as `"2.00000"`, `(round 0.0 2)` is `Decimal 2 0`. The precision is converted with `fromIntegral` to `Word8`, so it wraps modulo 256 and `max 0` is a no-op: `(round 1.5 -1)` rounds to 255 places, `(round 1.5 300)` to 44 places (`CoreBuiltin.hs:123-131`). Integer arguments are rejected: rounding is decimal-only.
- Errors: `Type error: failed to call native function round with argument(s) of type(s): integer` (and `round-prec`, `ceiling`, `ceiling-prec`, `floor`, `floor-prec` with their argument types), unrecoverable. The internal names appear in the message: `(round 3 1)` reports `round-prec`.
- Gas: flat 100, no dynamic charge for any of the six.
- Special-casing: arity overload resolution in the desugarer, only for direct head-position applications. `round` passed as a value is always the one-argument form.

### `exp`

- Index: 25 (`CoreExp`).
- Overloads: `(exp x:integer) -> decimal`; `(exp x:decimal) -> decimal`.
- Semantics: e^x via MPFR (53 bits, see above). `(exp 0)` is `1.0`, `(exp -5)` is `0.00673794699908546700084510661099557182751595973968505859375`.
- Errors: `Floating point error: Floating operation resulted in Infinity or NaN` on overflow; `Type error: failed to call native function exp with argument(s) of type(s): T`. Unrecoverable.
- Gas: flat 2000, then `transExpCost` of the integer, or of the decimal's mantissa (`(exp 2.5)` is charged as `TransExp 25`, 1456) (`CoreBuiltin.hs:356-367`). The charge precedes the computation, so huge exponents fail on gas: `(exp 10000000000)` costs about 9.76e14 milligas.
- Special-casing: none.

### `ln`

- Index: 26 (`CoreLn`).
- Overloads: `(ln x:integer) -> decimal`; `(ln x:decimal) -> decimal`.
- Semantics: natural logarithm via MPFR. `(ln 1)` is `0.0`, `(ln 100)` is `4.6051701859880918021872275858186185359954833984375`.
- Errors: `Arithmetic exception: Natural logarithm must be greater then 0` for `x <= 0` (sic, "then"); `Type error: failed to call native function ln with argument(s) of type(s): T`. Unrecoverable.
- Gas: flat 1000, then `cost_ln` of the integer or of `ceiling x` for a decimal. The charge happens BEFORE the `x <= 0` check (`CoreBuiltin.hs:369-384`).
- Special-casing: none.

### `sqrt`

- Index: 27 (`CoreSqrt`).
- Overloads: `(sqrt x:integer) -> decimal`; `(sqrt x:decimal) -> decimal`.
- Semantics: square root via MPFR. `(sqrt 4)` is `2.0`, `(sqrt 0)` is `0.0`, `(sqrt 2)` is `1.4142135623730951454746218587388284504413604736328125`.
- Errors: `Arithmetic exception: Square root must be non-negative` for `x < 0`; `Type error: failed to call native function sqrt with argument(s) of type(s): T`. Unrecoverable.
- Gas: flat 1000. The negativity check runs BEFORE the dynamic charge. Then `TransSqrt` of the integer, or of the decimal's mantissa (`(sqrt 1.0)` is `TransSqrt 10`, 8) (`CoreBuiltin.hs:386-398`).
- Special-casing: none.

### `log`

- Index: 28 (`CoreLogBase`).
- Overloads: `(log base:integer x:integer) -> integer`; `(log base:decimal x:decimal) -> decimal`; mixed integer/decimal -> decimal.
- Semantics: `ln x / ln base`, each logarithm rounded to 53 bits by MPFR before the division (`MPFR.hs:182-188`). The integer overload applies Haskell `round` (half-even) to that result: `(log 2 9)` is `3`, `(log 10 1000)` is `3`, while `(log 10 1000.0)` is `2.999999999999999555910790149937383830547332763671875`. Base 0 is accepted: `ln 0` is -infinity, so the quotient is -0 and the result is `0` (`(log 0 8)` is `0`, `(log 0.0 8.0)` is `0.0`).
- Errors (checked in this order, all unrecoverable, `CoreBuiltin.hs:253-257`):
  - `Arithmetic exception: Base 1 not supported`
  - `Arithmetic exception: Negative log base`
  - `Arithmetic exception: Non-positive log argument`
  - `Floating point error: Floating operation resulted in Infinity or NaN`
  - `Type error: failed to call native function log with argument(s) of type(s): T1, T2`
- Gas: flat 1000. The argument checks run BEFORE the dynamic charge. Then `TransLogBase base x` for integers, or `TransLogBase (ceiling base) (ceiling x)` for decimals (`CoreBuiltin.hs:230-251`). `(log 2 1024)`: 66.
- Special-casing: none.

### `dec`

- Index: 124 (`CoreDec`).
- Overloads: `(dec x:integer) -> decimal`.
- Semantics: the integer at scale 0 (`Decimal 0 x`); `(dec 3)` is `3.0`.
- Errors: `Type error: failed to call native function dec with argument(s) of type(s): decimal` for a decimal argument (or any non-integer), unrecoverable.
- Gas: flat 100 (`CoreBuiltin.hs:841`, `TableGasModel.hs:721`).
- Special-casing: none.

### `&`, `|`, `xor`

- Index: `&` 14 (`CoreBitwiseAnd`), `|` 15 (`CoreBitwiseOr`), `xor` 16 (`CoreBitwiseXor`).
- Overloads: `(& x:integer y:integer) -> integer`, same for `|` and `xor`.
- Semantics: bitwise operations on unbounded two's-complement integers (Haskell `.&.`, `.|.`, `xor`): `(& -1 255)` is `255`, `(& 6 3)` is `2`, `(| 6 3)` is `7`, `(xor 6 3)` is `5`.
- Errors: `Type error: failed to call native function & with argument(s) of type(s): T1, T2` (and `|`, `xor`), unrecoverable.
- Gas: flat 250 each, no dynamic charge (`TableGasModel.hs:516-518`).
- Special-casing: none.

### `~`

- Index: 17 (`CoreBitwiseFlip`).
- Overloads: `(~ x:integer) -> integer`.
- Semantics: bitwise complement, `-x - 1`: `(~ 0)` is `-1`, `(~ 5)` is `-6`.
- Errors: `Type error: failed to call native function ~ with argument(s) of type(s): T`, unrecoverable.
- Gas: flat 250, no dynamic charge.
- Special-casing: none.

### `shift`

- Index: 18 (`CoreBitShift`).
- Overloads: `(shift x:integer n:integer) -> integer`.
- Semantics: `x * 2^n` for `n > 0`; for `n < 0` an arithmetic right shift (floor): `(shift 8 -2)` is `2`, `(shift -1 -1)` is `-1`, `(shift 5 -1000)` is `0`. The count is narrowed with `fromIntegral` to a 64-bit `Int`, so it wraps modulo 2^64 (`CoreBuiltin.hs:341-346`); `(shift 1 18446744073709551616)` would compute `(shift 1 0)`, but gas is computed on the unwrapped count and saturates first. A wrapped count of -2^63 negates to itself: an `x` in the `Int` range comes back unchanged (`(shift 5 -9223372036854775808)` is `5`), while a larger `x` is shifted right by 2^63 (`0` or `-1`).
- Errors: `Type error: failed to call native function shift with argument(s) of type(s): T1, T2`, unrecoverable. Large positive counts fail with the gas-limit error.
- Gas: flat 100, then `intShiftCost x n` before the shift (0 for `n <= 0`). The cost is exponential-looking in `bits(n)`: `(shift 1 1000)` is 38264.
- Special-casing: none.

## Comparison

All six are natives with flat cost 100 (`TableGasModel.hs:507-513`); the dynamic cost is the comparison itself. Two helpers in `pact/Pact/Core/IR/Eval/Runtime/Utils.hs` do the work.

`litCmpGassed` (`Utils.hs:456-470`) orders two literals of the same kind and charges:

- integers: `max(integerBits l, integerBits r) + 100`, where `integerBits` is 64 for any value that fits a machine `Int` (|x| < 2^63) and `bits(x)` otherwise (`TableGasModel.hs:142-146, 367`). `(< 1 2)`: 164.
- decimals: `intDivCost(mantissa l, mantissa r) + max(integerBits of the mantissas) + 100` (`TableGasModel.hs:370-374`). `(< 1.5 2.25)`: 191.
- strings: `length(first operand) + 100`, in code points; the second operand's length is ignored (`TableGasModel.hs:365`).
- bools and unit: free.
- any other pair (including integer with decimal): no ordering.

Strings compare by code point (`T.compare`): `(< "\xFF61" "\x1F600")` is `true`. Bools order `false < true`; unit equals unit.

`valEqGassed` (`Utils.hs:473-516`) decides structural equality and never fails on mismatched kinds; it returns false instead:

- literals: equal iff `litCmpGassed` says `EQ`, so integer vs decimal is false (`(= 1 1.0)` is `false`) and decimals compare by value across scales (`(= 1.0 1.00)` is `true`).
- lists: false without gas if lengths differ; else `100 * length` then element-wise, stopping at the first difference.
- objects: false without gas if sizes differ; else `100 * size`, then false if the key sets differ, else values compared in key order, stopping at the first difference.
- guards: keysets and keyset references by Haskell equality (free); user guards with the same function and argument count, and capability guards with the same name, pact id and argument count, charge `100 * argument count` then compare arguments; module and defpact guards by equality; different guard kinds are unequal.
- module references: equal iff the module names are equal; the implemented-interface sets are ignored (`pact/Pact/Core/ModRefs.hs:34-35`).
- capability tokens: same name and argument count, then `100 * argument count` and element-wise.
- times: free.
- tables: always false, even a table with itself (no case for `PTable`).

### `=`

- Index: 8 (`CoreEq`).
- Overloads: `(= x:<a> y:<b>) -> bool` for any two Pact values.
- Semantics: `valEqGassed x y`. Mismatched kinds give `false`, not an error.
- Errors: `Type error: failed to call native function = with argument(s) of type(s): closure, closure` when either argument is a closure (function value), unrecoverable.
- Gas: flat 100, then the `valEqGassed` charges above (`CoreBuiltin.hs:290-295`).
- Special-casing: none.

### `!=`

- Index: 9 (`CoreNeq`).
- Overloads: `(!= x:<a> y:<b>) -> bool`.
- Semantics: `not (= x y)`, same charges.
- Errors: as `=`, with `!=` in the message.
- Gas: flat 100 plus `valEqGassed` (`CoreBuiltin.hs:300-305`).
- Special-casing: none.

### `>`, `>=`, `<`, `<=`

- Index: `>` 10 (`CoreGT`), `>=` 11 (`CoreGEQ`), `<` 12 (`CoreLT`), `<=` 13 (`CoreLEQ`).
- Overloads: `(< x:integer y:integer) -> bool`, and likewise for `decimal`, `string`, `bool`, `unit` and `time` pairs of the same type.
- Semantics: ordering by `litCmpGassed` for literals and by `compare` on times (`defCmp`, `CoreBuiltin.hs:319-327`). No integer/decimal promotion: `(< 1 2.0)` is a type error.
- Errors: `Type error: failed to call native function < with argument(s) of type(s): integer, decimal` (and every other mixed or non-orderable pair: lists, objects, guards, tables, closures), unrecoverable.
- Gas: flat 100, then the `litCmpGassed` charge; time comparison is free.
- Special-casing: none.

## Logic and control flow

Only `not` and `cond` are natives. `and`, `or`, `if`, `enforce`, `enforce-one`, `try`, `error`, `pure`, `do`, `suspend` (and `with-capability`, `create-user-guard`, `map`, documented elsewhere) are special forms recognised by the desugarer (`pact/Pact/Core/IR/Desugar.hs:254-315`); they have no `CoreBuiltin` index and are not serialised as builtins. `constantly` is a desugarer rewrite to a lambda.

A special form is recognised only when its bare name is the head of an application, and recognition happens before name resolution (`Desugar.hs:337, 480-481`), so a local binding or user definition cannot shadow it there. The bare name in value position is an ordinary unbound name: `(fold and true [true false])` fails with `Cannot find module:  and`. With `FlagDisablePact53` set, `error` and `pure` are not special forms (`Desugar.hs:308-315`).

The desugarer's arity errors render as `Desugar syntax failure: <msg>` (`pact/Pact/Core/Errors.hs:409-410`).

Read-only evaluation. Some forms evaluate a subterm against a wrapped database (`pact/Pact/Core/IR/Eval/CEK/Utils.hs:62-102`):

- `readOnlyEnv`: reads (user tables and system domains) are allowed; writes (`insert`, `write`, `update`, keyset and namespace definitions, defpact state), `keys` (hence `keys`, `select`, `fold-db`), `create-table`, and transaction control are refused.
- `sysOnlyEnv`: as read-only, and user-table reads are refused too. Wrapping an env that is already sys-only keeps it sys-only.

A refused operation raises `Error during database operation: Operation disallowed in read-only or sys-only mode` (`pact/Pact/Core/Persistence/Utils.hs:42-45`), which is unrecoverable, so `try` does not catch it.

Recoverable errors (`UserRecoverableError`, `Errors.hs:1001-1019`) are the only ones `try` and `enforce-one` intercept: `enforce`, `enforce-one` and `error` failures; one-shot capability reuse; `require-capability: not granted`; a missing row on `read`/`with-read`; keyset predicate failure; capability-pact-guard pact-id mismatch; `read-*` lookup failures; verifier failure; capability guard not acquired. Arithmetic, type, database-mode, gas and all other execution errors propagate past them. When a recoverable error is intercepted, the capability state, call stack and recursion-check state are restored to what they were on entry (`evalStateToErrorState`, `pact/Pact/Core/IR/Eval/Runtime/Utils.hs:380-386`); gas already spent and events already emitted are not rolled back.

### `not`

- Index: 7 (`CoreNot`).
- Overloads: `(not x:bool) -> bool`.
- Semantics: boolean negation.
- Errors: `Type error: failed to call native function not with argument(s) of type(s): T`, unrecoverable.
- Gas: flat 100 (`CoreBuiltin.hs:508-511`).
- Special-casing: none.

### `and`, `or`

- Index: none (special forms).
- Overloads: `(and x:bool y:bool) -> bool`, `(or x:bool y:bool) -> bool`.
- Semantics: short-circuit. `x` is evaluated and must be a bool; `and` returns `false` without evaluating `y` when `x` is false, `or` returns `true` without evaluating `y` when `x` is true; otherwise `y` is evaluated, must be a bool, and is the result (`pact/Pact/Core/IR/Eval/CEK/Evaluator.hs:1054-1066, 1332-1335`). `(and false 1)` is `false`; `(and true 1)` fails.
- Errors: `expected bool value, got <value>` when an evaluated operand is not a bool (unrecoverable); `Expected Pact Value, got closure or table reference` when it is a closure.
- Gas: none of its own; only the operands' costs.
- Special-casing: exactly two arguments desugar to `BuiltinForm CAnd`/`COr` (`Desugar.hs:360-367`). Any other argument count desugars to an application of the synthesized lambda `(lambda (#condArg1:bool #condArg2:bool) (and #condArg1 #condArg2))` (`conditionalLam2Arg`, `Desugar.hs:317-323`), so `(and true)` is a partial closure (75 milligas `GAApplyLam Nothing 1`), `(and)` is the 2-ary closure, and `(and a b c)` fails with `Attempted to apply a closure to too many arguments`. Through the lambda, both arguments are evaluated eagerly and arguments supplied through a partial application are checked against the `bool` annotation (`Runtime typecheck failure, argument is integer , but expected type bool`). `map` eta-expands an applied first argument (`(map (and x) l)` becomes `(lambda (:ijHO1) (and x :ijHO1))`), which turns it back into the short-circuit special form.

### `if`

- Index: none (special form).
- Overloads: `(if cond:bool then:<a> else:<a>) -> <a>`.
- Semantics: evaluates `cond`, then only the selected branch, whose value (any value, including a closure) is the result.
- Errors: `expected bool value, got <value>` for a non-bool condition (unrecoverable); `Desugar syntax failure: if must take three arguments` for any other argument count (`Desugar.hs:368-371`).
- Gas: none of its own.
- Special-casing: always desugars to `BuiltinForm CIf`; there is no first-class `if`.

### `enforce`

- Index: none (special form).
- Overloads: `(enforce cond:bool msg:string) -> bool`.
- Semantics: evaluates `cond` in a read-only environment (sys-only when `FlagDisablePact53` is set) (`Evaluator.hs:231-235`). If true, returns `true` without evaluating `msg`. If false, evaluates `msg` and raises it as a recoverable error.
- Errors: `<msg>` verbatim (recoverable); `expected bool value, got <value>` for a non-bool condition; `expected string value, got: <value>` when the failure message is not a string (both unrecoverable); the read-only database error for writes, `keys`, etc. inside `cond`.
- Gas: none of its own.
- Special-casing: exactly two arguments give `BuiltinForm CEnforce`; any other count gives the `conditionalLam2Arg` lambda (`Desugar.hs:372-375`), so `(enforce true)` is a partial closure and `(enforce false "x" "y")` fails with `Attempted to apply a closure to too many arguments`. Note the lambda's second parameter is annotated `bool`, so a partially applied `enforce` supplied its message later is type-checked against `bool`.
- CEK vs Direct: CEK evaluates `msg` in the same read-only environment as `cond` (the `CondC` frame carries `env'`); the REPL's Direct evaluator evaluates `msg` in the unrestricted environment (`pact-repl/Pact/Core/IR/Eval/Direct/Evaluator.hs:286-294`). Only observable if the message expression writes to the database.

### `enforce-one`

- Index: none (special form).
- Overloads: `(enforce-one msg:string conds:[bool]) -> bool`.
- Semantics: evaluates the conditions in order. The first that yields `true` ends evaluation with `true`. A `false`, or a recoverable error (state restored as described above), moves to the next. An unrecoverable error propagates immediately. When every condition failed, `msg` is evaluated and raised as a recoverable error. `(enforce-one "m" [false true (/ 1 0)])` is `true`.
- Errors: `<msg>` (recoverable); `expected bool value, got <value>` for a non-bool condition result (unrecoverable, not swallowed); `native execution failure, enforce-one failed with message: enforce-one: expected a list of conditions` when the second argument is not a list literal written in place (a variable holding a list is rejected), raised at evaluation time (`Evaluator.hs:285-287`); `Desugar syntax failure: enforce-one must take two arguments`.
- Gas: CEK charges `_gcUnconsWork` (100) once before the first condition and nothing per subsequent condition (`Evaluator.hs:266-278, 958-969`).
- Special-casing: always `BuiltinForm CEnforceOne`; no first-class form.
- CEK vs Direct:
  - Environment: CEK evaluates conditions (and `msg`) in `readOnlyEnv`. Direct evaluates them in the unrestricted environment (`Direct/Evaluator.hs:318-328`), so in the REPL a condition may write to the database and the write sticks; on chain it fails with the read-only database error.
  - Empty list: CEK does not evaluate `msg` and raises a recoverable error whose message is `internal CEnforceOne error` (`Evaluator.hs:268-270`). Direct evaluates `msg` and raises it, so the REPL shows `msg`.
  - Gas: Direct charges 100 after each condition that completes (true, false or recoverable error), so `(enforce-one "m" [false false true])` costs 300 in the REPL and 100 on chain.

### `try`

- Index: none (special form).
- Overloads: `(try default:<a> expr:<a>) -> <a>`.
- Semantics: charges, then evaluates `expr` in a read-only environment. If that raises a recoverable error, the capability/stack/recursion state is restored and `default` is evaluated in the original (unrestricted) environment and returned. `default` is lazy: it is never evaluated when `expr` succeeds (`(try (/ 1 0) 2)` is `2`). Unrecoverable errors in `expr` propagate (`(try 1 (/ 1 0))` fails), including the read-only refusal of a write inside `expr`.
- Errors: those of `default` and the unrecoverable errors of `expr`; `Desugar syntax failure: try must take two arguments`.
- Gas: `_gcUnconsWork` (100) before evaluating `expr` (`chargeTryNodeWork`, `Evaluator.hs:260-265`, `pact/Pact/Core/IR/Eval/Runtime/Utils.hs:233-234`).
- Special-casing: always `BuiltinForm CTry`.

### `error`

- Index: none (special form; absent when `FlagDisablePact53` is set).
- Overloads: `(error msg:string) -> <a>`.
- Semantics: evaluates `msg` and raises it as a recoverable error, so `try` and `enforce-one` can intercept it.
- Errors: `<msg>` (recoverable); `expected string value, got: <value>` (unrecoverable); `Desugar syntax failure: error must take only 1 argument`.
- Gas: none of its own.
- Special-casing: `BuiltinForm CError` (`Desugar.hs:414-417`, `Evaluator.hs:282-284`, `:1276-1280`).

### `pure`

- Index: none (special form; absent when `FlagDisablePact53` is set).
- Overloads: `(pure expr:<a>) -> <a>`.
- Semantics: evaluates `expr` in a read-only environment and returns its value.
- Errors: those of `expr`, plus the read-only database error; `Desugar syntax failure: pure must take only 1 argument`.
- Gas: none of its own.
- Special-casing: `BuiltinForm CPure` (`Desugar.hs:418-421`, `Evaluator.hs:279-281`).

### `do`

- Index: none (special form).
- Overloads: `(do e1 ... en) -> <type of en>`.
- Semantics: evaluates the expressions left to right and returns the last. Every non-final result must not be a partially applied function (`enforceSaturatedApp`, `CEK/Utils.hs:123-133`).
- Errors: `Desugar syntax failure: do form must have at least 1 expression`; `Incorrect number of arguments (1) for native function + supplied; expected (2)` style for an unsaturated intermediate (`(do (+ 1) 2)`), unrecoverable.
- Gas: none of its own.
- Special-casing: desugars to nested `Sequence` nodes (`Desugar.hs:376-378`). Function, lambda, `let` and `with-capability` bodies use the same sequencing.

### `cond`

- Index: 125 (`CoreCond`), the only control form with a builtin index.
- Overloads: `(cond (c1 e1) ... (cn en) default) -> <a>`.
- Semantics: the desugarer folds the clauses from the right into nested `if`s, `(if c1 e1 (if c2 e2 ... default))`, wraps that in a nullary lambda, and applies `cond` to it; `cond` calls the lambda (`Desugar.hs:401-413`, `CoreBuiltin.hs:1658-1661`). The last argument is the default and may be any expression; `(cond x)` returns `x`. Each other argument must be an application with exactly one argument; its operator is the condition, so `((= 1 2) "a")` and `(true "a")` are clauses.
- Errors: `Desugar syntax failure: cond: expected list of conditions with a default case` (no arguments); `Desugar syntax failure: cond: expected application of conditions` (a non-default argument that is not a one-argument application); `expected bool value, got <value>` from a condition.
- Gas: flat 100 for `cond`; the nullary lambda application is free; then the conditions' own costs.
- Special-casing: as above. `cond` used as a value is the native: it takes one nullary closure and calls it.

### `suspend`

- Index: none (special form; deliberately omitted from `specialFormToText`, `Desugar.hs:296-297`).
- Overloads: `(suspend e) -> closure`.
- Semantics: returns a nullary closure over `e` without evaluating it. At the REPL top level the closure is not a value: `Program encountered an unhandled raised error: Evaluation did not reduce to a value`.
- Errors: `Desugar syntax failure: suspend must take only 1 argument`.
- Gas: none of its own.
- Special-casing: desugars to a `Nullary` term (`Desugar.hs:385-388`).

`constantly` is a desugarer rewrite rather than a form; see Misc.

## Strings

Pact strings are `Data.Text`: every length, index, take, drop and reverse counts Unicode code points, not bytes or UTF-16 units (`(length "λ")` is 1, `(reverse "λx")` is `"xλ"`). Byte counts appear only where text is UTF-8 encoded first (`hash`, `base64-encode`). The rendering used by `show`, by `format` for non-string arguments, and by the REPL for nested values is `pactValueToText` (`pact/Pact/Core/PactValue.hs:138`):

- string: wrapped in `"` with no escaping (`(show "a\"b")` is `"a"b"` inside the result string).
- integer: decimal digits, `-` for negatives.
- decimal: `Data.Decimal`'s `show`, which keeps the stored scale (`1.50` stays `1.50`); a decimal with scale 0 gets `.0` appended (`1.0`, `3600.0`).
- bool: `true` / `false`; unit: `()`.
- time: `"` + `%Y-%m-%dT%H:%M:%SZ` + `"` (`simpleISO8601`, `pact/Pact/Core/PactValue.hs:118`); sub-second precision is dropped.
- list: `[` elements joined by `, ` `]`, e.g. `[1, "a", 2.0]`.
- object: `{` then `"key": value` pairs in key order joined by `,` with no space, then `}`, e.g. `{"a": "x","b": 1}`.
- keyset: `KeySet {keys: [k1, k2],pred: keys-all}` (keys unquoted, sorted).
- keyset ref: `'ns.name`.
- user guard: `UserGuard {fun: m.g,args: [1]}`.
- capability guard: `CapabilityGuard {name: m.C,args: [1],pactId: }` (the pactId is empty when absent).
- module guard: `ModuleGuard {module: m,name: n}`; pact guard: `PactGuard {pactId: id,name: n}`.
- modref: the module name, e.g. `m`; table: `module_table`, e.g. `m_t`.
- cap token: `CapToken(m.C 1)` (args space-separated, none means `CapToken(m.C)`).

### `concat`

- Index: 32 (`CoreConcat`).
- Overloads:
  - `(concat strs:[string]) -> string`
- Semantics: concatenates the strings in order. `(concat [])` is `""` and charges no dynamic gas (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:603`).
- Errors: a non-string element fails with `Type error: failed to call native function concat with argument(s) of type(s): integer` naming only the first offending element's type (`asString`, `pact/Pact/Core/IR/Eval/Runtime/Utils.hs:396`) (unrecoverable). A non-list argument: `Type error: failed to call native function concat with argument(s) of type(s): string` (unrecoverable).
- Gas: flat 100. For a non-empty list, after all elements are checked as strings: `TextListConcat`: `100 * totalChars + 40 * nElems` (`pact/Pact/Core/Gas/TableGasModel.hs:340`). `(concat ["ab" "c"])` charges 100 + 380.
- Special-casing: none.

### `format`

- Index: 47 (`CoreFormat`).
- Overloads:
  - `(format template:string args:list) -> string`
- Semantics: splits the template on the literal `{}` (`T.splitOn`, `pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:1338`) and interleaves the first `parts - 1` arguments. String arguments are inserted raw (no quotes); every other value is rendered with `pactValueToText` (strings nested inside lists or objects are quoted). Extra arguments are ignored and not rendered. There is no escape for `{}`: `(format "{{}}" [1])` is `"{1}"`. A template without `{}` is returned unchanged whatever the list holds.
- Errors: fewer arguments than placeholders: `native execution failure, format failed with message: not enough arguments for template` (unrecoverable). Wrong argument types: `Type error: failed to call native function format with argument(s) of type(s): integer, list` (unrecoverable).
- Gas: flat 100. If the template has no `{}`: `StrOpParse len(template)` = `5 * len + 1`. Otherwise, for each used non-string argument in order, `renderPactValue` charges `TextConcat (sizeOf arg)` = `100 * sizeOf` (`pact/Pact/Core/IR/Eval/Runtime/Utils.hs:604`); then `TextConcat (sum of part lengths + sum of rendered arg lengths)` = `100 * total`. The "not enough arguments" check precedes all dynamic charges. `(format "{} {}" ["a" 12])` charges 100 + 1200 (sizeOf 12 = 12 bytes) + 400.
- Special-casing: none.

### `str-to-list`

- Index: 64 (`CoreStrToList`).
- Overloads:
  - `(str-to-list s:string) -> [string]`
- Semantics: one single-code-point string per character; `""` gives `[]` (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:614`).
- Errors: `Type error: failed to call native function str-to-list with argument(s) of type(s): integer` (unrecoverable).
- Gas: flat 250, then `StrOpExplode len` = `100 * len + 1` (`pact/Pact/Core/Gas/TableGasModel.hs:416`).
- Special-casing: none.

### `int-to-str`

- Index: 42 (`CoreIntToStr`).
- Overloads:
  - `(int-to-str base:integer n:integer) -> string`
- Semantics: base 2 to 16 renders with `showIntAtBase` and lowercase digits (`(int-to-str 16 255)` is `"ff"`). Base 64 renders the big-endian minimal byte string of `n` as unpadded base64url (`integerToBS`, `pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:1407`): `0` gives `"AA"`, `65537` gives `"AQAB"`.
- Errors (all unrecoverable), checked in this order (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:1270`):
  - `n < 0`, any base: `native execution failure, int-to-str failed with message: int-to-str error: cannot show negative integer`. This precedes the base check, so the base-64 message `only positive values allowed for base64URL conversion` is unreachable.
  - base outside 2..16 and not 64: `native execution failure, int-to-str failed with message: invalid base for base64URL conversion` (the wording mentions base64 for every bad base).
  - `Type error: failed to call native function int-to-str with argument(s) of type(s): string, integer`.
- Gas: flat 100, then `TextConcat L` = `100 * L` before rendering. Bases 2..16: `L = 1 + integerLogBase base n`; for `n = 0` the log is -1, so `L = 0` and nothing is charged. Base 64: `L = ((1 + integerLogBase 256 n) * 4) div 3`.
- Special-casing: none.

### `str-to-int`

- Index: 43 (`CoreStrToInt`); `str-to-int-base` 44 (`CoreStrToIntBase`), selected when applied syntactically to two arguments (`pact/Pact/Core/IR/Desugar.hs:170`).
- Overloads:
  - `(str-to-int s:string) -> integer` (base 10)
  - `(str-to-int base:integer s:string) -> integer`
- Semantics: bases 2..16 fold the characters left to right with `Char.digitToInt`, so hex digits are case-insensitive and leading zeros are accepted. No sign, whitespace or non-ASCII digit is accepted. Base 64 decodes the string as base64url (padding accepted, non-canonical trailing bits rejected) and reads the bytes as a big-endian unsigned integer; `""` decodes to `0` (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:1300`).
- Errors (all unrecoverable; texts from `baseStrToInt`, `pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:1382`):
  - base outside 2..16 and not 64: `native execution failure, str-to-int-base failed with message: Base value must be >= 2 and <= 16, or 64` (raised before any gas beyond the flat cost; the native name is the internal overload name).
  - length over 512 code points: `Decoding error: Invalid input, only up to 512 length supported`.
  - empty string, base 2..16: `Decoding error: empty text: ` (trailing space).
  - any character that is not an ASCII hex digit (`-`, `+`, space, `g`, `١`): `Decoding error: invalid digit: supported digits are 0-9, A-F`.
  - a hex digit not below the base: `Decoding error: character 'a' is out of range for base 10: 1a` (character, base, then the whole input).
  - base 64 decode failure: `Decoding error: invalid b64 encoding`.
  - `Type error: failed to call native function str-to-int with argument(s) of type(s): integer` (or `str-to-int-base` for the two-argument form).
- Gas: flat 100, then `StrOpParse len` = `5 * len + 1` before the 512-length check, then the parse.
- Special-casing: arity overload resolved in the desugarer.

### `is-charset`

- Index: 117 (`CoreIsCharset`).
- Overloads:
  - `(is-charset charset:integer s:string) -> bool`
- Semantics: charset `0` checks every code point is ASCII (`< 0x80`), `1` checks Latin-1 (`< 0x100`); `""` is `true`. The desugarer replaces the bare names `CHARSET_ASCII` with the integer literal `0` and `CHARSET_LATIN1` with `1` (`pact/Pact/Core/IR/Desugar.hs:437`), so they are not variables and `CHARSET_ASCII` evaluates to `0` anywhere.
- Errors: any other charset: `native execution failure, is-charset failed with message: Unsupported character set` (unrecoverable, raised after the dynamic charge). `Type error: failed to call native function is-charset with argument(s) of type(s): string, string` (unrecoverable).
- Gas: flat 500, then `StrOpParse len` = `5 * len + 1` (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:704`).
- Special-casing: `CHARSET_ASCII` and `CHARSET_LATIN1` constants as above.

### `base64-encode`

- Index: 62 (`CoreB64Encode`).
- Overloads:
  - `(base64-encode s:string) -> string`
- Semantics: UTF-8 encodes the string, then encodes with the URL alphabet (`-` and `_`) without padding (`toB64UrlUnpaddedText`, `crypto/Pact/Core/Crypto/Base64.hs:33`). `""` gives `""`.
- Errors: `Type error: failed to call native function base64-encode with argument(s) of type(s): integer` (unrecoverable).
- Gas: flat 250, then `StrOpParse len` = `5 * len + 1` over code points.
- Special-casing: none.

### `base64-decode`

- Index: 63 (`CoreB64Decode`).
- Overloads:
  - `(base64-decode s:string) -> string`
- Semantics: decodes base64url with `decodeBase64Untyped`, which accepts both padded (`aGVsbG8=`) and unpadded input, rejects the standard alphabet's `+` and `/`, and rejects non-canonical trailing bits; the bytes must then be valid UTF-8 (`crypto/Pact/Core/Crypto/Base64.hs:23`).
- Errors: every failure, including valid base64 whose bytes are not UTF-8 (`"_w"`, the byte 0xFF), is `Decoding error: invalid b64 encoding` (unrecoverable). `Type error: failed to call native function base64-decode with argument(s) of type(s): integer` (unrecoverable).
- Gas: flat 250, then `StrOpParse len` = `5 * len + 1`, before decoding.
- Special-casing: none.

### `show`

- Index: 50 (`CoreShow`).
- Overloads:
  - `(show v:<any pact value>) -> string`
- Semantics: renders with `pactValueToText` as listed at the top of this section; strings come back quoted, unescaped.
- Errors: a closure argument: `Type error: failed to call native function show with argument(s) of type(s): closure` (unrecoverable).
- Gas: flat 100, then `TextConcat (sizeOf v)` = `100 * sizeOf v` (`renderPactValue`, `pact/Pact/Core/IR/Eval/Runtime/Utils.hs:604`). This is size-based, not output-length-based: `(show 1)` charges 1200 (sizeOf 12), `(show "ab")` 1000.
- Special-casing: none.

## Lists

Higher-order natives (`map`, `filter`, `fold`, `zip`) charge `_gcUnconsWork` (100) immediately before each application of the function, one per element processed (`pact/Pact/Core/IR/Eval/Runtime/Utils.hs:236`), and the applied function charges its own cost: a lambda or defun charges `GAApplyLam` = `25 * nargs + 50` (`pact/Pact/Core/Gas/TableGasModel.hs:349`), a native or partially applied native charges its flat cost when saturated. Elements are processed left to right, so side effects (`print`, db writes, gas) happen in list order. A function result that is not a pact value fails with `Expected Pact Value, got closure or table reference` (unrecoverable).

### `length`

- Index: 29 (`CoreLength`).
- Overloads:
  - `(length s:string) -> integer` (code points)
  - `(length l:list) -> integer`
  - `(length o:object) -> integer` (number of fields)
- Semantics: as above (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:583`).
- Errors: `Type error: failed to call native function length with argument(s) of type(s): integer` (unrecoverable).
- Gas: flat 100. Strings only: `StrOpLength len` = `len quot 100 + 1`. Lists and objects: nothing dynamic.
- Special-casing: none.

### `take`

- Index: 30 (`CoreTake`).
- Overloads:
  - `(take n:integer s:string) -> string`
  - `(take n:integer l:list) -> list`
  - `(take keys:[string] o:object) -> object`
- Semantics: `n >= 0` takes the first `min n len` items. `n < 0` takes the last `min |n| len` items (it drops `max (len + n) 0` from the front). Counts larger than the length clamp, so `(take -5 "abc")` is `"abc"` and `(take 99999999999999999999999 [1])` is `[1]`. With a key list, keeps only the listed fields that exist; absent keys are ignored (`M.restrictKeys`, `pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:528`).
- Errors: a non-string key: `Type error: failed to call native function take with argument(s) of type(s): integer` (only the bad key's type). `(take 2 {"a": 1})`: `Type error: failed to call native function take with argument(s) of type(s): integer, object`. Both unrecoverable.
- Gas: flat 100, then:
  - string, `n >= 0`: `TextConcat (min n len)` = `100 * min n len`.
  - string, `n < 0`: `TextConcat |n|` = `100 * |n|`, the requested count, not the clamped one: `(take -5 "abc")` charges 500.
  - list: the same with `ListConcat` (`100 *` count).
  - object: `ObjConcat (length keys)` = `100 * length keys`, charged after all keys are checked as strings.
  - Quirk: the negative count is converted with `fromIntegral (negate n) :: Int`, which wraps modulo 2^64; the gas formula then saturates negative products to 0. `(take -18446744073709551616 [1])` charges 0 dynamic gas and `(take -18446744073709551615 [1])` charges 0 (length wraps to -1). Large but representable counts are charged in full (`(take -100000000 [1])` charges 10^10 mg).
- Special-casing: none.

### `drop`

- Index: 31 (`CoreDrop`).
- Overloads:
  - `(drop n:integer s:string) -> string`
  - `(drop n:integer l:list) -> list`
  - `(drop keys:[string] o:object) -> object`
- Semantics: `n >= 0` drops the first `min n len` items; `n < 0` drops the last `min |n| len` (keeps `max (len + n) 0` from the front). With a key list, removes the listed fields (`M.withoutKeys`, `pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:558`).
- Errors: as `take`, with `drop` in the message.
- Gas: flat 100 only. No dynamic charge in any overload.
- Special-casing: none.

### `reverse`

- Index: 33 (`CoreReverse`).
- Overloads:
  - `(reverse l:list) -> list`
  - `(reverse s:string) -> string` (code points)
- Semantics: reverses (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:593`). Objects are not accepted.
- Errors: `Type error: failed to call native function reverse with argument(s) of type(s): object` (unrecoverable).
- Gas: flat 100, then `100 * length` (`ListConcat` or `TextConcat`).
- Special-casing: none.

### `contains`

- Index: 34 (`CoreContains`).
- Overloads:
  - `(contains key:string o:object) -> bool` (field present)
  - `(contains needle:string hay:string) -> bool` (substring; `""` is in every string)
  - `(contains v:<any> l:list) -> bool` (element equal to `v`)
- Semantics: dispatch is in that order, so a string first argument with an object or string second argument never does list search (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:410`). List search uses `valEqGassed` (`pact/Pact/Core/IR/Eval/Runtime/Utils.hs:473`), left to right, stopping at the first match: `1` and `1.0` are not equal (different literal kinds), objects and lists compare structurally.
- Errors: `(contains 1 "a")`: `Type error: failed to call native function contains with argument(s) of type(s): integer, string` (unrecoverable).
- Gas: flat 100, then:
  - object: `FieldSearch size` = `size + 100`.
  - string: `SubstringSearch` = `len needle + len hay + 100`.
  - list: one comparison charge per element compared until the first match, e.g. integers `IntComparison` = `max bits + 100` where a small integer counts as 64 bits (164 each).
- Special-casing: none.

### `sort`

- Index: 35 (`CoreSort`); `sort-object` 36 (`CoreSortObject`), selected when applied syntactically to two arguments (`pact/Pact/Core/IR/Desugar.hs:159`).
- Overloads:
  - `(sort l:list) -> list`
  - `(sort fields:[string] objs:[object]) -> [object]`
- Semantics, one argument (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:425`): sorts with `Data.Vector.Algorithms.Intro.sortBy` and comparator `sortPv` (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:440`): two literals compare by the derived `Literal` order, two times by instant, any literal sorts before any time, and every other pair (lists, objects, guards, mixed) compares `EQ`. The derived `Literal` order is constructor first (`string < integer < decimal < unit < bool`, `pact/Pact/Core/Literal.hs:34`), then value, so `(sort [0.5 1 0.1])` is `[1 0.1 0.5]` and `(sort [1 "a"])` is `["a" 1]`. Strings compare by code point (`"B" < "a"`). The sort is not stable: with 30 objects on two equal keys the original order within a key is scrambled (observed); small inputs happen to keep order. A list mixing incomparable values is left in an order that depends on the algorithm, not sorted (`(sort [[3] 2 [1] 1])` is `[[3] 1 2 [1]]`).
- Semantics, two arguments (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:463`): if either list is empty, returns `objs` unchanged without checking anything (`(sort [] [1])` is `[1]`). Otherwise every element of `objs` must be an object and every field a string; objects are compared field by field in list order, the first non-`EQ` field deciding. A field compares only if both objects have it and both values are literals (same `Literal` order); a missing field or a non-literal value, including a time, compares `EQ`. So sorting objects on a time field is a no-op, and a missing field makes the comparator non-transitive (`(sort ["a"] [{"a":2} {"b":1} {"a":1}])` returns its input unchanged).
- Errors (unrecoverable): `(sort 1)`: `Type error: failed to call native function sort with argument(s) of type(s): integer`. A non-object element or non-string field: `Type error: failed to call native function sort-object with argument(s) of type(s): integer`, naming the internal overload and only the offending value's type.
- Gas: one argument: flat 100; empty list returns with no dynamic charge; otherwise `sizeOf` every element (no charge unless the size limit is hit), then `SortComparisons maxSize n` = `(maxSize * n * n) div 1000` (`pact/Pact/Core/Gas/TableGasModel.hs:382`). Three small integers charge 0. Comparisons themselves are not charged. Two arguments: flat 100 and nothing else.
- Special-casing: arity overload resolved in the desugarer.

### `distinct`

- Index: 46 (`CoreDistinct`).
- Overloads:
  - `(distinct l:list) -> list`
- Semantics: removes later duplicates, keeping the first occurrence and the original order (`nubByM` with `valEqGassed`, `pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:1321`). `1` and `1.0` are distinct.
- Errors: `Type error: failed to call native function distinct with argument(s) of type(s): integer` (unrecoverable).
- Gas: flat 100, then one `valEqGassed` comparison charge per comparison: each kept element is compared with every remaining element after earlier filtering, so `n(n-1)/2` comparisons when all are distinct. `(distinct [1 2 1])` charges two `IntComparison`s (164 each).
- Special-casing: none.

### `make-list`

- Index: 61 (`CoreMakeList`).
- Overloads:
  - `(make-list n:integer v:<any>) -> list`
- Semantics: `n` copies of `v`; `n <= 0` gives `[]` (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:680`). The count is converted with `fromIntegral :: Int`, so above 2^63 it wraps (`(make-list 18446744073709551617 1)` is `[1]` under the REPL's default free gas model; under the table model with a limit the gas charge saturates and fails first).
- Errors: `Type error: failed to call native function make-list with argument(s) of type(s): decimal, integer` (unrecoverable).
- Gas: flat 100, then `GMakeList n (sizeOf v)` = `n * sizeOf v`, negative products saturating to 0 (`(make-list 3 "a")` charges 27).
- Special-casing: none.

### `enumerate`

- Index: 48 (`CoreEnumerate`); `enumerate-step` 49 (`CoreEnumerateStepN`), selected when applied syntactically to three arguments (`pact/Pact/Core/IR/Desugar.hs:155`).
- Overloads:
  - `(enumerate from:integer to:integer) -> [integer]` (step 1, or -1 when `from > to`)
  - `(enumerate from:integer to:integer step:integer) -> [integer]`
- Semantics (`createEnumerateList`, `pact/Pact/Core/IR/Eval/Runtime/Utils.hs:649`), first matching rule wins:
  - `from == to`: `[from]` whatever the step (`(enumerate 5 5 0)` and `(enumerate 5 5 -3)` are `[5]`).
  - `step == 0`: `[]`.
  - otherwise `1 + |from - to| div |step|` elements from `from` by `step`, inclusive where it lands: `(enumerate 0 10 3)` is `[0 3 6 9]`, `(enumerate 10 0 -4)` is `[10 6 2]`.
- Errors (unrecoverable): `from < to` with a negative step: `Enumeration error: enumerate: increment diverges below from interval bounds.`; `from > to` with a positive step: `Enumeration error: enumerate: increment diverges above from interval bounds.`. `Type error: failed to call native function enumerate with argument(s) of type(s): decimal, integer` (or `enumerate-step`).
- Gas: flat 100, then `GMakeList len size` = `len * size` after the divergence checks: for `from == to`, `len = 1` and `size = sizeOf from`; otherwise `size = sizeOf (max |from| |to|)` (an integer is at least 8 bytes). `step == 0` charges nothing dynamic.
- Special-casing: arity overload resolved in the desugarer.

### `at`

- Index: 60 (`CoreAt`).
- Overloads:
  - `(at i:integer l:list) -> <element>`
  - `(at key:string o:object) -> <value>`
- Semantics: zero-based list index; negative indices are not counted from the end, they fail (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:688`). The index is converted with `fromIntegral :: Int`, so it wraps modulo 2^64: `(at 18446744073709551616 [7])` is `7`.
- Errors (both unrecoverable; the source comment says "not recoverable in prod"):
  - list: `Array index out of bounds. Length (2), Index (-1)` (the wrapped index is reported).
  - object: `Key "b" not found in object: {"a": 1}` (the object rendered with `pactValueToText`).
  - `Type error: failed to call native function at with argument(s) of type(s): integer, object` (also for a decimal index).
- Gas: flat 100. Lists: nothing dynamic. Objects: `ObjOpLookup key size` = `bits(size) * len key` (`pact/Pact/Core/Gas/TableGasModel.hs:429`), before the lookup.
- Special-casing: the desugarer emits `at` for every binding pair (see `bind`).

### `map`

- Index: 39 (`CoreMap`).
- Overloads:
  - `(map f:(a -> b) l:[a]) -> [b]`
- Semantics: applies `f` to each element left to right; `[]` gives `[]` without calling `f` (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:634`, continuation `pact/Pact/Core/IR/Eval/CEK/Evaluator.hs:1126`).
- Errors: `Type error: failed to call native function map with argument(s) of type(s): integer, list` (unrecoverable); non-pact-value results as in the section intro.
- Gas: flat 100, then per element `100` (uncons) followed by the application cost of `f`.
- Special-casing: `map` is a desugarer special form (`SFMap`, `pact/Pact/Core/IR/Desugar.hs:281`, `400`). When its first argument is an application `(g a ...)`, it is eta-expanded to `(lambda (:ijHO1) (g a ... :ijHO1))` (`desugar1ArgHOF`, `pact/Pact/Core/IR/Desugar.hs:353`) so that arity overloads resolve on the full argument count: `(map (sort ["k"]) xss)` calls `sort-object`. Consequence for gas: `(map (+ 1) xs)` pays `GAApplyLam` (75) per element on top of `+`. Only `map` gets this; `filter`, `fold` and `zip` do not.

### `filter`

- Index: 40 (`CoreFilter`).
- Overloads:
  - `(filter p:(a -> bool) l:[a]) -> [a]`
- Semantics: keeps elements for which `p` returns `true`, in order (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:644`, continuation `pact/Pact/Core/IR/Eval/CEK/Evaluator.hs:1071`).
- Errors: a non-bool result: `expected bool value, got 1` (unrecoverable); a closure result: `Expected Pact Value, got closure or table reference`. `Type error: failed to call native function filter with argument(s) of type(s): ...` (unrecoverable).
- Gas: flat 100, then per element 100 plus the cost of applying `p`.
- Special-casing: none (no eta-expansion).

### `fold`

- Index: 45 (`CoreFold`).
- Overloads:
  - `(fold f:(acc x -> acc) init:<any> l:list) -> <any>`
- Semantics: left fold, `f` called as `(f acc x)`; `[]` returns `init` unchanged (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:654`, continuation `pact/Pact/Core/IR/Eval/CEK/Evaluator.hs:1134`).
- Errors: `Type error: failed to call native function fold with argument(s) of type(s): ...` (unrecoverable); closure results as in the section intro.
- Gas: flat 100, then per element 100 plus the cost of applying `f`.
- Special-casing: none.

### `zip`

- Index: 41 (`CoreZip`).
- Overloads:
  - `(zip f:(a b -> c) l:[a] r:[b]) -> [c]`
- Semantics: `(f x y)` pairwise, left to right; stops at the shorter list, so `(zip + [] [1])` is `[]` (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:623`, continuation `pact/Pact/Core/IR/Eval/CEK/Evaluator.hs:1141`).
- Errors: `Type error: failed to call native function zip with argument(s) of type(s): ...` (unrecoverable).
- Gas: flat 100, then per pair 100 plus the cost of applying `f`.
- Special-casing: none.

## Objects

Object operations that live under other entries: `at` (field lookup), `take` and `drop` with a key list (restrict / remove keys), `length` (field count), `contains` with a string key (field presence), and `+` on two objects (left-biased union, see Arithmetic). Objects are ordered maps keyed by field name, so every rendering and iteration is in key order.

### `remove`

- Index: 37 (`CoreRemove`).
- Overloads:
  - `(remove key:string o:object) -> object`
- Semantics: deletes the field if present; an absent key returns the object unchanged (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:446`).
- Errors: `Type error: failed to call native function remove with argument(s) of type(s): integer, object` (unrecoverable).
- Gas: flat 100, then `ObjOpRemove key size` = `size * len key * 10` (`pact/Pact/Core/Gas/TableGasModel.hs:432`).
- Special-casing: none.

### `bind`

- Index: 68 (`CoreBind`).
- Overloads:
  - `(bind o:object binding) -> <any>`, where `binding` is the binding form `{ "field" := var, ... } body...`
- Semantics: the native applies its second argument, a one-argument closure, to the object (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:990`). The binding form itself is desugared (`pact/Pact/Core/IR/Desugar.hs:456`) to `(lambda (#bindObject) (let ((var (at "field" #bindObject))) ... body))`, one `let` per pair, built with `foldr` over the pair list as the parser produced it. Pairs bind in reverse source order (`docs/architecture.md`): the last pair is looked up first and the first pair binds innermost, so `(bind {"a":1,"b":2} {"a":=x,"b":=x} x)` is `1`, and with two missing keys the error names the later one. Since Pact 5.3 the generated `at` carries the variable's source position, so a missing-key error points at the bound variable (`bindToLetPostFork`, `pact/Pact/Core/IR/Desugar.hs:469`); with `FlagDisablePact53` it carries the whole form's position. The same binding form is used by `with-read`, `with-default-read` and `resume`.
- Errors: missing field: `Key "c" not found in object: {"a": 1}` from the generated `at` (unrecoverable). A non-object first argument: `Type error: failed to call native function bind with argument(s) of type(s): integer, closure` (unrecoverable).
- Gas: flat 100, then `GAApplyLam` for the binding lambda (75), then per pair the flat cost of `at` (100) and its `ObjOpLookup`.
- Special-casing: binding form desugared as above; `constantly` is also a desugarer rewrite, see Misc.

## Types

### `typeof`

- Index: 123 (`CoreTypeOf`).
- Overloads:
  - `(typeof v:<any>) -> string`
- Semantics: renders the value's synthesised type (`synthesizePvType`, `pact/Pact/Core/PactValue.hs`; `renderType`, `pact/Pact/Core/Type.hs:238`); any closure, including natives, partial natives and lambdas, gives `"<<closure>>"` (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:833`). Exact results (verified):
  - `"integer"`, `"decimal"`, `"string"`, `"bool"`, `"unit"`, `"time"`.
  - list: `"list"` (never `[integer]`); object: `"object"` (never `object{s}`).
  - every guard kind, keysets included: `"guard"`.
  - table: `"table{m.s}"` (schema's qualified name).
  - modref: `"module{iface}"`, the implemented interfaces sorted and joined by `, `; `"module{}"` when none.
  - capability token: `"CAPTOKEN"`.
- Errors: none beyond arity.
- Gas: flat 100 only.
- Special-casing: none.

## Time

Times are `Pact.Time.UTCTime`, an `Int64` count of microseconds (`../pact-time/src/Pact/Time/Internal.hs:87`), with no time zone; all comparison is by instant. Formatting and parsing use pact-time's own implementation (`../pact-time/src/Pact/Time/Format/Internal.hs`; the `with-time` cabal flag that would switch to the `time` package defaults to off). `show` and the REPL print times as `%Y-%m-%dT%H:%M:%SZ`, dropping fractions.

Format specifiers for `format-time` (`formatTimeS`, `../pact-time/src/Pact/Time/Format/Internal.hs:416`): `%Y` year (negative and 5-digit years allowed), `%y` `%C` `%G` `%g` `%f`, `%m` `%B` `%b` `%h`, `%d` `%e` `%j` `%D` `%F`, `%H` `%I` `%k` `%l` `%M` `%S` `%p` (`AM`/`PM`) `%P` (`am`/`pm`) `%R` `%T` `%r` `%X` `%x` `%c`, `%v` (6-digit microseconds), `%Q` (`.` plus microseconds without trailing zeros, empty when zero), `%q` (microseconds followed by `000000`, i.e. 12 digits), `%s` (POSIX seconds), `%u` `%w` `%a` `%A` `%U` `%W` `%V`, `%z` (`+0000`), `%N` (`+00:00`), `%Z` (`UTC`), `%%`. The padding modifiers `%-` `%_` `%0` `%^` `%#` are accepted and ignored. An unknown specifier such as `%L` is copied through unchanged, and a trailing lone `%` is kept. Example: `%c` gives `Sat Jul 23 13:30:45 UTC 2016`.

Parsing (`timeParser`, `../pact-time/src/Pact/Time/Format/Internal.hs:760`) accepts the same letters (`%q`, `%v` and `%Q` read a fraction; `%z` `%N` `%Z` read `+hh:mm`, `+hhmm`, or for `%Z` a zone name such as `UTC` or `PST`, and the offset is applied). Fractions read at most 7 digits and round half-up to microseconds. Leading and trailing whitespace in the input are skipped and whitespace in the format matches any run of whitespace. Unparsed fields default to 1970-01-01 00:00:00. Out-of-range fields are not rejected: `2016-02-30` becomes `2016-02-29`, `T24:00:00` and `T23:59:60` become the next day's `00:00:00` (observed). An unknown specifier fails the parse.

### `time`

- Index: 102 (`CoreTime`).
- Overloads:
  - `(time s:string) -> time`
- Semantics: `parse-time` with the fixed format `%Y-%m-%dT%H:%M:%SZ` (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:1492`). A fractional second (`12:00:00.5Z`), a space instead of `T`, or an offset fails.
- Errors: `native execution failure, time failed with message: time default format parse failure` (unrecoverable). `Type error: failed to call native function time with argument(s) of type(s): integer` (unrecoverable).
- Gas: flat 500 only; no parse charge.
- Special-casing: none.

### `parse-time`

- Index: 100 (`CoreParseTime`).
- Overloads:
  - `(parse-time format:string s:string) -> time`
- Semantics: parses as described in the section intro (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:1474`).
- Errors: `native execution failure, parse-time failed with message: parse-time parse failure` (unrecoverable), raised after the dynamic charge. `Type error: ...` (unrecoverable).
- Gas: flat 500, then `StrOpParseTime fmtLen sLen` = `(fmtLen * fmtLen) div 4 + 10 * sLen + 1` (`pact/Pact/Core/Gas/TableGasModel.hs:419`).
- Special-casing: none.

### `format-time`

- Index: 101 (`CoreFormatTime`).
- Overloads:
  - `(format-time format:string t:time) -> string`
- Semantics: formats as described in the section intro (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:1484`).
- Errors: `Type error: failed to call native function format-time with argument(s) of type(s): string, string` (unrecoverable). Formatting itself never fails.
- Gas: flat 500, then `StrOpFormatTime fmtLen` = `20 * fmtLen + 1`.
- Special-casing: none.

### `add-time`

- Index: 103 (`CoreAddTime`).
- Overloads:
  - `(add-time t:time seconds:decimal) -> time`
  - `(add-time t:time seconds:integer) -> time`
- Semantics: adds `fromSeconds seconds`, which is `round (seconds * 1000000)` microseconds with banker's rounding (`../pact-time/src/Pact/Time/Internal.hs:136`): `0.0000015` adds 2 µs, `0.0000025` adds 2 µs, `-0.0000015` subtracts 2 µs (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:1501`). The microsecond count is `Int64` (uncertain: overflow on extreme values was not tested).
- Errors: `Type error: failed to call native function add-time with argument(s) of type(s): time, string` (unrecoverable).
- Gas: flat 250 only.
- Special-casing: none.

### `diff-time`

- Index: 104 (`CoreDiffTime`).
- Overloads:
  - `(diff-time a:time b:time) -> decimal`
- Semantics: `a - b` in seconds as a decimal, exact to the microsecond (`toSeconds`: microseconds `/ 1000000`, `../pact-time/src/Pact/Time/Internal.hs:127`); whole results print with `.0` (`3600.0`, `-3600.0`, `0.0`), fractions without trailing zeros (`0.123`).
- Errors: `Type error: ...` (unrecoverable).
- Gas: flat 250 only.
- Special-casing: none.

### `hours`, `minutes`, `days`

- Index: `hours` 105 (`CoreHours`), `minutes` 106 (`CoreMinutes`), `days` 107 (`CoreDays`).
- Overloads (each):
  - `(hours n:integer) -> decimal`, `(hours n:decimal) -> decimal`
- Semantics: seconds in `n` hours (`* 3600`), minutes (`* 60`) or days (`* 86400`), always returned as a decimal: `(hours 1)` is `3600.0`, `(minutes 0.5)` is `30.0`, `(days 1.25)` is `108000.0`; negatives allowed (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:1518`, `1530`, `1543`). Decimal multiplication keeps the argument's scale.
- Errors: `Type error: failed to call native function hours with argument(s) of type(s): string` (unrecoverable).
- Gas: flat 250, then `GIntegerOpCost PrimOpMul x k` with `x` the integer or the decimal's mantissa and `k` = 60, 3600 or 86400: `(3 * bits) quot 20 + 26` where `bits` is the bit length of the larger operand, or `bits^2 quot 6400` above 664 bits (`pact/Pact/Core/Gas/TableGasModel.hs:171`). `(hours 2)` charges 27, `(minutes 1.5)` 26 (mantissa 15).
- Special-casing: none.

## Hashing

### `hash`

- Index: 98 (`CoreHash`).
- Overloads:
  - `(hash s:string) -> string`
  - `(hash v:<any pact value>) -> string`
- Semantics: Blake2b-256, rendered as unpadded base64url (43 characters) (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:1447`; `hashToText`, `pact/Pact/Core/Hash.hs:80`). A string is hashed over its raw UTF-8 bytes: `(hash "")` is `"DldRwCblQ7Loqy6wYJnaodHl30d3j3eH-qtFzfEv46g"`, `(hash "hello")` is `"Mk3PAn3UowqTLEQfNlol6GsXPe-kuOWJSCU0cbgbcs8"`. Any other value is hashed over its stable JSON encoding (`encodeStable`, `pact/Pact/Core/StableEncoding.hs:64`): integers encode as `{"int":1}`, decimals as JSON numbers, objects with sorted keys and no spaces. Hence `(hash 1)` equals `(hash "{\"int\":1}")`, `(hash 1.0)` equals `(hash "1")`, `(hash true)` equals `(hash "true")`, `(hash [1 2])` equals `(hash "[{\"int\":1},{\"int\":2}]")`. Tables and cap tokens hash too.
- Errors: a closure: `Type error: failed to call native function hash with argument(s) of type(s): closure` (unrecoverable).
- Gas: flat 100, then `GHashBlake n` = `100 * n` (`pact/Pact/Core/Gas/TableGasModel.hs:469`), where `n` is the UTF-8 byte length for a string and `sizeOf v` otherwise: `(hash "hello")` charges 500, `(hash 1)` 1200, `(hash [1 2])` 3100.
- Special-casing: none.

## Keysets and guards

Error text convention for this part. Each error is given twice: the REPL text (the `Pretty`
instance, `pact/Pact/Core/Errors.hs:756` for `EvalError`, `:1022` for recoverable errors) and,
after "chain:", the text a Chainweb block output records (`pactErrorToOnChainError`,
`pact/Pact/Core/Errors.hs:1927`), which comes from the separate bounded renderers
`evalErrorToBoundedText` (`:1412`) and `userRecoverableErrorToBoundedText` (`:1668`), truncated
to 256 characters, with error type `TxFailure` for recoverable errors and `EvalError` otherwise.
The two texts differ for almost every constructor.

Shared rules:

- A keyset is a set of public-key strings (deduplicated, in ascending code-point order) plus a
  predicate: `keys-all`, `keys-any`, `keys-2`, or a custom predicate name
  (`pact/Pact/Core/Guards.hs:124`). REPL renders it `KeySet {keys: [aa, bb],pred: keys-all}`.
- Keyset enforcement (`isKeysetInSigs`, `pact/Pact/Core/IR/Eval/CEK/Evaluator.hs:1699`):
  `count` is the number of keys; `matched` is the number of transaction signers whose key is in
  the set and that survive signature-capability scoping. `keys-all` passes when
  `matched >= count` (an empty keyset passes with no signers), `keys-any` when `matched >= 1`,
  `keys-2` when `matched >= 2`. A custom predicate is applied to `count` and `matched` in that
  order: a qualified name must resolve to a defun (else `Invalid custom predicate for keyset
  expected defun`), a bare name is looked up among the natives (else `... expected native`),
  so `>=` means `count >= matched`. The result must be a bool (else `expected bool value, got
  1`; chain `Expected Boolean value, but got: integer`); `false` fails. A qualified predicate
  costs `GAApplyLam` (25 x 2 + 50 = 100 mg) plus its body.
- Failure is recoverable `KeysetPredicateFailure`. REPL: `Keyset failure (keys-all): [aa...,
  bb...]`; every key is cut to its first 8 characters and always suffixed `...`
  (`pact/Pact/Core/Errors.hs:1031`). Chain: `Keyset failure ( keys-all ):  aa, bb`; note the
  spaces from `thsep`, and each key is kept whole if at most 10 characters, else first 10 plus
  `...` (`pact/Pact/Core/Errors.hs:1682`).
- Signature scoping (`checkSigCaps`, `pact/Pact/Core/Environment/Utils.hs:126`): the granted set
  is the set of capabilities currently being evaluated (inside a defcap body) if non-empty, else
  every capability in every cap-stack slot including composed ones. A signer counts if its cap
  list is empty and no capability has been installed with `install-capability`, or if its cap
  list intersects the granted set.
- Key formats (`pact/Pact/Core/Guards.hs:157`): ed25519 is exactly 64 characters of
  `0-9a-f` (lowercase only); WebAuthn is `WEBAUTHN-` followed by lowercase hex of a CBOR COSE
  public key whose algorithm is -7 (ES256) or -8 (EdDSA) (`:163`-`:201`). Checked only by
  `read-keyset` and only under `FlagEnforceKeyFormats`, which Chainweb sets for every Pact 5
  transaction (`chainweb-node/src/Chainweb/Pact5/TransactionExec.hs:356`).
- Keyset names (`keysetNameParser`, `pact/Pact/Core/Guards.hs:95`, prefix parse, trailing input
  ignored): `ns.name` where both parts are identifiers (first char a letter or one of
  `%#+-_&$@<>=^?*!|/~`, then letters, digits or those symbols; `true`/`false` reserved,
  `pact/Pact/Core/RuntimeParsers.hs:17`) is namespaced; otherwise the whole non-empty string is
  a legacy name. So `"a.b.c"` is namespace `a`, name `b`; `"ns.x y"` is `ns.x`; `"1.b"` and
  `"true.k"` are legacy names. Empty fails with `Invalid keyset name format: ` (chain
  `Invalid keyset name format: ` plus the name cut to 20 characters plus `...`). REPL renders a
  keyset name with a leading quote: `'ns.k`.
- Keyset database reads are not charged by the reference or by Chainweb's backend, which
  charges only module loads (`chainweb-node/src/Chainweb/Pact5/Backend/ChainwebPactDb.hs:362`).
  A missing keyset is unrecoverable `Cannot find keyset in database: 'ns.k` (chain
  `Cannot find keyset in the database: ns.k`).

### `read-keyset`

- Index: 56 (`CoreReadKeyset`).
- Overloads:
  - `(read-keyset key:string) -> keyset`
- Semantics: looks up `key` in the transaction data (`readKeyset'`,
  `pact/Pact/Core/IR/Eval/Runtime/Utils.hs:562`). Accepted values: an already-parsed keyset
  guard; an object with `keys` (list of strings) and optional `pred` (string, default
  `keys-all`; one of the three built-ins or any string that parses as a bare or qualified name,
  so `"bogus"` and `"<"` are accepted and only fail at enforcement); or a bare list of strings
  (predicate `keys-all`). Anything else, including a missing key or a non-object message body,
  is a read failure. Under `FlagEnforceKeyFormats` every key must be ed25519 or WebAuthn
  (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:976`).
- Errors:
  - `read-keyset failure` (chain `read-keyset failed. Invalid format or missing key.`)
    (recoverable).
  - `Invalid keyset format: KeySet {keys: [aa],pred: keys-all}` (chain `Invalid keyset format.
    Check that keys have the right length and signature scheme.`) (unrecoverable).
  - `Type error: failed to call native function read-keyset with argument(s) of type(s):
    integer` (chain `Type error: failed to call native function read-keyset, with argument(s)
    of type(s): integer`).
- Gas: flat 200 (`pact/Pact/Core/Gas/TableGasModel.hs:582`). Then `ObjOpLookup key n`:
  `numberOfBits(n) x length(key)` mg, n = number of fields in the message body. If the value
  is an object: two more lookups, for `"keys"` and `"pred"` (each `numberOfBits(m) x 4`, m =
  that object's field count), then, only if `keys` and `pred` have the right shapes,
  `StrOpParse len(pred)`: `5 x len + 1`. A keyset or list value costs only the first lookup.
- Special-casing: none.

### `enforce-guard`

- Index: 57 (`CoreEnforceGuard`).
- Overloads:
  - `(enforce-guard g:guard) -> bool`
  - `(enforce-guard keyset-name:string) -> bool`
- Semantics: returns `true` or fails (`enforceGuard`,
  `pact/Pact/Core/IR/Eval/CEK/Evaluator.hs:1544`). By guard kind:
  - keyset: the keyset rule above.
  - keyset reference or string: parse the name (string form only), read the keyset, apply the
    keyset rule. The string form never treats its argument as a principal: `"k:..."` is a
    legacy keyset name.
  - user guard (`runUserGuard`, `:1596`): the named function must be a defun with exactly as
    many parameters as stored arguments, else `Attempted to apply a closure outside of native
    callsite` (chain `Failed to apply a partial closure outside of the native callsite.`).
    Arguments are typechecked against the parameters now, not at creation. The function runs in
    a read-only database environment (sys-only under `FlagDisablePact53`): reads work; writes,
    `keys` and table creation fail with `Error during database operation: Operation disallowed in
    read-only or sys-only mode` (chain `Error during database operation: Operation is not allowed
    in read-only or system-only mode.`). Its return value is discarded: a function returning
    `false` passes; only an error fails the guard.
  - capability guard (`enforceCapGuard`, `:1573`): if it carries a defpact id, the current
    defpact id must equal it; then the token (qualified name and arguments, no module hash) must
    be in any cap-stack slot or composed list. The guard does not acquire anything.
  - module guard: emits warning `Module guard enforce detected. Module guards are known to be
    unsafe, and will be removed in a future version of pact`. Passes if the module appears in any
    stack frame; otherwise acquires module admin through the module's governance (keyset
    enforcement or governance capability, `acquireModuleAdmin`, `:592`), which persists for the
    rest of the transaction, then passes.
  - defpact guard: the current defpact id must equal the guard's.
- Errors:
  - keyset failure as above (recoverable).
  - `Capability not acquired: CapabilityGuard {name: m.C,args: [1],pactId: }` (chain
    `Capability not acquired: m.C`) (recoverable).
  - `Capability pact guard failed: invalid pact id, expected <guard id> got <current id>`
    (chain `Pact guard failed because of an invalid pact id. Expected: <guard id>, but got:
    <current id>`, ids cut to 20 characters plus `...`) (recoverable); used for both pact guards
    and pact-scoped capability guards.
  - `Attempted to fetch defpact data, but currently not within defpact execution` (chain
    `Attempt to fetch defpact data failed because there's no defpact currently being executed.`)
    for a defpact guard or pact-scoped capability guard outside a defpact (unrecoverable).
  - `User guard closure m.C must be defun, gotdefcap` (no space; chain `User guard closure m.C
    must be in a defun declaration, but got: defcap`) (unrecoverable).
  - `Invalid keyset name format: ...`, `Cannot find keyset in database: '...` (unrecoverable).
  - Whatever a user guard function or custom predicate raises.
  - `Type error: failed to call native function enforce-guard with argument(s) of type(s):
    integer`.
- Gas: flat 2000 (`pact/Pact/Core/Gas/TableGasModel.hs:585`). String form: `StrOpParse
  len(name)` (`5 x len + 1`) before parsing. User guard: `GAApplyLam` 25 x nargs + 50 when it
  has parameters (none for a nullary defun), then the body. Custom predicate: 100 plus body.
- Special-casing: none.
- CEK vs Direct: for a module guard whose module is not on the stack, CEK continues through
  `acquireModuleAdmin` (`pact/Pact/Core/IR/Eval/CEK/Evaluator.hs:592`), Direct through
  `acquireModuleAdminCapability` (`pact-repl/Pact/Core/IR/Eval/Direct/Evaluator.hs:863`); same
  observable result.

### `enforce-keyset`

- Index: 58 (`CoreEnforceKeyset`).
- Overloads:
  - `(enforce-keyset g:guard) -> bool`
  - `(enforce-keyset keyset-name:string) -> bool`
- Semantics: identical to `enforce-guard`; the runtime maps it to the same function
  (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:2153`), so it accepts any guard kind, not only
  keysets.
- Errors: as `enforce-guard`, with `enforce-keyset` as the native name in type errors.
- Gas: flat 2000 (`pact/Pact/Core/Gas/TableGasModel.hs:586`), then as `enforce-guard`.
- Special-casing: none.

### `keyset-ref-guard`

- Index: 59 (`CoreKeysetRefGuard`).
- Overloads:
  - `(keyset-ref-guard keyset-name:string) -> guard`
- Semantics: parses the name, reads the keyset to check it exists, and returns a keyset
  reference guard (the keyset itself is looked up again at each enforcement)
  (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:819`). Not top-level only.
- Errors: `Invalid keyset name format: <name>`; `Cannot find keyset in database: '<name>`
  (both unrecoverable); type error.
- Gas: flat 2000 (`pact/Pact/Core/Gas/TableGasModel.hs:587`), then `StrOpParse len(name)`
  (`5 x len + 1`) before parsing.
- Special-casing: none.

### `define-keyset`

- Index: 81 (`CoreDefineKeySet`); `define-read-keyset` 82 (`CoreDefineKeysetData`), selected
  when `define-keyset` is applied to exactly one argument
  (`pact/Pact/Core/IR/Desugar.hs:174`).
- Overloads:
  - `(define-keyset name:string ks:keyset) -> string`
  - `(define-keyset name:string) -> string` (reads the keyset from transaction data under the
    key `name`, using the `read-keyset` rules)
- Semantics: top-level only (call stack must be empty). Parses `name`, then
  (`defineKeySet'`, `pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:1144`):
  - If a keyset with that name exists, enforce the existing keyset with the magic capability
    `pact.DEFINE_KEYSET <name as written>` pushed on the cap stack (pact 5.2+, so a signer
    scoped to that capability counts), then overwrite. Namespace rules do not apply on this
    path, even under `FlagRequireKeysetNs`.
  - If it is new and `FlagRequireKeysetNs` is unset, write it.
  - If it is new and `FlagRequireKeysetNs` is set (always on chain, Chainweb
    `TransactionExec.hs:357`): a namespace must be active (`namespace`), the name's namespace
    must equal it (a legacy name has none, so it fails), and the namespace's user guard is
    enforced with magic capability `pact.NAMESPACE <ns>` pushed, then written.
  Returns `"Keyset write success"`. The two-argument form accepts only a keyset guard. The
  one-argument form does not check key formats even under `FlagEnforceKeyFormats` (verified:
  `(define-keyset "bad")` stores `["aa"]` where `read-keyset` rejects it), because it calls
  `readKeyset'` directly (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:1180`).
- Errors:
  - `Top-level call used in module define-keyset` (chain `Top-level call used in module:
    define-keyset`) (unrecoverable); reported with the native name, so the one-argument form
    reports `define-read-keyset`.
  - `define-read-keyset failure` (chain `define-read-keyset failed. Invalid format or missing
    key.`) (recoverable), one-argument form only.
  - `Invalid keyset name format: <name>` (unrecoverable).
  - keyset failure of the existing keyset (recoverable).
  - `Cannot define keyset outside of a namespace` (chain adds a final `.`) (unrecoverable).
  - `Error defining keyset, namespace mismatch, expected ns` (chain `Defining keyset failed
    because of a namespace mismatch. Expected namespace: ns`) (unrecoverable).
  - `Program encountered an unhandled raised error: magic cap already acquired: DEFINE_KEYSET`
    (chain `Program encountered an unhandled error: ...`), if the same magic token is already on
    the cap stack (`pact/Pact/Core/IR/Eval/CEK/Evaluator.hs:826`).
  - Type error, e.g. `string, guard` for a non-keyset guard.
- Gas: flat 5000 (both forms, `pact/Pact/Core/Gas/TableGasModel.hs:635`, `:637`). Then, in
  order: `read-keyset` lookup charges (one-argument form); guard enforcement costs (custom
  predicate or namespace user guard); `GWrite sizeOf(keyset)`: 200 mg per byte, charged after
  enforcement and before the write (one 2-character key is 14 bytes: 2800 mg).
- Special-casing: arity overload resolved by the desugarer.
- CEK vs Direct: the magic capability is pushed and popped differently (CEK pops it before the
  write continuation, `Evaluator.hs:826`; Direct restores the saved slots after enforcement,
  `pact-repl/Pact/Core/IR/Eval/Direct/Evaluator.hs:1015`). Direct does not restore on error, so
  in an interactive REPL a failed redefinition leaves the token on the stack and the next
  attempt fails with `magic cap already acquired: DEFINE_KEYSET`; not reachable on chain.

### `describe-keyset`

- Index: 78 (`CoreDescribeKeyset`).
- Overloads:
  - `(describe-keyset name:string) -> keyset`
- Semantics: top-level only (checked before parsing); parses the name and returns the stored
  keyset (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:1602`).
- Errors: `Top-level call used in module describe-keyset`; `Cannot find keyset in database:
  '<name>`; `Invalid keyset name format: <name>` (all unrecoverable); type error.
- Gas: flat 100000 (`_gcMetadataTxPenalty`, `pact/Pact/Core/Gas/TableGasModel.hs:630`); nothing
  else.
- Special-casing: none.

### `create-capability-guard`

- Index: 73 (`CoreCreateCapabilityGuard`).
- Overloads:
  - `(create-capability-guard cap:<capability token>) -> guard`
- Semantics: wraps the token's qualified name (module hash dropped) and arguments in a
  capability guard with no defpact id (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:1230`). Does
  not evaluate or acquire the capability; no module restriction. REPL renders
  `CapabilityGuard {name: m.C,args: [1],pactId: }`.
- Errors: type error for a non-token argument.
- Gas: flat 100 (`pact/Pact/Core/Gas/TableGasModel.hs:617`); building the token costs
  `GAApplyLam` at the defcap application.
- Special-casing: none.

### `create-capability-pact-guard`

- Index: 74 (`CoreCreateCapabilityPactGuard`).
- Overloads:
  - `(create-capability-pact-guard cap:<capability token>) -> guard`
- Semantics: as `create-capability-guard` but records the current defpact id; enforcement also
  requires running inside that defpact (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:1238`).
- Errors: `Attempted to fetch defpact data, but currently not within defpact execution`
  (unrecoverable); type error.
- Gas: flat 100 (`pact/Pact/Core/Gas/TableGasModel.hs:619`).
- Special-casing: none.

### `create-module-guard`

- Index: 75 (`CoreCreateModuleGuard`).
- Overloads:
  - `(create-module-guard name:string) -> guard`
- Semantics: deprecated. Emits a warning, then returns a module guard for the module of the top
  stack frame with `name` as an arbitrary label (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:1247`).
  REPL renders `ModuleGuard {module: m,name: g}`. Enforcement: see `enforce-guard`.
- Errors: `native execution failure, create-module-guard failed with message:
  create-module-guard: must call within module` (chain `Native execution failed for
  create-module-guard with the message: create-module-guard: must call within module`)
  (unrecoverable), after the warning; type error.
- Gas: flat 200 (`pact/Pact/Core/Gas/TableGasModel.hs:622`).
- Special-casing: none.
- CEK vs Direct: warning text. CEK: `Warning: Using deprecated native create-module-guard: Module
  guards have been deprecate and will be removed in a future release, please switch to capability
  guards` (`deprecate`, `pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:1251`); Direct (REPL) says
  `deprecated` (`pact-repl/Pact/Core/IR/Eval/Direct/CoreBuiltin.hs:1246`).

### `create-pact-guard`

- Index: 76 (`CoreCreateDefPactGuard`).
- Overloads:
  - `(create-pact-guard name:string) -> guard`
- Semantics: deprecated. Emits `Warning: Using deprecated native create-pact-guard: Pact guards
  have been deprecated and will be removed in a future release, please switch to capability
  guards`, then returns a defpact guard for the current defpact id
  (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:1260`). REPL renders `PactGuard {pactId: <id>,name:
  n}`. The warning is emitted even when the call then fails.
- Errors: `Attempted to fetch defpact data, but currently not within defpact execution`
  (unrecoverable); type error.
- Gas: flat 200 (`pact/Pact/Core/Gas/TableGasModel.hs:624`).
- Special-casing: none.

### `create-user-guard`

- Index: none; special form `CCreateUserGuard` (`BuiltinForm`).
- Overloads:
  - `(create-user-guard (f arg...)) -> guard`
- Semantics: the single argument must be syntactically an application
  (`pact/Pact/Core/IR/Desugar.hs:397`). At run time the head must resolve to a top-level module
  name (`pact/Pact/Core/IR/Eval/CEK/Evaluator.hs:246`); the arguments are evaluated left to
  right, each must be a Pact value, and `f` is not called. `f` must be a defun. Arity and
  argument types are not checked here; they are checked at enforcement. REPL renders `UserGuard
  {fun: m.ug,args: [1]}`.
- Errors:
  - `Desugar syntax failure: create-user-guard must take one argument, which must be an
    application` (chain same text, `desugarErrorToBoundedText`).
  - `native execution failure, create-user-guard failed with message: create-user-guard:
    expected function application of a top-level function` (lambda or local variable head)
    (unrecoverable), raised before any argument is evaluated.
  - `User guard closure m.C must be defun, gotdefcap` (chain `User guard closure m.C must be in a
    defun declaration, but got: defcap`) (unrecoverable).
- Gas: no flat charge (not a native call); only the argument expressions.
- Special-casing: special form, desugared at `pact/Pact/Core/IR/Desugar.hs:397`, evaluated via
  `CreateUserGuardC` frames (`pact/Pact/Core/IR/Eval/CEK/Evaluator.hs:1103`).

### `create-principal`

- Index: 109 (`CoreCreatePrincipal`).
- Overloads:
  - `(create-principal g:guard) -> string`
- Semantics: renders the guard as a principal (`createPrincipalForGuard`,
  `pact/Pact/Core/IR/Eval/Runtime/Utils.hs:615`; `mkPrincipalIdent`,
  `pact/Pact/Core/Principal.hs:50`). Hashes are Blake2b-256 rendered base64url unpadded (43
  characters).
  - Keyset with exactly one key, predicate `keys-all`, key in ed25519 format: `k:<key>`.
  - Any other keyset (several keys, another predicate, a non-ed25519 key, or no keys):
    `w:<hash>:<pred>`, hash over the UTF-8 keys concatenated with no separator in ascending
    order; `<pred>` is `keys-all`, `keys-any`, `keys-2` or the custom name as written.
  - Keyset reference: `r:<name>` (`ns.name` or legacy name).
  - Module guard: `m:<module>:<name>` (module rendered with namespace, `ns.mod`).
  - Defpact guard: `p:<defpact id>:<name>`.
  - User guard: `u:<ns.mod.fn>:<hash>`, hash over the concatenated stable JSON encodings of the
    arguments (an integer 1 encodes as `{"int":1}`, so `u:` for `(f 1)` uses `(hash 1)`).
  - Capability guard: `c:<hash>`, hash over UTF-8 of the qualified name (`m.C`), then each
    argument's stable JSON encoding, then the defpact id text if present; verified `(m.C 1)`
    gives `c:` + `(hash "m.C{\"int\":1}")`.
- Errors: type error for a non-guard.
- Gas: flat 100 (`pact/Pact/Core/Gas/TableGasModel.hs:699`), then by kind: `k:`, `r:`, `m:`,
  `p:` add 1000. `w:` adds 1000 for hashing, then, for a qualified custom predicate,
  `TextConcat`: 100 x (len(fn) + len(module) + len(namespace)); bare-name predicates add
  nothing. `u:` and `c:` add `GHash sizeOf(guard)` (100 mg per byte) then 1000 for hashing.
- Special-casing: none.

### `is-principal`

- Index: 110 (`CoreIsPrincipal`).
- Overloads:
  - `(is-principal s:string) -> bool`
- Semantics: true if the whole string parses as a principal (`principalParser`,
  `pact/Pact/Core/Principal.hs:70`): `k:` then exactly 64 hex digits of either case; `w:` 43
  base64url chars `:` name; `r:` keyset name; `u:` name `:` 43 chars; `m:` module name `:`
  name; `p:` 43 chars `:` name; `c:` 43 chars. Names are 1 to 3 dot-separated identifiers.
  The `r:` arm uses the keyset-name parser, whose legacy branch accepts any non-empty rest, so
  `r:a b` is true; but `r:ns.ks extra` is false (the namespaced branch commits and the end-of-input
  check then fails). Uppercase hex `k:` is true here although `create-principal` only produces
  lowercase.
- Errors: type error only.
- Gas: flat 100 (`pact/Pact/Core/Gas/TableGasModel.hs:700`), then `StrOpParse len(s)`
  (`5 x len + 1`).
- Special-casing: none.

### `typeof-principal`

- Index: 111 (`CoreTypeOfPrincipal`).
- Overloads:
  - `(typeof-principal s:string) -> string`
- Semantics: the prefix (`"k:"`, `"w:"`, `"r:"`, `"u:"`, `"m:"`, `"p:"`, `"c:"`) if `s` parses
  as a principal, else `""` (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:1639`).
- Errors: type error only.
- Gas: flat 100 (`pact/Pact/Core/Gas/TableGasModel.hs:701`), then `StrOpParse len(s)`.
- Special-casing: none.

### `validate-principal`

- Index: 112 (`CoreValidatePrincipal`).
- Overloads:
  - `(validate-principal g:guard p:string) -> bool`
- Semantics: `(= (create-principal g) p)` (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:1649`).
- Errors: type error only.
- Gas: flat 250 (`pact/Pact/Core/Gas/TableGasModel.hs:704`), then the `create-principal`
  charges for `g`, then `TextComparison p`: `len(p) + 100`.
- Special-casing: none.

## Capabilities

Shared rules (`pact/Pact/Core/IR/Eval/CEK/Evaluator.hs`):

- A capability token is a defcap's fully qualified name (module hash included) plus argument
  values. Cap-stack membership compares the qualified name without hash plus arguments
  (`isCapInStack'`, `pact/Pact/Core/IR/Eval/Runtime/Utils.hs:687`).
- State: `csSlots` (stack of slots, each a token plus the tokens it composed), `csManaged`
  (installed managed capabilities, compared by name plus arguments with the managed parameter
  removed, `pact/Pact/Core/Capabilities.hs:131`), `csAutonomous` (installed with
  `install-capability`), `csCapsBeingEvaluated` (tokens whose defcap body is running).
- Acquisition (`evalCap`, `:670`). If the token is already in a slot, the body runs directly:
  no defcap body, no manager, no event. Otherwise by defcap metadata:
  - unmanaged: push a slot, mark it being evaluated, run the defcap body (value discarded) with a
    `SFDefcap` stack frame in an "in defcap" environment, unmark, run the protected body, pop.
  - `@event`: as unmanaged; the event is emitted after the defcap body, before the protected
    body.
  - `@managed p mgr`: find the installed managed cap whose token minus parameter `p` matches;
    if none, find a signer capability with the same name and the same other arguments and
    install it (non-autonomously) with the signed value; if none, `Managed capability not
    installed: (m.M 1 4)` (chain `Managed capability m.M was not installed. Check the sigs field
    or the arguments to verify that the capability is specified correctly.`) (unrecoverable).
    The defcap body runs with the installed (original) token in the slot; then `(mgr installed
    requested)` runs and its result becomes the new installed value (a manager error aborts);
    then the event is emitted; then the slot's token is replaced by the requested token for the
    protected body (`:1228`).
  - `@managed` with no parameter: same lookup by full token; a second acquisition fails with
    recoverable `One-shot managed capability used more than once` (chain `Managed capabilities
    can only be used once.`).
  Every `@managed` and `@event` acquisition through `with-capability` emits an event: name
  `ns.mod.CAP`, params the token arguments, module hash from the token; `FlagEnableLegacyEventHashes`
  substitutes the currently loaded module's hash (`emitEventLegacyUnsafe`,
  `pact/Pact/Core/IR/Eval/Runtime/Utils.hs:132`); `FlagDisablePactEvents` drops events.
- Module call guard (`guardForModuleCall`, `pact/Pact/Core/IR/Eval/Runtime/Utils.hs:530`): passes
  if the top stack frame's module is the capability's module or module admin for it was acquired
  in this transaction; else `Module admin necessary for operation but has not been acquired:m`
  (no space; chain `Module admin is necessary for operation but has not been acquired: m`)
  (unrecoverable).
- Inside a defcap: `with-capability` written in a defcap body is rejected by the desugarer
  (`pact/Pact/Core/IR/Desugar.hs:1142`): `with-capability form not allowed within defcap` (chain
  `with-capability form not allowed within a defcap declaration.`). At run time, any code
  reached from a defcap body (for example a defun it calls) has the "in defcap" flag, and
  `with-capability` and `install-capability` fail with `Form illegal within defcap
  with-capability` / `... install-capability` (chain `Form not allowed within a defcap
  declaration. with-capability`) (unrecoverable).
- Signature scoping during acquisition: see `checkSigCaps` under Keysets and guards.

### `with-capability`

- Index: none; special form `CWithCapability`.
- Overloads:
  - `(with-capability cap:<capability token> body...) -> <type of last body expression>`
- Semantics: in order (`pact/Pact/Core/IR/Eval/CEK/Evaluator.hs:238`, `:1095`): fail if in a
  defcap; evaluate `cap`, which must be a token; check `guardForModuleCall` for the token's
  module (so top-level code needs module admin); acquire (`evalCap`) and evaluate the body
  expressions in sequence; pop the slot. Returns the last body value. Nested acquisition of a
  token already held is a no-op around its body.
- Errors:
  - `Desugar syntax failure: with-capability must take at least 2 expressions`.
  - `with-capability form not allowed within defcap` (desugar);
    `Form illegal within defcap with-capability` (runtime).
  - `expected capability token value, got: 1` (chain `Expected capability token value, but
    got: integer`) (unrecoverable).
  - `Module admin necessary for operation but has not been acquired:m`.
  - `Managed capability not installed: ...`, `One-shot managed capability used more than once`
    (recoverable), and anything raised by the defcap body or the manager function.
- Gas: no flat charge. Building the token costs `GAApplyLam` (below); the defcap body and the
  manager function (`GAApplyLam` 2 args = 100) are charged as ordinary code.
- Special-casing: special form; body desugared to a sequence (`pact/Pact/Core/IR/Desugar.hs:379`).
- CEK vs Direct:
  - Event hash: CEK emits through `emitEventLegacyUnsafe` (`Evaluator.hs:1229`), Direct through
    `emitEventUnsafe` (`pact-repl/Pact/Core/IR/Eval/Direct/Evaluator.hs:503`), so only CEK honours
    `FlagEnableLegacyEventHashes`. Chainweb never sets it for Pact 5, so not observable on chain.
  - Manager timing: CEK runs the manager function while the token is still in
    `csCapsBeingEvaluated` (restored afterwards by `PopCurrCapEval`, `Evaluator.hs:764`);
    Direct restores it before calling the manager (`Direct/Evaluator.hs:470`). Keyset
    enforcement inside a manager function therefore scopes signatures to the managed token on
    chain and to the whole cap stack in the REPL.
  - `@event` defcap body: CEK pushes the stack frame directly (`Evaluator.hs:737`), Direct uses
    `evalWithStackFrame`, which applies the re-entrancy read-only rule. Unverified whether this
    is reachable.

### Defcap application (capability tokens)

- Index: none; a defcap name in function position evaluates to a `CapTokenClosure`
  (`pact/Pact/Core/IR/Eval/CEK/Evaluator.hs:150`).
- Overloads:
  - `(m.CAP arg...) -> <capability token>`
- Semantics: with exactly the declared number of arguments, typechecks each argument against
  the defcap's declared parameter types and returns a token carrying the fully qualified name
  (`:1499`). It neither runs the defcap nor checks the caller's module. REPL renders
  `CapToken(m.C 1)`. Partial application is not supported: too few or too many arguments fail.
- Errors: `Attempted to apply a closure to too many arguments` (chain `Failed to apply a function
  or closure because there were too many arguments.`), also for too few; `Runtime typecheck
  failure, argument is string , but expected type integer` (chain `Type check failed. The
  argument is  string but the expected type is  integer`) (unrecoverable).
- Gas: `GAApplyLam`: 25 x nargs + 50 (a nullary defcap costs 50), charged before typechecking.
- Special-casing: evaluator closure kind.

### `require-capability`

- Index: 69 (`CoreRequireCapability`).
- Overloads:
  - `(require-capability cap:<capability token>) -> bool`
- Semantics: `true` if the token is in any slot or composed list; never acquires or runs the
  defcap (`requireCap`, `pact/Pact/Core/IR/Eval/CEK/Evaluator.hs:819`).
- Errors: `require-capability: not granted: (m.C 1)` (chain `The required capability has not
  been granted: m.C`, arguments omitted) (recoverable); type error.
- Gas: flat 500 (`pact/Pact/Core/Gas/TableGasModel.hs:611`), then `CapOpRequire n`: 100 x n,
  where n = sum over slots of (1 + number of composed tokens), charged before the check
  (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:1188`). Verified: one slot composing two tokens
  gives n = 3, 300 mg.
- Special-casing: none.

### `compose-capability`

- Index: 70 (`CoreComposeCapability`).
- Overloads:
  - `(compose-capability cap:<capability token>) -> bool`
- Semantics: the top stack frame must be a defcap body (`enforceStackTopIsDefcap`,
  `pact/Pact/Core/IR/Eval/Runtime/Utils.hs:544`); a defun called from a defcap does not qualify.
  If the token is already held, returns `true`. Otherwise, unless `FlagDisablePact54Fix`,
  checks `guardForModuleCall` for the composed token's module, which the top frame (the
  composing defcap) satisfies only if it is in the same module; so composing another module's
  capability fails without module admin (verified). Then acquires it like `with-capability`
  (manager, events and all) and, when the parent defcap's body finishes, the composed token and
  its own composed list are appended to the parent slot's composed list, living as long as the
  parent (`composeCap`, `pact/Pact/Core/IR/Eval/CEK/Evaluator.hs:844`; `PopCapComposed`).
  Returns `true`.
- Errors: `native execution failure, compose-capability failed with message: native must be
  called within a defcap body` (chain `Native execution failed for compose-capability with the
  message: native must be called within a defcap body`) (unrecoverable);
  `Module admin necessary for operation but has not been acquired:<module>`; acquisition errors
  as `with-capability`; type error.
- Gas: flat 500 (`pact/Pact/Core/Gas/TableGasModel.hs:612`), then the defcap body.
- Special-casing: none.

### `install-capability`

- Index: 71 (`CoreInstallCapability`).
- Overloads:
  - `(install-capability cap:<capability token>) -> string`
- Semantics: fails if in a defcap (runtime flag). The defcap must be `@managed`. Adds the
  token to the installed set as autonomous (`installCap`,
  `pact/Pact/Core/IR/Eval/CEK/Evaluator.hs:867`) and returns `"Installed capability"`. Does not
  acquire the capability and does not check the caller's module. For a parameterised managed
  cap the requested value becomes the installed budget. Side effect: from now on, signers with an
  empty cap list stop counting for keyset enforcement (`checkSigCaps`).
- Errors:
  - `Form illegal within defcap install-capability` (unrecoverable).
  - `Install capability error: capability is not managed and cannot be installed: m.C` (chain
    `Install capability failed. Capability is not declared as a managed capability and cannot be
    installed. m.C`) (unrecoverable), for unmanaged and `@event` defcaps.
  - `Capability already installed: (m.M 1 5)` (chain `Capability m.M already installed.`)
    (unrecoverable): already installed (same name and non-managed arguments), or, for a
    parameterised managed cap, a signer capability matches it.
  - Type error.
- Gas: flat 500 (`pact/Pact/Core/Gas/TableGasModel.hs:613`).
- Special-casing: none.
- CEK vs Direct: a managed parameter index outside the argument list is an invariant failure in
  CEK and `InvalidManagedCap` in Direct (`pact-repl/Pact/Core/IR/Eval/Direct/Evaluator.hs:1074`);
  unreachable for loaded modules.

### `emit-event`

- Index: 72 (`CoreEmitEvent`).
- Overloads:
  - `(emit-event cap:<capability token>) -> bool`
- Semantics: checks `guardForModuleCall` for the token's module; the defcap must be `@event` or
  `@managed`; emits an event without running the defcap or acquiring anything; returns `true`
  (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:1213`). Emission (`emitEvent`,
  `pact/Pact/Core/IR/Eval/Runtime/Utils.hs:114`) also requires the top frame's module to equal
  the token's module, so top-level code with module admin still fails. Under
  `FlagEnableLegacyEventHashes` the hash is replaced by the loaded module's hash.
- Errors:
  - `Module admin necessary for operation but has not been acquired:m` (unrecoverable).
  - `Invalid event capability m.C.{<module hash>}` (chain `Invalid event capability: m.C`)
    (unrecoverable), unmanaged defcap.
  - `Emitted event does not match module: m` (chain same) (unrecoverable).
  - Type error.
- Gas: flat 1000 (`pact/Pact/Core/Gas/TableGasModel.hs:615`).
- Special-casing: none.

## Defpacts

Shared rules (`pact/Pact/Core/IR/Eval/CEK/Evaluator.hs`):

- Applying a defpact name (`initPact`, `:345`) costs `GAApplyLam` (25 x nargs + 50). Outside a
  defpact step it starts a defpact with id = the transaction hash text and step 0; if a defpact
  execution is already in the environment (two defpacts started in one transaction) it fails with
  `defpact execution context already in the environment:  defpact id: <id>` (chain `Another
  defpact execution context is already running in the environment for defpact id: <id>`). Inside
  a defpact step it starts or continues a nested defpact (`applyNestedPact`, `:445`) whose id is
  `Blake2b(<parent id> ":" <stable encoding of the continuation>)`, at the parent's step and
  rollback flag; step count and step rollback-ness must equal the parent's
  (`NestedDefPactParentStepCountMismatch`, `NestedDefPactParentRollbackMismatch`); a nested pact
  not run at step 0 fails `NestedDefPactDoubleExecution`, one not advanced in lock-step fails
  `NestedDefPactNeverStarted`.
- End of each step (`DefPactStepC`, `:1297`): fail `Nested defpact not advanced <id>` if a nested
  defpact is not at the parent's step; charge `GWrite sizeOf(exec)` (200 mg per byte; verified
  126 bytes, 25200 mg, for a one-argument pact with a one-field yield); write the exec to the
  defpact table, or a tombstone when done (last step without rollback, or any rollback step);
  then emit `pact.X_YIELD` if the step yielded cross-chain and `pact.X_RESUME` if it resumed a
  cross-chain yield (`emitXChainEvents`, `:420`): params `[chain id, "ns.mod.pact", [args]]`,
  module hash from the provenance. The write gas is charged even for the tombstone.
- Continuation (`resumePact`, `:515`) checks, in order: completed (`Requested defpact already
  completed:  defpact id:<id>`), absent (`No previous defpact execution found for defpact id: 
  <id>`), cross-chain consistency, id match, step in range (`DefPactStep does not match defpact
  properties: requested: 2 step count:2`), rollback requested on a step without rollback
  (`Step has no rollback: defpact id: <id>`), step sequencing. Chain texts:
  `pact/Pact/Core/Errors.hs:1446`-`:1498`.

### `yield`

- Index: 65 (`CoreYield`); `yield-to-chain` 66 (`CoreYieldToChain`), selected when `yield` is
  applied to two arguments (`pact/Pact/Core/IR/Desugar.hs:180`).
- Overloads:
  - `(yield obj:object) -> object`
  - `(yield obj:object target-chain:string) -> object`
- Semantics: requires a defpact execution in the environment. Sets the step's yield to `obj`,
  replacing any earlier yield in the same step, and returns `obj`
  (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:715`). With a target chain: provenance is
  (target chain, hash of the module of the top stack frame), the source chain is recorded,
  then a step that has a rollback is rejected. The target chain is not validated (any string,
  including the current chain). Inside a nested defpact it sets the nested execution's yield.
- Errors:
  - `Try to yield a value outside a running defpact execution` (chain `Failed to yield a value
    outside of a running defpact execution.`) (unrecoverable).
  - `Program encountered an unhandled raised error: no module call in stack` (two-argument form
    with an empty stack) (unrecoverable).
  - `Program encountered an unhandled raised error: Cross-chain yield not allowed in step with
    rollback` (chain `Program encountered an unhandled error: Cross-chain yield not allowed in
    step with rollback`) (unrecoverable); checked after the provenance lookup.
  - Type error.
- Gas: flat 100 for either form (`pact/Pact/Core/Gas/TableGasModel.hs:601`, `:602`); building
  the object literal costs `ObjConcat` (100 per field).
- Special-casing: arity overload resolved by the desugarer.

### `resume`

- Index: 67 (`CoreResume`).
- Overloads:
  - `(resume {"field" := name ...} body...) -> <type of body>`; the binding form desugars to a
    one-argument lambda that projects fields with `at`, so the native receives
    `(obj -> a)`.
- Semantics: requires a defpact step in the CEK environment, which is set for every step,
  including step 0. Takes the resume value: the yield supplied with a cross-chain continuation,
  else the yield stored by the previous step. If that yield has provenance, it must equal
  (current chain id, h) for h the hash of the top frame's module or one of its blessed hashes.
  Then applies the closure to the object (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:758`).
- Errors:
  - `No active defpact execution in the environment` (chain `No active defpact execution found in
    the environment.`) (unrecoverable).
  - `No yield value found from previous pact step. Current step: 1 defpact Id: <id>` (chain `No
    yield value found from the previous defpact step. Current step: 1 defpact id: <id>`, id not
    abbreviated) (unrecoverable); includes step 0.
  - `Yield provenance does not match, received (Provenance 1 <hash>), expected [ (Provenance <current chain>
    <hash>) ]` (chain `Yield provenance does not match, received: Provenance <chain, 10 chars>
    <hash, 20 chars>... , expected: ...`, `renderProvenance`,
    `pact/Pact/Core/Errors.hs:1569`) (unrecoverable).
  - `Key "a" not found in object: ...` from a missing bound field; type error.
- Gas: flat 500 (`pact/Pact/Core/Gas/TableGasModel.hs:605`), then `GAApplyLam` for the binding
  lambda (75 mg), then 100 plus the lookup cost for each `at`.
- Special-casing: binding form desugared to a lambda (`pact/Pact/Core/IR/Desugar.hs:456`).

### `pact-id`

- Index: 118 (`CorePactId`).
- Overloads:
  - `(pact-id) -> string`
- Semantics: the current defpact execution's id: the transaction hash for a top-level defpact,
  the derived id inside a nested one (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:738`).
- Errors: `Attempted to fetch defpact data, but currently not within defpact execution`
  (unrecoverable).
- Gas: flat 100 (`pact/Pact/Core/Gas/TableGasModel.hs:712`).
- Special-casing: none.

### `continue`

- Index: 99 (`CoreContinue`).
- Overloads:
  - `(continue v:<any>) -> <any>`
- Semantics: identity (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:1468`). Nested defpacts do not
  depend on it: the nested behaviour comes from applying a defpact inside a step (see Shared
  rules), so `(continue (child))` in each step is idiomatic but `(child)` alone behaves the same.
  At top level `(continue (m.p 1))` simply starts `m.p`.
- Errors: none of its own.
- Gas: flat 100 (`pact/Pact/Core/Gas/TableGasModel.hs:675`).
- Special-casing: none.

## Database

All user-table natives take a table value (a `deftable` reference, or a module-qualified
`m.t`). Rows are objects keyed by a string row key.

Shared rules:

- Table guard (`guardTable`, `pact/Pact/Core/IR/Eval/Runtime/Utils.hs:176`). Runs before any
  DB access. If the module on top of the call stack is the table's module, access is allowed;
  otherwise module admin for the table's module must already be held
  (`guardForModuleCall`, `Utils.hs:524`), else
  `Module admin necessary for operation but has not been acquired:m` (no space after the
  colon; on-chain: `Module admin is necessary for operation but has not been acquired: m`)
  (unrecoverable). Then the table value's module hash must equal the loaded module's hash or
  be in its blessed set (`enforceBlessedHashes`, `Utils.hs:518`), else
  `Execution aborted, hash not blessed for module m: <hash>` (unrecoverable). When
  `FlagAllowReadInLocal` is set, read-class operations (read, with-read, with-default-read,
  read-with-fields, keys, select, fold-db) skip both checks entirely; write, insert, update
  and create-table never skip (`Utils.hs:189-195`). The flag is a plain execution flag, not
  tied to the execution mode. `describe-table` does not call the guard.
- Read-only contexts. The condition of `enforce`, the body of `try`, `pure`, the conditions
  of `enforce-one` (CEK), user-guard bodies and re-entrant modref calls run against
  `readOnlyEnv` (`pact/Pact/Core/IR/Eval/CEK/Utils.hs:62`): row reads work, but writes,
  `keys`, `select`, `fold-db` and `create-table` fail with
  `Error during database operation: Operation disallowed in read-only or sys-only mode`
  (on-chain: `Error during database operation: Operation is not allowed in read-only or
  system-only mode.`) (unrecoverable, so `try` does not catch it). With `FlagDisablePact53`,
  `enforce` uses `sysOnlyEnv` (`CEK/Utils.hs:80`), which also refuses user-table reads.
- Key order. `keys`, `select` and `fold-db` see row keys in ascending code-point order
  (`["B" "a" "b" "é"]`). SQLite: `SELECT DISTINCT rowkey ... ORDER BY rowkey DESC` collected by
  prepending, so ascending BINARY (UTF-8 bytewise, equal to code-point order)
  (`pact/Pact/Core/Persistence/SQLite.hs:154`, `:229`). The REPL's mock DB returns `M.keys`
  of a `Map RowKey`, which is the same order.
- DB-layer gas. The DB layer itself charges nothing for row reads, key listing or writes;
  only module decoding charges `MOpLoadModule` (`SQLite.hs:408`). All row gas below is charged
  by the natives.
- `sizeOf` is the `SizeOfV0` byte estimate (`pact/Pact/Core/SizeOf.hs:123`); it charges no gas
  unless the remaining gas cannot cover 5 mg per counted byte, in which case it raises the
  gas-limit error.
- On-chain error texts. The REPL prints `Pretty` renderings. On-chain results carry the
  bounded renderings (`evalErrorToBoundedText`, `pact/Pact/Core/Errors.hs:1412`,
  `dbOpErrorToBoundedText'`, `Errors.hs:1299`), which are worded differently and truncate row
  keys to 10 characters plus `...`. Both are given below where they differ.

### `create-table`

- Index: 77 (`CoreCreateTable`).
- Overloads:
  - `(create-table t:table) -> string`
- Semantics: creates the backing store for `t` and returns `"TableCreated"`. Top-level only
  (call stack must be empty), so it cannot run inside any defun or defcap.
- Errors:
  - `Top-level call used in module create-table` (on-chain:
    `Top-level call used in module: create-table`) (unrecoverable), checked first.
  - table guard errors (see section rules).
  - `Error during database operation: Table m_t already exists` (on-chain:
    `Error during database operation: Creation of user table m_t failed because the table
    already exists.`) (unrecoverable).
  - read-only context: the `Operation disallowed` error above.
  - `Type error: failed to call native function create-table with argument(s) of type(s): T`
- Gas: flat 250000 (`pact/Pact/Core/Gas/TableGasModel.hs:628`). Nothing else.
- Special-casing: none. Order: top-level check, table guard, create
  (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:1001`).

### `describe-table`

- Index: 80 (`CoreDescribeTable`).
- Overloads:
  - `(describe-table t:table) -> object`
- Semantics: returns `{"module": <module name>, "name": <table name>, "type": "table{<schema>}"}`,
  e.g. `{"module": "m","name": "t","type": "table{m.s}"}`. Top-level only. No table guard,
  so it works without module admin.
- Errors: `Top-level call used in module describe-table` (unrecoverable); type error.
- Gas: flat 100000 (`_gcMetadataTxPenalty`, `TableGasModel.hs:632`).
- Special-casing: none (`CoreBuiltin.hs:1592`).

### `insert`, `write`, `update`

- Index: `insert` 84 (`CoreInsert`), `update` 89 (`CoreUpdate`), `write` 92 (`CoreWrite`).
  All three are `write'` (`CoreBuiltin.hs:1107`).
- Overloads:
  - `(insert t:table key:string row:object) -> string`
  - `(write t:table key:string row:object) -> string`
  - `(update t:table key:string row:object) -> string`
- Semantics: `insert` writes a new row and fails if the key exists; `write` writes whether or
  not it exists; `update` requires the row to exist and merges: fields in `row` replace those
  in the stored row, other stored fields are kept (`M.union new old`,
  `pact/Pact/Core/Persistence/MockPersistence.hs:345`, `SQLite.hs:334`). All return
  `"Write succeeded"`. `insert` and `write` require `row` to match the full schema exactly
  (same field set, each value of the declared type); `update` requires every field of `row`
  to be in the schema with the declared type (subset allowed) (`checkPartialSchema`,
  `Utils.hs:423`).
- Errors:
  - table guard errors; read-only context error.
  - `Attempted insert failed due to schema mismatch. Expected: {"a": integer,"b": string},
    received {"a": 1}` (same wording for write and update; on-chain:
    `Insert failed because of a schema mismatch with m.s`) (unrecoverable).
  - insert on existing key: `Error during database operation: Value already found while in
    Insert mode in table m_t at key "b"` (on-chain: `Error during database operation: Insert
    failed because the value already exists in the table: m_t at key "b"`) (unrecoverable).
  - update on missing key: `Error during database operation: No row found during update in
    table m_t at key zz` (no quotes; on-chain: `Error during database operation: Update failed
    because no row was found in table: m_t at key "zz"`) (unrecoverable).
  - table never created: `Error during database operation: Table m_t not found`.
  - `Type error: failed to call native function insert with argument(s) of type(s): T1, T2, T3`
    (name is `write` / `update` respectively).
- Gas: flat 25000 each (`_gcWritePenalty`, `TableGasModel.hs:643`, `:656`, `:663`). Then the
  schema check: full check charges `25 * fieldCount(row)` mg when the field counts match
  (`gassedTypecheckObj`, `Utils.hs:302`), plus recursive per-element/per-field ticks for
  nested lists and objects; partial check charges `25 * fieldCount(row)` first and then the
  full check over the restricted schema, i.e. `2 * 25 * n` for a flat row. Then `GWrite
  sizeOf(row)` = 200 mg per byte (`TableGasModel.hs:357`). The write is performed after
  `GWrite`, so a duplicate insert or missing-row update has already paid the write charge.
  Example: `(write t "a" {"a": 2, "b": "y"})` charges 25000 + 50 + 7600 (38 bytes).
- Special-casing: none.

### `read`

- Index: 86 (`CoreRead`); `read-with-fields` 133 (`CoreReadWithFields`), selected by the
  desugarer when `read` is applied to exactly three arguments
  (`pact/Pact/Core/IR/Desugar.hs:182`).
- Overloads:
  - `(read t:table key:string) -> object`
  - `(read t:table key:string fields:[string]) -> object`
- Semantics: returns the stored row. With `fields`, returns the row restricted to the named
  fields; names absent from the row are ignored; an empty `fields` list behaves exactly like
  the two-argument form (full row) (`CoreBuiltin.hs:1065`).
- Errors:
  - missing row: `No value found in table m_t for key: zz` (on-chain: `No value found in table
    m_t for key: zz`, key abbreviated to 10 chars) (recoverable: `(try 5 (read t "zz"))` is 5).
  - table guard errors.
  - a non-string in `fields`: `Type error: failed to call native function read-with-fields
    with argument(s) of type(s): integer` (the internal name, reporting only the offending
    element), raised after the table guard and before the DB read.
  - `Type error: failed to call native function read with argument(s) of type(s): T1, T2`
- Gas: flat 2500 (`_gcReadPenalty`, `TableGasModel.hs:649`, `:731`). After a successful read,
  `GRead sizeOf(full row)` = 100 mg per byte (`TableGasModel.hs:359`), charged on the full
  row even with `fields`. A missing row charges no `GRead`. Example: 38-byte row costs
  2500 + 3800.
- Special-casing: arity overload above.

### `with-read`

- Index: 91 (`CoreWithRead`).
- Overloads:
  - `(with-read t:table key:string bindings body...) -> <body type>`
- Semantics: reads the row like `read` and applies the binding lambda to it. The binding form
  `{"a":= a, ...}` desugars to a one-argument lambda whose `let`s call `at`
  (`Desugar.hs:456-479`), so each binding costs an `at` (flat 100 plus `ObjOpLookup`) and a
  missing field raises `at`'s `Key "x" not found in object: ...` (unrecoverable).
- Errors: same as two-argument `read` (missing row recoverable); type error.
- Gas: flat 2500 (`TableGasModel.hs:661`), then `GRead sizeOf(row)`, then closure application
  `GAApplyLam` 25 * 1 + 50 = 75 mg, then the body.
- Special-casing: the binding syntax is a parser/desugarer form, not part of the native.

### `with-default-read`

- Index: 90 (`CoreWithDefaultRead`).
- Overloads:
  - `(with-default-read t:table key:string default:object bindings body...) -> <body type>`
- Semantics: like `with-read`, but a missing row applies the bindings to `default` instead of
  failing. `default` is not schema-checked and may lack fields (a binding to a field missing
  from it fails in `at`).
- Errors: table guard errors; `at` errors from bindings; type error.
- Gas: flat 2500 (`TableGasModel.hs:659`). Row found: `GRead sizeOf(row)`. Row missing: no
  `GRead`. Then `GAApplyLam` 75 mg and the body.
- Special-casing: none beyond binding desugaring (`CoreBuiltin.hs:1087`).

### `keys`

- Index: 85 (`CoreKeys`).
- Overloads:
  - `(keys t:table) -> [string]`
- Semantics: all row keys of `t` in ascending code-point order (section rules). Disallowed in
  read-only contexts (even though it only reads).
- Errors: table guard errors; read-only context error; type error.
- Gas: flat 40000000 (`_gcSelectPenalty`, `TableGasModel.hs:646`). Nothing per key.
- Special-casing: none (`CoreBuiltin.hs:1126`).

### `select`

- Index: 87 (`CoreSelect`); `select-with-fields` 88 (`CoreSelectWithFields`), selected when
  `select` has three arguments (`Desugar.hs:157`).
- Overloads:
  - `(select t:table where:(object -> bool)) -> [object]`
  - `(select t:table fields:[string] where:(object -> bool)) -> [object]`
- Semantics: lists keys, then for each key in ascending order reads the row and applies
  `where` to the full row; rows for which it returns `true` are returned in key order. With
  `fields`, each returned row is restricted to those fields after filtering (the predicate
  always sees the full row); `fields = []` yields empty objects. An empty table returns `[]`
  without calling `where`.
- Errors:
  - predicate returns a non-bool: `expected bool value, got 1` (on-chain: `Expected Boolean
    value, but got: <type>`) (unrecoverable).
  - table guard errors; read-only context error (it lists keys).
  - a non-string in `fields`: `Type error: failed to call native function
    select-with-fields with argument(s) of type(s): <type>`, raised before the table guard.
  - `Type error: failed to call native function select with argument(s) of type(s): T1, T2`
- Gas: flat 40000000 (`TableGasModel.hs:651-654`). Per row: only the predicate application
  (`GAApplyLam` 25 * 1 + 50 for a lambda, the native's flat cost for a partially applied
  native such as `(where ...)`) and whatever the predicate charges. No `GRead` per row.
- Special-casing: arity overload above. Predicates are usually `where`, `and?`, `or?`,
  `not?`, `constantly` (`constantly` is a desugarer lambda, `Desugar.hs:433`).
- CEK vs Direct: identical order and results; CEK threads rows through `SelectC`
  (`pact/Pact/Core/IR/Eval/CEK/Evaluator.hs:1153`, `:1211`), Direct loops
  (`pact-repl/Pact/Core/IR/Eval/Direct/CoreBuiltin.hs:1001`).

### `fold-db`

- Index: 83 (`CoreFoldDb`).
- Overloads:
  - `(fold-db t:table query:(string object -> bool) consumer:(string object -> a)) -> [a]`
- Semantics: lists keys; for each key reads the row and applies `query` to `(key, row)`; for
  rows where it returns `true`, applies `consumer` to `(key, row)`; returns the consumer
  results in ascending key order. Empty table or no matches returns `[]`.
- Errors: `query` non-bool: `expected bool value, got 1` (unrecoverable); table guard errors;
  read-only context error; type error.
- Gas: flat 40000000 (`TableGasModel.hs:640`); per row `GAApplyLam` for `query` (25 * 2 + 50 =
  100 for a lambda) and per match the same for `consumer`, plus their bodies. No `GRead`.
- Special-casing: none.
- CEK vs Direct: the application order differs. On chain (CEK) every `query` runs first in
  ascending key order, then `consumer` runs over the matches in descending key order, and the
  result list is still in ascending key order (`FoldDbFilterC` / `FoldDbMapC`,
  `Evaluator.hs:1158-1170`, `:1196-1209`). The REPL (Direct) interleaves `query` and
  `consumer` per row in ascending key order (`Direct/CoreBuiltin.hs:1028`). Results are the
  same; side effects, gas-log order and the point at which gas runs out differ.

### `and?`

- Index: 94 (`CoreAndQ`).
- Overloads:
  - `(and? a:(x -> bool) b:(x -> bool) v:x) -> bool`
- Semantics: `(a v)`; if true, returns `(b v)`; if false, returns `false` without calling `b`.
- Errors: `a` or `b` returns a non-bool: `expected bool value, got 4` (unrecoverable). `v`
  must be a Pact value (a closure for `v` gives the type error).
- Gas: flat 100; then the closures' application costs.
- Special-casing: none (`CoreBuiltin.hs:1414`; result checked by `CondC AndQC`,
  `Evaluator.hs:1084`).

### `or?`

- Index: 95 (`CoreOrQ`).
- Overloads:
  - `(or? a:(x -> bool) b:(x -> bool) v:x) -> bool`
- Semantics: `(a v)`; if false, returns `(b v)`; if true, returns `true` without calling `b`.
- Errors / Gas / Special-casing: as `and?` (`CoreBuiltin.hs:1421`, `Evaluator.hs:1087`).

### `not?`

- Index: 97 (`CoreNotQ`).
- Overloads:
  - `(not? a:(x -> bool) v:x) -> bool`
- Semantics: negation of `(a v)`.
- Errors: non-bool result: `expected bool value, got ...` (unrecoverable); type error.
- Gas: flat 100; then `a`'s application.
- Special-casing: none (`CoreBuiltin.hs:1428`, `Evaluator.hs:1090`).

### `where`

- Index: 96 (`CoreWhere`).
- Overloads:
  - `(where field:string pred:(a -> bool) obj:object) -> bool`
- Semantics: applies `pred` to `obj[field]` and returns its boolean. Designed to be partially
  applied (`(where 'a (< 1))`) as a `select` predicate.
- Errors:
  - field absent: `Key "zz" not found in object: {"a": 1}` (on-chain: `Key zz not found in
    object.`, key abbreviated to 10) (unrecoverable).
  - non-bool result: `expected bool value, got 2` (unrecoverable).
  - `Type error: failed to call native function where with argument(s) of type(s): ...`
- Gas: flat 100; then `ObjOpLookup field size(obj)` = `bits(size) * length(field)` mg, where
  `bits(n) = floor(log2 n) + 1` and `bits(0) = 1` (`TableGasModel.hs:429-431`), charged
  before the lookup; then `pred`'s application.
- Special-casing: none (`CoreBuiltin.hs:1435`).

## Namespaces and modules

### `namespace`

- Index: 113 (`CoreNamespace`).
- Overloads:
  - `(namespace ns:string) -> string`
- Semantics: sets the current namespace for subsequent top-level definitions and name
  resolution, returning `"Namespace set to <ns>"`. The empty string resets to root and
  returns `"Namespace reset to root"` without touching the DB. Top-level only.
- Errors:
  - `Top-level call used in module namespace` (unrecoverable), checked first.
  - `Namespace not found: nope` (on-chain: name abbreviated to 10) (unrecoverable).
  - type error.
- Gas: flat 100 (`TableGasModel.hs:706`). Non-empty name: `GRead length(ns)` (100 mg per
  character) before the lookup, then on success `GRead sizeOf(namespace)`. Example:
  `(namespace 'free)` = 100 + 400 + 4100.
- Special-casing: none (`CoreBuiltin.hs:1673`).

### `define-namespace`

- Index: 114 (`CoreDefineNamespace`).
- Overloads:
  - `(define-namespace ns:string user-guard:guard admin-guard:guard) -> string`
- Semantics: creates or rotates namespace `ns`, returning `"Namespace defined: <ns>"`. Name
  format: first character Latin-1 alphabetic, the rest Latin-1 alphanumeric or one of
  `%#+-_&$@<>=^?*!|/~` (`CoreBuiltin.hs:1728-1738`), so `"aé%#..."` is valid and `""`, `"1a"`,
  `"a b"` are not. If `ns` exists, the existing admin guard is enforced under the magic
  `DefineNamespaceCap` and the guards are replaced. If it does not exist, behaviour follows
  the environment's namespace policy: `SimpleNamespacePolicy` (REPL default) writes it
  directly; `SmartNamespacePolicy` (Chainweb) calls the manager defun with
  `(ns, admin-guard)` and writes only if it returns `true`. Top-level only.
- Errors:
  - `Top-level call used in module define-namespace` (unrecoverable).
  - `native execution failure, define-namespace failed with message: invalid namespace format`
    (on-chain: `Native execution failed for define-namespace with the message: invalid
    namespace format`) (unrecoverable).
  - admin guard failure on redefinition, e.g. `Keyset failure (keys-all): [k1...]`
    (recoverable).
  - manager returned false: `native execution failure, define-namespace failed with message:
    Namespace definition not permitted` (unrecoverable).
  - manager returned a non-bool: CEK gives `native execution failure, define-namespace failed
    with message: Namespace manager function returned an invalid value`; see CEK vs Direct.
  - manager not a defun: `... failed with message: Fatal error: namespace manager function is
    not a defun`.
  - type error.
- Gas: flat 25000 (`TableGasModel.hs:708`). After the format check: `GRead length(ns)`, then
  the namespace read. Existing: `GRead sizeOf(existing)`, guard enforcement, then
  `GWrite sizeOf(new namespace)` (200 mg per byte). New with simple policy: `GWrite
  sizeOf(new)`. New with smart policy: manager application, then `GWrite sizeOf(new)`.
  Example (new, simple, 5-char name): 25000 + 500 + 8400.
- Special-casing: none (`CoreBuiltin.hs:1695`; continuation `DefineNamespaceC`,
  `Evaluator.hs:1175`).
- CEK vs Direct: a smart-policy manager returning a non-bool gives the
  `Namespace manager function returned an invalid value` message on chain, but the REPL
  (Direct) gives `expected bool value, got ...` (`Direct/CoreBuiltin.hs:1712`).

### `describe-namespace`

- Index: 115 (`CoreDescribeNamespace`).
- Overloads:
  - `(describe-namespace ns:string) -> object`
- Semantics: returns `{"admin-guard": guard, "namespace-name": ns, "user-guard": guard}`. Not
  top-level-only, no format check.
- Errors: `Namespace not found: nope` (unrecoverable); type error.
- Gas: flat 100000 (`TableGasModel.hs:709`), then `GRead length(ns)`, then on success
  `GRead sizeOf(namespace)`.
- Special-casing: none (`CoreBuiltin.hs:1740`).

### `describe-module`

- Index: 79 (`CoreDescribeModule`).
- Overloads:
  - `(describe-module name:string) -> object`
- Semantics: module: `{"code", "hash", "interfaces", "name", "tx_hash"}`; interface:
  `{"code", "hash", "name", "tx_hash"}` (no `interfaces`). `code` comes from the module-source
  table when present, otherwise from the legacy field in the module data. `name` is rendered
  with its namespace (`"free.m"`); `interfaces` is the list of implemented interface names.
  Top-level only and local-only.
- Errors (in order):
  - unparsable name (e.g. `"a.b.c"`): `native execution failure, describe-module failed with
    message: invalid module name format` (unrecoverable), checked before top-level.
  - `Top-level call used in module describe-module` (unrecoverable).
  - with `FlagDisableHistoryInTransactionalMode` in transactional mode:
    `Operation only permitted in local execution mode: describe-module` (unrecoverable)
    (`checkNonLocalAllowed`, `Utils.hs:388`). The REPL runs in transactional mode.
  - `Cannot find module: nope` (unrecoverable).
  - type error.
- Gas: flat 100000 (`TableGasModel.hs:631`). Loading an unloaded module charges
  `MOpLoadModule`; the module-source read charges nothing.
- Special-casing: none (`CoreBuiltin.hs:1555`).

### `list-modules`

- Index: 134 (`CoreListModules`).
- Overloads:
  - `(list-modules) -> [string]`
- Semantics: names of all modules and interfaces in the DB, rendered with namespace, in
  ascending key order. Local-only as for `describe-module`; not top-level-only.
- Errors: `Operation only permitted in local execution mode: list-modules` under
  `FlagDisableHistoryInTransactionalMode` in transactional mode (unrecoverable).
- Gas: flat 100000 (`TableGasModel.hs:732`). Nothing per entry.
- Special-casing: none (`CoreBuiltin.hs:2026`).

### `static-redeploy`

- Index: 135 (`CoreStaticRedeploy`).
- Overloads:
  - `(static-redeploy name:string) -> unit`
- Semantics: re-serialises the stored module or interface in the current format and writes it
  back (and, if the module data still carries legacy source text, moves it to the
  module-source table). Returns unit (the REPL prints an empty line). Top-level only. There
  is no governance or admin check (`CoreBuiltin.hs:2034-2059`).
- Errors:
  - `Top-level call used in module static-redeploy` (checked first).
  - `native execution failure, static-redeploy failed with message: invalid module name format`.
  - `Cannot find module: ...`.
  - type error.
- Gas: flat 100 (`TableGasModel.hs:733`). If the legacy code is non-empty: `GWrite
  sizeOf(code)`, write. Then `GWrite sizeOf(module data)`, write. Example in the REPL:
  100 + 79800 (399 bytes, no legacy code).
- Special-casing: none.

### `acquire-module-admin`

- Index: 129 (`CoreAcquireModuleAdmin`).
- Overloads:
  - `(acquire-module-admin m:module) -> string`
- Semantics: acquires module admin for `m` for the rest of the transaction, returning
  `"Module admin for module <m> acquired"`. Keyset governance: the governance keyset must be
  satisfied by the transaction signatures. Capability governance: the governance defcap is
  evaluated (its body runs; only an error fails it, a `false` result still grants). Already
  acquired: no-op with the same message.
- Errors: keyset failure (recoverable); errors raised by the governance capability;
  `Cannot find module: ...`; type error (argument must be a modref value such as `free.m`).
- Gas: flat 20000 (`TableGasModel.hs:730`), then the governance check's own costs.
- Special-casing: none (`CoreBuiltin.hs:2018`, `acquireModuleAdmin` `Evaluator.hs:584`).
- CEK vs Direct: CEK fetches the module (possibly charging `MOpLoadModule`) before checking
  whether admin is already held; Direct checks first and skips the fetch
  (`pact-repl/Pact/Core/IR/Eval/Direct/Evaluator.hs:910`).

## Chain and environment

### `chain-data`

- Index: 116 (`CoreChainData`).
- Overloads:
  - `(chain-data) -> object`
- Semantics: returns the public metadata as `{"block-height": integer, "block-time": time,
  "chain-id": string, "gas-limit": integer, "gas-price": decimal, "prev-block-hash": string,
  "sender": string}` (field names `pact/Pact/Core/ChainData.hs:122-134`). `block-time` is a
  `time` built from the block time in POSIX microseconds; `gas-limit` is the transaction gas
  limit in gas units. REPL default:
  `{"block-height": 0,"block-time": "1970-01-01T00:00:00Z","chain-id": "","gas-limit": 0,"gas-price": 0.0,"prev-block-hash": "","sender": ""}`.
- Errors: type error only (`chain-data` takes no arguments).
- Gas: flat 500 (`TableGasModel.hs:710`).
- Special-casing: none (`CoreBuiltin.hs:1759`).

### `tx-hash`

- Index: 93 (`CoreTxHash`).
- Overloads:
  - `(tx-hash) -> string`
- Semantics: the transaction hash, unpadded base64url. REPL default
  `"DldRwCblQ7Loqy6wYJnaodHl30d3j3eH-qtFzfEv46g"`; set with `env-hash`.
- Gas: flat 100 (`TableGasModel.hs:665`).
- Special-casing: none (`CoreBuiltin.hs:1461`).

### `read-msg`

- Index: 51 (`CoreReadMsg`); `read-msg-default` 52 (`CoreReadMsgDefault`), selected when
  `read-msg` is applied to zero arguments (`Desugar.hs:172`).
- Overloads:
  - `(read-msg) -> <body>`
  - `(read-msg key:string) -> <value>`
- Semantics: the zero-argument form returns the whole message body (any Pact value). The
  one-argument form returns `body[key]` as stored. The body is parsed eagerly into a Pact value
  (the REPL's `env-data` round-trips through the stable JSON encoding).
- Errors: key missing, or body not an object: `read-msg failure` (on-chain: `read-msg failed.
  Invalid format or missing key.`) (recoverable). Type error.
- Gas: flat 200 for both indices (`TableGasModel.hs:577-578`). One-argument form with an
  object body: `ObjOpLookup key size(body)` = `bits(size) * length(key)` before the lookup; a
  non-object body fails without that charge.
- Special-casing: arity overload above.

### `read-integer`

- Index: 53 (`CoreReadInteger`).
- Overloads:
  - `(read-integer key:string) -> integer`
- Semantics: by stored type of `body[key]`: integer as is; decimal rounded half-even with
  Haskell `round` (`1.5 -> 2`, `2.5 -> 2`, `-2.5 -> -2`); string parsed as
  `-?[0-9]+(\.[0-9]+)?` (ASCII digits, no `+`, no spaces, no exponent, at most 255 fraction
  digits; `pact/Pact/Core/Literal.hs:70`) and accepted only if it has no fraction part (`"12"`
  ok, `"1.25"` fails). Anything else fails ([Note: Parsed Integer], `CoreBuiltin.hs:857`).
- Errors: `read-integer failure` (on-chain: `read-integer failed. Invalid format or missing
  key.`) (recoverable). Type error.
- Gas: flat 200 (`TableGasModel.hs:579`); `ObjOpLookup key size(body)`; for a string value,
  then `StrOpConvToInt` = `20 * length(string) + 1` (`TableGasModel.hs:410-412`), charged
  before parsing.
- Special-casing: none (`CoreBuiltin.hs:887`).

### `read-decimal`

- Index: 54 (`CoreReadDecimal`).
- Overloads:
  - `(read-decimal key:string) -> decimal`
- Semantics: decimal as is; integer converted exactly (`1 -> 1.0`); string parsed with the
  same grammar as `read-integer`, both integer-shaped (`"12" -> 12.0`) and decimal-shaped
  (`"1.25"`) strings accepted ([Note: Parsed Decimal], `CoreBuiltin.hs:925`). Booleans,
  objects etc. fail.
- Errors: `read-decimal failure` (recoverable). Type error.
- Gas: as `read-integer` (`TableGasModel.hs:580`).
- Special-casing: none (`CoreBuiltin.hs:940`).

### `read-string`

- Index: 55 (`CoreReadString`).
- Overloads:
  - `(read-string key:string) -> string`
- Semantics: returns `body[key]` only if it is a string; no conversion.
- Errors: `read-string failure` (recoverable). Type error.
- Gas: flat 200, `ObjOpLookup key size(body)` (`TableGasModel.hs:581`).
- Special-casing: none (`CoreBuiltin.hs:961`).

### `verify-spv`

- Index: 127 (`CoreVerifySPV`).
- Overloads:
  - `(verify-spv type:string payload:object) -> object`
- Semantics: hands `(type, payload)` to the host's SPV verifier and returns its result
  object. The REPL has no verifier.
- Errors: verifier error `e`: `SPV verification failure: e` (unrecoverable); REPL:
  `SPV verification failure: SPV verification not supported`. Type error.
- Gas: flat 100000 (`TableGasModel.hs:725`); the native charges nothing else.
- Special-casing: none (`CoreBuiltin.hs:1953`).

### `enforce-verifier`

- Index: 128 (`CoreEnforceVerifier`).
- Overloads:
  - `(enforce-verifier name:string) -> bool`
- Semantics: must be called directly in a defcap body (the top stack frame must be a defcap).
  Succeeds with `true` if the transaction carries verifier `name` and one of the capabilities
  that verifier was granted for is currently being evaluated (acquired via
  `with-capability`, etc.).
- Errors:
  - not in a defcap: `native execution failure, enforce-verifier failed with message: native
    must be called within a defcap body` (unrecoverable).
  - verifier absent: `Verifier failure ver: not in transaction` (on-chain: `Verifier ver
    failed with the message: not in transaction`) (recoverable).
  - present but no matching cap in evaluation: `Verifier failure ver: not in scope`
    (recoverable).
- Gas: flat 10000 (`TableGasModel.hs:726`).
- Special-casing: none (`CoreBuiltin.hs:1965`).

## Crypto

ZK natives work on BN254 (alt_bn128). Point encodings (`CoreBuiltin.hs:1783-1830`):

- G1: object with integer fields `x`, `y`; extra fields are ignored. Coordinates are reduced
  modulo the base-field prime (`x = p + 1` reads as 1; negatives wrap). `{"x": 0, "y": 0}` is
  the point at infinity, and infinity is always returned as `{"x": 0,"y": 0}`.
- G2: object with `x`, `y` each a list of integers, the Fq2 coefficients (two for a finite
  point). All-zero coordinates (including `[0]`, `[0, 0]`, `[]`) mean infinity; infinity is
  returned as `{"x": [0],"y": [0]}`.
- A missing or non-integer coordinate, or a group string other than `g1`/`g2`, gives the
  native's type error (`Type error: failed to call native function scalar-mult with
  argument(s) of type(s): string, object, integer`). The group string is compared after
  `T.toLower`, so `"G1"` works.
- Points off the curve: `Point lies outside of elliptic curve` (on-chain: `Point lies outside
  of the elliptic curve.`) (unrecoverable).

### `pairing-check`

- Index: 119 (`CoreZkPairingCheck`).
- Overloads:
  - `(pairing-check g1s:[object] g2s:[object]) -> bool`
- Semantics: zips the two lists (truncating to the shorter) and returns whether the product
  of pairings `e(g1_i, g2_i)` is the identity. `([] [])` is `true`. Every G1 must be on the
  curve; every G2 must be on the twist curve and, unless `FlagDisablePact54` is set, also in
  the prime-order subgroup (`multiply p r == infinity`, `CoreBuiltin.hs:1846-1850`). All
  points are validated, including those dropped by truncation.
- Errors: element not an object or malformed: type error with `list, list`; off-curve or not
  in subgroup: `Point lies outside of elliptic curve`.
- Gas: flat 100 (`TableGasModel.hs:714`), then `Pairing n` with `n = max(len g1s, len g2s)`:
  `3760 * n + 11600` mg for `n > 0`, `100000` mg for `n = 0`
  (`TableGasModel.hs:116-123`), charged before any decoding.
- Special-casing: none (`CoreBuiltin.hs:1832`).

### `scalar-mult`

- Index: 120 (`CoreZKScalarMult`).
- Overloads:
  - `(scalar-mult group:string point:object scalar:integer) -> object`
- Semantics: `scalar * point` in G1 or G2. The scalar is first reduced modulo the group order
  `r = 21888242871839275222246405745257275088548364400416034343698204186575808495617`, so
  negatives give the negated point and `0` gives infinity. G2 input is checked on-curve only
  (no subgroup check).
- Errors: unknown group or malformed point: type error; off-curve point.
- Gas: flat 100 (`TableGasModel.hs:715`); after the group match, `ScalarMult`: G1 360000,
  G2 1450000 (`TableGasModel.hs:111-114`), charged before decoding the point. An unknown
  group charges only the flat cost.
- Special-casing: none (`CoreBuiltin.hs:1854`).

### `point-add`

- Index: 121 (`CoreZkPointAdd`).
- Overloads:
  - `(point-add group:string p1:object p2:object) -> object`
- Semantics: group addition (doubling when `p1 = p2`, identity for infinity).
- Errors: as `scalar-mult`; both points are curve-checked (p1 first).
- Gas: flat 100 (`TableGasModel.hs:716`); after the group match, `PointAdd`: G1 5000,
  G2 30000 (`TableGasModel.hs:106-109`).
- Special-casing: none (`CoreBuiltin.hs:1879`).

### `hash-poseidon`

- Index: 137 (`CoreHashPoseidon`). `poseidon-hash-hack-a-chain` 122
  (`CorePoseidonHashHackachain`) is an older name for the same implementation (`poseidonHash`).
- Overloads:
  - `(hash-poseidon i1:integer ... in:integer) -> integer`, 1 to 8 integers
- Semantics: circom-compatible Poseidon over the BN254 scalar field
  (`crypto/Pact/Core/Crypto/Hash/Poseidon.hs:100`); inputs are reduced modulo
  `r` (so `-1` hashes as `r - 1`); result in `[0, r)`. The call is variadic in syntax only:
  the desugarer wraps all arguments into one list literal, whatever their count
  (`Desugar.hs:176-179`), so the runtime native has arity 1 over a list.
- Errors: 0 or more than 8 arguments, or any non-integer: `Type error: failed to call native
  function hash-poseidon with argument(s) of type(s): list` (unrecoverable).
- Gas: list construction `GConcat (ListConcat n)` = 100 * n (from the desugared list
  literal), flat 124000 (`TableGasModel.hs:717`, `:735`), then `GHashPoseidon n` =
  `50000 * n^2 + 38000 * n` (`TableGasModel.hs:470-471`). Example `(hash-poseidon 1 2)`:
  200 + 124000 + 276000.
- Special-casing: variadic desugaring above. `hash-poseidon` and `hash-keccak256` are removed
  from the native name map when `FlagDisablePact51` is set (`pact/Pact/Core/Environment/Utils.hs:143-148`,
  applied on chain at `pact/Pact/Core/Evaluate.hs:183`); `poseidon-hash-hack-a-chain` is not.
  In the REPL the flag set by `env-exec-config` does not hide them, because each program
  resets the map to the full REPL map (`pact-repl/Pact/Core/Repl/Compile.hs:218`).

### `poseidon-hash-hack-a-chain`

- Index: 122 (`CorePoseidonHashHackachain`).
- Same overloads, semantics, errors (with this name in the type error) and desugaring as
  `hash-poseidon`. Flat gas 124000 (`TableGasModel.hs:717`). Not gated by `FlagDisablePact51`.

### `hash-keccak256`

- Index: 136 (`CoreHashKeccak256`).
- Overloads:
  - `(hash-keccak256 chunks:[string]) -> string`
- Semantics: each string is base64url-decoded (padded or unpadded input both accepted), the
  bytes are concatenated, and the original Keccak-256 (not SHA3-256) digest is returned as
  unpadded base64url (`crypto/Pact/Core/Crypto/Hash/Keccak256.hs`). `[]` and `[""]` both hash
  the empty input: `"xdJGAYb3IzySfn2y3McDwOUAtlPKgic7e_rYBF2FpHA"`. Chunking does not matter:
  `["AQ" "Ag"]` equals `["AQI"]`.
- Errors:
  - bad base64: `Base64URL decode failed: invalid character at offset: 1` (library message;
    on-chain: `Keccak256 Hashing failure: Base64URL decode failed`) (unrecoverable).
  - non-string element: `Type error: failed to call native function hash-keccak256 with
    argument(s) of type(s): integer` (reports the offending element only).
- Gas: flat 1000 (`TableGasModel.hs:734`), then `GHashKeccak` over the UTF-8 byte lengths of
  the encoded strings: `146 * ceil(totalBytes / 100) + 2120 * chunkCount`
  (`TableGasModel.hs:472-478`), charged before decoding. Example `["AQ" "Ag"]`:
  1000 + 146 + 4240.
- Special-casing: none (`CoreBuiltin.hs:1918`). Gated by `FlagDisablePact51` as above.

### `hyperlane-message-id`

- Index: 130 (`CoreHyperlaneMessageId`).
- Overloads:
  - `(hyperlane-message-id msg:object) -> string`
- Semantics: packs `{"version": uint8, "nonce": uint32, "originDomain": uint32, "sender":
  b64url(32 bytes), "destinationDomain": uint32, "recipient": b64url(32 bytes),
  "messageBody": b64url(any)}` big-endian in that order and returns the unpadded base64url
  Keccak-256 of it (`pact/Pact/Crypto/Hyperlane.hs`). Fields are read in that order, so the
  first bad field determines the error. Extra fields ignored.
- Errors (all unrecoverable, prefix `Hyperlane native error: `):
  - missing or wrongly typed field: `Failed to find key in object: messageBody`
  - integer out of range: `Object key version was out of bounds`
  - bad base64: `Invalid base64 encoding on field sender`
  - wrong decoded size: `Incorrect binary data size sender. Expected: 32, but got 1`
  - on-chain forms: `Hyperlane native error: Failed to find key in object: k`, `Object key k
    was out of bounds.`, `Invalid base64 encoding on field: k`, `Incorrect binary data size.
    k. Expected: 32, but got: 1` (`Errors.hs:1378-1396`).
  - type error.
- Gas: flat 2000 (`TableGasModel.hs:727`), then after hashing `GHyperlaneMessageId
  length(id)` = 1 mg per character of the result (43) (`TableGasModel.hs:466`). Decoding
  errors charge only the flat cost.
- Special-casing: none (`CoreBuiltin.hs:1998`).

### `hyperlane-encode-token-message`

- Index: 132 (`CoreHyperlaneEncodeMessage`).
- Overloads:
  - `(hyperlane-encode-token-message tm:object) -> string`
- Semantics: reads `recipient` (b64url string, decoded to raw bytes), `amount` (must be a
  decimal literal; an integer fails as missing), `chainId` (string), and returns unpadded
  base64url of `uint256 amount ‖ uint16 chainId ‖ recipient bytes`. `amount` is converted with
  half-even `round` and no 10^18 scaling (`1.5 -> 2`, `2.5 -> 2`), wrapping modulo 2^256
  (`-1.0` encodes as all `0xff`). `chainId` is parsed by `Text.decimal` at `Word16`: leading
  digits only, trailing junk ignored (`"4abc" -> 4`), overflow wraps (`"70000" -> 4464`); the
  range check in `parseChainId` can never fire (`Hyperlane.hs`).
- Errors (prefix `Hyperlane native error: `): `Failed to find key in object: amount`;
  `Invalid base64 encoding on field recipient`; `Failed to decode chainId: input does not
  start with a digit` (library text; on-chain: `Failed to decode chainId.`); type error.
- Gas: flat 2000 (`TableGasModel.hs:729`), then after encoding
  `GHyperlaneEncodeDecodeTokenMessage length(result)` = 1 mg per character
  (`TableGasModel.hs:467`).
- Special-casing: none (`CoreBuiltin.hs:2008`).

### `hyperlane-decode-token-message`

- Index: 131 (`CoreHyperlaneDecodeMessage`).
- Overloads:
  - `(hyperlane-decode-token-message s:string) -> object`
- Semantics: base64url-decodes `s`, reads `uint256 amount`, `uint16 chainId`, and the rest as
  recipient bytes, which must be the JSON of a guard; returns `{"amount": decimal,
  "chainId": string, "recipient": guard}` with `amount = raw / 10^18` (so encode and decode
  are not inverse: encoding `1000000000000000000.0` decodes to `1.0`).
- Errors (prefix `Hyperlane decode error: `, all unrecoverable):
  - `Failed to base64-decode token message` (on-chain: with trailing `.`)
  - fewer than 34 bytes: `Decoding error: binary decoding failed`
  - recipient not a guard JSON: `Could not parse recipient into a guard`
  - `HyperlaneDecodeErrorInternal` (`Decoding error: <msg>`) requires a `binary` failure whose
    message starts with `TokenMessage`; nothing in the decoder emits one, so it is unreachable.
  - type error.
- Gas: flat 2000 (`TableGasModel.hs:728`), then `GHyperlaneEncodeDecodeTokenMessage
  length(s)` charged before decoding.
- Special-casing: none (`CoreBuiltin.hs:1982`).

### WebAuthn

There is no WebAuthn native. WebAuthn appears only as a key format: a keyset key
`WEBAUTHN-<lowercase hex of a CBOR COSE public key>` with algorithm ES256 (-7) or EdDSA (-8)
(`pact/Pact/Core/Guards.hs:160-201`), checked by `enforceKeyFormats` when
`FlagEnforceKeyFormats` is set (`read-keyset`, keyset definition). Signatures are verified
when the command is validated, outside the evaluator (`pact-request-api/Pact/Core/Command/Crypto.hs`,
`pact-request-api/Pact/Core/Crypto/WebAuthn/Cose/Verify.hs`); keyset enforcement in the
evaluator only checks membership of the already-verified signer keys.

## Misc

### `identity`

- Index: 126 (`CoreIdentity`).
- Overloads:
  - `(identity v:<any pact value>) -> <same>`
- Semantics: returns its argument (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:1664`). Closures are rejected, so it cannot pass a function through.
- Errors: `Type error: failed to call native function identity with argument(s) of type(s): closure` (unrecoverable).
- Gas: flat 100 only.
- Special-casing: none.

### `compose`

- Index: 108 (`CoreCompose`).
- Overloads:
  - `(compose f:(a -> b) g:(b -> c) x:a) -> c`
- Semantics: applies `f` first, then `g` to its result: `(compose (+ 1) (* 2) 3)` is `(* 2 (+ 1 3))` = `8` (`pact/Pact/Core/IR/Eval/CEK/CoreBuiltin.hs:1618`). The first two arguments must be closures; the third may be any value, including a closure, if `f` accepts it.
- Errors: `Type error: failed to call native function compose with argument(s) of type(s): integer, closure, integer` for non-closure functions (unrecoverable). A lambda or defun `f` that returns a closure fails its own result check with `Expected Pact Value, got closure or table reference` (unrecoverable) before `g` runs.
- Gas: flat 100, then whatever applying `f` and `g` costs (natives their flat cost when saturated, lambdas and defuns `GAApplyLam` = `25 * nargs + 50`). No uncons charge.
- Special-casing: none. Partially applied natives work as `f` and `g` without eta-expansion (only `map` eta-expands).
- CEK vs Direct: the Direct evaluator (`pact-repl/Pact/Core/IR/Eval/Direct/CoreBuiltin.hs:1608`) enforces that `f`'s result is a pact value before calling `g` and enforces `g`'s result too; CEK passes `f`'s result to `g` unchecked (`Fn clo2` continuation). Only observable when `f` returns a closure and `g` is a native that accepts closures; the error text is the same `Expected Pact Value, got closure or table reference`.

### `constantly` (desugarer rewrite, not a native)

- Index: none. Every bare occurrence of the name `constantly` is rewritten, before name resolution and even where a local of that name is in scope (`(let ((constantly 5)) constantly)` yields the lambda, so the REPL reports `Evaluation did not reduce to a value`); it is rewritten by the desugarer to the two-argument lambda `(lambda (#constantlyA1 #constantlyA2) #constantlyA1)` (`pact/Pact/Core/IR/Desugar.hs:433`).
- Semantics: `(constantly 1 2)` is `1`; `(map (constantly 0) [1 2])` is `[0 0]` (the partial application is eta-expanded by `map`). Takes exactly one ignored argument; a call with three arguments fails `Attempted to apply a closure to too many arguments`.
- Gas: `GAApplyLam` for a two-argument lambda (100) when saturated.
- Special-casing: desugarer only. It is absent from `pact -b` and from the builtin enumeration, so it has no serialisation index; a module that uses it stores the lambda.

## REPL-only natives

These are the `ReplOnlyBuiltin` constructors (`pact/Pact/Core/Builtin.hs:753-801`). In the
`ReplBuiltin CoreBuiltin` enumeration they follow the 138 core builtins, so the index of each is
`138 + ordinal` (`fromEnum (RBuiltinRepl rb) = maxBound core + 1 + fromEnum rb`,
`pact/Pact/Core/Builtin.hs:877-891`); that is the Word16 the REPL CBOR codec writes for
`ReplCoreBuiltin` (`pact/Pact/Core/Serialise/CBOR_V1.hs:917-924`). A bare `ReplOnlyBuiltin` is
encoded by its own ordinal, without the offset (`CBOR_V1.hs:908-914`).

Shared rules:

- Resolution. Names resolve only in `.repl` sources and the interactive REPL. A `.pact` file is
  resolved against `replCoreBuiltinOnlyMap` (`pact-repl/Pact/Core/Repl/Compile.hs:213-220`), so a
  REPL native there fails as an unknown name: `Cannot find module:  env-data` (two spaces).
  Overload names (`begin-named-tx`, `env-set-gas`, `env-ask-gasmodel`, `expect-failure-match`,
  `reset-pact-state`, `continue-pact-with-rollback`, `continue-pact-rollback-yield`,
  `continue-pact-rollback-yield-object`, `enforce-pact-version-range`, `load-with-env`) are not
  callable by name (`pact/Pact/Core/Builtin.hs:960-973`); they are reached only by arity in
  `pact/Pact/Core/IR/Desugar.hs:187-222`. Their internal name still appears in type errors, e.g.
  `(begin-tx 1)` fails with `Type error: failed to call native function begin-named-tx with
  argument(s) of type(s): integer`.
- Module code. A module defined in a `.repl` source that references a REPL native is rejected at
  load unless `(env-enable-repl-natives true)` ran first
  (`pact-repl/Pact/Core/Repl/Compile.hs:163-173`): `Program encountered an unhandled raised error:
  repl native disallowed in module code. If you want to use this, enable them with
  (env-enable-repl-natives true)`. Only `TLModule` is checked.
- Gas. None. `builtinChargesGas` is `False` for every REPL-only native
  (`pact/Pact/Core/Builtin.hs:806`), and the Direct evaluator skips the flat charge for them
  (`pact-repl/Pact/Core/IR/Eval/Direct/Evaluator.hs:719`). When a REPL native is saturated through
  a partial application the flat charge is attempted unconditionally (`Direct/Evaluator.hs:820-823`)
  but `replNativeGasTable` maps every REPL native to 0 (`pact/Pact/Core/Gas/TableGasModel.hs:739-742`),
  so it only adds a `0mG` gas-log line. Arguments are still costed as ordinary terms
  (`(env-data {})` logs `GConcat (ObjConcat 0)`).
- Evaluator. The `pact` binary (interactive and file mode) runs the Direct evaluator, so the
  primary source is `pact-repl/Pact/Core/IR/Eval/Direct/ReplBuiltin.hs`. The CEK variant
  `pact-repl/Pact/Core/Repl/Runtime/ReplBuiltin.hs` is used by the language server
  (`pact-lsp/Pact/Core/LanguageServer.hs:267`) and the `bigstep` REPL tests; differences are noted
  per entry.
- Recoverability. Errors marked (recoverable) are `UserRecoverableError`s, which `try` catches; in
  the REPL every error aborts the current top-level form either way.
- Absent in 5.4.1 (verified with `pact -b` and by calling them: `Cannot find module:  <name>`):
  `mock-spv`, `env-dynref`, `env-simulate-onchain`, `env-gasprice`, `env-gasrate`, `env-entity`,
  `env-step`, `verify`, `json`, `bench`. `verify-spv` uses `noSPVSupport` in the REPL.

### REPL value printing

Interactive (`pact` with no file; stdin lines are read after a `pact> ` prompt, which therefore
precedes each output when stdin is not a terminal):

- Each top-level result is printed with `show . pretty` (`pact-repl/Pact/Core/Repl.hs:103-104`)
  through the trace logger (`pact-repl/Pact/Core/Repl/Compile.hs:365-367`). A unit result prints
  nothing (`Compile.hs:366`), so `()`, `(print ...)`, `(load ...)`, `(test-capability ...)`,
  `(typecheck ...)` and `(env-set-debug-flag ...)` show only their own side output.
- Rendering: strings quoted (`"s"`); integers plain; decimals keep their scale (`2.50`); `true`,
  `false`; lists space-separated (`[1 "a"]`); objects sorted by key with `,` and no following
  space (`{"a": 1,"b": 2}`); time as a quoted ISO string (`"2020-01-01T00:00:00Z"`); keysets
  `KeySet {keys: [a, b],pred: keys-all}`; module references by name (`lib`); a closure nested in
  a value prints `<#closure>` (only via `print`).
- A top-level expression that yields a closure or a partially applied native (`(lambda (x) x)`,
  `(+ 1)`, `(expect "a" 1)`) fails: `Program encountered an unhandled raised error: Evaluation did
  not reduce to a value` (`pact-repl/Pact/Core/IR/Eval/Direct/Evaluator.hs:132`).
- A bare builtin name (`expect`) prints its markdown documentation rendered with ANSI escapes
  (`Compile.hs:374-377`). A module definition prints `Loaded module lib, hash <hash>`.
- Errors print to stdout and the loop continues:
  `<file>:<line>:<col>: <message>` (line 1-based, column 0-based), then the source lines
  ` N | <text>`, a caret line `   | <spaces>^^^`, then one `  at(<mod.fn.{hash} args>):<file>:<sl>:<sc>-<el>:<ec>`
  line per stack frame (0-based lines), then a blank line (`pact-repl/Pact/Core/Repl/Utils.hs:268-298`).
  The excerpt is cut from the current input, even when the error location lies in code entered
  earlier, so caret and text can disagree.
- Warnings are printed with `replPrintLn` before the value, e.g.
  `Warning: Repl flags not recognized: Bogus` (`Compile.hs:403-411`).
- End of input prints `goodbye`.

File mode (`pact file.repl`, `execScript`, `pact-repl/Pact/Core/Repl.hs:52-78`):

- Top-level results are traces and are not printed unless `-t` is given; with `-t` each prints as
  `<file>:<sl>:<sc>-<el>:<ec>:Trace: <value>` (0-based lines). `print` output and warnings always
  print, bare (`"hello"`), or with `-t` as `<file>:<span>:Print: <value>`.
- On an uncaught error: the rendered error (as above) and then `Load failed`, both on stderr,
  exit code 1 (`pact-repl/Main.hs:140-143`).
- Otherwise, every non-passing recorded test is printed to stdout in execution order as
  `<file>:<sl>:<sc>-<el>:<ec>:<failure message>` (0-based lines; `ReplTestResult` pretty,
  `pact/Pact/Core/Environment/Types.hs:393-395`), then `Load failed` on stderr, exit 1. With no
  failures: `Load successful` on stdout, exit 0 (`Main.hs:144-150`). Because stderr is unbuffered,
  `Load failed` usually appears before the stdout lines on a terminal.
- An IO exception (a `load` of a missing file) is not a Pact error: file mode dies with
  `pact: nosuch.repl: openFile: does not exist (No such file or directory)` plus a GHC backtrace,
  exit 1, no `Load failed`; interactive mode prints `nosuch.repl: openFile: does not exist (No
  such file or directory)` and continues (`Repl.hs:105`).

### Testing

#### `expect`

- Index: 138 (`RExpect`).
- Overloads:
  - `(expect doc:string expected actual) -> string`
- Semantics: the desugarer wraps `expected` and `actual` in `Nullary` thunks when the third
  argument is not already a `Nullary` (`pact/Pact/Core/IR/Desugar.hs:194-195`). The native
  snapshots `EvalState`, forces `actual` first, then `expected`
  (`pact-repl/Pact/Core/IR/Eval/Direct/ReplBuiltin.hs:87-108`; `(expect "x" (print "E") (print
  "A"))` prints `"A"` then `"E"`). The values are compared with Haskell structural `Eq` on
  `PactValue`, not `valEqGassed`: `1` vs `1.0` fails, `1.0` vs `1.00` passes (decimal `Eq` is
  numeric). Pass returns and records `Expect: success <doc>`. Mismatch returns and records
  `FAILURE: <doc> expected: <expected>, received: <actual>` (values rendered as in the REPL). If
  forcing `actual` throws any error, the state snapshot is restored (`put es`, line 105) and it
  returns and records `FAILURE: <doc> evaluation of actual failed with error message:\n<message>`
  (newline before the bare error text, no location). A failed `expect` is not an error: the form
  succeeds and the failure is only recorded. The snapshot covers `EvalState` only (caps, events,
  stack, loaded modules, defpact exec); database writes made before the error persist, and gas
  is not restored.
- Errors:
  - errors while forcing `expected` propagate unchanged and record nothing (only `actual` is
    guarded).
  - `Expected Pact Value, got closure or table reference` (unrecoverable) if `expected` yields a
    closure (`enforcePactValue`, line 93).
  - `FAILURE: expect expression did not return a pact value for comparison` (recoverable) if
    `actual` yields a closure; also recorded as a failure.
  - `Type error: failed to call native function expect with argument(s) of type(s): integer,
    closure, closure` for a non-string `doc`. Passing an explicit `(lambda () ...)` as `actual`
    skips the thunking, so `expected` reaches the native unevaluated-as-value:
    `(expect "a" 1 (lambda () 1))` fails with `... expect with argument(s) of type(s): string,
    integer, closure`; `(expect "a" (lambda () 1) (lambda () 1))` works.
  - Two arguments: `Program encountered an unhandled raised error: Evaluation did not reduce to a
    value` (partial application at top level).
- Gas: none.
- Special-casing: argument thunking in the desugarer, `Desugar.hs:194-195`.
- CEK vs Direct: the CEK variant (`pact-repl/Pact/Core/Repl/Runtime/ReplBuiltin.hs:92-123`)
  distinguishes a recoverable error from `actual`, rendered without the newline
  (`... failed with error message: <message>`, line 114), from other errors (with `\n`, line 121);
  Direct always uses the `\n` form. CEK also records `FAILURE: expect expression did not return a
  pact value for comparison` and raises `evaluation within expect did not return a pact value`
  when `expected` yields a non-value; Direct raises `Expected Pact Value, got closure or table
  reference` without recording.

#### `expect-failure`

- Index: 139 (`RExpectFailure`); `expect-failure-match` 140 (`RExpectFailureMatch`), selected for
  three arguments.
- Overloads:
  - `(expect-failure doc:string expr) -> string`
  - `(expect-failure doc:string expected-msg:string expr) -> string`
- Semantics: with two arguments the desugarer thunks `expr` unless it is already `Nullary`
  (`Desugar.hs:197-198`); with three it calls `expect-failure-match` and thunks the third
  argument, provided the second is not `Nullary` (`Desugar.hs:200-201`). The native snapshots
  `EvalState`, forces `expr`, and on any error (recoverable or not) restores the snapshot and
  returns and records `Expect failure: Success: <doc>`
  (`pact-repl/Pact/Core/IR/Eval/Direct/ReplBuiltin.hs:122-148`). If `expr` returns a value, the
  two-argument form returns and records `FAILURE: <doc>: expected failure, got result`; the
  match form returns and records `FAILURE: <expected-msg>: expected failure, got result: <value>`
  (note: the message names `expected-msg`, not `doc`). The match form succeeds only if
  `expected-msg` is a substring (`T.isInfixOf`, case-sensitive) of the error rendered by
  `renderCompactText` (message only, no location), else returns and records
  `FAILURE: <doc>: expected error message '<expected-msg>', got '<message>'`. The state restore
  does not undo database writes or gas: an `insert` before the failing expression stays in the
  table (verified), while emitted events are rolled back. A `expr` that is already a
  `(lambda () ...)` is applied as given, so it also works.
- Errors: `Type error: failed to call native function expect-failure-match with argument(s) of
  type(s): string, integer, closure` for a non-string match text; analogous `expect-failure`
  type error for a non-string `doc`.
- Gas: none.
- Special-casing: desugar overload and thunking, `Desugar.hs:197-201`.
- CEK vs Direct: same messages; CEK distinguishes recoverable and unrecoverable errors only
  internally (`Runtime/ReplBuiltin.hs:145-186`).

#### `expect-that`

- Index: 141 (`RExpectThat`).
- Overloads:
  - `(expect-that doc:string pred:(a -> bool) value:a) -> string`
- Semantics: no thunking; `value` is evaluated eagerly as an ordinary argument, so an error in it
  propagates before the native runs. `pred` is applied to `value`
  (`pact-repl/Pact/Core/IR/Eval/Direct/ReplBuiltin.hs:110-120`). `true` returns and records
  `Expect-that: success <doc>`; `false` returns and records `FAILURE: Expect-that: Did not
  satisfy condition: <doc>, received: <value>`. No state snapshot is taken.
- Errors:
  - errors raised by `pred` propagate unchanged and record nothing (`(expect-that "a" (lambda
    (x) (enforce false "boom")) 1)` fails with `boom`).
  - `native execution failure, expect-that failed with message: Expect-that: condition did not
    return a boolean` (unrecoverable) when `pred` returns a non-bool or a closure; also records
    `FAILURE: expect-that expression did not return a boolean`.
  - generic `Type error: failed to call native function expect-that ...`.
- Gas: none.
- Special-casing: none.
- CEK vs Direct: CEK (`Runtime/ReplBuiltin.hs:125-143`) catches a recoverable error from `pred`,
  records `FAILURE: Expect-that: condition failed with error: <message>`, and re-raises it;
  Direct records nothing.

### Output

#### `print`

- Index: 142 (`RPrint`).
- Overloads:
  - `(print value) -> unit`
- Semantics: writes the value rendered as in the REPL (strings quoted, closures `<#closure>`,
  unit `()`) on its own line via `replPrintLn'`, then returns unit
  (`pact-repl/Pact/Core/IR/Eval/Direct/ReplBuiltin.hs:57-67`). Printed in both interactive and
  file mode; with `-t` the line is prefixed `<file>:<span>:Print: `.
- Errors: none beyond arity (a partial `print` at top level fails with `Evaluation did not reduce
  to a value`).
- Gas: none.
- Special-casing: none.

#### `env-stackframe`

- Index: 143 (`REnvStackFrame`).
- Overloads:
  - `(env-stackframe) -> [string]`
- Semantics: returns the current call stack, innermost first, each frame as Haskell `show` of
  `StackFrame` (`StackFrame {_sfName = FullyQualifiedName {...}, _sfArgs = [PLiteral (LInteger
  3)], _sfFnType = SFDefun, _sfInfo = FileLocSpanInfo {...}}`)
  (`Direct/ReplBuiltin.hs:202-207`). At top level returns `[]`. Usable inside module code only
  after `env-enable-repl-natives`.
- Errors: arity only (`Attempted to apply a closure to too many arguments`).
- Gas: none.
- Special-casing: none.

### Transactions

#### `begin-tx`

- Index: 150 (`RBeginTx`); `begin-named-tx` 151 (`RBeginNamedTx`), selected for one argument
  (`Desugar.hs:218-219`).
- Overloads:
  - `(begin-tx) -> string`
  - `(begin-tx name:string) -> string`
- Semantics: opens a database transaction in the current mode (Transactional by default) and
  stores `(txid, name)` as the REPL's open transaction (`Direct/ReplBuiltin.hs:306-324`). Returns
  `Begin Tx <txid>` or `Begin Tx <txid> <name>`. Tx ids start at 0 and advance only on commit
  (rollback reuses the id). If a transaction is already open, the mock database returns no id
  (`pact/Pact/Core/Persistence/MockPersistence.hs:149-153`); the REPL's open-transaction record is
  overwritten with nothing (line 323) while the database transaction stays open, so a later
  `commit-tx` commits it and then fails with `tx-function failure Commit Tx`.
- Errors: `tx-function failure Begin Tx` (recoverable) when a transaction is already open;
  `Type error: failed to call native function begin-named-tx with argument(s) of type(s):
  integer`.
- Gas: none.
- Special-casing: arity overload, `Desugar.hs:218-219`.

#### `commit-tx`

- Index: 152 (`RCommitTx`).
- Overloads:
  - `(commit-tx) -> string`
- Semantics: commits the database transaction, then resets the evaluation state with
  `emptyTxState` (`pact-repl/Pact/Core/Repl/Utils.hs:187-198`: keeps the call stack, the recursion
  check and REPL-level defuns; drops loaded-module cache, capabilities and grants from
  `test-capability`, events, defpact exec, namespace), then returns `Commit Tx <txid>` or
  `Commit Tx <txid> <name>` (`Direct/ReplBuiltin.hs:353-364`). The environment (`env-data`,
  `env-sigs`, chain data, gas model) is not reset.
- Errors: `Error during database operation: No Transaction currently in progress, cannot execute
  "commit"` (unrecoverable) with no open transaction; `tx-function failure Commit Tx`
  (recoverable) when the database committed but the REPL had no transaction record (see
  `begin-tx`).
- Gas: none.
- Special-casing: none.

#### `rollback-tx`

- Index: 153 (`RRollbackTx`).
- Overloads:
  - `(rollback-tx) -> string`
- Semantics: restores every table to its state at `begin-tx`, runs `emptyTxState`, returns
  `Rollback Tx <txid>` or `Rollback Tx <txid> <name>` (`Direct/ReplBuiltin.hs:367-378`). The tx id
  is not advanced.
- Errors: `Error during database operation: No Transaction currently in progress, cannot execute
  "rollback"` (unrecoverable); `tx-function failure Rollback Tx` (recoverable).
- Gas: none.
- Special-casing: none.

### Environment

#### `env-data`

- Index: 145 (`REnvData`).
- Overloads:
  - `(env-data data) -> string`
- Semantics: sets the message body read by `read-msg`, `read-integer`, `read-decimal`,
  `read-string`, `read-keyset` and `define-keyset` to `data`, after a round trip through the
  stable JSON encoding to mimic a transaction payload; if the round trip fails, the value is
  stored as given (`Direct/ReplBuiltin.hs:235-243`, `pact/Pact/Core/StableEncoding.hs:76-77`).
  Returns `Setting transaction data`. Observable effects of the round trip: decimals are
  re-normalised (`2.50` reads back as `2.5`); objects shaped like encodings decode as values
  (`{"decimal": "1.5"}` becomes the decimal `1.5`, `{"time": "..."}` a time, any object with a
  `keys` list a keyset, `pred` defaulting to `keys-all` and any string accepted as predicate
  name); integers of any size, times, module references and guards survive. Any value is
  accepted, not just objects; with a non-object body every keyed `read-*` fails.
- Errors: generic type error only for a closure argument.
- Gas: none.
- Special-casing: none.

#### `env-keys`

- Index: 148 (`REnvKeys`).
- Overloads:
  - `(env-keys keys:[string]) -> string`
- Semantics: replaces the signer map with the given keys, each with an empty capability set
  (unscoped signatures) (`Direct/ReplBuiltin.hs:276-282`). Returns `Setting transaction keys`.
- Errors: `Type error: failed to call native function env-keys with argument(s) of type(s):
  integer` (the type of the first non-string element, via `asString`).
- Gas: none.
- Special-casing: none.

#### `env-sigs`

- Index: 149 (`REnvSigs`).
- Overloads:
  - `(env-sigs sigs:[object{key:string, caps:[capability]}]) -> string`
- Semantics: replaces the signer map; each element must be an object with a string `key` and a
  list `caps` of capability tokens; other fields are ignored; duplicate keys keep the last entry
  (`Map.fromList`) (`Direct/ReplBuiltin.hs:284-304`). Returns `Setting transaction
  signatures/caps`.
- Errors: `env-sigs: Expected object with 'key': string, 'caps': [capability]` (recoverable) for
  any malformed element.
- Gas: none.
- Special-casing: none.

#### `env-verifiers`

- Index: 177 (`REnvVerifiers`).
- Overloads:
  - `(env-verifiers verifiers:[object{name:string, caps:[capability]}]) -> string`
- Semantics: replaces the transaction's verifier map (read by `enforce-verifier`), same shape as
  `env-sigs` with `name` instead of `key` (`Direct/ReplBuiltin.hs:547-567`). Returns `Setting
  transaction verifiers/caps`.
- Errors: `native execution failure, env-verifiers failed with message: Expected object with
  'name': string, 'caps': [capability]` (unrecoverable; contrast `env-sigs`).
- Gas: none.
- Special-casing: none.

#### `env-chain-data`

- Index: 144 (`REnvChainData`).
- Overloads:
  - `(env-chain-data data:object) -> string`
- Semantics: updates the public metadata returned by `chain-data`, field by field in key order
  (`Direct/ReplBuiltin.hs:245-274`). Accepted keys and types: `chain-id` string, `sender` string,
  `prev-block-hash` string, `gas-limit` integer, `block-height` integer, `gas-price` decimal
  (an integer is rejected), `block-time` time. Keys not given keep their value. Defaults:
  `{"block-height": 0,"block-time": "1970-01-01T00:00:00Z","chain-id": "","gas-limit": 0,
  "gas-price": 0.0,"prev-block-hash": "","sender": ""}`. Returns `Updated public metadata`. The
  update is all-or-nothing: the environment is written only after every key validated.
- Errors: `envChainData: bad public metadata value for key: <key>` (recoverable) for an unknown
  key or a wrongly typed value.
- Gas: none.
- Special-casing: none.

#### `env-hash`

- Index: 147 (`REnvHash`).
- Overloads:
  - `(env-hash hash:string) -> string`
- Semantics: base64url-unpadded-decodes the argument and sets the transaction hash (seen by
  `tx-hash`, used as the defpact id of a new defpact) to those bytes, any length including empty
  (`Direct/ReplBuiltin.hs:225-233`). Returns `Set tx hash to <hash>`.
- Errors: the base64 decoder's message as a recoverable user error, e.g. `invalid character at
  offset: 0`.
- Gas: none.
- Special-casing: none.

#### `env-events`

- Index: 146 (`REnvEvents`).
- Overloads:
  - `(env-events clear:bool) -> [object{name:string, params:list, module-hash:string}]`
- Semantics: returns the events emitted so far in emission order, each
  `{"module-hash": <hash>,"name": "<module>.<cap>","params": [...]}`, and clears the buffer when
  `clear` is true (`Direct/ReplBuiltin.hs:209-223`). The buffer is also cleared by
  `commit-tx`/`rollback-tx` and restored by a failing `expect`/`expect-failure`.
- Errors: generic type error.
- Gas: none.
- Special-casing: none.

#### `env-exec-config`

- Index: 156 (`REnvExecConfig`).
- Overloads:
  - `(env-exec-config flags:[string]) -> [string]`
- Semantics: replaces the execution flag set with the recognised names and recomputes the native
  name map with `versionedReplNatives` (`Direct/ReplBuiltin.hs:402-419`). Returns the recognised
  flags in argument order. Unknown names are dropped and emit the warning `Warning: Repl flags not
  recognized: <a>, <b>` (`pact/Pact/Core/Environment/Types.hs:218-219`). `[]` clears all flags.
  Flag names are the `ExecutionFlag` constructors minus the `Flag` prefix
  (`Environment/Types.hs:163-192`): `DisableModuleInstall`, `DisableHistoryInTransactionalMode`,
  `AllowReadInLocal`, `DisablePactEvents`, `EnforceKeyFormats`, `RequireKeysetNs`,
  `DisableRuntimeRTC`, `EnableLegacyEventHashes`, `DisablePact51`, `DisablePact52`,
  `DisablePact53`, `DisablePact54`, `DisableReentrancyCheck`, `DisablePact54Fix`. Only
  `DisablePact51` removes natives (`hash-poseidon`, `hash-keccak256`,
  `pact/Pact/Core/Environment/Utils.hs:142-153`). The native map is reset to the full map at the
  start of every interpreted source (`Compile.hs:351`) and restored after a `load`
  (`Compile.hs:252`), so in the interactive REPL a native disabled this way is back on the next
  input line; inside one file it stays disabled for the rest of that file (verified:
  `Cannot find module:  hash-keccak256`).
- Errors: `Type error: failed to call native function env-exec-config ...` for a non-string
  element.
- Gas: none.
- Special-casing: none.

#### `env-namespace-policy`

- Index: 157 (`REnvNamespacePolicy`).
- Overloads:
  - `(env-namespace-policy allow-root:bool manager:(string guard -> bool)) -> string`
- Semantics: installs `SmartNamespacePolicy allow-root <manager>` used by `define-namespace`
  (`Direct/ReplBuiltin.hs:421-434`). `manager` must be a reference to a module `defun` of arity 2,
  written either bare (`lib.mgr`) or applied to no arguments (`(lib.mgr)`); a lambda or partial
  native is rejected by the argument pattern. Returns `Installed namespace policy`.
- Errors:
  - `native execution failure, env-namespace-policy failed with message: Namespace manager
    function has invalid argument length` (unrecoverable) when arity is not 2.
  - `invalid namespace manager function type` (recoverable) when the member is not a defun.
  - `Type error: failed to call native function env-namespace-policy with argument(s) of type(s):
    bool, closure` for any other closure.
- Gas: none.
- Special-casing: none.

#### `env-module-admin`

- Index: 176 (`REnvModuleAdmin`).
- Overloads:
  - `(env-module-admin module:module) -> string`
- Semantics: adds the module to the acquired module-admin set without evaluating its governance
  (`Direct/ReplBuiltin.hs:539-545`). Returns `Acquired module admin for: <module>`. Cleared by
  `emptyTxState`.
- Errors: name resolution of the module reference (`Cannot find module:  <name>`); generic type
  error.
- Gas: none.
- Special-casing: none.

#### `env-enable-repl-natives`

- Index: 175 (`REnvEnableReplNatives`).
- Overloads:
  - `(env-enable-repl-natives enabled:bool) -> string`
- Semantics: toggles whether module code may reference REPL natives (checked when a module is
  loaded, `Compile.hs:163-173`) (`Direct/ReplBuiltin.hs:483-489`). Returns `repl natives enabled`
  or `repl natives disabled`. Has no effect on `.pact` files, which never resolve REPL names.
- Errors: generic type error.
- Gas: none.
- Special-casing: none.

#### `env-set-debug-flag`

- Index: 178 (`REnvSetDebugFlag`).
- Overloads:
  - `(env-set-debug-flag flag:string) -> unit`
- Semantics: the stripped argument is one of `lexer`, `parser`, `desugar`, `all`, `none`; each
  call toggles the named flags (symmetric difference with the current set), `none` clears all
  (`Direct/ReplBuiltin.hs:327-351`). Traces `set debug flags to [lexer]` (rendered list of the
  new set), visible interactively or with `-t`, and returns unit. Active flags dump the lexer,
  parser or desugar output of each later input (`----------- Lexer output -----------------`
  and so on, `pact-repl/Pact/Core/Repl/Utils.hs:346-366`).
- Errors: `native execution failure, env-set-debug-flag failed with message: unrecognized flag in
  env-set-debug: <flag>` (unrecoverable).
- Gas: none.
- Special-casing: none.

#### `sig-keyset`

- Index: 154 (`RSigKeyset`).
- Overloads:
  - `(sig-keyset) -> keyset`
- Semantics: returns a `keys-all` keyset of every current signer key, ignoring their capability
  lists (`Direct/ReplBuiltin.hs:380-385`). With no signers: `KeySet {keys: [],pred: keys-all}`.
- Errors: arity only.
- Gas: none.
- Special-casing: none.

#### `test-capability`

- Index: 155 (`RTestCapability`).
- Overloads:
  - `(test-capability cap:capability) -> unit`
- Semantics: acquires the capability as `with-capability` would (evaluating the defcap body,
  `TestCapEval` mode) with a unit body, and leaves the grant in place for the rest of the
  transaction; `commit-tx`/`rollback-tx` drop it (`Direct/ReplBuiltin.hs:388-400`). Unlike
  `with-capability` it is allowed at top level without a module frame. For any defcap whose meta
  is not `Unmanaged` it first installs the capability as if signed
  (`installCap ... False`), so a managed capability works once per transaction and an `@event`
  capability fails (its meta is not `Unmanaged`, but it is not installable). Returns unit, so the
  interactive REPL prints nothing. No event was observed for a managed capability.
- Errors:
  - `Capability already installed: (lib.MG 1)` (unrecoverable) on a second call for the same
    managed capability in one transaction.
  - `Install capability error: capability is not managed and cannot be installed: lib.EV`
    (unrecoverable) for an `@event` capability.
  - any error raised by the defcap body.
- Gas: none for the native; the defcap body is costed normally.
- Special-casing: none.

### Gas

These manipulate the REPL gas meter. The REPL starts with `freeGasModel`
(`pact/Pact/Core/Gas/Types.hs:475-482`): native table 0, every config constant 1 mg, no limit.
Gas is counted only while a limit is set (`pact/Pact/Core/Gas/Utils.hs:29-49`), under any model.

#### `env-gas`

- Index: 158 (`REnvGas`); `env-set-gas` 159 (`REnvGasSet`), selected for one argument
  (`Desugar.hs:214-215`).
- Overloads:
  - `(env-gas) -> integer`
  - `(env-gas gas:integer) -> string`
- Semantics: without argument returns consumed milligas converted to gas, rounded up
  (`milliGasToGas`, `pact/Pact/Core/Gas/Types.hs:194-198`; 2500 mg reads as 3). With an argument
  sets the counter to `gas * 1000` mg and returns `Set gas to <gas>`
  (`Direct/ReplBuiltin.hs:436-444`). Negative input saturates to 0 (`SatWord`) but the message
  echoes the input (`Set gas to -5`).
- Errors: two or more arguments: `Attempted to apply a closure to too many arguments`.
- Gas: none.
- Special-casing: arity overload, `Desugar.hs:214-215`.

#### `env-milligas`

- Index: 160 (`REnvMilliGas`).
- Overloads:
  - `(env-milligas) -> integer`
- Semantics: returns the consumed milligas (`Direct/ReplBuiltin.hs:446-450`). There is no
  one-argument overload: `(env-milligas 5)` fails with `Attempted to apply a closure to too many
  arguments`; use `env-set-milligas`.
- Errors: as above.
- Gas: none.
- Special-casing: none.

#### `env-set-milligas`

- Index: 161 (`REnvSetMilliGas`).
- Overloads:
  - `(env-set-milligas milligas:integer) -> string`
- Semantics: sets the consumed milligas counter; returns `Set milligas to<n>` with no space
  (`Direct/ReplBuiltin.hs:453`; verified `"Set milligas to5"`).
- Errors: generic type error.
- Gas: none.
- Special-casing: none.
- CEK vs Direct: CEK returns `Set milligas to <n>` with a space
  (`pact-repl/Pact/Core/Repl/Runtime/ReplBuiltin.hs:476`).

#### `env-gaslimit`

- Index: 162 (`REnvGasLimit`).
- Overloads:
  - `(env-gaslimit limit:integer) -> string`
- Semantics: sets the current model's limit to `limit * 1000` mg (`Direct/ReplBuiltin.hs:456-461`).
  Returns `Set gas limit to <limit>`. Negative input saturates to 0. Exceeding it raises
  `Gas limit "<limit>"exceeded: <gas used>` (no space before `exceeded`).
- Errors: generic type error.
- Gas: none.
- Special-casing: none.

#### `env-gaslog`

- Index: 163 (`REnvGasLog`).
- Overloads:
  - `(env-gaslog) -> [string]`
- Semantics: the first call enables logging and returns `["Enabled gas log"]`. Later calls return
  the entries recorded since the previous call and clear them; the counter is not reset
  (`Direct/ReplBuiltin.hs:463-481`). The first element is `TOTAL: <n>mG` (sum of listed entries);
  each following element, oldest first, is `<GasArgs> <file>:<sl>:<sc>-<el>:<ec>: <n>mG`
  (`pact-repl/Pact/Core/Repl/Utils.hs:300-303`), e.g. `GIntegerOpCost PrimOpAdd 1 2
  (interactive):0:0-0:7: 30mG`, lines 0-based. Entries are recorded only while a limit is set.
- Errors: arity only.
- Gas: none.
- Special-casing: none.

#### `env-gasmodel`

- Index: 164 (`REnvGasModel`); `env-ask-gasmodel` 165 (`REnvAskGasModel`), selected for zero
  arguments (`Desugar.hs:216-217`).
- Overloads:
  - `(env-gasmodel) -> string`
  - `(env-gasmodel model:string) -> string`
- Semantics: without argument returns `Current gas model is '<name>': <desc>`, initially
  `Current gas model is 'freeGasModel': free gas model`. With `"table"` installs
  `replTableGasModel` keeping the current limit and returns `Set gas model to table-based cost
  model` (`Direct/ReplBuiltin.hs:491-504`); `table` is the only accepted name.
- Errors: any other name: `Type error: failed to call native function env-gasmodel with
  argument(s) of type(s): string`.
- Gas: none.
- Special-casing: arity overload, `Desugar.hs:216-217`.

### Defpacts

#### `continue-pact`

- Index: 166 (`RContinuePact`); `continue-pact-with-rollback` 167, `continue-pact-rollback-yield`
  168, `continue-pact-rollback-yield-object` 169, selected for 2, 3, 4 arguments
  (`Desugar.hs:206-213`).
- Overloads:
  - `(continue-pact step:integer) -> <step result>`
  - `(continue-pact step:integer rollback:bool) -> <step result>`
  - `(continue-pact step:integer rollback:bool pact-id:string) -> <step result>`
  - `(continue-pact step:integer rollback:bool pact-id:string yield:object) -> <step result>`
- Semantics: resumes a defpact at `step` (`Direct/ReplBuiltin.hs:150-179`). The pact id is
  `pact-id` if given, else the id of the in-memory defpact exec left by the previous step. The
  resume data is: `yield` if given (keeping the provenance of the exec's previous yield, source
  chain dropped), else the exec's previous yield. It clears the in-memory exec, sets the step in
  the environment, runs the step through `resumePact` (which checks the stored pact state),
  clears the environment step even on error, and returns the step's value. Rollback steps run
  the rollback expression. After `commit-tx` the in-memory exec is gone, so `pact-id` is needed.
- Errors:
  - `No defpact id or execution environment supplied` (unrecoverable): no exec and no `pact-id`.
  - `Requested defpact already completed:  defpact id:<id>` (two spaces).
  - `DefPactStep does not match defpact properties: requested: 5 step count:3`.
  - `No previous defpact execution found for defpact id:  <id>` (two spaces).
  - other defpact resume errors (`Step mismatch ...`, `Rollback mismatch ...`, yield
    provenance) as produced by the evaluator.
  - type errors name the selected overload, e.g. `continue-pact-with-rollback`.
- Gas: none for the native; the step body is costed normally.
- Special-casing: arity overloads, `Desugar.hs:206-213`.

#### `pact-state`

- Index: 170 (`RPactState`); `reset-pact-state` 171 (`RResetPactState`), selected for one
  argument (`Desugar.hs:203-204`).
- Overloads:
  - `(pact-state) -> object{pactId:string, step:integer, yield:object|bool}`
  - `(pact-state clear:bool) -> object{...}`
- Semantics: returns `{"pactId": <id>,"step": <n>,"yield": <object or false>}` for the in-memory
  defpact exec, `yield` being `false` when the step did not yield; with `true` it then clears the
  exec (`Direct/ReplBuiltin.hs:181-200`). The exec persists after the last step or a rollback
  until cleared or until `commit-tx`/`rollback-tx`.
- Errors: `pact-state: no pact exec in context` (recoverable); `Type error: failed to call native
  function reset-pact-state with argument(s) of type(s): integer`.
- Gas: none.
- Special-casing: arity overload, `Desugar.hs:203-204`.

### Versions

#### `pact-version`

- Index: 172 (`RPactVersion`).
- Overloads:
  - `(pact-version) -> string`
- Semantics: returns the build version, `"5.4.1"` (`Direct/ReplBuiltin.hs:511-516`).
- Errors: arity only.
- Gas: none.
- Special-casing: none.

#### `enforce-pact-version`

- Index: 173 (`REnforcePactVersionMin`); `enforce-pact-version-range` 174
  (`REnforcePactVersionRange`), selected for two arguments (`Desugar.hs:220-221`).
- Overloads:
  - `(enforce-pact-version min:string) -> bool`
  - `(enforce-pact-version min:string max:string) -> bool`
- Semantics: parses each bound as dot-separated decimal integers (attoparsec `decimal `sepBy`
  char '.'`, whole input) and compares with Haskell `Version` ordering (lexicographic on the
  component list, so `5.4` < `5.4.0`); returns `true` when `min <= 5.4.1` and, if given,
  `5.4.1 <= max`, both inclusive (`Direct/ReplBuiltin.hs:519-537`).
- Errors (unrecoverable):
  - `Enforce pact-version failed: Current Version: 5.4.1 Minimum Version: 6.0 ` (trailing space
    from the empty maximum part).
  - `Enforce pact-version failed: Current Version: 5.4.1 Minimum Version: 4.0 Maximum Version: 5.0`.
  - `Enforce pact-version failed: Could not parse a.b, expect list of dot-separated integers`.
- Gas: none.
- Special-casing: arity overload, `Desugar.hs:220-221`.
- Edge cases (verified): `""` parses as the empty version and passes any minimum check;
  `"5.4.1.0"` is above `5.4.1` and fails as a minimum; `(enforce-pact-version "5.4" "5.4.0")`
  fails because `5.4.1 > 5.4.0`.

### Loading

#### `load`

- Index: 179 (`RLoad`); `load-with-env` 180 (`RLoadWithEnv`), selected for two arguments
  (`Desugar.hs:192-193`).
- Overloads:
  - `(load path:string) -> unit`
  - `(load path:string reset:bool) -> unit`
- Semantics: traces `Loading <path>...`, then reads and interprets the file
  (`Direct/ReplBuiltin.hs:569-579`, `pact-repl/Pact/Core/Repl/Compile.hs:226-254`). A relative
  path is resolved against the directory of the file currently being run (unchanged when run
  interactively or from a file in the working directory, `Compile.hs:256-263`). A `.pact` file
  resolves only core natives and starts with empty top-level bindings; a `.repl` file sees REPL
  natives. Values inside the loaded file are traced like top-level values. Environment changes
  made by the loaded file (`env-data`, signers, flags, gas model) persist afterwards; the native
  map is restored. With `reset` true, before loading it replaces the evaluation state and the
  whole environment with fresh defaults: new empty in-memory database, `freeGasModel`, empty
  data and signers (verified: modules loaded earlier are gone, `read-msg` returns `{}`). Test
  results recorded so far are kept either way. Returns unit.
- Errors: errors inside the file propagate with that file's location and excerpt. A missing file
  is an IO exception, not a Pact error (see REPL value printing). `Type error: failed to call
  native function load-with-env with argument(s) of type(s): string, integer`.
- Gas: none for the native; the loaded code is costed normally under whatever model is active.
- Special-casing: arity overload, `Desugar.hs:192-193`.

#### `typecheck`

- Index: 181 (`RTypecheck`).
- Overloads:
  - `(typecheck module:string) -> unit`
- Semantics: parses the module name, runs the static type checker over the loaded module
  (`Direct/ReplBuiltin.hs:581-592`), traces `Typechecking successful for module <name>` and
  returns unit.
- Errors:
  - `native execution failure, typecheck failed with message: invalid module name format`.
  - `Cannot find module: <name>` (one space) for an unknown module.
  - `static typechecking failed for <module>` followed by a newline and the checker's report
    (`TypecheckingFailure`, `pact/Pact/Core/Errors.hs:956`).
- Gas: none.
- Special-casing: none.
- CEK vs Direct: CEK raises the report as `Program encountered an unhandled raised error:
  <report>` (`pact-repl/Pact/Core/Repl/Runtime/ReplBuiltin.hs:616`).

## Appendix: on-chain error text

The messages elsewhere in this document are the REPL rendering, the `Pretty`
instances at `pact/Pact/Core/Errors.hs:756` (`EvalError`) and `:1023`
(`UserRecoverableError`). Command results do not use them. A failed
transaction's result carries a `PactOnChainError`
(`pact/Pact/Core/Errors.hs:1901`) built by `pactErrorToOnChainError`
(`:1927`). It is called by chainweb-node (`src/Chainweb/Pact/Types.hs:1246,1250`,
`src/Chainweb/Pact/PactService.hs:870-957`) and by the pact request server
(`pact-request-api/Pact/Core/Command/Server.hs:350`). Its JSON has four fields
(`:1914-1918`):

- `callStack`: always `[]`.
- `type`: `SyntaxError` for lexer and parser errors, `TxFailure` for
  `UserRecoverableError`, `EvalError` for everything else (`:1934-1941`).
- `message`: the bounded text described here.
- `info`: the error's location.

The type, the message and the location are consensus data. The source
comments say any change to the text forks replay (`:1296-1298`, `:1406-1411`).

`message` comes from `pactErrorToBoundedText` (`:1870`). It dispatches to
`evalErrorToBoundedText` (`:1412`), `userRecoverableErrorToBoundedText`
(`:1669`), `desugarErrorToBoundedText` (`:1703`),
`parseErrorToBoundedText` (`:1784`) and `lexerErrorToBoundedText` (`:1799`).
A verifier error passes its text through unchanged. The rules for building
the text (Note [Bounded Text Errors], `:1265-1291`):

- Pieces are joined with single spaces by `thsep` (`:1812`). Empty pieces
  still get a space on each side, which explains the doubled and trailing
  spaces in some templates below.
- `concatBounded` (`:1851`) and `ensureBound` (`:1293`) cut the result to its
  first 256 characters (`Text` code points, not bytes). `UserEnforceError`
  text is not joined, only cut to 256.
- User-controlled pieces are shortened first by `abbrevText n` (`:1840`): a
  piece longer than n code points becomes its first n code points followed
  by `...`.
- Values are never printed. Where the REPL shows a value, the on-chain text
  shows its type name (`renderPvAsArgType`) or nothing.

Placeholders:

- `<qn>`: `renderQualName`, i.e. `ns.module.name` or `module.name`
  (`pact/Pact/Core/Names.hs:160`). `tFqn` renders a fully qualified name the
  same way, without its hash.
- `<fqn+hash>`: `renderFullyQualName`, i.e. `ns.module.name.{hash}`
  (`pact/Pact/Core/Names.hs:373`).
- `<mod>`: `renderModuleName`, i.e. `ns.module`.
- `<table>`: `renderTableName`, i.e. `module_table` with the namespace in the
  module part (`pact/Pact/Core/Names.hs:557`).
- `<dpid>`: the defpact id cut to 20 (`tDpId`).
- `<key>`: a row key cut to 10 (`abbrevRowKey`).
- `<type>`: an argument type name (`integer`, `decimal`, `bool`, `string`,
  `guard`, `time`, `unit`, `list`, `object`, `table`, `closure`, `modref`,
  `cap-token`) (`pact/Pact/Core/Errors.hs:463`).
- `<int>`, `<bool>`: Haskell `show` (`True`/`False` for booleans).
- `<native>`: the native's `coreBuiltinToText` name.
- `<n>`: a gas amount in whole gas.

Each bullet below gives the constructor, the line of its bounded case, the
on-chain template, and then either "REPL: same" or the REPL text. Templates
are exact apart from the placeholders.

### EvalError (unrecoverable, `type` `EvalError`)

- `ArrayOutOfBoundsException` (`:1414`): `Array index out of bounds. Length: <int>, Index: <int>`. REPL: `Array index out of bounds. Length (<int>), Index (<int>)`.
- `ArithmeticException` (`:1420`): `Arithmetic exception: <msg>`. REPL: same.
- `EnumerationError` (`:1422`): `Enumeration error: <msg>`. REPL: same.
- `DecodeError` (`:1424`): `Decoding error: <msg>`. REPL: same.
- `FloatingPointError` (`:1426`): `Floating point error: <msg>`. REPL: same.
- `GasExceeded` (`:1428`): `Gas limit "<n>"exceeded: <n>`. REPL: same.
- `InvariantFailure` (`:1430`): `Execution Invariant error, please report this to the Pact team @kadena: <invariant>`, with `<invariant>` from the invariant list below. REPL: `Fatal execution error, invariant violated: <pretty invariant>`.
- `NativeArgumentsError` (`:1434`): `Type error: failed to call native function <native>, with argument(s) of type(s): <type>, <type>`. Note the comma after the name. REPL: the same without that comma.
- `EvalError` (`:1438`): `Program encountered an unhandled error: <msg>`. REPL: `Program encountered an unhandled raised error: <msg>`.
- `YieldOutsideDefPact` (`:1440`): `Failed to yield a value outside of a running defpact execution.` REPL: `Try to yield a value outside a running defpact execution`.
- `NoActiveDefPactExec` (`:1442`): `No active defpact execution found in the environment.` REPL: `No active defpact execution in the environment`.
- `NoYieldInDefPactStep` (`:1444`): `No yield value found from the previous defpact step. Current step: <int> defpact id: <id>`. The id here is not shortened. REPL: `No yield value found from previous pact step. Current step: <int> defpact Id: <id>`.
- `InvalidDefPactStepSupplied` (`:1446`): `Step does not match defpact properties: Requested: <int> Step count: <int>`. REPL: `DefPactStep does not match defpact properties: requested: <int> step count:<int>`.
- `DefPactIdMismatch` (`:1451`): `Requested defpact id: <dpid> does not match context defpact id: <dpid>`. REPL: same wording with the ids in full.
- `CCDefPactContinuationError` (`:1456`): `Cross-chain defpact continuation error: defpact id: <dpid>`. REPL: `Crosschain defpact continuation error: defpact id:<step>`, which prints the step number, not the id.
- `NestedDefPactParentRollbackMismatch` (`:1461`): `Nested defpact execution failed for defpact id: <dpid> Parameter mismatch. Rollback: <bool> Parent rollback: <bool>`. REPL: `Nested defpact execution failed, parameter mismatch: defpact id: <id> Rollback: <bool> Parent rollback:<bool>`.
- `NestedDefPactParentStepCountMismatch` (`:1468`): `Nested defpact execution failed for defpact id: <dpid> Parameter mismatch. Step count: <int> Parent step count: <int>`. REPL: `Nested defpact execution failed, parameter mismatch: PactId: <id> step count: <int> Parent step count: <int>`.
- `NoPreviousDefPactExecutionFound` (`:1475`): `No previous defpact execution found for defpact id:  <dpid>` (two spaces, from a trailing space in the literal). REPL: the same two spaces, id in full.
- `DefPactAlreadyCompleted` (`:1477`): `Requested defpact execution already completed for defpact id: <dpid>`. REPL: `Requested defpact already completed:  defpact id:<id>`.
- `NestedDefPactNeverStarted` (`:1479`): `Requested nested defpact execution never started for defpact id: <dpid>`. REPL: `Requested nested defpact never started: defpact id: <id>`.
- `NestedDefPactDoubleExecution` (`:1481`): `Requested nested defpact double execution failed for defpact id: <dpid>`. REPL: `Requested nested defpact double execution: defpact id: <id>`.
- `MultipleOrNestedDefPactExecFound` (`:1483`): `Another defpact execution context is already running in the environment for defpact id: <dpid>`. REPL: `defpact execution context already in the environment:  defpact id: <id>`.
- `DefPactStepHasNoRollback` (`:1485`): `Step has no rollback in defpact id: <dpid>`. REPL: `Step has no rollback: defpact id: <id>`.
- `DefPactStepNotInEnvironment` (`:1487`): `No defpact step found in the environment.` REPL: `No DefPactStep in the environment`.
- `NoDefPactIdAndExecEnvSupplied` (`:1488`): `No defpact id or execution environment supplied.` REPL: the same without the final period.
- `DefPactRollbackMismatch` (`:1489`): `Rollback mismatch in defpact step and defpact execution environment for defpact id: <dpid> Step rollback: <bool> Execution environment rollback: <bool>`. REPL: `Rollback mismatch in DefPactStep and defpact execution environment: defpact id: <id> step rollback: <bool> DefPactExec rollback: <bool>`.
- `DefPactStepMismatch` (`:1494`): `Step mismatch in DefPactStep and defpact execution environment for defpact id: <dpid> Step: <int> Execution environment step: <int>`. The last number is the stored step + 1. REPL: `Step mismatch in DefPactStep and defpact execution environment: defpact id: <id> step: <int> DefPactExec step: <int>`.
- `EnforcePactVersionFailure` (`:1499`): `Enforcement of Pact version failed. Current version: <v> Minimum version: <v> Maximum version: <v>`. Without a maximum the text ends `Minimum version: <v> ` with a trailing space. REPL: `Enforce pact-version failed: Current Version: <v> Minimum Version: <v>`, optionally followed by ` Maximum Version: <v>`.
- `EnforcePactVersionParseFailure` (`:1505`): `Enforcement of Pact version failed: Could not parse <str> , expect a list of dot-separated integers.` REPL: `Enforce pact-version failed: Could not parse <str>, expect list of dot-separated integers`.
- `InvalidManagedCap` (`:1509`): `Install capability failed. Capability is not declared as a managed capability and cannot be installed. <qn>`. REPL: `Install capability error: capability is not managed and cannot be installed: <qn>`.
- `CapNotInstalled` (`:1511`): `Managed capability <qn> was not installed. Check the sigs field or the arguments to verify that the capability is specified correctly.` The arguments are omitted. REPL: `Managed capability not installed: (<qn> <args>)`.
- `CapAlreadyInstalled` (`:1517`): `Capability <qn> already installed.` REPL: `Capability already installed: (<qn> <args>)`.
- `ModuleMemberDoesNotExist` (`:1521`): `Module member does not exist: <qn>`. REPL: `Module member does not exist <fqn+hash>`.
- `NoSuchKeySet` (`:1523`): `Cannot find keyset in the database: <ksn>`, where `<ksn>` is `ns.name` or `name` with no quote. REPL: `Cannot find keyset in database: '<ksn>`.
- `CannotUpgradeInterface` (`:1525`): `Interface cannot be upgraded: <mod>`. REPL: same.
- `DbOpFailure` (`:1527`): `Error during database operation: <dberror>`, with `<dberror>` from the DbOpError list below. REPL: the same prefix with the REPL DbOpError text.
- `DynNameIsNotModRef` (`:1529`): `Attempt to use <name, cut to 25> as a dynamic name failed because it is not a valid modref.` REPL: `Attempted to use <name> as dynamic name, but it is not a modref`.
- `ModuleDoesNotExist` (`:1531`): `Cannot find module: <mod>`. REPL: same. The REPL also uses this for unbound bare names, with two spaces (`Cannot find module:  foo`).
- `ExpectedModule` (`:1533`): `Expected module, found interface: <mod>`. REPL: same.
- `HashNotBlessed` (`:1535`): `Execution aborted, hash not blessed for module: <mod> with hash <hash>`. REPL: `Execution aborted, hash not blessed for module <mod>: <hash>`.
- `CannotApplyPartialClosure` (`:1541`): `Failed to apply a partial closure outside of the native callsite.` REPL: `Attempted to apply a closure outside of native callsite`.
- `ClosureAppliedToTooManyArgs` (`:1543`): `Failed to apply a function or closure because there were too many arguments.` REPL: `Attempted to apply a closure to too many arguments`.
- `FormIllegalWithinDefcap` (`:1545`): `Form not allowed within a defcap declaration. <form>`. REPL: `Form illegal within defcap <form>`.
- `RunTimeTypecheckFailure` (`:1547`): `Type check failed. The argument is  <type> but the expected type is  <type>` (two spaces before each type). The expected type is shortened to its argument-type name (`typeToArgTypeError`, `:449`; `TyAny` renders `object`). REPL: `Runtime typecheck failure, argument is <type> , but expected type <full type>`.
- `NativeIsTopLevelOnly` (`:1553`): `Top-level call used in module: <native>`. REPL: `Top-level call used in module <native>`.
- `EventDoesNotMatchModule` (`:1555`): `Emitted event does not match module: <mod>`. REPL: same.
- `InvalidEventCap` (`:1557`): `Invalid event capability: <qn>`. REPL: `Invalid event capability <fqn+hash>`.
- `NestedDefpactsNotAdvanced` (`:1559`): `Nested defpact execution failed to advanced for defpact id: <dpid>`. REPL: `Nested defpact not advanced <id>`.
- `ExpectedPactValue` (`:1561`): `Expected a Pact value, but got a closure or table reference.` REPL: `Expected Pact Value, got closure or table reference`.
- `NotInDefPactExecution` (`:1563`): `Attempt to fetch defpact data failed because there's no defpact currently being executed.` REPL: `Attempted to fetch defpact data, but currently not within defpact execution`.
- `RootNamespaceInstallError` (`:1565`): `Namespace installation failed. Cannot install modules in the root namespace.` REPL: `Namespace installation error: cannot install in root namespace`.
- `PointNotOnCurve` (`:1567`): `Point lies outside of the elliptic curve.` REPL: `Point lies outside of elliptic curve`.
- `YieldProvenanceDoesNotMatch` (`:1569`): `Yield provenance does not match, received: Provenance <chain, cut to 10> <hash, cut to 20> , expected: Provenance <chain> <hash> Provenance ...`. Each expected provenance follows, space-separated (`renderProvenance`, `:1862`). REPL: `Yield provenance does not match, received (Provenance <chain> <hash>), expected [...]`.
- `MismatchingKeysetNamespace` (`:1575`): `Defining keyset failed because of a namespace mismatch. Expected namespace: <ns, cut to 10>`. REPL: `Error defining keyset, namespace mismatch, expected <ns>`.
- `RuntimeRecursionDetected` (`:1578`): `Recursion detected by the runtime in function: <qn>`. REPL: `Recursion detected by the runtime. Recursing in function: <qn>`.
- `SPVVerificationFailure` (`:1580`): `SPV verification failure: <msg>`. REPL: same.
- `ExpectedBoolValue` (`:1582`): `Expected Boolean value, but got: <type>`. REPL: `expected bool value, got <value>`.
- `UserGuardMustBeADefun` (`:1586`): `User guard closure <qn> must be in a defun declaration, but got: <defkind>`. REPL: `User guard closure <qn> must be defun, got<defkind>` (no space before the kind).
- `WriteValueDidNotMatchSchema` (`:1592`): `Insert failed because of a schema mismatch with <schema qn>`. This text is used for write and update too, and neither object is printed. REPL: `Attempted insert failed due to schema mismatch. Expected: <schema object>, received <row object>`.
- `ObjectIsMissingField` (`:1595`): `Key <field, cut to 10> not found in object.` REPL: `Key "<field>" not found in object: <object>`.
- `NativeExecutionError` (`:1600`): `Native execution failed for <native> with the message: <msg>`. REPL: `native execution failure, <native> failed with message: <msg>`.
- `ExpectedStringValue` (`:1605`): `Expected string value, but got: <type>`. REPL: `expected string value, got: <value>`.
- `ExpectedCapToken` (`:1608`): `Expected capability token value, but got: <type>`. REPL: `expected capability token value, got: <value>`.
- `InvalidKeysetFormat` (`:1610`): `Invalid keyset format. Check that keys have the right length and signature scheme.` REPL: `Invalid keyset format: <keyset>`.
- `InvalidKeysetNameFormat` (`:1612`): `Invalid keyset name format: <name, cut to 20>`. REPL: the same with the name in full.
- `CannotDefineKeysetOutsideNamespace` (`:1614`): `Cannot define keyset outside of a namespace.` REPL: the same without the period.
- `NamespaceNotFound` (`:1616`): `Namespace not found: <ns, cut to 10>`. REPL: the same with the name in full.
- `ContinuationError` (`:1618`): `Continuation error: <msg>`. REPL: `Continuation Error: <msg>`.
- `OperationIsLocalOnly` (`:1620`): `Operation only permitted in local execution mode: <native>`. REPL: same.
- `CannotApplyValueToNonClosure` (`:1622`): `Cannot apply value to a non-closure.` REPL: `Cannot apply value to non-closure`.
- `InvalidCustomKeysetPredicate` (`:1624`): `Invalid custom predicate for keyset: <pred, cut to 20>`. REPL: `Invalid custom predicate for keyset <pred>`.
- `HyperlaneError` (`:1626`): `Hyperlane native error: <hyperlane>`. REPL: the same prefix with the REPL text from the Hyperlane list below.
- `HyperlaneDecodeError` (`:1628`): `Hyperlane decode error: <decode>`. REPL: likewise.
- `ModuleAdminNotAcquired` (`:1630`): `Module admin is necessary for operation but has not been acquired: <mod>`. REPL: `Module admin necessary for operation but has not been acquired:<mod>` (no space).
- `UnknownException` (`:1634`): `Unknown exception`, with the Haskell exception text dropped. This is what `(mod x 0)` produces on chain. REPL: `Unknown exception: <msg>`, though the REPL binary prints the bare Haskell message instead.
- `InvalidNumArgs` (`:1636`): `Incorrect number of arguments (<actual>) for <kind> supplied; expected <expected>`, where `<kind>` is `lambda`, `user function <qn>` or `native function <native>`. REPL: `Incorrect number of arguments (<actual>) for <kind> supplied; expected (<expected>)`.
- `EntityNotAllowedInDefPact` (`:1649`): `Pact 5 does not support entity expressions in defpact <qn>.  Please ensure your defpact steps have the correct number of expressions` (two spaces). REPL: the same with one space.
- `Keccak256Error` (`:1653`): `Keccak256 Hashing failure: Base64URL decode failed`, with the library message dropped. REPL: `Base64URL decode failed: <msg>`.
- `TypecheckingFailure` (`:1659`): `static typechecking failed for <mod> ` followed by a newline and the report. This is REPL-only in practice. REPL: the same, without the space before the newline.

### UserRecoverableError (recoverable, `type` `TxFailure`)

- `UserEnforceError` (`:1671`): the user's message as given, cut to 256. REPL: same, uncut.
- `OneShotCapAlreadyUsed` (`:1672`): `Managed capabilities can only be used once.` REPL: `One-shot managed capability used more than once`.
- `CapabilityNotGranted` (`:1673`): `The required capability has not been granted: <qn>`. The arguments are omitted. REPL: `require-capability: not granted: (<qn> <args>)`.
- `NoSuchObjectInDb` (`:1676`): `No value found in table <table> for key: <key>`. REPL: the same with the key in full.
- `KeysetPredicateFailure` (`:1682`): `Keyset failure ( <pred> ):  <k1>, <k2>`. Note the spaces inside the parentheses and the two spaces after the colon. Each key is cut to 10 code points plus `...`, the keys are in set order, and `<pred>` is `keys-all`, `keys-any`, `keys-2` or the custom predicate's name. With no keys the text ends `):` followed by one space. REPL: `Keyset failure (<pred>): [<first 8 of k1>..., ...]`.
- `CapabilityPactGuardInvalidPactId` (`:1687`): `Pact guard failed because of an invalid pact id. Expected: <dpid>, but got: <dpid>`. REPL: `Capability pact guard failed: invalid pact id, expected <id> got <id>`.
- `EnvReadFunctionFailure` (`:1693`): `<native> failed. Invalid format or missing key.` REPL: `<native> failure`.
- `VerifierFailure` (`:1695`): `Verifier <name> failed with the message: <msg>`. REPL: `Verifier failure <name>: <msg>`.
- `CapabilityGuardNotAcquired` (`:1697`): `Capability not acquired: <qn>`, with the arguments and defpact id omitted. REPL: `Capability not acquired: <capability guard>`.

### DbOpError (inside `Error during database operation: `)

- `WriteError` (`:1301`): `Database error: Writing failed because of an error.` REPL: `Error found while writing value`.
- `RowReadDecodeFailure` (`:1303`): `Deserialization failed for the value at key: <key, cut to 10>`. REPL: `Failed to deserialize but found value at key:<key>`.
- `RowFoundError` (`:1305`): `Insert failed because the value already exists in the table: <table> at key "<key>"`. REPL: `Value already found while in Insert mode in table <table> at key "<key in full>"`.
- `NoRowFound` (`:1310`): `Update failed because no row was found in table: <table> at key "<key>"`. REPL: `No row found during update in table <table> at key <key in full>` (no quotes).
- `NoSuchTable` (`:1316`): `Table access failed because table <table> was not found.` REPL: `Table <table> not found`.
- `TableAlreadyExists` (`:1318`): `Creation of user table <table> failed because the table already exists.` REPL: `Table <table> already exists`.
- `TxAlreadyBegun` (`:1320`): `Starting a new transaction failed because a transaction has already been initiated.` The tx name is dropped. REPL: `Attempted to begin tx "<tx>", but a tx already has been initiated`.
- `NotInTx` (`:1322`): `Cannot execute <cmd> because no transaction is currently in progress.` REPL: `No Transaction currently in progress, cannot execute "<cmd>"`.
- `OpDisallowed` (`:1324`): `Operation is not allowed in read-only or system-only mode.` This is what a database write inside `enforce`, `try`, `pure` or `enforce-one` produces. REPL: `Operation disallowed in read-only or sys-only mode`.
- `MultipleRowsReturnedFromSingleWrite` (`:1326`): `Multiple rows were returned from a single write.` REPL: `Multiple rows returned from single write`.

### InvariantError (inside `Execution Invariant error, please report this to the Pact team @kadena: `)

These should not arise from valid programs. `renderFullyQualName` keeps the
module hash on purpose (`:1336-1340`).

- `InvariantInvalidDefKind` (`:1334`): `Invalid def kind, received <defkind> <msg>`.
- `InvariantDefConstNotEvaluated` (`:1341`): `Defconst was not evaluated prior to execution: <fqn+hash>`.
- `InvariantExpectedDefCap` (`:1343`): `Expected a defcap for free variable <fqn+hash>`.
- `InvariantExpectedDefun` (`:1345`): `Expected a defun for free variable <fqn+hash>`.
- `InvariantExpectedDefPact` (`:1347`): `Expected a defpact for free variable <fqn+hash>`.
- `InvariantUnboundFreeVariable` (`:1349`): `Unbound free variable <fqn+hash>`.
- `InvariantInvalidBoundVariable` (`:1351`): `Invalid bound or free variable: <name>`.
- `InvariantMalformedDefun` (`:1353`): `Malformed defun: Body is not a lambda <fqn+hash>`.
- `InvariantPactExecNotInEnv` (`:1355`): `No pact exec found in env`.
- `InvariantPactStepNotInEnv` (`:1357`): `No pact step found in env`.
- `InvariantInvalidManagedCapIndex` (`:1359`): `Invalid managed cap argument index <int> for function <qn>`.
- `InvariantArgLengthMismatch` (`:1361`): `Argument length mismatch for <fqn+hash> , expected <int>, got <int>`.
- `InvariantInvalidManagedCapKind` (`:1367`): `Invalid managed cap kind <msg>`.
- `InvariantNoSuchKeyInTable` (`:1369`): `No such key <key in full> in table <table>`. Raised by `select` and `fold-db` when a listed key cannot be read.
- `InvariantEmptyCapStackFailure` (`:1375`): `Attempted to pop or manipulate the capstack, but it was found to be empty`.

### Hyperlane errors

`HyperlaneError`, inside `Hyperlane native error: `:

- `HyperlaneErrorFailedToFindKey` (`:1380`): `Failed to find key in object: <field>`. REPL: same.
- `HyperlaneErrorNumberOutOfBounds` (`:1382`): `Object key <field> was out of bounds.` REPL: the same without the period.
- `HyperlaneErrorBadHexPrefix` (`:1384`): `Missing 0x prefix on field: <field>`. REPL: `Missing 0x prefix on field <field>`.
- `HyperlaneErrorInvalidBase64` (`:1386`): `Invalid base64 encoding on field: <field>`. REPL: `Invalid base64 encoding on field <field>`.
- `HyperlaneErrorIncorrectSize` (`:1388`): `Incorrect binary data size. <field>. Expected: <int>, but got: <int>`. REPL: `Incorrect binary data size <field>. Expected: <int>, but got <int>`.
- `HyperlaneErrorInvalidChainId` (`:1395`): `Failed to decode chainId.`, with the library message dropped. REPL: `Failed to decode chainId: <msg>`.

`HyperlaneDecodeError`, inside `Hyperlane decode error: `:

- `HyperlaneDecodeErrorBase64` (`:1400`): `Failed to base64-decode token message.` REPL: the same without the period.
- `HyperlaneDecodeErrorInternal` (`:1402`): `Hyperlane Native Internal Decoding error`. REPL: `Decoding error: <msg>`.
- `HyperlaneDecodeErrorBinary` (`:1404`): `Decoding error: binary decoding failed.` REPL: the same without the period.
- `HyperlaneDecodeErrorParseRecipient` (`:1405`): `Could not parse recipient into a guard`. REPL: same.
