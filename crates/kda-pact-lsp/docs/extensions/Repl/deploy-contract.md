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
