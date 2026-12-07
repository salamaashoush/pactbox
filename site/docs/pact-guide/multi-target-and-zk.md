---
title: Multi-Target & Zero-Knowledge Pact
description: Compile a single Pact 5 codebase to Kadena L1, Kadena BN254 Groth16 ZK circuits, Midnight MoonIr, and standalone R1CS/ACIR circuits with static taint auditing and Picus finite-field verification.
---

# Multi-Target & Zero-Knowledge Pact

Pact 5 in `kadena-rs` is a **multi-target smart contract and zero-knowledge compiler**. From one coherent Pact 5 codebase—using `@model` directives and an optional extended type system—you can compile and test contracts across four built-in targets without rewriting business logic in a second DSL:

| Target ID | Curve / Proving System | Execution Model | Primary Build Artifacts |
| :--- | :--- | :--- | :--- |
| `kadena` | Standard Kadena L1 | On-chain Pact 5.4.1 | Standard `.pact` module (desugared for L1) |
| `kadena-zk` | BN254 (`alt_bn128`) Groth16 | Off-chain witness prover + on-chain Pact verifier | `artifacts/<fn>.circuit.json`, `.acir.json`, `-verifier.pact`, `.vk.bin`, `.pk.bin` |
| `midnight` | BLS12-381 (`midnight-plonk`) | Direct Pact 5 to `MoonIr` (zero JS / zero Compact) | `managed/<module>/compiler/contract.mpir`, `contract-info.json`, `contract-manifest.json` |
| `zk-circuit` | BN254 (`alt_bn128`) | Stateless standalone ZK circuits (no DB builtins) | `artifacts/<fn>.circuit.json`, `.r1cs.json`, `.acir.json` |

```mermaid
flowchart TD
  Src["Pact 5 Source (.pact) + @model Directives + Virtual zk Stdlib"] --> Parse["Unified Parser & Lowering (strict Pact 5.4.1 or [language] extensions)"]
  Parse --> Check["Static Typecheck + Target Validation + PC-Taint Privacy Audit"]
  Check --> K["kadena: emit-kadena (.pact)"]
  Check --> KZK["kadena-zk: CircuitIr -> R1CS -> BN254 Groth16 + Hardened *-verifier.pact"]
  Check --> M["midnight: Direct Lowering -> MoonIr CBOR (contract.mpir + manifest)"]
  Check --> ZKC["zk-circuit: Stateless CircuitIr + R1CS JSON + ACIR JSON"]
  KZK --> Picus["pact zk audit: Compositional Picus SMT Uniqueness Check"]
```

## Configuring Targets & Extended Syntax in `pact.toml`

Standard `kadena` projects remain **100% strict Pact 5.4.1** by default. When you target `kadena-zk` or `midnight`, extended types and syntax sugars turn on automatically (unless explicitly set to `false` in `[language]`).

```toml
[project]
name = "shielded-vote"
namespace = "free"
contracts = ["pact/**/*.pact"]
tests = ["pact/**/*.repl"]
target = "kadena-zk"
# Optional: compile for multiple targets
targets = ["kadena-zk", "midnight"]

[language]
extended-types = true
syntax-sugars = true

[zk]
system = "groth16-bn254"       # "groth16-bn254", "ultrahonk-bn254", or "midnight-plonk"
verifier-mode = "pure-pact"    # "pure-pact" or "chainweb-plugin"
merkle-depth = 20              # 1 to 64

[target.midnight]
network = "local"
```

:::info Optional Namespace for Non-Kadena Targets
`[project].namespace` is required when `target` or `targets` includes `kadena` or `kadena-zk`, and optional for standalone `midnight` or `zk-circuit` projects. Any `[target.<id>]` table enforces the same zero-secret guardrails as the rest of `pact.toml`.
:::

### Opt-In `[language]` Extensions

- **`extended-types = true`** adds fixed-width and cryptographic types:
  - **Primitives:** `u8`, `u16`, `u32`, `u64`, `u128`, `i64`, `i128`, `field`, `bytes16`, `bytes32`, `bytes64`, `pubkey`, `contract-addr`, `jubjub-point`, `counter`, `nullifier`.
  - **Parameterized types:** `bytes`, `vec`, `maybe`, `either`, `cell`, `map`, `set`, `list`, `merkle-tree`, `historic-merkle-tree`, `private-tree`, `nullifier`.
- **`syntax-sugars = true`** adds concise module and expression forms:
  - **Module forms:** `defcircuit`, `definit`, `defledger`, `defenum`.
  - **Expressions:** pattern matching (`match`) and object field punning (`{ 'x, 'y }`).

### Target `@model` Directives

Target metadata lives inside standard `@model [...]` annotations so files remain valid Pact 5:

- **Module level:** `(target "kadena-zk")`, `(targets ["kadena-zk" "midnight"])`, `(zk-system "groth16-bn254")`, `(ledger-table ...)`, `(private-table ...)`, `(nullifier-table ...)`.
- **Schema level:** `(private ...)`, `(public ...)`, `(field-bits ...)`.
- **Function / capability / step level:** `(zk)`, `(witness ...)`, `(public ...)`, `(private ...)`, `(circuit-bound ...)`, `(field-bits ...)`, `(constructor)`.

## The Virtual `zk` Standard Library (`pact-std:///zk.pact`)

Whenever a module references `zk.*` (or uses `(use zk)`) under a ZK target, the compiler, REPL, and LSP automatically provide the virtual standard library `pact-std:///zk.pact`. Because `zk.pact` is itself valid Pact 5.4.1, contracts using it even run as a functional shim on standard Kadena L1:

| Function | Signature | Behavior on ZK Targets |
| :--- | :--- | :--- |
| `zk.witness` | `(name:string)` | Introduces a **private witness** input (tainted `Private`). On L1 shim: `(read-msg name)`. |
| `zk.disclose` | `(x)` | **Explicit declassification boundary** discharging `Private` taint to `Public`. |
| `zk.checkpoint` | `():bool` | Marks an explicit ZK circuit checkpoint boundary. |
| `zk.commit` | `(value nonce)` | Hiding commitment (Poseidon hash over integers / field elements). |
| `zk.persistent-hash` | `(items:list)` | Domain-separated persistent hash (Midnight `persistentHash` / Poseidon fold). |
| `zk.transient-hash` | `(items:list)` | Domain-separated transient hash (Midnight `transientHash` / Poseidon fold). |
| `zk.merkle-member` | `(root leaf):bool` | Verifies binary Poseidon Merkle inclusion using `zk.merkle-step` (`{ sibling, is-right }`) witnesses. |
| `zk.own-public-key` | `():string` | Reads the authenticated caller's public key witness (`env-caller` in REPL). |
| `zk.verify-ed25519` | `(msg:string sig:string pk:string):bool` | In-circuit Ed25519 signature verification. |
| `zk.verify-p256` | `(msg:string sig:string pk:string):bool` | In-circuit secp256r1 (P-256) ECDSA verification. |
| `zk.verify-secp256k1` | `(msg:string sig:string pubkey:string):bool` | In-circuit secp256k1 ECDSA verification. |
| `zk.hash-to-curve` | `(x:integer):integer` | Hashes a field element onto the embedded curve. |
| `zk.account-id` | `(sk:string):string` | Deterministic account identifier from a secret key. |
| `zk.caller-contract` | `():object` | Authenticated cross-contract caller on Midnight (`{ "is-some": ..., "value": ... }`). |

## Static Taint & Privacy Auditing

Zero-knowledge bugs most commonly happen when a private witness accidentally leaks into a public return value, event, ledger write, or control-flow branch (an **implicit flow**).

`kda-pact-target` runs a sound, **field-sensitive, closure-aware, PC-taint static analyzer** over a two-point lattice (`Public < Private`) before any circuit or backend code is emitted:

- **Taint sources:** `(zk.witness ...)`, `@model [(witness ...)]` parameters, `(private-table ...)` reads, and `(private ...)` schema fields.
- **Taint propagation:** Tracks taint through expressions, objects (per field), lists, closures, higher-order combinators (`compose`, `where`, `select`, `fold-db`), `defcap` bodies, `defpact` `yield`/`resume` steps, intra-module calls (fixed-point SCC analysis), and program-counter (PC) branches (`if`, `and`, `or`, `try`, `enforce`).
- **Taint-preserving crypto:** Cryptographic primitives (`hash-poseidon`, `zk.commit`, `zk.persistent-hash`, `zk.transient-hash`) are **taint-preserving**—they do **not** silently declassify private data. You must explicitly wrap intentionally public commitments or nullifiers in `(zk.disclose ...)` so every privacy boundary is auditable in code review.

If private data reaches a public sink without `zk.disclose`, compilation fails with diagnostic code `zk-taint-leak` (other target diagnostics include `zk-unbounded`, `zk-unsupported-builtin`, `zk-meta-syntax`, and `target-incompatible`).

```pact
(module secret-commit GOVERNANCE
  @model [ (target "kadena-zk") ]
  (defcap GOVERNANCE () true)

  ;; Clean: private secret & nonce are hashed, and only the commitment is disclosed
  (defun verify-commit:bool (expected-commitment:integer)
    @model [ (zk) ]
    (let* ( (secret (zk.witness "secret"))
            (nonce  (zk.witness "nonce"))
            (computed (zk.commit secret nonce)) )
      (enforce (= (zk.disclose computed) expected-commitment)
        "Commitment mismatch")
      true))

  ;; Rejected with [zk-taint-leak]: returns raw private witness without zk.disclose
  (defun leaky-fn:integer ()
    @model [ (zk) ]
    (zk.witness "secret"))
)
```

## Building Targets with `pact build`

Use `pact build` to validate, taint-audit, and emit artifacts for any of the four targets:

```bash
# Auto-selects from [project].target in pact.toml or @model [(target ...)]
pact build pact/secret-commit.pact --out ./build

# Override target explicitly and emit a machine-readable JSON build report
pact build pact/secret-commit.pact --target kadena-zk --out ./build --json
pact build pact/shielded-vote.pact --target midnight --out ./build
pact build pact/secret-commit.pact --target zk-circuit --out ./build
pact build pact/secret-commit.pact --target kadena --out ./build
```

### Emitted Artifacts by Target

- **`kadena-zk`** (per `@model [(zk)]` function):
  - `artifacts/<fn>.circuit.json` — deterministic `CircuitIr` JSON
  - `artifacts/<fn>.acir.json` — deterministic ACIR JSON
  - `artifacts/<fn>-verifier.pact` — hardened pure-Pact 5.4.1 BN254 Groth16 verifier
  - `artifacts/<fn>.vk.bin` — canonical compressed verifying key
  - `artifacts/<fn>.pk.bin` — compressed `ark-groth16` proving key
- **`zk-circuit`** (stateless circuits, per `@model [(zk)]` function):
  - `artifacts/<fn>.circuit.json`, `artifacts/<fn>.r1cs.json`, `artifacts/<fn>.acir.json`
- **`midnight`** (per module):
  - `managed/<module>/compiler/contract.mpir` — canonical RFC 8949 CBOR `MoonIr`
  - `managed/<module>/compiler/contract-info.json` — circuit/ledger metadata
  - `managed/<module>/compiler/contract-manifest.json` — v1 SHA-256 manifest certifying every emitted file

## Kadena ZK: BN254 Groth16 Pipeline (`pact zk`)

For granular control over the full BN254 Groth16 lifecycle—compilation, setup, proving, native verification, and Picus SMT auditing—use the `pact zk` subcommands:

```bash
# 1. Lower @model [(zk)] functions to CircuitIr, R1CS, and ACIR stats/files
pact zk compile pact/secret-commit.pact --fn verify-commit --out ./artifacts

# 2. Generate BN254 Groth16 keys (.pk.bin, .vk.bin, .vk-hash) and hardened -verifier.pact
pact zk setup pact/secret-commit.pact --fn verify-commit --out ./artifacts

# 3. Synthesize witness and generate a real BN254 Groth16 proof JSON bundle
pact zk prove pact/secret-commit.pact \
  --fn verify-commit \
  --pk ./artifacts/verify-commit.pk.bin \
  --public '{"expected-commitment": "123456789"}' \
  --witness '{"secret": "42", "nonce": "999"}' \
  --out ./artifacts/proof.json

# 4. Verify the proof natively against the canonical compressed verifying key
pact zk verify \
  --vk ./artifacts/verify-commit.vk.bin \
  --proof ./artifacts/proof.json
```

`pact zk prove` writes a JSON bundle containing `function`, `proof_bytes` (base64url), `proof_coords`, `pact_literal` (ready to pass directly to the on-chain verifier), and `public_inputs`.

### Hardened Pure-Pact Verifier (`*-verifier.pact`)

The emitted `*-verifier.pact` module is self-contained Pact 5.4.1 built on Kadena's native BN254 primitives (`point-add`, `scalar-mult`, `pairing-check`). It exposes both `verify-proof:bool` and `enforce-proof:bool`, and embeds mandatory adversarial security checks:

1. Exact `BN254_FQ` base-field and `BN254_FR` scalar-field prime constants.
2. Canonical scalar range check (`0 <= x < BN254_FR`) on every public input—defeating `nullifier + r` modular aliasing double-spends.
3. Canonical base-field coordinate checks (`0 <= coord < BN254_FQ`), non-infinity checks on proof points `(A, B, C)`, and exact G2 `Fq2` list arity (`length = 2`) matching `[c0, c1]` coefficient order.
4. Exact public input count enforcement and hardcoded 4-element literal lists passed to `pairing-check` (eliminating dynamic zip truncation attacks).

:::danger Trusted Setup Warning
`pact zk setup` and `pact build --target kadena-zk` generate **single-party local Groth16 keys** using local OS entropy for development and testing. Before deploying a Groth16 verifier to production, conduct a multi-party trusted-setup (MPC) ceremony so no single party retains the toxic waste.
:::

### Picus Finite-Field Uniqueness Auditing (`pact zk audit`)

Underconstrained circuits are the #1 source of catastrophic ZK vulnerabilities: a prover can supply two different witnesses for the same public inputs and forge invalid proofs.

`pact zk audit` runs **compositional Picus SMT uniqueness auditing** (`kda-pact-verify::ff_audit`) on your lowered circuits:

```bash
# Auto-selects cvc5 with native finite-field theory (QF_FF / QF_UFFF) when available,
# falling back to Z3 modular arithmetic (QF_NIA / QF_UFNIA)
pact zk audit pact/secret-commit.pact

# Force a specific solver or inspect the generated SMT-LIB2 uniqueness query
pact zk audit pact/secret-commit.pact --fn verify-commit --solver cvc5
pact zk audit pact/secret-commit.pact --fn verify-commit --smtlib > uniqueness.smt2
```

Each audited function reports one of three verdicts:
- **`UNIQUE`** (exit code `0`) — Proven deterministic/uniquely constrained over the BN254 scalar field.
- **`UNDERCONSTRAINED`** (exit code `1`) — Prints a concrete counterexample (`public_inputs`, `witness_a`, `output_a`, `witness_b`, `output_b`) showing two distinct satisfying assignments.
- **`UNKNOWN`** (exit code `1`, or exit code `2` on solver error) — Solver timed out or could not decide uniqueness.

## Midnight Target & Local Midnight Devnet

The `midnight` backend compiles Pact 5 directly to **Midnight `MoonIr`** (`contract.mpir` encoded as canonical RFC 8949 CBOR) with **zero JavaScript and zero `.compact` intermediates**. Downstream ZKIR v3.2, proving keys, and verifier keys are derived straight from `contract.mpir` by `moonproof-zkir-compiler`.

### Running a Local Midnight Devnet (`pact devnet midnight`)

`pact` manages the full local Midnight Docker Compose stack (`midnightntwrk/midnight-node`, `midnightntwrk/indexer-standalone`, and `midnightntwrk/proof-server`):

```bash
# Start the local Midnight devnet stack (detached by default)
pact devnet midnight start

# Inspect running status and endpoints:
#   midnight-node: ws://127.0.0.1:9944
#   indexer:       http://127.0.0.1:8088
#   proof-server:  http://127.0.0.1:6300
pact devnet midnight status
pact devnet midnight status --json

# Stream logs for all services or one service (midnight-node | indexer | proof-server)
pact devnet midnight logs proof-server --follow

# Stop containers (preserving volumes) or wipe all persisted state
pact devnet midnight stop
pact devnet midnight reset
```

You can run multiple isolated instances using `--name <INSTANCE>` and override ports with `--node-port`, `--indexer-port`, and `--proof-server-port`.

## Testing ZK & Multi-Target Contracts in `.repl`

The REPL provides dedicated target, witness, proof, and privacy-audit builtins (and matching CLI flags on `pact run`, `pact test`, and `pact repl`: `--target`, `--prove`, `--verify-zkir`, `--privacy-audit off|report|fail`):

```pact
;; Switch target runtime and configure execution & audit policies
(env-target "kadena-zk")
(env-zk-mode "prove")            ;; "check", "prove", or "prove-onchain"
(env-privacy-audit "fail")       ;; "off", "report", or "fail"

(begin-tx "Load and audit ZK module")
(load "secret-commit.pact")
(commit-tx)

;; Assert the entire module (or a single function) has zero privacy/taint leaks
(expect-privacy-clean "secret-commit")
(expect-privacy-clean "secret-commit" "verify-commit")

;; Assert a leaky definition is rejected with a taint error
(expect-taint-error "raw witness return leaks"
  (load "leaky.pact"))

;; Inspect circuit constraint statistics and assert a constraint budget
(zk-stats "secret-commit" "verify-commit")
(expect-zk-constraints "commit stays under 2000 constraints"
  "secret-commit" "verify-commit" 2000)

;; Supply private witnesses and execute with real BN254 Groth16 proving
(begin-tx "Execute with private witnesses")
(env-witness { "secret": 42, "nonce": 999 })
(expect "commitment verifies" true
  (secret-commit.verify-commit (zk.commit 42 999)))
(commit-tx)
```

### Complete Multi-Target REPL Extension Summary

| Builtin | Purpose |
| :--- | :--- |
| `(env-target)` / `(env-target target)` | Query or switch the active target runtime (`"kadena"`, `"kadena-zk"`, `"midnight"`, `"zk-circuit"`). |
| `(env-witness obj)` | Bind private witness values for `zk.witness` (pass `{}` to clear). |
| `(env-caller hex)` | Set the caller public key for `zk.own-public-key`. |
| `(env-init data)` / `(deploy-contract mod args)` | Provide constructor data and deploy a stateful target contract (such as Midnight `definit`). |
| `(env-zk-mode mode)` | Choose `"check"` (fast witness check), `"prove"` (real Groth16 proof + native verify), or `"prove-onchain"` (verify via emitted Pact verifier). |
| `(env-zk-verify bool)` | Enable or disable live ZKIR v3.2 transcript verification during `midnight` simulation. |
| `(env-privacy-audit policy)` | Set automatic taint audit policy on module load (`"off"`, `"report"`, `"fail"`). |
| `(env-ledger-state mod [field])` | Inspect simulated target ledger ADT state (Midnight). |
| `(zk-merkle-path mod field leaf [index])` | Compute a Merkle inclusion path for a leaf in a target Merkle tree. |
| `(zk-audit mod [fn])` | Run static privacy/taint audit and return `{ target, module, clean, findings }`. |
| `(zk-stats mod fn)` | Return circuit wire/constraint/opcode statistics for a ZK function. |
| `(expect-privacy-clean mod [fn])` | Test assertion requiring a clean privacy/taint audit. |
| `(expect-taint-error name [msg] expr)` | Test assertion requiring `expr` to fail with a `zk-taint-leak` error. |
| `(expect-zk-constraints name mod fn max)` | Test assertion enforcing an upper bound on circuit constraints or instructions. |

## Next Steps

- Browse every `zk.*` primitive in the [ZK Builtins Reference](/reference/pact-builtins/zk) and every REPL helper in [REPL Extensions Reference](/reference/pact-builtins/repl-extensions).
- Pair ZK privacy auditing with mathematical contract proofs in [Formal Verification](/pact-guide/formal-verification).
