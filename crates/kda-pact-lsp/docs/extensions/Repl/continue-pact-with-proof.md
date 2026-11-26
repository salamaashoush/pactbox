## continue-pact-with-proof

Use `continue-pact-with-proof` to continue a cross-chain defpact on the current chain of a network started with `env-chains`, redeeming an SPV proof as Chainweb redeems a continuation's proof.
The proof is verified against the current chain's own block headers, and the step resumes with the defpact state the proof carries.

The redemption fails as it fails on Chainweb: if the proof is for another chain, if the proof's target is not the chain the defpact yielded to, or if the step has already been redeemed.

To continue a cross-chain defpact without fetching the proof yourself, call `continue-pact` on the target chain: it builds the proof from the network.

The `continue-pact-with-proof` function is only available after `env-chains` starts a network.

### Basic syntax

To continue a defpact at the specified step with a proof, use the following syntax:

```pact
(continue-pact-with-proof step proof)
```

### Arguments

Use the following arguments to continue a defpact using the `continue-pact-with-proof` Pact function.

| Argument | Type | Description |
| --- | --- | --- |
| `step` | integer | Specifies the step of the defpact to continue. |
| `proof` | object or string | Specifies the proof to redeem: the object `spv-proof` returns, or the base64url text Chainweb's `/spv` endpoint returns. |

### Return value

The `continue-pact-with-proof` function returns the result of the continued step.

### Examples

The following example demonstrates how to use the `continue-pact-with-proof` function to complete a cross-chain transfer from chain 0 on chain 1:

```pact
(env-chains 2 true)
(env-chain-data { "chain-id": "0" })
(begin-tx)
(defconst TRANSFER (tx-hash))
(env-data { "ks": ["6be2f485a7af75fedb4b7f153a903f7e6000ca4aa501179c91a2450b777bd2a7"] })
(env-sigs [{ "key": "368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca",
             "caps": [(coin.TRANSFER_XCHAIN "sender00" "sender01" 1.0 "1")] }])
(coin.transfer-crosschain "sender00" "sender01" (read-keyset "ks") "1" 1.0)
(commit-tx)

(env-chain-data { "chain-id": "1" })
(begin-tx)
(continue-pact-with-proof 1 (spv-proof TRANSFER "1"))
(commit-tx)
```
