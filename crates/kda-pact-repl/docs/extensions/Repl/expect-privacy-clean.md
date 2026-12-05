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
