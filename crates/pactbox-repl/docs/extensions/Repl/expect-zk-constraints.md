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
