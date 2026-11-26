## expect-emitted

Use `expect-emitted` to succeed if the events emitted so far include a particular event, optionally with particular parameters.
The events checked are those `env-events` returns, and `expect-emitted` does not clear them.
Unlike comparing the result of `env-events` with `expect`, the check ignores the module hash and every other event.

### Basic syntax

To check that an event was emitted, use the following syntax:

```pact
(expect-emitted doc event)
```

To check that an event was emitted with particular parameters, use the following syntax:

```pact
(expect-emitted doc event params)
```

### Arguments

Use the following arguments to specify the event you expect using the `expect-emitted` Pact function.

| Argument | Type | Description |
| --- | --- | --- |
| `doc` | string | Specifies the documentation string describing the expectation. |
| `event` | string | Specifies the event's qualified name, such as `"coin.TRANSFER"`, or its bare name, such as `"TRANSFER"`, to match the event in any module. |
| `params` | [any] | Specifies the event's parameters, all of them, in order (optional). |

### Return value

The `expect-emitted` function returns a string indicating the success or failure of the expectation.
A failure lists the events that were emitted.

### Examples

The following example demonstrates how to use the `expect-emitted` function to check the event a transfer emits:

```pact
pact> (coin.transfer "alice" "bob" 1.0)
"Write succeeded"
pact> (expect-emitted "transfer emitted" "coin.TRANSFER" ["alice" "bob" 1.0])
"Expect-emitted: success transfer emitted"
pact> (expect-emitted "any transfer" "TRANSFER")
"Expect-emitted: success any transfer"
pact> (expect-emitted "wrong amount" "coin.TRANSFER" ["alice" "bob" 2.0])
"FAILURE: wrong amount: expected event coin.TRANSFER [\"alice\" \"bob\" 2.0], emitted: [coin.TRANSFER [\"alice\" \"bob\" 1.0]]"
```
