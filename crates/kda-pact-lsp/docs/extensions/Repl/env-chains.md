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
