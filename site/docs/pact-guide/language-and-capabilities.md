---
title: Language, Capabilities & Post-Quantum
description: Master Pact 5's mental model — Turing-incomplete safety, modules and governance, schemas and tables, capability scoping, guards, principals, and post-quantum SLH-DSA signatures.
---

# Language, Capabilities & Post-Quantum

Pact 5 is an interpreted, human-readable, **Turing-incomplete** smart-contract language built specifically for high-value financial and multi-chain workloads. Rather than retrofitting security onto a general-purpose VM, Pact removes whole classes of vulnerabilities by construction and replaces ad-hoc `msg.sender` checks with a first-class **capability and guard** model.

## Why Turing-Incomplete?

In Pact 5, you cannot write recursive functions or unbounded `while` loops — every expression's call graph is statically acyclic, and every loop runs over a finite list (`map`, `fold`, `filter`). Values (numbers, strings, lists, objects) are immutable, integers have arbitrary precision, and decimals use exact fixed-point arithmetic (never IEEE-754 floats on consensus paths).

This gives you three immediate guarantees:

1. **No reentrancy or infinite-loop attacks**: A contract call cannot recursively re-enter itself before state settles.
2. **Predictable execution and gas**: Static analysis (`pact check`) and formal verification (`pact verify`) can reason over every execution path without the halting problem getting in the way.
3. **Human-auditable on-chain code**: Modules are stored and inspected in source/IR form rather than opaque bytecode, so signers and auditors can verify exactly what a transaction executes.

## Modules, Namespaces & Governance

Every Pact contract lives inside a **module** deployed into a **namespace**. A module declares its upgrade policy — its **governance** — right in its header:

```pact
(namespace "my-app")

(module vault GOVERNANCE
  @doc "Capability-governed module storing user balances."

  ;; Option A (recommended): capability governance
  (defcap GOVERNANCE ()
    (enforce-keyset "my-app.admin"))

  ;; Constants, schemas, tables, capabilities, and functions go here...
)
```

A module can be governed either by a named keyset string (for example `(module vault "my-app.admin" ...)`) or, more flexibly, by a zero-argument `defcap` (such as `GOVERNANCE`). Whenever someone attempts to upgrade the module or acquire module admin privileges, the VM evaluates `GOVERNANCE`. Because it is a `defcap`, you can evolve governance from a single admin keyset to an M-of-N DAO vote, a timelock, or even permanent immutability (`(enforce false "Module is non-upgradeable")`).

## Schemas & Tables

Pact stores persistent contract state in strongly typed, versioned key-value **tables** backed by **schemas**:

```pact
(defschema account-row
  account:string
  balance:decimal
  guard:guard)

(deftable accounts:{account-row})
```

Tables are **module-scoped for writes**: external callers can read rows through your public `defun`s (or directly in `/local` queries), but only code inside the defining module — or a transaction holding module admin — can call `insert`, `update`, `write`, or `with-read`/`read` mutations on `accounts`.

Table creation happens **outside** the `(module ...)` body so upgrades do not attempt to recreate an existing table:

```pact
(if (read-msg "upgrade")
  "Upgraded vault"
  (create-table accounts))
```

| Database Operation | Behavior |
| --- | --- |
| `(insert tbl key obj)` | Fails if `key` already exists. |
| `(update tbl key obj)` | Fails if `key` does not exist; updates only the specified columns. |
| `(write tbl key obj)` | Inserts or overwrites the full row. |
| `(read tbl key)` | Reads the row; fails if missing. |
| `(with-read tbl key { 'balance := b } ...)` | Destructures columns into local bindings. |
| `(with-default-read tbl key { 'balance: 0.0 } { 'balance := b } ...)` | Falls back to defaults when the row is absent. |
| `(select tbl (where 'balance (> 0.0)))` | Scans rows matching a predicate (use via `/local` on Chainweb; expensive on-chain). |

:::info Row Immutability & Soft Deletes
Pact tables keep a full transaction history and have no `delete` primitive. When your application needs deletion (like the `todo` starter's `remove-todo`), add a boolean flag such as `removed:bool` and filter it out on reads.
:::

## Capabilities: Explicit, Scoped Authorization

If you only remember one concept from Pact 5, make it **capabilities**.

In EVM smart contracts, authorization is usually an ambient `msg.sender` check — once a user signs a transaction, any contract they call can act with their identity. In Pact, **signatures are scoped to specific capabilities and arguments**. A user signing `(coin.TRANSFER "k:alice" "k:bob" 10.0)` authorizes *only* transferring up to `10.0` KDA from Alice to Bob — nothing else in the transaction can spend Alice's coins or touch her other assets.

### The Capability Lifecycle

```mermaid
sequenceDiagram
  autonumber
  participant Signer as Transaction Signer
  participant Caller as Module Function (defun)
  participant VM as Pact 5 VM (Cap Stack)
  participant Defcap as (defcap CAP args)

  Signer->>VM: Signs command with scoped cap list<br/>e.g. (TRANSFER "alice" "bob" 10.0)
  Caller->>VM: (with-capability (TRANSFER "alice" "bob" 10.0) body)
  VM->>Defcap: Evaluate defcap body (enforce-guard, invariants)
  Defcap->>VM: Verify signer's key + cap scope matches<br/>Run @managed manager fn & compose-capability
  Defcap-->>VM: Granted! Push capability onto active cap stack
  VM->>Caller: Execute protected body<br/>(debit / credit call (require-capability ...))
  Caller-->>VM: Body completes
  VM->>VM: Pop capability from cap stack (revoked automatically)
```

Three core primitives drive this lifecycle:

- **`with-capability`**: Evaluates the `defcap` predicate. If it succeeds, the capability is granted **only for the lexical body** of `with-capability` and automatically revoked when the body returns.
- **`require-capability`**: Asserts that a capability is currently granted on the active stack (costs almost nothing and never re-runs the `defcap` body). Use this inside internal helpers like `debit` and `credit` so they can never be called out of context.
- **`compose-capability`**: Inside a `defcap`, grants a subordinate capability (for example, `TRANSFER` composes `DEBIT` and `CREDIT`) for the same lifetime as the outer capability.

### The Three Flavors of `defcap`

#### 1. Stateless Capabilities (Authorization & Internal Guards)

Used for role checks, row ownership, or internal module invariants:

```pact
;; Enforces the stored guard for a specific todo item
(defcap OWNER:bool (owner:string id:string)
  (enforce-guard (at 'guard (read todos (todo-key owner id)))))

;; Internal capability that can only be acquired inside this module
(defcap SUPPLY:bool ()
  true)
```

Because `with-capability` can only be invoked by the module that defines the `defcap`, an internal capability like `(defcap SUPPLY () true)` acts as a zero-overhead proof that execution passed through a trusted entrypoint of your module.

#### 2. Managed Capabilities (`@managed`)

A `@managed` capability tracks a **stateful resource** (most commonly a transfer allowance) across a transaction. Signers install the resource ceiling via their scoped signature list (or a module installs it for a vault via `install-capability`), and a **manager function** updates the remaining budget every time `with-capability` is entered:

```pact
(defcap TRANSFER:bool (sender:string receiver:string amount:decimal)
  @doc "Managed capability sealing AMOUNT for transfer from SENDER to RECEIVER."
  @managed amount TRANSFER-mgr
  (enforce (!= sender receiver) "Sender cannot be the receiver")
  (enforce (> amount 0.0) "Transfer amount must be positive")
  (compose-capability (DEBIT sender))
  (compose-capability (CREDIT receiver)))

(defun TRANSFER-mgr:decimal (managed:decimal requested:decimal)
  (let ((newbal:decimal (- managed requested)))
    (enforce (>= newbal 0.0)
      (format "TRANSFER exceeded for balance {}" [managed]))
    newbal))
```

Notice the two variants of `@managed`:
- **User-managed (`@managed param manager-fn`)**: Takes a parameter and manager function. In `token`, `TRANSFER-mgr` deducts linearly (allowing multiple smaller transfers up to the signed total), whereas `TRANSFER_XCHAIN-mgr` returns `0.0` to enforce a one-shot transfer.
- **Autonomously managed (`@managed` with no arguments)**: Grants one-time execution without a custom manager function, as in `(defcap ROTATE:bool (account:string) @managed true)`.

#### 3. Event Capabilities (`@event`)

Marking a `defcap` with `@event` instructs the VM to emit a structured event into the transaction receipt whenever `(emit-event (MY_EVENT ...))` runs (or when a managed capability is acquired):

```pact
(defcap TODO_CREATED:bool (owner:string id:string title:string)
  @event
  true)

;; Inside create-todo:
(with-capability (OWNER owner id)
  (emit-event (TODO_CREATED owner id title)))
```

Events are indexed automatically by `kda-chainweb-indexer`, matched in `.repl` tests with `expect-emitted`, and asserted in Vitest/Rstest with `expect(res).toEmit(...)`.

## Guards: Generalized Predicates for Asset Control

In Pact, an account is not locked to a single public key — it is locked to a **`guard`**, a first-class value enforced with `(enforce-guard g)`. Pact 5 supports six guard types:

| Guard Type | Constructor / Source | How `(enforce-guard g)` Evaluates |
| --- | --- | --- |
| **Keyset** | `(read-keyset "ks")` | Counts transaction signers matching the keyset's keys (whose capability scopes match the active capabilities) and checks the predicate (`keys-all`, `keys-any`, `keys-2`, or a custom `defun`). |
| **Keyset Reference** | `(keyset-ref-guard "ns.ks")` | Looks up a named keyset in the on-chain keyset registry and enforces it, allowing key rotation without updating every referencing row. |
| **Capability Guard** | `(create-capability-guard (VAULT))` or `(create-capability-pact-guard (VAULT))` | Succeeds **only** while the named capability is currently granted on the VM stack (and, for pact-scoped guards, inside the exact `pact-id`). The gold standard for smart-contract vaults and escrows. |
| **User Guard** | `(create-user-guard (my-pred arg1 arg2))` | Calls a read-only `defun` in a module with the bound arguments; succeeds if the function returns without failing. |
| **Defpact Guard** | `(create-pact-guard "name")` | Succeeds only inside the specific multi-step `defpact` instance (`pact-id`) that created it. |
| **Module Guard** | `(create-module-guard "name")` | Succeeds if the defining module is on the call stack or its admin is held. |

:::warning Prefer Capability Guards Over Module Guards
Pact 5 emits a runtime warning whenever a `ModuleGuard` is enforced: module guards grant authority to *every* function in a module, which is overly broad and planned for removal in a future version of Pact. Use **`(create-capability-guard (MY_VAULT))`** instead — every vault starter in `kadena-rs` (`escrow`, `crowdfund`, `multisig`, `amm`, `nft`) follows this pattern:

```pact
(defcap ESCROW_VAULT () true)

(defun vault-guard:guard ()
  (create-capability-guard (ESCROW_VAULT)))

(defun vault-account:string ()
  (create-principal (vault-guard)))
```
:::

## Principals: Binding Account Names to Guards

A **principal** is a deterministic account name derived directly from a guard using `(create-principal g)`. Because the account name cryptographically embeds its guard, nobody can front-run or squat your account name on another chain with a different keyset.

Always verify incoming account/guard pairs with `(validate-principal guard account)`:

```pact
(enforce (validate-principal guard owner)
  "The owner must be the guard's principal")
```

Pact 5 defines nine principal prefixes (`typeof-principal` returns the two-character prefix, or `""` for non-principals; `is-principal` checks syntax):

| Prefix | Guard Kind | Exact Format | Example / Notes |
| --- | --- | --- | --- |
| `k:` | Single Ed25519 keyset (`keys-all`) | `k:<64 hex chars>` | Standard single-key Kadena account. |
| `w:` | Multi-key or custom-predicate keyset | `w:<43-char base64url Blake2b-256>:<predicate>` | For example `w:<hash>:keys-any` or `w:<hash>:keys-2`. |
| `r:` | Named keyset reference | `r:<keyset-name>` | For example `r:my-app.treasury`. |
| `c:` | Capability guard | `c:<43-char base64url Blake2b-256>` | Deterministic smart-contract vault accounts (`escrow`, `amm`, `multisig`). |
| `u:` | User guard | `u:<function>:<43-char base64url Blake2b-256>` | Hashes the stable JSON of the bound arguments. |
| `m:` | Module guard | `m:<module>:<guard-name>` | Legacy module guard principal. |
| `p:` | Defpact guard | `p:<43-char pact-id>:<name>` | Scoped to a specific `defpact` execution. |
| `q:` | Single SLH-DSA keyset (`keys-all`) | `q:<64\|96\|128 hex chars>` | Post-quantum single-key principal (`Chainweb33` fork). |
| `x:` | SLH-DSA keyset | `x:<43-char base64url Blake2b-256>:<predicate>` | Post-quantum multi-key / custom-predicate keyset (`Chainweb33` fork). |

## Post-Quantum Signatures (SLH-DSA / KIP-0041)

`kadena-rs` includes a native, hardware-accelerated implementation of **FIPS 205 SLH-DSA over SHA-2** (following Kadena's draft KIP-0041 and Chainweb's upcoming `Chainweb33` fork), verified byte-for-byte against NIST ACVP and Chainweb test vectors.

### Supported Parameter Sets

| Scheme Name | Public Key (hex) | Keyset Key Form | Principal Prefix | `post33` Signature Gas |
| --- | --- | --- | --- | --- |
| `SLH-DSA-SHA2-128s` | 64 hex chars (32 bytes) | `q<64 hex>` | `q:<64 hex>` | 816 gas |
| `SLH-DSA-SHA2-192s` | 96 hex chars (48 bytes) | `q<96 hex>` | `q:<96 hex>` | 1,584 gas |
| `SLH-DSA-SHA2-256s` | 128 hex chars (64 bytes) | `q<128 hex>` | `q:<128 hex>` | 3,992 gas |

In a keyset or standalone key position (`pact.toml`, `Transaction#signer`, wallet keysets), an SLH-DSA public key is prefixed with `q` (for example `q<hex>`), which uniquely identifies both the scheme and parameter set by length. In a signed command's `signers` array, the scheme is named explicitly (`SLH-DSA-SHA2-128s`, `-192s`, or `-256s`), the public key is bare hex, and the signature is unpadded base64url (HashSLH-DSA over the command's Blake2b-256 hash with context `CHAINWEB`).

### Generating and Testing Post-Quantum Keys Locally

Generate a post-quantum keypair with `pact keygen`:

```bash
pact keygen --scheme SLH-DSA-SHA2-128s
# Or JSON output:
pact keygen --scheme SLH-DSA-SHA2-256s --json
```

Because no public Chainweb network has activated the `Chainweb33` fork yet, `kadena-rs` keeps released networks (`mainnet01`, `testnet06`, and default `development`) compatible with `chainweb-node 3.2.1`. To opt into `Chainweb33` from genesis locally, pass `--post-quantum` (or set `post-quantum = true` in `[networks.local]` in `pact.toml`):

```bash
# Multi-chain REPL with Chainweb33 post-quantum signatures enabled
pact repl --chains 2 --genesis --post-quantum

# Standalone local devnet with post-quantum signatures enabled
pact devnet start --post-quantum

# HTTP Chainweb server with post-quantum signatures enabled
pact server --chains 2 --genesis --post-quantum
```

:::tip Browser Runtime Size vs. Signing Performance
`kda-pact-crypto`'s SLH-DSA implementation uses multi-threaded tree building natively (signing `128s` in ~3.15 ms on all cores and verifying in 49 µs) and 4-lane WebAssembly SIMD128 in the browser. To keep `@pact-toolbox/wasm` under its 307 KB gzipped budget, the runtime verifies SLH-DSA signatures out of the box while SLH-DSA key generation and signing live exclusively in the signing crates and `@pact-toolbox/dev-wallet`.
:::

## Next Steps

- Learn how Pact orchestrates multi-step transactions and cross-chain transfers in [Defpacts & Cross-Chain SPV](/pact-guide/defpacts-and-crosschain).
- Put capabilities, guards, and events under automated tests in [Testing Contracts (.repl & JS)](/pact-guide/testing).
- Look up every built-in function in the [Pact 5 Builtins Reference](/reference/pact-builtins/).
