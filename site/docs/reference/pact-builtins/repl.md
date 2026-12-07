---
title: "REPL Builtins"
description: "Standard Pact 5 REPL functions for transaction framing, signer simulation, gas inspection, assertions, and environment control."
---

<!-- Auto-generated from crates/kda-pact-repl/docs/builtins/Repl/ by site/scripts/generate-pact-reference.mjs. Do not edit by hand. -->

# REPL Builtins

Standard Pact 5 REPL functions for transaction framing, signer simulation, gas inspection, assertions, and environment control. Generated directly from `crates/kda-pact-repl/docs/builtins/Repl/` — the exact documentation embedded in `pact repl`, `pact doc`, and the Pact 5 language server.

> **31 documented functions** in this category. Run `pact doc <name>` in your terminal or hover any symbol in your editor to inspect the same reference inline.

| Function | Summary |
| --- | --- |
| [`begin-tx`](#begin-tx) | Use `begin-tx` to begin a new transaction with an optional name. |
| [`commit-tx`](#commit-tx) | Use `commit-tx` to commit the current transaction. |
| [`continue-pact`](#continue-pact) | Use `continue-pact` to continue a previously-initiated multi-step transaction defined using a `defpact` declaration. |
| [`env-chain-data`](#env-chain-data) | Use `env-chain-data` to define chain information for transactions in your testing environment. |
| [`env-data`](#env-data) | Use `env-data` to set transaction data for your testing environment either as an encoded string or as Pact types coerced to JSON format. |
| [`env-enable-repl-natives`](#env-enable-repl-natives) | Use `env-enable-repl-natives` to control whether REPL native functions are allowed in module code. |
| [`env-events`](#env-events) | Use `env-events` to retrieve any accumulated events and optionally clear the event state. |
| [`env-exec-config`](#env-exec-config-deprecated) | Use `env-exec-config` to query or set execution configuration information for executing transactions in your testing environment. |
| [`env-gas`](#env-gas) | Use `env-gas` to query the current gas state or set it to a specific value. |
| [`env-gaslimit`](#env-gaslimit) | Use `env-gaslimit` to set the environment gas limit to a specific value. |
| [`env-gaslog`](#env-gaslog) | Use `env-gaslog` to enable gas logging for a block of code. |
| [`env-gasmodel`](#env-gasmodel) | Use `env-gasmodel` to query or update the current gas model. |
| [`env-hash`](#env-hash) | Use `env-hash` to set the current transaction hash. |
| [`env-keys`](#env-keys-deprecated) | Use `env-keys` to set the transaction signer keys in older version of the Pact REPL. |
| [`env-milligas`](#env-milligas) | Use `env-milligas` to query the current gas state in units of one one thousandth of a gas unit. |
| [`env-module-admin`](#env-module-admin) | Use `env-module-admin` to acquire the module administrative rights for any module loaded in the REPL, bypassing any checks. |
| [`env-namespace-policy`](#env-namespace-policy) | Use `env-namespace-policy` to install a managed namespace policy. |
| [`env-set-debug-flag`](#env-set-debug-flag) | Use `env-set-debug-flag` to display the result of the internal tree transformations that the Pact interpreter performs during program exe... |
| [`env-set-milligas`](#env-set-milligas) | Use `env-milligas` to set the current gas state to a specific value in units of one one thousandth of a gas unit. |
| [`env-sigs`](#env-sigs) | Use `env-sigs` to set signature keys for signing transactions and granting capabilities. |
| [`env-verifiers`](#env-verifiers) | Use `env-verifiers` to set transaction verifier names and capabilities. This function enables you to define a list of objects with the "n... |
| [`expect-failure`](#expect-failure) | Use `expect-failure` to evaluate an expression and succeed only if the expressions results in an error. |
| [`expect-that`](#expect-that) | Use `expect-that` to evaluate an expression and succeed if the resulting value passes a predicate function. |
| [`expect`](#expect) | Use `expect` to evaluate an expression and verify that the result equals an expected value. |
| [`load`](#load) | Use `load` to load and evaluate a specified `.pact` or `.repl` file. |
| [`pact-state`](#pact-state) | Use `pact-state` to inspect state from most the recent defpact step execution. |
| [`print`](#print) | Use `print` to send a specified `value` as output to the REPL logger (usually standard out). |
| [`rollback-tx`](#rollback-tx) | Use `rollback-tx` to roll back the current transaction. |
| [`sig-keyset`](#sig-keyset) | Use `sig-keyset` as a convenience to build a keyset from keys present in message signatures, using 'keys-all' as the predicate. |
| [`test-capability`](#test-capability) | Use `test-capability` to acquire or install the `capability` specified. |
| [`typecheck`](#typecheck) | Use `typecheck` to run the Pact static type checker on the `module` you specify. |

---
## begin-tx

Use `begin-tx` to begin a new transaction with an optional name.
This function is used to create tests that you want to execute using the Pact REPL.
In most cases, you include this function in `.repl` files that test specific application features and failure scenarios.

Within the context of a transaction, you can set environment data, load modules, and execute functions.
To complete the transaction, use the `commit-tx` function. The `commit-tx` function signals the end of a transaction block and can be followed by additional `begin-tx` and `commit-tx` blocks.

### Basic syntax

To begin a transaction without a name, use the following syntax:

```pact
(begin-tx)
```

To begin a transaction with a specific name, use the following syntax:

```pact
(begin-tx name)
```

## Arguments

Use the following argument to specify an optional name for the transaction when using the `begin-tx` Pact function.

| Argument | Type   | Description                                      |
|----------|--------|--------------------------------------------------|
| `name` | string | Specifies the name of the transaction (optional). |

## Return value

The `begin-tx` function returns a string indicating the transaction identifier and the optional name (if provided).

## Examples

The following example demonstrates how to use the `begin-tx` function to begin a new transaction without a name:

```pact
pact> (begin-tx)
"Begin Tx 0"
```

The following example demonstrates how to use the `begin-tx` function to begin a new transaction with a specific name:

```pact
pact> (begin-tx "load module")
"Begin Tx 0: load module"
```

You can write an empty transaction as a placeholder for the logic to test specific function or failure scenarios.
For example, to create a placeholder for the logic that defines a namespace:

```pact
(begin-tx "Define a namespace called 'election")

(commit-tx)
```

---

## commit-tx

Use `commit-tx` to commit the current transaction.
In most cases, you include this function in `.repl` files that test specific application features and failure scenarios.

Within the context of a transaction started using the `begin-tx` function, you can set environment data, load modules, and execute functions.
You use the `commit-tx` function to signal the end of a transaction block and can be followed by additional `begin-tx` and `commit-tx` blocks.

### Basic syntax

To commit a transaction, use the following syntax:

```pact
(commit-tx)
```

### Arguments

The `commit-tx` function does not take any arguments.

### Return value

The `commit-tx` function returns a string indicating the transaction identifier that has been committed.

### Examples

The following example demonstrates how to use the `commit-tx` function within a Pact REPL:

```pact
pact> (begin-tx "load module")
"Begin Tx 0: load module"
pact> (commit-tx)
"Commit Tx 0: load module"
```

In this example, a new transaction—Tx0—is started using `(begin-tx)`, and then `(commit-tx)` is called to commit the transaction. 
The function returns a string indicating that "Tx 0" has been committed.

Note that you should only call the `commit-tx` function after performing the necessary operations within a transaction. 
The `commit-tx` function finalizes the transaction, and any changes made during the transaction are persisted.

It's important that you always call the `commit-tx` function after `begin-tx` and after any other transaction-related operations to properly commit the transaction. 
If `commit-tx` is not called, the transaction remains open and may lead to unexpected behavior or inconsistencies in the system.

---

## continue-pact

Use `continue-pact` to continue a previously-initiated multi-step transaction defined using a `defpact` declaration.
You must specify the `step` at which to continue.
You can also specify optional parameters for rollback, pact ID, and yielded value.

### Basic syntax

To continue a pact with the specified step, use the following syntax:

```pact
(continue-pact step)
```

To continue a pact with the specified step and rollback option, use the following syntax:

```pact
(continue-pact step rollback)
```

To continue a pact with the specified step, rollback option, and pact ID, use the following syntax:

```pact
(continue-pact step rollback pact-id)
```

To continue a pact with the specified step, rollback option, pact ID, and yielded value, use the following syntax:

```pact
(continue-pact step rollback pact-id yielded)
```

## Arguments

Use the following arguments to customize the behavior of the `continue-pact` Pact function.

| Argument | Type | Description |
| --- | --- | --- |
| `step` | integer | Specifies the step of the pact to continue. |
| `rollback` | bool | Specifies whether to perform a rollback (optional). The default is `false`. |
| `pact-id` | string | Specifies the identifier of the pact to continue (optional). The default is the pact identifier initiated in the current transaction, if one is present. |
| `yielded` | object | Specifies the yielded value to be read with the `resume` function (optional). If not specified, the function uses the yield from the most recent pact execution, if any. The schema of the yielded object is `object:<{y}>`. |

## Return value

The `continue-pact` function returns a string indicating the result of continuing the pact.

## Examples

The following example demonstrates how to use the `continue-pact` function to continue a pact with step 1:

```pact
(continue-pact 1)
```

The following example demonstrates how to use the `continue-pact` function to continue a pact with step 1 and perform a rollback:

```pact
(continue-pact 1 true)
```
The following example demonstrates how to use the `continue-pact` function to continue a pact with step 1, without rollback, and specify the pact ID:

```pact
(continue-pact 1 false "[pact-id-hash]")
```

The following example demonstrates how to use the `continue-pact` function to continue a pact with step 2, without rollback, specify the pact ID, and provide a yielded value:

```pact
(continue-pact 2 false "[pact-id-hash]" { "rate": 0.9 })
```

---

## env-chain-data

Use `env-chain-data` to define chain information for transactions in your testing environment.
You can this function to create an object with one or more of the following fields:

- `chain-id`: The chain identifier (0-19) for the blockchain where the transaction is executed.
- `block-height`: The height of the block that includes the transaction.
- `block-time`: The timestamp of the block that includes the transaction.
- `prev-block-hash`: The hash of the previous block.
- `sender`: The sender of the transaction.
- `gas-limit`: The gas limit for the transaction.
- `gas-price`: The gas price for the transaction.
- `gas-fee`: The gas fee for the transaction.

### Basic syntax

To set one or more chain data fields, use the following syntax:

```pact
(env-chain-data {object})
```

### Arguments

Use the following argument to specify the chain data you want to set using the `env-chain-data` Pact function.

| Argument | Type | Description |
| --- | --- | --- |
| `object` | object | Specifies the chain data you want to be set for the transaction. |

### Return value

The `env-chain-data` function returns an object with the chain data you specify.

### Examples

The following example demonstrates how to use the `env-chain-data` function to set a chain identifier and block time for a transaction:

```pact
(begin-tx "create-token")
  (env-chain-data {"chain-id":"3","block-time": (time "2023-07-20T11:26:35Z")})
(commit-tx)
```

---

## env-data

Use `env-data` to set transaction data for your testing environment either as an encoded string or as Pact types coerced to JSON format.

### Basic syntax

To set transaction data, use the following syntax:

```pact
(env-data json)
```

### Arguments

Use the following argument to specify the JSON data when using the `env-data` Pact function.

| Argument | Type | Description |
| --- | --- | --- |
| `json` | object | Specifies the JSON data to be set for the transaction. The data can be provided as an encoded string or as Pact types that will be coerced to JSON. |

### Return value

The `env-data` function returns a string indicating that the transaction data is being set.

### Examples

The following example demonstrates the usage of the `env-data` function within a Pact REPL:

```pact
pact> (env-data { "keyset": { "keys": ["my-key" "admin-key"], "pred": "keys-any" } })
"Setting transaction data"
```

In the following example, the `env-data` function is used to set up a mock token identifier and account information for testing Marmalade functions:

```pact
(env-data {
  "token-id": "t:YV6-cQBhE_EoIXAuNV08aGXLfcucBEGy0Gb1Pj6w_Oo"
  ,"account": "k:e4c6807d79d8bf4695e10e5678ebf72862f59b71f971d39dd3349f4beeacd6e3"
  ,"account-guard": {
      "keys": ["e4c6807d79d8bf4695e10e5678ebf72862f59b71f971d39dd3349f4beeacd6e3"], 
      "pred": "keys-all"
    }
  }
)
```

---

## env-enable-repl-natives

Use `env-enable-repl-natives` to control whether REPL native functions are allowed in module code.

If you set this function to `true` to enable REPL native functions in module code, other environment configuration functions like `env-sigs` are allowed in module code, and you can use these functions in your module definitions.

If you set this function to `false` to disable REPL native functions in module code, other environment configuration functions are not allowed in module code, and attempting to use them will result in an error.

### Basic syntax

To allow REPL native functions to be used in module code, use the following syntax:

```pact
(env-enable-repl-natives enable)
```

### Arguments

Use the following argument to specify whether to enable or disable REPL native functions in module code.

| Argument | Type | Description |
| --- | --- | --- |
| `enable` | bool | Specifies whether to enable or disable REPL native functions in module code. Note that this argument is required. Set it to `true` to enable REPL native function calls. Set it to `false` to prevent REPL native functions from being called. |

### Return value

The `env-enable-repl-natives` function returns a string indicating the status of REPL natives.

### Examples

The following example demonstrates how to enable REPL native functions:

```pact
(env-enable-repl-natives true)
"Repl natives enabled"
```

After enabling REPL natives, you can use environment configuration functions like `env-sigs` in your module code.

It's important to note that you should only enable REPL native functions in module code—that is, executable `.pact` files—if absolutely necessary. 
Most REPL native functions are intended to be used exclusively in the REPL environment. 
If you enable access to the REPL native functions in module code, ensure that access to the functions is properly controlled and validated.

The following example demonstrates how to disable access to REPL native functions:

```pact
(env-enable-repl-natives false)
"Repl natives disabled"
```

---

## env-events

Use `env-events` to retrieve any accumulated events and optionally clear the event state.

### Basic syntax

To retrieve events and clear the event state, use the following syntax:

```pact
(env-events clear)
```

## Arguments

Use the following argument to specify whether to clear the event state after retrieving the events.

| Argument | Type | Description |
| --- | --- | --- |
| `clear` | bool | Specifies whether to clear the event state after retrieving the events. Note that this argument is required. Set it to `true` to retrieve events, then clear the event state. Set it to `false` retrieve events and keep the event state. |

## Return value

The `env-events` function returns an array of objects representing the accumulated events. 
Each object in the array has the following fields:

- `name`: The fully-qualified name of the event.
- `params`: The parameters associated with the event.
- `module-hash`: The hash of the module that emitted the event.

### Examples

The following example demonstrates how to retrieve events, then clear the event state:

```pact
(env-events true)
[]
```

In this example, there were no events to retrieve, so an empty list is returned.

The following example retrieves three events—TOKEN, MINT, and ACCOUNT-GUARD—without clearing the event state:

```pact
(env-events false)
[{"module-hash": "DmPuO814Zw0C6RL9ubXTGeyNl0I2-svVHgZp-XqRsOs",
"name": "marmalade-v2.ledger.TOKEN",
"params": ["t:U50F3xof5EnLQFPd0v2vt8PR3GJTAt8DJ2oWFj7eOgA" 0 [marmalade-v2.non-fungible-policy-v1 marmalade-v2.non-updatable-uri-policy-v1] "uri" KeySet {keys: [e4c6807d79d8bf4695e10e5678ebf72862f59b71f971d39dd3349f4beeacd6e3],pred: keys-all}]} 
{"module-hash": "DmPuO814Zw0C6RL9ubXTGeyNl0I2-svVHgZp-XqRsOs",
"name": "marmalade-v2.ledger.MINT",
"params": ["t:U50F3xof5EnLQFPd0v2vt8PR3GJTAt8DJ2oWFj7eOgA" "k:e4c6807d79d8bf4695e10e5678ebf72862f59b71f971d39dd3349f4beeacd6e3" 1.0]} 
{"module-hash": "DmPuO814Zw0C6RL9ubXTGeyNl0I2-svVHgZp-XqRsOs",
"name": "marmalade-v2.ledger.ACCOUNT_GUARD",
"params": ["t:U50F3xof5EnLQFPd0v2vt8PR3GJTAt8DJ2oWFj7eOgA" "k:e4c6807d79d8bf4695e10e5678ebf72862f59b71f971d39dd3349f4beeacd6e3" KeySet {keys: [e4c6807d79d8bf4695e10e5678ebf72862f59b71f971d39dd3349f4beeacd6e3],pred: keys-all}]}]

In this example, the formatting is modified for readability.
```

---

## env-exec-config (DEPRECATED)

Use `env-exec-config` to query or set execution configuration information for executing transactions in your testing environment.
You can use this function to set one or more of the following configuration flags:

- "AllowReadInLocal"
- "DisableHistoryInTransactionalMode"
- "DisableInlineMemCheck"
- "DisableModuleInstall"
- "DisableNewTrans"
- "DisablePact40"
- "DisablePact410"
- "DisablePact42"
- "DisablePact43"
- "DisablePact431"
- "DisablePact44"
- "DisablePact45"
- "DisablePact46"
- "DisablePact47"
- "DisablePact48"
- "DisablePact49"
- "DisablePactEvents"
- "DisableRuntimeReturnTypeChecking"
- "EnforceKeyFormats"
- "OldReadOnlyBehavior"
- "PreserveModuleIfacesBug"
- "PreserveModuleNameBug"
- "PreserveNsModuleInstallBug"
- "PreserveShowDefs"
  
### Basic syntax

To look up the current configuration settings, use the following syntax:

```pact
(env-exec-config)
```

To set one or more configuration flags, use the following syntax:

```pact
(env-exec-config [flags])
```

### Arguments

Use the following argument to specify the configuration data you want to set using the `env-exec-config` Pact function.

| Argument | Type | Description |
| --- | --- | --- |
| `flags` | [string] | Specifies the configuration flags you want to be set for the execution environment. |

### Return value

The `env-exec-config` function returns the list of configuration flags that have been set for the execution environment.

### Examples

The following example demonstrates how to use the `env-exec-config` function to enforce key formats and disable Pact events:

```pact
(env-exec-config ["EnforceKeyFormats" "DisablePactEvents"])
["DisablePactEvents" "EnforceKeyFormats"]
```

The following example demonstrates how to unset previously-set configuration flags using the `env-exec-config` function:

```pact
(env-exec-config [])
[]
```

The following example demonstrates how to check the current configuration settings:

```pact
(env-exec-config)
[]
```

---

## env-gas

Use `env-gas` to query the current gas state or set it to a specific value.

### Basic syntax

To query the current gas state, use the following syntax:

```pact
(env-gas)
```

To set the gas state to a specific value, use the following syntax:

```pact
(env-gas gas)
```

### Arguments

Use the following argument to set the gas state when using the `env-gas` Pact function.

| Argument | Type    | Description |
|----------|---------|-------------|
| `gas` | integer | Specifies the value to set the gas state to (optional). |

### Return value

When called without arguments, the `env-gas` function returns an integer representing the current gas state.

When called with the `gas` argument, the `env-gas` function returns a string indicating that the gas state has been set to the specified value.

### Examples

The following example demonstrates how to use the `env-gas` function to query the current gas state:

```pact
pact> (env-gas)
7
```

In the following example, the `env-gas` function resets the current gas state to zero:

```pact
pact> (env-gasmodel "table") (env-gaslimit 10) (env-gas 0) (map (+ 1) [1 2 3])
"Set gas model to table-based cost model"
"Set gas limit to 10"
"Set gas to 0"
[2 3 4]
```

---

## env-gaslimit

Use `env-gaslimit` to set the environment gas limit to a specific value.

### Basic syntax

To set the environment gas limit to a specific value, use the following syntax:

```pact
(env-gaslimit limit)
```

### Arguments

Use the following argument to set the gas limit when using the `env-gaslimit` Pact function.

| Argument | Type | Description |
| -------- | ---- |------------ |
| `limit` | integer | Specifies the gas limit to set for the environment. |

### Return value

The `env-gaslimit` function returns a string indicating that the gas limit has been set to the specified value.

### Examples

The following example demonstrates how to use the `env-gaslimit` function to set a gas limit for the environment:

```pact
pact> (env-gaslimit 10)
"Set gas limit to 10"
```

---

## env-gaslog

Use `env-gaslog` to enable gas logging for a block of code.
You can use this function to check the gas required to execute a specific block of code.
  
### Basic syntax

To enable gas logging for a specific block of `code`, use the following syntax:

```pact
(env-gaslog) code (env-gaslog)
```

### Arguments

The `env-gaslog` function does not take any arguments.

### Return value

The `env-gaslog` function returns the log messages in strings that describe the gas consumed by each operation in the code block.

### Examples

The following example demonstrates how to use the `env-gaslog` function to report the gas consumed for the specified `map` function:

```pact
(env-gasmodel "table") (env-gaslimit 10) (env-gaslog) (map (+ 1) [1 2 3]) (env-gaslog)
"Set gas model to table-based cost model"
"Set gas limit to 10"
["TOTAL: 0"]
[2 3 4]
["TOTAL: 7"
"map:GUnreduced:currTotalGas=4: 4"
"+:GUnreduced:currTotalGas=5: 1"
":GIntegerOpCost:(1, ):(1, ):Pact48IntThreshold:currTotalGas=5: 0"
"+:GUnreduced:currTotalGas=6: 1"
":GIntegerOpCost:(1, ):(2, ):Pact48IntThreshold:currTotalGas=6: 0"
"+:GUnreduced:currTotalGas=7: 1"
":GIntegerOpCost:(1, ):(3, ):Pact48IntThreshold:currTotalGas=7: 0"]
```

In this example, the `["TOTAL: 0"]` message signals the beginning of gas logging for the `map` function.
The messages after `"TOTAL: 7"` provide details about how the gas was calculated.

---

## env-gasmodel

Use `env-gasmodel` to query or update the current gas model.

### Basic syntax

To query the current gas model, use the following syntax:

```pact
(env-gasmodel)
```

To update the gas model to a table-based cost model, use the following syntax:

```pact
(env-gasmodel model)
```

To update the gas model to a fixed-rate model with a specific rate, use the following syntax:

```pact
(env-gasmodel model rate)
```


### Arguments

Use the following arguments when using the `env-gasmodel` Pact function.

| Argument | Type | Description |
| -------- |----- |------------ |
| `model` | string | Specifies the gas model to set. The supported gas models are `table` to use a table-based gas model and `fixed` to use a fixed rate gas model.|
| `rate` | integer | Specifies the fixed rate or every operation. This argument is required if you set the `model` argument to use the `fixed` gas model.

### Return value

When called with the `model` argument, `env-gasmodel` returns a string indicating the updated gas model.

When called without arguments, `env-gasmodel` returns a string describing the current gas model.

### Examples

The following example demonstrates how to use the `env-gasmodel` function to query the current gas model:

```pact
pact> (env-gasmodel)
"Current gas model is 'fixed 1': constant rate gas model with fixed rate 1"
```

The following example demonstrates how to use the `env-gasmodel` function to update the current gas model to use a table-based cost model:

```pact
pact> (env-gasmodel "table")
"Set gas model to table-based cost model"
```

In the following example, the env-gasmodel function updates the gas model to use a fixed rate of two:

```pact
pact> (env-gasmodel "fixed" 2)
"Set gas model to constant rate gas model with fixed rate 2"
```

---

## env-hash

Use `env-hash` to set the current transaction hash.

### Basic syntax

To set the current transaction hash, use the following syntax:

```pact
(env-hash hash)
```

### Arguments

Use the following argument when using the `env-hash` Pact function.

| Argument | Type   | Description   |
|----------|--------|---------------|
| `hash` | string | Specifies the hash value to set as the current transaction hash. The hash must be an unpadded base64-url encoded BLAKE2b 256-bit hash. |

## Return value

The `env-hash` function returns a string indicating that the transaction hash has been set to the specified value.

## Example

The following example demonstrates how to use the `env-hash` function to set the transaction hash using the base64-url encoded string for the `hello` string:

```pact
pact> (env-hash (hash "hello"))
"Set tx hash to Mk3PAn3UowqTLEQfNlol6GsXPe-kuOWJSCU0cbgbcs8"
```

The following example illustrates using the `env-hash` function to create a transaction hash for the test transaction that creates a token:

```pact
(env-hash (hash "create-tokens"))
```

---

## env-keys (DEPRECATED)

Use `env-keys` to set the transaction signer keys in older version of the Pact REPL.
The `env-keys` function is deprecated in favor of [`env-sigs`](/reference/pact-builtins/repl#env-sigs). 
You should use `env-sigs` for setting transaction signer keys with associated capabilities.

### Basic syntax

To set transaction signer keys in older version of the Pact REPL, use the following syntax:

```pact
(env-keys keys)
```

## Arguments

Use the following argument when using the `env-keys` Pact function.

| Argument | Type     | Description                                                  |
|----------|----------|--------------------------------------------------------------|
| keys     | [string] | Specifies the list of keys to set as transaction signer keys. |

### Return value

The `env-keys` function returns a string indicating that the transaction keys have been set.

### Example

The following example demonstrates how to use the `env-keys` function to set "my-key" and "admin-key" as the current transaction signing keys in a Pact REPL:

```pact
pact> (env-keys ["my-key" "admin-key"])
"Setting transaction keys"
```

---

## env-milligas

Use `env-milligas` to query the current gas state in units of one one thousandth of a gas unit.
This function is similar to the `env-gas` function, except that one (1) unit of gas is equal to one thousand units of milligas.
This function is useful when writing smart contracts with minimal resource consumption to measure gas costs in smaller units than gas.

### Basic syntax

To query the current gas state in units equal to one thousandth of a single unit of gas, use the following syntax:

```pact
(env-milligas)
```

### Arguments

The `env-milligas` function takes no arguments.

### Return value

When called, the `env-milligas` function returns an integer representing the current gas state, in units equal to one thousandth of a single unit of gas (milligas).

### Examples

The following example demonstrates how to use the `env-milligas` function to query the current gas state:

```pact
pact> (env-milligas)
7123
```

---

## env-module-admin

Use `env-module-admin` to acquire the module administrative rights for any module loaded in the REPL, bypassing any checks. 
This function is particularly useful for writing tests that require administrative rights such as the ability to write to non-upgradeable module tables in the REPL.

### Basic syntax

To acquire module administrative rights for the `module` specified, use the following syntax:

```pact
(env-module-admin module)
```

Note that the `module` must be passed in as a module reference.

## Arguments

Use the following argument when using the `env-module-admin` Pact function.

| Argument | Type | Description |
|----------|------|-------------|
| `module` | modref | Specifies the module for which you want to acquire module administrative rights. |

### Return value

On success, the `env-module-admin` function returns a string that indicates the module administrative rights have been acquired.

### Example

The following example demonstrates how to use the `env-module-admin` function to acquire the module administrative rights for a non upgradeable module.

```pact
pact> (begin-tx)
"Begin Tx 0"
pact> (module m g (defcap g () (enforce false "non-upgradeable"))
....>   (defschema foo a:integer)
....>   (deftable tbl:{foo})
....> )
Loaded module m, hash rzIEM6JcGI4sNeAPY8e_ygWmO8pKIx35ezD3_x5_GMg
pact>
pact> (create-table tbl)
"TableCreated"
pact> (commit-tx)
"Commit Tx 0"
pact>
pact> (begin-tx)
"Begin Tx 1"
pact> (env-module-admin m) ; Acquired admin rights to `m`'s tables.
"Acquired module admin for: m"
pact> (write m.tbl "my-key" {"a":100})
"Write succeeded"
pact> (commit-tx)
"Commit Tx 1"
```

---

## env-namespace-policy

Use `env-namespace-policy` to install a managed namespace policy.

### Basic syntax

To install a managed namespace policy, use the following syntax:

```pact
(env-namespace-policy allow-root ns-policy-func)
```

### Arguments

Use the following arguments when using the `env-namespace-policy` Pact function.

| Argument | Type | Description |
|--------- |----- | ----------- |
| `allow-root` | bool | Specifies whether to allow root-level namespace creation. If set to `true`, root-level namespaces can be created. If set to `false`, root-level namespace creation is restricted.|
| `ns-policy-func` | function | Specifies the namespace policy function. This function takes two arguments: the namespace string (`ns`) and the namespace admin guard (`ns-admin`), and returns a boolean value indicating whether the namespace is allowed based on the policy. The function should return `true` if the namespace is allowed, and `false` if it is not. |

### Return value

The `env-namespace-policy` function returns a string indicating that the namespace policy has been installed.

### Example

The following example demonstrates how to use the `env-namespace-policy` function to install a namespace policy in a Pact REPL:

```pact
(env-namespace-policy true (my-ns-policy-func))
```

---

## env-set-debug-flag

Use `env-set-debug-flag` to display the result of the internal tree transformations that the Pact interpreter performs during program execution. 
This function lets you inspect Pact trees from modules and terms in the way the CEK machine understands them.
This function is primarily suitable for advanced debugging.

### Basic syntax

To set the Pact REPL debug flags, use the following syntax:

```pact
(env-set-debug-flag flag)
```

### Arguments

Use the following argument when using the `env-set-debug-flag` Pact function.

| Argument | Type         | Description   |
|----------|--------------|---------------|
| `flag`  | string | Specifies the debug flag to set. The valid values are "lexer", "parser", and "desugar".|

### Return value

The `env-set-debug-flag` function returns debugging details from the Pact interpreter.

### Examples

The following example demonstrates how to use the `env-set-debug-flag` function to display debugging output from the Pact lexer:

```pact
(env-set-debug-flag "lexer")
set debug flags to [lexer]
()
pact> (+ 2 3)
----------- Lexer output -----------------
[(, ident<+>, number<2>, number<3>, )]
5
```

The following example illustrates using the `env-set-debug-flag` function to display lexer, parser, and desugar debugging output from the Pact interpreter:

```pact
pact> (env-set-debug-flag "parser")
set debug flags to [parser]

pact> (env-set-debug-flag "lexer")
----------- Parser output ----------------
(env-set-debug-flag "lexer")
set debug flags to [lexer, parser]
()

pact> (env-set-debug-flag "desugar")
----------- Lexer output -----------------
[(, ident<env-set-debug-flag>, "desugar", )]
----------- Parser output ----------------
(env-set-debug-flag "desugar")
set debug flags to [lexer, parser, desugar]
()

pact> (fold (+) 0 [ 12 3 -9 30])
----------- Lexer output -----------------
[ (
, ident<fold>
, (
, ident<+>
, )
, number<0>
, [
, number<12>
, number<3>
, number<-9>
, number<30>
, ]
, ) ]
----------- Parser output ----------------
(fold (+) 0 [12, 3, -9, 30])
----------- Desugar output ---------------
(fold (+) 0 [12, 3, -9, 30])
36
```

---

## env-set-milligas

Use `env-milligas` to set the current gas state to a specific value in units of one one thousandth of a gas unit. 
This function is similar to the `env-gas` function, except that one (1) unit of gas is equal to one thousand units of milligas.

### Basic syntax

To set the current milligas state, use the following syntax:

```pact
(env-set-milligas milligas)
```

### Arguments

Use the following argument to set the gas state when using the `env-set-milligas` Pact function.

| Argument | Type    | Description |
|----------|---------|-------------|
| `milligas` | integer | Specifies the value to set the milligas state to. |

### Return value

When called with the `milligas` argument, the `env-set-milligas` function returns a string indicating that the gas state has been set to the specified value.

### Examples

In the following example, the `env-set-milligas` function resets the current gas state to 0.01 gas:

```pact
pact> (env-set-milligas 10)
"Set milligas to 10"
```

---

## env-sigs

Use `env-sigs` to set signature keys for signing transactions and granting capabilities.

### Basic syntax

To set the signature keys to use for signing transactionL and granting capabilities, use the following syntax:

```pact
(env-sigs sigs)
```

### Arguments

Use the following argument when using the `env-sigs` Pact function.

| Argument | Type         | Description   |
|----------|--------------|---------------|
| `sigs`  | [object] | Specifies the list of signature objects. Each object represents a signer `key` and its associated `caps` capabilities. |

### Return value

The `env-sigs` function returns a string indicating that the transaction signature keys and capabilities have been set.

### Examples

The following example illustrates using the `env-sigs` function to sign a transaction with a specific public key and capability in the Pact REPL:

```pact
(env-sigs [{"key": "58705e8699678bd15bbda2cf40fa236694895db614aafc82cf1c06c014ca963c", "caps": [(free.payments.PAYADMIN)]}])
"Setting transaction signatures/caps"
```

The following example demonstrates how to use the `env-sigs` function to set transaction signatures and capabilities for two keys—"my-test-key" and "admin-key"—without using any public keys in the Pact REPL:

```pact
(env-sigs [
    {"key": "my-test-key", "caps": [(accounts.USER_GUARD "my-account")]
    }, 
    {"key": "admin-key", "caps": []}]
)
```

The following example illustrates using the `env-sigs` function to grant the `MINT` capability for the `mint` function in a simplified transaction:

```pact
(begin-tx "mint")
  (use token-sample)

  (env-data {
     "token-id": "t:YV6-cQBhE_EoIXAuNV08aGXLfcucBEGy0Gb1Pj6w_Oo"
    ,"account": "k:e4c6807d79d8bf4695e10e5678ebf72862f59b71f971d39dd3349f4beeacd6e3"
    ,"account-guard": {"keys": ["e4c6807d79d8bf4695e10e5678ebf72862f59b71f971d39dd3349f4beeacd6e3"], "pred": "keys-all"}
    })
  (env-sigs [
      { "key": "e4c6807d79d8bf4695e10e5678ebf72862f59b71f971d39dd3349f4beeacd6e3"
       ,"caps": [(MINT (read-msg "token-id") (read-string 'account) 4.0)]}
     ])
  
  (mint (read-msg "token-id") (read-msg "account") 4.0)
 
(commit-tx)
```

---

## env-verifiers

Use `env-verifiers` to set transaction verifier names and capabilities. This function enables you to define a list of objects with the "name" key specifying the verifier name, and the "caps" key specifying a list of associated capabilities.

### Basic syntax

To set the signature keys for transaction verifiers, use the following syntax:

```pact
(env-verifiers [verifiers])
```

Each verifier is an object that consists of a verifier name and a list of capabilities in the following format:

```pact
(env-verifiers [{"name":verifier_name, "caps":[capabilities]}])
```

For each object, the `verifier_name` is the verifier signature to add to scope, and `caps` is the list of capabilities that the `verifier_name` is scoped to.

### Arguments

Use the following argument to set verifier information using the `env-verifiers` Pact function.

| Argument | Type         | Description   |
|----------|--------------|---------------|
| `verifiers`| [object] | Specifies the list verifier objects where each object represents a verifier `name` to add to scope and a list of associated capabilities that the verifier is scoped to.|

### Return value

The `env-verifiers` function returns a string indicating that the transaction verifiers have been set.

### Examples

The following example illustrates using the `env-verifiers` function to grant the `"COOLZK"` and `"HYPERCHAIN-BRIDGE"` verifiers.

```pact
pact> (module accounts g (defcap g () true) (defcap USER_GUARD (user:string) true))
Loaded module accounts, hash 8aj3ezifsdCMX3l-A7p6Axbd59YJRsGR4MgDoR9qPgc
pact> (module bridge g (defcap g () true) (defcap MINT (coin:string amount:integer) true))
Loaded module bridge, hash 9r3-A9e5vYGyKXTHTQVVq58Z2AJ4vWQeTP1uCTmZdPA
pact> (env-verifiers [{'name: "COOLZK", 'caps: [(accounts.USER_GUARD "my-account")]}, {'name: "HYPERCHAIN-BRIDGE", 'caps: [(bridge.MINT "mycoin" 20)]}])
"Setting transaction verifiers/caps"
```

---

## expect-failure

Use `expect-failure` to evaluate an expression and succeed only if the expressions results in an error.
This function enables you to verify that use cases that should failbehave as expected.

### Basic syntax

To expect a failure without specifying the error message, use the following syntax:

```pact
(expect-failure doc exp)
```

To expect a failure with a specific error message, use the following syntax:

```pact
(expect-failure doc err exp)
```

## Arguments

Use the following arguments when using the `expect-failure` Pact function.

| Argument | Type | Description |
|----------|------|-------------|
| `doc` | string | Specifies the documentation string describing the expected failure. |
| `err` | string | Specifies the expected error message (optional). |
| `exp` | any  | Specifies the expression to evaluate. The expression can be of any Pact type.|

## Return value

The `expect-failure` function returns a string indicating the success or failure of the expected failure.

- If the expression `exp` throws an error, the function returns a string indicating the success of the expected failure, for example, `"Expect failure: success: Enforce fails on false"`.
- If the expression `exp` does not throw an error, the function itself throws an error, indicating that the expected failure did not occur.

## Examples

The following example demonstrates how to use the `expect-failure` function without specifying the expected error message:

```pact
pact> (expect-failure "Enforce fails on false" (enforce false "Expected error"))
"Expect failure: success: Enforce fails on false"
```

The following example illustrates using the `expect-failure` function with a specific expected error message:

```pact
(expect-failure "mint fails without MINT capability in scope"
    "Managed capability not installed: (marmalade-v2.ledger.MINT"
    (mint (read-msg 'token-id) (read-msg 'account) (read-keyset 'account-guard) 1.0)))
```

In this example, the `doc` argument describes the test being performed.
The `err` argument specifies the error message that is returned when the expression is evaluated.

---

## expect-that

Use `expect-that` to evaluate an expression and succeed if the resulting value passes a predicate function.

You can use any data type for the `exp` argument as long as the `pred` function can take that same data type and return the resulting boolean value .
By convention, the data type `<a>` is used to represent type-bound parameters that serve as input for functions and expressions or for generic arguments.

### Basic syntax

To evaluate an expression that returns a predicate function, use the following syntax:

```pact
(expect-that doc pred exp)
```

### Arguments

Use the following arguments when using the `expect-that` Pact function.

| Argument | Type | Description |
|----------|------|-------------|
| `doc` | string | Specifies the documentation string describing the expectation. |
| `pred` | value: `<a> -> bool` | Specifies the predicate function that takes the result of `exp` and returns a boolean. |
| `exp` | `<a>` | Specifies the expression to evaluate. The expression can be of any Pact type.          |

### Return value

The `expect-that` function returns a string indicating the success or failure of the expectation.

### Examples

The following example demonstrates how to use the `expect-that` function to evaluate an expression that returns the expected result:

```pact
pact> (expect-that "addition" (< 2) (+ 1 2))
"Expect-that: success: addition"
```

The following example demonstrates how to use the `expect-that` function to evaluate an expression that fails to return the expected result:

```pact
pact> (expect-that "addition" (> 2) (+ 1 2))
"FAILURE: addition: did not satisfy (> 2) : 3:integer"
```

---

## expect

Use `expect` to evaluate an expression and verify that the result equals an expected value.

### Basic syntax

To evaluate an expression that returns an expected result, use the following syntax:

```pact
(expect doc expected actual)
```

### Arguments

Use the following arguments when using the `expect` Pact function.

| Argument | Type | Description |
|----------|------|-------------|
| `doc` | string | Specifies the documentation string describing the expectation.               |
| `expected` | any | Specifies the expected value to compare against the result of `actual`.|
| `actual` | any  | Specifies the expression to evaluate. The expression can be of any Pact type. |

### Return value

The `expect` function returns a string indicating the success or failure of the expectation.

### Examples

The following example demonstrates how to use the function `expect` to evaluate an expression that returns an expected result in a Pact REPL:

```pact
pact> (expect "Sanity prevails." 4 (+ 2 2))
"Expect: success: Sanity prevails."
```

The following example illustrates using the `expect` function to verify that the information expected to be inserted into a table is the same as the result of the `get-token-info` function:

```pact
(expect "Token info is inserted into table"
    { "id": "t:YV6-cQBhE_EoIXAuNV08aGXLfcucBEGy0Gb1Pj6w_Oo"
     ,"supply": 0.0
     ,"precision": 0
     ,"uri": "test-uri"
     ,"policies": []
    }
    (get-token-info "t:YV6-cQBhE_EoIXAuNV08aGXLfcucBEGy0Gb1Pj6w_Oo")
)
```

---

## load

Use `load` to load and evaluate a specified `.pact` or `.repl` file.
You can reset the REPL state before loading the file by including the optional reset argument set to `true`.

### Basic syntax

To load a specific .pact or .repl filename, use the following syntax:

```pact
(load filename reset)
```

### Arguments

Use the following arguments when using the `load` Pact function.

| Argument | Type | Description |
|----------|------|---------|
| filename | string | Specifies the .pact or .repl file you want to load into the Pact REPL.|
| reset    | bool | Resets the REPL state before loading if set to true (optional).|

### Return value

The `load` function returns the unit value `()`.

### Example

The following example demonstrates how to use the `load` function to load the `hello-pact.repl` file to interact with its function in the Pact REPL without resetting the current Pact REPL state.
In this example, the `hello-pact.repl` file consists of one expression `(+ "Hello, " "Pact!")` that is evaluated and returned in the Pact REPL:

```pact
(load "hello-pact.repl")
"Loading hello-pact.repl..."
"Hello, Pact!"
```

If you want to clear the REPL state before loading the file, set the optional `reset` argument to `true`.
For example, to clear previous votes from the Pact REPL before loading the `vote-module.pact` file, add `true` for the `reset` argument:

```pact
(load "vote-module.pact" true)
```

---

## pact-state

Use `pact-state` to inspect state from most the recent defpact step execution. 
This function returns an object with the following fields:

- `pactId`: defpact identifier.
- `yield`: yield result or false if the step didn't produce a yield.
- `step`: executed step number.
- `executed`: indicates if step was skipped because entity did not match.

You can clear the defpact state from the REPL by including the optional `clear` argument set to `true`.

### Basic syntax

To query the current state of the latest defpact execution, use the following syntax:

```pact
(pact-state)
```

To query and clear the defpact state from the REPL, use the following syntax:

```pact
(pact-state true)
```

### Arguments

Use the following argument to clear the most recent defpact step executed from the REPL state:

| Argument | Type | Description |
| --- | --- | --- |
| `clear` | bool | Clear the latest executed defpact from the REPL state (optional). |

### Return value

This function returns an object with the following fields:

- `pactId`: defpact identifier
- `yield`: yield result or false, if the step didn't produce a yield
- `step`: executed step
- `executed`: indicates if step was skipped because entity did not match

### Examples

The following example demonstrates creating a module with a defpact, executing the first step, then querying the execution context using the `pact-state` function:

```pact
pact> (module m g (defcap g () true) (defpact foo () (step (yield {"hello":1})) (step "done!")))
"Loaded module m, hash LkeXOLGPdDYhWfXWngJhQmn6-D0pYNaxGHvP_Nyl6Yg"

pact> (foo)
{"hello": 1}

pact> (pact-state)
{"pactId": "DldRwCblQ7Loqy6wYJnaodHl30d3j3eH-qtFzfEv46g","step": 0,"yield": {"hello": 1}}
```

The following example clears the defpact execution context from the REPL:

```pact
(pact-state true)
{"pactId": "DldRwCblQ7Loqy6wYJnaodHl30d3j3eH-qtFzfEv46g","step": 0,"yield": {"hello": 1}}
```

---

## print

Use `print` to send a specified `value` as output to the REPL logger (usually standard out).

### Basic syntax

To print a specified `value` as REPL output, use the following syntax:

```pact
(print value)
```

### Arguments

Use the following argument to specify the value to be printed using the `print` Pact function.

| Argument | Type | Description |
| --- | --- | --- |
| `value` | any | Specifies the value to be printed. |

### Return value

The `print` function returns the unit value `()`.

### Examples

The following example demonstrates how to use the `print` function to print a string in the terminal when using the Pact command-line interpreter interactively:

```pact
(typeof (print (+ "hello " "world")))
"hello world"
"unit"
```

Note that you can only use the `print` built-in function when using Pact command-line interpreter interactively or in tests written in `.repl` files.
You can't use the `print` function in Pact modules that you deploy on any network.

---

## rollback-tx

Use `rollback-tx` to roll back the current transaction.
In most cases, you include this function in `.repl` files that test specific application features and failure scenarios.

Within the context of a transaction started using the `begin-tx` function, you can set environment data, load modules, and execute functions.
You use the `rollback-tx` function to signal the end of a transaction block that needs to be rolled back and can be followed by additional `begin-tx` and `commit-tx` blocks.

### Basic syntax

To roll back a transaction, use the following syntax:

```pact
(rollback-tx)
```

### Arguments

The `rollback-tx` function does not take any arguments.

### Return value

The `rollback-tx` function returns a string indicating the transaction identifier that has been rolled back.

### Examples

The following example demonstrates how to use the `rollback-tx` function within a Pact REPL:

```pact
pact> (begin-tx "load module")
"Begin Tx 0 load module"
pact> (rollback-tx)
"Rollback Tx 0 load module"
```

In this example, a new transaction—Tx0—is started using `(begin-tx)`, and then `(rollback-tx)` is called to roll back the changes from the transaction.
The function returns a string indicating that "Tx 0" has been rolled back.

Note that you should only call the `rollback-tx` function after performing the necessary operations within a transaction.
The `rollback-tx` function finalizes the transaction, and any changes made during the transaction are rolled back.

It's important that you always call the `rollback-tx` function after `begin-tx` and after any other transaction-related operations to properly roll back the transaction.
If `rollback-tx` is not called, the transaction remains open and might result in unexpected behavior or inconsistencies if you are expecting changes to be undone.

---

## sig-keyset

Use `sig-keyset` as a convenience to build a keyset from keys present in message signatures, using 'keys-all' as the predicate.

### Basic syntax

To build a keyset from keys present in message signatures, use the following syntax:

```pact
(sig-keyset)
```

## Arguments

The `sig-keyset` function does not take any arguments.

### Return value

The `sig-keyset` function returns a keyset `guard` constructed from all of the signatures specified in the transaction environment data. 
In most cases, signatures are defined in `.repl` files or when using the REPL interactively using the `env-sigs` function.

### Example

The following example demonstrates how to use `sig-keyset` to construct a keyset guard from the signatures defined for a transaction:

```pact
pact> (env-sigs [{"key":"bob", "caps":[]}])
"Setting transaction signatures/caps"

pact> (sig-keyset)
KeySet {keys: [bob],pred: keys-all}
```

---

## test-capability

Use `test-capability` to acquire or install the `capability` specified.
You can use this function to acquire any capability that's not managed or to install any managed capability.
The specified capability and any composed capabilities it encompasses are in scope for the rest of the transaction.

### Basic syntax

To acquire or install the `capability` specified, use the following syntax:

```pact
(test-capability (capability))
```

## Arguments

Use the following argument when using the `test-capabilities` Pact function.

| Argument | Type | Description |
|----------|------|------------ |
| `capability` | capability-token | Specifies the capability and scope to test. |

### Return value

The `test-capability` function returns a string that indicates whether the capability has been installed or acquired.

### Example

The following example demonstrates how to use `test-capability` to acquire a capability for the scope of a REPL transaction:

```pact
pact> (module m g (defcap g () true))
"Loaded module m, hash c5kiBbxH0zDIMPpAlJdXwMNsNiwnZY4YRzkJvvagn1c"
pact> (test-capability (g))
"Capability acquired"
```

In this example, the capability isn't a managed capability and doesn't require any arguments.
Managed capabilities define a resource that the capability controls access to and a management function that modifies the resource.
For example, you might define a managed capability and management function similar to the following:

```pact
   (defcap PAY (sender:string receiver:string amount:decimal)
     @managed amount manage-PAY
     (compose-capability (USER_GUARD sender)))
 
   (defun manage-PAY (mgd recd)
     (let ((bal:decimal (- mgd recd)))
       (enforce (>= bal 0.0) "insufficient balance")
       bal))
 
   (defun pay (sender:string receiver:string amount:decimal)
     (with-capability (PAY sender receiver amount) (transfer sender receiver amount))
   )
```

For this example, the `PAY` managed capability requires the `sender`, `receiver`, and `amount` arguments:

```pact
(begin-tx "Set capability")
   (test-capability (cap-role.PAY "Alice" "Bob" 3.0))
(commit-tx)
```

---

## typecheck

Use `typecheck` to run the Pact static type checker on the `module` you specify.

### Basic syntax

To run the static type checker on the `module` specified, use the following syntax:

```pact
(typecheck module)
```

### Arguments

Use the following argument when calling the `typecheck` function:

| Argument | Type | Description |
|----------|------|-------------|
| `module` | string | Specifies the name of the module to run the static type checker on. |

### Return value

If type checking for the module is successful, the `typecheck` function returns the unit value `()`. 
If type checking fails, the `typecheck` function throws an error and ends execution.

### Examples

The following example demonstrates a simple `.repl` file with the module declaration for a `rewards` module that then calls the static type checker to check the `rewards` module:

```pact
(module rewards GOV
  (defcap GOV () true)

  (defun multiplier (points) (* points 10))
)

(typecheck "rewards")
```

If you execute the code in the file by running `pact rewards.repl --trace`, you see the results of type checking for the module.
For example:

```bash
rewards.repl:0:0-4:1:Trace: Loaded module rewards, hash d6qkp1SyjmFCUofnsMpdV2W3IOLH8VA9lg0Dqv4cN_M
rewards.repl:6:0-6:21:Trace: Typechecking successful for module rewards
Load successful
```

If you specify a namespace before the module declaration, you must include the namespace when you call the `typecheck` function.
For example, if the `rewards` module declaration comes after entering the `(namespace "develop")` namespace, you would call the `typecheck` function like this:

```pact
(typecheck "develop.rewards")
```
