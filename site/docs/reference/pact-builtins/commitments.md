---
title: "Commitments & Cryptography"
description: "Cryptographic hashing (`hash`, `hash-keccak256`, `hash-poseidon`) and commitment primitives."
---

<!-- Auto-generated from crates/kda-pact-repl/docs/builtins/Commitments/ by site/scripts/generate-pact-reference.mjs. Do not edit by hand. -->

# Commitments & Cryptography

Cryptographic hashing (`hash`, `hash-keccak256`, `hash-poseidon`) and commitment primitives. Generated directly from `crates/kda-pact-repl/docs/builtins/Commitments/` — the exact documentation embedded in `pact repl`, `pact doc`, and the Pact 5 language server.

> **3 documented functions** in this category. Run `pact doc <name>` in your terminal or hover any symbol in your editor to inspect the same reference inline.

| Function | Summary |
| --- | --- |
| [`hyperlane-decode-token-message`](#hyperlane-decode-token-message) | Use `hyperlane-decode-token-message` to decode a base-64-unpadded encoded Hyperlane Token Message into an object containing recipient, am... |
| [`hyperlane-encode-token-message`](#hyperlane-encode-token-message) | Use `hyperlane-encode-token-message` to encode an object into a Hyperlane Token message as an unpadded base64url string. |
| [`hyperlane-message-id`](#hyperlane-message-id) | Use `hyperlane-message-id` to get the Message Id of a Hyperlane Message object. |

---
## hyperlane-decode-token-message

Use `hyperlane-decode-token-message` to decode a base-64-unpadded encoded Hyperlane Token Message into an object containing recipient, amount, and chainId information.

### Basic syntax

To decode a Hyperlane Token Message using `hyperlane-decode-token-message`, use the following syntax:

```pact
(hyperlane-decode-token-message x)
```

### Arguments

| Name | Type | Description |
|------|------|-------------|
| `x`  | string | A base-64-unpadded encoded Hyperlane Token Message |

### Return value

The `hyperlane-decode-token-message` function returns an object with the following fields:

| Field | Type | Description |
|-------|------|-------------|
| `recipient` | GUARD | The recipient of the token message |
| `amount` | DECIMAL | The amount of tokens |
| `chainId` | STRING | The chain identifier |

### Examples

Here's an example of using `hyperlane-decode-token-message` to decode a Hyperlane Token Message:

```pact
pact> (hyperlane-decode-token-message "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAHsABHsicHJlZCI6ICJrZXlzLWFsbCIsICJrZXlzIjpbImRhMWEzMzliZDgyZDJjMmU5MTgwNjI2YTAwZGMwNDMyNzVkZWIzYWJhYmIyN2I1NzM4YWJmNmI5ZGNlZThkYjYiXX0")
{"amount": 0.000000000000000123,"chainId": "4","recipient": KeySet {keys: [da1a339bd82d2c2e9180626a00dc043275deb3ababb27b5738abf6b9dcee8db6],pred: keys-all}}
```

In this example, the function decodes the provided base-64-unpadded string and returns an object containing the decoded information:
- The `amount` is 0.000000000000000123
- The `chainId` is "4"
- The `recipient` is a KeySet with one key and a `keys-all` predicate

---

## hyperlane-encode-token-message

Use `hyperlane-encode-token-message` to encode an object into a Hyperlane Token message as an unpadded base64url string.

### Basic syntax

To encode an object into a Hyperlane Token message using `hyperlane-encode-token-message`, use the following syntax:

```pact
(hyperlane-encode-token-message x)
```

### Arguments

| Name | Type | Description |
|------|------|-------------|
| `x`  | object | An object containing `recipient`, `amount`, and `chainId` |

The object should have the following structure:
- `recipient`: string (base64 encoded representation of a guard)
- `amount`: decimal
- `chainId`: string

### Return value

The `hyperlane-encode-token-message` function returns a string representing the encoded Hyperlane Token message in unpadded base64url format.

### Examples

Here's an example of using `hyperlane-encode-token-message` to encode an object into a Hyperlane Token message:

```pact
pact> (hyperlane-encode-token-message {"recipient": "eyJwcmVkIjogImtleXMtYWxsIiwgImtleXMiOlsiZGExYTMzOWJkODJkMmMyZTkxODA2MjZhMDBkYzA0MzI3NWRlYjNhYmFiYjI3YjU3MzhhYmY2YjlkY2VlOGRiNiJdfQ", "amount":123000000000000000.0, "chainId":"4"})
"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAbT72StfgAAABHsicHJlZCI6ICJrZXlzLWFsbCIsICJrZXlzIjpbImRhMWEzMzliZDgyZDJjMmU5MTgwNjI2YTAwZGMwNDMyNzVkZWIzYWJhYmIyN2I1NzM4YWJmNmI5ZGNlZThkYjYiXX0"
```

In this example, the function encodes the provided object into a Hyperlane Token message. The object contains:
- A `recipient` represented as a base64 encoded string (which itself represents a guard)
- An `amount` of 123000000000000000.0
- A `chainId` of "4"

The function returns the encoded message as an unpadded base64url string.

---

## hyperlane-message-id

Use `hyperlane-message-id` to get the Message Id of a Hyperlane Message object.

### Basic syntax

To get the Message Id of a Hyperlane Message object using `hyperlane-message-id`, use the following syntax:

```pact
(hyperlane-message-id x)
```

### Arguments

| Name | Type | Description |
|------|------|-------------|
| `x`  | object:* | A Hyperlane Message object |

The Hyperlane Message object should have the following structure:
- `destinationDomain`: integer
- `nonce`: integer
- `originDomain`: integer
- `recipient`: integer
- `sender`: string
- `messageBody`: string
- `version`: integer

### Return value

The `hyperlane-message-id` function returns a string representing the Message Id of the given Hyperlane Message object.

### Examples

Here's an example of using `hyperlane-message-id` to get the Message Id of a Hyperlane Message object:

```pact
pact> (hyperlane-message-id {"destinationDomain": 1,"nonce": 325,"originDomain": 626,"recipient": "AAAAAAAAAADpgrOqkM0BOY-FQnNzkDXuYlsVcf50GRU","sender": "AAAAAAAAAAAAAAAAf6k4W-ECrD6sKXSD3WIz1is-FJY","messageBody": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAHsABHsicHJlZCI6ICJrZXlzLWFsbCIsICJrZXlzIjpbImRhMWEzMzliZDgyZDJjMmU5MTgwNjI2YTAwZGMwNDMyNzVkZWIzYWJhYmIyN2I1NzM4YWJmNmI5ZGNlZThkYjYiXX0","version": 1})
"9lxextceVw0b18kUdfwSze-3Iw7OE-Z5Kq9I8HTDKGE"
```

In this example, the function takes a Hyperlane Message object with the following properties:
- `destinationDomain`: 1
- `nonce`: 325
- `originDomain`: 626
- `recipient`: "AAAAAAAAAADpgrOqkM0BOY-FQnNzkDXuYlsVcf50GRU"
- `sender`: "AAAAAAAAAAAAAAAAf6k4W-ECrD6sKXSD3WIz1is-FJY"
- `messageBody`: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAHsABHsicHJlZCI6ICJrZXlzLWFsbCIsICJrZXlzIjpbImRhMWEzMzliZDgyZDJjMmU5MTgwNjI2YTAwZGMwNDMyNzVkZWIzYWJhYmIyN2I1NzM4YWJmNmI5ZGNlZThkYjYiXX0"
- `version`: 1

The function returns the Message Id "9lxextceVw0b18kUdfwSze-3Iw7OE-Z5Kq9I8HTDKGE" for this Hyperlane Message object.
