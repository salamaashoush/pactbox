---
title: "REPL Extensions (kadena-rs)"
description: "kadena-rs REPL builtins for multi-chain SPV simulation, formal verification (`verify`), target switching (`env-target`), ZK witness/audit helpers, and contract deployment."
---

<!-- Auto-generated from crates/kda-pact-repl/docs/extensions/Repl/ by site/scripts/generate-pact-reference.mjs. Do not edit by hand. -->

# REPL Extensions (kadena-rs)

kadena-rs REPL builtins for multi-chain SPV simulation, formal verification (`verify`), target switching (`env-target`), ZK witness/audit helpers, and contract deployment. Generated directly from `crates/kda-pact-repl/docs/extensions/Repl/` — the exact documentation embedded in `pact repl`, `pact doc`, and the Pact 5 language server.

> **23 documented functions** in this category. Run `pact doc <name>` in your terminal or hover any symbol in your editor to inspect the same reference inline.

| Function | Summary |
| --- | --- |
| [`continue-pact-with-proof`](#continue-pact-with-proof) | Use `continue-pact-with-proof` to continue a cross-chain defpact on the current chain of a network started with `env-chains`, redeeming a... |
| [`deploy-contract`](#deploy-contract) | Explicitly deploy or initialize a loaded module on the active target backend. |
| [`env-auto-mine`](#env-auto-mine) | Use `env-auto-mine` to control whether `commit-tx` seals a block on every chain of a network started with `env-chains`. |
| [`env-caller`](#env-caller) | Set the active caller public key (32-byte hex) for Midnight `ownPublicKey()` simulation. |
| [`env-chains`](#env-chains) | Use `env-chains` to start the REPL session over on a new local network of chains, as `(load file true)` starts it over on a new database. |
| [`env-chainweb-mode`](#env-chainweb-mode) | Use `env-chainweb-mode` to switch a multi-chain session between Chainweb's execution settings (table gas model, 150,000 block gas limit, ... |
| [`env-init`](#env-init) | Configure default constructor arguments used when deploying a module in the REPL. |
| [`env-ledger-state`](#env-ledger-state) | Inspect decoded ledger state for a deployed contract, or read a specific ledger field by name. |
| [`env-mine`](#env-mine) | Use `env-mine` to seal blocks on every chain of a network started with `env-chains`. |
| [`env-privacy-audit`](#env-privacy-audit) | Configure static and runtime privacy auditing policy (`"off"`, `"report"`, or `"fail"`). |
| [`env-target`](#env-target) | Query or switch the active REPL compilation and execution target (`"kadena"`, `"kadena-zk"`, or `"midnight"`). |
| [`env-witness`](#env-witness) | Set private witness values for ZK and Midnight circuit calls. Pass `{}` to clear active witnesses. |
| [`env-zk-mode`](#env-zk-mode) | Set the Kadena ZK execution mode (`"check"`, `"prove"`, or `"prove-onchain"`). |
| [`env-zk-verify`](#env-zk-verify) | Enable or disable live Midnight ZKIR v3.2 transcript verification (`IrSource::check`) on circuit calls. |
| [`expect-emitted`](#expect-emitted) | Use `expect-emitted` to succeed if the events emitted so far include a particular event, optionally with particular parameters. |
| [`expect-privacy-clean`](#expect-privacy-clean) | Assert that a module passes privacy and taint auditing with zero findings. |
| [`expect-taint-error`](#expect-taint-error) | Assert that evaluating an expression raises a ZK taint or privacy leak diagnostic. |
| [`expect-zk-constraints`](#expect-zk-constraints) | Assert that a circuit's compiled R1CS constraint or ZKIR instruction count does not exceed a budget. |
| [`spv-proof`](#spv-proof) | Use `spv-proof` to fetch the SPV proof of a transaction output from a network started with `env-chains`, as Chainweb's `/spv` endpoint does. |
| [`verify`](#verify) | Use `verify` to prove the `@model` properties and invariants of the `module` you specify with an SMT solver. |
| [`zk-audit`](#zk-audit) | Run target-specific static auditing (Picus SMT uniqueness on Kadena ZK or `MP001`-`MP005` privacy audit on Midnight). |
| [`zk-merkle-path`](#zk-merkle-path) | Compute a Merkle inclusion witness path from a contract Merkle tree for a given leaf. |
| [`zk-stats`](#zk-stats) | Return compiled circuit statistics (R1CS constraint count or ZKIR v3.2 instruction count and metrics). |

---
## continue-pact-with-proof

Use `continue-pact-with-proof` to continue a cross-chain defpact on the current chain of a network started with `env-chains`, redeeming an SPV proof as Chainweb redeems a continuation's proof.
The proof is verified against the current chain's own block headers, and the step resumes with the defpact state the proof carries.

The redemption fails as it fails on Chainweb: if the proof is for another chain, if the proof's target is not the chain the defpact yielded to, or if the step has already been redeemed.

To continue a cross-chain defpact without fetching the proof yourself, call `continue-pact` on the target chain: it builds the proof from the network.

The `continue-pact-with-proof` function is only available after `env-chains` starts a network.

### Basic syntax

To continue a defpact at the specified step with a proof, use the following syntax:

```pact
(continue-pact-with-proof step proof)
```

### Arguments

Use the following arguments to continue a defpact using the `continue-pact-with-proof` Pact function.

| Argument | Type | Description |
| --- | --- | --- |
| `step` | integer | Specifies the step of the defpact to continue. |
| `proof` | object or string | Specifies the proof to redeem: the object `spv-proof` returns, or the base64url text Chainweb's `/spv` endpoint returns. |

### Return value

The `continue-pact-with-proof` function returns the result of the continued step.

### Examples

The following example demonstrates how to use the `continue-pact-with-proof` function to complete a cross-chain transfer from chain 0 on chain 1:

```pact
(env-chains 2 true)
(env-chain-data { "chain-id": "0" })
(begin-tx)
(defconst TRANSFER (tx-hash))
(env-data { "ks": ["6be2f485a7af75fedb4b7f153a903f7e6000ca4aa501179c91a2450b777bd2a7"] })
(env-sigs [{ "key": "368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca",
             "caps": [(coin.TRANSFER_XCHAIN "sender00" "sender01" 1.0 "1")] }])
(coin.transfer-crosschain "sender00" "sender01" (read-keyset "ks") "1" 1.0)
(commit-tx)

(env-chain-data { "chain-id": "1" })
(begin-tx)
(continue-pact-with-proof 1 (spv-proof TRANSFER "1"))
(commit-tx)
```

---

## deploy-contract

Explicitly deploy or initialize a loaded module on the active target backend.

### Basic syntax

```pact
(deploy-contract module args)
```

### Arguments

| Argument | Type | Description |
| --- | --- | --- |
| `module` | string | Loaded module name. |
| `args` | [any] | Constructor or `init` arguments. |

---

## env-auto-mine

Use `env-auto-mine` to control whether `commit-tx` seals a block on every chain of a network started with `env-chains`.
When auto-mining is on, which is the default, each `commit-tx` seals a block on every chain once no transaction is open on any chain.
When auto-mining is off, blocks are sealed only by `env-mine`.

The `env-auto-mine` function is only available after `env-chains` starts a network.

### Basic syntax

To turn auto-mining on or off, use the following syntax:

```pact
(env-auto-mine on)
```

### Arguments

Use the following argument to turn auto-mining on or off using the `env-auto-mine` Pact function.

| Argument | Type | Description |
| --- | --- | --- |
| `on` | bool | Specifies whether `commit-tx` seals a block on every chain. |

### Return value

The `env-auto-mine` function returns a string indicating whether auto-mining is on or off.

### Examples

The following example demonstrates how to use the `env-auto-mine` function to commit two transactions to one block:

```pact
(env-chains 2)
(env-chain-data { "chain-id": "0" })
(env-auto-mine false)
(begin-tx)
(commit-tx)
(begin-tx)
(commit-tx)
(env-mine)
(env-auto-mine true)
```

---

## env-caller

Set the active caller public key (32-byte hex) for Midnight `ownPublicKey()` simulation.

### Basic syntax

```pact
(env-caller pubkey)
```

### Arguments

| Argument | Type | Description |
| --- | --- | --- |
| `pubkey` | string | 32-byte hex-encoded coin public key. |

---

## env-chains

Use `env-chains` to start the REPL session over on a new local network of chains, as `(load file true)` starts it over on a new database.
Each chain has its own database, block height, block time, and block history, and the chains seal blocks together as a Chainweb cut does.

You can specify the network as a number of chains or as the name of the graph Chainweb braids its chains with:

- `1` or `"singleton"`
- `2` or `"pair"`
- `3` or `"triangle"`
- `10` or `"petersen"`
- `20` or `"twenty"`

Until you select a chain with `env-chain-data`, each top-level form runs on every chain in turn, starting with chain 0.
You can't start a network while a transaction is open.

### Basic syntax

To start a network of chains, use the following syntax:

```pact
(env-chains graph)
```

To start a network whose chains begin with Chainweb's `development` genesis, use the following syntax:

```pact
(env-chains graph genesis)
```

### Arguments

Use the following arguments to specify the network you want to start using the `env-chains` Pact function.

| Argument | Type | Description |
| --- | --- | --- |
| `graph` | integer or string | Specifies the number of chains (1, 2, 3, 10, or 20) or the name of the chain graph (`singleton`, `pair`, `triangle`, `petersen`, or `twenty`). |
| `genesis` | bool | Specifies whether every chain starts with Chainweb's `development` genesis: the `coin` contract and its interfaces, the `ns` module, and the funded `sender00` to `sender09` accounts (optional). The default is `false`. |

### Return value

The `env-chains` function returns a string naming the network it started.

### Examples

The following example demonstrates how to use the `env-chains` function to start a network of three chains:

```pact
pact> (env-chains 3)
"Running 3 chains (triangle)"
```

The following example starts a network of ten chains with Chainweb's `development` genesis:

```pact
pact> (env-chains "petersen" true)
"Running 10 chains (petersen)"
```

---

## env-chainweb-mode

Use `env-chainweb-mode` to switch a multi-chain session between Chainweb's execution settings (table gas model, 150,000 block gas limit, Chainweb execution flags, and the managed `ns.validate` namespace policy) and the REPL's permissive defaults.

The `env-chainweb-mode` function is only available after `env-chains` starts a network.

### Basic syntax

To enable or disable Chainweb mode, use the following syntax:

```pact
(env-chainweb-mode on)
```

### Arguments

Use the following argument to turn Chainweb mode on or off using the `env-chainweb-mode` Pact function.

| Argument | Type | Description |
| --- | --- | --- |
| `on` | bool | Set to `true` for Chainweb settings or `false` for permissive REPL defaults. |

### Return value

The `env-chainweb-mode` function returns a string indicating whether Chainweb mode is on or off.

### Examples

```pact
(env-chains 20 true)
(env-chainweb-mode true)
```

---

## env-init

Configure default constructor arguments used when deploying a module in the REPL.

### Basic syntax

```pact
(env-init args)
```

### Arguments

| Argument | Type | Description |
| --- | --- | --- |
| `args` | any | Constructor argument object or list. |

---

## env-ledger-state

Inspect decoded ledger state for a deployed contract, or read a specific ledger field by name.

### Basic syntax

```pact
(env-ledger-state module)
(env-ledger-state module field)
```

### Arguments

| Argument | Type | Description |
| --- | --- | --- |
| `module` | string | Deployed module name. |
| `field` | string | Specific ledger field name to read (optional). |

---

## env-mine

Use `env-mine` to seal blocks on every chain of a network started with `env-chains`.
The results of the transactions committed since the last block become outputs of each chain's new block.
By default, `commit-tx` already seals a block on every chain once no transaction is open; use `env-auto-mine` to turn that off.

The `env-mine` function is only available after `env-chains` starts a network.

### Basic syntax

To seal one block on every chain, use the following syntax:

```pact
(env-mine)
```

To seal a number of blocks on every chain, use the following syntax:

```pact
(env-mine blocks)
```

### Arguments

Use the following argument to specify the number of blocks to seal using the `env-mine` Pact function.

| Argument | Type | Description |
| --- | --- | --- |
| `blocks` | integer | Specifies the number of blocks to seal on every chain (optional). The default is 1. |

### Return value

The `env-mine` function returns a string with the height of the last block sealed.

### Examples

The following example demonstrates how to use the `env-mine` function to seal two blocks on a network of two chains:

```pact
pact> (env-chains 2)
"Running 2 chains (pair)"
pact> (env-chain-data { "chain-id": "1" })
"Updated public metadata"
pact> (env-mine 2)
"Mined to height 2"
pact> (at "block-height" (chain-data))
3
```

---

## env-privacy-audit

Configure static and runtime privacy auditing policy (`"off"`, `"report"`, or `"fail"`).

### Basic syntax

```pact
(env-privacy-audit policy)
```

### Arguments

| Argument | Type | Description |
| --- | --- | --- |
| `policy` | string | Audit policy (`"off"`, `"report"`, or `"fail"`). |

---

## env-target

Query or switch the active REPL compilation and execution target (`"kadena"`, `"kadena-zk"`, or `"midnight"`).

### Basic syntax

```pact
(env-target)
(env-target target)
```

### Arguments

| Argument | Type | Description |
| --- | --- | --- |
| `target` | string | Target name (`"kadena"`, `"kadena-zk"`, or `"midnight"`, optional). |

---

## env-witness

Set private witness values for ZK and Midnight circuit calls. Pass `{}` to clear active witnesses.

### Basic syntax

```pact
(env-witness values)
```

### Arguments

| Argument | Type | Description |
| --- | --- | --- |
| `values` | object | Object mapping witness names to private values. |

---

## env-zk-mode

Set the Kadena ZK execution mode (`"check"`, `"prove"`, or `"prove-onchain"`).

### Basic syntax

```pact
(env-zk-mode mode)
```

### Arguments

| Argument | Type | Description |
| --- | --- | --- |
| `mode` | string | Execution mode (`"check"`, `"prove"`, or `"prove-onchain"`). |

---

## env-zk-verify

Enable or disable live Midnight ZKIR v3.2 transcript verification (`IrSource::check`) on circuit calls.

### Basic syntax

```pact
(env-zk-verify enabled)
```

### Arguments

| Argument | Type | Description |
| --- | --- | --- |
| `enabled` | bool | Whether to verify every circuit call transcript against ZKIR v3.2. |

---

## expect-emitted

Use `expect-emitted` to succeed if the events emitted so far include a particular event, optionally with particular parameters.
The events checked are those `env-events` returns, and `expect-emitted` does not clear them.
Unlike comparing the result of `env-events` with `expect`, the check ignores the module hash and every other event.

### Basic syntax

To check that an event was emitted, use the following syntax:

```pact
(expect-emitted doc event)
```

To check that an event was emitted with particular parameters, use the following syntax:

```pact
(expect-emitted doc event params)
```

### Arguments

Use the following arguments to specify the event you expect using the `expect-emitted` Pact function.

| Argument | Type | Description |
| --- | --- | --- |
| `doc` | string | Specifies the documentation string describing the expectation. |
| `event` | string | Specifies the event's qualified name, such as `"coin.TRANSFER"`, or its bare name, such as `"TRANSFER"`, to match the event in any module. |
| `params` | [any] | Specifies the event's parameters, all of them, in order (optional). |

### Return value

The `expect-emitted` function returns a string indicating the success or failure of the expectation.
A failure lists the events that were emitted.

### Examples

The following example demonstrates how to use the `expect-emitted` function to check the event a transfer emits:

```pact
pact> (coin.transfer "alice" "bob" 1.0)
"Write succeeded"
pact> (expect-emitted "transfer emitted" "coin.TRANSFER" ["alice" "bob" 1.0])
"Expect-emitted: success transfer emitted"
pact> (expect-emitted "any transfer" "TRANSFER")
"Expect-emitted: success any transfer"
pact> (expect-emitted "wrong amount" "coin.TRANSFER" ["alice" "bob" 2.0])
"FAILURE: wrong amount: expected event coin.TRANSFER [\"alice\" \"bob\" 2.0], emitted: [coin.TRANSFER [\"alice\" \"bob\" 1.0]]"
```

---

## expect-privacy-clean

Assert that a module passes privacy and taint auditing with zero findings.

### Basic syntax

```pact
(expect-privacy-clean module)
(expect-privacy-clean doc module)
```

### Arguments

| Argument | Type | Description |
| --- | --- | --- |
| `doc` | string | Optional test description. |
| `module` | string | Module name to audit. |

---

## expect-taint-error

Assert that evaluating an expression raises a ZK taint or privacy leak diagnostic.

### Basic syntax

```pact
(expect-taint-error doc exp)
(expect-taint-error doc match exp)
```

### Arguments

| Argument | Type | Description |
| --- | --- | --- |
| `doc` | string | Test description. |
| `match` | string | Optional substring expected in the diagnostic message. |
| `exp` | any | Expression expected to fail with a taint error. |

---

## expect-zk-constraints

Assert that a circuit's compiled R1CS constraint or ZKIR instruction count does not exceed a budget.

### Basic syntax

```pact
(expect-zk-constraints doc module fn max)
```

### Arguments

| Argument | Type | Description |
| --- | --- | --- |
| `doc` | string | Test description. |
| `module` | string | Module name. |
| `fn` | string | Circuit name. |
| `max` | integer | Maximum allowed constraint or instruction count. |

---

## spv-proof

Use `spv-proof` to fetch the SPV proof of a transaction output from a network started with `env-chains`, as Chainweb's `/spv` endpoint does.
The proof is of the output of the transaction that last yielded the defpact `id` across chains or, if no defpact with that identifier yielded across chains, of the transaction whose request key is `id`.
It can be redeemed only on the `target` chain.

If the `target` chain has not yet reached the block that proves the output, the network seals the blocks it needs, as a client waits for them.

The `spv-proof` function is only available after `env-chains` starts a network.

### Basic syntax

To fetch the proof of a transaction output for the chain you specify, use the following syntax:

```pact
(spv-proof id target)
```

### Arguments

Use the following arguments to specify the transaction output and target chain using the `spv-proof` Pact function.

| Argument | Type | Description |
| --- | --- | --- |
| `id` | string | Specifies the defpact identifier or the request key of the transaction whose output to prove. |
| `target` | string | Specifies the chain identifier of the chain the proof is redeemed on. |

### Return value

The `spv-proof` function returns the proof as the object `verify-spv` takes for the `"TXOUT"` proof type: the proof's `chain`, `object`, and `algorithm` fields.
You can pass this object to `continue-pact-with-proof`.

### Examples

The following example demonstrates how to use the `spv-proof` function to fetch the proof of a cross-chain transfer on chain 0 for redemption on chain 1:

```pact
(env-chains 2 true)
(env-chain-data { "chain-id": "0" })
(begin-tx)
(defconst TRANSFER (tx-hash))
(env-data { "ks": ["6be2f485a7af75fedb4b7f153a903f7e6000ca4aa501179c91a2450b777bd2a7"] })
(env-sigs [{ "key": "368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca",
             "caps": [(coin.TRANSFER_XCHAIN "sender00" "sender01" 1.0 "1")] }])
(coin.transfer-crosschain "sender00" "sender01" (read-keyset "ks") "1" 1.0)
(commit-tx)

(spv-proof TRANSFER "1")
```

---

## verify

Use `verify` to prove the `@model` properties and invariants of the `module` you specify with an SMT solver.
The module must be loaded in the REPL session or present in its database, and the `z3` solver must be on your `PATH`.

Each property the solver disproves is printed with the counterexample that invalidates it, in the form `file:line:col:OutputFailure: message`, followed by a program trace of the counterexample.
A failed verification does not stop the script: the summary is the function's result.

### Basic syntax

To verify the properties and invariants of the `module` specified, use the following syntax:

```pact
(verify module)
```

To also write each solver query as an SMT-LIB2 script to the `pact-verify-<module>` directory, use the following syntax:

```pact
(verify module dump)
```

### Arguments

Use the following arguments when calling the `verify` function:

| Argument | Type | Description |
|----------|------|-------------|
| `module` | string | Specifies the name of the module to verify, including its namespace if it has one. |
| `dump` | bool | Specifies whether to write the solver queries to the `pact-verify-<module>` directory (optional). The default is `false`. |

### Return value

The `verify` function returns a string summarizing the result: `"Verification of <module> succeeded"` or `"Verification of <module> failed"`.
If the module does not exist, the `verify` function throws an error and ends execution.

### Examples

The following example demonstrates a `.repl` file with an `accounts` module whose `positive` function claims a property its code does not keep:

```pact
(module accounts GOV
  (defcap GOV () true)

  (defun abs-val:integer (x:integer)
    @model [(property (>= result 0))]
    (if (< x 0) (- 0 x) x))

  (defun positive:integer (x:integer)
    @model [(property (> result 0))]
    x)
)

(verify "accounts")
```

If you execute the code in the file by running `pact accounts.repl --trace`, you see the counterexample the solver found and the summary.
For example:

```bash
accounts.repl:0:0-10:1:Trace: Loaded module accounts, hash NIbXiUGso8Dwxj-Ptw1Lk4bPEEOJjratu2n5uyFj2W0
accounts.repl:12:0-12:19:Print: accounts.repl:9:22:OutputFailure: Invalidating model found in accounts.positive
accounts.repl:12:0-12:19:Print:   Program trace:
accounts.repl:12:0-12:19:Print:     entering function accounts.positive with argument
accounts.repl:12:0-12:19:Print:       x = 0
accounts.repl:12:0-12:19:Print: 
accounts.repl:12:0-12:19:Print:       returning with 0
accounts.repl:12:0-12:19:Trace: "Verification of accounts failed"
Load successful
```

---

## zk-audit

Run target-specific static auditing (Picus SMT uniqueness on Kadena ZK or `MP001`-`MP005` privacy audit on Midnight).

### Basic syntax

```pact
(zk-audit module)
(zk-audit module fn)
```

### Arguments

| Argument | Type | Description |
| --- | --- | --- |
| `module` | string | Module name to audit. |
| `fn` | string | Optional circuit or function name. |

---

## zk-merkle-path

Compute a Merkle inclusion witness path from a contract Merkle tree for a given leaf.

### Basic syntax

```pact
(zk-merkle-path module field leaf)
(zk-merkle-path module field leaf index)
```

### Arguments

| Argument | Type | Description |
| --- | --- | --- |
| `module` | string | Deployed module name. |
| `field` | string | Merkle tree ledger field name. |
| `leaf` | any | Leaf value to prove membership for. |
| `index` | integer | Optional explicit leaf index. |

---

## zk-stats

Return compiled circuit statistics (R1CS constraint count or ZKIR v3.2 instruction count and metrics).

### Basic syntax

```pact
(zk-stats module fn)
```

### Arguments

| Argument | Type | Description |
| --- | --- | --- |
| `module` | string | Module name. |
| `fn` | string | Circuit or function name. |
