# Reference behaviour: formal verification (`@model`, `verify`)

A spec for property checking in kadena-rs: the property language, how Pact
code becomes SMT, the solver queries, what `verify` reports, and a proposed
Rust design. Verification never runs on chain, so, like type checking, it is
not held to the reference byte for byte. The property language and the
user-facing messages are the contract users and existing contracts know;
where the reference is unsound or quirky this document says so and
recommends what to do instead.

Sources, relative to `kadena-refs/`:

| tag | file |
| --- | --- |
| Chk | `pact/src-tool/Pact/Analyze/Check.hs` (driver, messages) |
| Tr | `pact/src-tool/Pact/Analyze/Translate.hs` (Pact term to analysis term) |
| ET | `pact/src-tool/Pact/Analyze/Eval/Term.hs` (symbolic evaluation of terms) |
| EC | `pact/src-tool/Pact/Analyze/Eval/Core.hs` (pure operators, lists, strings) |
| EN | `pact/src-tool/Pact/Analyze/Eval/Numerical.hs` |
| EP | `pact/src-tool/Pact/Analyze/Eval/Prop.hs` (property-only operators) |
| Ev | `pact/src-tool/Pact/Analyze/Eval.hs` (goal construction) |
| TE | `pact/src-tool/Pact/Analyze/Types/Eval.hs` (symbolic state) |
| PP | `pact/src-tool/Pact/Analyze/Parse/Prop.hs` (property parser and typing) |
| Txt | `pact/src-tool/Pact/Analyze/Model/Text.hs` (counterexample rendering) |
| Lib | `pact/src/Pact/Repl/Lib.hs` (`verify` native) |
| Doc | `pact/docs/en/pact-properties.md`, `pact-properties-api.md` |
| Spec | `pact/tests/AnalyzeSpec.hs` |
| FV | `pact-fv/Pact/FV/*.hs` (Pact 5 prototype) |

Pact 4 here means the `pact` repository at `v4.13.1-10-gd6df7d49`, built with
the `build-tool` cabal flag (the default), SBV `>=9 <10` (the
`larskuhtz/sbv` fork pinned in `cabal.project`) and z3 `>= 4.11.2`.

## 1. Where things stand

**Pact 4** has a complete, if partial-coverage, property checker: about 16,500
lines of Haskell under `src-tool/Pact/Analyze`, driven by the REPL native
`(verify "module" [debug])` and an HTTP endpoint `POST /verify` on `pact -s`
(both only when built with `build-tool`).

**Pact 5 (5.4.1) has no verification.** Its parser keeps `@model`
annotations as an uninterpreted token tree (`Syntax/ParseTree.hs`,
`PactAnn = PactDoc | PactModel [PropertyExpr]`, with `PropertyExpr =
PropAtom | PropKeyword (let, lambda, defproperty) | PropDelim | PropSequence
| PropConstant`; grammar `PactFVModels` in `Syntax/Parser.y:447-490`).
Nothing reads them: `PactModel` and `PropertyExpr` occur only in those two
files, desugaring drops annotations, and the REPL has no `verify` native.
The annotation grammar is deliberately loose so that every Pact 4 `@model`
still parses; `(property (do (crazy stuff)))` parses
(`pact-tests/pact-tests/meta.repl:5`).

**kadena-rs** parses `@model` the same way: `kda-pact-syntax` builds
`ModelAnnotation` nodes containing `PropSeq`, `PropList` and `PropAtom`
children on modules, interfaces, defuns, defcaps, defpacts, schemas and
steps (`parser.rs`, `model_ann`, `prop_inner`). Lowering keeps them beside
the module (`kda_pact_ir::Models`), outside its hash and stored form, and
`kda-pact-verify` checks them (section 14).

**pact-fv** (`github.com/kadena-io/pact-fv`, cloned to
`kadena-refs/pact-fv`) is a Pact 5 prototype by John Wiegley: 2,903 lines,
166 commits from January to November 2024, last commit 2025-01-23. It is
not usable and not wired to anything. Section 10 describes it.

So the only working reference is Pact 4, and the Rust implementation is new
work rather than a port of a Pact 5 feature.

## 2. Annotation surface

### 2.1 Where `@model` may appear

Pact 4 accepts `@model [ ... ]` (square brackets required) on `module`,
`interface`, `defschema`, `defun`, `defcap`, `defpact`, interface
signatures, and immediately after `step` / `step-with-rollback` (before the
step's expression). Not on `deftable` or `defconst`
(`pact/src/Pact/Compile.hs:371-558`). Pact 5 and kadena-rs parse the same
places. Verification reads:

| location | elements allowed | used for |
| --- | --- | --- |
| module | `defproperty`, `property`, `succeeds-when`, `fails-when`, the last three optionally scoped | property library and module-wide checks |
| interface | same as module | scope-checked only |
| defschema | `(invariant e)` | schema invariants |
| defun, defpact | `property`, `succeeds-when`, `fails-when` | per-function checks |
| step | same as defun | per-step checks |
| defcap | parses, ignored | defcaps are never checked (Chk:777) |

### 2.2 List normalisation

Elements of a `@model` list are separated by whitespace or all by commas:
either no commas, or a comma between every pair. Anything else is
`malformed list (inconsistent use of comma separators?)` (Chk:694-712). The
same rule applies to the name list of a scoped property.

### 2.3 Module-level declarations (Chk:723-766)

```
(defproperty NAME BODY)
(defproperty NAME (ARG:TYPE ...) BODY)
(property BODY)                       ; also succeeds-when, fails-when
(property BODY {'except: [f g ...]})
(property BODY {'only: [f g ...]})
```

- The scope key is the string literal `except` or `only` (written `'except`
  or `"except"`) followed by `:`. Names are bare atoms in a square list.
- Errors, as parse failures: `Invalid property definition`,
  `expected a bare word name`, `expected a list of names`,
  `malformed property definition`,
  `expected a set of property / defproperty`.
- Scope semantics (Chk:685-690): no scope applies to every defun and
  defpact; `except` to every function not named; `only` to the named ones.
  Names are not validated (`{'only: [good]}` naming a nonexistent function
  is accepted, Spec:3747). `{'except: []}` means everywhere, `{'only: []}`
  nowhere. Module-level checks never apply to individual steps.

### 2.4 Function-level declarations

Each element is `(property e)`, `(succeeds-when e)` or `(fails-when e)`.
Anything else (including the typo `propetry`, which occurs in 52 mainnet
modules) is a module parse failure:
`expected an application of "property", "succeeds-when", or "fails-when"`
(Chk:960-966). A function's checks are the applicable module-level checks
followed by its own.

### 2.5 Schema invariants

Each element of a schema's `@model` is `(invariant e)` (Chk:969-972). Inside
`e` the schema's column names are variables. Invariants are found by schema
name among the verified module's own schemas (Chk:580, 596).

### 2.6 `defproperty`

A named, optionally parameterised property macro. Parameters need type
annotations. A use is `name` (no parameters) or `(name a1 ... an)`; each
argument is type-checked against the parameter and substituted into the
body, which is then typed in place (inlining at type-checking time, PP
"Note [Inlining]"). A nullary `defproperty` used with arguments, or a
parameterised one used bare, is an error. Recursive definitions are
rejected (Spec tests `bad-recursive-prop`). Definitions are collected from
every loaded module, with the verified module's own taking precedence;
a name defined in more than one module gives the warning
`Duplicated property definitions for <names>` (Chk:1202-1223). Pact 4
passes the target module twice (once as the target, once among all
modules), so it likely reports every one of its own definitions as
duplicated; do not reproduce that.

## 3. The property language

### 3.1 Values, types and names

Types in properties: `integer`, `decimal`, `string`, `bool`, `time`,
`guard` (also spelled `keyset`), `[t]` lists, objects (from schemas or
literals), plus two pseudo-types usable only as quantifier binders:
`table` and `(column-of T)`. `*` parses as the any-type. Objects cannot be
quantified: `currently objects can't be quantified in properties (issue
139)` (PP:parseBindings).

Literals: integers, decimals, strings (`"s"` or `'s`), booleans, times
(time literals from Pact syntax), lists `[a b]`, objects
`{ "k": v, ... }` with static string keys (`static key required`,
`cannot parse as object`).

Names resolve in this order: quantified variables and function arguments
(by VarId), `result` (VarId 0), defconsts of the module (translated to
property constants), nullary defproperties, table names (where a table is
expected). Unresolved names: `couldn't find property variable <name>`.
Function arguments are VarIds 1..n in parameter order.

Table arguments of DB operators are a bare table name or a variable bound
by `(forall (t:table) ...)`; anything else is `invalid table name: <x>`.
Column arguments are a string literal (`'balance`) or a variable bound by
`(column-of T)`; otherwise `invalid column name: <x>`.

### 3.2 Checks and their meaning

Let `success` be "the transaction that calls the function at top level
succeeds". Each check is proved valid (no counterexample exists):

| form | goal |
| --- | --- |
| `(property P)` | `success => P` |
| `(succeeds-when P)` | `P => success` |
| `(fails-when P)` | `P => not success` |

Pact 4 also has `Valid P` and `Satisfiable P` (no implicit success; the
second asks for a model). They have no surface syntax and appear only in the
test suite; a Rust implementation can expose them as test-only forms to
reuse those tests (section 12).

`property` checks also get a vacuity check: if `success` is unsatisfiable
the check fails with the vacuous-property message (section 8.4), since
`success => P` would then hold for any `P`.

`result` is the function's return value. `result` inside a defpact's own
`(property ...)` is a module-level error
(`Invalid usage of `result` within a defpact model`, Chk:1246-1262).

### 3.3 Operators

Arguments typed `a` range over the listed types; "inv" means also allowed in
invariants, "prop" means properties only. The source of truth is
`Feature.hs`; `pact-properties-api.md` is generated from it.

Numeric (inv), `a` in {integer, decimal}:

| form | meaning |
| --- | --- |
| `(+ x y)` `(- x y)` `(* x y)` `(/ x y)` | arithmetic; mixed integer/decimal widens the integer |
| `(- x)` | negation |
| `(^ x y)` `(log b x)` `(ln x)` `(exp x)` `(sqrt x)` | parse, but unsupported in evaluation (section 6.8) |
| `(abs x)` | absolute value |
| `(round x)` `(ceiling x)` `(floor x)` | decimal to integer; round is banker's |
| `(round x p)` `(ceiling x p)` `(floor x p)` | decimal to decimal at `p` places; `p` must be concrete |
| `(dec x)` | integer to decimal |
| `(mod x y)` | integers |

Bitwise (inv), integers: `(& x y)`, `(| x y)`, `(xor x y)`, `(shift x y)`
(positive left, negative right; amount must be concrete), `(~ x)`.

Logical (inv): `> < >= <=` on integers, decimals (and in practice strings
and times through the generic comparison), `= !=` on integer, decimal,
string, time, bool, object, guard and lists; `and`, `or`, `not`,
`(when x y)` (implication), `(and? f g a)`, `(or? f g a)`.

Object (inv): `(at "k" o)` (static key), `(+ o1 o2)` (left-biased merge),
`(drop ["k"] o)`, `(take ["k"] o)` (key lists must be literal:
"In properties, `<op>` requires a literal list..."), `(length o)` (static
field count), `(contains "k" o)`.

List (inv): `(at i l)`, `(length l)`, `(contains x l)`, `(+ l1 l2)`,
`(enumerate from to [step])`, `(reverse l)`, `(sort l)`, `(drop n l)`,
`(take n l)` (negative `n` counts from the end), `(make-list n a)`,
`(map f l)`, `(filter f l)`, `(fold f a l)`, `(distinct l)`.
Functions passed to the higher-order operators are partial applications of
operators or `(identity)`, `(constantly a)`, `(compose f g)`, and
`(where field f obj)`.

String (inv): `(length s)`, `(+ s t)`, `(str-to-int s)`,
`(str-to-int base s)`, `(take n s)`, `(drop n s)`, `(contains sub s)`,
`(is-principal s)`, `(typeof-principal s)`, `(typeof x)`.

Hashes (prop): `(hash x)` for string, integer, decimal, bool, list;
`(hash-keccak256 l)`. Only concrete inputs hash; symbolic inputs give a
fixed placeholder and a warning (section 6.6).

Temporal: `(add-time t s)` (inv; `s` integer or decimal seconds),
`(diff-time a b)` (prop, decimal seconds).

Quantifiers (prop):

```
(forall (x:TYPE ...) body)     (exists (x:TYPE ...) body)
```

Every binder needs a type (`type annotation required for all property
bindings.`). Binders of type `table` and `(column-of T)` range over the
module's tables and T's columns and are expanded into a finite conjunction
(forall) or disjunction (exists) at evaluation (EP:133-158). Other binders
become SMT quantifiers after prenex normalisation (section 3.4).

Transactional (prop): `abort`, `success`, `governance-passes` (the module's
governance guard passes; for capability governance this is an unconstrained
boolean), `result`.

Database (prop). `T` is a table, `C` a column, `K` a string row key. All
state refers to the whole transaction (for a defpact, all steps):

| form | type | meaning |
| --- | --- | --- |
| `(table-written T)` | bool | some write to T took effect |
| `(table-read T)` | bool | T was read |
| `(column-written T C)` | bool | a write wrote column C |
| `(column-read T C)` | bool | a read projected column C |
| `(row-read T K)` | bool | row K was read exactly once (EP:198-202) |
| `(row-written T K)` | bool | row K was written exactly once (EP:207-211) |
| `(row-read-count T K)` | integer | number of reads of row K |
| `(row-write-count T K)` | integer | number of writes of row K |
| `(row-exists T K 'before)` / `'after` | bool | existence at start / end; time must be `'before` or `'after` |
| `(read T K 'before)` / `'after` | object | the row's value then; omitting the time is an error ending `(= result (read accounts user 'before))` |
| `(cell-delta T C K)` | integer or decimal | sum of (new - old) over writes to that cell |
| `(column-delta T C)` | integer or decimal | sum of (new - old) over all writes to the column; positive means the column total grew |

Authorization (prop):

| form | meaning |
| --- | --- |
| `(authorized-by 'ks)` | the keyset registered under `ks` passes. Under `property` this holds exactly when every successful path enforced it |
| `(row-enforced T C K)` | the guard stored in cell (T, C, K) was enforced, having been read from the table and not overwritten before enforcement |

The "exactly once" meaning of `row-read` and `row-written` is a reference
quirk: a function that writes a row twice does not satisfy
`(row-written T K)`. Recommendation: keep the documented meaning ("is
read", "is written", i.e. count >= 1) and list the difference.

### 3.4 Prenex normalisation

Before evaluation the property is put in prenex form (PrenexNormalize.hs):
every `forall`/`exists` anywhere in the term, including inside comparisons,
list elements and `at`, is floated to the outside. Under `not` a quantifier
flips (forall becomes exists and vice versa). `and`/`or` concatenate the
operand's quantifier prefixes left before right. The implicit
`success =>` wraps the prenexed body. Regression:
`(and (exists (i:integer) (> i 0)) (not (exists (i:integer) (> i 0))))`
must be falsified (Spec:3012-3031).

SBV needs prenex form; SMT-LIB does not. A Rust implementation emitting
SMT-LIB can keep quantifiers where they are, which avoids the variable
capture bugs prenexing invites, but must then make sure `not` scoping is
right (it is, by construction, when quantifiers are emitted in place).

### 3.5 Typing and errors

Typing is bidirectional (`inferPreProp` / `checkPreProp`). Arithmetic and
`at` are checked, everything else inferred. Error texts users see include:

- `in (+ 0 1), unexpected argument types for (+): integer and integer`
  style messages for operator misuse (Spec:3100-3372 has ~37 pinned ones);
- `expected integer arguments`, `expected 2 or 3 integer arguments`
  (`enumerate`), `expected string argument`, `expected list argument`,
  `expected string or list argument to length`;
- `couldn't find table <t>`, `table name (<x>) must be a literal`,
  `expected 'before / 'after`;
- eq/neq type mismatch messages mentioning equality `(=)` / inequality
  `(!=)`.

A failed property parse aborts verification of the whole module (section
8.3) and renders as `<loc>: could not parse <expr>: <message>`.

### 3.6 Invariants

An invariant is any property expression that uses only "inv" operators
(section 3.3): pure functions of the row's columns and constants. A
property-only construct gives
`encountered a term that's only valid in properties, and not invariants: <term>`.
Column names are the variables; Pact 4 numbers them in sorted column-name
order from 0 (`varIdColumns`).

Semantics, an inductive argument per table (ET:228-254, 510-588):

1. Assume each invariant of T holds for every row of T the function reads
   (the full row, all columns, at every `read`/`with-read`; not for the
   default of a `with-default-read`).
2. At every write, assume the invariants for the row's previous value, then
   assert them for the row after the write (new columns over old).
3. The goal per invariant is `success => (invariant held at every write)`.

Rows the function never touches are never constrained, which is sound
because they are unchanged. Invariants are checked for every defun and
every whole defpact of the module, not for individual steps.

## 4. Translating Pact code

### 4.1 Pipeline

Pact 4 type-checks each function with its own (inlining) type checker,
then translates the typed AST into an analysis term (Tr), evaluates that
term symbolically (ET), and asks z3 about the result. Facts that matter for
a reimplementation:

- **Calls are inlined.** Every call to a module function is expanded at its
  call site; arguments become `let` bindings (Tr:810-828, 941-944). There
  is no recursion in Pact, so this terminates. A call through a module
  reference that is not statically resolved is unsupported.
- **Everything is evaluated, both branches of every `if`**, and the
  resulting states are merged with `ite` on the condition (ET:93-110).
  There is no path explosion because nothing forks: one symbolic state is
  threaded through, with lattice fields merged at joins.
- **Failure is a single boolean.** `succeeds` starts true; `enforce c` sets
  `succeeds := succeeds && c`; failed reads, writes, division by zero etc.
  do the same with their own condition (`markFailure`, ET:86).
- **Function arguments** are free SMT constants. Top-level arguments need
  concrete (non-`*`) types or the module fails with
  `couldn't translate argument type: <ty>`.
- A translation error in any function aborts the whole module, even a
  function without properties, because invariants are checked for every
  function before properties (Chk:396-409, 1076-1135).

### 4.2 Supported constructs

Control and binding: `let`, `let*`, `bind`, `with-read`,
`with-default-read`, `resume` (binders must be string-literal fields,
otherwise `We only support analysis of binding forms (bind / with-read)
binding string literals. ...`), `if`, `and`, `or` (short-circuit: effects of
the second operand happen only when reached), `enforce` (message ignored),
`enforce-one` (literal list only).

Values: integer, decimal, string, bool and time literals; list literals;
object literals; module references (as their name string).

Natives: comparisons, `not`, arithmetic (`+` on numbers, strings, lists,
objects), `mod`, `round`/`ceiling`/`floor` (1 or 2 args), `dec`, `abs`,
negation, bitwise ops, `length`, `at`, `contains`, `reverse`, `sort`
(1-arg form), `take`, `drop`, `make-list`, `identity`, `constantly`,
`compose`, `map`, `filter`, `fold`, `and?`, `or?`, `where`, `typeof`,
`distinct`, `enumerate`, `str-to-int`, `hash`, `hash-keccak256`, `time`,
`parse-time`, `format-time`, `add-time`, `diff-time`, `days`, `hours`,
`minutes`, `format` (literal list), `read-keyset`, `read-decimal`,
`read-integer`, `read-string`, `pact-id`, `chain-data`, `pact-version`,
`insert`/`update`/`write`/`read` (literal table), `keyset-ref-guard`,
`create-pact-guard`, `create-user-guard`, `create-module-guard`,
`create-capability-guard`, `create-capability-pact-guard`, `enforce-guard`,
`enforce-keyset`, `create-principal`, `validate-principal`,
`is-principal`, `typeof-principal`, `with-capability`,
`require-capability`, `compose-capability`, `emit-event`, `yield`,
`resume`, `continue`.

### 4.3 Shimmed natives (warning, analysis continues)

Any other native is "shimmed": its arguments are translated and discarded
and it returns a constant chosen by its return type, with the warning
`Unsupported operation: <native>: substituting <value>` (Tr:1808-1839):

| return type | substitute | text |
| --- | --- | --- |
| integer | 0 | `0` |
| decimal | 0.0 | `0.0` |
| bool | true | `True` |
| string | "" | `empty string` |
| time | epoch | `epoch time` |
| `[prim]` | empty list | `empty <type> list` |
| other list | empty list | `empty list` |
| guard, object, other | translation error | |

Explicit shims: `select` and `keys` return `[]`; `install-capability` and
`sqrt` (returns its argument) are shimmed; `format` with a non-literal list
returns the format string. Through the generic path: `try` (its action is
dropped), `tx-hash` (`""`), `define-keyset`, `fold-db`, `describe-*`,
`txlog`, `create-table`.

Shims are unsound: `try` that drops a write, or `keys` that returns `[]`,
can make a false property provable. Recommendation: replace every shim
with a fresh unconstrained value of the right sort (a "havoc"), keep the
warning, and for natives with effects (`try`, `fold-db`, writes in shimmed
code) havoc the affected state too.

### 4.4 Fatal translation failures

Rendered as `OutputFailure` at the node (Tr:118-181). `read-msg` is always
fatal (`` `read-msg` is not yet supported ``), and so are
`describe-namespace` (`Invalid native '<n>' in module code`), the deprecated
`list` native, dynamic calls (`Analysis doesn't support this construct
yet: <node>`), function-typed values, and objects in lists
(`Lists are currently limited to holding simply-typed objects`). The full
list with texts:

```
two branches unexpectedly have different types: (<t1>) vs (<t2>)
We only support analysis of binding forms (bind / with-read) binding string literals. Instead we found <ast>
can't translate an empty body
Invalid native '<n>' in module code
Unsupported arithmetic op <op> with args <args>
Unsupported logical op <op> with args <args>
Unsupported comparison op <op> with args <args>
Expected a schema, but found <ty>
Type mismatch: (<t1>) vs (<t2>)
Analysis doesn't support this construct yet: <node>
Unexpected node in translation of a pact: <ast>
The typechecker should always produce a concrete type, but we found <ty>
Translation failure: <s>
We require all column (field) names to be concrete in order to do analysis. We found <col>
Invalid: negation of a non-integer / decimal: <node>
Invalid: days / hours / minutes applied to non-integer / decimal: <node>
Failed to look up a variable (<v>). This likely means the variable wasn't properly bound.
`read-msg` is not yet supported
Analysis doesn't support the deprecated `list` function -- please update to literal list syntax: <node>
Lists are currently limited to holding simply-typed objects
"impossible" post-typechecker type error in node: <node>
Found a type we don't know how to translate yet: <ty> at node: <node>
Found a reference to capability that does not exist: <cap>
Couldn't extract fields <cols> from object of type <ty>
Bad type in a `with-default-read`: we expected <e> (the type of the provided default), but saw <r> (based on the fields that were bound).
Capability <cap> not managed or event
```

Warnings (`OutputWarning`): `Unsupported operation: <msg>` and
`Direct execution restricted by capability <cap>` (section 4.8).

Evaluation errors (Errors.hs:44-77), also fatal for the check:
`unsupported decimal arithmetic op: Pow|Log`,
`unsupported unary arithmetic op: Sqrt|Ln|Exp`,
`Encountered disallowed DB read from table "<t>" in pure|read-only context`,
`Encountered disallowed DB <insert|update|write> to table "<t>" in pure|read-only context`,
`We encountered an opaque value in analysis. This would be either a JSON value or a type variable. We can't prove properties of these values.`,
and `You found a term we don't have analysis support for yet. Please report this as a bug at https://github.com/kadena-io/pact/issues\n\n<term>`.

`read-msg` occurs in 18 of the 1,110 mainnet modules with models (section
11). It is the most valuable gap to close: model `(read-msg k)` as an
uninterpreted function of `k` at the expected sort, as Pact 4 already does
for `read-integer` and friends.

### 4.5 Types and sorts

| Pact type | Pact 4 representation | SMT sort |
| --- | --- | --- |
| integer | unbounded | `Int` |
| decimal | mantissa scaled by 10^255 | `Int` |
| string | | `String` |
| bool | | `Bool` |
| time | microseconds since the epoch | `Int` |
| guard / keyset | an id | `Int` |
| `[a]` | sequence | `(Seq a)` |
| object / schema row | fields in sorted name order | SBV tuple (a datatype) |
| module reference | its name, `"name{iface,...}"` | `String` |
| `*` | opaque `Any` | a one-constructor datatype |
| table | not a value | none |
| functions, capabilities | not values | none |

Decimals are exact at 255 places, which is also Pact 5's precision: `+` and
`-` are exact, `*` is `round_half_even(a*b / 10^255)`, `/` is
`round_half_even(a*10^255 / b)` and fails when `b = 0` (EN:107-118;
Types/Numerical.hs:113-165). A decimal literal with `p` places becomes its
mantissa times `10^(255-p)`.

Partial schemas (`{s:[a,b]}` in Pact 4) keep only the listed columns.

### 4.6 Database model

State per table T and column C (TE:290-455):

- `cells[T][C] : String -> V`, starting as an uninterpreted function
  `cells__T__C`; writes build `ite` chains (`PactSFunArray` is a Haskell
  function, not SMT array theory).
- `row_exists[T] : String -> Bool`, starting as `row_exists__T`.
- Both are kept as `before` (initial) and `after` (final) for `read` and
  `row-exists` in properties.
- Tracking state, merged with `ite` at joins: `tables_read[T]`,
  `tables_written[T]`, `columns_read[T][C]`, `columns_written[T][C]`,
  `cell_delta[T][C](K)` and `column_delta[T][C]` for integer and decimal
  columns, `row_reads[T](K)` and `row_writes[T](K)` counts,
  `cell_enforced[T][C](K)` for guard columns, `cell_written[T][C](K)`
  (dirty flags), `guard_passes(G)`, `maintains_invariants[T][i]`, and the
  global assumption set.

`read` / `with-read` (ET:510-539): fails on a pure-context restriction;
sets `tables_read[T]`, increments `row_reads[T](K)`; without a default,
`succeeds &&= row_exists[T](K)`; assumes the table's invariants for the
whole row; marks the projected columns read; each value read from a guard
cell remembers its provenance `(T, C, K, dirty = cell_written[T][C](K))`.
`with-default-read` yields `ite(row_exists, row, default)` and does not
fail.

`insert` / `update` / `write` (ET:541-588): fail in a pure or read-only
context; success condition `not exists` / `exists` / `true`;
`succeeds &&= ok`; `row_exists := true`; `tables_written[T] := ok` (an
assignment, not an OR, so a later write whose condition is false clears the
flag an earlier write set: a quirk); `row_writes += 1`; previous values get invariants assumed; for
each written column: `cell_written := true`, `columns_written := true`,
and for numeric columns `prev = ite(new_row, 0, old)`,
`cell_delta += new - prev`, `column_delta += new - prev`; then the
invariants are asserted on the new row. The value is
`"Write succeeded"`.

So `column-delta` is the running sum of per-write differences, not a sum
over the table, and needs no quantifier or array summation.

`keys`, `select`, `fold-db`, `txlog`, `create-table` are not modelled
(shimmed).

### 4.7 Guards and authorization

A guard is an id; `guard_passes : Guard -> Bool` is uninterpreted
(TE:310). `enforce-guard g` / `enforce-keyset g` add
`succeeds &&= guard_passes(g)`; the guard's body is never run (ET:663-683).
If `g` came from a table cell with provenance `(T, C, K, dirty)`, it sets
`cell_enforced[T][C](K) ||= not dirty`, so enforcing a guard the function
itself overwrote does not count.

Guard sources:

| source | value |
| --- | --- |
| named keyset (`enforce-keyset "ks"`, `keyset-ref-guard`) | `registry(name)`, `registry` uninterpreted |
| `read-keyset "k"` | `tx_keysets(k)`, uninterpreted, separate from `registry` |
| `create-user-guard` | a fresh id; its function body is evaluated at creation in a pure context and `guard_passes(id)` is defined as that body's success |
| `create-module-guard` | the module's governance guard: `registry(gov_ks)` for keyset governance, an unconstrained guard for capability governance; the name argument is ignored |
| `create-pact-guard` | the trivial (always passing) guard; requires being in a pact |
| `create-capability-guard`, `create-capability-pact-guard` | the trivial guard; creation requires the capability to be granted |

Properties: `(authorized-by 'ks)` is `guard_passes(registry("ks"))` in the
final state; `(row-enforced T C K)` is `cell_enforced[T][C](K)`;
`governance-passes` is `guard_passes(module_guard)`.

Principals: `create-principal g` is `"internal-principal-" ++ str(id)`;
`validate-principal` compares against that; `is-principal` parses concrete
strings and checks the prefix of symbolic ones; `typeof-principal` needs a
concrete string.

### 4.8 Capabilities

Grants are a map from capability name to a predicate over its argument
object (Types/Capability.hs):

- `with-capability (C args) body` evaluates C's defcap body (its enforces
  count toward success; `compose-capability` inside it adds pending
  grants), grants the token, and evaluates `body` with the grant in scope.
  The grant is lexical.
- `require-capability (C args)`: if the translator can see an enclosing
  `with-capability`/`compose-capability` for C, it asserts the token is
  granted (`succeeds &&= granted`). Otherwise it warns
  `Direct execution restricted by capability <C>` and evaluates to `true`:
  the function is analysed as if called directly, which the capability
  forbids. This is how protected helper functions (`debit`, `credit`) are
  handled.
- `compose-capability` adds a grant like `with-capability`; a composed
  capability stays statically "in scope" for the rest of the translation (a
  quirk).
- `emit-event` requires a managed or `@event` capability, otherwise
  `Capability <cap> not managed or event`; it records nothing.
- `install-capability` is shimmed.
- Not modelled: managed-capability resources and manager functions, the
  "already granted, skip the body" rule, event recording, capability guards
  enforced at use time.
- Token arguments are built by parameter position against a schema sorted
  by parameter name, so they can land in the wrong slots for capabilities
  whose parameters are not in alphabetical order. Build tokens by name.

`@managed` and anything that is not `@event` count as managed
(Chk:640-655).

### 4.9 Defpacts (ET:725-886)

A defpact is checked as a whole: `in_pact := true`, then the steps run in
order. Step 0 always runs. Before each later step a fresh boolean `cancel_n`
decides whether the pact is cancelled; `reaches_n = reaches_(n-1) and not
cancel_n` and the step runs under `ite(reaches_n, ...)`. On cancellation the
most recent rollback runs, then each earlier one in reverse order. A step
failing (an `enforce`) does not trigger a rollback; overall success is the
conjunction over reached steps.

Each step after the first is a new transaction: fresh `tx_keysets`,
metadata functions, `registry`, `guard_passes` (trivial guard still true),
and `row_exists := old or row_exists__T_n`. Pact 4 also re-creates the cell
arrays under the same uninterpreted names, which reverts earlier steps'
writes; that is a bug. Deltas and counts carry across steps. The intended
semantics, which a reimplementation should use, is the one the trace line
"time passes between steps (arbitrary db updates can occur here)" promises:
other transactions may change any row between steps, so each later step
starts from fresh, unconstrained table arrays (invariants still assumed on
what it reads), and this pact's earlier writes are not assumed to survive.

`yield` stores the object, `resume` binds it (failing if nothing was
yielded); the target chain of `yield` is ignored. `pact-id` requires
`in_pact` and is an uninterpreted constant. Each step with its own `@model`
is also checked alone; there is no previous yield in that case.

### 4.10 Lists, strings, time, environment

Lists are SMT sequences of unbounded length. `length`, `at` (fails out of
range), `+`, `take`, `drop` are exact. `contains`, list `=`/`!=`,
`distinct`, `reverse`, `sort`, `map`, `filter` and `fold` look only at the
first 10 elements (`listBound = 10`, EC:59-60, SBV `BoundedList`) and say
nothing about the rest: silently unsound for longer lists. `make-list`
needs a concrete length; `enumerate` needs concrete bounds.

Strings use the SMT string theory. `str-to-int s` fails when `s` is empty,
longer than 128 characters, or not all digits. `str-to-int base s` needs a
concrete base or string. `take`/`drop` clamp the count to +-(2^63-1).
`format` needs a literal template and string, integer or bool arguments;
otherwise
``We can only analyze calls to `format` with statically determined contents (both arguments)``
or ``... formatting {string,integer,bool} (not <ty>)``. Too few arguments:
`format: not enough arguments for template`.

Time is integer microseconds. `add-time` with integer seconds adds
`s * 10^6`; with decimal seconds the amount must be concrete, otherwise
`A time being added is not concrete, so we can't guarantee that roundoff
won't happen when it's converted to an integer.` `diff-time` is
`(a - b) / 10^6` as a decimal. `time`/`parse-time` need concrete arguments;
`format-time` of a symbolic time returns its format string.

`read-integer`, `read-decimal`, `read-string`, `read-keyset` are
uninterpreted functions of the key (same key, same value within a
transaction). `chain-data` fields are uninterpreted constants named
`chain_data_<field>`, with `block-height`, `gas-limit`, `gas-price >= 0`.
`tx-hash` is shimmed to `""`.

### 4.11 Numerics

Integers are unbounded. `/` floors (SMT `div` adjusted for sign as SBV's
`sDiv`), `mod` follows `sMod`; both fail when the divisor is 0. `^`, `log`,
`ln`, `exp` are unsupported (fatal at evaluation) for integers and
decimals; `sqrt` is shimmed. Rounding with a precision computes
`round(x * 10^p) / 10^p` and fails for `p < 0`; `p` must be concrete.
Bitwise operators constant-fold on concrete operands; `shift` needs a
concrete amount.

## 5. Symbolic state summary

What a reimplementation needs to thread through evaluation, per function
under analysis:

- `succeeds: Bool` and the global assumption set;
- the variable environment (IR locals to symbolic values);
- per table: cells per column, row existence, and the tracking state of
  section 4.6;
- guards: `guard_passes`, `registry`, `tx_keysets`, provenance of guard
  values;
- capability grants in scope;
- pact state: `in_pact`, step reachability, yielded value;
- metadata functions (`read-*`, `chain-data`);
- an event log for counterexample traces (section 8.5): each read, write,
  enforce, guard check, call entry and return, with a tag variable the
  model can be queried for.

## 6. Solver queries

### 6.1 Theories

Pact 4 uses, through SBV and z3: linear and nonlinear integer arithmetic
(decimals are integers, so decimal `*` and `/` are nonlinear with large
constants), strings (`str.++`, `str.len`, `str.to_int`, `str.from_int`,
`str.contains`, `str.prefixof`), sequences (lists), algebraic datatypes
(tuples for objects, the `Any` sort), uninterpreted functions (every table
array and every metadata function) and quantifiers (only from property
`forall`/`exists`). No SMT array theory and no reals; pact-fv uses reals for
decimals, which loses Pact's rounding.

### 6.2 Configuration

`z3` with `allowQuantifiedQueries = True`, timeout 20,000 ms per session
(`setTimeOut`), no random seed, no model validation (Chk:111-122).

### 6.3 Sessions per check (Chk:385-561)

For each `property`:

1. Query check: is `not succeeds_of_query` satisfiable? This catches
   failures inside the property itself (division by zero, `at` out of
   range). Sat is `Invalid model failure:`, unknown is a timeout message.
2. Vacuity check: is `success` satisfiable? Unsat is the vacuous-property
   failure.
3. Main check: prove `success => P` (look for a model of the assumptions
   and the negated goal). Sat yields the falsifying model.

`succeeds-when` and `fails-when` run 1 and 3. Each session is a separate z3
process (SBV's push/pop interacted badly with quantifiers), and the symbolic
evaluation is redone for each, so a `property` costs three evaluations and
three z3 starts.

Invariants: one session per function, skipped if no table has invariants.
For each invariant: push, assert `not succeeds_of_query`, check-sat (result
ignored), pop; push, assert the negated invariant goal, check-sat, pop.

### 6.4 What to do instead

One solver process per function, incremental: declare the encoding once,
then for each check `(push) (assert (not goal)) (check-sat)`,
`(get-value ...)` on sat, `(pop)`. The vacuity check is one more
`(check-sat-assuming (success))`. Fall back to a fresh process only if a
quantified query returns `unknown` under incremental mode. Use z3's
`rlimit` rather than wall-clock timeouts so verdicts are reproducible
across machines, with a wall-clock backstop.

## 7. The verify driver (Chk:1187-1309, Lib:639-669)

`(verify "m")` / `(verify "m" true)`:

1. Fetch module `m` and all loaded modules from the REPL state (the module
   must already be loaded; `verify` loads nothing).
2. If `debug`, create `pact-verify-m/` in the working directory.
3. Collect defuns, defpacts, defconsts, schemas; defcaps are dropped.
4. Translate defconsts (type errors abort the module).
5. Collect tables of all loaded modules; a table without a schema anywhere
   in the REPL state fails verification of every module (a quirk: scope it
   to tables the module uses).
6. Collect invariants from the module's schemas, defproperties from all
   modules, and the module-level checks.
7. For an interface: only scope-check the properties (free names must be
   tables, defproperties, arguments, `result`, or the interface's members).
8. For a module: reject `result` in defpact models; collect capabilities and
   governance; then for every defun and defpact: type-check (any failure
   aborts), parse all checks (any failure aborts), check invariants for every
   function (any translation failure aborts), then run property checks;
   then step checks for every defpact step with a model.
9. Render results (section 8) and return
   `"Verification of m succeeded"` or `"Verification of m failed"`; failed
   when any rendered line is an `OutputFailure`.

A failed verification does not fail the REPL script and is not a test
result; it only prints. kadena-rs should do the same in the REPL and
additionally offer `pact verify <file>` with a non-zero exit code.

The remote endpoint `POST /verify` takes
`{"modules": [ModuleDef...], "verify": "<name>"}`, replays each module's
`code` in a fresh REPL (reordering on `Module X not found`), and returns
`{"output": [{"text","type","info"}...]}`. Nothing uses it any more;
kadena-rs does not need it.

## 8. Output

### 8.1 Line format

Each result is a rendered line `{text, info, type}` with type
`OutputFailure`, `OutputWarning` or `OutputTrace`. The REPL prints to
stderr `<file>:<line>:<col>:<type>: <text>` (`PactError.hs:318-319`;
lines 1-based, columns 0-based; `<interactive>` without a file). Lines
with no location print as `:<type>: <text>`.

Successful checks print nothing. (`Property proven valid` exists in the
code but is dead.)

Order: property results, step results, invariant results, warnings; each
group in hash-map order. kadena-rs should order by source position.

The location of a check result is the property or invariant body (the
argument of `property`/`invariant`); a translation failure is located at
the offending node.

### 8.2 Check failures (Chk:248-299)

```
Invalidating model found in <mod>.<fn>
<trace>
This property is unsatisfiable
The solver returned 'unknown':
<reason>
The solver returned a sort mismatch:
<message>
This may be the result of a bug in z3 versions 4.8.0 and earlier.
Specifically, before commit a37d05d54b9ca10d4c613a4bb3a980f1bb0c1c4a.
Invalid model failure:
<trace>
SMT solver timeout
SMT solver out of memory
SMT solver error: <reason>
Unsatisfiable query failure: please report this as a bug
No function named <name>
```

`<reason>` is SBV's `show`, e.g. `UnknownTimeOut`. Type errors render as
the type checker's own failures at their own locations.

### 8.3 Module failures (all `OutputFailure`, no location)

```
<loc>: could not parse <expr>: <message>
couldn't translate argument type: <ty>
couldn't translate result type: <ty>
couldn't translate schema field's type: <ty>
Invalid Direct reference given to typechecker instead of Ref
Expected concrete module but encountered an interface
Expected TDef Term but encountered: <term>
<loc>Verification requires all tables to have schemas
Found modref spec in schema position: <module>
Scope checking errors
Variable not in scope: <name>
Invalid usage of `result` within a defpact model
```

(`SchemalessTable` has no separator after the location: a reference bug.)

### 8.4 Vacuity

```
Vacuous property encountered! There is no way for a transaction to succeed if this function is called from the top-level. Because all `property` expressions in Pact assume transaction success, in this case it would be possible to validate *any* `property`, even e.g. `false`.
```

Common triggers: an unconditional `require-capability` that the analysis
can see is never granted, or `create-pact-guard` outside a pact.

### 8.5 Counterexample traces (Txt:77-315)

```
Invalidating model found in test.test
  Program trace:
    entering function test.test with argument
      x = 0

      returning with 0

```

The body is `Program trace:` followed by the events of the executed path
(stopping at the first failed read, write or unrecovered enforce), each
nested two spaces per call depth, then `Transaction aborted.` if it
aborted. Event lines:

```
entering function M.f with argument[s]          (then "  name = value" per argument)
entering pact M.p with argument[s] / entering capability C with argument[s]
returning with <v>
let / destructuring object / entering step      (then "  name := value")
entering rollback
read { k: v, ... } from T at key "K" succeeds
read from T at key "K" fails because the row was not present
insert|update|write T at key "K" with { ... } succeeds
... fails because the row was not present                (update)
... fails because the was already present                (insert; the missing word is upstream)
satisfied assertion: <code>
failed|recovered from failure to satisfy assertion: <code>
satisfied|failed to satisfy guard named 'ks
... guard from argument x / guard from database at (T, 'col, K) / governance capability / unknown guard N
satisfied requirement of capability C
yield <v> / resume (<v>)
time passes between steps (arbitrary db updates can occur here)
pact cancelled
```

Values: integers plain, strings double-quoted, decimals with at least one
fractional digit, booleans `True`/`False`, times and guards as raw
integers, lists `[a, b]`. No test pins the exact whitespace. kadena-rs
should render values the way the REPL renders Pact values (`kda-pact-value`
REPL rendering), times as ISO-8601 and guards by provenance, rather than
copying Haskell `show`.

### 8.6 Warnings

```
Unsupported operation: <native>: substituting <value>
Direct execution restricted by capability <cap>
Duplicated property definitions for <names>
Shimmed native '<name>' (<detail>)
```

`Shimmed native 'hash' (of type 'integer', substitute
'A_fIcwIweiXXYXnKU59CNCAUoIXHXwQtB_D8xhEflLY')` is an example. Placeholder
hashes for symbolic inputs: string `HsVo-gcG-pk1BciGr2xovMyR7sVH0Kt9gTgqicXDXMM`,
integer `A_fIcwIweiXXYXnKU59CNCAUoIXHXwQtB_D8xhEflLY`, bool
`LCgKNFtF9rwWL0OuXGJUvt0vjzlTR1uOu-1mlTRsmag`, decimal
`ks31eMRwhaWZIlbw3Pl9Cxnx8cneTV_jDDrOYZG25ds`, list
`wsATyGqckuIvlm89hhd2j4t6RMkCrcwJe_oeCYr7Th8`, keccak
`xdJGAYb3IzySfn2y3McDwOUAtlPKgic7e_rYBF2FpHA`. A havoc (section 4.3) is
the sound replacement.

### 8.7 Debug output

`(verify "m" true)` writes SBV transcripts to `pact-verify-m/`:
`invariant-<fn>-<CheckDefun|CheckDefpact>.smt`,
`property-<fn>-<kind>-validation.smt`,
`property-<fn>-<kind>-satisfaction.smt`. Later properties of the same
function overwrite earlier files, and the main check is not written.
kadena-rs should write one replayable `.smt2` per check
(`<fn>-<index>.smt2`), including the main query.

## 9. Differences kadena-rs should make deliberately

Verification is off chain; the goal is the property language and its
meaning, not Pact 4's encoding. Recommended departures, each to be listed
in this document when implemented:

- Pact 5 semantics for the code (the kadena-rs VM is the reference for what
  a native does): capabilities already in scope skip their body, managed
  capability accounting, `enforce-one`, `try` rollback, error conditions.
- Havoc instead of constant shims (4.3); `read-msg` supported (4.4).
- No silent list bound (4.10): exact encodings where the length is known,
  otherwise a bounded unrolling that is reported as a warning naming the
  bound, never silently.
- Defpact steps havoc the database between steps instead of reverting (4.9).
- `row-read`/`row-written` mean count >= 1; `table-written` is an OR over
  writes (3.3, 4.6).
- Capability tokens by parameter name (4.8).
- Deterministic output order; duplicated-definition warnings only for real
  duplicates; schemaless tables only matter if the module uses them.

## 10. pact-fv

A weakest-precondition generator for Pact 5 Core terms, in the style
`{P} [U] (U', v) <- E {Q | X}` (`Pact/FV.hs`), with a GADT-indexed logic
`LTerm` (`Types.hs`) and rendering to z3 through the Haskell `z3` FFI
bindings (`Model.hs`). State of the code:

- Input is a hand-built, type-annotated Pact 5 Core `Term`; nothing parses
  `@model` and nothing calls it from the REPL. The executable prints
  "Hello, world!".
- Logic sorts: Bool, Int, Real for decimals, String, Seq for lists, tuple
  datatypes for objects. Time, guards, capability tokens and functions:
  `error "... not represented yet"`.
- `wpgen` handles variables, constants, lambdas (by substitution), calls to
  builtins and to functions with a supplied predicate, `and`/`or`/`if`,
  `enforce`, `enforce-one`, `try`, list and object literals. Capabilities,
  user guards, tables and capability tokens are `error "NYI"`.
- Builtin mapping (`Builtin.hs`) matches every type signature under the
  single constructor `CoreDivide`, so only division is recognised; only
  division and square root have predicates.
- `Model.hs` has 87 `NYI` / "not represented" error sites, including all
  database operators.
- Tests: three, of which one renders a constant, one checks a WP term's
  `show`, and one runs z3 on a hand-written formula.

The property operators are declared as types (`BDbColumnDelta`,
`BAuthRowEnforced`, `BXactResult`, ...) with the same names and signatures
as Pact 4's, which indicates the plan was to keep Pact 4's property language
over a new WP-based engine. It offers no design to copy beyond that intent.

## 11. Mainnet corpus usage

From `pact-corpus` (every module deployed on any chain; `latest` is the
current version of each). 1,156 of the 4,299 `latest` files are empty
(source not captured).

| | all deployments | latest |
| --- | --- | --- |
| files | 12,826 | 4,299 |
| distinct sources (whitespace and comments ignored) | 3,620 | 560 |
| files with `@model` | 3,304 | 1,110 |
| distinct sources with `@model` | 476 | 147 |
| with `property` | 3,241 | 1,067 |
| with `defproperty` | 2,827 | 879 |
| with `invariant` | 728 | 238 |
| model blocks | 22,849 | 7,059 |

About a third of all non-empty deployed modules carry models, nearly all of
them copies of the fungible-v1/v2 token templates. Constructs by number of
`latest` files using them inside `@model`:

| construct | files | | construct | files |
| --- | --- | --- | --- | --- |
| `property` | 1,067 | | `invariant` | 238 |
| `!=` | 1,038 | | `{'except: ...}` / `{'only: ...}` | 37 / 31 uses |
| `>` | 1,032 | | `-` | 34 |
| `>=` | 937 | | `or` | 20 |
| `=` | 891 | | `*` | 19 |
| `defproperty` (with parameters: 879) | 879 | | `row-written`, `row-enforced`, `forall`, `when` | 13 each |
| `column-delta` | 873 | | `authorized-by` | 5 |
| `length` (strings) | 866 | | `at`, `read`, `+` | 2 each |
| `<=` | 864 | | `row-read`, `contains`, `fold` | 1 each |
| `and` | 863 | | | |

Not used anywhere: `result`, `abort`, `success`, `succeeds-when`,
`fails-when`, `exists`, `cell-delta`, `table-written`, `table-read`,
`column-written`, `column-read`, `row-exists`, `row-read-count`,
`row-write-count`, `column-of`, `governance-passes`, `hash`. 52 files
contain the typo `propetry`, which Pact 4 rejects as a parse failure.

Typical models (templates):

```
(defproperty conserves-mass (amount:decimal)
  (= (column-delta token-table 'balance) 0.0))
(defproperty valid-account-id (accountId:string)
  (and (>= (length accountId) 3) (<= (length accountId) 256)))
(property (conserves-mass amount))
(property (> amount 0.0))
(property (valid-account-id sender))
(property (!= sender receiver))
(invariant (>= balance 0.0))
(property (forall (k:string)
  (when (row-written ledger k) (row-enforced ledger 'guard k)))
  { 'except: [mint burn ...] })
```

The code in those modules is what limits coverage. Of the 1,110 `latest`
files with models: 986 define a defpact (`transfer-crosschain`), 898 use
`require-capability`, 914 `format`, 907 `chain-data`, 890 `floor`/`round`/
`ceiling`, 882 `yield`, 498 `emit-event`, 411 principals, 321
`install-capability`, 186 `keys`, 58 `select`, 19 `try`, 18 `read-msg`,
17 `^`, 17 `exp`. Under Pact 4, a module with `read-msg`, `^`, `exp` or
`try` anywhere fails or is unsound for every function in it.

Priorities this implies:

1. `property` with argument variables, comparisons, `and`/`or`/`not`/`when`,
   string `length`, integer and decimal arithmetic, parameterised
   `defproperty`, module-scoped properties with `except`/`only`,
   `column-delta`, schema invariants. This covers the models of almost every
   deployed module.
2. The code those models sit on: tables (read, with-read, with-default-read,
   insert, update, write), `enforce`, `enforce-guard`, capabilities
   (`with-capability`, `compose-capability`, `require-capability`, managed
   and event capabilities, `install-capability`, `emit-event`), defpacts with
   `yield`/`resume`, `format`, `chain-data`, decimal rounding with
   precision, principals, `read-msg`.
3. `forall` over strings, `row-written`, `row-enforced`, `authorized-by`.
4. The rest of the language (section 3.3), mostly for completeness and the
   reference test suite.

## 12. Testing against the reference

The Pact 4.13.1 release binary is at `kadena-refs/bin/pact-4.13.1/pact`;
its `verify` needs z3 on the `PATH`. `kda-pact-verify`'s tests record its
verdicts (section 14.5).

The best reusable corpus is `pact/tests/AnalyzeSpec.hs` (4,733 lines):

- About 170 source-level cases: `expectVerified` (127), `expectVerified'`
  (6), `expectFalsified` (30), `expectFalsified'` (5),
  `expectFalsifiedMessage` (1), `expectVerificationFailure` (2),
  `checkInterface` (2). Each is Pact source in a `[text|...|]` quasiquote,
  wrapped by `wrap` (Spec:51-95) into a module `test` with an `accounts`
  table, an `account {balance:integer}` schema and module-level
  defproperties. Extract each as (REPL text, module, expected verdict) by
  expanding the quasiquote and the `wrap` template. Caveats:
  `expectFalsified` passes on any failure, including a compile error, so
  every extracted "falsified" case needs a check that it fails for a solver
  reason (`failing payment`, Spec:4402-4430, may only fail to compile); a
  few cases are built with Haskell string concatenation and need hand
  expansion; three groups are pending (`xdescribe`, Spec:1082, 1096, 4541);
  the code is Pact 4 (for example `DisablePact44`, keyset definitions) and
  some cases need Pact 5 spellings.
- About 180 `expectPass`/`expectFail`/`expectFailureMessage`/`expectTrace`
  cases check a Haskell-built `Valid` or `Satisfiable` check against
  function `test` (variables as `PVar 1 "x"`, argument ids from 1). Those of
  the form `Valid (success => P)` are `(property P)`; the rest need the
  test-only `valid`/`satisfiable` check forms (3.2). `expectTrace` pins
  trace event sequences, not text.
- Property parsing and typing tests (Spec:3100-3372) pin about 37 exact
  error strings.
- `examples/verified-accounts/accounts.repl` must verify with no failure
  (`tests/TypecheckSpec.hs:39, 80-95`).

Beyond the reference, two self-checks are cheap and catch encoding bugs that
no amount of reading will:

- **Replay every counterexample.** A falsifying model gives arguments,
  initial rows, metadata and guard outcomes. Run the function in
  `kda-pact-vm` against an in-memory database seeded from the model and
  check that the property really fails (or the invariant really breaks).
  A counterexample that does not replay is an encoding bug, reported as
  such.
- **Fuzz the encoding against the VM.** For random concrete arguments and
  databases, the encoded formula with all inputs fixed must agree with the
  VM's result and effects.

Run `verify` over every mainnet module with models as a coverage and
performance benchmark (counts of verified, falsified, unsupported, unknown
per module), since there is no reference verdict for them.

## 13. Recommended Rust design

### 13.1 Crate and entry points

A new crate `kda-pact-verify`, depending on `kda-pact-syntax` (model
syntax), `kda-pact-ir` (code), `kda-pact-typecheck` (signatures),
`kda-pact-value` and `kda-pact-num`. It does no I/O except through a
`Solver` trait. Entry points: the REPL native `verify` (in `kda-pact-repl`),
`pact verify` in `kda-pact-cli`, and later diagnostics in the language
server.

### 13.2 Getting models to the IR

Lowering keeps each `ModelAnnotation` as an unresolved syntax reference
(source and node range) on the IR definitions that carry one: module,
interface, defun, defpact, step, schema. It is not part of the module hash
or the CBOR codec, matching Pact 5, which drops annotations before hashing.
A module loaded from chain storage has no models; `verify` re-parses its
stored source to recover them.

### 13.3 Stages

1. **Model elaboration.** Parse the `PropSeq` trees into a property AST,
   resolve names (arguments, `result`, defconsts, defproperties, tables,
   columns from the schema), type them bidirectionally, inline
   defproperties, and check the invariant subset. Output: typed `Prop`
   arena per check, with spans for every error.
2. **Symbolic evaluation of the IR.** A walker over `kda-pact-ir` `Body`
   that mirrors the VM's semantics on symbolic values. Calls to module
   functions inline the callee's `Body` (resolved through
   `NameKind::TopLevel`); capability bodies run at `with-capability`.
   Symbolic values carry their sort, so types are needed only at the roots:
   function arguments (from the declared or inferred signature, which must
   be ground), schema columns, metadata reads, empty lists and quantified
   variables. Objects are kept as Rust-side field maps of terms; only lists
   of objects and quantified objects need SMT datatypes.
3. **Term DAG.** Hash-consed terms in an arena (`TermId(u32)`), with
   constant folding and simplification at construction (most Pact
   arithmetic on literals and most `ite`s on concrete conditions vanish
   before the solver sees them). The evaluator never builds SMT text
   directly.
4. **Backend.** Print the DAG as SMT-LIB2 with `define-fun` for shared
   subterms, declare uninterpreted functions for tables and metadata, and
   drive the solver incrementally (section 6.4). Ask `get-value` for
   arguments, initial cells, guards and tag variables to build the trace.

### 13.4 Encoding choices

- Integers: `Int`. Decimals: `Int` scaled by 10^255 exactly as Pact 4, which
  matches `kda-pact-num`'s semantics (255 places, half-even). Reals would be
  simpler for the solver but wrong for rounding. Encode rounding division
  once as a `define-fun`.
- Strings: SMT strings. Times: `Int` microseconds.
- Tables: SMT arrays `(Array String V)` per column plus a `Bool` existence
  array, with `store`/`select`, instead of `ite` chains over
  uninterpreted functions. Initial arrays are free constants; `before` and
  `after` are the first and last array terms.
- Guards: an uninterpreted sort `Guard` with `passes: Guard -> Bool`,
  `registry: String -> Guard`, `tx_keyset: String -> Guard`, fresh
  constants for created guards. Keeping guards out of `Int` avoids
  arithmetic relating unrelated guards.
- Capability grants: a per-capability predicate over the argument tuple,
  scoped lexically as in the VM.
- Unsupported natives: havoc plus a warning (4.3).
- Deltas and counts: running sums, as in 4.6, never quantified sums.

### 13.5 Solver process, not FFI

Talk to z3 (`z3 -in -smt2`) or cvc5 (`cvc5 --incremental --lang=smt2`)
over pipes with SMT-LIB2. Pact 4 itself does this, through SBV. Reasons:

- Pact queries are kilobytes; text serialisation is noise next to solving.
- Linking libz3 through the `z3` crate means a long C++ build or a system
  dependency at a pinned version, breaks the wasm builds the core crates
  keep, and a solver crash or hang takes the host process with it.
- A process can be killed on timeout, swapped for cvc5 to cross-check
  verdicts, and its input saved as a replayable `.smt2` for debugging.

Keep the backend behind a `Solver` trait (`declare`, `assert`, `push`,
`pop`, `check_sat`, `get_value`) so an FFI backend can be added if
measurement ever shows startup or parsing matters. Run functions in
parallel, one solver process each, from a small pool. Cache verdicts by
(module hash, function, check text, solver name and version) so the
language server only re-verifies what changed.

### 13.6 Reusing the type checker

`kda-pact-typecheck` exposes only per-definition signature strings and
diagnostics. Verification needs, for each checked function, its argument
and result types as `Ty` values, and type checking to have succeeded.
Expose the zonked `Ty` of each definition (and make `Ty` public or provide
a sort-oriented view of it); argument types that are not ground or are `*`
make the function unsupported with Pact 4's
`couldn't translate argument type` message. Per-expression types are not
needed because symbolic values carry their own sorts (13.3).

### 13.7 Order of work

1. Model syntax kept through lowering; property elaboration with all
   errors of section 3.5; `verify` reporting parse and scope errors.
2. Pure functions: arguments, `result`, arithmetic, decimals, strings,
   `enforce`, `if`, `let`, inlined calls; `property`, `succeeds-when`,
   `fails-when`, vacuity; counterexample traces and VM replay.
3. Tables, `column-delta`, invariants, `with-default-read`, row and
   table operators.
4. Guards, keysets, capabilities, `authorized-by`, `row-enforced`,
   `forall`/`exists`.
5. Defpacts, then the remaining natives and the AnalyzeSpec corpus.

## 14. The kadena-rs implementation

`kda-pact-verify` implements the design of section 13. This section records
what it does where it differs from Pact 4, and what it does not support.

### 14.1 Pipeline

1. **Models.** Lowering keeps each `@model` as an owned tree
   (`kda_pact_ir::Models`: the module's, each definition's by name, each
   defpact step's), never hashed or stored. A module read back from storage
   has none; verification reads them again from the module's stored source
   (`kda_pact_ir::source_models`: the module's own `code` for one deployed
   by Pact 4, `ModuleSource::source` otherwise), leaving the module and its
   hash as stored.
2. **Property language** (`prop`): the trees are read into surface
   properties (Pact 4's declaration and list rules and messages), then
   elaborated: names resolved, `defproperty` inlined, `table` and
   `column-of` binders expanded, every node typed.
3. **Symbolic evaluation** (`sym`): the IR is walked with the VM's
   semantics. Nothing forks; every effect is guarded by the path condition
   and "no failure so far". Failures are user errors (recovered by `try` and
   `enforce-one`) or other errors (not recovered), as in the VM.
4. **Terms** (`smt::term`): hash-consed, folded at construction; printed as
   SMT-LIB2 with one `define-fun` per shared closed term.
5. **Solver** (`smt::solver`): z3 or cvc5 as a process, one incremental
   session per function, at most one session per core in the process, a
   wall-clock backstop on each query, every query optionally saved as a
   replayable script (`VerifyOptions::smt_dir`). A satisfied check's model
   is corrected until the VM agrees with it (`check::refined`): each
   abstracted native takes the VM's value at the model's arguments (a fact
   about the native, kept for later queries; the arguments are pinned first,
   so a counterexample at them is found with the true value), up to sixteen
   rounds, after which the check is `Unknown`. When a counterexample does
   not replay, models whose guards a single key explains are preferred, and
   then the texts code derived from guards (principals, renderings) are
   pinned to those of the keysets replay builds. cvc5 drops its model on
   any new declaration or definition, so values are asked of it with
   expressions written out in full over existing definitions; a term over
   a function no assertion mentions takes any value of its sort. cvc5 has
   no lambdas, so a function whose encoding uses one (`map`, `filter`,
   `fold` over a list of unknown length, `keys`, `select`, `fold-db`) has
   every check `Unknown` under cvc5, with that reason; `tests/semantics.rs`
   pins it. The suites run under either solver (`KDA_VERIFY_SOLVER=cvc5`).
6. **Replay** (`replay`): every counterexample is run in `kda-pact-vm` on an
   in-memory database seeded from the model, with the model's message data,
   chain data, keysets, signatures, installed and granted capabilities and,
   for a defpact, each later step after the rows the model says other
   transactions left. The property is then evaluated on what the VM did (a
   closed formula the solver decides). A counterexample that does not
   replay is reported as such (`Replay::Diverged`), never as a finding.

### 14.2 Semantics: deliberate departures from Pact 4

- **Pact 5 code semantics** throughout: `try` and `enforce-one` bodies are
  read-only and recover from user errors only; a capability already granted
  skips its defcap; managed capabilities must be installed (by a
  signature or `install-capability`), their managers run and their amounts
  carry through the transaction; one-shot (`@managed` without a parameter)
  capabilities fail on reuse; `emit-event` requires an `@event` or managed
  capability of the calling module; a module guard passes whenever its
  module is on the call stack; `let` annotations are checked at run time
  and return annotations are not (Chainweb runs with `DisableRuntimeRTC`);
  an integer and a decimal never compare equal; `str-to-int` fails on
  anything but 1 to 512 decimal digits.
- **No constant stand-ins.** A native the encoding does not model is
  computed by the VM itself when its arguments are known. Bitwise natives
  with one known operand and `shift` by a known amount are exact (bits as
  floor divisions by powers of two), as are integer powers with a small
  known exponent and rounding to a precision not known statically (one case
  per number of places). `hash`, `^`, `exp`, `ln`, `log`, `sqrt`, the other
  bitwise forms, `int-to-str` and `str-to-int` in bases not known,
  `sort`, `distinct` and `reverse` of lists of unknown length,
  `format-time` of a time not known statically and `format` of a list of
  unknown length are
  uninterpreted functions of their arguments with uninterpreted failure
  conditions (sound, as each is deterministic), plus facts that hold of the
  native wherever it succeeds (`exp` and `sqrt` are not negative, `x^0` is
  1, `sort` keeps the length, ...); counterexamples are corrected against
  the VM as above. Under a lambda (a `map` or `fold` over a list of unknown
  length) such a native is applied to the bound variable without those
  facts, which would need a quantifier, and without corrections: a
  counterexample that depends on its value there may not replay. A counterexample needing a power or shift too large to
  compute is `Unknown`. Anything else is reported as unsupported for the
  function, never approximated.
- **Lists are exact.** `contains`, `=`, `take`, `drop`, `at`, concatenation
  are exact on lists of any length; `sort`, `distinct` and `reverse` are
  exact on lists whose length is known. `map`, `filter` and `fold` over a
  list of unknown length are `seq.map` and `seq.foldl` of a lambda: the
  function is evaluated once on bound variables, and must not read at a
  key it computes from them, write, enforce a guard, require or acquire a
  capability, or read message data; the first element that fails decides
  the failure. `filter` with a predicate not known statically is exact on a
  list whose length is known. There is no ten-element bound. Lists of
  objects are sequences of records (an SMT datatype per object type);
  objects as message data become possible the same way.
- **Tables as key sets.** `keys` is a sequence whose members are exactly
  the keys whose rows exist (the table's existence array is that set);
  `select` and `fold-db` filter and map it with lambdas over a bound key,
  reading rows from the arrays. That the VM lists keys in code-point order,
  once each, is left out: z3 does not decide it in incremental sessions,
  and leaving it out only admits more lists. Rows read this way are not
  recorded, so a property about which rows were read (`row-read`,
  `column-read`, `table-read`, `row-read-count`) is unsupported in such a
  function. Replay seeds the rows the model lists.
- **Module references** of type `module{i}` are module names. A call
  through one goes to each loaded module implementing `i`, under the
  condition that the reference names it, and otherwise to a module no
  model knows: any value of the member's declared type, any failure, and
  (the VM's reentrancy rule running the calling module's functions
  read-only meanwhile) any change to another module's tables or to a
  managed capability's remaining amount. Replay does not build such a
  module, so a counterexample needing one is reported as not replayed,
  with that reason; one through a loaded module replays. Calls through a
  module reference inside a defpact are unsupported.
- **`row-read`, `row-written`** mean at least once; `table-written` is the
  disjunction of the writes; `column-read` counts the columns a binding
  takes.
- **Capability tokens** are built by parameter name. Capabilities a
  function requires without acquiring are assumed possibly granted by a
  caller (an uninterpreted predicate on the token, with Pact 4's warning
  `Direct execution restricted by capability`); replay grants them.
- **Guards** are an uninterpreted sort. A keyset passes as its signers'
  scopes and the capabilities in force allow: in a defcap, signatures
  scoped to the capabilities being evaluated (a managed one with its
  installed amount); elsewhere, those scoped to any granted capability;
  signatures with no scope until code installs a managed capability
  itself. `passes` (one outcome per guard per transaction) is the outcome
  with no capability in force; an enforcement with more in force passes at
  least then, and any other guard (an opaque one may be a user guard)
  passes or fails at each enforcement on its own. Models a single key
  explains (unscoped, or scoped to capabilities in force) are preferred,
  and replay signs that key with that scope. `authorized-by` is the
  registered keyset's `passes`;
  `row-enforced` follows provenance as in Pact 4. `create-principal` of an
  opaque guard is an uninterpreted principal of a valid shape (`k:` and 64
  hex digits for single keys); replay builds each guard as a keyset whose
  key the model's principal or rendering of it names.
- **Defpacts**: each later step is a new transaction on a database other
  transactions may have changed (fresh arrays, rows never deleted,
  invariants still holding); a defpact may stop between steps; cancelling
  runs only the latest step's rollback, which only a step with one has; a
  cross-chain yield resumes only on its target chain.
- **Invariants** are assumed for every row as the transaction finds it and
  required of every row it writes, for every function and defpact of the
  module.
- **Partial properties**: an operand of `and`, `or` or `when` that the
  operands before it make irrelevant is not checked for division by zero or
  an index out of range, and the check is made only for successful
  transactions.
- **Only functions with checks are analysed**: Pact 4 fails a whole module
  when any function, checked or not, uses something it cannot translate.
- **Output** is ordered by source position; successes print nothing; module
  failures render as in Pact 4 (`<loc>: could not parse <expr>: <message>`).

### 14.3 Not supported

Each is reported once, where the code uses it, as
`Unsupported in <module>.<function>: <reason> (<n> checks not verified)`,
and leaves every check of that function unconcluded: functions over lists
of unknown length with effects (reads at computed keys, writes, guards,
capabilities); folds whose failure depends on the accumulator; calls
through module references inside defpacts or to members with no declared
result type; nested defpacts; `read-msg` values whose type the code never
fixes; objects as capability or guard arguments. SMT strings stop at
U+2FFFF, so string arguments with later characters are not explored.

A defpact step's own `@model` is checked on the step's transaction alone,
reached after the steps before it succeeded and the defpact was continued:
its writes, reads and success, from the rows the transaction found.

### 14.4 Entry points

`verify_module(name, source, options) -> VerifyReport`, where `source`
(`ModuleSource`) supplies stored modules; the report holds a verdict per
check (`Verified`, `Falsified { replay }`, `Vacuous`, `InvalidProperty`,
`Unknown`, `Unsupported`) and Pact 4's output lines; `render()` prints them
as the REPL does and `summary()` is `Verification of <m> succeeded|failed`.

### 14.5 Tests

- `tests/analyze_spec.txt`: the 172 source-level cases of AnalyzeSpec.hs,
  each with Pact 4.13.1's verdict. Every case agrees with Pact 4, fails to
  load in Pact 5 as in the reference, or is one of the departures above
  (`DIVERGENCES` in `tests/analyze_spec.rs`), and every counterexample
  replays.
- `tests/coin.rs`: coin v5 with fungible-v2 and fungible-xchain-v1 gives
  Pact 4's three counterexamples (`redeem-gas` with `total` 0.0, and
  `fund-tx` and `transfer-crosschain` stopping after their first step), each
  replayed, and verifies everything else.
- `tests/semantics.rs`: the departures above, each with the verdict it
  must give and a replayed counterexample where there is one.
- `examples/corpus.rs` verifies every module with models in a `pact-corpus`
  checkout.

