---
title: Defpacts & Cross-Chain SPV
description: Build atomic multi-step defpact workflows with step-with-rollback, yield/resume, and real cross-chain SPV transfers across Chainweb's 20 chains.
---

# Defpacts & Cross-Chain SPV

Most blockchains treat every transaction as a one-shot call: if a workflow spans multiple parties, a timeout, or two separate chains, you have to hand-roll state enums, nonce replay protection, and ad-hoc relayer contracts.

Pact 5 models multi-step transactions as a first-class language construct: **`defpact`**. A `defpact` defines a sequential pipeline of **steps** that execute across separate transactions (and optionally across separate Chainweb chains), with built-in execution tracking, rollback handlers, and verifiable `yield` / `resume` data passing.

## How a `defpact` Works

A `defpact` looks like a `defun`, except its body is an ordered sequence of `(step ...)` or `(step-with-rollback ...)` forms:

1. **Step 0** runs inside a normal execution (`exec`) transaction. Its transaction hash becomes the unique **`(pact-id)`** identifying this execution instance on-chain.
2. **Subsequent steps** (`1`, `2`, ...) run inside **continuation** (`cont`) transactions that name the `pact-id`, the target `step` index, and `rollback: false`. The VM guarantees steps execute strictly in order and that each step can only succeed once.
3. **Rollbacks** execute the second expression of a `(step-with-rollback execute-expr rollback-expr)` when a continuation transaction passes `rollback: true` for the last completed step. Once rolled back, the `defpact` terminates permanently.
4. **`yield` and `resume`** pass a typed object from one step to the next. When `(yield obj target-chain)` specifies a target chain ID, Chainweb requires a cryptographic **SPV proof** before the next step can `resume` on that chain.

## Pattern 1: Single-Chain Atomic Escrow with `step-with-rollback`

The built-in `escrow` starter (`pact new my-escrow --app --template escrow`) demonstrates a clean two-step KDA escrow without any custom replay-tracking boilerplate:

- **Step 0 (execute)**: Buyer locks KDA into the module's capability-guarded `c:` vault and records the trade keyed by `(pact-id)`.
- **Step 0 (rollback)**: If the deadline passes without delivery, the buyer rolls back step 0 to reclaim their KDA from the vault.
- **Step 1 (execute)**: When satisfied with delivery, the buyer continues to step 1 to release KDA from the vault to the seller.

Here is the core `defpact` directly from `templates/starters/escrow/pact/__name__.pact`:

```pact
(defpact trade:string
  ( buyer:string
    buyer-guard:guard
    seller:string
    seller-guard:guard
    amount:decimal
    memo:string
    deadline:time )

  (step-with-rollback
    ;; Step 0: lock buyer KDA in the module vault
    (let ((pid (pact-id))
          (vault (vault-account)))
      (enforce (> amount 0.0) "Escrow amount must be positive")
      (enforce (!= buyer seller) "Buyer and seller must be different accounts")
      (enforce (validate-principal buyer-guard buyer)
        "Buyer account must match buyer-guard principal")
      (enforce (> deadline (at 'block-time (chain-data)))
        "Deadline must be in the future")
      (coin.transfer-create buyer vault (vault-guard) amount)
      (insert escrows pid
        { 'pact-id: pid, 'buyer: buyer, 'buyer-guard: buyer-guard
        , 'seller: seller, 'seller-guard: seller-guard
        , 'amount: amount, 'memo: memo, 'deadline: deadline
        , 'status: STATUS_OPEN })
      (emit-event (ESCROW_OPENED pid buyer seller amount deadline))
      pid)

    ;; Rollback step 0: buyer refunds once the deadline has passed
    (let ((pid (pact-id))
          (vault (vault-account)))
      (with-read escrows pid
        { 'buyer := stored-buyer, 'amount := stored-amount
        , 'deadline := stored-deadline, 'status := status }
        (enforce (= status STATUS_OPEN) "Escrow is not open")
        (enforce (>= (at 'block-time (chain-data)) stored-deadline)
          "Cannot refund before deadline")
        (with-capability (BUYER_AUTH pid)
          (with-capability (ESCROW_VAULT)
            (install-capability (coin.TRANSFER vault stored-buyer stored-amount))
            (coin.transfer vault stored-buyer stored-amount))
          (update escrows pid { 'status: STATUS_REFUNDED })
          (emit-event (ESCROW_REFUNDED pid stored-buyer stored-amount))
          pid))))

  ;; Step 1: buyer approves delivery and releases KDA to the seller
  (step
    (let ((pid (pact-id))
          (vault (vault-account)))
      (with-read escrows pid
        { 'buyer := stored-buyer, 'seller := stored-seller
        , 'seller-guard := stored-seller-guard
        , 'amount := stored-amount, 'status := status }
        (enforce (= status STATUS_OPEN) "Escrow is not open")
        (with-capability (BUYER_AUTH pid)
          (with-capability (ESCROW_VAULT)
            (install-capability (coin.TRANSFER vault stored-seller stored-amount))
            (coin.transfer-create vault stored-seller stored-seller-guard stored-amount))
          (update escrows pid { 'status: STATUS_RELEASED })
          (emit-event (ESCROW_RELEASED pid stored-buyer stored-seller stored-amount))
          pid)))))
```

Look closely at how clean the vault payout is: inside `with-capability (ESCROW_VAULT)`, the contract calls `(install-capability (coin.TRANSFER vault stored-seller stored-amount))` so `coin.transfer-create` can move funds out of the `c:` vault account without any external private key ever existing for that vault!

### Driving `defpact` Continuations from TypeScript

`pact codegen` generates dedicated `.pact.<name>` builders with `.continue(pactId, step)` and `.rollback(pactId, step)` methods:

```ts
// Step 0: start the escrow defpact
const openCmd = escrow.pact
  .trade(alice.account, aliceGuard, bob.account, bobGuard, amount, "OTC trade", deadline)
  .signer(alice.keysetKey, [coin.cap.GAS(), coin.cap.TRANSFER(alice.account, vault, amount)])
  .meta({ chainId: "0", sender: alice.account })
  .build(network);

// Step 1: buyer releases funds to seller
const releaseCmd = escrow.pact.trade
  .continue(pactId, 1)
  .signer(alice.keysetKey, [coin.cap.GAS(), escrow.cap.BUYER_AUTH(pactId)])
  .meta({ chainId: "0", sender: alice.account })
  .build(network);

// Or rollback step 0 after the deadline to refund buyer
const refundCmd = escrow.pact.trade
  .rollback(pactId, 0)
  .signer(alice.keysetKey, [coin.cap.GAS(), escrow.cap.BUYER_AUTH(pactId)])
  .meta({ chainId: "0", sender: alice.account })
  .build(network);
```

## Pattern 2: Cross-Chain SPV Transfers Across Chainweb

Chainweb braids up to 20 parallel Pact chains (`0` through `19` in the `twenty` graph) so every chain's block header cryptographically references adjacent chains' headers. Within a handful of block hops, every chain holds a Merkle root proving any transaction output on any other chain.

Cross-chain transfers use a two-step `defpact` with a targeted `(yield ... target-chain)` and an **SPV (Simple Payment Verification) proof**:

```mermaid
sequenceDiagram
  autonumber
  participant Sender as Sender / Client
  participant Chain0 as Source Chain (Chain 0)
  participant Braid as Chainweb Header Braid
  participant Chain1 as Target Chain (Chain 1)

  Sender->>Chain0: Send exec tx: (transfer-crosschain sender receiver guard "1" 150.0)
  Note over Chain0: Step 0: debit sender, reduce chain-0 supply,<br/>(yield { receiver, receiver-guard, amount, source-chain } "1")
  Chain0-->>Sender: Request key (= pact-id) & committed output
  Chain0->>Braid: Block header & payload Merkle root propagate across graph
  Braid->>Chain1: Chain 1 header includes Merkle path to Chain 0 block
  Sender->>Chain0: Request SPV proof: POST /spv { requestKey, targetChainId: "1" }
  Chain0-->>Sender: Base64url SPV proof (TXOUT)
  Sender->>Chain1: Send cont tx: { pactId, step: 1, rollback: false, proof }
  Note over Chain1: Chainweb verifies SPV proof against Chain 1 headers.<br/>Step 1: (resume ...) credits receiver & increases chain-1 supply.
  Chain1-->>Sender: Success (TRANSFER_XCHAIN_RECD emitted)
```

Here is the real `transfer-crosschain` `defpact` from the `token` starter (`templates/starters/token/pact/__name__.pact`):

```pact
(defpact transfer-crosschain:string
  ( sender:string
    receiver:string
    receiver-guard:guard
    target-chain:string
    amount:decimal )

  ;; Step 0 (source chain): burn tokens and yield provenance-locked payload
  (step
    (with-capability (TRANSFER_XCHAIN sender receiver amount target-chain)
      (validate-account sender)
      (validate-account receiver)
      (enforce (!= (at 'chain-id (chain-data)) target-chain)
        "Cannot run cross-chain transfers to the same chain")
      (enforce (> amount 0.0) "Transfer quantity must be positive")
      (enforce-unit amount)
      (enforce (contains target-chain VALID_CHAIN_IDS)
        "Target chain is not a valid chainweb chain id")
      (debit sender amount)
      (with-capability (SUPPLY)
        (adjust-supply (- amount)))
      (emit-event (TRANSFER sender "" amount))
      (let ((crosschain-details:object{crosschain-schema}
              { "receiver": receiver
              , "receiver-guard": receiver-guard
              , "amount": amount
              , "source-chain": (at 'chain-id (chain-data)) }))
        (yield crosschain-details target-chain))))

  ;; Step 1 (target chain): resume yielded object after SPV verification
  (step
    (resume
      { "receiver" := receiver
      , "receiver-guard" := receiver-guard
      , "amount" := amount
      , "source-chain" := source-chain }
      (emit-event (TRANSFER "" receiver amount))
      (emit-event (TRANSFER_XCHAIN_RECD "" receiver amount source-chain))
      (with-capability (SUPPLY)
        (adjust-supply amount))
      (with-capability (CREDIT receiver)
        (credit receiver receiver-guard amount)))))
```

:::info Why Target-Chain Provenance Is Unforgeable
When step 0 calls `(yield crosschain-details target-chain)`, Chainweb records `target-chain` inside the output's SPV provenance. If anyone tries to redeem that proof on a different chain, Chainweb rejects it (`verifyCont: cannot redeem continuation proof on wrong targget chain`). And because Chainweb tracks redeemed `pact-id` continuations per chain, a proof can never be replayed twice.

For custom cross-chain protocols outside `defpact` continuations, Pact also exposes `(verify-spv type payload)` (for example `"TXOUT"` proofs) to verify arbitrary cross-chain transaction outputs directly inside a `defun`.
:::

## Running Cross-Chain Transfers from the CLI (`pact account`)

`pact account transfer` automates the entire cross-chain flow — sending step 0, waiting for cross-chain confirmations, fetching the SPV proof from `/spv`, and submitting the step 1 continuation (using the network's cross-chain gas station on testnet/mainnet, or the operator account on a local devnet):

```bash
# Transfer 10.0 KDA from chain 0 to chain 1 using a keystore key
pact account transfer k:<sender> k:<receiver> 10.0 \
  --chain 0 \
  --to-chain 1 \
  --key deployer \
  --network testnet06
```

### Resuming an Interrupted Transfer

Network hiccups can interrupt a cross-chain transfer after step 0 has already burned funds on the source chain. Whenever a transfer fails mid-flight, `pact account transfer` prints a serialized JSON resume state to `stderr`:

```text
resume with: pact account transfer --resume '{"pactId":"...","sourceChain":"0","targetChain":"1",...}'
```

Re-run that exact command to pick up right where it left off (fetching the SPV proof and redeeming step 1 without re-sending step 0):

```bash
pact account transfer --resume '<state-json>' --network testnet06
```

:::warning SPV Proof Window
Chainweb nodes only serve SPV proofs within the network's proof retention window. If a resume state has passed that window, `pact account transfer --resume` refuses to submit a doomed continuation and reports the expiration.
:::

## Testing Cross-Chain SPV Locally in `.repl`

Unlike legacy REPL tools that required mocking SPV payloads by hand, `kadena-rs`'s REPL embeds the real multi-chain Chainweb simulator. You can boot a braided network of chains right inside any `.repl` script and verify authentic Merkle SPV proofs!

### Multi-Chain REPL Extensions

| Builtin | Signature | What It Does |
| --- | --- | --- |
| `env-chains` | `(env-chains graph [genesis])` | Starts a fresh multi-chain network (`1`/`"singleton"`, `2`/`"pair"`, `3`/`"triangle"`, `10`/`"petersen"`, `20`/`"twenty"`). Pass `true` to boot with `development` genesis (`coin`, `ns`, `sender00`–`sender09`). |
| `env-chainweb-mode` | `(env-chainweb-mode on)` | Switches between strict Chainweb execution settings (table gas model, 150,000 block gas limit, Chainweb flags, `ns.validate`) and permissive REPL defaults. |
| `spv-proof` | `(spv-proof id target)` | Produces a real Chainweb `"TXOUT"` SPV proof for defpact/request-key `id` redeemable on `target`, automatically sealing whatever intermediate blocks the graph needs. |
| `continue-pact-with-proof` | `(continue-pact-with-proof step proof)` | Redeems a cross-chain `defpact` step on the current chain by verifying `proof` against that chain's own block headers. |
| `env-mine` | `(env-mine [blocks])` | Seals `blocks` (default `1`) across every chain in the cut, advancing block heights and timestamps. |
| `env-auto-mine` | `(env-auto-mine on)` | Controls whether `commit-tx` automatically seals a block (default `true`). Set `false` to batch multiple transactions into a single block. |

### Complete Runnable Example: Cross-Chain `coin` Transfer with Real SPV Proof

```pact
;; Boot a 2-chain braided network ("pair") with development genesis (coin, ns, sender00..09)
(env-chains 2 true)
(env-chainweb-mode true)

;; Step 0 on chain 0: sender00 initiates a cross-chain transfer to sender01 on chain 1
(env-chain-data { "chain-id": "0" })
(begin-tx "Initiate cross-chain KDA transfer on chain 0")
(defconst XCHAIN_ID (tx-hash))
(env-data
  { "receiver-ks":
    { "keys": ["6be2f485a7af75fedb4b7f153a903f7e6000ca4aa501179c91a2450b777bd2a7"]
    , "pred": "keys-all" } })
(env-sigs
  [ { "key": "368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca"
    , "caps": [(coin.TRANSFER_XCHAIN "sender00" "sender01" 5.0 "1")] } ])
(coin.transfer-crosschain "sender00" "sender01" (read-keyset "receiver-ks") "1" 5.0)
(commit-tx)

;; Fetch the genuine Merkle SPV proof for chain 1
(defconst PROOF (spv-proof XCHAIN_ID "1"))

;; Step 1 on chain 1: verify proof against chain 1's headers and redeem
(env-chain-data { "chain-id": "1" })
(begin-tx "Redeem SPV proof on chain 1")
(env-sigs [])
(continue-pact-with-proof 1 PROOF)
(expect-emitted "emits cross-chain received event" "coin.TRANSFER_XCHAIN_RECD"
  ["" "sender01" 5.0 "0"])
(commit-tx)
```

:::tip Shorthand `continue-pact` in Multi-Chain REPL
If you don't need to inspect or manipulate the proof object itself (for example, to test wrong-chain rejection), calling `(continue-pact 1)` on the target chain automatically builds and redeems the SPV proof from the simulated network for you — as shown in the `token` starter's `pact/<name>.repl`.
:::

## Next Steps

- Master `.repl` test suites, gas reports, coverage, and Vitest/Rstest integration testing in [Testing Contracts (.repl & JS)](/pact-guide/testing).
- Browse all REPL multi-chain builtins in [REPL Extensions (kadena-rs)](/reference/pact-builtins/repl-extensions).
