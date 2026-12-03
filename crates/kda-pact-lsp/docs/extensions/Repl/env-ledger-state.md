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
