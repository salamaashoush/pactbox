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
