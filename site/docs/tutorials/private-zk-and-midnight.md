---
title: "Tutorial: Private ZK & Midnight Contracts in Pact 5"
description: Write one privacy-preserving Pact 5 module targeting both Kadena BN254 Groth16 (kadena-zk) and Midnight MoonIr (midnight), audit privacy taint in .repl, generate & Picus-audit Groth16 proofs, and run a local Midnight devnet.
---

# Tutorial: Private ZK & Midnight Contracts in Pact 5

Zero-knowledge applications usually force you into two different languages—one DSL for circuits and another for on-chain contracts—and then force a complete rewrite if you target a second privacy network.

In `kadena-rs`, **one Pact 5 module** compiles directly to both:

1. **Kadena ZK (`kadena-zk`)** — BN254 (`alt_bn128`) Groth16 circuits, proving/verifying keys, and a hardened pure-Pact 5.4.1 verifier module backed by Kadena's native `pairing-check` primitive.
2. **Midnight (`midnight`)** — Direct Pact 5 lowering to canonical RFC 8949 CBOR **`MoonIr`** (`contract.mpir`) with **zero JavaScript and zero `.compact` intermediates**.

In this tutorial, you will build a privacy-preserving **commitment & nullifier claim verifier** in Pact 5, audit it for accidental privacy leaks in `.repl`, compile and generate a real BN254 Groth16 proof with Picus SMT uniqueness auditing, and compile the exact same Pact logic to Midnight `MoonIr` alongside a local Midnight devnet.

## What You'll Build

```mermaid
flowchart TD
  Toml["pact.toml ([language], [zk], [target.midnight])"] --> Pact["pact/private_claim.pact (@model [(targets [kadena-zk midnight])])"]
  Pact --> Audit["Static PC-Taint Audit in .repl (expect-privacy-clean / expect-taint-error)"]
  Pact --> KZK["pact zk compile / setup / prove / verify / audit"]
  KZK --> Verifier["artifacts/verify-claim-verifier.pact (Hardened BN254 Groth16)"]
  KZK --> Picus["Picus SMT Audit (UNIQUE / UNDERCONSTRAINED)"]
  Pact --> Midnight["pact build --target midnight"]
  Midnight --> Mpir["managed/private_claim/compiler/contract.mpir (MoonIr CBOR)"]
  Mpir --> Devnet["pact devnet midnight start (node + indexer + proof-server)"]
```

By the end of this tutorial, you will have:

1. A multi-target `pact.toml` enabling extended types, syntax sugars, `[zk]` settings, and `[target.midnight]`.
2. A single Pact module (`private-claim`) using `zk.witness`, taint-preserving `zk.commit` and `zk.persistent-hash`, and explicit `zk.disclose` declassification boundaries.
3. A `.repl` test suite proving zero privacy leaks (`expect-privacy-clean`), rejecting leaky contracts (`expect-taint-error`), and bounding circuit size (`expect-zk-constraints`).
4. A real BN254 Groth16 proof verified natively (`pact zk verify`), a pure-Pact on-chain verifier (`verify-claim-verifier.pact`), and a Picus finite-field uniqueness proof (`pact zk audit`).
5. A compiled Midnight `MoonIr` bundle (`contract.mpir`, `contract-info.json`, `contract-manifest.json`) ready for your local Midnight devnet (`pact devnet midnight start`).

## Prerequisites

- The `pact` CLI installed (`pact --version`) — see [Installation](/getting-started/installation).
- Optional for Step 4 (`pact zk audit`): **cvc5** (recommended, with native finite-field `QF_FF` support) or **Z3** (`brew install cvc5` or `brew install z3`).
- Optional for Step 5 (`pact devnet midnight`): **Docker** with Docker Compose (`docker compose version`).

:::tip Try it in the Browser Playground ↗
Want to test `zk.commit`, `zk.witness`, `expect-privacy-clean`, and BN254 Groth16 proving in WebAssembly before setting up locally? Try the [Browser Playground ↗](/playground/)!
:::

---

## Step 1: Configure `pact.toml` for Multi-Target ZK & Midnight

Create a new directory for the project and initialize `pact.toml`:

```bash
mkdir private-claim && cd private-claim
mkdir -p pact
```

Write `pact.toml` with `[language]`, `[zk]`, and `[target.midnight]` configured:

```toml
[project]
name = "private-claim"
namespace = "free"
contracts = ["pact/**/*.pact"]
tests = ["pact/**/*.repl"]
target = "kadena-zk"
targets = ["kadena-zk", "midnight"]

[language]
extended-types = true
syntax-sugars = true

[zk]
system = "groth16-bn254"
verifier-mode = "pure-pact"
merkle-depth = 20

[target.midnight]
network = "local"
```

**What just happened?**

- `target = "kadena-zk"` sets the default build target, while `targets = ["kadena-zk", "midnight"]` declares that this project ships for both Kadena ZK and Midnight.
- `[language]` opts into Pact's extended cryptographic/fixed-width type system (`u8`..`u128`, `field`, `bytes32`, `maybe`, `merkle-tree`, etc.) and syntax sugars (`defcircuit`, `definit`, `defledger`, `match`). Standard `kadena` projects without these sections remain 100% strict Pact 5.4.1.
- `[zk]` configures the BN254 Groth16 proving system and `"pure-pact"` verifier generation (using Kadena's native `pairing-check`, `point-add`, and `scalar-mult` builtins).
- `[target.midnight]` sets Midnight target options (`network = "local"`) while enforcing the same zero-secret manifest rules as the rest of `pact.toml`.

---

## Step 2: Write a Portable Private Contract (`private-claim`)

Now write `pact/private_claim.pact`. The module lets a user prove—without revealing their private `secret` or `nonce`—that:

1. They know a `(secret, nonce)` pair matching a public `expected-commitment` (`zk.commit`).
2. They derive a deterministic, epoch-scoped nullifier (`zk.persistent-hash [secret epoch]`) to prevent double-claims without linking claims across epochs.

```pact
(module private-claim GOVERNANCE
  @doc "Privacy-preserving commitment and epoch-scoped nullifier verifier targeting both Kadena BN254 Groth16 and Midnight MoonIr."
  @model [(targets ["kadena-zk" "midnight"])]

  (defcap GOVERNANCE () true)

  (defun verify-claim:integer (expected-commitment:integer epoch:integer)
    @doc "Proves knowledge of (secret, nonce) matching EXPECTED-COMMITMENT and discloses an epoch-scoped nullifier."
    @model
      [ (zk)
        (public expected-commitment epoch)
        (circuit-bound { 'max-constraints: 8192 }) ]
    (let* ( (secret:integer (zk.witness "secret"))
            (nonce:integer  (zk.witness "nonce"))
            (computed:integer (zk.commit secret nonce))
            (nullifier:integer (zk.persistent-hash [secret epoch])) )
      (enforce (= (zk.disclose computed) expected-commitment)
        "Commitment mismatch")
      (zk.checkpoint)
      (zk.disclose nullifier)))
)
```

Also create a deliberately buggy sibling file `pact/leaky_claim.pact` so you can watch the static taint analyzer catch an accidental privacy leak in Step 3:

```pact
(module leaky-claim GOVERNANCE
  @model [(target kadena-zk)]

  (defcap GOVERNANCE () true)

  ;; BUG: returns a private witness directly without zk.disclose!
  (defun leaked-secret:integer ()
    @model [(zk)]
    (zk.witness "secret"))
)
```

**What just happened?**

- `@model [(targets ["kadena-zk" "midnight"])]` declares multi-target compatibility (while single-target modules use `(target kadena-zk)` or `(target "kadena-zk")`).
- `@model [(zk)]` marks `verify-claim` for circuit lowering on both backends.
- Whenever a module references `zk.*`, the compiler, REPL, and LSP automatically inject the virtual standard library `pact-std:///zk.pact`.
- Notice we intentionally used portable `zk.commit` and `zk.persistent-hash` rather than the BN254-only `hash-poseidon` builtin: `hash-poseidon` works on `kadena-zk` (BN254) but is rejected on `midnight` (BLS12-381). Using `zk.commit` and `zk.persistent-hash` lets the **same Pact code** lower natively to both curves!
- Both `zk.commit` and `zk.persistent-hash` are **taint-preserving**: their outputs remain `Private` until you explicitly wrap intentionally public outputs in `(zk.disclose ...)`. Every privacy boundary is visible in code review.

---

## Step 3: Run Static Privacy & Taint Audits in `.repl`

Create `pact/private_claim.repl` to test privacy cleanliness, taint rejection, circuit constraint budgets, and real witness execution right inside `pact test`:

```pact
;; Configure the Kadena ZK target runtime with strict privacy auditing
(env-target "kadena-zk")
(env-zk-mode "prove")
(env-privacy-audit "fail")

(begin-tx "Load private-claim and verify zero privacy leaks")
(load "private_claim.pact")
(commit-tx)

;; 1. Assert the entire module and function pass static PC-taint auditing
(expect-privacy-clean "private-claim")
(expect-privacy-clean "private-claim" "verify-claim")

;; 2. Assert that an undisclosed witness leak is rejected with [zk-taint-leak]
(expect-taint-error "undisclosed witness return is rejected"
  (load "leaky_claim.pact"))

;; 3. Inspect circuit constraint counts and enforce an upper budget
(zk-stats "private-claim" "verify-claim")
(expect-zk-constraints "verify-claim stays within 2000 R1CS constraints"
  "private-claim" "verify-claim" 2000)

;; 4. Execute with private witnesses and live BN254 Groth16 proving
(begin-tx "Valid witness produces expected nullifier and passes proof")
(env-witness { "secret": 123456789, "nonce": 42000 })
(let* ( (expected-commit (zk.commit 123456789 42000))
        (expected-null   (zk.persistent-hash [123456789 7])) )
  (expect "verify-claim discloses the exact epoch nullifier"
    expected-null
    (private-claim.verify-claim expected-commit 7)))
(commit-tx)

;; 5. Wrong private witness must fail commitment enforcement
(begin-tx "Forged witness fails commitment check")
(env-witness { "secret": 999999, "nonce": 42000 })
(let ((expected-commit (zk.commit 123456789 42000)))
  (expect-failure "wrong secret rejected" "Commitment mismatch"
    (private-claim.verify-claim expected-commit 7)))
(rollback-tx)
```

Run the `.repl` suite:

```bash
pact test pact/private_claim.repl
```

Expected output:

```text
pact/private_claim.repl
  ✓ Load private-claim and verify zero privacy leaks
  ✓ expect-privacy-clean private-claim
  ✓ expect-privacy-clean private-claim.verify-claim
  ✓ undisclosed witness return is rejected
  ✓ verify-claim stays within 2000 R1CS constraints
  ✓ Valid witness produces expected nullifier and passes proof
  ✓ Forged witness fails commitment check
```

**What just happened?**

- `(env-privacy-audit "fail")` enabled the field-sensitive, closure-aware PC-taint analyzer on every module load—automatically rejecting `leaky_claim.pact` with a `zk-taint-leak` error because `leaked-secret` returned `(zk.witness "secret")` without `(zk.disclose ...)`.
- `(env-zk-mode "prove")` didn't just run the Pact interpreter shim: it synthesized real R1CS witnesses, generated a real BN254 Groth16 proof, and verified it cryptographically during the test!
- `(expect-zk-constraints ...)` locked in a regression budget on your circuit's R1CS constraint count.

---

## Step 4: Compile, Setup, Prove, Verify & Picus-Audit on Kadena ZK (`pact zk`)

Now walk through the full standalone **Kadena BN254 Groth16** CLI pipeline on `pact/private_claim.pact`.

### 1. Lower to `CircuitIr`, R1CS, and ACIR

```bash
pact zk compile pact/private_claim.pact --fn verify-claim --out ./artifacts
```

Expected output:

```text
compiled private-claim.verify-claim (bn254-fr) hash=<circuit-hash>
  circuit: wires=... gates=... public=2 witnesses=2 outputs=1
  r1cs:    variables=... constraints=... public_wires=...
  acir:    opcodes=...
```

This writes `artifacts/verify-claim.circuit.json`, `artifacts/verify-claim.r1cs.json`, and `artifacts/verify-claim.acir.json`.

### 2. Generate Groth16 Keys & the Hardened Pure-Pact Verifier

```bash
pact zk setup pact/private_claim.pact --fn verify-claim --out ./artifacts
```

This emits four artifacts in `./artifacts/`:

- `verify-claim.pk.bin` — compressed `ark-groth16` proving key (kept by the prover).
- `verify-claim.vk.bin` — canonical compressed verifying key.
- `verify-claim.vk-hash` — hash digest identifying the verifying key.
- `verify-claim-verifier.pact` — a self-contained, hardened Pact 5.4.1 verifier module exposing `verify-proof:bool` and `enforce-proof:bool` over Kadena's native `pairing-check`, `point-add`, and `scalar-mult` primitives, complete with canonical `BN254_FQ` / `BN254_FR` range checks to defeat modular aliasing double-spends.

:::warning Development Keys Only
`pact zk setup` uses local OS entropy to generate single-party development keys. Before deploying a Groth16 verifier to production, run a multi-party trusted-setup (MPC) ceremony so no single party retains toxic waste.
:::

### 3. Generate & Verify a Real BN254 Groth16 Proof

First compute the exact BN254 Poseidon commitment matching `secret = 123456789` and `nonce = 42000` using `pact repl --target kadena-zk`:

```bash
COMMITMENT=$(printf '(zk.commit 123456789 42000)\n' | pact repl --target kadena-zk | tail -n 1)
echo "Commitment: ${COMMITMENT}"
```

Now synthesize the witness and generate a compressed BN254 Groth16 proof JSON bundle:

```bash
pact zk prove pact/private_claim.pact \
  --fn verify-claim \
  --pk ./artifacts/verify-claim.pk.bin \
  --public "{\"expected-commitment\": \"${COMMITMENT}\", \"epoch\": \"7\"}" \
  --witness '{"secret": "123456789", "nonce": "42000"}' \
  --out ./artifacts/proof.json
```

Verify the proof natively against `verify-claim.vk.bin`:

```bash
pact zk verify \
  --vk ./artifacts/verify-claim.vk.bin \
  --proof ./artifacts/proof.json
```

Expected output:

```text
VALID
```

Inspect `./artifacts/proof.json`—it contains `proof_bytes` (base64url), `proof_coords`, `public_inputs`, and `pact_literal` ready to pass directly into `(verify-claim-verifier.enforce-proof ...)` on Kadena L1.

### 4. Run Compositional Picus Finite-Field Uniqueness Auditing (`pact zk audit`)

Even a valid Groth16 proof can be forged if a circuit is **underconstrained** (allowing two different witnesses for the same public inputs). Audit your circuit with `pact zk audit`:

```bash
# Auto-selects cvc5 (QF_FF native finite-field theory) if installed, falling back to Z3
pact zk audit pact/private_claim.pact --fn verify-claim

# Or dump the self-contained SMT-LIB2 uniqueness query for inspection without running a solver
pact zk audit pact/private_claim.pact --fn verify-claim --smtlib > ./artifacts/verify-claim-uniqueness.smt2
```

A sound circuit prints `UNIQUE` and exits with code `0`. If a circuit ever has a missing constraint, `pact zk audit` reports `UNDERCONSTRAINED` (exit code `1`) and prints a concrete counterexample (`public_inputs`, `witness_a`, `output_a`, `witness_b`, `output_b`).

---

## Step 5: Compile the Same Contract to Midnight `MoonIr` & Run a Local Midnight Devnet

Now compile the **exact same `pact/private_claim.pact` file** directly to Midnight's `MoonIr` binary format (`contract.mpir`):

```bash
pact build pact/private_claim.pact --target midnight --out ./build-midnight --json
```

Inspect the emitted directory tree:

```text
build-midnight/
└── managed/
    └── private_claim/
        └── compiler/
            ├── contract.mpir            # Canonical RFC 8949 CBOR MoonIr
            ├── contract-info.json       # Circuit and ledger metadata
            └── contract-manifest.json   # SHA-256 manifest certifying every emitted file
```

Notice there are **zero `.compact` files and zero `.js` intermediates**—`kda-pact-target-midnight` lowered your Pact 5 AST directly into `MoonIr` CBOR!

### Launch a Local Midnight Devnet (`pact devnet midnight`)

To test Midnight contracts against a live local node, standalone indexer, and proof server, start the managed Docker Compose stack with one command:

```bash
# Start midnight-node, indexer-standalone, and proof-server (detached)
pact devnet midnight start

# Check live health and endpoints
pact devnet midnight status
```

Expected endpoints reported by `pact devnet midnight status`:

- **`midnight-node`**: `ws://127.0.0.1:9944`
- **`indexer`**: `http://127.0.0.1:8088`
- **`proof-server`**: `http://127.0.0.1:6300`

Stream proof server logs while testing, and stop or reset the stack when done:

```bash
pact devnet midnight logs proof-server --follow
pact devnet midnight stop
# Or wipe persisted Docker volumes completely:
pact devnet midnight reset
```

**What just happened?**

- From **one Pact 5 source file** (`pact/private_claim.pact`), you proved privacy safety statically in `.repl`, generated and Picus-audited a BN254 Groth16 proof + pure-Pact Kadena verifier, and emitted a zero-JS Midnight `MoonIr` bundle (`contract.mpir`) ready for your local Midnight devnet.

---

## Next Steps

- Explore every target directive (`private-table`, `nullifier-table`, `ledger-table`, `field-bits`), extended type, and REPL audit builtin in [Multi-Target & Zero-Knowledge Pact](/pact-guide/multi-target-and-zk).
- Browse all `zk.*` primitives in the [ZK Builtins Reference](/reference/pact-builtins/zk) and every CLI flag in the [CLI Reference](/reference/cli).
- Combine ZK uniqueness auditing with contract-level SMT proofs in [Formal Verification](/pact-guide/formal-verification).
