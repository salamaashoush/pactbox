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
