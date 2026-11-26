## spv-proof

Use `spv-proof` to fetch the SPV proof of a transaction output from a network started with `env-chains`, as Chainweb's `/spv` endpoint does.
The proof is of the output of the transaction that last yielded the defpact `id` across chains or, if no defpact with that identifier yielded across chains, of the transaction whose request key is `id`.
It can be redeemed only on the `target` chain.

If the `target` chain has not yet reached the block that proves the output, the network seals the blocks it needs, as a client waits for them.

The `spv-proof` function is only available after `env-chains` starts a network.

### Basic syntax

To fetch the proof of a transaction output for the chain you specify, use the following syntax:

```pact
(spv-proof id target)
```

### Arguments

Use the following arguments to specify the transaction output and target chain using the `spv-proof` Pact function.

| Argument | Type | Description |
| --- | --- | --- |
| `id` | string | Specifies the defpact identifier or the request key of the transaction whose output to prove. |
| `target` | string | Specifies the chain identifier of the chain the proof is redeemed on. |

### Return value

The `spv-proof` function returns the proof as the object `verify-spv` takes for the `"TXOUT"` proof type: the proof's `chain`, `object`, and `algorithm` fields.
You can pass this object to `continue-pact-with-proof`.

### Examples

The following example demonstrates how to use the `spv-proof` function to fetch the proof of a cross-chain transfer on chain 0 for redemption on chain 1:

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

(spv-proof TRANSFER "1")
```
