## env-zk-verify

Enable or disable live Midnight ZKIR v3.2 transcript verification (`IrSource::check`) on circuit calls.

### Basic syntax

```pact
(env-zk-verify enabled)
```

### Arguments

| Argument | Type | Description |
| --- | --- | --- |
| `enabled` | bool | Whether to verify every circuit call transcript against ZKIR v3.2. |
