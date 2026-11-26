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
