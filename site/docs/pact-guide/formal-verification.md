---
title: Formal Verification
description: Prove mathematical properties and schema invariants of Pact 5 smart contracts with SMT solvers (Z3 and cvc5) and eliminate false positives through automatic VM counterexample replay.
---

# Formal Verification

Unit tests prove that a contract works for the specific inputs you thought to test. **Formal verification** proves that a contract satisfies a property for *every possible input, database state, and signature combination*—or produces a concrete counterexample showing exactly how an attacker can break it.

Pact 5 carries formal specifications directly inside contract source code using `@model` annotations. The `kda-pact-verify` engine symbolically executes each function and `defpact`, translates your properties and schema invariants into **SMT-LIB2** queries, solves them with **Z3** (default) or **cvc5**, and **replays every counterexample inside the real Pact 5 VM** to eliminate false positives.

## How the Verification Pipeline Works

```mermaid
flowchart LR
  Pact["Pact 5 Module with @model Annotations"] --> Sym["1. Symbolic Execution (kda-pact-verify)"]
  Sym --> Encode["2. SMT-LIB2 Encoding (set-logic ALL)"]
  Encode --> Solver["3. SMT Solver (Z3 default / cvc5)"]
  Solver -- UNSAT --> Verified["Verdict: Verified"]
  Solver -- Unknown / Timeout --> Unknown["Verdict: Unknown"]
  Solver -- SAT (Model) --> Replay["4. VM Counterexample Replay (kda-pact-vm)"]
  Replay -- Reproduced --> Confirmed["Falsified (Confirmed) + Program Trace"]
  Replay -- Mismatch --> Diverged["Falsified (Diverged) + Reason"]
```

For each property, the verifier asks the SMT solver whether there exists *any* execution path where the transaction succeeds and the property is **false** (negated check):

- **UNSAT** means no violating execution exists—the property is mathematically **Verified**.
- **SAT** means the solver found a concrete assignment of arguments, table rows, message data, chain data, keysets, and signatures that breaks the property. The verifier then reconstructs a real transaction in `kda-pact-vm` to confirm the failure.

:::info Vacuity Detection
All `(property ...)` checks in Pact assume the transaction succeeds (`success => P`). If a function can *never* succeed from the top level (for example, an always-failing `enforce`), any `property` would hold vacuously. `kda-pact-verify` explicitly checks satisfiability of `success` and reports `Vacuous` instead of a misleading pass.
:::

## Writing `@model` Specifications

`@model` blocks can be attached at three scopes: **schemas** (data invariants), **modules** (reusable definitions and module-wide rules), and **functions / defpacts / steps** (function-specific specifications).

### 1. Schema Invariants

Attach `@model` to a `defschema` to state invariants that must hold for every row written to any table using that schema. Every function that inserts, writes, or updates that table is automatically checked to preserve the invariant:

```pact
(defschema account
  @model [ (invariant (>= balance 0.0))
           (invariant (!= key "")) ]
  balance:decimal
  guard:guard)
```

When verifying a function, the verifier assumes existing rows read from the database already satisfy their schema invariants (inductive hypothesis) and proves that every row written during the transaction still satisfies them.

### 2. Module-Level Properties & `defproperty`

Inside a `module` header's `@model [...]`, you can define reusable property macros with `defproperty` and attach properties across all functions in the module—optionally narrowed with `{ 'only: [...] }` or `{ 'except: [...] }`:

```pact
(module ledger GOVERNANCE
  @model
    [ (defproperty conserved-mass (t:table col:column-of t)
        (= (column-delta t col) 0.0))

      ;; Every function except mint and burn must conserve total balance
      (property (conserved-mass accounts 'balance)
        { 'except: [mint burn create-account] })

      ;; Only mint and burn may change total supply
      (property (authorized-by "free.ledger-admin")
        { 'only: [mint burn] })
    ]
  ...
)
```

Notice that `defproperty` parameters can be typed over values (`integer`, `decimal`, `string`, `bool`, `time`, `guard`, lists, objects), `table`, or `column-of <table-param>`.

### 3. Function-Level Checks: `property`, `succeeds-when`, `fails-when`

Attach `@model [...]` inside any `defun`, `defpact`, or `defpact` step:

| Directive | Logical Meaning | When to Use |
| :--- | :--- | :--- |
| `(property P)` | `success => P` | State postconditions, conservation laws, and authorization requirements that must hold whenever the transaction commits. |
| `(succeeds-when P)` | `P => success` | Liveness / non-DoS checks proving that valid inputs are never unexpectedly rejected. |
| `(fails-when P)` | `P => abort` | Security rejection checks proving that invalid inputs or missing signatures *always* abort the transaction. |

Use `(when A B)` for logical implication (`A => B`) and `result` to refer to the function's return value:

```pact
(defun transfer:string (from:string to:string amount:decimal)
  @model
    [ (property (> amount 0.0))
      (property (!= from to))
      (property (= (column-delta accounts 'balance) 0.0))
      (property (= (cell-delta accounts 'balance from) (- amount)))
      (property (= (cell-delta accounts 'balance to) amount))
      (property (row-enforced accounts 'guard from))
      (fails-when (<= amount 0.0))
      (fails-when (= from to))
    ]
  (enforce (> amount 0.0) "Amount must be positive")
  (enforce (!= from to) "Cannot transfer to self")
  (with-read accounts from { "balance" := from-bal, "guard" := from-guard }
    (enforce-guard from-guard)
    (enforce (>= from-bal amount) "Insufficient balance")
    (with-read accounts to { "balance" := to-bal }
      (update accounts from { "balance": (- from-bal amount) })
      (update accounts to   { "balance": (+ to-bal amount) })
      "Transferred")))
```

## Supported Property Language & Predicates

### Database & State Predicates

| Predicate | Return Type | Meaning |
| :--- | :--- | :--- |
| `(table-written table)` | `bool` | `true` if any row in `table` was inserted, updated, or written. |
| `(table-read table)` | `bool` | `true` if any row in `table` was read. |
| `(column-written table 'col)` | `bool` | `true` if column `'col` in `table` was written. |
| `(column-read table 'col)` | `bool` | `true` if column `'col` in `table` was read. |
| `(row-written table key)` | `bool` | `true` if row `key` in `table` was written. |
| `(row-read table key)` | `bool` | `true` if row `key` in `table` was read. |
| `(row-write-count table key)` | `integer` | Number of writes to `key` in `table` during the transaction. |
| `(row-read-count table key)` | `integer` | Number of reads of `key` in `table` during the transaction. |
| `(row-exists table key 'before)` / `'after` | `bool` | Whether row `key` existed before or after the transaction. |
| `(read table key 'before)` / `'after` | `object` | The full row object at `key` before or after the transaction. |
| `(cell-delta table 'col key)` | `integer` / `decimal` | Net change `(after - before)` of numeric column `'col` at row `key`. |
| `(column-delta table 'col)` | `integer` / `decimal` | Total sum of changes across *every* row of numeric column `'col` in `table`. |

### Authorization & Outcome Predicates

| Predicate | Return Type | Meaning |
| :--- | :--- | :--- |
| `(authorized-by "ns.keyset")` | `bool` | `true` if the named keyset was enforced and satisfied during the transaction. |
| `(row-enforced table 'guard-col key)` | `bool` | `true` if the guard stored in `'guard-col` of row `key` was enforced and satisfied. |
| `governance-passes` | `bool` | `true` if the module's governance keyset or `GOVERNANCE` capability passes. |
| `success` / `abort` | `bool` | Whether the transaction committed or aborted. |
| `result` | *(return type)* | The value returned by the function when `success` holds. |

### Quantifiers, Logic & Expressions

Properties support universal and existential quantifiers (`forall` / `exists`) with explicit type annotations—including quantifying over all tables in a module or all columns of a table:

```pact
;; No account other than `from` and `to` has its balance modified
(property
  (forall (k:string)
    (when (and (!= k from) (!= k to))
      (= (cell-delta accounts 'balance k) 0.0))))

;; No table in the module is written by a read-only view function
(property
  (forall (t:table)
    (not (table-written t))))
```

Standard arithmetic (`+`, `-`, `*`, `/`, `mod`, `abs`, `round`, `ceiling`, `floor`, `dec`), comparisons (`=`, `!=`, `<`, `<=`, `>`, `>=`), boolean connectives (`and`, `or`, `not`, `when`), collection/string operations (`at`, `length`, `contains`, `take`, `drop`, `reverse`, `sort`, `distinct`, `str-to-int`), and time operations (`time`, `add-time`, `diff-time`) are all supported inside properties.

## Running `pact verify` (Z3 vs. cvc5)

Install either **Z3** (default) or **cvc5** so the binary is on your `PATH` (for example, `brew install z3` or `brew install cvc5`), then run `pact verify`:

```bash
# Verify every module with @model annotations loaded by a .repl script
pact verify pact/vault.repl

# Pass a .pact file directly (auto-discovers a .repl setup script if one loads it)
pact verify pact/vault.pact

# Verify a single module only (repeatable)
pact verify pact/vault.repl --module free.vault

# Use cvc5 instead of Z3, with a 60-second per-check timeout
pact verify pact/vault.repl --solver cvc5 --timeout 60000

# Point to a custom solver binary
pact verify pact/vault.repl --solver z3 --solver-path /opt/homebrew/bin/z3

# Dump every generated SMT-LIB2 script to a directory for manual inspection
pact verify pact/vault.repl --smt-dir ./smt-debug

# Emit machine-readable JSON (same schema used by the LSP)
pact verify pact/vault.repl --format json

# Skip VM counterexample replay (faster debugging of raw solver models)
pact verify pact/vault.repl --no-replay
```

### Exit Codes

| Exit Code | Meaning |
| :---: | :--- |
| `0` | Every checked property and invariant passed. |
| `1` | One or more properties were falsified, vacuous, invalid, unknown, or unsupported. |
| `2` | The solver executable was not found, a file failed to load, or a requested `--module` was not loaded. |

### Choosing Between Z3 and cvc5

- **Z3 (default)** — Fast and reliable for linear/nonlinear integer and decimal arithmetic, guard logic, and most table conservation proofs (`20,000 ms` default per-check timeout).
- **cvc5** — Invoked with `--strings-exp` for default Pact verification; frequently outperforms Z3 on heavy string constraints (such as principal formatting, substring manipulation, and regex-like guards) and is also the primary solver for finite-field ZK circuit auditing (`pact zk audit`).

## VM Counterexample Replay (`Confirmed` vs. `Diverged`)

A classic weakness of symbolic SMT verifiers is **spurious counterexamples**: if an SMT encoding over-approximates a runtime behavior (such as a complex native, guard representation, or database edge case), the solver can return a model that cannot actually happen on-chain.

`kda-pact-verify` solves this by replaying every SAT counterexample in an isolated `kda-pact-vm` instance backed by a recording `MemoryDb`:

1. It extracts concrete Pact values from the solver's model—function arguments, initial table rows, `env-data`, `chain-data`, keysets, signatures, and granted capabilities.
2. It executes the real function in `kda-pact-vm` and logs every actual read, write, guard enforcement, and return value.
3. It evaluates the property directly against the real VM trace and classifies the replay:

| Replay State | Meaning |
| :--- | :--- |
| `Confirmed` | The real Pact 5 VM reproduced the exact property violation. This is a **real bug** in your contract (or an overly strong property). |
| `Diverged(reason)` | The real Pact 5 VM did **not** reproduce the failure—either due to a known modeling over-approximation or a counterexample that could not be reconstructed. The reason is reported transparently rather than masquerading as a confirmed bug. |
| `Skipped` | Replay was disabled with `--no-replay`. |

When a check fails, `pact verify` prints the source location (`<file>:<line>:<col>:OutputFailure:`) along with a full **Program trace** showing the concrete arguments, database reads/writes, guard checks, and return value (or abort).

## Verifying Inside `.repl` Scripts

You can also invoke formal verification directly inside `.repl` test suites using the `(verify ...)` REPL builtin so `pact test` runs both unit tests and SMT proofs together:

```pact
(begin-tx "Load vault")
(env-keys ["admin-key"])
(env-data { "admin": { "keys": ["admin-key"], "pred": "keys-all" } })
(define-keyset "free.vault-admin" (read-keyset "admin"))
(load "vault.pact")
(commit-tx)

;; Run formal verification on the loaded module
(verify "free.vault")

;; Optional second boolean: dump SMT-LIB2 queries to pact-verify-free.vault/
(verify "free.vault" true)
```

:::tip LSP Integration
The `pact lsp` language server exposes formal verification directly to your editor (`pact.verify`), highlighting failing properties inline with their exact spans and counterexample traces.
:::

## Practical Example: Conservation of Value in a Vault

Consider a vault contract that tracks user deposits and withdrawals and enforces two critical properties: balances never go negative, and transfers strictly conserve total value while leaving untouched accounts unchanged:

```pact
(namespace "free")

(module vault GOVERNANCE
  @model
    [ (defproperty conserved (t:table col:column-of t)
        (= (column-delta t col) 0.0))
      (property (conserved accounts 'balance)
        { 'only: [transfer] })
    ]

  (defcap GOVERNANCE ()
    (enforce-keyset "free.vault-admin"))

  (defschema account-schema
    @model [ (invariant (>= balance 0.0)) ]
    balance:decimal
    guard:guard)

  (deftable accounts:{account-schema})

  (defun create-account:string (id:string guard:guard)
    @model [ (property (= (cell-delta accounts 'balance id) 0.0)) ]
    (insert accounts id { "balance": 0.0, "guard": guard })
    "Created")

  (defun deposit:string (id:string amount:decimal)
    @model
      [ (property (> amount 0.0))
        (property (= (cell-delta accounts 'balance id) amount))
        (property (= (column-delta accounts 'balance) amount))
        (fails-when (<= amount 0.0))
      ]
    (enforce (> amount 0.0) "Deposit must be positive")
    (with-read accounts id { "balance" := bal }
      (update accounts id { "balance": (+ bal amount) })
      "Deposited"))

  (defun transfer:string (from:string to:string amount:decimal)
    @model
      [ (property (> amount 0.0))
        (property (!= from to))
        (property (row-enforced accounts 'guard from))
        (property (= (cell-delta accounts 'balance from) (- amount)))
        (property (= (cell-delta accounts 'balance to) amount))
        (property
          (forall (k:string)
            (when (and (!= k from) (!= k to))
              (= (cell-delta accounts 'balance k) 0.0))))
        (fails-when (<= amount 0.0))
        (fails-when (= from to))
      ]
    (enforce (> amount 0.0) "Amount must be positive")
    (enforce (!= from to) "Self-transfer is not allowed")
    (with-read accounts from { "balance" := from-bal, "guard" := from-guard }
      (enforce-guard from-guard)
      (enforce (>= from-bal amount) "Insufficient funds")
      (with-read accounts to { "balance" := to-bal }
        (update accounts from { "balance": (- from-bal amount) })
        (update accounts to   { "balance": (+ to-bal amount) })
        "Transferred")))
)
```

If you accidentally forget `(enforce (!= from to) ...)` in `transfer`, `pact verify` immediately catches the aliasing bug—showing a **Confirmed** VM counterexample where `from = ""`, `to = ""`, and `amount = 1.0`, causing the second `update` to overwrite the first and mint tokens out of thin air (`column-delta != 0.0`).

## Next Steps

- Learn how the same SMT solver infrastructure powers finite-field uniqueness auditing (`pact zk audit`) for zero-knowledge circuits in [Multi-Target & Zero-Knowledge Pact](/pact-guide/multi-target-and-zk).
- Combine formal verification with unit and property tests in [Testing Pact Contracts](/pact-guide/testing).
