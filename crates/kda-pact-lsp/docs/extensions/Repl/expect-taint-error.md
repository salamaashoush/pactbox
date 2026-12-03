## expect-taint-error

Assert that evaluating an expression raises a ZK taint or privacy leak diagnostic.

### Basic syntax

```pact
(expect-taint-error doc exp)
(expect-taint-error doc match exp)
```

### Arguments

| Argument | Type | Description |
| --- | --- | --- |
| `doc` | string | Test description. |
| `match` | string | Optional substring expected in the diagnostic message. |
| `exp` | any | Expression expected to fail with a taint error. |
