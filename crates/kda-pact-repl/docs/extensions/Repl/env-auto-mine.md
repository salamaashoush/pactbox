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
